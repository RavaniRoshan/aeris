# Implementation status

Last updated: 2026-12-08. Facts only; every number below came from a run recorded in `logs/`.
This is a local, offline prototype. It is **not** a browser for real websites and has no network code.

## Deviations from plan
- The plan and AGENTS.md refer to a supplied starter source and `README.md`. **Neither was provided**; the workspace held only `plan.md`, `AGENTS.md`, `references.md`. Work started from an empty workspace. M0 "compile supplied source" is not applicable. The M0 desktop gate is **met on Linux X11 (WSLg) only** via `aeris-desktop --smoke` (ADR 0004); Windows and macOS have no desktop path.
- Network downloads are blocked in this environment. Consequently **no upstream conformance suite (html5lib-tests, WPT, Test262) has been run**, and no Chromium source was re-read in this session (see `docs/research/ledger.md`, risk RK1).
- Several slices (style, layout) had tests and implementation written in one change, so no red run exists for them; instead, mutation runs show the tests fail when core logic is broken (`logs/m2b-style-mutation.log`, `logs/m2c-layout-mutation.log`).

## Environment
`logs/toolchain.log`: rustc/cargo 1.99.0, Linux x86_64 on WSL2, 16 cores, 7.6 GB RAM. Only this platform has been exercised. Windows and macOS: untested. No CI.

## Test denominators (all hand-written; `logs/m2-tests.log`)
| Crate | Tests | Result |
|---|---|---|
| aeris-html | 12 | 12 pass |
| aeris-dom | 12 | 12 pass |
| aeris-css | 7 | 7 pass |
| aeris-style | 7 | 7 pass |
| aeris-layout | 11 | 11 pass |
| aeris-text | 2 | 2 pass (needs at least one system font; fails, not skips, without one) |
| aeris-raster | 2 | 2 pass |
| **total** | **53** | **53 pass, 0 fail, 0 ignored** |

Upstream suites: html5lib 0/N, WPT 0/N, Test262 0/N (not run). **No conformance or compatibility claim is made.**

## Supported (subset; see per-crate docs)
**aeris-html tokenizer** (`crates/html`): data, tag open/name, attributes (quoted/unquoted, lowercased names, duplicates dropped), end tags, comments (`<!-->`, `--!>`), bogus comments, DOCTYPE name, named character references (full 2231-entry table, longest match, attribute legacy rule), numeric references (C1 remap, surrogates/out of range -> U+FFFD), RCDATA (title, textarea), RAWTEXT (style, xmp, iframe, noembed, noframes), script data with escaped/double-escaped states, plaintext, limits (input, tokens, token length), NUL -> U+FFFD.

**aeris-dom** (`crates/dom`): generational arena (stale ids rejected, ADR 0002). Tree construction modes: initial, before html, before head, in head, after head, in body, text, after body, after after body. Active formatting list with reconstruct and Noah's Ark; adoption agency only for the no-furthest-block case; p/li/dd/dt/heading auto-closing; scopes; implied end tags; void elements; depth limit 512.

**aeris-css** (`crates/css`): CSS Syntax 3 tokenizer (escapes, numbers, dimensions, urls, strings, comments), rules, declarations, `!important`, simple-block skipping. Selectors: type, universal, #id, .class, [a], [a=v], combinators (descendant, >, +, ~), pseudo-classes root/first-child/last-child/only-child/empty/link/hover/active/focus/visited, specificity.

**aeris-style** (`crates/style`): UA stylesheet (subset of HTML rendering section), author `<style>` and `style=""`, cascade by origin+importance, specificity, order. Properties: display (block/inline/list-item/inline-block/none), color, background-color, margin*, padding*, border*(width/style/color + shorthands), width, height, font-size (keywords, larger/smaller, em/%/rem), font-weight (incl. bolder/lighter), font-style, font-family, line-height, text-align, white-space, text-decoration(-line) underline/none, visibility, background (color only). Units: px em rem % vw vh vmin vmax in cm mm q pt pc. Colors: 148 named, hex 3/4/6/8, rgb()/rgba()/hsl()/hsla() legacy and modern syntax, transparent, currentcolor. inherit/initial/unset. `:hover/:active/:focus` never match (no interaction state); `:visited` never matches.

**aeris-layout** (`crates/layout`): block formatting (CSS 2.2 10.3.3 widths, auto margins, percentages vs containing block), margin collapsing (siblings, parent/first-child, parent/last-child, empty blocks collapsing through), inline formatting (white-space modes, collapsing, line breaking at spaces only, br, text-align left/right/center, line height from strut and inline metrics, inline backgrounds, underline propagation), canvas background propagation from html/body, display list in tree order.

**aeris-text** (`crates/text`): system fonts via fontdb, generic family mapping, weight/italic query, per-character fallback across installed faces, shaping with rustybuzz, outlines via ttf-parser.

**aeris-raster** (`crates/raster`): tiny-skia CPU raster of rects and glyph outlines, PNG output, size limits (16384 px per side, 64 Mpx).

**aeris-platform / aeris-desktop** (`crates/platform`, `apps/aeris-desktop`): minimal safe-Rust X11 client (no auth cookies, 24-bit TrueColor only), window with title, scrolling (wheel, arrows, PgUp/PgDn, Home/End, Space), re-layout on resize, Esc/q/close to quit. Smoke: `aeris-desktop --smoke` reads the window back with GetImage; result 480000/480000 pixels match (`logs/m0-desktop-smoke.log`). No HiDPI, IME, clipboard, accessibility, Wayland, Windows or macOS.

**aeris-headless** CLI: `tokens`, `dom`, `layout`, `render <file> <out.png>`; local files only, 16 MB input cap, unsupported features printed to stderr. Evidence: `logs/m2-render.log`, `artifacts/m2-render.png` (visually checked).

## Explicitly unsupported (reported, never silently accepted)
- HTML: tables, template, select, frameset, form pointer, foreign content (SVG/MathML), applet/marquee/object, nobr, ruby, CDATA, DOCTYPE public/system ids, quirks mode, noscript in head, adoption agency with furthest block, encoding sniffing (non-UTF-8 rejected), streaming parsing.
- CSS: at-rules (@media, @import, @font-face, ...), pseudo-elements, functional pseudo-classes, attribute operators other than `=`, namespaces, custom properties, `font` shorthand, background images, external stylesheets (`<link rel=stylesheet>`).
- Layout: floats, positioning, flex, grid, tables, inline-block (laid out as block, reported), list markers, replaced elements (img, video, canvas, iframe, form controls), inline box margins/borders/padding, percentage heights, min/max sizes, overflow/scrolling, transforms, bidi reordering, UAX #14 line breaking (spaces only), justify, vertical writing modes, non-solid border styles (painted solid, reported).
- Paint: tree-order painting equals CSS 2.2 Appendix E only for non-overlapping normal flow; underline offset/thickness approximated.
- Everything after M2: JavaScript, IPC, processes, sandbox, network, storage, governor, desktop UI.

## Checks
| Check | Result | Log |
|---|---|---|
| `cargo test --workspace` | 53/53 pass | logs/m2-tests.log |
| `cargo clippy --workspace --all-targets -D warnings` | pass | logs/m2-clippy.log |
| `tools/check-deps.sh` (ADR 0001 denylist) | clean | console |
| render fixture | 800x600 PNG | logs/m2-render.log |
| desktop smoke (X11/WSLg) | PASS, 480000/480000 pixels | logs/m0-desktop-smoke.log |
| full acceptance `tools/acceptance.sh` | 6/6 PASS (an earlier run failed clippy and is kept) | logs/acceptance-*/ |
| cargo audit/deny, fuzzing, Miri, CI, sandbox tests | **not run** (tools not installed / network) | - |

## Security notes
No network code exists. Inputs: local files only, size-capped; parser, tokenizer, tree depth and raster sizes bounded. Fonts read from system font directories only. All crates `#![forbid(unsafe_code)]`; third-party unsafe exists inside tiny-skia/fontdb deps (ADR 0003).

## Release blockers
All section 8 gates. No license chosen (owner decision). No platform except Linux/WSL2 tested.
