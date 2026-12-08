# Research references and source map

Initial research on 2026-12-08. These links are architectural references or normative standards, not a claim of complete source audit. Before implementation pin a commit or dated spec snapshot, record specific files and test cases, and check current licensing. Source documentation consulted for Chromium structure, process isolation, RenderingNG, V8, sandbox and memory instrumentation; other standards below are the intended conformance sources.

| Reference | Application |
|---|---|
| [Chromium source tree overview](https://chromium.googlesource.com/chromium/src/+/main/docs/source_tree_overview.md) | subsystem ownership and layering |
| [Chromium design docs](https://www.chromium.org/developers/design-documents/) | technical research index |
| [Multi-process architecture](https://www.chromium.org/developers/design-documents/multi-process-architecture/) | process division and renderer/browser boundary |
| [Process model and site isolation](https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md) | site assignment and origin protection |
| [RenderingNG](https://developer.chrome.com/docs/chromium/renderingng-architecture) | style/layout/paint/compositing pipeline |
| [Chromium compositor](https://github.com/chromium/chromium/blob/main/docs/how_cc_works.md) | frame commits, tiles and scroll |
| [V8 overview](https://chromium.googlesource.com/v8/v8.git/+/refs/heads/main/docs/overview.md) | interpreter, compilation tiers and GC |
| [V8 docs](https://v8.dev/docs) | VM research, independent reference only |
| [Chromium sandbox](https://github.com/chromium/chromium/blob/main/docs/design/sandbox.md) | platform-specific sandbox and broker |
| [Linux sandbox](https://github.com/chromium/chromium/blob/main/sandbox/linux/README.md) | Linux namespaces and seccomp |
| [MemoryInfra](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/memory-infra/README.md) | physical memory and allocation accounting |
| [Chromium WPT integration](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/docs/testing/web_platform_tests.md) | interoperable test suites |
| [Servo architecture](https://book.servo.org/design-documentation/architecture.html) | Rust ownership and rendering research; not shipped engine |
| [Boa](https://boajs.dev/) and [Nova](https://trynova.dev/) | independent Rust ECMAScript comparison, not runtime dependency |
| [WHATWG HTML](https://html.spec.whatwg.org/) | parser, event loop, browsing contexts and platform behavior |
| [DOM](https://dom.spec.whatwg.org/) | node model and events |
| [Encoding](https://encoding.spec.whatwg.org/) | character encoding |
| [Fetch](https://fetch.spec.whatwg.org/) and [URL](https://url.spec.whatwg.org/) | resource loading, network policies and URL processing |
| [Web IDL](https://webidl.spec.whatwg.org/) | JS bindings |
| [CSS current specifications](https://www.w3.org/Style/CSS/current-work) | CSS cascade, layout and paint |
| [ECMAScript](https://tc39.es/ecma262/) | JavaScript semantics |
| [ECMA-402](https://tc39.es/ecma402/) | Intl |
| [WebAssembly](https://webassembly.github.io/spec/) | Wasm semantics |
| [Web Platform Tests](https://github.com/web-platform-tests/wpt) | shared conformance suites |
| [Test262](https://github.com/tc39/test262) | ECMAScript conformance |
| [WPT results](https://wpt.fyi/) | comparison and test context |
| [WebDriver](https://www.w3.org/TR/webdriver/) | automation protocol |
| [WebDriver BiDi](https://w3c.github.io/webdriver-bidi/) | bidirectional automation |
| [Chromium third-party policy](https://chromium.googlesource.com/chromium/src/+/main/docs/adding_to_third_party.md) | dependency review inspiration |

No Chromium source has been translated or compiled in this starter. References are not a claim that all behavior or all official specs have been audited. Continue research per milestone; standards are authoritative for interoperable features, observed Chromium behavior is a baseline rather than a license to violate standards.
