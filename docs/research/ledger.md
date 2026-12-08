# Research ledger

Columns: source, revision/date, what was consulted, behavior derived, implementation, license, tests.
Upstream code is read for structure only; no code is copied or translated.

| # | Source | Revision | Consulted | Derived behavior | Implementation | License note | Tests |
|---|---|---|---|---|---|---|---|
| R1 | WHATWG HTML, 13.2.5 Tokenization | Living Standard, consulted from model knowledge 2026-12-08; **not re-fetched** (network fetch blocked in this environment) | data, tag, attribute, comment, DOCTYPE, RCDATA, RAWTEXT, script escape, plaintext, character reference states | state behavior | `crates/html/src/lib.rs` | spec text CC-BY 4.0; no text copied | `crates/html/src/tests.rs` |
| R2 | WHATWG HTML named character references | table as shipped in CPython 3.12.3 `html.entities.html5` (2231 entries, matches spec count) | full table | name -> code points | `crates/html/src/entities.rs` (generated, `tools/gen-entities.py`) | data from spec (CC-BY 4.0) via PSF-licensed stdlib | named_character_references |
| R3 | WHATWG HTML, 13.2.6 Tree construction | as R1 | initial ... after after body, text mode, active formatting list, reconstruct, Noah's Ark, adoption agency (no-furthest-block case) | insertion modes subset | `crates/dom/src/builder.rs` | as R1 | `crates/dom/src/tests.rs` |
| R4 | Chromium docs listed in docs/references.md | not fetched | not yet consulted in this environment | none yet | none | BSD-3 | none |

## Pending pins (blocked: no network access granted)
- html5lib-tests (tokenizer + tree-construction `.dat`) commit
- WPT commit
- Test262 commit
- Chromium source revision for architecture comparison
