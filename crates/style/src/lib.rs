//! Cascade, selector matching and computed values for a declared property subset.
//! Supported properties are listed in `LONGHANDS`/`SHORTHANDS`; everything else is reported in
//! `Styles::unsupported` and ignored.
#![forbid(unsafe_code)]

mod colors;

use aeris_css::{
    parse_declarations, parse_stylesheet, Combinator, ComponentValue as Cv, Declaration, Selector,
    Simple,
};
use aeris_dom::{Document, NodeData, NodeId};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub viewport_w: f32,
    pub viewport_h: f32,
    /// Scripting enabled: `<noscript>` content is not rendered (HTML 15.3.1).
    pub scripting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    ListItem,
    InlineBlock,
    None,
}

/// Length-percentage-or-auto, computed: absolute lengths resolved to px, percentages kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lpa {
    Px(f32),
    Percent(f32),
    Auto,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    Pre,
    Nowrap,
    PreWrap,
    PreLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Number(f32),
    Px(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub color: Rgba,
    pub background_color: Rgba,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub font_family: Vec<String>,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub white_space: WhiteSpace,
    pub margin: [Lpa; 4],
    pub padding: [Lpa; 4],
    pub border_width: [f32; 4],
    pub border_style: [BorderStyle; 4],
    pub border_color: [Rgba; 4],
    pub width: Lpa,
    pub height: Lpa,
    pub underline: bool,
    pub visible: bool,
}

impl ComputedStyle {
    pub fn initial() -> Self {
        ComputedStyle {
            display: Display::Inline,
            color: Rgba(0, 0, 0, 255),
            background_color: Rgba(0, 0, 0, 0),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            font_family: vec!["serif".into()],
            line_height: LineHeight::Normal,
            text_align: TextAlign::Left,
            white_space: WhiteSpace::Normal,
            margin: [Lpa::Px(0.0); 4],
            padding: [Lpa::Px(0.0); 4],
            border_width: [3.0; 4],
            border_style: [BorderStyle::None; 4],
            border_color: [Rgba(0, 0, 0, 255); 4],
            width: Lpa::Auto,
            height: Lpa::Auto,
            underline: false,
            visible: true,
        }
    }
    fn inherit_from(p: &ComputedStyle) -> Self {
        ComputedStyle {
            color: p.color,
            font_size: p.font_size,
            font_weight: p.font_weight,
            italic: p.italic,
            font_family: p.font_family.clone(),
            line_height: p.line_height,
            text_align: p.text_align,
            white_space: p.white_space,
            visible: p.visible,
            ..Self::initial()
        }
    }
    /// Used line height in px.
    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Number(n) => self.font_size * n,
            LineHeight::Px(p) => p,
        }
    }
}

pub struct Styles {
    map: HashMap<NodeId, ComputedStyle>,
    /// Constructs encountered but not implemented, deduplicated, in first-seen order.
    pub unsupported: Vec<String>,
}

impl Styles {
    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.map.get(&id)
    }
}

// ---------- specified values ----------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Px,
    Em,
    Rem,
    Percent,
    Vw,
    Vh,
    Vmin,
    Vmax,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Len(f32, Unit);

#[derive(Debug, Clone, PartialEq)]
enum Col {
    Rgba(Rgba),
    Current,
}

#[derive(Debug, Clone, PartialEq)]
enum Sv {
    Inherit,
    Initial,
    Unset,
    Display(Display),
    Color(Col),
    Len(Len),
    Auto,
    FontSizeKw(f32),
    Larger,
    Smaller,
    Weight(u16),
    Bolder,
    Lighter,
    Italic(bool),
    Family(Vec<String>),
    LhNormal,
    LhNumber(f32),
    TextAlign(TextAlign),
    WhiteSpace(WhiteSpace),
    Border(BorderStyle),
    Bool(bool),
}

const INHERITED: &[&str] = &[
    "color",
    "font-size",
    "font-weight",
    "font-style",
    "font-family",
    "line-height",
    "text-align",
    "white-space",
    "visibility",
];
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn ident(v: &[Cv]) -> Option<String> {
    match v {
        [Cv::Ident(s)] => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

fn parse_len(v: &Cv, allow_pct: bool, allow_neg: bool) -> Option<Len> {
    let l = match v {
        Cv::Number(n) if *n == 0.0 => Len(0.0, Unit::Px),
        Cv::Percentage(p) if allow_pct => Len(*p, Unit::Percent),
        Cv::Dimension(n, u) => {
            let (k, unit) = match u.as_str() {
                "px" => (1.0, Unit::Px),
                "em" => (1.0, Unit::Em),
                "rem" => (1.0, Unit::Rem),
                "vw" => (1.0, Unit::Vw),
                "vh" => (1.0, Unit::Vh),
                "vmin" => (1.0, Unit::Vmin),
                "vmax" => (1.0, Unit::Vmax),
                "in" => (96.0, Unit::Px),
                "cm" => (96.0 / 2.54, Unit::Px),
                "mm" => (96.0 / 25.4, Unit::Px),
                "q" => (96.0 / 101.6, Unit::Px),
                "pt" => (96.0 / 72.0, Unit::Px),
                "pc" => (16.0, Unit::Px),
                _ => return None,
            };
            Len(n * k, unit)
        }
        _ => return None,
    };
    if !allow_neg && l.0 < 0.0 {
        return None;
    }
    Some(l)
}

fn clamp_u8(f: f32) -> u8 {
    f.round().clamp(0.0, 255.0) as u8
}

fn parse_color(v: &Cv) -> Option<Col> {
    match v {
        Cv::Ident(s) => {
            let s = s.to_ascii_lowercase();
            if s == "currentcolor" {
                return Some(Col::Current);
            }
            if s == "transparent" {
                return Some(Col::Rgba(Rgba(0, 0, 0, 0)));
            }
            let k = colors::NAMED
                .binary_search_by(|(n, _)| (*n).cmp(s.as_str()))
                .ok()?;
            let c = colors::NAMED[k].1;
            Some(Col::Rgba(Rgba(
                (c >> 16) as u8,
                (c >> 8) as u8,
                c as u8,
                255,
            )))
        }
        Cv::Hash(h) => {
            if !h.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let d: Vec<u8> = h.chars().map(|c| c.to_digit(16).unwrap() as u8).collect();
            let (r, g, b, a) = match d.len() {
                3 => (d[0] * 17, d[1] * 17, d[2] * 17, 255),
                4 => (d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17),
                6 => (d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], 255),
                8 => (
                    d[0] * 16 + d[1],
                    d[2] * 16 + d[3],
                    d[4] * 16 + d[5],
                    d[6] * 16 + d[7],
                ),
                _ => return None,
            };
            Some(Col::Rgba(Rgba(r, g, b, a)))
        }
        Cv::Function(f, args) if matches!(f.as_str(), "rgb" | "rgba" | "hsl" | "hsla") => {
            // Accept both legacy comma syntax and modern space syntax with optional "/ alpha".
            let mut parts: Vec<&Cv> = vec![];
            let mut alpha: Option<&Cv> = None;
            let mut slash = false;
            let commas = args.contains(&Cv::Comma);
            for a in args {
                match a {
                    Cv::Comma => {}
                    Cv::Delim('/') if !commas => slash = true,
                    x if slash => alpha = Some(x),
                    x => parts.push(x),
                }
            }
            if commas && parts.len() == 4 {
                alpha = parts.pop();
            }
            if parts.len() != 3 {
                return None;
            }
            let a = match alpha {
                None => 255,
                Some(Cv::Number(n)) => clamp_u8(n * 255.0),
                Some(Cv::Percentage(p)) => clamp_u8(p * 2.55),
                _ => return None,
            };
            if f.starts_with("rgb") {
                let mut c = [0u8; 3];
                for (i, p) in parts.iter().enumerate() {
                    c[i] = match p {
                        Cv::Number(n) => clamp_u8(*n),
                        Cv::Percentage(x) => clamp_u8(x * 2.55),
                        _ => return None,
                    };
                }
                Some(Col::Rgba(Rgba(c[0], c[1], c[2], a)))
            } else {
                let h = match parts[0] {
                    Cv::Number(n) => *n,
                    Cv::Dimension(n, u) if u == "deg" => *n,
                    Cv::Dimension(n, u) if u == "turn" => n * 360.0,
                    _ => return None,
                };
                let num = |c: &Cv| match c {
                    Cv::Percentage(p) => Some(p / 100.0),
                    Cv::Number(n) if !commas => Some(n / 100.0),
                    _ => None,
                };
                let (s, l) = (
                    num(parts[1])?.clamp(0.0, 1.0),
                    num(parts[2])?.clamp(0.0, 1.0),
                );
                let h = h.rem_euclid(360.0);
                let f = |n: f32| {
                    let k = (n + h / 30.0) % 12.0;
                    let a = s * l.min(1.0 - l);
                    l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
                };
                Some(Col::Rgba(Rgba(
                    clamp_u8(f(0.0) * 255.0),
                    clamp_u8(f(8.0) * 255.0),
                    clamp_u8(f(4.0) * 255.0),
                    a,
                )))
            }
        }
        _ => None,
    }
}

fn parse_border_style(s: &str) -> Option<BorderStyle> {
    Some(match s {
        "none" => BorderStyle::None,
        "hidden" => BorderStyle::Hidden,
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "groove" => BorderStyle::Groove,
        "ridge" => BorderStyle::Ridge,
        "inset" => BorderStyle::Inset,
        "outset" => BorderStyle::Outset,
        _ => return None,
    })
}

fn parse_border_width(v: &Cv) -> Option<Sv> {
    if let Cv::Ident(s) = v {
        return match s.to_ascii_lowercase().as_str() {
            "thin" => Some(Sv::Len(Len(1.0, Unit::Px))),
            "medium" => Some(Sv::Len(Len(3.0, Unit::Px))),
            "thick" => Some(Sv::Len(Len(5.0, Unit::Px))),
            _ => None,
        };
    }
    parse_len(v, false, false).map(Sv::Len)
}

/// Parse a longhand. `Err(())` means the property itself is unsupported; `Ok(None)` invalid value.
fn parse_longhand(name: &str, v: &[Cv]) -> Result<Option<Sv>, ()> {
    if let Some(k) = ident(v) {
        match k.as_str() {
            "inherit" => return Ok(Some(Sv::Inherit)),
            "initial" => return Ok(Some(Sv::Initial)),
            "unset" => return Ok(Some(Sv::Unset)),
            _ => {}
        }
    }
    let one = if v.len() == 1 { Some(&v[0]) } else { None };
    let id = ident(v);
    let r = match name {
        "display" => match v {
            [Cv::Ident(a)] => match a.to_ascii_lowercase().as_str() {
                "block" | "flow-root" => Some(Sv::Display(Display::Block)),
                "inline" => Some(Sv::Display(Display::Inline)),
                "list-item" => Some(Sv::Display(Display::ListItem)),
                "inline-block" => Some(Sv::Display(Display::InlineBlock)),
                "none" => Some(Sv::Display(Display::None)),
                _ => None,
            },
            _ => None,
        },
        "color"
        | "background-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => one.and_then(parse_color).map(Sv::Color),
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "width" | "height" => {
            if id.as_deref() == Some("auto") {
                Some(Sv::Auto)
            } else {
                one.and_then(|x| parse_len(x, true, name.starts_with("margin")))
                    .map(Sv::Len)
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            one.and_then(|x| parse_len(x, true, false)).map(Sv::Len)
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            one.and_then(parse_border_width)
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            id.as_deref().and_then(parse_border_style).map(Sv::Border)
        }
        "font-size" => match id.as_deref() {
            Some("xx-small") => Some(Sv::FontSizeKw(9.0)),
            Some("x-small") => Some(Sv::FontSizeKw(10.0)),
            Some("small") => Some(Sv::FontSizeKw(13.0)),
            Some("medium") => Some(Sv::FontSizeKw(16.0)),
            Some("large") => Some(Sv::FontSizeKw(18.0)),
            Some("x-large") => Some(Sv::FontSizeKw(24.0)),
            Some("xx-large") => Some(Sv::FontSizeKw(32.0)),
            Some("xxx-large") => Some(Sv::FontSizeKw(48.0)),
            Some("larger") => Some(Sv::Larger),
            Some("smaller") => Some(Sv::Smaller),
            Some(_) => None,
            None => one.and_then(|x| parse_len(x, true, false)).map(Sv::Len),
        },
        "font-weight" => match (id.as_deref(), one) {
            (Some("normal"), _) => Some(Sv::Weight(400)),
            (Some("bold"), _) => Some(Sv::Weight(700)),
            (Some("bolder"), _) => Some(Sv::Bolder),
            (Some("lighter"), _) => Some(Sv::Lighter),
            (None, Some(Cv::Number(n))) if (1.0..=1000.0).contains(n) => {
                Some(Sv::Weight(*n as u16))
            }
            _ => None,
        },
        "font-style" => match id.as_deref() {
            Some("normal") => Some(Sv::Italic(false)),
            Some("italic" | "oblique") => Some(Sv::Italic(true)),
            _ => None,
        },
        "font-family" => {
            let mut fams = vec![];
            let mut cur = String::new();
            let mut ok = true;
            for x in v {
                match x {
                    Cv::Comma => {
                        if cur.is_empty() {
                            ok = false;
                        }
                        fams.push(std::mem::take(&mut cur));
                    }
                    Cv::Ident(s) => {
                        if !cur.is_empty() {
                            cur.push(' ');
                        }
                        cur.push_str(s);
                    }
                    Cv::Str(s) if cur.is_empty() => cur.push_str(s),
                    _ => ok = false,
                }
            }
            if cur.is_empty() {
                ok = false;
            }
            fams.push(cur);
            ok.then_some(Sv::Family(fams))
        }
        "line-height" => match (id.as_deref(), one) {
            (Some("normal"), _) => Some(Sv::LhNormal),
            (None, Some(Cv::Number(n))) if *n >= 0.0 => Some(Sv::LhNumber(*n)),
            (None, Some(x)) => parse_len(x, true, false).map(Sv::Len),
            _ => None,
        },
        "text-align" => match id.as_deref() {
            Some("left" | "start") => Some(Sv::TextAlign(TextAlign::Left)),
            Some("right" | "end") => Some(Sv::TextAlign(TextAlign::Right)),
            Some("center") => Some(Sv::TextAlign(TextAlign::Center)),
            Some("justify") => Some(Sv::TextAlign(TextAlign::Justify)),
            _ => None,
        },
        "white-space" => match id.as_deref() {
            Some("normal") => Some(Sv::WhiteSpace(WhiteSpace::Normal)),
            Some("pre") => Some(Sv::WhiteSpace(WhiteSpace::Pre)),
            Some("nowrap") => Some(Sv::WhiteSpace(WhiteSpace::Nowrap)),
            Some("pre-wrap") => Some(Sv::WhiteSpace(WhiteSpace::PreWrap)),
            Some("pre-line") => Some(Sv::WhiteSpace(WhiteSpace::PreLine)),
            _ => None,
        },
        "text-decoration-line" => match id.as_deref() {
            Some("none") => Some(Sv::Bool(false)),
            Some("underline") => Some(Sv::Bool(true)),
            _ => return Err(()),
        },
        "visibility" => match id.as_deref() {
            Some("visible") => Some(Sv::Bool(true)),
            Some("hidden" | "collapse") => Some(Sv::Bool(false)),
            _ => None,
        },
        _ => return Err(()),
    };
    Ok(r)
}

/// Expand a declaration into (longhand, value) pairs. `Err(msg)` = unsupported construct.
fn expand(d: &Declaration) -> Result<Vec<(String, Vec<Cv>)>, String> {
    let v = &d.value;
    let global = matches!(ident(v).as_deref(), Some("inherit" | "initial" | "unset"));
    let four = |prefix: &str, suffix: &str| -> Result<Vec<(String, Vec<Cv>)>, String> {
        let vals: Vec<Vec<Cv>> = if global {
            vec![v.clone(); 4]
        } else {
            let idx: &[usize] = match v.len() {
                1 => &[0, 0, 0, 0],
                2 => &[0, 1, 0, 1],
                3 => &[0, 1, 2, 1],
                4 => &[0, 1, 2, 3],
                _ => return Ok(vec![]),
            };
            idx.iter().map(|i| vec![v[*i].clone()]).collect()
        };
        Ok(SIDES
            .iter()
            .zip(vals)
            .map(|(s, x)| (format!("{prefix}{s}{suffix}"), x))
            .collect())
    };
    match d.name.as_str() {
        "margin" => four("margin-", ""),
        "padding" => four("padding-", ""),
        "border-width" => four("border-", "-width"),
        "border-style" => four("border-", "-style"),
        "border-color" => four("border-", "-color"),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides: Vec<&str> = if d.name == "border" {
                SIDES.to_vec()
            } else {
                vec![&d.name[7..]]
            };
            let (mut w, mut s, mut c) = (
                vec![Cv::Ident("medium".into())],
                vec![Cv::Ident("none".into())],
                vec![Cv::Ident("currentcolor".into())],
            );
            if global {
                (w, s, c) = (v.clone(), v.clone(), v.clone());
            } else {
                let (mut sw, mut ss, mut sc) = (false, false, false);
                for x in v {
                    if !sw && parse_border_width(x).is_some() {
                        w = vec![x.clone()];
                        sw = true;
                    } else if !ss
                        && matches!(x, Cv::Ident(i) if parse_border_style(&i.to_ascii_lowercase()).is_some())
                    {
                        s = vec![x.clone()];
                        ss = true;
                    } else if !sc && parse_color(x).is_some() {
                        c = vec![x.clone()];
                        sc = true;
                    } else {
                        return Ok(vec![]);
                    }
                }
            }
            let mut out = vec![];
            for side in sides {
                out.push((format!("border-{side}-width"), w.clone()));
                out.push((format!("border-{side}-style"), s.clone()));
                out.push((format!("border-{side}-color"), c.clone()));
            }
            Ok(out)
        }
        "background" => {
            if global {
                return Ok(vec![("background-color".into(), v.clone())]);
            }
            let mut color = vec![Cv::Ident("transparent".into())];
            for x in v {
                if matches!(x, Cv::Ident(i) if i.eq_ignore_ascii_case("none")) {
                    continue;
                }
                if parse_color(x).is_some() {
                    color = vec![x.clone()];
                } else {
                    return Err("background shorthand components other than color".into());
                }
            }
            Ok(vec![("background-color".into(), color)])
        }
        "text-decoration" => Ok(vec![("text-decoration-line".into(), v.clone())]),
        "font" => Err("property font (shorthand)".into()),
        n if n.starts_with("--") => Err("custom properties".into()),
        n => Ok(vec![(n.to_string(), v.clone())]),
    }
}

// ---------- matching ----------

fn attr<'a>(doc: &'a Document, id: NodeId, k: &str) -> Option<&'a str> {
    match &doc.node(id)?.data {
        NodeData::Element { attrs, .. } => {
            attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
        }
        _ => None,
    }
}
fn parent_el(doc: &Document, id: NodeId) -> Option<NodeId> {
    let p = doc.node(id)?.parent?;
    doc.name(p).map(|_| p)
}
fn element_siblings(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let Some(p) = doc.node(id).and_then(|n| n.parent) else {
        return vec![id];
    };
    doc.node(p)
        .unwrap()
        .children
        .iter()
        .copied()
        .filter(|c| doc.name(*c).is_some())
        .collect()
}

fn match_simple(doc: &Document, el: NodeId, s: &Simple) -> bool {
    match s {
        Simple::Universal => true,
        Simple::Type(t) => doc.name(el) == Some(t.as_str()),
        Simple::Id(i) => attr(doc, el, "id") == Some(i.as_str()),
        Simple::Class(c) => {
            attr(doc, el, "class").is_some_and(|v| v.split_ascii_whitespace().any(|x| x == c))
        }
        Simple::AttrExists(a) => attr(doc, el, a).is_some(),
        Simple::AttrEq(a, v) => attr(doc, el, a) == Some(v.as_str()),
        Simple::PseudoClass(p) => match p.as_str() {
            "root" => doc
                .node(el)
                .and_then(|n| n.parent)
                .and_then(|p| doc.node(p))
                .is_some_and(|n| n.data == NodeData::Document),
            "first-child" => element_siblings(doc, el).first() == Some(&el),
            "last-child" => element_siblings(doc, el).last() == Some(&el),
            "only-child" => element_siblings(doc, el) == [el],
            "empty" => doc.node(el).unwrap().children.iter().all(|c| {
                matches!(&doc.node(*c).unwrap().data, NodeData::Comment(_))
                    || matches!(&doc.node(*c).unwrap().data, NodeData::Text(t) if t.is_empty())
            }),
            "link" => {
                matches!(doc.name(el), Some("a" | "area" | "link"))
                    && attr(doc, el, "href").is_some()
            }
            // No interaction state or history exists yet; :visited never matches (privacy-preserving).
            _ => false,
        },
    }
}

fn match_from(doc: &Document, sel: &Selector, idx: usize, el: NodeId) -> bool {
    if !sel.compounds[idx].iter().all(|s| match_simple(doc, el, s)) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    match sel.combinators[idx - 1] {
        Combinator::Descendant => {
            let mut a = parent_el(doc, el);
            while let Some(x) = a {
                if match_from(doc, sel, idx - 1, x) {
                    return true;
                }
                a = parent_el(doc, x);
            }
            false
        }
        Combinator::Child => parent_el(doc, el).is_some_and(|p| match_from(doc, sel, idx - 1, p)),
        Combinator::NextSibling | Combinator::SubsequentSibling => {
            let sib = element_siblings(doc, el);
            let pos = sib.iter().position(|x| *x == el).unwrap_or(0);
            if sel.combinators[idx - 1] == Combinator::NextSibling {
                pos > 0 && match_from(doc, sel, idx - 1, sib[pos - 1])
            } else {
                sib[..pos].iter().any(|x| match_from(doc, sel, idx - 1, *x))
            }
        }
    }
}

pub fn matches(doc: &Document, sel: &Selector, el: NodeId) -> bool {
    match_from(doc, sel, sel.compounds.len() - 1, el)
}

// ---------- cascade ----------

/// (origin/importance rank, specificity, source order)
type CascadeKey = (u8, (u32, u32, u32), usize);

struct FlatRule {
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

pub fn compute(doc: &Document, ctx: Context) -> Styles {
    let mut unsupported: Vec<String> = vec![];
    let note = |u: &mut Vec<String>, s: String| {
        if !u.contains(&s) {
            u.push(s);
        }
    };
    let mut rules = vec![];
    let mut ua_src = include_str!("ua.css").to_string();
    if ctx.scripting {
        ua_src.push_str("\nnoscript { display: none }\n");
    }
    let ua = parse_stylesheet(&ua_src);
    for r in ua.rules {
        let order = rules.len();
        rules.push(FlatRule {
            origin_author: false,
            selectors: r.selectors,
            decls: r.declarations,
            order,
        });
    }
    // Author sheets in tree order.
    let mut stack = vec![doc.root];
    let mut elements = vec![];
    while let Some(id) = stack.pop() {
        let n = doc.node(id).unwrap();
        if let NodeData::Element { name, .. } = &n.data {
            elements.push(id);
            if name == "style" {
                let sheet = parse_stylesheet(&text_content(doc, id));
                for u in sheet.unsupported {
                    note(&mut unsupported, u);
                }
                for r in sheet.rules {
                    let order = rules.len();
                    rules.push(FlatRule {
                        origin_author: true,
                        selectors: r.selectors,
                        decls: r.declarations,
                        order,
                    });
                }
            }
            if name == "link"
                && attr(doc, id, "rel").is_some_and(|r| {
                    r.split_ascii_whitespace()
                        .any(|x| x.eq_ignore_ascii_case("stylesheet"))
                })
            {
                note(&mut unsupported, "<link rel=stylesheet> loading".into());
            }
        }
        stack.extend(n.children.iter().rev());
    }

    let mut map: HashMap<NodeId, ComputedStyle> = HashMap::new();
    let mut root_font = 16.0;
    // `elements` is in tree order, so parents are always computed first.
    for el in elements {
        // Collect (rank, specificity, order, declaration).
        let mut entries: Vec<(CascadeKey, &Declaration)> = vec![];
        for r in &rules {
            let spec = r
                .selectors
                .iter()
                .filter(|s| matches(doc, s, el))
                .map(|s| s.specificity())
                .max();
            let Some(spec) = spec else { continue };
            for d in &r.decls {
                let rank = match (r.origin_author, d.important) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                    (false, true) => 3,
                };
                entries.push(((rank, spec, r.order), d));
            }
        }
        let style_attr = attr(doc, el, "style")
            .map(parse_declarations)
            .unwrap_or_default();
        for d in &style_attr {
            let rank = if d.important { 2 } else { 1 };
            entries.push(((rank, (u32::MAX, 0, 0), usize::MAX), d));
        }
        entries.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut won: HashMap<String, Sv> = HashMap::new();
        for (_, d) in entries {
            match expand(d) {
                Err(u) => note(&mut unsupported, u),
                Ok(list) => {
                    for (name, v) in list {
                        match parse_longhand(&name, &v) {
                            Err(()) => note(&mut unsupported, format!("property {name}")),
                            Ok(Some(sv)) => {
                                won.insert(name, sv);
                            }
                            Ok(None) => {}
                        }
                    }
                }
            }
        }
        let parent = parent_el(doc, el).and_then(|p| map.get(&p)).cloned();
        let parent = parent.unwrap_or_else(ComputedStyle::initial);
        let mut s = ComputedStyle::inherit_from(&parent);
        apply_all(&mut s, &parent, &won, ctx, root_font);
        if doc.name(el) == Some("html") {
            root_font = s.font_size;
        }
        map.insert(el, s);
    }
    Styles { map, unsupported }
}

fn apply_all(
    s: &mut ComputedStyle,
    parent: &ComputedStyle,
    won: &HashMap<String, Sv>,
    ctx: Context,
    root_font: f32,
) {
    let init = ComputedStyle::initial();
    // Resolve global keywords to either "take parent" or "take initial".
    let resolve = |name: &str| -> Option<Result<Sv, bool>> {
        let v = won.get(name)?;
        Some(match v {
            Sv::Inherit => Err(true),
            Sv::Initial => Err(false),
            Sv::Unset => Err(INHERITED.contains(&name)),
            x => Ok(x.clone()),
        })
    };
    let len_px = |l: Len, font: f32| -> Lpa {
        match l.1 {
            Unit::Px => Lpa::Px(l.0),
            Unit::Em => Lpa::Px(l.0 * font),
            Unit::Rem => Lpa::Px(l.0 * root_font),
            Unit::Percent => Lpa::Percent(l.0),
            Unit::Vw => Lpa::Px(l.0 * ctx.viewport_w / 100.0),
            Unit::Vh => Lpa::Px(l.0 * ctx.viewport_h / 100.0),
            Unit::Vmin => Lpa::Px(l.0 * ctx.viewport_w.min(ctx.viewport_h) / 100.0),
            Unit::Vmax => Lpa::Px(l.0 * ctx.viewport_w.max(ctx.viewport_h) / 100.0),
        }
    };

    // font-size first: em/percent are relative to the parent's font size.
    match resolve("font-size") {
        Some(Err(true)) => s.font_size = parent.font_size,
        Some(Err(false)) => s.font_size = init.font_size,
        Some(Ok(Sv::FontSizeKw(k))) => s.font_size = k,
        Some(Ok(Sv::Larger)) => s.font_size = parent.font_size * 1.2,
        Some(Ok(Sv::Smaller)) => s.font_size = parent.font_size / 1.2,
        Some(Ok(Sv::Len(l))) => {
            s.font_size = match len_px(l, parent.font_size) {
                Lpa::Px(p) => p,
                Lpa::Percent(p) => parent.font_size * p / 100.0,
                Lpa::Auto => parent.font_size,
            }
        }
        _ => {}
    }
    let fs = s.font_size;
    match resolve("color") {
        Some(Err(true)) => s.color = parent.color,
        Some(Err(false)) => s.color = init.color,
        Some(Ok(Sv::Color(Col::Rgba(c)))) => s.color = c,
        Some(Ok(Sv::Color(Col::Current))) => s.color = parent.color,
        _ => {}
    }
    let color = s.color;
    let col = |v: Option<Result<Sv, bool>>, parent_v: Rgba, init_v: Rgba| -> Option<Rgba> {
        match v? {
            Err(true) => Some(parent_v),
            Err(false) => Some(init_v),
            Ok(Sv::Color(Col::Rgba(c))) => Some(c),
            Ok(Sv::Color(Col::Current)) => Some(color),
            _ => None,
        }
    };
    if let Some(c) = col(
        resolve("background-color"),
        parent.background_color,
        init.background_color,
    ) {
        s.background_color = c;
    }
    // Initial border-color is currentcolor.
    s.border_color = [color; 4];
    for (i, side) in SIDES.iter().enumerate() {
        if let Some(c) = col(
            resolve(&format!("border-{side}-color")),
            parent.border_color[i],
            color,
        ) {
            s.border_color[i] = c;
        }
        let lp = |v: Option<Result<Sv, bool>>, pv: Lpa, iv: Lpa| -> Option<Lpa> {
            match v? {
                Err(true) => Some(pv),
                Err(false) => Some(iv),
                Ok(Sv::Len(l)) => Some(len_px(l, fs)),
                Ok(Sv::Auto) => Some(Lpa::Auto),
                _ => None,
            }
        };
        if let Some(x) = lp(
            resolve(&format!("margin-{side}")),
            parent.margin[i],
            init.margin[i],
        ) {
            s.margin[i] = x;
        }
        if let Some(x) = lp(
            resolve(&format!("padding-{side}")),
            parent.padding[i],
            init.padding[i],
        ) {
            s.padding[i] = x;
        }
        match resolve(&format!("border-{side}-style")) {
            Some(Err(true)) => s.border_style[i] = parent.border_style[i],
            Some(Err(false)) => s.border_style[i] = init.border_style[i],
            Some(Ok(Sv::Border(b))) => s.border_style[i] = b,
            _ => {}
        }
        match resolve(&format!("border-{side}-width")) {
            Some(Err(true)) => s.border_width[i] = parent.border_width[i],
            Some(Err(false)) => s.border_width[i] = init.border_width[i],
            Some(Ok(Sv::Len(l))) => {
                if let Lpa::Px(p) = len_px(l, fs) {
                    s.border_width[i] = p;
                }
            }
            _ => {}
        }
        // Computed border width is 0 when the style is none or hidden.
        if matches!(s.border_style[i], BorderStyle::None | BorderStyle::Hidden) {
            s.border_width[i] = 0.0;
        }
    }
    for (name, i) in [("width", 0), ("height", 1)] {
        let (pv, iv) = if i == 0 {
            (parent.width, init.width)
        } else {
            (parent.height, init.height)
        };
        let r = match resolve(name) {
            Some(Err(true)) => Some(pv),
            Some(Err(false)) => Some(iv),
            Some(Ok(Sv::Len(l))) => Some(len_px(l, fs)),
            Some(Ok(Sv::Auto)) => Some(Lpa::Auto),
            _ => None,
        };
        if let Some(r) = r {
            if i == 0 {
                s.width = r;
            } else {
                s.height = r;
            }
        }
    }
    match resolve("display") {
        Some(Err(true)) => s.display = parent.display,
        Some(Err(false)) => s.display = init.display,
        Some(Ok(Sv::Display(d))) => s.display = d,
        _ => {}
    }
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
    match resolve("font-style") {
        Some(Err(true)) => s.italic = parent.italic,
        Some(Err(false)) => s.italic = init.italic,
        Some(Ok(Sv::Italic(b))) => s.italic = b,
        _ => {}
    }
    match resolve("font-family") {
        Some(Err(true)) => s.font_family = parent.font_family.clone(),
        Some(Err(false)) => s.font_family = init.font_family.clone(),
        Some(Ok(Sv::Family(f))) => s.font_family = f,
        _ => {}
    }
    match resolve("line-height") {
        Some(Err(true)) => s.line_height = parent.line_height,
        Some(Err(false)) => s.line_height = init.line_height,
        Some(Ok(Sv::LhNormal)) => s.line_height = LineHeight::Normal,
        Some(Ok(Sv::LhNumber(n))) => s.line_height = LineHeight::Number(n),
        Some(Ok(Sv::Len(l))) => {
            s.line_height = match len_px(l, fs) {
                Lpa::Px(p) => LineHeight::Px(p),
                Lpa::Percent(p) => LineHeight::Px(fs * p / 100.0),
                Lpa::Auto => LineHeight::Normal,
            }
        }
        _ => {}
    }
    match resolve("text-align") {
        Some(Err(true)) => s.text_align = parent.text_align,
        Some(Err(false)) => s.text_align = init.text_align,
        Some(Ok(Sv::TextAlign(t))) => s.text_align = t,
        _ => {}
    }
    match resolve("white-space") {
        Some(Err(true)) => s.white_space = parent.white_space,
        Some(Err(false)) => s.white_space = init.white_space,
        Some(Ok(Sv::WhiteSpace(w))) => s.white_space = w,
        _ => {}
    }
    match resolve("text-decoration-line") {
        Some(Err(true)) => s.underline = parent.underline,
        Some(Err(false)) => s.underline = false,
        Some(Ok(Sv::Bool(b))) => s.underline = b,
        _ => {}
    }
    match resolve("visibility") {
        Some(Err(true)) => s.visible = parent.visible,
        Some(Err(false)) => s.visible = true,
        Some(Ok(Sv::Bool(b))) => s.visible = b,
        _ => {}
    }
}

#[cfg(test)]
mod tests;
