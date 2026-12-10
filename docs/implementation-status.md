# Implementation status

Last updated: 2026-12-08. Facts only; every number below came from a run recorded in `logs/`.
This is a local, offline prototype. It is **not** a browser for real websites and has no network code.

## Deviations from plan
- The plan and AGENTS.md refer to a supplied starter source and `README.md`. **Neither was provided**; the workspace held only `plan.md`, `AGENTS.md`, `references.md`. Work started from an empty workspace. M0 "compile supplied source" is not applicable. The M0 desktop gate is **met on Linux X11 (WSLg) only** via `aeris-desktop --smoke` (ADR 0004); Windows and macOS have no desktop path.
- Network access became available on 2026-12-08 (second session). Upstream suites are now pinned and vendored under `tests/upstream/` (see Conformance below). Test262 and Chromium source are not pinned yet.
- Several slices (style, layout) had tests and implementation written in one change, so no red run exists for them; instead, mutation runs show the tests fail when core logic is broken (`logs/m2b-style-mutation.log`, `logs/m2c-layout-mutation.log`).

## Environment
`logs/toolchain.log`: rustc/cargo 1.99.0, Linux x86_64 on WSL2, 16 cores, 7.6 GB RAM. Only this platform has been exercised. Windows and macOS: untested. No CI.

## Test denominators (all hand-written; `logs/m2-tests.log`)
| Crate | Tests | Result |
|---|---|---|
| aeris-html | 12 | 12 pass |
| aeris-dom | 14 | 14 pass |
| aeris-css | 7 | 7 pass |
| aeris-style | 7 | 7 pass |
| aeris-layout | 11 | 11 pass |
| aeris-text | 3 | 3 pass (needs at least one system font; fails, not skips, without one) |
| aeris-raster | 2 | 2 pass |
| aeris-js | 26 | 26 pass (every VM test also re-run in GC stress mode: collection every 7 instructions, identical output required) |
| aeris-sandbox | 2 | 2 pass (adversarial probe + control run, Linux x86_64) |
| aeris-ipc | 5 | 5 pass |
| aeris-content | 5 | 5 pass (real sandboxed renderer processes) |
| aeris-webapi | 8 | 8 pass (each page test also re-run under GC stress; results must match) |
| **total** | **101** | **101 pass, 0 fail, 0 ignored** (`tools/acceptance.sh`) |

## Conformance (pinned upstream suites, run by `cargo test`)
| Suite | Revision | Result | Expectations file |
|---|---|---|---|
| html5lib-tests tokenizer (all 14 files, every initial state) | c5495c5 (2026-11-05) | **7042 pass, 0 fail**, 4 not representable (inputs containing lone surrogates cannot be a Rust `&str`), 7046 total | tests/expectations/html5lib-tokenizer.txt |
| WPT html/syntax/parsing tree-construction `.dat` (62 files, document + fragment + scripting-on cases) | 36adfd3 (2026-12-08) | **1967 pass, 0 fail, 6 unsupported** (all 6 require script execution during parsing, `scripted_*.dat`), 1973 total | tests/expectations/wpt-tree-construction.txt |
| Test262 (all of test/, strict + sloppy variants per INTERPRETING.md, `tools/test262-runner`, fetched by `tools/fetch-test262.sh`) | 2e72a64 (2026-12-08) | **78228 pass, 22984 fail, 1779 unsupported, 19 timeout, 0 crash** of 103010 runs (53837 files; module tests run once in a `[module]` variant). Unsupported = the engine reported an unimplemented feature (top: import.source/import.defer proposals 671, `with` 381, cross-realm 284, agents 112, RegExp properties of strings 106). The runner caps strings at 2^26 code units per worker so that 14 parallel workers stay within `ulimit -v`. Failures are dominated by unimplemented globals (Temporal ~12250, Intl ~2000, SharedArrayBuffer/Atomics) | tests/expectations/test262-pass.txt (passing runs; regressions fail the run), `logs/test262-summary-22.txt` (pass count varies by ±3 between runs from timing-dependent timeouts) |
| WPT css/CSS2 reftests (`tools/wpt-reftest`, in-process render at 800x600, scripts not run, system fonts + WPT fonts/Ahem.ttf, `<meta name=fuzzy>` honored, `.xht` parsed with the XML parser) | 36adfd3 (2026-12-08) | **4586 pass, 1665 fail, 6 error, 0 crash** of 6257 reftests (9234 candidate files; 11 files that previously failed to decode are now recognized as non-reftests; first baseline was 1945). Errors: 15 non-UTF-8 encoding tests, 1 `about:blank` reference, 1 XML well-formedness. A reftest PASS only means test and reference rasterize identically (both can be equally wrong, e.g. blank) | tests/expectations/wpt-css2-pass.txt, `logs/wpt-css2-summary-7.txt` |
| WPT css/css-flexbox reftests (same runner and settings) | 36adfd3 | **590 pass, 438 fail, 1 error, 0 crash** of 1029 reftests (1487 candidate files; 279 before the flex layout algorithm, when flex containers were laid out as blocks). Failure causes include vertical writing modes (~80), scripts not run (~35), `flex-line-count` (19), @font-face (21), `aspect-ratio` (16) | tests/expectations/wpt-flexbox-pass.txt, `logs/wpt-flexbox-summary-4.txt` |
| WPT (other directories) | not pinned | not run | - |

Parse-error reporting is not implemented, so the suites' error lists are not compared. Test262 shows the JS engine passes about 59% of runs; this is the measured starting point, not a compatibility claim. Bug found by the first Test262 run: hoisted top-level functions in strict scripts were created via strict assignment and threw ReferenceError (fixed; +4773 passing runs).

## Supported (subset; see per-crate docs)
**aeris-html tokenizer** (`crates/html`): complete WHATWG 13.2.5 state machine (all states including the 2026 processing-instruction states and CDATA), newline normalization, full named character reference table, pull API (`Tokenizer::next_token`, `set_state`) so the tree builder controls tokenizer state; limits on input size, token count and token length.

**aeris-dom** (`crates/dom`): generational arena (stale ids rejected, ADR 0002), element namespaces (HTML/SVG/MathML), template contents, processing instructions, document quirks mode. Tree builder implements every insertion mode of the 2026-12-08 spec snapshot (including the new in-body `select`/`option`/`optgroup` rules), foreign content with SVG/MathML tag and attribute adjustment, integration points, full adoption agency, foster parenting, table text, templates, frameset, fragment parsing (`parse_fragment`), `selectedcontent` population. Not implemented: sanitizer, document.write/streaming insertion points, custom elements, declarative shadow roots, template `for` patching, encoding switches from `<meta>`; parse errors not reported; depth limit 512.

**aeris-css** (`crates/css`): CSS Syntax 3 tokenizer (escapes, numbers, dimensions, urls, strings, comments), rules, declarations, `!important`, simple-block skipping. Selectors: type, universal, #id, .class, [a], [a=v], combinators (descendant, >, +, ~), pseudo-classes root/first-child/last-child/only-child/empty/link/hover/active/focus/visited, specificity.

**aeris-style** (`crates/style`): UA stylesheet (subset of HTML rendering section), author `<style>` and `style=""`, cascade by origin+importance, specificity, order. Properties: display (block/inline/list-item/inline-block/none), color, background-color, margin*, padding*, border*(width/style/color + shorthands), width, height, font-size (keywords, larger/smaller, em/%/rem), font-weight (incl. bolder/lighter), font-style, font-family, line-height, text-align, white-space, text-decoration(-line) underline/none, visibility, background (color only). Units: px em rem % vw vh vmin vmax in cm mm q pt pc. Colors: 148 named, hex 3/4/6/8, rgb()/rgba()/hsl()/hsla() legacy and modern syntax, transparent, currentcolor. inherit/initial/unset. `:hover`, `:focus`, `:focus-within` match the DOM interaction state (see M5b); `:active` and `:visited` never match.

**aeris-layout** (`crates/layout`): block formatting (CSS 2.2 10.3.3 widths, auto margins, percentages vs containing block), margin collapsing (siblings, parent/first-child, parent/last-child, empty blocks collapsing through), inline formatting (white-space modes, collapsing, line breaking at spaces only, br, text-align left/right/center, line height from strut and inline metrics, inline backgrounds, underline propagation), canvas background propagation from html/body, display list in tree order.

**aeris-text** (`crates/text`): system fonts via fontdb, generic family mapping, weight/italic query, per-character fallback across installed faces, shaping with rustybuzz, outlines via ttf-parser.

**aeris-raster** (`crates/raster`): tiny-skia CPU raster of rects and glyph outlines, PNG output, size limits (16384 px per side, 64 Mpx).

**aeris-js** (`crates/js`, shell `apps/aeris-js`): independent ECMAScript engine, not connected to the browser (M5). No third-party JS engine. The bullets below describe the first M3 slice; the dated "JS ... update" sections at the end of this document supersede them.
- Lexer: identifiers (Unicode letters, no escapes), decimal/hex/octal/binary numbers with separators, strings with all escapes (UTF-16, lone surrogates preserved), templates, comments, ASI line tracking.
- Parser: var/let/const, functions (declarations, expressions, arrows, defaults), if/while/do-while/for(;;), switch, break/continue (unlabeled), return, throw, try/catch/finally (optional catch binding), object literals (shorthand, methods, computed keys), arrays with holes, templates, all binary/logical/assignment operators including `**`, `??`, logical assignment; early errors: redeclaration, const without initializer, break/continue/return placement, invalid assignment targets, `??` mixing; nesting depth limit 256.
- Compiler: stack bytecode; static resolution of bindings to (env depth, slot); TDZ; per-iteration `for (let ...)` environments; inline `finally` on break/continue/return.
- VM: interpreter loop without native recursion for JS->JS calls; precise non-moving mark/sweep GC with generational handles, safepoints at instruction boundaries; limits: step budget, heap object cap (uncatchable termination), call depth 2000 (RangeError), string length 2^28 (RangeError).
- Builtins: Object (keys, values, entries, assign, create(proto), getPrototypeOf, setPrototypeOf; prototype hasOwnProperty/isPrototypeOf/toString/valueOf), Function.prototype call/apply/bind/toString, Error + Type/Range/Reference/SyntaxError, Array (isArray, of; push pop shift unshift slice splice concat join toString reverse indexOf lastIndexOf includes fill forEach map filter some every find findIndex reduce sort(stable)), String (fromCharCode; charAt charCodeAt codePointAt indexOf lastIndexOf includes startsWith endsWith slice substring toUpperCase toLowerCase trim trimStart trimEnd split(string) concat repeat padStart padEnd at replace/replaceAll(string patterns, function replacers)), Number (constants, isInteger, isSafeInteger, isFinite, isNaN; toString(radix), toFixed exact), Boolean, Math (all common functions, random = xorshift64*), JSON.stringify (indent, toJSON, cycle detection) and JSON.parse, parseInt, parseFloat, isNaN, isFinite, globalThis, console.log/info/warn/error/debug, gcStats (test hook).
- Explicitly unsupported now (CompileError::Unsupported or TypeError/SyntaxError with "unsupported:"): modules, `with`, Iterator proposals beyond ES2026 (zip, zipKeyed, chunks, windows, includes, join), explicit resource management (Symbol.dispose, DisposableStack), SharedArrayBuffer/Atomics, Intl, Temporal, legacy octal literals, Annex B labelled function declarations and `for (var x = 1 in o)`, RegExp `\p{..}`/`v` flag/modifiers/RegExp.escape, cross-realm objects, sparse arrays beyond 2^24.
- Known deviations: Number.prototype.toString(radix) fraction digits approximate; error objects have no stack; console.log formatting approximates Node/Chrome inspection; function `name` inference for anonymous functions not done.
- Local micro-benchmarks (release, this machine only, not compared with other engines): fib(25) 0.10 s; 300k-object allocation loop 0.61 s (`logs/m3-bench-local.log`).
- GC verification: stress mode plus mutation runs (removing closure-env marking or temp roots makes tests fail with stale-reference panics) in `logs/m3b-gc-mutation.log`.

**M4 processes and sandbox (Linux x86_64 only)**
- `aeris-sandbox` (ADR 0005): user+network namespaces (optional layer), RLIMIT_FSIZE/CORE=0, no_new_privs, seccomp-BPF allowlist (EPERM default, kill on wrong arch/x32, kill/tgkill only to self). Fail closed. Probe evidence: reading files, creating files, listing directories, TCP/UDP/Unix sockets, spawning processes and threads are denied; control run shows they succeed unsandboxed (`logs/m4a-sandbox.log`). Not probed: ptrace, setuid, executable mmap.
- `aeris-ipc` (ADR 0006): framed, bounded, total decoder; browser-side frame validation.
- `aeris-content`: renderer process main (sandbox before input; fonts brokered by face index) and `RendererHost` (spawn, handshake requiring seccomp, font service, stale-frame rejection, 20 s timeout, crash detection).
- Desktop now runs page content in a sandboxed renderer (`aeris-desktop --type=renderer`), rasterizes in the browser process, shows a compiled-in crash/unsupported page, R reloads (respawning a dead renderer). Smoke: 480000/480000 pixels, status `seccomp=true namespaces=true` (`logs/m4-desktop-smoke.log`).
- Bug found by the acceptance run and fixed: renderers inherited the browser's stderr; when stderr was a regular file, RLIMIT_FSIZE=0 killed the renderer with SIGXFSZ on its first diagnostic write (`logs/acceptance-20261208T155940Z/tests.log`). Renderer stderr is now a pipe drained by a bounded forwarder (200 lines x 300 bytes).
- Gaps: Windows/macOS sandboxes not implemented (renderer refuses to run there), no GPU/utility/network processes, synchronous IPC on the UI thread, no site assignment, per-renderer font copies, no independent audit.

**M5 web bindings (subset)** (`crates/webapi`): runs in the sandboxed renderer.
- Scripts: inline classic `<script>` in tree order after parsing; `src` scripts and modules reported unsupported (no network); unknown types treated as data blocks; errors reported as "Uncaught ..." and later scripts still run; per-realm wall-clock budget 5 s plus heap cap.
- DOM: Node (nodeType, nodeName, parent/child/sibling accessors, childNodes, textContent, data/nodeValue, appendChild, insertBefore, removeChild, remove, contains, hasChildNodes, cloneNode), Element (tagName, localName, id, className, get/set/has/removeAttribute, matches, innerHTML get/set, outerHTML, children, first/lastElementChild, querySelector(All), getElementsByTagName/ClassName, style, classList), Document (documentElement, head, body, title, getElementById, createElement/TextNode/Comment, queries), DOMException names (HierarchyRequestError, NotFoundError, InvalidCharacterError, SyntaxError), interface objects for instanceof.
- CSSStyleDeclaration over the style attribute (29 camelCase properties, cssText, get/set/removeProperty); DOMTokenList (add/remove/toggle/contains/length/value).
- Events: EventTarget on nodes and window; capture/target/bubble, stopPropagation, stopImmediatePropagation, preventDefault, once, handleEvent objects, `new Event(type, {bubbles, cancelable})`; DOMContentLoaded and load fired.
- Timers/microtasks: setTimeout/setInterval/clear*, queueMicrotask; microtask checkpoint after each script.
- Deviations: childNodes/children/querySelectorAll return static arrays; HTMLElement aliases Element; innerHTML parses as body content regardless of context; scripts are not parser-blocking, document.write and dynamically inserted scripts are unsupported; timers run to completion in **virtual time** (bounded: 10k tasks / 60 s) before the frame is produced; top-level let/const not shared between scripts; detached DOM nodes and all wrappers live until the document is discarded (no cross-heap DOM collection yet).
- Not yet: input events (click/keyboard routing and hit testing), fetch/XHR, storage, history/location, forms, MutationObserver, getComputedStyle, layout queries (getBoundingClientRect).
- Privacy: console output travels in the frame but is printed only with `AERIS_DEVTOOLS_CONSOLE=1`.
- Evidence: `logs/m5a-webapi.log`, `artifacts/m5-script.png` (visually checked), content tests `scripts_run_inside_the_sandboxed_renderer`, `runaway_script_does_not_hang_the_browser`.
- Design fix found by tests: a step budget alone let a runaway script exceed the browser's 20 s IPC timeout in debug builds; a wall-clock budget was added to the VM.

**aeris-platform / aeris-desktop** (`crates/platform`, `apps/aeris-desktop`): minimal safe-Rust X11 client (no auth cookies, 24-bit TrueColor only), window with title, scrolling (wheel, arrows, PgUp/PgDn, Home/End, Space), re-layout on resize, Esc/q/close to quit. Smoke: `aeris-desktop --smoke` reads the window back with GetImage; result 480000/480000 pixels match (`logs/m0-desktop-smoke.log`). No HiDPI, IME, clipboard, accessibility, Wayland, Windows or macOS.

**aeris-headless** CLI: `tokens`, `dom`, `layout` (in-process, no scripts), `render <file> <out.png>` (sandboxed renderer process with scripts, same path as desktop); local files only, 16 MB input cap, unsupported features printed to stderr. Evidence: `logs/m2-render.log`, `artifacts/m2-render.png` (visually checked).

## Explicitly unsupported (reported, never silently accepted)
- Module scripts: import maps, JSON/CSS modules (import attributes), module workers.
- HTML parsing: encodings other than UTF-8, windows-1252 and UTF-16 (reported unsupported), streaming/incremental parsing, document.write, script execution during parsing, parse-error reporting.
- CSS: @font-face, @supports, @namespace, @page and other at-rules besides @media/@import; `min()`/`max()`/`clamp()` and other math functions besides `calc()`; calc() in non-length values (numbers, colors, angles); vertical writing modes (`writing-mode`, `text-orientation`); `aspect-ratio`; transforms; multiple backgrounds; `background-size`.
- Layout: `::first-line` styles (reported, not applied), grid (laid out as block, reported), multi-column, `position: sticky` (laid out as relative, reported), list-style-image, SVG and other replaced content besides PNG `<img>`, bidi reordering, UAX #14 line breaking (breaks at spaces only), `flex-line-count`, flex baseline alignment across multi-line containers. Collapsed table borders use a widest-wins approximation.
- Paint: tree-order painting equals CSS 2.2 Appendix E only for non-overlapping normal flow; underline offset/thickness approximated.
- Not started: IndexedDB, Cache API, GPU process. The resource governor (M9) is in progress (see below). Web Storage exists (see below). Browser UI (M7) is in progress (see below). Network (M6) phase 1 is loopback-only (see below).

## Checks
| Check | Result | Log |
|---|---|---|
| `cargo test --workspace` | 123/123 pass (2026-12-09) | logs/acceptance-*/tests.log |
| `cargo clippy --workspace --all-targets -D warnings` | pass | logs/m2-clippy.log |
| `tools/check-deps.sh` (ADR 0001 denylist) | clean | console |
| render fixture | 800x600 PNG | logs/m2-render.log |
| desktop smoke (X11/WSLg) | PASS, 480000/480000 pixels | logs/m0-desktop-smoke.log |
| full acceptance `tools/acceptance.sh` | 9/9 PASS (2026-12-09; earlier failing runs are kept) | logs/acceptance-latest.txt, logs/acceptance-*/ |
| cargo audit/deny, fuzzing, Miri, CI, sandbox tests | **not run** (tools not installed / network) | - |

## Security notes
No network code exists. Inputs: local files only, size-capped; parser, tokenizer, tree depth and raster sizes bounded. In the desktop app, page HTML is processed only inside the seccomp-sandboxed renderer; the browser process parses only IPC messages and compiled-in internal pages. Fonts read from system font directories only. All crates `#![forbid(unsafe_code)]` except `aeris-sandbox`, whose only unsafe code is `src/sys.rs` (prctl/seccomp/unshare/setrlimit FFI, ADR 0005); third-party unsafe exists inside tiny-skia/fontdb/libc (ADR 0003).

## Release blockers
All section 8 gates. No license chosen (owner decision). No platform except Linux/WSL2 tested.

### JS object model update (2026-12-09)
- Spec [[DefineOwnProperty]]/ValidateAndApplyPropertyDescriptor, Array exotic ArraySetLength (non-writable length, non-configurable elements blocking truncation), ToPropertyDescriptor/FromPropertyDescriptor (`crates/js/src/props.rs`).
- Object.freeze/seal/preventExtensions/isFrozen/isSealed/defineProperties/getOwnPropertyDescriptors/create(proto, props), Reflect (construct with a different newTarget and set with a different receiver return explicit `unsupported` TypeErrors).
- Strict-mode property assignment and delete now throw TypeError on failure (previously silently ignored: a conformance bug).
- Array.prototype rewritten generically (all ES2025 methods incl. at/flat/flatMap/findLast/toSorted/toSpliced/with/copyWithin), Array.from (iterables and array-likes), Array.of, @@species, @@unscopables, Array and String iterators.
- Known Test262 regressions accepted: 3 runs of `eval-code/*/non-definable-global-var.js` previously passed only because Object.preventExtensions was a no-op; they need eval (unimplemented).

### JS language update (2026-12-09, second slice)
- Destructuring binding and assignment patterns (declarations, parameters, catch, for-in/of heads, nested, defaults, rest), with iterator close on abrupt completion and spec evaluation order for assignment targets.
- Spread in calls, `new` and array literals; object spread; rest parameters; function `length` per ExpectedArgumentCount; NamedEvaluation of anonymous functions for simple bindings/properties.
- for-in (enumerable keys over the prototype chain, shadowing, deleted keys skipped) and for-of (IteratorClose on break/return/throw); labelled statements with labelled break/continue and early errors.
- Bug fixed on the way: `continue`/`break` from a finally block that runs while an exception is pending left the exception on the operand stack.
- Not yet: Annex B `for (var x = 1 in o)` and labelled function declarations (explicit unsupported errors).
- Arguments objects: mapped (sloppy, simple parameters: aliasing through get/set/delete/defineProperty) and unmapped (strict/non-simple: %ThrowTypeError% callee), lazily materialized only when `arguments` is referenced (also from nested arrows).
- Generators: function*/generator methods, yield, yield* (delegating next/throw/return, raw inner results), return()/throw() running finally blocks, %GeneratorPrototype%/%GeneratorFunction.prototype%; frames are suspended by moving the frame and its operand-stack segment into the generator object. GeneratorFunction constructor (dynamic code) not implemented.
- Fixed: strictness now propagates from enclosing code into nested functions (previously only a function's own directive counted); sloppy-mode `this` primitives are boxed; methods/getters/setters are not constructors and have no `prototype`.
- Promises and jobs: Promise constructor, then/catch/finally, resolve/reject/withResolvers/try, all/allSettled/any/race, @@species, AggregateError; a FIFO job queue drained after each script (shell, Test262, renderer microtask checkpoint; `queueMicrotask` now shares this queue so ordering with promise jobs is FIFO).
- Async functions (declarations, expressions, arrows, methods) with `await`; parameter errors reject the returned promise. Async generators and `for await` are not implemented (explicit unsupported).
- Test262 runner: async tests run with doneprintHandle.js and must print Test262:AsyncTestComplete; host `print` and `$262.{global,gc,evalScript}`. Tests using `$262.createRealm/agent/detachArrayBuffer/IsHTMLDDA` are reported UNSUPPORTED.
- Identifiers: `\u` escapes (escaped reserved words rejected), Unicode XID tables via unicode-ident (ADR 0007); early errors for `await`/`yield`/strict-reserved binding names, duplicate parameters (strict, arrows, non-simple, methods), strict eval/arguments bindings, `super` outside methods, parenthesized destructuring targets.
- Classes: declarations/expressions, extends (incl. null and built-ins via newTarget), constructors (base/derived with `this` TDZ and super() from arrows), methods/accessors/generator/async methods, static members, computed keys, public and private fields, private methods/accessors (static and instance), `#x in o`, static blocks, super property get/set/call (also in object literal methods), new.target, `__proto__` in object literals, class constructors throw on [[Call]]. Reflect.construct/set/get with newTarget/receiver.
- Fixed: name resolution inside inlined finally blocks after scopes were popped by break/continue/return (wrong environment depth); %Object.prototype% is an immutable prototype; Bound function [[Construct]] uses the target's prototype.
- RegExp: own backtracking engine (`crates/js/src/regexp.rs`, no third-party regex code): full pattern grammar with Annex B web-compat rules outside unicode mode, flags dgimsuy, captures/named groups (duplicates across alternatives), backreferences, lookahead/lookbehind (right-to-left), greedy/lazy/counted quantifiers with spec empty-check and per-iteration capture reset, case-insensitive matching (Canonicalize; simple case folding approximated from std case mappings with listed exceptions), linear-time single-character repeats. Literals are validated at parse time (early errors). RegExp constructor/prototype incl. exec/test/toString/flags/source/compile, Symbol.match/matchAll/replace/search/split, RegExp String Iterator, species; String.prototype.match/matchAll/replace/replaceAll/search/split with GetSubstitution (only objects consult Symbol methods, per ES2025).
- RegExp limits: 20M backtracking steps and ~4M saved states per exec (exceeding terminates the script with an explicit budget error); nesting depth 256. Not implemented (explicit SyntaxError "unsupported: ..."): `\p{..}` property escapes, `v`-flag class syntax, pattern modifiers `(?i:..)`, RegExp.escape.
- Parser: native-stack guard (768 KiB) in addition to the depth counter, so deeply nested input reports LimitExceeded instead of overflowing in debug builds.
- Keyed collections: Map, Set (incl. union/intersection/difference/symmetricDifference/isSubsetOf/isSupersetOf/isDisjointFrom), WeakMap/WeakSet with ephemeron tracing in the collector (linear-time pending-key scheme), WeakRef (KeptAlive cleared per job), FinalizationRegistry (cleanup jobs queued after collection; cleanupSome is a no-op), Map.groupBy, Object.groupBy. Iteration is live (insertion order, tombstones compacted with iterator fix-up).
- JSON per spec (replacer function/property list, space, wrapper unwrapping, toJSON(key), reviver); encodeURI/encodeURIComponent/decodeURI/decodeURIComponent (URIError), Annex B escape/unescape; `Object(primitive)` wrappers.
- Timeouts (4 runs): decodeURI/decodeURIComponent exhaustive-range tests exceed the 10 s budget under 14 threads; interpreter speed, not correctness.
- Date: full time-value arithmetic (MakeDay/MakeTime/TimeClip), constructor forms, Date.now/parse/UTC, every getter/setter (local and UTC), toString/toDateString/toTimeString/toISOString/toUTCString/toJSON/@@toPrimitive, Annex B getYear/setYear/toGMTString. Date.parse: ISO Date Time String Format with validation, plus toString/toUTCString round trips and common browser forms. Local time zone: embedder hook `Vm::local_tz_offset`; not yet wired, so all realms run in UTC (deviation). toLocale*String use the non-locale formats until Intl exists.
- Timeouts now include SpiderMonkey staging DST-cache stress tests (8 files): interpreter throughput.
- Global environment: realm-wide global lexical environment record shared by all scripts (top-level let/const/class), GlobalDeclarationInstantiation conflict checks (SyntaxError on redeclaration, TypeError for non-declarable globals), CreateGlobalFunctionBinding. Removes the earlier per-script lexical scope deviation.
- eval: indirect eval (global scope, deletable bindings, completion values) and direct eval compiled at run time against the static scope chain captured at the call site (reads/writes caller bindings, `this`, `arguments`, new.target, super, private names; sloppy `var` in functions creates dynamic bindings looked up by functions containing direct eval). Deviation: a dynamic binding created by eval does not shadow a binding of an *outer* function for code compiled before the eval ran.
- Function, GeneratorFunction and AsyncFunction constructors (parameters and body validated separately); %AsyncFunction.prototype%. Function.prototype.apply accepts array-likes.
- ArrayBuffer (resizable, slice, transfer/transferToFixedLength, detached, isView, species), TypedArrays for Int8/Uint8/Uint8Clamped/Int16/Uint16/Int32/Uint32/Float16/Float32/Float64 (integer-indexed exotic get/set/has/define/delete/ownKeys, length-tracking views, all %TypedArray% methods, from/of, species), DataView (all non-BigInt accessors incl. Float16), Math.f16round. Buffer allocations are fallible (RangeError instead of process abort) and capped at 1 GiB per buffer. Not implemented: BigInt64Array/BigUint64Array and DataView BigInt accessors (need BigInt), SharedArrayBuffer and Atomics.
- Test262 host: `$262.detachArrayBuffer`.

### JS Proxy slice (2026-12-09)
- Proxy exotic objects (10.5) with every trap and its invariant checks, Proxy constructor (requires `new`, no `prototype`), Proxy.revocable; callable/constructor proxies; IsArray sees through proxies (revoked: TypeError).
- Object internal methods are now dispatched through fallible `x_*` methods (`crates/js/src/builtins_proxy.rs`) from Object.*, Reflect.*, `in`, `delete`, for-in, instanceof, object spread/rest, Object.assign/keys/values/entries, JSON.stringify/parse, Array.prototype generic paths, global identifier resolution (a proxy on the global prototype chain sees `has`/`get`/`set`).
- Object.assign now copies enumerable symbol keys and Object.values/entries check enumerability per key while reading (both were spec deviations).
- Built-in functions define `length` before `name` (CreateBuiltinFunction order).
- Proxy recursion (proxy-of-proxy without traps) is bounded by the native depth limit (RangeError).
- Test262 built-ins/Proxy: 524 pass, 0 fail, 47 unsupported (37 cross-realm, 9 `with`, 1 module); whole suite +1039 passing runs. One staging DST timeout flips with machine load (passes alone in 10.7 s).

### JS BigInt slice (2026-12-09)
- Own arbitrary-precision integer code (`crates/js/src/bigint.rs`, sign-magnitude u32 limbs, Knuth division, correctly rounded Number conversion, two's-complement bitwise semantics); no third-party bignum library.
- BigInt literals (decimal/hex/octal/binary, separators), typeof "bigint", all arithmetic/bitwise/shift operators with mixing TypeErrors, `>>>` TypeError, division by zero RangeError, `++`/`--`, unary minus/bitwise not, IsLooselyEqual and IsLessThan with Number/String operands (relational comparisons now use the `number` ToPrimitive hint as specified), SameValue/SameValueZero (Map/Set keys).
- BigInt(), BigInt.asIntN/asUintN, prototype toString(radix)/toLocaleString/valueOf/@@toStringTag, Object(1n) wrappers, Number(bigint), JSON.stringify TypeError (toJSON consulted first).
- BigInt64Array/BigUint64Array (content-type checks on construction, set, species) and DataView get/setBigInt64/BigUint64.
- Limit: results above 2^24 bits raise RangeError "Maximum BigInt size exceeded" (explicit, documented engine limit).
- Fixed on the way: resizable ArrayBuffer growth and ArrayBuffer.prototype.slice copies allocated infallibly; under the 6 GB runner address-space limit a 1 GiB request aborted the whole Test262 process. Both now use the fallible allocator path.
- Known bug found (pre-existing): async generator methods in classes compiled as async functions instead of reporting unsupported. Fixed by the async-generator slice below.
- Test262 built-ins/BigInt: 152/153 pass (1 unsupported); whole suite +2590 passing runs; Temporal tests moved from unsupported (they contain BigInt literals) to failing because Temporal is not implemented.

### JS async iteration slice (2026-12-09)
- Async generator functions (declarations, expressions, object/class methods incl. private and static), AsyncGenerator objects with the spec request queue (AsyncGeneratorEnqueue/CompleteStep/DrainQueue/AwaitReturn, draining-queue state), `yield` awaiting its operand, `return` awaiting its value, return resumptions awaiting the value (AsyncGeneratorUnwrapYieldResumption), async `yield*` (next/throw/return forwarding with awaits, AsyncIteratorClose when the inner iterator lacks `throw`).
- `for await (... of ...)` in async functions and async generators with AsyncIteratorClose on break/return/continue-outer (awaiting `return`) and on throw (original exception wins).
- %AsyncIteratorPrototype%, %AsyncFromSyncIteratorPrototype% (CreateAsyncFromSyncIterator, continuation closing the sync iterator on rejected values), %AsyncGeneratorPrototype%, %AsyncGeneratorFunction.prototype%, AsyncGeneratorFunction constructor.
- Bug fixed on the way (pre-existing, found by the yield* tests): a nested function's `arguments` resolved to an enclosing function's arguments object once the enclosing function referenced `arguments`. Resolution now stops at the nearest non-arrow function.
- Test262: AsyncGeneratorPrototype 96/96, AsyncFromSyncIteratorPrototype 76/76, for-await-of 2425/2432 before the `arguments` fix; whole suite +8755 passing runs.
- Not implemented: %AsyncIteratorPrototype%[Symbol.asyncDispose] (explicit resource management), Array.fromAsync.

### JS optional chaining and tagged templates (2026-12-09)
- Optional chains (`?.` member, computed, private, call; delete of chains; `(a?.b)()` keeps the receiver), compiled as short-circuit jumps to per-chain landing pads; early errors for chains as assignment/update targets, `new a?.b()`, and templates in chains.
- Tagged templates with GetTemplateObject: frozen template and `raw` arrays cached per site for the realm (held by the VM, GC roots), cooked `undefined` for NotEscapeSequences (still SyntaxError in untagged templates), raw strings with CR/CRLF normalization. String.raw.
- Test262: optional-chaining 76/76, template-literal 114/114, String.raw 60/60, tagged-template 44/47 (2 proper-tail-call tests overflow: tail calls are not implemented, 1 cross-realm unsupported).

### JS iterator helpers (2026-12-09)
- %Iterator% (abstract constructor, subclassable; natives now see NewTarget via `Vm::native_new_target`), Iterator.from with %WrapForValidIteratorPrototype%, Iterator.concat (ES2026), Iterator.prototype map/filter/take/drop/flatMap (lazy helpers with generator-state semantics: re-entrancy TypeError, `return` closing the underlying and inner iterators), reduce/toArray/forEach/some/every/find, `constructor` and @@toStringTag accessors (SetterThatIgnoresPrototypeProperties). Argument validation failures close the receiver.
- Bug fixed on the way (pre-existing, found by GC stress in the new unit test before the fix: "stale object reference" panic): IteratorClose with a throw completion did not root the pending exception while calling `return`, so a collection inside `return` could free the exception object. `iterator_close_on_error` now roots it.
- Test262 built-ins/Iterator: 942/1367; all 424 failures are proposals not in ES2026 (zip 70, zipKeyed 84, chunks 72, windows 74, includes 80, join 32) and Symbol.dispose (12).

### XML parser and WPT reftests (2026-12-09)
- `aeris_dom::parse_xml`: XML 1.0 + Namespaces parser (well-formedness errors are fatal; DOCTYPE internal subset skipped except simple internal entities; HTML named references only for the XHTML/MathML public identifiers of HTML 13.4; CDATA; namespace-mapped elements, unknown namespaces become `Ns::Other`). Not supported: non-UTF-8 encodings, external entities (never fetched).
- `tools/wpt-reftest`: reftest runner with expectations file (regressions fail `tools/acceptance.sh`). Top unsupported constructs in failing CSS2 tests: `position` 1266, `font` shorthand 1076, `<img>` 1070, external stylesheets 1013, `vertical-align` 547, `float` 521, tables 453.

### Rendering engine rewrite (2026-12-09)
- CSS: Selectors 4 subset (all attribute operators and flags, :not/:is/:where, :nth-*(), *-of-type, :lang, form state pseudo-classes, ::before/::after/::first-letter/::first-line/::marker), @media (types, width/height/orientation features), @import, `<link rel=stylesheet>` and `<?xml-stylesheet?>` through an embedder `StyleLoader`, `media` attributes, url() resolution against the stylesheet.
- Style: property set extended to the CSS 2.2 visual properties (position/insets, float/clear, z-index, overflow, box-sizing, min/max sizes, vertical-align, text-indent/-transform, letter/word-spacing, list-style*, content/counters/quotes, table properties, outline, opacity, visibility collapse, direction, background-image/-repeat/-position/-attachment) plus flexbox properties; `font`, `list-style`, `background`, `outline`, `overflow`, `flex`, `flex-flow`, `gap`, `inset` shorthands; HTML presentational hints (width/height/bgcolor/border/cellpadding/cellspacing/align/valign...); float/abspos/root blockification. Pseudo-element styles.
- Layout (new engine, `crates/layout`): box tree with anonymous blocks, block-in-inline splitting, generated content with CSS counters and quotes, list markers (outside and inside); block formatting contexts with exact margin collapsing (parent/child, through empty boxes, clearance), floats (placement rules, line shortening, BFC roots avoiding floats, float containment), inline formatting with white-space processing across inline boundaries, inline box margins/borders/padding split across lines, atomic inlines (inline-block baselines, replaced elements), vertical-align (all keywords and lengths), text-align/justify/indent, overflow-wrap; relative, absolute and fixed positioning (containing blocks, static positions, shrink-to-fit); replaced elements with intrinsic sizes and ratios.
- Painting: CSS 2.2 Appendix E stacking order (z-index layers, floats, inline content, positioned), mitered border polygons with style shading (double/groove/ridge/inset/outset/dotted/dashed approximations), outlines, overflow clipping, opacity (per-item alpha approximation), text decorations, background images (tiled, positioned), device-pixel snapping of boxes. Display list gained polygons, clips and images (IPC-validated).
- Images: PNG decoding with limits (`crates/image`, ADR 0008); `<img>` and backgrounds draw when the embedder supplies bytes (WPT runner: local files under the checkout only). The browser/renderer does not load images yet (no network before M6; local file loading in the renderer is not wired).
- Not yet: grid (laid out as block), @font-face, list-style-image, SVG, bidi reordering, ::first-line/::first-letter styling, `clip`, writing modes.
- WPT css/CSS2 reftests: 1945 -> 3636 passing. 243 previously passing tests now fail; most were equal-but-wrong renderings that passed only because both test and reference ignored the same unsupported feature (for example a red background with an unsupported image now paints red); 78 of them involve tables.
- Tables (2026-12-09): anonymous table objects (CSS 2.2 17.2.1, including orphan parts), grid with colspan/rowspan, thead/tfoot ordering, auto and fixed column widths (percentage columns, spanning-cell distribution), border-spacing, collapsing borders (widest-wins approximation, half-width layout), baseline/middle/bottom cell alignment, rowspan height distribution, captions (top/bottom), row and row-group backgrounds, visibility: collapse rows, presentational table attributes. Column/column-group backgrounds and collapse style precedence rules beyond width are not implemented. css/CSS2/tables: 173/372 at first run; whole CSS2 suite 3636 -> 4115.

### Flexbox, calc(), logical properties (2026-12-09)
- Flex layout (`crates/layout/src/flex.rs`, CSS Flexbox 1 section 9): row/column and reverse directions, single- and multi-line (wrap, wrap-reverse), `order`, flex base size from `flex-basis`/content, hypothetical main size with min/max clamping and automatic minimum size (`min-width/height: auto`), iterative resolution of flexible lengths (grow/shrink with scaled shrink factor, freezing of violations), `gap`, `justify-content` (start/end/center/space-*; left/right), auto margins in both axes, `align-items`/`align-self` (stretch, start, end, center, baseline approximated as start), `align-content` distribution, stretched items treated as definite for percentage heights, absolutely positioned children at their static position, inline-flex.
- `calc()` for lengths and length-percentages: + - * / with nesting and parenthesised blocks, typed per CSS Values 4 (number vs length mixing is invalid, `calc(0)` is not a length). Mixed length+percentage values compute to `Lpa::Calc(px, pct)` and resolve against the containing block (or behave as auto when the basis is indefinite). Negative results clamp only for properties that reject negatives (single-unit results).
- CSS Logical Properties 1 for horizontal-tb: `inline-size`/`block-size` (+min/max), `margin-`/`padding-`/`inset-`/`border-{block,inline}-{start,end}` longhands, their `-block`/`-inline` shorthands, `border-block`/`border-inline`(`-start`/`-end`). Resolved per element against the computed `direction`; logical and physical declarations for the same side resolve by cascade order. Vertical writing modes remain unsupported.
- Fixes found by reftests (failing tests first, then fix): `flex: 1 1 0` rejected the unitless zero basis; reverse directions were mirrored twice.
- Unit tests: flex grow/shrink/stretch/justify/center, wrap + order, column grow, row-reverse; calc lengths; logical property mapping and cascade order.

### Font-relative units and inline fixes (2026-12-09)
- `ex` and `ch` use the primary font's x-height (OS/2 sxHeight, else the 'x' glyph's bounding box) and '0' advance via `StyleLoader::font_ratios`; the renderer process and the WPT runner supply them from their font sets. Without font data (e.g. `aeris_style::compute`) both fall back to 0.5em. `font-size` in ex/ch uses the parent's font. The primary font is the first available family; per-character fallback is not considered.
- Relative positioning now applies to atomic inlines (inline-block, inline replaced), including `vertical-align: top/bottom`.
- Line breaking: a word fits only if the content glued to it up to the next break opportunity fits as well (inline box edges, including negative end margins, and adjacent text runs; scan bounded to 64 tokens). A float on a line with no earlier break opportunity (e.g. `white-space: nowrap`) must leave room for that glued content, otherwise it moves below the line.
- The `@font-face` label in reftest reports mostly comes from `/fonts/ahem.css`; Ahem is available as a local font, so most of those failures have other causes. @font-face itself is still unsupported.
- WPT css/CSS2: 4120 -> 4212 (0 regressions). Workspace: 137 tests passing.

### ::first-letter and Unicode properties (2026-12-09)
- `aeris-unicode` (ADR 0009): Unicode General_Category from ICU4X `icu_properties` compiled data.
- `::first-letter` (CSS Pseudo-Elements 4 section 2.1) on block containers (blocks, inline-blocks, table cells, captions). The first text on the first line is found by descending into inline boxes and in-flow blocks, skipping floats, abspos, list markers and collapsible whitespace; atomic inlines, `<br>` and replaced content end the search. The letter unit is leading Ps/Pe/Pi/Pf/Po punctuation, one character plus combining marks (Mn/Mc/Me), and trailing punctuation. It is wrapped in an inline box with the pseudo-element style, or a floated block when `float` is set. Nested first-letters (ancestor and descendant blocks) nest. Not handled: `::first-letter` text produced by `::before` content in some orders, digraphs/language-specific letter units, restyling after script changes (scripts do not run in reftests).
- WPT css/CSS2: 4212 -> 4568 (0 regressions); css/CSS2/selectors first-letter-punctuation 339/339. Workspace: 139 tests passing.

### RegExp property escapes, regex-after-block, string limits (2026-12-09)
- RegExp `\p{..}`/`\P{..}` in `u` and `v` mode (outside and inside classes): General_Category values and groups, `Script`/`sc`, `Script_Extensions`/`scx`, and the ECMA-262 binary properties, including `Any`, `ASCII` and `Assigned`. Names match strictly (case-sensitive). Data comes from ICU4X through `aeris-unicode` (ADR 0009); the Unicode version is the one ICU4X 2.1 ships. Properties of strings (`\p{RGI_Emoji}` etc.) are SyntaxErrors in `u` mode and reported unsupported in `v` mode. Test262 built-ins/RegExp/property-escapes: 1198 pass, 0 fail, 28 unsupported (v-flag syntax) of 1226 runs.
- Parser: a `/` after a statement ending in `}` (block, function or class declaration, if/loop/try/switch/labeled) is rescanned as a RegularExpressionLiteral. Previously `function f(){}\n/re/.test(x)` was a SyntaxError.
- String length limit (`Limits::max_string_len`, 2^28 code units) is now checked before allocating in `+`, `String.prototype.concat`, `Array.prototype.join` and `replace`/`replaceAll`. Before, operands near the limit could request a 1 GiB buffer and abort the process; this was found when a parallel Test262 run aborted under `ulimit -v`. Other large allocations (array element storage, typed arrays) rely on their own checks; a byte-based heap budget is pending the M9 resource governor.
- Test262: 74684 -> 75962 (0 regressions). Workspace: 143 tests passing.

### RegExp v flag, pattern modifiers, RegExp.escape (2026-12-09)
- `v` flag ClassSetExpression (ECMA-262 22.2.1): nested classes, union with ranges, `&&` intersection, `--` subtraction (operators cannot be mixed, and ranges are not operands of `&&`/`--`), `\q{..|..}` string disjunctions, reserved double punctuators and syntax characters rejected, ClassSetReservedPunctuator escapes. Classes containing strings compile to an alternation (longest string first, then single characters, then the empty string). Negated classes that may contain strings are SyntaxErrors. Properties of strings (`\p{RGI_Emoji}` etc.) remain unsupported: ICU4X 2.1 ships only `Basic_Emoji` as string-set data.
- Pattern modifiers `(?ims-ims:...)` (ES2025): case-insensitivity, multiline and dotAll are scoped per instruction. Duplicate or empty modifier lists and `(?i)` without `:` are SyntaxErrors. `\P{..}` is now an explicit complement taken before case canonicalization.
- `RegExp.escape` (ES2025, 22.2.5.1).
- Test262: 75962 -> 76462 (0 regressions); built-ins/RegExp 3914/4101 runs pass (58 fail: annexB legacy static accessors, full case folding; 129 unsupported). Workspace: 144 tests.

### M5b: input events, hit testing, layout queries (2026-12-09)
- Renderer keeps live pages (`aeris_webapi::Page`, at most 8 per renderer process, oldest evicted) after load. IPC protocol v2 adds `ToRenderer::Input { doc, epoch, event }` (mouse down/up with DOM button, key down/up with UI Events `key`/`code`, at most 64 bytes, finite coordinates). The renderer replies with a new Frame; an unknown document or stale epoch gets a LoadError.
- Hit testing (`aeris_layout::hit_test`): topmost fragment under a point, mapped to its nearest element. Order approximates CSS 2.2 Appendix E: z-index, then positioned > inline content > floats > block backgrounds, then tree order. `overflow` clips descendants (border-box approximation). `visibility: hidden` is not hit. `pointer-events` is not implemented.
- Events: trusted `mousedown`/`mouseup`, then `click` (button 0) or `auxclick` when down and up hit the same element with the same button. `keydown`/`keyup` target `<body>` (there is no focus model yet). `MouseEvent`/`KeyboardEvent` interfaces with constructors and init dictionaries (fields are own data properties, not prototype accessors). Default actions are not run, so `preventDefault` has no effect on browser behavior yet. After each event, microtasks and timers run in virtual time (same budget as load).
- Layout queries through `LayoutQueries` (the renderer styles and lays out on demand, cached per `Document::epoch`): `getBoundingClientRect`, `getClientRects`, `offsetWidth/Height/Top/Left`, `offsetParent` (CSSOM View 7), `clientWidth/Height/Top/Left`, `document.elementFromPoint`, `innerWidth`/`innerHeight`. Rects and `elementFromPoint` use viewport coordinates relative to the page's scroll position (see "Viewport scrolling" below).
- `getComputedStyle(el)`: a snapshot (not live) of 73 longhands (`aeris_style::serialize::SERIALIZED_PROPERTIES`). Values are serialized per CSSOM, with used `width`/`height` for non-inline boxes. Pseudo-element argument reported unsupported. Without a layout provider (`run_page_scripts`), it throws `NotSupportedError`.
- Desktop (X11): mouse buttons 1-3 and key press/release are forwarded to the page (Shift level applied to keysyms; Esc quits, F5 reloads; scrolling keys still scroll). `--smoke-click <file> x y` delivers a click through the X server (SendEvent) and checks the frame changed. It passes on tests/fixtures/m5b-click.html at (50,50): 59958 pixels changed. A click at (500,500), outside the target, correctly reports FAIL.
- Not done (G-M5b remaining): scroll containers inside the page (`overflow: scroll/auto`), cross-heap DOM GC (wrappers stay rooted for the document's lifetime). Focus, text input, hover, link navigation and form controls are done (sections below).
- Tests: webapi `layout_queries_and_input_events` (fake layout), content `input_events_reach_page_scripts_in_the_renderer` (real sandboxed renderer: geometry, computed style, mousedown/click restyle, no click on up outside, key, stale epoch), layout `hit_test_finds_topmost_element`, style `computed_values_serialize`, IPC round-trip of input messages. Workspace: 148 tests.

### M6 phase 1: network stack, navigation, subresources (2026-12-09)
- `aeris-net` (ADR 0010) runs in the browser process only:
  - WHATWG URLs; HTTP/1.1 GET with Content-Length, chunked (extensions, trailers), close-delimited and 1xx interim responses; gzip/deflate.
  - TLS 1.2/1.3 via rustls with ring and the Mozilla roots.
  - `data:` URLs; `file:` URLs under an explicit root.
  - Limits: 64 KiB headers and 128 header fields, 32 MiB body (enforced again after decompression), 20 redirects, 30 s deadline. Redirects to non-HTTP(S) schemes are blocked.
- **Online gate: closed.** `HostPolicy::LoopbackOnly` is the only policy. Non-`localhost` names are rejected before DNS, and IP literals must be loopback. `aeris-desktop http://example.com/` shows "This page could not be loaded" with "Internet access is disabled (online gate closed; loopback only)".
- Navigation: `aeris-desktop <path | file:// | http(s)://127.0.0.1... | data:>`. The browser fetches the document and accepts only `text/html` in UTF-8; other types and encodings get an explicit error page. A `file:` document may load files from its own directory and below.
- Subresources: renderers have no sockets. They send `NeedResource { kind, url }` over IPC (protocol v3; URLs at most 8 KiB, at most 256 requests per page, cached per page), and the browser answers through `NetFetcher`. Supported:
  - `<link rel=stylesheet>` and `@import`, accepted only as text/css (or untyped local files);
  - `<img>` and `background-image` (PNG/GIF decoders per ADR 0008);
  - classic `<script src>`, refused for image/audio/video/csv MIME types.
  - Rules: no `http:` subresources in `https:` documents (mixed content); no `file:` subresources from non-file documents. Failed script loads are reported as console errors.
- Not implemented (release blockers for the online gate): HTTP cache, HTTP/2, XMLHttpRequest, CORS preflight (only simple GET/HEAD requests exist), CSP, Referrer-Policy, HSTS, certificate error UI, download handling, encoding sniffing, `<iframe>` documents, process-per-site assignment, permissions.
- Tests:
  - `aeris-net` unit tests against in-process loopback HTTP and HTTPS servers, using a test CA in `crates/net/src/testdata` that is trusted only via `extra_roots`. HTTPS without the CA fails with a certificate error.
  - Content integration test `subresources_are_fetched_by_the_browser_with_policy`: a real sandboxed renderer, with the stylesheet, script and image fetched over loopback, and an Internet script blocked.
  - Acceptance `desktop-http`: an X11 smoke test of tests/fixtures/m6-subresources.html served by a local `python3 -m http.server`.

### M7 phase 1: browser UI (2026-12-09)
- Desktop (X11) has browser chrome rendered by the engine in the browser process from trusted markup, where every title, URL and typed string is HTML-escaped (`apps/aeris-desktop/src/ui.rs`). It has a tab strip and a toolbar with Back, Forward, Reload and an address bar with an origin/security label ("Local file", "Not secure" for http, "Loopback (TLS)" for https). Screenshot: artifacts/m7-chrome.png.
- Tabs: each tab has its own history and its own sandboxed renderer process (crash isolation per tab). Ctrl+T opens a tab and Ctrl+W closes one; Ctrl+Tab and Ctrl+Shift+Tab switch; clicking a tab activates it. Ctrl+Q quits; Esc no longer quits and instead cancels address editing.
- Address bar: Ctrl+L or a click starts editing (the first keystroke replaces the text), Enter navigates, Esc cancels.
  - Accepted input: URLs (http, https, file, data); existing local paths; `/`, `./`, `../` and `~/` paths; bare host names, which get `http://` (and are still blocked unless loopback).
  - Anything else gets an explicit "Searching is not available" page; there is no search provider.
- History: Back/Forward buttons, Alt+Left/Right, F5 reload. Page titles come from `<title>` (IPC protocol v4 Frame.title: control characters stripped, at most 200 bytes from the renderer, at most 1024 accepted by the decoder).
- Link navigation: a primary click that is not canceled follows the nearest `a`/`area` `href` (HTML follow-the-hyperlink subset, `target` ignored). `window.location` (href getter/setter, protocol, host, hostname, port, pathname, search, hash, origin, `assign`, `replace` (treated as assign), `reload`), `document.location` and `document.URL` are supported. The renderer only *requests* navigation (Frame.navigate, IPC v5). The browser validates the scheme (http/https/file/data), refuses web-to-`file:` navigation, and follows at most 10 script navigations in a row. Same-document fragment links scroll to the fragment (no navigation); `javascript:` URLs are reported unsupported. Acceptance `desktop-link` clicks a link in tests/fixtures/m7-link.html and checks that the target page renders.
- Not done: text selection and clipboard in the address bar, a caret position other than the end, forms, favicons, downloads, a bookmarks/history UI, settings, multiple windows, native title updates, HiDPI scaling, Windows and macOS shells.
- Tests: `ui::tests::address_input`, `ui::tests::chrome_escapes_untrusted_text`, and the acceptance smoke tests (click coordinates are now relative to the page area below the 72 px chrome).

### Forms, focus and text input (2026-12-09)
- Form controls are generated boxes, no longer placeholder replaced elements. Text-like inputs show their value or a grey placeholder (password values masked with U+2022). Checkboxes and radios have a 13x13 intrinsic size, a mark when checked, and stretch like browser widgets. Submit/reset/button inputs show their label, `<button>` is an ordinary element, textareas show their value (pre-wrap, monospace), and selects show the selected option label with U+25BE. Unknown input types are rendered as text fields and reported. UA styles approximate common defaults (border-box for buttons, selects, checkboxes and radios; focus outline). Screenshot: artifacts/m7-form.png.
- DOM interaction state (`aeris_dom::Document`): `focused`, `hovered`, and control value/checkedness kept separate from the content attributes (HTML dirty value and dirty checkedness). Selectors `:focus`, `:focus-visible` (same as `:focus`), `:focus-within`, `:hover` (driven by pointer motion, see below), `:checked` (current checkedness) and `:placeholder-shown`.
- Default actions (renderer, after event dispatch; a canceled event suppresses them):
  - Primary mousedown focuses the nearest focusable element or blurs, firing blur/focusout, then focus/focusin, plus `change` for an edited text control.
  - Clicks toggle checkboxes (`input` + `change`) and check radio groups (same name and form owner). A label clicks and focuses its control. Submit buttons fire a cancelable `submit`, then submit. Reset buttons fire `reset` and reset the form.
  - Keydown on the focused element: printable keys insert at the end of the value (respecting `maxlength`), Backspace deletes the last character, `input` fires. Enter adds a newline in textareas and submits from inputs (implicit submission). Space/Enter activate buttons, checkboxes and links. Tab moves focus in tree order (positive tabindex order not implemented).
- Form submission: GET with application/x-www-form-urlencoded per the HTML entry-list subset (checkbox default value `on`, the submitter's name/value, disabled controls skipped, CRLF newline normalization). The result is a navigation request validated by the browser. POST is supported (see "Request bodies" below); `method=dialog` is reported unsupported.
- IDL: `value`, `checked`, `type`, `name`, `form`, `focus()`, `blur()` (script focus changes do not fire focus events), `document.activeElement`, `form.submit()`, `form.reset()`.
- Not implemented: a caret position other than the end, text selection, clipboard, IME/composition, select dropdowns (no popup; the keyboard cannot change a select), number/date/color/file/range widgets, constraint validation, `autofocus`, `formaction`/`formmethod`.
- WPT css/css-flexbox: 4 select-element tests (multiple, zero-height-001/002, stretch-input-in-column) now fail. They passed before only because selects rendered empty in both test and reference; the remaining differences are sub-pixel baseline offsets. css/CSS2: 0 regressions.
- Test: content `forms_focus_typing_toggles_and_get_submission` (real sandboxed renderer). Workspace: 160 tests.

### Character encodings (2026-12-09)
- `aeris-encoding` (no third-party code; no encoding crate is available offline):
  - Decoders: UTF-8 (errors become U+FFFD), windows-1252 (which the WHATWG standard also uses for the us-ascii, iso-8859-1 and latin1 labels), UTF-16LE/BE.
  - WHATWG label lookup; BOM sniffing.
  - HTML encoding sniffing: BOM, then transport charset, then the `<meta charset>` / `http-equiv` prescan of the first 1024 bytes (comments skipped; a meta-declared UTF-16 means UTF-8). The default is UTF-8 if the bytes are valid UTF-8, else windows-1252 (a user-agent choice, documented).
  - CSS decoding (BOM, then `@charset`, then the environment); XML encoding declarations.
- Known WHATWG labels for unimplemented encodings (Shift_JIS, EUC-JP, ISO-2022-JP, GBK, gb18030, Big5, EUC-KR, KOI8-R, windows-1251, ISO-8859-2/15) produce an explicit "not supported" error rather than mojibake.
- Used by desktop navigation (HTTP charset), the headless CLI, the WPT runner (`.headers` files, XML declarations) and renderer stylesheets and scripts (the script `charset` attribute is not honored). Errors in WPT css/CSS2 went from 17 to 6, and passes from 4568 to 4586.

### fetch() (2026-12-09)
- `fetch(url, {method, body, headers})` (methods and bodies: see "Request bodies" below), `Response` (status, ok, statusText (empty), url, redirected, type basic/cors, headers, bodyUsed, `text()`, `json()`), and `Headers` (`get` with comma-joined duplicates, `has`, `forEach`). The renderer has no network: requests go over IPC (`Fetch`/`FetchResult`, protocol v6, at most 1000 per page). The browser's `NetFetcher` applies:
  - the network policy (loopback only) and mixed-content blocking;
  - `fetch()` of `file:` is refused;
  - same-origin responses are "basic"; cross-origin responses need `Access-Control-Allow-Origin: *` or the exact document origin (no credentials mode), otherwise the promise rejects with `TypeError("Failed to fetch: blocked by CORS policy ...")`;
  - cross-origin headers are filtered to the CORS-safelisted names plus `Access-Control-Expose-Headers`; `Set-Cookie` is never exposed.
- The request is performed synchronously inside the `fetch()` call; promise reactions still run asynchronously (deviation: no network concurrency, and a slow server blocks the page's script).
- Explicitly rejected or unsupported: request headers other than `Content-Type`, non-string bodies, `Request` objects, the `credentials` option (always same-origin), CORS preflight, `arrayBuffer()`/`blob()`/`formData()`, streams, AbortSignal.
- Tests: webapi `fetch_text_json_headers_and_errors`; content `fetch_same_origin_and_cors` (real renderer, two loopback origins: same-origin JSON, allowed CORS with header filtering, blocked CORS).

### Web Storage (2026-12-09)
- `localStorage` and `sessionStorage` (`Storage` with getItem, setItem, removeItem, clear, key, length; quota 5 Mi UTF-16 code units, else `QuotaExceededError`). Named-property access (`localStorage.foo`) and the `storage` event are not implemented.
- localStorage persists in the browser process (`aeris-storage`): one file per origin under the profile directory (`$AERIS_PROFILE`, else `$XDG_DATA_HOME/aeris/profile`, else `~/.local/share/aeris/profile`), escaped lines, atomic replace.
  - The renderer requests a lazy load and write-through updates over IPC (`StorageLoad`/`StorageSet`/`StorageClear`, protocol v7). The browser applies them to the origin of the document it loaded; the renderer never names an origin.
  - `file:` documents share one `file://` area. Opaque origins (data:, about:) have no storage and get `SecurityError`.
  - Two tabs of one origin each see a snapshot taken at their first access; there is no live cross-tab synchronization.
- sessionStorage lives with the page in the renderer and does not survive navigation (deviation).
- Privacy: storage stays local in the profile; it is never logged.
- Tests: `aeris-storage` unit test (escaping, origin separation, quota); content `local_storage_persists_per_origin` (real renderer across loads; other origin isolated; clear; SecurityError without storage).

### Cookies (2026-12-09)
- `aeris_net::cookies` (RFC 6265bis subset):
  - `Set-Cookie` parsing with Expires (lenient date parser), Max-Age, Domain, Path, Secure, HttpOnly and SameSite (Strict/Lax/None; default Lax; None requires Secure); `__Secure-`/`__Host-` prefixes.
  - Matching by host/domain, path and Secure (loopback hosts count as potentially trustworthy); ordering by path length, then creation.
  - Limits: 4096 bytes per name+value, 50 per host, 3000 total, oldest evicted.
- Deviations: there is no Public Suffix List offline. `Domain` must domain-match and must not be a single label (except `localhost`); IP hosts get host-only cookies. "Same site" is approximated as same scheme and host, which is stricter than registrable-domain matching.
- Requests: `fetch_with(url, policy, RequestContext { jar, initiator, navigation, credentials })` attaches `Cookie` per hop according to SameSite against the initiating document (cross-site subresources get only SameSite=None cookies; cross-site navigations get Lax and None) and stores every `Set-Cookie`, including on redirects.
  - Navigations carry the initiating document for links, forms and location; typed navigations have none.
  - Subresources send credentials; `fetch()` sends them only to the same origin (credentials "same-origin"). `Set-Cookie` is never exposed to scripts.
- `document.cookie` getter and setter are brokered over IPC (`CookieGet`/`CookieSet`, protocol v8). The browser uses the document it loaded. Scripts cannot see, set or overwrite HttpOnly cookies.
- Persistence: non-session cookies are saved to `<profile>/cookies` (atomic replace) after each load and each input event. Session cookies last for the browser process lifetime.
- Tests: cookie unit tests (attributes, SameSite contexts, domain rules, prefixes, expiry, persistence, date parsing); net `cookies_round_trip_over_http`; content `cookies_document_cookie_and_fetch_credentials` (HttpOnly hidden from script but sent with same-origin fetch; script overwrite of an HttpOnly cookie refused).

### ECMAScript modules (2026-12-09)
- Parser (`parse_module`): import declarations (default, named with string names, namespace, side-effect), export declarations (declarations, named lists, `export { x as "str" }`, re-exports, `export *`, `export * as ns`, all `export default` forms with the hidden `*default*` binding and name "default"), top-level `await`, `import.meta`, `import(x[, options])`. Early errors: duplicate exports, duplicate import bindings, undeclared local exports, `new import(...)`, import/export outside the module top level, `import.meta` in scripts. Import attributes are reported unsupported, as are the `import.source`/`import.defer` proposals.
- Runtime (`aeris_js::modules`):
  - Records are keyed by URL with a host hook (`ModuleHost::resolve`/`load`).
  - ResolveExport handles star exports, ambiguity and circularity. Unresolvable or ambiguous imports are link-time SyntaxErrors.
  - Each module compiles to an async function: calling it hoists declarations and registers one getter closure per local export (live bindings, TDZ through closure semantics). It then awaits `%start`; evaluation resolves `%start` in post-order. Import bindings compile to reads of the namespace parameter and are immutable (assignment throws TypeError).
  - `import()` works from modules and classic scripts. `import.meta.url` is supported.
- Deviations:
  - Namespace objects use enumerable accessor properties (null prototype, sorted keys, `@@toStringTag` "Module", non-extensible) instead of the exotic data-property model, so `getOwnPropertyDescriptor` and `Reflect.defineProperty` results differ.
  - Asynchronous dependencies evaluate sequentially; a top-level await that does not settle within the job queue is an error.
  - The namespace (`import * as ns`) of a cyclic module imported before its instantiation reads as TDZ.
- Pages: `<script type=module>` (inline and `src`) is deferred: it runs after classic scripts and before DOMContentLoaded, in order. Fetching goes through the browser broker and requires a JavaScript MIME type (HTML "fetch a single module script"). URL specifiers only; a bare specifier fails with "import maps are not supported". Inline modules use `document URL#module-N` as their URL.
- Test262: 76462 -> 78225 passes; language/module-code 562/602 at first run. Tests: vm `modules_imports_exports_namespaces_and_live_bindings` (re-exports, star, namespaces, cycles, default naming, import.meta, import(), link/early errors, TLA ordering); content `module_scripts_load_through_the_browser`.

### M9 phase 1: resource governor (2026-12-09)
- `aeris-governor` (plan.md section 9):
  - Section 9.3 records: ResourceSample, PressureState, TabEligibility, PolicyDecision, InterventionResult. Missing values are `None`, never 0.
  - Linux sampling: `/proc/<pid>/smaps_rollup` (Rss, Pss, Private_Clean+Dirty, Shared) per renderer process; `/proc/meminfo` MemAvailable/MemTotal and `/proc/pressure/memory` PSI `some avg10` for the system. Confidence reflects how many fields were readable.
  - Pressure: EWMA-smoothed available fraction (alpha 0.3). Levels Normal/Moderate/High/Critical at 20/10/5% available, with a 5-point hysteresis margin to leave a level; PSI can raise the level (10/25/50%).
  - Policy (`Governor::decide`, deterministic and tested in simulated time):
    - idle background tabs become Warm (60 s);
    - Moderate: trim caches, then freeze the least recently used eligible tab idle for 5 min or more;
    - High: hibernate one eligible tab idle for 15 min or more;
    - Critical: hibernate up to three eligible tabs idle for 60 s or more;
    - a 30 s cooldown between destructive actions;
    - foreground growth beyond a 2 GiB soft budget under High pressure only notifies the user.
  - Protected (never acted on): foreground, edited form input (renderer-reported, IPC v9 Frame.edited_forms), pinned, media or download (not yet producible), unknown state (live page whose renderer is gone).
  - Every decision is re-validated against the current document epoch and protection flags before execution (`still_valid`).
- Desktop:
  - The governor ticks every 2 s when idle (new timed X11 wait with buffered reads) and when the memory page opens.
  - Hibernate drops the tab's renderer process, raster and display list, keeping URL, history, title and scroll position. Activation reloads the URL and restores the scroll; script state, form input and uploads are not restored.
  - Trim drops a background tab's raster surface and re-rasters it from the kept display list on activation.
  - Freeze is a recorded state only: background renderers run no tasks between input events, because timers run in virtual time.
  - `aeris:memory` is a read-only dashboard: pressure level and source, per-tab state, renderer private and PSS bytes ("unknown" when unreadable), browser-side raster bytes, protection, and the last 30 interventions.
  - Journal: `<profile>/governor.log`, origins only and never full URLs, bounded at 256 KiB.
- Evidence: acceptance `governor` (`--smoke-governor`) runs three real renderer tabs under simulated Critical pressure. The background tab's renderer process exits and the journal records the observed private-memory delta (2.6 MB in the recorded run). The foreground tab and the tab with edited forms are kept, and the hibernated tab restores on activation.
- Not done: memory-pressure notifications from the OS, JS heap byte accounting (object counts only), cooperative GC requests, the Archived state and session journal across restarts, GPU memory, Windows/macOS sampling, reproducible memory benchmarks (no memory claims are made).

### Linux packaging (2026-12-09)
- `tools/package-linux.sh` builds `dist/aeris-<version>-linux-<arch>.tar.gz`. Contents:
  - `aeris-desktop`, `aeris-headless`, `aeris-js` (release builds);
  - a freedesktop `.desktop` entry and an SVG icon;
  - docs, a CycloneDX 1.5 SBOM (`tools/sbom.py`: 99 crates in the shipped dependency graph, licenses from crate metadata) and THIRD-PARTY-NOTICES;
  - a README that states the prototype and offline limits;
  - user-local `install.sh` (PREFIX, default `~/.local`, no root) and `uninstall.sh`, which keeps the profile unless `--purge` is given and confirmed.
  - `dist/SHA256SUMS` sits beside the archive. The archive uses sorted entries, a fixed mtime and root ownership, but bit-for-bit reproducible binaries are not verified.
- Third-party licenses in the shipped graph are all permissive: MIT/Apache-2.0 variants, Unicode-3.0, BSD-2/3-Clause, ISC, Zlib, 0BSD, CDLA-Permissive-2.0 (webpki-roots data). The project's own license is UNDECIDED (owner decision) and is stated as such.
- `tools/test-package.sh` (acceptance `package`): builds, verifies checksums, installs into a temporary prefix, runs the installed headless renderer, JS shell and desktop smoke test, uninstalls, and checks that no files remain.
- Not done: signing (keys are an owner decision), AppImage/deb/rpm, Windows/macOS packages (no machines), auto-update.

### Embedding API (2026-12-09)
- `aeris-embed` (pre-1.0, docs/embedding.md): `Engine` (system fonts, renderer executable), `View` (`load_html`, `navigate`, `click`, `key`, `frame`, `render` to RGBA), and `run_renderer_if_requested` for the reuse-own-executable renderer model. Each view has one sandboxed renderer. Navigation and subresources follow the loopback-only `aeris-net` policy.
- Evidence: acceptance `embed` runs the example. It loads a page with a script, clicks the button and checks that the console shows "clicked" and the re-rendered pixels changed (1029 in the recorded run).
- Known rendering differences seen there: button content is not vertically centered; named element access on `window` (`window.b` for `id=b`) is not implemented.


### CSS custom properties (`var()`)
- Supported: `--*` declarations (inherited, cascaded by normal precedence including `!important`), `initial`/`inherit`/`unset` on custom properties, `var(--name)` and `var(--name, fallback)` in any property value including shorthands and nested functions (e.g. `calc()`), reference cycles make all participants invalid, an unresolvable reference makes the declaration invalid at computed-value time (behaves as `unset`).
- Deviations: no `@property` registration (all custom properties are unregistered), custom property values are stored as parsed component values rather than original token text (whitespace/comment fidelity for `getComputedStyle` serialization not guaranteed) and `getComputedStyle()` does not list custom properties (`getPropertyValue('--x')` returns an empty string).
- Evidence: unit test `custom_properties_and_var` (crates/style/src/tests.rs); WPT css-flexbox 583 -> 590, CSS2 4586 unchanged (0 regressions). The WPT css-variables suite is not vendored, so there is no conformance denominator.

### Pointer motion and `:hover` (G-M5b, IPC v10)
- `InputEvent::MouseMove { x, y }` (document coordinates; non-finite values rejected at decode). The renderer hit-tests, updates `Document::hovered`, and dispatches UI Events in order: `mouseout` on the old target, `mouseleave` on old ancestors not in the new chain (innermost first), `mouseover` on the new target, `mouseenter` on new ancestors (outermost first), then `mousemove`. `mouseenter`/`mouseleave` do not bubble and are not cancelable; the other mouse events bubble and are cancelable.
- Deviations: no `relatedTarget`, no `movementX/Y`, `buttons` is always 0 during motion (no drag state), no `pointer*` events, no cursor shape changes.
- Desktop (X11): PointerMotion and LeaveWindow events are selected; queued motion events are coalesced into the latest one (1 ms read window). Leaving the page area (into the chrome or out of the window) clears hover. A frame whose display list equals the previous one is not re-rastered.
- Evidence: `pointer_motion_drives_hover_style_and_mouse_events` (crates/content/tests/isolation.rs; event order, hover restyle and unhover through the sandboxed renderer); `aeris-desktop --smoke-hover tests/fixtures/m5b-hover.html 50 50` PASS with 59961 pixels changed, and FAIL at (500, 500) outside the target as expected (`logs/m5b-desktop-hover.log`); acceptance step `desktop-hover`.

### Viewport scrolling (G-M5b, IPC v11)
- The scroll position lives in the renderer page (with or without a script realm). The desktop shell still scrolls the full-page raster, and the two are kept in sync. User scrolling (wheel, keys, restore after hibernation) is sent as `InputEvent::Scroll { x, y }` and fires `scroll` at the document, which bubbles to `window`. Script and fragment scrolls come back as `Frame.scroll_to`, clamped by the renderer to the document and by the shell to the raster. Decoding rejects non-finite or negative positions.
- APIs: `scrollX/scrollY/pageXOffset/pageYOffset`; `scrollTo`/`scroll`/`scrollBy` with `(x, y)` or `{left, top}` (non-finite values become 0, `behavior` is ignored); `document.scrollingElement` (always the root element, no quirks-mode `body`); root element `scrollTop/scrollLeft` (get and set) and `scrollWidth/scrollHeight` (document size); `Element.scrollIntoView()` (`true`/`{block:'start'}` or `false`/`{block:'end'}`). `getBoundingClientRect`/`getClientRects` and MouseEvent `clientX/Y` (and `screenX/Y`) are viewport-relative, while `pageX/Y` are document coordinates. Script-driven scrolls fire one `scroll` event per input or load batch.
- Fragments (HTML "scroll to the fragment", simplified): the element with the matching id, else `a[name]`, retried percent-decoded; `#` and `#top` scroll to the top. This applies on initial load of a URL with a fragment and on same-document fragment link clicks.
- Deviations: no history entry, `location.hash` update or `hashchange` event for fragment clicks; `scrollIntoView` `center`/`nearest` act as `start` and the inline axis is not scrolled; no smooth scrolling; non-root elements report `scrollTop/Left` 0, and assigning to them is reported as unsupported `element scroll containers`; non-root `scrollWidth/Height` report the border box; `:target` is not implemented.
- Fixes found while testing: events targeted at the Document now reach `window` (DOM dispatch path), and a bare `addEventListener(...)` call (undefined `this`) now uses the global (WebIDL).
- Evidence: webapi unit test `window_scroll_position_requests_and_events` (clamping, options dictionaries, rect offsets, scrollIntoView, event batching, user scroll); renderer test `viewport_scrolling_fragments_and_scroll_events` (initial fragment, user scroll, fragment click, clientY vs pageY); `aeris-desktop --smoke-click tests/fixtures/m7-fragment.html 50 50` PASS with 422400 pixels changed, and FAIL at (500, 50) off the link as expected (`logs/m7-desktop-fragment.log`); acceptance step `desktop-fragment`. WPT CSS2/flexbox: 0 regressions.

### Request bodies: form POST and fetch() methods (G-M6, IPC v12)
- aeris-net: `RequestContext.method` (Fetch "normalize a method"; a non-token method or CONNECT/TRACE/TRACK is refused before connecting) and `RequestContext.body` (Content-Type, bytes). Requests other than GET/HEAD carry `Content-Length` and an `Origin` header: the initiator's origin, or `null` without one. Redirects follow Fetch 4.4: a POST answered with 301/302, and any non-HEAD request answered with 303, become GET without a body; 307/308 keep the method and body. HEAD responses are read without a body.
- Forms (HTML 4.10.21.3): POST with `application/x-www-form-urlencoded` (default), `multipart/form-data` (names escape CR/LF/`"`, values CRLF-normalized, the boundary is checked against the content) or `text/plain`. The submitter's `formaction`/`formmethod`/`formenctype` override the form's. Encoding is UTF-8 only (`accept-charset` is ignored), file inputs submit an empty value without a filename, and bodies are at most 4 MiB. `form.submit()` posts too. The renderer returns the body with the navigation (`Frame.navigate_body`). The browser accepts POST navigations to http/https only and sends the body once. History entries are URLs, so back, forward and reload re-request with GET and do not re-POST; this is a deviation, as browsers re-POST after confirmation.
- fetch(): any non-forbidden token method; string bodies only, with default Content-Type `text/plain;charset=UTF-8` or an explicit `Content-Type` header; a GET/HEAD body is a TypeError. Cross-origin requests that are not CORS-safelisted (method other than GET/HEAD/POST, or a Content-Type outside urlencoded/multipart/text-plain) are refused before any connection, because preflight is not implemented. IPC decode re-validates the method token, Content-Type and body size.
- Evidence: net `request_bodies_methods_and_redirect_rewrites` (echo server: POST/PUT bodies, Origin, the five redirect codes, forbidden/invalid methods); webapi `form_submission_methods_and_encodings` (GET query, urlencoded, text/plain, exact multipart body, dialog, submitter overrides) and `fetch_text_json_headers_and_errors` (POST/PUT/DELETE, Content-Type, GET-with-body, TRACE, unsupported header and body type); renderer `forms_focus_typing_toggles_and_get_submission` (Enter in a POST form yields `z=%C3%A9`) and `fetch_same_origin_and_cors` (cross-origin PUT and JSON POST refused for missing preflight; text/plain POST sent). Desktop: `tools/test-post-server.py` answers green only for the exact body, Content-Type and Origin. `--smoke-click http://127.0.0.1:18766/m6-post.html 50 50` PASS with 423754 pixels changed; a click off the button gives FAIL (`logs/m6-desktop-post.log`). Acceptance step `desktop-post`.

### aeris-headless subresources
- `aeris-headless render <file>` loads the file's stylesheets, images and scripts through the browser-side `NetFetcher` with the document's `file:` URL. File access is limited to the file's directory and below, network access to loopback (online gate closed), and storage and cookies are disabled. Before this change it rendered with `about:blank` and reported `<link rel=stylesheet> loading` unsupported. Evidence: rendering `site/index.html` no longer reports that line, and the output in `site/img/rendered-by-aeris.png` uses the linked stylesheet.

### Release pipeline and website (G-M14)
- GitHub Actions: `ci.yml` (fmt, clippy `-D warnings`, workspace tests including the sandboxed renderer, engine denylist, package install/uninstall test on ubuntu-24.04). `release.yml` runs on a `v*` tag that must equal the crate version. It builds and tests the Linux x86_64 package, then publishes a GitHub prerelease with the versioned tarball, a stable-name copy `aeris-linux-x86_64.tar.gz`, `SHA256SUMS` and the CycloneDX SBOM. `pages.yml` deploys `site/` to GitHub Pages.
- Site: `web/` (React 18, Vite 6, TypeScript), built by the Pages workflow. Two pages: the landing page and the download page.
  - The landing hero is an animated illustration built with the vendored Stageshow kit (MIT). It shows a new tab, a typed loopback address, the rendered page, and the tab's renderer line. All of these use the desktop shell's real chrome, new-tab text, window title and stderr format. Its caption says it is an illustration, not a recording. Reduced motion shows a still poster. Rehearsal notes are in `web/src/hero/REHEARSAL.md`.
  - The page also shows Aeris's own render of `tests/fixtures/m2-render.html`, unedited.
  - The download page resolves the newest release's assets through the GitHub API (prereleases included) and falls back to the releases page.
  - System fonts only. There are no third-party requests except the GitHub API call on the download page.
- Limits: Linux x86_64 only, because there is no Windows or macOS shell or sandbox (G-M4d). Packages are unsigned (G-M12). No license has been chosen, so the site and README state that all rights are reserved.

### Font face selection: font-stretch (IPC v13)
- `aeris_text::select_face` matches the first listed family with faces, then font-stretch, then style, then weight (CSS Fonts 4 section 5.2 subset). Because `font-stretch` is not a supported property, the requested width is always normal: the closest width at or below normal wins, then wider ones. Before this, faces of the same family with equal weight were chosen in enumeration order, so on machines with DejaVu Sans Condensed installed, bold text could use the condensed face. The CI runner found this (`bold_is_wider_or_equal_and_fallback_returns_one_glyph` failed there). The catalog sent to renderers carries the width class (1-9, validated at decode).
- Evidence: `face_selection_prefers_normal_stretch_then_style_then_weight` (synthetic catalog, independent of installed fonts); WPT CSS2 and flexbox 0 regressions.

### Launch evidence (2026-12-09)
- Repository: https://github.com/RavaniRoshan/aeris (public; branch `main`). Site: https://ravaniroshan.github.io/aeris/ (landing) and `/download.html`, deployed by the Pages workflow.
- CI run 48293167979: success (fmt, clippy, 182 tests including the sandboxed renderer on ubuntu-24.04, denylist, package install test). An earlier run (48292092843) failed on nondeterministic font face selection, fixed in a1b0122.
- Release v0.0.1 (prerelease, unsigned), built by the Release workflow: `aeris-0.0.1-linux-x86_64.tar.gz` and its stable-name copy (9,582,553 bytes), `SHA256SUMS`, `sbom.cdx.json`. Verified from a clean temporary directory: `sha256sum -c` OK, install into a temporary prefix, `aeris-js` prints 42, `aeris-headless render` writes 800x600, `aeris-desktop --smoke` PASS with seccomp=true namespaces=true, and uninstall removes everything.
- The live download page resolves the v0.0.1 asset URLs and reports "Aeris v0.0.1 (developer preview), published 2026-12-09 (9.1 MB)".
- Local acceptance: 20/20 steps PASS (`logs/acceptance-latest.txt`).

### Renderer diagnostics line per process
- `aeris-desktop` prints `renderer pid=<pid> seccomp=true namespaces=<bool>` (or `sandbox unavailable`) to stderr each time it starts a renderer process. Before this change it printed the line once, for the first tab only. The line holds no page content or URLs. Evidence: `--smoke-governor` (3 tabs and a restore) printed 0 such lines before the change and 4 after; `--smoke` still prints one line and passes.

### v2 session update (2026-12-09, P01-P08)
- Conformance (pinned suites, 0 regressions vs prior baselines): WPT CSS2 **4677/6257** (was 4586), flexbox **593/1029** (was 590), Test262 **78459/103010** (was 78228). Workspace tests 192/192, clippy `-D warnings` clean. Full record: `docs/v2/baseline.md`, `docs/v2/requirements.json`, `docs/v2/evidence/`.
- Layout fixes: CSS 2 §10.3.3/§10.4 containing-block direction for over-constrained margins; abspos DOM-order paint insertion; groove/ridge/inset/outset light-shade derivation; collapsed-border row-group boundary competition (no more interior-group or double-painted borders).
- JS/DOM additions: `String.prototype.substr/isWellFormed/toWellFormed` + Annex B HTML wrappers; `MutationObserver` (epoch-delta records, microtask delivery), `ResizeObserver`, `IntersectionObserver`, `requestAnimationFrame` (rooted store), `matchMedia`/`MediaQueryList`, `performance`, `navigator`, `AbortController`/`AbortSignal` (fetch honors pre-aborted signals), `URLSearchParams`, `Element.dataset` (Proxy), `Node.ownerDocument`, `createElementNS`, `toggleAttribute`, `Element.closest`, UIEvent family, `HTML*Element` aliases. The project's own React site now renders in Aeris end-to-end (landing + download).
- Renderer threading: page loop runs on a 256 MiB-stack thread spawned before sandbox entry (seccomp TSYNC then covers the process); parser nesting guard retuned (depth 1024, stack budget 1 MiB) to fit both 8 MiB and 256 MiB threads without native overflow.
- Desktop UX: Ctrl+R/F/D, Ctrl+1-9, Ctrl+J/H (internal downloads/history pages), Ctrl+Shift+T closed-tab restore, zoom (Ctrl+/-, 0) with chrome indicator, bookmark star, persisted bookmarks/history (profile files, bounded).
- Packaging: Linux `.deb` + tarball verified by `tools/test-package.sh` (isolated-root dpkg install/reinstall/remove); `tools/package-windows.ps1` added (portable ZIP, unsigned preview) — Windows native verification remains BLOCKED (no runner here; CI gate fails closed).
- Benchmarks: JS micro improved slightly (fib25 72ms, loop3M 863ms). One-tab family PSS ~17.3 MiB (Aeris-only); paired Chrome comparison BLOCKED on this machine (see docs/benchmarks.md).
- Release tier: Linux = offline Development/Preview; Windows = BLOCKED. Online gate still closed; no signing, no license chosen (see docs/v2/release-candidate.md).

### CI runners (2026-12-10)
- GitHub Actions run 48458573079 (commit 66a1d6d): **linux, windows, macos, site all PASS**.
  - Windows (windows-2022, MSVC): aeris-js/aeris-html tests pass (54 JS tests incl. CRLF-normalized fixtures), sandbox probe reports Unsupported, `aeris-desktop`/`aeris-headless` release binaries build; headless render correctly fails closed. Gate passes as designed (desktop adapter pending).
  - macOS (macos-latest, arm64): core crates (js/html/dom/css/style) tests pass, sandbox probe reports Unsupported, headless fails closed as expected.
  - Linux package step now runs under a manually started `Xvfb -ac` (the desktop client speaks raw X11 without cookie auth).
- Site: Pages deploy succeeds (run 48452081093); live assets serve the new mega-menu navigation and updated conformance data (verified against https://ravaniroshan.github.io/aeris/).
