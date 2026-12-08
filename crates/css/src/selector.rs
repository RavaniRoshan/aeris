//! Selectors Level 4 subset: type, universal, id, class, [attr], [attr=v], a few pseudo-classes,
//! and the four combinators. Anything else drops the rule and is reported as unsupported.
use crate::*;

#[derive(Debug)]
pub enum SelErr {
    Invalid,
    Unsupported(String),
}

pub const SUPPORTED_PSEUDO: &[&str] = &[
    "hover",
    "active",
    "focus",
    "visited",
    "link",
    "first-child",
    "last-child",
    "only-child",
    "root",
    "empty",
];

pub fn parse_list(t: &[Tok]) -> Result<Vec<Selector>, SelErr> {
    let mut out = vec![];
    for part in t.split(|x| *x == Tok::Comma) {
        out.push(parse_one(part)?);
    }
    Ok(out)
}

fn parse_one(t: &[Tok]) -> Result<Selector, SelErr> {
    let mut i = 0;
    while i < t.len() && t[i] == Tok::Ws {
        i += 1;
    }
    let mut end = t.len();
    while end > i && t[end - 1] == Tok::Ws {
        end -= 1;
    }
    let t = &t[i..end];
    if t.is_empty() {
        return Err(SelErr::Invalid);
    }
    let mut sel = Selector {
        compounds: vec![],
        combinators: vec![],
    };
    let mut cur: Vec<Simple> = vec![];
    let mut i = 0;
    let mut pending: Option<Combinator> = None;
    while i < t.len() {
        let comb = match &t[i] {
            Tok::Ws => Some(Combinator::Descendant),
            Tok::Delim('>') => Some(Combinator::Child),
            Tok::Delim('+') => Some(Combinator::NextSibling),
            Tok::Delim('~') => Some(Combinator::SubsequentSibling),
            _ => None,
        };
        if let Some(c) = comb {
            // Explicit combinators override the descendant one implied by surrounding whitespace.
            match (&pending, &c) {
                (Some(Combinator::Descendant), _) | (None, _) => pending = Some(c),
                (Some(_), Combinator::Descendant) => {}
                (Some(_), _) => return Err(SelErr::Invalid),
            }
            i += 1;
            continue;
        }
        if let Some(c) = pending.take() {
            if cur.is_empty() {
                return Err(SelErr::Invalid);
            }
            sel.compounds.push(std::mem::take(&mut cur));
            sel.combinators.push(c);
        }
        match &t[i] {
            Tok::Ident(n) => {
                if !cur.is_empty() {
                    return Err(SelErr::Invalid);
                }
                cur.push(Simple::Type(n.to_ascii_lowercase()));
            }
            Tok::Delim('*') => {
                if !cur.is_empty() {
                    return Err(SelErr::Invalid);
                }
                cur.push(Simple::Universal);
            }
            Tok::Delim('|') => return Err(SelErr::Unsupported("namespace selectors".into())),
            Tok::Hash(h) => cur.push(Simple::Id(h.clone())),
            Tok::Delim('.') => match t.get(i + 1) {
                Some(Tok::Ident(c)) => {
                    cur.push(Simple::Class(c.clone()));
                    i += 1;
                }
                _ => return Err(SelErr::Invalid),
            },
            Tok::Open('[') => {
                let mut j = i + 1;
                let mut inner = vec![];
                while j < t.len() && t[j] != Tok::Close(']') {
                    if t[j] != Tok::Ws {
                        inner.push(&t[j]);
                    }
                    j += 1;
                }
                if j >= t.len() {
                    return Err(SelErr::Invalid);
                }
                match inner.as_slice() {
                    [Tok::Ident(a)] => cur.push(Simple::AttrExists(a.to_ascii_lowercase())),
                    [Tok::Ident(a), Tok::Delim('='), Tok::Ident(v) | Tok::Str(v)] => {
                        cur.push(Simple::AttrEq(a.to_ascii_lowercase(), v.clone()))
                    }
                    [Tok::Ident(_), Tok::Delim('~' | '|' | '^' | '$' | '*'), ..] => {
                        return Err(SelErr::Unsupported(
                            "attribute selector operators other than =".into(),
                        ))
                    }
                    [Tok::Ident(_), Tok::Delim('='), _, Tok::Ident(_)] => {
                        return Err(SelErr::Unsupported("attribute selector case flags".into()))
                    }
                    _ => return Err(SelErr::Invalid),
                }
                i = j;
            }
            Tok::Colon => match t.get(i + 1) {
                Some(Tok::Colon) => {
                    let n = match t.get(i + 2) {
                        Some(Tok::Ident(n) | Tok::Function(n)) => n.clone(),
                        _ => String::new(),
                    };
                    return Err(SelErr::Unsupported(format!("::{n}")));
                }
                Some(Tok::Ident(n)) => {
                    let n = n.to_ascii_lowercase();
                    if !SUPPORTED_PSEUDO.contains(&n.as_str()) {
                        return Err(SelErr::Unsupported(format!(":{n}")));
                    }
                    cur.push(Simple::PseudoClass(n));
                    i += 1;
                }
                Some(Tok::Function(n)) => {
                    return Err(SelErr::Unsupported(format!(
                        ":{}()",
                        n.to_ascii_lowercase()
                    )))
                }
                _ => return Err(SelErr::Invalid),
            },
            _ => return Err(SelErr::Invalid),
        }
        i += 1;
    }
    if pending.is_some() || cur.is_empty() {
        return Err(SelErr::Invalid);
    }
    sel.compounds.push(cur);
    Ok(sel)
}

impl Selector {
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut s = (0, 0, 0);
        for s1 in self.compounds.iter().flatten() {
            match s1 {
                Simple::Id(_) => s.0 += 1,
                Simple::Class(_)
                | Simple::AttrExists(_)
                | Simple::AttrEq(..)
                | Simple::PseudoClass(_) => s.1 += 1,
                Simple::Type(_) => s.2 += 1,
                Simple::Universal => {}
            }
        }
        s
    }
}
