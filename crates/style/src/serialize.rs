//! Serialization of computed values (CSSOM 6.7.2 "serialize a CSS value"), used by
//! `getComputedStyle`. Values are the computed values held in [`ComputedStyle`]; layout-dependent
//! resolved values (used width/height, margins of boxes) are substituted by the embedder.
use crate::*;

/// Longhand properties [`ComputedStyle::serialize`] supports, in CSSOM (alphabetical) order.
pub const SERIALIZED_PROPERTIES: &[&str] = &[
    "align-content",
    "align-items",
    "align-self",
    "background-color",
    "background-image",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "bottom",
    "box-sizing",
    "clear",
    "color",
    "direction",
    "display",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "height",
    "justify-content",
    "left",
    "letter-spacing",
    "line-height",
    "list-style-position",
    "list-style-type",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "order",
    "outline-color",
    "outline-style",
    "outline-width",
    "overflow-x",
    "overflow-y",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "position",
    "right",
    "text-align",
    "text-decoration-line",
    "text-indent",
    "text-transform",
    "top",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "word-spacing",
    "z-index",
];

/// `12px`, `12.5px` (up to 3 decimals, trailing zeros removed).
pub fn px(v: f32) -> String {
    format!("{}px", num(v))
}

pub fn num(v: f32) -> String {
    let r = (v as f64 * 1000.0).round() / 1000.0;
    if r == 0.0 {
        return "0".into();
    }
    let s = format!("{r:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn color(c: Rgba) -> String {
    if c.3 == 255 {
        format!("rgb({}, {}, {})", c.0, c.1, c.2)
    } else {
        // Shortest of 2 or 3 decimals that maps back to the same 8-bit alpha (as browsers do).
        let a = c.3 as f64 / 255.0;
        let two = (a * 100.0).round() / 100.0;
        let a = if (two * 255.0).round() as u8 == c.3 {
            two
        } else {
            (a * 1000.0).round() / 1000.0
        };
        let a = format!("{a}");
        format!("rgba({}, {}, {}, {})", c.0, c.1, c.2, a)
    }
}

fn lpa(v: Lpa) -> String {
    match v {
        Lpa::Px(p) => px(p),
        Lpa::Percent(p) => format!("{}%", num(p)),
        Lpa::Calc(p, pct) => format!("calc({}% + {})", num(pct), px(p)),
        Lpa::Auto => "auto".into(),
    }
}

/// Keyword from a Rust variant name: `InlineBlock` -> `inline-block`.
fn kebab(v: impl std::fmt::Debug) -> String {
    let s = format!("{v:?}");
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn align(a: Align, is_justify: bool) -> String {
    match a {
        Align::Start => "flex-start".into(),
        Align::End => "flex-end".into(),
        Align::Auto if !is_justify => "auto".into(),
        a => kebab(a),
    }
}

fn family(f: &[String]) -> String {
    f.iter()
        .map(|n| {
            let generic = matches!(
                n.as_str(),
                "serif" | "sans-serif" | "monospace" | "cursive" | "fantasy" | "system-ui"
            );
            if generic || n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                n.clone()
            } else {
                format!("\"{}\"", n.replace('"', "\\\""))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl ComputedStyle {
    /// The serialized computed value of a supported longhand, or None.
    pub fn serialize(&self, prop: &str) -> Option<String> {
        let side = |name: &str| {
            ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| *s == name)
        };
        if let Some(rest) = prop.strip_prefix("margin-") {
            return side(rest).map(|i| lpa(self.margin[i]));
        }
        if let Some(rest) = prop.strip_prefix("padding-") {
            return side(rest).map(|i| lpa(self.padding[i]));
        }
        if let Some(rest) = prop.strip_prefix("border-") {
            if let Some((s, what)) = rest.split_once('-') {
                if let Some(i) = side(s) {
                    return match what {
                        "width" => Some(px(self.border_width[i])),
                        "style" => Some(kebab(self.border_style[i])),
                        "color" => Some(color(self.border_color[i])),
                        _ => None,
                    };
                }
            }
        }
        if let Some(i) = side(prop) {
            return Some(lpa(self.inset[i]));
        }
        Some(match prop {
            "display" => match self.display {
                Display::ListItem => "list-item".into(),
                Display::FlowRoot => "flow-root".into(),
                d => kebab(d),
            },
            "position" => kebab(self.position),
            "float" => kebab(self.float),
            "clear" => kebab(self.clear),
            "z-index" => self.z_index.map_or("auto".into(), |z| z.to_string()),
            "overflow-x" => kebab(self.overflow_x),
            "overflow-y" => kebab(self.overflow_y),
            "box-sizing" => if self.border_box_sizing {
                "border-box"
            } else {
                "content-box"
            }
            .into(),
            "color" => color(self.color),
            "background-color" => color(self.background_color),
            "background-image" => match &self.background_image {
                Some(u) => format!("url(\"{}\")", u.replace('"', "\\\"")),
                None => "none".into(),
            },
            "font-size" => px(self.font_size),
            "font-weight" => self.font_weight.to_string(),
            "font-style" => if self.italic { "italic" } else { "normal" }.into(),
            "font-family" => family(&self.font_family),
            "line-height" => match self.line_height {
                LineHeight::Normal => "normal".into(),
                LineHeight::Number(n) => num(n),
                LineHeight::Px(p) => px(p),
            },
            "text-align" => kebab(self.text_align),
            "text-indent" => lpa(self.text_indent),
            "letter-spacing" => {
                if self.letter_spacing == 0.0 {
                    "normal".into()
                } else {
                    px(self.letter_spacing)
                }
            }
            "word-spacing" => lpa(self.word_spacing),
            "white-space" => kebab(self.white_space),
            "text-transform" => kebab(self.text_transform),
            "text-decoration-line" => {
                let v: Vec<&str> = [
                    (self.underline, "underline"),
                    (self.overline, "overline"),
                    (self.line_through, "line-through"),
                ]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, n)| *n)
                .collect();
                if v.is_empty() {
                    "none".into()
                } else {
                    v.join(" ")
                }
            }
            "vertical-align" => match self.vertical_align {
                VerticalAlign::Len(l) => lpa(l),
                v => kebab(v),
            },
            "outline-width" => px(self.outline_width),
            "outline-style" => kebab(self.outline_style),
            "outline-color" => color(self.outline_color),
            "width" => lpa(self.width),
            "height" => lpa(self.height),
            "min-width" => lpa(self.min_width),
            "min-height" => lpa(self.min_height),
            "max-width" => match self.max_width {
                Lpa::Auto => "none".into(),
                v => lpa(v),
            },
            "max-height" => match self.max_height {
                Lpa::Auto => "none".into(),
                v => lpa(v),
            },
            "visibility" => if self.visibility_collapse {
                "collapse"
            } else if self.visible {
                "visible"
            } else {
                "hidden"
            }
            .into(),
            "direction" => if self.rtl { "rtl" } else { "ltr" }.into(),
            "list-style-type" => self.list_style_type.clone(),
            "list-style-position" => if self.list_style_inside {
                "inside"
            } else {
                "outside"
            }
            .into(),
            "border-collapse" => if self.border_collapse {
                "collapse"
            } else {
                "separate"
            }
            .into(),
            "opacity" => num(self.opacity),
            "flex-direction" => kebab(self.flex_direction),
            "flex-wrap" => if self.flex_wrap_reverse {
                "wrap-reverse"
            } else if self.flex_wrap {
                "wrap"
            } else {
                "nowrap"
            }
            .into(),
            "flex-grow" => num(self.flex_grow),
            "flex-shrink" => num(self.flex_shrink),
            "flex-basis" => lpa(self.flex_basis),
            "justify-content" => align(self.justify_content, true),
            "align-items" => align(self.align_items, false),
            "align-self" => align(self.align_self, false),
            "align-content" => align(self.align_content, false),
            "order" => self.order.to_string(),
            _ => return None,
        })
    }
}
