//! Block and inline layout (CSS 2.2 visual formatting model, normal flow subset) and display lists.
//! Supported/unsupported behavior is listed in docs/implementation-status.md; anything not
//! implemented that the input uses is reported in `Layout::unsupported`.
#![forbid(unsafe_code)]

use aeris_dom::{Document, NodeData, NodeId};
pub use aeris_style::Rgba;
use aeris_style::{
    BorderStyle, ComputedStyle, Context, Display, Lpa, Styles, TextAlign, WhiteSpace,
};

// ---------- text interface ----------

#[derive(Debug, Clone, PartialEq)]
pub struct FontKey {
    pub families: Vec<String>,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    /// Distance from baseline to top of the em box / ascender, positive px.
    pub ascent: f32,
    /// Distance from baseline to bottom, positive px.
    pub descent: f32,
}

/// A positioned glyph. `font` is an opaque index understood by the shaper that produced it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub font: u32,
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shaped {
    pub width: f32,
    pub glyphs: Vec<Glyph>,
}

/// Receives glyph outlines in font units (y up).
pub trait OutlineSink {
    fn move_to(&mut self, x: f32, y: f32);
    fn line_to(&mut self, x: f32, y: f32);
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32);
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32);
    fn close(&mut self);
}

/// Source of glyph outlines for the rasterizer, keyed by `Glyph::font`/`Glyph::id`.
pub trait GlyphOutlines {
    /// Font units per em, or None for an unknown font index.
    fn units_per_em(&self, font: u32) -> Option<f32>;
    /// Emit the outline; returns false if the glyph has no outline (e.g. space) or is unknown.
    fn outline(&self, font: u32, glyph: u16, sink: &mut dyn OutlineSink) -> bool;
}

pub trait Shaper {
    fn shape(&self, text: &str, key: &FontKey) -> Shaped;
    fn metrics(&self, key: &FontKey) -> FontMetrics;
}

/// Deterministic test metrics modeled on the Ahem font: every character is 1em wide,
/// ascent 0.8em, descent 0.2em. Used by layout tests so results never depend on system fonts.
pub struct AhemShaper;

impl Shaper for AhemShaper {
    fn shape(&self, text: &str, key: &FontKey) -> Shaped {
        let mut glyphs = vec![];
        let mut x = 0.0;
        for c in text.chars() {
            glyphs.push(Glyph {
                font: 0,
                id: if c == ' ' { 0 } else { 1 },
                x,
                y: 0.0,
            });
            x += key.size;
        }
        Shaped { width: x, glyphs }
    }
    fn metrics(&self, key: &FontKey) -> FontMetrics {
        FontMetrics {
            ascent: key.size * 0.8,
            descent: key.size * 0.2,
        }
    }
}

// ---------- fragments ----------

#[derive(Debug, Clone, PartialEq)]
pub struct BoxPaint {
    pub background: Rgba,
    pub border_width: [f32; 4],
    pub border_color: [Rgba; 4],
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FragKind {
    Block {
        node: NodeId,
        name: String,
        paint: BoxPaint,
    },
    Line,
    /// `y` of the fragment is the baseline; `w` the advance width.
    Text {
        text: String,
        glyphs: Vec<Glyph>,
        size: f32,
        color: Rgba,
        underline: bool,
        visible: bool,
    },
    /// Background of an inline box on one line.
    InlineBg {
        color: Rgba,
    },
}

/// Positions are relative to the parent fragment's origin (block: border-box top-left;
/// line: line-box top-left).
#[derive(Debug, Clone, PartialEq)]
pub struct Fragment {
    pub kind: FragKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub children: Vec<Fragment>,
}

pub struct Layout {
    pub root: Option<Fragment>,
    pub width: f32,
    pub height: f32,
    pub canvas_background: Rgba,
    canvas_bg_source: Option<NodeId>,
    pub unsupported: Vec<String>,
}

fn f(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    let s = format!("{r:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

impl Layout {
    /// Deterministic dump with absolute coordinates, used by tests and the CLI.
    pub fn dump(&self) -> String {
        fn walk(fr: &Fragment, ox: f32, oy: f32, depth: usize, out: &mut String) {
            let (x, y) = (ox + fr.x, oy + fr.y);
            out.push_str(&"  ".repeat(depth));
            match &fr.kind {
                FragKind::Block { name, .. } => out.push_str(&format!(
                    "block <{name}> {},{} {}x{}\n",
                    f(x),
                    f(y),
                    f(fr.w),
                    f(fr.h)
                )),
                FragKind::Line => {
                    out.push_str(&format!("line {},{} {}x{}\n", f(x), f(y), f(fr.w), f(fr.h)))
                }
                FragKind::Text { text, .. } => {
                    out.push_str(&format!("text {:?} {},{} {}\n", text, f(x), f(y), f(fr.w)))
                }
                FragKind::InlineBg { .. } => out.push_str(&format!(
                    "inline-bg {},{} {}x{}\n",
                    f(x),
                    f(y),
                    f(fr.w),
                    f(fr.h)
                )),
            }
            for c in &fr.children {
                walk(c, x, y, depth + 1, out);
            }
        }
        let mut out = String::new();
        if let Some(r) = &self.root {
            walk(r, 0.0, 0.0, 0, &mut out);
        }
        out
    }
}

// ---------- engine ----------

#[derive(Debug, Clone, Copy, Default)]
struct Margin {
    pos: f32,
    neg: f32,
}
impl Margin {
    fn of(v: f32) -> Self {
        if v >= 0.0 {
            Margin { pos: v, neg: 0.0 }
        } else {
            Margin { pos: 0.0, neg: v }
        }
    }
    fn with(self, o: Margin) -> Self {
        Margin {
            pos: self.pos.max(o.pos),
            neg: self.neg.min(o.neg),
        }
    }
    fn resolve(self) -> f32 {
        self.pos + self.neg
    }
}

enum Child {
    Block(NodeId),
    Inline(Vec<InlineItem>),
}

#[derive(Clone)]
enum InlineItem {
    Text {
        text: String,
        el: NodeId,
        underline: bool,
    },
    Br,
    Start(NodeId),
    End(NodeId),
}

#[derive(Clone)]
enum Atom {
    Word {
        el: NodeId,
        text: String,
        shaped: Shaped,
        underline: bool,
    },
    Space {
        el: NodeId,
        preserved: bool,
        shaped: Shaped,
        underline: bool,
    },
    Break,
    Start(NodeId),
    End(NodeId),
}

struct BlockOut {
    frag: Fragment,
    mt: Margin,
    mb: Margin,
    ml: f32,
    through: bool,
}

const REPLACED_OR_CONTROL: &[&str] = &[
    "img", "video", "audio", "canvas", "iframe", "embed", "object", "svg", "math", "input",
    "textarea", "select", "button", "meter", "progress",
];

struct Engine<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    shaper: &'a dyn Shaper,
    unsupported: Vec<String>,
}

fn font_key(s: &ComputedStyle) -> FontKey {
    FontKey {
        families: s.font_family.clone(),
        size: s.font_size,
        weight: s.font_weight,
        italic: s.italic,
    }
}

fn resolve(l: Lpa, cb: f32) -> Option<f32> {
    match l {
        Lpa::Px(p) => Some(p),
        Lpa::Percent(p) => Some(cb * p / 100.0),
        Lpa::Auto => None,
    }
}

impl<'a> Engine<'a> {
    fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.unsupported.contains(&s) {
            self.unsupported.push(s);
        }
    }
    fn style(&self, id: NodeId) -> &'a ComputedStyle {
        self.styles
            .get(id)
            .expect("every element has a computed style")
    }

    fn collect_children(&mut self, el: NodeId) -> Vec<Child> {
        let mut out = vec![];
        let mut run: Vec<InlineItem> = vec![];
        let ul = self.style(el).underline;
        let kids = self.doc.node(el).unwrap().children.clone();
        for c in kids {
            match &self.doc.node(c).unwrap().data {
                NodeData::Text(t) => run.push(InlineItem::Text {
                    text: t.clone(),
                    el,
                    underline: ul,
                }),
                NodeData::Element { name, .. } => {
                    let name = name.clone();
                    let st = self.style(c);
                    match st.display {
                        Display::None => {}
                        Display::Block | Display::ListItem | Display::InlineBlock => {
                            if st.display == Display::ListItem {
                                self.note("list markers");
                            }
                            if st.display == Display::InlineBlock {
                                self.note("display: inline-block (laid out as block)");
                            }
                            if matches!(
                                name.as_str(),
                                "table"
                                    | "caption"
                                    | "thead"
                                    | "tbody"
                                    | "tfoot"
                                    | "tr"
                                    | "td"
                                    | "th"
                                    | "colgroup"
                            ) {
                                self.note("table layout (table parts laid out as blocks)");
                            }
                            if !run.is_empty() {
                                out.push(Child::Inline(std::mem::take(&mut run)));
                            }
                            out.push(Child::Block(c));
                        }
                        Display::Inline => self.collect_inline(c, &name, ul, &mut run),
                    }
                }
                _ => {}
            }
        }
        if !run.is_empty() {
            out.push(Child::Inline(run));
        }
        out
    }

    fn collect_inline(
        &mut self,
        el: NodeId,
        name: &str,
        parent_ul: bool,
        run: &mut Vec<InlineItem>,
    ) {
        if REPLACED_OR_CONTROL.contains(&name) {
            self.note(format!("replaced element <{name}>"));
            return;
        }
        if name == "br" {
            run.push(InlineItem::Br);
            return;
        }
        let st = self.style(el);
        if st
            .padding
            .iter()
            .chain(st.margin.iter())
            .any(|p| !matches!(p, Lpa::Px(v) if *v == 0.0))
            || st.border_width.iter().any(|w| *w > 0.0)
        {
            self.note("inline box margins/borders/padding");
        }
        let ul = parent_ul || st.underline;
        run.push(InlineItem::Start(el));
        let kids = self.doc.node(el).unwrap().children.clone();
        for c in kids {
            match &self.doc.node(c).unwrap().data {
                NodeData::Text(t) => run.push(InlineItem::Text {
                    text: t.clone(),
                    el,
                    underline: ul,
                }),
                NodeData::Element { name, .. } => {
                    let name = name.clone();
                    match self.style(c).display {
                        Display::None => {}
                        Display::Inline => self.collect_inline(c, &name, ul, run),
                        _ => {
                            self.note("block-level box inside inline (laid out inline)");
                            self.collect_inline(c, &name, ul, run)
                        }
                    }
                }
                _ => {}
            }
        }
        run.push(InlineItem::End(el));
    }

    fn atoms(&mut self, items: &[InlineItem]) -> Vec<Atom> {
        let mut out: Vec<Atom> = vec![];
        let mut prev_space = true;
        for it in items {
            match it {
                InlineItem::Start(e) => out.push(Atom::Start(*e)),
                InlineItem::End(e) => out.push(Atom::End(*e)),
                InlineItem::Br => {
                    out.push(Atom::Break);
                    prev_space = true;
                }
                InlineItem::Text {
                    text,
                    el,
                    underline,
                } => {
                    let st = self.style(*el);
                    let key = font_key(st);
                    let ws = st.white_space;
                    let mut word = String::new();
                    let flush = |word: &mut String, out: &mut Vec<Atom>, me: &Engine| {
                        if !word.is_empty() {
                            let shaped = me.shaper.shape(word, &key);
                            out.push(Atom::Word {
                                el: *el,
                                text: std::mem::take(word),
                                shaped,
                                underline: *underline,
                            });
                        }
                    };
                    for ch in text.chars() {
                        let is_ws = matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c');
                        if !is_ws {
                            word.push(ch);
                            prev_space = false;
                            continue;
                        }
                        flush(&mut word, &mut out, self);
                        match ws {
                            WhiteSpace::Pre | WhiteSpace::PreWrap => {
                                if ch == '\n' {
                                    out.push(Atom::Break);
                                } else if ch != '\r' {
                                    let n = if ch == '\t' { 8 } else { 1 };
                                    let shaped = self.shaper.shape(&" ".repeat(n), &key);
                                    out.push(Atom::Space {
                                        el: *el,
                                        preserved: true,
                                        shaped,
                                        underline: *underline,
                                    });
                                }
                                prev_space = false;
                            }
                            WhiteSpace::PreLine if ch == '\n' => {
                                if matches!(
                                    out.last(),
                                    Some(Atom::Space {
                                        preserved: false,
                                        ..
                                    })
                                ) {
                                    out.pop();
                                }
                                out.push(Atom::Break);
                                prev_space = true;
                            }
                            _ => {
                                if !prev_space {
                                    let shaped = self.shaper.shape(" ", &key);
                                    out.push(Atom::Space {
                                        el: *el,
                                        preserved: false,
                                        shaped,
                                        underline: *underline,
                                    });
                                }
                                prev_space = true;
                            }
                        }
                    }
                    flush(&mut word, &mut out, self);
                }
            }
        }
        out
    }

    /// Lay out an inline formatting context. Returns line fragments (y relative to the first line).
    fn layout_inline(
        &mut self,
        items: &[InlineItem],
        width: f32,
        container: NodeId,
    ) -> Vec<Fragment> {
        let atoms = self.atoms(items);
        // Break into lines: (atoms, ended_by_forced_break)
        let mut lines: Vec<Vec<Atom>> = vec![];
        let mut cur: Vec<Atom> = vec![];
        let mut cur_w = 0.0;
        let mut has_content = false;
        let strip_trailing = |line: &mut Vec<Atom>| {
            // Collapsible trailing spaces are removed (markers may sit after them).
            let mut i = line.len();
            while i > 0 {
                match &line[i - 1] {
                    Atom::Space {
                        preserved: false, ..
                    } => {
                        line.remove(i - 1);
                    }
                    Atom::Start(_) | Atom::End(_) => {}
                    _ => break,
                }
                i -= 1;
            }
        };
        for a in atoms {
            match &a {
                Atom::Start(_) | Atom::End(_) => cur.push(a),
                Atom::Break => {
                    strip_trailing(&mut cur);
                    cur.push(a);
                    lines.push(std::mem::take(&mut cur));
                    cur_w = 0.0;
                    has_content = false;
                }
                Atom::Space {
                    preserved, shaped, ..
                } => {
                    if !has_content && !preserved {
                        continue;
                    }
                    cur_w += shaped.width;
                    has_content = true;
                    cur.push(a);
                }
                Atom::Word { el, shaped, .. } => {
                    let wrap = matches!(
                        self.style(*el).white_space,
                        WhiteSpace::Normal | WhiteSpace::PreWrap | WhiteSpace::PreLine
                    );
                    let w = shaped.width;
                    if wrap && has_content && cur_w + w > width {
                        strip_trailing(&mut cur);
                        // Open markers stay with the new line; End markers already pushed stay.
                        lines.push(std::mem::take(&mut cur));
                        cur_w = 0.0;
                    }
                    cur_w += w;
                    has_content = true;
                    cur.push(a);
                }
            }
        }
        if has_content {
            strip_trailing(&mut cur);
            lines.push(cur);
        }

        let cst = self.style(container);
        let strut_key = font_key(cst);
        let strut_m = self.shaper.metrics(&strut_key);
        let align = cst.text_align;
        if align == TextAlign::Justify {
            self.note("text-align: justify (rendered as left)");
        }
        let mut out = vec![];
        let mut y = 0.0;
        let mut open: Vec<NodeId> = vec![];
        for line in lines {
            // Vertical metrics: baseline at 0, track extents.
            let extent = |m: FontMetrics, lh: f32| {
                let half = (lh - (m.ascent + m.descent)) / 2.0;
                (-(m.ascent + half), m.descent + half)
            };
            let (mut top, mut bottom) = extent(strut_m, cst.line_height_px());
            let mut line_w = 0.0;
            for a in &line {
                match a {
                    Atom::Word { el, shaped, .. } | Atom::Space { el, shaped, .. } => {
                        let st = self.style(*el);
                        let (t, b) =
                            extent(self.shaper.metrics(&font_key(st)), st.line_height_px());
                        top = f32::min(top, t);
                        bottom = f32::max(bottom, b);
                        line_w += shaped.width;
                    }
                    Atom::Start(e) => {
                        let st = self.style(*e);
                        let (t, b) =
                            extent(self.shaper.metrics(&font_key(st)), st.line_height_px());
                        top = f32::min(top, t);
                        bottom = f32::max(bottom, b);
                    }
                    _ => {}
                }
            }
            let baseline = -top;
            let h = bottom - top;
            let mut x = match align {
                TextAlign::Left | TextAlign::Justify => 0.0,
                TextAlign::Right => (width - line_w).max(0.0),
                TextAlign::Center => ((width - line_w) / 2.0).max(0.0),
            };
            let mut frags = vec![];
            // Inline background ranges for spans open on this line: (node, min_x, max_x).
            let mut ranges: Vec<(NodeId, f32, f32)> =
                open.iter().map(|n| (*n, f32::MAX, f32::MIN)).collect();
            for a in &line {
                match a {
                    Atom::Start(e) => {
                        open.push(*e);
                        ranges.push((*e, f32::MAX, f32::MIN));
                    }
                    Atom::End(e) => {
                        if let Some(p) = open.iter().rposition(|n| n == e) {
                            open.remove(p);
                        }
                    }
                    Atom::Word {
                        el,
                        shaped,
                        underline,
                        ..
                    }
                    | Atom::Space {
                        el,
                        shaped,
                        underline,
                        ..
                    } => {
                        let text = match a {
                            Atom::Word { text, .. } => text.clone(),
                            _ => " ".repeat(shaped.glyphs.len().max(1)),
                        };
                        let st = self.style(*el);
                        let m = self.shaper.metrics(&font_key(st));
                        for r in ranges.iter_mut() {
                            if open.contains(&r.0) {
                                r.1 = r.1.min(x);
                                r.2 = r.2.max(x + shaped.width);
                            }
                        }
                        frags.push(Fragment {
                            kind: FragKind::Text {
                                text,
                                glyphs: shaped.glyphs.clone(),
                                size: st.font_size,
                                color: st.color,
                                underline: *underline,
                                visible: st.visible,
                            },
                            x,
                            y: baseline,
                            w: shaped.width,
                            h: m.ascent + m.descent,
                            children: vec![],
                        });
                        x += shaped.width;
                    }
                    Atom::Break => {}
                }
            }
            let mut bgs = vec![];
            for (n, x0, x1) in ranges {
                let st = self.style(n);
                if x1 >= x0 && st.background_color.3 > 0 && st.visible {
                    let m = self.shaper.metrics(&font_key(st));
                    bgs.push(Fragment {
                        kind: FragKind::InlineBg {
                            color: st.background_color,
                        },
                        x: x0,
                        y: baseline - m.ascent,
                        w: x1 - x0,
                        h: m.ascent + m.descent,
                        children: vec![],
                    });
                }
            }
            bgs.extend(frags);
            out.push(Fragment {
                kind: FragKind::Line,
                x: 0.0,
                y,
                w: width,
                h,
                children: bgs,
            });
            y += h;
        }
        out
    }

    fn layout_block(&mut self, el: NodeId, cb_w: f32, is_root: bool) -> BlockOut {
        let st = self.style(el);
        let name = self.doc.name(el).unwrap_or("").to_string();
        for s in st.border_style {
            if !matches!(
                s,
                BorderStyle::None | BorderStyle::Hidden | BorderStyle::Solid
            ) {
                self.note(format!("border-style: {s:?} (painted solid)").to_lowercase());
            }
        }
        let pad: Vec<f32> = st
            .padding
            .iter()
            .map(|p| resolve(*p, cb_w).unwrap_or(0.0))
            .collect();
        let bw = st.border_width;
        let bp_h = pad[1] + pad[3] + bw[1] + bw[3];
        // CSS 2.2 10.3.3. Over-constrained (ltr): margin-right absorbs the difference; only
        // margin-left is needed for placement.
        let ml_spec = resolve(st.margin[3], cb_w);
        let mr_spec = resolve(st.margin[1], cb_w);
        let (width, ml) = match resolve(st.width, cb_w) {
            None => (
                (cb_w - ml_spec.unwrap_or(0.0) - mr_spec.unwrap_or(0.0) - bp_h).max(0.0),
                ml_spec.unwrap_or(0.0),
            ),
            Some(w) => {
                let rest = cb_w - w - bp_h;
                let ml = match (ml_spec, mr_spec) {
                    (None, None) => (rest / 2.0).max(0.0),
                    (None, Some(r)) => rest - r,
                    (Some(l), _) => l,
                };
                (w.max(0.0), ml)
            }
        };
        let mt_px = resolve(st.margin[0], cb_w).unwrap_or(0.0);
        let mb_px = resolve(st.margin[2], cb_w).unwrap_or(0.0);
        let height_spec = match st.height {
            Lpa::Px(h) => Some(h.max(0.0)),
            Lpa::Percent(_) => {
                self.note("percentage height (treated as auto)");
                None
            }
            Lpa::Auto => None,
        };
        let top_closed = is_root || bw[0] > 0.0 || pad[0] > 0.0;
        let bottom_closed = is_root || bw[2] > 0.0 || pad[2] > 0.0 || height_spec.is_some();
        let (ox, oy) = (bw[3] + pad[3], bw[0] + pad[0]);

        let mut self_mt = Margin::of(mt_px);
        let mut self_mb = Margin::of(mb_px);
        let mut y = 0.0;
        let mut pending = Margin::default();
        let mut first = true;
        let mut children = vec![];
        for child in self.collect_children(el) {
            match child {
                Child::Block(c) => {
                    let mut out = self.layout_block(c, width, false);
                    if out.through {
                        let m = out.mt.with(out.mb);
                        if first && !top_closed {
                            self_mt = self_mt.with(m);
                        } else {
                            pending = pending.with(m);
                        }
                        out.frag.x = ox + out.ml;
                        out.frag.y = oy + y;
                        children.push(out.frag);
                        continue;
                    }
                    if first && !top_closed {
                        self_mt = self_mt.with(out.mt);
                    } else {
                        y += pending.with(out.mt).resolve();
                    }
                    out.frag.x = ox + out.ml;
                    out.frag.y = oy + y;
                    y += out.frag.h;
                    pending = out.mb;
                    first = false;
                    children.push(out.frag);
                }
                Child::Inline(items) => {
                    let lines = self.layout_inline(&items, width, el);
                    if lines.is_empty() {
                        continue;
                    }
                    y += pending.resolve();
                    pending = Margin::default();
                    for mut l in lines {
                        l.x = ox;
                        l.y += oy + y;
                        children.push(l);
                    }
                    let last = children.last().unwrap();
                    y = last.y + last.h - oy;
                    first = false;
                }
            }
        }
        let mut through = false;
        let content_h = if let Some(h) = height_spec {
            h
        } else if first {
            if !top_closed && !bottom_closed && !is_root {
                through = true;
                self_mt = self_mt.with(pending);
            }
            0.0
        } else if bottom_closed {
            y + pending.resolve()
        } else {
            self_mb = self_mb.with(pending);
            y
        };
        let paint = BoxPaint {
            background: st.background_color,
            border_width: bw,
            border_color: st.border_color,
            visible: st.visible,
        };
        let frag = Fragment {
            kind: FragKind::Block {
                node: el,
                name,
                paint,
            },
            x: 0.0,
            y: 0.0,
            w: width + bp_h,
            h: content_h + pad[0] + pad[2] + bw[0] + bw[2],
            children,
        };
        BlockOut {
            frag,
            mt: self_mt,
            mb: self_mb,
            ml,
            through,
        }
    }
}

pub fn layout(doc: &Document, styles: &Styles, shaper: &dyn Shaper, ctx: Context) -> Layout {
    let mut e = Engine {
        doc,
        styles,
        shaper,
        unsupported: vec![],
    };
    let html = doc
        .node(doc.root)
        .unwrap()
        .children
        .iter()
        .copied()
        .find(|c| doc.name(*c) == Some("html"));
    let Some(html) = html else {
        return Layout {
            root: None,
            width: ctx.viewport_w,
            height: ctx.viewport_h,
            canvas_background: Rgba(255, 255, 255, 255),
            canvas_bg_source: None,
            unsupported: vec![],
        };
    };
    let hs = e.style(html);
    let body = doc
        .node(html)
        .unwrap()
        .children
        .iter()
        .copied()
        .find(|c| doc.name(*c) == Some("body"));
    let (canvas_background, src) = if hs.background_color.3 > 0 {
        (hs.background_color, Some(html))
    } else if let Some(b) =
        body.filter(|b| styles.get(*b).is_some_and(|s| s.background_color.3 > 0))
    {
        (styles.get(b).unwrap().background_color, Some(b))
    } else {
        (Rgba(255, 255, 255, 255), None)
    };
    if hs.display == Display::None {
        return Layout {
            root: None,
            width: ctx.viewport_w,
            height: ctx.viewport_h,
            canvas_background,
            canvas_bg_source: src,
            unsupported: e.unsupported,
        };
    }
    let mut out = e.layout_block(html, ctx.viewport_w, true);
    out.frag.x = out.ml;
    out.frag.y = out.mt.resolve();
    let height = (out.frag.y + out.frag.h + out.mb.resolve()).max(ctx.viewport_h);
    Layout {
        root: Some(out.frag),
        width: ctx.viewport_w,
        height,
        canvas_background,
        canvas_bg_source: src,
        unsupported: e.unsupported,
    }
}

// ---------- display list ----------

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgba,
    },
    /// Glyph positions are relative to (x, y); y is the baseline.
    Glyphs {
        x: f32,
        y: f32,
        size: f32,
        color: Rgba,
        glyphs: Vec<Glyph>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub width: f32,
    pub height: f32,
    pub background: Rgba,
    pub items: Vec<Item>,
}

/// Paint in tree order: box background, borders, then children. This equals CSS 2.2 Appendix E
/// ordering only for non-overlapping normal flow (no positioning, floats or negative margins).
pub fn display_list(l: &Layout) -> DisplayList {
    fn walk(fr: &Fragment, ox: f32, oy: f32, skip_bg: Option<NodeId>, items: &mut Vec<Item>) {
        let (x, y) = (ox + fr.x, oy + fr.y);
        match &fr.kind {
            FragKind::Block { node, paint, .. } => {
                if paint.visible {
                    if paint.background.3 > 0 && Some(*node) != skip_bg {
                        items.push(Item::Rect {
                            x,
                            y,
                            w: fr.w,
                            h: fr.h,
                            color: paint.background,
                        });
                    }
                    let [t, r, b, lw] = paint.border_width;
                    let c = paint.border_color;
                    if t > 0.0 {
                        items.push(Item::Rect {
                            x,
                            y,
                            w: fr.w,
                            h: t,
                            color: c[0],
                        });
                    }
                    if r > 0.0 {
                        items.push(Item::Rect {
                            x: x + fr.w - r,
                            y,
                            w: r,
                            h: fr.h,
                            color: c[1],
                        });
                    }
                    if b > 0.0 {
                        items.push(Item::Rect {
                            x,
                            y: y + fr.h - b,
                            w: fr.w,
                            h: b,
                            color: c[2],
                        });
                    }
                    if lw > 0.0 {
                        items.push(Item::Rect {
                            x,
                            y,
                            w: lw,
                            h: fr.h,
                            color: c[3],
                        });
                    }
                }
            }
            FragKind::InlineBg { color } => items.push(Item::Rect {
                x,
                y,
                w: fr.w,
                h: fr.h,
                color: *color,
            }),
            FragKind::Text {
                glyphs,
                size,
                color,
                underline,
                visible,
                ..
            } => {
                if *visible {
                    items.push(Item::Glyphs {
                        x,
                        y,
                        size: *size,
                        color: *color,
                        glyphs: glyphs.clone(),
                    });
                    if *underline {
                        // Approximation: fixed underline offset/thickness instead of font metrics.
                        let th = (size / 16.0).max(1.0);
                        items.push(Item::Rect {
                            x,
                            y: y + size * 0.1,
                            w: fr.w,
                            h: th,
                            color: *color,
                        });
                    }
                }
            }
            FragKind::Line => {}
        }
        for c in &fr.children {
            walk(c, x, y, skip_bg, items);
        }
    }
    let mut items = vec![];
    if let Some(r) = &l.root {
        walk(r, 0.0, 0.0, l.canvas_bg_source, &mut items);
    }
    DisplayList {
        width: l.width,
        height: l.height,
        background: l.canvas_background,
        items,
    }
}

#[cfg(test)]
mod tests;
