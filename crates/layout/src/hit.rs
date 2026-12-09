//! Hit testing (CSSOM View "elementFromPoint" semantics, approximated): the topmost painted
//! fragment under a point, mapped to its nearest element.
//!
//! Order approximates CSS 2.2 Appendix E: z-index of the nearest positioned ancestor with an
//! integer z-index, then layer (block backgrounds < floats < inline content < positioned),
//! then tree order. Ancestors with `overflow` other than visible clip their descendants
//! (border box approximation). `visibility: hidden` fragments are not hit.
use crate::{FragKind, Fragment, Layout};
use aeris_dom::NodeId;
use aeris_style::{Float, Overflow, Position};

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Key {
    z: i32,
    layer: u8,
    order: u32,
}

struct Ctx {
    x: f32,
    y: f32,
    order: u32,
    best: Option<(Key, NodeId)>,
}

/// The element under `(x, y)` in document coordinates (CSS px, including scroll), or the
/// root element when the point is inside the canvas but not over any box.
pub fn hit_test(l: &Layout, x: f32, y: f32) -> Option<NodeId> {
    let root = l.root.as_ref()?;
    let root_node = match &root.kind {
        FragKind::Box { node, .. } => *node,
        _ => None,
    };
    let mut c = Ctx {
        x,
        y,
        order: 0,
        best: None,
    };
    walk(root, 0.0, 0.0, root_node, 0, 0, None, &mut c);
    c.best.map(|(_, n)| n).or(root_node)
}

#[allow(clippy::too_many_arguments)]
fn walk(
    f: &Fragment,
    ox: f32,
    oy: f32,
    elem: Option<NodeId>,
    z: i32,
    layer: u8,
    clip: Option<[f32; 4]>,
    c: &mut Ctx,
) {
    let (ax, ay) = (ox + f.x, oy + f.y);
    c.order += 1;
    let (mut elem, mut z, mut layer, mut clip) = (elem, z, layer, clip);
    let mut rect = None;
    let mut visible = true;
    match &f.kind {
        FragKind::Box { node, style, .. } => {
            if node.is_some() {
                elem = *node;
            }
            visible = style.visible;
            if style.position != Position::Static {
                layer = 3;
                if let Some(zi) = style.z_index {
                    z = zi;
                }
            } else if style.float != Float::None {
                layer = layer.max(1);
            }
            rect = Some([ax, ay, f.w, f.h]);
        }
        FragKind::InlineBox { node, style, .. } => {
            if node.is_some() {
                elem = *node;
            }
            visible = style.visible;
            layer = layer.max(2);
            rect = Some([ax, ay, f.w, f.h]);
        }
        FragKind::Text {
            style,
            ascent,
            descent,
            ..
        } => {
            visible = style.visible;
            rect = Some([ax, ay - ascent, f.w, ascent + descent]);
        }
        FragKind::Image { .. } => rect = Some([ax, ay, f.w, f.h]),
        FragKind::Line => {}
    }
    if let (Some(r), Some(e)) = (rect, elem) {
        let inside =
            |r: [f32; 4]| c.x >= r[0] && c.x < r[0] + r[2] && c.y >= r[1] && c.y < r[1] + r[3];
        if visible && inside(r) && clip.is_none_or(inside) {
            let lay = if matches!(f.kind, FragKind::Text { .. }) {
                layer.max(2)
            } else {
                layer
            };
            let k = Key {
                z,
                layer: lay,
                order: c.order,
            };
            if c.best.as_ref().is_none_or(|(b, _)| k >= *b) {
                c.best = Some((k, e));
            }
        }
    }
    if let FragKind::Box { style, .. } = &f.kind {
        if style.overflow_x != Overflow::Visible || style.overflow_y != Overflow::Visible {
            let r = [ax, ay, f.w, f.h];
            clip = Some(match clip {
                None => r,
                Some(o) => {
                    let x0 = o[0].max(r[0]);
                    let y0 = o[1].max(r[1]);
                    let x1 = (o[0] + o[2]).min(r[0] + r[2]);
                    let y1 = (o[1] + o[3]).min(r[1] + r[3]);
                    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
                }
            });
        }
    }
    for ch in &f.children {
        walk(ch, ax, ay, elem, z, layer, clip, c);
    }
}
