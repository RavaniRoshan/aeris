//! Specified values: per-property grammars (`parse_longhand`) and shorthand expansion.
use crate::*;
use aeris_css::{ComponentValue as Cv, Declaration};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Unit {
    Px,
    Em,
    Ex,
    Ch,
    Rem,
    Percent,
    Vw,
    Vh,
    Vmin,
    Vmax,
    /// `calc()`: coefficients per unit, indexed like [`unit_index`]; the `Len` value is 1.
    Calc([f32; 10]),
}

pub(crate) const CALC_UNITS: [Unit; 10] = [
    Unit::Px,
    Unit::Em,
    Unit::Ex,
    Unit::Ch,
    Unit::Rem,
    Unit::Percent,
    Unit::Vw,
    Unit::Vh,
    Unit::Vmin,
    Unit::Vmax,
];

fn unit_index(u: Unit) -> usize {
    CALC_UNITS.iter().position(|x| *x == u).unwrap_or(0)
}

/// A calc() operand: a linear combination of units, or a plain number.
#[derive(Clone, Copy)]
enum CalcVal {
    Num(f32),
    Len([f32; 10]),
}

const CALC_MAX_DEPTH: u32 = 32;

fn calc_sum(v: &[Cv], allow_pct: bool, depth: u32) -> Option<CalcVal> {
    // sum := product (('+' | '-') product)*  -- operators at top level of this slice.
    let mut parts: Vec<(f32, &[Cv])> = vec![];
    let mut sign = 1.0;
    let mut start = 0;
    for (i, x) in v.iter().enumerate() {
        if let Cv::Delim(c @ ('+' | '-')) = x {
            if i == start {
                return None;
            }
            parts.push((sign, &v[start..i]));
            sign = if *c == '+' { 1.0 } else { -1.0 };
            start = i + 1;
        }
    }
    if start >= v.len() {
        return None;
    }
    parts.push((sign, &v[start..]));
    let mut acc: Option<CalcVal> = None;
    for (s, p) in parts {
        let t = calc_product(p, allow_pct, depth)?;
        acc = Some(match (acc, t) {
            (None, CalcVal::Num(n)) => CalcVal::Num(s * n),
            (None, CalcVal::Len(l)) => CalcVal::Len(l.map(|x| s * x)),
            (Some(CalcVal::Num(a)), CalcVal::Num(b)) => CalcVal::Num(a + s * b),
            (Some(CalcVal::Len(mut a)), CalcVal::Len(b)) => {
                for k in 0..10 {
                    a[k] += s * b[k];
                }
                CalcVal::Len(a)
            }
            // A literal 0 is not a length inside calc(): mixing number and length is invalid.
            _ => return None,
        });
    }
    acc
}

fn calc_product(v: &[Cv], allow_pct: bool, depth: u32) -> Option<CalcVal> {
    let mut acc = calc_operand(v.first()?, allow_pct, depth)?;
    let mut i = 1;
    while i < v.len() {
        let op = match &v[i] {
            Cv::Delim(c @ ('*' | '/')) => *c,
            _ => return None,
        };
        let rhs = calc_operand(v.get(i + 1)?, allow_pct, depth)?;
        acc = match (op, acc, rhs) {
            ('*', CalcVal::Num(a), CalcVal::Num(b)) => CalcVal::Num(a * b),
            ('*', CalcVal::Num(a), CalcVal::Len(l)) | ('*', CalcVal::Len(l), CalcVal::Num(a)) => {
                CalcVal::Len(l.map(|x| x * a))
            }
            ('/', CalcVal::Num(a), CalcVal::Num(b)) if b != 0.0 => CalcVal::Num(a / b),
            ('/', CalcVal::Len(l), CalcVal::Num(b)) if b != 0.0 => CalcVal::Len(l.map(|x| x / b)),
            _ => return None,
        };
        i += 2;
    }
    Some(acc)
}

fn calc_operand(v: &Cv, allow_pct: bool, depth: u32) -> Option<CalcVal> {
    if depth > CALC_MAX_DEPTH {
        return None;
    }
    match v {
        Cv::Number(n) => Some(CalcVal::Num(*n)),
        Cv::Function(name, args) if name.is_empty() || name == "calc" => {
            calc_sum(args, allow_pct, depth + 1)
        }
        Cv::Percentage(_) | Cv::Dimension(..) => {
            let l = parse_len(v, allow_pct, true)?;
            let mut c = [0.0; 10];
            c[unit_index(l.1)] = l.0;
            Some(CalcVal::Len(c))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Len(pub f32, pub Unit);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Col {
    Rgba(Rgba),
    Current,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sv {
    Inherit,
    Initial,
    Unset,
    Kw(&'static str),
    Len(Len),
    Num(f32),
    Int(i32),
    Color(Col),
    Auto,
    FontSizeKw(f32),
    Larger,
    Smaller,
    Weight(u16),
    Bolder,
    Lighter,
    Family(Vec<String>),
    Content(Vec<ContentItem>),
    Counters(Vec<(String, i32)>),
    Quotes(Vec<(String, String)>),
    Pair(Len, Len),
    /// url(...) value (background-image, list-style-image).
    Url(String),
    /// background-repeat: (repeat-x, repeat-y).
    Repeat(bool, bool),
    /// background-position x, y.
    BgPos(Len, Len),
}

fn bg_repeat(v: &[Cv]) -> Option<Sv> {
    let k: Vec<String> = v
        .iter()
        .map(|x| match x {
            Cv::Ident(i) => Some(i.to_ascii_lowercase()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let one = |s: &str| match s {
        "repeat" | "space" | "round" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    };
    match k.as_slice() {
        [a] if a == "repeat-x" => Some(Sv::Repeat(true, false)),
        [a] if a == "repeat-y" => Some(Sv::Repeat(false, true)),
        [a] => one(a).map(|r| Sv::Repeat(r, r)),
        [a, b] => Some(Sv::Repeat(one(a)?, one(b)?)),
        _ => None,
    }
}

pub(crate) fn bg_position(v: &[Cv]) -> Option<Sv> {
    let pct = |p: f32| Len(p, Unit::Percent);
    let kwx = |s: &str| match s {
        "left" => Some(pct(0.0)),
        "center" => Some(pct(50.0)),
        "right" => Some(pct(100.0)),
        _ => None,
    };
    let kwy = |s: &str| match s {
        "top" => Some(pct(0.0)),
        "center" => Some(pct(50.0)),
        "bottom" => Some(pct(100.0)),
        _ => None,
    };
    let idn = |x: &Cv| match x {
        Cv::Ident(i) => Some(i.to_ascii_lowercase()),
        _ => None,
    };
    match v {
        [a] => {
            if let Some(i) = idn(a) {
                if let Some(x) = kwx(&i) {
                    return Some(Sv::BgPos(x, pct(50.0)));
                }
                return kwy(&i).map(|y| Sv::BgPos(pct(50.0), y));
            }
            parse_len(a, true, true).map(|x| Sv::BgPos(x, pct(50.0)))
        }
        [a, b] => {
            let (ia, ib) = (idn(a), idn(b));
            // Keyword pairs may come in either order.
            if let (Some(x), Some(y)) = (ia.as_deref(), ib.as_deref()) {
                if let (Some(px), Some(py)) = (kwx(x), kwy(y)) {
                    return Some(Sv::BgPos(px, py));
                }
                if let (Some(py), Some(px)) = (kwy(x), kwx(y)) {
                    return Some(Sv::BgPos(px, py));
                }
                return None;
            }
            let x = match ia.as_deref() {
                Some(k) => kwx(k)?,
                None => parse_len(a, true, true)?,
            };
            let y = match ib.as_deref() {
                Some(k) => kwy(k)?,
                None => parse_len(b, true, true)?,
            };
            Some(Sv::BgPos(x, y))
        }
        _ => None,
    }
}

pub(crate) fn ident(v: &[Cv]) -> Option<String> {
    match v {
        [Cv::Ident(s)] => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

pub(crate) fn parse_len(v: &Cv, allow_pct: bool, allow_neg: bool) -> Option<Len> {
    let l = match v {
        // calc(): range checks happen at used-value time, so negatives are not rejected here.
        Cv::Function(name, args) if name == "calc" => {
            return match calc_sum(args, allow_pct, 0)? {
                CalcVal::Len(c) => {
                    let nonzero: Vec<usize> = (0..10).filter(|k| c[*k] != 0.0).collect();
                    match nonzero.as_slice() {
                        [] => Some(Len(0.0, Unit::Px)),
                        // Out-of-range results clamp (e.g. a negative padding becomes 0).
                        [k] if !allow_neg => Some(Len(c[*k].max(0.0), CALC_UNITS[*k])),
                        [k] => Some(Len(c[*k], CALC_UNITS[*k])),
                        _ => Some(Len(1.0, Unit::Calc(c))),
                    }
                }
                // A number is not a length, even calc(0).
                CalcVal::Num(_) => None,
            };
        }
        Cv::Number(n) if *n == 0.0 => Len(0.0, Unit::Px),
        Cv::Percentage(p) if allow_pct => Len(*p, Unit::Percent),
        Cv::Dimension(n, u) => {
            let (k, unit) = match u.as_str() {
                "px" => (1.0, Unit::Px),
                "em" => (1.0, Unit::Em),
                "ex" => (1.0, Unit::Ex),
                "ch" => (1.0, Unit::Ch),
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

pub(crate) fn parse_color(v: &Cv) -> Option<Col> {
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
                // Legacy syntax requires all numbers or all percentages.
                let pct = matches!(parts[0], Cv::Percentage(_));
                for (i, p) in parts.iter().enumerate() {
                    c[i] = match p {
                        Cv::Number(n) if !(commas && pct) => clamp_u8(*n),
                        Cv::Percentage(x) if !(commas && !pct) => clamp_u8(x * 2.55),
                        _ => return None,
                    };
                }
                Some(Col::Rgba(Rgba(c[0], c[1], c[2], a)))
            } else {
                let h = match parts[0] {
                    Cv::Number(n) => *n,
                    Cv::Dimension(n, u) if u == "deg" => *n,
                    Cv::Dimension(n, u) if u == "turn" => n * 360.0,
                    Cv::Dimension(n, u) if u == "rad" => n.to_degrees(),
                    Cv::Dimension(n, u) if u == "grad" => n * 0.9,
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

pub(crate) const BORDER_STYLES: &[&str] = &[
    "none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
];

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

/// Keyword from `allowed`, as the table's static string.
fn kw(v: &[Cv], allowed: &[&'static str]) -> Option<Sv> {
    let k = ident(v)?;
    allowed.iter().find(|a| **a == k).map(|a| Sv::Kw(a))
}

pub(crate) const DISPLAY_KW: &[&str] = &[
    "block",
    "inline",
    "inline-block",
    "list-item",
    "flow-root",
    "none",
    "contents",
    "table",
    "inline-table",
    "table-row-group",
    "table-header-group",
    "table-footer-group",
    "table-row",
    "table-column-group",
    "table-column",
    "table-cell",
    "table-caption",
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "run-in",
];

pub(crate) const LIST_TYPES: &[&str] = &[
    "disc",
    "circle",
    "square",
    "decimal",
    "decimal-leading-zero",
    "lower-roman",
    "upper-roman",
    "lower-alpha",
    "upper-alpha",
    "lower-latin",
    "upper-latin",
    "lower-greek",
    "armenian",
    "georgian",
    "none",
];

/// Keyword-only longhands and their keywords.
fn keyword_table(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "display" => DISPLAY_KW,
        "position" => &["static", "relative", "absolute", "fixed", "sticky"],
        "float" => &["none", "left", "right", "inline-start", "inline-end"],
        "clear" => &[
            "none",
            "left",
            "right",
            "both",
            "inline-start",
            "inline-end",
        ],
        "overflow-x" | "overflow-y" => &["visible", "hidden", "scroll", "auto", "clip"],
        "box-sizing" => &["content-box", "border-box"],
        "text-align" => &[
            "left",
            "right",
            "center",
            "justify",
            "start",
            "end",
            "-webkit-center",
            "-moz-center",
        ],
        "white-space" => &[
            "normal",
            "pre",
            "nowrap",
            "pre-wrap",
            "pre-line",
            "break-spaces",
        ],
        "font-style" => &["normal", "italic", "oblique"],
        "font-variant" | "font-variant-caps" => &["normal", "small-caps"],
        "text-transform" => &["none", "uppercase", "lowercase", "capitalize", "full-width"],
        "visibility" => &["visible", "hidden", "collapse"],
        "direction" => &["ltr", "rtl"],
        "unicode-bidi" => &[
            "normal",
            "embed",
            "bidi-override",
            "isolate",
            "isolate-override",
            "plaintext",
        ],
        "list-style-type" => LIST_TYPES,
        "list-style-position" => &["inside", "outside"],
        "border-collapse" => &["separate", "collapse"],
        "table-layout" => &["auto", "fixed"],
        "caption-side" => &["top", "bottom"],
        "empty-cells" => &["show", "hide"],
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            BORDER_STYLES
        }
        "outline-style" => &[
            "none", "auto", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset",
            "outset",
        ],
        "flex-direction" => &["row", "row-reverse", "column", "column-reverse"],
        "flex-wrap" => &["nowrap", "wrap", "wrap-reverse"],
        "justify-content" => &[
            "normal",
            "flex-start",
            "flex-end",
            "start",
            "end",
            "left",
            "right",
            "center",
            "space-between",
            "space-around",
            "space-evenly",
            "stretch",
        ],
        "align-items" | "align-self" | "align-content" => &[
            "auto",
            "normal",
            "stretch",
            "flex-start",
            "flex-end",
            "start",
            "end",
            "self-start",
            "self-end",
            "center",
            "baseline",
            "space-between",
            "space-around",
            "space-evenly",
        ],
        "overflow-wrap" | "word-wrap" => &["normal", "break-word", "anywhere"],
        "word-break" => &["normal", "break-all", "keep-all", "break-word"],
        "text-decoration-style" => &["solid", "double", "dotted", "dashed", "wavy"],
        _ => return None,
    })
}

fn parse_content(v: &[Cv]) -> Option<Sv> {
    if let Some(k) = ident(v) {
        if k == "normal" || k == "none" {
            return Some(Sv::Kw(if k == "normal" { "normal" } else { "none" }));
        }
    }
    let mut out = vec![];
    for x in v {
        out.push(match x {
            Cv::Str(s) => ContentItem::Str(s.clone()),
            Cv::Ident(i) => match i.to_ascii_lowercase().as_str() {
                "open-quote" => ContentItem::OpenQuote,
                "close-quote" => ContentItem::CloseQuote,
                "no-open-quote" => ContentItem::NoOpenQuote,
                "no-close-quote" => ContentItem::NoCloseQuote,
                _ => return None,
            },
            Cv::Function(f, args) if f == "attr" => match args.as_slice() {
                [Cv::Ident(a)] => ContentItem::Attr(a.to_ascii_lowercase()),
                _ => return None,
            },
            Cv::Function(f, args) if f == "counter" || f == "counters" => {
                let parts: Vec<&[Cv]> = args.split(|a| *a == Cv::Comma).collect();
                let name = match parts.first() {
                    Some([Cv::Ident(n)]) => n.clone(),
                    _ => return None,
                };
                let (sep, style_i) = if f == "counters" {
                    match parts.get(1) {
                        Some([Cv::Str(s)]) => (Some(s.clone()), 2),
                        _ => return None,
                    }
                } else {
                    (None, 1)
                };
                let style = match parts.get(style_i) {
                    None => "decimal".to_string(),
                    Some([Cv::Ident(s)]) => {
                        let s = s.to_ascii_lowercase();
                        if !LIST_TYPES.contains(&s.as_str()) {
                            return None;
                        }
                        s
                    }
                    _ => return None,
                };
                if parts.len() > style_i + 1 {
                    return None;
                }
                ContentItem::Counter { name, sep, style }
            }
            Cv::Url(_) => return None,
            _ => return None,
        });
    }
    if out.is_empty() {
        return None;
    }
    Some(Sv::Content(out))
}

fn parse_counters(v: &[Cv], default: i32) -> Option<Sv> {
    if ident(v).as_deref() == Some("none") {
        return Some(Sv::Counters(vec![]));
    }
    let mut out: Vec<(String, i32)> = vec![];
    let mut i = 0;
    while i < v.len() {
        let Cv::Ident(n) = &v[i] else { return None };
        if matches!(
            n.to_ascii_lowercase().as_str(),
            "none" | "inherit" | "initial" | "unset" | "default"
        ) {
            return None;
        }
        let mut val = default;
        if let Some(Cv::Number(x)) = v.get(i + 1) {
            if x.fract() != 0.0 {
                return None;
            }
            val = *x as i32;
            i += 1;
        }
        out.push((n.clone(), val));
        i += 1;
    }
    Some(Sv::Counters(out))
}

fn parse_family(v: &[Cv]) -> Option<Vec<String>> {
    let mut fams = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for x in v {
        match x {
            Cv::Comma => {
                if cur.is_empty() {
                    return None;
                }
                fams.push(std::mem::take(&mut cur));
                quoted = false;
            }
            Cv::Ident(s) if !quoted => {
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(s);
            }
            Cv::Str(s) if cur.is_empty() => {
                cur.push_str(s);
                quoted = true;
            }
            _ => return None,
        }
    }
    if cur.is_empty() {
        return None;
    }
    fams.push(cur);
    Some(fams)
}

fn font_size_value(v: &[Cv]) -> Option<Sv> {
    match ident(v).as_deref() {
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
        None => match v {
            [x] => parse_len(x, true, false).map(Sv::Len),
            _ => None,
        },
    }
}

fn font_weight_value(v: &[Cv]) -> Option<Sv> {
    match (ident(v).as_deref(), v) {
        (Some("normal"), _) => Some(Sv::Weight(400)),
        (Some("bold"), _) => Some(Sv::Weight(700)),
        (Some("bolder"), _) => Some(Sv::Bolder),
        (Some("lighter"), _) => Some(Sv::Lighter),
        (None, [Cv::Number(n)]) if (1.0..=1000.0).contains(n) => Some(Sv::Weight(*n as u16)),
        _ => None,
    }
}

fn line_height_value(v: &[Cv]) -> Option<Sv> {
    match (ident(v).as_deref(), v) {
        (Some("normal"), _) => Some(Sv::Kw("normal")),
        (None, [Cv::Number(n)]) if *n >= 0.0 => Some(Sv::Num(*n)),
        (None, [x]) => parse_len(x, true, false).map(Sv::Len),
        _ => None,
    }
}

/// Parse a longhand. `Err(())` = the property itself is unsupported; `Ok(None)` = invalid value.
/// Maps a logical longhand (CSS Logical Properties 1) to its physical property for a
/// horizontal-tb writing mode; `rtl` swaps inline-start/end. Vertical writing modes are
/// unsupported (reported separately via `writing-mode`).
pub(crate) fn logical_longhand(name: &str, rtl: bool) -> Option<String> {
    let simple = match name {
        "inline-size" => Some("width"),
        "block-size" => Some("height"),
        "min-inline-size" => Some("min-width"),
        "min-block-size" => Some("min-height"),
        "max-inline-size" => Some("max-width"),
        "max-block-size" => Some("max-height"),
        _ => None,
    };
    if let Some(s) = simple {
        return Some(s.to_string());
    }
    let (prefix, rest) = ["margin-", "padding-", "inset-", "border-"]
        .iter()
        .find_map(|p| name.strip_prefix(p).map(|r| (*p, r)))?;
    let (side, suffix) = ["block-start", "block-end", "inline-start", "inline-end"]
        .iter()
        .find_map(|s| rest.strip_prefix(s).map(|r| (*s, r)))?;
    let ok_suffix = match prefix {
        "border-" => matches!(suffix, "-width" | "-style" | "-color"),
        _ => suffix.is_empty(),
    };
    if !ok_suffix {
        return None;
    }
    let phys = match (side, rtl) {
        ("block-start", _) => "top",
        ("block-end", _) => "bottom",
        ("inline-start", false) | ("inline-end", true) => "left",
        _ => "right",
    };
    Some(if prefix == "inset-" {
        phys.to_string()
    } else {
        format!("{prefix}{phys}{suffix}")
    })
}

/// Expands `margin-block`, `padding-inline`, `border-block-width`, `border-inline`,
/// `border-block-start`, ... into logical longhands.
type Expanded = Result<Vec<(String, Vec<Cv>)>, String>;

fn expand_logical(d: &Declaration, global: bool) -> Option<Expanded> {
    let v = &d.value;
    let n = d.name.as_str();
    for axis in ["block", "inline"] {
        // Two-value pairs: <prefix>-<axis><suffix>  ->  <prefix>-<axis>-start/end<suffix>.
        for (prefix, suffix) in [
            ("margin-", ""),
            ("padding-", ""),
            ("inset-", ""),
            ("border-", "-width"),
            ("border-", "-style"),
            ("border-", "-color"),
        ] {
            if n == format!("{prefix}{axis}{suffix}") {
                let (a, b) = match v.as_slice() {
                    _ if global => (v.clone(), v.clone()),
                    [a] => (vec![a.clone()], vec![a.clone()]),
                    [a, b] => (vec![a.clone()], vec![b.clone()]),
                    _ => return Some(Ok(vec![])),
                };
                return Some(Ok(vec![
                    (format!("{prefix}{axis}-start{suffix}"), a),
                    (format!("{prefix}{axis}-end{suffix}"), b),
                ]));
            }
        }
        // Border shorthands: border-<axis> and border-<axis>-start/end.
        let sides: Vec<String> = if n == format!("border-{axis}") {
            vec![format!("{axis}-start"), format!("{axis}-end")]
        } else if let Some(side) = n
            .strip_prefix("border-")
            .filter(|s| *s == format!("{axis}-start") || *s == format!("{axis}-end"))
        {
            vec![side.to_string()]
        } else {
            continue;
        };
        let top = Declaration {
            name: "border-top".into(),
            ..d.clone()
        };
        let list = match expand(&top) {
            Ok(l) => l,
            Err(e) => return Some(Err(e)),
        };
        let mut out = vec![];
        for side in &sides {
            for (name, val) in &list {
                out.push((name.replacen("top", side, 1), val.clone()));
            }
        }
        return Some(Ok(out));
    }
    None
}

pub(crate) fn parse_longhand(name: &str, v: &[Cv]) -> Result<Option<Sv>, ()> {
    if let Some(phys) = logical_longhand(name, false) {
        return parse_longhand(&phys, v);
    }
    if let Some(k) = ident(v) {
        match k.as_str() {
            "inherit" => return Ok(Some(Sv::Inherit)),
            "initial" => return Ok(Some(Sv::Initial)),
            "unset" | "revert" | "revert-layer" => return Ok(Some(Sv::Unset)),
            _ => {}
        }
    }
    if let Some(table) = keyword_table(name) {
        return Ok(kw(v, table));
    }
    let one = if v.len() == 1 { Some(&v[0]) } else { None };
    let id = ident(v);
    let r = match name {
        "color"
        | "background-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "outline-color"
        | "text-decoration-color" => {
            if name == "outline-color" && id.as_deref() == Some("invert") {
                Some(Sv::Color(Col::Current))
            } else {
                one.and_then(parse_color).map(Sv::Color)
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "width" | "height"
        | "top" | "right" | "bottom" | "left" | "flex-basis" => {
            if id.as_deref() == Some("auto")
                || (name == "flex-basis" && id.as_deref() == Some("content"))
            {
                Some(Sv::Auto)
            } else {
                let neg = name.starts_with("margin")
                    || matches!(name, "top" | "right" | "bottom" | "left");
                one.and_then(|x| parse_len(x, true, neg)).map(Sv::Len)
            }
        }
        "min-width" | "min-height" => {
            if id.as_deref() == Some("auto") {
                Some(Sv::Auto)
            } else {
                one.and_then(|x| parse_len(x, true, false)).map(Sv::Len)
            }
        }
        "max-width" | "max-height" => {
            if id.as_deref() == Some("none") {
                Some(Sv::Auto)
            } else {
                one.and_then(|x| parse_len(x, true, false)).map(Sv::Len)
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            one.and_then(|x| parse_len(x, true, false)).map(Sv::Len)
        }
        "text-indent" => one.and_then(|x| parse_len(x, true, true)).map(Sv::Len),
        "outline-offset" => one.and_then(|x| parse_len(x, false, true)).map(Sv::Len),
        "row-gap" | "column-gap" => {
            if id.as_deref() == Some("normal") {
                Some(Sv::Kw("normal"))
            } else {
                one.and_then(|x| parse_len(x, true, false)).map(Sv::Len)
            }
        }
        "letter-spacing" | "word-spacing" => {
            if id.as_deref() == Some("normal") {
                Some(Sv::Kw("normal"))
            } else {
                one.and_then(|x| parse_len(x, name == "word-spacing", true))
                    .map(Sv::Len)
            }
        }
        "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width"
        | "outline-width" => one.and_then(parse_border_width),
        "vertical-align" => match id.as_deref() {
            Some(
                k @ ("baseline" | "sub" | "super" | "top" | "text-top" | "middle" | "bottom"
                | "text-bottom"),
            ) => Some(Sv::Kw(
                [
                    "baseline",
                    "sub",
                    "super",
                    "top",
                    "text-top",
                    "middle",
                    "bottom",
                    "text-bottom",
                ]
                .into_iter()
                .find(|x| *x == k)
                .unwrap(),
            )),
            Some(_) => None,
            None => one.and_then(|x| parse_len(x, true, true)).map(Sv::Len),
        },
        "font-size" => font_size_value(v),
        "font-weight" => font_weight_value(v),
        "font-family" => parse_family(v).map(Sv::Family),
        "line-height" => line_height_value(v),
        "text-decoration-line" => {
            let mut set = vec![];
            for x in v {
                match x {
                    Cv::Ident(i) => {
                        let i = i.to_ascii_lowercase();
                        match i.as_str() {
                            "none" if v.len() == 1 => {}
                            "underline" | "overline" | "line-through" | "blink"
                                if !set.contains(&i) =>
                            {
                                set.push(i)
                            }
                            _ => return Ok(None),
                        }
                    }
                    _ => return Ok(None),
                }
            }
            Some(Sv::Family(set))
        }
        "z-index" => match (id.as_deref(), one) {
            (Some("auto"), _) => Some(Sv::Auto),
            (None, Some(Cv::Number(n))) if n.fract() == 0.0 => Some(Sv::Int(*n as i32)),
            _ => None,
        },
        "order" => match one {
            Some(Cv::Number(n)) if n.fract() == 0.0 => Some(Sv::Int(*n as i32)),
            _ => None,
        },
        "opacity" => match one {
            Some(Cv::Number(n)) => Some(Sv::Num(n.clamp(0.0, 1.0))),
            Some(Cv::Percentage(p)) => Some(Sv::Num((p / 100.0).clamp(0.0, 1.0))),
            _ => None,
        },
        "flex-grow" | "flex-shrink" => match one {
            Some(Cv::Number(n)) if *n >= 0.0 => Some(Sv::Num(*n)),
            _ => None,
        },
        "content" => parse_content(v),
        "counter-reset" => parse_counters(v, 0),
        "counter-increment" => parse_counters(v, 1),
        "quotes" => match id.as_deref() {
            Some("none") => Some(Sv::Quotes(vec![])),
            Some("auto") => Some(Sv::Auto),
            Some(_) => None,
            None => {
                if !v.len().is_multiple_of(2) {
                    return Ok(None);
                }
                let mut q = vec![];
                for p in v.chunks(2) {
                    match p {
                        [Cv::Str(a), Cv::Str(b)] => q.push((a.clone(), b.clone())),
                        _ => return Ok(None),
                    }
                }
                Some(Sv::Quotes(q))
            }
        },
        "border-spacing" => match v {
            [a] => parse_len(a, false, false).map(|l| Sv::Pair(l, l)),
            [a, b] => match (parse_len(a, false, false), parse_len(b, false, false)) {
                (Some(x), Some(y)) => Some(Sv::Pair(x, y)),
                _ => None,
            },
            _ => None,
        },
        "background-repeat" => bg_repeat(v),
        "background-position" => bg_position(v),
        "background-attachment" => kw(v, &["scroll", "fixed", "local"]),
        "background-image" | "list-style-image" => match (id.as_deref(), one) {
            (Some("none"), _) => Some(Sv::Kw("none")),
            (None, Some(Cv::Url(u))) => Some(Sv::Url(u.clone())),
            (None, Some(Cv::Function(f, a))) if f == "url" => match a.as_slice() {
                [Cv::Str(u)] => Some(Sv::Url(u.clone())),
                _ => None,
            },
            _ => None,
        },
        _ => return Err(()),
    };
    Ok(r)
}

/// Initial-value token for a longhand reset by a shorthand.
fn initial_of(_name: &str) -> Vec<Cv> {
    vec![Cv::Ident("initial".into())]
}

/// Expand a declaration into (longhand, value) pairs. `Err(msg)` = unsupported construct;
/// `Ok(vec![])` = invalid (dropped).
pub(crate) fn expand(d: &Declaration) -> Result<Vec<(String, Vec<Cv>)>, String> {
    let v = &d.value;
    let global = matches!(
        ident(v).as_deref(),
        Some("inherit" | "initial" | "unset" | "revert" | "revert-layer")
    );
    let all = |names: &[&str]| -> Vec<(String, Vec<Cv>)> {
        names.iter().map(|n| (n.to_string(), v.clone())).collect()
    };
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
    if let Some(r) = expand_logical(d, global) {
        return r;
    }
    match d.name.as_str() {
        "margin" => four("margin-", ""),
        "padding" => four("padding-", ""),
        "border-width" => four("border-", "-width"),
        "border-style" => four("border-", "-style"),
        "border-color" => four("border-", "-color"),
        "inset" => {
            let r = four("", "")?;
            Ok(r)
        }
        "overflow" => {
            if global {
                return Ok(all(&["overflow-x", "overflow-y"]));
            }
            match v.as_slice() {
                [a] => Ok(vec![
                    ("overflow-x".into(), vec![a.clone()]),
                    ("overflow-y".into(), vec![a.clone()]),
                ]),
                [a, b] => Ok(vec![
                    ("overflow-x".into(), vec![a.clone()]),
                    ("overflow-y".into(), vec![b.clone()]),
                ]),
                _ => Ok(vec![]),
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" => {
            let sides: Vec<&str> = match d.name.as_str() {
                "border" => SIDES.to_vec(),
                "outline" => vec![],
                n => vec![&n[7..]],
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
                        && matches!(x, Cv::Ident(i) if BORDER_STYLES.contains(&i.to_ascii_lowercase().as_str()) || (d.name == "outline" && i.eq_ignore_ascii_case("auto")))
                    {
                        s = vec![x.clone()];
                        ss = true;
                    } else if !sc
                        && (parse_color(x).is_some()
                            || (d.name == "outline"
                                && matches!(x, Cv::Ident(i) if i.eq_ignore_ascii_case("invert"))))
                    {
                        c = vec![x.clone()];
                        sc = true;
                    } else {
                        return Ok(vec![]);
                    }
                }
            }
            if d.name == "outline" {
                return Ok(vec![
                    ("outline-width".into(), w),
                    ("outline-style".into(), s),
                    ("outline-color".into(), c),
                ]);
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
                return Ok(all(&["background-color", "background-image"]));
            }
            let mut color = vec![Cv::Ident("transparent".into())];
            let mut image = vec![Cv::Ident("none".into())];
            let mut repeat: Vec<Cv> = vec![];
            let mut pos: Vec<Cv> = vec![];
            let mut attach = vec![Cv::Ident("scroll".into())];
            let mut other = false;
            for x in v {
                let id = match x {
                    Cv::Ident(i) => Some(i.to_ascii_lowercase()),
                    _ => None,
                };
                if id.as_deref() == Some("none") {
                    continue;
                }
                if matches!(
                    id.as_deref(),
                    Some("repeat" | "repeat-x" | "repeat-y" | "no-repeat" | "space" | "round")
                ) {
                    repeat.push(x.clone());
                } else if matches!(id.as_deref(), Some("scroll" | "fixed" | "local")) {
                    attach = vec![x.clone()];
                } else if matches!(
                    id.as_deref(),
                    Some("left" | "right" | "top" | "bottom" | "center")
                ) || matches!(x, Cv::Percentage(_) | Cv::Dimension(..) | Cv::Number(_))
                {
                    pos.push(x.clone());
                } else if parse_color(x).is_some() {
                    color = vec![x.clone()];
                } else if matches!(x, Cv::Url(_)) || matches!(x, Cv::Function(f, _) if f == "url") {
                    image = vec![x.clone()];
                } else if matches!(x, Cv::Comma) {
                    return Err("multiple backgrounds".into());
                } else {
                    other = true;
                }
            }
            if other {
                return Ok(vec![]);
            }
            if repeat.is_empty() {
                repeat.push(Cv::Ident("repeat".into()));
            }
            if pos.is_empty() {
                pos = vec![Cv::Percentage(0.0), Cv::Percentage(0.0)];
            }
            Ok(vec![
                ("background-color".into(), color),
                ("background-image".into(), image),
                ("background-repeat".into(), repeat),
                ("background-position".into(), pos),
                ("background-attachment".into(), attach),
            ])
        }
        "text-decoration" => {
            if global {
                return Ok(all(&["text-decoration-line", "text-decoration-color"]));
            }
            let mut line = vec![];
            let mut color = vec![Cv::Ident("currentcolor".into())];
            for x in v {
                if parse_color(x).is_some()
                    && !matches!(x, Cv::Ident(i) if ["none","underline","overline","line-through","blink"].contains(&i.to_ascii_lowercase().as_str()))
                {
                    color = vec![x.clone()];
                } else if matches!(x, Cv::Ident(i) if ["solid","double","dotted","dashed","wavy"].contains(&i.to_ascii_lowercase().as_str()))
                {
                } else {
                    line.push(x.clone());
                }
            }
            if line.is_empty() {
                line.push(Cv::Ident("none".into()));
            }
            Ok(vec![
                ("text-decoration-line".into(), line),
                ("text-decoration-color".into(), color),
            ])
        }
        "list-style" => {
            if global {
                return Ok(all(&[
                    "list-style-type",
                    "list-style-position",
                    "list-style-image",
                ]));
            }
            let (mut t, mut p, mut i) = (None, None, None);
            let mut nones = 0;
            for x in v {
                let one = std::slice::from_ref(x);
                if matches!(x, Cv::Ident(n) if n.eq_ignore_ascii_case("none")) {
                    nones += 1;
                } else if p.is_none() && kw(one, &["inside", "outside"]).is_some() {
                    p = Some(one.to_vec());
                } else if t.is_none() && kw(one, LIST_TYPES).is_some() {
                    t = Some(one.to_vec());
                } else if i.is_none()
                    && (matches!(x, Cv::Url(_)) || matches!(x, Cv::Function(f, _) if f == "url"))
                {
                    i = Some(one.to_vec());
                } else {
                    return Ok(vec![]);
                }
            }
            let none = vec![Cv::Ident("none".into())];
            match nones {
                0 => {}
                1 => {
                    if t.is_none() {
                        t = Some(none.clone());
                    } else if i.is_none() {
                        i = Some(none.clone());
                    } else {
                        return Ok(vec![]);
                    }
                }
                2 if t.is_none() && i.is_none() => {
                    t = Some(none.clone());
                    i = Some(none.clone());
                }
                _ => return Ok(vec![]),
            }
            Ok(vec![
                (
                    "list-style-type".into(),
                    t.unwrap_or_else(|| vec![Cv::Ident("disc".into())]),
                ),
                (
                    "list-style-position".into(),
                    p.unwrap_or_else(|| vec![Cv::Ident("outside".into())]),
                ),
                ("list-style-image".into(), i.unwrap_or(none)),
            ])
        }
        "font" => expand_font(v, global),
        "flex" => {
            if global {
                return Ok(all(&["flex-grow", "flex-shrink", "flex-basis"]));
            }
            let num = |x: f32| vec![Cv::Number(x)];
            match v.as_slice() {
                [Cv::Ident(i)] if i.eq_ignore_ascii_case("none") => Ok(vec![
                    ("flex-grow".into(), num(0.0)),
                    ("flex-shrink".into(), num(0.0)),
                    ("flex-basis".into(), vec![Cv::Ident("auto".into())]),
                ]),
                [Cv::Ident(i)] if i.eq_ignore_ascii_case("auto") => Ok(vec![
                    ("flex-grow".into(), num(1.0)),
                    ("flex-shrink".into(), num(1.0)),
                    ("flex-basis".into(), vec![Cv::Ident("auto".into())]),
                ]),
                _ => {
                    let mut nums = vec![];
                    let mut basis = None;
                    for x in v {
                        match x {
                            // Numbers before/after the basis are grow/shrink; a
                            // third unitless 0 is the basis (`flex: 1 1 0`).
                            Cv::Number(n)
                                if nums.len() < 2 && (basis.is_none() || nums.is_empty()) =>
                            {
                                nums.push(*n);
                            }
                            Cv::Number(n) if *n == 0.0 && basis.is_none() => {
                                basis = Some(vec![Cv::Dimension(0.0, "px".into())]);
                            }
                            Cv::Number(_) => return Ok(vec![]),
                            x if basis.is_none() => basis = Some(vec![x.clone()]),
                            _ => return Ok(vec![]),
                        }
                    }
                    let g = nums.first().copied().unwrap_or(1.0);
                    let s = nums.get(1).copied().unwrap_or(1.0);
                    let b = basis.unwrap_or_else(|| vec![Cv::Percentage(0.0)]);
                    Ok(vec![
                        ("flex-grow".into(), num(g)),
                        ("flex-shrink".into(), num(s)),
                        ("flex-basis".into(), b),
                    ])
                }
            }
        }
        "flex-flow" => {
            if global {
                return Ok(all(&["flex-direction", "flex-wrap"]));
            }
            let mut dir = vec![Cv::Ident("row".into())];
            let mut wrap = vec![Cv::Ident("nowrap".into())];
            for x in v {
                let one = std::slice::from_ref(x);
                if kw(one, keyword_table("flex-direction").unwrap()).is_some() {
                    dir = one.to_vec();
                } else if kw(one, keyword_table("flex-wrap").unwrap()).is_some() {
                    wrap = one.to_vec();
                } else {
                    return Ok(vec![]);
                }
            }
            Ok(vec![
                ("flex-direction".into(), dir),
                ("flex-wrap".into(), wrap),
            ])
        }
        "gap" | "grid-gap" => match v.as_slice() {
            [a] => Ok(vec![
                ("row-gap".into(), vec![a.clone()]),
                ("column-gap".into(), vec![a.clone()]),
            ]),
            [a, b] => Ok(vec![
                ("row-gap".into(), vec![a.clone()]),
                ("column-gap".into(), vec![b.clone()]),
            ]),
            _ => Ok(vec![]),
        },
        "word-wrap" => Ok(vec![("overflow-wrap".into(), v.clone())]),
        "font-variant-caps" => Ok(vec![("font-variant".into(), v.clone())]),
        n if n.starts_with("--") => Err("custom properties".into()),
        n => Ok(vec![(n.to_string(), v.clone())]),
    }
}

/// `font` shorthand (CSS Fonts 3 section 3.7).
fn expand_font(v: &[Cv], global: bool) -> Result<Vec<(String, Vec<Cv>)>, String> {
    let names = [
        "font-style",
        "font-variant",
        "font-weight",
        "font-size",
        "line-height",
        "font-family",
    ];
    if global {
        return Ok(names.iter().map(|n| (n.to_string(), v.to_vec())).collect());
    }
    if let Some(k) = ident(v) {
        if matches!(
            k.as_str(),
            "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
        ) {
            // System fonts: map to the initial font with a sans-serif family.
            let mut out: Vec<(String, Vec<Cv>)> = names
                .iter()
                .map(|n| (n.to_string(), initial_of(n)))
                .collect();
            out[3].1 = vec![Cv::Dimension(13.0, "px".into())];
            out[5].1 = vec![Cv::Ident("sans-serif".into())];
            return Ok(out);
        }
    }
    let mut i = 0;
    let (mut style, mut variant, mut weight) = (None, None, None);
    let mut normals = 0;
    while i < v.len() {
        let one = std::slice::from_ref(&v[i]);
        match &v[i] {
            Cv::Ident(k) if k.eq_ignore_ascii_case("normal") => normals += 1,
            _ if style.is_none() && kw(one, &["italic", "oblique"]).is_some() => {
                style = Some(one.to_vec())
            }
            _ if variant.is_none() && kw(one, &["small-caps"]).is_some() => {
                variant = Some(one.to_vec())
            }
            _ if weight.is_none()
                && (font_weight_value(one).is_some()
                    && !matches!(&v[i], Cv::Number(n) if *n == 0.0)) =>
            {
                weight = Some(one.to_vec())
            }
            Cv::Ident(k)
                if matches!(
                    k.to_ascii_lowercase().as_str(),
                    "ultra-condensed"
                        | "extra-condensed"
                        | "condensed"
                        | "semi-condensed"
                        | "semi-expanded"
                        | "expanded"
                        | "extra-expanded"
                        | "ultra-expanded"
                ) => {}
            _ => break,
        }
        i += 1;
    }
    if normals > 3 {
        return Ok(vec![]);
    }
    let Some(sz) = v.get(i) else {
        return Ok(vec![]);
    };
    let size = vec![sz.clone()];
    if font_size_value(&size).is_none() {
        return Ok(vec![]);
    }
    i += 1;
    let mut lh = vec![Cv::Ident("normal".into())];
    if v.get(i) == Some(&Cv::Delim('/')) {
        let Some(l) = v.get(i + 1) else {
            return Ok(vec![]);
        };
        lh = vec![l.clone()];
        if line_height_value(&lh).is_none() {
            return Ok(vec![]);
        }
        i += 2;
    }
    let fam = &v[i..];
    if parse_family(fam).is_none() {
        return Ok(vec![]);
    }
    let n = |x: Option<Vec<Cv>>| x.unwrap_or_else(|| vec![Cv::Ident("normal".into())]);
    Ok(vec![
        ("font-style".into(), n(style)),
        ("font-variant".into(), n(variant)),
        ("font-weight".into(), n(weight)),
        ("font-size".into(), size),
        ("line-height".into(), lh),
        ("font-family".into(), fam.to_vec()),
    ])
}

// ---------- custom properties (CSS Custom Properties for Cascading Variables 1) ----------

type CustomMap = std::collections::HashMap<String, Vec<Cv>>;

pub(crate) fn has_var(v: &[Cv]) -> bool {
    v.iter().any(|x| match x {
        Cv::Function(n, args) => n == "var" || has_var(args),
        _ => false,
    })
}

/// Replace var() references (recursively, including in fallbacks and inside functions).
/// None if a reference is invalid (missing without fallback, or the result is empty where
/// tokens are required).
pub(crate) fn substitute_vars(v: &[Cv], custom: &CustomMap) -> Option<Vec<Cv>> {
    let mut out = vec![];
    for x in v {
        match x {
            Cv::Function(n, args) if n == "var" => {
                let (name, fallback) = match args.split_first() {
                    Some((Cv::Ident(name), rest)) if name.starts_with("--") => {
                        let fb = match rest.split_first() {
                            Some((Cv::Comma, fb)) => Some(fb),
                            None => None,
                            Some(_) => return None,
                        };
                        (name, fb)
                    }
                    _ => return None,
                };
                match custom.get(name.as_str()) {
                    Some(val) => out.extend(val.iter().cloned()),
                    None => out.extend(substitute_vars(fallback?, custom)?),
                }
            }
            Cv::Function(n, args) => {
                out.push(Cv::Function(n.clone(), substitute_vars(args, custom)?))
            }
            other => out.push(other.clone()),
        }
    }
    Some(out)
}

/// Cascade the custom properties of one element: winners in cascade order (entries are
/// sorted), CSS-wide keywords, then var() resolution with cycle detection (a cycle makes all
/// participating properties invalid, i.e. the guaranteed-invalid value = removed).
pub(crate) fn cascade_custom(
    entries: &[(crate::CascadeKey, &Declaration)],
    parent: &std::rc::Rc<CustomMap>,
) -> std::rc::Rc<CustomMap> {
    let mut declared: Vec<(String, Vec<Cv>)> = vec![];
    for (_, d) in entries {
        if d.name.starts_with("--") {
            declared.retain(|(n, _)| *n != d.name);
            declared.push((d.name.clone(), d.value.clone()));
        }
    }
    if declared.is_empty() {
        return parent.clone();
    }
    let mut map: CustomMap = (**parent).clone();
    let mut raw: CustomMap = CustomMap::new();
    for (n, v) in declared {
        match ident(&v).as_deref() {
            Some("initial") => {
                map.remove(&n);
            }
            Some("inherit") | Some("unset") | Some("revert") | Some("revert-layer") => {}
            _ => {
                raw.insert(n, v);
            }
        }
    }
    // Resolve references among this element's declared values (others are already resolved
    // in the inherited map).
    fn resolve(
        name: &str,
        raw: &CustomMap,
        map: &mut CustomMap,
        visiting: &mut Vec<String>,
        done: &mut std::collections::HashSet<String>,
    ) -> bool {
        if done.contains(name) {
            return map.contains_key(name);
        }
        let Some(v) = raw.get(name) else {
            return map.contains_key(name);
        };
        if visiting.iter().any(|x| x == name) {
            return false; // cycle
        }
        visiting.push(name.to_string());
        // Resolve dependencies first.
        let mut deps = vec![];
        collect_var_names(v, &mut deps);
        let mut ok = true;
        for d in &deps {
            if raw.contains_key(d) && !resolve(d, raw, map, visiting, done) && visiting.contains(d)
            {
                ok = false;
            }
        }
        visiting.pop();
        done.insert(name.to_string());
        let resolved = if ok { substitute_vars(v, map) } else { None };
        match resolved {
            Some(r) => {
                map.insert(name.to_string(), r);
                true
            }
            None => {
                map.remove(name);
                false
            }
        }
    }
    let names: Vec<String> = raw.keys().cloned().collect();
    let mut done = std::collections::HashSet::new();
    for n in names {
        resolve(&n, &raw, &mut map, &mut vec![], &mut done);
    }
    std::rc::Rc::new(map)
}

fn collect_var_names(v: &[Cv], out: &mut Vec<String>) {
    for x in v {
        if let Cv::Function(n, args) = x {
            if n == "var" {
                if let Some(Cv::Ident(name)) = args.first() {
                    out.push(name.clone());
                }
            }
            collect_var_names(args, out);
        }
    }
}
