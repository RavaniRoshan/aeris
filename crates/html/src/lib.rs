//! HTML tokenizer: WHATWG 13.2.5 state machine (non-streaming). See docs/implementation-status.md.
#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag(String),
    Comment(String),
    /// Processing instruction (WHATWG 13.2.5.72-76, added to HTML in 2026 revisions).
    ProcessingInstruction {
        target: String,
        data: String,
    },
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
mod tokenizer;

pub use tokenizer::{tokenize_with, Options, State, Tokenizer};

/// Named character reference with its trailing `;` (e.g. "nbsp;"), from the HTML table.
pub fn named_reference(name_with_semicolon: &str) -> Option<&'static str> {
    entities::ENTITIES
        .binary_search_by(|(e, _)| (*e).cmp(name_with_semicolon))
        .ok()
        .map(|k| entities::ENTITIES[k].1)
}

/// Tokenize a complete document for the tree builder: raw-text states are entered after the
/// corresponding start tags (HTML namespace approximation of tree-builder control).
pub fn tokenize(input: &str, limits: Limits) -> Result<Vec<Token>, Error> {
    tokenize_with(
        input,
        limits,
        &Options {
            auto_raw_text: true,
            ..Options::default()
        },
    )
}

#[cfg(test)]
mod tests;
