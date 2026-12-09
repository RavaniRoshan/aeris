//! ECMAScript lexer (ECMA-262 section 12), on-demand so the parser can resolve `/` and template
//! continuation ambiguities. Regular expression literals are reported as unsupported.
use crate::parser::ParseError;
use crate::JsStr;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(f64),
    /// BigInt literal (12.9.3 NumericLiteral with BigIntLiteralSuffix).
    Big(crate::bigint::BigInt),
    Str(JsStr),
    /// Template chunk: cooked value (None when it contains a NotEscapeSequence, allowed only in
    /// tagged templates), raw value, and whether it ends the template or opens `${`.
    Template(Option<JsStr>, JsStr, bool),
    Punct(&'static str),
    /// RegularExpressionLiteral: body and flags (12.9.5).
    Regex(JsStr, JsStr),
    /// PrivateIdentifier `#name` (name without `#`).
    Private(String),
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub nl_before: bool,
    pub line: u32,
    /// An identifier written with `\u` escapes (cannot act as a keyword).
    pub escaped: bool,
}

/// Prefix marking an escaped identifier that spells a reserved word: it is neither the keyword
/// nor a usable identifier (12.7.1 early error), so the parser rejects it where used.
pub const ESCAPED_RESERVED: char = '\u{1}';

const PUNCTS: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=",
    "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    "<<", ">>", "**", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%",
    "&", "|", "^", "!", "~", "?", ":", "=", ".", "@", "#",
];

pub struct Lexer {
    c: Vec<char>,
    pub i: usize,
    pub line: u32,
}

fn is_id_start(c: char) -> bool {
    c == '$' || c == '_' || unicode_ident::is_xid_start(c)
}
fn is_id_part(c: char) -> bool {
    c == '$' || unicode_ident::is_xid_continue(c) || c == '\u{200c}' || c == '\u{200d}'
}
fn is_line_term(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

impl Lexer {
    pub fn new(src: &str) -> Self {
        Lexer {
            c: src.chars().collect(),
            i: 0,
            line: 1,
        }
    }
    fn peek(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }
    fn err(&self, m: &str) -> ParseError {
        ParseError::SyntaxError(m.to_string(), self.line)
    }

    /// Skip whitespace and comments; returns true if a line terminator was crossed.
    fn skip(&mut self) -> Result<bool, ParseError> {
        let mut nl = false;
        loop {
            match self.peek(0) {
                Some(c) if is_line_term(c) => {
                    nl = true;
                    if c == '\n'
                        || (c == '\r' && self.peek(1) != Some('\n'))
                        || c == '\u{2028}'
                        || c == '\u{2029}'
                    {
                        self.line += 1;
                    }
                    self.i += 1;
                }
                Some(c) if c.is_whitespace() || c == '\u{feff}' => self.i += 1,
                // Hashbang comment (12.5) at the very start of the source.
                Some('#') if self.i == 0 && self.peek(1) == Some('!') => {
                    while self.peek(0).is_some_and(|c| !is_line_term(c)) {
                        self.i += 1;
                    }
                }
                Some('/') if self.peek(1) == Some('/') => {
                    while self.peek(0).is_some_and(|c| !is_line_term(c)) {
                        self.i += 1;
                    }
                }
                Some('/') if self.peek(1) == Some('*') => {
                    self.i += 2;
                    loop {
                        match self.peek(0) {
                            None => return Err(self.err("unterminated comment")),
                            Some('*') if self.peek(1) == Some('/') => {
                                self.i += 2;
                                break;
                            }
                            Some(c) => {
                                if is_line_term(c) {
                                    nl = true;
                                    if c != '\r' || self.peek(1) != Some('\n') {
                                        self.line += 1;
                                    }
                                }
                                self.i += 1;
                            }
                        }
                    }
                }
                _ => return Ok(nl),
            }
        }
    }

    /// Next token. `regex_ok` is true where the grammar allows a RegularExpressionLiteral.
    pub fn next(&mut self, regex_ok: bool) -> Result<Token, ParseError> {
        let nl = self.skip()?;
        let line = self.line;
        let mk = |tok| {
            Ok(Token {
                tok,
                nl_before: nl,
                line,
                escaped: false,
            })
        };
        let Some(c) = self.peek(0) else {
            return mk(Tok::Eof);
        };
        if c == '#' && self.peek(1).is_some_and(|d| is_id_start(d) || d == '\\') {
            self.i += 1;
            let (s, _) = self.ident_name()?;
            return mk(Tok::Private(s));
        }
        if is_id_start(c) || c == '\\' {
            let (mut s, escaped) = self.ident_name()?;
            if escaped && crate::parser::is_reserved_word(&s) {
                s.insert(0, ESCAPED_RESERVED);
            }
            return Ok(Token {
                tok: Tok::Ident(s),
                nl_before: nl,
                line,
                escaped,
            });
        }

        if c.is_ascii_digit() || (c == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit())) {
            return mk(self.number()?);
        }
        if c == '"' || c == '\'' {
            self.i += 1;
            return mk(Tok::Str(self.string(c)?));
        }
        if c == '`' {
            self.i += 1;
            let (s, raw, tail) = self.template()?;
            return mk(Tok::Template(s, raw, tail));
        }
        if c == '/' && regex_ok {
            return mk(self.regex_literal()?);
        }
        for p in PUNCTS {
            if p.chars()
                .enumerate()
                .all(|(k, pc)| self.peek(k) == Some(pc))
            {
                // `?.` followed by a digit is `?` then a number (ECMA-262 12.8 OptionalChainingPunctuator).
                if *p == "?." && self.peek(2).is_some_and(|d| d.is_ascii_digit()) {
                    continue;
                }
                self.i += p.len();
                return mk(Tok::Punct(p));
            }
        }
        Err(self.err(&format!("unexpected character {c:?}")))
    }

    /// Continue a template after the parser consumed the expression and saw `}`.
    /// `self.i` must point just after that `}`.
    pub fn template_continue(&mut self) -> Result<Token, ParseError> {
        let line = self.line;
        let (s, raw, tail) = self.template()?;
        Ok(Token {
            tok: Tok::Template(s, raw, tail),
            nl_before: false,
            line,
            escaped: false,
        })
    }

    fn digits(&mut self, radix: u32, out: &mut String) -> Result<(), ParseError> {
        let mut prev_sep = true;
        while let Some(c) = self.peek(0) {
            if c == '_' {
                if prev_sep || !self.peek(1).is_some_and(|d| d.is_digit(radix)) {
                    return Err(self.err("invalid numeric separator"));
                }
                prev_sep = true;
                self.i += 1;
                continue;
            }
            if !c.is_digit(radix) {
                break;
            }
            out.push(c);
            prev_sep = false;
            self.i += 1;
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Tok, ParseError> {
        if self.peek(0) == Some('0') {
            let radix = match self.peek(1) {
                Some('x' | 'X') => 16,
                Some('o' | 'O') => 8,
                Some('b' | 'B') => 2,
                Some(d) if d.is_ascii_digit() => {
                    return Err(ParseError::Unsupported("legacy octal literals"))
                }
                _ => 10,
            };
            if radix != 10 {
                self.i += 2;
                let mut s = String::new();
                self.digits(radix, &mut s)?;
                if s.is_empty() {
                    return Err(self.err("missing digits"));
                }
                if self.peek(0) == Some('n') {
                    self.i += 1;
                    self.after_number(0.0)?;
                    let b = crate::bigint::BigInt::parse_digits(&s, radix)
                        .ok_or_else(|| self.err("BigInt literal too large"))?;
                    return Ok(Tok::Big(b));
                }
                let mut v = 0f64;
                for d in s.chars() {
                    v = v * radix as f64 + d.to_digit(radix).unwrap() as f64;
                }
                return Ok(Tok::Num(self.after_number(v)?));
            }
        }
        let mut s = String::new();
        self.digits(10, &mut s)?;
        if self.peek(0) == Some('n') && !s.is_empty() {
            self.i += 1;
            self.after_number(0.0)?;
            let b = crate::bigint::BigInt::parse_digits(&s, 10)
                .ok_or_else(|| self.err("BigInt literal too large"))?;
            return Ok(Tok::Big(b));
        }
        if self.peek(0) == Some('.') {
            s.push('.');
            self.i += 1;
            self.digits(10, &mut s)?;
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let k = if matches!(self.peek(1), Some('+' | '-')) {
                2
            } else {
                1
            };
            if self.peek(k).is_some_and(|d| d.is_ascii_digit()) {
                s.push('e');
                if k == 2 {
                    s.push(self.peek(1).unwrap());
                }
                self.i += k;
                self.digits(10, &mut s)?;
            } else {
                return Err(self.err("missing exponent"));
            }
        }
        let v: f64 = if s.starts_with('.') {
            format!("0{s}").parse()
        } else {
            s.parse()
        }
        .map_err(|_| self.err("invalid number"))?;
        Ok(Tok::Num(self.after_number(v)?))
    }

    fn after_number(&self, v: f64) -> Result<f64, ParseError> {
        if self
            .peek(0)
            .is_some_and(|c| is_id_start(c) || c.is_ascii_digit())
        {
            return Err(self.err("identifier starts immediately after numeric literal"));
        }
        Ok(v)
    }

    /// RegularExpressionLiteral after the opening `/` is at the cursor.
    fn regex_literal(&mut self) -> Result<Tok, ParseError> {
        self.i += 1;
        let mut body = String::new();
        let mut in_class = false;
        loop {
            let Some(c) = self.peek(0) else {
                return Err(self.err("unterminated regular expression literal"));
            };
            if is_line_term(c) {
                return Err(self.err("unterminated regular expression literal"));
            }
            self.i += 1;
            match c {
                '\\' => {
                    body.push(c);
                    match self.peek(0) {
                        Some(n) if !is_line_term(n) => {
                            body.push(n);
                            self.i += 1;
                        }
                        _ => return Err(self.err("unterminated regular expression literal")),
                    }
                    continue;
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => break,
                _ => {}
            }
            body.push(c);
        }
        let mut flags = String::new();
        while let Some(c) = self.peek(0) {
            if c == '\\' {
                return Err(self.err("invalid regular expression flags"));
            }
            if !is_id_part(c) {
                break;
            }
            flags.push(c);
            self.i += 1;
        }
        Ok(Tok::Regex(
            body.encode_utf16().collect(),
            flags.encode_utf16().collect(),
        ))
    }

    /// IdentifierName (with `\\u` escapes): (decoded name, had escapes).
    fn ident_name(&mut self) -> Result<(String, bool), ParseError> {
        let mut s = String::new();
        let mut escaped = false;
        while let Some(mut c) = self.peek(0) {
            if c == '\\' {
                if self.peek(1) != Some('u') {
                    return Err(self.err("invalid escape in identifier"));
                }
                self.i += 2;
                c = self.ident_escape()?;
                let ok = if s.is_empty() {
                    is_id_start(c)
                } else {
                    is_id_part(c)
                };
                if !ok {
                    return Err(self.err("invalid identifier character escape"));
                }
                escaped = true;
                s.push(c);
                continue;
            }
            if !is_id_part(c) {
                break;
            }
            s.push(c);
            self.i += 1;
        }
        Ok((s, escaped))
    }

    /// `\\u` already consumed: `XXXX` or `{X...}` as a code point.
    fn ident_escape(&mut self) -> Result<char, ParseError> {
        let v = if self.peek(0) == Some('{') {
            self.i += 1;
            let mut v: u32 = 0;
            let mut n = 0;
            while let Some(d) = self.peek(0).and_then(|c| c.to_digit(16)) {
                v = v.saturating_mul(16).saturating_add(d);
                n += 1;
                self.i += 1;
            }
            if n == 0 || self.peek(0) != Some('}') {
                return Err(self.err("invalid unicode escape"));
            }
            self.i += 1;
            v
        } else {
            self.hex(4)?
        };
        char::from_u32(v).ok_or_else(|| self.err("invalid unicode escape"))
    }

    fn hex(&mut self, n: usize) -> Result<u32, ParseError> {
        let mut v = 0;
        for _ in 0..n {
            let d = self
                .peek(0)
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| self.err("invalid escape"))?;
            v = v * 16 + d;
            self.i += 1;
        }
        Ok(v)
    }

    /// Escape after the backslash. Pushes UTF-16 code units.
    fn escape(&mut self, out: &mut JsStr, template: bool) -> Result<(), ParseError> {
        let Some(c) = self.peek(0) else {
            return Err(self.err("unterminated string"));
        };
        self.i += 1;
        let unit = |out: &mut JsStr, ch: char| {
            let mut b = [0u16; 2];
            out.extend_from_slice(ch.encode_utf16(&mut b));
        };
        match c {
            'n' => out.push(10),
            't' => out.push(9),
            'r' => out.push(13),
            'b' => out.push(8),
            'f' => out.push(12),
            'v' => out.push(11),
            '0' if !self.peek(0).is_some_and(|d| d.is_ascii_digit()) => out.push(0),
            '1'..='9' | '0' => {
                return Err(if template {
                    self.err("octal escape in template")
                } else {
                    ParseError::Unsupported("legacy octal escapes")
                })
            }
            'x' => {
                let v = self.hex(2)?;
                out.push(v as u16);
            }
            'u' => {
                if self.peek(0) == Some('{') {
                    self.i += 1;
                    let mut v: u32 = 0;
                    let mut n = 0;
                    while let Some(d) = self.peek(0).and_then(|c| c.to_digit(16)) {
                        v = v.saturating_mul(16).saturating_add(d);
                        n += 1;
                        self.i += 1;
                    }
                    if n == 0 || self.peek(0) != Some('}') || v > 0x10FFFF {
                        return Err(self.err("invalid unicode escape"));
                    }
                    self.i += 1;
                    if v >= 0x10000 {
                        let v = v - 0x10000;
                        out.push(0xD800 + (v >> 10) as u16);
                        out.push(0xDC00 + (v & 0x3FF) as u16);
                    } else {
                        out.push(v as u16);
                    }
                } else {
                    let v = self.hex(4)?;
                    out.push(v as u16);
                }
            }
            '\r' => {
                if self.peek(0) == Some('\n') {
                    self.i += 1;
                }
                self.line += 1;
            }
            '\n' | '\u{2028}' | '\u{2029}' => self.line += 1,
            other => unit(out, other),
        }
        Ok(())
    }

    fn string(&mut self, q: char) -> Result<JsStr, ParseError> {
        let mut out = vec![];
        loop {
            match self.peek(0) {
                None => return Err(self.err("unterminated string")),
                Some(c) if c == q => {
                    self.i += 1;
                    return Ok(out);
                }
                Some('\\') => {
                    self.i += 1;
                    self.escape(&mut out, false)?;
                }
                Some('\n' | '\r') => return Err(self.err("unterminated string")),
                Some(c) => {
                    let mut b = [0u16; 2];
                    out.extend_from_slice(c.encode_utf16(&mut b));
                    self.i += 1;
                }
            }
        }
    }

    /// One template chunk: (cooked, raw, tail). Cooked is None after a NotEscapeSequence
    /// (12.9.6 TV/TRV; the parser rejects that outside tagged templates).
    fn template(&mut self) -> Result<(Option<JsStr>, JsStr, bool), ParseError> {
        let mut out = vec![];
        let mut raw: JsStr = vec![];
        let mut valid = true;
        let push = |v: &mut JsStr, c: char| {
            let mut b = [0u16; 2];
            v.extend_from_slice(c.encode_utf16(&mut b));
        };
        loop {
            match self.peek(0) {
                None => return Err(self.err("unterminated template")),
                Some('`') => {
                    self.i += 1;
                    return Ok((valid.then_some(out), raw, true));
                }
                Some('$') if self.peek(1) == Some('{') => {
                    self.i += 2;
                    return Ok((valid.then_some(out), raw, false));
                }
                Some('\\') => {
                    let start = self.i;
                    let line = self.line;
                    self.i += 1;
                    let mut tmp = vec![];
                    match self.escape(&mut tmp, true) {
                        Ok(()) => out.extend_from_slice(&tmp),
                        Err(ParseError::SyntaxError(..)) => {
                            // NotEscapeSequence: the following characters are template text.
                            valid = false;
                            self.i = start + 1;
                            self.line = line;
                        }
                        Err(e) => return Err(e),
                    }
                    let mut k = start;
                    while k < self.i {
                        match self.c[k] {
                            '\r' => {
                                raw.push(10);
                                if self.c.get(k + 1) == Some(&'\n') && k + 1 < self.i {
                                    k += 1;
                                }
                            }
                            c => push(&mut raw, c),
                        }
                        k += 1;
                    }
                }
                Some('\r') => {
                    // Template line terminators are normalized to LF (cooked and raw).
                    self.i += 1;
                    if self.peek(0) == Some('\n') {
                        self.i += 1;
                    }
                    self.line += 1;
                    out.push(10);
                    raw.push(10);
                }
                Some(c) => {
                    if c == '\n' {
                        self.line += 1;
                    }
                    push(&mut out, c);
                    push(&mut raw, c);
                    self.i += 1;
                }
            }
        }
    }
}
