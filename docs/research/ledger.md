# Research ledger

Columns: source, revision/date, what was consulted, behavior derived, implementation, license, tests.
Upstream code is read for structure only; no code is copied or translated.

| # | Source | Revision | Consulted | Derived behavior | Implementation | License note | Tests |
|---|---|---|---|---|---|---|---|
| R1 | WHATWG HTML, 13.2.5 Tokenization | Living Standard, consulted from model knowledge 2026-12-08; **not re-fetched** (network fetch blocked in this environment) | data, tag, attribute, comment, DOCTYPE, RCDATA, RAWTEXT, script escape, plaintext, character reference states | state behavior | `crates/html/src/lib.rs` | spec text CC-BY 4.0; no text copied | `crates/html/src/tests.rs` |
| R2 | WHATWG HTML named character references | table as shipped in CPython 3.12.3 `html.entities.html5` (2231 entries, matches spec count) | full table | name -> code points | `crates/html/src/entities.rs` (generated, `tools/gen-entities.py`) | data from spec (CC-BY 4.0) via PSF-licensed stdlib | named_character_references |
| R3 | WHATWG HTML, 13.2.6 Tree construction | as R1 | initial ... after after body, text mode, active formatting list, reconstruct, Noah's Ark, adoption agency (no-furthest-block case) | insertion modes subset | `crates/dom/src/builder.rs` | as R1 | `crates/dom/src/tests.rs` |
| R5 | WHATWG HTML parsing chapter | Living Standard last updated 2026-12-08, snapshot `docs/research/spec-snapshots/whatwg-html-parsing-2026-12-08.html` | 13.2.4-13.2.6, 13.4 (all insertion modes, foreign content, fragment parsing, processing instructions) | tree construction rules incl. 2025-2026 select and PI changes | `crates/dom/src/builder.rs`, `crates/html/src/tokenizer.rs` | CC-BY 4.0; no text copied | WPT tree construction runner |
| R6 | html5lib-tests | c5495c539ca8a79c3c5107f5f14010bcff9a35d5 (2026-11-05), vendored `tests/upstream/html5lib-tests` | tokenizer tests | expected token streams | conformance runner | MIT (LICENSE vendored) | `crates/html/tests/html5lib_tokenizer.rs` |
| R7 | WPT html/syntax/parsing/resources/*.dat | 36adfd3dc5f55636f24423aeb25ca23967961efe (2026-12-08), vendored `tests/upstream/wpt-html-parsing` | tree construction tests | expected trees | conformance runner | BSD-3-Clause (LICENSE.md vendored) | `crates/dom/tests/wpt_tree_construction.rs` |
| R4 | Chromium docs listed in docs/references.md | not fetched | not yet consulted in this environment | none yet | none | BSD-3 | none |

## Pending pins
- Test262 commit
- WPT CSS / DOM / HTML subsets beyond parsing
- Chromium source revision for architecture comparison
