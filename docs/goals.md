# Goals (IDs used in commits and implementation-status.md)

Status values: DONE (evidence in logs), IN-PROGRESS, TODO, BLOCKED(reason). "Launch-ready" = G-M12 only, which requires independent audit and cannot be self-certified.

| ID | Goal | Plan ref | Status |
|---|---|---|---|
| G-M0a | Workspace, tests, clippy, headless fixture CLI | M0 | DONE (Linux only) |
| G-M0b | Compile supplied prototype + desktop smoke | M0 | Prototype: N/A (not provided). Desktop smoke: DONE on Linux X11 only |
| G-M0c | ADRs, research ledger, risk register | M0 | DONE (ADR 0001-0007, suites pinned) |
| G-M1a | Tokenizer subset | M1 | DONE (subset) |
| G-M1b | Arena DOM + tree builder subset + snapshot | M1 | DONE (subset) |
| G-M1c | Spec tokenizer + tree builder, upstream suites | M1 | DONE: html5lib tokenizer 7042/7042, WPT tree construction 1967/1973 (6 need scripts) |
| G-M1d | Encoding sniffing, streaming parse, parse errors | M1 | IN-PROGRESS: sniffing + UTF-8/windows-1252/UTF-16 done; CJK/other single-byte encodings, streaming parse, parse-error reporting TODO |
| G-M2a | CSS syntax + selectors | M2 | DONE (subset) |
| G-M2b | Cascade + computed style | M2 | DONE (subset) |
| G-M2c | Block/inline layout + display list | M2 | DONE (subset) |
| G-M2d | System fonts, shaping, CPU raster, PNG CLI | M2 | DONE (Linux) |
| G-M2e | Native desktop window showing a fixture | M0/M2 | DONE (Linux X11 only, ADR 0004) |
| G-M2f | WPT reftests with denominator | M2 | IN-PROGRESS: runner; css/CSS2 4586/6257, css/css-flexbox 590/1029 (pinned 36adfd3) |
| G-M3a | JS lexer + parser (declared subset) | M3 | DONE (subset) |
| G-M3b | Bytecode compiler, interpreter, precise GC | M3 | DONE (subset) |
| G-M3c | Builtins subset + standalone shell | M3 | DONE (subset) |
| G-M3d | Test262 harness with published denominator | M3 | DONE (pinned 2e72a64; see implementation-status) |
| G-M3e | Classes, destructuring, spread, iterators, generators, Promise/jobs, RegExp, Symbol, Map/Set | M3/M10 | DONE (plus eval, Date, TypedArrays, JSON, weak refs, Proxy, BigInt, async generators, for-await, iterator helpers); modules done (Test262 78228/103010); remaining: Intl, Temporal, `with`, RegExp properties of strings, exotic module namespaces |
| G-M4a | Linux renderer sandbox + adversarial tests | M4 | DONE (Linux x86_64) |
| G-M4b | Brokered fonts | M4 | DONE |
| G-M4c | Typed IPC, renderer process, crash isolation, desktop integration | M4 | DONE (Linux) |
| G-M4d | Windows/macOS sandboxes, GPU/utility processes, async IPC | M4 | TODO (no Windows/macOS machine here) |
| G-M5a | DOM bindings, events, timers, scripts in sandboxed renderer | M5 | DONE (subset) |
| G-M5b | Input events + hit testing, layout queries, getComputedStyle, cross-heap DOM GC | M5 | IN-PROGRESS: mouse/key events, hit testing, CSSOM View geometry, getComputedStyle, focus, text input, forms (GET), link navigation, hover (pointer motion), viewport scrolling + fragments done; element scroll containers, cross-heap GC TODO |
| G-M6 | Network, TLS, security policy, online gate | M6 | IN-PROGRESS: HTTP/1.1+TLS client, loopback-only policy, navigation, brokered subresources (ADR 0010), fetch() with CORS, cookies, localStorage, form POST + fetch() request bodies done; HTTP cache, CORS preflight, CSP, iframes, site isolation, HSTS, certificate UI TODO; online gate CLOSED |
| G-M7 | Desktop UI: tabs, address bar with origin display, history | M7 | IN-PROGRESS: Linux X11 tabs/address bar/history done; link navigation, selection/clipboard, downloads, Windows/macOS shells TODO |
| G-M9 | Resource governor: sampling, pressure, lifecycle policy, diagnostics | M9 | IN-PROGRESS: Linux sampling, pressure with hysteresis, deterministic policy, hibernate/trim/restore, aeris:memory, journal done; benchmarks, OS pressure events, Windows/macOS TODO |
| G-M8, G-M10, G-M11 | Desktop alpha ... beta | | TODO |
| G-M14 | Launch: GitHub repository, marketing landing page in the repo deployed with GitHub Pages (owner request 2026-12-09; only after the product is ready) | post-M12 | DONE for the Linux developer preview: public repo, CI, tagged release v0.0.1, Pages site with download page (see implementation-status "Launch evidence"). Windows/macOS downloads BLOCKED (G-M4d), signed releases BLOCKED (G-M12), license undecided (owner) |
| G-EMBED | Embeddable engine API (Rust) with example | deliverable | DONE (Linux; pre-1.0 API, docs/embedding.md) |
| G-M12a | Linux release packaging: tarball, SBOM, notices, install/uninstall, checksums | M12 | DONE (Linux x86_64 tarball; unsigned) |
| G-M12 | Stable candidate: independent audit, signed releases | M12 | BLOCKED: needs external auditors, signing certs, maintainers |
