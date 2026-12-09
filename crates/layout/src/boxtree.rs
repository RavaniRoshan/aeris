//! Box tree generation (CSS Display 3, CSS 2.2 sections 9.2 and 12): principal boxes,
//! generated content (::before/::after with counters and quotes), list markers, anonymous
//! block boxes around inline runs, and block-in-inline splitting.
use aeris_dom::{Document, NodeData, NodeId, Ns};
use aeris_style::{ComputedStyle, ContentItem, Display, Position, PseudoElement, Styles};
use std::rc::Rc;

pub(crate) type BoxId = usize;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BoxKind {
    /// Block container (block, list-item, flow-root, inline-block inner, cells, captions).
    Block,
    /// Inline box.
    Inline,
    /// Text (whitespace not yet processed).
    Text(String),
    /// Replaced element with intrinsic size in CSS px, if known.
    Replaced {
        intrinsic: Option<(f32, f32)>,
        image: Option<usize>,
    },
    LineBreak,
    /// Outside list marker (its text).
    Marker(String),
    Table,
    TableRowGroup,
    TableRow,
    TableCell,
    TableCaption,
    TableColumn,
    TableColumnGroup,
    Flex,
}

pub(crate) struct LBox {
    pub kind: BoxKind,
    pub style: Rc<ComputedStyle>,
    pub node: Option<NodeId>,
    pub children: Vec<BoxId>,
    /// Element local name ("" for anonymous and generated boxes).
    pub name: String,
    /// Table cells: (colspan, rowspan; 0 = to the end of the row group). Columns: span.
    pub span: (u32, u32),
}

/// Decoded image (premultiplied RGBA8) supplied by the embedder.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Rc<Vec<u8>>,
}

/// Provides images for `<img src>` (and later CSS images). Never fetches by itself.
pub trait ImageSource {
    fn image(&self, src: &str) -> Option<DecodedImage>;
}

pub struct NoImages;
impl ImageSource for NoImages {
    fn image(&self, _: &str) -> Option<DecodedImage> {
        None
    }
}

pub(crate) struct BoxTree {
    pub boxes: Vec<LBox>,
    pub root: Option<BoxId>,
    pub images: Vec<DecodedImage>,
    pub bg_images: std::collections::HashMap<String, usize>,
}

impl BoxTree {
    pub fn get(&self, b: BoxId) -> &LBox {
        &self.boxes[b]
    }
    pub fn is_block_level(&self, b: BoxId) -> bool {
        let x = &self.boxes[b];
        match &x.kind {
            BoxKind::Text(_) | BoxKind::LineBreak | BoxKind::Inline => false,
            BoxKind::Marker(_) => false,
            BoxKind::TableRowGroup
            | BoxKind::TableRow
            | BoxKind::TableCell
            | BoxKind::TableCaption
            | BoxKind::TableColumn
            | BoxKind::TableColumnGroup => true,
            _ => !x.style.display.is_inline_level(),
        }
    }
    /// Out-of-flow (float or absolutely positioned): ignored when classifying block vs inline
    /// content of a container.
    pub fn is_out_of_flow(&self, b: BoxId) -> bool {
        let s = &self.boxes[b].style;
        !matches!(self.boxes[b].kind, BoxKind::Text(_)) && (s.floats() || s.out_of_flow())
    }
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    images: &'a dyn ImageSource,
    t: BoxTree,
    /// CSS counters: stack of (name, value); scopes are truncated when a parent finishes.
    counters: Vec<(String, i32)>,
    quote_depth: i32,
    unsupported: Vec<String>,
    /// Inside list markers (not part of ::first-letter).
    inside_markers: Vec<BoxId>,
}

const REPLACED: &[&str] = &[
    "img", "video", "canvas", "iframe", "embed", "object", "svg", "math", "meter", "progress",
    "audio",
];

/// Text-like input types rendered as a single-line text field.
const TEXT_INPUTS: &[&str] = &[
    "text", "search", "email", "url", "tel", "number", "password",
];

pub(crate) fn roman(mut n: i32, upper: bool) -> String {
    if n <= 0 || n >= 4000 {
        return n.to_string();
    }
    let t = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in t {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    if upper {
        s.to_ascii_uppercase()
    } else {
        s
    }
}

fn alpha(n: i32, base: &[char]) -> String {
    if n <= 0 {
        return n.to_string();
    }
    let k = base.len() as i32;
    let mut n = n;
    let mut out = vec![];
    while n > 0 {
        n -= 1;
        out.push(base[(n % k) as usize]);
        n /= k;
    }
    out.iter().rev().collect()
}

/// Counter value text in a list-style-type.
pub(crate) fn counter_text(n: i32, style: &str) -> String {
    match style {
        "decimal" => n.to_string(),
        "decimal-leading-zero" => {
            if (0..10).contains(&n) {
                format!("0{n}")
            } else {
                n.to_string()
            }
        }
        "lower-roman" => roman(n, false),
        "upper-roman" => roman(n, true),
        "lower-alpha" | "lower-latin" => alpha(n, &('a'..='z').collect::<Vec<_>>()),
        "upper-alpha" | "upper-latin" => alpha(n, &('A'..='Z').collect::<Vec<_>>()),
        "lower-greek" => alpha(n, &"αβγδεζηθικλμνξοπρστυφχψω".chars().collect::<Vec<_>>()),
        "disc" => "\u{2022}".into(),
        "circle" => "\u{25e6}".into(),
        "square" => "\u{25aa}".into(),
        "none" => String::new(),
        _ => n.to_string(),
    }
}

impl Builder<'_> {
    fn note(&mut self, s: impl Into<String>) {
        let s = s.into();
        if !self.unsupported.contains(&s) {
            self.unsupported.push(s);
        }
    }
    fn new_box(&mut self, kind: BoxKind, style: Rc<ComputedStyle>, node: Option<NodeId>) -> BoxId {
        let name = node
            .and_then(|n| self.doc.name(n))
            .unwrap_or("")
            .to_string();
        if let Some(u) = style.background_image.clone() {
            if !self.t.bg_images.contains_key(&u) {
                match self.images.image(&u) {
                    Some(img) => {
                        self.t.images.push(img);
                        let i = self.t.images.len() - 1;
                        self.t.bg_images.insert(u, i);
                    }
                    None => self.note("background-image (image not available)"),
                }
            }
        }
        let mut span = (1, 1);
        if let Some(n) = node {
            let num = |k: &str| {
                self.doc
                    .attr(n, k)
                    .and_then(|v| v.trim().parse::<u32>().ok())
            };
            if matches!(kind, BoxKind::TableCell) {
                span = (
                    num("colspan").unwrap_or(1).clamp(1, 1000),
                    num("rowspan").unwrap_or(1).min(65534),
                );
            } else if matches!(kind, BoxKind::TableColumn | BoxKind::TableColumnGroup) {
                span = (num("span").unwrap_or(1).clamp(1, 1000), 1);
            }
        }
        self.t.boxes.push(LBox {
            kind,
            style,
            node,
            children: vec![],
            name,
            span,
        });
        self.t.boxes.len() - 1
    }

    fn counter_value(&self, name: &str) -> Option<i32> {
        self.counters
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| *v)
    }

    fn apply_counters(&mut self, s: &ComputedStyle, list_item: bool) {
        for (n, v) in &s.counter_reset {
            self.counters.push((n.clone(), *v));
        }
        let mut incs = s.counter_increment.clone();
        if list_item && !incs.iter().any(|(n, _)| n == "list-item") {
            incs.push(("list-item".into(), 1));
        }
        for (n, v) in incs {
            match self.counters.iter_mut().rev().find(|(x, _)| *x == n) {
                Some(c) => c.1 += v,
                None => self.counters.push((n, v)),
            }
        }
    }

    fn content_text(&mut self, el: NodeId, items: &[ContentItem], s: &ComputedStyle) -> String {
        let mut out = String::new();
        let quotes = s.quotes.clone().unwrap_or_else(|| {
            vec![
                ("\u{201c}".into(), "\u{201d}".into()),
                ("\u{2018}".into(), "\u{2019}".into()),
            ]
        });
        for it in items {
            match it {
                ContentItem::Str(t) => out.push_str(t),
                ContentItem::Attr(a) => {
                    if let Some(v) = self.doc.attr(el, a) {
                        out.push_str(v);
                    }
                }
                ContentItem::Counter { name, sep, style } => match sep {
                    None => {
                        let v = self.counter_value(name).unwrap_or(0);
                        out.push_str(&counter_text(v, style));
                    }
                    Some(sep) => {
                        let vals: Vec<String> = self
                            .counters
                            .iter()
                            .filter(|(n, _)| n == name)
                            .map(|(_, v)| counter_text(*v, style))
                            .collect();
                        if vals.is_empty() {
                            out.push_str(&counter_text(0, style));
                        } else {
                            out.push_str(&vals.join(sep));
                        }
                    }
                },
                ContentItem::OpenQuote => {
                    if !quotes.is_empty() {
                        let q = &quotes[(self.quote_depth.max(0) as usize).min(quotes.len() - 1)];
                        out.push_str(&q.0);
                    }
                    self.quote_depth += 1;
                }
                ContentItem::CloseQuote => {
                    if self.quote_depth > 0 {
                        self.quote_depth -= 1;
                        if !quotes.is_empty() {
                            let q = &quotes[(self.quote_depth as usize).min(quotes.len() - 1)];
                            out.push_str(&q.1);
                        }
                    }
                }
                ContentItem::NoOpenQuote => self.quote_depth += 1,
                ContentItem::NoCloseQuote => self.quote_depth = (self.quote_depth - 1).max(0),
            }
        }
        out
    }

    fn pseudo_box(&mut self, el: NodeId, p: PseudoElement) -> Option<BoxId> {
        let s = self.styles.pseudo(el, p)?.clone();
        let items = s.content.clone()?;
        self.apply_counters(&s, false);
        let text = self.content_text(el, &items, &s);
        let kind = match s.display {
            Display::Inline => BoxKind::Inline,
            Display::None => return None,
            _ => BoxKind::Block,
        };
        let st = Rc::new(s);
        let b = self.new_box(kind, st.clone(), None);
        if !text.is_empty() {
            let ts = Rc::new(st.anonymous_child(Display::Inline));
            let t = self.new_box(BoxKind::Text(text), ts, None);
            self.t.boxes[b].children.push(t);
        }
        Some(b)
    }

    fn marker(&mut self, el: NodeId, s: &ComputedStyle) -> Option<BoxId> {
        let ms = self
            .styles
            .pseudo(el, PseudoElement::Marker)
            .cloned()
            .unwrap_or_else(|| s.anonymous_child(Display::Inline));
        if let Some(items) = ms.content.clone() {
            let text = self.content_text(el, &items, &ms);
            let st = Rc::new(ms);
            return Some(self.marker_box(text, st, s.list_style_inside));
        }
        if s.list_style_image.is_some() {
            self.note("list-style-image");
        }
        let t = &s.list_style_type;
        if t == "none" {
            return None;
        }
        let n = self.counter_value("list-item").unwrap_or(1);
        let text = match t.as_str() {
            "disc" | "circle" | "square" => counter_text(n, t),
            _ => format!("{}. ", counter_text(n, t)),
        };
        Some(self.marker_box(text, Rc::new(ms), s.list_style_inside))
    }

    fn marker_box(&mut self, text: String, st: Rc<ComputedStyle>, inside: bool) -> BoxId {
        if inside {
            let b = self.new_box(BoxKind::Inline, st.clone(), None);
            let t = self.new_box(
                BoxKind::Text(if text.chars().count() == 1 {
                    format!("{text} ")
                } else {
                    text
                }),
                st,
                None,
            );
            self.t.boxes[b].children.push(t);
            self.inside_markers.push(b);
            b
        } else {
            self.new_box(BoxKind::Marker(text), st, None)
        }
    }

    // ---------- form controls (HTML 15.5, simplified) ----------

    /// A form control box: an inline-block (per UA style) whose content is generated from
    /// the control's state (value, placeholder, checkedness, label), not from DOM children.
    fn form_control(&mut self, id: NodeId, name: &str, st: Rc<ComputedStyle>) -> BoxId {
        let b = self.new_box(BoxKind::Block, st.clone(), Some(id));
        let ty = self
            .doc
            .attr(id, "type")
            .map(|t| t.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "text".into());
        let focused = self.doc.focused == Some(id);
        let text_style = Rc::new(st.anonymous_child(Display::Inline));
        let mut kids = vec![];
        let mut push_text = |me: &mut Self, s: String, style: Rc<ComputedStyle>| {
            if !s.is_empty() {
                let t = me.new_box(BoxKind::Text(s), style, None);
                kids.push(t);
            }
        };
        let mut caret = false;
        match name {
            "textarea" => {
                push_text(self, self.doc.control_value(id), text_style.clone());
                caret = focused;
            }
            "select" => {
                let v = self.doc.control_value(id);
                // Label of the selected option (by value), else the value itself.
                let label = self
                    .doc
                    .descendants(id)
                    .into_iter()
                    .filter(|n| self.doc.name(*n) == Some("option"))
                    .find(|o| {
                        self.doc
                            .attr(*o, "value")
                            .map(String::from)
                            .unwrap_or_else(|| self.doc.text_content(*o).trim().to_string())
                            == v
                    })
                    .map(|o| self.doc.text_content(o).trim().to_string())
                    .unwrap_or(v);
                push_text(self, format!("{label} \u{25BE}"), text_style.clone());
            }
            _ => match ty.as_str() {
                "checkbox" | "radio" => {
                    // Intrinsic size 13x13 (11x11 content + 1px UA border); stretchable like
                    // other widgets. The mark is an inner 7x7 box.
                    let mut inner = st.anonymous_child(Display::Block);
                    inner.width = aeris_style::Lpa::Px(11.0);
                    inner.height = aeris_style::Lpa::Px(11.0);
                    let ib = self.new_box(BoxKind::Block, Rc::new(inner), None);
                    if self.doc.checkedness(id) {
                        let mut m = st.anonymous_child(Display::Block);
                        m.width = aeris_style::Lpa::Px(7.0);
                        m.height = aeris_style::Lpa::Px(7.0);
                        m.margin = [aeris_style::Lpa::Px(2.0); 4];
                        m.background_color = st.color;
                        let mk = self.new_box(BoxKind::Block, Rc::new(m), None);
                        self.t.boxes[ib].children.push(mk);
                    }
                    kids.push(ib);
                }
                "submit" | "reset" | "button" => {
                    let label = self
                        .doc
                        .attr(id, "value")
                        .map(String::from)
                        .unwrap_or_else(|| {
                            match ty.as_str() {
                                "submit" => "Submit",
                                "reset" => "Reset",
                                _ => "",
                            }
                            .to_string()
                        });
                    push_text(self, label, text_style.clone());
                }
                "hidden" => {}
                t => {
                    if !TEXT_INPUTS.contains(&t) {
                        self.note(format!("input type={t} (rendered as a text field)"));
                    }
                    let v = self.doc.control_value(id);
                    if v.is_empty() {
                        if let Some(ph) = self.doc.attr(id, "placeholder") {
                            let mut ps = st.anonymous_child(Display::Inline);
                            ps.color = aeris_style::Rgba(117, 117, 117, 255);
                            push_text(self, ph.replace(['\n', '\r'], ""), Rc::new(ps));
                        }
                    } else if t == "password" {
                        push_text(
                            self,
                            "\u{2022}".repeat(v.chars().count()),
                            text_style.clone(),
                        );
                    } else {
                        push_text(self, v, text_style.clone());
                    }
                    caret = focused;
                }
            },
        }
        if caret {
            let mut c = st.anonymous_child(Display::InlineBlock);
            c.width = aeris_style::Lpa::Px(1.0);
            c.height = aeris_style::Lpa::Px(st.font_size);
            c.background_color = st.color;
            c.vertical_align = aeris_style::VerticalAlign::TextBottom;
            let cb = self.new_box(BoxKind::Block, Rc::new(c), None);
            kids.push(cb);
        }
        self.t.boxes[b].children = kids;
        b
    }

    // ---------- ::first-letter (CSS Pseudo-Elements 4 section 2.1) ----------

    /// Wrap the first letter of every block container that has a `::first-letter` style.
    /// Runs after anonymous box fixup. Boxes are visited in creation order (ancestors
    /// first), so a descendant's first letter nests inside the ancestor's.
    fn first_letters(&mut self) {
        let n = self.t.boxes.len();
        for b in 0..n {
            let x = &self.t.boxes[b];
            if !matches!(
                x.kind,
                BoxKind::Block | BoxKind::TableCell | BoxKind::TableCaption
            ) {
                continue;
            }
            let Some(el) = x.node else { continue };
            if self.styles.pseudo(el, PseudoElement::FirstLine).is_some() {
                self.note("::first-line (styles not applied)");
            }
            let Some(fl) = self.styles.pseudo(el, PseudoElement::FirstLetter) else {
                continue;
            };
            let fl = fl.clone();
            if let Some((parent, idx)) = self.first_text(b, 0) {
                self.split_first_letter(parent, idx, fl);
            }
        }
    }

    /// The first text box on the first line of `b`: (parent, child index).
    fn first_text(&self, b: BoxId, depth: u32) -> Option<(BoxId, usize)> {
        if depth > 64 {
            return None;
        }
        for (i, &k) in self.t.boxes[b].children.iter().enumerate() {
            if self.t.is_out_of_flow(k) || self.inside_markers.contains(&k) {
                continue;
            }
            let kb = &self.t.boxes[k];
            match &kb.kind {
                BoxKind::Text(t) => {
                    let collapsible = !matches!(
                        kb.style.white_space,
                        aeris_style::WhiteSpace::Pre
                            | aeris_style::WhiteSpace::PreWrap
                            | aeris_style::WhiteSpace::BreakSpaces
                    );
                    if collapsible
                        && t.chars()
                            .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
                    {
                        continue;
                    }
                    return Some((b, i));
                }
                BoxKind::Marker(_) => continue,
                BoxKind::Inline => {
                    if let Some(r) = self.first_text(k, depth + 1) {
                        return Some(r);
                    }
                }
                BoxKind::Block if self.t.is_block_level(k) => {
                    if let Some(r) = self.first_text(k, depth + 1) {
                        return Some(r);
                    }
                    // A block with no line boxes does not end the search; one with
                    // content that is not text (e.g. an image) does.
                    if self.has_inflow_content(k) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        None
    }

    fn has_inflow_content(&self, b: BoxId) -> bool {
        self.t.boxes[b].children.iter().any(|&k| {
            !self.t.is_out_of_flow(k)
                && match &self.t.boxes[k].kind {
                    BoxKind::Text(t) => !t.trim().is_empty(),
                    BoxKind::Inline | BoxKind::Block => self.has_inflow_content(k),
                    BoxKind::Marker(_) => false,
                    _ => true,
                }
        })
    }

    fn split_first_letter(&mut self, parent: BoxId, idx: usize, fl: ComputedStyle) {
        let k = self.t.boxes[parent].children[idx];
        let BoxKind::Text(text) = self.t.boxes[k].kind.clone() else {
            return;
        };
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut i = 0;
        while i < chars.len() && chars[i].1.is_whitespace() {
            i += 1;
        }
        let start = i;
        while i < chars.len() && aeris_unicode::is_first_letter_punctuation(chars[i].1) {
            i += 1;
        }
        // The letter: the next character that is not a space (with its combining marks).
        if i >= chars.len() || chars[i].1.is_whitespace() {
            return;
        }
        i += 1;
        while i < chars.len() && is_mark(chars[i].1) {
            i += 1;
        }
        while i < chars.len() && aeris_unicode::is_first_letter_punctuation(chars[i].1) {
            i += 1;
        }
        let byte = |j: usize| chars.get(j).map_or(text.len(), |c| c.0);
        let (lead, letter, rest) = (
            &text[..byte(start)],
            &text[byte(start)..byte(i)],
            &text[byte(i)..],
        );
        let text_style = self.t.boxes[k].style.clone();
        let kind = if fl.floats() {
            BoxKind::Block
        } else {
            BoxKind::Inline
        };
        let fls = Rc::new(fl);
        let flb = self.new_box(kind, fls.clone(), None);
        let lt = self.new_box(
            BoxKind::Text(letter.to_string()),
            Rc::new(fls.anonymous_child(Display::Inline)),
            None,
        );
        self.t.boxes[flb].children.push(lt);
        let mut repl = vec![];
        if !lead.is_empty() {
            repl.push(self.new_box(BoxKind::Text(lead.to_string()), text_style.clone(), None));
        }
        repl.push(flb);
        if !rest.is_empty() {
            repl.push(self.new_box(BoxKind::Text(rest.to_string()), text_style, None));
        }
        self.t.boxes[parent].children.splice(idx..idx + 1, repl);
    }

    fn replaced_size(&mut self, el: NodeId, name: &str) -> (Option<(f32, f32)>, Option<usize>) {
        if name == "img" {
            if let Some(src) = self.doc.attr(el, "src") {
                if let Some(img) = self.images.image(src) {
                    let sz = (img.width as f32, img.height as f32);
                    self.t.images.push(img);
                    return (Some(sz), Some(self.t.images.len() - 1));
                }
            }
            self.note("replaced element <img> (image not available)");
            return (None, None);
        }
        let dim = |k: &str| {
            self.doc
                .attr(el, k)
                .and_then(|v| v.trim().parse::<f32>().ok())
        };
        match name {
            "canvas" => (
                Some((
                    dim("width").unwrap_or(300.0),
                    dim("height").unwrap_or(150.0),
                )),
                None,
            ),
            "video" | "iframe" | "embed" | "object" => {
                self.note(format!("replaced element <{name}> content"));
                (
                    Some((
                        dim("width").unwrap_or(300.0),
                        dim("height").unwrap_or(150.0),
                    )),
                    None,
                )
            }
            _ => {
                self.note(format!("replaced element <{name}>"));
                (None, None)
            }
        }
    }

    /// Boxes generated by `id` for its parent's child list.
    fn node(&mut self, id: NodeId, out: &mut Vec<BoxId>, parent_style: &Rc<ComputedStyle>) {
        let n = self.doc.node(id).unwrap();
        match &n.data {
            NodeData::Text(t) => {
                if !t.is_empty() {
                    let st = Rc::new(parent_style.anonymous_child(Display::Inline));
                    let b = self.new_box(BoxKind::Text(t.clone()), st, None);
                    out.push(b);
                }
            }
            NodeData::Element { name, ns, .. } => {
                let Some(s) = self.styles.get(id) else {
                    return;
                };
                if *ns == Ns::Other {
                    // Unknown-namespace elements: rendered as inline boxes (no semantics).
                }
                let name = name.clone();
                let ns = *ns;
                match s.display {
                    Display::None => return,
                    Display::Contents => {
                        self.apply_counters(&s.clone(), false);
                        let kids = self.doc.node(id).unwrap().children.clone();
                        let ps = Rc::new(s.clone());
                        for c in kids {
                            self.node(c, out, &ps);
                        }
                        return;
                    }
                    _ => {}
                }
                let st = Rc::new(s.clone());
                if ns == Ns::Svg && name != "svg" {
                    return;
                }
                if ns == Ns::Html && matches!(name.as_str(), "input" | "textarea" | "select") {
                    let b = self.form_control(id, &name, st);
                    out.push(b);
                    return;
                }
                if ns == Ns::Html && REPLACED.contains(&name.as_str())
                    || (ns == Ns::Svg && name == "svg")
                    || (ns == Ns::MathMl && name == "math")
                {
                    let (intrinsic, image) = self.replaced_size(id, &name);
                    let b = self.new_box(BoxKind::Replaced { intrinsic, image }, st, Some(id));
                    out.push(b);
                    return;
                }
                if ns == Ns::Html && name == "br" {
                    let b = self.new_box(BoxKind::LineBreak, st, Some(id));
                    out.push(b);
                    return;
                }
                let kind = match s.display {
                    Display::Inline => BoxKind::Inline,
                    Display::Table | Display::InlineTable => BoxKind::Table,
                    Display::TableRowGroup
                    | Display::TableHeaderGroup
                    | Display::TableFooterGroup => BoxKind::TableRowGroup,
                    Display::TableRow => BoxKind::TableRow,
                    Display::TableCell => BoxKind::TableCell,
                    Display::TableCaption => BoxKind::TableCaption,
                    Display::TableColumn => BoxKind::TableColumn,
                    Display::TableColumnGroup => BoxKind::TableColumnGroup,
                    Display::Flex | Display::InlineFlex => BoxKind::Flex,
                    Display::Grid | Display::InlineGrid => {
                        self.note("grid layout (laid out as block)");
                        BoxKind::Block
                    }
                    _ => BoxKind::Block,
                };
                if s.position == Position::Sticky {
                    self.note("position: sticky (laid out as relative without offsets)");
                }
                let saved = self.counters.len();
                let list_item = s.display == Display::ListItem;
                if ns == Ns::Html && matches!(name.as_str(), "ol" | "ul" | "menu" | "dir") {
                    let start = self
                        .doc
                        .attr(id, "start")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                        .unwrap_or(1);
                    self.counters.push(("list-item".into(), start - 1));
                }
                if list_item {
                    if let Some(v) = self
                        .doc
                        .attr(id, "value")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                    {
                        match self
                            .counters
                            .iter_mut()
                            .rev()
                            .find(|(x, _)| x == "list-item")
                        {
                            Some(c) => c.1 = v - 1,
                            None => self.counters.push(("list-item".into(), v - 1)),
                        }
                    }
                }
                self.apply_counters(&s.clone(), list_item);
                let b = self.new_box(kind, st.clone(), Some(id));
                let mut kids = vec![];
                if list_item {
                    if let Some(m) = self.marker(id, s) {
                        kids.push(m);
                    }
                }
                let inner_saved = self.counters.len();
                if let Some(x) = self.pseudo_box(id, PseudoElement::Before) {
                    kids.push(x);
                }
                for c in self.doc.node(id).unwrap().children.clone() {
                    self.node(c, &mut kids, &st);
                }
                if let Some(x) = self.pseudo_box(id, PseudoElement::After) {
                    kids.push(x);
                }
                // Counter scopes created by children end with this element.
                self.counters.truncate(inner_saved);
                self.t.boxes[b].children = kids;
                let _ = saved;
                out.push(b);
            }
            _ => {}
        }
    }

    /// Ensure block containers hold either only block-level or only inline-level children
    /// (anonymous block boxes, CSS 2.2 9.2.1.1), splitting inlines around blocks.
    fn fixup(&mut self, b: BoxId) {
        let kids = self.t.boxes[b].children.clone();
        for &k in &kids {
            self.fixup(k);
        }
        let kind = self.t.boxes[b].kind.clone();
        match kind {
            BoxKind::Table => return self.fix_table(b),
            BoxKind::TableRowGroup => return self.fix_group(b),
            BoxKind::TableRow => return self.fix_row(b),
            _ => {}
        }
        if !matches!(kind, BoxKind::Inline) {
            self.wrap_orphans(b);
        }
        let kids = self.t.boxes[b].children.clone();
        if !matches!(
            kind,
            BoxKind::Block | BoxKind::TableCell | BoxKind::TableCaption | BoxKind::Flex
        ) {
            return;
        }
        // Split inline boxes containing block-level descendants.
        let mut flat = vec![];
        for k in kids {
            self.split_inline(k, &mut flat);
        }
        let in_flow: Vec<BoxId> = flat
            .iter()
            .copied()
            .filter(|c| !self.t.is_out_of_flow(*c))
            .collect();
        let any_block = in_flow.iter().any(|c| self.t.is_block_level(*c));
        let any_inline = in_flow
            .iter()
            .any(|c| !self.t.is_block_level(*c) && !self.is_collapsible_ws(*c));
        if kind == BoxKind::Flex {
            // Flex items: each in-flow child; contiguous inline runs become anonymous items.
            let mut out = vec![];
            let mut run = vec![];
            for c in flat {
                if self.t.is_block_level(c) || self.t.is_out_of_flow(c) {
                    self.flush_run(b, &mut run, &mut out);
                    out.push(c);
                } else {
                    run.push(c);
                }
            }
            self.flush_run(b, &mut run, &mut out);
            self.t.boxes[b].children = out;
            return;
        }
        if !any_block || !any_inline {
            if any_block {
                // Drop collapsible whitespace text between blocks.
                flat.retain(|c| !self.is_collapsible_ws(*c));
            }
            self.t.boxes[b].children = flat;
            return;
        }
        let mut out = vec![];
        let mut run = vec![];
        for c in flat {
            if self.t.is_block_level(c) {
                self.flush_run(b, &mut run, &mut out);
                out.push(c);
            } else {
                run.push(c);
            }
        }
        self.flush_run(b, &mut run, &mut out);
        self.t.boxes[b].children = out;
    }

    fn is_table_part(&self, b: BoxId) -> bool {
        matches!(
            self.t.boxes[b].kind,
            BoxKind::TableRowGroup
                | BoxKind::TableRow
                | BoxKind::TableCell
                | BoxKind::TableCaption
                | BoxKind::TableColumn
                | BoxKind::TableColumnGroup
        )
    }

    fn anon(&mut self, parent: BoxId, kind: BoxKind, display: Display, kids: Vec<BoxId>) -> BoxId {
        let st = Rc::new(self.t.boxes[parent].style.anonymous_child(display));
        let a = self.new_box(kind, st, None);
        self.t.boxes[a].children = kids;
        a
    }

    /// CSS 2.2 17.2.1 rule 3: orphan table-internal boxes get an anonymous table parent.
    fn wrap_orphans(&mut self, b: BoxId) {
        let kids = self.t.boxes[b].children.clone();
        if !kids.iter().any(|k| self.is_table_part(*k)) {
            return;
        }
        let mut out = vec![];
        let mut run: Vec<BoxId> = vec![];
        for k in kids {
            if self.is_table_part(k) || (!run.is_empty() && self.is_collapsible_ws(k)) {
                run.push(k);
            } else {
                if !run.is_empty() {
                    let t = self.anon(b, BoxKind::Table, Display::Table, std::mem::take(&mut run));
                    self.fix_table(t);
                    out.push(t);
                }
                out.push(k);
            }
        }
        if !run.is_empty() {
            let t = self.anon(b, BoxKind::Table, Display::Table, run);
            self.fix_table(t);
            out.push(t);
        }
        self.t.boxes[b].children = out;
    }

    fn fix_table(&mut self, b: BoxId) {
        let kids = self.t.boxes[b].children.clone();
        let mut out = vec![];
        let mut rows: Vec<BoxId> = vec![];
        let mut cells: Vec<BoxId> = vec![];
        let flush_cells = |this: &mut Self, cells: &mut Vec<BoxId>, rows: &mut Vec<BoxId>| {
            if cells.is_empty() {
                return;
            }
            if cells.iter().all(|c| this.is_collapsible_ws(*c)) {
                cells.clear();
                return;
            }
            let r = this.anon(
                b,
                BoxKind::TableRow,
                Display::TableRow,
                std::mem::take(cells),
            );
            this.fix_row(r);
            rows.push(r);
        };
        let flush_rows = |this: &mut Self, rows: &mut Vec<BoxId>, out: &mut Vec<BoxId>| {
            if rows.is_empty() {
                return;
            }
            let g = this.anon(
                b,
                BoxKind::TableRowGroup,
                Display::TableRowGroup,
                std::mem::take(rows),
            );
            out.push(g);
        };
        for k in kids {
            match self.t.boxes[k].kind {
                BoxKind::TableCaption
                | BoxKind::TableColumnGroup
                | BoxKind::TableColumn
                | BoxKind::TableRowGroup => {
                    flush_cells(self, &mut cells, &mut rows);
                    flush_rows(self, &mut rows, &mut out);
                    out.push(k);
                }
                BoxKind::TableRow => {
                    flush_cells(self, &mut cells, &mut rows);
                    rows.push(k);
                }
                _ => cells.push(k),
            }
        }
        flush_cells(self, &mut cells, &mut rows);
        flush_rows(self, &mut rows, &mut out);
        self.t.boxes[b].children = out;
    }

    fn fix_group(&mut self, b: BoxId) {
        let kids = self.t.boxes[b].children.clone();
        let mut out = vec![];
        let mut cells = vec![];
        for k in kids {
            if self.t.boxes[k].kind == BoxKind::TableRow {
                if !cells.is_empty() && !cells.iter().all(|c| self.is_collapsible_ws(*c)) {
                    let r = self.anon(
                        b,
                        BoxKind::TableRow,
                        Display::TableRow,
                        std::mem::take(&mut cells),
                    );
                    self.fix_row(r);
                    out.push(r);
                }
                cells.clear();
                out.push(k);
            } else {
                cells.push(k);
            }
        }
        if !cells.is_empty() && !cells.iter().all(|c| self.is_collapsible_ws(*c)) {
            let r = self.anon(b, BoxKind::TableRow, Display::TableRow, cells);
            self.fix_row(r);
            out.push(r);
        }
        self.t.boxes[b].children = out;
    }

    fn fix_row(&mut self, b: BoxId) {
        let kids = self.t.boxes[b].children.clone();
        let mut out = vec![];
        let mut run = vec![];
        for k in kids {
            if self.t.boxes[k].kind == BoxKind::TableCell {
                if !run.is_empty() && !run.iter().all(|c| self.is_collapsible_ws(*c)) {
                    let c = self.anon(
                        b,
                        BoxKind::TableCell,
                        Display::TableCell,
                        std::mem::take(&mut run),
                    );
                    self.fixup(c);
                    out.push(c);
                }
                run.clear();
                out.push(k);
            } else {
                run.push(k);
            }
        }
        if !run.is_empty() && !run.iter().all(|c| self.is_collapsible_ws(*c)) {
            let c = self.anon(b, BoxKind::TableCell, Display::TableCell, run);
            self.fixup(c);
            out.push(c);
        }
        self.t.boxes[b].children = out;
    }

    fn is_collapsible_ws(&self, b: BoxId) -> bool {
        match &self.t.boxes[b].kind {
            BoxKind::Text(t) => {
                matches!(
                    self.t.boxes[b].style.white_space,
                    aeris_style::WhiteSpace::Normal | aeris_style::WhiteSpace::Nowrap
                ) && t
                    .chars()
                    .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
            }
            _ => false,
        }
    }

    fn flush_run(&mut self, parent: BoxId, run: &mut Vec<BoxId>, out: &mut Vec<BoxId>) {
        if run.is_empty() {
            return;
        }
        if run
            .iter()
            .all(|c| self.is_collapsible_ws(*c) || self.t.is_out_of_flow(*c))
        {
            // Whitespace-only runs between blocks generate no anonymous box.
            for c in run.drain(..) {
                if self.t.is_out_of_flow(c) {
                    out.push(c);
                }
            }
            return;
        }
        let st = Rc::new(self.t.boxes[parent].style.anonymous_child(Display::Block));
        let a = self.new_box(BoxKind::Block, st, None);
        self.t.boxes[a].children = std::mem::take(run);
        out.push(a);
    }

    /// Flatten an inline box that contains block-level boxes into inline pieces and blocks.
    fn split_inline(&mut self, b: BoxId, out: &mut Vec<BoxId>) {
        if self.t.boxes[b].kind != BoxKind::Inline || !self.contains_block(b) {
            out.push(b);
            return;
        }
        let kids = self.t.boxes[b].children.clone();
        let style = self.t.boxes[b].style.clone();
        let node = self.t.boxes[b].node;
        let mut cur: Vec<BoxId> = vec![];
        let mut pieces: Vec<BoxId> = vec![];
        let flush = |this: &mut Self,
                     cur: &mut Vec<BoxId>,
                     out: &mut Vec<BoxId>,
                     pieces: &mut Vec<BoxId>| {
            let p = this.new_box(BoxKind::Inline, style.clone(), node);
            this.t.boxes[p].children = std::mem::take(cur);
            pieces.push(p);
            out.push(p);
        };
        for k in kids {
            let mut sub = vec![];
            self.split_inline(k, &mut sub);
            for s in sub {
                if self.t.is_block_level(s) {
                    flush(self, &mut cur, out, &mut pieces);
                    out.push(s);
                } else {
                    cur.push(s);
                }
            }
        }
        flush(self, &mut cur, out, &mut pieces);
        // Margins/borders/padding: start side on the first piece, end side on the last.
        let n = pieces.len();
        for (i, p) in pieces.into_iter().enumerate() {
            let mut s = (*style).clone();
            if i > 0 {
                s.margin[3] = aeris_style::Lpa::Px(0.0);
                s.padding[3] = aeris_style::Lpa::Px(0.0);
                s.border_width[3] = 0.0;
            }
            if i + 1 < n {
                s.margin[1] = aeris_style::Lpa::Px(0.0);
                s.padding[1] = aeris_style::Lpa::Px(0.0);
                s.border_width[1] = 0.0;
            }
            self.t.boxes[p].style = Rc::new(s);
        }
    }

    fn contains_block(&self, b: BoxId) -> bool {
        self.t.boxes[b].children.iter().any(|c| {
            (self.t.is_block_level(*c) && !self.t.is_out_of_flow(*c))
                || (self.t.boxes[*c].kind == BoxKind::Inline && self.contains_block(*c))
        })
    }
}

pub(crate) fn build(
    doc: &Document,
    styles: &Styles,
    images: &dyn ImageSource,
) -> (BoxTree, Vec<String>) {
    let mut b = Builder {
        doc,
        styles,
        images,
        t: BoxTree {
            boxes: vec![],
            root: None,
            images: vec![],
            bg_images: Default::default(),
        },
        counters: vec![],
        quote_depth: 0,
        unsupported: vec![],
        inside_markers: vec![],
    };
    let root_el = doc
        .node(doc.root)
        .unwrap()
        .children
        .iter()
        .copied()
        .find(|c| doc.name(*c).is_some());
    if let Some(r) = root_el {
        let init = Rc::new(ComputedStyle::initial());
        let mut out = vec![];
        b.node(r, &mut out, &init);
        if let Some(&root) = out.first() {
            b.fixup(root);
            b.first_letters();
            b.t.root = Some(root);
        }
    }
    (b.t, b.unsupported)
}

/// Unicode combining marks (Mn, Mc, Me) stay with the preceding letter.
fn is_mark(c: char) -> bool {
    use aeris_unicode::GeneralCategory as G;
    matches!(
        aeris_unicode::general_category(c),
        G::NonspacingMark | G::SpacingMark | G::EnclosingMark
    )
}
