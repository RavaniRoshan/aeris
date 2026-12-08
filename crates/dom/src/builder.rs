//! WHATWG HTML tree construction, subset. Modes implemented: initial, before html, before head,
//! in head, after head, in body, after body, after after body. Anything needing table, template,
//! select, frameset, foreign content, form pointer or the full adoption agency returns
//! `ParseError::Unsupported`.
use crate::{Document, NodeData, NodeId, ParseError};
use aeris_html::{tokenize, Limits, Token};

const MAX_DEPTH: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    AfterHead,
    InBody,
    AfterBody,
    AfterAfterBody,
    /// Raw content of script/style/title/textarea etc. Returns to `orig` on the end tag.
    Text,
}

const SPECIAL: &[&str] = &[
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
const SCOPE: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template",
];
const IMPLIED_END: &[&str] = &[
    "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
];
const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "search",
    "section",
    "summary",
    "ul",
];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];
const VOID_BODY: &[&str] = &[
    "area", "br", "embed", "img", "keygen", "wbr", "input", "param", "source", "track",
];
const HEAD_VOID: &[&str] = &["base", "basefont", "bgsound", "link", "meta"];
const TEXT_IN_HEAD: &[&str] = &["title", "style", "script", "noframes"];
const IGNORED_IN_BODY: &[&str] = &[
    "caption", "col", "colgroup", "frame", "head", "tbody", "td", "tfoot", "th", "thead", "tr",
];
const UNSUPPORTED_START: &[(&str, &str)] = &[
    ("table", "tables"),
    ("template", "template"),
    ("select", "select"),
    ("frameset", "frameset"),
    ("svg", "foreign content (svg)"),
    ("math", "foreign content (math)"),
    ("form", "form element pointer"),
    ("applet", "applet/marquee/object markers"),
    ("marquee", "applet/marquee/object markers"),
    ("object", "applet/marquee/object markers"),
    ("nobr", "nobr"),
    ("rb", "ruby"),
    ("rp", "ruby"),
    ("rt", "ruby"),
    ("rtc", "ruby"),
];

#[derive(Clone)]
enum Fmt {
    // Pushed by applet/marquee/object/td/th/caption/template, all currently unsupported.
    #[allow(dead_code)]
    Marker,
    El(NodeId, String, Vec<(String, String)>),
}

struct Builder {
    doc: Document,
    mode: Mode,
    open: Vec<NodeId>,
    fmt: Vec<Fmt>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    skip_lf: bool,
    orig: Mode,
    pop_head_after_text: bool,
}

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' ')
}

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

/// Document mode from a DOCTYPE token (HTML 13.2.6.4.1). Comparisons are ASCII case-insensitive.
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

fn comment_like(t: &Token) -> NodeData {
    match t {
        Token::ProcessingInstruction { target, data } => NodeData::ProcessingInstruction {
            target: target.clone(),
            data: data.clone(),
        },
        Token::Comment(c) => NodeData::Comment(c.clone()),
        _ => unreachable!(),
    }
}

pub fn parse(input: &str, limits: Limits) -> Result<Document, ParseError> {
    let toks = tokenize(input, limits).map_err(|e| match e {
        aeris_html::Error::Unsupported(s) => ParseError::Unsupported(s),
        aeris_html::Error::LimitExceeded(s) => ParseError::LimitExceeded(s),
    })?;
    let mut b = Builder {
        doc: Document::new(),
        mode: Mode::Initial,
        open: vec![],
        fmt: vec![],
        html: None,
        head: None,
        skip_lf: false,
        orig: Mode::Initial,
        pop_head_after_text: false,
    };
    for t in toks {
        b.token(t)?;
    }
    Ok(b.doc)
}

impl Builder {
    fn cur(&self) -> NodeId {
        *self.open.last().unwrap_or(&self.doc.root)
    }
    fn cur_name(&self) -> &str {
        self.open
            .last()
            .and_then(|n| self.doc.name(*n))
            .unwrap_or("")
    }
    fn name(&self, id: NodeId) -> &str {
        self.doc.name(id).unwrap_or("")
    }
    fn insert_text(&mut self, s: &str) {
        let parent = self.cur();
        let last = self
            .doc
            .node(parent)
            .and_then(|n| n.children.last().copied());
        if let Some(l) = last {
            if let Some(n) = self.doc.node_mut(l) {
                if let NodeData::Text(t) = &mut n.data {
                    t.push_str(s);
                    return;
                }
            }
        }
        let t = self.doc.new_node(NodeData::Text(s.into()));
        self.doc.append(parent, t);
    }
    /// Insert a comment or processing instruction (they share insertion rules in every mode).
    fn insert_comment(&mut self, parent: NodeId, data: NodeData) {
        let c = self.doc.new_node(data);
        self.doc.append(parent, c);
    }
    fn insert_el(
        &mut self,
        name: &str,
        attrs: Vec<(String, String)>,
    ) -> Result<NodeId, ParseError> {
        if self.open.len() >= MAX_DEPTH {
            return Err(ParseError::LimitExceeded("tree depth"));
        }
        let e = self.doc.new_node(NodeData::Element {
            name: name.into(),
            attrs,
        });
        let p = self.cur();
        self.doc.append(p, e);
        self.open.push(e);
        Ok(e)
    }
    fn insert_void(&mut self, name: &str, attrs: Vec<(String, String)>) -> Result<(), ParseError> {
        self.insert_el(name, attrs)?;
        self.open.pop();
        Ok(())
    }
    fn merge_attrs(&mut self, id: NodeId, attrs: Vec<(String, String)>) {
        if let Some(n) = self.doc.node_mut(id) {
            if let NodeData::Element { attrs: a, .. } = &mut n.data {
                for (k, v) in attrs {
                    if !a.iter().any(|(x, _)| *x == k) {
                        a.push((k, v));
                    }
                }
            }
        }
    }
    fn in_scope_with(&self, targets: &[&str], extra: &[&str]) -> bool {
        for id in self.open.iter().rev() {
            let n = self.name(*id);
            if targets.contains(&n) {
                return true;
            }
            if SCOPE.contains(&n) || extra.contains(&n) {
                return false;
            }
        }
        false
    }
    fn in_scope(&self, t: &str) -> bool {
        self.in_scope_with(&[t], &[])
    }
    fn in_button_scope(&self, t: &str) -> bool {
        self.in_scope_with(&[t], &["button"])
    }
    fn gen_implied(&mut self, except: &str) {
        while IMPLIED_END.contains(&self.cur_name()) && self.cur_name() != except {
            self.open.pop();
        }
    }
    fn pop_until(&mut self, names: &[&str]) {
        while let Some(id) = self.open.pop() {
            if names.contains(&self.name(id)) {
                break;
            }
        }
    }
    fn close_p(&mut self) {
        self.gen_implied("p");
        self.pop_until(&["p"]);
    }
    fn close_p_if_in_button_scope(&mut self) {
        if self.in_button_scope("p") {
            self.close_p();
        }
    }
    fn push_fmt(&mut self, id: NodeId, name: &str, attrs: Vec<(String, String)>) {
        // Noah's Ark clause: at most three identical entries after the last marker.
        let mut same = vec![];
        for (i, f) in self.fmt.iter().enumerate().rev() {
            match f {
                Fmt::Marker => break,
                Fmt::El(_, n, a) if n == name && *a == attrs => same.push(i),
                _ => {}
            }
        }
        if same.len() >= 3 {
            self.fmt.remove(*same.last().unwrap());
        }
        self.fmt.push(Fmt::El(id, name.into(), attrs));
    }
    fn reconstruct(&mut self) -> Result<(), ParseError> {
        let on_stack = |b: &Builder, f: &Fmt| match f {
            Fmt::Marker => true,
            Fmt::El(id, _, _) => b.open.contains(id),
        };
        let Some(last) = self.fmt.last() else {
            return Ok(());
        };
        if on_stack(self, last) {
            return Ok(());
        }
        let mut i = self.fmt.len() - 1;
        while i > 0 && !on_stack(self, &self.fmt[i - 1]) {
            i -= 1;
        }
        for k in i..self.fmt.len() {
            let Fmt::El(_, name, attrs) = self.fmt[k].clone() else {
                continue;
            };
            let id = self.insert_el(&name, attrs.clone())?;
            self.fmt[k] = Fmt::El(id, name, attrs);
        }
        Ok(())
    }

    fn enter_text(&mut self, name: &str, attrs: Vec<(String, String)>) -> Result<(), ParseError> {
        self.insert_el(name, attrs)?;
        self.orig = self.mode;
        self.mode = Mode::Text;
        Ok(())
    }

    fn token(&mut self, t: Token) -> Result<(), ParseError> {
        if self.skip_lf {
            self.skip_lf = false;
            if let Token::Text(s) = &t {
                if let Some(rest) = s.strip_prefix('\n') {
                    if rest.is_empty() {
                        return Ok(());
                    }
                    return self.token(Token::Text(rest.into()));
                }
            }
        }
        loop {
            // Split leading whitespace for modes that treat it specially.
            if let Token::Text(s) = &t {
                if !matches!(self.mode, Mode::InBody | Mode::Text) {
                    let ws_len = s.len() - s.trim_start_matches(is_ws).len();
                    if ws_len > 0 {
                        let (ws, rest) = s.split_at(ws_len);
                        let (ws, rest) = (ws.to_string(), rest.to_string());
                        self.whitespace(&ws)?;
                        if rest.is_empty() {
                            return Ok(());
                        }
                        return self.token(Token::Text(rest));
                    }
                }
            }
            if !self.step(&t)? {
                return Ok(());
            }
        }
    }

    fn whitespace(&mut self, ws: &str) -> Result<(), ParseError> {
        match self.mode {
            Mode::Initial | Mode::BeforeHtml | Mode::BeforeHead => Ok(()),
            Mode::InHead | Mode::AfterHead => {
                self.insert_text(ws);
                Ok(())
            }
            Mode::Text => {
                self.insert_text(ws);
                Ok(())
            }
            Mode::InBody | Mode::AfterBody | Mode::AfterAfterBody => {
                self.reconstruct()?;
                self.insert_text(ws);
                Ok(())
            }
        }
    }

    /// Process one token in the current mode. Returns true to reprocess in the new mode.
    fn step(&mut self, t: &Token) -> Result<bool, ParseError> {
        match self.mode {
            Mode::Initial => match t {
                Token::Doctype {
                    name,
                    public_id,
                    system_id,
                    force_quirks,
                } => {
                    self.doc.mode = doctype_mode(
                        name.as_deref(),
                        public_id.as_deref(),
                        system_id.as_deref(),
                        *force_quirks,
                    );
                    let d = self
                        .doc
                        .new_node(NodeData::Doctype { name: name.clone().unwrap_or_default(), public_id: public_id.clone().unwrap_or_default(), system_id: system_id.clone().unwrap_or_default() });
                    let r = self.doc.root;
                    self.doc.append(r, d);
                    self.mode = Mode::BeforeHtml;
                    Ok(false)
                }
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let r = self.doc.root;
                    self.insert_comment(r, comment_like(t));
                    Ok(false)
                }
                _ => {
                    self.doc.mode = crate::QuirksMode::Quirks;
                    self.mode = Mode::BeforeHtml;
                    Ok(true)
                }
            },
            Mode::BeforeHtml => match t {
                Token::Doctype { .. } => Ok(false),
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let r = self.doc.root;
                    self.insert_comment(r, comment_like(t));
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "html" => {
                    self.html = Some(self.insert_el("html", attrs.clone())?);
                    self.mode = Mode::BeforeHead;
                    Ok(false)
                }
                Token::EndTag(n) if !["head", "body", "html", "br"].contains(&n.as_str()) => {
                    Ok(false)
                }
                _ => {
                    self.html = Some(self.insert_el("html", vec![])?);
                    self.mode = Mode::BeforeHead;
                    Ok(true)
                }
            },
            Mode::BeforeHead => match t {
                Token::Doctype { .. } => Ok(false),
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let p = self.cur();
                    self.insert_comment(p, comment_like(t));
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "html" => {
                    let h = self.html.unwrap();
                    self.merge_attrs(h, attrs.clone());
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "head" => {
                    self.head = Some(self.insert_el("head", attrs.clone())?);
                    self.mode = Mode::InHead;
                    Ok(false)
                }
                Token::EndTag(n) if !["head", "body", "html", "br"].contains(&n.as_str()) => {
                    Ok(false)
                }
                _ => {
                    self.head = Some(self.insert_el("head", vec![])?);
                    self.mode = Mode::InHead;
                    Ok(true)
                }
            },
            Mode::InHead => match t {
                Token::Doctype { .. } => Ok(false),
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let p = self.cur();
                    self.insert_comment(p, comment_like(t));
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "html" => {
                    let h = self.html.unwrap();
                    self.merge_attrs(h, attrs.clone());
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if HEAD_VOID.contains(&name.as_str()) => {
                    self.insert_void(name, attrs.clone())?;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::StartTag { name, attrs, .. } if TEXT_IN_HEAD.contains(&name.as_str()) => {
                    self.enter_text(name, attrs.clone())?;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "noscript" => {
                    Err(ParseError::Unsupported("noscript in head"))
                }
                Token::StartTag { name, .. } if name == "template" => {
                    Err(ParseError::Unsupported("template"))
                }
                Token::EndTag(n) if n == "head" => {
                    self.open.pop();
                    self.mode = Mode::AfterHead;
                    Ok(false)
                }
                Token::EndTag(n) if !["body", "html", "br"].contains(&n.as_str()) => Ok(false),
                _ => {
                    self.open.pop();
                    self.mode = Mode::AfterHead;
                    Ok(true)
                }
            },
            Mode::AfterHead => match t {
                Token::Doctype { .. } => Ok(false),
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let p = self.cur();
                    self.insert_comment(p, comment_like(t));
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "html" => {
                    let h = self.html.unwrap();
                    self.merge_attrs(h, attrs.clone());
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if name == "body" => {
                    self.insert_el("body", attrs.clone())?;
                    self.mode = Mode::InBody;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "frameset" => {
                    Err(ParseError::Unsupported("frameset"))
                }
                Token::StartTag { name, attrs, .. } if HEAD_VOID.contains(&name.as_str()) => {
                    let h = self.head.unwrap();
                    let e = self.doc.new_node(NodeData::Element {
                        name: name.clone(),
                        attrs: attrs.clone(),
                    });
                    self.doc.append(h, e);
                    Ok(false)
                }
                Token::StartTag { name, attrs, .. } if TEXT_IN_HEAD.contains(&name.as_str()) => {
                    // Spec: push head back on the stack, process in head, then remove it.
                    let h = self.head.unwrap();
                    self.open.push(h);
                    self.enter_text(name, attrs.clone())?;
                    self.pop_head_after_text = true;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::EndTag(n) if !["body", "html", "br"].contains(&n.as_str()) => Ok(false),
                _ => {
                    self.insert_el("body", vec![])?;
                    self.mode = Mode::InBody;
                    Ok(true)
                }
            },
            Mode::InBody => self.in_body(t),
            Mode::Text => {
                match t {
                    Token::Text(s) => self.insert_text(s),
                    Token::EndTag(_) => {
                        self.open.pop();
                        if self.pop_head_after_text {
                            self.pop_head_after_text = false;
                            self.open.pop();
                        }
                        self.mode = self.orig;
                    }
                    // The tokenizer only emits text and the end tag inside raw content.
                    _ => {}
                }
                Ok(false)
            }
            Mode::AfterBody => match t {
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let h = self.html.unwrap();
                    self.insert_comment(h, comment_like(t));
                    Ok(false)
                }
                Token::Doctype { .. } => Ok(false),
                Token::EndTag(n) if n == "html" => {
                    self.mode = Mode::AfterAfterBody;
                    Ok(false)
                }
                _ => {
                    self.mode = Mode::InBody;
                    Ok(true)
                }
            },
            Mode::AfterAfterBody => match t {
                Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                    let r = self.doc.root;
                    self.insert_comment(r, comment_like(t));
                    Ok(false)
                }
                Token::Doctype { .. } => Ok(false),
                _ => {
                    self.mode = Mode::InBody;
                    Ok(true)
                }
            },
        }
    }

    fn in_body(&mut self, t: &Token) -> Result<bool, ParseError> {
        match t {
            Token::Text(s) => {
                let s: String = s.chars().filter(|c| *c != '\0').collect();
                if !s.is_empty() {
                    self.reconstruct()?;
                    self.insert_text(&s);
                }
            }
            Token::Comment(_) | Token::ProcessingInstruction { .. } => {
                let p = self.cur();
                self.insert_comment(p, comment_like(t));
            }
            Token::Doctype { .. } => {}
            Token::StartTag { name, attrs, .. } => self.body_start(name, attrs.clone())?,
            Token::EndTag(name) => return self.body_end(name),
        }
        Ok(false)
    }

    fn body_start(&mut self, name: &str, attrs: Vec<(String, String)>) -> Result<(), ParseError> {
        if let Some((_, why)) = UNSUPPORTED_START.iter().find(|(n, _)| *n == name) {
            return Err(ParseError::Unsupported(why));
        }
        match name {
            "html" => {
                let h = self.html.unwrap();
                self.merge_attrs(h, attrs);
            }
            "body" => {
                if let Some(b) = self.open.get(1).copied() {
                    if self.name(b) == "body" {
                        self.merge_attrs(b, attrs);
                    }
                }
            }
            n if HEAD_VOID.contains(&n) => self.insert_void(n, attrs)?,
            n if TEXT_IN_HEAD.contains(&n) || n == "iframe" || n == "noembed" => {
                self.enter_text(n, attrs)?
            }
            "textarea" => {
                self.enter_text("textarea", attrs)?;
                self.skip_lf = true;
            }
            "xmp" => {
                self.close_p_if_in_button_scope();
                self.reconstruct()?;
                self.enter_text("xmp", attrs)?;
            }
            "plaintext" => {
                self.close_p_if_in_button_scope();
                self.enter_text("plaintext", attrs)?;
            }
            n if IGNORED_IN_BODY.contains(&n) => {}
            n if BLOCK.contains(&n) => {
                self.close_p_if_in_button_scope();
                self.insert_el(n, attrs)?;
            }
            n if HEADINGS.contains(&n) => {
                self.close_p_if_in_button_scope();
                if HEADINGS.contains(&self.cur_name()) {
                    self.open.pop();
                }
                self.insert_el(n, attrs)?;
            }
            "pre" | "listing" => {
                self.close_p_if_in_button_scope();
                self.insert_el(name, attrs)?;
                self.skip_lf = true;
            }
            "li" | "dd" | "dt" => {
                let targets: &[&str] = if name == "li" { &["li"] } else { &["dd", "dt"] };
                for id in self.open.clone().into_iter().rev() {
                    let n = self.name(id).to_string();
                    if targets.contains(&n.as_str()) {
                        self.gen_implied(&n);
                        self.pop_until(&[n.as_str()]);
                        break;
                    }
                    if SPECIAL.contains(&n.as_str())
                        && !["address", "div", "p"].contains(&n.as_str())
                    {
                        break;
                    }
                }
                self.close_p_if_in_button_scope();
                self.insert_el(name, attrs)?;
            }
            "button" => {
                if self.in_scope("button") {
                    self.gen_implied("");
                    self.pop_until(&["button"]);
                }
                self.reconstruct()?;
                self.insert_el(name, attrs)?;
            }
            "a" => {
                let has_a = self
                    .fmt
                    .iter()
                    .rev()
                    .take_while(|f| !matches!(f, Fmt::Marker))
                    .any(|f| matches!(f, Fmt::El(_, n, _) if n == "a"));
                if has_a {
                    return Err(ParseError::Unsupported("adoption agency algorithm"));
                }
                self.reconstruct()?;
                let id = self.insert_el("a", attrs.clone())?;
                self.push_fmt(id, "a", attrs);
            }
            n if FORMATTING.contains(&n) => {
                self.reconstruct()?;
                let id = self.insert_el(n, attrs.clone())?;
                self.push_fmt(id, n, attrs);
            }
            "hr" => {
                self.close_p_if_in_button_scope();
                self.insert_void("hr", attrs)?;
            }
            "image" => {
                self.reconstruct()?;
                self.insert_void("img", attrs)?;
            }
            n if VOID_BODY.contains(&n) => {
                self.reconstruct()?;
                self.insert_void(n, attrs)?;
            }
            "optgroup" | "option" => {
                if self.cur_name() == "option" {
                    self.open.pop();
                }
                self.reconstruct()?;
                self.insert_el(name, attrs)?;
            }
            _ => {
                self.reconstruct()?;
                self.insert_el(name, attrs)?;
            }
        }
        Ok(())
    }

    fn body_end(&mut self, name: &str) -> Result<bool, ParseError> {
        match name {
            "body" => {
                if self.in_scope("body") {
                    self.mode = Mode::AfterBody;
                }
            }
            "html" => {
                if self.in_scope("body") {
                    self.mode = Mode::AfterBody;
                    return Ok(true);
                }
            }
            n if BLOCK.contains(&n) && n != "p" || ["button", "listing", "pre"].contains(&n) => {
                if self.in_scope(n) {
                    self.gen_implied("");
                    self.pop_until(&[n]);
                }
            }
            "p" => {
                if !self.in_button_scope("p") {
                    self.insert_el("p", vec![])?;
                }
                self.close_p();
            }
            "li" => {
                if self.in_scope_with(&["li"], &["ol", "ul"]) {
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
                if self.in_scope_with(HEADINGS, &[]) {
                    self.gen_implied("");
                    self.pop_until(HEADINGS);
                }
            }
            "form" => {} // form pointer is never set (form start is unsupported)
            "br" => self.body_start("br", vec![])?,
            n if FORMATTING.contains(&n) => self.adoption(n)?,
            n => self.any_other_end(n),
        }
        Ok(false)
    }

    fn any_other_end(&mut self, name: &str) {
        for i in (0..self.open.len()).rev() {
            let n = self.name(self.open[i]).to_string();
            if n == name {
                self.gen_implied(name);
                self.open.truncate(i);
                return;
            }
            if SPECIAL.contains(&n.as_str()) {
                return;
            }
        }
    }

    /// Adoption agency: only the no-furthest-block case is implemented.
    fn adoption(&mut self, subject: &str) -> Result<(), ParseError> {
        let cur = self.cur();
        let cur_in_fmt = self
            .fmt
            .iter()
            .any(|f| matches!(f, Fmt::El(id, _, _) if *id == cur));
        if self.cur_name() == subject && !cur_in_fmt {
            self.open.pop();
            return Ok(());
        }
        let mut fi = None;
        for (i, f) in self.fmt.iter().enumerate().rev() {
            match f {
                Fmt::Marker => break,
                Fmt::El(_, n, _) if n == subject => {
                    fi = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let Some(fi) = fi else {
            self.any_other_end(subject);
            return Ok(());
        };
        let Fmt::El(fid, _, _) = self.fmt[fi].clone() else {
            unreachable!()
        };
        let Some(si) = self.open.iter().position(|x| *x == fid) else {
            self.fmt.remove(fi);
            return Ok(());
        };
        if !self.in_scope(subject) {
            return Ok(());
        }
        let furthest = self.open[si + 1..]
            .iter()
            .any(|x| SPECIAL.contains(&self.name(*x)));
        if furthest {
            return Err(ParseError::Unsupported("adoption agency algorithm"));
        }
        self.open.truncate(si);
        self.fmt.remove(fi);
        Ok(())
    }
}
