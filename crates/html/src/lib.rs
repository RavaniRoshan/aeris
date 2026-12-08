//! HTML tokenizer, M1 slice 1 (non-streaming). Supported states are listed in docs/implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Doctype(String),
    StartTag { name: String, attrs: Vec<(String, String)>, self_closing: bool },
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
        Limits { max_input: 1 << 24, max_tokens: 1 << 20, max_token_len: 1 << 20 }
    }
}

const RAW: &[&str] = &["script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript", "plaintext"];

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
    if c == '\0' { '\u{FFFD}' } else { c }
}

/// Tokenize a complete document. Unimplemented features return `Error::Unsupported`.
pub fn tokenize(input: &str, limits: Limits) -> Result<Vec<Token>, Error> {
    if input.len() > limits.max_input {
        return Err(Error::LimitExceeded("input"));
    }
    let c: Vec<char> = input.chars().collect();
    let n = c.len();
    let mut out = Out { toks: Vec::new(), limits };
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
            return Err(Error::Unsupported("character references"));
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
                        if let Token::StartTag { name, .. } = &tok {
                            if RAW.contains(&name.as_str()) {
                                return Err(Error::Unsupported("script/style/textarea/title raw text states"));
                            }
                        }
                        out.push(tok)?;
                        i = ni;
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
                    && c[i + 2..i + 9].iter().collect::<String>().eq_ignore_ascii_case("doctype")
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
                    val.push(fix(c[i]));
                    i += 1;
                }
                if i >= n {
                    return Ok(None);
                }
                i += 1;
            } else {
                while i < n && !is_ws(c[i]) && c[i] != '>' {
                    val.push(fix(c[i]));
                    i += 1;
                }
            }
            if val.contains('&') {
                return Err(Error::Unsupported("character references"));
            }
        }
        if an.len() + val.len() > lim.max_token_len {
            return Err(Error::LimitExceeded("token length"));
        }
        if !end && !attrs.iter().any(|(k, _)| *k == an) {
            attrs.push((an, val));
        }
    }
    let tok = if end { Token::EndTag(name) } else { Token::StartTag { name, attrs, self_closing } };
    Ok(Some((tok, i)))
}

#[cfg(test)]
mod tests;
