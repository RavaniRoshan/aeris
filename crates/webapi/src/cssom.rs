//! CSSOM View and layout queries (M5b subset): Element.getBoundingClientRect/getClientRects,
//! offset*/client* metrics, window.getComputedStyle, innerWidth/innerHeight,
//! document.elementFromPoint, and the MouseEvent/KeyboardEvent interfaces.
//!
//! Layout lives outside this crate: the embedder supplies a [`LayoutQueries`] implementation
//! that styles and lays out the current document on demand (cached by `Document::epoch`).
//! Viewport scrolling: the scroll position lives in the realm (`scrollX/Y`, `scrollTo/By`,
//! `Element.scrollIntoView`, root `scrollTop/Left`); the embedder takes script requests and
//! reports user scrolling. Rects and MouseEvent client coordinates are viewport-relative.
//! Deviations: no scroll containers inside the page (`overflow: scroll/auto` elements report
//! 0 and cannot be scrolled), no smooth scrolling; getComputedStyle returns a snapshot.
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
    /// Size of the document's scrollable overflow (at least the viewport).
    fn content_size(&mut self, _doc: &Document) -> (f32, f32) {
        self.viewport()
    }
}

/// Set the viewport scroll position, clamped to [0, content - viewport].
pub(crate) fn clamp_scroll(
    sc: &mut ScrollState,
    layout: &mut dyn LayoutQueries,
    doc: &Document,
    x: f32,
    y: f32,
) {
    let (vw, vh) = layout.viewport();
    let (cw, ch) = layout.content_size(doc);
    let fix = |v: f32, max: f32| {
        if v.is_finite() {
            v.clamp(0.0, max.max(0.0))
        } else {
            0.0
        }
    };
    sc.pos = (fix(x, cw - vw), fix(y, ch - vh));
}

fn request_scroll(h: &mut DomHost, x: f32, y: f32) {
    clamp_scroll(&mut h.sc, &mut *h.layout, &h.doc, x, y);
    h.sc.request = Some(h.sc.pos);
}

/// Arguments of scrollTo/scroll/scrollBy: `(x, y)` or a ScrollToOptions dictionary
/// (`left`/`top`; missing members are None). `behavior` is ignored (instant scrolling).
fn scroll_args(vm: &mut Vm, a: &[Value]) -> Result<(Option<f32>, Option<f32>), Abrupt> {
    let num = |vm: &mut Vm, v: &Value| -> Result<f32, Abrupt> {
        let n = vm.to_number(v)?;
        Ok(if n.is_finite() { n as f32 } else { 0.0 })
    };
    match a {
        [o @ Value::Obj(_)] => {
            let l = vm.get(o, &key("left"))?;
            let t = vm.get(o, &key("top"))?;
            let l = if l == Value::Undefined {
                None
            } else {
                Some(num(vm, &l)?)
            };
            let t = if t == Value::Undefined {
                None
            } else {
                Some(num(vm, &t)?)
            };
            Ok((l, t))
        }
        [] | [Value::Undefined] => Ok((None, None)),
        _ => {
            let x = num(vm, &arg(a, 0))?;
            let y = num(vm, &arg(a, 1))?;
            Ok((Some(x), Some(y)))
        }
    }
}

fn is_root(h: &DomHost, id: NodeId) -> bool {
    h.doc.node(id).and_then(|n| n.parent) == Some(h.doc.root) && h.doc.name(id).is_some()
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

pub(crate) fn union(g: &[BoxGeom]) -> [f32; 4] {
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
            let (sx, sy) = with_host(vm, |_, h| Ok(h.sc.pos))?;
            let mut r = union(&g);
            if !g.is_empty() {
                r[0] -= sx;
                r[1] -= sy;
            }
            Ok(rect_object(vm, p, r))
        },
        0,
    );
    vm.define_native(
        element,
        "getClientRects",
        |vm, t, _| {
            let (_, g) = geom(vm, &t)?;
            let p = rect_proto(vm)?;
            let (sx, sy) = with_host(vm, |_, h| Ok(h.sc.pos))?;
            let items: Vec<Value> = g
                .iter()
                .map(|b| {
                    let r = b.border;
                    rect_object(vm, p, [r[0] - sx, r[1] - sy, r[2], r[3]])
                })
                .collect();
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
    // Only the root element scrolls (the viewport); other elements are never scroll
    // containers here, so they report 0 and ignore assignments (CSSOM View 7).
    accessor(
        vm,
        element,
        "scrollTop",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(Value::Num(if is_root(h, id) {
                    h.sc.pos.1 as f64
                } else {
                    0.0
                }))
            })
        },
        |vm, t, a| {
            let v = vm.to_number(&arg(a, 0))? as f32;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                if is_root(h, id) {
                    let x = h.sc.pos.0;
                    request_scroll(h, x, v);
                } else if !h
                    .unsupported
                    .iter()
                    .any(|u| u == "element scroll containers")
                {
                    h.unsupported.push("element scroll containers".into());
                }
                Ok(Value::Undefined)
            })
        },
    );
    accessor(
        vm,
        element,
        "scrollLeft",
        |vm, t, _| {
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                Ok(Value::Num(if is_root(h, id) {
                    h.sc.pos.0 as f64
                } else {
                    0.0
                }))
            })
        },
        |vm, t, a| {
            let v = vm.to_number(&arg(a, 0))? as f32;
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                if is_root(h, id) {
                    let y = h.sc.pos.1;
                    request_scroll(h, v, y);
                } else if !h
                    .unsupported
                    .iter()
                    .any(|u| u == "element scroll containers")
                {
                    h.unsupported.push("element scroll containers".into());
                }
                Ok(Value::Undefined)
            })
        },
    );
    getter(vm, element, "scrollHeight", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            if is_root(h, id) {
                return Ok(Value::Num(h.layout.content_size(&h.doc).1 as f64));
            }
            Ok(Value::Num(union(&h.layout.boxes(&h.doc, id))[3] as f64))
        })
    });
    getter(vm, element, "scrollWidth", |vm, t, _| {
        with_host(vm, |vm, h| {
            let id = this_node(vm, h, &t)?;
            if is_root(h, id) {
                return Ok(Value::Num(h.layout.content_size(&h.doc).0 as f64));
            }
            Ok(Value::Num(union(&h.layout.boxes(&h.doc, id))[2] as f64))
        })
    });
    vm.define_native(
        element,
        "scrollIntoView",
        |vm, t, a| {
            // block "start" (default, or `true`) or "end" (`false`, {block: 'end'});
            // "center"/"nearest" are treated as "start"; inline axis unchanged.
            let end = match arg(a, 0) {
                Value::Bool(b) => !b,
                o @ Value::Obj(_) => {
                    let b = vm.get(&o, &key("block"))?;
                    matches!(&b, Value::Str(s) if rust_string(s) == "end")
                }
                _ => false,
            };
            with_host(vm, |vm, h| {
                let id = this_node(vm, h, &t)?;
                let g = h.layout.boxes(&h.doc, id);
                if g.is_empty() {
                    return Ok(Value::Undefined);
                }
                let r = union(&g);
                let vh = h.layout.viewport().1;
                let y = if end { r[1] + r[3] - vh } else { r[1] };
                let x = h.sc.pos.0;
                request_scroll(h, x, y);
                Ok(Value::Undefined)
            })
        },
        0,
    );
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
    // window.navigator (minimal, truthful: Aeris is its own engine).
    {
        let g = vm.global;
        let nav = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
        vm.host_roots.push(nav);
        for (k, v) in [
            ("userAgent", "Mozilla/5.0 (X11; Linux x86_64) Aeris/0.0.1"),
            ("platform", "Linux x86_64"),
            ("vendor", ""),
            ("language", "en-US"),
            ("onLine", "true"),
        ] {
            let val = if k == "onLine" {
                Value::Bool(true)
            } else {
                js(v)
            };
            vm.heap.get_mut(nav).props.set(key(k), val, DEFAULT_FLAGS);
        }
        let langs = vm.new_array(vec![js("en-US"), js("en")]);
        vm.heap
            .get_mut(nav)
            .props
            .set(key("languages"), Value::Obj(langs), DEFAULT_FLAGS);
        vm.heap
            .get_mut(nav)
            .props
            .set(key("hardwareConcurrency"), Value::Num(4.0), DEFAULT_FLAGS);
        vm.heap
            .get_mut(nav)
            .props
            .set(key("maxTouchPoints"), Value::Num(0.0), DEFAULT_FLAGS);
        vm.heap
            .get_mut(g)
            .props
            .set(key("navigator"), Value::Obj(nav), 0);
    }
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
    // window.performance: monotonic clock (virtual page clock, ms) + timing marks.
    {
        let perf = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
        vm.heap
            .get_mut(perf)
            .props
            .set(key("timeOrigin"), Value::Num(0.0), DEFAULT_FLAGS);
        vm.define_native(
            perf,
            "now",
            |vm, _, _| with_host(vm, |_, h| Ok(Value::Num(h.clock))),
            0,
        );
        vm.define_native(
            perf,
            "mark",
            |vm, _, a| {
                let n = vm.to_string(&arg(a, 0))?;
                with_host(vm, |vm, h| {
                    let name = rust_string(&n);
                    let t = h.clock;
                    let o = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
                    vm.heap
                        .get_mut(o)
                        .props
                        .set(key("name"), js(&name), DEFAULT_FLAGS);
                    vm.heap
                        .get_mut(o)
                        .props
                        .set(key("startTime"), Value::Num(t), DEFAULT_FLAGS);
                    vm.heap
                        .get_mut(o)
                        .props
                        .set(key("duration"), Value::Num(0.0), DEFAULT_FLAGS);
                    Ok(Value::Obj(o))
                })
            },
            1,
        );
        vm.define_native(
            perf,
            "measure",
            |vm, _, a| {
                let n = vm.to_string(&arg(a, 0))?;
                let name = rust_string(&n);
                let o = vm.alloc(Some(vm.intr.object_proto), Kind::Ordinary);
                vm.heap
                    .get_mut(o)
                    .props
                    .set(key("name"), js(&name), DEFAULT_FLAGS);
                let dur = with_host(vm, |_, h| Ok(h.clock)).unwrap_or(0.0);
                vm.heap
                    .get_mut(o)
                    .props
                    .set(key("startTime"), Value::Num(0.0), DEFAULT_FLAGS);
                vm.heap
                    .get_mut(o)
                    .props
                    .set(key("duration"), Value::Num(dur), DEFAULT_FLAGS);
                Ok(Value::Obj(o))
            },
            1,
        );
        vm.define_native(
            perf,
            "getEntriesByType",
            |vm, _, _| Ok(Value::Obj(vm.new_array(vec![]))),
            1,
        );
        vm.define_native(
            perf,
            "getEntriesByName",
            |vm, _, _| Ok(Value::Obj(vm.new_array(vec![]))),
            1,
        );
        vm.define_native(
            perf,
            "getEntries",
            |vm, _, _| Ok(Value::Obj(vm.new_array(vec![]))),
            0,
        );
        vm.define_native(perf, "clearMarks", |_, _, _| Ok(Value::Undefined), 0);
        vm.define_native(perf, "clearMeasures", |_, _, _| Ok(Value::Undefined), 0);
        vm.define_native(
            perf,
            "clearResourceTimings",
            |_, _, _| Ok(Value::Undefined),
            0,
        );
        vm.define_native(
            perf,
            "setResourceTimingBufferSize",
            |_, _, _| Ok(Value::Undefined),
            1,
        );
        vm.host_roots.push(perf);
        vm.heap
            .get_mut(g)
            .props
            .set(key("performance"), Value::Obj(perf), 0);
    }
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
    getter(vm, g, "scrollX", |vm, _, _| {
        with_host(vm, |_, h| Ok(Value::Num(h.sc.pos.0 as f64)))
    });
    getter(vm, g, "pageXOffset", |vm, _, _| {
        with_host(vm, |_, h| Ok(Value::Num(h.sc.pos.0 as f64)))
    });
    getter(vm, g, "scrollY", |vm, _, _| {
        with_host(vm, |_, h| Ok(Value::Num(h.sc.pos.1 as f64)))
    });
    getter(vm, g, "pageYOffset", |vm, _, _| {
        with_host(vm, |_, h| Ok(Value::Num(h.sc.pos.1 as f64)))
    });
    fn scroll_to(vm: &mut Vm, _: Value, a: &[Value]) -> Result<Value, Abrupt> {
        let (x, y) = scroll_args(vm, a)?;
        with_host(vm, |_, h| {
            let (cx, cy) = h.sc.pos;
            request_scroll(h, x.unwrap_or(cx), y.unwrap_or(cy));
            Ok(Value::Undefined)
        })
    }
    vm.define_native(g, "scrollTo", scroll_to, 2);
    vm.define_native(g, "scroll", scroll_to, 2);
    vm.define_native(
        g,
        "scrollBy",
        |vm, _, a| {
            let (x, y) = scroll_args(vm, a)?;
            with_host(vm, |_, h| {
                let (cx, cy) = h.sc.pos;
                request_scroll(h, cx + x.unwrap_or(0.0), cy + y.unwrap_or(0.0));
                Ok(Value::Undefined)
            })
        },
        2,
    );
}

pub(crate) fn install_document_cssom(vm: &mut Vm, document: ObjRef) {
    getter(vm, document, "scrollingElement", |vm, _, _| {
        with_host(vm, |vm, h| {
            let root = h.doc.root;
            let de = h.doc.node(root).and_then(|n| {
                n.children
                    .iter()
                    .copied()
                    .find(|c| h.doc.name(*c).is_some())
            });
            Ok(wrap_opt(vm, h, de))
        })
    });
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
                let (sx, sy) = h.sc.pos;
                let n = h.layout.element_at(&h.doc, x as f32 + sx, y as f32 + sy);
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

fn ui_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    // view/detail: view is the Window (or null); detail defaults to 0.
    let init = arg(a, 1);
    let detail = match &init {
        Value::Obj(_) => vm.get(&init, &key("detail"))?,
        _ => Value::Undefined,
    };
    let detail = if matches!(detail, Value::Undefined) {
        Value::Num(0.0)
    } else {
        Value::Num(vm.to_number(&detail)?)
    };
    vm.heap
        .get_mut(o)
        .props
        .set(key("detail"), detail, DEFAULT_FLAGS);
    Ok(e)
}

fn focus_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = ui_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    let related = match &init {
        Value::Obj(_) => vm.get(&init, &key("relatedTarget"))?,
        _ => Value::Undefined,
    };
    let related = if matches!(related, Value::Undefined) {
        Value::Null
    } else {
        related
    };
    vm.heap
        .get_mut(o)
        .props
        .set(key("relatedTarget"), related, DEFAULT_FLAGS);
    Ok(e)
}

fn input_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = ui_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    for (name, dflt) in [
        ("data", Value::Null),
        ("inputType", js("")),
        ("isComposing", Value::Bool(false)),
    ] {
        let v = match &init {
            Value::Obj(_) => vm.get(&init, &key(name))?,
            _ => Value::Undefined,
        };
        let v = if matches!(v, Value::Undefined) {
            dflt
        } else {
            v
        };
        vm.heap.get_mut(o).props.set(key(name), v, DEFAULT_FLAGS);
    }
    Ok(e)
}

fn pointer_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = mouse_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    for (name, dflt) in [
        ("pointerId", Value::Num(0.0)),
        ("width", Value::Num(0.0)),
        ("height", Value::Num(0.0)),
        ("pressure", Value::Num(0.0)),
        ("tiltX", Value::Num(0.0)),
        ("tiltY", Value::Num(0.0)),
        ("pointerType", js("")),
        ("isPrimary", Value::Bool(false)),
    ] {
        let v = match &init {
            Value::Obj(_) => vm.get(&init, &key(name))?,
            _ => Value::Undefined,
        };
        let v = if matches!(v, Value::Undefined) {
            dflt
        } else {
            v
        };
        vm.heap.get_mut(o).props.set(key(name), v, DEFAULT_FLAGS);
    }
    Ok(e)
}

fn wheel_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = mouse_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    init_fields(
        vm,
        o,
        &arg(a, 1),
        &[
            ("deltaX", false),
            ("deltaY", false),
            ("deltaZ", false),
            ("deltaMode", false),
        ],
        &[],
    )?;
    Ok(e)
}

fn touch_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = ui_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    for name in ["touches", "targetTouches", "changedTouches"] {
        let v = match &init {
            Value::Obj(_) => vm.get(&init, &key(name))?,
            _ => Value::Undefined,
        };
        let v = if matches!(v, Value::Undefined) {
            Value::Obj(vm.new_array(vec![]))
        } else {
            v
        };
        vm.heap.get_mut(o).props.set(key(name), v, DEFAULT_FLAGS);
    }
    Ok(e)
}

fn clipboard_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    let clip = match &init {
        Value::Obj(_) => vm.get(&init, &key("clipboardData"))?,
        _ => Value::Undefined,
    };
    let clip = if matches!(clip, Value::Undefined) {
        Value::Null
    } else {
        clip
    };
    vm.heap
        .get_mut(o)
        .props
        .set(key("clipboardData"), clip, DEFAULT_FLAGS);
    Ok(e)
}

fn drag_event_ctor(vm: &mut Vm, t: Value, a: &[Value]) -> Result<Value, Abrupt> {
    let e = mouse_event_ctor(vm, t, a)?;
    let Value::Obj(o) = e else { unreachable!() };
    let init = arg(a, 1);
    let dnd = match &init {
        Value::Obj(_) => vm.get(&init, &key("dataTransfer"))?,
        _ => Value::Undefined,
    };
    let dnd = if matches!(dnd, Value::Undefined) {
        Value::Null
    } else {
        dnd
    };
    vm.heap
        .get_mut(o)
        .props
        .set(key("dataTransfer"), dnd, DEFAULT_FLAGS);
    Ok(e)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn install_ui_event_family(
    vm: &mut Vm,
    ui: ObjRef,
    focus: ObjRef,
    input: ObjRef,
    pointer: ObjRef,
    wheel: ObjRef,
    touch: ObjRef,
    clipboard: ObjRef,
    drag: ObjRef,
) {
    interface(vm, "UIEvent", ui, ui_event_ctor);
    interface(vm, "FocusEvent", focus, focus_event_ctor);
    interface(vm, "InputEvent", input, input_event_ctor);
    interface(vm, "PointerEvent", pointer, pointer_event_ctor);
    interface(vm, "WheelEvent", wheel, wheel_event_ctor);
    interface(vm, "TouchEvent", touch, touch_event_ctor);
    interface(vm, "ClipboardEvent", clipboard, clipboard_event_ctor);
    interface(vm, "DragEvent", drag, drag_event_ctor);
}

/// A trusted mouse event created by the user agent.
pub(crate) fn new_mouse_event(
    vm: &mut Vm,
    proto: ObjRef,
    ty: &str,
    (x, y): (f32, f32),
    button: i16,
    buttons: u16,
    scroll: (f32, f32),
) -> ObjRef {
    // UI Events 3.4: mouseenter/mouseleave neither bubble nor cancel; the others do both.
    let boundary = matches!(ty, "mouseenter" | "mouseleave");
    let e = new_event(vm, proto, ty, !boundary, !boundary);
    // (x, y) are document coordinates; client coordinates are relative to the viewport.
    let (cx, cy) = ((x - scroll.0) as f64, (y - scroll.1) as f64);
    let (x, y) = (x as f64, y as f64);
    for (k, v) in [
        ("screenX", cx),
        ("screenY", cy),
        ("clientX", cx),
        ("clientY", cy),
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
