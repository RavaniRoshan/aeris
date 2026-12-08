//! CSS syntax (tokenizer, rules, declarations) and selectors. Subset; see implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Function(String),
    AtKeyword(String),
    Hash(String),
    Str(String),
    Url(String),
    Number(f32),
    Percentage(f32),
    Dimension(f32, String),
    Delim(char),
    Ws,
    Colon,
    Semicolon,
    Comma,
    Open(char),
    Close(char),
    Bad,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ComponentValue {
    Ident(String),
    Hash(String),
    Str(String),
    Url(String),
    Number(f32),
    Percentage(f32),
    Dimension(f32, String),
    Delim(char),
    Comma,
    Function(String, Vec<ComponentValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: Vec<ComponentValue>,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Simple {
    Universal,
    Type(String),
    Id(String),
    Class(String),
    AttrExists(String),
    AttrEq(String, String),
    PseudoClass(String),
}

/// Compound selectors from left to right; `combinators[i]` joins `compounds[i]` and `compounds[i+1]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub compounds: Vec<Vec<Simple>>,
    pub combinators: Vec<Combinator>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// Constructs that were dropped because they are not implemented (never silently).
    pub unsupported: Vec<String>,
}

mod selector;
mod syntax;
pub use selector::SUPPORTED_PSEUDO;
pub use syntax::{parse_declarations, parse_stylesheet, tokenize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorError {
    Invalid,
    Unsupported(String),
}

/// Parse a selector list (e.g. for `querySelector`).
pub fn parse_selector_list(s: &str) -> Result<Vec<Selector>, SelectorError> {
    let toks = tokenize(s);
    selector::parse_list(&toks).map_err(|e| match e {
        selector::SelErr::Invalid => SelectorError::Invalid,
        selector::SelErr::Unsupported(u) => SelectorError::Unsupported(u),
    })
}

#[cfg(test)]
mod tests;
