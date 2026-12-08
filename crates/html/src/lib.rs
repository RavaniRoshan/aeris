//! HTML tokenizer, M1 slice 1 (non-streaming). Supported states are listed in docs/implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Doctype(String),
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag(String),
    Comment(String),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Input uses a tokenizer feature not implemented yet. Never silently ignored.
    Unsupported(&'static str),
    LimitExceeded(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_input: usize,
    pub max_tokens: usize,
    pub max_token_len: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_input: 1 << 24,
            max_tokens: 1 << 20,
            max_token_len: 1 << 20,
        }
    }
}

mod entities;

/// Elements whose content the tree builder switches to a non-data tokenizer state.
/// Deviation: decided by tag name in the tokenizer, which is only correct in the HTML namespace
/// (foreign content is unsupported). `noscript` is not listed because scripting is disabled.
const RCDATA: &[&str] = &["title", "textarea"];
const RAWTEXT: &[&str] = &["style", "xmp", "iframe", "noembed", "noframes"];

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

/// Decode a character reference starting at `c[i] == '&'`. Returns (decoded text, next index).
fn charref(c: &[char], i: usize, in_attr: bool) -> (String, usize) {
    let n = c.len();
    match c.get(i + 1).copied() {
        Some('#') => {
            let mut j = i + 2;
            let hex = matches!(c.get(j), Some('x' | 'X'));
            if hex {
                j += 1;
            }
            let start = j;
            let mut v: u32 = 0;
            while j < n
                && (if hex {
                    c[j].is_ascii_hexdigit()
                } else {
                    c[j].is_ascii_digit()
                })
            {
                let d = c[j].to_digit(16).unwrap_or(0);
                v = v
                    .saturating_mul(if hex { 16 } else { 10 })
                    .saturating_add(d)
                    .min(0x11_0000);
                j += 1;
            }
            if j == start {
                return (c[i..j].iter().collect(), j);
            }
            if c.get(j) == Some(&';') {
                j += 1;
            }
            let v = if let Some((_, r)) = C1.iter().find(|(k, _)| *k == v) {
                *r
            } else {
                v
            };
            let ch = if v == 0 {
                '\u{FFFD}'
            } else {
                char::from_u32(v).unwrap_or('\u{FFFD}')
            };
            (ch.to_string(), j)
        }
        Some(a) if a.is_ascii_alphanumeric() => {
            let mut end = i + 1;
            while end < n && end - i <= 32 && c[end].is_ascii_alphanumeric() {
                end += 1;
            }
            if end < n && c[end] == ';' {
                end += 1;
            }
            let cand: String = c[i + 1..end].iter().collect();
            for len in (1..=cand.len()).rev() {
                let name = &cand[..len];
                if let Ok(k) = entities::ENTITIES.binary_search_by(|(e, _)| (*e).cmp(name)) {
                    let next = i + 1 + len;
                    let semi = name.ends_with(';');
                    if in_attr
                        && !semi
                        && c.get(next)
                            .is_some_and(|x| *x == '=' || x.is_ascii_alphanumeric())
                    {
                        return (c[i..next].iter().collect(), next);
                    }
                    return (entities::ENTITIES[k].1.to_string(), next);
                }
            }
            ("&".into(), i + 1)
        }
        _ => ("&".into(), i + 1),
    }
}

/// Does `c[i..]` start with `</name` (ASCII case-insensitive) followed by whitespace, '/' or '>'?
fn end_tag_at(c: &[char], i: usize, name: &str) -> bool {
    if c.get(i) != Some(&'<') || c.get(i + 1) != Some(&'/') {
        return false;
    }
    let k = name.len();
    if c.len() < i + 2 + k + 1 {
        return false;
    }
    starts_ci(c, i + 2, name) && matches!(c[i + 2 + k], '\t' | '\n' | '\x0c' | ' ' | '/' | '>')
}

fn starts_ci(c: &[char], i: usize, s: &str) -> bool {
    let k = s.chars().count();
    i + k <= c.len()
        && c[i..i + k]
            .iter()
            .zip(s.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// Scan raw content starting at `i` for element `name`. Returns (text, index of the end tag or EOF).
fn raw_content(c: &[char], mut i: usize, name: &str) -> (String, usize) {
    let mut s = String::new();
    let n = c.len();
    if name == "plaintext" {
        return (c[i..].iter().map(|x| fix(*x)).collect(), n);
    }
    let rc = RCDATA.contains(&name);
    // Script data escape states (WHATWG 13.2.5.15-13.2.5.31), collapsed into three.
    #[derive(PartialEq)]
    enum Sc {
        Normal,
        Esc,
        Dbl,
    }
    let mut sc = Sc::Normal;
    while i < n {
        if name == "script" {
            match sc {
                Sc::Normal | Sc::Esc if end_tag_at(c, i, "script") => return (s, i),
                Sc::Normal if c[i..].starts_with(&['<', '!', '-', '-']) => {
                    s.push_str("<!");
                    i += 2;
                    sc = Sc::Esc;
                    continue;
                }
                Sc::Esc | Sc::Dbl if c[i..].starts_with(&['-', '-', '>']) => {
                    s.push_str("-->");
                    i += 3;
                    sc = Sc::Normal;
                    continue;
                }
                Sc::Esc
                    if c[i] == '<'
                        && starts_ci(c, i + 1, "script")
                        && c.get(i + 7)
                            .is_some_and(|x| is_ws(*x) || *x == '/' || *x == '>') =>
                {
                    s.extend(c[i..i + 7].iter());
                    i += 7;
                    sc = Sc::Dbl;
                    continue;
                }
                Sc::Dbl if end_tag_at(c, i, "script") => {
                    s.extend(c[i..i + 8].iter());
                    i += 8;
                    sc = Sc::Esc;
                    continue;
                }
                _ => {}
            }
        } else if end_tag_at(c, i, name) {
            return (s, i);
        }
        if rc && c[i] == '&' {
            let (d, ni) = charref(c, i, false);
            s.push_str(&d);
            i = ni;
            continue;
        }
        s.push(fix(c[i]));
        i += 1;
    }
    (s, n)
}

struct Out {
    toks: Vec<Token>,
    limits: Limits,
}
impl Out {
    fn push(&mut self, t: Token) -> Result<(), Error> {
        if self.toks.len() >= self.limits.max_tokens {
            return Err(Error::LimitExceeded("tokens"));
        }
        self.toks.push(t);
        Ok(())
    }
}

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' ')
}
fn fix(c: char) -> char {
    if c == '\0' {
        '\u{FFFD}'
    } else {
        c
    }
}

/// Tokenize a complete document. Unimplemented features return `Error::Unsupported`.
pub fn tokenize(input: &str, limits: Limits) -> Result<Vec<Token>, Error> {
    if input.len() > limits.max_input {
        return Err(Error::LimitExceeded("input"));
    }
    let c: Vec<char> = input.chars().collect();
    let n = c.len();
    let mut out = Out {
        toks: Vec::new(),
        limits,
    };
    let mut text = String::new();
    let mut i = 0;
    macro_rules! flush {
        () => {
            if !text.is_empty() {
                out.push(Token::Text(std::mem::take(&mut text)))?;
            }
        };
    }
    while i < n {
        let ch = c[i];
        if ch == '&' {
            let (d, ni) = charref(&c, i, false);
            text.push_str(&d);
            i = ni;
            continue;
        }
        if ch != '<' {
            text.push(ch);
            if text.len() > limits.max_token_len {
                return Err(Error::LimitExceeded("token length"));
            }
            i += 1;
            continue;
        }
        let nx = c.get(i + 1).copied();
        match nx {
            Some(a) if a.is_ascii_alphabetic() => {
                flush!();
                match tag(&c, i + 1, false, &limits)? {
                    Some((tok, ni)) => {
                        let raw = match &tok {
                            Token::StartTag { name, .. }
                                if RCDATA.contains(&name.as_str())
                                    || RAWTEXT.contains(&name.as_str())
                                    || name == "script"
                                    || name == "plaintext" =>
                            {
                                Some(name.clone())
                            }
                            _ => None,
                        };
                        out.push(tok)?;
                        i = ni;
                        if let Some(name) = raw {
                            let (s, ni) = raw_content(&c, i, &name);
                            if s.len() > limits.max_token_len {
                                return Err(Error::LimitExceeded("token length"));
                            }
                            if !s.is_empty() {
                                out.push(Token::Text(s))?;
                            }
                            i = ni;
                        }
                    }
                    None => i = n,
                }
            }
            Some('/') => match c.get(i + 2).copied() {
                Some(a) if a.is_ascii_alphabetic() => {
                    flush!();
                    match tag(&c, i + 2, true, &limits)? {
                        Some((tok, ni)) => {
                            out.push(tok)?;
                            i = ni;
                        }
                        None => i = n,
                    }
                }
                Some('>') => i += 3,
                None => {
                    text.push_str("</");
                    i = n;
                }
                Some(_) => {
                    flush!();
                    let (s, ni) = bogus(&c, i + 2);
                    out.push(Token::Comment(s))?;
                    i = ni;
                }
            },
            Some('!') => {
                flush!();
                if c[i + 2..].starts_with(&['-', '-']) {
                    let (s, ni) = comment(&c, i + 4.min(n - i));
                    out.push(Token::Comment(s))?;
                    i = ni;
                } else if c[i + 2..].len() >= 7
                    && c[i + 2..i + 9]
                        .iter()
                        .collect::<String>()
                        .eq_ignore_ascii_case("doctype")
                {
                    let (tok, ni) = doctype(&c, i + 9)?;
                    out.push(tok)?;
                    i = ni;
                } else if c[i + 2..].starts_with(&['[']) {
                    return Err(Error::Unsupported("CDATA sections"));
                } else {
                    let (s, ni) = bogus(&c, i + 2);
                    out.push(Token::Comment(s))?;
                    i = ni;
                }
            }
            Some('?') => {
                flush!();
                let (s, ni) = bogus(&c, i + 1);
                out.push(Token::Comment(s))?;
                i = ni;
            }
            _ => {
                text.push('<');
                i += 1;
            }
        }
    }
    flush!();
    Ok(out.toks)
}

fn bogus(c: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while i < c.len() && c[i] != '>' {
        s.push(fix(c[i]));
        i += 1;
    }
    (s, (i + 1).min(c.len().max(i + 1)))
}

/// `i` is just after "<!--". Returns comment data and the index after the terminator.
fn comment(c: &[char], i: usize) -> (String, usize) {
    // "<!-->" and "<!--->" are empty comments.
    if c.get(i).copied() == Some('>') {
        return (String::new(), i + 1);
    }
    if c.get(i).copied() == Some('-') && c.get(i + 1).copied() == Some('>') {
        return (String::new(), i + 2);
    }
    let mut s = String::new();
    let mut j = i;
    while j < c.len() {
        if c[j..].starts_with(&['-', '-', '>']) {
            return (s, j + 3);
        }
        if c[j..].starts_with(&['-', '-', '!', '>']) {
            return (s, j + 4);
        }
        s.push(fix(c[j]));
        j += 1;
    }
    (s, c.len())
}

fn doctype(c: &[char], mut i: usize) -> Result<(Token, usize), Error> {
    while i < c.len() && is_ws(c[i]) {
        i += 1;
    }
    let mut name = String::new();
    while i < c.len() && !is_ws(c[i]) && c[i] != '>' {
        name.push(fix(c[i]).to_ascii_lowercase());
        i += 1;
    }
    while i < c.len() && is_ws(c[i]) {
        i += 1;
    }
    if i < c.len() && c[i] != '>' {
        return Err(Error::Unsupported("DOCTYPE public/system identifiers"));
    }
    Ok((Token::Doctype(name), (i + 1).min(c.len())))
}

/// Parse a tag whose name starts at `i`. `None` means EOF inside the tag (token dropped).
fn tag(c: &[char], mut i: usize, end: bool, lim: &Limits) -> Result<Option<(Token, usize)>, Error> {
    let n = c.len();
    let mut name = String::new();
    while i < n && !is_ws(c[i]) && c[i] != '/' && c[i] != '>' {
        name.push(fix(c[i]).to_ascii_lowercase());
        i += 1;
    }
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_closing = false;
    loop {
        while i < n && is_ws(c[i]) {
            i += 1;
        }
        if i >= n {
            return Ok(None);
        }
        match c[i] {
            '>' => {
                i += 1;
                break;
            }
            '/' => {
                if c.get(i + 1).copied() == Some('>') {
                    self_closing = true;
                    i += 2;
                    break;
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let mut an = String::new();
        // A leading '=' is part of the attribute name per spec.
        if c[i] == '=' {
            an.push('=');
            i += 1;
        }
        while i < n && !is_ws(c[i]) && c[i] != '/' && c[i] != '>' && c[i] != '=' {
            an.push(fix(c[i]).to_ascii_lowercase());
            i += 1;
        }
        while i < n && is_ws(c[i]) {
            i += 1;
        }
        let mut val = String::new();
        if i < n && c[i] == '=' {
            i += 1;
            while i < n && is_ws(c[i]) {
                i += 1;
            }
            if i < n && (c[i] == '"' || c[i] == '\'') {
                let q = c[i];
                i += 1;
                while i < n && c[i] != q {
                    if c[i] == '&' {
                        let (d, ni) = charref(c, i, true);
                        val.push_str(&d);
                        i = ni;
                        continue;
                    }
                    val.push(fix(c[i]));
                    i += 1;
                }
                if i >= n {
                    return Ok(None);
                }
                i += 1;
            } else {
                while i < n && !is_ws(c[i]) && c[i] != '>' {
                    if c[i] == '&' {
                        let (d, ni) = charref(c, i, true);
                        val.push_str(&d);
                        i = ni;
                        continue;
                    }
                    val.push(fix(c[i]));
                    i += 1;
                }
            }
        }
        if an.len() + val.len() > lim.max_token_len {
            return Err(Error::LimitExceeded("token length"));
        }
        if !end && !attrs.iter().any(|(k, _)| *k == an) {
            attrs.push((an, val));
        }
    }
    let tok = if end {
        Token::EndTag(name)
    } else {
        Token::StartTag {
            name,
            attrs,
            self_closing,
        }
    };
    Ok(Some((tok, i)))
}

#[cfg(test)]
mod tests;
