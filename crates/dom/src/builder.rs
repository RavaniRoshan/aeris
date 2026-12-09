//! WHATWG HTML tree construction (Living Standard snapshot 2026-12-08,
//! docs/research/spec-snapshots/whatwg-html-parsing-2026-12-08.html), all insertion modes,
//! foreign content, adoption agency, foster parenting, templates and fragment parsing.
//! Not implemented (no effect without these features): sanitizer configuration, streaming /
//! document.write insertion points, custom elements, declarative shadow roots, template `for`
//! patching, speculative parsing, encoding changes from <meta>. Parse errors are not reported.
use crate::{Document, NodeData, NodeId, Ns, ParseError};
use aeris_html::{Limits, Options, State, Token, Tokenizer};

const MAX_DEPTH: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

#[derive(Clone, Debug, PartialEq)]
enum Tk {
    Char(char),
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End(String),
    Comment(String),
    Pi(String, String),
    Doctype,
    Eof,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Done,
    Reprocess,
    /// Reprocess using the current insertion mode's HTML rules (foreign content escape).
    ReprocessHtml,
}
use Step::*;

#[derive(Clone)]
enum Fmt {
    Marker,
    El {
        node: NodeId,
        name: String,
        attrs: Vec<(String, String)>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Default,
    ListItem,
    Button,
    Table,
}

type R<T> = Result<T, ParseError>;

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' ')
}

const SPECIAL_HTML: &[&str] = &[
    "address",
    "applet",
    "area",
    "article",
    "aside",
    "base",
    "basefont",
    "bgsound",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "iframe",
    "img",
    "input",
    "keygen",
    "li",
    "link",
    "listing",
    "main",
    "marquee",
    "menu",
    "meta",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "p",
    "param",
    "plaintext",
    "pre",
    "script",
    "search",
    "section",
    "select",
    "source",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
    "wbr",
    "xmp",
];
const IMPLIED: &[&str] = &[
    "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
];
const IMPLIED_THOROUGH: &[&str] = &[
    "caption", "colgroup", "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
    "tbody", "td", "tfoot", "th", "thead", "tr",
];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];
const SVG_TAGS: &[(&str, &str)] = &[
    ("altglyph", "altGlyph"),
    ("altglyphdef", "altGlyphDef"),
    ("altglyphitem", "altGlyphItem"),
    ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
    ("clippath", "clipPath"),
    ("feblend", "feBlend"),
    ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"),
    ("fecomposite", "feComposite"),
    ("feconvolvematrix", "feConvolveMatrix"),
    ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"),
    ("fedistantlight", "feDistantLight"),
    ("fedropshadow", "feDropShadow"),
    ("feflood", "feFlood"),
    ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"),
    ("fefuncg", "feFuncG"),
    ("fefuncr", "feFuncR"),
    ("fegaussianblur", "feGaussianBlur"),
    ("feimage", "feImage"),
    ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"),
    ("femorphology", "feMorphology"),
    ("feoffset", "feOffset"),
    ("fepointlight", "fePointLight"),
    ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"),
    ("fetile", "feTile"),
    ("feturbulence", "feTurbulence"),
    ("foreignobject", "foreignObject"),
    ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"),
    ("radialgradient", "radialGradient"),
    ("textpath", "textPath"),
];
const SVG_ATTRS: &[(&str, &str)] = &[
    ("attributename", "attributeName"),
    ("attributetype", "attributeType"),
    ("basefrequency", "baseFrequency"),
    ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"),
    ("clippathunits", "clipPathUnits"),
    ("diffuseconstant", "diffuseConstant"),
    ("edgemode", "edgeMode"),
    ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"),
    ("gradienttransform", "gradientTransform"),
    ("gradientunits", "gradientUnits"),
    ("kernelmatrix", "kernelMatrix"),
    ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"),
    ("keysplines", "keySplines"),
    ("keytimes", "keyTimes"),
    ("lengthadjust", "lengthAdjust"),
    ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"),
    ("markerunits", "markerUnits"),
    ("markerwidth", "markerWidth"),
    ("maskcontentunits", "maskContentUnits"),
    ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"),
    ("pathlength", "pathLength"),
    ("patterncontentunits", "patternContentUnits"),
    ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"),
    ("pointsatx", "pointsAtX"),
    ("pointsaty", "pointsAtY"),
    ("pointsatz", "pointsAtZ"),
    ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"),
    ("primitiveunits", "primitiveUnits"),
    ("refx", "refX"),
    ("refy", "refY"),
    ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"),
    ("requiredextensions", "requiredExtensions"),
    ("requiredfeatures", "requiredFeatures"),
    ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"),
    ("spreadmethod", "spreadMethod"),
    ("startoffset", "startOffset"),
    ("stddeviation", "stdDeviation"),
    ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"),
    ("systemlanguage", "systemLanguage"),
    ("tablevalues", "tableValues"),
    ("targetx", "targetX"),
    ("targety", "targetY"),
    ("textlength", "textLength"),
    ("viewbox", "viewBox"),
    ("viewtarget", "viewTarget"),
    ("xchannelselector", "xChannelSelector"),
    ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan"),
];
/// Foreign attributes that become namespaced (stored with their qualified name).
pub const FOREIGN_ATTRS: &[&str] = &[
    "xlink:actuate",
    "xlink:arcrole",
    "xlink:href",
    "xlink:role",
    "xlink:show",
    "xlink:title",
    "xlink:type",
    "xml:lang",
    "xml:space",
    "xmlns",
    "xmlns:xlink",
];

const QUIRKS_PUBLIC_PREFIXES: &[&str] = &[
    "+//silmaril//dtd html pro v0r11 19970101//",
    "-//as//dtd html 3.0 aswedit + extensions//",
    "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    "-//ietf//dtd html 2.0 level 1//",
    "-//ietf//dtd html 2.0 level 2//",
    "-//ietf//dtd html 2.0 strict level 1//",
    "-//ietf//dtd html 2.0 strict level 2//",
    "-//ietf//dtd html 2.0 strict//",
    "-//ietf//dtd html 2.0//",
    "-//ietf//dtd html 2.1e//",
    "-//ietf//dtd html 3.0//",
    "-//ietf//dtd html 3.2 final//",
    "-//ietf//dtd html 3.2//",
    "-//ietf//dtd html 3//",
    "-//ietf//dtd html level 0//",
    "-//ietf//dtd html level 1//",
    "-//ietf//dtd html level 2//",
    "-//ietf//dtd html level 3//",
    "-//ietf//dtd html strict level 0//",
    "-//ietf//dtd html strict level 1//",
    "-//ietf//dtd html strict level 2//",
    "-//ietf//dtd html strict level 3//",
    "-//ietf//dtd html strict//",
    "-//ietf//dtd html//",
    "-//metrius//dtd metrius presentational//",
    "-//microsoft//dtd internet explorer 2.0 html strict//",
    "-//microsoft//dtd internet explorer 2.0 html//",
    "-//microsoft//dtd internet explorer 2.0 tables//",
    "-//microsoft//dtd internet explorer 3.0 html strict//",
    "-//microsoft//dtd internet explorer 3.0 html//",
    "-//microsoft//dtd internet explorer 3.0 tables//",
    "-//netscape comm. corp.//dtd html//",
    "-//netscape comm. corp.//dtd strict html//",
    "-//o'reilly and associates//dtd html 2.0//",
    "-//o'reilly and associates//dtd html extended 1.0//",
    "-//o'reilly and associates//dtd html extended relaxed 1.0//",
    "-//sq//dtd html 2.0 hotmetal + extensions//",
    "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    "-//spyglass//dtd html 2.0 extended//",
    "-//sun microsystems corp.//dtd hotjava html//",
    "-//sun microsystems corp.//dtd hotjava strict html//",
    "-//w3c//dtd html 3 1995-03-24//",
    "-//w3c//dtd html 3.2 draft//",
    "-//w3c//dtd html 3.2 final//",
    "-//w3c//dtd html 3.2//",
    "-//w3c//dtd html 3.2s draft//",
    "-//w3c//dtd html 4.0 frameset//",
    "-//w3c//dtd html 4.0 transitional//",
    "-//w3c//dtd html experimental 19960712//",
    "-//w3c//dtd html experimental 970421//",
    "-//w3c//dtd w3 html//",
    "-//w3o//dtd w3 html 3.0//",
    "-//webtechs//dtd mozilla html 2.0//",
    "-//webtechs//dtd mozilla html//",
];

fn doctype_mode(
    name: Option<&str>,
    public: Option<&str>,
    system: Option<&str>,
    force: bool,
) -> crate::QuirksMode {
    use crate::QuirksMode::*;
    let p = public.map(|s| s.to_ascii_lowercase());
    let s = system.map(|s| s.to_ascii_lowercase());
    let ps = p.as_deref().unwrap_or("");
    let sys_missing_or_empty = s.as_deref().is_none_or(|x| x.is_empty());
    let quirks = force
        || name != Some("html")
        || matches!(
            p.as_deref(),
            Some("-//w3o//dtd w3 html strict 3.0//en//")
                | Some("-/w3c/dtd html 4.0 transitional/en")
                | Some("html")
        )
        || s.as_deref() == Some("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd")
        || (p.is_some() && QUIRKS_PUBLIC_PREFIXES.iter().any(|x| ps.starts_with(x)))
        || (sys_missing_or_empty
            && (ps.starts_with("-//w3c//dtd html 4.01 frameset//")
                || ps.starts_with("-//w3c//dtd html 4.01 transitional//")));
    if quirks {
        return Quirks;
    }
    let limited = ps.starts_with("-//w3c//dtd xhtml 1.0 frameset//")
        || ps.starts_with("-//w3c//dtd xhtml 1.0 transitional//")
        || (!sys_missing_or_empty
            && (ps.starts_with("-//w3c//dtd html 4.01 frameset//")
                || ps.starts_with("-//w3c//dtd html 4.01 transitional//")));
    if limited {
        LimitedQuirks
    } else {
        NoQuirks
    }
}

struct B {
    doc: Document,
    tok: Tokenizer,
    mode: Mode,
    orig: Mode,
    tmodes: Vec<Mode>,
    open: Vec<NodeId>,
    afe: Vec<Fmt>,
    head: Option<NodeId>,
    form: Option<NodeId>,
    frameset_ok: bool,
    foster: bool,
    pending: Vec<char>,
    context: Option<NodeId>,
    scripting: bool,
    skip_lf: bool,
    stopped: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    pub limits: Limits,
    /// Parser scripting disabled = !scripting (affects noscript).
    pub scripting: bool,
}

pub fn parse(input: &str, limits: Limits) -> Result<Document, ParseError> {
    parse_with(
        input,
        ParseOptions {
            limits,
            scripting: false,
        },
    )
}

pub fn parse_with(input: &str, opts: ParseOptions) -> Result<Document, ParseError> {
    let mut b = B::new(input, opts, Options::default())?;
    b.run()?;
    let mut d = b.doc;
    update_selectedcontent(&mut d);
    Ok(d)
}

/// Customizable select: fill each select's first `selectedcontent` with a clone of the selected
/// option's children (last option with `selected`, else the first option). Deviation: applied
/// once after parsing instead of on every relevant mutation.
pub fn update_selectedcontent(d: &mut Document) {
    let r = d.root;
    let selects: Vec<NodeId> = d
        .descendants(r)
        .into_iter()
        .filter(|n| d.ns(*n) == Some(Ns::Html) && d.name(*n) == Some("select"))
        .collect();
    for s in selects {
        let desc = d.descendants(s);
        let Some(sc) = desc
            .iter()
            .copied()
            .find(|n| d.ns(*n) == Some(Ns::Html) && d.name(*n) == Some("selectedcontent"))
        else {
            continue;
        };
        let options: Vec<NodeId> = desc
            .iter()
            .copied()
            .filter(|n| d.ns(*n) == Some(Ns::Html) && d.name(*n) == Some("option"))
            .collect();
        let chosen = options
            .iter()
            .rev()
            .find(|o| d.attr(**o, "selected").is_some())
            .or(options.first())
            .copied();
        let Some(opt) = chosen else { continue };
        for c in d.node(sc).unwrap().children.clone() {
            d.detach(c);
        }
        for c in d.node(opt).unwrap().children.clone() {
            let cc = deep_clone(d, c);
            d.append(sc, cc);
        }
    }
}

fn deep_clone(d: &mut Document, id: NodeId) -> NodeId {
    let n = d.new_node(d.node(id).unwrap().data.clone());
    for c in d.node(id).unwrap().children.clone() {
        let cc = deep_clone(d, c);
        d.append(n, cc);
    }
    n
}

/// HTML fragment parsing algorithm (13.4) for a context element `(ns, name)`. Returns a
/// document whose root `html` element holds the fragment's children.
pub fn parse_fragment(
    context_ns: Ns,
    context_name: &str,
    input: &str,
    opts: ParseOptions,
) -> Result<(Document, NodeId), ParseError> {
    let initial = if context_ns == Ns::Html {
        match context_name {
            "title" | "textarea" => Some(State::Rcdata),
            "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(State::Rawtext),
            "script" => Some(State::ScriptData),
            "noscript" if opts.scripting => Some(State::Rawtext),
            "plaintext" => Some(State::Plaintext),
            _ => None,
        }
    } else {
        None
    };
    let mut b = B::new(
        input,
        opts,
        Options {
            initial,
            ..Options::default()
        },
    )?;
    let ctx = b.doc.new_node(NodeData::Element {
        name: context_name.to_string(),
        attrs: vec![],
        ns: context_ns,
    });
    let root = b.doc.new_node(NodeData::Element {
        name: "html".into(),
        attrs: vec![],
        ns: Ns::Html,
    });
    let r = b.doc.root;
    b.doc.append(r, root);
    b.open.push(root);
    b.context = Some(ctx);
    if context_ns == Ns::Html && context_name == "template" {
        b.tmodes.push(Mode::InTemplate);
    }
    b.reset_mode();
    b.run()?;
    Ok((b.doc, root))
}

impl B {
    fn new(input: &str, opts: ParseOptions, topts: Options) -> R<Self> {
        let tok = Tokenizer::new(input, opts.limits, &topts).map_err(conv)?;
        Ok(B {
            doc: Document::new(),
            tok,
            mode: Mode::Initial,
            orig: Mode::Initial,
            tmodes: vec![],
            open: vec![],
            afe: vec![],
            head: None,
            form: None,
            frameset_ok: true,
            foster: false,
            pending: vec![],
            context: None,
            scripting: opts.scripting,
            skip_lf: false,
            stopped: false,
        })
    }

    fn run(&mut self) -> R<()> {
        while !self.stopped {
            self.tok.cdata_allowed = self
                .adjusted_current()
                .is_some_and(|n| self.ns(n) != Ns::Html);
            let t = self.tok.next_token().map_err(conv)?;
            let toks: Vec<Tk> = match t {
                None => vec![Tk::Eof],
                Some(Token::Text(s)) => {
                    let mut s = s.as_str();
                    if self.skip_lf {
                        s = s.strip_prefix('\n').unwrap_or(s);
                    }
                    s.chars().map(Tk::Char).collect()
                }
                Some(Token::StartTag {
                    name,
                    attrs,
                    self_closing,
                }) => vec![Tk::Start {
                    name,
                    attrs,
                    self_closing,
                }],
                Some(Token::EndTag(n)) => vec![Tk::End(n)],
                Some(Token::Comment(c)) => vec![Tk::Comment(c)],
                Some(Token::ProcessingInstruction { target, data }) => vec![Tk::Pi(target, data)],
                Some(Token::Doctype {
                    name,
                    public_id,
                    system_id,
                    force_quirks,
                }) => {
                    if self.mode == Mode::Initial {
                        self.doc.mode = doctype_mode(
                            name.as_deref(),
                            public_id.as_deref(),
                            system_id.as_deref(),
                            force_quirks,
                        );
                        let d = self.doc.new_node(NodeData::Doctype {
                            name: name.unwrap_or_default(),
                            public_id: public_id.unwrap_or_default(),
                            system_id: system_id.unwrap_or_default(),
                        });
                        let r = self.doc.root;
                        self.doc.append(r, d);
                        self.mode = Mode::BeforeHtml;
                        continue;
                    }
                    vec![Tk::Doctype]
                }
            };
            self.skip_lf = false;
            for t in toks {
                if self.stopped {
                    break;
                }
                self.dispatch(&t)?;
            }
        }
        Ok(())
    }

    // ----- node helpers -----
    fn name(&self, n: NodeId) -> &str {
        self.doc.name(n).unwrap_or("")
    }
    fn ns(&self, n: NodeId) -> Ns {
        self.doc.ns(n).unwrap_or(Ns::Html)
    }
    fn is_html(&self, n: NodeId, name: &str) -> bool {
        self.ns(n) == Ns::Html && self.name(n) == name
    }
    fn is_html_in(&self, n: NodeId, names: &[&str]) -> bool {
        self.ns(n) == Ns::Html && names.contains(&self.name(n))
    }
    fn attr(&self, n: NodeId, k: &str) -> Option<&str> {
        self.doc.attr(n, k)
    }
    fn current(&self) -> Option<NodeId> {
        self.open.last().copied()
    }
    fn cur(&self) -> NodeId {
        *self
            .open
            .last()
            .expect("stack of open elements is non-empty here")
    }
    fn adjusted_current(&self) -> Option<NodeId> {
        if self.open.len() == 1 {
            if let Some(c) = self.context {
                return Some(c);
            }
        }
        self.current()
    }
    fn is_special(&self, n: NodeId) -> bool {
        match self.ns(n) {
            Ns::Html => SPECIAL_HTML.contains(&self.name(n)),
            Ns::MathMl => matches!(
                self.name(n),
                "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"
            ),
            Ns::Svg => matches!(self.name(n), "foreignObject" | "desc" | "title"),
            Ns::Other => false,
        }
    }
    fn mathml_text_ip(&self, n: NodeId) -> bool {
        self.ns(n) == Ns::MathMl && matches!(self.name(n), "mi" | "mo" | "mn" | "ms" | "mtext")
    }
    fn html_ip(&self, n: NodeId) -> bool {
        match self.ns(n) {
            Ns::MathMl => {
                self.name(n) == "annotation-xml"
                    && self.attr(n, "encoding").is_some_and(|e| {
                        e.eq_ignore_ascii_case("text/html")
                            || e.eq_ignore_ascii_case("application/xhtml+xml")
                    })
            }
            Ns::Svg => matches!(self.name(n), "foreignObject" | "desc" | "title"),
            Ns::Html | Ns::Other => false,
        }
    }
    fn template_content(&mut self, t: NodeId) -> NodeId {
        if let Some(c) = self.doc.node(t).and_then(|n| n.children.first().copied()) {
            if self.doc.node(c).unwrap().data == NodeData::DocumentFragment {
                return c;
            }
        }
        let c = self.doc.new_node(NodeData::DocumentFragment);
        self.doc.append(t, c);
        c
    }

    fn in_scope_by(&self, is_target: impl Fn(&B, NodeId) -> bool, scope: Scope) -> bool {
        for &n in self.open.iter().rev() {
            if is_target(self, n) {
                return true;
            }
            let barrier = match scope {
                Scope::Table => self.is_html_in(n, &["html", "table", "template"]),
                _ => {
                    let base = match self.ns(n) {
                        Ns::Html => matches!(
                            self.name(n),
                            "applet"
                                | "caption"
                                | "html"
                                | "table"
                                | "td"
                                | "th"
                                | "marquee"
                                | "object"
                                | "select"
                                | "template"
                        ),
                        Ns::MathMl => matches!(
                            self.name(n),
                            "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"
                        ),
                        Ns::Svg => matches!(self.name(n), "foreignObject" | "desc" | "title"),
                        Ns::Other => false,
                    };
                    base || (scope == Scope::ListItem && self.is_html_in(n, &["ol", "ul"]))
                        || (scope == Scope::Button && self.is_html(n, "button"))
                }
            };
            if barrier {
                return false;
            }
        }
        false
    }
    fn in_scope(&self, name: &str) -> bool {
        self.in_scope_by(|b, n| b.is_html(n, name), Scope::Default)
    }
    fn in_scope_kind(&self, name: &str, s: Scope) -> bool {
        self.in_scope_by(|b, n| b.is_html(n, name), s)
    }
    fn node_in_scope(&self, target: NodeId) -> bool {
        self.in_scope_by(|_, n| n == target, Scope::Default)
    }

    fn pop(&mut self) {
        self.open.pop();
    }
    fn pop_until(&mut self, names: &[&str]) {
        while let Some(n) = self.open.pop() {
            if self.is_html_in(n, names) {
                break;
            }
        }
    }
    fn pop_until_node(&mut self, target: NodeId) {
        while let Some(n) = self.open.pop() {
            if n == target {
                break;
            }
        }
    }
    fn remove_from_stack(&mut self, n: NodeId) {
        if let Some(i) = self.open.iter().rposition(|x| *x == n) {
            self.open.remove(i);
        }
    }
    fn gen_implied(&mut self, except: &str) {
        while let Some(c) = self.current() {
            if self.is_html_in(c, IMPLIED) && !self.is_html(c, except) {
                self.pop();
            } else {
                break;
            }
        }
    }
    fn gen_implied_thorough(&mut self) {
        while let Some(c) = self.current() {
            if self.is_html_in(c, IMPLIED_THOROUGH) {
                self.pop();
            } else {
                break;
            }
        }
    }
    fn close_p(&mut self) {
        self.gen_implied("p");
        self.pop_until(&["p"]);
    }
    fn close_p_in_button_scope(&mut self) {
        if self.in_scope_kind("p", Scope::Button) {
            self.close_p();
        }
    }
    fn has_template(&self) -> bool {
        self.open.iter().any(|n| self.is_html(*n, "template"))
    }
    /// "Parsing template contents": a template on the stack or a template fragment context.
    fn in_template_contents(&self) -> bool {
        self.has_template() || self.context.is_some_and(|c| self.is_html(c, "template"))
    }

    // ----- insertion -----
    /// Appropriate place for inserting a node: (parent, insert-before).
    fn place(&mut self, override_target: Option<NodeId>) -> (NodeId, Option<NodeId>) {
        let mut target = override_target.unwrap_or_else(|| self.cur());
        let mut reference = None;
        if self.foster && self.is_html_in(target, &["table", "tbody", "tfoot", "thead", "tr"]) {
            let last_tt = self
                .open
                .iter()
                .rposition(|n| self.is_html_in(*n, &["template", "table"]));
            match last_tt {
                None => return (self.open[0], None),
                Some(i) => {
                    let lt = self.open[i];
                    if self.is_html(lt, "template") {
                        target = lt;
                    } else if let Some(p) = self.doc.node(lt).and_then(|n| n.parent) {
                        target = p;
                        reference = Some(lt);
                    } else {
                        target = self.open[i - 1];
                    }
                }
            }
        }
        if self.is_html(target, "template") {
            return (self.template_content(target), None);
        }
        (target, reference)
    }

    fn insert_at(&mut self, (parent, before): (NodeId, Option<NodeId>), node: NodeId) {
        if matches!(
            self.doc.node(parent).map(|n| &n.data),
            Some(NodeData::Document)
        ) && self
            .doc
            .node(parent)
            .unwrap()
            .children
            .iter()
            .any(|c| self.doc.name(*c).is_some())
            && self.doc.name(node).is_some()
        {
            return;
        }
        let _ = self.doc.insert_before(parent, node, before);
    }

    fn create(&mut self, name: &str, ns: Ns, attrs: Vec<(String, String)>) -> NodeId {
        self.doc.new_node(NodeData::Element {
            name: name.to_string(),
            attrs,
            ns,
        })
    }

    fn insert_foreign(&mut self, name: &str, ns: Ns, attrs: Vec<(String, String)>) -> R<NodeId> {
        if self.open.len() >= MAX_DEPTH {
            return Err(ParseError::LimitExceeded("tree depth"));
        }
        let loc = self.place(None);
        let e = self.create(name, ns, attrs);
        self.insert_at(loc, e);
        self.open.push(e);
        Ok(e)
    }
    fn insert_html(&mut self, name: &str, attrs: Vec<(String, String)>) -> R<NodeId> {
        self.insert_foreign(name, Ns::Html, attrs)
    }
    fn insert_void(&mut self, name: &str, attrs: Vec<(String, String)>) -> R<()> {
        self.insert_html(name, attrs)?;
        self.pop();
        Ok(())
    }

    fn insert_char(&mut self, c: char) {
        let (parent, before) = self.place(None);
        if matches!(
            self.doc.node(parent).map(|n| &n.data),
            Some(NodeData::Document)
        ) {
            return;
        }
        let prev = match before {
            Some(b) => {
                let kids = &self.doc.node(parent).unwrap().children;
                let i = kids.iter().position(|k| *k == b).unwrap();
                if i > 0 {
                    Some(kids[i - 1])
                } else {
                    None
                }
            }
            None => self.doc.node(parent).unwrap().children.last().copied(),
        };
        if let Some(p) = prev {
            if let Some(n) = self.doc.node_mut(p) {
                if let NodeData::Text(t) = &mut n.data {
                    t.push(c);
                    return;
                }
            }
        }
        let t = self.doc.new_node(NodeData::Text(c.to_string()));
        let _ = self.doc.insert_before(parent, t, before);
    }

    fn insert_comment_like(&mut self, t: &Tk, at: Option<(NodeId, Option<NodeId>)>) {
        let loc = at.unwrap_or_else(|| self.place(None));
        let data = match t {
            Tk::Comment(c) => NodeData::Comment(c.clone()),
            Tk::Pi(a, b) => NodeData::ProcessingInstruction {
                target: a.clone(),
                data: b.clone(),
            },
            _ => unreachable!(),
        };
        let n = self.doc.new_node(data);
        let _ = self.doc.insert_before(loc.0, n, loc.1);
    }

    fn merge_attrs(&mut self, n: NodeId, attrs: &[(String, String)]) {
        for (k, v) in attrs {
            if self.doc.attr(n, k).is_none() {
                self.doc.set_attr(n, k, v);
            }
        }
    }

    // ----- active formatting elements -----
    fn afe_index(&self, n: NodeId) -> Option<usize> {
        self.afe
            .iter()
            .position(|f| matches!(f, Fmt::El { node, .. } if *node == n))
    }
    fn push_afe(&mut self, node: NodeId, name: &str, attrs: Vec<(String, String)>) {
        let mut sorted = attrs.clone();
        sorted.sort();
        let mut same = vec![];
        for (i, f) in self.afe.iter().enumerate().rev() {
            match f {
                Fmt::Marker => break,
                Fmt::El {
                    name: n, attrs: a, ..
                } => {
                    let mut b = a.clone();
                    b.sort();
                    if n == name && b == sorted {
                        same.push(i);
                    }
                }
            }
        }
        if same.len() >= 3 {
            self.afe.remove(*same.last().unwrap());
        }
        self.afe.push(Fmt::El {
            node,
            name: name.into(),
            attrs,
        });
    }
    fn clear_afe_to_marker(&mut self) {
        while let Some(f) = self.afe.pop() {
            if matches!(f, Fmt::Marker) {
                break;
            }
        }
    }
    fn reconstruct(&mut self) -> R<()> {
        let open_or_marker = |b: &B, f: &Fmt| match f {
            Fmt::Marker => true,
            Fmt::El { node, .. } => b.open.contains(node),
        };
        let Some(last) = self.afe.last() else {
            return Ok(());
        };
        if open_or_marker(self, last) {
            return Ok(());
        }
        let mut i = self.afe.len() - 1;
        while i > 0 && !open_or_marker(self, &self.afe[i - 1]) {
            i -= 1;
        }
        for k in i..self.afe.len() {
            let Fmt::El { name, attrs, .. } = self.afe[k].clone() else {
                continue;
            };
            let n = self.insert_html(&name, attrs.clone())?;
            self.afe[k] = Fmt::El {
                node: n,
                name,
                attrs,
            };
        }
        Ok(())
    }

    /// Adoption agency algorithm. Returns true if "any other end tag" handling is required.
    fn adoption(&mut self, subject: &str) -> R<bool> {
        let cur = self.cur();
        if self.is_html(cur, subject) && self.afe_index(cur).is_none() {
            self.pop();
            return Ok(false);
        }
        for _ in 0..8 {
            let mut fi = None;
            for (i, f) in self.afe.iter().enumerate().rev() {
                match f {
                    Fmt::Marker => break,
                    Fmt::El { name, .. } if name == subject => {
                        fi = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(fi) = fi else { return Ok(true) };
            let Fmt::El { node: fe, .. } = self.afe[fi].clone() else {
                unreachable!()
            };
            let Some(fe_pos) = self.open.iter().position(|n| *n == fe) else {
                self.afe.remove(fi);
                return Ok(false);
            };
            if !self.node_in_scope(fe) {
                return Ok(false);
            }
            let fb_pos = (fe_pos + 1..self.open.len()).find(|i| self.is_special(self.open[*i]));
            let Some(fb_pos) = fb_pos else {
                self.pop_until_node(fe);
                self.afe.remove(fi);
                return Ok(false);
            };
            let fb = self.open[fb_pos];
            let common = self.open[fe_pos - 1];
            // Bookmark: None = at formattingElement's position; Some(n) = immediately after n.
            let mut bookmark: Option<NodeId> = None;
            let mut node_pos = fb_pos;
            let mut last = fb;
            let mut inner = 0;
            loop {
                inner += 1;
                node_pos -= 1;
                let node = self.open[node_pos];
                if node == fe {
                    break;
                }
                if inner > 3 {
                    if let Some(i) = self.afe_index(node) {
                        self.afe.remove(i);
                    }
                }
                let Some(ai) = self.afe_index(node) else {
                    self.open.remove(node_pos);
                    continue;
                };
                let Fmt::El { name, attrs, .. } = self.afe[ai].clone() else {
                    unreachable!()
                };
                let ne = self.create(&name, Ns::Html, attrs.clone());
                self.afe[ai] = Fmt::El {
                    node: ne,
                    name,
                    attrs,
                };
                self.open[node_pos] = ne;
                if last == fb {
                    bookmark = Some(ne);
                }
                self.doc.detach(last);
                self.doc.append(ne, last);
                last = ne;
            }
            self.doc.detach(last);
            let loc = self.place(Some(common));
            self.insert_at(loc, last);
            let Fmt::El { name, attrs, .. } = self.afe[self.afe_index(fe).unwrap()].clone() else {
                unreachable!()
            };
            let ne = self.create(&name, Ns::Html, attrs.clone());
            for c in self.doc.node(fb).unwrap().children.clone() {
                self.doc.detach(c);
                self.doc.append(ne, c);
            }
            self.doc.append(fb, ne);
            let entry = Fmt::El {
                node: ne,
                name,
                attrs,
            };
            match bookmark {
                None => {
                    let i = self.afe_index(fe).unwrap();
                    self.afe[i] = entry;
                }
                Some(after) => {
                    let i = self.afe_index(after).unwrap();
                    self.afe.insert(i + 1, entry);
                    let j = self.afe_index(fe).unwrap();
                    self.afe.remove(j);
                }
            }
            self.remove_from_stack(fe);
            let p = self.open.iter().position(|n| *n == fb).unwrap();
            self.open.insert(p + 1, ne);
        }
        Ok(false)
    }

    fn reset_mode(&mut self) {
        for i in (0..self.open.len()).rev() {
            let last = i == 0;
            let mut node = self.open[i];
            if last {
                if let Some(c) = self.context {
                    node = c;
                }
            }
            if self.ns(node) != Ns::Html {
                if last {
                    self.mode = Mode::InBody;
                    return;
                }
                continue;
            }
            let m = match self.name(node) {
                "td" | "th" if !last => Some(Mode::InCell),
                "tr" => Some(Mode::InRow),
                "tbody" | "thead" | "tfoot" => Some(Mode::InTableBody),
                "caption" => Some(Mode::InCaption),
                "colgroup" => Some(Mode::InColumnGroup),
                "table" => Some(Mode::InTable),
                "template" => Some(*self.tmodes.last().unwrap_or(&Mode::InTemplate)),
                "head" if !last => Some(Mode::InHead),
                "body" => Some(Mode::InBody),
                "frameset" => Some(Mode::InFrameset),
                "html" => Some(if self.head.is_none() {
                    Mode::BeforeHead
                } else {
                    Mode::AfterHead
                }),
                _ => None,
            };
            if let Some(m) = m {
                self.mode = m;
                return;
            }
            if last {
                self.mode = Mode::InBody;
                return;
            }
        }
    }

    fn generic_text(&mut self, name: &str, attrs: Vec<(String, String)>, state: State) -> R<()> {
        self.insert_html(name, attrs)?;
        self.tok.set_state(state);
        self.orig = self.mode;
        self.mode = Mode::Text;
        Ok(())
    }

    // ----- dispatcher -----
    fn dispatch(&mut self, t: &Tk) -> R<()> {
        loop {
            let html = match self.adjusted_current() {
                None => true,
                Some(n) => {
                    self.ns(n) == Ns::Html
                        || (self.mathml_text_ip(n)
                            && matches!(t, Tk::Start { name, .. } if name != "mglyph" && name != "malignmark"))
                        || (self.mathml_text_ip(n) && matches!(t, Tk::Char(_)))
                        || (self.ns(n) == Ns::MathMl
                            && self.name(n) == "annotation-xml"
                            && matches!(t, Tk::Start { name, .. } if name == "svg"))
                        || (self.html_ip(n) && matches!(t, Tk::Start { .. } | Tk::Char(_)))
                        || *t == Tk::Eof
                }
            };
            let s = if html {
                self.step(self.mode, t)?
            } else {
                self.foreign(t)?
            };
            match s {
                Done => return Ok(()),
                Reprocess => continue,
                ReprocessHtml => {
                    let mut s = self.step(self.mode, t)?;
                    while s == Reprocess {
                        s = self.step(self.mode, t)?;
                    }
                    if s == Done {
                        return Ok(());
                    }
                }
            }
        }
    }

    fn step(&mut self, m: Mode, t: &Tk) -> R<Step> {
        match m {
            Mode::Initial => self.initial(t),
            Mode::BeforeHtml => self.before_html(t),
            Mode::BeforeHead => self.before_head(t),
            Mode::InHead => self.in_head(t),
            Mode::InHeadNoscript => self.in_head_noscript(t),
            Mode::AfterHead => self.after_head(t),
            Mode::InBody => self.in_body(t),
            Mode::Text => self.text(t),
            Mode::InTable => self.in_table(t),
            Mode::InTableText => self.in_table_text(t),
            Mode::InCaption => self.in_caption(t),
            Mode::InColumnGroup => self.in_column_group(t),
            Mode::InTableBody => self.in_table_body(t),
            Mode::InRow => self.in_row(t),
            Mode::InCell => self.in_cell(t),
            Mode::InTemplate => self.in_template(t),
            Mode::AfterBody => self.after_body(t),
            Mode::InFrameset => self.in_frameset(t),
            Mode::AfterFrameset => self.after_frameset(t),
            Mode::AfterAfterBody => self.after_after_body(t),
            Mode::AfterAfterFrameset => self.after_after_frameset(t),
        }
    }

    fn initial(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => Ok(Done),
            Tk::Comment(_) | Tk::Pi(..) => {
                let r = self.doc.root;
                self.insert_comment_like(t, Some((r, None)));
                Ok(Done)
            }
            _ => {
                self.doc.mode = crate::QuirksMode::Quirks;
                self.mode = Mode::BeforeHtml;
                Ok(Reprocess)
            }
        }
    }

    fn before_html(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Doctype => Ok(Done),
            Tk::Comment(_) | Tk::Pi(..) => {
                let r = self.doc.root;
                self.insert_comment_like(t, Some((r, None)));
                Ok(Done)
            }
            Tk::Char(c) if is_ws(*c) => Ok(Done),
            Tk::Start { name, attrs, .. } if name == "html" => {
                let e = self.create("html", Ns::Html, attrs.clone());
                let r = self.doc.root;
                self.doc.append(r, e);
                self.open.push(e);
                self.mode = Mode::BeforeHead;
                Ok(Done)
            }
            Tk::End(n) if !matches!(n.as_str(), "head" | "body" | "html" | "br") => Ok(Done),
            _ => {
                let e = self.create("html", Ns::Html, vec![]);
                let r = self.doc.root;
                self.doc.append(r, e);
                self.open.push(e);
                self.mode = Mode::BeforeHead;
                Ok(Reprocess)
            }
        }
    }

    fn before_head(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => Ok(Done),
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Start { name, attrs, .. } if name == "head" => {
                self.head = Some(self.insert_html("head", attrs.clone())?);
                self.mode = Mode::InHead;
                Ok(Done)
            }
            Tk::End(n) if !matches!(n.as_str(), "head" | "body" | "html" | "br") => Ok(Done),
            _ => {
                self.head = Some(self.insert_html("head", vec![])?);
                self.mode = Mode::InHead;
                Ok(Reprocess)
            }
        }
    }

    fn in_head(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Start { name, attrs, .. }
                if matches!(
                    name.as_str(),
                    "base" | "basefont" | "bgsound" | "link" | "meta"
                ) =>
            {
                self.insert_void(name, attrs.clone())?;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "title" => {
                self.generic_text(name, attrs.clone(), State::Rcdata)?;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. }
                if (name == "noscript" && self.scripting)
                    || name == "noframes"
                    || name == "style" =>
            {
                self.generic_text(name, attrs.clone(), State::Rawtext)?;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "noscript" => {
                self.insert_html(name, attrs.clone())?;
                self.mode = Mode::InHeadNoscript;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "script" => {
                self.generic_text(name, attrs.clone(), State::ScriptData)?;
                Ok(Done)
            }
            Tk::End(n) if n == "head" => {
                self.pop();
                self.mode = Mode::AfterHead;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "template" => {
                self.afe.push(Fmt::Marker);
                self.frameset_ok = false;
                self.mode = Mode::InTemplate;
                self.tmodes.push(Mode::InTemplate);
                // Declarative shadow roots and `for` patching are not implemented: a plain template.
                let loc = self.place(None);
                let e = self.create(name, Ns::Html, attrs.clone());
                self.open.push(e);
                self.insert_at(loc, e);
                self.template_content(e);
                Ok(Done)
            }
            Tk::End(n) if n == "template" => {
                if !self.has_template() {
                    return Ok(Done);
                }
                self.gen_implied_thorough();
                self.pop_until(&["template"]);
                self.clear_afe_to_marker();
                self.tmodes.pop();
                self.reset_mode();
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "head" => Ok(Done),
            Tk::End(n) if !matches!(n.as_str(), "body" | "html" | "br") => Ok(Done),
            _ => {
                self.pop();
                self.mode = Mode::AfterHead;
                Ok(Reprocess)
            }
        }
    }

    fn in_head_noscript(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::End(n) if n == "noscript" => {
                self.pop();
                self.mode = Mode::InHead;
                Ok(Done)
            }
            Tk::Char(c) if is_ws(*c) => self.in_head(t),
            Tk::Comment(_) | Tk::Pi(..) => self.in_head(t),
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style"
                ) =>
            {
                self.in_head(t)
            }
            Tk::Start { name, .. } if name == "head" || name == "noscript" => Ok(Done),
            Tk::End(n) if n != "br" => Ok(Done),
            _ => {
                self.pop();
                self.mode = Mode::InHead;
                Ok(Reprocess)
            }
        }
    }

    fn after_head(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Start { name, attrs, .. } if name == "body" => {
                self.insert_html(name, attrs.clone())?;
                self.frameset_ok = false;
                self.mode = Mode::InBody;
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "frameset" => {
                self.insert_html(name, attrs.clone())?;
                self.mode = Mode::InFrameset;
                Ok(Done)
            }
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "base"
                        | "basefont"
                        | "bgsound"
                        | "link"
                        | "meta"
                        | "noframes"
                        | "script"
                        | "style"
                        | "template"
                        | "title"
                ) =>
            {
                let h = self.head.expect("head pointer set before after head");
                self.open.push(h);
                let r = self.in_head(t)?;
                self.remove_from_stack(h);
                Ok(r)
            }
            Tk::End(n) if n == "template" => self.in_head(t),
            Tk::Start { name, .. } if name == "head" => Ok(Done),
            Tk::End(n) if !matches!(n.as_str(), "body" | "html" | "br") => Ok(Done),
            _ => {
                self.insert_html("body", vec![])?;
                self.frameset_ok = true;
                self.mode = Mode::InBody;
                Ok(Reprocess)
            }
        }
    }

    fn in_body(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char('\0') => Ok(Done),
            Tk::Char(c) => {
                self.reconstruct()?;
                self.insert_char(*c);
                if !is_ws(*c) {
                    self.frameset_ok = false;
                }
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Eof => {
                if !self.tmodes.is_empty() {
                    return self.in_template(t);
                }
                self.stopped = true;
                Ok(Done)
            }
            Tk::Start {
                name,
                attrs,
                self_closing,
            } => self.body_start(name, attrs, *self_closing, t),
            Tk::End(name) => self.body_end(name, t),
        }
    }

    fn body_start(&mut self, name: &str, attrs: &[(String, String)], _sc: bool, t: &Tk) -> R<Step> {
        let a = attrs.to_vec();
        match name {
            "html" => {
                if !self.has_template() {
                    let h = self.open[0];
                    self.merge_attrs(h, attrs);
                }
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style"
            | "template" | "title" => return self.in_head(t),
            "body" => {
                if self.open.len() > 1 && self.is_html(self.open[1], "body") && !self.has_template()
                {
                    self.frameset_ok = false;
                    let b = self.open[1];
                    self.merge_attrs(b, attrs);
                }
            }
            "frameset" => {
                if self.open.len() > 1 && self.is_html(self.open[1], "body") && self.frameset_ok {
                    let b = self.open[1];
                    self.doc.detach(b);
                    self.open.truncate(1);
                    self.insert_html(name, a)?;
                    self.mode = Mode::InFrameset;
                }
            }
            "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog"
            | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "header"
            | "hgroup" | "main" | "menu" | "nav" | "ol" | "p" | "search" | "section"
            | "summary" | "ul" => {
                self.close_p_in_button_scope();
                self.insert_html(name, a)?;
            }
            n if HEADINGS.contains(&n) => {
                self.close_p_in_button_scope();
                if self.current().is_some_and(|c| self.is_html_in(c, HEADINGS)) {
                    self.pop();
                }
                self.insert_html(name, a)?;
            }
            "pre" | "listing" => {
                self.close_p_in_button_scope();
                self.insert_html(name, a)?;
                self.skip_lf = true;
                self.frameset_ok = false;
            }
            "form" => {
                if self.form.is_some() && !self.in_template_contents() {
                    return Ok(Done);
                }
                self.close_p_in_button_scope();
                let f = self.insert_html(name, a)?;
                if !self.in_template_contents() {
                    self.form = Some(f);
                }
            }
            "li" | "dd" | "dt" => {
                self.frameset_ok = false;
                for i in (0..self.open.len()).rev() {
                    let node = self.open[i];
                    let target = if name == "li" {
                        self.is_html(node, "li")
                    } else {
                        self.is_html_in(node, &["dd", "dt"])
                    };
                    if target {
                        let nn = self.name(node).to_string();
                        self.gen_implied(&nn);
                        self.pop_until(&[nn.as_str()]);
                        break;
                    }
                    if self.is_special(node) && !self.is_html_in(node, &["address", "div", "p"]) {
                        break;
                    }
                }
                self.close_p_in_button_scope();
                self.insert_html(name, a)?;
            }
            "plaintext" => {
                self.close_p_in_button_scope();
                self.insert_html(name, a)?;
                self.tok.set_state(State::Plaintext);
            }
            "button" => {
                if self.in_scope("button") {
                    self.gen_implied("");
                    self.pop_until(&["button"]);
                }
                self.reconstruct()?;
                self.insert_html(name, a)?;
                self.frameset_ok = false;
            }
            "a" => {
                let mut existing = None;
                for f in self.afe.iter().rev() {
                    match f {
                        Fmt::Marker => break,
                        Fmt::El { node, name, .. } if name == "a" => {
                            existing = Some(*node);
                            break;
                        }
                        _ => {}
                    }
                }
                if let Some(ex) = existing {
                    if self.adoption("a")? {
                        self.any_other_end("a");
                    }
                    if let Some(i) = self.afe_index(ex) {
                        self.afe.remove(i);
                    }
                    self.remove_from_stack(ex);
                }
                self.reconstruct()?;
                let e = self.insert_html(name, a.clone())?;
                self.push_afe(e, name, a);
            }
            "b" | "big" | "code" | "em" | "font" | "i" | "s" | "small" | "strike" | "strong"
            | "tt" | "u" => {
                self.reconstruct()?;
                let e = self.insert_html(name, a.clone())?;
                self.push_afe(e, name, a);
            }
            "nobr" => {
                self.reconstruct()?;
                if self.in_scope("nobr") {
                    if self.adoption("nobr")? {
                        self.any_other_end("nobr");
                    }
                    self.reconstruct()?;
                }
                let e = self.insert_html(name, a.clone())?;
                self.push_afe(e, name, a);
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct()?;
                self.insert_html(name, a)?;
                self.afe.push(Fmt::Marker);
                self.frameset_ok = false;
            }
            "table" => {
                if self.doc.mode != crate::QuirksMode::Quirks {
                    self.close_p_in_button_scope();
                }
                self.insert_html(name, a)?;
                self.frameset_ok = false;
                self.mode = Mode::InTable;
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.reconstruct()?;
                self.insert_void(name, a)?;
                self.frameset_ok = false;
            }
            "input" => {
                if self.context.is_some_and(|c| self.is_html(c, "select")) {
                    return Ok(Done);
                }
                if self.in_scope("select") {
                    self.pop_until(&["select"]);
                }
                self.reconstruct()?;
                let hidden = attrs
                    .iter()
                    .any(|(k, v)| k == "type" && v.eq_ignore_ascii_case("hidden"));
                self.insert_void(name, a)?;
                if !hidden {
                    self.frameset_ok = false;
                }
            }
            "param" | "source" | "track" => self.insert_void(name, a)?,
            "hr" => {
                self.close_p_in_button_scope();
                if self.in_scope("select") {
                    self.gen_implied("");
                }
                self.insert_void(name, a)?;
                self.frameset_ok = false;
            }
            "image" => {
                return self.body_start(
                    "img",
                    attrs,
                    _sc,
                    &Tk::Start {
                        name: "img".into(),
                        attrs: a,
                        self_closing: _sc,
                    },
                );
            }
            "textarea" => {
                self.insert_html(name, a)?;
                self.skip_lf = true;
                self.tok.set_state(State::Rcdata);
                self.orig = self.mode;
                self.frameset_ok = false;
                self.mode = Mode::Text;
            }
            "xmp" => {
                self.close_p_in_button_scope();
                self.reconstruct()?;
                self.frameset_ok = false;
                self.generic_text(name, a, State::Rawtext)?;
            }
            "iframe" => {
                self.frameset_ok = false;
                self.generic_text(name, a, State::Rawtext)?;
            }
            "noembed" => self.generic_text(name, a, State::Rawtext)?,
            "noscript" if self.scripting => self.generic_text(name, a, State::Rawtext)?,
            "select" => {
                if self.context.is_some_and(|c| self.is_html(c, "select")) {
                    return Ok(Done);
                }
                if self.in_scope("select") {
                    self.pop_until(&["select"]);
                } else {
                    self.reconstruct()?;
                    self.insert_html(name, a)?;
                    self.frameset_ok = false;
                }
            }
            "option" => {
                if self.in_scope("select") {
                    self.gen_implied("optgroup");
                } else if self.current().is_some_and(|c| self.is_html(c, "option")) {
                    self.pop();
                }
                self.reconstruct()?;
                self.insert_html(name, a)?;
            }
            "optgroup" => {
                if self.in_scope("select") {
                    self.gen_implied("");
                } else if self.current().is_some_and(|c| self.is_html(c, "option")) {
                    self.pop();
                }
                self.reconstruct()?;
                self.insert_html(name, a)?;
            }
            "rb" | "rtc" => {
                if self.in_scope("ruby") {
                    self.gen_implied("");
                }
                self.insert_html(name, a)?;
            }
            "rp" | "rt" => {
                if self.in_scope("ruby") {
                    self.gen_implied("rtc");
                }
                self.insert_html(name, a)?;
            }
            "math" | "svg" => {
                self.reconstruct()?;
                let ns = if name == "math" { Ns::MathMl } else { Ns::Svg };
                let attrs = adjust_attrs(a, ns);
                self.insert_foreign(name, ns, attrs)?;
                if _sc {
                    self.pop();
                }
            }
            "caption" | "col" | "colgroup" | "frame" | "head" | "tbody" | "td" | "tfoot" | "th"
            | "thead" | "tr" => {}
            _ => {
                self.reconstruct()?;
                self.insert_html(name, a)?;
            }
        }
        Ok(Done)
    }

    fn any_other_end(&mut self, name: &str) {
        for i in (0..self.open.len()).rev() {
            let node = self.open[i];
            if self.is_html(node, name) {
                self.gen_implied(name);
                self.pop_until_node(node);
                return;
            }
            if self.is_special(node) {
                return;
            }
        }
    }

    fn body_end(&mut self, name: &str, t: &Tk) -> R<Step> {
        match name {
            "template" => return self.in_head(t),
            "body" | "html" => {
                if !self.in_scope("body") {
                    return Ok(Done);
                }
                self.mode = Mode::AfterBody;
                if name == "html" {
                    return Ok(Reprocess);
                }
            }
            "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details"
            | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer"
            | "header" | "hgroup" | "listing" | "main" | "menu" | "nav" | "ol" | "pre"
            | "search" | "section" | "select" | "summary" | "ul" => {
                if self.in_scope(name) {
                    self.gen_implied("");
                    self.pop_until(&[name]);
                }
            }
            "form" => {
                if !self.in_template_contents() {
                    let node = self.form.take();
                    let Some(node) = node.filter(|n| self.node_in_scope(*n)) else {
                        return Ok(Done);
                    };
                    self.gen_implied("");
                    self.remove_from_stack(node);
                } else if self.in_scope("form") {
                    self.gen_implied("");
                    self.pop_until(&["form"]);
                }
            }
            "p" => {
                if !self.in_scope_kind("p", Scope::Button) {
                    self.insert_html("p", vec![])?;
                }
                self.close_p();
            }
            "li" => {
                if self.in_scope_kind("li", Scope::ListItem) {
                    self.gen_implied("li");
                    self.pop_until(&["li"]);
                }
            }
            "dd" | "dt" => {
                if self.in_scope(name) {
                    self.gen_implied(name);
                    self.pop_until(&[name]);
                }
            }
            n if HEADINGS.contains(&n) => {
                if self.in_scope_by(|b, x| b.is_html_in(x, HEADINGS), Scope::Default) {
                    self.gen_implied("");
                    self.pop_until(HEADINGS);
                }
            }
            n if FORMATTING.contains(&n) => {
                if self.adoption(n)? {
                    self.any_other_end(n);
                }
            }
            "applet" | "marquee" | "object" => {
                if self.in_scope(name) {
                    self.gen_implied("");
                    self.pop_until(&[name]);
                    self.clear_afe_to_marker();
                }
            }
            "br" => {
                return self.body_start(
                    "br",
                    &[],
                    false,
                    &Tk::Start {
                        name: "br".into(),
                        attrs: vec![],
                        self_closing: false,
                    },
                )
            }
            _ => self.any_other_end(name),
        }
        Ok(Done)
    }

    fn text(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Eof => {
                self.pop();
                self.mode = self.orig;
                Ok(Reprocess)
            }
            _ => {
                // End tags (script or other): scripts are not executed during parsing.
                self.pop();
                self.mode = self.orig;
                Ok(Done)
            }
        }
    }

    fn clear_to_table_context(&mut self, names: &[&str]) {
        while let Some(c) = self.current() {
            if self.is_html_in(c, names) || self.is_html_in(c, &["template", "html"]) {
                break;
            }
            self.pop();
        }
    }

    fn in_table(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(_)
                if self.current().is_some_and(|c| {
                    self.is_html_in(c, &["table", "tbody", "template", "tfoot", "thead", "tr"])
                }) =>
            {
                self.pending.clear();
                self.orig = self.mode;
                self.mode = Mode::InTableText;
                Ok(Reprocess)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, attrs, .. } => match name.as_str() {
                "caption" => {
                    self.clear_to_table_context(&["table"]);
                    self.afe.push(Fmt::Marker);
                    self.insert_html(name, attrs.clone())?;
                    self.mode = Mode::InCaption;
                    Ok(Done)
                }
                "colgroup" => {
                    self.clear_to_table_context(&["table"]);
                    self.insert_html(name, attrs.clone())?;
                    self.mode = Mode::InColumnGroup;
                    Ok(Done)
                }
                "col" => {
                    self.clear_to_table_context(&["table"]);
                    self.insert_html("colgroup", vec![])?;
                    self.mode = Mode::InColumnGroup;
                    Ok(Reprocess)
                }
                "tbody" | "tfoot" | "thead" => {
                    self.clear_to_table_context(&["table"]);
                    self.insert_html(name, attrs.clone())?;
                    self.mode = Mode::InTableBody;
                    Ok(Done)
                }
                "td" | "th" | "tr" => {
                    self.clear_to_table_context(&["table"]);
                    self.insert_html("tbody", vec![])?;
                    self.mode = Mode::InTableBody;
                    Ok(Reprocess)
                }
                "table" => {
                    if !self.in_scope_kind("table", Scope::Table) {
                        return Ok(Done);
                    }
                    self.pop_until(&["table"]);
                    self.reset_mode();
                    Ok(Reprocess)
                }
                "style" | "script" | "template" => self.in_head(t),
                "input"
                    if attrs
                        .iter()
                        .any(|(k, v)| k == "type" && v.eq_ignore_ascii_case("hidden")) =>
                {
                    self.insert_void(name, attrs.clone())?;
                    Ok(Done)
                }
                "form" => {
                    if self.form.is_some() && !self.in_template_contents() {
                        return Ok(Done);
                    }
                    let f = self.insert_html(name, attrs.clone())?;
                    if !self.in_template_contents() {
                        self.form = Some(f);
                    }
                    self.pop();
                    Ok(Done)
                }
                _ => self.table_anything_else(t),
            },
            Tk::End(name) => match name.as_str() {
                "table" => {
                    if self.in_scope_kind("table", Scope::Table) {
                        self.pop_until(&["table"]);
                        self.reset_mode();
                    }
                    Ok(Done)
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot"
                | "th" | "thead" | "tr" => Ok(Done),
                "template" => self.in_head(t),
                _ => self.table_anything_else(t),
            },
            Tk::Eof => self.in_body(t),
            _ => self.table_anything_else(t),
        }
    }

    fn table_anything_else(&mut self, t: &Tk) -> R<Step> {
        self.foster = true;
        let r = self.in_body(t);
        self.foster = false;
        r
    }

    fn in_table_text(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char('\0') => Ok(Done),
            Tk::Char(c) => {
                self.pending.push(*c);
                Ok(Done)
            }
            _ => {
                let chars = std::mem::take(&mut self.pending);
                if chars.iter().any(|c| !is_ws(*c)) {
                    for c in chars {
                        self.table_anything_else(&Tk::Char(c))?;
                    }
                } else {
                    for c in chars {
                        self.insert_char(c);
                    }
                }
                self.mode = self.orig;
                Ok(Reprocess)
            }
        }
    }

    fn close_caption(&mut self) -> bool {
        if !self.in_scope_kind("caption", Scope::Table) {
            return false;
        }
        self.gen_implied("");
        self.pop_until(&["caption"]);
        self.clear_afe_to_marker();
        self.mode = Mode::InTable;
        true
    }

    fn in_caption(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::End(n) if n == "caption" => {
                self.close_caption();
                Ok(Done)
            }
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                Ok(if self.close_caption() {
                    Reprocess
                } else {
                    Done
                })
            }
            Tk::End(n) if n == "table" => Ok(if self.close_caption() {
                Reprocess
            } else {
                Done
            }),
            Tk::End(n)
                if matches!(
                    n.as_str(),
                    "body"
                        | "col"
                        | "colgroup"
                        | "html"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                Ok(Done)
            }
            _ => self.in_body(t),
        }
    }

    fn in_column_group(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Start { name, attrs, .. } if name == "col" => {
                self.insert_void(name, attrs.clone())?;
                Ok(Done)
            }
            Tk::End(n) if n == "colgroup" => {
                if self.current().is_some_and(|c| self.is_html(c, "colgroup")) {
                    self.pop();
                    self.mode = Mode::InTable;
                }
                Ok(Done)
            }
            Tk::End(n) if n == "col" => Ok(Done),
            Tk::Start { name, .. } if name == "template" => self.in_head(t),
            Tk::End(n) if n == "template" => self.in_head(t),
            Tk::Eof => self.in_body(t),
            _ => {
                if !self.current().is_some_and(|c| self.is_html(c, "colgroup")) {
                    return Ok(Done);
                }
                self.pop();
                self.mode = Mode::InTable;
                Ok(Reprocess)
            }
        }
    }

    fn in_table_body(&mut self, t: &Tk) -> R<Step> {
        let body_ctx = ["tbody", "tfoot", "thead"];
        match t {
            Tk::Start { name, attrs, .. } if name == "tr" => {
                self.clear_to_table_context(&body_ctx);
                self.insert_html(name, attrs.clone())?;
                self.mode = Mode::InRow;
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "th" || name == "td" => {
                self.clear_to_table_context(&body_ctx);
                self.insert_html("tr", vec![])?;
                self.mode = Mode::InRow;
                Ok(Reprocess)
            }
            Tk::End(n) if body_ctx.contains(&n.as_str()) => {
                if !self.in_scope_kind(n, Scope::Table) {
                    return Ok(Done);
                }
                self.clear_to_table_context(&body_ctx);
                self.pop();
                self.mode = Mode::InTable;
                Ok(Done)
            }
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead"
                ) =>
            {
                self.table_body_exit()
            }
            Tk::End(n) if n == "table" => self.table_body_exit(),
            Tk::End(n)
                if matches!(
                    n.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr"
                ) =>
            {
                Ok(Done)
            }
            _ => self.in_table(t),
        }
    }

    fn table_body_exit(&mut self) -> R<Step> {
        if !self.in_scope_by(
            |b, n| b.is_html_in(n, &["tbody", "thead", "tfoot"]),
            Scope::Table,
        ) {
            return Ok(Done);
        }
        self.clear_to_table_context(&["tbody", "tfoot", "thead"]);
        self.pop();
        self.mode = Mode::InTable;
        Ok(Reprocess)
    }

    fn row_exit(&mut self) -> bool {
        if !self.in_scope_kind("tr", Scope::Table) {
            return false;
        }
        self.clear_to_table_context(&["tr"]);
        self.pop();
        self.mode = Mode::InTableBody;
        true
    }

    fn in_row(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Start { name, attrs, .. } if name == "th" || name == "td" => {
                self.clear_to_table_context(&["tr"]);
                self.insert_html(name, attrs.clone())?;
                self.mode = Mode::InCell;
                self.afe.push(Fmt::Marker);
                Ok(Done)
            }
            Tk::End(n) if n == "tr" => {
                self.row_exit();
                Ok(Done)
            }
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr"
                ) =>
            {
                Ok(if self.row_exit() { Reprocess } else { Done })
            }
            Tk::End(n) if n == "table" => Ok(if self.row_exit() { Reprocess } else { Done }),
            Tk::End(n) if matches!(n.as_str(), "tbody" | "tfoot" | "thead") => {
                if !self.in_scope_kind(n, Scope::Table) {
                    return Ok(Done);
                }
                Ok(if self.row_exit() { Reprocess } else { Done })
            }
            Tk::End(n)
                if matches!(
                    n.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th"
                ) =>
            {
                Ok(Done)
            }
            _ => self.in_table(t),
        }
    }

    fn close_cell(&mut self) {
        self.gen_implied("");
        self.pop_until(&["td", "th"]);
        self.clear_afe_to_marker();
        self.mode = Mode::InRow;
    }

    fn in_cell(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::End(n) if n == "td" || n == "th" => {
                if !self.in_scope_kind(n, Scope::Table) {
                    return Ok(Done);
                }
                self.gen_implied("");
                self.pop_until(&[n.as_str()]);
                self.clear_afe_to_marker();
                self.mode = Mode::InRow;
                Ok(Done)
            }
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                if !self.in_scope_by(|b, n| b.is_html_in(n, &["td", "th"]), Scope::Table) {
                    return Ok(Done);
                }
                self.close_cell();
                Ok(Reprocess)
            }
            Tk::End(n)
                if matches!(n.as_str(), "body" | "caption" | "col" | "colgroup" | "html") =>
            {
                Ok(Done)
            }
            Tk::End(n) if matches!(n.as_str(), "table" | "tbody" | "tfoot" | "thead" | "tr") => {
                if !self.in_scope_kind(n, Scope::Table) {
                    return Ok(Done);
                }
                self.close_cell();
                Ok(Reprocess)
            }
            _ => self.in_body(t),
        }
    }

    fn switch_template(&mut self, m: Mode) -> R<Step> {
        self.tmodes.pop();
        self.tmodes.push(m);
        self.mode = m;
        Ok(Reprocess)
    }

    fn in_template(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(_) | Tk::Comment(_) | Tk::Pi(..) | Tk::Doctype => self.in_body(t),
            Tk::Start { name, .. }
                if matches!(
                    name.as_str(),
                    "base"
                        | "basefont"
                        | "bgsound"
                        | "link"
                        | "meta"
                        | "noframes"
                        | "script"
                        | "style"
                        | "template"
                        | "title"
                ) =>
            {
                self.in_head(t)
            }
            Tk::End(n) if n == "template" => self.in_head(t),
            Tk::Start { name, .. } => match name.as_str() {
                "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                    self.switch_template(Mode::InTable)
                }
                "col" => self.switch_template(Mode::InColumnGroup),
                "tr" => self.switch_template(Mode::InTableBody),
                "td" | "th" => self.switch_template(Mode::InRow),
                _ => self.switch_template(Mode::InBody),
            },
            Tk::End(_) => Ok(Done),
            Tk::Eof => {
                if !self.has_template() {
                    self.stopped = true;
                    return Ok(Done);
                }
                self.pop_until(&["template"]);
                self.clear_afe_to_marker();
                self.tmodes.pop();
                self.reset_mode();
                Ok(Reprocess)
            }
        }
    }

    fn after_body(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => self.in_body(t),
            Tk::Comment(_) | Tk::Pi(..) => {
                let h = self.open[0];
                self.insert_comment_like(t, Some((h, None)));
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::End(n) if n == "html" => {
                if self.context.is_none() {
                    self.mode = Mode::AfterAfterBody;
                }
                Ok(Done)
            }
            Tk::Eof => {
                self.stopped = true;
                Ok(Done)
            }
            _ => {
                self.mode = Mode::InBody;
                Ok(Reprocess)
            }
        }
    }

    fn in_frameset(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Start { name, attrs, .. } if name == "frameset" => {
                self.insert_html(name, attrs.clone())?;
                Ok(Done)
            }
            Tk::End(n) if n == "frameset" => {
                if self.open.len() == 1 {
                    return Ok(Done);
                }
                self.pop();
                if self.context.is_none()
                    && !self.current().is_some_and(|c| self.is_html(c, "frameset"))
                {
                    self.mode = Mode::AfterFrameset;
                }
                Ok(Done)
            }
            Tk::Start { name, attrs, .. } if name == "frame" => {
                self.insert_void(name, attrs.clone())?;
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "noframes" => self.in_head(t),
            Tk::Eof => {
                self.stopped = true;
                Ok(Done)
            }
            _ => Ok(Done),
        }
    }

    fn after_frameset(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char(c) if is_ws(*c) => {
                self.insert_char(*c);
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::End(n) if n == "html" => {
                self.mode = Mode::AfterAfterFrameset;
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "noframes" => self.in_head(t),
            Tk::Eof => {
                self.stopped = true;
                Ok(Done)
            }
            _ => Ok(Done),
        }
    }

    fn after_after_body(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Comment(_) | Tk::Pi(..) => {
                let r = self.doc.root;
                self.insert_comment_like(t, Some((r, None)));
                Ok(Done)
            }
            Tk::Doctype => self.in_body(t),
            Tk::Char(c) if is_ws(*c) => self.in_body(t),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Eof => {
                self.stopped = true;
                Ok(Done)
            }
            _ => {
                self.mode = Mode::InBody;
                Ok(Reprocess)
            }
        }
    }

    fn after_after_frameset(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Comment(_) | Tk::Pi(..) => {
                let r = self.doc.root;
                self.insert_comment_like(t, Some((r, None)));
                Ok(Done)
            }
            Tk::Doctype => self.in_body(t),
            Tk::Char(c) if is_ws(*c) => self.in_body(t),
            Tk::Start { name, .. } if name == "html" => self.in_body(t),
            Tk::Eof => {
                self.stopped = true;
                Ok(Done)
            }
            Tk::Start { name, .. } if name == "noframes" => self.in_head(t),
            _ => Ok(Done),
        }
    }

    fn foreign(&mut self, t: &Tk) -> R<Step> {
        match t {
            Tk::Char('\0') => {
                self.insert_char('\u{FFFD}');
                Ok(Done)
            }
            Tk::Char(c) => {
                self.insert_char(*c);
                if !is_ws(*c) {
                    self.frameset_ok = false;
                }
                Ok(Done)
            }
            Tk::Comment(_) | Tk::Pi(..) => {
                self.insert_comment_like(t, None);
                Ok(Done)
            }
            Tk::Doctype => Ok(Done),
            Tk::Start { name, attrs, .. }
                if matches!(
                    name.as_str(),
                    "b" | "big"
                        | "blockquote"
                        | "body"
                        | "br"
                        | "center"
                        | "code"
                        | "dd"
                        | "div"
                        | "dl"
                        | "dt"
                        | "em"
                        | "embed"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "head"
                        | "hr"
                        | "i"
                        | "img"
                        | "li"
                        | "listing"
                        | "menu"
                        | "meta"
                        | "nobr"
                        | "ol"
                        | "p"
                        | "pre"
                        | "ruby"
                        | "s"
                        | "small"
                        | "span"
                        | "strong"
                        | "strike"
                        | "sub"
                        | "sup"
                        | "table"
                        | "tt"
                        | "u"
                        | "ul"
                        | "var"
                ) || (name == "font"
                    && attrs
                        .iter()
                        .any(|(k, _)| matches!(k.as_str(), "color" | "face" | "size"))) =>
            {
                self.pop_to_html_or_ip();
                Ok(ReprocessHtml)
            }
            Tk::End(n) if n == "br" || n == "p" => {
                self.pop_to_html_or_ip();
                Ok(ReprocessHtml)
            }
            Tk::Start {
                name,
                attrs,
                self_closing,
            } => {
                let acn = self.adjusted_current().unwrap();
                let ns = self.ns(acn);
                let mut name = name.clone();
                if ns == Ns::Svg {
                    if let Some((_, n)) = SVG_TAGS.iter().find(|(k, _)| *k == name) {
                        name = n.to_string();
                    }
                }
                let attrs = adjust_attrs(attrs.clone(), ns);
                self.insert_foreign(&name, ns, attrs)?;
                if *self_closing {
                    self.pop();
                }
                Ok(Done)
            }
            Tk::End(n) => {
                let cur = self.cur();
                if n == "script" && self.ns(cur) == Ns::Svg && self.name(cur) == "script" {
                    self.pop();
                    return Ok(Done);
                }
                let mut i = self.open.len() - 1;
                loop {
                    if i == 0 {
                        return Ok(Done);
                    }
                    let node = self.open[i];
                    if self.name(node).to_ascii_lowercase() == *n {
                        self.pop_until_node(node);
                        return Ok(Done);
                    }
                    i -= 1;
                    if self.ns(self.open[i]) == Ns::Html {
                        return Ok(ReprocessHtml);
                    }
                }
            }
            Tk::Eof => Ok(ReprocessHtml),
        }
    }

    fn pop_to_html_or_ip(&mut self) {
        while let Some(c) = self.current() {
            if self.mathml_text_ip(c) || self.html_ip(c) || self.ns(c) == Ns::Html {
                break;
            }
            self.pop();
        }
    }
}

fn adjust_attrs(attrs: Vec<(String, String)>, ns: Ns) -> Vec<(String, String)> {
    attrs
        .into_iter()
        .map(|(k, v)| {
            let k = match ns {
                Ns::MathMl if k == "definitionurl" => "definitionURL".to_string(),
                Ns::Svg => SVG_ATTRS
                    .iter()
                    .find(|(a, _)| *a == k)
                    .map(|(_, b)| b.to_string())
                    .unwrap_or(k),
                _ => k,
            };
            (k, v)
        })
        .collect()
}

fn conv(e: aeris_html::Error) -> ParseError {
    match e {
        aeris_html::Error::Unsupported(s) => ParseError::Unsupported(s),
        aeris_html::Error::LimitExceeded(s) => ParseError::LimitExceeded(s),
    }
}
