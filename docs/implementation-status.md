# Implementation status

Last updated: 2026-12-08. Facts only; every number below came from a run recorded in `logs/`.

## Deviation from plan (M0)
The plan and AGENTS.md refer to a supplied uncompiled prototype source and a `README`. **None was provided**: the workspace contained only `plan.md`, `AGENTS.md` and `references.md`. There is therefore nothing to "compile and run" for the prototype, and no desktop prototype exists. The M0 gate ("local fixture renders CLI and desktop") is **NOT met**. Work started from a clean workspace instead.

## Environment
See `logs/toolchain.log`: rustc/cargo 1.99.0, Linux x86_64 under WSL2, 16 cores, 7.6 GB RAM. No CI exists. Only Linux (WSL2) has been exercised. Windows/macOS: untested.

## Supported
| Area | State | Evidence |
|---|---|---|
| `aeris-html` tokenizer (non-streaming, UTF-8 `&str` input) | Data, tags, attributes (quoted/unquoted, lowercase names, duplicates dropped), end tags, comments (incl. `<!-->`, `--!>`), bogus comments, simple DOCTYPE (name only), EOF-in-tag drops token, NUL -> U+FFFD in names/values/comments, limits on input/tokens/token length | `logs/m1s1-green.log`: 8 passed / 0 failed / 0 ignored |
| `aeris-headless tokens <file>` | Prints tokens for a local file only | `logs/m0-headless-fixture.log` |

Test denominator: 8 hand-written unit tests in `crates/html/src/tests.rs`. **No upstream html5lib/WPT tests have been run (0 of N).** This is not a conformance claim.

## Explicitly unsupported (returns `Error::Unsupported`, never silently wrong)
- Character references (`&...;`) in text and attribute values
- Raw-text/RCDATA/script/plaintext states (`script style textarea title xmp iframe noembed noframes noscript plaintext`)
- CDATA sections, DOCTYPE public/system identifiers
- Encoding sniffing (CLI rejects non-UTF-8), streaming input
- Known deviation: EOF in DOCTYPE emits a token without force-quirks flag (no quirks flag exists yet); tree construction does not exist.

## Not started
Everything else in plan.md: DOM, CSS, layout, paint, desktop UI, JS engine, IPC, sandbox, network (no network code exists), storage, governor. Internet loading is disabled by construction.

## Checks
| Check | Result |
|---|---|
| `cargo test --workspace` | red first (7 failed, `logs/m1s1-red.log`), then green (8 pass, `logs/m1s1-green.log`) |
| `cargo clippy --workspace -D warnings` | pass (`logs/m0-clippy.log`) |
| cargo audit/deny, fuzz, Miri, CI, desktop smoke, sandbox | **not run** (not set up) |

## Release blockers
All of plan.md section 8 gates. No license chosen (owner decision pending).
