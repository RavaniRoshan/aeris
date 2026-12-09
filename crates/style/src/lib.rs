//! Cascade, selector matching and computed values (CSS Cascade 4 subset, CSS 2.2 property set
//! plus flexbox properties). Unsupported properties/constructs are listed in
//! `Styles::unsupported` (never silently accepted).
//!
//! Stylesheets: UA sheet, `<style>` elements and `<link rel=stylesheet>`/`@import` through a
//! caller-supplied `StyleLoader` (none by default), honoring `media` attributes and `@media`.
//! Pseudo-elements ::before/::after/::first-letter/::first-line/::marker get their own styles.
#![forbid(unsafe_code)]

mod colors;
mod matching;
pub mod serialize;
mod values;

pub use aeris_css::PseudoElement;
use aeris_css::{parse_declarations, parse_stylesheet, Declaration, Selector};
use aeris_dom::{Document, NodeData, NodeId, Ns};
pub use matching::matches;
use matching::{attr, matches_element, parent_el};
use std::collections::HashMap;
use std::rc::Rc;
use values::*;

#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub viewport_w: f32,
    pub viewport_h: f32,
    /// Scripting enabled: `<noscript>` content is not rendered (HTML 15.3.1).
    pub scripting: bool,
}

/// Fetches stylesheet text for `<link rel=stylesheet>` and `@import`.
pub trait StyleLoader {
    /// Resolve `href` against `base` (None = the document) and return (text, resolved base).
    fn load(&self, base: Option<&str>, href: &str) -> Option<(String, String)>;
    /// Resolve a URL in a declaration (e.g. background-image) against the sheet's base.
    fn resolve(&self, base: Option<&str>, href: &str) -> String {
        let _ = base;
        href.to_string()
    }
    /// (x-height / em, advance of '0' / em) of the primary font for a family list, used by
    /// the `ex` and `ch` units. None = no font information (0.5em fallback).
    fn font_ratios(&self, families: &[String], weight: u16, italic: bool) -> Option<(f32, f32)> {
        let _ = (families, weight, italic);
        None
    }
}

/// The default loader: no external resources (reported as unsupported).
pub struct NoLoader;
impl StyleLoader for NoLoader {
    fn load(&self, _: Option<&str>, _: &str) -> Option<(String, String)> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    Contents,
    Block,
    Inline,
    InlineBlock,
    ListItem,
    FlowRoot,
    Table,
    InlineTable,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableColumnGroup,
    TableColumn,
    TableCell,
    TableCaption,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
}

impl Display {
    fn from_kw(k: &str) -> Display {
        match k {
            "block" | "run-in" => Display::Block,
            "inline" => Display::Inline,
            "inline-block" => Display::InlineBlock,
            "list-item" => Display::ListItem,
            "flow-root" => Display::FlowRoot,
            "none" => Display::None,
            "contents" => Display::Contents,
            "table" => Display::Table,
            "inline-table" => Display::InlineTable,
            "table-row-group" => Display::TableRowGroup,
            "table-header-group" => Display::TableHeaderGroup,
            "table-footer-group" => Display::TableFooterGroup,
            "table-row" => Display::TableRow,
            "table-column-group" => Display::TableColumnGroup,
            "table-column" => Display::TableColumn,
            "table-cell" => Display::TableCell,
            "table-caption" => Display::TableCaption,
            "flex" => Display::Flex,
            "inline-flex" => Display::InlineFlex,
            "grid" => Display::Grid,
            _ => Display::InlineGrid,
        }
    }
    /// Outer display type is inline.
    pub fn is_inline_level(self) -> bool {
        matches!(
            self,
            Display::Inline
                | Display::InlineBlock
                | Display::InlineTable
                | Display::InlineFlex
                | Display::InlineGrid
        )
    }
    /// Internal table box (row, cell, group, column, caption).
    pub fn is_table_internal(self) -> bool {
        matches!(
            self,
            Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
                | Display::TableRow
                | Display::TableColumnGroup
                | Display::TableColumn
                | Display::TableCell
                | Display::TableCaption
        )
    }
    /// CSS 2.2 9.7 / Display 3 blockification.
    pub fn blockified(self) -> Display {
        match self {
            Display::Inline
            | Display::InlineBlock
            | Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableColumnGroup
            | Display::TableColumn
            | Display::TableCell
            | Display::TableCaption => Display::Block,
            Display::InlineTable => Display::Table,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            d => d,
        }
    }
}

/// Length-percentage-or-auto, computed: absolute lengths resolved to px, percentages kept.
/// For max-width/max-height, `Auto` means `none`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lpa {
    Px(f32),
    Percent(f32),
    /// calc() mixing a length and a percentage: `px + pct% of the basis`.
    Calc(f32, f32),
    Auto,
}

impl Lpa {
    /// Resolve against a containing-block size; None for auto (or a percentage of an
    /// indefinite size).
    pub fn resolve(self, cb: Option<f32>) -> Option<f32> {
        match self {
            Lpa::Px(p) => Some(p),
            Lpa::Percent(p) => cb.map(|c| c * p / 100.0),
            Lpa::Calc(px, p) => cb.map(|c| px + c * p / 100.0),
            Lpa::Auto => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

impl BorderStyle {
    fn from_kw(k: &str) -> BorderStyle {
        match k {
            "hidden" => BorderStyle::Hidden,
            "solid" | "auto" => BorderStyle::Solid,
            "dashed" => BorderStyle::Dashed,
            "dotted" => BorderStyle::Dotted,
            "double" => BorderStyle::Double,
            "groove" => BorderStyle::Groove,
            "ridge" => BorderStyle::Ridge,
            "inset" => BorderStyle::Inset,
            "outset" => BorderStyle::Outset,
            _ => BorderStyle::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    Pre,
    Nowrap,
    PreWrap,
    PreLine,
    BreakSpaces,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Number(f32),
    Px(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
    Clip,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VerticalAlign {
    Baseline,
    Sub,
    Super,
    Top,
    TextTop,
    Middle,
    Bottom,
    TextBottom,
    Len(Lpa),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentItem {
    Str(String),
    Attr(String),
    Counter {
        name: String,
        /// Some(separator) for counters().
        sep: Option<String>,
        style: String,
    },
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// Alignment keywords shared by justify-content, align-items/self/content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Auto,
    Normal,
    Stretch,
    Start,
    End,
    Center,
    Baseline,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl Align {
    fn from_kw(k: &str) -> Align {
        match k {
            "auto" => Align::Auto,
            "stretch" => Align::Stretch,
            "flex-start" | "start" | "self-start" | "left" => Align::Start,
            "flex-end" | "end" | "self-end" | "right" => Align::End,
            "center" => Align::Center,
            "baseline" => Align::Baseline,
            "space-between" => Align::SpaceBetween,
            "space-around" => Align::SpaceAround,
            "space-evenly" => Align::SpaceEvenly,
            _ => Align::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    /// top, right, bottom, left
    pub inset: [Lpa; 4],
    pub z_index: Option<i32>,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub border_box_sizing: bool,
    pub color: Rgba,
    pub background_color: Rgba,
    pub background_image: Option<String>,
    pub background_repeat: (bool, bool),
    /// background-position (x, y); percentages refer to (area - image size).
    pub background_position: (Lpa, Lpa),
    pub background_fixed: bool,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub small_caps: bool,
    pub font_family: Vec<String>,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub text_indent: Lpa,
    pub letter_spacing: f32,
    pub word_spacing: Lpa,
    pub white_space: WhiteSpace,
    pub text_transform: TextTransform,
    pub vertical_align: VerticalAlign,
    pub margin: [Lpa; 4],
    pub padding: [Lpa; 4],
    pub border_width: [f32; 4],
    pub border_style: [BorderStyle; 4],
    pub border_color: [Rgba; 4],
    pub outline_width: f32,
    pub outline_style: BorderStyle,
    pub outline_color: Rgba,
    pub outline_offset: f32,
    pub width: Lpa,
    pub height: Lpa,
    pub min_width: Lpa,
    pub min_height: Lpa,
    pub max_width: Lpa,
    pub max_height: Lpa,
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
    pub decoration_color: Option<Rgba>,
    pub visible: bool,
    pub visibility_collapse: bool,
    pub rtl: bool,
    pub bidi_override: bool,
    pub list_style_type: String,
    pub list_style_inside: bool,
    pub list_style_image: Option<String>,
    /// None = normal/none (no generated content).
    pub content: Option<Vec<ContentItem>>,
    pub content_none: bool,
    pub counter_reset: Vec<(String, i32)>,
    pub counter_increment: Vec<(String, i32)>,
    /// None = auto (UA default quotes).
    pub quotes: Option<Vec<(String, String)>>,
    pub border_collapse: bool,
    pub border_spacing: (f32, f32),
    pub table_layout_fixed: bool,
    pub caption_bottom: bool,
    pub empty_cells_hide: bool,
    pub opacity: f32,
    pub flex_direction: FlexDirection,
    pub flex_wrap: bool,
    pub flex_wrap_reverse: bool,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    /// Auto = flex-basis auto/content.
    pub flex_basis: Lpa,
    pub justify_content: Align,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Align,
    pub order: i32,
    pub row_gap: Option<Lpa>,
    pub column_gap: Option<Lpa>,
    pub break_word: bool,
    /// Custom properties (`--name`), inherited; values are token lists with var() resolved.
    pub custom: Rc<HashMap<String, Vec<aeris_css::ComponentValue>>>,
}

impl ComputedStyle {
    pub fn initial() -> Self {
        ComputedStyle {
            display: Display::Inline,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            inset: [Lpa::Auto; 4],
            z_index: None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            border_box_sizing: false,
            color: Rgba(0, 0, 0, 255),
            background_color: Rgba(0, 0, 0, 0),
            background_image: None,
            background_repeat: (true, true),
            background_position: (Lpa::Percent(0.0), Lpa::Percent(0.0)),
            background_fixed: false,
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            small_caps: false,
            font_family: vec!["serif".into()],
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            text_indent: Lpa::Px(0.0),
            letter_spacing: 0.0,
            word_spacing: Lpa::Px(0.0),
            white_space: WhiteSpace::Normal,
            text_transform: TextTransform::None,
            vertical_align: VerticalAlign::Baseline,
            margin: [Lpa::Px(0.0); 4],
            padding: [Lpa::Px(0.0); 4],
            border_width: [3.0; 4],
            border_style: [BorderStyle::None; 4],
            border_color: [Rgba(0, 0, 0, 255); 4],
            outline_width: 3.0,
            outline_style: BorderStyle::None,
            outline_color: Rgba(0, 0, 0, 255),
            outline_offset: 0.0,
            width: Lpa::Auto,
            height: Lpa::Auto,
            min_width: Lpa::Auto,
            min_height: Lpa::Auto,
            max_width: Lpa::Auto,
            max_height: Lpa::Auto,
            underline: false,
            overline: false,
            line_through: false,
            decoration_color: None,
            visible: true,
            visibility_collapse: false,
            rtl: false,
            bidi_override: false,
            list_style_type: "disc".into(),
            list_style_inside: false,
            list_style_image: None,
            content: None,
            content_none: false,
            counter_reset: vec![],
            counter_increment: vec![],
            quotes: None,
            border_collapse: false,
            border_spacing: (0.0, 0.0),
            table_layout_fixed: false,
            caption_bottom: false,
            empty_cells_hide: false,
            opacity: 1.0,
            flex_direction: FlexDirection::Row,
            flex_wrap: false,
            flex_wrap_reverse: false,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Lpa::Auto,
            justify_content: Align::Normal,
            align_items: Align::Normal,
            align_self: Align::Auto,
            align_content: Align::Normal,
            order: 0,
            row_gap: None,
            column_gap: None,
            break_word: false,
            custom: Rc::new(HashMap::new()),
        }
    }

    fn inherit_from(p: &ComputedStyle) -> Self {
        ComputedStyle {
            color: p.color,
            font_size: p.font_size,
            font_weight: p.font_weight,
            italic: p.italic,
            small_caps: p.small_caps,
            font_family: p.font_family.clone(),
            line_height: p.line_height,
            text_align: p.text_align,
            text_indent: p.text_indent,
            letter_spacing: p.letter_spacing,
            word_spacing: p.word_spacing,
            white_space: p.white_space,
            text_transform: p.text_transform,
            visible: p.visible,
            visibility_collapse: p.visibility_collapse,
            rtl: p.rtl,
            list_style_type: p.list_style_type.clone(),
            list_style_inside: p.list_style_inside,
            list_style_image: p.list_style_image.clone(),
            quotes: p.quotes.clone(),
            border_collapse: p.border_collapse,
            border_spacing: p.border_spacing,
            caption_bottom: p.caption_bottom,
            empty_cells_hide: p.empty_cells_hide,
            break_word: p.break_word,
            custom: p.custom.clone(),
            border_width: [0.0; 4],
            outline_width: 0.0,
            ..Self::initial()
        }
    }

    /// Style of an anonymous box inside a box with style `self` (inherited properties only).
    pub fn anonymous_child(&self, display: Display) -> ComputedStyle {
        let mut s = Self::inherit_from(self);
        s.display = display;
        s.underline = self.underline;
        s.overline = self.overline;
        s.line_through = self.line_through;
        s.decoration_color = self.decoration_color;
        s
    }

    /// Used line height in px (`normal` approximated as 1.2em when no font metrics apply).
    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Number(n) => self.font_size * n,
            LineHeight::Px(p) => p,
        }
    }

    /// Absolutely or fixed positioned.
    pub fn out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    pub fn floats(&self) -> bool {
        self.float != Float::None && !self.out_of_flow()
    }
}

pub struct Styles {
    map: HashMap<NodeId, ComputedStyle>,
    pseudo: HashMap<(NodeId, PseudoElement), ComputedStyle>,
    /// Constructs encountered but not implemented, deduplicated, in first-seen order.
    pub unsupported: Vec<String>,
}

impl Styles {
    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.map.get(&id)
    }
    /// Style of a pseudo-element of `id`, if any rule targets it (for ::before/::after only
    /// when `content` generates a box).
    pub fn pseudo(&self, id: NodeId, p: PseudoElement) -> Option<&ComputedStyle> {
        self.pseudo.get(&(id, p))
    }
}

pub(crate) const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// Inherited properties (for `unset`).
const INHERITED: &[&str] = &[
    "color",
    "font-size",
    "font-weight",
    "font-style",
    "font-variant",
    "font-family",
    "line-height",
    "text-align",
    "text-indent",
    "letter-spacing",
    "word-spacing",
    "white-space",
    "text-transform",
    "visibility",
    "direction",
    "list-style-type",
    "list-style-position",
    "list-style-image",
    "quotes",
    "border-collapse",
    "border-spacing",
    "caption-side",
    "empty-cells",
    "overflow-wrap",
];

// ---------- cascade ----------

/// (origin/importance rank, specificity, source order)
type CascadeKey = (u8, (u32, u32, u32), usize);

struct FlatRule {
    /// Base URL for url() values (the stylesheet's URL; None = the document).
    base: Option<String>,
    origin_author: bool,
    selectors: Vec<Selector>,
    decls: Vec<Declaration>,
    order: usize,
}

fn text_content(doc: &Document, id: NodeId) -> String {
    let mut s = String::new();
    for c in &doc.node(id).unwrap().children {
        if let NodeData::Text(t) = &doc.node(*c).unwrap().data {
            s.push_str(t);
        }
    }
    s
}

struct Collector<'a> {
    rules: Vec<FlatRule>,
    unsupported: Vec<String>,
    ctx: Context,
    loader: &'a dyn StyleLoader,
}

impl Collector<'_> {
    fn note(&mut self, s: String) {
        if !self.unsupported.contains(&s) {
            self.unsupported.push(s);
        }
    }
    fn add_sheet(&mut self, text: &str, base: Option<&str>, author: bool, depth: usize) {
        let sheet = parse_stylesheet(text);
        for u in sheet.unsupported {
            self.note(u);
        }
        for (url, media) in &sheet.imports {
            if !aeris_css::media_matches(media, self.ctx.viewport_w, self.ctx.viewport_h) {
                continue;
            }
            if depth >= 8 {
                self.note("@import nesting deeper than 8".into());
                continue;
            }
            match self.loader.load(base, url) {
                Some((t, b)) => self.add_sheet(&t, Some(&b), author, depth + 1),
                None => self.note("@import loading".into()),
            }
        }
        for r in sheet.rules {
            if !r
                .media
                .iter()
                .all(|m| aeris_css::media_matches(m, self.ctx.viewport_w, self.ctx.viewport_h))
            {
                continue;
            }
            let order = self.rules.len();
            self.rules.push(FlatRule {
                base: base.map(String::from),
                origin_author: author,
                selectors: r.selectors,
                decls: r.declarations,
                order,
            });
        }
    }
}

pub fn compute(doc: &Document, ctx: Context) -> Styles {
    compute_with(doc, ctx, &NoLoader)
}

pub fn compute_with(doc: &Document, ctx: Context, loader: &dyn StyleLoader) -> Styles {
    let mut c = Collector {
        rules: vec![],
        unsupported: vec![],
        ctx,
        loader,
    };
    let mut ua_src = include_str!("ua.css").to_string();
    if ctx.scripting {
        ua_src.push_str("\nnoscript { display: none }\n");
    }
    c.add_sheet(&ua_src, None, false, 0);
    // Author sheets in tree order.
    let mut stack = vec![doc.root];
    let mut elements = vec![];
    while let Some(id) = stack.pop() {
        let n = doc.node(id).unwrap();
        if let NodeData::Element { name, ns, .. } = &n.data {
            elements.push(id);
            let html = *ns == Ns::Html;
            let media_ok = |id: NodeId| {
                attr(doc, id, "media")
                    .is_none_or(|m| aeris_css::media_matches(m, ctx.viewport_w, ctx.viewport_h))
            };
            let css_type = |id: NodeId| {
                attr(doc, id, "type")
                    .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"))
            };
            if (name == "style" && (html || *ns == Ns::Svg)) && media_ok(id) && css_type(id) {
                c.add_sheet(&text_content(doc, id), None, true, 0);
            }
            if html
                && name == "link"
                && attr(doc, id, "rel").is_some_and(|r| {
                    let r: Vec<String> = r
                        .split_ascii_whitespace()
                        .map(|x| x.to_ascii_lowercase())
                        .collect();
                    r.iter().any(|x| x == "stylesheet") && !r.iter().any(|x| x == "alternate")
                })
                && media_ok(id)
                && css_type(id)
            {
                if let Some(href) = attr(doc, id, "href") {
                    match loader.load(None, href) {
                        Some((t, b)) => c.add_sheet(&t, Some(&b), true, 0),
                        None => c.note("<link rel=stylesheet> loading".into()),
                    }
                }
            }
        }
        stack.extend(n.children.iter().rev());
    }
    // xml-stylesheet processing instructions (XML documents).
    for ch in &doc.node(doc.root).unwrap().children {
        if let NodeData::ProcessingInstruction { target, data } = &doc.node(*ch).unwrap().data {
            if target == "xml-stylesheet" {
                if let Some(h) = data.split("href=").nth(1) {
                    let q = h.chars().next().unwrap_or('"');
                    let href: String = h.chars().skip(1).take_while(|x| *x != q).collect();
                    match loader.load(None, &href) {
                        Some((t, b)) => c.add_sheet(&t, Some(&b), true, 0),
                        None => c.note("<?xml-stylesheet?> loading".into()),
                    }
                }
            }
        }
    }
    let Collector {
        rules,
        mut unsupported,
        ..
    } = c;
    let note = |u: &mut Vec<String>, s: String| {
        if !u.contains(&s) {
            u.push(s);
        }
    };

    let mut map: HashMap<NodeId, ComputedStyle> = HashMap::new();
    let mut pseudo_map = HashMap::new();
    let mut root_font = 16.0;
    let pseudos = [
        PseudoElement::Before,
        PseudoElement::After,
        PseudoElement::FirstLetter,
        PseudoElement::FirstLine,
        PseudoElement::Marker,
    ];
    // `elements` is in tree order, so parents are always computed first.
    for el in elements {
        let mut entries: Vec<(CascadeKey, &Declaration)> = vec![];
        let mut pseudo_entries: Vec<(PseudoElement, CascadeKey, &Declaration)> = vec![];
        for r in &rules {
            let mut best: Option<(u32, u32, u32)> = None;
            let mut best_pseudo: [Option<(u32, u32, u32)>; 5] = [None; 5];
            for s in &r.selectors {
                if !matches_element(doc, s, el) {
                    continue;
                }
                let sp = s.specificity();
                match s.pseudo {
                    None => best = best.max(Some(sp)),
                    Some(p) => {
                        let i = pseudos.iter().position(|x| *x == p).unwrap();
                        best_pseudo[i] = best_pseudo[i].max(Some(sp));
                    }
                }
            }
            let rank = |imp: bool| match (r.origin_author, imp) {
                (false, false) => 0,
                (true, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            if let Some(spec) = best {
                for d in &r.decls {
                    entries.push(((rank(d.important), spec, r.order), d));
                }
            }
            for (i, bp) in best_pseudo.iter().enumerate() {
                if let Some(spec) = bp {
                    for d in &r.decls {
                        pseudo_entries.push((pseudos[i], (rank(d.important), *spec, r.order), d));
                    }
                }
            }
        }
        let style_attr = attr(doc, el, "style")
            .map(parse_declarations)
            .unwrap_or_default();
        for d in &style_attr {
            let rank = if d.important { 2 } else { 1 };
            entries.push(((rank, (u32::MAX, 0, 0), usize::MAX), d));
        }
        let hints = presentational_hints(doc, el);
        for d in &hints {
            // Presentational hints: author origin, specificity zero, before all author rules.
            entries.push(((1, (0, 0, 0), 0), d));
        }
        let parent = parent_el(doc, el).and_then(|p| map.get(&p)).cloned();
        let has_parent = parent.is_some();
        let parent = parent.unwrap_or_else(ComputedStyle::initial);
        let mut custom = parent.custom.clone();
        let won = cascade(
            &mut entries,
            &mut unsupported,
            &rules,
            loader,
            parent.rtl,
            &parent.custom,
            &mut custom,
        );
        let mut s = ComputedStyle::inherit_from(&parent);
        s.custom = custom;
        apply_all(&mut s, &parent, &won, ctx, root_font, loader);
        fixup(&mut s, has_parent, doc, el, &parent);
        if doc.name(el) == Some("html") && !has_parent {
            root_font = s.font_size;
        }
        for p in pseudos {
            let mut es: Vec<(CascadeKey, &Declaration)> = pseudo_entries
                .iter()
                .filter(|(pp, _, _)| *pp == p)
                .map(|(_, k, d)| (*k, *d))
                .collect();
            if es.is_empty() && !(p == PseudoElement::Marker && s.display == Display::ListItem) {
                continue;
            }
            let mut custom = s.custom.clone();
            let won = cascade(
                &mut es,
                &mut unsupported,
                &rules,
                loader,
                s.rtl,
                &s.custom,
                &mut custom,
            );
            let mut ps = ComputedStyle::inherit_from(&s);
            ps.custom = custom;
            apply_all(&mut ps, &s, &won, ctx, root_font, loader);
            if matches!(p, PseudoElement::Before | PseudoElement::After) {
                if ps.content.is_none() || ps.display == Display::None {
                    continue;
                }
                if s.display == Display::None {
                    continue;
                }
            }
            fixup(&mut ps, true, doc, el, &s);
            pseudo_map.insert((el, p), ps);
        }
        map.insert(el, s);
    }
    if !unsupported.is_empty() {
        let _ = &note;
    }
    Styles {
        map,
        pseudo: pseudo_map,
        unsupported,
    }
}

fn cascade(
    entries: &mut [(CascadeKey, &Declaration)],
    unsupported: &mut Vec<String>,
    rules: &[FlatRule],
    loader: &dyn StyleLoader,
    parent_rtl: bool,
    parent_custom: &Rc<HashMap<String, Vec<aeris_css::ComponentValue>>>,
    custom_out: &mut Rc<HashMap<String, Vec<aeris_css::ComponentValue>>>,
) -> HashMap<String, Sv> {
    entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    // Custom properties (CSS Variables 1): cascade raw values, then resolve var() references.
    *custom_out = values::cascade_custom(entries, parent_custom);
    let mut won: HashMap<String, Sv> = HashMap::new();
    // Cascade order of each winning declaration, so logical and physical properties
    // sharing a box side resolve by whichever was declared later.
    let mut seq: HashMap<String, usize> = HashMap::new();
    let mut logical: HashMap<String, (Sv, usize)> = HashMap::new();
    let mut counter = 0usize;
    for (key, d) in entries.iter() {
        let entries_order = key.2;
        if d.name.starts_with("--") {
            continue;
        }
        // var() substitution; invalid at computed-value time behaves as `unset`.
        let substituted;
        let d: &Declaration = if values::has_var(&d.value) {
            substituted = Declaration {
                name: d.name.clone(),
                value: values::substitute_vars(&d.value, custom_out)
                    .unwrap_or_else(|| vec![aeris_css::ComponentValue::Ident("unset".into())]),
                important: d.important,
            };
            &substituted
        } else {
            d
        };
        match expand(d) {
            Err(u) => {
                if !unsupported.contains(&u) {
                    unsupported.push(u)
                }
            }
            Ok(list) => {
                for (name, v) in list {
                    match parse_longhand(&name, &v) {
                        Err(()) => {
                            let u = if name == "%background-other" {
                                "background position/repeat/attachment/size".to_string()
                            } else {
                                format!("property {name}")
                            };
                            if !unsupported.contains(&u) {
                                unsupported.push(u)
                            }
                        }
                        Ok(Some(sv)) => {
                            let sv = match sv {
                                Sv::Url(u) => {
                                    let order = entries_order;
                                    let base = rules.get(order).and_then(|r| r.base.as_deref());
                                    Sv::Url(loader.resolve(base, &u))
                                }
                                x => x,
                            };
                            counter += 1;
                            if logical_longhand(&name, false).is_some() {
                                logical.insert(name, (sv, counter));
                            } else {
                                seq.insert(name.clone(), counter);
                                won.insert(name, sv);
                            }
                        }
                        Ok(None) => {}
                    }
                }
            }
        }
    }
    if !logical.is_empty() {
        let rtl = match won.get("direction") {
            Some(Sv::Kw(k)) => *k == "rtl",
            Some(Sv::Initial) => false,
            _ => parent_rtl,
        };
        let mut list: Vec<(String, (Sv, usize))> = logical.into_iter().collect();
        list.sort_by_key(|(_, (_, n))| *n);
        for (name, (sv, n)) in list {
            if let Some(phys) = logical_longhand(&name, rtl) {
                if seq.get(&phys).is_none_or(|p| *p < n) {
                    seq.insert(phys.clone(), n);
                    won.insert(phys, sv);
                }
            }
        }
    }
    won
}

/// HTML 15.3 presentational hints for common attributes.
fn presentational_hints(doc: &Document, el: NodeId) -> Vec<Declaration> {
    if doc.ns(el) != Some(Ns::Html) {
        return vec![];
    }
    let mut css = String::new();
    let name = doc.name(el).unwrap_or("");
    let dim = |v: &str| -> Option<String> {
        let v = v.trim();
        let digits: String = v
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if digits.is_empty() {
            return None;
        }
        Some(if v[digits.len()..].starts_with('%') {
            format!("{digits}%")
        } else {
            format!("{digits}px")
        })
    };
    if matches!(
        name,
        "table"
            | "td"
            | "th"
            | "img"
            | "col"
            | "hr"
            | "iframe"
            | "embed"
            | "object"
            | "video"
            | "canvas"
            | "colgroup"
    ) {
        if let Some(w) = attr(doc, el, "width").and_then(dim) {
            css.push_str(&format!("width:{w};"));
        }
    }
    if matches!(
        name,
        "table" | "td" | "th" | "tr" | "img" | "iframe" | "embed" | "object" | "video" | "canvas"
    ) {
        if let Some(h) = attr(doc, el, "height").and_then(dim) {
            css.push_str(&format!("height:{h};"));
        }
    }
    if matches!(
        name,
        "body" | "table" | "td" | "th" | "tr" | "thead" | "tbody" | "tfoot"
    ) {
        if let Some(c) = attr(doc, el, "bgcolor") {
            css.push_str(&format!("background-color:{c};"));
        }
    }
    if name == "body" {
        if let Some(c) = attr(doc, el, "text") {
            css.push_str(&format!("color:{c};"));
        }
    }
    if name == "font" {
        if let Some(c) = attr(doc, el, "color") {
            css.push_str(&format!("color:{c};"));
        }
        if let Some(f) = attr(doc, el, "face") {
            css.push_str(&format!("font-family:{f};"));
        }
    }
    if name == "table" {
        if let Some(b) = attr(doc, el, "border") {
            let n: u32 = b.trim().parse().unwrap_or(1);
            css.push_str(&format!("border:{n}px outset gray;"));
        }
        if let Some(s) = attr(doc, el, "cellspacing").and_then(dim) {
            css.push_str(&format!("border-spacing:{s};"));
        }
    }
    if matches!(name, "td" | "th") {
        // Ancestor table attributes: border => cell borders, cellpadding => padding.
        let mut t = parent_el(doc, el);
        while let Some(x) = t {
            if doc.name(x) == Some("table") {
                if attr(doc, x, "border").is_some_and(|b| b.trim() != "0") {
                    css.push_str("border:1px inset gray;");
                }
                if let Some(p) = attr(doc, x, "cellpadding").and_then(dim) {
                    css.push_str(&format!("padding:{p};"));
                }
                break;
            }
            t = parent_el(doc, x);
        }
        if attr(doc, el, "nowrap").is_some() {
            css.push_str("white-space:nowrap;");
        }
    }
    if matches!(
        name,
        "td" | "th"
            | "tr"
            | "div"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "thead"
            | "tbody"
            | "tfoot"
    ) {
        if let Some(a) = attr(doc, el, "align") {
            let a = a.to_ascii_lowercase();
            if matches!(a.as_str(), "left" | "right" | "center" | "justify") {
                css.push_str(&format!("text-align:{a};"));
            }
        }
    }
    if matches!(name, "td" | "th" | "tr" | "thead" | "tbody" | "tfoot") {
        if let Some(a) = attr(doc, el, "valign") {
            let a = a.to_ascii_lowercase();
            if matches!(a.as_str(), "top" | "middle" | "bottom" | "baseline") {
                css.push_str(&format!("vertical-align:{a};"));
            }
        }
    }
    if matches!(name, "img" | "object" | "iframe" | "embed") {
        if let Some(a) = attr(doc, el, "align") {
            match a.to_ascii_lowercase().as_str() {
                "left" => css.push_str("float:left;"),
                "right" => css.push_str("float:right;"),
                "top" => css.push_str("vertical-align:top;"),
                "middle" => css.push_str("vertical-align:middle;"),
                "bottom" => css.push_str("vertical-align:baseline;"),
                _ => {}
            }
        }
        if let Some(b) = attr(doc, el, "border").and_then(dim) {
            css.push_str(&format!("border:{b} solid;"));
        }
    }
    if name == "hr" {
        if attr(doc, el, "noshade").is_some() {
            css.push_str("border-style:solid;");
        }
        if let Some(c) = attr(doc, el, "color") {
            css.push_str(&format!("border-color:{c};background-color:{c};"));
        }
    }
    if css.is_empty() {
        return vec![];
    }
    parse_declarations(&css)
}

/// Used-value adjustments: blockification of floats/absolutes and the root (CSS 2.2 9.7),
/// table display fixups for display:inline-table children, etc.
fn fixup(
    s: &mut ComputedStyle,
    has_parent: bool,
    _doc: &Document,
    _el: NodeId,
    parent: &ComputedStyle,
) {
    if s.display != Display::None && s.display != Display::Contents {
        if s.out_of_flow() || s.floats() || !has_parent {
            s.display = s.display.blockified();
        }
        // Children of flex/grid containers are blockified.
        if has_parent
            && matches!(
                parent.display,
                Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
            )
        {
            s.display = s.display.blockified();
        }
    }
    if s.out_of_flow() {
        s.float = Float::None;
    }
}

fn apply_all(
    s: &mut ComputedStyle,
    parent: &ComputedStyle,
    won: &HashMap<String, Sv>,
    ctx: Context,
    root_font: f32,
    loader: &dyn StyleLoader,
) {
    let init = ComputedStyle::initial();
    // Ok(value) or Err(true = take parent, false = take initial).
    let resolve = |name: &str| -> Option<Result<Sv, bool>> {
        let v = won.get(name)?;
        Some(match v {
            Sv::Inherit => Err(true),
            Sv::Initial => Err(false),
            Sv::Unset => Err(INHERITED.contains(&name)),
            x => Ok(x.clone()),
        })
    };
    let unit_px_r = |u: Unit, font: f32, r: Option<(f32, f32)>| -> f32 {
        match u {
            Unit::Em => font,
            Unit::Ex => font * r.map_or(0.5, |r| r.0),
            Unit::Ch => font * r.map_or(0.5, |r| r.1),
            Unit::Rem => root_font,
            Unit::Vw => ctx.viewport_w / 100.0,
            Unit::Vh => ctx.viewport_h / 100.0,
            Unit::Vmin => ctx.viewport_w.min(ctx.viewport_h) / 100.0,
            Unit::Vmax => ctx.viewport_w.max(ctx.viewport_h) / 100.0,
            _ => 1.0,
        }
    };
    let len_px_r = |l: Len, font: f32, r: Option<(f32, f32)>| -> Lpa {
        match l.1 {
            Unit::Calc(c) => {
                let mut px = 0.0;
                let mut pct = 0.0;
                for (k, u) in values::CALC_UNITS.iter().enumerate() {
                    if *u == Unit::Percent {
                        pct += c[k];
                    } else {
                        px += c[k] * unit_px_r(*u, font, r);
                    }
                }
                if pct == 0.0 {
                    Lpa::Px(px)
                } else {
                    Lpa::Calc(px, pct)
                }
            }
            Unit::Px => Lpa::Px(l.0),
            Unit::Em => Lpa::Px(l.0 * font),
            Unit::Ex | Unit::Ch => Lpa::Px(l.0 * unit_px_r(l.1, font, r)),
            Unit::Rem => Lpa::Px(l.0 * root_font),
            Unit::Percent => Lpa::Percent(l.0),
            Unit::Vw => Lpa::Px(l.0 * ctx.viewport_w / 100.0),
            Unit::Vh => Lpa::Px(l.0 * ctx.viewport_h / 100.0),
            Unit::Vmin => Lpa::Px(l.0 * ctx.viewport_w.min(ctx.viewport_h) / 100.0),
            Unit::Vmax => Lpa::Px(l.0 * ctx.viewport_w.max(ctx.viewport_h) / 100.0),
        }
    };
    /// Generic: field <- parent / initial / converted value.
    macro_rules! prop {
        ($name:expr, $field:ident, $conv:expr) => {
            match resolve($name) {
                Some(Err(true)) => s.$field = parent.$field.clone(),
                Some(Err(false)) => s.$field = init.$field.clone(),
                Some(Ok(v)) =>
                {
                    #[allow(clippy::redundant_closure_call)]
                    if let Some(x) = ($conv)(v) {
                        s.$field = x;
                    }
                }
                None => {}
            }
        };
    }
    let kwv = |v: Sv| match v {
        Sv::Kw(k) => Some(k),
        _ => None,
    };

    match resolve("font-weight") {
        Some(Err(true)) => s.font_weight = parent.font_weight,
        Some(Err(false)) => s.font_weight = init.font_weight,
        Some(Ok(Sv::Weight(w))) => s.font_weight = w,
        Some(Ok(Sv::Bolder)) => {
            let p = parent.font_weight;
            s.font_weight = if p < 350 {
                400
            } else if p < 550 {
                700
            } else {
                900
            };
        }
        Some(Ok(Sv::Lighter)) => {
            let p = parent.font_weight;
            s.font_weight = if p < 100 {
                p
            } else if p < 550 {
                100
            } else if p < 750 {
                400
            } else {
                700
            };
        }
        _ => {}
    }
    prop!("font-style", italic, |v: Sv| kwv(v).map(|k| k != "normal"));
    prop!("font-variant", small_caps, |v: Sv| kwv(v)
        .map(|k| k == "small-caps"));
    prop!("font-family", font_family, |v: Sv| match v {
        Sv::Family(f) => Some(f),
        _ => None,
    });
    // ex/ch need the primary font's x-height and '0' advance (CSS Values 4); without a
    // font provider they fall back to 0.5em.
    let own_r = loader.font_ratios(&s.font_family, s.font_weight, s.italic);
    let parent_r = loader.font_ratios(&parent.font_family, parent.font_weight, parent.italic);
    let len_px = |l: Len, font: f32| len_px_r(l, font, own_r);
    // font-size first: em/percent are relative to the parent's font size.
    match resolve("font-size") {
        Some(Err(true)) => s.font_size = parent.font_size,
        Some(Err(false)) => s.font_size = init.font_size,
        Some(Ok(Sv::FontSizeKw(k))) => s.font_size = k,
        Some(Ok(Sv::Larger)) => s.font_size = parent.font_size * 1.2,
        Some(Ok(Sv::Smaller)) => s.font_size = parent.font_size / 1.2,
        Some(Ok(Sv::Len(l))) => {
            s.font_size = match len_px_r(l, parent.font_size, parent_r) {
                Lpa::Px(p) => p,
                Lpa::Percent(p) => parent.font_size * p / 100.0,
                Lpa::Calc(px, p) => px + parent.font_size * p / 100.0,
                Lpa::Auto => parent.font_size,
            }
        }
        _ => {}
    }
    let fs = s.font_size;
    let lpa = |v: Sv| match v {
        Sv::Len(l) => Some(len_px(l, fs)),
        Sv::Auto => Some(Lpa::Auto),
        _ => None,
    };
    let px = |v: Sv| match v {
        Sv::Len(l) => match len_px(l, fs) {
            Lpa::Px(p) => Some(p),
            _ => None,
        },
        _ => None,
    };
    match resolve("color") {
        Some(Err(true)) => s.color = parent.color,
        Some(Err(false)) => s.color = init.color,
        Some(Ok(Sv::Color(Col::Rgba(c)))) => s.color = c,
        Some(Ok(Sv::Color(Col::Current))) => s.color = parent.color,
        _ => {}
    }
    let color = s.color;
    let colv = |v: Sv| match v {
        Sv::Color(Col::Rgba(c)) => Some(c),
        Sv::Color(Col::Current) => Some(color),
        _ => None,
    };
    prop!("background-color", background_color, colv);
    prop!("background-image", background_image, |v: Sv| match v {
        Sv::Url(u) => Some(Some(u)),
        Sv::Kw("none") => Some(None),
        _ => None,
    });
    prop!("background-repeat", background_repeat, |v: Sv| match v {
        Sv::Repeat(x, y) => Some((x, y)),
        _ => None,
    });
    prop!(
        "background-position",
        background_position,
        |v: Sv| match v {
            Sv::BgPos(x, y) => Some((len_px(x, fs), len_px(y, fs))),
            _ => None,
        }
    );
    prop!("background-attachment", background_fixed, |v: Sv| match v {
        Sv::Kw(k) => Some(k == "fixed"),
        _ => None,
    });
    // Initial border-color is currentcolor.
    s.border_color = [color; 4];
    s.outline_color = color;
    for (i, side) in SIDES.iter().enumerate() {
        match resolve(&format!("border-{side}-color")) {
            Some(Err(true)) => s.border_color[i] = parent.border_color[i],
            Some(Err(false)) => s.border_color[i] = color,
            Some(Ok(v)) => {
                if let Some(c) = colv(v) {
                    s.border_color[i] = c;
                }
            }
            None => {}
        }
        for (pre, arr, parr, iarr) in [
            ("margin", &mut s.margin, &parent.margin, &init.margin),
            ("padding", &mut s.padding, &parent.padding, &init.padding),
        ] {
            match resolve(&format!("{pre}-{side}")) {
                Some(Err(true)) => arr[i] = parr[i],
                Some(Err(false)) => arr[i] = iarr[i],
                Some(Ok(v)) => {
                    if let Some(x) = lpa(v) {
                        arr[i] = x;
                    }
                }
                None => {}
            }
        }
        match resolve(side) {
            Some(Err(true)) => s.inset[i] = parent.inset[i],
            Some(Err(false)) => s.inset[i] = Lpa::Auto,
            Some(Ok(v)) => {
                if let Some(x) = lpa(v) {
                    s.inset[i] = x;
                }
            }
            None => {}
        }
        match resolve(&format!("border-{side}-style")) {
            Some(Err(true)) => {
                s.border_style[i] = parent.border_style[i];
                s.border_width[i] = 3.0;
            }
            Some(Err(false)) => s.border_style[i] = init.border_style[i],
            Some(Ok(Sv::Kw(k))) => {
                s.border_style[i] = BorderStyle::from_kw(k);
                // Computed width of a 'none' border is 0; the initial width is medium.
                s.border_width[i] = 3.0;
            }
            _ => {}
        }
        match resolve(&format!("border-{side}-width")) {
            Some(Err(true)) => s.border_width[i] = parent.border_width[i],
            Some(Err(false)) => s.border_width[i] = init.border_width[i],
            Some(Ok(v)) => {
                if let Some(p) = px(v) {
                    s.border_width[i] = snap_border(p);
                }
            }
            None => {}
        }
        // Computed border width is 0 when the style is none or hidden.
        if matches!(s.border_style[i], BorderStyle::None | BorderStyle::Hidden) {
            s.border_width[i] = 0.0;
        }
    }
    match resolve("outline-color") {
        Some(Err(true)) => s.outline_color = parent.outline_color,
        Some(Ok(v)) => {
            if let Some(c) = colv(v) {
                s.outline_color = c;
            }
        }
        _ => {}
    }
    if won.contains_key("outline-style") {
        s.outline_width = 3.0;
    }
    prop!("outline-style", outline_style, |v: Sv| kwv(v)
        .map(BorderStyle::from_kw));
    prop!("outline-width", outline_width, |v: Sv| px(v)
        .map(snap_border));
    prop!("outline-offset", outline_offset, px);
    if s.outline_style == BorderStyle::None {
        s.outline_width = 0.0;
    }
    prop!("width", width, lpa);
    prop!("height", height, lpa);
    prop!("min-width", min_width, lpa);
    prop!("min-height", min_height, lpa);
    prop!("max-width", max_width, lpa);
    prop!("max-height", max_height, lpa);
    prop!("flex-basis", flex_basis, lpa);
    prop!("text-indent", text_indent, lpa);
    prop!("display", display, |v: Sv| kwv(v).map(Display::from_kw));
    prop!("position", position, |v: Sv| kwv(v).map(|k| match k {
        "relative" => Position::Relative,
        "absolute" => Position::Absolute,
        "fixed" => Position::Fixed,
        "sticky" => Position::Sticky,
        _ => Position::Static,
    }));
    prop!("float", float, |v: Sv| kwv(v).map(|k| match k {
        "left" | "inline-start" => Float::Left,
        "right" | "inline-end" => Float::Right,
        _ => Float::None,
    }));
    prop!("clear", clear, |v: Sv| kwv(v).map(|k| match k {
        "left" | "inline-start" => Clear::Left,
        "right" | "inline-end" => Clear::Right,
        "both" => Clear::Both,
        _ => Clear::None,
    }));
    let ov = |v: Sv| {
        kwv(v).map(|k| match k {
            "hidden" => Overflow::Hidden,
            "scroll" => Overflow::Scroll,
            "auto" => Overflow::Auto,
            "clip" => Overflow::Clip,
            _ => Overflow::Visible,
        })
    };
    prop!("overflow-x", overflow_x, ov);
    prop!("overflow-y", overflow_y, ov);
    prop!("box-sizing", border_box_sizing, |v: Sv| kwv(v)
        .map(|k| k == "border-box"));
    prop!("z-index", z_index, |v: Sv| match v {
        Sv::Int(i) => Some(Some(i)),
        Sv::Auto => Some(None),
        _ => None,
    });
    match resolve("line-height") {
        Some(Err(true)) => s.line_height = parent.line_height,
        Some(Err(false)) => s.line_height = init.line_height,
        Some(Ok(Sv::Kw(_))) => s.line_height = LineHeight::Normal,
        Some(Ok(Sv::Num(n))) => s.line_height = LineHeight::Number(n),
        Some(Ok(Sv::Len(l))) => {
            s.line_height = match len_px(l, fs) {
                Lpa::Px(p) => LineHeight::Px(p),
                Lpa::Percent(p) => LineHeight::Px(fs * p / 100.0),
                Lpa::Calc(px, p) => LineHeight::Px(px + fs * p / 100.0),
                Lpa::Auto => LineHeight::Normal,
            }
        }
        _ => {}
    }
    prop!("text-align", text_align, |v: Sv| kwv(v).map(|k| match k {
        "left" => TextAlign::Left,
        "right" => TextAlign::Right,
        "center" | "-webkit-center" | "-moz-center" => TextAlign::Center,
        "justify" => TextAlign::Justify,
        "end" => TextAlign::End,
        _ => TextAlign::Start,
    }));
    prop!("letter-spacing", letter_spacing, |v: Sv| match v {
        Sv::Kw(_) => Some(0.0),
        v => px(v),
    });
    prop!("word-spacing", word_spacing, |v: Sv| match v {
        Sv::Kw(_) => Some(Lpa::Px(0.0)),
        v => lpa(v),
    });
    prop!("white-space", white_space, |v: Sv| kwv(v).map(
        |k| match k {
            "pre" => WhiteSpace::Pre,
            "nowrap" => WhiteSpace::Nowrap,
            "pre-wrap" => WhiteSpace::PreWrap,
            "pre-line" => WhiteSpace::PreLine,
            "break-spaces" => WhiteSpace::BreakSpaces,
            _ => WhiteSpace::Normal,
        }
    ));
    prop!("text-transform", text_transform, |v: Sv| kwv(v).map(
        |k| match k {
            "uppercase" => TextTransform::Uppercase,
            "lowercase" => TextTransform::Lowercase,
            "capitalize" => TextTransform::Capitalize,
            _ => TextTransform::None,
        }
    ));
    prop!("vertical-align", vertical_align, |v: Sv| match v {
        Sv::Kw(k) => Some(match k {
            "sub" => VerticalAlign::Sub,
            "super" => VerticalAlign::Super,
            "top" => VerticalAlign::Top,
            "text-top" => VerticalAlign::TextTop,
            "middle" => VerticalAlign::Middle,
            "bottom" => VerticalAlign::Bottom,
            "text-bottom" => VerticalAlign::TextBottom,
            _ => VerticalAlign::Baseline,
        }),
        Sv::Len(l) => Some(VerticalAlign::Len(match len_px(l, fs) {
            // Percentages refer to the element's own line-height.
            Lpa::Percent(p) => Lpa::Px(p / 100.0 * s.line_height_px()),
            Lpa::Calc(px, p) => Lpa::Px(px + p / 100.0 * s.line_height_px()),
            x => x,
        })),
        _ => None,
    });
    // Text decorations propagate to descendants (not inherited, but painted through).
    s.underline = parent.underline;
    s.overline = parent.overline;
    s.line_through = parent.line_through;
    s.decoration_color = parent.decoration_color;
    match resolve("text-decoration-line") {
        Some(Ok(Sv::Family(set))) => {
            let dc = match resolve("text-decoration-color") {
                Some(Ok(v)) => colv(v),
                _ => None,
            };
            if !set.is_empty() {
                s.decoration_color = Some(dc.unwrap_or(color));
            }
            s.underline |= set.iter().any(|x| x == "underline");
            s.overline |= set.iter().any(|x| x == "overline");
            s.line_through |= set.iter().any(|x| x == "line-through");
        }
        Some(Err(false)) => {}
        _ => {}
    }
    match resolve("visibility") {
        Some(Err(true)) => {
            s.visible = parent.visible;
            s.visibility_collapse = parent.visibility_collapse;
        }
        Some(Err(false)) => {
            s.visible = true;
            s.visibility_collapse = false;
        }
        Some(Ok(Sv::Kw(k))) => {
            s.visible = k == "visible";
            s.visibility_collapse = k == "collapse";
        }
        _ => {}
    }
    prop!("direction", rtl, |v: Sv| kwv(v).map(|k| k == "rtl"));
    prop!("unicode-bidi", bidi_override, |v: Sv| kwv(v)
        .map(|k| k.contains("override")));
    prop!("list-style-type", list_style_type, |v: Sv| kwv(v)
        .map(String::from));
    prop!("list-style-position", list_style_inside, |v: Sv| kwv(v)
        .map(|k| k == "inside"));
    prop!("list-style-image", list_style_image, |v: Sv| match v {
        Sv::Url(u) => Some(Some(u)),
        Sv::Kw(_) => Some(None),
        _ => None,
    });
    match resolve("content") {
        Some(Ok(Sv::Content(c))) => s.content = Some(c),
        Some(Ok(Sv::Kw(k))) => {
            s.content = None;
            s.content_none = k == "none";
        }
        Some(Err(true)) => {
            s.content = parent.content.clone();
            s.content_none = parent.content_none;
        }
        _ => {}
    }
    prop!("counter-reset", counter_reset, |v: Sv| match v {
        Sv::Counters(c) => Some(c),
        _ => None,
    });
    prop!("counter-increment", counter_increment, |v: Sv| match v {
        Sv::Counters(c) => Some(c),
        _ => None,
    });
    prop!("quotes", quotes, |v: Sv| match v {
        Sv::Quotes(q) => Some(Some(q)),
        Sv::Auto => Some(None),
        _ => None,
    });
    prop!("border-collapse", border_collapse, |v: Sv| kwv(v)
        .map(|k| k == "collapse"));
    prop!("border-spacing", border_spacing, |v: Sv| match v {
        Sv::Pair(a, b) => match (len_px(a, fs), len_px(b, fs)) {
            (Lpa::Px(x), Lpa::Px(y)) => Some((x, y)),
            _ => None,
        },
        _ => None,
    });
    prop!("table-layout", table_layout_fixed, |v: Sv| kwv(v)
        .map(|k| k == "fixed"));
    prop!("caption-side", caption_bottom, |v: Sv| kwv(v)
        .map(|k| k == "bottom"));
    prop!("empty-cells", empty_cells_hide, |v: Sv| kwv(v)
        .map(|k| k == "hide"));
    prop!("opacity", opacity, |v: Sv| match v {
        Sv::Num(n) => Some(n),
        _ => None,
    });
    prop!("flex-direction", flex_direction, |v: Sv| kwv(v).map(
        |k| match k {
            "row-reverse" => FlexDirection::RowReverse,
            "column" => FlexDirection::Column,
            "column-reverse" => FlexDirection::ColumnReverse,
            _ => FlexDirection::Row,
        }
    ));
    prop!("flex-wrap", flex_wrap, |v: Sv| kwv(v)
        .map(|k| k != "nowrap"));
    prop!("flex-wrap", flex_wrap_reverse, |v: Sv| kwv(v)
        .map(|k| k == "wrap-reverse"));
    let num = |v: Sv| match v {
        Sv::Num(n) => Some(n),
        _ => None,
    };
    prop!("flex-grow", flex_grow, num);
    prop!("flex-shrink", flex_shrink, num);
    let al = |v: Sv| kwv(v).map(Align::from_kw);
    prop!("justify-content", justify_content, al);
    prop!("align-items", align_items, al);
    prop!("align-self", align_self, al);
    prop!("align-content", align_content, al);
    prop!("order", order, |v: Sv| match v {
        Sv::Int(i) => Some(i),
        _ => None,
    });
    let gap = |v: Sv| match v {
        Sv::Kw(_) => Some(None),
        v => lpa(v).map(Some),
    };
    prop!("row-gap", row_gap, gap);
    prop!("column-gap", column_gap, gap);
    prop!("overflow-wrap", break_word, |v: Sv| kwv(v)
        .map(|k| k != "normal"));
}

/// Border widths are snapped to whole device pixels (at least 1px when non-zero), as in
/// Chromium and Gecko at 1x.
fn snap_border(p: f32) -> f32 {
    if p <= 0.0 {
        0.0
    } else if p < 1.0 {
        1.0
    } else {
        p.floor()
    }
}

#[cfg(test)]
mod tests;
