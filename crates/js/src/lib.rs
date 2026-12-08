//! Aeris independent ECMAScript engine (M3). Supported subset: docs/implementation-status.md.
//! Strings are sequences of UTF-16 code units (`JsStr`) so lone surrogates are representable.
#![forbid(unsafe_code)]

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod value;

/// ECMAScript String value: UTF-16 code units.
pub type JsStr = Vec<u16>;

#[cfg(test)]
mod parser_tests;
