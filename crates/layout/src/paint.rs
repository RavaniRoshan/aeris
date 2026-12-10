//! Display list generation in CSS 2.2 Appendix E order: stacking contexts (positioned boxes
//! with z-index, opacity < 1), negative/zero/positive z layers, block backgrounds, floats,
//! inline content, positioned descendants. Borders are mitered polygons with style shading;
//! `overflow` other than visible clips descendants to the padding box.
//!
//! Approximations: opacity multiplies the alpha of each item in the group (exact only when
//! items do not overlap); dotted/dashed borders use square dots and 3x-width dashes;
//! positioned z-index:auto boxes, floats and atomic inlines paint atomically.
use crate::{DisplayList, FragKind, Fragment, Item, Layout, Level};
use aeris_dom::NodeId;
use aeris_style::{BorderStyle, ComputedStyle, Overflow, Position, Rgba};

type Clip = (f32, f32, f32, f32);

enum Entry<'a> {
    Decor(&'a Fragment, f32, f32, Vec<Clip>),
    Text(&'a Fragment, f32, f32, Vec<Clip>),
    Atomic(&'a Fragment, f32, f32, Vec<Clip>),
}

#[derive(Default)]
struct Layers<'a> {
    neg: Vec<(i32, Entry<'a>)>,
    blocks: Vec<Entry<'a>>,
    floats: Vec<Entry<'a>>,
    inlines: Vec<Entry<'a>>,
    zero: Vec<Entry<'a>>,
    pos: Vec<(i32, Entry<'a>)>,
}

struct Painter<'l> {
    items: Vec<Item>,
    skip_bg: Option<NodeId>,
    layout: &'l Layout,
}

fn style_of(f: &Fragment) -> Option<&ComputedStyle> {
    match &f.kind {
        FragKind::Box { style, .. } | FragKind::InlineBox { style, .. } => Some(style),
        FragKind::Text { style, .. } => Some(style),
        _ => None,
    }
}

fn creates_sc(s: &ComputedStyle) -> bool {
    (s.position != Position::Static && s.z_index.is_some()) || s.opacity < 1.0
}

fn clips_content(s: &ComputedStyle) -> bool {
    s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible
}

fn shade(c: Rgba, k: f32) -> Rgba {
    let f = |v: u8| (v as f32 * k).round().clamp(0.0, 255.0) as u8;
    Rgba(f(c.0), f(c.1), f(c.2), c.3)
}

/// The light counterpart of a 3-D border shade (CSS 2.2 §5.5: `color` lightened).
/// Browsers (Gecko/Blink) derive the light shade by scaling toward white in a
/// gamma-blended space; for saturated colors that lands near white. A plain
/// linear mix toward white by 1/3 is visibly too dark (pale green instead of
/// near-white), so use a stronger mix: `c + (255-c) * 2/3`.
fn lighten(c: Rgba, k: f32) -> Rgba {
    let f = |v: u8| {
        (v as f32 + (255.0 - v as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Rgba(f(c.0), f(c.1), f(c.2), c.3)
}

impl Painter<'_> {
    /// background-image tiles over the border box, positioned in the padding box.
    #[allow(clippy::too_many_arguments)]
    fn bg_image(
        &mut self,
        style: &ComputedStyle,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        root_canvas: bool,
    ) {
        let Some(url) = &style.background_image else {
            return;
        };
        let Some(&idx) = self.layout.bg_images.get(url) else {
            return;
        };
        let Some(img) = self.layout.image(idx) else {
            return;
        };
        let (tw, th) = (img.width as f32, img.height as f32);
        if tw <= 0.0 || th <= 0.0 {
            return;
        }
        let b = style.border_width;
        let (px, py, pw, ph) = if root_canvas {
            (x, y, w, h)
        } else {
            (
                x + b[3],
                y + b[0],
                (w - b[1] - b[3]).max(0.0),
                (h - b[0] - b[2]).max(0.0),
            )
        };
        let pos = |v: aeris_style::Lpa, area: f32, tile: f32| match v {
            aeris_style::Lpa::Px(p) => p,
            aeris_style::Lpa::Percent(p) => (area - tile) * p / 100.0,
            aeris_style::Lpa::Calc(px, p) => px + (area - tile) * p / 100.0,
            aeris_style::Lpa::Auto => 0.0,
        };
        let ox = px + pos(style.background_position.0, pw, tw);
        let oy = py + pos(style.background_position.1, ph, th);
        let (mut ax, mut ay, mut aw, mut ah) = (x, y, w, h);
        if !style.background_repeat.0 {
            ax = ax.max(ox);
            aw = ((ox + tw).min(x + w) - ax).max(0.0);
        }
        if !style.background_repeat.1 {
            ay = ay.max(oy);
            ah = ((oy + th).min(y + h) - ay).max(0.0);
        }
        let (ax0, ay0) = (ax.round(), ay.round());
        let (aw, ah) = ((ax + aw).round() - ax0, (ay + ah).round() - ay0);
        let (ax, ay, ox, oy) = (ax0, ay0, ox.round(), oy.round());
        if aw > 0.0 && ah > 0.0 {
            self.items.push(Item::Image {
                x: ax,
                y: ay,
                w: aw,
                h: ah,
                ox,
                oy,
                tw,
                th,
                image: idx as u32,
            });
        }
    }

    /// Rectangles are snapped to device pixels by rounding their edges (as browsers do for
    /// backgrounds and borders at 1x).
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        let (x0, y0, x1, y1) = (x.round(), y.round(), (x + w).round(), (y + h).round());
        if x1 > x0 && y1 > y0 && color.3 > 0 {
            self.items.push(Item::Rect {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
                color,
            });
        }
    }

    fn push_clips(&mut self, clips: &[Clip]) {
        for c in clips {
            self.items.push(Item::PushClip {
                x: c.0,
                y: c.1,
                w: c.2,
                h: c.3,
            });
        }
    }
    fn pop_clips(&mut self, clips: &[Clip]) {
        for _ in clips {
            self.items.push(Item::PopClip);
        }
    }

    /// Background and borders of a box or inline piece at (x, y).
    fn decor(&mut self, f: &Fragment, x: f32, y: f32) {
        let (style, node, first, last) = match &f.kind {
            FragKind::Box { style, node, .. } => (style, *node, true, true),
            FragKind::InlineBox {
                style,
                node,
                first,
                last,
            } => (style, *node, *first, *last),
            _ => return,
        };
        if !style.visible {
            return;
        }
        if style.display == aeris_style::Display::TableCell
            && style.empty_cells_hide
            && f.children.is_empty()
        {
            return;
        }
        if node.is_none() || node != self.skip_bg {
            if style.background_color.3 > 0 {
                self.rect(x, y, f.w, f.h, style.background_color);
            }
            self.bg_image(style, x, y, f.w, f.h, false);
        }
        let mut bw = style.border_width;
        if !first {
            bw[3] = 0.0;
        }
        if !last {
            bw[1] = 0.0;
        }
        self.borders(x, y, f.w, f.h, bw, style.border_style, style.border_color);
        // Outline (CSS 2.2 18.4), painted with the box (approximation: not on top of all).
        if style.outline_width > 0.0 && matches!(f.kind, FragKind::Box { .. }) {
            let o = style.outline_width;
            let off = style.outline_offset;
            let (ox, oy, ow, oh) = (
                x - off - o,
                y - off - o,
                f.w + 2.0 * (off + o),
                f.h + 2.0 * (off + o),
            );
            self.borders(
                ox,
                oy,
                ow,
                oh,
                [o; 4],
                [style.outline_style; 4],
                [style.outline_color; 4],
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn borders(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bw: [f32; 4],
        bs: [BorderStyle; 4],
        bc: [Rgba; 4],
    ) {
        let (rx, ry) = (x.round(), y.round());
        let (w, h) = ((x + w).round() - rx, (y + h).round() - ry);
        let (x, y) = (rx, ry);
        let bw = bw.map(|v| v.round());
        let [t, r, b, l] = bw;
        if t + r + b + l <= 0.0 {
            return;
        }
        // Outer and inner corners.
        let (x0, y0, x1, y1) = (x, y, x + w, y + h);
        let (ix0, iy0, ix1, iy1) = (x + l, y + t, x + w - r, y + h - b);
        let sides: [[(f32, f32); 4]; 4] = [
            [(x0, y0), (x1, y0), (ix1, iy0), (ix0, iy0)],
            [(x1, y0), (x1, y1), (ix1, iy1), (ix1, iy0)],
            [(x1, y1), (x0, y1), (ix0, iy1), (ix1, iy1)],
            [(x0, y1), (x0, y0), (ix0, iy0), (ix0, iy1)],
        ];
        for i in 0..4 {
            let wv = bw[i];
            if wv <= 0.0 || bc[i].3 == 0 {
                continue;
            }
            let c = bc[i];
            let light = lighten(c, 2.0 / 3.0);
            let dark = shade(c, 2.0 / 3.0);
            let top_left = i == 0 || i == 3;
            match bs[i] {
                BorderStyle::None | BorderStyle::Hidden => {}
                BorderStyle::Solid => self.poly(&sides[i], c),
                BorderStyle::Inset => self.poly(&sides[i], if top_left { dark } else { light }),
                BorderStyle::Outset => self.poly(&sides[i], if top_left { light } else { dark }),
                BorderStyle::Groove | BorderStyle::Ridge => {
                    // CSS 2.2 §5.5: a groove is light inside/dark outside on top-left
                    // sides (ridge the opposite); for other colors than black browsers
                    // derive the pair from darkening/lightening the border color.
                    let outer_dark = (bs[i] == BorderStyle::Groove) == top_left;
                    let (oc, ic) = if outer_dark {
                        (dark, light)
                    } else {
                        (light, dark)
                    };
                    let mid = Self::inset_quad(&sides[i], 0.5);
                    self.poly(&sides[i], oc);
                    self.poly(&mid, ic);
                }
                BorderStyle::Double => {
                    if wv < 3.0 {
                        self.poly(&sides[i], c);
                    } else {
                        let third = (wv / 3.0).round().max(1.0);
                        let outer_in = Self::partial(&sides[i], third / wv);
                        let inner = Self::inset_quad(&sides[i], 1.0 - third / wv);
                        self.poly(&outer_in, c);
                        self.poly(&inner, c);
                    }
                }
                BorderStyle::Dotted | BorderStyle::Dashed => {
                    // Segments along the side's inner edge direction.
                    let len = if i % 2 == 0 { w } else { h };
                    let seg = if bs[i] == BorderStyle::Dotted {
                        wv
                    } else {
                        wv * 3.0
                    };
                    let n = ((len / seg).floor() as i32).max(1);
                    let n = if n % 2 == 0 { n + 1 } else { n };
                    let step = len / n as f32;
                    for k in (0..n).step_by(2) {
                        let off = k as f32 * step;
                        let (rx, ry, rw, rh) = match i {
                            0 => (x + off, y, step, t),
                            2 => (x + off, y + h - b, step, b),
                            1 => (x + w - r, y + off, r, step),
                            _ => (x, y + off, l, step),
                        };
                        self.rect(rx, ry, rw, rh, c);
                    }
                }
            }
        }
    }

    /// Inner part of a side quad from fraction `k` (0 = whole side, 1 = nothing) towards the
    /// inner edge.
    fn inset_quad(q: &[(f32, f32); 4], k: f32) -> [(f32, f32); 4] {
        let lerp = |a: (f32, f32), b: (f32, f32)| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        [lerp(q[0], q[3]), lerp(q[1], q[2]), q[2], q[3]]
    }
    /// Outer part of a side quad up to fraction `k` of its width.
    fn partial(q: &[(f32, f32); 4], k: f32) -> [(f32, f32); 4] {
        let lerp = |a: (f32, f32), b: (f32, f32)| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        [q[0], q[1], lerp(q[1], q[2]), lerp(q[0], q[3])]
    }

    fn poly(&mut self, q: &[(f32, f32); 4], color: Rgba) {
        if color.3 == 0 {
            return;
        }
        // Axis-aligned rectangles stay rects (cheaper, exact).
        let xs = [q[0].0, q[1].0, q[2].0, q[3].0];
        let ys = [q[0].1, q[1].1, q[2].1, q[3].1];
        let minx = xs.iter().cloned().fold(f32::INFINITY, f32::min);
        let maxx = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let miny = ys.iter().cloned().fold(f32::INFINITY, f32::min);
        let maxy = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        if maxx - minx <= 0.0 || maxy - miny <= 0.0 {
            return;
        }
        let rect_like = q.iter().all(|(px, py)| {
            ((*px - minx).abs() < 0.01 || (*px - maxx).abs() < 0.01)
                && ((*py - miny).abs() < 0.01 || (*py - maxy).abs() < 0.01)
        });
        if rect_like {
            self.rect(minx, miny, maxx - minx, maxy - miny, color);
        } else {
            self.items.push(Item::Poly {
                points: q.to_vec(),
                color,
            });
        }
    }

    fn text(&mut self, f: &Fragment, x: f32, y: f32) {
        if let FragKind::Image { index } = &f.kind {
            let (x0, y0) = (x.round(), y.round());
            let (w, h) = ((x + f.w).round() - x0, (y + f.h).round() - y0);
            let (x, y) = (x0, y0);
            if w > 0.0 && h > 0.0 {
                self.items.push(Item::Image {
                    x,
                    y,
                    w,
                    h,
                    ox: x,
                    oy: y,
                    tw: w,
                    th: h,
                    image: *index as u32,
                });
            }
            return;
        }
        let FragKind::Text {
            glyphs,
            size,
            color,
            style,
            ascent,
            descent,
            ..
        } = &f.kind
        else {
            return;
        };
        if !style.visible {
            return;
        }
        if !glyphs.is_empty() {
            self.items.push(Item::Glyphs {
                x,
                y,
                size: *size,
                color: *color,
                glyphs: glyphs.clone(),
            });
        }
        let th = (size / 16.0).max(1.0).round();
        let dc = style.decoration_color.unwrap_or(*color);
        if style.underline {
            self.rect(x, (y + (descent * 0.5).max(1.0)).round(), f.w, th, dc);
        }
        if style.overline {
            self.rect(x, (y - ascent).round(), f.w, th, dc);
        }
        if style.line_through {
            self.rect(x, (y - ascent * 0.35).round(), f.w, th, dc);
        }
    }

    fn collect<'a>(&self, f: &'a Fragment, x: f32, y: f32, l: &mut Layers<'a>, clips: &[Clip]) {
        let mut clips = clips.to_vec();
        if let Some(s) = style_of(f) {
            if matches!(f.kind, FragKind::Box { .. }) && clips_content(s) {
                let b = s.border_width;
                clips.push((
                    x + b[3],
                    y + b[0],
                    (f.w - b[1] - b[3]).max(0.0),
                    (f.h - b[0] - b[2]).max(0.0),
                ));
            }
        }
        for c in &f.children {
            let (cx, cy) = (x + c.x, y + c.y);
            match &c.kind {
                FragKind::Box {
                    style, level, name, ..
                } => {
                    if name.starts_with(crate::flow::ABS_PLACEHOLDER) {
                        continue;
                    }
                    if creates_sc(style) {
                        let z = style.z_index.unwrap_or(0);
                        let e = Entry::Atomic(c, cx, cy, clips.clone());
                        if z < 0 {
                            l.neg.push((z, e));
                        } else if z == 0 {
                            l.zero.push(e);
                        } else {
                            l.pos.push((z, e));
                        }
                    } else if style.position != Position::Static {
                        l.zero.push(Entry::Atomic(c, cx, cy, clips.clone()));
                    } else if *level == Level::Float {
                        l.floats.push(Entry::Atomic(c, cx, cy, clips.clone()));
                    } else if *level == Level::Inline {
                        l.inlines.push(Entry::Atomic(c, cx, cy, clips.clone()));
                    } else {
                        l.blocks.push(Entry::Decor(c, cx, cy, clips.clone()));
                        self.collect(c, cx, cy, l, &clips);
                    }
                }
                FragKind::Line => self.collect(c, cx, cy, l, &clips),
                FragKind::InlineBox { style, .. } => {
                    if creates_sc(style) || style.position != Position::Static {
                        l.zero.push(Entry::Atomic(c, cx, cy, clips.clone()));
                    } else {
                        l.inlines.push(Entry::Decor(c, cx, cy, clips.clone()));
                        self.collect(c, cx, cy, l, &clips);
                    }
                }
                FragKind::Text { .. } => l.inlines.push(Entry::Text(c, cx, cy, clips.clone())),
                FragKind::Image { .. } => l.inlines.push(Entry::Text(c, cx, cy, clips.clone())),
            }
        }
    }

    fn entry(&mut self, e: &Entry) {
        match e {
            Entry::Decor(f, x, y, c) => {
                self.push_clips(c);
                self.decor(f, *x, *y);
                self.pop_clips(c);
            }
            Entry::Text(f, x, y, c) => {
                self.push_clips(c);
                self.text(f, *x, *y);
                self.pop_clips(c);
            }
            Entry::Atomic(f, x, y, c) => {
                self.push_clips(c);
                self.context(f, *x, *y);
                self.pop_clips(c);
            }
        }
    }

    /// Paint `f` (at page position x, y) as a stacking context.
    fn context(&mut self, f: &Fragment, x: f32, y: f32) {
        let start = self.items.len();
        let mut l = Layers::default();
        self.collect(f, x, y, &mut l, &[]);
        // CSS 2.2 Appendix E step 1: the stacking context root's own background and
        // borders paint first, behind negative z-index children. Painting decor
        // before collecting meant decor landed before the negative layer items were
        // emitted below (they were appended after it), which is correct only if
        // decor precedes them in the item stream — it does here because collect()
        // does not emit. Keep decor first, then the layers in Appendix E order.
        self.decor(f, x, y);
        l.neg.sort_by_key(|(z, _)| *z);
        l.pos.sort_by_key(|(z, _)| *z);
        for (_, e) in &l.neg {
            self.entry(e);
        }
        for e in &l.blocks {
            self.entry(e);
        }
        for e in &l.floats {
            self.entry(e);
        }
        for e in &l.inlines {
            self.entry(e);
        }
        for e in &l.zero {
            self.entry(e);
        }
        for (_, e) in &l.pos {
            self.entry(e);
        }
        if let Some(s) = style_of(f) {
            if s.opacity < 1.0 {
                let k = s.opacity;
                for it in &mut self.items[start..] {
                    let c = match it {
                        Item::Rect { color, .. }
                        | Item::Glyphs { color, .. }
                        | Item::Poly { color, .. } => color,
                        _ => continue,
                    };
                    c.3 = (c.3 as f32 * k).round() as u8;
                }
            }
        }
    }
}

pub fn display_list(l: &Layout) -> DisplayList {
    let mut p = Painter {
        items: vec![],
        skip_bg: l.canvas_bg_source,
        layout: l,
    };
    // Canvas background image (propagated from the root or body, CSS 2.2 14.2).
    if let (Some(src), Some(r)) = (l.canvas_bg_source, &l.root) {
        if let Some(st) = find_style(r, src) {
            let st = st.clone();
            let (rx, ry) = (r.x, r.y);
            let _ = (rx, ry);
            p.bg_image_canvas(&st, r, l.width, l.height);
        }
    }
    if let Some(r) = &l.root {
        p.context(r, 0.0, 0.0);
    }
    DisplayList {
        width: l.width,
        height: l.height,
        background: l.canvas_background,
        items: p.items,
        images: l.images.clone(),
    }
}

fn find_style(f: &Fragment, n: NodeId) -> Option<&std::rc::Rc<ComputedStyle>> {
    if let FragKind::Box {
        node: Some(x),
        style,
        ..
    } = &f.kind
    {
        if *x == n {
            return Some(style);
        }
    }
    f.children.iter().find_map(|c| find_style(c, n))
}

impl Painter<'_> {
    /// Root/body background image painted over the whole canvas, positioned against the
    /// root element's box.
    fn bg_image_canvas(&mut self, st: &ComputedStyle, root: &Fragment, w: f32, h: f32) {
        let mut s = st.clone();
        // Positioning area: the root element's border box; painting area: the canvas.
        let Some(url) = s.background_image.clone() else {
            return;
        };
        let Some(&idx) = self.layout.bg_images.get(&url) else {
            return;
        };
        let Some(img) = self.layout.image(idx) else {
            return;
        };
        let (tw, th) = (img.width as f32, img.height as f32);
        let pos = |v: aeris_style::Lpa, area: f32, tile: f32| match v {
            aeris_style::Lpa::Px(p) => p,
            aeris_style::Lpa::Percent(p) => (area - tile) * p / 100.0,
            aeris_style::Lpa::Calc(px, p) => px + (area - tile) * p / 100.0,
            aeris_style::Lpa::Auto => 0.0,
        };
        let ox = root.x + pos(s.background_position.0, root.w, tw);
        let oy = root.y
            + pos(
                s.background_position.1,
                root.h.max(if s.background_fixed {
                    self.layout.height
                } else {
                    0.0
                }),
                th,
            );
        let (mut ax, mut ay, mut aw, mut ah) = (0.0, 0.0, w, h.max(self.layout.height));
        if !s.background_repeat.0 {
            ax = ox.max(0.0);
            aw = (ox + tw - ax).max(0.0);
        }
        if !s.background_repeat.1 {
            ay = oy.max(0.0);
            ah = (oy + th - ay).max(0.0);
        }
        s.background_image = None;
        if aw > 0.0 && ah > 0.0 {
            self.items.push(Item::Image {
                x: ax,
                y: ay,
                w: aw,
                h: ah,
                ox,
                oy,
                tw,
                th,
                image: idx as u32,
            });
        }
    }
}
