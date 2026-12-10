//! Selectors Level 4 subset: type, universal, id, class, attribute selectors (all operators,
//! `i`/`s` flags), structural and state pseudo-classes, :not()/:is()/:where(), :nth-*(),
//! :lang(), and the pseudo-elements ::before/::after/::first-line/::first-letter/::marker (also
//! in the CSS2 single-colon form). Namespace prefixes and other pseudo-elements drop the rule
//! and are reported as unsupported.
use crate::*;

#[derive(Debug)]
pub enum SelErr {
    Invalid,
    Unsupported(String),
}

/// Pseudo-classes taking no argument that the matcher understands.
pub const SUPPORTED_PSEUDO: &[&str] = &[
    "hover",
    "active",
    "focus",
    "focus-within",
    "focus-visible",
    "visited",
    "link",
    "any-link",
    "first-child",
    "last-child",
    "only-child",
    "first-of-type",
    "last-of-type",
    "only-of-type",
    "root",
    "empty",
    "checked",
    "disabled",
    "enabled",
    "target",
    "defined",
    "required",
    "optional",
    "read-only",
    "read-write",
    "placeholder-shown",
    "indeterminate",
    "default",
];

pub fn parse_list(t: &[Tok]) -> Result<Vec<Selector>, SelErr> {
    let mut out = vec![];
    for part in split_commas(t) {
        out.push(parse_one(part)?);
    }
    Ok(out)
}

/// Split on top-level commas (commas inside functions/brackets belong to their argument).
fn split_commas(t: &[Tok]) -> Vec<&[Tok]> {
    let mut parts = vec![];
    let mut depth = 0i32;
    let mut start = 0;
    for (i, x) in t.iter().enumerate() {
        match x {
            Tok::Function(_) | Tok::Open(_) => depth += 1,
            Tok::Close(_) => depth -= 1,
            Tok::Comma if depth == 0 => {
                parts.push(&t[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&t[start..]);
    parts
}

fn trim(t: &[Tok]) -> &[Tok] {
    let mut i = 0;
    let mut end = t.len();
    while i < end && t[i] == Tok::Ws {
        i += 1;
    }
    while end > i && t[end - 1] == Tok::Ws {
        end -= 1;
    }
    &t[i..end]
}

/// Index of the token closing the function/bracket opened at `t[i]`.
fn close_of(t: &[Tok], i: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (j, x) in t.iter().enumerate().skip(i) {
        match x {
            Tok::Function(_) | Tok::Open(_) => depth += 1,
            Tok::Close(_) => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// An+B microsyntax (CSS Syntax 6.1) from argument tokens; returns (a, b).
fn parse_anb(t: &[Tok]) -> Option<(i32, i32)> {
    let mut s = String::new();
    for x in t {
        match x {
            Tok::Ws => s.push(' '),
            Tok::Ident(i) => s.push_str(i),
            Tok::Number(n) => {
                if *n >= 0.0 && !s.ends_with('-') && !s.ends_with('+') && !s.is_empty() {
                    s.push('+');
                }
                s.push_str(&format!("{}", *n as i64));
            }
            Tok::Dimension(n, u) => s.push_str(&format!("{}{u}", *n as i64)),
            Tok::Delim(c) => s.push(*c),
            _ => return None,
        }
    }
    let s: String = s.to_ascii_lowercase();
    let s = s.trim();
    match s {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let compact: String = s.chars().filter(|c| *c != ' ').collect();
    if let Some(k) = compact.find('n') {
        let (a, rest) = compact.split_at(k);
        let a = match a {
            "" | "+" => 1,
            "-" => -1,
            x => x.parse().ok()?,
        };
        let rest = &rest[1..];
        let b = if rest.is_empty() {
            0
        } else {
            rest.parse().ok()?
        };
        Some((a, b))
    } else {
        Some((0, compact.parse().ok()?))
    }
}

fn pseudo_element(n: &str) -> Option<PseudoElement> {
    Some(match n {
        "before" => PseudoElement::Before,
        "after" => PseudoElement::After,
        "first-line" => PseudoElement::FirstLine,
        "first-letter" => PseudoElement::FirstLetter,
        "marker" => PseudoElement::Marker,
        _ => return None,
    })
}

fn parse_one(t: &[Tok]) -> Result<Selector, SelErr> {
    let t = trim(t);
    if t.is_empty() {
        return Err(SelErr::Invalid);
    }
    let mut sel = Selector {
        compounds: vec![],
        combinators: vec![],
        pseudo: None,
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
            match (&pending, &c) {
                (Some(Combinator::Descendant), _) | (None, _) => pending = Some(c),
                (Some(_), Combinator::Descendant) => {}
                (Some(_), _) => return Err(SelErr::Invalid),
            }
            i += 1;
            continue;
        }
        if sel.pseudo.is_some() {
            // Nothing may follow a pseudo-element (user-action pseudo-classes excepted).
            return Err(SelErr::Invalid);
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
                if t.get(i + 1) == Some(&Tok::Delim('|')) {
                    return Err(SelErr::Unsupported("namespace selectors".into()));
                }
                cur.push(Simple::Type(n.to_ascii_lowercase()));
            }
            Tok::Delim('*') => {
                if !cur.is_empty() {
                    return Err(SelErr::Invalid);
                }
                if t.get(i + 1) == Some(&Tok::Delim('|')) {
                    return Err(SelErr::Unsupported("namespace selectors".into()));
                }
                cur.push(Simple::Universal);
            }
            Tok::Delim('|') => return Err(SelErr::Unsupported("namespace selectors".into())),
            Tok::Hash(h) => {
                if h.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    return Err(SelErr::Invalid);
                }
                cur.push(Simple::Id(h.clone()))
            }
            Tok::Delim('.') => match t.get(i + 1) {
                Some(Tok::Ident(c)) => {
                    cur.push(Simple::Class(c.clone()));
                    i += 1;
                }
                _ => return Err(SelErr::Invalid),
            },
            Tok::Open('[') => {
                let j = close_of(t, i).ok_or(SelErr::Invalid)?;
                let inner: Vec<&Tok> = t[i + 1..j].iter().filter(|x| **x != Tok::Ws).collect();
                cur.push(parse_attr(&inner)?);
                i = j;
            }
            Tok::Colon => {
                let elem = t.get(i + 1) == Some(&Tok::Colon);
                let k = if elem { i + 2 } else { i + 1 };
                match t.get(k) {
                    Some(Tok::Ident(n)) => {
                        let n = n.to_ascii_lowercase();
                        if let Some(pe) = pseudo_element(&n)
                            .filter(|pe| elem || !matches!(pe, PseudoElement::Marker))
                        {
                            if !elem
                                && !matches!(
                                    n.as_str(),
                                    "before" | "after" | "first-line" | "first-letter"
                                )
                            {
                                return Err(SelErr::Invalid);
                            }
                            sel.pseudo = Some(pe);
                        } else if elem {
                            return Err(SelErr::Unsupported(format!("::{n}")));
                        } else if SUPPORTED_PSEUDO.contains(&n.as_str()) {
                            cur.push(Simple::PseudoClass(n));
                        } else {
                            return Err(SelErr::Unsupported(format!(":{n}")));
                        }
                        i = k;
                    }
                    Some(Tok::Function(n)) if !elem => {
                        let n = n.to_ascii_lowercase();
                        let end = close_of(t, k).ok_or(SelErr::Invalid)?;
                        let args = trim(&t[k + 1..end]);
                        cur.push(parse_functional(&n, args)?);
                        i = end;
                    }
                    Some(Tok::Function(n)) => {
                        return Err(SelErr::Unsupported(format!(
                            "::{}()",
                            n.to_ascii_lowercase()
                        )))
                    }
                    _ => return Err(SelErr::Invalid),
                }
            }
            _ => return Err(SelErr::Invalid),
        }
        i += 1;
    }
    if pending.is_some() {
        return Err(SelErr::Invalid);
    }
    if cur.is_empty() {
        if sel.pseudo.is_some() {
            cur.push(Simple::Universal);
        } else {
            return Err(SelErr::Invalid);
        }
    }
    sel.compounds.push(cur);
    Ok(sel)
}

fn parse_attr(inner: &[&Tok]) -> Result<Simple, SelErr> {
    let (name, rest) = match inner {
        [Tok::Ident(a), rest @ ..] => (a.to_ascii_lowercase(), rest),
        [Tok::Delim('*' | '|'), ..] => {
            return Err(SelErr::Unsupported("namespace selectors".into()))
        }
        _ => return Err(SelErr::Invalid),
    };
    if rest.is_empty() {
        return Ok(Simple::AttrExists(name));
    }
    if matches!(rest.first(), Some(Tok::Delim('|')))
        && !matches!(rest.get(1), Some(Tok::Delim('=')))
    {
        return Err(SelErr::Unsupported("namespace selectors".into()));
    }
    let (op, rest) = match rest {
        [Tok::Delim('='), rest @ ..] => ('=', rest),
        [Tok::Delim(c @ ('~' | '|' | '^' | '$' | '*')), Tok::Delim('='), rest @ ..] => (*c, rest),
        _ => return Err(SelErr::Invalid),
    };
    let (value, rest) = match rest {
        [Tok::Ident(v) | Tok::Str(v), rest @ ..] => (v.clone(), rest),
        _ => return Err(SelErr::Invalid),
    };
    let ci = match rest {
        [] => false,
        [Tok::Ident(f)] if f.eq_ignore_ascii_case("i") => true,
        [Tok::Ident(f)] if f.eq_ignore_ascii_case("s") => false,
        _ => return Err(SelErr::Invalid),
    };
    if op == '=' && !ci {
        return Ok(Simple::AttrEq(name, value));
    }
    Ok(Simple::Attr(name, op, value, ci))
}

fn parse_functional(n: &str, args: &[Tok]) -> Result<Simple, SelErr> {
    match n {
        "not" | "is" | "where" | "matches" | "-webkit-any" => {
            let list = if matches!(n, "is" | "where") {
                // Each invalid complex selector is discarded independently. An empty
                // result is still a valid list and matches no element.
                split_commas(args)
                    .into_iter()
                    .filter_map(|part| parse_one(part).ok())
                    .filter(|s| s.pseudo.is_none())
                    .collect()
            } else {
                parse_list(args)?
            };
            if list.iter().any(|s| s.pseudo.is_some()) {
                return Err(SelErr::Invalid);
            }
            Ok(match n {
                "not" => Simple::Not(list),
                "where" => Simple::Where(list),
                _ => Simple::Is(list),
            })
        }
        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
            // `of S` filters are not supported.
            if args
                .iter()
                .any(|x| matches!(x, Tok::Ident(i) if i.eq_ignore_ascii_case("of")))
            {
                return Err(SelErr::Unsupported(format!(":{n}(... of S)")));
            }
            let (a, b) = parse_anb(args).ok_or(SelErr::Invalid)?;
            Ok(Simple::Nth {
                a,
                b,
                last: n.contains("last"),
                of_type: n.ends_with("of-type"),
            })
        }
        "lang" => match args {
            [Tok::Ident(l) | Tok::Str(l)] => Ok(Simple::Lang(l.to_ascii_lowercase())),
            _ => Err(SelErr::Invalid),
        },
        _ => Err(SelErr::Unsupported(format!(":{n}()"))),
    }
}

impl Selector {
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut s = (0, 0, 0);
        for s1 in self.compounds.iter().flatten() {
            add_spec(s1, &mut s);
        }
        if self.pseudo.is_some() {
            s.2 += 1;
        }
        s
    }
}

fn add_spec(x: &Simple, s: &mut (u32, u32, u32)) {
    match x {
        Simple::Id(_) => s.0 += 1,
        Simple::Class(_)
        | Simple::AttrExists(_)
        | Simple::AttrEq(..)
        | Simple::Attr(..)
        | Simple::PseudoClass(_)
        | Simple::Nth { .. }
        | Simple::Lang(_) => s.1 += 1,
        Simple::Type(_) => s.2 += 1,
        Simple::Universal | Simple::Where(_) => {}
        Simple::Not(l) | Simple::Is(l) => {
            let m = l.iter().map(|x| x.specificity()).max().unwrap_or((0, 0, 0));
            s.0 += m.0;
            s.1 += m.1;
            s.2 += m.2;
        }
    }
}
