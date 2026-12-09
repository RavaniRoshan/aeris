//! CSSOM View and layout queries (M5b subset): Element.getBoundingClientRect/getClientRects,
//! offset*/client* metrics, window.getComputedStyle, innerWidth/innerHeight,
//! document.elementFromPoint, and the MouseEvent/KeyboardEvent interfaces.
//!
//! Layout lives outside this crate: the embedder supplies a [`LayoutQueries`] implementation
//! that styles and lays out the current document on demand (cached by `Document::epoch`).
//! Deviations: coordinates are document coordinates (pages do not scroll in the renderer,
//! so `scrollX/Y` are 0); getComputedStyle returns a snapshot, not a live object.
use super::*;

/// One CSS box fragment of an element, in CSS px document coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxGeom {
    /// Border box (x, y, width, height).
    pub border: [f32; 4],
    /// Border widths (top, right, bottom, left).
    pub border_widths: [f32; 4],
    /// True for inline boxes (clientWidth/clientHeight are 0 for them).
    pub inline: bool,
}

/// Layout services the embedder provides to scripts.
pub trait LayoutQueries {
    /// Box fragments of `node` in tree order; empty if it generates no box.
    fn boxes(&mut self, doc: &Document, node: NodeId) -> Vec<BoxGeom>;
    /// Serialized computed values (property, value) of an element; None if it has no style.
    fn computed_style(&mut self, doc: &Document, node: NodeId) -> Option<Vec<(String, String)>>;
    /// The element under a point (document coordinates).
    fn element_at(&mut self, doc: &Document, x: f32, y: f32) -> Option<NodeId>;
    /// Viewport size in CSS px.
    fn viewport(&self) -> (f32, f32);
}

/// No layout available: geometry is empty and getComputedStyle is unsupported.
pub struct NoLayout;
impl LayoutQueries for NoLayout {
    fn boxes(&mut self, _: &Document, _: NodeId) -> Vec<BoxGeom> {
        vec![]
    }
    fn computed_style(&mut self, _: &Document, _: NodeId) -> Option<Vec<(String, String)>> {
        None
    }
    fn element_at(&mut self, _: &Document, _: f32, _: f32) -> Option<NodeId> {
        None
    }
    fn viewport(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
}

fn geom(vm: &mut Vm, t: &Value) -> Result<(NodeId, Vec<BoxGeom>), Abrupt> {
    with_host(vm, |vm, h| {
        let id = this_node(vm, h, t)?;
        let g = h.layout.boxes(&h.doc, id);
        Ok((id, g))
    })
}

fn union(g: &[BoxGeom]) -> [f32; 4] {
    let Some(first) = g.first() else {
        return [0.0; 4];
    };
    let mut r = first.border;
    for b in &g[1..] {
        let x0 = r[0].min(b.border[0]);
        let y0 = r[1].min(b.border[1]);
        let x1 = (r[0] + r[2]).max(b.border[0] + b.border[2]);
        let y1 = (r[1] + r[3]).max(b.border[1] + b.border[3]);
        r = [x0, y0, x1 - x0, y1 - y0];
    }
    r
}

fn rect_object(vm: &mut Vm, proto: ObjRef, r: [f32; 4]) -> Value {
    let o = vm.alloc(Some(proto), Kind::Ordinary);
    let [x, y, w, hh] = r.map(|v| v as f64);
    for (k, v) in [
        ("x", x),
        ("y", y),
        ("width", w),
        ("height", hh),
        ("top", y.min(y + hh)),
        ("right", x.max(x + w)),
        ("bottom", y.max(y + hh)),
        ("left", x.min(x + w)),
    ] {
        vm.heap
            .get_mut(o)
            .props
            .set(key(k), Value::Num(v), DEFAULT_FLAGS);
    }
    Value::Obj(o)
}

fn rect_proto(vm: &mut Vm) -> Result<ObjRef, Abrupt> {
    with_host(vm, |_, h| Ok(h.protos.dom_rect))
}

/// CSSOM View 7: the offsetParent element (null for the root, body and fixed elements).
fn offset_parent(h: &mut DomHost, id: NodeId) -> Option<NodeId> {
    let name = h.doc.name(id)?;
    if name == "html" || name == "body" {
        return None;
    }
    let pos = |h: &mut DomHost, n: NodeId| -> String {
        h.layout
            .computed_style(&h.doc, n)
            .and_then(|v| v.into_iter().find(|(k, _)| k == "position").map(|(_, v)| v))
            .unwrap_or_else(|| "static".into())
    };
    let own = pos(h, id);
    if own == "fixed" || h.layout.boxes(&h.doc, id).is_empty() {
        return None;
    }
    let mut cur = h.doc.node(id).and_then(|x| x.parent);
    while let Some(p) = cur {
        let Some(n) = h.doc.name(p) else { break };
        let n = n.to_string();
        if n == "body" || pos(h, p) != "static" {
            return Some(p);
        }
        if own == "static" && matches!(n.as_str(), "td" | "th" | "table") {
            return Some(p);
        }
        cur = h.doc.node(p).and_then(|x| x.parent);
    }
    None
}

fn metric(vm: &mut Vm, t: &Value, which: &str) -> Result<Value, Abrupt> {
    let which = which.to_string();
    with_host(vm, |vm, h| {
        let id = this_node(vm, h, t)?;
        let g = h.layout.boxes(&h.doc, id);
        let r = union(&g);
        let first = g.first().copied();
        let v = match which.as_str() {
            "offsetWidth" => r[2],
            "offsetHeight" => r[3],
            "offsetTop" | "offsetLeft" => {
                if g.is_empty() {
                    0.0
                } else {
                    let (base_x, base_y) = match offset_parent(h, id) {
                        Some(p) if h.doc.name(p) != Some("body") => {
                            let pg = h.layout.boxes(&h.doc, p);
                            match pg.first() {
                                Some(b) => (
                                    b.border[0] + b.border_widths[3],
                                    b.border[1] + b.border_widths[0],
                                ),
                                None => (0.0, 0.0),
                            }
                        }
                        _ => (0.0, 0.0),
                    };
                    if which == "offsetTop" {
                        r[1] - base_y
                    } else {
                        r[0] - base_x
                    }
                }
            }
            "clientWidth" | "clientHeight" | "clientTop" | "clientLeft" => match first {
                Some(b) if !b.inline => {
                    let bw = b.border_widths;
                    match which.as_str() {
                        "clientWidth" => b.border[2] - bw[1] - bw[3],
                        "clientHeight" => b.border[3] - bw[0] - bw[2],
                        "clientTop" => bw[0],
                        _ => bw[3],
                    }
                }
                _ => 0.0,
            },
            _ => 0.0,
        };
        // offset*/client* are integers (CSSOM View rounds).
        Ok(Value::Num(v.round() as f64))
    })
}

pub(crate) fn install_element_cssom(vm: &mut Vm, element: ObjRef) {
    vm.define_native(
        element,
        "getBoundingClientRect",
        |vm, t, _| {
            let (_, g) = geom(vm, &t)?;
            let p = rect_proto(vm)?;
            Ok(rect_object(vm, p, union(&g)))
        },
        0,
    );
    vm.define_native(
        element,
        "getClientRects",
        |vm, t, _| {
            let (_, g) = geom(vm, &t)?;
            let p = rect_proto(vm)?;
            let items: Vec<Value> = g.iter().map(|b| rect_object(vm, p, b.border)).collect();
            Ok(array_of(vm, items))
        },
        0,
    );
    getter(vm, element, "offsetWidth", |vm, t, _| {
        metric(vm, &t, "offsetWidth")
    });
    getter(vm, element, "offsetHeight", |vm, t, _| {
        metric(vm, &t, "offsetHeight")
    });
    getter(vm, element, "offsetTop", |vm, t, _| {
        metric(vm, &t, "offsetTop")
    });
    getter(vm, element, "offsetLeft", |vm, t, _| {
        metric(vm, &t, "offsetLeft")
    });
    getter(vm, element, "clientWidth", |vm, t, _| {
        metric(vm, &t, "clientWidth")
    });
    getter(vm, element, "clientHeight", |vm, t, _| {
        metric(vm, &t, "clientHeight")
    });
    getter(vm, element, "clientTop", |vm, t, _| {
        metric(vm, &t, "clientTop")
    });
    getter(vm, element, "clientLeft", |vm, t, _| {
        metric(vm, &t, "clientLeft")
    });
    getter(vm, element, "offsetParent", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            let p = offset_parent(h, id);
            Ok(wrap_opt(vm, h, p))
        })
    });
}

fn camel(prop: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in prop.chars() {
        if c == '-' {
            up = true;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn install_window_cssom(vm: &mut Vm, computed_proto: ObjRef) {
    let g = vm.global;
    vm.define_native(
        g,
        "getComputedStyle",
        |vm, _, a| {
            let target = arg(a, 0);
            let pseudo = arg(a, 1);
            let pseudo = match pseudo {
                Value::Undefined | Value::Null => String::new(),
                v => vm.to_string(&v).map(|s| rust_string(&s))?,
            };
            let (values, proto) = with_host(vm, |vm, h| {
                let id = node_arg(vm, h, &target, "getComputedStyle")?;
                if h.doc.name(id).is_none() {
                    return Err(type_error(
                        vm,
                        "Failed to execute 'getComputedStyle': parameter 1 is not of type 'Element'",
                    ));
                }
                if !pseudo.is_empty() && !h.unsupported.iter().any(|u| u == "getComputedStyle pseudo-elements") {
                    h.unsupported.push("getComputedStyle pseudo-elements".into());
                }
                Ok((h.layout.computed_style(&h.doc, id), h.protos.computed_style))
            })?;
                        let Some(values) = values else {
                return with_host(vm, |vm, h| {
                    if !h.unsupported.iter().any(|u| u == "getComputedStyle (no layout)") {
                        h.unsupported.push("getComputedStyle (no layout)".into());
                    }
                    Err(dom_exception(
                        vm,
                        h,
                        "NotSupportedError",
                        "getComputedStyle is not available in this context",
                    ))
                });
            };
            let o = vm.alloc(Some(proto), Kind::Ordinary);
            let n = values.len();
            for (i, (k, v)) in values.into_iter().enumerate() {
                let val = js(&v);
                vm.heap.get_mut(o).props.set(key(&k), val.clone(), DEFAULT_FLAGS);
                vm.heap.get_mut(o).props.set(key(&camel(&k)), val, DEFAULT_FLAGS);
                vm.heap.get_mut(o).props.set(key(&i.to_string()), js(&k), HIDDEN);
            }
            vm.heap.get_mut(o).props.set(key("length"), Value::Num(n as f64), HIDDEN);
            Ok(Value::Obj(o))
        },
        1,
    );
    vm.define_native(
        computed_proto,
        "getPropertyValue",
        |vm, t, a| {
            let p = vm.to_string(&arg(a, 0))?;
            let p = rust_string(&p).to_ascii_lowercase();
            let v = match t {
                Value::Obj(o) => vm.heap.get(o).props.get(&key(&p)).cloned(),
                _ => None,
            };
            Ok(match v {
                Some(Value::Str(s)) => Value::Str(s),
                _ => js(""),
            })
        },
        1,
    );
    vm.define_native(
        computed_proto,
        "item",
        |vm, t, a| {
            let i = vm.to_number(&arg(a, 0))?;
            let v = match t {
                Value::Obj(o) => vm
                    .heap
                    .get(o)
                    .props
                    .get(&key(&(i as i64).to_string()))
                    .cloned(),
                _ => None,
            };
            Ok(v.unwrap_or_else(|| js("")))
        },
        1,
    );
    getter(vm, g, "innerWidth", |vm, _, _| {
        with_host(vm, |_, h| {
            Ok(Value::Num(h.layout.viewport().0.round() as f64))
        })
    });
    getter(vm, g, "innerHeight", |vm, _, _| {
        with_host(vm, |_, h| {
            Ok(Value::Num(h.layout.viewport().1.round() as f64))
        })
    });
    for name in ["scrollX", "scrollY", "pageXOffset", "pageYOffset"] {
        vm.heap
            .get_mut(g)
            .props
            .set(key(name), Value::Num(0.0), DEFAULT_FLAGS);
    }
}

pub(crate) fn install_document_cssom(vm: &mut Vm, document: ObjRef) {
    vm.define_native(
        document,
        "elementFromPoint",
        |vm, _, a| {
            let x = vm.to_number(&arg(a, 0))?;
            let y = vm.to_number(&arg(a, 1))?;
            with_host(vm, |vm, h| {
                let (w, hh) = h.layout.viewport();
                if !(x >= 0.0 && y >= 0.0 && x < w as f64 && y < hh as f64) {
                    return Ok(Value::Null);
                }
                let n = h.layout.element_at(&h.doc, x as f32, y as f32);
                Ok(wrap_opt(vm, h, n))
            })
        },
        2,
    );
}

// ---------- UI events ----------

const MOUSE_FIELDS: &[(&str, bool)] = &[
    ("screenX", false),
    ("screenY", false),
    ("clientX", false),
    ("clientY", false),
    ("pageX", false),
    ("pageY", false),
    ("offsetX", false),
    ("offsetY", false),
    ("button", false),
    ("buttons", false),
    ("ctrlKey", true),
    ("shiftKey", true),
    ("altKey", true),
    ("metaKey", true),
];
const KEY_FIELDS: &[(&str, bool)] = &[
    ("location", false),
    ("ctrlKey", true),
    ("shiftKey", true),
    ("altKey", true),
    ("metaKey", true),
    ("repeat", true),
    ("isComposing", true),
];

fn init_fields(
    vm: &mut Vm,
    o: ObjRef,
    init: &Value,
    nums: &[(&str, bool)],
    strs: &[&str],
) -> Result<(), Abrupt> {
    for (k, is_bool) in nums {
        let v = match init {
            Value::Obj(_) => vm.get(init, &key(k))?,
            _ => Value::Undefined,
        };
        let v = if *is_bool {
            Value::Bool(vm.truthy(&v))
        } else if matches!(v, Value::Undefined) {
            Value::Num(0.0)
        } else {
            Value::Num(vm.to_number(&v)?)
        };
        vm.heap.get_mut(o).props.set(key(k), v, DEFAULT_FLAGS);
    }
    for k in strs {
        let v = match init {
            Value::Obj(_) => vm.get(init, &key(k))?,
            _ => Value::Undefined,
        };
        let v = match v {
            Value::Undefined => js(""),
            v => Value::Str(vm.to_string(&v)?),
        };
        vm.heap.get_mut(o).props.set(key(k), v, DEFAULT_FLAGS);
    }
    Ok(())
}

fn mouse_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    init_fields(vm, o, &arg(a, 1), MOUSE_FIELDS, &[])?;
    Ok(e)
}

fn keyboard_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    init_fields(vm, o, &arg(a, 1), KEY_FIELDS, &["key", "code"])?;
    Ok(e)
}

pub(crate) fn install_ui_events(vm: &mut Vm, mouse: ObjRef, keyboard: ObjRef, dom_rect: ObjRef) {
    interface(vm, "MouseEvent", mouse, mouse_event_ctor);
    interface(vm, "KeyboardEvent", keyboard, keyboard_event_ctor);
    interface(vm, "DOMRect", dom_rect, illegal_ctor);
}

/// A trusted mouse event created by the user agent.
pub(crate) fn new_mouse_event(
    vm: &mut Vm,
    proto: ObjRef,
    ty: &str,
    x: f32,
    y: f32,
    button: i16,
    buttons: u16,
) -> ObjRef {
    // UI Events 3.4: mouseenter/mouseleave neither bubble nor cancel; the others do both.
    let boundary = matches!(ty, "mouseenter" | "mouseleave");
    let e = new_event(vm, proto, ty, !boundary, !boundary);
    let (x, y) = (x as f64, y as f64);
    for (k, v) in [
        ("screenX", x),
        ("screenY", y),
        ("clientX", x),
        ("clientY", y),
        ("pageX", x),
        ("pageY", y),
        ("offsetX", 0.0),
        ("offsetY", 0.0),
        ("button", button as f64),
        ("buttons", buttons as f64),
        ("detail", if ty == "click" { 1.0 } else { 0.0 }),
    ] {
        vm.heap
            .get_mut(e)
            .props
            .set(key(k), Value::Num(v), DEFAULT_FLAGS);
    }
    for k in ["ctrlKey", "shiftKey", "altKey", "metaKey"] {
        vm.heap
            .get_mut(e)
            .props
            .set(key(k), Value::Bool(false), DEFAULT_FLAGS);
    }
    vm.heap
        .get_mut(e)
        .props
        .set(key("isTrusted"), Value::Bool(true), DEFAULT_FLAGS);
    e
}

/// A trusted keyboard event created by the user agent.
pub(crate) fn new_key_event(vm: &mut Vm, proto: ObjRef, ty: &str, k: &str, code: &str) -> ObjRef {
    let e = new_event(vm, proto, ty, true, true);
    vm.heap
        .get_mut(e)
        .props
        .set(key("key"), js(k), DEFAULT_FLAGS);
    vm.heap
        .get_mut(e)
        .props
        .set(key("code"), js(code), DEFAULT_FLAGS);
    for b in [
        "ctrlKey",
        "shiftKey",
        "altKey",
        "metaKey",
        "repeat",
        "isComposing",
    ] {
        vm.heap
            .get_mut(e)
            .props
            .set(key(b), Value::Bool(false), DEFAULT_FLAGS);
    }
    vm.heap
        .get_mut(e)
        .props
        .set(key("location"), Value::Num(0.0), DEFAULT_FLAGS);
    vm.heap
        .get_mut(e)
        .props
        .set(key("isTrusted"), Value::Bool(true), DEFAULT_FLAGS);
    e
}
