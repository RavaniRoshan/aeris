//! Layout (CSS 2.2 visual formatting model: block and inline formatting contexts, floats,
//! relative/absolute/fixed positioning, inline-block, replaced elements, generated content,
//! list markers; tables and flexbox in their own modules) and display-list generation with
//! CSS 2.2 Appendix E painting order. Anything used but not implemented is reported in
//! `Layout::unsupported`.
#![forbid(unsafe_code)]
#![allow(clippy::needless_range_loop)] // box sides are indexed in lockstep across arrays

mod boxtree;
mod flex;
mod flow;
mod hit;
mod inline;
mod paint;
mod table;

use aeris_dom::{Document, NodeId};
pub use aeris_style::Rgba;
use aeris_style::{ComputedStyle, Context, Styles};
pub use boxtree::{DecodedImage, ImageSource, NoImages};
pub use hit::hit_test;
pub use paint::display_list;
use std::rc::Rc;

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

/// Painting layer of a fragment within its stacking context (CSS 2.2 Appendix E).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// In-flow block-level box.
    Block,
    /// Inline-level content: inline box pieces, text, atomic inlines.
    Inline,
    Float,
    /// Positioned (relative/absolute/fixed).
    Positioned,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FragKind {
    /// A box (block-level, atomic inline, float, positioned, table part, flex item).
    Box {
        node: Option<NodeId>,
        name: String,
        style: Rc<ComputedStyle>,
        level: Level,
    },
    /// One line box (structural; not painted).
    Line,
    /// `y` of the fragment is the baseline; `w` the advance width.
    Text {
        text: String,
        glyphs: Vec<Glyph>,
        size: f32,
        color: Rgba,
        style: Rc<ComputedStyle>,
        /// Ascent/descent of the used font (decoration placement).
        ascent: f32,
        descent: f32,
    },
    /// A piece of an inline box on one line (border box of that piece).
    InlineBox {
        node: Option<NodeId>,
        style: Rc<ComputedStyle>,
        first: bool,
        last: bool,
    },
    /// Image pixels for a replaced element's content box.
    Image { index: usize },
}

/// Positions are relative to the parent fragment's origin (border-box top-left).
#[derive(Debug, Clone, PartialEq)]
pub struct Fragment {
    pub kind: FragKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub children: Vec<Fragment>,
    /// First (for inline-blocks: last) line baseline relative to the border-box top.
    pub baseline: Option<f32>,
}

pub struct Layout {
    pub root: Option<Fragment>,
    pub width: f32,
    pub height: f32,
    pub canvas_background: Rgba,
    canvas_bg_source: Option<NodeId>,
    pub unsupported: Vec<String>,
    images: Vec<DecodedImage>,
    /// background-image URL -> index into `images`.
    bg_images: std::collections::HashMap<String, usize>,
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
                FragKind::Box { name, .. } => out.push_str(&format!(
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
                FragKind::InlineBox { .. } => out.push_str(&format!(
                    "inline {},{} {}x{}\n",
                    f(x),
                    f(y),
                    f(fr.w),
                    f(fr.h)
                )),
                FragKind::Image { .. } => out.push_str(&format!(
                    "image {},{} {}x{}\n",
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

    pub fn image(&self, i: usize) -> Option<&DecodedImage> {
        self.images.get(i)
    }
}

pub fn layout(doc: &Document, styles: &Styles, shaper: &dyn Shaper, ctx: Context) -> Layout {
    layout_with(doc, styles, shaper, ctx, &NoImages)
}

pub fn layout_with(
    doc: &Document,
    styles: &Styles,
    shaper: &dyn Shaper,
    ctx: Context,
    images: &dyn ImageSource,
) -> Layout {
    let (tree, mut unsupported) = boxtree::build(doc, styles, images);
    // Canvas background propagation (CSS 2.2 14.2): root, else body.
    let html = doc
        .node(doc.root)
        .unwrap()
        .children
        .iter()
        .copied()
        .find(|c| doc.name(*c).is_some());
    let mut canvas_background = Rgba(255, 255, 255, 255);
    let mut src = None;
    if let Some(h) = html {
        if let Some(hs) = styles.get(h) {
            if hs.background_color.3 > 0 {
                canvas_background = hs.background_color;
                src = Some(h);
            } else if doc.name(h) == Some("html") {
                let body = doc
                    .node(h)
                    .unwrap()
                    .children
                    .iter()
                    .copied()
                    .find(|c| doc.name(*c) == Some("body"));
                if let Some(b) =
                    body.filter(|b| styles.get(*b).is_some_and(|s| s.background_color.3 > 0))
                {
                    canvas_background = styles.get(b).unwrap().background_color;
                    src = Some(b);
                }
            }
        }
    }
    if canvas_background.3 < 255 {
        // Blend a translucent canvas color over white (the default canvas).
        let a = canvas_background.3 as f32 / 255.0;
        let mix = |c: u8| (c as f32 * a + 255.0 * (1.0 - a)).round() as u8;
        canvas_background = Rgba(
            mix(canvas_background.0),
            mix(canvas_background.1),
            mix(canvas_background.2),
            255,
        );
    }
    let mut e = flow::Engine::new(&tree, shaper, ctx);
    let root = tree.root.map(|r| e.layout_root(r));
    unsupported.extend(
        e.unsupported
            .drain(..)
            .filter(|u| !unsupported.contains(u))
            .collect::<Vec<_>>(),
    );
    let height = root
        .as_ref()
        .map(|r| (r.y + r.h).max(e.max_bottom))
        .unwrap_or(0.0)
        .max(ctx.viewport_h);
    Layout {
        root,
        width: ctx.viewport_w,
        height,
        canvas_background,
        canvas_bg_source: src,
        unsupported,
        images: tree.images.clone(),
        bg_images: tree.bg_images.clone(),
    }
}

/// Display list for the rasterizer.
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
    /// Filled polygon (border sides with mitered corners).
    Poly {
        points: Vec<(f32, f32)>,
        color: Rgba,
    },
    /// Intersect the clip with this rectangle until the matching PopClip.
    PushClip {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    PopClip,
    /// Fill (x, y, w, h) with `DisplayList::images[image]` tiled from origin (ox, oy) with tile
    /// size (tw, th) (nearest-neighbor scaling).
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ox: f32,
        oy: f32,
        tw: f32,
        th: f32,
        image: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub width: f32,
    pub height: f32,
    pub background: Rgba,
    pub items: Vec<Item>,
    /// Decoded images referenced by `Item::Image`.
    pub images: Vec<DecodedImage>,
}

#[cfg(test)]
mod tests;
