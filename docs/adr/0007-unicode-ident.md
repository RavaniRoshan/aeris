# ADR 0007: Unicode identifier tables for the JS lexer (unicode-ident)

Status: accepted.

## Context
ECMAScript identifiers are defined over Unicode ID_Start / ID_Continue (plus `$`, `_`, ZWNJ, ZWJ). The lexer approximated them with `char::is_alphabetic` / `is_alphanumeric`, which rejects combining marks and connector punctuation and accepts some non-identifier characters (`No` numbers).

## Decision
Use `unicode-ident 1.0.27` (dtolnay): table-only crate, no dependencies, no unsafe in the lookup path, `#![no_std]`. It exposes XID_Start / XID_Continue, which equal ID_Start / ID_Continue except for NFKC-closure differences on a handful of characters. Recorded deviation: those characters (U+037A, U+0E33, U+0EB3, U+309B, U+309C, U+FC5E..U+FC63, U+FDFA, U+FDFB, U+FE70..U+FE7E, U+FF9E, U+FF9F) are classified per XID.

License: `(MIT OR Apache-2.0) AND Unicode-3.0` — permissive, compatible with any license the owner may choose for Aeris (license still undecided, see risk register).

## Alternatives
Generate our own tables from UCD files (more code to maintain, same data); `icu_properties` (much larger dependency, kept in reserve for RegExp `\p{...}`).

## Falsification
Lexer tests for identifiers with combining marks and escapes; Test262 `language/identifiers` results.
