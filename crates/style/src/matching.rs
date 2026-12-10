//! Selector matching against the arena DOM.
use aeris_css::{Combinator, Selector, Simple};
use aeris_dom::{Document, NodeData, NodeId, Ns};

pub(crate) fn attr<'a>(doc: &'a Document, id: NodeId, k: &str) -> Option<&'a str> {
    match &doc.node(id)?.data {
        NodeData::Element { attrs, .. } => attrs
            .iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str()),
        _ => None,
    }
}

pub(crate) fn parent_el(doc: &Document, id: NodeId) -> Option<NodeId> {
    let p = doc.node(id)?.parent?;
    doc.name(p).map(|_| p)
}

fn element_siblings(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let Some(p) = doc.node(id).and_then(|n| n.parent) else {
        return vec![id];
    };
    doc.node(p)
        .unwrap()
        .children
        .iter()
        .copied()
        .filter(|c| doc.name(*c).is_some())
        .collect()
}

fn is_html(doc: &Document, el: NodeId) -> bool {
    doc.ns(el) == Some(Ns::Html)
}

/// Disabled state of the built-in controls that participate in :enabled/:disabled.
fn disabled_state(doc: &Document, el: NodeId) -> Option<bool> {
    if !is_html(doc, el) {
        return None;
    }
    let name = doc.name(el)?;
    if !matches!(
        name,
        "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
    ) {
        return None;
    }
    if attr(doc, el, "disabled").is_some() {
        return Some(true);
    }
    if name == "optgroup" {
        return Some(false);
    }
    let mut child = el;
    while let Some(parent) = parent_el(doc, child) {
        if is_html(doc, parent) {
            if name == "option" {
                match doc.name(parent) {
                    Some("select" | "hr" | "datalist" | "option") => break,
                    Some("optgroup") => return Some(attr(doc, parent, "disabled").is_some()),
                    _ => {}
                }
            } else if doc.name(parent) == Some("fieldset")
                && attr(doc, parent, "disabled").is_some()
            {
                // Only the subtree of the first HTML legend child is exempt.
                let in_first_legend = is_html(doc, child)
                    && doc.name(child) == Some("legend")
                    && doc
                        .node(parent)?
                        .children
                        .iter()
                        .copied()
                        .find(|id| is_html(doc, *id) && doc.name(*id) == Some("legend"))
                        == Some(child);
                if !in_first_legend {
                    return Some(true);
                }
            }
        }
        child = parent;
    }
    Some(false)
}

fn lang_of(doc: &Document, el: NodeId) -> Option<String> {
    let mut cur = Some(el);
    while let Some(c) = cur {
        if let Some(l) = attr(doc, c, "xml:lang").or_else(|| attr(doc, c, "lang")) {
            return Some(l.to_ascii_lowercase());
        }
        cur = parent_el(doc, c);
    }
    None
}

fn nth_matches(a: i32, b: i32, pos: i32) -> bool {
    // pos = a*n + b for some n >= 0 (pos is 1-based).
    if a == 0 {
        return pos == b;
    }
    let d = pos - b;
    d % a == 0 && d / a >= 0
}

fn match_simple(doc: &Document, el: NodeId, s: &Simple) -> bool {
    match s {
        Simple::Universal => true,
        Simple::Type(t) => {
            let n = doc.name(el).unwrap_or("");
            if is_html(doc, el) {
                n.eq_ignore_ascii_case(t)
            } else {
                n == t || n.eq_ignore_ascii_case(t)
            }
        }
        Simple::Id(i) => attr(doc, el, "id") == Some(i.as_str()),
        Simple::Class(c) => {
            attr(doc, el, "class").is_some_and(|v| v.split_ascii_whitespace().any(|x| x == c))
        }
        Simple::AttrExists(a) => attr(doc, el, a).is_some(),
        Simple::AttrEq(a, v) => attr(doc, el, a) == Some(v.as_str()),
        Simple::Attr(a, op, v, ci) => {
            let Some(val) = attr(doc, el, a) else {
                return false;
            };
            let (val, v) = if *ci {
                (val.to_ascii_lowercase(), v.to_ascii_lowercase())
            } else {
                (val.to_string(), v.clone())
            };
            match op {
                '=' => val == v,
                '~' => !v.is_empty() && val.split_ascii_whitespace().any(|x| x == v),
                '|' => val == v || val.starts_with(&format!("{v}-")),
                '^' => !v.is_empty() && val.starts_with(&v),
                '$' => !v.is_empty() && val.ends_with(&v),
                '*' => !v.is_empty() && val.contains(&v),
                _ => false,
            }
        }
        Simple::Not(list) => !list.iter().any(|x| matches_element(doc, x, el)),
        Simple::Is(list) | Simple::Where(list) => list.iter().any(|x| matches_element(doc, x, el)),
        Simple::Lang(l) => {
            lang_of(doc, el).is_some_and(|x| x == *l || x.starts_with(&format!("{l}-")))
        }
        Simple::Nth {
            a,
            b,
            last,
            of_type,
        } => {
            let mut sib = element_siblings(doc, el);
            if *of_type {
                let n = doc.name(el);
                sib.retain(|x| doc.name(*x) == n);
            }
            if *last {
                sib.reverse();
            }
            let pos = sib.iter().position(|x| *x == el).unwrap_or(0) as i32 + 1;
            nth_matches(*a, *b, pos)
        }
        Simple::PseudoClass(p) => match p.as_str() {
            "root" => doc
                .node(el)
                .and_then(|n| n.parent)
                .and_then(|p| doc.node(p))
                .is_some_and(|n| n.data == NodeData::Document),
            "first-child" => element_siblings(doc, el).first() == Some(&el),
            "last-child" => element_siblings(doc, el).last() == Some(&el),
            "only-child" => element_siblings(doc, el) == [el],
            "first-of-type" | "last-of-type" | "only-of-type" => {
                let n = doc.name(el);
                let sib: Vec<NodeId> = element_siblings(doc, el)
                    .into_iter()
                    .filter(|x| doc.name(*x) == n)
                    .collect();
                match p.as_str() {
                    "first-of-type" => sib.first() == Some(&el),
                    "last-of-type" => sib.last() == Some(&el),
                    _ => sib == [el],
                }
            }
            "empty" => doc.node(el).unwrap().children.iter().all(|c| {
                matches!(
                    &doc.node(*c).unwrap().data,
                    NodeData::Comment(_) | NodeData::ProcessingInstruction { .. }
                ) || matches!(&doc.node(*c).unwrap().data, NodeData::Text(t) if t.is_empty())
            }),
            "link" | "any-link" => {
                matches!(doc.name(el), Some("a" | "area" | "link"))
                    && attr(doc, el, "href").is_some()
            }
            "checked" => {
                (matches!(doc.name(el), Some("input"))
                    && matches!(
                        attr(doc, el, "type")
                            .map(|t| t.to_ascii_lowercase())
                            .as_deref(),
                        Some("checkbox" | "radio")
                    )
                    && doc.checkedness(el))
                    || (doc.name(el) == Some("option") && attr(doc, el, "selected").is_some())
            }
            "focus" | "focus-visible" => doc.focused == Some(el),
            "focus-within" => inclusive_ancestor(doc, el, doc.focused),
            "hover" => inclusive_ancestor(doc, el, doc.hovered),
            "placeholder-shown" => {
                matches!(doc.name(el), Some("input" | "textarea"))
                    && attr(doc, el, "placeholder").is_some()
                    && doc.control_value(el).is_empty()
            }
            "disabled" => disabled_state(doc, el) == Some(true),
            "enabled" => disabled_state(doc, el) == Some(false),
            "required" => attr(doc, el, "required").is_some(),
            "optional" => {
                matches!(doc.name(el), Some("input" | "select" | "textarea"))
                    && attr(doc, el, "required").is_none()
            }
            "defined" => true,
            // No interaction state, URL fragment or history exists in static rendering;
            // :visited never matches (privacy-preserving).
            _ => false,
        },
    }
}

/// True if `el` is `n` or an ancestor of it.
fn inclusive_ancestor(doc: &Document, el: NodeId, n: Option<NodeId>) -> bool {
    let mut cur = n;
    let mut depth = 0;
    while let Some(c) = cur {
        if c == el {
            return true;
        }
        depth += 1;
        if depth > 4096 {
            return false;
        }
        cur = doc.node(c).and_then(|x| x.parent);
    }
    false
}

fn match_from(doc: &Document, sel: &Selector, idx: usize, el: NodeId) -> bool {
    if !sel.compounds[idx].iter().all(|s| match_simple(doc, el, s)) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    match sel.combinators[idx - 1] {
        Combinator::Descendant => {
            let mut a = parent_el(doc, el);
            while let Some(x) = a {
                if match_from(doc, sel, idx - 1, x) {
                    return true;
                }
                a = parent_el(doc, x);
            }
            false
        }
        Combinator::Child => parent_el(doc, el).is_some_and(|p| match_from(doc, sel, idx - 1, p)),
        Combinator::NextSibling | Combinator::SubsequentSibling => {
            let sib = element_siblings(doc, el);
            let pos = sib.iter().position(|x| *x == el).unwrap_or(0);
            if sel.combinators[idx - 1] == Combinator::NextSibling {
                pos > 0 && match_from(doc, sel, idx - 1, sib[pos - 1])
            } else {
                sib[..pos].iter().any(|x| match_from(doc, sel, idx - 1, *x))
            }
        }
    }
}

/// Element matches the selector, ignoring any pseudo-element part.
pub(crate) fn matches_element(doc: &Document, sel: &Selector, el: NodeId) -> bool {
    match_from(doc, sel, sel.compounds.len() - 1, el)
}

/// Element matches the selector (selectors targeting pseudo-elements never match elements).
pub fn matches(doc: &Document, sel: &Selector, el: NodeId) -> bool {
    sel.pseudo.is_none() && matches_element(doc, sel, el)
}
