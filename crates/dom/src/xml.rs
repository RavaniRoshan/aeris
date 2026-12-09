//! XML 1.0 + Namespaces parser for XHTML/SVG documents (HTML 13.4 "Parsing XML documents").
//!
//! Well-formedness errors abort parsing (`ParseError::Xml`), as XML requires. Supported: XML
//! declaration, comments, processing instructions, DOCTYPE (internal subset skipped except
//! simple internal general entity declarations), elements, attributes with value
//! normalization, namespaces (default and prefixed), character and entity references
//! (predefined, internal entities, and HTML named references for the XHTML/MathML public
//! identifiers listed by HTML 13.4), CDATA sections. Not supported: external entities and
//! DTD validation (never fetched), non-UTF-8 encodings.
use crate::{Document, NodeData, NodeId, Ns, ParseError, QuirksMode};
use aeris_html::Limits;
use std::collections::HashMap;

pub const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
pub const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
/// Element nesting limit (same bound as the HTML tree builder).
const MAX_DEPTH: usize = 512;

/// Public identifiers for which HTML named references are recognized (HTML 13.4).
const HTML_ENTITY_PUBLIC_IDS: &[&str] = &[
    "-//W3C//DTD XHTML 1.0 Transitional//EN",
    "-//W3C//DTD XHTML 1.1//EN",
    "-//W3C//DTD XHTML 1.0 Strict//EN",
    "-//W3C//DTD XHTML 1.0 Frameset//EN",
    "-//W3C//DTD XHTML Basic 1.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0 plus SVG 1.1//EN",
    "-//W3C//DTD MathML 2.0//EN",
    "-//WAPFORUM//DTD XHTML Mobile 1.0//EN",
];

struct P<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
    line: u32,
    doc: Document,
    html_entities: bool,
    entities: HashMap<String, String>,
    depth: usize,
    limits: Limits,
}

fn err<T>(p: &P, m: &str) -> Result<T, ParseError> {
    Err(ParseError::Xml(format!("{m} (line {})", p.line)))
}

fn is_name_start(c: char) -> bool {
    c == ':' || c == '_' || c.is_alphabetic() || (c as u32 > 0x7f && !c.is_whitespace())
}
fn is_name_char(c: char) -> bool {
    is_name_start(c) || c == '-' || c == '.' || c.is_ascii_digit() || c == '\u{b7}'
}

impl<'a> P<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn starts(&self, t: &str) -> bool {
        self.s[self.i..].starts_with(t.as_bytes())
    }
    fn ch(&self) -> Option<char> {
        self.src[self.i..].chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.ch()?;
        if c == '\n' {
            self.line += 1;
        }
        self.i += c.len_utf8();
        Some(c)
    }
    fn ws(&mut self) -> bool {
        let start = self.i;
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.bump();
        }
        self.i > start
    }
    fn expect(&mut self, t: &str) -> Result<(), ParseError> {
        if self.starts(t) {
            for _ in t.chars() {
                self.bump();
            }
            Ok(())
        } else {
            err(self, &format!("expected '{t}'"))
        }
    }
    fn name(&mut self) -> Result<String, ParseError> {
        let start = self.i;
        match self.ch() {
            Some(c) if is_name_start(c) => {
                self.bump();
            }
            _ => return err(self, "expected a name"),
        }
        while self.ch().is_some_and(is_name_char) {
            self.bump();
        }
        Ok(self.src[start..self.i].to_string())
    }
    fn until(&mut self, end: &str, what: &str) -> Result<String, ParseError> {
        let Some(k) = self.src[self.i..].find(end) else {
            return err(self, &format!("unterminated {what}"));
        };
        let s = self.src[self.i..self.i + k].to_string();
        self.line += s.matches('\n').count() as u32;
        self.i += k + end.len();
        Ok(s)
    }

    /// Reference after '&' (the cursor is on '&').
    fn reference(&mut self, out: &mut String) -> Result<(), ParseError> {
        self.bump();
        if self.peek() == Some(b'#') {
            self.bump();
            let hex = matches!(self.peek(), Some(b'x'));
            if hex {
                self.bump();
            }
            let start = self.i;
            while self.peek().is_some_and(|b| {
                if hex {
                    b.is_ascii_hexdigit()
                } else {
                    b.is_ascii_digit()
                }
            }) {
                self.bump();
            }
            let digits = &self.src[start..self.i];
            if digits.is_empty() || self.peek() != Some(b';') {
                return err(self, "malformed character reference");
            }
            self.bump();
            let v = u32::from_str_radix(digits, if hex { 16 } else { 10 })
                .ok()
                .and_then(char::from_u32);
            match v {
                Some(c) if c != '\0' => out.push(c),
                _ => return err(self, "character reference to an invalid character"),
            }
            return Ok(());
        }
        let n = self.name()?;
        if self.peek() != Some(b';') {
            return err(self, "entity reference without ';'");
        }
        self.bump();
        match n.as_str() {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                if let Some(v) = self.entities.get(&n) {
                    out.push_str(&v.clone());
                } else if let Some(v) = self
                    .html_entities
                    .then(|| aeris_html::named_reference(&format!("{n};")))
                    .flatten()
                {
                    out.push_str(v);
                } else {
                    return err(self, &format!("undefined entity &{n};"));
                }
            }
        }
        Ok(())
    }

    fn doctype(&mut self) -> Result<(), ParseError> {
        self.expect("<!DOCTYPE")?;
        if !self.ws() {
            return err(self, "expected whitespace after DOCTYPE");
        }
        let name = self.name()?;
        self.ws();
        let mut public_id = String::new();
        let mut system_id = String::new();
        let quoted = |p: &mut P| -> Result<String, ParseError> {
            let q = match p.peek() {
                Some(q @ (b'"' | b'\'')) => q,
                _ => return err(p, "expected a quoted literal"),
            };
            p.bump();
            let start = p.i;
            while p.peek().is_some_and(|b| b != q) {
                p.bump();
            }
            if p.peek().is_none() {
                return err(p, "unterminated literal");
            }
            let s = p.src[start..p.i].to_string();
            p.bump();
            Ok(s)
        };
        if self.starts("PUBLIC") {
            self.expect("PUBLIC")?;
            self.ws();
            public_id = quoted(self)?;
            self.ws();
            if matches!(self.peek(), Some(b'"' | b'\'')) {
                system_id = quoted(self)?;
            }
        } else if self.starts("SYSTEM") {
            self.expect("SYSTEM")?;
            self.ws();
            system_id = quoted(self)?;
        }
        self.ws();
        if self.peek() == Some(b'[') {
            self.bump();
            self.internal_subset()?;
        }
        self.ws();
        self.expect(">")?;
        self.html_entities = HTML_ENTITY_PUBLIC_IDS.contains(&public_id.as_str());
        let d = self.doc.new_node(NodeData::Doctype {
            name,
            public_id,
            system_id,
        });
        let root = self.doc.root;
        self.doc.append(root, d);
        Ok(())
    }

    /// Internal DTD subset: only `<!ENTITY name "value">` is interpreted.
    fn internal_subset(&mut self) -> Result<(), ParseError> {
        loop {
            self.ws();
            match self.peek() {
                None => return err(self, "unterminated internal subset"),
                Some(b']') => {
                    self.bump();
                    return Ok(());
                }
                _ => {}
            }
            if self.starts("<!--") {
                self.expect("<!--")?;
                self.until("-->", "comment")?;
            } else if self.starts("<?") {
                self.expect("<?")?;
                self.until("?>", "processing instruction")?;
            } else if self.starts("<!ENTITY") {
                self.expect("<!ENTITY")?;
                self.ws();
                let pe = self.peek() == Some(b'%');
                if pe {
                    self.bump();
                    self.ws();
                }
                let n = self.name()?;
                self.ws();
                let v = match self.peek() {
                    Some(q @ (b'"' | b'\'')) => {
                        self.bump();
                        let start = self.i;
                        while self.peek().is_some_and(|b| b != q) {
                            self.bump();
                        }
                        let s = self.src[start..self.i].to_string();
                        self.bump();
                        Some(s)
                    }
                    _ => None,
                };
                self.until(">", "entity declaration")?;
                if let (false, Some(v)) = (pe, v) {
                    self.entities.entry(n).or_insert(v);
                }
            } else if self.starts("<!") {
                // ELEMENT / ATTLIST / NOTATION: skipped, honoring quoted '>'.
                self.expect("<!")?;
                loop {
                    match self.peek() {
                        None => return err(self, "unterminated declaration"),
                        Some(b'>') => {
                            self.bump();
                            break;
                        }
                        Some(q @ (b'"' | b'\'')) => {
                            self.bump();
                            while self.peek().is_some_and(|b| b != q) {
                                self.bump();
                            }
                            self.bump();
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
            } else if self.peek() == Some(b'%') {
                self.until(";", "parameter entity reference")?;
            } else {
                return err(self, "unexpected content in internal subset");
            }
        }
    }

    fn element(
        &mut self,
        parent: NodeId,
        scopes: &mut Vec<Vec<(String, String)>>,
    ) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError::LimitExceeded("XML element nesting depth"));
        }
        self.expect("<")?;
        let qname = self.name()?;
        let mut raw_attrs: Vec<(String, String)> = vec![];
        loop {
            let had_ws = self.ws();
            match self.peek() {
                Some(b'>') | Some(b'/') => break,
                None => return err(self, "unterminated start tag"),
                _ if !had_ws => return err(self, "expected whitespace between attributes"),
                _ => {}
            }
            let an = self.name()?;
            self.ws();
            self.expect("=")?;
            self.ws();
            let q = match self.peek() {
                Some(q @ (b'"' | b'\'')) => q,
                _ => return err(self, "attribute value must be quoted"),
            };
            self.bump();
            let mut v = String::new();
            loop {
                match self.peek() {
                    None => return err(self, "unterminated attribute value"),
                    Some(b) if b == q => {
                        self.bump();
                        break;
                    }
                    Some(b'<') => return err(self, "'<' in attribute value"),
                    Some(b'&') => self.reference(&mut v)?,
                    Some(b'\t' | b'\n' | b'\r') => {
                        // Attribute-value normalization (XML 3.3.3); CRLF is one space.
                        if self.peek() == Some(b'\r') && self.s.get(self.i + 1) == Some(&b'\n') {
                            self.bump();
                        }
                        self.bump();
                        v.push(' ');
                    }
                    _ => v.push(self.bump().unwrap()),
                }
            }
            if raw_attrs.iter().any(|(n, _)| *n == an) {
                return err(self, &format!("duplicate attribute {an}"));
            }
            raw_attrs.push((an, v));
        }
        // Namespace declarations of this element.
        let mut scope = vec![];
        for (n, v) in &raw_attrs {
            if n == "xmlns" {
                scope.push((String::new(), v.clone()));
            } else if let Some(p) = n.strip_prefix("xmlns:") {
                if v.is_empty() {
                    return err(self, "empty namespace for a prefix");
                }
                scope.push((p.to_string(), v.clone()));
            }
        }
        scopes.push(scope);
        let lookup = |scopes: &Vec<Vec<(String, String)>>, prefix: &str| -> Option<String> {
            if prefix == "xml" {
                return Some(XML_NS.into());
            }
            for s in scopes.iter().rev() {
                if let Some((_, u)) = s.iter().find(|(p, _)| p == prefix) {
                    return Some(u.clone());
                }
            }
            None
        };
        let (prefix, local) = match qname.split_once(':') {
            Some((p, l)) => (p.to_string(), l.to_string()),
            None => (String::new(), qname.clone()),
        };
        let uri = match lookup(scopes, &prefix) {
            Some(u) => u,
            None if prefix.is_empty() => String::new(),
            None => return err(self, &format!("unbound namespace prefix {prefix}")),
        };
        for (n, _) in &raw_attrs {
            if let Some((p, _)) = n.split_once(':') {
                if p != "xmlns" && lookup(scopes, p).is_none() {
                    return err(self, &format!("unbound namespace prefix {p}"));
                }
            }
        }
        let ns = match uri.as_str() {
            XHTML_NS => Ns::Html,
            SVG_NS => Ns::Svg,
            MATHML_NS => Ns::MathMl,
            _ => Ns::Other,
        };
        let el = self.doc.new_node(NodeData::Element {
            name: local,
            attrs: raw_attrs,
            ns,
        });
        self.doc.append(parent, el);
        if self.peek() == Some(b'/') {
            self.expect("/>")?;
            scopes.pop();
            self.depth -= 1;
            return Ok(());
        }
        self.expect(">")?;
        self.content(el, scopes)?;
        self.expect("</")?;
        let end = self.name()?;
        if end != qname {
            return err(self, &format!("end tag </{end}> does not match <{qname}>"));
        }
        self.ws();
        self.expect(">")?;
        scopes.pop();
        self.depth -= 1;
        Ok(())
    }

    fn content(
        &mut self,
        parent: NodeId,
        scopes: &mut Vec<Vec<(String, String)>>,
    ) -> Result<(), ParseError> {
        let mut text = String::new();
        let flush = |p: &mut P, text: &mut String| {
            if !text.is_empty() {
                let t = p.doc.new_node(NodeData::Text(std::mem::take(text)));
                p.doc.append(parent, t);
            }
        };
        loop {
            match self.peek() {
                None => return err(self, "unexpected end of document"),
                Some(b'<') => {
                    if self.starts("</") {
                        flush(self, &mut text);
                        return Ok(());
                    } else if self.starts("<![CDATA[") {
                        self.expect("<![CDATA[")?;
                        let s = self.until("]]>", "CDATA section")?;
                        text.push_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
                    } else if self.starts("<!--") {
                        flush(self, &mut text);
                        self.comment(parent)?;
                    } else if self.starts("<?") {
                        flush(self, &mut text);
                        self.pi(parent)?;
                    } else if self.starts("<!") {
                        return err(self, "markup declaration inside content");
                    } else {
                        flush(self, &mut text);
                        self.element(parent, scopes)?;
                    }
                }
                Some(b'&') => self.reference(&mut text)?,
                Some(b'\r') => {
                    self.bump();
                    if self.peek() == Some(b'\n') {
                        self.bump();
                    }
                    text.push('\n');
                }
                Some(b']') if self.starts("]]>") => return err(self, "']]>' in content"),
                _ => text.push(self.bump().unwrap()),
            }
            if text.len() > self.limits.max_token_len {
                return Err(ParseError::LimitExceeded("XML text node length"));
            }
        }
    }

    fn comment(&mut self, parent: NodeId) -> Result<(), ParseError> {
        self.expect("<!--")?;
        let c = self.until("-->", "comment")?;
        if c.contains("--") || c.ends_with('-') {
            return err(self, "'--' inside comment");
        }
        let n = self.doc.new_node(NodeData::Comment(c));
        self.doc.append(parent, n);
        Ok(())
    }

    fn pi(&mut self, parent: NodeId) -> Result<(), ParseError> {
        self.expect("<?")?;
        let target = self.name()?;
        if target.eq_ignore_ascii_case("xml") {
            return err(self, "misplaced XML declaration");
        }
        self.ws();
        let data = self.until("?>", "processing instruction")?;
        let n = self
            .doc
            .new_node(NodeData::ProcessingInstruction { target, data });
        self.doc.append(parent, n);
        Ok(())
    }
}

/// Parse a complete XML document.
pub fn parse_xml(input: &str, limits: Limits) -> Result<Document, ParseError> {
    if input.len() > limits.max_input {
        return Err(ParseError::LimitExceeded("input size"));
    }
    let src = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut p = P {
        s: src.as_bytes(),
        src,
        i: 0,
        line: 1,
        doc: Document::new(),
        html_entities: false,
        entities: HashMap::new(),
        depth: 0,
        limits,
    };
    p.doc.mode = QuirksMode::NoQuirks;
    if p.starts("<?xml")
        && p.s
            .get(5)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'?')
    {
        p.expect("<?xml")?;
        let decl = p.until("?>", "XML declaration")?;
        if let Some(k) = decl.find("encoding") {
            let rest = &decl[k + 8..];
            let enc: String = rest
                .chars()
                .skip_while(|c| *c != '"' && *c != '\'')
                .skip(1)
                .take_while(|c| *c != '"' && *c != '\'')
                .collect();
            if !enc.eq_ignore_ascii_case("utf-8") && !enc.eq_ignore_ascii_case("us-ascii") {
                return Err(ParseError::Unsupported("XML encodings other than UTF-8"));
            }
        }
    }
    let root = p.doc.root;
    let mut seen_root = false;
    let mut scopes = vec![];
    loop {
        p.ws();
        if p.peek().is_none() {
            break;
        }
        if p.starts("<!--") {
            p.comment(root)?;
        } else if p.starts("<?") {
            p.pi(root)?;
        } else if p.starts("<!DOCTYPE") {
            if seen_root {
                return err(&p, "DOCTYPE after the root element");
            }
            p.doctype()?;
        } else if p.peek() == Some(b'<') {
            if seen_root {
                return err(&p, "content after the root element");
            }
            p.element(root, &mut scopes)?;
            seen_root = true;
        } else {
            return err(&p, "text outside the root element");
        }
    }
    if !seen_root {
        return err(&p, "no root element");
    }
    Ok(p.doc)
}
