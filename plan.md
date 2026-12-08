# Aeris: independent Chromium-class browser in Rust

**Specification:** 0.1 | **Date:** 2026-12-08 | **Status:** implementation program, not shipped software

## 1. Mandate and definition of a port

Build an independently implemented, standards-conforming browser engine and complete browser product. Chromium provides a detailed architectural and behavioral reference, not an embedded dependency. The long-term objective is Chromium-class compatibility, security, accessibility and performance across Windows, macOS and Linux, with Android and other targets evaluated separately. "Perfect port" means demonstrable behavior on a declared standards and workflows matrix, not literal byte-for-byte parity or perpetual compatibility with a moving upstream. Chrome-branded proprietary services, Widevine, Google accounts and Chrome-specific API behaviors are separate integration/licensing questions.

**Nonnegotiables:** Rust-owned HTML/DOM/style/layout/rendering orchestration, JavaScript VM and GC, web platform bindings, browser shell, networking policy, resource governor, process management and security boundaries. No CEF, Chromium, Blink, V8, Gecko, Servo, WebKit, system WebView, or third-party complete JS engine in shipped runtime. Rust does not mean no OS APIs: platform graphics, font, TLS and cryptographic backends and tightly reviewed FFI are permissible. Use mature audited low-level libraries instead of inventing crypto or codecs. Reusing parser or graphics primitives is allowed after review; a literal zero-dependency rewrite would increase security and maintenance risk without serving the stated purpose. Internal browser pages must be native UI or privileged, separately isolated local content, never remote privileged pages. No closed-source dependency for core browser functionality. Native binary packages must be downloadable without a paid account. No cloud service required for everyday browsing.

The source accompanying this document is a narrow, uncompiled offline prototype. The plan specifies how to evolve it. Its parser and layout are intentionally disposable; do not extrapolate compliance from the fixture. Do not ship prototype as a browser for real websites.

## 2. Research and compatibility policy

Use the source map and standards in `docs/references.md`. Establish a reproducible research ledger: upstream repository, exact commit, date, relevant files, behavior demonstrated, implementation proposal, license implications and tests. Pin Chromium and reference browser versions at each benchmark release. Record distinctions between web standards and Chromium-specific behavior. Inspect source and docs; derive interfaces and invariants rather than translating individual functions mechanically. Do not import upstream code silently. When a licensed component is reused, record its origin, notices, transitive license compatibility, security maintenance owner and revision. No Chrome trademarks or proprietary assets. Conduct name and license review before publishing. Public work should carry explicit project license (suggest dual MIT/Apache-2.0, subject to owner decision), SPDX manifests and notices. Avoid shipping copyrighted fonts or codec distributions without authorization.

### Reference architecture mapping

| Chromium area | Aeris implementation | Required outcome |
|---|---|---|
| //chrome, //components | browser-core, browser-ui, profiles | full browser product, settings, navigation, persistence |
| //content | embedder, supervisor, renderer | isolated frames, lifecycle, brokered browser services |
| //mojo | ipc, protocol-schema | typed, bounded, authenticated local capabilities |
| //third_party/blink/renderer/core/html | html, dom, events | standards tree construction, DOM APIs, events |
| //third_party/blink/renderer/core/css | css, style | cascade, selectors, invalidation, computed values |
| Blink layout and paint | layout, paint, text | layout, accessibility geometry, display lists |
| //cc, //components/viz, //gpu | compositor, raster, gpu-service | scrolling, compositing, GPU isolation |
| //v8 | js-parser, js-bytecode, js-vm, js-gc, js-jit | ECMAScript, GC, optional tiered compilation |
| //net, //services/network | net, network-service | HTTP, TLS, fetch and credential policies |
| //storage, //content/browser | storage, navigation, permissions | origin-scoped persistence and browsing |
| //sandbox | sandbox-platform, broker | kernel-enforced least privilege, fail closed |
| //media | media-service | isolated decode, playback and capture |
| //extensions | extensions-runtime | reviewed extension model and compatibility subset |
| //base, memory-infra | base, telemetry, memory-governor | accounting, traces and safe reclamation |
| //third_party/blink/web_tests, WPT | test harness, conformance matrix | reproducible tests; no fake passing |

The architecture is inspired by Chromium's separation of browser, renderer, network and GPU responsibilities, RenderingNG stages, and V8's bytecode/GC model. Do not mechanically reproduce all legacy design choices. Servo's Rust ownership model and DOM/GC integration are research references, but Servo uses SpiderMonkey and does not satisfy the independent VM requirement. Boa/Nova can provide public comparison baselines, not runtime shortcuts.

## 3. System architecture

```mermaid
flowchart TD
  UI[Native browser UI] --> B[Browser coordinator / trusted policy]
  B --> P[Profile + navigation + capability broker]
  B --> M[Resource governor]
  B --> I[Typed bounded IPC]
  I --> R1[Sandboxed renderer site A]
  I --> R2[Sandboxed renderer site B]
  I --> N[Restricted network service]
  I --> G[Restricted GPU/compositor service]
  I --> S[Partitioned storage service]
  I --> U[Utility / image / media decoding]
  R1 --> G
  R2 --> G
  M --> B
```

Browser coordinator owns privileged navigation commits, top-level UI, permissions, process identity, site assignment, storage partition keys and lifecycle. Renderers must be treated as compromised by design. They own document and script state, never arbitrary disk or sockets. Network service implements brokered requests; only browser-authorized origins/partitions are accepted. GPU service accepts validated display lists, resources and synchronization handles with bounded quotas. Storage and utility services isolate complex inputs and authority. Process crash must not terminate other tabs or silently lose committed profile records. Platform process launching and OS sandbox setup precede parsing untrusted input; no fallback to unsandboxed remote pages. Development offline mode is a separate explicit binary/profile.

### Concurrency and ownership

Each document agent owns DOM mutations, event dispatch and JS realm scheduling. Immutable style/layout snapshots may go to workers; a generation number invalidates stale results. Avoid holding locks during IPC, callbacks, JS or rendering. Cross-origin subframe composition is via authorized surfaces, never direct foreign DOM access. Frame IDs, document epochs, navigation tokens, resource IDs, partition IDs and process identities are strongly typed; stale document references are rejected. Every queue and shared buffer has a capacity, cancellation mechanism and backpressure; separate control and bulk data lanes. Shared memory is read-only or ownership-transferred where feasible, with checked offsets, lengths and overflow. Use bounded worker pools, avoid thread-per-tab. UI input and compositor responsiveness must survive slow JS, stalled networking and rendering. Tokio is a candidate for services; DOM and script loops are spec-driven and must not be conflated with generic async runtime scheduling.

## 4. Cargo workspace and dependencies

Grow the initial workspace into these groups; do not create empty crates to inflate progress. Every new crate needs ownership, tests and an executable use case.

```text
aeris/
  apps/aeris-desktop, apps/aeris-headless, apps/aeris-mobile (later)
  crates/base, protocol, ipc, platform, sandbox, supervisor
  crates/browser-core, navigation, permissions, profiles, browser-ui
  crates/html, dom, events, webidl, css, style, layout, text, paint
  crates/compositor, raster, gpu-service, image-service, accessibility
  crates/js-lexer, js-parser, js-bytecode, js-vm, js-gc, js-builtins, js-jit
  crates/wasm-runtime, webapi, workers, timers, fetch, net, network-service
  crates/storage, media-service, extensions, devtools, webdriver
  crates/memory-governor, telemetry, benchmarks, test-runner
  tests/wpt, tests/test262, tests/reftests, tests/security, tests/workflows
  docs/adr, docs/specs, docs/research, packaging, tools/xtask
```

Rust stable with pinned toolchain and lockfiles; MSRV decided from platform and dependency evidence. Rustfmt, Clippy, cargo audit/deny, SBOM, cargo-fuzz, proptest, Miri for supported unsafe-free or unsafe-sensitive tests, loom for selected concurrency invariants. Audit rather than forbid all unsafe across third parties; project-owned unsafe isolated to named modules, documented invariants, focused tests and reviewer approval. Default `#![forbid(unsafe_code)]` in core modules when feasible. Avoid `unwrap` on externally influenced paths; checked arithmetic, allocation limits and explicit errors. Reproducible release builds as far as platform tooling permits. No silent feature degradation.

Candidate dependencies (not approved or version-pinned yet): `winit`/`wgpu`/`vello` or `tiny-skia` for surfaces and raster, `rustybuzz`/`swash`/`fontdb`/Unicode crates for text, `html5ever` and `cssparser` as reference implementations or optional primitive dependencies if strict ownership policy permits, `url`, `rustls`, `hyper`, `quinn`, compression/image crates, `serde`, `postcard`, SQLite via `rusqlite`, `tracing`, `sysinfo`, OS-specific bindings. Assess current API, maintenance, binary overhead, fuzzing history, unsafe surface and license; pin actual versions after spike. No hand-written cryptography/TLS. Taffy may be evaluated as a flex/grid primitive but cannot stand in for complete CSS layout. Own JS engine; research compiler backends such as Cranelift only after interpreter correctness. A WASM execution library may be considered a low-level primitive if it passes the independent-engine decision record; own WASM integration and host policies regardless.

## 5. Rendering engine specifications

### 5.1 HTML, encoding, DOM and Web IDL

Implement incremental bytes-to-characters decoding with encoding sniffing, streaming HTML tokenizer states and tree construction insertion modes, foreign content, foster parenting, formatting adoption, templates, quirks modes, entities and malformed input recovery per WHATWG. Keep byte source offsets for diagnostics without retaining full buffers unnecessarily. Network chunks and parser-blocking script coordination must preserve ordering; bound token size and recursion. Support XML/SVG/MathML according to separate specs, never apply HTML parsing blindly. Separate parser from DOM ownership; typed generational IDs and compact node arena; reject stale IDs. DOM mutation increments document epoch; maintain attributes, namespaces, document order, tree scopes, shadow roots, custom elements, node adoption and mutation observers. Implement live lists, ranges, selections and events with correct observable behavior and lifetimes. Generate Rust bindings from Web IDL; implement overload resolution, conversions, exceptions, iterable, brand checks, wrappers and realm-specific prototype identities. DOM/JS cross-heap references must participate in GC; no weak-only shortcuts causing premature collection, no leaking strong cycles. Design test hooks to inspect reachability without exposing privileged memory to web content.

### 5.2 CSS style system

Build token/value/property representations, CSSOM, selectors, specificity, cascade origin/layers/importance, inheritance, variables, media queries, supports, container queries, logical properties and style sharing. First establish block/inline and box model; then flex, grid, positioned, floats, fragmentation and writing modes. Keep immutable computed styles interned where equal; use dependency-directed invalidation and dirty subtrees, not global restyle on every change. Rule changes, pseudo state, custom properties and container size can invalidate descendants; implement conservative invalidation before optimization. CSS parsing ignores invalid declarations according to specs. Unit and computed value rounding follow spec; retain unresolved percentages where layout dependent. Validate using WPT CSS tests, reference rendering and differential tests.

### 5.3 Layout, fonts and painting

Build a layout tree distinct from DOM, represent anonymous boxes and fragments. Use fixed-point CSS pixel or well-defined precision with checked bounds; define rounding at raster boundary. Layout algorithm handles constraint propagation, intrinsic sizing, margins, min/max, inline breaking, bidi, shaping, font fallback, vertical text, scroll geometry, overflow and transforms. Implement geometry queries and hit testing consistent with displayed frames. Generate immutable display lists with clips, transforms, effects, text glyph runs, images, borders and stacking order. Damage tracking should update minimal regions when correct; fallback full repaint on unknown invalidation. Font loading respects CORS, origin and font decode limits. Font shaping and accessibility must work for Indic, RTL, combining characters, emoji and zoom. Use visual tests with pinned fonts, avoid distributing fonts without license.

### 5.4 Raster, compositor, GPU and media

First CPU reference rasterizer for deterministic tests, then GPU tiled raster and composition. GPU process validates descriptors, shaders, size limits and synchronization. Avoid privileged driver access from renderer; evaluate software fallback only if security equivalent. Frame submission carries document epoch, surface identity and sequence; compositor rejects stale or unauthorized surfaces. Async scrolling with main-thread reconciliation, high DPI, multi-monitor, vsync scheduling and frame budgets. Implement Canvas 2D, SVG rendering, WebGL and WebGPU only after origin-clean rules and GPU sandbox are in place. Media service decodes untrusted images/audio/video with explicit dimension, allocation, duration and queue limits; implement playback controls, A/V synchronization, audio focus and capture permissions. Handle supported codecs and patent/DRM separately. Never promise Netflix or other DRM workflows without licensing and validation. Cross-process accessibility tree, platform UI Automation/AX/AT-SPI and assistive technology navigation must be part of release gates.

## 6. Independent JavaScript engine specifications

The VM is a major standalone project. Implement ECMAScript semantics before aggressive optimization. Lexer handles Unicode identifiers, escapes, numeric forms, template literals, regex ambiguity and ASI; parser uses Pratt/recursive descent as appropriate with explicit limits and correct early errors. Scope resolver covers lexical declarations, closures, TDZ, strict mode and module linking. Use a typed register or stack bytecode with validated jump targets, stack effects, constants and exception tables. Interpreter supports primitive values, objects/prototypes, descriptors, functions, arrays, iterators, generators, promises, async, modules, classes, symbols, BigInt, typed arrays, proxies, Reflect, regex, Date and Intl through verified libraries as required. Implement realm/intrinsic separation and host object security. ECMAScript String is UTF-16 code units, not Rust UTF-8 strings; design explicit representation for lone surrogates. Use checked handle indirection rather than unsafe raw pointers. Do not claim conformance from executing simple arithmetic.

Heap: begin with precise nonmoving mark/sweep, allocation metadata, explicit root handles, tracing and weak reference/finalizer semantics. Trace DOM/native wrappers across boundary. Prove root lifetime and write barrier invariants before adopting generational GC; consider compacting later if pinning and host integration permit. Per-realm accounting, retained-size diagnostics, external memory accounting, bounded heap requests, incremental GC and scheduling around latency. Never collect reachable objects or change JS observable semantics to save RAM. OOM behavior is explicit, document recoverability is limited; no untrusted page can crash the browser process. GC pauses and retained heap graph are measured, not guessed. Avoid serializing arbitrary JS heaps as hibernation until integrity, privacy, cross-version compatibility and semantic correctness are demonstrated; initial hibernation is reload with bounded metadata only.

Execution scheduler: browser task sources, microtask checkpoints, timers, workers, module fetching, event order, cancellation and navigation epochs follow HTML/ECMAScript. Run script off browser UI process, limit execution and watchdog time, allow user stop unresponsive script. Add WebAssembly validation, traps, memory bounds, fuel/interrupts and host ABI after core JS; JIT tiers only after interpreter conformance, bytecode verification, fuzzing and sandbox review. JIT needs W^X, hardened executable memory handling, register/stack maps, safepoints, deoptimization and platform code-signing entitlements. Interpreter-only mode remains supported. Differential tests compare against at least two established runtimes where relevant; pin test262 revision, publish counts of pass/fail/skip/timeout and feature denominators. Test262 passing alone does not validate DOM, Fetch or browser integration.

## 7. Network, navigation and storage

Network broker owns sockets, DNS resolution, proxy configuration, HTTP/1.1 and HTTP/2; HTTP/3 later via audited implementation. TLS via verified library and trust store integration; honor certificate errors, never disable validation. Implement URL parsing, redirect rules, referrer, cookies including SameSite and secure/httpOnly, cache semantics and partitioning, Fetch, CORS, preflight, credentials, mixed content, HSTS, CSP, SRI, CORP/COEP/COOP, response MIME policy and cross-origin data protections. Network service must enforce trusted request context and origin identity, never trust renderer-provided origin labels. Resource loading limits redirects, compressed size/ratio, body size, connection concurrency, request deadlines and partition usage. Support streaming, cancellation and backpressure. WebSocket, SSE, service workers and WebTransport phase separately. DNS-over-HTTPS policy and proxy authentication are opt-in and auditable. Handle localhost/private network policy and downloads safely; user selects file destinations and platform quarantine metadata. No automatic execution of downloads.

Navigation: browser owns history, back/forward, redirects, document lifecycle, same-document navigation, origin changes, popups, cross-site commit and process assignment; preserve opener and isolation semantics. Use navigation ID/document epoch, commit authorization, response policy and cancellation. Storage service implements cookies, local/sessionStorage, IndexedDB, CacheStorage, quota and origin partitioning. Transactions and crash consistency; disk schema version, migrations and backups; private mode isolated, ephemeral and wiped after close subject to OS constraints; never promise forensic erasure. Permission store binds permissions to origin, partition, purpose and user gesture where required. OS credential store for saved passwords; disabled by default until audited; never store plaintext secrets in logs or snapshots. Browser data import is opt-in, local, read-only from source. Profile export excludes credentials by default. Sync is post-v1, encrypted and opt-in; local mode works indefinitely.

## 8. Security architecture and release gates

Threat model: arbitrary hostile HTML/JS, compromised renderer, malformed media, hostile extensions, cross-origin data theft, compromised local IPC client, malicious downloads, update tampering, GPU driver attack surface, side channels, DoS and privacy leaks. Rust mitigates classes of memory errors, not policy violations, logic bugs, unsafe libraries or kernel attacks. Privilege map is documented for every service. Untrusted content cannot access unrestricted filesystem, credentials, network sockets, raw devices or privileged browser APIs. IPC schema validates type, length, identity, document lifetime, origin, capability and quota. Peer process authenticated via OS channel/handles; unforgeable broker-issued capabilities; revoke on navigation, close or crash. Reject unknown/invalid messages safely and rate-limit. No privileged renderer-controlled paths or command execution.

Linux sandbox evaluate namespaces, seccomp-BPF, no-new-privileges, brokered file handles. Windows evaluate restricted tokens, AppContainer/LPAC, job objects, mitigations and broker policy. macOS use supported sandbox/entitlements and code-signing model; verify deployment constraints. Platform spikes with adversarial process tests are mandatory; do not advertise equivalent isolation until evidence exists. Enforce site/origin principals including cross-origin iframes and workers, isolation groups, inherited/opaque origins, credential partitioning and process reuse rules. Never weaken isolation to satisfy memory target. GPU/media and extension processes have separate capabilities. Sandbox tests verify blocked file access, socket creation, process spawning, privilege changes, inherited handles and cross-site storage; independent audit required before stable release. Fuzz decoders, parser, IPC, JS VM, bytecode, storage and network boundaries. Sanitizers/coverage where available, crash triage, security reporting address, severity policy and embargo handling. Signed update manifests and artifacts, monotonic version/rollback protection, key rotation/revocation, recovery and reproducible build records. No automatic update until signature validation and rollback behavior tested. Never claim browser is secure simply because Rust compiles it.

**Online gate:** public Internet navigation disabled by default until kernel sandbox, trusted origin and process assignment, TLS, network policy, resource bounds, download rules, UI origin display, permissions, crash isolation and adversarial tests are demonstrated per OS. Early developers use isolated local fixtures only. The online alpha is explicitly experimental and cannot claim daily-driver safety; stable additionally requires independent security review and operational patch process. Maintain emergency update capability; target critical fixes within 24–72 hours of validated issue depending on complexity, never claim guaranteed SLA without staff.

## 9. Memory-first design: the central product differentiator

Memory must be budgeted per category, process, document and origin where attribution is possible. Track private resident memory and platform-specific physical footprint, commit/virtual size separately, proportional shared accounting where supported, JS live/allocated heap, DOM node count, retained documents, decoded images, GPU textures, disk cache, allocator fragmentation, IPC buffers and workers. Do not sum shared RSS and call it physical consumption. Include GPU memory separately and report unknowns. On Windows measure private working set and commit; Linux PSS/private pages via smaps_rollup where permitted; macOS physical footprint via supported task accounting. Cross-OS numbers are not directly comparable. Use allocator and subsystem counters with sampled snapshots; avoid collecting page contents or sensitive URLs. Monitor trend and sustained growth, not single noisy samples. Account for background time and memory pressure events, and attribute shared caches proportionally or explicitly leave unassigned.

### 9.1 Memory domains

- **Pinned:** live JS objects, active DOM, essential network buffers, security structures, unsaved data. Cannot be discarded without a defined application lifecycle action.
- **Reconstructible:** layout fragments, style caches, display lists, decoded media, inactive glyphs. Recompute on demand with latency budget.
- **Evictable:** disk-backed resources, duplicate cached assets, inactive raster tiles, speculative prefetch. Evict by weighted LRU, cost and pressure.
- **Persistent:** encrypted or access-controlled profile metadata, session journal, history and explicitly stored site data. Persistence is not a RAM cache and obeys privacy rules.

Design compact DOM storage with arena and generational handles; intern repeated names and immutable styles; release detached trees when no JS references remain; incremental layout, bounded image decode and texture pools; bounded storage/page cache; minimize duplicate resources only within safe partition; no cross-origin deduplication that creates timing or privacy channels. GC tunes growth factor under pressure rather than forcing full collection on every sample. Reduce unnecessary buffering and avoid unbounded histories. Instrument hot allocations before optimizing allocator choices. Shared mutable browser state must not be used to bypass process isolation.

### 9.2 Resource governor state machine

`Active → Warm → Frozen → Hibernated → Archived`; transitions are revocable and observable. Foreground, audio/video calls, capture, downloads, permission prompts, unsaved forms, active user input, pinned exemptions and ambiguous state are protected. Unknown eligibility means no automatic destructive action. Freeze can stop CPU work while retaining memory, not guarantee memory release. Hibernation destroys renderer and restores only durable navigation/session metadata: URL, history subset, scroll position if applicable. Never promise arbitrary JS, unsaved text, form data or upload state recovery. Store session metadata encrypted where appropriate and omit credentials; no page heap snapshots in initial version. Allow per-origin policy, global soft budget, pressure status, per-tab exclusions, explicit reload and intervention history. Soft budget may be exceeded when active workload requires it. Hard limits are for bounded internal resources and controlled tests, not an advertised whole-browser guaranteed cap. Do not force active renderer restart by default.

```text
sample → smooth trend → pressure level (normal/moderate/high/critical)
  → evict reconstructible cache within latency budget
  → trim inactive raster/decoded image caches
  → request cooperative GC when beneficial
  → freeze eligible background documents
  → hibernate eligible background documents
  → notify user of foreground growth, offer explicit safe reload
  → if true OOM, contain process and provide recovery UI
```

Use hysteresis and cooldown to prevent thrashing. Policy is deterministic for recorded inputs; test simulated time and event sequences. Measure memory reclaimed, resume p50/p95, cache miss overhead, CPU and energy cost. Adaptive policy can use simple historical heuristics first; no AI model is required. Long active ChatGPT-like workloads are measured with a locally generated message stream, retained objects and DOM churn; real-site tests require permission and separately documented account/workflow. An application retaining live reachable data cannot be arbitrarily shrunk without behavior change. Optimize overhead and reclaimable state, or offer user-controlled reload; report retained heap causes honestly.

### 9.3 Governor API contract

`ResourceSample { monotonic_ms, process_id, document_epoch?, private_bytes?, resident_bytes?, shared_bytes?, js_live_bytes?, gpu_bytes?, confidence }`; `PressureState { level, source, sampled_at }`; `TabEligibility { reasons[], protected, last_interaction, media_active, pending_download, unknown_state }`; `PolicyDecision { id, action, target, expected_reclaim_range?, reason, requires_consent, expires_at }`; `InterventionResult { id, status, observed_delta?, latency_ms, restore_outcome? }`. Missing fields are optional, never silently zero. Read-only dashboards consume these records. Every destructive decision is validated again against current document epoch and protection flags before execution. Store bounded metadata in local journal; do not log full URLs by default.

## 10. Product and interaction design specifications

### 10.1 Identity and layout

Working name Aeris, subject to availability. Native, restrained visual language; productivity browser, not a gaming theme. Default horizontal tabs for familiar migration, optional vertical tabs with workspace grouping. Desktop layout: title/drag region, tab strip (32–40 logical px), toolbar (44–48 px), address field (min 240 px responsive), page surface and optional resizable sidebar (240–360 px). No overlay ads. Native light/dark/system theme, contrast and reduced-motion preference. Use platform-native fonts (Segoe UI, system UI, equivalent Linux fallback), no bundled unlicensed fonts. UI token baseline: 4 px spacing, radii 6/8 px, text 13–14 px, headings 16–20 px; colors light bg #F7F8FA, surface #FFFFFF, text #17212B, accent #176C65; dark bg #14181D, surface #1D242B, text #E5EBF1, accent #78D5BF. Verify WCAG contrast and focus, adjust semantic colors on each theme. Never rely on color only. Use native platform window controls and accessibility roles. Animation <= 160 ms for small transitions, optional, no heavy blur on low-resource hardware. Raster cache and UI footprint are part of browser budget.

### 10.2 Essential browser flows

- First run: local profile, privacy choices, optional import, no mandatory account; clear experimental warning until stable.
- Omnibox: URL vs search resolution, origin emphasis, punycode/spoofing handling, safe suggestions; do not leak typed data to search provider without configured preference. Certificate and connection status UI cannot be spoofed by page content. Permission prompts explicitly display requesting origin and purpose.
- Tabs: create/close/duplicate, reorder, pin, mute, keyboard switch, restore closed; crash card with reload, visible suspended state, group/workspace persistence. Protected unsaved state gets explicit confirmation when known.
- Navigation: back/forward, reload/stop, context menus, zoom, find, history, bookmarks, downloads, file picker, print/PDF eventually. Clipboard and drag/drop require correct permission and gesture handling.
- Memory panel: process and tab estimates, physical vs committed memory, live JS vs reclaimable caches when supported, timeline and pressure status, exclusions, soft budget, action explanation and manual hibernate/reload. Show unknown attribution; avoid false precision. Controls must work and settings persist. Never imply live heap can always be reclaimed.
- Settings: privacy/security, site permissions, appearance, search, performance, profile/data export, accessibility, update status, version/license/credits. Reset settings and clear site data are explicit and scoped.
- Error pages: network/certificate failures, unsupported web features, renderer crash, memory pressure and unavailable sandbox. Distinguish page error from browser error; no override for unsafe conditions in public release.

Keyboard: Ctrl/Cmd+L, T, W, Shift+T, R, F, D; tab cycling, escape, native text editing, high contrast, accessible tooltips and screen-reader announcements. Platform-reserved shortcuts follow OS. Test keyboard-only, zoom 200%, IME, Indic text, RTL, screen readers and high-DPI. Browser UI never executes remote HTML with privilege. Devtools and resource panel isolated from inspected page. No application telemetry by default; diagnostic export explicit and redacted.

## 11. Developer tooling and extensions

Expose a stable embedder API: engine construction, navigation, surface lifecycle, input dispatch, viewport, permission delegation and events; Rust API first, versioned C ABI only if needed, no raw privileged pointers across boundary. Headless uses identical engine, process policy and rendering path; screenshot and PDF must accurately reflect supported features. WebDriver implementation follows W3C protocol; support BiDi incrementally; remote automation disabled by default, local authenticated channels, ephemeral profiles. No unauthenticated debugging port. Devtools: console, DOM inspector, computed style, network timings, source debugger, heap profiler, performance timeline, accessible tree. Debugger protocol inspired by CDP but no unsupported compatibility claims. Extensions: own least-privilege runtime with declared permissions, isolated worlds, review and signing strategy; Manifest V3 compatibility scoped through a public API matrix. Chrome Web Store access and proprietary extension services are not assumed. Implement ad/content filtering only as opt-in policy with transparent rules and compatibility testing. Password manager, passkeys/WebAuthn, autofill and payments require separate security design; do not rush these into early builds.

## 12. Test, compatibility and benchmark strategy

### 12.1 Test hierarchy

Unit tests for tokenizers, DOM mutations, selectors, style calculations, layout, JS semantics, bytecode and serialization. Property tests for no panics on malformed inputs, bounded allocations, parser progress, origin comparisons, lifecycle idempotency, IPC rejection, GC invariants. Fuzz HTML/CSS/URL/JS/regex/bytecode/image/font/IPC inputs and triage corpus; maintain deterministic regression cases. Integration fixtures: local HTTPS server, redirects, cookies, CORS, iframe isolation, workers, navigation races, forms, download and crash recovery. Rendering reference tests compare screenshots with documented tolerances, pinned fonts and device scale. Avoid pixel equality across OS when rendering differences are expected. WPT runner integrates upstream harness, records skipped tests with reason; Test262 runner respects strict/sloppy/module/negative/async semantics and feature flags. Use pinned commits and expected-failure files reviewed in PRs. Do not modify tests to pass implementation. Run differential tests against pinned Chromium and another engine; standards adjudicate discrepancies. Publish denominator, pass/fail/skip/timeout, per-feature coverage, platform matrix and raw evidence. Web compatibility is a moving target, so track regression deltas, not a single headline percentage.

### 12.2 Workloads and baseline

Reference desktop configurations: 8 GB and 16 GB Windows laptops (including a Ryzen 7 4800H / RTX 3050 class if available), Linux x86_64 and macOS ARM64. Record exact OS, RAM, CPU, GPU, engine revision, power mode, network, display resolution, settings, extensions, cache state. Fresh profiles and same workload; separately measure default and matching memory policy. Include 5/30/100 tabs, mixed static/news/docs/video, web app with growing conversation, editing app, synthetic retained/detached JS graphs, iframe-heavy site, streaming media, idle overnight, repeated navigation and low-memory pressure. Use local deterministic fixtures first; real site samples separately. At least 5 independent runs, randomized order where practical, median/p95 and dispersion. Cold/warm start measured separately, compare behavior and throughput, not idle memory alone. Use system memory measurement plus internal telemetry; record total process family, shared attribution, GPU, private resident/commit. Record responsiveness (input delay, frame time, tab resume, long tasks), CPU/energy, network bytes and data loss. Store scripts, raw JSON/CSV, revision, logs and plots. No benchmark claims without reproduction instructions.

### 12.3 Engineering targets, not achieved results

For a compatible workload: 20–35% lower median attributable memory on 30-tab mix than pinned Chromium default with comparable functionality; 15–25% reduction in reclaimable memory for a sustained active workload where identified; no increased memory use hidden in GPU or disk paging. On 16 GB reference machine, idle supervisor CPU <1% averaged over 60 s, warm tab switching p95 <150 ms, foreground input latency p95 <= comparable Chromium + 20%, no automatic foreground interruption. Hibernation p95 resume under 2 s for local fixture and comparable network conditions separately; no unexpected data loss in defined suite. No security degradation, dropped functionality or unreported skip to meet targets. Full active live heap cannot always fit target. Revise targets only through ADR with data. Publish failures transparently.

## 13. Implementation milestones and exit criteria

Milestones are dependency-ordered, not calendar promises. Teams may parallelize isolated subsystems after contracts stabilize. The initial prototype is before M0 validation. A limited prototype may be achievable in months; broadly compatible and independently secured browser/JS engine is a multi-year effort and requires ongoing maintenance, experienced contributors and security review. Do not set an arbitrary date for Chromium parity.

| Stage | Deliverables | Acceptance gate |
|---|---|---|
| M0: foundation | Compile supplied source, document limitations, lock dependencies, baseline design, research ledger, risk register | All core tests actually run; local fixture renders CLI and desktop on each claimed platform; CI logs, no internet browsing |
| M1: HTML/DOM | HTML tokenizer/tree builder, arena, encoding, DOM snapshot, headless CLI | selected upstream HTML tree tests and malformed-input corpus; deterministic output, parser limits |
| M2: CSS and layout | CSS cascade, block/inline, text shaping, paint/display lists, CPU raster | selected WPT/reftests with exact denominator, native desktop rendering of fixtures, no external engine |
| M3: JS core | parser/bytecode/interpreter/GC, standalone CLI, Test262 harness | declared ES subset, no skipped failures hidden, GC correctness and resource limits; no browser JS yet |
| M4: browser processes | supervisor, protocol, broker, sandbox spikes, GPU/utility separation | blocked filesystem/network/process tests per OS; crash isolation; bounded IPC; no online mode if fail |
| M5: web bindings | WebIDL, DOM/JS integration, event loop, promises, modules, navigation and input | selected DOM/HTML/WPT tests, GC cross-heap reachability, stale epoch and event ordering tests |
| M6: network/security | TLS, HTTP, Fetch, cookies, origin rules, CSP, isolation, partitioned storage | online gate in section 8; local adversarial fixtures; explicit no unsupported platform claims |
| M7: desktop alpha | tabs, address bar, profiles, permissions, settings, downloads, history, bookmarks, recovery | actual signed or clearly experimental platform artifacts; local and authorized site tests, accessibility baseline |
| M8: modern layout/platform | flex/grid, complex CSS, SVG, canvas, storage, workers, WebSocket/SSE, media basics | compatibility matrix grows per feature; regression guard, security tests for each API |
| M9: resource governor | category accounting, cache limits, lifecycle, pressure policies, diagnostics, reproducible benchmarks | compare with baseline; no lost protected state; quantify tradeoffs; targets not claimed unless met |
| M10: JS completion and advanced web | modules, advanced builtins, Intl, Wasm, optional JIT, WebGL/WebGPU, richer media, service workers | pinned Test262/WPT suite, browser workflow coverage, JIT/GPU security review; no false parity |
| M11: beta product | accessibility, devtools, WebDriver, scoped extensions, import/export, update infrastructure | compatibility across prioritized workflows, external security review, signed installers and update recovery |
| M12: stable candidate | security fixes process, performance regressions, broad compatibility, product polish | independent audit, tested OS releases, no known critical vulnerabilities, public limitations and reproducible results |
| M13: expansion | Android, additional OS/architectures, selected extension and sync capabilities | per-platform architecture and policy review; no desktop parity claims extrapolated to mobile |

For every milestone create `docs/specs/Mxx.md` with user stories, requirements, interfaces, security invariants, dependencies, tests, acceptance command and artifact evidence. Issue IDs and ADRs connect work to acceptance criteria. Do not generate entire architecture in one coding-agent pass: small reviewable vertical slices; compile after each change. Every change includes negative tests when meaningful. No blank stubs masquerading as functioning subsystems. Keep `docs/implementation-status.md` updated. Define release gate owners, not just checklist items. A feature is done only if end-to-end behavior, error path, security impact and documentation are validated.

## 14. Delivery and release engineering

Desktop targets: Windows x86_64 and ARM64 where tested, macOS ARM64 and x86_64 where supported, Linux x86_64 and aarch64 subject to CI. First release support only verified platforms. Use native Windows MSI/MSIX or signed EXE, macOS signed/notarized .app/.dmg, Linux AppImage or tarball plus distro packages, depending on sandbox compatibility. Installer installs user-local by default where appropriate; uninstall doesn't delete profiles without consent. Build sandbox subprocesses with platform permissions and validate post-install behavior. Windows and macOS code signing/notarization generally need external accounts/certificates; Linux signing and open distribution can start locally. No paid cloud dependency required to build; signing may require money. CI pipeline: format/lint, workspace tests, integration, pinned conformance subset, SBOM/license audit, fuzz regression, per-platform build/smoke, installer install/uninstall, signature and update tests, artifact hash and provenance. Nightly broader WPT/Test262/fuzz benchmarks with budgeted resources. Security issue response workflow and signed emergency release process. Never publish unsigned development binaries as stable. GitHub releases or equivalent with SHA-256 checksums, signed metadata, version and compatibility table. Android requires app sandbox and platform packaging; iOS independent engine distribution depends on platform rules and eligibility and is explicitly deferred. No claim of support everywhere Chromium runs until validated.

## 15. Research priorities, risk register and staffing

| Risk | Mitigation / decision gate |
|---|---|
| Chromium-scale scope | staged feature matrices and independent release tiers; never equate demo with parity |
| Own JS VM takes years | isolated standalone program with Test262; recruit VM expertise; no replacement engine shortcut |
| HTML/CSS interop | upstream WPT, reference render tests and incremental feature gates |
| Unsafe FFI / OS sandbox | small audited modules, adversarial tests, external review; fail closed |
| Memory savings conflict with correctness | separate live/reclaimable bytes, protect active state and quantify tradeoffs |
| Web app APIs missing | prioritize measured common workflows; publish unsupported features |
| GPU driver differences | isolate GPU service, validated software fallback, cross-platform tests |
| Security update capacity | maintain dedicated ownership and emergency patch path before public stable release |
| DRM, extensions and proprietary services | separate legal and technical evaluation, disclose compatibility gaps |
| Name/license/distribution | review ownership and marks, dependency audit, signing budget |

Research experiments before scaling: browser process sandbox on all desktop targets; HTML parsing correctness and memory profile; DOM/VM tracing ownership model with weak references; display list ABI and cross-process surfaces; CPU vs GPU raster; origin-bound IPC; comparable memory measurement; safe active-session reclamation; JS interpreter latency and conformance; packaging with sandbox intact. Publish result even when it contradicts plan. Suggested contributor domains: browser architecture/security, rendering and layout, JS/GC/JIT, network/storage, graphics/media, product UI/accessibility, test/release engineering. A solo developer can start several foundational components and demos; do not expect one person or one coding agent to deliver and maintain complete Chromium parity.

## 16. Immediate execution instructions

1. Put this bundle in a new repository. Read README, AGENTS and references. Set project license only with owner approval. Do not reuse another project's engine.
2. Install Rust stable on development machines, run `cargo test --workspace`, CLI fixture render and native desktop build. Fix compile issues with actual logs. Pin successful dependency versions; record platform libraries. Run CI from repository. Add M0 evidence and tests for malformed input; replace the prototype parser before online work.
3. Create ADRs for engine independence, DOM ownership, IPC protocol, sandbox targets, graphics API, JS VM representation, profile/storage and memory accounting. Each ADR includes alternatives and falsification experiment. Establish upstream source revision and WPT/Test262 pins.
4. Implement M1 vertical slices; build standards tokenizer and tree construction with upstream fixtures. Keep offline. Extend CLI with DOM snapshot and screenshot commands. No browser network access before M6 gate. Add crates only when implemented.
5. In parallel only after explicit interfaces: JS standalone M3, rendering M2 and sandbox M4 research. Bring them together at M5. Avoid monolithic code generation. Every milestone runs and records tests. Make failures visible.

**Agent prompt:** Treat `plan.md` as the program specification, `AGENTS.md` as operating rules and `docs/implementation-status.md` as the factual status. Start with M0 and compile what exists. Research official upstream references and pin revisions. Implement the next verifiable vertical slice, not speculative stubs. Validate before claiming done. Preserve all security gates; no Chromium/CEF/WebView/Servo/V8/third-party full JS engine in shipped runtime. Keep source, tests, docs and benchmarks in sync. Continue dependency-ordered milestones as resources permit, recording exact unsupported capabilities. Never represent a local prototype as a production browser. No paid infrastructure assumed; report unavoidable platform signing costs separately.
