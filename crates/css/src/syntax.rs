//! CSS Syntax Level 3 tokenizer (section 4) and rule/declaration parsing (section 5), subset.
use crate::*;

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}
fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}
fn valid_escape(a: Option<char>, b: Option<char>) -> bool {
    a == Some('\\') && b.is_some() && b != Some('\n')
}

struct Lexer {
    c: Vec<char>,
    i: usize,
}

impl Lexer {
    fn peek(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }
    fn starts_ident(&self, k: usize) -> bool {
        match self.peek(k) {
            Some('-') => {
                self.peek(k + 1)
                    .is_some_and(|c| is_name_start(c) || c == '-')
                    || valid_escape(self.peek(k + 1), self.peek(k + 2))
            }
            Some(c) if is_name_start(c) => true,
            Some('\\') => valid_escape(Some('\\'), self.peek(k + 1)),
            _ => false,
        }
    }
    fn starts_number(&self) -> bool {
        match self.peek(0) {
            Some('+' | '-') => {
                self.peek(1).is_some_and(|c| c.is_ascii_digit())
                    || (self.peek(1) == Some('.')
                        && self.peek(2).is_some_and(|c| c.is_ascii_digit()))
            }
            Some('.') => self.peek(1).is_some_and(|c| c.is_ascii_digit()),
            Some(c) => c.is_ascii_digit(),
            None => false,
        }
    }
    fn escape(&mut self) -> char {
        // Called after the backslash has been consumed.
        let mut hex = String::new();
        while hex.len() < 6 && self.peek(0).is_some_and(|c| c.is_ascii_hexdigit()) {
            hex.push(self.peek(0).unwrap());
            self.i += 1;
        }
        if hex.is_empty() {
            return match self.peek(0) {
                Some(c) => {
                    self.i += 1;
                    c
                }
                None => '\u{FFFD}',
            };
        }
        if self.peek(0).is_some_and(|c| matches!(c, ' ' | '\t' | '\n')) {
            self.i += 1;
        }
        let v = u32::from_str_radix(&hex, 16).unwrap_or(0);
        if v == 0 || (0xD800..=0xDFFF).contains(&v) {
            '\u{FFFD}'
        } else {
            char::from_u32(v).unwrap_or('\u{FFFD}')
        }
    }
    fn name(&mut self) -> String {
        let mut s = String::new();
        loop {
            match self.peek(0) {
                Some(c) if is_name(c) => {
                    s.push(c);
                    self.i += 1;
                }
                Some('\\') if valid_escape(Some('\\'), self.peek(1)) => {
                    self.i += 1;
                    s.push(self.escape());
                }
                _ => return s,
            }
        }
    }
    fn number(&mut self) -> f32 {
        let start = self.i;
        if matches!(self.peek(0), Some('+' | '-')) {
            self.i += 1;
        }
        while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
            while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let k = if matches!(self.peek(1), Some('+' | '-')) {
                2
            } else {
                1
            };
            if self.peek(k).is_some_and(|c| c.is_ascii_digit()) {
                self.i += k;
                while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
            }
        }
        let s: String = self.c[start..self.i].iter().collect();
        s.parse::<f32>().unwrap_or(0.0)
    }
    fn string(&mut self, q: char) -> Tok {
        let mut s = String::new();
        loop {
            match self.peek(0) {
                None => return Tok::Str(s),
                Some(c) if c == q => {
                    self.i += 1;
                    return Tok::Str(s);
                }
                Some('\n') => return Tok::Bad,
                Some('\\') => {
                    self.i += 1;
                    match self.peek(0) {
                        None => {}
                        Some('\n') => self.i += 1,
                        Some(_) => s.push(self.escape()),
                    }
                }
                Some(c) => {
                    s.push(c);
                    self.i += 1;
                }
            }
        }
    }
    fn url(&mut self) -> Tok {
        while self.peek(0).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
        let mut s = String::new();
        loop {
            match self.peek(0) {
                None => return Tok::Url(s),
                Some(')') => {
                    self.i += 1;
                    return Tok::Url(s);
                }
                Some(c) if c.is_whitespace() => {
                    while self.peek(0).is_some_and(|c| c.is_whitespace()) {
                        self.i += 1;
                    }
                    if matches!(self.peek(0), Some(')') | None) {
                        self.i += 1;
                        return Tok::Url(s);
                    }
                    return self.bad_url();
                }
                Some('"' | '\'' | '(') => return self.bad_url(),
                Some('\\') if valid_escape(Some('\\'), self.peek(1)) => {
                    self.i += 1;
                    s.push(self.escape());
                }
                Some(c) => {
                    s.push(c);
                    self.i += 1;
                }
            }
        }
    }
    fn bad_url(&mut self) -> Tok {
        while let Some(c) = self.peek(0) {
            self.i += 1;
            if c == ')' {
                break;
            }
            if c == '\\' && self.peek(0).is_some() {
                self.i += 1;
            }
        }
        Tok::Bad
    }
    fn ident_like(&mut self) -> Tok {
        let name = self.name();
        if self.peek(0) == Some('(') {
            self.i += 1;
            if name.eq_ignore_ascii_case("url") {
                let mut k = 0;
                while self.peek(k).is_some_and(|c| c.is_whitespace()) {
                    k += 1;
                }
                if !matches!(self.peek(k), Some('"' | '\'')) {
                    return self.url();
                }
            }
            return Tok::Function(name);
        }
        Tok::Ident(name)
    }
    fn next(&mut self) -> Option<Tok> {
        // Comments
        while self.peek(0) == Some('/') && self.peek(1) == Some('*') {
            self.i += 2;
            while self.i < self.c.len() && !(self.peek(0) == Some('*') && self.peek(1) == Some('/'))
            {
                self.i += 1;
            }
            self.i = (self.i + 2).min(self.c.len());
        }
        let c = self.peek(0)?;
        if c.is_whitespace() {
            while self.peek(0).is_some_and(|c| c.is_whitespace()) {
                self.i += 1;
            }
            return Some(Tok::Ws);
        }
        if c == '"' || c == '\'' {
            self.i += 1;
            return Some(self.string(c));
        }
        if self.starts_number() {
            let v = self.number();
            if self.starts_ident(0) {
                let u = self.name();
                return Some(Tok::Dimension(v, u));
            }
            if self.peek(0) == Some('%') {
                self.i += 1;
                return Some(Tok::Percentage(v));
            }
            return Some(Tok::Number(v));
        }
        if self.starts_ident(0) {
            return Some(self.ident_like());
        }
        self.i += 1;
        Some(match c {
            '#' if self.peek(0).is_some_and(is_name)
                || valid_escape(self.peek(0), self.peek(1)) =>
            {
                Tok::Hash(self.name())
            }
            '@' if self.starts_ident(0) => Tok::AtKeyword(self.name()),
            ':' => Tok::Colon,
            ';' => Tok::Semicolon,
            ',' => Tok::Comma,
            '(' | '[' | '{' => Tok::Open(c),
            ')' | ']' | '}' => Tok::Close(c),
            '\0' => Tok::Delim('\u{FFFD}'),
            _ => Tok::Delim(c),
        })
    }
}

pub fn tokenize(s: &str) -> Vec<Tok> {
    let mut l = Lexer {
        c: s.chars().collect(),
        i: 0,
    };
    let mut out = vec![];
    while let Some(t) = l.next() {
        out.push(t);
    }
    out
}

fn closer(t: &Tok) -> Option<char> {
    match t {
        Tok::Open('(') | Tok::Function(_) => Some(')'),
        Tok::Open('[') => Some(']'),
        Tok::Open('{') => Some('}'),
        _ => None,
    }
}

/// Index just past the block that starts at `t[i]` (an opener), or `t.len()` at EOF.
fn skip_block(t: &[Tok], i: usize) -> usize {
    let mut stack = vec![closer(&t[i]).unwrap()];
    let mut j = i + 1;
    while j < t.len() && !stack.is_empty() {
        if let Some(c) = closer(&t[j]) {
            stack.push(c);
        } else if let Tok::Close(c) = t[j] {
            if stack.last() == Some(&c) {
                stack.pop();
            }
        }
        j += 1;
    }
    j
}

pub fn parse_stylesheet(s: &str) -> Stylesheet {
    let t = tokenize(s);
    let mut sheet = Stylesheet::default();
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Tok::Ws => i += 1,
            // CDO/CDC arrive as delims; ignoring them at top level matches the spec's effect.
            Tok::Delim('<') | Tok::Delim('>') | Tok::Delim('!') => i += 1,
            Tok::AtKeyword(name) => {
                sheet
                    .unsupported
                    .push(format!("@{}", name.to_ascii_lowercase()));
                let mut j = i + 1;
                while j < t.len() {
                    if t[j] == Tok::Semicolon {
                        j += 1;
                        break;
                    }
                    if t[j] == Tok::Open('{') {
                        j = skip_block(&t, j);
                        break;
                    }
                    j = if closer(&t[j]).is_some() {
                        skip_block(&t, j)
                    } else {
                        j + 1
                    };
                }
                i = j;
            }
            _ => {
                let start = i;
                let mut j = i;
                let mut block = None;
                while j < t.len() {
                    if t[j] == Tok::Open('{') {
                        block = Some(j);
                        break;
                    }
                    j = if closer(&t[j]).is_some() {
                        skip_block(&t, j)
                    } else {
                        j + 1
                    };
                }
                let Some(b) = block else { break };
                let end = skip_block(&t, b);
                let body_end = if matches!(t.get(end - 1), Some(Tok::Close('}'))) && end - 1 > b {
                    end - 1
                } else {
                    end
                };
                match crate::selector::parse_list(&t[start..b]) {
                    Ok(selectors) => {
                        let declarations = declarations(&t[b + 1..body_end.max(b + 1)]);
                        sheet.rules.push(Rule {
                            selectors,
                            declarations,
                        });
                    }
                    Err(crate::selector::SelErr::Unsupported(u)) => sheet.unsupported.push(u),
                    Err(crate::selector::SelErr::Invalid) => {}
                }
                i = end;
            }
        }
    }
    sheet
}

pub fn parse_declarations(s: &str) -> Vec<Declaration> {
    declarations(&tokenize(s))
}

fn component_values(t: &[Tok]) -> Option<Vec<ComponentValue>> {
    let mut out = vec![];
    let mut i = 0;
    while i < t.len() {
        let v = match &t[i] {
            Tok::Ws => {
                i += 1;
                continue;
            }
            Tok::Ident(s) => ComponentValue::Ident(s.clone()),
            Tok::Hash(s) => ComponentValue::Hash(s.clone()),
            Tok::Str(s) => ComponentValue::Str(s.clone()),
            Tok::Url(s) => ComponentValue::Url(s.clone()),
            Tok::Number(n) => ComponentValue::Number(*n),
            Tok::Percentage(n) => ComponentValue::Percentage(*n),
            Tok::Dimension(n, u) => ComponentValue::Dimension(*n, u.to_ascii_lowercase()),
            Tok::Delim(c) => ComponentValue::Delim(*c),
            Tok::Comma => ComponentValue::Comma,
            Tok::Function(name) => {
                let end = skip_block(t, i);
                let inner_end = if matches!(t.get(end - 1), Some(Tok::Close(')'))) {
                    end - 1
                } else {
                    end
                };
                let args = component_values(&t[i + 1..inner_end.max(i + 1)])?;
                out.push(ComponentValue::Function(name.to_ascii_lowercase(), args));
                i = end;
                continue;
            }
            // Simple blocks and bad tokens are not representable yet: the declaration is invalid.
            _ => return None,
        };
        out.push(v);
        i += 1;
    }
    Some(out)
}

fn declarations(t: &[Tok]) -> Vec<Declaration> {
    let mut out = vec![];
    let mut i = 0;
    while i < t.len() {
        // Find the end of this declaration: a top-level semicolon.
        let mut j = i;
        while j < t.len() && t[j] != Tok::Semicolon {
            j = if closer(&t[j]).is_some() {
                skip_block(t, j)
            } else {
                j + 1
            };
        }
        let d = &t[i..j.min(t.len())];
        i = j + 1;
        let mut k = 0;
        while k < d.len() && d[k] == Tok::Ws {
            k += 1;
        }
        let Some(Tok::Ident(name)) = d.get(k) else {
            continue;
        };
        k += 1;
        while k < d.len() && d[k] == Tok::Ws {
            k += 1;
        }
        if d.get(k) != Some(&Tok::Colon) {
            continue;
        }
        let mut v = &d[k + 1..];
        while let Some(Tok::Ws) = v.last() {
            v = &v[..v.len() - 1];
        }
        let mut important = false;
        if let Some(Tok::Ident(imp)) = v.last() {
            if imp.eq_ignore_ascii_case("important") {
                let mut m = v.len() - 1;
                while m > 0 && v[m - 1] == Tok::Ws {
                    m -= 1;
                }
                if m > 0 && v[m - 1] == Tok::Delim('!') {
                    important = true;
                    v = &v[..m - 1];
                }
            }
        }
        let Some(value) = component_values(v) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let name = if name.starts_with("--") {
            name.clone()
        } else {
            name.to_ascii_lowercase()
        };
        out.push(Declaration {
            name,
            value,
            important,
        });
    }
    out
}
