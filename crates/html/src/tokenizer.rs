//! WHATWG HTML tokenizer (Living Standard section 13.2.5), all states.
//! Parse errors are not reported (they do not affect the token stream).
use crate::{entities, Error, Limits, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    TagOpen,
    EndTagOpen,
    TagName,
    RcdataLt,
    RcdataEndTagOpen,
    RcdataEndTagName,
    RawtextLt,
    RawtextEndTagOpen,
    RawtextEndTagName,
    ScriptLt,
    ScriptEndTagOpen,
    ScriptEndTagName,
    ScriptEscapeStart,
    ScriptEscapeStartDash,
    ScriptEscaped,
    ScriptEscapedDash,
    ScriptEscapedDashDash,
    ScriptEscapedLt,
    ScriptEscapedEndTagOpen,
    ScriptEscapedEndTagName,
    ScriptDoubleEscapeStart,
    ScriptDoubleEscaped,
    ScriptDoubleEscapedDash,
    ScriptDoubleEscapedDashDash,
    ScriptDoubleEscapedLt,
    ScriptDoubleEscapeEnd,
    BeforeAttrName,
    AttrName,
    AfterAttrName,
    BeforeAttrValue,
    AttrValueDq,
    AttrValueSq,
    AttrValueUnq,
    AfterAttrValueQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclarationOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLt,
    CommentLtBang,
    CommentLtBangDash,
    CommentLtBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    AfterDoctypePublicKeyword,
    BeforeDoctypePublicId,
    DoctypePublicIdDq,
    DoctypePublicIdSq,
    AfterDoctypePublicId,
    BetweenDoctypePublicAndSystem,
    AfterDoctypeSystemKeyword,
    BeforeDoctypeSystemId,
    DoctypeSystemIdDq,
    DoctypeSystemIdSq,
    AfterDoctypeSystemId,
    BogusDoctype,
    CdataSection,
    CdataSectionBracket,
    CdataSectionEnd,
    PiOpen,
    PiTarget,
    AfterPiTarget,
    PiData,
    PiQuestionable,
    CharRef,
    NamedCharRef,
    AmbiguousAmpersand,
    NumericCharRef,
    HexCharRefStart,
    DecimalCharRefStart,
    HexCharRef,
    DecimalCharRef,
    NumericCharRefEnd,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub initial: Option<State>,
    pub last_start_tag: Option<String>,
    /// Switch to RCDATA/RAWTEXT/script/PLAINTEXT after emitting the corresponding start tags
    /// (approximation of tree-builder control; HTML namespace only).
    pub auto_raw_text: bool,
    /// `<![CDATA[` starts a CDATA section (adjusted current node in foreign content).
    pub cdata_allowed: bool,
}

const C1: [(u32, u32); 27] = [
    (0x80, 0x20AC),
    (0x82, 0x201A),
    (0x83, 0x0192),
    (0x84, 0x201E),
    (0x85, 0x2026),
    (0x86, 0x2020),
    (0x87, 0x2021),
    (0x88, 0x02C6),
    (0x89, 0x2030),
    (0x8A, 0x0160),
    (0x8B, 0x2039),
    (0x8C, 0x0152),
    (0x8E, 0x017D),
    (0x91, 0x2018),
    (0x92, 0x2019),
    (0x93, 0x201C),
    (0x94, 0x201D),
    (0x95, 0x2022),
    (0x96, 0x2013),
    (0x97, 0x2014),
    (0x98, 0x02DC),
    (0x99, 0x2122),
    (0x9A, 0x0161),
    (0x9B, 0x203A),
    (0x9C, 0x0153),
    (0x9E, 0x017E),
    (0x9F, 0x0178),
];

struct Tag {
    end: bool,
    name: String,
    attrs: Vec<(String, String)>,
    self_closing: bool,
}

struct Doc {
    name: Option<String>,
    public: Option<String>,
    system: Option<String>,
    quirks: bool,
}

pub struct Tokenizer {
    c: Vec<char>,
    i: usize,
    state: State,
    ret: State,
    out: std::collections::VecDeque<Token>,
    emitted: usize,
    done: bool,
    /// See `Options::auto_raw_text`.
    pub auto_raw_text: bool,
    /// See `Options::cdata_allowed`; the tree builder updates it before each token.
    pub cdata_allowed: bool,
    text: String,
    tag: Tag,
    comment: String,
    doc: Doc,
    tmp: String,
    code: u32,
    pi_target: String,
    pi_data: String,
    last_start: Option<String>,
    limits: Limits,
}

fn ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | ' ')
}

impl Tokenizer {
    fn next(&mut self) -> Option<char> {
        let c = self.c.get(self.i).copied();
        self.i += 1;
        c
    }
    fn reconsume(&mut self, s: State) {
        self.i -= 1;
        self.state = s;
    }
    fn chr(&mut self, c: char) -> Result<(), Error> {
        self.text.push(c);
        if self.text.len() > self.limits.max_token_len {
            return Err(Error::LimitExceeded("token length"));
        }
        Ok(())
    }
    fn chrs(&mut self, s: &str) -> Result<(), Error> {
        for c in s.chars() {
            self.chr(c)?;
        }
        Ok(())
    }
    fn push(&mut self, t: Token) -> Result<(), Error> {
        if self.emitted >= self.limits.max_tokens {
            return Err(Error::LimitExceeded("tokens"));
        }
        self.emitted += 1;
        self.out.push_back(t);
        Ok(())
    }
    fn flush_text(&mut self) -> Result<(), Error> {
        if !self.text.is_empty() {
            let t = std::mem::take(&mut self.text);
            self.push(Token::Text(t))?;
        }
        Ok(())
    }
    fn new_tag(&mut self, end: bool) {
        self.tag = Tag {
            end,
            name: String::new(),
            attrs: vec![],
            self_closing: false,
        };
    }
    fn grow(&self, n: usize) -> Result<(), Error> {
        if n > self.limits.max_token_len {
            return Err(Error::LimitExceeded("token length"));
        }
        Ok(())
    }
    fn tag_name_push(&mut self, c: char) -> Result<(), Error> {
        self.tag.name.push(c);
        self.grow(self.tag.name.len())
    }
    fn attr_name_push(&mut self, c: char) -> Result<(), Error> {
        let a = self.tag.attrs.last_mut().unwrap();
        a.0.push(c);
        let n = a.0.len();
        self.grow(n)
    }
    fn attr_value_push(&mut self, c: char) -> Result<(), Error> {
        let a = self.tag.attrs.last_mut().unwrap();
        a.1.push(c);
        let n = a.1.len();
        self.grow(n)
    }
    fn emit_tag(&mut self) -> Result<(), Error> {
        self.flush_text()?;
        let t = std::mem::replace(
            &mut self.tag,
            Tag {
                end: false,
                name: String::new(),
                attrs: vec![],
                self_closing: false,
            },
        );
        if t.end {
            self.push(Token::EndTag(t.name))?;
            return Ok(());
        }
        let mut attrs: Vec<(String, String)> = vec![];
        for (k, v) in t.attrs {
            if !attrs.iter().any(|(a, _)| *a == k) {
                attrs.push((k, v));
            }
        }
        self.last_start = Some(t.name.clone());
        if self.auto_raw_text {
            self.state = match t.name.as_str() {
                "title" | "textarea" => State::Rcdata,
                "style" | "xmp" | "iframe" | "noembed" | "noframes" => State::Rawtext,
                "script" => State::ScriptData,
                "plaintext" => State::Plaintext,
                _ => self.state,
            };
        }
        self.push(Token::StartTag {
            name: t.name,
            attrs,
            self_closing: t.self_closing,
        })
    }
    fn emit_pi(&mut self) -> Result<(), Error> {
        self.flush_text()?;
        let target = std::mem::take(&mut self.pi_target);
        let data = std::mem::take(&mut self.pi_data);
        self.push(Token::ProcessingInstruction { target, data })
    }
    fn emit_comment(&mut self) -> Result<(), Error> {
        self.flush_text()?;
        let c = std::mem::take(&mut self.comment);
        self.push(Token::Comment(c))
    }
    fn emit_doctype(&mut self) -> Result<(), Error> {
        self.flush_text()?;
        let d = std::mem::replace(
            &mut self.doc,
            Doc {
                name: None,
                public: None,
                system: None,
                quirks: false,
            },
        );
        self.push(Token::Doctype {
            name: d.name,
            public_id: d.public,
            system_id: d.system,
            force_quirks: d.quirks,
        })
    }
    fn comment_push(&mut self, s: &str) -> Result<(), Error> {
        self.comment.push_str(s);
        self.grow(self.comment.len())
    }
    fn appropriate(&self) -> bool {
        self.last_start.as_deref() == Some(self.tag.name.as_str())
    }
    fn in_attr(&self) -> bool {
        matches!(
            self.ret,
            State::AttrValueDq | State::AttrValueSq | State::AttrValueUnq
        )
    }
    fn flush_charref(&mut self) -> Result<(), Error> {
        let t = std::mem::take(&mut self.tmp);
        if self.in_attr() {
            for c in t.chars() {
                self.attr_value_push(c)?;
            }
        } else {
            self.chrs(&t)?;
        }
        Ok(())
    }
    fn starts_with_ci(&self, s: &str) -> bool {
        let k = s.len();
        self.i + k <= self.c.len()
            && self.c[self.i..self.i + k]
                .iter()
                .zip(s.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b))
    }
    fn starts_with(&self, s: &str) -> bool {
        let k = s.chars().count();
        self.i + k <= self.c.len() && self.c[self.i..self.i + k].iter().copied().eq(s.chars())
    }

    /// Shared logic for the RCDATA/RAWTEXT/script(-escaped) end tag name states.
    fn end_tag_name(&mut self, c: Option<char>, fallback: State) -> Result<(), Error> {
        match c {
            Some(c) if ws(c) && self.appropriate() => self.state = State::BeforeAttrName,
            Some('/') if self.appropriate() => self.state = State::SelfClosingStartTag,
            Some('>') if self.appropriate() => {
                self.state = State::Data;
                self.emit_tag()?;
            }
            Some(c) if c.is_ascii_alphabetic() => {
                self.tag_name_push(c.to_ascii_lowercase())?;
                self.tmp.push(c);
            }
            _ => {
                self.chrs("</")?;
                let t = std::mem::take(&mut self.tmp);
                self.chrs(&t)?;
                self.reconsume(fallback);
            }
        }
        Ok(())
    }

    fn eof(&mut self) -> Result<(), Error> {
        self.done = true;
        self.flush_text()
    }

    /// Switch state (tree builder control, e.g. RCDATA after `<title>`).
    pub fn set_state(&mut self, s: State) {
        self.state = s;
    }

    /// Next token, or None at end of input.
    pub fn next_token(&mut self) -> Result<Option<Token>, Error> {
        if self.out.is_empty() && !self.done {
            self.run()?;
        }
        Ok(self.out.pop_front())
    }

    pub fn new(input: &str, limits: Limits, opts: &Options) -> Result<Self, Error> {
        if input.len() > limits.max_input {
            return Err(Error::LimitExceeded("input"));
        }
        Ok(Tokenizer {
            c: preprocess(input),
            i: 0,
            state: opts.initial.unwrap_or(State::Data),
            ret: State::Data,
            out: Default::default(),
            emitted: 0,
            done: false,
            auto_raw_text: opts.auto_raw_text,
            cdata_allowed: opts.cdata_allowed,
            text: String::new(),
            tag: Tag {
                end: false,
                name: String::new(),
                attrs: vec![],
                self_closing: false,
            },
            comment: String::new(),
            doc: Doc {
                name: None,
                public: None,
                system: None,
                quirks: false,
            },
            tmp: String::new(),
            code: 0,
            pi_target: String::new(),
            pi_data: String::new(),
            last_start: opts.last_start_tag.clone(),
            limits,
        })
    }

    fn run(&mut self) -> Result<(), Error> {
        use State::*;
        loop {
            if !self.out.is_empty() || self.done {
                return Ok(());
            }
            match self.state {
                Data => match self.next() {
                    Some('&') => {
                        self.ret = Data;
                        self.state = CharRef;
                    }
                    Some('<') => self.state = TagOpen,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                Rcdata => match self.next() {
                    Some('&') => {
                        self.ret = Rcdata;
                        self.state = CharRef;
                    }
                    Some('<') => self.state = RcdataLt,
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                Rawtext => match self.next() {
                    Some('<') => self.state = RawtextLt,
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                ScriptData => match self.next() {
                    Some('<') => self.state = ScriptLt,
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                Plaintext => match self.next() {
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                TagOpen => match self.next() {
                    Some('!') => self.state = MarkupDeclarationOpen,
                    Some('/') => self.state = EndTagOpen,
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.new_tag(false);
                        self.reconsume(TagName);
                    }
                    Some('?') => {
                        self.tmp.clear();
                        self.state = PiOpen;
                    }
                    None => {
                        self.chr('<')?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.chr('<')?;
                        self.reconsume(Data);
                    }
                },
                EndTagOpen => match self.next() {
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.new_tag(true);
                        self.reconsume(TagName);
                    }
                    Some('>') => self.state = Data,
                    None => {
                        self.chrs("</")?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.comment.clear();
                        self.reconsume(BogusComment);
                    }
                },
                TagName => match self.next() {
                    Some(c) if ws(c) => self.state = BeforeAttrName,
                    Some('/') => self.state = SelfClosingStartTag,
                    Some('>') => {
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    Some('\0') => self.tag_name_push('\u{FFFD}')?,
                    Some(c) => self.tag_name_push(c.to_ascii_lowercase())?,
                    None => return self.eof(),
                },
                RcdataLt | RawtextLt => {
                    let base = if self.state == RcdataLt {
                        Rcdata
                    } else {
                        Rawtext
                    };
                    match self.next() {
                        Some('/') => {
                            self.tmp.clear();
                            self.state = if base == Rcdata {
                                RcdataEndTagOpen
                            } else {
                                RawtextEndTagOpen
                            };
                        }
                        _ => {
                            self.chr('<')?;
                            self.reconsume(base);
                        }
                    }
                }
                RcdataEndTagOpen
                | RawtextEndTagOpen
                | ScriptEndTagOpen
                | ScriptEscapedEndTagOpen => {
                    let (base, name) = match self.state {
                        RcdataEndTagOpen => (Rcdata, RcdataEndTagName),
                        RawtextEndTagOpen => (Rawtext, RawtextEndTagName),
                        ScriptEndTagOpen => (ScriptData, ScriptEndTagName),
                        _ => (ScriptEscaped, ScriptEscapedEndTagName),
                    };
                    match self.next() {
                        Some(c) if c.is_ascii_alphabetic() => {
                            self.new_tag(true);
                            self.reconsume(name);
                        }
                        _ => {
                            self.chrs("</")?;
                            self.reconsume(base);
                        }
                    }
                }
                RcdataEndTagName => {
                    let c = self.next();
                    self.end_tag_name(c, Rcdata)?;
                }
                RawtextEndTagName => {
                    let c = self.next();
                    self.end_tag_name(c, Rawtext)?;
                }
                ScriptEndTagName => {
                    let c = self.next();
                    self.end_tag_name(c, ScriptData)?;
                }
                ScriptEscapedEndTagName => {
                    let c = self.next();
                    self.end_tag_name(c, ScriptEscaped)?;
                }
                ScriptLt => match self.next() {
                    Some('/') => {
                        self.tmp.clear();
                        self.state = ScriptEndTagOpen;
                    }
                    Some('!') => {
                        self.state = ScriptEscapeStart;
                        self.chrs("<!")?;
                    }
                    _ => {
                        self.chr('<')?;
                        self.reconsume(ScriptData);
                    }
                },
                ScriptEscapeStart => match self.next() {
                    Some('-') => {
                        self.state = ScriptEscapeStartDash;
                        self.chr('-')?;
                    }
                    _ => self.reconsume(ScriptData),
                },
                ScriptEscapeStartDash => match self.next() {
                    Some('-') => {
                        self.state = ScriptEscapedDashDash;
                        self.chr('-')?;
                    }
                    _ => self.reconsume(ScriptData),
                },
                ScriptEscaped => match self.next() {
                    Some('-') => {
                        self.state = ScriptEscapedDash;
                        self.chr('-')?;
                    }
                    Some('<') => self.state = ScriptEscapedLt,
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                ScriptEscapedDash => match self.next() {
                    Some('-') => {
                        self.state = ScriptEscapedDashDash;
                        self.chr('-')?;
                    }
                    Some('<') => self.state = ScriptEscapedLt,
                    Some('\0') => {
                        self.state = ScriptEscaped;
                        self.chr('\u{FFFD}')?;
                    }
                    Some(c) => {
                        self.state = ScriptEscaped;
                        self.chr(c)?;
                    }
                    None => return self.eof(),
                },
                ScriptEscapedDashDash => match self.next() {
                    Some('-') => self.chr('-')?,
                    Some('<') => self.state = ScriptEscapedLt,
                    Some('>') => {
                        self.state = ScriptData;
                        self.chr('>')?;
                    }
                    Some('\0') => {
                        self.state = ScriptEscaped;
                        self.chr('\u{FFFD}')?;
                    }
                    Some(c) => {
                        self.state = ScriptEscaped;
                        self.chr(c)?;
                    }
                    None => return self.eof(),
                },
                ScriptEscapedLt => match self.next() {
                    Some('/') => {
                        self.tmp.clear();
                        self.state = ScriptEscapedEndTagOpen;
                    }
                    Some(c) if c.is_ascii_alphabetic() => {
                        self.tmp.clear();
                        self.chr('<')?;
                        self.reconsume(ScriptDoubleEscapeStart);
                    }
                    _ => {
                        self.chr('<')?;
                        self.reconsume(ScriptEscaped);
                    }
                },
                ScriptDoubleEscapeStart | ScriptDoubleEscapeEnd => {
                    let start = self.state == ScriptDoubleEscapeStart;
                    let (fallback, yes, no) = if start {
                        (ScriptEscaped, ScriptDoubleEscaped, ScriptEscaped)
                    } else {
                        (ScriptDoubleEscaped, ScriptEscaped, ScriptDoubleEscaped)
                    };
                    match self.next() {
                        Some(c) if ws(c) || c == '/' || c == '>' => {
                            self.state = if self.tmp == "script" { yes } else { no };
                            self.chr(c)?;
                        }
                        Some(c) if c.is_ascii_alphabetic() => {
                            self.tmp.push(c.to_ascii_lowercase());
                            self.chr(c)?;
                        }
                        _ => self.reconsume(fallback),
                    }
                }
                ScriptDoubleEscaped => match self.next() {
                    Some('-') => {
                        self.state = ScriptDoubleEscapedDash;
                        self.chr('-')?;
                    }
                    Some('<') => {
                        self.state = ScriptDoubleEscapedLt;
                        self.chr('<')?;
                    }
                    Some('\0') => self.chr('\u{FFFD}')?,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                ScriptDoubleEscapedDash => match self.next() {
                    Some('-') => {
                        self.state = ScriptDoubleEscapedDashDash;
                        self.chr('-')?;
                    }
                    Some('<') => {
                        self.state = ScriptDoubleEscapedLt;
                        self.chr('<')?;
                    }
                    Some('\0') => {
                        self.state = ScriptDoubleEscaped;
                        self.chr('\u{FFFD}')?;
                    }
                    Some(c) => {
                        self.state = ScriptDoubleEscaped;
                        self.chr(c)?;
                    }
                    None => return self.eof(),
                },
                ScriptDoubleEscapedDashDash => match self.next() {
                    Some('-') => self.chr('-')?,
                    Some('<') => {
                        self.state = ScriptDoubleEscapedLt;
                        self.chr('<')?;
                    }
                    Some('>') => {
                        self.state = ScriptData;
                        self.chr('>')?;
                    }
                    Some('\0') => {
                        self.state = ScriptDoubleEscaped;
                        self.chr('\u{FFFD}')?;
                    }
                    Some(c) => {
                        self.state = ScriptDoubleEscaped;
                        self.chr(c)?;
                    }
                    None => return self.eof(),
                },
                ScriptDoubleEscapedLt => match self.next() {
                    Some('/') => {
                        self.tmp.clear();
                        self.state = ScriptDoubleEscapeEnd;
                        self.chr('/')?;
                    }
                    _ => self.reconsume(ScriptDoubleEscaped),
                },
                BeforeAttrName => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('/') | Some('>') | None => self.reconsume(AfterAttrName),
                    Some('=') => {
                        self.tag.attrs.push(("=".into(), String::new()));
                        self.state = AttrName;
                    }
                    Some(_) => {
                        self.tag.attrs.push((String::new(), String::new()));
                        self.reconsume(AttrName);
                    }
                },
                AttrName => match self.next() {
                    Some(c) if ws(c) || c == '/' || c == '>' => self.reconsume(AfterAttrName),
                    None => self.reconsume(AfterAttrName),
                    Some('=') => self.state = BeforeAttrValue,
                    Some('\0') => self.attr_name_push('\u{FFFD}')?,
                    Some(c) => self.attr_name_push(c.to_ascii_lowercase())?,
                },
                AfterAttrName => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('/') => self.state = SelfClosingStartTag,
                    Some('=') => self.state = BeforeAttrValue,
                    Some('>') => {
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    None => return self.eof(),
                    Some(_) => {
                        self.tag.attrs.push((String::new(), String::new()));
                        self.reconsume(AttrName);
                    }
                },
                BeforeAttrValue => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('"') => self.state = AttrValueDq,
                    Some('\'') => self.state = AttrValueSq,
                    Some('>') => {
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    _ => self.reconsume(AttrValueUnq),
                },
                AttrValueDq | AttrValueSq => {
                    let q = if self.state == AttrValueDq { '"' } else { '\'' };
                    match self.next() {
                        Some(c) if c == q => self.state = AfterAttrValueQuoted,
                        Some('&') => {
                            self.ret = self.state;
                            self.state = CharRef;
                        }
                        Some('\0') => self.attr_value_push('\u{FFFD}')?,
                        Some(c) => self.attr_value_push(c)?,
                        None => return self.eof(),
                    }
                }
                AttrValueUnq => match self.next() {
                    Some(c) if ws(c) => self.state = BeforeAttrName,
                    Some('&') => {
                        self.ret = AttrValueUnq;
                        self.state = CharRef;
                    }
                    Some('>') => {
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    Some('\0') => self.attr_value_push('\u{FFFD}')?,
                    Some(c) => self.attr_value_push(c)?,
                    None => return self.eof(),
                },
                AfterAttrValueQuoted => match self.next() {
                    Some(c) if ws(c) => self.state = BeforeAttrName,
                    Some('/') => self.state = SelfClosingStartTag,
                    Some('>') => {
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    None => return self.eof(),
                    Some(_) => self.reconsume(BeforeAttrName),
                },
                SelfClosingStartTag => match self.next() {
                    Some('>') => {
                        self.tag.self_closing = true;
                        self.state = Data;
                        self.emit_tag()?;
                    }
                    None => return self.eof(),
                    Some(_) => self.reconsume(BeforeAttrName),
                },
                BogusComment => match self.next() {
                    Some('>') => {
                        self.state = Data;
                        self.emit_comment()?;
                    }
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                    Some('\0') => self.comment_push("\u{FFFD}")?,
                    Some(c) => self.comment_push(c.encode_utf8(&mut [0; 4]))?,
                },
                MarkupDeclarationOpen => {
                    if self.starts_with("--") {
                        self.i += 2;
                        self.comment.clear();
                        self.state = CommentStart;
                    } else if self.starts_with_ci("doctype") {
                        self.i += 7;
                        self.state = Doctype;
                    } else if self.starts_with("[CDATA[") {
                        self.i += 7;
                        if self.cdata_allowed {
                            self.state = CdataSection;
                        } else {
                            self.comment = "[CDATA[".into();
                            self.state = BogusComment;
                        }
                    } else {
                        self.comment.clear();
                        self.state = BogusComment;
                    }
                }
                CommentStart => match self.next() {
                    Some('-') => self.state = CommentStartDash,
                    Some('>') => {
                        self.state = Data;
                        self.emit_comment()?;
                    }
                    _ => self.reconsume(Comment),
                },
                CommentStartDash => match self.next() {
                    Some('-') => self.state = CommentEnd,
                    Some('>') => {
                        self.state = Data;
                        self.emit_comment()?;
                    }
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.comment_push("-")?;
                        self.reconsume(Comment);
                    }
                },
                Comment => match self.next() {
                    Some('<') => {
                        self.comment_push("<")?;
                        self.state = CommentLt;
                    }
                    Some('-') => self.state = CommentEndDash,
                    Some('\0') => self.comment_push("\u{FFFD}")?,
                    Some(c) => self.comment_push(c.encode_utf8(&mut [0; 4]))?,
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                },
                CommentLt => match self.next() {
                    Some('!') => {
                        self.comment_push("!")?;
                        self.state = CommentLtBang;
                    }
                    Some('<') => self.comment_push("<")?,
                    _ => self.reconsume(Comment),
                },
                CommentLtBang => match self.next() {
                    Some('-') => self.state = CommentLtBangDash,
                    _ => self.reconsume(Comment),
                },
                CommentLtBangDash => match self.next() {
                    Some('-') => self.state = CommentLtBangDashDash,
                    _ => self.reconsume(CommentEndDash),
                },
                CommentLtBangDashDash => {
                    self.next();
                    self.reconsume(CommentEnd);
                }
                CommentEndDash => match self.next() {
                    Some('-') => self.state = CommentEnd,
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.comment_push("-")?;
                        self.reconsume(Comment);
                    }
                },
                CommentEnd => match self.next() {
                    Some('>') => {
                        self.state = Data;
                        self.emit_comment()?;
                    }
                    Some('!') => self.state = CommentEndBang,
                    Some('-') => self.comment_push("-")?,
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.comment_push("--")?;
                        self.reconsume(Comment);
                    }
                },
                CommentEndBang => match self.next() {
                    Some('-') => {
                        self.comment_push("--!")?;
                        self.state = CommentEndDash;
                    }
                    Some('>') => {
                        self.state = Data;
                        self.emit_comment()?;
                    }
                    None => {
                        self.emit_comment()?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.comment_push("--!")?;
                        self.reconsume(Comment);
                    }
                },
                Doctype => match self.next() {
                    Some(c) if ws(c) => self.state = BeforeDoctypeName,
                    Some('>') => self.reconsume(BeforeDoctypeName),
                    None => {
                        self.doc = Doc {
                            name: None,
                            public: None,
                            system: None,
                            quirks: true,
                        };
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(_) => self.reconsume(BeforeDoctypeName),
                },
                BeforeDoctypeName => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('>') => {
                        self.doc = Doc {
                            name: None,
                            public: None,
                            system: None,
                            quirks: true,
                        };
                        self.state = Data;
                        self.emit_doctype()?;
                    }
                    None => {
                        self.doc = Doc {
                            name: None,
                            public: None,
                            system: None,
                            quirks: true,
                        };
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(c) => {
                        let c = if c == '\0' {
                            '\u{FFFD}'
                        } else {
                            c.to_ascii_lowercase()
                        };
                        self.doc = Doc {
                            name: Some(c.to_string()),
                            public: None,
                            system: None,
                            quirks: false,
                        };
                        self.state = DoctypeName;
                    }
                },
                DoctypeName => match self.next() {
                    Some(c) if ws(c) => self.state = AfterDoctypeName,
                    Some('>') => {
                        self.state = Data;
                        self.emit_doctype()?;
                    }
                    None => {
                        self.doc.quirks = true;
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(c) => {
                        let c = if c == '\0' {
                            '\u{FFFD}'
                        } else {
                            c.to_ascii_lowercase()
                        };
                        let n = self.doc.name.get_or_insert_with(String::new);
                        n.push(c);
                        let l = n.len();
                        self.grow(l)?;
                    }
                },
                AfterDoctypeName => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('>') => {
                        self.state = Data;
                        self.emit_doctype()?;
                    }
                    None => {
                        self.doc.quirks = true;
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(_) => {
                        self.i -= 1;
                        if self.starts_with_ci("public") {
                            self.i += 6;
                            self.state = AfterDoctypePublicKeyword;
                        } else if self.starts_with_ci("system") {
                            self.i += 6;
                            self.state = AfterDoctypeSystemKeyword;
                        } else {
                            self.doc.quirks = true;
                            self.state = BogusDoctype;
                        }
                    }
                },
                AfterDoctypePublicKeyword
                | BeforeDoctypePublicId
                | AfterDoctypeSystemKeyword
                | BeforeDoctypeSystemId => {
                    let public = matches!(
                        self.state,
                        AfterDoctypePublicKeyword | BeforeDoctypePublicId
                    );
                    let keyword = matches!(
                        self.state,
                        AfterDoctypePublicKeyword | AfterDoctypeSystemKeyword
                    );
                    match self.next() {
                        Some(c) if ws(c) => {
                            if keyword {
                                self.state = if public {
                                    BeforeDoctypePublicId
                                } else {
                                    BeforeDoctypeSystemId
                                };
                            }
                        }
                        Some(q @ ('"' | '\'')) => {
                            if public {
                                self.doc.public = Some(String::new());
                                self.state = if q == '"' {
                                    DoctypePublicIdDq
                                } else {
                                    DoctypePublicIdSq
                                };
                            } else {
                                self.doc.system = Some(String::new());
                                self.state = if q == '"' {
                                    DoctypeSystemIdDq
                                } else {
                                    DoctypeSystemIdSq
                                };
                            }
                        }
                        Some('>') => {
                            self.doc.quirks = true;
                            self.state = Data;
                            self.emit_doctype()?;
                        }
                        None => {
                            self.doc.quirks = true;
                            self.emit_doctype()?;
                            return self.eof();
                        }
                        Some(_) => {
                            self.doc.quirks = true;
                            self.reconsume(BogusDoctype);
                        }
                    }
                }
                DoctypePublicIdDq | DoctypePublicIdSq | DoctypeSystemIdDq | DoctypeSystemIdSq => {
                    let public = matches!(self.state, DoctypePublicIdDq | DoctypePublicIdSq);
                    let q = if matches!(self.state, DoctypePublicIdDq | DoctypeSystemIdDq) {
                        '"'
                    } else {
                        '\''
                    };
                    match self.next() {
                        Some(c) if c == q => {
                            self.state = if public {
                                AfterDoctypePublicId
                            } else {
                                AfterDoctypeSystemId
                            }
                        }
                        Some('>') => {
                            self.doc.quirks = true;
                            self.state = Data;
                            self.emit_doctype()?;
                        }
                        None => {
                            self.doc.quirks = true;
                            self.emit_doctype()?;
                            return self.eof();
                        }
                        Some(c) => {
                            let c = if c == '\0' { '\u{FFFD}' } else { c };
                            let s = if public {
                                self.doc.public.get_or_insert_with(String::new)
                            } else {
                                self.doc.system.get_or_insert_with(String::new)
                            };
                            s.push(c);
                            let l = s.len();
                            self.grow(l)?;
                        }
                    }
                }
                AfterDoctypePublicId | BetweenDoctypePublicAndSystem => {
                    let after = self.state == AfterDoctypePublicId;
                    match self.next() {
                        Some(c) if ws(c) => {
                            if after {
                                self.state = BetweenDoctypePublicAndSystem;
                            }
                        }
                        Some('>') => {
                            self.state = Data;
                            self.emit_doctype()?;
                        }
                        Some(q @ ('"' | '\'')) => {
                            self.doc.system = Some(String::new());
                            self.state = if q == '"' {
                                DoctypeSystemIdDq
                            } else {
                                DoctypeSystemIdSq
                            };
                        }
                        None => {
                            self.doc.quirks = true;
                            self.emit_doctype()?;
                            return self.eof();
                        }
                        Some(_) => {
                            self.doc.quirks = true;
                            self.reconsume(BogusDoctype);
                        }
                    }
                }
                AfterDoctypeSystemId => match self.next() {
                    Some(c) if ws(c) => {}
                    Some('>') => {
                        self.state = Data;
                        self.emit_doctype()?;
                    }
                    None => {
                        self.doc.quirks = true;
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(_) => self.reconsume(BogusDoctype),
                },
                BogusDoctype => match self.next() {
                    Some('>') => {
                        self.state = Data;
                        self.emit_doctype()?;
                    }
                    None => {
                        self.emit_doctype()?;
                        return self.eof();
                    }
                    Some(_) => {}
                },
                CdataSection => match self.next() {
                    Some(']') => self.state = CdataSectionBracket,
                    Some(c) => self.chr(c)?,
                    None => return self.eof(),
                },
                CdataSectionBracket => match self.next() {
                    Some(']') => self.state = CdataSectionEnd,
                    _ => {
                        self.chr(']')?;
                        self.reconsume(CdataSection);
                    }
                },
                CdataSectionEnd => match self.next() {
                    Some(']') => self.chr(']')?,
                    Some('>') => self.state = Data,
                    _ => {
                        self.chrs("]]")?;
                        self.reconsume(CdataSection);
                    }
                },
                PiOpen => match self.next() {
                    Some(c) if c.is_ascii_alphabetic() || c == '_' => self.reconsume(PiTarget),
                    None => return self.eof(),
                    Some(_) => {
                        self.comment = format!("?{}", self.tmp);
                        self.reconsume(BogusComment);
                    }
                },
                PiTarget => match self.next() {
                    Some(c) if ws(c) || c == '?' || c == '>' => {
                        if self.tmp.eq_ignore_ascii_case("xml")
                            || self.tmp.eq_ignore_ascii_case("xml-stylesheet")
                        {
                            self.comment = format!("?{}", self.tmp);
                            self.reconsume(BogusComment);
                        } else {
                            self.pi_target = std::mem::take(&mut self.tmp);
                            self.pi_data.clear();
                            self.reconsume(AfterPiTarget);
                        }
                    }
                    Some(c) if c.is_ascii_alphanumeric() || c == '-' || c == '_' => {
                        self.tmp.push(c);
                        self.grow(self.tmp.len())?;
                    }
                    None => return self.eof(),
                    Some(_) => {
                        self.comment = format!("?{}", self.tmp);
                        self.reconsume(BogusComment);
                    }
                },
                AfterPiTarget => match self.next() {
                    Some(c) if ws(c) => {}
                    _ => self.reconsume(PiData),
                },
                PiData => match self.next() {
                    Some('?') => self.state = PiQuestionable,
                    Some('>') => {
                        self.state = Data;
                        self.emit_pi()?;
                    }
                    None => return self.eof(),
                    Some(c) => {
                        self.pi_data.push(c);
                        self.grow(self.pi_data.len())?;
                    }
                },
                PiQuestionable => match self.next() {
                    Some('>') => {
                        self.state = Data;
                        self.emit_pi()?;
                    }
                    None => return self.eof(),
                    Some(_) => {
                        self.pi_data.push('?');
                        self.reconsume(PiData);
                    }
                },
                CharRef => {
                    self.tmp = "&".into();
                    match self.next() {
                        Some(c) if c.is_ascii_alphanumeric() => self.reconsume(NamedCharRef),
                        Some('#') => {
                            self.tmp.push('#');
                            self.state = NumericCharRef;
                        }
                        _ => {
                            self.flush_charref()?;
                            let r = self.ret;
                            self.reconsume(r);
                        }
                    }
                }
                NamedCharRef => {
                    // Longest prefix of the input that is a table entry.
                    let mut best: Option<(usize, &'static str)> = None;
                    let mut end = self.i;
                    while end < self.c.len()
                        && end - self.i < 32
                        && self.c[end].is_ascii_alphanumeric()
                    {
                        end += 1;
                    }
                    if end < self.c.len() && self.c[end] == ';' {
                        end += 1;
                    }
                    let cand: String = self.c[self.i..end].iter().collect();
                    for len in (1..=cand.len()).rev() {
                        if let Ok(k) =
                            entities::ENTITIES.binary_search_by(|(e, _)| (*e).cmp(&cand[..len]))
                        {
                            best = Some((len, entities::ENTITIES[k].1));
                            break;
                        }
                    }
                    match best {
                        Some((len, value)) => {
                            let matched = &cand[..len];
                            self.i += len;
                            let semi = matched.ends_with(';');
                            let next = self.c.get(self.i).copied();
                            if self.in_attr()
                                && !semi
                                && next.is_some_and(|n| n == '=' || n.is_ascii_alphanumeric())
                            {
                                self.tmp.push_str(matched);
                            } else {
                                self.tmp = value.to_string();
                            }
                            self.flush_charref()?;
                            self.state = self.ret;
                        }
                        None => {
                            self.flush_charref()?;
                            self.state = AmbiguousAmpersand;
                        }
                    }
                }
                AmbiguousAmpersand => match self.next() {
                    Some(c) if c.is_ascii_alphanumeric() => {
                        if self.in_attr() {
                            self.attr_value_push(c)?;
                        } else {
                            self.chr(c)?;
                        }
                    }
                    _ => {
                        let r = self.ret;
                        self.reconsume(r);
                    }
                },
                NumericCharRef => {
                    self.code = 0;
                    match self.next() {
                        Some(c @ ('x' | 'X')) => {
                            self.tmp.push(c);
                            self.state = HexCharRefStart;
                        }
                        _ => self.reconsume(DecimalCharRefStart),
                    }
                }
                HexCharRefStart | DecimalCharRefStart => {
                    let hex = self.state == HexCharRefStart;
                    match self.next() {
                        Some(c)
                            if (hex && c.is_ascii_hexdigit()) || (!hex && c.is_ascii_digit()) =>
                        {
                            self.reconsume(if hex { HexCharRef } else { DecimalCharRef })
                        }
                        _ => {
                            self.flush_charref()?;
                            let r = self.ret;
                            self.reconsume(r);
                        }
                    }
                }
                HexCharRef | DecimalCharRef => {
                    let radix = if self.state == HexCharRef { 16 } else { 10 };
                    match self.next() {
                        Some(c) if c.is_digit(radix) => {
                            self.code = self
                                .code
                                .saturating_mul(radix)
                                .saturating_add(c.to_digit(radix).unwrap())
                                .min(0x11_0000);
                        }
                        Some(';') => self.state = NumericCharRefEnd,
                        _ => self.reconsume(NumericCharRefEnd),
                    }
                }
                NumericCharRefEnd => {
                    let mut v = self.code;
                    if v == 0 || v > 0x10FFFF || (0xD800..=0xDFFF).contains(&v) {
                        v = 0xFFFD;
                    } else if let Some((_, r)) = C1.iter().find(|(k, _)| *k == v) {
                        v = *r;
                    }
                    self.tmp = char::from_u32(v).unwrap_or('\u{FFFD}').to_string();
                    self.flush_charref()?;
                    self.state = self.ret;
                }
            }
        }
    }
}

/// Normalize newlines (input stream preprocessing): CRLF and CR become LF.
fn preprocess(input: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(input.len());
    let mut it = input.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\r' {
            if it.peek() == Some(&'\n') {
                it.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

pub fn tokenize_with(input: &str, limits: Limits, opts: &Options) -> Result<Vec<Token>, Error> {
    let mut t = Tokenizer::new(input, limits, opts)?;
    let mut out = vec![];
    while let Some(tok) = t.next_token()? {
        out.push(tok);
    }
    Ok(out)
}
