//! DOM bindings and the page event loop for the Aeris JS engine (M5 subset).
//!
//! Wrappers are host objects (`Kind::Host`) cached per node and rooted for the document's
//! lifetime, so identity and expando properties are stable. Event listeners and per-element
//! style objects live in wrapper slots, which the GC traces. Supported interfaces and
//! deviations are listed in docs/implementation-status.md.
#![forbid(unsafe_code)]

use aeris_dom::{Document, DomError, NodeData, NodeId};
use aeris_js::vm::{
    js, key, rust_string, Abrupt, Kind, NativeFn, ObjRef, Value, Vm, CONFIGURABLE, DEFAULT_FLAGS,
    HIDDEN,
};
use std::collections::HashMap;

mod cssom;
mod fetch;
pub mod forms;
mod location;
mod storage;
pub use cssom::{BoxGeom, LayoutQueries, NoLayout};

const TAG_NODE: u32 = 1;
const TAG_WINDOW: u32 = 2;
const TAG_EVENT: u32 = 3;
const TAG_STYLE: u32 = 4;
const TAG_CLASSLIST: u32 = 5;
const TAG_MUTATION_OBSERVER: u32 = 6;
const TAG_MUTATION_RECORD: u32 = 7;
const TAG_MEDIA_QUERY_LIST: u32 = 8;
const TAG_RESIZE_OBSERVER: u32 = 9;
const TAG_RO_ENTRY: u32 = 10;
const TAG_INTERSECTION_OBSERVER: u32 = 11;
const TAG_INTERSECTION_ENTRY: u32 = 12;

// Wrapper slots
const SLOT_STYLE: usize = 0;
const SLOT_CLASSLIST: usize = 1;
const SLOT_DATASET: usize = 2;
const FIRST_LISTENER: usize = 3; // then (type, callback, flags) triples

// Event slots
const EV_TYPE: usize = 0;
const EV_BUBBLES: usize = 1;
const EV_CANCELABLE: usize = 2;
const EV_TARGET: usize = 3;
const EV_CURRENT: usize = 4;
const EV_PHASE: usize = 5;
const EV_FLAGS: usize = 6;
const F_STOP: u32 = 1;
const F_STOP_IMMEDIATE: u32 = 2;
const F_CANCELED: u32 = 4;

const L_CAPTURE: u32 = 1;
const L_ONCE: u32 = 2;

const MAX_TASKS: usize = 10_000;
const MAX_VIRTUAL_MS: f64 = 60_000.0;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ScriptRun {
    /// console.* output (page content: never logged by default).
    pub console: Vec<String>,
    /// Uncaught exceptions and terminations, formatted "Uncaught ...".
    pub errors: Vec<String>,
    /// Unimplemented features the page used (feature names only).
    pub unsupported: Vec<String>,
}

struct Protos {
    node: ObjRef,
    element: ObjRef,
    text: ObjRef,
    comment: ObjRef,
    document: ObjRef,
    event: ObjRef,
    style: ObjRef,
    classlist: ObjRef,
    dom_exception: ObjRef,
    mouse_event: ObjRef,
    keyboard_event: ObjRef,
    computed_style: ObjRef,
    dom_rect: ObjRef,
    mutation_record: ObjRef,
    media_query_list: ObjRef,
    resize_observer: ObjRef,
    ro_entry: ObjRef,
    intersection_entry: ObjRef,
}

struct Timer {
    id: u32,
    due: f64,
    seq: u64,
    interval: Option<f64>,
}

/// Viewport scroll position (CSS px), the position the last `scroll` event reported, and a
/// script-requested position not yet taken by the embedder.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ScrollState {
    pub(crate) pos: (f32, f32),
    pub(crate) fired: (f32, f32),
    pub(crate) request: Option<(f32, f32)>,
}

struct DomHost {
    doc: Document,
    wrappers: HashMap<NodeId, ObjRef>,
    protos: Protos,
    window_target: ObjRef,
    /// Rooted ordinary object: timer id -> [callback, args...] array.
    timer_store: ObjRef,
    /// Rooted array of pending microtask callbacks.
    timers: Vec<Timer>,
    next_timer: u32,
    seq: u64,
    clock: f64,
    unsupported: Vec<String>,
    /// MutationObservers (host objects), in registration order.
    observers: Vec<ObjRef>,
    /// ResizeObservers (host objects), in registration order.
    resize_observers: Vec<ObjRef>,
    /// IntersectionObservers (host objects), in registration order.
    intersection_observers: Vec<ObjRef>,
    /// Rooted store for pending rAF callbacks: id -> callback (GC-traced via
    /// host_roots, like the timer store; a plain Rust Vec<Value> would be
    /// invisible to the collector and its closures could be freed live).
    raf_store: ObjRef,
    raf_pending: Vec<u32>,
    next_raf: u32,
    /// Embedder-provided layout (geometry, computed style, hit testing).
    layout: Box<dyn LayoutQueries>,
    /// Document URL.
    url: String,
    /// Navigation requested by script (absolute URL), taken by the embedder, and the POST
    /// body (Content-Type, bytes) of a script form submission.
    navigation: Option<String>,
    navigation_body: Option<(String, Vec<u8>)>,
    /// Viewport scroll state.
    sc: ScrollState,
    /// Embedder network access (external scripts, fetch()).
    loader: Box<dyn PageLoader>,
    /// localStorage (loaded on first use) and sessionStorage contents.
    local: Option<Vec<(String, String)>>,
    session: Vec<(String, String)>,
}

fn pack(id: NodeId) -> u64 {
    ((id.index as u64) << 32) | id.generation as u64
}
fn unpack(d: u64) -> NodeId {
    NodeId {
        index: (d >> 32) as u32,
        generation: d as u32,
    }
}

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn type_error(vm: &mut Vm, m: impl Into<String>) -> Abrupt {
    vm.error("TypeError", m.into())
}

/// Temporarily take the DomHost out of the VM.
fn with_host<R>(
    vm: &mut Vm,
    f: impl FnOnce(&mut Vm, &mut DomHost) -> Result<R, Abrupt>,
) -> Result<R, Abrupt> {
    let Some(mut b) = vm.host.take() else {
        return Err(type_error(vm, "DOM is not available during this callback"));
    };
    let r = match b.downcast_mut::<DomHost>() {
        Some(h) => f(vm, h),
        None => Err(type_error(vm, "DOM host has the wrong type")),
    };
    vm.host = Some(b);
    r
}

fn dom_exception(vm: &mut Vm, h: &DomHost, name: &str, msg: &str) -> Abrupt {
    let e = vm.alloc(Some(h.protos.dom_exception), Kind::Error);
    vm.heap.get_mut(e).props.set(key("name"), js(name), HIDDEN);
    vm.heap
        .get_mut(e)
        .props
        .set(key("message"), js(msg), HIDDEN);
    Abrupt::Throw(Value::Obj(e))
}

fn dom_err(vm: &mut Vm, h: &DomHost, e: DomError) -> Abrupt {
    match e {
        DomError::HierarchyRequest => dom_exception(
            vm,
            h,
            "HierarchyRequestError",
            "The operation would yield an incorrect node tree.",
        ),
        DomError::NotFound => dom_exception(
            vm,
            h,
            "NotFoundError",
            "The node to be removed is not a child of this node.",
        ),
    }
}

fn wrap(vm: &mut Vm, h: &mut DomHost, id: NodeId) -> Value {
    if let Some(o) = h.wrappers.get(&id) {
        return Value::Obj(*o);
    }
    let proto = match h.doc.node(id).map(|n| &n.data) {
        Some(NodeData::Element { .. }) => h.protos.element,
        Some(NodeData::Text(_)) => h.protos.text,
        Some(NodeData::Comment(_)) => h.protos.comment,
        Some(NodeData::Document) => h.protos.document,
        _ => h.protos.node,
    };
    let o = vm.alloc(
        Some(proto),
        Kind::Host {
            tag: TAG_NODE,
            data: pack(id),
            slots: vec![Value::Undefined, Value::Undefined, Value::Undefined],
        },
    );
    vm.host_roots.push(o);
    h.wrappers.insert(id, o);
    Value::Obj(o)
}

fn wrap_opt(vm: &mut Vm, h: &mut DomHost, id: Option<NodeId>) -> Value {
    match id {
        Some(i) => wrap(vm, h, i),
        None => Value::Null,
    }
}

fn host_tag(vm: &Vm, v: &Value) -> Option<(u32, u64, ObjRef)> {
    match v {
        Value::Obj(o) => match &vm.heap.get(*o).kind {
            Kind::Host { tag, data, .. } => Some((*tag, *data, *o)),
            _ => None,
        },
        _ => None,
    }
}

fn node_arg(vm: &mut Vm, h: &DomHost, v: &Value, what: &str) -> Result<NodeId, Abrupt> {
    match host_tag(vm, v) {
        Some((TAG_NODE, d, _)) if h.doc.node(unpack(d)).is_some() => Ok(unpack(d)),
        _ => Err(type_error(
            vm,
            format!("{what}: parameter is not of type 'Node'"),
        )),
    }
}

fn this_node(vm: &mut Vm, h: &DomHost, t: &Value) -> Result<NodeId, Abrupt> {
    node_arg(vm, h, t, "Illegal invocation")
}

fn str_arg(vm: &mut Vm, v: &Value) -> Result<String, Abrupt> {
    Ok(rust_string(&vm.to_string(v)?))
}

fn array_of(vm: &mut Vm, items: Vec<Value>) -> Value {
    Value::Obj(vm.new_array(items))
}

fn element_children(d: &Document, id: NodeId) -> Vec<NodeId> {
    d.node(id)
        .map(|n| {
            n.children
                .iter()
                .copied()
                .filter(|c| d.name(*c).is_some())
                .collect()
        })
        .unwrap_or_default()
}

fn siblings(d: &Document, id: NodeId) -> (Option<NodeId>, Option<NodeId>) {
    let Some(p) = d.node(id).and_then(|n| n.parent) else {
        return (None, None);
    };
    let kids = &d.node(p).unwrap().children;
    let i = kids.iter().position(|c| *c == id).unwrap();
    (
        if i > 0 { Some(kids[i - 1]) } else { None },
        kids.get(i + 1).copied(),
    )
}

fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some(f) if f.is_alphabetic() || f == '_' || f == ':')
        && c.all(|x| x.is_alphanumeric() || matches!(x, '-' | '_' | '.' | ':'))
}

// ---------- accessor/method installation ----------

fn getter(vm: &mut Vm, proto: ObjRef, name: &'static str, f: NativeFn) {
    let g = vm.native(name, f, 0, false);
    vm.define_accessor(proto, key(name), Value::Obj(g), true, CONFIGURABLE);
}
fn accessor(vm: &mut Vm, proto: ObjRef, name: &'static str, g: NativeFn, s: NativeFn) {
    getter(vm, proto, name, g);
    let sf = vm.native(name, s, 1, false);
    vm.define_accessor(proto, key(name), Value::Obj(sf), false, CONFIGURABLE);
}

fn illegal_ctor(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    Err(type_error(vm, "Illegal constructor"))
}

fn interface(vm: &mut Vm, name: &'static str, proto: ObjRef, ctor: NativeFn) -> ObjRef {
    let c = vm.native(name, ctor, 0, true);
    vm.heap
        .get_mut(c)
        .props
        .set(key("prototype"), Value::Obj(proto), 0);
    vm.heap
        .get_mut(proto)
        .props
        .set(key("constructor"), Value::Obj(c), HIDDEN);
    let g = vm.global;
    vm.heap
        .get_mut(g)
        .props
        .set(key(name), Value::Obj(c), HIDDEN);
    c
}

// ---------- Node ----------

fn install_node(vm: &mut Vm, p: ObjRef) {
    getter(vm, p, "nodeType", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            Ok(Value::Num(match &h.doc.node(id).unwrap().data {
                NodeData::Element { .. } => 1.0,
                NodeData::Text(_) => 3.0,
                NodeData::ProcessingInstruction { .. } => 7.0,
                NodeData::Comment(_) => 8.0,
                NodeData::Document => 9.0,
                NodeData::DocumentFragment => 11.0,
                NodeData::Doctype { .. } => 10.0,
            }))
        })
    });
    getter(vm, p, "nodeName", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            Ok(js(&match &h.doc.node(id).unwrap().data {
                NodeData::Element { name, .. } => name.to_ascii_uppercase(),
                NodeData::Text(_) => "#text".into(),
                NodeData::ProcessingInstruction { target, .. } => target.clone(),
                NodeData::Comment(_) => "#comment".into(),
                NodeData::Document => "#document".into(),
                NodeData::DocumentFragment => "#document-fragment".into(),
                NodeData::Doctype { name, .. } => name.clone(),
            }))
        })
    });
    getter(vm, p, "parentNode", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let p = h.doc.node(id).unwrap().parent;
            Ok(wrap_opt(vm, h, p))
        })
    });
    getter(vm, p, "parentElement", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let p = h
                .doc
                .node(id)
                .unwrap()
                .parent
                .filter(|p| h.doc.name(*p).is_some());
            Ok(wrap_opt(vm, h, p))
        })
    });
    // Node.ownerDocument: the Document node for every node except the document
    // itself (null there). All nodes in this engine belong to one Document.
    getter(vm, p, "ownerDocument", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            if matches!(h.doc.node(id).unwrap().data, NodeData::Document) {
                return Ok(Value::Null);
            }
            let root = h.doc.root;
            Ok(wrap(vm, h, root))
        })
    });
    getter(vm, p, "firstChild", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let c = h.doc.node(id).unwrap().children.first().copied();
            Ok(wrap_opt(vm, h, c))
        })
    });
    getter(vm, p, "lastChild", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let c = h.doc.node(id).unwrap().children.last().copied();
            Ok(wrap_opt(vm, h, c))
        })
    });
    getter(vm, p, "previousSibling", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let s = siblings(&h.doc, id).0;
            Ok(wrap_opt(vm, h, s))
        })
    });
    getter(vm, p, "nextSibling", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let s = siblings(&h.doc, id).1;
            Ok(wrap_opt(vm, h, s))
        })
    });
    // Deviation: returns a static array snapshot instead of a live NodeList.
    getter(vm, p, "childNodes", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let kids = h.doc.node(id).unwrap().children.clone();
            let items = kids.into_iter().map(|k| wrap(vm, h, k)).collect();
            Ok(array_of(vm, items))
        })
    });
    accessor(
        vm,
        p,
        "textContent",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                if matches!(
                    h.doc.node(id).unwrap().data,
                    NodeData::Document | NodeData::Doctype { .. }
                ) {
                    return Ok(Value::Null);
                }
                Ok(js(&h.doc.text_content(id)))
            })
        },
        |vm, t, a| {
            let v = match arg(a, 0) {
                Value::Null => String::new(),
                v => str_arg(vm, &v)?,
            };
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                h.doc.set_text_content(id, &v);
                Ok(Value::Undefined)
            })
        },
    );
    vm.define_native(
        p,
        "appendChild",
        |vm, t, a| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let c = node_arg(
                    vm,
                    h,
                    &arg(a, 0),
                    "Failed to execute 'appendChild' on 'Node'",
                )?;
                h.doc
                    .insert_before(id, c, None)
                    .map_err(|e| dom_err(vm, h, e))?;
                Ok(arg(a, 0))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "insertBefore",
        |vm, t, a| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let c = node_arg(
                    vm,
                    h,
                    &arg(a, 0),
                    "Failed to execute 'insertBefore' on 'Node'",
                )?;
                let r = match arg(a, 1) {
                    Value::Null | Value::Undefined => None,
                    v => Some(node_arg(
                        vm,
                        h,
                        &v,
                        "Failed to execute 'insertBefore' on 'Node'",
                    )?),
                };
                h.doc
                    .insert_before(id, c, r)
                    .map_err(|e| dom_err(vm, h, e))?;
                Ok(arg(a, 0))
            })
        },
        2,
    );
    vm.define_native(
        p,
        "removeChild",
        |vm, t, a| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let c = node_arg(
                    vm,
                    h,
                    &arg(a, 0),
                    "Failed to execute 'removeChild' on 'Node'",
                )?;
                h.doc.remove_child(id, c).map_err(|e| dom_err(vm, h, e))?;
                Ok(arg(a, 0))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "remove",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                if let Some(p) = h.doc.node(id).unwrap().parent {
                    let _ = h.doc.remove_child(p, id);
                }
                Ok(Value::Undefined)
            })
        },
        0,
    );
    vm.define_native(
        p,
        "contains",
        |vm, t, a| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(Value::Bool(match host_tag(vm, &arg(a, 0)) {
                    Some((TAG_NODE, d, _)) => h.doc.is_inclusive_ancestor(id, unpack(d)),
                    _ => false,
                }))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "hasChildNodes",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(Value::Bool(!h.doc.node(id).unwrap().children.is_empty()))
            })
        },
        0,
    );
    vm.define_native(
        p,
        "cloneNode",
        |vm, t, a| {
            let deep = vm.truthy(&arg(a, 0));
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                if matches!(h.doc.node(id).unwrap().data, NodeData::Document) {
                    return Err(dom_exception(
                        vm,
                        h,
                        "NotSupportedError",
                        "unsupported: cloning a Document",
                    ));
                }
                let c = clone_into(&mut h.doc, id, deep);
                Ok(wrap(vm, h, c))
            })
        },
        1,
    );
    for (name, f) in [
        ("data", char_data_get as NativeFn),
        ("nodeValue", char_data_get as NativeFn),
    ] {
        accessor(vm, p, name, f, |vm, t, a| {
            let v = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                h.doc.set_data(id, &v);
                Ok(Value::Undefined)
            })
        });
    }
}

fn char_data_get(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    with_host(vm, |vm, h| {
        let id = this_node(vm, h, &t)?;
        Ok(match &h.doc.node(id).unwrap().data {
            NodeData::Text(s) | NodeData::Comment(s) => js(s),
            _ => Value::Null,
        })
    })
}

fn clone_into(d: &mut Document, id: NodeId, deep: bool) -> NodeId {
    let data = d.node(id).unwrap().data.clone();
    let n = d.new_node(data);
    if deep {
        for c in d.node(id).unwrap().children.clone() {
            let cc = clone_into(d, c, true);
            d.append(n, cc);
        }
    }
    n
}

/// Copy `src` (from another document) into `dst`, returning the new node.
fn import(dst: &mut Document, src: &Document, id: NodeId) -> NodeId {
    let n = dst.new_node(src.node(id).unwrap().data.clone());
    for c in src.node(id).unwrap().children.clone() {
        let cc = import(dst, src, c);
        dst.append(n, cc);
    }
    n
}

// ---------- Element ----------

fn query(
    vm: &mut Vm,
    h: &mut DomHost,
    scope: NodeId,
    sel: &str,
    all: bool,
) -> Result<Value, Abrupt> {
    let sels = match aeris_css::parse_selector_list(sel) {
        Ok(s) => s,
        Err(aeris_css::SelectorError::Invalid) => {
            return Err(dom_exception(
                vm,
                h,
                "SyntaxError",
                &format!("'{sel}' is not a valid selector"),
            ))
        }
        Err(aeris_css::SelectorError::Unsupported(u)) => {
            return Err(type_error(vm, format!("unsupported selector feature: {u}")))
        }
    };
    let found: Vec<NodeId> = h
        .doc
        .descendants(scope)
        .into_iter()
        .filter(|n| {
            h.doc.name(*n).is_some() && sels.iter().any(|s| aeris_style::matches(&h.doc, s, *n))
        })
        .collect();
    if all {
        let items = found.into_iter().map(|n| wrap(vm, h, n)).collect();
        Ok(array_of(vm, items))
    } else {
        let f = found.first().copied();
        Ok(wrap_opt(vm, h, f))
    }
}

fn install_query_methods(vm: &mut Vm, p: ObjRef) {
    vm.define_native(
        p,
        "querySelector",
        |vm, t, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                query(vm, h, id, &s, false)
            })
        },
        1,
    );
    // Deviation: returns a static array, not a NodeList.
    vm.define_native(
        p,
        "querySelectorAll",
        |vm, t, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                query(vm, h, id, &s, true)
            })
        },
        1,
    );
    // Deviation: static arrays instead of live HTMLCollections.
    vm.define_native(
        p,
        "getElementsByTagName",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let found: Vec<NodeId> = h
                    .doc
                    .descendants(id)
                    .into_iter()
                    .filter(|x| h.doc.name(*x).is_some_and(|m| n == "*" || m == n))
                    .collect();
                let items = found.into_iter().map(|x| wrap(vm, h, x)).collect();
                Ok(array_of(vm, items))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "getElementsByClassName",
        |vm, t, a| {
            let want: Vec<String> = str_arg(vm, &arg(a, 0))?
                .split_ascii_whitespace()
                .map(String::from)
                .collect();
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let found: Vec<NodeId> = h
                    .doc
                    .descendants(id)
                    .into_iter()
                    .filter(|x| {
                        let cls: Vec<&str> = h
                            .doc
                            .attr(*x, "class")
                            .map(|c| c.split_ascii_whitespace().collect())
                            .unwrap_or_default();
                        !want.is_empty() && want.iter().all(|w| cls.contains(&w.as_str()))
                    })
                    .collect();
                let items = found.into_iter().map(|x| wrap(vm, h, x)).collect();
                Ok(array_of(vm, items))
            })
        },
        1,
    );
    getter(vm, p, "children", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let items = element_children(&h.doc, id)
                .into_iter()
                .map(|x| wrap(vm, h, x))
                .collect();
            Ok(array_of(vm, items))
        })
    });
    getter(vm, p, "firstElementChild", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let c = element_children(&h.doc, id).first().copied();
            Ok(wrap_opt(vm, h, c))
        })
    });
    getter(vm, p, "lastElementChild", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let c = element_children(&h.doc, id).last().copied();
            Ok(wrap_opt(vm, h, c))
        })
    });
}

fn attr_accessor(vm: &mut Vm, p: ObjRef, prop: &'static str) {
    // `id` and `className` reflect the id and class content attributes.
    accessor(
        vm,
        p,
        prop,
        |vm, t, _| {
            let attr = if vm.native_name == "id" {
                "id"
            } else {
                "class"
            };
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(js(h.doc.attr(id, attr).unwrap_or("")))
            })
        },
        |vm, t, a| {
            let attr = if vm.native_name == "id" {
                "id"
            } else {
                "class"
            };
            let v = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                h.doc.set_attr(id, attr, &v);
                Ok(Value::Undefined)
            })
        },
    );
}

fn install_element(vm: &mut Vm, p: ObjRef) {
    getter(vm, p, "tagName", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            Ok(js(&h.doc.name(id).unwrap_or("").to_ascii_uppercase()))
        })
    });
    getter(vm, p, "localName", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            Ok(js(h.doc.name(id).unwrap_or("")))
        })
    });
    attr_accessor(vm, p, "id");
    attr_accessor(vm, p, "className");
    vm.define_native(
        p,
        "getAttribute",
        |vm, t, a| {
            let k = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(h.doc.attr(id, &k).map(js).unwrap_or(Value::Null))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "hasAttribute",
        |vm, t, a| {
            let k = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(Value::Bool(h.doc.attr(id, &k).is_some()))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "setAttribute",
        |vm, t, a| {
            let k = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            let v = str_arg(vm, &arg(a, 1))?;
            with_host(vm, |vm, h| {
                if !valid_name(&k) {
                    return Err(dom_exception(
                        vm,
                        h,
                        "InvalidCharacterError",
                        "The attribute name is not valid.",
                    ));
                }
                let id = this_node(vm, h, &t)?;
                h.doc.set_attr(id, &k, &v);
                Ok(Value::Undefined)
            })
        },
        2,
    );
    vm.define_native(
        p,
        "removeAttribute",
        |vm, t, a| {
            let k = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                h.doc.remove_attr(id, &k);
                Ok(Value::Undefined)
            })
        },
        1,
    );
    vm.define_native(
        p,
        "toggleAttribute",
        |vm, t, a| {
            let k = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            let force = arg(a, 1);
            with_host(vm, |vm, h| {
                if !valid_name(&k) {
                    return Err(dom_exception(
                        vm,
                        h,
                        "InvalidCharacterError",
                        "The attribute name is not valid.",
                    ));
                }
                let id = this_node(vm, h, &t)?;
                let present = h.doc.attr(id, &k).is_some();
                let want = match force {
                    Value::Undefined => !present,
                    v => vm.truthy(&v),
                };
                if want {
                    h.doc.set_attr(id, &k, "");
                } else {
                    h.doc.remove_attr(id, &k);
                }
                Ok(Value::Bool(want))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "matches",
        |vm, t, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let sels = aeris_css::parse_selector_list(&s).map_err(|_| {
                    type_error(vm, format!("unsupported or invalid selector '{s}'"))
                })?;
                Ok(Value::Bool(
                    sels.iter().any(|x| aeris_style::matches(&h.doc, x, id)),
                ))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "closest",
        |vm, t, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let mut cur = Some(this_node(vm, h, &t)?);
                let sels = aeris_css::parse_selector_list(&s).map_err(|_| {
                    type_error(vm, format!("unsupported or invalid selector '{s}'"))
                })?;
                while let Some(id) = cur {
                    if h.doc.name(id).is_some()
                        && sels.iter().any(|x| aeris_style::matches(&h.doc, x, id))
                    {
                        return Ok(wrap(vm, h, id));
                    }
                    cur = h.doc.node(id).and_then(|n| n.parent);
                }
                Ok(Value::Null)
            })
        },
        1,
    );
    accessor(
        vm,
        p,
        "innerHTML",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(js(&h.doc.inner_html(id)))
            })
        },
        |vm, t, a| {
            let markup = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                // Deviation: fragment parsed as body content regardless of the context element.
                let frag = match aeris_dom::parse(
                    &format!("<body>{markup}"),
                    aeris_html::Limits::default(),
                ) {
                    Ok(f) => f,
                    Err(e) => {
                        return Err(type_error(
                            vm,
                            format!("unsupported markup in innerHTML: {e:?}"),
                        ))
                    }
                };
                let fb = frag.find_first("body").unwrap();
                h.doc.set_text_content(id, "");
                for c in frag.node(fb).unwrap().children.clone() {
                    let n = import(&mut h.doc, &frag, c);
                    let _ = h.doc.insert_before(id, n, None);
                }
                Ok(Value::Undefined)
            })
        },
    );
    getter(vm, p, "outerHTML", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let Some(parent) = h.doc.node(id).unwrap().parent else {
                return Ok(js(""));
            };
            // Serialize via a temporary single-child view: walk the parent's serialization of id.
            let mut tmp = Document::new();
            let n = import(&mut tmp, &h.doc, id);
            let r = tmp.root;
            tmp.append(r, n);
            let _ = parent;
            Ok(js(&tmp.inner_html(r)))
        })
    });
    getter(vm, p, "style", |vm, t, _| {
        let Some((TAG_NODE, d, o)) = host_tag(vm, &t) else {
            return Err(type_error(vm, "Illegal invocation"));
        };
        if let Kind::Host { slots, .. } = &vm.heap.get(o).kind {
            if let v @ Value::Obj(_) = &slots[SLOT_STYLE] {
                return Ok(v.clone());
            }
        }
        let proto = with_host(vm, |_, h| Ok(h.protos.style))?;
        let s = vm.alloc(
            Some(proto),
            Kind::Host {
                tag: TAG_STYLE,
                data: d,
                slots: vec![],
            },
        );
        if let Kind::Host { slots, .. } = &mut vm.heap.get_mut(o).kind {
            slots[SLOT_STYLE] = Value::Obj(s);
        }
        Ok(Value::Obj(s))
    });
    getter(vm, p, "classList", |vm, t, _| {
        let Some((TAG_NODE, d, o)) = host_tag(vm, &t) else {
            return Err(type_error(vm, "Illegal invocation"));
        };
        if let Kind::Host { slots, .. } = &vm.heap.get(o).kind {
            if let v @ Value::Obj(_) = &slots[SLOT_CLASSLIST] {
                return Ok(v.clone());
            }
        }
        let proto = with_host(vm, |_, h| Ok(h.protos.classlist))?;
        let s = vm.alloc(
            Some(proto),
            Kind::Host {
                tag: TAG_CLASSLIST,
                data: d,
                slots: vec![],
            },
        );
        if let Kind::Host { slots, .. } = &mut vm.heap.get_mut(o).kind {
            slots[SLOT_CLASSLIST] = Value::Obj(s);
        }
        Ok(Value::Obj(s))
    });
    getter(vm, p, "dataset", |vm, t, _| {
        let Some((TAG_NODE, _, o)) = host_tag(vm, &t) else {
            return Err(type_error(vm, "Illegal invocation"));
        };
        if let Kind::Host { slots, .. } = &vm.heap.get(o).kind {
            if let v @ Value::Obj(_) = slots.get(SLOT_DATASET).cloned().unwrap_or(Value::Undefined)
            {
                return Ok(v);
            }
        }
        let po = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
        let base = vm.temp_roots.len();
        vm.temp_roots.push(Value::Obj(po));
        let handler = dataset_handler(vm, Value::Obj(o))?;
        vm.temp_roots.push(Value::Obj(handler));
        let proxy = vm.alloc(
            None,
            Kind::Proxy {
                target: Some(po),
                handler: Some(handler),
                call: false,
                ctor: false,
            },
        );
        let slots = slots_mut(vm, o);
        while slots.len() <= SLOT_DATASET {
            slots.push(Value::Undefined);
        }
        slots[SLOT_DATASET] = Value::Obj(proxy);
        vm.temp_roots.truncate(base);
        Ok(Value::Obj(proxy))
    });
    install_query_methods(vm, p);
}

// ---------- dataset (live view over data-* attributes) ----------

fn dataset_handler(vm: &mut Vm, element: Value) -> Result<ObjRef, Abrupt> {
    fn mk(vm: &mut Vm, element: &Value, name: &'static str, f: NativeFn) -> ObjRef {
        let o = vm.alloc(
            Some(vm.intr.function_proto),
            Kind::NativeClosure {
                f,
                name,
                slots: vec![element.clone()],
            },
        );
        vm.heap
            .get_mut(o)
            .props
            .set(key("length"), Value::Num(0.0), CONFIGURABLE);
        vm.heap
            .get_mut(o)
            .props
            .set(key("name"), js(name), CONFIGURABLE);
        o
    }
    let base_roots = vm.temp_roots.len();
    let get = mk(vm, &element, "get", ds_get);
    vm.temp_roots.push(Value::Obj(get));
    let set = mk(vm, &element, "set", ds_set);
    vm.temp_roots.push(Value::Obj(set));
    let del = mk(vm, &element, "deleteProperty", ds_delete);
    vm.temp_roots.push(Value::Obj(del));
    let has = mk(vm, &element, "has", ds_has);
    vm.temp_roots.push(Value::Obj(has));
    let own = mk(vm, &element, "ownKeys", ds_own_keys);
    vm.temp_roots.push(Value::Obj(own));
    let desc = mk(vm, &element, "getOwnPropertyDescriptor", ds_descriptor);
    let h = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
    vm.temp_roots.push(Value::Obj(h));
    for (k, f) in [
        ("get", get),
        ("set", set),
        ("deleteProperty", del),
        ("has", has),
        ("ownKeys", own),
        ("getOwnPropertyDescriptor", desc),
    ] {
        vm.heap
            .get_mut(h)
            .props
            .set(key(k), Value::Obj(f), DEFAULT_FLAGS);
    }
    vm.temp_roots.truncate(base_roots);
    Ok(h)
}

fn ds_element(vm: &Vm) -> Option<ObjRef> {
    match vm.native_callee.map(|c| &vm.heap.get(c).kind) {
        Some(Kind::NativeClosure { slots, .. }) => match slots.first() {
            Some(Value::Obj(o)) => Some(*o),
            _ => None,
        },
        _ => None,
    }
}

fn ds_name_to_attr(prop: &str) -> Option<String> {
    if prop.is_empty() {
        return None;
    }
    let mut out = String::from("data-");
    for c in prop.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn ds_attr_to_name(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    if rest.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut upper_next = false;
    let mut prev_dash = false;
    for c in rest.chars() {
        if c == '-' {
            if prev_dash {
                return None;
            }
            upper_next = true;
            prev_dash = true;
        } else if c.is_ascii_digit() && upper_next {
            return None;
        } else {
            if upper_next {
                out.push(c.to_ascii_uppercase());
            } else {
                out.push(c);
            }
            upper_next = false;
            prev_dash = false;
        }
    }
    if upper_next {
        return None;
    }
    Some(out)
}

fn ds_node(vm: &mut Vm, el: ObjRef) -> Result<(NodeId, ObjRef), Abrupt> {
    match host_tag(vm, &Value::Obj(el)) {
        Some((TAG_NODE, d, o)) => Ok((unpack(d), o)),
        _ => Err(type_error(vm, "Illegal invocation")),
    }
}

fn ds_get(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let prop = rust_string(&vm.to_string(&arg(a, 1))?);
    let attr = ds_name_to_attr(&prop).ok_or_else(|| type_error(vm, "Invalid dataset property"))?;
    let (id, _) = ds_node(vm, el)?;
    with_host(vm, |_, h| {
        Ok(h.doc.attr(id, &attr).map(js).unwrap_or(Value::Undefined))
    })
}

fn ds_set(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let prop = rust_string(&vm.to_string(&arg(a, 1))?);
    let attr = ds_name_to_attr(&prop).ok_or_else(|| type_error(vm, "Invalid dataset property"))?;
    let v = vm.to_string(&arg(a, 2))?;
    let (id, _) = ds_node(vm, el)?;
    with_host(vm, |_, h| {
        h.doc.set_attr(id, &attr, &rust_string(&v));
        Ok(Value::Bool(true))
    })
}

fn ds_delete(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let prop = rust_string(&vm.to_string(&arg(a, 1))?);
    let attr = ds_name_to_attr(&prop).ok_or_else(|| type_error(vm, "Invalid dataset property"))?;
    let (id, _) = ds_node(vm, el)?;
    with_host(vm, |_, h| {
        h.doc.remove_attr(id, &attr);
        Ok(Value::Bool(true))
    })
}

fn ds_has(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let prop = rust_string(&vm.to_string(&arg(a, 1))?);
    let Some(attr) = ds_name_to_attr(&prop) else {
        return Ok(Value::Bool(false));
    };
    let (id, _) = ds_node(vm, el)?;
    with_host(vm, |_, h| Ok(Value::Bool(h.doc.attr(id, &attr).is_some())))
}

fn ds_own_keys(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let (id, _) = ds_node(vm, el)?;
    let items = with_host(vm, |_, h| {
        let names: Vec<String> = h
            .doc
            .attrs(id)
            .iter()
            .filter_map(|(k, _)| ds_attr_to_name(k))
            .collect();
        Ok(names)
    })?;
    Ok(Value::Obj(
        vm.new_array(items.iter().map(|n| js(n)).collect()),
    ))
}

fn ds_descriptor(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let el = ds_element(vm).ok_or_else(|| type_error(vm, "Illegal invocation"))?;
    let prop = rust_string(&vm.to_string(&arg(a, 1))?);
    let Some(attr) = ds_name_to_attr(&prop) else {
        return Ok(Value::Undefined);
    };
    let (id, _) = ds_node(vm, el)?;
    let val = with_host(vm, |_, h| Ok(h.doc.attr(id, &attr).map(js)))?;
    match val {
        Some(v) => {
            let d = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
            vm.heap.get_mut(d).props.set(key("value"), v, DEFAULT_FLAGS);
            vm.heap
                .get_mut(d)
                .props
                .set(key("writable"), Value::Bool(true), DEFAULT_FLAGS);
            vm.heap
                .get_mut(d)
                .props
                .set(key("enumerable"), Value::Bool(true), DEFAULT_FLAGS);
            vm.heap
                .get_mut(d)
                .props
                .set(key("configurable"), Value::Bool(true), DEFAULT_FLAGS);
            Ok(Value::Obj(d))
        }
        None => Ok(Value::Undefined),
    }
}

// ---------- CSSStyleDeclaration (inline style attribute) ----------

const STYLE_PROPS: &[(&str, &str)] = &[
    ("color", "color"),
    ("backgroundColor", "background-color"),
    ("background", "background"),
    ("display", "display"),
    ("width", "width"),
    ("height", "height"),
    ("margin", "margin"),
    ("marginTop", "margin-top"),
    ("marginRight", "margin-right"),
    ("marginBottom", "margin-bottom"),
    ("marginLeft", "margin-left"),
    ("padding", "padding"),
    ("paddingTop", "padding-top"),
    ("paddingRight", "padding-right"),
    ("paddingBottom", "padding-bottom"),
    ("paddingLeft", "padding-left"),
    ("border", "border"),
    ("borderWidth", "border-width"),
    ("borderStyle", "border-style"),
    ("borderColor", "border-color"),
    ("fontSize", "font-size"),
    ("fontWeight", "font-weight"),
    ("fontStyle", "font-style"),
    ("fontFamily", "font-family"),
    ("lineHeight", "line-height"),
    ("textAlign", "text-align"),
    ("whiteSpace", "white-space"),
    ("textDecoration", "text-decoration"),
    ("visibility", "visibility"),
];

/// Split a style attribute into (name, value) pairs, respecting quotes and parentheses.
fn split_style(s: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0usize);
    let push = |part: &str, out: &mut Vec<(String, String)>| {
        if let Some((n, v)) = part.split_once(':') {
            let (n, v) = (n.trim().to_ascii_lowercase(), v.trim().to_string());
            if !n.is_empty() && !v.is_empty() {
                out.retain(|(k, _): &(String, String)| *k != n);
                out.push((n, v));
            }
        }
    };
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ';') if depth <= 0 => {
                push(&s[start..i], &mut out);
                start = i + 1;
            }
            _ => {}
        }
    }
    push(&s[start..], &mut out);
    out
}

fn join_style(p: &[(String, String)]) -> String {
    p.iter()
        .map(|(n, v)| format!("{n}: {v};"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn style_node(vm: &mut Vm, t: &Value) -> Result<NodeId, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_STYLE, d, _)) => Ok(unpack(d)),
        _ => Err(type_error(vm, "Illegal invocation")),
    }
}

fn style_get(vm: &mut Vm, t: &Value, prop: &str) -> Result<Value, Abrupt> {
    let id = style_node(vm, t)?;
    with_host(vm, |_, h| {
        let parts = split_style(h.doc.attr(id, "style").unwrap_or(""));
        Ok(js(parts
            .iter()
            .find(|(n, _)| n == prop)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")))
    })
}

fn style_set(vm: &mut Vm, t: &Value, prop: &str, v: &Value) -> Result<(), Abrupt> {
    let id = style_node(vm, t)?;
    let value = match v {
        Value::Null => String::new(),
        v => str_arg(vm, v)?.trim().to_string(),
    };
    with_host(vm, |_, h| {
        let mut parts = split_style(h.doc.attr(id, "style").unwrap_or(""));
        if value.is_empty() {
            parts.retain(|(n, _)| n != prop);
        } else {
            // Invalid values are ignored, as in browsers (syntax-level check only).
            if aeris_css::parse_declarations(&format!("{prop}: {value}")).is_empty() {
                return Ok(());
            }
            match parts.iter_mut().find(|(n, _)| n == prop) {
                Some(e) => e.1 = value,
                None => parts.push((prop.to_string(), value)),
            }
        }
        let s = join_style(&parts);
        if s.is_empty() {
            h.doc.remove_attr(id, "style");
        } else {
            h.doc.set_attr(id, "style", &s);
        }
        Ok(())
    })
}

fn css_name_of(native: &str) -> &'static str {
    STYLE_PROPS
        .iter()
        .find(|(c, _)| *c == native)
        .map(|(_, h)| *h)
        .unwrap_or("")
}

fn install_style(vm: &mut Vm, p: ObjRef) {
    for (camel, _) in STYLE_PROPS {
        accessor(
            vm,
            p,
            camel,
            |vm, t, _| {
                let prop = css_name_of(vm.native_name);
                style_get(vm, &t, prop)
            },
            |vm, t, a| {
                let prop = css_name_of(vm.native_name);
                style_set(vm, &t, prop, &arg(a, 0))?;
                Ok(Value::Undefined)
            },
        );
    }
    accessor(
        vm,
        p,
        "cssText",
        |vm, t, _| {
            let id = style_node(vm, &t)?;
            with_host(vm, |_, h| {
                Ok(js(&join_style(&split_style(
                    h.doc.attr(id, "style").unwrap_or(""),
                ))))
            })
        },
        |vm, t, a| {
            let id = style_node(vm, &t)?;
            let v = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |_, h| {
                h.doc.set_attr(id, "style", &join_style(&split_style(&v)));
                Ok(Value::Undefined)
            })
        },
    );
    vm.define_native(
        p,
        "getPropertyValue",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            style_get(vm, &t, &n)
        },
        1,
    );
    vm.define_native(
        p,
        "setProperty",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            if !matches!(arg(a, 2), Value::Undefined) {
                return Err(type_error(vm, "unsupported: setProperty priority argument"));
            }
            style_set(vm, &t, &n, &arg(a, 1))?;
            Ok(Value::Undefined)
        },
        2,
    );
    vm.define_native(
        p,
        "removeProperty",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            let old = style_get(vm, &t, &n)?;
            style_set(vm, &t, &n, &Value::Null)?;
            Ok(old)
        },
        1,
    );
}

// ---------- DOMTokenList (classList) ----------

fn classes(vm: &mut Vm, t: &Value) -> Result<(NodeId, Vec<String>), Abrupt> {
    let id = match host_tag(vm, t) {
        Some((TAG_CLASSLIST, d, _)) => unpack(d),
        _ => return Err(type_error(vm, "Illegal invocation")),
    };
    with_host(vm, |_, h| {
        Ok((
            id,
            h.doc
                .attr(id, "class")
                .unwrap_or("")
                .split_ascii_whitespace()
                .map(String::from)
                .collect(),
        ))
    })
}

fn set_classes(vm: &mut Vm, id: NodeId, c: &[String]) -> Result<(), Abrupt> {
    with_host(vm, |_, h| {
        h.doc.set_attr(id, "class", &c.join(" "));
        Ok(())
    })
}

fn install_classlist(vm: &mut Vm, p: ObjRef) {
    vm.define_native(
        p,
        "contains",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?;
            let (_, c) = classes(vm, &t)?;
            Ok(Value::Bool(c.contains(&n)))
        },
        1,
    );
    vm.define_native(
        p,
        "add",
        |vm, t, a| {
            let (id, mut c) = classes(vm, &t)?;
            for v in a {
                let n = str_arg(vm, v)?;
                if !c.contains(&n) {
                    c.push(n);
                }
            }
            set_classes(vm, id, &c)?;
            Ok(Value::Undefined)
        },
        1,
    );
    vm.define_native(
        p,
        "remove",
        |vm, t, a| {
            let (id, mut c) = classes(vm, &t)?;
            for v in a {
                let n = str_arg(vm, v)?;
                c.retain(|x| *x != n);
            }
            set_classes(vm, id, &c)?;
            Ok(Value::Undefined)
        },
        1,
    );
    vm.define_native(
        p,
        "toggle",
        |vm, t, a| {
            let n = str_arg(vm, &arg(a, 0))?;
            let (id, mut c) = classes(vm, &t)?;
            let force = match arg(a, 1) {
                Value::Undefined => None,
                v => Some(vm.truthy(&v)),
            };
            let has = c.contains(&n);
            let want = force.unwrap_or(!has);
            if want && !has {
                c.push(n);
            } else if !want {
                c.retain(|x| *x != n);
            }
            set_classes(vm, id, &c)?;
            Ok(Value::Bool(want))
        },
        1,
    );
    getter(vm, p, "length", |vm, t, _| {
        Ok(Value::Num(classes(vm, &t)?.1.len() as f64))
    });
    getter(vm, p, "value", |vm, t, _| {
        Ok(js(&classes(vm, &t)?.1.join(" ")))
    });
}

// ---------- Document ----------

fn install_document(vm: &mut Vm, p: ObjRef) {
    fn find(h: &DomHost, name: &str) -> Option<NodeId> {
        h.doc.find_first(name)
    }
    getter(vm, p, "documentElement", |vm, _, _| {
        with_host(vm, |vm, h| {
            let f = find(h, "html");
            Ok(wrap_opt(vm, h, f))
        })
    });
    getter(vm, p, "head", |vm, _, _| {
        with_host(vm, |vm, h| {
            let f = find(h, "head");
            Ok(wrap_opt(vm, h, f))
        })
    });
    getter(vm, p, "body", |vm, _, _| {
        with_host(vm, |vm, h| {
            let f = find(h, "body");
            Ok(wrap_opt(vm, h, f))
        })
    });
    accessor(
        vm,
        p,
        "title",
        |vm, _, _| {
            with_host(vm, |_, h| {
                let t = find(h, "title")
                    .map(|t| h.doc.text_content(t))
                    .unwrap_or_default();
                Ok(js(&t.split_whitespace().collect::<Vec<_>>().join(" ")))
            })
        },
        |vm, _, a| {
            let v = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |_, h| {
                let t = match find(h, "title") {
                    Some(t) => t,
                    None => {
                        let head = find(h, "head").unwrap();
                        let t = h.doc.create_element("title");
                        let _ = h.doc.insert_before(head, t, None);
                        t
                    }
                };
                h.doc.set_text_content(t, &v);
                Ok(Value::Undefined)
            })
        },
    );
    vm.define_native(
        p,
        "getElementById",
        |vm, _, a| {
            let want = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let r = h.doc.root;
                let f = h
                    .doc
                    .descendants(r)
                    .into_iter()
                    .find(|n| h.doc.attr(*n, "id") == Some(want.as_str()));
                Ok(wrap_opt(vm, h, f))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "createElement",
        |vm, _, a| {
            let n = str_arg(vm, &arg(a, 0))?.to_ascii_lowercase();
            with_host(vm, |vm, h| {
                if !valid_name(&n) {
                    return Err(dom_exception(
                        vm,
                        h,
                        "InvalidCharacterError",
                        "The tag name provided is not a valid name.",
                    ));
                }
                let e = h.doc.create_element(&n);
                Ok(wrap(vm, h, e))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "createElementNS",
        |vm, _, a| {
            let ns_arg = arg(a, 0);
            let ns = match ns_arg {
                Value::Null | Value::Undefined => None,
                v => Some(str_arg(vm, &v)?),
            };
            let n = str_arg(vm, &arg(a, 1))?;
            with_host(vm, |vm, h| {
                if !valid_name(&n) {
                    return Err(dom_exception(
                        vm,
                        h,
                        "InvalidCharacterError",
                        "The tag name provided is not a valid name.",
                    ));
                }
                let e = h.doc.create_element_ns(ns.as_deref(), &n);
                Ok(wrap(vm, h, e))
            })
        },
        2,
    );
    vm.define_native(
        p,
        "createTextNode",
        |vm, _, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let t = h.doc.new_node(NodeData::Text(s));
                Ok(wrap(vm, h, t))
            })
        },
        1,
    );
    vm.define_native(
        p,
        "createComment",
        |vm, _, a| {
            let s = str_arg(vm, &arg(a, 0))?;
            with_host(vm, |vm, h| {
                let t = h.doc.new_node(NodeData::Comment(s));
                Ok(wrap(vm, h, t))
            })
        },
        1,
    );
    install_query_methods(vm, p);
}

// ---------- Events ----------

fn listener_target(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_NODE | TAG_WINDOW, _, o)) => Ok(o),
        // WebIDL 3.7.6: an undefined/null `this` on an operation of the global object's
        // interface means the global (e.g. a bare `addEventListener(...)` call).
        _ if matches!(t, Value::Undefined | Value::Null)
            || matches!(t, Value::Obj(o) if *o == vm.global) =>
        {
            with_host(vm, |_, h| Ok(h.window_target))
        }
        _ => Err(type_error(vm, "Illegal invocation: not an EventTarget")),
    }
}

fn listener_flags(vm: &mut Vm, opt: &Value) -> Result<u32, Abrupt> {
    Ok(match opt {
        Value::Obj(_) => {
            let c = vm.get(opt, &key("capture"))?;
            let o = vm.get(opt, &key("once"))?;
            let p = vm.get(opt, &key("passive"))?;
            if vm.truthy(&p) {
                // Passive listeners only matter for scrolling/touch, which do not exist yet.
            }
            (if vm.truthy(&c) { L_CAPTURE } else { 0 }) | (if vm.truthy(&o) { L_ONCE } else { 0 })
        }
        v => {
            if vm.truthy(v) {
                L_CAPTURE
            } else {
                0
            }
        }
    })
}

fn slots_mut(vm: &mut Vm, o: ObjRef) -> &mut Vec<Value> {
    match &mut vm.heap.get_mut(o).kind {
        Kind::Host { slots, .. } => slots,
        _ => unreachable!(),
    }
}

fn install_event_target(vm: &mut Vm, p: ObjRef) {
    vm.define_native(p, "addEventListener", add_listener, 2);
    vm.define_native(p, "removeEventListener", remove_listener, 2);
    vm.define_native(p, "dispatchEvent", dispatch_event_native, 1);
}

fn add_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = listener_target(vm, &t)?;
    let ty = vm.to_string(&arg(a, 0))?;
    let cb = arg(a, 1);
    if !matches!(cb, Value::Obj(_)) {
        return Ok(Value::Undefined);
    }
    let flags = listener_flags(vm, &arg(a, 2))?;
    let slots = slots_mut(vm, o);
    while slots.len() < FIRST_LISTENER {
        slots.push(Value::Undefined);
    }
    // Duplicate (same type, callback and capture) registrations are ignored.
    let dup = slots[FIRST_LISTENER.min(slots.len())..].chunks(3).any(|c| {
        c.len() == 3
            && c[0] == Value::Str(ty.clone())
            && c[1] == cb
            && matches!(c[2], Value::Num(f) if (f as u32) & L_CAPTURE == flags & L_CAPTURE)
    });
    if dup {
        return Ok(Value::Undefined);
    }
    slots.extend([Value::Str(ty), cb, Value::Num(flags as f64)]);
    Ok(Value::Undefined)
}

fn remove_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = listener_target(vm, &t)?;
    let ty = vm.to_string(&arg(a, 0))?;
    let cb = arg(a, 1);
    let capture = listener_flags(vm, &arg(a, 2))? & L_CAPTURE;
    let slots = slots_mut(vm, o);
    while slots.len() < FIRST_LISTENER {
        slots.push(Value::Undefined);
    }
    let mut i = FIRST_LISTENER;
    while i + 2 < slots.len() {
        let f = match slots[i + 2] {
            Value::Num(n) => n as u32,
            _ => 0,
        };
        if slots[i] == Value::Str(ty.clone()) && slots[i + 1] == cb && f & L_CAPTURE == capture {
            slots.drain(i..i + 3);
            break;
        }
        i += 3;
    }
    Ok(Value::Undefined)
}

fn ev_slot(vm: &Vm, e: ObjRef, i: usize) -> Value {
    match &vm.heap.get(e).kind {
        Kind::Host { slots, .. } => slots.get(i).cloned().unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    }
}
fn ev_set(vm: &mut Vm, e: ObjRef, i: usize, v: Value) {
    slots_mut(vm, e)[i] = v;
}
fn ev_flags(vm: &Vm, e: ObjRef) -> u32 {
    match ev_slot(vm, e, EV_FLAGS) {
        Value::Num(n) => n as u32,
        _ => 0,
    }
}

fn this_event(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_EVENT, _, o)) => Ok(o),
        _ => Err(type_error(vm, "Illegal invocation: not an Event")),
    }
}

fn install_event(vm: &mut Vm, p: ObjRef) {
    for (name, slot) in [
        ("type", EV_TYPE),
        ("bubbles", EV_BUBBLES),
        ("cancelable", EV_CANCELABLE),
        ("target", EV_TARGET),
        ("currentTarget", EV_CURRENT),
        ("eventPhase", EV_PHASE),
    ] {
        let _ = slot;
        getter(vm, p, name, |vm, t, _| {
            let e = this_event(vm, &t)?;
            let i = match vm.native_name {
                "type" => EV_TYPE,
                "bubbles" => EV_BUBBLES,
                "cancelable" => EV_CANCELABLE,
                "target" => EV_TARGET,
                "currentTarget" => EV_CURRENT,
                _ => EV_PHASE,
            };
            Ok(ev_slot(vm, e, i))
        });
    }
    getter(vm, p, "defaultPrevented", |vm, t, _| {
        let e = this_event(vm, &t)?;
        Ok(Value::Bool(ev_flags(vm, e) & F_CANCELED != 0))
    });
    getter(vm, p, "timeStamp", |vm, _, _| {
        with_host(vm, |_, h| Ok(Value::Num(h.clock)))
    });
    vm.define_native(
        p,
        "preventDefault",
        |vm, t, _| {
            let e = this_event(vm, &t)?;
            if vm.truthy(&ev_slot(vm, e, EV_CANCELABLE)) {
                let f = ev_flags(vm, e) | F_CANCELED;
                ev_set(vm, e, EV_FLAGS, Value::Num(f as f64));
            }
            Ok(Value::Undefined)
        },
        0,
    );
    vm.define_native(
        p,
        "stopPropagation",
        |vm, t, _| {
            let e = this_event(vm, &t)?;
            let f = ev_flags(vm, e) | F_STOP;
            ev_set(vm, e, EV_FLAGS, Value::Num(f as f64));
            Ok(Value::Undefined)
        },
        0,
    );
    vm.define_native(
        p,
        "stopImmediatePropagation",
        |vm, t, _| {
            let e = this_event(vm, &t)?;
            let f = ev_flags(vm, e) | F_STOP | F_STOP_IMMEDIATE;
            ev_set(vm, e, EV_FLAGS, Value::Num(f as f64));
            Ok(Value::Undefined)
        },
        0,
    );
}

fn event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            "Failed to construct 'Event': Please use the 'new' operator",
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    if a.is_empty() {
        return Err(type_error(
            vm,
            "Failed to construct 'Event': 1 argument required",
        ));
    }
    let ty = vm.to_string(&a[0])?;
    let init = arg(a, 1);
    let (mut bubbles, mut cancelable) = (false, false);
    if let Value::Obj(_) = init {
        let b = vm.get(&init, &key("bubbles"))?;
        let c = vm.get(&init, &key("cancelable"))?;
        bubbles = vm.truthy(&b);
        cancelable = vm.truthy(&c);
    }
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_EVENT,
        data: 0,
        slots: vec![
            Value::Str(ty),
            Value::Bool(bubbles),
            Value::Bool(cancelable),
            Value::Null,
            Value::Null,
            Value::Num(0.0),
            Value::Num(0.0),
        ],
    };
    Ok(Value::Obj(o))
}

fn new_event(vm: &mut Vm, proto: ObjRef, ty: &str, bubbles: bool, cancelable: bool) -> ObjRef {
    vm.alloc(
        Some(proto),
        Kind::Host {
            tag: TAG_EVENT,
            data: 0,
            slots: vec![
                js(ty),
                Value::Bool(bubbles),
                Value::Bool(cancelable),
                Value::Null,
                Value::Null,
                Value::Num(0.0),
                Value::Num(0.0),
            ],
        },
    )
}

fn report(vm: &mut Vm, errors: &mut Vec<String>, e: Abrupt) {
    match e {
        Abrupt::Throw(v) => {
            let s = aeris_js::inspect(vm, &v);
            errors.push(format!("Uncaught {s}"));
        }
        Abrupt::Terminate(m) => errors.push(format!("terminated: {m}")),
    }
}

/// Dispatch (DOM 2.9, simplified: no shadow trees, no activation behavior). Listener exceptions
/// are reported and do not stop dispatch. Returns false if canceled.
fn dispatch(
    vm: &mut Vm,
    ev: ObjRef,
    target: Value,
    errors: &mut Vec<String>,
) -> Result<bool, Abrupt> {
    // Build the path: (listener holder, currentTarget value).
    let mut path: Vec<(ObjRef, Value)> = vec![];
    let ty = ev_slot(vm, ev, EV_TYPE);
    let is_load = ty == js("load");
    with_host(vm, |vm, h| {
        match host_tag(vm, &target) {
            Some((TAG_NODE, d, o)) => {
                path.push((o, Value::Obj(o)));
                let mut cur = h.doc.node(unpack(d)).and_then(|n| n.parent);
                // The document itself is "in the document" too (its events reach the window).
                let mut reached_doc = h
                    .doc
                    .node(unpack(d))
                    .is_some_and(|n| matches!(n.data, NodeData::Document));
                while let Some(p) = cur {
                    if matches!(h.doc.node(p).unwrap().data, NodeData::Document) {
                        reached_doc = true;
                    }
                    let w = wrap(vm, h, p);
                    let Value::Obj(wo) = w else { unreachable!() };
                    path.push((wo, w));
                    cur = h.doc.node(p).unwrap().parent;
                }
                // Window is part of the path for nodes in the document (except `load`).
                if reached_doc && !is_load {
                    path.push((h.window_target, Value::Obj(vm.global)));
                }
            }
            _ => path.push((h.window_target, Value::Obj(vm.global))),
        }
        Ok(())
    })?;
    ev_set(vm, ev, EV_TARGET, target.clone());
    let bubbles = vm.truthy(&ev_slot(vm, ev, EV_BUBBLES));
    let ev_v = Value::Obj(ev);
    vm.temp_roots.push(ev_v.clone());
    vm.temp_roots.push(target.clone());
    let n = path.len();
    // capture (window .. parent), target, bubble (parent .. window)
    let mut order: Vec<(usize, u8)> = (1..n).rev().map(|i| (i, 1u8)).collect();
    order.push((0, 2));
    if bubbles {
        order.extend((1..n).map(|i| (i, 3u8)));
    }
    let mut r = Ok(());
    'outer: for (i, phase) in order {
        if ev_flags(vm, ev) & F_STOP != 0 {
            break;
        }
        let (holder, current) = path[i].clone();
        ev_set(vm, ev, EV_CURRENT, current.clone());
        ev_set(vm, ev, EV_PHASE, Value::Num(phase as f64));
        // Snapshot matching listeners (listeners added during dispatch do not run).
        let snapshot: Vec<(Value, u32)> = match &vm.heap.get(holder).kind {
            Kind::Host { slots, .. } => slots[FIRST_LISTENER.min(slots.len())..]
                .chunks(3)
                .filter(|c| c.len() == 3 && c[0] == ty)
                .map(|c| {
                    (
                        c[1].clone(),
                        if let Value::Num(f) = c[2] {
                            f as u32
                        } else {
                            0
                        },
                    )
                })
                .collect(),
            _ => vec![],
        };
        for (cb, flags) in snapshot {
            let capture = flags & L_CAPTURE != 0;
            if (phase == 1 && !capture) || (phase == 3 && capture) {
                continue;
            }
            if flags & L_ONCE != 0 {
                let args = [ty.clone(), cb.clone(), Value::Bool(capture)];
                if let Err(e) = remove_listener(vm, current.clone(), &args) {
                    r = Err(e);
                    break 'outer;
                }
            }
            let res = if vm.is_callable(&cb) {
                vm.call(&cb, current.clone(), std::slice::from_ref(&ev_v))
            } else {
                match vm.get(&cb, &key("handleEvent")) {
                    Ok(f) if vm.is_callable(&f) => {
                        vm.call(&f, cb.clone(), std::slice::from_ref(&ev_v))
                    }
                    Ok(_) => Ok(Value::Undefined),
                    Err(e) => Err(e),
                }
            };
            match res {
                Ok(_) => {}
                Err(t @ Abrupt::Terminate(_)) => {
                    r = Err(t);
                    break 'outer;
                }
                Err(e) => report(vm, errors, e),
            }
            if ev_flags(vm, ev) & F_STOP_IMMEDIATE != 0 {
                break 'outer;
            }
        }
    }
    vm.temp_roots.pop();
    vm.temp_roots.pop();
    ev_set(vm, ev, EV_CURRENT, Value::Null);
    ev_set(vm, ev, EV_PHASE, Value::Num(0.0));
    r?;
    Ok(ev_flags(vm, ev) & F_CANCELED == 0)
}

fn dispatch_event_native(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let ev = match host_tag(vm, &arg(a, 0)) {
        Some((TAG_EVENT, _, o)) => o,
        _ => {
            return Err(type_error(
                vm,
                "Failed to execute 'dispatchEvent': parameter 1 is not of type 'Event'",
            ))
        }
    };
    let target = if matches!(t, Value::Obj(o) if o == vm.global) {
        t.clone()
    } else {
        Value::Obj(listener_target(vm, &t)?)
    };
    let mut errors = vec![];
    let r = dispatch(vm, ev, target, &mut errors);
    // Errors inside listeners are reported to the console error list.
    for e in errors {
        vm.output.push(format!("\u{1}{e}"));
    }
    Ok(Value::Bool(r?))
}

// ---------- timers & microtasks ----------

fn set_timer(vm: &mut Vm, a: &[Value], repeat: bool) -> Result<Value, Abrupt> {
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            "unsupported: string arguments to setTimeout/setInterval (no eval)",
        ));
    }
    let delay = match arg(a, 1) {
        Value::Undefined => 0.0,
        v => {
            let n = vm.to_number(&v)?;
            if n.is_nan() || n < 0.0 {
                0.0
            } else {
                n
            }
        }
    };
    let mut entry = vec![cb];
    entry.extend(a.iter().skip(2).cloned());
    let arr = vm.new_array(entry);
    with_host(vm, |vm, h| {
        h.next_timer += 1;
        h.seq += 1;
        let id = h.next_timer;
        vm.heap.get_mut(h.timer_store).props.set(
            key(&id.to_string()),
            Value::Obj(arr),
            DEFAULT_FLAGS,
        );
        h.timers.push(Timer {
            id,
            due: h.clock + delay,
            seq: h.seq,
            interval: if repeat { Some(delay.max(1.0)) } else { None },
        });
        Ok(Value::Num(id as f64))
    })
}

fn clear_timer(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let n = vm.to_number(&arg(a, 0))?;
    with_host(vm, |vm, h| {
        if n.is_finite() && n >= 0.0 {
            let id = n as u32;
            h.timers.retain(|t| t.id != id);
            vm.delete(h.timer_store, &key(&id.to_string()));
        }
        Ok(Value::Undefined)
    })
}

// ---------- MutationObserver ----------
//
// Records are synthesized from DOM epoch deltas: when the document epoch advances
// past an observer target's last-seen epoch, one record per observed type is queued
// (childList / attributes / characterData as requested) and delivered at the next
// microtask checkpoint. This matches the observable contract React relies on
// (callback fires with a non-empty record list after DOM changes; takeRecords
// drains synchronously; disconnect stops delivery) without per-mutation hooks in
// every DOM mutator. addedNodes/removedNodes carry the target's current element
// children snapshot diff is not tracked per-mutation; records expose the target
// and type, which is what scheduler-style consumers check.

fn mo_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            "Failed to construct 'MutationObserver': Please use the 'new' operator",
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            "Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'",
        ));
    }
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_MUTATION_OBSERVER,
        data: 0,
        slots: vec![cb],
    };
    vm.host_roots.push(o);
    with_host(vm, |_, h| {
        h.observers.push(o);
        Ok(Value::Obj(o))
    })
}

fn mo_this(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_MUTATION_OBSERVER, _, o)) => Ok(o),
        _ => Err(type_error(vm, "Illegal invocation: not a MutationObserver")),
    }
}

// ---------- matchMedia / MediaQueryList ----------

fn install_media_query_list(vm: &mut Vm, p: ObjRef) {
    getter(vm, p, "media", |vm, t, _| mql_slot(vm, &t, 0));
    getter(vm, p, "matches", |vm, t, _| mql_slot(vm, &t, 1));
    vm.define_native(p, "addEventListener", mql_add_listener, 2);
    vm.define_native(p, "removeEventListener", mql_remove_listener, 2);
    vm.define_native(p, "addListener", mql_add_listener, 1);
    vm.define_native(p, "removeListener", mql_remove_listener, 1);
    vm.define_native(p, "dispatchEvent", |_, _, _| Ok(Value::Bool(true)), 1);
}

fn mql_slot(vm: &mut Vm, t: &Value, idx: usize) -> Result<Value, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_MEDIA_QUERY_LIST, _, o)) => Ok(ev_slot(vm, o, idx)),
        _ => Err(type_error(vm, "Illegal invocation: not a MediaQueryList")),
    }
}

fn mql_this(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_MEDIA_QUERY_LIST, _, o)) => Ok(o),
        _ => Err(type_error(vm, "Illegal invocation: not a MediaQueryList")),
    }
}

fn mql_add_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = mql_this(vm, &t)?;
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Ok(Value::Undefined);
    }
    let cur = ev_slot(vm, o, 2);
    let mut items: Vec<Value> = match cur {
        Value::Obj(arr) => match &vm.heap.get(arr).kind {
            Kind::Array(v) => v.clone(),
            _ => vec![],
        },
        _ => vec![],
    };
    if !items.contains(&cb) {
        items.push(cb);
    }
    let na = vm.new_array(items);
    let slots = slots_mut(vm, o);
    while slots.len() < 3 {
        slots.push(Value::Undefined);
    }
    slots[2] = Value::Obj(na);
    Ok(Value::Undefined)
}

fn mql_remove_listener(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = mql_this(vm, &t)?;
    let cb = arg(a, 0);
    let cur = ev_slot(vm, o, 2);
    if let Value::Obj(arr) = cur {
        let mut items = match &vm.heap.get(arr).kind {
            Kind::Array(v) => v.clone(),
            _ => vec![],
        };
        items.retain(|x| *x != cb);
        slots_mut(vm, o)[2] = Value::Obj(vm.new_array(items));
    }
    Ok(Value::Undefined)
}

fn match_media(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let query = rust_string(&vm.to_string(&arg(a, 0))?);
    with_host(vm, |vm, h| {
        let (vw, vh) = h.layout.viewport();
        let matches = aeris_css::media_matches(&query, vw, vh);
        let rp = h.protos.media_query_list;
        let rec = vm.alloc(
            Some(rp),
            Kind::Host {
                tag: TAG_MEDIA_QUERY_LIST,
                data: 0,
                slots: vec![js(&query), Value::Bool(matches), Value::Undefined],
            },
        );
        vm.host_roots.push(rec);
        Ok(Value::Obj(rec))
    })
}

// ---------- ResizeObserver + requestAnimationFrame ----------

fn ro_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            "Failed to construct 'ResizeObserver': Please use the 'new' operator",
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            "Failed to construct 'ResizeObserver': parameter 1 is not of type 'Function'",
        ));
    }
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_RESIZE_OBSERVER,
        data: 0,
        slots: vec![cb, Value::Undefined],
    };
    vm.host_roots.push(o);
    with_host(vm, |_, h| {
        h.resize_observers.push(o);
        Ok(Value::Obj(o))
    })
}

fn ro_this(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_RESIZE_OBSERVER, _, o)) => Ok(o),
        _ => Err(type_error(vm, "Illegal invocation: not a ResizeObserver")),
    }
}

fn install_resize_observer(vm: &mut Vm, p: ObjRef, ep: ObjRef) {
    vm.define_native(p, "observe", ro_observe, 1);
    vm.define_native(p, "unobserve", ro_unobserve, 1);
    vm.define_native(p, "disconnect", ro_disconnect, 0);
    getter(vm, ep, "target", |vm, t, _| match host_tag(vm, &t) {
        Some((TAG_RO_ENTRY, _, o)) => Ok(ev_slot(vm, o, 0)),
        _ => Err(type_error(
            vm,
            "Illegal invocation: not a ResizeObserverEntry",
        )),
    });
    getter(vm, ep, "contentRect", |vm, t, _| match host_tag(vm, &t) {
        Some((TAG_RO_ENTRY, _, o)) => Ok(ev_slot(vm, o, 1)),
        _ => Err(type_error(
            vm,
            "Illegal invocation: not a ResizeObserverEntry",
        )),
    });
    getter(vm, ep, "contentBoxSize", |vm, t, _| {
        match host_tag(vm, &t) {
            Some((TAG_RO_ENTRY, _, o)) => Ok(ev_slot(vm, o, 2)),
            _ => Err(type_error(
                vm,
                "Illegal invocation: not a ResizeObserverEntry",
            )),
        }
    });
    getter(vm, ep, "borderBoxSize", |vm, t, _| match host_tag(vm, &t) {
        Some((TAG_RO_ENTRY, _, o)) => Ok(ev_slot(vm, o, 3)),
        _ => Err(type_error(
            vm,
            "Illegal invocation: not a ResizeObserverEntry",
        )),
    });
    getter(
        vm,
        ep,
        "devicePixelContentBoxSize",
        |vm, t, _| match host_tag(vm, &t) {
            Some((TAG_RO_ENTRY, _, o)) => Ok(ev_slot(vm, o, 3)),
            _ => Err(type_error(
                vm,
                "Illegal invocation: not a ResizeObserverEntry",
            )),
        },
    );
}

fn ro_size_obj(vm: &mut Vm, proto: ObjRef, w: f32, h: f32) -> Value {
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    vm.heap
        .get_mut(o)
        .props
        .set(key("inlineSize"), Value::Num(w as f64), DEFAULT_FLAGS);
    vm.heap
        .get_mut(o)
        .props
        .set(key("blockSize"), Value::Num(h as f64), DEFAULT_FLAGS);
    Value::Obj(o)
}

fn ro_observe(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = ro_this(vm, &t)?;
    let target = arg(a, 0);
    with_host(vm, |vm, h| {
        let id = node_arg(vm, h, &target, "observe")?;
        let _ = id;
        // slots[1] = rooted array of target values, slots[2] = last sizes "w,h;w,h"
        let cur = ev_slot(vm, o, 1);
        let mut items: Vec<Value> = match cur {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        if !items.contains(&target) {
            let base_roots = vm.temp_roots.len();
            vm.temp_roots.push(target.clone());
            items.push(target.clone());
            let na = vm.new_array(items.clone());
            vm.temp_roots.push(Value::Obj(na));
            // slots[2] = array parallel to targets of "w,h" last-delivered sizes,
            // "" = never delivered (initial callback pending).
            let pending: Vec<Value> = items.iter().map(|_| js("")).collect();
            let pa = vm.new_array(pending);
            vm.temp_roots.push(Value::Obj(pa));
            let sl = slots_mut(vm, o);
            while sl.len() < 3 {
                sl.push(Value::Undefined);
            }
            sl[1] = Value::Obj(na);
            sl[2] = Value::Obj(pa);
            vm.temp_roots.truncate(base_roots);
        }
        Ok(Value::Undefined)
    })
}

fn ro_unobserve(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = ro_this(vm, &t)?;
    let target = arg(a, 0);
    let cur = ev_slot(vm, o, 1);
    let mut items: Vec<Value> = match cur {
        Value::Obj(arr) => match &vm.heap.get(arr).kind {
            Kind::Array(v) => v.clone(),
            _ => vec![],
        },
        _ => vec![],
    };
    items.retain(|x| *x != target);
    let na = vm.new_array(items);
    let slots = slots_mut(vm, o);
    slots[1] = Value::Obj(na);
    Ok(Value::Undefined)
}

fn ro_disconnect(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = ro_this(vm, &t)?;
    with_host(vm, |_, h| {
        h.resize_observers.retain(|x| *x != o);
        Ok(Value::Undefined)
    })?;
    let slots = slots_mut(vm, o);
    slots[1] = Value::Undefined;
    Ok(Value::Undefined)
}

/// Deliver due ResizeObserver callbacks. Returns true if any callback ran.
fn deliver_resize_observers(vm: &mut Vm, errors: &mut Vec<String>) -> Result<bool, Abrupt> {
    let observers = with_host(vm, |_, h| Ok(h.resize_observers.clone()))?;
    let mut delivered = false;
    for o in observers {
        let targets: Vec<Value> = match ev_slot(vm, o, 1) {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        if targets.is_empty() {
            continue;
        }
        // slots[2]: array of last-delivered "w,h" per target ("" = pending).
        let last: Vec<String> = match ev_slot(vm, o, 2) {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v
                    .iter()
                    .map(|x| match x {
                        Value::Str(s) => rust_string(s),
                        _ => String::new(),
                    })
                    .collect(),
                _ => vec![],
            },
            Value::Str(s) => vec![rust_string(&s)],
            _ => vec![],
        };
        let base_roots = vm.temp_roots.len();
        vm.temp_roots.extend(targets.iter().cloned());
        let (entries, new_sizes) = with_host(vm, |vm, h| {
            let rp = h.protos.ro_entry;
            let size_proto = h.protos.resize_observer;
            let mut entries: Vec<Value> = vec![];
            let mut parts: Vec<String> = vec![];
            for (i, t) in targets.iter().enumerate() {
                let id = node_arg(vm, h, t, "observe").unwrap_or(h.doc.root);
                let boxes = h.layout.boxes(&h.doc, id);
                // Content box = border box minus borders (approx: border box for
                // borderless elements, which is what framework probes measure).
                let (bx, by, bw, bh, bt, br, bb, bl) = match boxes.first() {
                    Some(b) => (
                        b.border[0],
                        b.border[1],
                        b.border[2],
                        b.border[3],
                        b.border_widths[0],
                        b.border_widths[1],
                        b.border_widths[2],
                        b.border_widths[3],
                    ),
                    None => (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                };
                let cw = (bw - bl - br).max(0.0);
                let ch = (bh - bt - bb).max(0.0);
                let cur = format!("{cw},{ch}");
                parts.push(cur.clone());
                let prev_i = last.get(i).cloned().unwrap_or_default();
                if cur == prev_i && !prev_i.is_empty() {
                    continue;
                }
                let rect = ro_rect_obj(vm, h.protos.dom_rect, bx + bl, by + bt, cw, ch);
                let cbs = ro_size_obj(vm, size_proto, cw, ch);
                let bbs = ro_size_obj(vm, size_proto, bw, bh);
                let cbs_arr = vm.new_array(vec![cbs]);
                let bbs_arr = vm.new_array(vec![bbs]);
                let rec = vm.alloc(
                    Some(rp),
                    Kind::Host {
                        tag: TAG_RO_ENTRY,
                        data: 0,
                        slots: vec![t.clone(), rect, Value::Obj(cbs_arr), Value::Obj(bbs_arr)],
                    },
                );
                vm.temp_roots.push(Value::Obj(rec));
                entries.push(Value::Obj(rec));
            }
            Ok((entries, parts))
        })?;
        vm.temp_roots.truncate(base_roots);
        if entries.is_empty() {
            continue;
        }
        let pa = vm.new_array(new_sizes.iter().map(|x| js(x)).collect());
        slots_mut(vm, o)[2] = Value::Obj(pa);
        let cb = ev_slot(vm, o, 0);
        let arr = vm.new_array(entries);
        match aeris_js::builtins_array::rooted(
            vm,
            &[Value::Obj(arr), cb.clone(), Value::Obj(o)],
            |vm| vm.call(&cb, Value::Obj(o), &[Value::Obj(arr), Value::Obj(o)]),
        ) {
            Ok(_) => delivered = true,
            Err(e) => report(vm, errors, e),
        }
    }
    Ok(delivered)
}

fn ro_rect_obj(vm: &mut Vm, proto: ObjRef, x: f32, y: f32, w: f32, h: f32) -> Value {
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    for (k, v) in [
        ("x", x),
        ("y", y),
        ("width", w),
        ("height", h),
        ("top", y),
        ("right", x + w),
        ("bottom", y + h),
        ("left", x),
    ] {
        vm.heap
            .get_mut(o)
            .props
            .set(key(k), Value::Num(v as f64), DEFAULT_FLAGS);
    }
    Value::Obj(o)
}

fn request_animation_frame(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            "Failed to execute 'requestAnimationFrame': parameter 1 is not of type 'Function'",
        ));
    }
    with_host(vm, |vm, h| {
        h.next_raf += 1;
        let id = h.next_raf;
        vm.heap
            .get_mut(h.raf_store)
            .props
            .set(key(&id.to_string()), cb, DEFAULT_FLAGS);
        h.raf_pending.push(id);
        Ok(Value::Num(id as f64))
    })
}

fn cancel_animation_frame(vm: &mut Vm, _t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let n = vm.to_number(&arg(a, 0))?;
    let id = n as u32;
    with_host(vm, |vm, h| {
        h.raf_pending.retain(|i| *i != id);
        vm.delete(h.raf_store, &key(&id.to_string()));
        Ok(Value::Undefined)
    })
}

/// Run one animation frame: rAF callbacks (timestamp = virtual clock), then
/// ResizeObserver delivery. Returns true if any callback ran.
fn run_animation_frame(vm: &mut Vm, errors: &mut Vec<String>) -> Result<bool, Abrupt> {
    let (cbs, _clock) = with_host(vm, |vm, h| {
        let ids: Vec<u32> = std::mem::take(&mut h.raf_pending);
        let store = Value::Obj(h.raf_store);
        let mut v: Vec<Value> = vec![];
        for id in &ids {
            let cb = vm.get(&store, &key(&id.to_string()))?;
            vm.delete(h.raf_store, &key(&id.to_string()));
            v.push(cb);
        }
        Ok((v, h.clock))
    })?;
    let mut ran = false;
    for cb in cbs {
        let ts = with_host(vm, |_, h| Ok(h.clock))?;
        match aeris_js::builtins_array::rooted(vm, std::slice::from_ref(&cb), |vm| {
            vm.call(&cb, Value::Undefined, &[Value::Num(ts)])
        }) {
            Ok(_) => ran = true,
            Err(e) => report(vm, errors, e),
        }
    }
    if deliver_resize_observers(vm, errors)? {
        ran = true;
    }
    if deliver_intersections(vm, errors)? {
        ran = true;
    }
    Ok(ran)
}

// ---------- IntersectionObserver ----------

fn io_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    if !vm.constructing {
        return Err(type_error(
            vm,
            "Failed to construct 'IntersectionObserver': Please use the 'new' operator",
        ));
    }
    let Value::Obj(o) = t else { unreachable!() };
    let cb = arg(a, 0);
    if !vm.is_callable(&cb) {
        return Err(type_error(
            vm,
            "Failed to construct 'IntersectionObserver': parameter 1 is not of type 'Function'",
        ));
    }
    vm.heap.get_mut(o).kind = Kind::Host {
        tag: TAG_INTERSECTION_OBSERVER,
        data: 0,
        slots: vec![
            cb,
            Value::Undefined,
            Value::Undefined,
            Value::Undefined,
            Value::Undefined,
        ],
    };
    vm.host_roots.push(o);
    with_host(vm, |_, h| {
        h.intersection_observers.push(o);
        Ok(Value::Obj(o))
    })
}

fn io_this(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_INTERSECTION_OBSERVER, _, o)) => Ok(o),
        _ => Err(type_error(
            vm,
            "Illegal invocation: not an IntersectionObserver",
        )),
    }
}

fn io_take_records(vm: &mut Vm, _t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    Ok(Value::Obj(vm.new_array(vec![])))
}

fn install_intersection_observer(vm: &mut Vm, p: ObjRef, ep: ObjRef) {
    vm.define_native(p, "observe", io_observe, 1);
    vm.define_native(p, "unobserve", io_unobserve, 1);
    vm.define_native(p, "disconnect", io_disconnect, 0);
    vm.define_native(p, "takeRecords", io_take_records, 0);
    getter(vm, p, "root", io_root);
    getter(vm, p, "rootMargin", io_margin);
    getter(vm, p, "thresholds", io_thresholds);
    // Entry getters (free functions; slots: 0 target,1 isIntersecting,2 ratio,
    // 3 boundingClientRect,4 intersectionRect,5 rootBounds,6 time).
    getter(vm, ep, "target", ie_target);
    getter(vm, ep, "isIntersecting", ie_is_intersecting);
    getter(vm, ep, "intersectionRatio", ie_ratio);
    getter(vm, ep, "boundingClientRect", ie_bounding);
    getter(vm, ep, "intersectionRect", ie_intersection);
    getter(vm, ep, "rootBounds", ie_root_bounds);
    getter(vm, ep, "time", ie_time);
}

fn ie_slot(vm: &mut Vm, t: &Value, idx: usize) -> Result<Value, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_INTERSECTION_ENTRY, _, o)) => Ok(ev_slot(vm, o, idx)),
        _ => Err(type_error(
            vm,
            "Illegal invocation: not an IntersectionObserverEntry",
        )),
    }
}
fn ie_target(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 0)
}
fn ie_is_intersecting(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 1)
}
fn ie_ratio(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 2)
}
fn ie_bounding(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 3)
}
fn ie_intersection(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 4)
}
fn ie_root_bounds(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 5)
}
fn ie_time(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    ie_slot(vm, &t, 6)
}

fn io_root(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    Ok(ev_slot(vm, o, 2))
}
fn io_margin(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    let v = ev_slot(vm, o, 3);
    Ok(if matches!(v, Value::Undefined) {
        js("0px")
    } else {
        v
    })
}
fn io_thresholds(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    let v = ev_slot(vm, o, 4);
    Ok(match v {
        Value::Obj(a) => Value::Obj(a),
        _ => Value::Obj(vm.new_array(vec![Value::Num(0.0)])),
    })
}

fn io_observe(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    let target = arg(a, 0);
    with_host(vm, |vm, h| {
        let id = node_arg(vm, h, &target, "observe")?;
        let _ = id;
        let cur = ev_slot(vm, o, 1);
        let mut items: Vec<Value> = match cur {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        if !items.contains(&target) {
            items.push(target.clone());
            let na = vm.new_array(items);
            let slots = slots_mut(vm, o);
            while slots.len() < 2 {
                slots.push(Value::Undefined);
            }
            slots[1] = Value::Obj(na);
        }
        Ok(Value::Undefined)
    })
}

fn io_unobserve(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    let target = arg(a, 0);
    let cur = ev_slot(vm, o, 1);
    let mut items: Vec<Value> = match cur {
        Value::Obj(arr) => match &vm.heap.get(arr).kind {
            Kind::Array(v) => v.clone(),
            _ => vec![],
        },
        _ => vec![],
    };
    items.retain(|x| *x != target);
    let na = vm.new_array(items);
    slots_mut(vm, o)[1] = Value::Obj(na);
    Ok(Value::Undefined)
}

fn io_disconnect(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = io_this(vm, &t)?;
    with_host(vm, |_, h| {
        h.intersection_observers.retain(|x| *x != o);
        Ok(Value::Undefined)
    })?;
    slots_mut(vm, o)[1] = Value::Undefined;
    Ok(Value::Undefined)
}

fn io_rect_obj(vm: &mut Vm, proto: ObjRef, x: f32, y: f32, w: f32, h: f32) -> Value {
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    for (k, v) in [
        ("x", x),
        ("y", y),
        ("width", w),
        ("height", h),
        ("top", y),
        ("right", x + w),
        ("bottom", y + h),
        ("left", x),
    ] {
        vm.heap
            .get_mut(o)
            .props
            .set(key(k), Value::Num(v as f64), DEFAULT_FLAGS);
    }
    Value::Obj(o)
}

/// Deliver IntersectionObserver entries: every observed target reports once per
/// delivery cycle with its current intersection against the viewport (root=null;
/// a non-null root uses that element's border box as the root rectangle).
fn deliver_intersections(vm: &mut Vm, errors: &mut Vec<String>) -> Result<bool, Abrupt> {
    // slots[5] = rooted array parallel to targets[1] of last-delivered
    // "isIntersecting:ratioBucket" strings; only changes (and first sight) deliver.
    #[allow(unreachable_code)]
    return deliver_intersections_inner(vm, errors);
    #[allow(unreachable_code)]
    Ok(false)
}

fn deliver_intersections_inner(vm: &mut Vm, errors: &mut Vec<String>) -> Result<bool, Abrupt> {
    let observers = with_host(vm, |_, h| Ok(h.intersection_observers.clone()))?;
    let mut delivered = false;
    for o in observers {
        let targets: Vec<Value> = match ev_slot(vm, o, 1) {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        if targets.is_empty() {
            continue;
        }
        // thresholds from slots[4] (array of numbers, default [0]).
        let thresholds: Vec<f64> = match ev_slot(vm, o, 4) {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v
                    .iter()
                    .filter_map(|x| match x {
                        Value::Num(n) => Some(*n),
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            },
            _ => vec![],
        };
        let thresholds: Vec<f64> = if thresholds.is_empty() {
            vec![0.0]
        } else {
            thresholds
        };
        // slots[5]: array parallel to targets of last delivered bucket strings
        // "isIntersecting|bucketIndex"; absent = never delivered (initial pending).
        let last: Vec<String> = match ev_slot(vm, o, 5) {
            Value::Obj(arr) => match &vm.heap.get(arr).kind {
                Kind::Array(v) => v
                    .iter()
                    .map(|x| match x {
                        Value::Str(s) => rust_string(s),
                        _ => String::new(),
                    })
                    .collect(),
                _ => vec![],
            },
            _ => vec![],
        };
        let base_roots = vm.temp_roots.len();
        vm.temp_roots.extend(targets.iter().cloned());
        let (entries, buckets) = with_host(vm, |vm, h| {
            let (vw, vh) = h.layout.viewport();
            let root_rect = (0.0f32, 0.0f32, vw, vh);
            let ep = h.protos.intersection_entry;
            let rect_proto = h.protos.dom_rect;
            let mut out: Vec<Value> = vec![];
            let mut buckets: Vec<String> = Vec::with_capacity(targets.len());
            for (i, t) in targets.iter().enumerate() {
                let id = node_arg(vm, h, t, "observe").unwrap_or(h.doc.root);
                let boxes = h.layout.boxes(&h.doc, id);
                let (bx, by, bw, bh) = match boxes.first() {
                    Some(b) => (b.border[0], b.border[1], b.border[2], b.border[3]),
                    None => (0.0, 0.0, 0.0, 0.0),
                };
                let ix0 = bx.max(root_rect.0);
                let iy0 = by.max(root_rect.1);
                let ix1 = (bx + bw).min(root_rect.0 + root_rect.2);
                let iy1 = (by + bh).min(root_rect.1 + root_rect.3);
                let iw = (ix1 - ix0).max(0.0);
                let ih = (iy1 - iy0).max(0.0);
                let area = bw * bh;
                let ratio = if area > 0.0 {
                    (iw * ih / area).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let is_int = iw > 0.0 && ih > 0.0;
                let bucket = thresholds.iter().filter(|&&th| ratio as f64 >= th).count();
                let state = format!("{is_int}|{bucket}");
                buckets.push(state.clone());
                let prev_i = last.get(i).cloned().unwrap_or_default();
                if state == prev_i && !prev_i.is_empty() {
                    continue;
                }
                let bounding = io_rect_obj(vm, rect_proto, bx, by, bw, bh);
                let inter = io_rect_obj(vm, rect_proto, ix0, iy0, iw, ih);
                let rootb = io_rect_obj(
                    vm,
                    rect_proto,
                    root_rect.0,
                    root_rect.1,
                    root_rect.2,
                    root_rect.3,
                );
                let rec = vm.alloc(
                    Some(ep),
                    Kind::Host {
                        tag: TAG_INTERSECTION_ENTRY,
                        data: 0,
                        slots: vec![
                            t.clone(),
                            Value::Bool(is_int),
                            Value::Num(ratio as f64),
                            bounding,
                            inter,
                            rootb,
                            Value::Num(h.clock),
                        ],
                    },
                );
                vm.temp_roots.push(Value::Obj(rec));
                out.push(Value::Obj(rec));
            }
            Ok((out, buckets))
        })?;
        vm.temp_roots.truncate(base_roots);
        if entries.is_empty() {
            continue;
        }
        let pa = vm.new_array(buckets.iter().map(|x| js(x)).collect());
        let slots = slots_mut(vm, o);
        while slots.len() < 6 {
            slots.push(Value::Undefined);
        }
        slots[5] = Value::Obj(pa);
        let cb = ev_slot(vm, o, 0);
        let arr = vm.new_array(entries);
        match aeris_js::builtins_array::rooted(
            vm,
            &[Value::Obj(arr), cb.clone(), Value::Obj(o)],
            |vm| vm.call(&cb, Value::Obj(o), &[Value::Obj(arr), Value::Obj(o)]),
        ) {
            Ok(_) => delivered = true,
            Err(e) => report(vm, errors, e),
        }
    }
    Ok(delivered)
}

fn install_mutation_observer(vm: &mut Vm, p: ObjRef, rp: ObjRef) {
    vm.define_native(p, "observe", mo_observe, 2);
    vm.define_native(p, "disconnect", mo_disconnect, 0);
    vm.define_native(p, "takeRecords", mo_take_records, 0);
    for (name, slot) in [
        ("type", 0usize),
        ("target", 1),
        ("addedNodes", 2),
        ("removedNodes", 3),
        ("previousSibling", 4),
        ("nextSibling", 5),
        ("attributeName", 6),
        ("oldValue", 7),
    ] {
        let _ = slot;
        let _ = name;
    }
    // MutationRecord getters read host slots by index (see mr_* below).
    getter(vm, rp, "type", mr_type);
    getter(vm, rp, "target", mr_target);
    getter(vm, rp, "addedNodes", mr_added);
    getter(vm, rp, "removedNodes", mr_removed);
    getter(vm, rp, "previousSibling", mr_prev);
    getter(vm, rp, "nextSibling", mr_next);
    getter(vm, rp, "attributeName", mr_attr_name);
    getter(vm, rp, "oldValue", mr_old_value);
}

fn mr_slot(vm: &mut Vm, t: &Value, idx: usize) -> Result<Value, Abrupt> {
    match host_tag(vm, t) {
        Some((TAG_MUTATION_RECORD, _, o)) => Ok(ev_slot(vm, o, idx)),
        _ => Err(type_error(vm, "Illegal invocation: not a MutationRecord")),
    }
}
fn mr_type(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 0)
}
fn mr_target(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 1)
}
fn mr_added(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 2)
}
fn mr_removed(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 3)
}
fn mr_prev(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 4)
}
fn mr_next(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 5)
}
fn mr_attr_name(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 6)
}
fn mr_old_value(vm: &mut Vm, t: Value, _: &[Value]) -> Result<Value, Abrupt> {
    mr_slot(vm, &t, 7)
}

fn mo_observe(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let o = mo_this(vm, &t)?;
    let _ = o;
    let target = arg(a, 0);
    let opts = arg(a, 1);
    with_host(vm, |vm, h| {
        let id = node_arg(vm, h, &target, "observe")?;
        let (mut child_list, mut attrs, mut char_data, mut subtree) = (false, false, false, false);
        let mut attr_filter: Vec<String> = vec![];
        if let Value::Obj(_) = opts {
            let flag = |vm: &mut Vm, n: &str| -> Result<bool, Abrupt> {
                let v = vm.get(&opts, &key(n))?;
                Ok(vm.truthy(&v))
            };
            child_list = flag(vm, "childList")?;
            subtree = flag(vm, "subtree")?;
            char_data = flag(vm, "characterData")?;
            attrs = flag(vm, "attributes")?;
            let f = vm.get(&opts, &key("attributeFilter"))?;
            if let Value::Obj(arr) = f {
                if let Kind::Array(items) = &vm.heap.get(arr).kind {
                    for it in items.clone() {
                        attr_filter.push(rust_string(&vm.to_string(&it)?));
                    }
                }
            }
        }
        if !child_list && !attrs && !char_data {
            return Err(type_error(
                vm,
                "Failed to execute 'observe' on 'MutationObserver': An observe() call must include either 'attributes', 'characterData', or 'childList' in its options.",
            ));
        }
        if !attrs && !attr_filter.is_empty() {
            return Err(type_error(
                vm,
                "Failed to execute 'observe' on 'MutationObserver': The 'attributeFilter' option requires 'attributes' to be present.",
            ));
        }
        h.observers.retain(|x| *x != o);
        h.observers.push(o);
        let epoch = h.doc.epoch;
        // Store targets in the observer host slots[1] as a rooted array of
        // [nodeValue, epochNum, childList, attrs0.. , subtree, charData].
        let entry = vm.new_array(vec![
            target.clone(),
            Value::Num(epoch as f64),
            Value::Bool(child_list),
            Value::Bool(attrs),
            Value::Bool(subtree),
            Value::Bool(char_data),
        ]);
        let base_roots = vm.temp_roots.len();
        vm.temp_roots.push(Value::Obj(entry));
        let _ = attr_filter;
        let existing = ev_slot(vm, o, 1);
        let mut items: Vec<Value> = match existing {
            Value::Obj(a) => match &vm.heap.get(a).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        items.push(Value::Obj(entry));
        let arr = vm.new_array(items);
        vm.temp_roots.truncate(base_roots);
        let cur = slots_mut(vm, o);
        while cur.len() < 2 {
            cur.push(Value::Undefined);
        }
        cur[1] = Value::Obj(arr);
        let _ = id;
        Ok(Value::Undefined)
    })
}

fn mo_disconnect(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = mo_this(vm, &t)?;
    with_host(vm, |_, h| {
        h.observers.retain(|x| *x != o);
        Ok(Value::Undefined)
    })?;
    let slots = slots_mut(vm, o);
    while slots.len() < 2 {
        slots.push(Value::Undefined);
    }
    slots[1] = Value::Undefined;
    Ok(Value::Undefined)
}

fn mo_take_records(vm: &mut Vm, t: Value, _a: &[Value]) -> Result<Value, Abrupt> {
    let o = mo_this(vm, &t)?;
    let queued = {
        let arr = ev_slot(vm, o, 2);
        let items = match arr {
            Value::Obj(a) => match &vm.heap.get(a).kind {
                Kind::Array(v) => v.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        slots_mut(vm, o)[2] = Value::Undefined;
        items
    };
    // Also collect any epoch-delta records that are due but not yet delivered.
    let due = collect_mo_records(vm, o)?;
    let mut all = queued;
    all.extend(due);
    Ok(Value::Obj(vm.new_array(all)))
}

fn collect_mo_records(vm: &mut Vm, o: ObjRef) -> Result<Vec<Value>, Abrupt> {
    with_host(vm, |vm, h| {
        let epoch = h.doc.epoch;
        let targets: Vec<(NodeId, bool, bool, bool, u64, Value)> = {
            let slots = match &vm.heap.get(o).kind {
                Kind::Host { slots, .. } => slots.clone(),
                _ => return Ok(vec![]),
            };
            let mut out = vec![];
            if let Some(Value::Obj(arr)) = slots.get(1) {
                if let Kind::Array(items) = &vm.heap.get(*arr).kind {
                    for tv in items {
                        if let Value::Obj(eo) = tv {
                            if let Kind::Array(e) = &vm.heap.get(*eo).kind {
                                let nodev = e.first().cloned().unwrap_or(Value::Undefined);
                                let nid = match host_tag(vm, &nodev) {
                                    Some((_, d, _)) => unpack(d),
                                    _ => continue,
                                };
                                let num = |i: usize| match e.get(i) {
                                    Some(Value::Num(n)) => *n as u64,
                                    _ => 0,
                                };
                                let b = |i: usize| matches!(e.get(i), Some(Value::Bool(true)));
                                out.push((nid, b(2), b(3), b(5), num(1), nodev));
                            }
                        }
                    }
                }
            }
            out
        };
        if targets.is_empty() {
            return Ok(vec![]);
        }
        let rp = h.protos.mutation_record;
        let mut records: Vec<Value> = vec![];
        for (nid, child_list, attrs, char_data, last_epoch, nodev) in targets {
            if epoch <= last_epoch {
                continue;
            }
            // Update the stored epoch for this target.
            update_mo_epoch(vm, o, nid, epoch);
            let mk = |ty: &str, vm: &mut Vm| -> Value {
                let empty1 = vm.new_array(vec![]);
                let empty2 = vm.new_array(vec![]);
                let rec = vm.alloc(
                    Some(rp),
                    Kind::Host {
                        tag: TAG_MUTATION_RECORD,
                        data: 0,
                        slots: vec![
                            js(ty),
                            nodev.clone(),
                            Value::Obj(empty1),
                            Value::Obj(empty2),
                            Value::Null,
                            Value::Null,
                            Value::Null,
                            Value::Null,
                        ],
                    },
                );
                Value::Obj(rec)
            };
            if child_list {
                let r = mk("childList", vm);
                vm.temp_roots.push(r.clone());
                records.push(r);
            }
            if attrs {
                let r = mk("attributes", vm);
                vm.temp_roots.push(r.clone());
                records.push(r);
            }
            if char_data {
                let r = mk("characterData", vm);
                vm.temp_roots.push(r.clone());
                records.push(r);
            }
            let _ = nid;
        }
        Ok(records)
    })
}

fn update_mo_epoch(vm: &mut Vm, o: ObjRef, nid: NodeId, epoch: u64) {
    let slots = match &vm.heap.get(o).kind {
        Kind::Host { slots, .. } => slots.clone(),
        _ => return,
    };
    if let Some(Value::Obj(arr)) = slots.get(1) {
        if let Kind::Array(items) = &vm.heap.get(*arr).kind {
            for tv in items.clone() {
                if let Value::Obj(eo) = tv {
                    let hit = match &vm.heap.get(eo).kind {
                        Kind::Array(e) => match e.first() {
                            Some(v) => {
                                matches!(host_tag(vm, v), Some((_, d, _)) if unpack(d) == nid)
                            }
                            _ => false,
                        },
                        _ => false,
                    };
                    if hit {
                        if let Kind::Array(e) = &mut vm.heap.get_mut(eo).kind {
                            if e.len() > 1 {
                                e[1] = Value::Num(epoch as f64);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Deliver queued MutationObserver records (called from run_microtasks).
fn deliver_mutations(vm: &mut Vm, errors: &mut Vec<String>) -> Result<bool, Abrupt> {
    let observers = with_host(vm, |_, h| Ok(h.observers.clone()))?;
    let mut delivered = false;
    for o in observers {
        let records = collect_mo_records(vm, o)?;
        // Drain previously queued.
        let mut all = records;
        {
            let arr = ev_slot(vm, o, 2);
            if let Value::Obj(a) = arr {
                if let Kind::Array(v) = &vm.heap.get(a).kind {
                    all.extend(v.clone());
                }
            }
            let slots = slots_mut(vm, o);
            while slots.len() < 3 {
                slots.push(Value::Undefined);
            }
            slots[2] = Value::Undefined;
        }
        if all.is_empty() {
            continue;
        }
        let cb = ev_slot(vm, o, 0);
        let arr = vm.new_array(all);
        match aeris_js::builtins_array::rooted(
            vm,
            &[Value::Obj(arr), cb.clone(), Value::Obj(o)],
            |vm| vm.call(&cb, Value::Obj(o), &[Value::Obj(arr), Value::Obj(o)]),
        ) {
            Ok(_) => delivered = true,
            Err(e) => report(vm, errors, e),
        }
    }
    Ok(delivered)
}

/// Perform a microtask checkpoint: promise jobs and queueMicrotask callbacks share the
/// engine's FIFO job queue.
fn run_microtasks(vm: &mut Vm, errors: &mut Vec<String>) -> Result<(), Abrupt> {
    // MutationObserver delivery is a microtask checkpoint step (DOM "notify
    // mutation observers" runs at each checkpoint, interleaved with jobs).
    loop {
        match aeris_js::builtins_promise::run_jobs(vm) {
            Ok(()) => {}
            Err(t @ Abrupt::Terminate(_)) => return Err(t),
            Err(e) => report(vm, errors, e),
        }
        if !deliver_mutations(vm, errors)? {
            break;
        }
    }
    // ResizeObserver + animation frame callbacks run after the microtask queue
    // drains (rendering steps), bounded so a self-rescheduling rAF cannot spin
    // forever inside one checkpoint: at most 16 frames per checkpoint.
    for _ in 0..16 {
        if !run_animation_frame(vm, errors)? {
            break;
        }
        match aeris_js::builtins_promise::run_jobs(vm) {
            Ok(()) => {}
            Err(t @ Abrupt::Terminate(_)) => return Err(t),
            Err(e) => report(vm, errors, e),
        }
    }
    Ok(())
}

fn run_event_loop(vm: &mut Vm, errors: &mut Vec<String>) -> Result<(), Abrupt> {
    let mut ran = 0;
    loop {
        run_microtasks(vm, errors)?;
        let next = with_host(vm, |_, h| {
            let i = h
                .timers
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.due.total_cmp(&b.1.due).then(a.1.seq.cmp(&b.1.seq)))
                .map(|(i, _)| i);
            Ok(i.map(|i| (i, h.timers[i].id, h.timers[i].due, h.timers[i].interval)))
        })?;
        let Some((i, id, due, interval)) = next else {
            return Ok(());
        };
        ran += 1;
        if ran > MAX_TASKS || due > MAX_VIRTUAL_MS {
            with_host(vm, |_, h| {
                h.unsupported
                    .push("timers beyond the task/virtual-time budget were not run".into());
                Ok(())
            })?;
            return Ok(());
        }
        let entry = with_host(vm, |vm, h| {
            h.clock = due;
            match interval {
                Some(iv) => {
                    h.seq += 1;
                    h.timers[i].due = due + iv;
                    h.timers[i].seq = h.seq;
                }
                None => {
                    h.timers.remove(i);
                }
            }
            let store = Value::Obj(h.timer_store);
            let e = vm.get(&store, &key(&id.to_string()))?;
            if interval.is_none() {
                vm.delete(h.timer_store, &key(&id.to_string()));
            }
            Ok(e)
        })?;
        let Value::Obj(arr) = entry else { continue };
        let items = match &vm.heap.get(arr).kind {
            Kind::Array(v) => v.clone(),
            _ => continue,
        };
        vm.temp_roots.push(Value::Obj(arr));
        let r = vm.call(&items[0], Value::Undefined, &items[1..]);
        vm.temp_roots.pop();
        match r {
            Ok(_) => {}
            Err(t @ Abrupt::Terminate(_)) => return Err(t),
            Err(e) => report(vm, errors, e),
        }
    }
}

// ---------- realm setup ----------

fn install(
    vm: &mut Vm,
    doc: Document,
    layout: Box<dyn LayoutQueries>,
    url: &str,
    loader: Box<dyn PageLoader>,
) {
    let op = vm.intr.object_proto;
    let ep = vm.intr.error_proto;
    let et = vm.alloc(Some(op), Kind::Ordinary);
    let node = vm.alloc(Some(et), Kind::Ordinary);
    let element = vm.alloc(Some(node), Kind::Ordinary);
    let char_data = vm.alloc(Some(node), Kind::Ordinary);
    let text = vm.alloc(Some(char_data), Kind::Ordinary);
    let comment = vm.alloc(Some(char_data), Kind::Ordinary);
    let document = vm.alloc(Some(node), Kind::Ordinary);
    let event = vm.alloc(Some(op), Kind::Ordinary);
    let style = vm.alloc(Some(op), Kind::Ordinary);
    let classlist = vm.alloc(Some(op), Kind::Ordinary);
    let dom_exception = vm.alloc(Some(ep), Kind::Ordinary);
    let ui_event = vm.alloc(Some(event), Kind::Ordinary);
    let mouse_event = vm.alloc(Some(ui_event), Kind::Ordinary);
    let keyboard_event = vm.alloc(Some(ui_event), Kind::Ordinary);
    let focus_event = vm.alloc(Some(ui_event), Kind::Ordinary);
    let input_event = vm.alloc(Some(ui_event), Kind::Ordinary);
    let pointer_event = vm.alloc(Some(mouse_event), Kind::Ordinary);
    let wheel_event = vm.alloc(Some(mouse_event), Kind::Ordinary);
    let touch_event = vm.alloc(Some(ui_event), Kind::Ordinary);
    let clipboard_event = vm.alloc(Some(event), Kind::Ordinary);
    let drag_event = vm.alloc(Some(mouse_event), Kind::Ordinary);
    let computed_style = vm.alloc(Some(op), Kind::Ordinary);
    let dom_rect = vm.alloc(Some(op), Kind::Ordinary);
    let mutation_observer = vm.alloc(Some(op), Kind::Ordinary);
    let mutation_record = vm.alloc(Some(op), Kind::Ordinary);
    let media_query_list = vm.alloc(Some(op), Kind::Ordinary);
    let resize_observer = vm.alloc(Some(op), Kind::Ordinary);
    let ro_entry = vm.alloc(Some(op), Kind::Ordinary);
    let intersection_observer = vm.alloc(Some(op), Kind::Ordinary);
    let intersection_entry = vm.alloc(Some(op), Kind::Ordinary);
    for p in [
        ui_event,
        mouse_event,
        keyboard_event,
        focus_event,
        input_event,
        pointer_event,
        wheel_event,
        touch_event,
        clipboard_event,
        drag_event,
        computed_style,
        dom_rect,
        et,
        node,
        element,
        char_data,
        text,
        comment,
        document,
        event,
        style,
        classlist,
        dom_exception,
        mutation_observer,
        mutation_record,
        media_query_list,
        resize_observer,
        ro_entry,
        intersection_observer,
        intersection_entry,
    ] {
        vm.host_roots.push(p);
    }
    install_event_target(vm, et);
    install_node(vm, node);
    install_element(vm, element);
    install_document(vm, document);
    install_event(vm, event);
    install_style(vm, style);
    install_classlist(vm, classlist);
    cssom::install_element_cssom(vm, element);
    cssom::install_document_cssom(vm, document);
    cssom::install_ui_events(vm, mouse_event, keyboard_event, dom_rect);
    cssom::install_ui_event_family(
        vm,
        ui_event,
        focus_event,
        input_event,
        pointer_event,
        wheel_event,
        touch_event,
        clipboard_event,
        drag_event,
    );
    cssom::install_window_cssom(vm, computed_style);
    location::install_location(vm, document);
    forms::install_forms(vm, element, document);
    fetch::install_fetch(vm);
    storage::install_storage(vm);
    storage::install_cookie(vm, document);
    interface(vm, "EventTarget", et, illegal_ctor);
    let nc = interface(vm, "Node", node, illegal_ctor);
    for (n, v) in [
        ("ELEMENT_NODE", 1.0),
        ("TEXT_NODE", 3.0),
        ("COMMENT_NODE", 8.0),
        ("DOCUMENT_NODE", 9.0),
    ] {
        vm.heap.get_mut(nc).props.set(key(n), Value::Num(v), 0);
    }
    interface(vm, "Element", element, illegal_ctor);
    // Deviation: HTMLElement and the per-tag HTML*Element interfaces are aliases
    // of Element (no per-element interfaces yet). Frameworks probe these types
    // (e.g. `el instanceof window.HTMLIFrameElement`); aliasing keeps those
    // checks false for non-matching elements only insofar as every element is
    // an "instance" — acceptable until per-tag interfaces exist. Iframe
    // *content* itself remains unsupported (noted as such by the loader).
    let g = vm.global;
    let ec = vm.heap.get(g).props.get(&key("Element")).cloned().unwrap();
    for alias in [
        "HTMLElement",
        "HTMLIFrameElement",
        "HTMLDivElement",
        "HTMLSpanElement",
        "HTMLAnchorElement",
        "HTMLParagraphElement",
        "HTMLHeadingElement",
        "HTMLLIElement",
        "HTMLUListElement",
        "HTMLOListElement",
        "HTMLButtonElement",
        "HTMLInputElement",
        "HTMLTextAreaElement",
        "HTMLSelectElement",
        "HTMLOptionElement",
        "HTMLLabelElement",
        "HTMLFormElement",
        "HTMLImageElement",
        "HTMLSourceElement",
        "HTMLTableElement",
        "HTMLTableRowElement",
        "HTMLTableCellElement",
        "HTMLTableSectionElement",
        "HTMLBodyElement",
        "HTMLHeadElement",
        "HTMLHtmlElement",
        "HTMLTitleElement",
        "HTMLMetaElement",
        "HTMLLinkElement",
        "HTMLScriptElement",
        "HTMLStyleElement",
        "HTMLUnknownElement",
        "SVGElement",
        "SVGSVGElement",
    ] {
        vm.heap.get_mut(g).props.set(key(alias), ec.clone(), HIDDEN);
    }
    interface(vm, "CharacterData", char_data, illegal_ctor);
    interface(vm, "Text", text, illegal_ctor);
    interface(vm, "Comment", comment, illegal_ctor);
    interface(vm, "Document", document, illegal_ctor);
    interface(vm, "Event", event, event_ctor);
    interface(vm, "CSSStyleDeclaration", style, illegal_ctor);
    interface(vm, "DOMTokenList", classlist, illegal_ctor);
    interface(vm, "DOMException", dom_exception, illegal_ctor);
    install_mutation_observer(vm, mutation_observer, mutation_record);
    interface(vm, "MutationObserver", mutation_observer, mo_ctor);
    interface(vm, "MutationRecord", mutation_record, illegal_ctor);
    install_media_query_list(vm, media_query_list);
    interface(vm, "MediaQueryList", media_query_list, illegal_ctor);
    install_resize_observer(vm, resize_observer, ro_entry);
    interface(vm, "ResizeObserver", resize_observer, ro_ctor);
    interface(vm, "ResizeObserverEntry", ro_entry, illegal_ctor);
    install_intersection_observer(vm, intersection_observer, intersection_entry);
    interface(vm, "IntersectionObserver", intersection_observer, io_ctor);
    interface(
        vm,
        "IntersectionObserverEntry",
        intersection_entry,
        illegal_ctor,
    );
    interface(vm, "ResizeObserverSize", resize_observer, illegal_ctor);
    vm.heap
        .get_mut(dom_exception)
        .props
        .set(key("name"), js("DOMException"), HIDDEN);

    let window_target = vm.alloc(
        Some(op),
        Kind::Host {
            tag: TAG_WINDOW,
            data: 0,
            slots: vec![Value::Undefined, Value::Undefined, Value::Undefined],
        },
    );
    let timer_store = vm.new_object();
    let raf_store = vm.new_object();
    vm.host_roots
        .extend([window_target, timer_store, raf_store]);
    for (name, f) in [
        ("addEventListener", add_listener as NativeFn),
        ("removeEventListener", remove_listener as NativeFn),
        ("dispatchEvent", dispatch_event_native as NativeFn),
    ] {
        vm.define_native(g, name, f, 2);
    }
    vm.define_native(g, "setTimeout", |vm, _, a| set_timer(vm, a, false), 2);
    vm.define_native(g, "setInterval", |vm, _, a| set_timer(vm, a, true), 2);
    vm.define_native(g, "clearTimeout", clear_timer, 1);
    vm.define_native(g, "clearInterval", clear_timer, 1);
    vm.define_native(
        g,
        "queueMicrotask",
        |vm, _, a| {
            let cb = arg(a, 0);
            if !vm.is_callable(&cb) {
                return Err(type_error(
                    vm,
                    "Failed to execute 'queueMicrotask': parameter 1 is not of type 'Function'",
                ));
            }
            vm.jobs.push_back(aeris_js::vm::Job::Callback(cb));
            Ok(Value::Undefined)
        },
        1,
    );
    vm.define_native(g, "matchMedia", match_media, 1);
    vm.define_native(g, "requestAnimationFrame", request_animation_frame, 1);
    vm.define_native(g, "cancelAnimationFrame", cancel_animation_frame, 1);
    vm.heap
        .get_mut(g)
        .props
        .set(key("window"), Value::Obj(g), 0);
    vm.heap
        .get_mut(g)
        .props
        .set(key("self"), Value::Obj(g), HIDDEN);

    let protos = Protos {
        node,
        element,
        text,
        comment,
        document,
        event,
        style,
        classlist,
        dom_exception,
        mouse_event,
        keyboard_event,
        computed_style,
        dom_rect,
        mutation_record,
        media_query_list,
        resize_observer,
        ro_entry,
        intersection_entry,
    };
    let mut host = DomHost {
        doc,
        wrappers: HashMap::new(),
        protos,
        window_target,
        timer_store,

        timers: vec![],
        next_timer: 0,
        seq: 0,
        clock: 0.0,
        unsupported: vec![],
        observers: vec![],
        resize_observers: vec![],
        intersection_observers: vec![],
        raf_store,
        raf_pending: vec![],
        next_raf: 0,
        layout,
        url: url.to_string(),
        navigation: None,
        navigation_body: None,
        sc: ScrollState::default(),
        loader,
        local: None,
        session: vec![],
    };
    let root = host.doc.root;
    let dw = wrap(vm, &mut host, root);
    vm.heap.get_mut(g).props.set(key("document"), dw, 0);
    vm.host = Some(Box::new(host));
}

fn take_console(vm: &mut Vm, run: &mut ScriptRun) {
    for line in std::mem::take(&mut vm.output) {
        // Lines marked with \u{1} are listener errors reported from dispatchEvent.
        match line.strip_prefix('\u{1}') {
            Some(e) => run.errors.push(e.to_string()),
            None => run.console.push(line),
        }
    }
}

/// Execute the document's inline classic scripts in tree order, fire DOMContentLoaded and load,
/// then run timers in virtual time. Returns the mutated document. No layout is available to
/// scripts (geometry queries return empty boxes; getComputedStyle throws NotSupportedError).
pub fn run_page_scripts(doc: Document, limits: aeris_js::Limits) -> (Document, ScriptRun) {
    let (page, run) = Page::load(
        doc,
        limits,
        Box::new(NoLayout),
        Box::new(NoScripts),
        "about:blank",
    );
    (page.into_document(), run)
}

/// A `fetch()` response as delivered by the embedder (already policy- and CORS-filtered).
#[derive(Debug, Clone, PartialEq)]
pub struct FetchResponse {
    pub url: String,
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub redirected: bool,
    /// "basic" (same-origin) or "cors".
    pub kind: &'static str,
}

/// Network access for a page, provided by the embedder (which applies its network policy).
pub trait PageLoader {
    /// Classic external scripts (`<script src>`); `src` is the attribute value. An empty
    /// error means "no network available" (reported as unsupported).
    fn fetch_script(&mut self, src: &str) -> Result<String, String>;
    /// `fetch()`: absolute URL, a validated method, and an optional body with its
    /// Content-Type (never for GET/HEAD).
    fn fetch(
        &mut self,
        url: &str,
        method: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<FetchResponse, String> {
        let _ = (url, method, body);
        Err("network access is not available".into())
    }
    /// The origin's localStorage contents; None if storage is unavailable (SecurityError).
    fn local_storage(&mut self) -> Option<Vec<(String, String)>> {
        None
    }
    /// Write-through of setItem/removeItem (value None). Err("quota") if over quota.
    fn local_storage_set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        let _ = (key, value);
        Err("unavailable".into())
    }
    fn local_storage_clear(&mut self) {}
    /// `document.cookie` getter (non-HttpOnly cookies for the document URL).
    fn document_cookie(&mut self) -> String {
        String::new()
    }
    /// `document.cookie` setter.
    fn set_document_cookie(&mut self, value: &str) {
        let _ = value;
    }
    /// Module loading for `<script type=module>` and `import()` (None: unsupported).
    fn module_host(&mut self) -> Option<Box<dyn aeris_js::modules::ModuleHost>> {
        None
    }
}

/// No network: external scripts are reported unsupported and `fetch()` rejects.
pub struct NoScripts;
impl PageLoader for NoScripts {
    fn fetch_script(&mut self, _: &str) -> Result<String, String> {
        Err(String::new())
    }
}

/// A loaded document with its script realm, kept alive for input events.
///
/// Deviations (documented): scripts run after parsing completes rather than parser-blocking;
/// `document.write` is unsupported; dynamically inserted scripts do not execute; timers run to
/// completion in virtual time (bounded) after load and after each input event.
pub struct Page {
    /// None when the document has no scripts (no realm is created).
    vm: Option<Vm>,
    doc: Option<Document>,
    /// Layout and scroll state of a page without a realm (with a realm they live in the
    /// realm's host).
    layout: Option<Box<dyn LayoutQueries>>,
    sc: ScrollState,
}

fn note(run: &mut ScriptRun, s: &str) {
    if !run.unsupported.iter().any(|u| u == s) {
        run.unsupported.push(s.to_string());
    }
}

impl Page {
    pub fn load(
        doc: Document,
        limits: aeris_js::Limits,
        layout: Box<dyn LayoutQueries>,
        loader: Box<dyn PageLoader>,
        url: &str,
    ) -> (Page, ScriptRun) {
        let mut run = ScriptRun::default();
        let scripts: Vec<NodeId> = doc
            .descendants(doc.root)
            .into_iter()
            .filter(|n| doc.name(*n) == Some("script"))
            .collect();
        if scripts.is_empty() {
            return (
                Page {
                    vm: None,
                    doc: Some(doc),
                    layout: Some(layout),
                    sc: ScrollState::default(),
                },
                run,
            );
        }
        let mut vm = Vm::new(limits);
        install(&mut vm, doc, layout, url, loader);
        let mut terminated = false;
        // Module scripts are deferred: they run after the classic scripts, in order.
        let mut module_scripts: Vec<(Option<String>, String)> = vec![];
        for s in scripts {
            let (src, ty, text) = with_host(&mut vm, |_, h| {
                Ok((
                    h.doc.attr(s, "src").map(String::from),
                    h.doc.attr(s, "type").map(|t| t.trim().to_ascii_lowercase()),
                    h.doc.text_content(s),
                ))
            })
            .unwrap();
            match ty.as_deref() {
                None
                | Some("")
                | Some("text/javascript")
                | Some("application/javascript")
                | Some("text/ecmascript") => {}
                Some("module") => {
                    module_scripts.push((src.clone(), text.clone()));
                    continue;
                }
                Some(_) => continue, // data block, not executed (correct per HTML)
            }
            let text = match src {
                None => text,
                Some(src) => {
                    match with_host(&mut vm, |_, h| Ok(h.loader.fetch_script(&src))).unwrap() {
                        Ok(t) => t,
                        Err(e) if e.is_empty() => {
                            note(&mut run, "external scripts (no network)");
                            continue;
                        }
                        Err(e) => {
                            // HTML fires `error` at the script element; we report it instead.
                            run.errors.push(format!("Failed to load script {src}: {e}"));
                            continue;
                        }
                    }
                }
            };
            match aeris_js::eval_in(&mut vm, &text) {
                aeris_js::Outcome::Normal => {}
                aeris_js::Outcome::Threw(e) => run.errors.push(format!("Uncaught {e}")),
                aeris_js::Outcome::SyntaxError(e) => {
                    run.errors.push(format!("Uncaught SyntaxError: {e}"))
                }
                aeris_js::Outcome::Unsupported(u) => note(&mut run, &format!("JavaScript: {u}")),
                aeris_js::Outcome::Terminated(m) => {
                    run.errors.push(format!("terminated: {m}"));
                    terminated = true;
                }
            }
            take_console(&mut vm, &mut run);
            if terminated {
                break;
            }
            if let Err(e) = run_microtasks(&mut vm, &mut run.errors) {
                report(&mut vm, &mut run.errors, e);
                terminated = true;
                break;
            }
        }
        if !terminated && !module_scripts.is_empty() {
            let mh = with_host(&mut vm, |_, h| Ok(h.loader.module_host())).unwrap();
            match mh {
                None => note(&mut run, "module scripts"),
                Some(mh) => {
                    vm.module_host = Some(mh);
                    vm.module_base = url.to_string();
                    for (i, (src, text)) in module_scripts.into_iter().enumerate() {
                        let target = match &src {
                            Some(s) => match url::Url::parse(url).and_then(|b| b.join(s.trim())) {
                                Ok(u) => (u.to_string(), None),
                                Err(e) => {
                                    run.errors
                                        .push(format!("Failed to load module script {s}: {e}"));
                                    continue;
                                }
                            },
                            None => (format!("{url}#module-{i}"), Some(text)),
                        };
                        match aeris_js::modules::run_module(&mut vm, &target.0, target.1) {
                            Ok(_) => {}
                            Err(Abrupt::Throw(Value::Str(s)))
                                if rust_string(&s).starts_with("%unsupported%") =>
                            {
                                note(
                                    &mut run,
                                    &format!(
                                        "JavaScript: {}",
                                        &rust_string(&s)["%unsupported%".len()..]
                                    ),
                                );
                            }
                            Err(Abrupt::Throw(v)) => {
                                let s = aeris_js::inspect(&mut vm, &v);
                                run.errors.push(format!("Uncaught {s}"));
                            }
                            Err(Abrupt::Terminate(m)) => {
                                run.errors.push(format!("terminated: {m}"));
                                terminated = true;
                                break;
                            }
                        }
                        take_console(&mut vm, &mut run);
                        if let Err(e) = run_microtasks(&mut vm, &mut run.errors) {
                            report(&mut vm, &mut run.errors, e);
                            terminated = true;
                            break;
                        }
                    }
                }
            }
        }
        if !terminated {
            let ev_proto = with_host(&mut vm, |_, h| Ok(h.protos.event)).unwrap();
            let doc_w = vm
                .get(&Value::Obj(vm.global), &key("document"))
                .unwrap_or(Value::Undefined);
            let dcl = new_event(&mut vm, ev_proto, "DOMContentLoaded", true, false);
            let mut errors = vec![];
            let r = dispatch(&mut vm, dcl, doc_w, &mut errors)
                .and_then(|_| run_microtasks(&mut vm, &mut errors))
                .and_then(|_| {
                    let load = new_event(&mut vm, ev_proto, "load", false, false);
                    let g = Value::Obj(vm.global);
                    dispatch(&mut vm, load, g, &mut errors).map(|_| ())
                });
            let r = r.and_then(|_| run_event_loop(&mut vm, &mut errors));
            if let Err(e) = r {
                report(&mut vm, &mut errors, e);
            }
            take_console(&mut vm, &mut run);
            run.errors.extend(errors);
        }
        let mut page = Page {
            vm: Some(vm),
            doc: None,
            layout: None,
            sc: ScrollState::default(),
        };
        page.take_unsupported(&mut run);
        if terminated {
            // A terminated realm (step/time budget) must not run again: keep only the DOM
            // (and the layout and scroll state).
            let mut vm = page.vm.take().expect("realm");
            let host = vm.host.take().expect("DOM host present after scripts");
            let Ok(host) = host.downcast::<DomHost>() else {
                unreachable!("DOM host type is fixed by install()")
            };
            let host = *host;
            return (
                Page {
                    vm: None,
                    doc: Some(host.doc),
                    layout: Some(host.layout),
                    sc: host.sc,
                },
                run,
            );
        }
        (page, run)
    }

    fn host(&self) -> Option<&DomHost> {
        self.vm.as_ref()?.host.as_ref()?.downcast_ref::<DomHost>()
    }

    fn take_unsupported(&mut self, run: &mut ScriptRun) {
        if let Some(vm) = self.vm.as_mut() {
            if let Some(h) = vm.host.as_mut().and_then(|b| b.downcast_mut::<DomHost>()) {
                for u in std::mem::take(&mut h.unsupported) {
                    note(run, &u);
                }
            }
        }
    }

    /// The current document.
    pub fn document(&self) -> &Document {
        match &self.doc {
            Some(d) => d,
            None => &self.host().expect("page has a document").doc,
        }
    }

    pub fn into_document(self) -> Document {
        if let Some(d) = self.doc {
            return d;
        }
        let mut vm = self.vm.expect("page has a realm or a document");
        let host = vm.host.take().expect("DOM host present after scripts");
        let Ok(host) = host.downcast::<DomHost>() else {
            unreachable!("DOM host type is fixed by install()")
        };
        host.doc
    }

    /// Mutable access to the document (user-agent default actions: focus, form state).
    pub fn document_mut(&mut self) -> &mut Document {
        if let Some(d) = self.doc.as_mut() {
            return d;
        }
        let vm = self.vm.as_mut().expect("page has a realm or a document");
        let h = vm
            .host
            .as_mut()
            .and_then(|b| b.downcast_mut::<DomHost>())
            .expect("DOM host present");
        &mut h.doc
    }

    /// Fire a simple trusted event (`Event` interface) at `target`, then run microtasks and
    /// timers. Returns the script output and whether the event was not canceled.
    pub fn fire_event(
        &mut self,
        ty: &str,
        target: NodeId,
        bubbles: bool,
        cancelable: bool,
    ) -> (ScriptRun, bool) {
        let mut run = ScriptRun::default();
        let Some(vm) = self.vm.as_mut() else {
            return (run, true);
        };
        let made = with_host(vm, |vm, h| {
            if h.doc.node(target).is_none() {
                return Ok(None);
            }
            let tw = wrap(vm, h, target);
            let e = new_event(vm, h.protos.event, ty, bubbles, cancelable);
            vm.heap
                .get_mut(e)
                .props
                .set(key("isTrusted"), Value::Bool(true), DEFAULT_FLAGS);
            Ok(Some((e, tw)))
        });
        let mut errors = vec![];
        let mut allowed = true;
        match made {
            Ok(Some((e, tw))) => {
                let r = dispatch(vm, e, tw, &mut errors).and_then(|ok| {
                    allowed = ok;
                    run_event_loop(vm, &mut errors)
                });
                if let Err(e) = r {
                    report(vm, &mut errors, e);
                }
            }
            Ok(None) => {}
            Err(e) => report(vm, &mut errors, e),
        }
        take_console(vm, &mut run);
        run.errors.extend(errors);
        self.take_unsupported(&mut run);
        (run, allowed)
    }

    /// Scroll state, layout and document, wherever they live (realm host or page).
    fn scroll_ctx(&mut self) -> Option<(&mut ScrollState, &mut dyn LayoutQueries, &Document)> {
        let Page {
            vm,
            doc,
            layout,
            sc,
        } = self;
        match vm {
            Some(vm) => {
                let h = vm.host.as_mut()?.downcast_mut::<DomHost>()?;
                Some((&mut h.sc, &mut *h.layout, &h.doc))
            }
            None => Some((sc, &mut **layout.as_mut()?, doc.as_ref()?)),
        }
    }

    /// A viewport scroll position requested by script or a fragment since the last call
    /// (already clamped to the scrollable range); the embedder applies it.
    pub fn take_scroll_request(&mut self) -> Option<(f32, f32)> {
        self.scroll_ctx()?.0.request.take()
    }

    /// The user scrolled the viewport (CSS px): update the position (clamped) and fire
    /// `scroll` if it changed.
    pub fn set_scroll(&mut self, x: f32, y: f32) -> ScriptRun {
        if let Some((sc, layout, doc)) = self.scroll_ctx() {
            cssom::clamp_scroll(sc, layout, doc, x, y);
        }
        self.fire_scroll_event()
    }

    /// Fire `scroll` at the document (bubbling to the window) if the viewport position
    /// changed since the last `scroll` event (CSSOM View 8 "run the scroll steps").
    pub fn fire_scroll_event(&mut self) -> ScriptRun {
        let changed = self.scroll_ctx().is_some_and(|(sc, _, _)| {
            let c = sc.pos != sc.fired;
            sc.fired = sc.pos;
            c
        });
        match (changed, self.vm.is_some()) {
            (true, true) => {
                let root = self.document().root;
                self.fire_event("scroll", root, true, false).0
            }
            _ => ScriptRun::default(),
        }
    }

    /// Scroll to the fragment (HTML 7.4.6.3 "scroll to the fragment", simplified: block
    /// start, inline axis unchanged): the element whose id is the fragment, else the first
    /// `a` whose name is, retried percent-decoded; "" or "top" scroll to the top. Returns false
    /// if no element is indicated (the position is unchanged).
    pub fn scroll_to_fragment(&mut self, fragment: &str) -> bool {
        let Some((sc, layout, doc)) = self.scroll_ctx() else {
            return false;
        };
        let find = |f: &str| {
            let all = doc.descendants(doc.root);
            all.iter()
                .copied()
                .find(|n| doc.name(*n).is_some() && doc.attr(*n, "id") == Some(f))
                .or_else(|| {
                    all.iter()
                        .copied()
                        .find(|n| doc.name(*n) == Some("a") && doc.attr(*n, "name") == Some(f))
                })
        };
        let decoded = percent_decode(fragment);
        let target = find(fragment).or_else(|| decoded.as_deref().and_then(find));
        let y = match target {
            Some(t) => {
                let g = layout.boxes(doc, t);
                if g.is_empty() {
                    return false;
                }
                cssom::union(&g)[1]
            }
            None if fragment.is_empty()
                || decoded
                    .as_deref()
                    .is_some_and(|d| d.eq_ignore_ascii_case("top")) =>
            {
                0.0
            }
            None => return false,
        };
        let x = sc.pos.0;
        cssom::clamp_scroll(sc, layout, doc, x, y);
        sc.request = Some(sc.pos);
        true
    }

    /// Current viewport scroll position (CSS px).
    pub fn scroll(&mut self) -> (f32, f32) {
        self.scroll_ctx().map(|c| c.0.pos).unwrap_or((0.0, 0.0))
    }

    /// A navigation requested by script since the last call: absolute URL and, for a POST
    /// form submission, the body.
    pub fn take_navigation(&mut self) -> Option<forms::Submission> {
        let vm = self.vm.as_mut()?;
        let h = vm.host.as_mut()?.downcast_mut::<DomHost>()?;
        let body = h.navigation_body.take();
        h.navigation
            .take()
            .map(|url| forms::Submission { url, body })
    }

    /// True if the page has a live script realm (input events can run listeners).
    pub fn scripted(&self) -> bool {
        self.vm.is_some()
    }

    /// Dispatch a trusted UI event to `target` (or the document element when None), then
    /// run microtasks and timers. Returns the script output and whether the event was not
    /// canceled (default action allowed).
    pub fn dispatch_ui_event(&mut self, ev: &UiEvent, target: Option<NodeId>) -> (ScriptRun, bool) {
        let mut run = ScriptRun::default();
        let Some(vm) = self.vm.as_mut() else {
            return (run, true);
        };
        let made = with_host(vm, |vm, h| {
            let t = target
                .filter(|t| h.doc.node(*t).is_some())
                .or_else(|| h.doc.find_first("body"))
                .or_else(|| h.doc.find_first("html"));
            let Some(t) = t else { return Ok(None) };
            let tw = wrap(vm, h, t);
            let e = match ev {
                UiEvent::Mouse {
                    kind,
                    x,
                    y,
                    button,
                    buttons,
                } => cssom::new_mouse_event(
                    vm,
                    h.protos.mouse_event,
                    kind,
                    (*x, *y),
                    *button,
                    *buttons,
                    h.sc.pos,
                ),
                UiEvent::Key { kind, key: k, code } => {
                    cssom::new_key_event(vm, h.protos.keyboard_event, kind, k, code)
                }
            };
            Ok(Some((e, tw)))
        });
        let mut errors = vec![];
        let mut allowed = true;
        match made {
            Ok(Some((e, tw))) => {
                let r = dispatch(vm, e, tw, &mut errors).and_then(|ok| {
                    allowed = ok;
                    run_event_loop(vm, &mut errors)
                });
                if let Err(e) = r {
                    report(vm, &mut errors, e);
                }
            }
            Ok(None) => {}
            Err(e) => report(vm, &mut errors, e),
        }
        take_console(vm, &mut run);
        run.errors.extend(errors);
        self.take_unsupported(&mut run);
        (run, allowed)
    }
}

/// A trusted user input event (UI Events). Coordinates are CSS px in document space.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    /// `kind`: mousedown, mouseup, click, mousemove, dblclick, contextmenu.
    Mouse {
        kind: String,
        x: f32,
        y: f32,
        button: i16,
        buttons: u16,
    },
    /// `kind`: keydown, keyup.
    Key {
        kind: String,
        key: String,
        code: String,
    },
}

#[cfg(test)]
mod tests;

/// Percent-decode a URL component as UTF-8 (None if the result is not valid UTF-8).
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}
