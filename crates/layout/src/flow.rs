//! Block formatting contexts (CSS 2.2 sections 8.3.1, 9.4.1, 9.5, 10.3, 10.6): block widths
//! and heights, margin collapsing (including through empty blocks and with parents), floats
//! and clearance, BFC roots avoiding floats, intrinsic sizes, relative positioning, and
//! absolute/fixed positioning against the containing block (second pass).
use crate::boxtree::{BoxId, BoxKind, BoxTree};
use crate::{FragKind, Fragment, Level, Shaper};
use aeris_style::{Clear, ComputedStyle, Context, Display, Float, Lpa, Overflow, Position};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Strut {
    pos: f32,
    neg: f32,
}
impl Strut {
    pub fn of(v: f32) -> Self {
        let mut s = Strut::default();
        s.add(v);
        s
    }
    pub fn add(&mut self, v: f32) {
        if v >= 0.0 {
            self.pos = self.pos.max(v);
        } else {
            self.neg = self.neg.min(v);
        }
    }
    pub fn value(self) -> f32 {
        self.pos + self.neg
    }
}

/// Block-direction position in a BFC: content end and the pending collapsed margin.
pub(crate) struct Flow {
    pub y: f32,
    pub strut: Strut,
    /// BFC y of the first strut resolution since the last reset (parent/first-child collapse).
    pub first_res: Option<f32>,
}
impl Flow {
    pub fn new(y: f32) -> Self {
        Flow {
            y,
            strut: Strut::default(),
            first_res: None,
        }
    }
    pub fn resolve(&mut self) -> f32 {
        let y = self.y + self.strut.value();
        self.y = y;
        self.strut = Strut::default();
        if self.first_res.is_none() {
            self.first_res = Some(y);
        }
        y
    }
    /// Position the pending margin would resolve to, without resolving.
    pub fn peek(&self) -> f32 {
        self.y + self.strut.value()
    }
}

#[derive(Debug, Clone, Copy)]
struct FloatRect {
    left: bool,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Default)]
pub(crate) struct Floats {
    items: Vec<FloatRect>,
}

impl Floats {
    /// Available horizontal band [l, r] within [l0, r0] for the rows y..y+h.
    pub fn band(&self, y: f32, h: f32, l0: f32, r0: f32) -> (f32, f32) {
        let (mut l, mut r) = (l0, r0);
        let h = h.max(0.01);
        for f in &self.items {
            if f.h <= 0.0 && f.w <= 0.0 {
                continue;
            }
            if f.y < y + h && f.y + f.h > y {
                if f.left {
                    l = l.max(f.x + f.w);
                } else {
                    r = r.min(f.x);
                }
            }
        }
        (l, r)
    }
    /// Lowest float edge below `y` (next y where the band may widen), if any.
    pub fn next_edge(&self, y: f32) -> Option<f32> {
        self.items
            .iter()
            .map(|f| f.y + f.h)
            .filter(|b| *b > y + 0.001)
            .fold(None, |a: Option<f32>, b| {
                Some(a.map_or(b, |x: f32| x.min(b)))
            })
    }
    pub fn place(
        &mut self,
        left: bool,
        w: f32,
        h: f32,
        y_min: f32,
        l0: f32,
        r0: f32,
    ) -> (f32, f32) {
        // Rule 5/6: not above earlier floats' tops.
        let mut y = self.items.iter().map(|f| f.y).fold(y_min, f32::max);
        loop {
            let (l, r) = self.band(y, h, l0, r0);
            let fits = r - l >= w - 0.001 || (l <= l0 + 0.001 && r >= r0 - 0.001);
            if fits {
                let x = if left { l } else { r - w };
                self.items.push(FloatRect { left, x, y, w, h });
                return (x, y);
            }
            match self.next_edge(y) {
                Some(n) => y = n,
                None => {
                    let x = if left { l0 } else { r0 - w };
                    self.items.push(FloatRect { left, x, y, w, h });
                    return (x, y);
                }
            }
        }
    }
    pub fn clear_y(&self, c: Clear) -> Option<f32> {
        self.items
            .iter()
            .filter(|f| match c {
                Clear::Left => f.left,
                Clear::Right => !f.left,
                Clear::Both => true,
                Clear::None => false,
            })
            .map(|f| f.y + f.h)
            .fold(None, |a: Option<f32>, b| {
                Some(a.map_or(b, |x: f32| x.max(b)))
            })
    }
    pub fn bottom(&self) -> f32 {
        self.items.iter().map(|f| f.y + f.h).fold(0.0, f32::max)
    }
}

/// Containing block for in-flow children: content-box left (BFC x), width, height if definite.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cb {
    pub x: f32,
    pub w: f32,
    pub h: Option<f32>,
    /// Writing direction of the containing-block element (CSS 2 §10.3.3).
    pub rtl: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Edges {
    pub m: [f32; 4],
    pub b: [f32; 4],
    pub p: [f32; 4],
}
impl Edges {
    pub fn h(&self) -> f32 {
        self.b[1] + self.b[3] + self.p[1] + self.p[3]
    }
    pub fn v(&self) -> f32 {
        self.b[0] + self.b[2] + self.p[0] + self.p[2]
    }
}

pub(crate) fn edges(s: &ComputedStyle, cbw: f32) -> (Edges, [bool; 4]) {
    let mut e = Edges::default();
    let mut auto = [false; 4];
    for i in 0..4 {
        match s.margin[i] {
            Lpa::Auto => auto[i] = true,
            m => e.m[i] = m.resolve(Some(cbw)).unwrap_or(0.0),
        }
        e.p[i] = s.padding[i].resolve(Some(cbw)).unwrap_or(0.0).max(0.0);
        e.b[i] = s.border_width[i];
    }
    (e, auto)
}

/// Fragment kind for box `b`.
pub(crate) fn box_frag(
    t: &BoxTree,
    b: BoxId,
    level: Level,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Fragment {
    let bx = t.get(b);
    let name = if bx.name.is_empty() {
        "anonymous".to_string()
    } else {
        bx.name.clone()
    };
    Fragment {
        kind: FragKind::Box {
            node: bx.node,
            name,
            style: bx.style.clone(),
            level,
        },
        x,
        y,
        w,
        h,
        children: vec![],
        baseline: None,
    }
}

pub(crate) struct Engine<'a> {
    pub t: &'a BoxTree,
    pub shaper: &'a dyn Shaper,
    pub ctx: Context,
    pub unsupported: Vec<String>,
    pub max_bottom: f32,
    intrinsic_cache: std::collections::HashMap<BoxId, (f32, f32)>,
    pub(crate) style_override: std::collections::HashMap<BoxId, Rc<ComputedStyle>>,
    pub(crate) atomic_cache: std::collections::HashMap<AtomicKey, AtomicOut>,
}

/// (box, containing-block width bits, containing-block height bits)
pub(crate) type AtomicKey = (BoxId, u32, Option<u32>);
/// (fragment, outer width, outer height, baseline offset)
pub(crate) type AtomicOut = (Fragment, f32, f32, f32);

/// Placeholder fragment for an out-of-flow positioned box at its static position.
pub(crate) const ABS_PLACEHOLDER: &str = "%abspos";

impl<'a> Engine<'a> {
    pub fn new(t: &'a BoxTree, shaper: &'a dyn Shaper, ctx: Context) -> Self {
        Engine {
            t,
            shaper,
            ctx,
            unsupported: vec![],
            max_bottom: 0.0,
            intrinsic_cache: Default::default(),
            atomic_cache: Default::default(),
            style_override: Default::default(),
        }
    }
    pub fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.unsupported.contains(&s) {
            self.unsupported.push(s);
        }
    }
    /// Style used for layout (table cells in the collapsing border model get overrides).
    pub fn style(&self, b: BoxId) -> Rc<ComputedStyle> {
        if let Some(s) = self.style_override.get(&b) {
            return s.clone();
        }
        self.t.boxes[b].style.clone()
    }

    /// The box establishes a new block formatting context for its contents.
    pub fn is_bfc_root(&self, b: BoxId) -> bool {
        let x = self.t.get(b);
        let s = &x.style;
        s.floats()
            || s.out_of_flow()
            || s.overflow_x != Overflow::Visible
            || s.overflow_y != Overflow::Visible
            || matches!(
                s.display,
                Display::InlineBlock
                    | Display::FlowRoot
                    | Display::Table
                    | Display::InlineTable
                    | Display::Flex
                    | Display::InlineFlex
                    | Display::Grid
                    | Display::InlineGrid
                    | Display::TableCell
                    | Display::TableCaption
            )
            || !matches!(x.kind, BoxKind::Block)
    }

    fn placeholder(&self, b: BoxId, x: f32, y: f32) -> Fragment {
        Fragment {
            kind: FragKind::Box {
                node: self.t.get(b).node,
                name: format!("{ABS_PLACEHOLDER}{b}"),
                style: self.t.get(b).style.clone(),
                level: Level::Positioned,
            },
            x,
            y,
            w: 0.0,
            h: 0.0,
            children: vec![],
            baseline: None,
        }
    }

    // ---------- root ----------

    pub fn layout_root(&mut self, r: BoxId) -> Fragment {
        let s = self.style(r).clone();
        let vw = self.ctx.viewport_w;
        let (e, auto) = edges(&s, vw);
        let mut m = e.m;
        let width = self.used_block_width(&s, &e, &mut m, auto, vw, false, None);
        let cbh = Some(self.ctx.viewport_h);
        let mut frag = self.layout_bfc_root(r, width, cbh, None);
        frag.x = m[3];
        frag.y = m[0];
        self.apply_relative(r, &mut frag, vw, cbh);
        // Second pass: absolutely positioned boxes, outermost first.
        self.resolve_abspos(&mut frag);
        frag
    }

    // ---------- widths ----------

    /// Used border-box width of a block-level box in normal flow (CSS 2.2 10.3.3); updates
    /// `m` with used horizontal margins.
    #[allow(clippy::too_many_arguments)]
    pub fn used_block_width(
        &mut self,
        s: &ComputedStyle,
        e: &Edges,
        m: &mut [f32; 4],
        auto: [bool; 4],
        cbw: f32,
        cb_rtl: bool,
        shrink: Option<(f32, f32)>,
    ) -> f32 {
        let hz = e.h();
        let specified = s.width.resolve(Some(cbw)).map(|w| {
            if s.border_box_sizing {
                (w - hz).max(0.0)
            } else {
                w
            }
        });
        let tentative = match (specified, shrink) {
            (Some(w), _) => w,
            (None, Some((min, max))) => {
                let avail = (cbw - m[1] - m[3] - hz).max(0.0);
                min.max(avail).min(max)
            }
            (None, None) => (cbw - m[1] - m[3] - hz).max(0.0),
        };
        let content = self.clamp_w(s, tentative, cbw);
        // CSS 2 §10.4 repeats the margin calculation with the constraining width.
        let definite = specified.is_some() || content != tentative;
        let bw = content + hz;
        if definite || shrink.is_some() {
            let rest = cbw - bw - m[1] - m[3];
            match (auto[3], auto[1]) {
                (true, true) if definite => {
                    let h = (rest / 2.0).max(0.0);
                    m[3] = h;
                    m[1] = rest - h;
                    if rest < 0.0 {
                        m[3] = 0.0;
                        m[1] = rest;
                    }
                }
                (true, false) => m[3] = rest,
                (false, true) => m[1] = rest,
                _ => {
                    // CSS 2 §10.3.3: in an over-constrained block, the used value of the
                    // margin in the containing block's inline-end direction is ignored.
                    if cb_rtl {
                        m[3] = cbw - bw - m[1];
                    } else {
                        m[1] = cbw - bw - m[3];
                    }
                }
            }
        }
        bw
    }

    pub fn clamp_w(&self, s: &ComputedStyle, w: f32, cbw: f32) -> f32 {
        let hz = |v: f32, s: &ComputedStyle| {
            if s.border_box_sizing {
                let (e, _) = edges(s, cbw);
                (v - e.h()).max(0.0)
            } else {
                v
            }
        };
        let mut w = w;
        if let Some(mx) = s.max_width.resolve(Some(cbw)) {
            w = w.min(hz(mx, s));
        }
        if let Some(mn) = s.min_width.resolve(Some(cbw)) {
            w = w.max(hz(mn, s));
        }
        w.max(0.0)
    }

    pub fn clamp_h(&self, s: &ComputedStyle, h: f32, cbh: Option<f32>, e: &Edges) -> f32 {
        let adj = |v: f32| {
            if s.border_box_sizing {
                (v - e.v()).max(0.0)
            } else {
                v
            }
        };
        let mut h = h;
        if let Some(mx) = s.max_height.resolve(cbh) {
            h = h.min(adj(mx));
        }
        if let Some(mn) = s.min_height.resolve(cbh) {
            h = h.max(adj(mn));
        }
        h.max(0.0)
    }

    /// Specified content-box height, if definite.
    pub fn specified_h(&self, s: &ComputedStyle, cbh: Option<f32>, e: &Edges) -> Option<f32> {
        s.height.resolve(cbh).map(|h| {
            if s.border_box_sizing {
                (h - e.v()).max(0.0)
            } else {
                h
            }
        })
    }

    // ---------- intrinsic sizes ----------

    /// (min-content, max-content) border-box width of `b` plus its horizontal margins
    /// (percentages treated as zero).
    pub fn intrinsic_outer(&mut self, b: BoxId) -> (f32, f32) {
        let s = self.style(b).clone();
        let (e, _) = edges(&s, 0.0);
        let extra = e.h() + e.m[1] + e.m[3];
        if let Some(w) = s.width.resolve(None) {
            let w = if s.border_box_sizing { w - e.h() } else { w };
            let w = self.clamp_w(&s, w, 0.0);
            return (w + extra, w + extra);
        }
        let (mn, mx) = self.intrinsic_content(b);
        let (mn, mx) = (self.clamp_w(&s, mn, 0.0), self.clamp_w(&s, mx, 0.0));
        (mn + extra, mx + extra)
    }

    /// Intrinsic content-box widths of `b`'s contents.
    pub fn intrinsic_content(&mut self, b: BoxId) -> (f32, f32) {
        if let Some(v) = self.intrinsic_cache.get(&b) {
            return *v;
        }
        let r = match &self.t.get(b).kind {
            BoxKind::Replaced { .. } => {
                let (w, _) = self.replaced_size(b, None, None);
                (w, w)
            }
            BoxKind::Table => self.table_intrinsic(b),
            BoxKind::Flex => self.flex_intrinsic(b),
            _ => {
                let kids = self.t.get(b).children.clone();
                let inline = kids
                    .iter()
                    .any(|k| !self.t.is_block_level(*k) && !self.t.is_out_of_flow(*k));
                if inline {
                    self.inline_intrinsic(b)
                } else {
                    let (mut mn, mut mx) = (0.0f32, 0.0f32);
                    let mut float_run = 0.0f32;
                    for k in kids {
                        let ks = self.style(k).clone();
                        if ks.out_of_flow() {
                            continue;
                        }
                        let (a, z) = self.intrinsic_outer(k);
                        mn = mn.max(a);
                        if ks.floats() {
                            float_run += z;
                            mx = mx.max(float_run);
                        } else {
                            float_run = 0.0;
                            mx = mx.max(z);
                        }
                    }
                    (mn, mx)
                }
            }
        };
        self.intrinsic_cache.insert(b, r);
        r
    }

    // ---------- replaced elements ----------

    /// Used content size of a replaced box (CSS 2.2 10.3.2 / 10.6.2).
    pub fn replaced_size(&mut self, b: BoxId, cbw: Option<f32>, cbh: Option<f32>) -> (f32, f32) {
        let s = self.style(b).clone();
        let (e, _) = edges(&s, cbw.unwrap_or(0.0));
        let intrinsic = match &self.t.get(b).kind {
            BoxKind::Replaced { intrinsic, .. } => *intrinsic,
            _ => None,
        };
        let adj_w = |w: f32| {
            if s.border_box_sizing {
                (w - e.h()).max(0.0)
            } else {
                w
            }
        };
        let adj_h = |h: f32| {
            if s.border_box_sizing {
                (h - e.v()).max(0.0)
            } else {
                h
            }
        };
        let w = s.width.resolve(cbw).map(adj_w);
        let h = s.height.resolve(cbh).map(adj_h);
        let (iw, ih) = intrinsic.unwrap_or((0.0, 0.0));
        let ratio = if ih > 0.0 { Some(iw / ih) } else { None };
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, ratio.map(|r| w / r).unwrap_or(ih)),
            (None, Some(h)) => (ratio.map(|r| h * r).unwrap_or(iw), h),
            (None, None) => {
                if intrinsic.is_some() {
                    (iw, ih)
                } else {
                    (0.0, 0.0)
                }
            }
        };
        let w = self.clamp_w(&s, w, cbw.unwrap_or(0.0));
        let h = self.clamp_h(&s, h, cbh, &e);
        (w, h)
    }

    // ---------- BFC roots ----------

    /// Lay out `b` as an independent formatting context with the given border-box width.
    /// The fragment's internal coordinates have the border-box top-left at (0, 0); `cbh` is
    /// the containing block height (for percentages); `avail_h` the used height if stretched.
    pub fn layout_bfc_root(
        &mut self,
        b: BoxId,
        border_w: f32,
        cbh: Option<f32>,
        stretch_h: Option<f32>,
    ) -> Fragment {
        let s = self.style(b).clone();
        let level = self.level_of(b);
        match self.t.get(b).kind.clone() {
            BoxKind::Table => return self.layout_table(b, border_w, cbh, level),
            BoxKind::Flex => return self.layout_flex(b, border_w, cbh, stretch_h, level),
            BoxKind::Replaced { image, .. } => {
                let (e, _) = edges(&s, border_w);
                let cw = (border_w - e.h()).max(0.0);
                let (_, h) = self.replaced_size(b, Some(cw), cbh);
                let mut f = box_frag(self.t, b, level, 0.0, 0.0, border_w, h + e.v());
                if let Some(i) = image {
                    f.children.push(Fragment {
                        kind: FragKind::Image { index: i },
                        x: e.b[3] + e.p[3],
                        y: e.b[0] + e.p[0],
                        w: cw,
                        h,
                        children: vec![],
                        baseline: None,
                    });
                }
                return f;
            }
            _ => {}
        }
        self.layout_flow_root(b, border_w, cbh, stretch_h, level)
    }

    /// Generic block container as an independent formatting context.
    pub fn layout_flow_root(
        &mut self,
        b: BoxId,
        border_w: f32,
        cbh: Option<f32>,
        stretch_h: Option<f32>,
        level: Level,
    ) -> Fragment {
        let s = self.style(b).clone();
        let (e, _) = edges(&s, border_w);
        let cw = (border_w - e.h()).max(0.0);
        let spec_h = self
            .specified_h(&s, cbh, &e)
            .or(stretch_h.map(|h| (h - e.v()).max(0.0)));
        let content_top = e.b[0] + e.p[0];
        let cb = Cb {
            x: e.b[3] + e.p[3],
            w: cw,
            h: spec_h.map(|h| self.clamp_h(&s, h, cbh, &e)),
            rtl: s.rtl,
        };
        let mut floats = Floats::default();
        let mut flow = Flow::new(content_top);
        let mut children = vec![];
        let baseline = self.layout_children(b, cb, &mut flow, &mut floats, &mut children);
        let content_end = flow.y + flow.strut.value();
        let auto_h = (content_end.max(floats.bottom()) - content_top).max(0.0);
        let h = match cb.h {
            Some(h) => h,
            None => self.clamp_h(&s, auto_h, cbh, &e),
        };
        let mut f = box_frag(self.t, b, level, 0.0, 0.0, border_w, h + e.v());
        f.children = children;
        f.baseline = baseline;
        f
    }

    pub fn level_of(&self, b: BoxId) -> Level {
        let s = self.style(b);
        if s.position != Position::Static {
            Level::Positioned
        } else if s.floats() {
            Level::Float
        } else if s.display.is_inline_level()
            || matches!(self.t.get(b).kind, BoxKind::Replaced { .. })
                && s.display == Display::Inline
        {
            Level::Inline
        } else {
            Level::Block
        }
    }

    /// Lay out the in-flow contents of block container `b` into `out` (BFC coordinates).
    /// Returns the first baseline (for inline-block baselines and table cells), if any.
    pub fn layout_children(
        &mut self,
        b: BoxId,
        cb: Cb,
        flow: &mut Flow,
        floats: &mut Floats,
        out: &mut Vec<Fragment>,
    ) -> Option<f32> {
        let kids = self.t.get(b).children.clone();
        let inline = kids
            .iter()
            .any(|k| !self.t.is_block_level(*k) && !self.t.is_out_of_flow(*k));
        if inline {
            return self.layout_inline(b, &kids, cb, flow, floats, out);
        }
        let mut last_baseline = None;
        for k in kids {
            let ks = self.style(k).clone();
            if ks.out_of_flow() {
                out.push(self.placeholder(k, cb.x, flow.peek()));
                continue;
            }
            if ks.floats() {
                let f = self.layout_float(k, cb, flow.peek(), floats);
                out.push(f);
                continue;
            }
            let f = self.layout_block(k, cb, flow, floats);
            if let Some(bl) = f.baseline {
                last_baseline = Some(f.y + bl);
            }
            self.max_bottom = self.max_bottom.max(f.y + f.h);
            out.push(f);
        }
        last_baseline
    }

    /// Place a float (CSS 2.2 9.5.1) with its top no higher than `y_min`.
    pub fn layout_float(&mut self, k: BoxId, cb: Cb, y_min: f32, floats: &mut Floats) -> Fragment {
        let ks = self.style(k).clone();
        let (e, auto) = edges(&ks, cb.w);
        let mut m = e.m;
        for i in [1, 3] {
            if auto[i] {
                m[i] = 0.0;
            }
        }
        let shrink =
            if ks.width == Lpa::Auto && !matches!(self.t.get(k).kind, BoxKind::Replaced { .. }) {
                Some(self.intrinsic_content(k))
            } else {
                None
            };
        let bw = if matches!(self.t.get(k).kind, BoxKind::Replaced { .. }) {
            self.replaced_size(k, Some(cb.w), cb.h).0 + e.h()
        } else {
            let mut mm = m;
            self.used_block_width(&ks, &e, &mut mm, [false; 4], cb.w, cb.rtl, shrink)
        };
        let mut f = self.layout_bfc_root(k, bw, cb.h, None);
        let mut y_min = y_min;
        if let Some(c) = floats.clear_y(ks.clear) {
            y_min = y_min.max(c);
        }
        let ow = bw + m[1] + m[3];
        let oh = f.h + m[0] + m[2];
        let (x, y) = floats.place(ks.float == Float::Left, ow, oh, y_min, cb.x, cb.x + cb.w);
        f.x = x + m[3];
        f.y = y + m[0];
        self.apply_relative(k, &mut f, cb.w, cb.h);
        f
    }

    /// In-flow block-level box `b` in a BFC (positions in BFC coordinates).
    pub fn layout_block(
        &mut self,
        b: BoxId,
        cb: Cb,
        flow: &mut Flow,
        floats: &mut Floats,
    ) -> Fragment {
        let s = self.style(b).clone();
        let (e, auto) = edges(&s, cb.w);
        let mut m = e.m;
        let level = self.level_of(b);
        // Clearance (CSS 2.2 9.5.2): computed against floats in this BFC.
        let clear_to = floats.clear_y(s.clear);
        let bfc = self.is_bfc_root(b);
        if bfc {
            flow.strut.add(m[0]);
            let mut top = flow.peek();
            if let Some(c) = clear_to {
                if top < c {
                    top = c;
                }
            }
            flow.resolve();
            let is_replaced = matches!(self.t.get(b).kind, BoxKind::Replaced { .. });
            let shrink = if matches!(self.t.get(b).kind, BoxKind::Table) && s.width == Lpa::Auto {
                let (mn, mx) = self.intrinsic_content(b);
                Some((mn, mx))
            } else {
                None
            };
            let mut avail_l;
            let mut avail_w;
            // A BFC root's border box must not overlap floats: move down until it fits.
            let mut bw;
            let mut frag;
            loop {
                let (l, r) = floats.band(top, 1.0, cb.x, cb.x + cb.w);
                let narrowed = l > cb.x + 0.01 || r < cb.x + cb.w - 0.01;
                avail_l = if narrowed { l } else { cb.x };
                avail_w = if narrowed { r - l } else { cb.w };
                let mut mm = m;
                bw = if is_replaced {
                    self.replaced_size(b, Some(cb.w), cb.h).0 + e.h()
                } else {
                    self.used_block_width(
                        &s,
                        &e,
                        &mut mm,
                        auto,
                        if narrowed { avail_w } else { cb.w },
                        cb.rtl,
                        shrink,
                    )
                };
                frag = self.layout_bfc_root(b, bw, cb.h, None);
                let fits = !narrowed || bw + mm[1].max(0.0) + mm[3].max(0.0) <= avail_w + 0.01;
                if fits {
                    m = mm;
                    break;
                }
                match floats.next_edge(top) {
                    Some(n) => top = n,
                    None => {
                        m = mm;
                        break;
                    }
                }
            }
            let _ = avail_w;
            frag.x = avail_l
                + if is_replaced {
                    self.replaced_margin_left(&s, &e, auto, cb.w, bw)
                } else {
                    m[3]
                };
            frag.y = top;
            flow.y = top + frag.h;
            flow.first_res.get_or_insert(top);
            flow.strut = Strut::of(m[2]);
            self.apply_relative(b, &mut frag, cb.w, cb.h);
            return frag;
        }
        let bw = self.used_block_width(&s, &e, &mut m, auto, cb.w, cb.rtl, None);
        let x = cb.x + m[3];
        let collapse_top = e.b[0] == 0.0
            && e.p[0] == 0.0
            && clear_to.is_none_or(|c| flow.y + Strut::of(m[0]).value() >= c);
        let saved_first = flow.first_res.take();
        let spec_h = self.specified_h(&s, cb.h, &e);
        let child_cbh = spec_h.map(|h| self.clamp_h(&s, h, cb.h, &e));
        let mut children = vec![];
        let top;
        let content_top;
        let mut child_flow_owned;
        let use_shared = collapse_top;
        if use_shared {
            flow.strut.add(m[0]);
            if let Some(c) = clear_to {
                if flow.peek() < c {
                    // Clearance: the element's top border edge is placed at the clearance.
                    flow.y = c;
                    flow.strut = Strut::default();
                }
            }
            // Children share the parent's flow: the first resolution fixes our top.
            let cb2 = Cb {
                x: x + e.b[3] + e.p[3],
                w: (bw - e.h()).max(0.0),
                h: child_cbh,
                rtl: s.rtl,
            };
            let bl = self.layout_children(b, cb2, flow, floats, &mut children);
            let resolved = flow.first_res;
            let collapses_bottom = e.b[2] == 0.0
                && e.p[2] == 0.0
                && spec_h.is_none()
                && s.min_height.resolve(cb.h).unwrap_or(0.0) <= 0.0;
            if !collapses_bottom {
                flow.resolve();
            }
            top = flow.first_res.or(resolved).unwrap_or_else(|| flow.peek());
            content_top = top;
            let content_end = if collapses_bottom {
                flow.y.max(top)
            } else {
                flow.y
            };
            let auto_h = (content_end - content_top).max(0.0);
            let h = match child_cbh {
                Some(h) => h,
                None => self.clamp_h(&s, auto_h, cb.h, &e),
            };
            let bottom = top + h + e.v();
            if collapses_bottom && (h - auto_h).abs() < 0.01 {
                // Bottom margin collapses with the last child's (already in the strut).
                if flow.first_res.is_none() {
                    // Collapsed through: nothing resolved.
                } else {
                    flow.y = bottom;
                }
                flow.strut.add(m[2]);
            } else {
                flow.y = bottom;
                flow.strut = Strut::of(m[2]);
                flow.first_res.get_or_insert(top);
            }
            let mut f = box_frag(self.t, b, level, x, top, bw, h + e.v());
            f.children = children;
            for c in &mut f.children {
                c.x -= x;
                c.y -= top;
            }
            f.baseline = bl.map(|v| v - top);
            flow.first_res = saved_first.or(flow.first_res);
            self.apply_relative(b, &mut f, cb.w, cb.h);
            return f;
        }
        // Non-collapsible top: resolve now.
        flow.strut.add(m[0]);
        let mut t = flow.resolve();
        if let Some(c) = clear_to {
            if t < c {
                t = c;
                flow.y = c;
            }
        }
        top = t;
        content_top = top + e.b[0] + e.p[0];
        child_flow_owned = Flow::new(content_top);
        let cb2 = Cb {
            x: x + e.b[3] + e.p[3],
            w: (bw - e.h()).max(0.0),
            h: child_cbh,
            rtl: s.rtl,
        };
        let bl = self.layout_children(b, cb2, &mut child_flow_owned, floats, &mut children);
        let collapses_bottom = e.b[2] == 0.0
            && e.p[2] == 0.0
            && spec_h.is_none()
            && s.min_height.resolve(cb.h).unwrap_or(0.0) <= 0.0;
        let content_end = if collapses_bottom {
            child_flow_owned.y
        } else {
            child_flow_owned.resolve()
        };
        let auto_h = (content_end - content_top).max(0.0);
        let h = match child_cbh {
            Some(h) => h,
            None => self.clamp_h(&s, auto_h, cb.h, &e),
        };
        let bottom = top + h + e.v();
        flow.y = bottom;
        if collapses_bottom && (h - auto_h).abs() < 0.01 {
            let mut st = child_flow_owned.strut;
            st.add(m[2]);
            flow.strut = st;
        } else {
            flow.strut = Strut::of(m[2]);
        }
        let mut f = box_frag(self.t, b, level, x, top, bw, h + e.v());
        f.children = children;
        for c in &mut f.children {
            c.x -= x;
            c.y -= top;
        }
        f.baseline = bl.map(|v| v - top);
        flow.first_res = saved_first.or(Some(top));
        self.apply_relative(b, &mut f, cb.w, cb.h);
        f
    }

    fn replaced_margin_left(
        &self,
        s: &ComputedStyle,
        e: &Edges,
        auto: [bool; 4],
        cbw: f32,
        bw: f32,
    ) -> f32 {
        let rest = cbw - bw - e.m[1] - e.m[3];
        match (auto[3], auto[1]) {
            (true, true) => (rest + e.m[1] + e.m[3]) / 2.0 - 0.0,
            (true, false) => rest + e.m[3],
            _ => {
                let _ = s;
                e.m[3]
            }
        }
    }

    // ---------- positioning ----------

    /// Relative positioning offset (CSS 2.2 9.4.3).
    pub fn apply_relative(&mut self, b: BoxId, f: &mut Fragment, cbw: f32, cbh: Option<f32>) {
        let s = self.style(b);
        let (dx, dy) = rel_offset(&s, cbw, cbh);
        f.x += dx;
        f.y += dy;
    }

    /// Second pass: replace abspos placeholders by laid-out boxes positioned against their
    /// containing blocks (nearest positioned ancestor's padding box, or the initial
    /// containing block / viewport).
    fn resolve_abspos(&mut self, root: &mut Fragment) {
        for _round in 0..64 {
            let mut found: Option<(Vec<usize>, usize, f32, f32)> = None;
            fn find(
                f: &Fragment,
                path: &mut Vec<usize>,
                ox: f32,
                oy: f32,
                out: &mut Option<(Vec<usize>, usize, f32, f32)>,
            ) {
                if out.is_some() {
                    return;
                }
                for (i, c) in f.children.iter().enumerate() {
                    if let FragKind::Box { name, .. } = &c.kind {
                        if let Some(id) = name.strip_prefix(ABS_PLACEHOLDER) {
                            let b: usize = id.parse().unwrap_or(0);
                            let mut p = path.clone();
                            p.push(i);
                            *out = Some((p, b, ox + c.x, oy + c.y));
                            return;
                        }
                    }
                    path.push(i);
                    find(c, path, ox + c.x, oy + c.y, out);
                    path.pop();
                    if out.is_some() {
                        return;
                    }
                }
            }
            find(root, &mut vec![], root.x, root.y, &mut found);
            let Some((path, b, sx, sy)) = found else {
                return;
            };
            // Containing block: deepest positioned ancestor fragment on the path.
            let fixed = self.style(b).position == Position::Fixed;
            let mut cb_idx: Option<usize> = None; // index into path prefix length
            let mut cur = &*root;
            let mut chain: Vec<(f32, f32, &Fragment)> = vec![(root.x, root.y, root)];
            for (depth, &i) in path[..path.len() - 1].iter().enumerate() {
                let (px, py, _) = *chain.last().unwrap();
                cur = &cur.children[i];
                chain.push((px + cur.x, py + cur.y, cur));
                let _ = depth;
            }
            if !fixed {
                for (k, (_, _, fr)) in chain.iter().enumerate().rev() {
                    if let FragKind::Box { style, .. } = &fr.kind {
                        if style.position != Position::Static {
                            cb_idx = Some(k);
                            break;
                        }
                    }
                }
            }
            let (cbx, cby, cbw, cbh) = match cb_idx {
                Some(k) => {
                    let (x, y, fr) = chain[k];
                    let st = match &fr.kind {
                        FragKind::Box { style, .. } => style.clone(),
                        _ => unreachable!(),
                    };
                    (
                        x + st.border_width[3],
                        y + st.border_width[0],
                        (fr.w - st.border_width[1] - st.border_width[3]).max(0.0),
                        (fr.h - st.border_width[0] - st.border_width[2]).max(0.0),
                    )
                }
                None => (0.0, 0.0, self.ctx.viewport_w, self.ctx.viewport_h),
            };
            let mut f = self.layout_abs(b, cbw, cbh, sx - cbx, sy - cby);
            // Attach to the containing block fragment (or root) in its coordinates.
            let target_depth = cb_idx.unwrap_or(0);
            let (tx, ty, _) = chain[target_depth];
            f.x += cbx - tx;
            f.y += cby - ty;
            // Remove placeholder.
            {
                let mut p = &mut *root;
                for &i in &path[..path.len() - 1] {
                    p = &mut p.children[i];
                }
                p.children.remove(*path.last().unwrap());
            }
            // Re-resolve the containing block from the root: placeholder removal only
            // shifted indices inside the placeholder's parent subtree, which is at or
            // below the target, so the target's own path prefix is still valid.
            let mut target = &mut *root;
            for &step_i in &path[..target_depth] {
                target = &mut target.children[step_i];
            }
            // DOM-order insertion. Let `rel` be the placeholder's ancestor child
            // index within the target (the chain child), adjusted for the removal
            // when the placeholder was a direct child of the target. The resolved
            // box goes immediately after that child *and* after every positioned
            // sibling already resolved for an earlier placeholder inside it: those
            // occupy the slots right after the chain child, so we scan past the
            // run of positioned siblings following it while their count stays
            // below the number of preceding placeholders… simpler and exact:
            // resolved abspos boxes were inserted after their own chain children,
            // so all boxes that must precede this one are exactly the target's
            // children up to and including the last positioned sibling whose
            // chain child precedes ours. Chain children are in DOM order, and the
            // placeholder search is depth-first, so earlier resolutions in this
            // same subtree all belong before us: insert after the positioned run
            // that follows the chain child, which are precisely those.
            self.max_bottom = self.max_bottom.max(cby + f.y - (cby - ty) + f.h);
            let direct = target_depth + 1 == path.len();
            let at = if direct {
                // Placeholder was a direct child at index path[target_depth] of the
                // target; after its removal that slot is the correct insertion
                // point (later siblings shifted left into it, and painting order
                // among positioned siblings is tree order).
                (*path.last().unwrap()).min(target.children.len())
            } else {
                let chain_idx = path[target_depth];
                let mut a = (chain_idx + 1).min(target.children.len());
                while a < target.children.len() {
                    let is_pos = matches!(&target.children[a].kind, FragKind::Box { style, .. } if style.position != Position::Static);
                    if is_pos {
                        a += 1;
                    } else {
                        break;
                    }
                }
                a
            };
            target.children.insert(at, f);
        }
        self.note("absolute positioning nesting deeper than 64");
    }

    /// Absolutely positioned box in a containing block of `cbw`x`cbh` (padding box), static
    /// position (sx, sy) relative to it. Returns the fragment positioned relative to the CB.
    fn layout_abs(&mut self, b: BoxId, cbw: f32, cbh: f32, sx: f32, sy: f32) -> Fragment {
        let s = self.style(b).clone();
        let (e, auto) = edges(&s, cbw);
        let [t, r, btm, l] = s.inset;
        let (l, r) = (l.resolve(Some(cbw)), r.resolve(Some(cbw)));
        let (t, btm) = (t.resolve(Some(cbh)), btm.resolve(Some(cbh)));
        let replaced = matches!(self.t.get(b).kind, BoxKind::Replaced { .. });
        let hz = e.h();
        let width = if replaced {
            Some(self.replaced_size(b, Some(cbw), Some(cbh)).0)
        } else {
            s.width.resolve(Some(cbw)).map(|w| {
                if s.border_box_sizing {
                    (w - hz).max(0.0)
                } else {
                    w
                }
            })
        };
        let mut ml = if auto[3] { 0.0 } else { e.m[3] };
        let mut mr = if auto[1] { 0.0 } else { e.m[1] };
        // CSS 2.2 10.3.7
        let content_w = match (l, width, r) {
            (Some(l), Some(w), Some(r)) => {
                let rest = cbw - l - r - w - hz;
                if auto[3] && auto[1] {
                    if rest >= 0.0 {
                        ml = rest / 2.0;
                        mr = rest - ml;
                    } else {
                        ml = 0.0;
                        mr = rest;
                    }
                } else if auto[3] {
                    ml = rest - mr;
                } else if auto[1] {
                    mr = rest - ml;
                }
                w
            }
            (_, Some(w), _) => w,
            (Some(l), None, Some(r)) => (cbw - l - r - ml - mr - hz).max(0.0),
            _ => {
                let avail = match (l, r) {
                    (Some(l), None) => cbw - l,
                    (None, Some(r)) => cbw - r,
                    _ => cbw - sx,
                };
                let (mn, mx) = self.intrinsic_content(b);
                mn.max((avail - ml - mr - hz).max(0.0)).min(mx)
            }
        };
        let content_w = self.clamp_w(&s, content_w, cbw);
        let bw = content_w + hz;
        let x = match (l, r) {
            (Some(l), _) => l + ml,
            (None, Some(r)) => cbw - r - mr - bw,
            (None, None) => sx + ml,
        };
        let spec_h = if replaced {
            Some(self.replaced_size(b, Some(cbw), Some(cbh)).1)
        } else {
            self.specified_h(&s, Some(cbh), &e)
        };
        let stretch = match (t, spec_h, btm) {
            (Some(t), None, Some(bm)) if !replaced => {
                let mt = if auto[0] { 0.0 } else { e.m[0] };
                let mb = if auto[2] { 0.0 } else { e.m[2] };
                Some((cbh - t - bm - mt - mb).max(0.0))
            }
            _ => None,
        };
        let mut f = self.layout_bfc_root(b, bw, Some(cbh), stretch);
        let h = f.h;
        let mut mt = if auto[0] { 0.0 } else { e.m[0] };
        let mut mb = if auto[2] { 0.0 } else { e.m[2] };
        let y = match (t, btm) {
            (Some(t), Some(bm)) if spec_h.is_some() => {
                let rest = cbh - t - bm - h - mt - mb;
                if auto[0] && auto[2] {
                    mt = rest / 2.0;
                } else if auto[0] {
                    mt = rest;
                } else if auto[2] {
                    mb = rest;
                }
                let _ = mb;
                t + mt
            }
            (Some(t), _) => t + mt,
            (None, Some(bm)) => cbh - bm - mb - h,
            (None, None) => sy + mt,
        };
        f.x = x;
        f.y = y;
        f
    }
}

/// Relative positioning offset (CSS 2.2 9.4.3) for a style; zero unless position: relative.
pub(crate) fn rel_offset(s: &ComputedStyle, cbw: f32, cbh: Option<f32>) -> (f32, f32) {
    if !matches!(s.position, Position::Relative) {
        return (0.0, 0.0);
    }
    let [t, r, btm, l] = s.inset;
    let dx = match (l.resolve(Some(cbw)), r.resolve(Some(cbw))) {
        (Some(l), Some(r)) => {
            if s.rtl {
                -r
            } else {
                l
            }
        }
        (Some(l), None) => l,
        (None, Some(r)) => -r,
        (None, None) => 0.0,
    };
    let dy = match (t.resolve(cbh), btm.resolve(cbh)) {
        (Some(t), _) => t,
        (None, Some(b)) => -b,
        (None, None) => 0.0,
    };
    (dx, dy)
}
