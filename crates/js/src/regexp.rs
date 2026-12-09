//! Independent ECMAScript regular expression engine (ECMA-262 22.2): pattern parser (including
//! Annex B.1.2 web-compatibility grammar outside unicode mode), compiler to a backtracking
//! bytecode, and matcher over UTF-16 input. Semantics follow the spec's backtracking model:
//! leftmost alternatives first, greedy/lazy quantifiers, captures reset per iteration, the
//! empty-iteration check, atomic lookarounds, right-to-left lookbehind.
//!
//! Unicode property escapes use `aeris-unicode` (ADR 0009). Not implemented (reported as
//! `Unsupported`): the `v` flag's string literals, set operations and properties of strings.

#[derive(Debug, Clone, PartialEq)]
pub enum ReError {
    Syntax(String),
    Unsupported(&'static str),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub unicode_sets: bool,
    pub sticky: bool,
    pub has_indices: bool,
}

impl Flags {
    pub fn parse(s: &[u16]) -> Result<Flags, ReError> {
        let mut f = Flags::default();
        for &c in s {
            let slot = match c {
                0x67 => &mut f.global,
                0x69 => &mut f.ignore_case,
                0x6d => &mut f.multiline,
                0x73 => &mut f.dot_all,
                0x75 => &mut f.unicode,
                0x76 => &mut f.unicode_sets,
                0x79 => &mut f.sticky,
                0x64 => &mut f.has_indices,
                _ => {
                    return Err(ReError::Syntax(format!(
                        "Invalid flags '{}'",
                        String::from_utf16_lossy(s)
                    )))
                }
            };
            if *slot {
                return Err(ReError::Syntax(format!(
                    "Duplicate flag in '{}'",
                    String::from_utf16_lossy(s)
                )));
            }
            *slot = true;
        }
        if f.unicode && f.unicode_sets {
            return Err(ReError::Syntax(
                "flags u and v are mutually exclusive".into(),
            ));
        }
        Ok(f)
    }
    /// Either unicode mode (u or v).
    pub fn umode(&self) -> bool {
        self.unicode || self.unicode_sets
    }
}

/// Sorted, non-overlapping inclusive code point ranges.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CharSet(pub Vec<(u32, u32)>);

impl CharSet {
    fn add(&mut self, a: u32, b: u32) {
        self.0.push((a, b));
    }
    fn normalize(&mut self) {
        self.0.sort();
        let mut out: Vec<(u32, u32)> = vec![];
        for &(a, b) in &self.0 {
            if let Some(last) = out.last_mut() {
                if a <= last.1.saturating_add(1) {
                    last.1 = last.1.max(b);
                    continue;
                }
            }
            out.push((a, b));
        }
        self.0 = out;
    }
    pub fn contains(&self, c: u32) -> bool {
        self.0
            .binary_search_by(|&(a, b)| {
                if c < a {
                    std::cmp::Ordering::Greater
                } else if c > b {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }
    fn extend(&mut self, o: &CharSet) {
        self.0.extend_from_slice(&o.0);
    }
    /// Intersection of two normalized sets.
    fn intersect(&self, o: &CharSet) -> CharSet {
        let (mut i, mut j) = (0, 0);
        let mut out = vec![];
        while i < self.0.len() && j < o.0.len() {
            let (a1, b1) = self.0[i];
            let (a2, b2) = o.0[j];
            let (lo, hi) = (a1.max(a2), b1.min(b2));
            if lo <= hi {
                out.push((lo, hi));
            }
            if b1 < b2 {
                i += 1;
            } else {
                j += 1;
            }
        }
        CharSet(out)
    }
    fn negate(&self, max: u32) -> CharSet {
        let mut out = vec![];
        let mut next = 0u32;
        for &(a, b) in &self.0 {
            if a > next {
                out.push((next, a - 1));
            }
            next = b + 1;
        }
        if next <= max {
            out.push((next, max));
        }
        CharSet(out)
    }
}

fn digit_set() -> CharSet {
    CharSet(vec![(0x30, 0x39)])
}
fn word_set() -> CharSet {
    CharSet(vec![(0x30, 0x39), (0x41, 0x5a), (0x5f, 0x5f), (0x61, 0x7a)])
}
/// WhiteSpace and LineTerminator (12.2, 12.3).
fn space_set() -> CharSet {
    let mut s = CharSet(vec![
        (0x09, 0x0d),
        (0x20, 0x20),
        (0xa0, 0xa0),
        (0x1680, 0x1680),
        (0x2000, 0x200a),
        (0x2028, 0x2029),
        (0x202f, 0x202f),
        (0x205f, 0x205f),
        (0x3000, 0x3000),
        (0xfeff, 0xfeff),
    ]);
    s.normalize();
    s
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Empty,
    Char(u32),
    Any,
    Class(CharSet, bool),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    /// Capturing group (1-based index) or non-capturing (None).
    Group(Box<Node>, Option<usize>),
    Look {
        ahead: bool,
        negate: bool,
        node: Box<Node>,
    },
    BackRef(usize),
    /// Pattern modifiers `(?ims-ims:...)`: Some(true) adds a flag, Some(false) removes it.
    Mod {
        node: Box<Node>,
        ic: Option<bool>,
        ml: Option<bool>,
        dot: Option<bool>,
    },
    /// Named back reference, resolved to all groups with that name.
    NamedRef(String),
    LineStart,
    LineEnd,
    WordB(bool),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
}

struct Parser<'a> {
    s: &'a [u32],
    i: usize,
    flags: Flags,
    ncaps: usize,
    names: Vec<(String, usize)>,
    /// Annex B: in non-unicode mode without named groups, `\k` is an identity escape.
    has_named: bool,
    total_caps: usize,
    depth: usize,
}

fn is_syntax_char(c: u32) -> bool {
    matches!(
        char::from_u32(c),
        Some(
            '^' | '$'
                | '\\'
                | '.'
                | '*'
                | '+'
                | '?'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '|'
                | '/'
        )
    )
}

impl<'a> Parser<'a> {
    fn err<T>(&self, m: &str) -> Result<T, ReError> {
        Err(ReError::Syntax(format!("Invalid regular expression: {m}")))
    }
    fn peek(&self) -> Option<u32> {
        self.s.get(self.i).copied()
    }
    fn peek_at(&self, k: usize) -> Option<u32> {
        self.s.get(self.i + k).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c as u32) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn umode(&self) -> bool {
        self.flags.umode()
    }

    fn disjunction(&mut self) -> Result<Node, ReError> {
        self.depth += 1;
        if self.depth > 256 {
            return self.err("Regular expression too large (nesting)");
        }
        let mut alts = vec![self.alternative()?];
        while self.eat('|') {
            alts.push(self.alternative()?);
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 {
            alts.pop().unwrap()
        } else {
            Node::Alt(alts)
        })
    }

    fn alternative(&mut self) -> Result<Node, ReError> {
        let mut items = vec![];
        while let Some(c) = self.peek() {
            if c == '|' as u32 || c == ')' as u32 {
                break;
            }
            items.push(self.term()?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Seq(items),
        })
    }

    fn term(&mut self) -> Result<Node, ReError> {
        let c = self.peek().unwrap();
        let ch = char::from_u32(c).unwrap_or('\0');
        // Assertions
        match ch {
            '^' => {
                self.i += 1;
                return Ok(Node::LineStart);
            }
            '$' => {
                self.i += 1;
                return Ok(Node::LineEnd);
            }
            '\\' if matches!(self.peek_at(1), Some(0x62 | 0x42)) => {
                let neg = self.peek_at(1) == Some(0x42);
                self.i += 2;
                return Ok(Node::WordB(!neg));
            }
            '(' if self.peek_at(1) == Some('?' as u32) => {
                let k = self.peek_at(2);
                let behind = k == Some('<' as u32) && matches!(self.peek_at(3), Some(0x3d | 0x21));
                if matches!(k, Some(0x3d | 0x21)) || behind {
                    self.i += if behind { 3 } else { 2 };
                    let negate = self.peek() == Some('!' as u32);
                    self.i += 1;
                    let node = self.disjunction()?;
                    if !self.eat(')') {
                        return self.err("Unterminated group");
                    }
                    let look = Node::Look {
                        ahead: !behind,
                        negate,
                        node: Box::new(node),
                    };
                    // Annex B: lookaheads are quantifiable outside unicode mode.
                    if !behind && !self.umode() {
                        return self.quantifier(look);
                    }
                    if self.is_quantifier_start() {
                        return self.err("Nothing to repeat");
                    }
                    return Ok(look);
                }
            }
            _ => {}
        }
        let atom = self.atom()?;
        self.quantifier(atom)
    }

    fn is_quantifier_start(&self) -> bool {
        match self.peek().and_then(char::from_u32) {
            Some('*' | '+' | '?') => true,
            Some('{') => self.try_braces().is_some(),
            _ => false,
        }
    }

    /// Parse `{n}`, `{n,}`, `{n,m}` at the cursor without consuming: (min, max, length).
    fn try_braces(&self) -> Option<(u32, Option<u32>, usize)> {
        let mut j = self.i + 1;
        let num = |j: &mut usize| -> Option<u32> {
            let start = *j;
            let mut v: u64 = 0;
            while let Some(d) = self
                .s
                .get(*j)
                .and_then(|&c| char::from_u32(c))
                .and_then(|c| c.to_digit(10))
            {
                v = (v * 10 + d as u64).min(u32::MAX as u64);
                *j += 1;
            }
            (*j > start).then_some(v as u32)
        };
        let min = num(&mut j)?;
        let max = if self.s.get(j) == Some(&(',' as u32)) {
            j += 1;
            if self.s.get(j) == Some(&('}' as u32)) {
                None
            } else {
                Some(num(&mut j)?)
            }
        } else {
            Some(min)
        };
        if self.s.get(j) != Some(&('}' as u32)) {
            return None;
        }
        Some((min, max, j + 1 - self.i))
    }

    fn quantifier(&mut self, atom: Node) -> Result<Node, ReError> {
        let (min, max) = match self.peek().and_then(char::from_u32) {
            Some('*') => {
                self.i += 1;
                (0, None)
            }
            Some('+') => {
                self.i += 1;
                (1, None)
            }
            Some('?') => {
                self.i += 1;
                (0, Some(1))
            }
            Some('{') => match self.try_braces() {
                Some((a, b, len)) => {
                    self.i += len;
                    if let Some(b) = b {
                        if b < a {
                            return self.err("numbers out of order in {} quantifier");
                        }
                    }
                    (a, b)
                }
                None => {
                    if self.umode() {
                        return self.err("Incomplete quantifier");
                    }
                    return Ok(atom);
                }
            },
            _ => return Ok(atom),
        };
        if matches!(atom, Node::LineStart | Node::LineEnd | Node::WordB(_))
            || matches!(&atom, Node::Look { ahead: false, .. })
        {
            return self.err("Nothing to repeat");
        }
        let greedy = !self.eat('?');
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn atom(&mut self) -> Result<Node, ReError> {
        let c = self.peek().unwrap();
        match char::from_u32(c).unwrap_or('\0') {
            '.' => {
                self.i += 1;
                Ok(Node::Any)
            }
            '(' => {
                self.i += 1;
                if self.eat('?') {
                    if self.eat(':') {
                        let n = self.disjunction()?;
                        if !self.eat(')') {
                            return self.err("Unterminated group");
                        }
                        return Ok(Node::Group(Box::new(n), None));
                    }
                    if self.eat('<') {
                        let name = self.group_name()?;
                        self.ncaps += 1;
                        let idx = self.ncaps;
                        self.names.push((name, idx));
                        let n = self.disjunction()?;
                        if !self.eat(')') {
                            return self.err("Unterminated group");
                        }
                        return Ok(Node::Group(Box::new(n), Some(idx)));
                    }
                    if matches!(
                        self.peek().and_then(char::from_u32),
                        Some('i' | 'm' | 's' | '-')
                    ) {
                        return self.modifiers();
                    }
                    return self.err("Invalid group");
                }
                self.ncaps += 1;
                let idx = self.ncaps;
                let n = self.disjunction()?;
                if !self.eat(')') {
                    return self.err("Unterminated group");
                }
                Ok(Node::Group(Box::new(n), Some(idx)))
            }
            ')' => self.err("Unmatched ')'"),
            '[' => {
                self.i += 1;
                self.class()
            }
            '\\' => {
                self.i += 1;
                self.atom_escape()
            }
            '*' | '+' | '?' => self.err("Nothing to repeat"),
            '{' => {
                if self.umode() || self.try_braces().is_some() {
                    return self.err("Nothing to repeat");
                }
                self.i += 1;
                Ok(Node::Char(c))
            }
            '}' | ']' if self.umode() => self.err("Lone quantifier brackets"),
            _ => {
                self.i += 1;
                Ok(Node::Char(c))
            }
        }
    }

    fn group_name(&mut self) -> Result<String, ReError> {
        let mut name = String::new();
        loop {
            let Some(mut c) = self.peek() else {
                return self.err("Invalid capture group name");
            };
            self.i += 1;
            if c == '>' as u32 {
                break;
            }
            if c == '\\' as u32 {
                if !self.eat('u') {
                    return self.err("Invalid capture group name");
                }
                c = self.unicode_escape_value(true)?.ok_or(ReError::Syntax(
                    "Invalid Unicode escape in group name".into(),
                ))?;
            } else if (0xD800..0xDC00).contains(&c) {
                if let Some(d) = self.peek().filter(|d| (0xDC00..0xE000).contains(d)) {
                    self.i += 1;
                    c = 0x10000 + ((c - 0xD800) << 10) + (d - 0xDC00);
                }
            }
            let Some(ch) = char::from_u32(c) else {
                return self.err("Invalid capture group name");
            };
            let ok = if name.is_empty() {
                ch == '$' || ch == '_' || unicode_ident::is_xid_start(ch)
            } else {
                ch == '$'
                    || ch == '\u{200c}'
                    || ch == '\u{200d}'
                    || unicode_ident::is_xid_continue(ch)
            };
            if !ok {
                return self.err("Invalid capture group name");
            }
            name.push(ch);
        }
        if name.is_empty() {
            return self.err("Invalid capture group name");
        }
        Ok(name)
    }

    /// `\u` consumed: XXXX, XXXX\uXXXX surrogate pair (unicode mode / names), or {X+}.
    fn unicode_escape_value(&mut self, pairs: bool) -> Result<Option<u32>, ReError> {
        let hex = |p: &Parser, at: usize, n: usize| -> Option<u32> {
            let mut v = 0;
            for k in 0..n {
                let d = char::from_u32(*p.s.get(at + k)?)?.to_digit(16)?;
                v = v * 16 + d;
            }
            Some(v)
        };
        if self.peek() == Some('{' as u32) && (self.umode() || pairs) {
            let mut j = self.i + 1;
            let mut v: u32 = 0;
            let mut n = 0;
            while let Some(d) = self
                .s
                .get(j)
                .and_then(|&c| char::from_u32(c))
                .and_then(|c| c.to_digit(16))
            {
                v = v.saturating_mul(16).saturating_add(d);
                j += 1;
                n += 1;
            }
            if n == 0 || self.s.get(j) != Some(&('}' as u32)) || v > 0x10FFFF {
                return self.err("Invalid Unicode escape");
            }
            self.i = j + 1;
            return Ok(Some(v));
        }
        let Some(v) = hex(self, self.i, 4) else {
            return Ok(None);
        };
        self.i += 4;
        if (self.umode() || pairs)
            && (0xD800..0xDC00).contains(&v)
            && self.peek() == Some('\\' as u32)
            && self.peek_at(1) == Some('u' as u32)
        {
            if let Some(lo) = hex(self, self.i + 2, 4) {
                if (0xDC00..0xE000).contains(&lo) {
                    self.i += 6;
                    return Ok(Some(0x10000 + ((v - 0xD800) << 10) + (lo - 0xDC00)));
                }
            }
        }
        Ok(Some(v))
    }

    fn atom_escape(&mut self) -> Result<Node, ReError> {
        let Some(c) = self.peek() else {
            return self.err("\\ at end of pattern");
        };
        let ch = char::from_u32(c).unwrap_or('\0');
        // Back references
        if ch.is_ascii_digit() && ch != '0' {
            let start = self.i;
            let mut v: usize = 0;
            while let Some(d) = self
                .peek()
                .and_then(char::from_u32)
                .and_then(|c| c.to_digit(10))
            {
                v = v.saturating_mul(10).saturating_add(d as usize);
                self.i += 1;
            }
            if v <= self.total_caps {
                return Ok(Node::BackRef(v));
            }
            if self.umode() {
                return self.err("Invalid escape");
            }
            // Annex B: legacy octal escape or identity escape.
            self.i = start;
            if ch >= '8' {
                self.i += 1;
                return Ok(Node::Char(c));
            }
            return Ok(Node::Char(self.legacy_octal()));
        }
        if ch == 'k' && (self.umode() || self.has_named) {
            self.i += 1;
            if !self.eat('<') {
                return self.err("Invalid named reference");
            }
            let name = self.group_name()?;
            return Ok(Node::NamedRef(name));
        }
        if let Some(set) = self.class_escape()? {
            return Ok(set_node(set));
        }
        Ok(Node::Char(self.character_escape(false)?))
    }

    /// `(?ims-ims:Disjunction)` (ES2025 RegExp pattern modifiers). Cursor after `(?`.
    fn modifiers(&mut self) -> Result<Node, ReError> {
        let flag = |p: &mut Self| -> Option<char> {
            let c = p.peek().and_then(char::from_u32)?;
            matches!(c, 'i' | 'm' | 's').then(|| {
                p.i += 1;
                c
            })
        };
        let mut add = vec![];
        while let Some(c) = flag(self) {
            add.push(c);
        }
        let mut remove = vec![];
        let dash = self.eat('-');
        if dash {
            while let Some(c) = flag(self) {
                remove.push(c);
            }
        }
        if !self.eat(':') {
            return self.err("Invalid group");
        }
        let all: Vec<char> = add.iter().chain(remove.iter()).copied().collect();
        let dup = all.iter().enumerate().any(|(i, c)| all[..i].contains(c));
        if dup || (dash && all.is_empty()) {
            return self.err("Invalid regular expression modifiers");
        }
        // The parser also needs the scoped `i` (e.g. for `\w` under /u).
        let saved = self.flags;
        if add.contains(&'i') {
            self.flags.ignore_case = true;
        } else if remove.contains(&'i') {
            self.flags.ignore_case = false;
        }
        let n = self.disjunction();
        self.flags = saved;
        let n = n?;
        if !self.eat(')') {
            return self.err("Unterminated group");
        }
        let get = |c: char| {
            if add.contains(&c) {
                Some(true)
            } else if remove.contains(&c) {
                Some(false)
            } else {
                None
            }
        };
        Ok(Node::Mod {
            node: Box::new(n),
            ic: get('i'),
            ml: get('m'),
            dot: get('s'),
        })
    }

    fn legacy_octal(&mut self) -> u32 {
        let d = |c: Option<u32>| c.and_then(char::from_u32).and_then(|c| c.to_digit(8));
        let a = d(self.peek()).unwrap();
        self.i += 1;
        let Some(b) = d(self.peek()) else { return a };
        self.i += 1;
        let v = a * 8 + b;
        if a <= 3 {
            if let Some(c) = d(self.peek()) {
                self.i += 1;
                return v * 8 + c;
            }
        }
        v
    }

    /// \d \D \s \S \w \W (and \p which is unsupported). Cursor at the letter.
    fn class_escape(&mut self) -> Result<Option<(CharSet, bool)>, ReError> {
        let c = self.peek().and_then(char::from_u32).unwrap_or('\0');
        let r = match c {
            'd' => (digit_set(), false),
            'D' => (digit_set(), true),
            's' => (space_set(), false),
            'S' => (space_set(), true),
            'w' => (self.word_class(), false),
            'W' => (self.word_class(), true),
            'p' | 'P' if self.umode() => {
                self.i += 1;
                return self.property_escape(c == 'P').map(Some);
            }
            _ => return Ok(None),
        };
        self.i += 1;
        Ok(Some(r))
    }

    /// `\p{..}` / `\P{..}` (ECMA-262 22.2.2.9 UnicodePropertyValueExpression). Cursor
    /// after the `p`.
    fn property_escape(&mut self, negated: bool) -> Result<(CharSet, bool), ReError> {
        if !self.eat('{') {
            return self.err("Invalid property name");
        }
        let mut body = String::new();
        loop {
            match self.peek().and_then(char::from_u32) {
                Some('}') => {
                    self.i += 1;
                    break;
                }
                Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '=' => {
                    body.push(c);
                    self.i += 1;
                }
                _ => return self.err("Invalid property name"),
            }
        }
        let (name, value) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (body.as_str(), None),
        };
        if value.is_none() && aeris_unicode::is_property_of_strings(name) {
            if self.flags.unicode_sets && !negated {
                return Err(ReError::Unsupported("RegExp v flag properties of strings"));
            }
            return self.err("Invalid property name");
        }
        match aeris_unicode::ecma262_property(name, value) {
            // \P is CharacterComplement of the set (before case canonicalization).
            Some(r) if negated => Ok((CharSet(r).negate(0x10FFFF), false)),
            Some(r) => Ok((CharSet(r), false)),
            None => self.err("Invalid property name"),
        }
    }

    fn word_class(&self) -> CharSet {
        let mut w = word_set();
        if self.umode() && self.flags.ignore_case {
            // Characters whose simple case folding is a word character (U+017F, U+212A).
            w.add(0x17f, 0x17f);
            w.add(0x212a, 0x212a);
            w.normalize();
        }
        w
    }

    /// CharacterEscape (cursor after `\`). `in_class`: `\b` and `\-` meanings.
    fn character_escape(&mut self, in_class: bool) -> Result<u32, ReError> {
        let c = self.peek().unwrap();
        self.i += 1;
        let ch = char::from_u32(c).unwrap_or('\0');
        Ok(match ch {
            'f' => 0x0c,
            'n' => 0x0a,
            'r' => 0x0d,
            't' => 0x09,
            'v' => 0x0b,
            'b' if in_class => 0x08,
            '-' if in_class && self.umode() => '-' as u32,
            'c' => match self.peek().and_then(char::from_u32) {
                Some(l) if l.is_ascii_alphabetic() => {
                    self.i += 1;
                    l as u32 % 32
                }
                Some(l) if in_class && !self.umode() && (l.is_ascii_digit() || l == '_') => {
                    self.i += 1;
                    l as u32 % 32
                }
                _ => {
                    if self.umode() {
                        return self.err("Invalid unicode escape");
                    }
                    // Annex B: `\c` is a literal backslash followed by `c`.
                    self.i -= 1;
                    '\\' as u32
                }
            },
            '0' if !self
                .peek()
                .and_then(char::from_u32)
                .is_some_and(|d| d.is_ascii_digit()) =>
            {
                0
            }
            '0'..='7' if !self.umode() => {
                self.i -= 1;
                self.legacy_octal()
            }
            'x' => {
                let h = |c: Option<u32>| c.and_then(char::from_u32).and_then(|c| c.to_digit(16));
                match (h(self.peek()), h(self.peek_at(1))) {
                    (Some(a), Some(b)) => {
                        self.i += 2;
                        a * 16 + b
                    }
                    _ => {
                        if self.umode() {
                            return self.err("Invalid escape");
                        }
                        'x' as u32
                    }
                }
            }
            'u' => match self.unicode_escape_value(false)? {
                Some(v) => v,
                None => {
                    if self.umode() {
                        return self.err("Invalid Unicode escape");
                    }
                    'u' as u32
                }
            },
            _ => {
                if self.umode() {
                    if is_syntax_char(c) || c == '/' as u32 {
                        return Ok(c);
                    }
                    return self.err("Invalid escape");
                }
                // Annex B IdentityEscape: any character except `c` (and `k` with named groups).
                if ch == 'k' && self.has_named {
                    return self.err("Invalid named reference");
                }
                c
            }
        })
    }

    fn class(&mut self) -> Result<Node, ReError> {
        if self.flags.unicode_sets {
            let negated = self.peek() == Some('^' as u32);
            let (set, strings) = self.class_v(0)?;
            if strings.is_empty() {
                // class_v already complemented a negated set.
                let _ = negated;
                return Ok(Node::Class(set, false));
            }
            // Strings match longest first, then single characters, then the empty string.
            let mut strings = strings;
            strings.sort_by_key(|s| std::cmp::Reverse(s.len()));
            let mut alts: Vec<Node> = vec![];
            let mut empty = false;
            for s in strings {
                if s.is_empty() {
                    empty = true;
                } else {
                    alts.push(Node::Seq(s.into_iter().map(Node::Char).collect()));
                }
            }
            if !set.0.is_empty() {
                alts.push(Node::Class(set, false));
            }
            if empty {
                alts.push(Node::Empty);
            }
            return Ok(Node::Group(Box::new(Node::Alt(alts)), None));
        }
        let negated = self.eat('^');
        let mut set = CharSet::default();
        loop {
            let Some(c) = self.peek() else {
                return self.err("Unterminated character class");
            };
            if c == ']' as u32 {
                self.i += 1;
                break;
            }
            let a = self.class_atom()?;
            if self.peek() == Some('-' as u32) && self.peek_at(1).is_some_and(|c| c != ']' as u32) {
                self.i += 1;
                let b = self.class_atom()?;
                match (&a, &b) {
                    (ClassAtom::Char(x), ClassAtom::Char(y)) => {
                        if x > y {
                            return self.err("Range out of order in character class");
                        }
                        set.add(*x, *y);
                    }
                    _ => {
                        if self.umode() {
                            return self.err("Invalid character class");
                        }
                        // Annex B: a class escape in a range makes `-` literal.
                        for at in [a, ClassAtom::Char('-' as u32), b] {
                            match at {
                                ClassAtom::Char(x) => set.add(x, x),
                                ClassAtom::Set(s, neg) => {
                                    set.extend(&if neg { s.negate(self.maxc()) } else { s })
                                }
                            }
                        }
                    }
                }
                continue;
            }
            match a {
                ClassAtom::Char(x) => set.add(x, x),
                ClassAtom::Set(s, neg) => set.extend(&if neg { s.negate(self.maxc()) } else { s }),
            }
        }
        set.normalize();
        Ok(Node::Class(set, negated))
    }

    // ---------- v flag: ClassSetExpression (ECMA-262 22.2.1, 22.2.2.9) ----------

    /// Parses `[...]` contents in unicode-sets mode (cursor after `[`), consuming the
    /// closing `]`. Returns the code point set and the strings (length != 1) it contains.
    fn class_v(&mut self, depth: u32) -> Result<(CharSet, Vec<Vec<u32>>), ReError> {
        if depth > 256 {
            return self.err("Character class nesting too deep");
        }
        let negated = self.eat('^');
        #[derive(PartialEq)]
        enum Mode {
            Union,
            And,
            Sub,
        }
        let mut mode: Option<Mode> = None;
        let mut acc: Option<(CharSet, Vec<Vec<u32>>)> = None;
        // Ranges are only valid in unions (ClassSetRange is not a ClassSetOperand).
        let mut any_range = false;
        loop {
            match self.peek() {
                None => return self.err("Unterminated character class"),
                Some(c) if c == ']' as u32 => {
                    self.i += 1;
                    break;
                }
                _ => {}
            }
            // Operator between operands.
            if acc.is_some() {
                let two = (self.peek(), self.peek_at(1));
                let is2 = |c: char| two == (Some(c as u32), Some(c as u32));
                if (is2('&') || is2('-')) && any_range {
                    return self.err("Invalid set operation in character class");
                }
                if is2('&') {
                    if mode.as_ref().is_some_and(|m| *m != Mode::And) {
                        return self.err("Invalid set operation in character class");
                    }
                    mode = Some(Mode::And);
                    self.i += 2;
                    if self.peek() == Some('&' as u32) {
                        return self.err("Invalid set operation in character class");
                    }
                } else if is2('-') {
                    if mode.as_ref().is_some_and(|m| *m != Mode::Sub) {
                        return self.err("Invalid set operation in character class");
                    }
                    mode = Some(Mode::Sub);
                    self.i += 2;
                } else if matches!(mode, Some(Mode::And) | Some(Mode::Sub)) {
                    return self.err("Invalid set operation in character class");
                } else {
                    mode = Some(Mode::Union);
                }
            }
            if matches!(mode, Some(Mode::And) | Some(Mode::Sub)) && self.peek() == Some(']' as u32)
            {
                return self.err("Invalid set operation in character class");
            }
            let operand = self.class_v_operand(depth)?;
            // ClassSetRange (union only): Char - Char.
            let operand = match operand {
                VOperand::Char(a)
                    if self.peek() == Some('-' as u32) && self.peek_at(1) != Some('-' as u32) =>
                {
                    if matches!(mode, Some(Mode::And) | Some(Mode::Sub)) {
                        return self.err("Invalid set operation in character class");
                    }
                    self.i += 1;
                    let VOperand::Char(b) = self.class_v_operand(depth)? else {
                        return self.err("Invalid character class range");
                    };
                    if a > b {
                        return self.err("Range out of order in character class");
                    }
                    any_range = true;
                    (CharSet(vec![(a, b)]), vec![])
                }
                VOperand::Char(a) => (CharSet(vec![(a, a)]), vec![]),
                VOperand::Set(s, st) => (s, st),
            };
            acc = Some(match (acc, &mode) {
                (None, _) => operand,
                (Some((mut s, mut st)), Some(Mode::Union) | None) => {
                    s.extend(&operand.0);
                    s.normalize();
                    for x in operand.1 {
                        if !st.contains(&x) {
                            st.push(x);
                        }
                    }
                    (s, st)
                }
                (Some((s, st)), Some(Mode::And)) => (
                    s.intersect(&operand.0),
                    st.into_iter().filter(|x| operand.1.contains(x)).collect(),
                ),
                (Some((s, st)), Some(Mode::Sub)) => (
                    s.intersect(&operand.0.negate(0x10FFFF)),
                    st.into_iter().filter(|x| !operand.1.contains(x)).collect(),
                ),
            });
            if mode.is_none() {
                // Decide the mode from what follows the first operand.
                let two = (self.peek(), self.peek_at(1));
                if two != (Some('&' as u32), Some('&' as u32))
                    && two != (Some('-' as u32), Some('-' as u32))
                {
                    mode = Some(Mode::Union);
                }
            }
        }
        let (mut set, strings) = acc.unwrap_or_default();
        set.normalize();
        if negated {
            if !strings.is_empty() {
                return self.err("Negated character class may contain strings");
            }
            set = set.negate(0x10FFFF);
        }
        Ok((set, strings))
    }

    fn class_v_operand(&mut self, depth: u32) -> Result<VOperand, ReError> {
        let Some(c) = self.peek() else {
            return self.err("Unterminated character class");
        };
        let ch = char::from_u32(c).unwrap_or('\0');
        if ch == '[' {
            self.i += 1;
            let (s, st) = self.class_v(depth + 1)?;
            return Ok(VOperand::Set(s, st));
        }
        if ch == '\\' {
            self.i += 1;
            let Some(e) = self.peek().and_then(char::from_u32) else {
                return self.err("\\ at end of pattern");
            };
            if e == 'q' {
                self.i += 1;
                if !self.eat('{') {
                    return self.err("Invalid escape");
                }
                let mut set = CharSet::default();
                let mut strings = vec![];
                let mut cur: Vec<u32> = vec![];
                loop {
                    match self.peek() {
                        None => return self.err("Unterminated class string disjunction"),
                        Some(x) if x == '}' as u32 || x == '|' as u32 => {
                            self.i += 1;
                            let s = std::mem::take(&mut cur);
                            if s.len() == 1 {
                                set.add(s[0], s[0]);
                            } else if !strings.contains(&s) {
                                strings.push(s);
                            }
                            if x == '}' as u32 {
                                break;
                            }
                        }
                        _ => cur.push(self.class_set_character()?),
                    }
                }
                set.normalize();
                return Ok(VOperand::Set(set, strings));
            }
            if let Some((s, neg)) = self.class_escape()? {
                return Ok(VOperand::Set(
                    if neg { s.negate(0x10FFFF) } else { s },
                    vec![],
                ));
            }
            self.i -= 1;
        }
        Ok(VOperand::Char(self.class_set_character()?))
    }

    /// ClassSetCharacter (cursor at the character or its `\`).
    fn class_set_character(&mut self) -> Result<u32, ReError> {
        let Some(c) = self.peek() else {
            return self.err("Unterminated character class");
        };
        let ch = char::from_u32(c).unwrap_or('\0');
        if ch == '\\' {
            self.i += 1;
            let Some(e) = self.peek().and_then(char::from_u32) else {
                return self.err("\\ at end of pattern");
            };
            if "&-!#%,:;<=>@`~".contains(e) {
                self.i += 1;
                return Ok(e as u32);
            }
            if e == 'b' {
                self.i += 1;
                return Ok(8);
            }
            if e.is_ascii_digit() && e != '0' {
                return self.err("Invalid class escape");
            }
            return self.character_escape(true);
        }
        if "()[]{}/-|".contains(ch) {
            return self.err("Invalid character in character class");
        }
        let next = self.peek_at(1);
        if next == Some(c) && "&!#$%*+,.:;<=>?@^`~".contains(ch) {
            return self.err("Invalid set operation in character class");
        }
        self.i += 1;
        Ok(c)
    }

    fn maxc(&self) -> u32 {
        if self.umode() {
            0x10FFFF
        } else {
            0xFFFF
        }
    }

    fn class_atom(&mut self) -> Result<ClassAtom, ReError> {
        let c = self.peek().unwrap();
        if c == '\\' as u32 {
            self.i += 1;
            if self.peek().is_none() {
                return self.err("\\ at end of pattern");
            }
            if let Some((s, neg)) = self.class_escape()? {
                return Ok(ClassAtom::Set(s, neg));
            }
            if !self.umode() {
                let ch = self.peek().and_then(char::from_u32).unwrap_or('\0');
                if ch.is_ascii_digit() {
                    if ch >= '8' {
                        self.i += 1;
                        return Ok(ClassAtom::Char(ch as u32));
                    }
                    return Ok(ClassAtom::Char(self.legacy_octal()));
                }
                if ch == 'k' {
                    self.i += 1;
                    return Ok(ClassAtom::Char('k' as u32));
                }
            } else if self
                .peek()
                .and_then(char::from_u32)
                .is_some_and(|d| d.is_ascii_digit() && d != '0')
            {
                return self.err("Invalid class escape");
            }
            return Ok(ClassAtom::Char(self.character_escape(true)?));
        }
        self.i += 1;
        Ok(ClassAtom::Char(c))
    }
}

enum ClassAtom {
    Char(u32),
    Set(CharSet, bool),
}

enum VOperand {
    Char(u32),
    Set(CharSet, Vec<Vec<u32>>),
}

fn set_node((s, neg): (CharSet, bool)) -> Node {
    Node::Class(s, neg)
}

// ---------- case canonicalization (22.2.2.7.3) ----------

/// Canonicalize(rer, ch).
pub fn canonicalize(c: u32, umode: bool, ignore_case: bool) -> u32 {
    if !ignore_case {
        return c;
    }
    let Some(ch) = char::from_u32(c) else {
        return c;
    };
    if umode {
        return simple_fold(ch) as u32;
    }
    let mut up = ch.to_uppercase();
    let (Some(u), None) = (up.next(), up.next()) else {
        return c;
    };
    let cu = u as u32;
    if cu > 0xFFFF || (c >= 128 && cu < 128) {
        return c;
    }
    cu
}

/// Approximation of Unicode simple case folding (CaseFolding.txt status C and S) built from
/// the standard library's case mappings; documented exceptions are handled explicitly.
fn simple_fold(ch: char) -> char {
    let c = ch as u32;
    // Cherokee: lowercase letters fold to the uppercase block.
    if (0xAB70..=0xABBF).contains(&c) || (0x13F8..=0x13FD).contains(&c) {
        let mut up = ch.to_uppercase();
        if let (Some(u), None) = (up.next(), up.next()) {
            return u;
        }
    }
    if (0x13A0..=0x13F5).contains(&c) {
        return ch;
    }
    match c {
        0x130 | 0x131 => return ch,
        0x1E9E => return '\u{df}',
        _ => {}
    }
    let mut up = ch.to_uppercase();
    let u = match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => {
            let mut lo = ch.to_lowercase();
            return match (lo.next(), lo.next()) {
                (Some(l), None) => l,
                _ => ch,
            };
        }
    };
    let mut lo = u.to_lowercase();
    match (lo.next(), lo.next()) {
        (Some(l), None) => l,
        _ => ch,
    }
}

/// Code points whose canonicalization differs from themselves, per mode (computed once).
fn cased(umode: bool) -> &'static [(u32, u32)] {
    use std::sync::OnceLock;
    static U: OnceLock<Vec<(u32, u32)>> = OnceLock::new();
    static N: OnceLock<Vec<(u32, u32)>> = OnceLock::new();
    let cell = if umode { &U } else { &N };
    cell.get_or_init(|| {
        let max = if umode { 0x10FFFF } else { 0xFFFF };
        let mut v = vec![];
        for c in 0..=max {
            if (0xD800..0xE000).contains(&c) {
                continue;
            }
            let k = canonicalize(c, umode, true);
            if k != c {
                v.push((c, k));
            }
        }
        v
    })
}

/// Set of canonicalized members (for case-insensitive class matching).
fn canon_set(set: &CharSet, umode: bool) -> CharSet {
    let mut out = set.clone();
    for &(c, k) in cased(umode) {
        if set.contains(c) {
            out.add(k, k);
        }
    }
    out.normalize();
    out
}

// ---------- compiled program ----------

#[derive(Debug, Clone)]
enum Inst {
    /// (char, backward, ignore_case)
    Char(u32, bool, bool),
    /// (set, negated, backward, ignore_case)
    Set(usize, bool, bool, bool),
    Any(bool),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    ClearCaps(usize, usize),
    /// Multiline flag.
    LineStart(bool),
    LineEnd(bool),
    /// (want boundary, ignore_case)
    WordB(bool, bool),
    /// (groups, backward, ignore_case)
    BackRef(Vec<usize>, bool, bool),
    Look {
        negate: bool,
        end: usize,
    },
    LookEnd,
    RepInit(usize),
    RepLoop {
        reg: usize,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        exit: usize,
    },
    RepBody {
        pos_reg: usize,
    },
    RepEnd {
        reg: usize,
        pos_reg: usize,
        min: u32,
        head: usize,
    },
    /// Repeat of a single-character matcher (singles[test]) without captures.
    Star {
        test: usize,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        back: bool,
    },
    Match,
}

#[derive(Debug, Clone)]
pub struct Program {
    insts: Vec<Inst>,
    singles: Vec<Inst>,
    sets: Vec<CharSet>,
    pub ncaps: usize,
    pub names: Vec<(String, usize)>,
    nregs: usize,
    pub flags: Flags,
}

struct Compiler<'a> {
    insts: Vec<Inst>,
    singles: Vec<Inst>,
    sets: Vec<CharSet>,
    nregs: usize,
    flags: Flags,
    names: &'a [(String, usize)],
}

/// Highest capture index inside a node (for per-iteration capture reset).
fn cap_range(n: &Node, lo: &mut usize, hi: &mut usize) {
    match n {
        Node::Group(b, idx) => {
            if let Some(i) = idx {
                *lo = (*lo).min(*i);
                *hi = (*hi).max(*i);
            }
            cap_range(b, lo, hi);
        }
        Node::Seq(v) | Node::Alt(v) => v.iter().for_each(|x| cap_range(x, lo, hi)),
        Node::Look { node, .. } | Node::Repeat { node, .. } | Node::Mod { node, .. } => {
            cap_range(node, lo, hi)
        }
        _ => {}
    }
}

impl<'a> Compiler<'a> {
    fn emit(&mut self, i: Inst) -> usize {
        self.insts.push(i);
        self.insts.len() - 1
    }
    fn set(&mut self, s: CharSet) -> usize {
        let s = if self.flags.ignore_case {
            canon_set(&s, self.flags.umode())
        } else {
            s
        };
        self.sets.push(s);
        self.sets.len() - 1
    }
    fn node(&mut self, n: &Node, back: bool) {
        match n {
            Node::Empty => {}
            Node::Mod { node, ic, ml, dot } => {
                let saved = self.flags;
                if let Some(v) = ic {
                    self.flags.ignore_case = *v;
                }
                if let Some(v) = ml {
                    self.flags.multiline = *v;
                }
                if let Some(v) = dot {
                    self.flags.dot_all = *v;
                }
                self.node(node, back);
                self.flags = saved;
            }
            Node::Char(c) => {
                let c = canonicalize(*c, self.flags.umode(), self.flags.ignore_case);
                self.emit(Inst::Char(c, back, self.flags.ignore_case));
            }
            Node::Any => {
                if self.flags.dot_all {
                    let i = self.set(CharSet(vec![(0, 0x10FFFF)]));
                    self.emit(Inst::Set(i, false, back, self.flags.ignore_case));
                } else {
                    self.emit(Inst::Any(back));
                }
            }
            Node::Class(s, neg) => {
                let i = self.set(s.clone());
                self.emit(Inst::Set(i, *neg, back, self.flags.ignore_case));
            }
            Node::Seq(v) => {
                if back {
                    v.iter().rev().for_each(|x| self.node(x, back));
                } else {
                    v.iter().for_each(|x| self.node(x, back));
                }
            }
            Node::Alt(v) => {
                let mut jumps = vec![];
                for (k, x) in v.iter().enumerate() {
                    if k + 1 < v.len() {
                        let split = self.emit(Inst::Split(0, 0));
                        self.node(x, back);
                        jumps.push(self.emit(Inst::Jmp(0)));
                        let next = self.insts.len();
                        self.insts[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(x, back);
                    }
                }
                let end = self.insts.len();
                for j in jumps {
                    self.insts[j] = Inst::Jmp(end);
                }
            }
            Node::Group(b, idx) => match idx {
                Some(i) => {
                    // Backward matching records the end first.
                    let (first, second) = if back {
                        (2 * i + 1, 2 * i)
                    } else {
                        (2 * i, 2 * i + 1)
                    };
                    self.emit(Inst::Save(first));
                    self.node(b, back);
                    self.emit(Inst::Save(second));
                }
                None => self.node(b, back),
            },
            Node::Look {
                ahead,
                negate,
                node,
            } => {
                let at = self.emit(Inst::Look {
                    negate: *negate,
                    end: 0,
                });
                self.node(node, !*ahead);
                self.emit(Inst::LookEnd);
                let end = self.insts.len();
                self.insts[at] = Inst::Look {
                    negate: *negate,
                    end,
                };
            }
            Node::BackRef(i) => {
                self.emit(Inst::BackRef(vec![*i], back, self.flags.ignore_case));
            }
            Node::NamedRef(name) => {
                let idx: Vec<usize> = self
                    .names
                    .iter()
                    .filter(|(n, _)| n == name)
                    .map(|(_, i)| *i)
                    .collect();
                self.emit(Inst::BackRef(idx, back, self.flags.ignore_case));
            }
            Node::LineStart => {
                self.emit(Inst::LineStart(self.flags.multiline));
            }
            Node::LineEnd => {
                self.emit(Inst::LineEnd(self.flags.multiline));
            }
            Node::WordB(b) => {
                self.emit(Inst::WordB(*b, self.flags.ignore_case));
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                if *max == Some(0) {
                    return;
                }
                if matches!(**node, Node::Char(_) | Node::Any | Node::Class(..)) {
                    let at = self.insts.len();
                    self.node(node, back);
                    let single = self.insts.pop().unwrap();
                    debug_assert_eq!(self.insts.len(), at);
                    self.singles.push(single);
                    let test = self.singles.len() - 1;
                    self.emit(Inst::Star {
                        test,
                        min: *min,
                        max: *max,
                        greedy: *greedy,
                        back,
                    });
                    return;
                }
                let (mut lo, mut hi) = (usize::MAX, 0);
                cap_range(node, &mut lo, &mut hi);
                let reg = self.nregs;
                let pos_reg = self.nregs + 1;
                self.nregs += 2;
                self.emit(Inst::RepInit(reg));
                let head = self.emit(Inst::RepLoop {
                    reg,
                    min: *min,
                    max: *max,
                    greedy: *greedy,
                    exit: 0,
                });
                self.emit(Inst::RepBody { pos_reg });
                if lo <= hi {
                    self.emit(Inst::ClearCaps(2 * lo, 2 * hi + 2));
                }
                self.node(node, back);
                self.emit(Inst::RepEnd {
                    reg,
                    pos_reg,
                    min: *min,
                    head,
                });
                let exit = self.insts.len();
                self.insts[head] = Inst::RepLoop {
                    reg,
                    min: *min,
                    max: *max,
                    greedy: *greedy,
                    exit,
                };
            }
        }
    }
}

/// Parse and compile a pattern (UTF-16 source) with flags.
pub fn compile(src: &[u16], flags: Flags) -> Result<Program, ReError> {
    // Pattern characters: code points in unicode mode, code units otherwise.
    let chars: Vec<u32> = if flags.umode() {
        char::decode_utf16(src.iter().copied())
            .map(|r| match r {
                Ok(c) => c as u32,
                Err(e) => e.unpaired_surrogate() as u32,
            })
            .collect()
    } else {
        src.iter().map(|&u| u as u32).collect()
    };
    // Pre-scan: number of capturing groups and whether any group is named (Annex B \k rule).
    let (total_caps, has_named) = prescan(&chars);
    let mut p = Parser {
        s: &chars,
        i: 0,
        flags,
        ncaps: 0,
        names: vec![],
        has_named,
        total_caps,
        depth: 0,
    };
    let node = p.disjunction()?;
    if p.i < chars.len() {
        return p.err("Unmatched ')'");
    }
    // Named groups: duplicates only allowed in different alternatives (checked loosely: any
    // duplicate must not participate in the same alternative path).
    check_names(&node, &p.names)?;
    check_named_refs(&node, &p.names)?;
    let names = p.names.clone();
    let mut c = Compiler {
        insts: vec![],
        singles: vec![],
        sets: vec![],
        nregs: 0,
        flags,
        names: &names,
    };
    c.emit(Inst::Save(0));
    c.node(&node, false);
    c.emit(Inst::Save(1));
    c.emit(Inst::Match);
    let (insts, sets, nregs, singles) = (c.insts, c.sets, c.nregs, c.singles);
    Ok(Program {
        insts,
        singles,
        sets,
        ncaps: p.ncaps,
        names,
        nregs,
        flags,
    })
}

fn prescan(s: &[u32]) -> (usize, bool) {
    let mut n = 0;
    let mut named = false;
    let mut i = 0;
    let mut in_class = false;
    while i < s.len() {
        let c = s[i];
        if c == '\\' as u32 {
            i += 2;
            continue;
        }
        if in_class {
            if c == ']' as u32 {
                in_class = false;
            }
        } else if c == '[' as u32 {
            in_class = true;
        } else if c == '(' as u32 {
            if s.get(i + 1) != Some(&('?' as u32)) {
                n += 1;
            } else if s.get(i + 2) == Some(&('<' as u32))
                && !matches!(s.get(i + 3), Some(&0x3d) | Some(&0x21))
            {
                n += 1;
                named = true;
            }
        }
        i += 1;
    }
    (n, named)
}

fn check_names(node: &Node, names: &[(String, usize)]) -> Result<(), ReError> {
    // Two groups with the same name may only appear in different alternatives of an Alt.
    fn groups_in(n: &Node, out: &mut Vec<usize>) {
        match n {
            Node::Group(b, idx) => {
                if let Some(i) = idx {
                    out.push(*i);
                }
                groups_in(b, out);
            }
            Node::Seq(v) | Node::Alt(v) => v.iter().for_each(|x| groups_in(x, out)),
            Node::Look { node, .. } | Node::Repeat { node, .. } | Node::Mod { node, .. } => {
                groups_in(node, out)
            }
            _ => {}
        }
    }
    fn can_coexist(n: &Node, a: usize, b: usize) -> bool {
        // true if a and b can both participate in one match path
        match n {
            Node::Alt(v) => {
                let side = |x: &Node, g: usize| {
                    let mut o = vec![];
                    groups_in(x, &mut o);
                    o.contains(&g)
                };
                for x in v {
                    if side(x, a) && side(x, b) {
                        return can_coexist(x, a, b);
                    }
                }
                false
            }
            Node::Seq(v) => {
                for x in v {
                    let mut o = vec![];
                    groups_in(x, &mut o);
                    if o.contains(&a) && o.contains(&b) {
                        return can_coexist(x, a, b);
                    }
                }
                true
            }
            Node::Group(b2, _)
            | Node::Look { node: b2, .. }
            | Node::Repeat { node: b2, .. }
            | Node::Mod { node: b2, .. } => {
                let mut o = vec![];
                groups_in(b2, &mut o);
                if o.contains(&a) && o.contains(&b) {
                    can_coexist(b2, a, b)
                } else {
                    true
                }
            }
            _ => true,
        }
    }
    for (i, (n1, g1)) in names.iter().enumerate() {
        for (n2, g2) in &names[i + 1..] {
            if n1 == n2 && can_coexist(node, *g1, *g2) {
                return Err(ReError::Syntax(format!(
                    "Invalid regular expression: Duplicate capture group name '{n1}'"
                )));
            }
        }
    }
    Ok(())
}

fn check_named_refs(node: &Node, names: &[(String, usize)]) -> Result<(), ReError> {
    match node {
        Node::NamedRef(n) if !names.iter().any(|(x, _)| x == n) => Err(ReError::Syntax(format!(
            "Invalid regular expression: Invalid named capture referenced '{n}'"
        ))),
        Node::Group(b, _) => check_named_refs(b, names),
        Node::Seq(v) | Node::Alt(v) => v.iter().try_for_each(|x| check_named_refs(x, names)),
        Node::Look { node, .. } | Node::Repeat { node, .. } | Node::Mod { node, .. } => {
            check_named_refs(node, names)
        }
        _ => Ok(()),
    }
}

// ---------- matcher ----------

/// Result of a successful match: capture start/end code-unit indices (None = undefined).
pub type Captures = Vec<Option<usize>>;

enum Undo {
    Cap(usize, Option<usize>),
    Reg(usize, usize),
}

struct Choice {
    pc: usize,
    pos: usize,
    undo_len: usize,
    kind: ChoiceKind,
}

#[derive(Clone, Copy)]
enum ChoiceKind {
    Plain,
    /// Greedy single-character repeat: give back one character per backtrack down to min_pos.
    Star {
        min_pos: usize,
        back: bool,
    },
    /// Lazy single-character repeat: take one more character per backtrack.
    Lazy {
        count: u32,
        max: Option<u32>,
        test: usize,
        back: bool,
    },
}

/// Upper bound on choice points plus undo entries (memory guard, ~100 MB).
const MAX_BACKTRACK_STATE: usize = 4_000_000;

/// The backtracking step or memory budget ran out.
#[derive(Debug)]
pub struct BudgetExhausted;

pub struct StepLimit {
    pub remaining: u64,
}

fn is_line_term(c: u32) -> bool {
    matches!(c, 0x0a | 0x0d | 0x2028 | 0x2029)
}

impl Program {
    fn word_char(&self, c: u32, ic: bool) -> bool {
        let w = matches!(c, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a);
        w || (self.flags.umode() && ic && (c == 0x17f || c == 0x212a))
    }

    /// Character at `pos` going forward (or ending at `pos` going backward): (value, width).
    fn char_at(&self, s: &[u16], pos: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            if pos == 0 {
                return None;
            }
            let lo = s[pos - 1] as u32;
            if self.flags.umode() && (0xDC00..0xE000).contains(&lo) && pos >= 2 {
                let hi = s[pos - 2] as u32;
                if (0xD800..0xDC00).contains(&hi) {
                    return Some((0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00), 2));
                }
            }
            Some((lo, 1))
        } else {
            let hi = *s.get(pos)? as u32;
            if self.flags.umode() && (0xD800..0xDC00).contains(&hi) {
                if let Some(&lo) = s.get(pos + 1) {
                    let lo = lo as u32;
                    if (0xDC00..0xE000).contains(&lo) {
                        return Some((0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00), 2));
                    }
                }
            }
            Some((hi, 1))
        }
    }

    /// Apply a single-character matcher at pos; the new position on success.
    fn single(&self, m: &Inst, s: &[u16], pos: usize, back: bool) -> Option<usize> {
        let (x, w) = self.char_at(s, pos, back)?;
        let ok = match m {
            Inst::Char(c, _, ic) => self.canon_ic(x, *ic) == *c,
            Inst::Any(_) => !is_line_term(x),
            Inst::Set(i, neg, _, ic) => self.sets[*i].contains(self.canon_ic(x, *ic)) != *neg,
            _ => false,
        };
        ok.then(|| if back { pos - w } else { pos + w })
    }

    fn canon_ic(&self, c: u32, ic: bool) -> u32 {
        canonicalize(c, self.flags.umode(), ic)
    }

    /// Try to match starting exactly at `start`. Err(BudgetExhausted) when the step budget is exhausted.
    pub fn match_at(
        &self,
        s: &[u16],
        start: usize,
        limit: &mut StepLimit,
    ) -> Result<Option<Captures>, BudgetExhausted> {
        let mut caps: Captures = vec![None; 2 * (self.ncaps + 1)];
        let mut regs = vec![0usize; self.nregs];
        let mut undo: Vec<Undo> = vec![];
        let ok = self.run(
            s,
            0,
            start,
            &mut caps,
            &mut regs,
            &mut undo,
            limit,
            self.insts.len(),
        )?;
        Ok(ok.map(|_| caps))
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        s: &[u16],
        pc0: usize,
        pos0: usize,
        caps: &mut Captures,
        regs: &mut [usize],
        undo: &mut Vec<Undo>,
        limit: &mut StepLimit,
        stop: usize,
    ) -> Result<Option<usize>, BudgetExhausted> {
        let mut stack: Vec<Choice> = vec![];
        let base_undo = undo.len();
        let nested = pc0 != 0;
        let mut pc = pc0;
        let mut pos = pos0;
        macro_rules! fail {
            () => {{
                match stack.pop() {
                    Some(ch) => {
                        while undo.len() > ch.undo_len {
                            match undo.pop().unwrap() {
                                Undo::Cap(i, v) => caps[i] = v,
                                Undo::Reg(i, v) => regs[i] = v,
                            }
                        }
                        match ch.kind {
                            ChoiceKind::Plain => {
                                pc = ch.pc;
                                pos = ch.pos;
                            }
                            ChoiceKind::Star { min_pos, back } => {
                                // Give back one character (toward min_pos).
                                let np = if back {
                                    let w = if self.flags.umode()
                                        && ch.pos + 2 <= min_pos
                                        && (0xD800..0xDC00).contains(&s[ch.pos])
                                        && (0xDC00..0xE000).contains(&s[ch.pos + 1])
                                    {
                                        2
                                    } else {
                                        1
                                    };
                                    ch.pos + w
                                } else {
                                    let w = if self.flags.umode()
                                        && ch.pos >= min_pos + 2
                                        && (0xDC00..0xE000).contains(&s[ch.pos - 1])
                                        && (0xD800..0xDC00).contains(&s[ch.pos - 2])
                                    {
                                        2
                                    } else {
                                        1
                                    };
                                    ch.pos - w
                                };
                                if np != min_pos {
                                    stack.push(Choice { pos: np, ..ch });
                                }
                                pc = ch.pc;
                                pos = np;
                            }
                            ChoiceKind::Lazy {
                                count,
                                max,
                                test,
                                back,
                            } => match self.single(&self.singles[test], s, ch.pos, back) {
                                Some(np) => {
                                    if max.is_none_or(|m| count + 1 < m) {
                                        stack.push(Choice {
                                            pos: np,
                                            kind: ChoiceKind::Lazy {
                                                count: count + 1,
                                                max,
                                                test,
                                                back,
                                            },
                                            ..ch
                                        });
                                    }
                                    pc = ch.pc;
                                    pos = np;
                                }
                                None => continue,
                            },
                        }
                        continue;
                    }
                    None => {
                        while undo.len() > base_undo {
                            match undo.pop().unwrap() {
                                Undo::Cap(i, v) => caps[i] = v,
                                Undo::Reg(i, v) => regs[i] = v,
                            }
                        }
                        return Ok(None);
                    }
                }
            }};
        }
        loop {
            if limit.remaining == 0 || stack.len() + undo.len() > MAX_BACKTRACK_STATE {
                return Err(BudgetExhausted);
            }
            limit.remaining -= 1;
            if pc == stop {
                return Ok(Some(pos));
            }
            match &self.insts[pc] {
                Inst::Match => return Ok(Some(pos)),
                Inst::LookEnd => return Ok(Some(pos)),
                Inst::Char(c, back, ic) => match self.char_at(s, pos, *back) {
                    Some((x, w)) if self.canon_ic(x, *ic) == *c => {
                        pos = if *back { pos - w } else { pos + w };
                        pc += 1;
                    }
                    _ => fail!(),
                },
                Inst::Any(back) => match self.char_at(s, pos, *back) {
                    Some((x, w)) if !is_line_term(x) => {
                        pos = if *back { pos - w } else { pos + w };
                        pc += 1;
                    }
                    _ => fail!(),
                },
                Inst::Set(i, neg, back, ic) => match self.char_at(s, pos, *back) {
                    Some((x, w)) if self.sets[*i].contains(self.canon_ic(x, *ic)) != *neg => {
                        pos = if *back { pos - w } else { pos + w };
                        pc += 1;
                    }
                    _ => fail!(),
                },
                Inst::Split(a, b) => {
                    stack.push(Choice {
                        pc: *b,
                        pos,
                        undo_len: undo.len(),
                        kind: ChoiceKind::Plain,
                    });
                    pc = *a;
                }
                Inst::Jmp(t) => pc = *t,
                Inst::Star {
                    test,
                    min,
                    max,
                    greedy,
                    back,
                } => {
                    let m = &self.singles[*test];
                    let mut p = pos;
                    let mut n = 0u32;
                    let mut ok = true;
                    while n < *min {
                        match self.single(m, s, p, *back) {
                            Some(np) => {
                                p = np;
                                n += 1;
                            }
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        fail!();
                    }
                    if *greedy {
                        let start = p;
                        while max.is_none_or(|mx| n < mx) {
                            match self.single(m, s, p, *back) {
                                Some(np) => {
                                    p = np;
                                    n += 1;
                                    limit.remaining = limit.remaining.saturating_sub(1);
                                }
                                None => break,
                            }
                        }
                        if p != start {
                            stack.push(Choice {
                                pc: pc + 1,
                                pos: p,
                                undo_len: undo.len(),
                                kind: ChoiceKind::Star {
                                    min_pos: start,
                                    back: *back,
                                },
                            });
                        }
                    } else if max.is_none_or(|mx| n < mx) {
                        stack.push(Choice {
                            pc: pc + 1,
                            pos: p,
                            undo_len: undo.len(),
                            kind: ChoiceKind::Lazy {
                                count: n,
                                max: *max,
                                test: *test,
                                back: *back,
                            },
                        });
                    }
                    pos = p;
                    pc += 1;
                }
                Inst::Save(i) => {
                    // Undo entries are only needed while a choice point (or an enclosing
                    // lookaround) could restore the old value.
                    if !stack.is_empty() || nested {
                        undo.push(Undo::Cap(*i, caps[*i]));
                    }
                    caps[*i] = Some(pos);
                    pc += 1;
                }
                Inst::ClearCaps(a, b) => {
                    for i in *a..(*b).min(caps.len()) {
                        if caps[i].is_some() {
                            undo.push(Undo::Cap(i, caps[i]));
                            caps[i] = None;
                        }
                    }
                    pc += 1;
                }
                Inst::LineStart(ml) => {
                    let ok = pos == 0 || (*ml && is_line_term(s[pos - 1] as u32));
                    if !ok {
                        fail!();
                    }
                    pc += 1;
                }
                Inst::LineEnd(ml) => {
                    let ok = pos == s.len() || (*ml && is_line_term(s[pos] as u32));
                    if !ok {
                        fail!();
                    }
                    pc += 1;
                }
                Inst::WordB(want, ic) => {
                    let a = pos > 0 && self.word_char(s[pos - 1] as u32, *ic);
                    let b = pos < s.len() && self.word_char(s[pos] as u32, *ic);
                    if (a != b) != *want {
                        fail!();
                    }
                    pc += 1;
                }
                Inst::BackRef(groups, back, ic) => {
                    // The first participating group with this name / index.
                    let mut span = None;
                    for g in groups {
                        if let (Some(a), Some(b)) = (caps[2 * g], caps[2 * g + 1]) {
                            span = Some((a, b));
                            break;
                        }
                    }
                    let Some((a, b)) = span else {
                        pc += 1;
                        continue;
                    };
                    let len = b - a;
                    let ok = if *back {
                        pos >= len
                            && (0..len).all(|k| {
                                self.canon_ic(s[a + k] as u32, *ic)
                                    == self.canon_ic(s[pos - len + k] as u32, *ic)
                            })
                    } else {
                        pos + len <= s.len()
                            && (0..len).all(|k| {
                                self.canon_ic(s[a + k] as u32, *ic)
                                    == self.canon_ic(s[pos + k] as u32, *ic)
                            })
                    };
                    if !ok {
                        fail!();
                    }
                    pos = if *back { pos - len } else { pos + len };
                    pc += 1;
                }
                Inst::Look { negate, end, .. } => {
                    let mark = undo.len();
                    let r = self.run(s, pc + 1, pos, caps, regs, undo, limit, *end - 1)?;
                    match (r.is_some(), *negate) {
                        (true, false) => pc = *end,
                        (false, true) => {
                            pc = *end;
                        }
                        (true, true) => {
                            while undo.len() > mark {
                                match undo.pop().unwrap() {
                                    Undo::Cap(i, v) => caps[i] = v,
                                    Undo::Reg(i, v) => regs[i] = v,
                                }
                            }
                            fail!();
                        }
                        (false, false) => fail!(),
                    }
                }
                Inst::RepInit(r) => {
                    undo.push(Undo::Reg(*r, regs[*r]));
                    regs[*r] = 0;
                    pc += 1;
                }
                Inst::RepLoop {
                    reg,
                    min,
                    max,
                    greedy,
                    exit,
                } => {
                    let n = regs[*reg] as u32;
                    if n < *min {
                        pc += 1;
                    } else if max.is_some_and(|m| n >= m) {
                        pc = *exit;
                    } else if *greedy {
                        stack.push(Choice {
                            pc: *exit,
                            pos,
                            undo_len: undo.len(),
                            kind: ChoiceKind::Plain,
                        });
                        pc += 1;
                    } else {
                        stack.push(Choice {
                            pc: pc + 1,
                            pos,
                            undo_len: undo.len(),
                            kind: ChoiceKind::Plain,
                        });
                        pc = *exit;
                    }
                }
                Inst::RepBody { pos_reg, .. } => {
                    if !stack.is_empty() || nested {
                        undo.push(Undo::Reg(*pos_reg, regs[*pos_reg]));
                    }
                    regs[*pos_reg] = pos;
                    pc += 1;
                }
                Inst::RepEnd {
                    reg,
                    pos_reg,
                    min,
                    head,
                } => {
                    let n = regs[*reg] as u32;
                    // Empty-iteration check: once the minimum is satisfied an iteration that
                    // consumed nothing fails (RepeatMatcher step 2.b).
                    if n >= *min && regs[*pos_reg] == pos {
                        fail!();
                    }
                    if !stack.is_empty() || nested {
                        undo.push(Undo::Reg(*reg, regs[*reg]));
                    }
                    regs[*reg] += 1;
                    pc = *head;
                }
            }
        }
    }
}
