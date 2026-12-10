# Aeris 2.0 | Product refinement, production qualification and launch

**Revision:** PDR / execution specification v2.0 · 2026-12-09
**Scope:** Existing independent Rust browser, Windows and Linux, first-party marketing website in the same repository.
**Status:** proposed requirements; no current checkout or executable was supplied for this revision. Owner reports the core is nearly ready. Treat that as a starting hypothesis, not verified readiness.
**Precedence:** This supersedes the previous Aeris plan's implementation ordering for this release, while preserving its engine independence, standards and security requirements. It does not supersede AGENTS.md safety constraints or erase completed work. It is unrelated to Niki Agent.

## 0. Operator instructions and budget

Work in the existing Aeris checkout. Do not initialize another repository or replace the engine. Identify the current branch, HEAD, dirty worktree, existing plan, AGENTS.md, workspace, tests, packaging, site and any incomplete work before editing. Preserve user changes and existing APIs when possible. Never reset, clean or overwrite unrelated files. Review actual code and tests, not just docs. Resume from the first unproven gate. Use the highest reasoning effort available in Codex (selected by the operator; do not assume a particular flag is supported). Use bounded parallel worktrees only if authorized and merge through review. Run targeted checks continuously, full checks at gates. Do not spend the turn writing another roadmap instead of implementing.

Allocation target for engineering effort: **85% native product, engine, safety, performance, installers and QA; 15% website.** This is a work-budget guideline, not a measured time promise. Treat blockers in platform security, web compatibility and data integrity as higher priority than cosmetic polishing. Website work may proceed independently only once product interfaces and release manifest are stable enough to consume; the site must not block native builds. If constrained, defer visual extras, animations, secondary pages and unsupported platforms before cutting product safety. Keep website in the same Git repository, not the browser runtime.

### 0.1 Authority and evidence

- `plan.md`: requirements and release gates. Existing v1 and ADRs: preserve as historical context when available. Archive rather than destroy if replacing root plan.
- `AGENTS.md`: contributor operating rules. `docs/implementation-status.md`: factual feature and OS readiness. `docs/v2/evidence/`: run records and issue IDs, not secrets or browser profiles.
- Status values: UNKNOWN, MISSING, PARTIAL, IMPLEMENTED_UNVERIFIED, PASS, FAIL, BLOCKED, DEFERRED. PASS requires reproducible evidence on the relevant target. A compile-only result is not a GUI test. A Linux pass is not a Windows pass.
- Every requirement ID below has an acceptance check. Generate a machine-readable registry (`docs/v2/requirements.json` or adapt existing equivalent) and trace each to a command/test and result. Keep placeholders out of product claims. Explicitly record manual verification tasks separately.
- Deliver vertical slices. No empty crates, fake widgets, disabled security controls, blanket ignores, unconditional pass paths, or hardcoded benchmark results. No destructive repo actions, publishing, credential requests or paid infrastructure without owner authorization.

## 1. Product definition and boundaries

Aeris is an independent native Rust browser designed for sustained browsing with predictable memory use and transparent controls. Chrome/Chromium is the behavioral and engineering benchmark, not a runtime dependency. The core differentiator is resource efficiency without degrading correctness, losing user state or breaking origin security. V2 is about turning the existing implementation into a usable, trustworthy downloadable product, not a new proof of concept.

Primary platforms: Linux x86_64 (native development and daily dogfooding), Windows x86_64 (native distribution and real install). Test Windows 11 on supported versions; Windows 10 only if explicitly verified and within the chosen support policy. Linux support begins with documented supported distributions, e.g. Ubuntu 24.04 LTS and a second validated distro, on both Wayland and X11 where achievable. WSL is a development environment, not evidence of native Windows functionality. macOS, ARM64, mobile and exotic packaging are later unless already implemented and maintained; never delete working support gratuitously.

Independent-engine policy inherited from v1: Rust owns HTML/DOM/style/layout/rendering orchestration, JS VM/GC, web bindings, shell, networking policy, lifecycle and sandbox. No Chromium/CEF/Blink/V8/Gecko/Servo/WebKit/system WebView or complete external JS engine as a shipped substitute. Audited low-level primitives, platform APIs, codecs and TLS libraries may be used subject to documented licensing and architectural review. No custom cryptography. No mandatory accounts, paid APIs, remote service or telemetry for everyday browsing. No copied Chrome or JetBrains logos, proprietary media or bundled unlicensed fonts.

### 1.1 Release tiers

| Tier | Meaning | Distribution condition |
|---|---|---|
| Development | Offline fixtures and developer experiments | Explicitly labeled; no untrusted online browsing if online security gates fail |
| Preview | Installable, documented subset; platform security gates passed for enabled online use | Known limitations, genuine artifacts, unsigned Windows package clearly marked if applicable; external review still pending |
| Beta | Representative everyday workflows work; recovery, installer, compatibility and security gates pass | Repeatable releases, feedback/security reporting, explicit exclusions |
| Stable | All stable gates met including independent security review and signed distribution/update policy | No open release-blocking defects; ongoing patch capacity |

Never promote a tier simply because the browser opens a page. A usable preview with explicit limitations is an acceptable intermediate deliverable. Full Chromium compatibility is a long-term engineering target. No claim of matching or exceeding Chrome without measured feature/workload-level proof. Google account integration, Widevine/DRM, Chrome Web Store, enterprise policy parity, unrestricted extension compatibility and proprietary codecs remain separate projects. Do not fake any of them.

## 2. Phase V2-0: actual repository audit (blocking)

- [ ] AUD-01 Record HEAD, branch, git status, toolchain, package manager, lockfiles, OS libraries, feature flags, current app entrypoints. Map v1 M0–M13 onto existing implementation; do not restart completed milestones.
- [ ] AUD-02 Build existing desktop/headless apps with documented commands. Run unit, integration, security and applicable WPT/Test262 tests; capture stdout/stderr and exit code. Record exact failures. Detect ignored, skipped and placeholder tests. Audit dependency tree for prohibited engines and hidden fallbacks.
- [ ] AUD-03 Launch native Linux GUI; record clean-profile screenshots, navigation, interaction, crash behavior, tab use and memory. Reproduce defects rather than guessing. Enumerate every currently visible command, menu, setting, link and shortcut; verify end-to-end connection to implementation.
- [ ] AUD-04 Locate Windows cross-build/CI/packaging and check native runtime dependencies, sandbox implementation, profile paths, GPU and installer. Run Windows CI if available. If no native runner or VM, create the job and label native install/manual checks BLOCKED until run.
- [ ] AUD-05 Create inventory of origin/network policies, renderer/utility/GPU separation, privileged UI boundary, secret handling, sandbox and updater. Stop online release when any critical enforcement is absent.
- [ ] AUD-06 Inventory current marketing stack and routes. Record current screenshots at desktop/mobile sizes if runnable. Keep good existing components; identify broken links, accessibility, performance, release data and content gaps. Do not build a second web framework in parallel.
- [ ] AUD-07 Baseline pinned Chrome/Chromium and Aeris versions, same-machine feature/compatibility and resource evidence. Distinguish shell polish from actual engine compatibility.

Outputs: `docs/v2/baseline.md`, `docs/v2/gap-matrix.md`, `docs/v2/requirements.json`, `docs/v2/decision-log.md`. Gap matrix columns: ID, subsystem, existing path, status, defect, reproduction, OS, dependency, severity, verification command, evidence path. Rank P0 security/data loss, install/launch, critical browsing/engine, product interaction; P1 quality/efficiency; P2 extras. Reorder work using observed dependencies rather than speculative scaffolding.

## 3. Architecture invariants and implementation patterns

Retain the real code layout. The names below identify responsibilities, not instructions to create duplicate crates. Existing v1 logical layers: native shell -> trusted browser coordinator -> supervisor/IPC -> isolated renderers, network, storage, GPU, media/utilities -> platform adapters. Document current mapping and create only missing seams needed for an actual vertical slice.

| Boundary | Required ownership | Forbidden |
|---|---|---|
| Browser UI | native chrome, origin/permission indicators, commands, accessibility | remote content drawing trusted origin or granting itself permissions |
| Browser coordinator | navigation commit, process/site assignments, profile policy, capability broker | trusting renderer claims about origin, partition or privilege |
| Renderer | document and JS realm, style/layout, paint instructions | direct host file/network access, arbitrary cross-origin DOM |
| Network/storage | policy-bound requests, TLS, cache/cookie/quota keys, transaction durability | unvalidated renderer context, leakage across origins/private profiles |
| GPU/media | bounded decoding/composition, validated handles, fallback | unbounded allocation or unsafe shared buffers |
| Resource governor | sample and decide interventions, revalidate eligibility | discarding active state, forcing foreground reload or altering JS semantics |
| Release service | immutable artifacts and signed/verified metadata | executing unverified updates or inventing checksums |

- [ ] ARCH-01 Strong IDs for process, profile, partition, navigation, frame, document epoch, surface and capability. Validate origin, authority, bounds, epochs, ownership on every privileged IPC handler. Explicit version negotiation and rejection of malformed/oversized inputs.
- [ ] ARCH-02 Bounded queues/buffers, deadlines, cancellation and backpressure. Separate control from bulk channels; no lock across IPC/await or untrusted JS; no unbounded retries. UI/event loop independent of slow page work. Document resource ceilings and failure behavior.
- [ ] ARCH-03 Rust safety: pin toolchain/lockfiles; `thiserror`-style domain errors and context at binary boundary; avoid panics in external-input paths; checked arithmetic, typed state machines and safe ownership. Minimize unsafe/FFI, SAFETY comments and review. Use fake clock/OS interfaces where useful, no mock-only release claims.
- [ ] ARCH-04 Platform adapter traits for window/input, filesystem locations, sandbox, process lifecycle, graphics, clipboard, accessibility and OS integrations. Shared domain code, narrow `cfg` at adapters; no Linux assumptions in Windows paths. Use native OS APIs for platform functions rather than external browser engines.
- [ ] ARCH-05 State updates are single-owner or transactionally serialized; version and migrate persistent data, maintain recovery journal. Redacted structured diagnostics. Test old profiles; do not silently drop data on errors.
- [ ] ARCH-06 Dependencies vetted for maintenance, license, vulnerabilities, transitive footprint and feature flags; SBOM and NOTICE. Maintain existing working backend; avoid stack swaps for aesthetics. Changes to security policy, VM representation, IPC, updater or data schemas require ADR and explicit security tests.

## 4. Native browser UX contract (P0 unless stated)

### 4.1 Visual system and shell

Aeris should feel like a mature daily driver on both platforms. Keep familiar navigation conventions, distinct Aeris identity, native behavior and restrained styling. Use v1 tokens as starting defaults, unless existing design tokens are proven better: light #F7F8FA/#FFFFFF/#17212B with accent #176C65; dark #14181D/#1D242B/#E5EBF1 with accent #78D5BF. Semantic colors for backgrounds, selection, warning, failure, focus and disabled state. Validate contrast instead of assuming from hex values. 4 px spacing grid, 6–8 px radius, 13–14 logical px text, 16–20 px section titles; tab strip 32–40 px, toolbar 44–48 px, sidebar 240–360 px. Use system fonts and native window conventions. Design scalable at 100/125/150/200% DPI; no fixed physical pixel hit zones. Prefer immediate feedback and <160 ms modest UI transitions, respect reduced motion. No expensive native glass effect unless measured harmless. All icons original or licensed; consistent optical weight. The browser chrome must remain trusted even in fullscreen.

- [ ] UI-01 Window title, resize, maximize, snap/tile, minimize, close, focus and drag regions work natively. Distinguish content hit targets from system buttons. Restore sane geometry after display disconnect, DPI change or crash.
- [ ] UI-02 Tab strip: create/close, select, reorder, duplicate, pin/unpin, mute, overflow and middle click; accurate title, favicon, loading/stop, crash and suspended states. Preserve tab selection and group state on reopen; avoid accidental close. Context menu actions reflect actual support. Horizontal tabs first; existing vertical tabs polished if implemented, otherwise P1.
- [ ] UI-03 Navigation toolbar: back/forward availability, reload/stop, home/new tab per preference, address field with edit/copy/paste, safe URL/search parsing and autocomplete, search provider selection. Search suggestions off until configured/consented; never expose local input to unrelated providers. Display correct canonical origin and security state, with anti-spoof treatment. New-tab field focus and keyboard transitions predictable.
- [ ] UI-04 Menus: browser menu, tab context, page context, selection context, download menu. Implement actual actions, keyboard traversal, mouse dismissal, focus restore, escape, disabled reasons and safe defaults. Remove false controls rather than hiding an incomplete backend behind success toast.
- [ ] UI-05 Shortcuts: Ctrl+L/T/W/Shift+T/R/F/D, Ctrl+Tab and Ctrl+Shift+Tab, Ctrl+1–8/9, Alt+Left/Right, Esc stop, Ctrl+Plus/Minus/0, Ctrl+J downloads, Ctrl+H history, F11 fullscreen, F12 devtools only if supported. Document collisions and OS reservations; browser-only shortcuts cannot be spoofed by web content. Test focus, input and IME.
- [ ] UI-06 New tab: local, instant, optional favorite shortcuts, recent history only with consent, correct blank/private mode, no external analytics or advertisement. First-run wizard: local profile, appearance, search, default-browser optional, import optional and truthful experimental status. Skip and revisit all choices.
- [ ] UI-07 History, bookmarks, downloads: searchable, sortable lists, empty/loading/error states, scoped deletion, open in new tab, keyboard support. Downloads show origin, progress, cancel, retry, save location, danger/unknown checks, reveal file. Never auto-execute. Bookmark edits persist and recover; private browsing history isolated.
- [ ] UI-08 Settings: search/filter and stable routes for General, Appearance, Search, Privacy/Security, Site permissions, Performance, Downloads, Profiles, Updates/About, Accessibility. Each preference validates, persists and applies at documented time; dangerous resets require explicit confirmation. No inert switches. Theme follows system unless overridden. Clear browsing data scopes/time ranges previewed.
- [ ] UI-09 Find in page, zoom, selection/copy, text input/IME, scroll wheel/touchpad, keyboard scrolling, link dragging, upload picker and drag/drop where supported; correct focus and pointer capture. Test typing, forms, copy Unicode, Indic/RTL text, zoom, scroll at multiple DPI. Print/PDF P1 unless already implemented.
- [ ] UI-10 Browser-owned error surfaces: DNS/connect timeout, offline, certificate error, blocked mixed content/policy, unsupported feature, renderer crash, GPU loss, memory pressure. Clear explanation, retry when appropriate, diagnostics without secrets. Never offer bypass for invalid certificate in public build.
- [ ] UI-11 Permission prompt names requesting origin and capability, scope/duration, allow/deny, revoke and manage. Default deny on dismissal; revalidate navigation epoch. Camera/mic/location only offered when enforcement and user gesture rules exist.
- [ ] UI-12 Accessibility: keyboard-only all controls, native accessibility roles and names, state change announcements, contrast >=4.5:1 normal text and >=3:1 meaningful controls, focus indication, non-color state, high contrast, reduced motion, screen reader test with Windows Narrator/NVDA and Linux Orca where available. Web-content accessibility tree is distinct from chrome; report gaps independently.
- [ ] UI-13 Responsive desktop: 800x600, 1280x720, 1920x1080, 2560x1440 plus mixed monitor scales; layout never overlaps, truncation/tooltips accessible, menus fit visible work area. Low-end software fallback with equivalent security. Keep screenshots for review, compare intended changes only.
- [ ] UI-14 Profiles and session restore: named local profiles, separate storage and preferences, private mode isolation, no account required. Crash recovery offers restore or fresh start; don't auto-resurrect crash-loop pages. Import read-only from consented source; don't claim password import unless audited, never overwrite source. Export non-secret data and documented profile backup.

### 4.2 Primary interaction acceptance scenarios

Use real desktop automation or reproducible manual steps on both OSes, not headless DOM mocks alone: first launch -> choose settings -> navigate local HTTPS fixture -> open 10 tabs -> reorder/pin -> switch -> find -> download -> save bookmark -> close/reopen -> history -> restart -> restore -> private window -> clear data -> quit. Additional flows: keyboard-only, renderer failure, missing network, invalid TLS, DPI/display changes, canceled upload and denied permission. Record screenshots, result and platform. Check each visible command with generated interaction inventory. P1: polished vertical tabs/workspaces, command palette, optional browser task manager shortcut, import variants, full devtools improvements. Keep feature flags truthful.

## 5. Web engine and compatibility requirements

Core nearly ready does not mean web compatibility complete. Prioritize real defects that break common workflows. Audit v1 subsystems M1–M10, use standards as authority. For every feature report implemented, unsupported, partial, security-disabled or untested. Run selected upstream suites before and after, with pinned revisions and denominator.

- [ ] ENG-01 HTML encoding/tokenization/tree construction and malformed input: upstream fixtures, DOM mutation, form elements, links, script parser ordering, document epochs; no parser crashes or infinite loops.
- [ ] ENG-02 CSS cascade/inheritance/selectors/variables/media, layout block/inline/flex/grid/positioning, text shaping/fallback/bidi, sizing, overflow/scroll/sticky/transforms; prioritize representative workflow failures, add reftests with pinned fonts and tolerances. Correct hit testing and geometry before raster micro-optimizations.
- [ ] ENG-03 JS parser/interpreter/GC: Test262 subset with correct strict/module/negative/async harness; DOM bindings, event loop/microtasks, promises, timer and navigation cancellation, modules, errors, script timeouts. Protect reachable state; no foreign full VM. Unsupported JS surfaces are explicit, no pretend successful execution.
- [ ] ENG-04 Resource loading: Fetch/redirects/cookies/credentials/cache/CORS/CSP/mixed content/TLS/origin policy; test local multi-origin HTTPS adversarial fixture, redirect chains, failures, cancellation, quota. Protect UI from slow network. Storage local/session and IndexedDB where supported; durable transactions, partitioned identity.
- [ ] ENG-05 Modern app workflows: login-like local flows, editing forms, streaming message UI, drag/copy, dynamic DOM, canvas/SVG, file transfers, workers/websocket where supported. Use synthetic fixtures and authorized real-site tests, no user account automation or scraping without authorization. Report unsupported service-worker, WASM, WebGL/WebGPU, media/DRM, extensions and authentication limitations.
- [ ] ENG-06 Browser-controlled navigation across origins, history same-document/back/forward, popups, iframe site policy, cross-document input/paint ownership. Stale response or frame cannot commit into new navigation.
- [ ] ENG-07 Graphics: compositor frame pacing, validated display lists, GPU subprocess failure recovery, CPU fallback with equal security, correct scrolling/resize/damage, driver fallback. Test at least integrated GPU and available discrete GPU or documented CI software; don't label untested GPUs supported.
- [ ] ENG-08 WPT and Test262 pinned upstream tests. Use existing runner or implement correct minimal runner; no editing expected outputs to greenwash. Per-feature pass/fail/skip/timeout, exact revisions, failure IDs; no denominator manipulation. Differential checks against pinned Chromium and another engine where useful.
- [ ] ENG-09 Devtools/headless: same engine and policy; console/network/DOM inspectors only with actual data, local opt-in authenticated debugging, no exposed unauthenticated TCP endpoint; screenshot and testing APIs verify same render path. P1 advanced debugger/heap profiler/extension work.

## 6. Security and privacy release gates (non-waivable for online use)

Threat model: malicious remote page, compromised renderer, hostile image/font/JS, forged IPC, extension/dependency, malicious update, local unprivileged process and accidental data exposure. Browser is a high-risk runtime for untrusted code. Implement OS-enforced least privilege before enabling untrusted network content. No `--no-sandbox` fallback in distributed online mode. Rust memory safety does not replace confinement, origin checks or policy. Independent review is mandatory for stable. An offline experimental preview may be available when online gates fail, clearly enforced and labeled.

- [ ] SEC-01 Linux: unprivileged isolation using available namespaces/seccomp and appropriate filesystem restrictions (e.g. Landlock/broker strategy) with verified kernel capabilities. Separate network and renderer authority, deny direct arbitrary syscalls/FS/network; validate under actual distro configurations incl. namespace restrictions. No root/setuid shortcuts without ADR/review. Fail closed if required controls absent.
- [ ] SEC-02 Windows: design and verify native restricted process token/AppContainer or equivalent least-privilege brokered architecture, job object resource/lifecycle control, handle inheritance allowlist, access restrictions, network denial for renderer, named pipe/IPC ACL and mitigation policy. Job object alone is not a sandbox; test real attempts to read/write forbidden files, connect sockets, spawn processes and open privileged handles. Fail closed on unsupported environment.
- [ ] SEC-03 Site isolation: browser-controlled site/origin assignment, separate processes for cross-site content where threat model requires, opaque origins, storage partition keys, authorized surfaces and IPC. Treat compromised renderer as untrusted. Verify cross-site iframe and navigation cannot read foreign data or spoof chrome. Origin checks at privileged endpoints, not model or UI assertions.
- [ ] SEC-04 TLS library and trust store, expiration/name/chain validation, HSTS, mixed content, CORS, CSP, SRI and cross-origin protections implemented for supported behaviors. No silent downgrades, no invalid-cert pass path, no certificate stripping to make tests pass. Local fixture with controlled CA in dedicated test environment.
- [ ] SEC-05 Input limits: HTML/CSS/JS/URL/IPC/font/image/media decompression, integer overflow, malformed buffers and allocation/time bounds. Fuzz seeded parsers/IPC, regression tests for crashes; kill offending process safely, do not freeze UI.
- [ ] SEC-06 Profile ACL and local secret storage; no passwords/cookies/tokens in logs, crash bundles, metrics, screenshots or website. Redacted local reports opt-in. Private data separated, ephemeral with documented limitations, no claim of forensic deletion. Unknown permission default deny. No telemetry by default.
- [ ] SEC-07 Downloads and filesystem: sanitize file names, prevent traversal/reparse/symlink escapes, user-chosen destination, quarantine/MOTW where appropriate, never auto-run; no trusting extensions or MIME alone. Verify partial download cleanup and cancel. Upload user action scoped to selected files.
- [ ] SEC-08 Remote debugging and internal pages: no privileged remote HTML, distinct UI origin/process, authenticated explicit local automation, no network exposure by default. Extension, password vault and sync remain disabled until their separate security acceptance.
- [ ] SEC-09 Supply chain: lockfiles, dependency audit/deny, secret scan, SBOM, provenance, review direct/unsafe changes, versioned security policy and private reporting contact (real destination only). No credentials embedded in binary/site. Verify package/update content integrity, rollback and fail closed.
- [ ] SEC-10 Adversarial suite runs on both OS; security review findings assigned owners and remediation. Zero open release-blocking security defects, no waiver via user click. If checks cannot run, status BLOCKED rather than PASS. Stable requires independent assessment and demonstrated patch/response capacity.

## 7. Resource governor and performance (flagship)

Objective: meaningful reduction in resource overhead for comparable functionality. Do not achieve savings by silently closing tabs, disabling scripts or dropping security. Distinguish active reachable state from reclaimable cache and idle state. Preserve v1 pressure escalation: cache eviction -> raster/image trim -> cooperative GC -> eligible background freeze -> eligible background hibernate -> explicit foreground assistance -> contained OOM recovery. Use hysteresis, cooldown, event journal and eligibility recheck.

- [ ] PERF-01 Collect per-process CPU, RSS/private bytes/commit, optional shared and GPU estimates with units/confidence; attribute to tabs only when known. Measure complete browser process family, avoid double count, document Linux/Windows semantics. Expose unknown rather than zero.
- [ ] PERF-02 Memory dashboard: tab/process list, sort, totals, active/protected/suspended status, estimated reclaimable if measured, actions and explanation, manual reload/hibernate with consent. Bounded history and low sampling overhead; privacy-safe diagnostics. Settings for automatic background management and protected domains; policy never surprises foreground.
- [ ] PERF-03 Protect playing audio/video, active capture, downloads, pending writes, dirty forms, private state and unknown eligibility. Recheck epoch and protection immediately before intervention. Hibernation initially reloads persisted metadata only; clearly state JS session may be lost; never promise arbitrary heap serialization. Avoid hibernating sensitive/unknown states automatically.
- [ ] PERF-04 GC and caches: avoid retained detached DOM/root leaks, account for external allocations, bounded image/font/raster/network caches, navigation cleanup, reclaim only reconstructible resources, watchdog for long scripts. No GC of reachable data. Test long conversation-like local fixture and repeated navigation with heap snapshots when supported.
- [ ] PERF-05 Responsiveness: startup critical path, lazy optional init, bounded workers, frame damage, no UI lock on rendering or network, load/cancel responsiveness; measure p50/p95 input-to-present, tab switch, scroll and long tasks. Ensure memory interventions do not regress interactivity or CPU/energy beyond explicit limits.
- [ ] PERF-06 Benchmarks: 5/30/100 tabs, mixed fixtures, sustained streaming app, idle overnight, repeated navigation, active media, pressure and resume. Match Chrome/Chromium version, profile, cache, capabilities, site workload, OS, CPU/GPU and power state. At least 5 independent runs (30 for latency where practical), median/p95 and spread. Save raw logs, scripts and commits. Exclude unmatched workflows explicitly and report denominator.
- [ ] PERF-07 Engineering targets carried from v1, not achieved: 20–35% lower median attributable memory for compatible 30-tab workload, 15–25% reduction of identified reclaimable active-session memory, idle supervisor CPU <1% over 60s, warm tab switch p95 <150 ms, foreground input p95 <= Chromium +20%, local eligible hibernation resume p95 <2s. Verify on reference 8/16 GB machines; if targets miss, diagnose and publish misses. No claim without equivalent coverage/security and measured results.
- [ ] PERF-08 Run 8-hour soak, repeated open/close 100-cycle test, process-kill recovery, disk pressure, GPU crash, offline/reconnect. Track retained memory after cooldown, no orphan processes, no corrupted profile. Set quantitative leak threshold from baseline with ADR. Use Windows and Linux native logs.

## 8. Cross-platform engineering, installers and release

### 8.1 Linux (P0)

- [ ] LX-01 Document supported distro versions, system packages, glibc/driver/display assumptions and toolchain. Native x86_64 release build on clean runner; build on oldest declared compatible baseline or explicitly specify newer requirement. Test Wayland and X11, clipboard, IME, scaling, desktop files and GPU fallback.
- [ ] LX-02 Distribute `.deb` for documented Debian/Ubuntu targets plus `.tar.gz` portable binary or AppImage only if actual sandbox and runtime behavior validated. Include all helper executables/resources, licenses, desktop entry/icons, correct permissions, MIME/protocol associations when consented. AppImage/FUSE caveats documented; no blanket root execution.
- [ ] LX-03 Install/uninstall from clean machine, launch through desktop and CLI, optional default-browser registration and xdg-open, upgrade from previous test release, profile retained by default, explicit cleanup option. Test spaces/Unicode in paths and multiple profiles.

### 8.2 Windows (P0)

- [ ] WIN-01 Build native x86_64 MSVC target on Windows runner; pin Windows SDK/toolchain requirements, inspect DLLs and bundled runtime dependencies. Cross-compile on Linux only as extra check. Test Windows 11 with ordinary non-admin user, Unicode/spaces/long paths, locale, DPI, multiple monitors, sleep/resume.
- [ ] WIN-02 Native launcher starts required helper processes with correct sandbox, resource paths and working directory independently of build tree. Verify GPU/software fallback, proxy, OS trust/clipboard, IME, taskbar/icon and protocol handling. Windows GUI subsystem must not spawn unwanted console window; CLI diagnostics retain usable output.
- [ ] WIN-03 Produce standard installer EXE (e.g. existing packaging, or licensed Inno Setup/NSIS after review) or MSI plus portable ZIP. Prefer per-user `%LOCALAPPDATA%` install without admin; create Start menu shortcut, Apps uninstall entry and version metadata. Optional desktop shortcut and default-browser registration via OS-supported consent flow; never hijack defaults. Preserve user profile under platform-correct application data directory, not install tree. Installer must bundle required resources/redistributables legally; no unnecessary internet dependency.
- [ ] WIN-04 Real clean-VM install -> launch -> local and approved online smoke (only after SEC gates) -> upgrade -> repair or reinstall -> uninstall. Verify uninstall removes app files/shortcuts/registration, preserves profile unless explicitly requested. Detect running app and handle locked files; staged replacement/rollback. Test standard user and admin only if supported.
- [ ] WIN-05 Code signing is separate: unsigned preview installer acceptable per owner request, with explicit unsigned label and potential SmartScreen warning on download page. Never forge certificates or recommend disabling protections globally. Stable signing and authenticated update are mandatory unless owner explicitly changes stable policy after review. Document exact blocked steps if certificate unavailable.

### 8.3 Shared delivery

- [ ] REL-01 CI OS matrix: pinned Rust, fmt/clippy, unit/integration, security, native builds, desktop smoke, packaging install/uninstall and relevant conformance. Xvfb/virtual display useful for Linux, cannot prove all native display or Windows tests. Artifact logs per platform. Nightly extended fuzz/WPT/Test262/soak; required gate list.
- [ ] REL-02 Version from authoritative project metadata; tag immutable release commit; filenames consistent `aeris-<version>-<os>-<arch>.<ext>` (adapt existing convention). SHA-256, size in bytes, format, channel, platform/min OS, architecture, signature status, commit, notes and URL from actual packaged files. Release manifest generated by CI, validated against schema, never fabricated. Include SBOM/NOTICE and verification instructions.
- [ ] REL-03 Update check optional and transparent. If implemented, signed metadata with pinned trust root, download checksum/signature, expiry and downgrade/replay defense, atomic replacement and rollback. No automatic update from unsigned metadata; manual downloads until verified updater exists. Preserve profiles; test migration and failure.
- [ ] REL-04 Release channels: preview/beta/stable as defined; release notes generated from reviewed changes with categories and known issues. No remote publish/tag/deploy unless owner authorizes. Build/install artifacts locally or attach CI artifacts, report exact links only when produced. Windows unsigned preview is not stable qualification.

## 9. Marketing website specification (same repository, secondary)

Use current site location and stack if sound; otherwise create `site/` within existing repository (not a second repo). The site builds independently and must never be a native browser dependency. Prefer static-exportable Next.js/React/TypeScript, Tailwind and shadcn/ui where compatible with current code; otherwise adapt existing framework. Pin versions and license sources. No compulsory account, backend database, paid API or card-dependent infrastructure. Free static deployment options: GitHub Pages (base path and asset paths tested), Cloudflare Pages or Vercel only if available, ordinary static host as fallback. Do not require a provider-specific function for download manifest, navigation, changelog or content.

### 9.1 Reference research and original art direction

Primary reference: https://www.jetbrains.com/air/ . The retrieved page demonstrates a product-centric hero, context/interface selector, realistic product previews, feature sections grouped by audience and descriptive cards. Codex must inspect live desktop/mobile screenshots before implementing visual system; record typography scale, section spacing, grid, navigation, media proportion, colors, motion and responsive states in `docs/v2/site-reference.md`. Use similar composition and editorial rhythm but make Aeris's original visual identity, illustrations, product captures and copy. Do not copy JetBrains assets, brand, CSS or distinctive exact layout wholesale. Do not claim the current rendered pixels were inspected by the planner; only page content was retrieved.

Secondary reference: https://openshadcnblocks.pages.dev/templates . The catalog offers local-source multi-page Next.js/Tailwind/shadcn systems. Review available candidates (e.g. Meridian, Aspect, Scalar, Lumen, Plasma) for navigation, download layout, long-form content and feature card composition; verify actual visual suitability and licenses before importing. Names are candidates, not preselected visual matches. Use one design language and shared components; record template, URL, license and adaptations. Never blindly paste conflicting template themes. If a reference is unavailable, work from original tokens and log blocker.

Proposed website aesthetic: large editorial headline, disciplined spacing, asymmetric feature compositions, restrained accent (Aeris teal or existing proven brand accent), deliberate contrast between dark/bright sections, authentic browser screenshots inside original chrome framing, understated motion. Avoid generic gradient blobs, excessive cards, glowing borders, random icon grids, fake customer logos, fake usage counters, oversized pills and gratuitous animation. Hero should explain browser, independence and memory differentiation in one glance. Use product shots from real running app; label conceptual diagrams. Maintain light/dark/system option if existing or implement with accessible tokens; no theme flash or layout shift. System/locally licensed font stack, variable weights if available. Use CSS transitions first, optional existing motion library only for meaningful reveal and menu transition; respect reduced motion. Mobile must be first-class even though browser download targets desktop.

### 9.2 Navigation, routes and component contracts

| Route | Content and acceptance |
|---|---|
| `/` | Product hero, platform-aware download action, real product preview, resource/performance story with evidence or clearly labeled goals, major features, independent Rust engine story, platform support, latest release and CTA. No fabricated testimonials. |
| `/features` | Native browsing, memory controls, privacy/security, developer features; clear current/preview/planned badges driven by factual capability data. |
| `/performance` | Benchmark methods, raw data links, comparable metrics/denominators, revision and date, targets vs results; fallback honest 'benchmark pending'. |
| `/security` | Threat model overview, supported enforcement per OS, limitations, security reporting link; no absolute security claims. |
| `/download` | Windows/Linux cards, detected platform suggestion with explicit override, architecture, installer/portable formats, channel/version, file size, checksum, signature status, minimum OS, release notes, install/verify instructions, alternate packages. Missing packages clearly unavailable. |
| `/changelog` | Version timeline, dates, channel badges, categorized changes, fixes, security, known issues, links to artifacts and individual release details; search/filter if scale warrants. |
| `/changelog/[version]` | Static version route, deep links to sections and previous/next; if routing constraints use generated HTML equivalents. |
| `/docs` or existing docs route | Quickstart, installation Linux/Windows, compatibility, troubleshooting, security, development, benchmark reproduction. Preserve actual external docs link if relevant. |
| `/about`, `/privacy`, `/license` | Project purpose, actual privacy policy, open-source license/credits; no invented company/contact. |
| `/404` | Clear recovery links and navigation, no dead ends. |

- [ ] WEB-01 Header: product mark, primary nav, GitHub link if repository verified, theme control and download CTA. Desktop mega menus: Product (Features, Performance, Security), Download (Windows/Linux, portable, release notes), Resources (Docs, Changelog, compatibility, source). Organize into grouped columns with descriptions and one meaningful feature card per panel if useful. Use only actual routes. Hover optional, click and keyboard always work; focus order, Escape, outside click, aria-expanded/controls, no focus trap unless true modal; no layout jump. Mobile accordion/drawer with scroll lock and focus return.
- [ ] WEB-02 Footer: product, downloads, resources and project/legal groups; real links, version/current channel, theme and source link, no dummy social/newsletter. Responsive stacking and keyboard navigation.
- [ ] WEB-03 Design system: tokens for color, spacing, type, max-width, radius, border, shadow, motion; reusable Section, Container, Button, NavigationMenu, FeatureCard, ProductFrame, PlatformCard, ReleaseRow, Badge, CodeCopy, Notice, EmptyState, Footer. Use accessible semantics, consistent icons, focus ring and theme, avoid arbitrary per-page styling. Document component states and breakpoints.
- [ ] WEB-04 Home: hero with one main CTA and secondary source/docs; product preview selector for actual browser, memory dashboard, settings/workspaces only if implemented; descriptive captions and alt text. Feature cards combine text and real screenshots or explanatory diagrams; hierarchy, negative space, varying layout, no giant uniform grid. Use actual performance data when verified, otherwise describe goal and link methodology. Add final download section with OS support and stage.
- [ ] WEB-05 Download page data: consume CI-generated `releases.json` or actual existing release metadata, validate schema at build, render platform/arch independent of browser UA; always expose manual selection. No link to non-existent file. Copy checksum and verify instructions (`Get-FileHash ... -Algorithm SHA256`, `sha256sum ...`), clear unsigned Windows preview warning and official provenance; never instruct disabling antivirus. If no verified package, show build instructions or unavailable. Stable vs preview separate; no fake download button.
- [ ] WEB-06 Changelog source: version-controlled structured Markdown/JSON generated/reviewed from release process, immutable version and publish date, channel, added/fixed/changed/security/known issues, artifact availability. Deep links, accessible code blocks, semantic headings, pagination/filter if many versions; RSS optional. No model-invented release history or future date. Sanitize Markdown; no unsanitized HTML from external sources.
- [ ] WEB-07 Content accuracy: one capability/status data source shared across pages, product claims trace to evidence; screenshots current commit, label mocks. Plain language, no 'faster than Chrome' without matching benchmark; describe preview limitations and unsigned installer honestly. Correct metadata, OG image using owned assets, favicon, sitemap, canonical and robots as appropriate; no fabricated schema ratings.
- [ ] WEB-08 Accessibility/responsiveness: 320/375/768/1024/1440/1920px, keyboard/focus, axe checks plus manual, contrast, reduced motion, 200% zoom, no horizontal scroll, touch targets, menu open/close and focus restoration. Real screenshot review in Chromium-based test browser (development-only, not Aeris engine dependency) and another engine where available; attempt Aeris rendering where supported, report gaps.
- [ ] WEB-09 Performance: production build, optimize local images, responsive sizes, lazy below fold, no large hero video autoplay by default, no expensive client JS for static content. Measure Lighthouse on representative pages (target >=90 performance/accessibility/SEO under documented conditions, investigate misses), LCP <=2.5s, CLS <=0.1, INP <=200ms as targets, distinguish lab proxy from field metrics. No invasive analytics or external font requirement.
- [ ] WEB-10 Test links/routes, release schema, mobile menus, theme, keyboard, download variants, empty manifest, unknown architecture, no package, unsigned warning, changelog search/deep links, 404 and base-path deploy. Static export output served locally under root and subpath. CI site build isolated from Rust build. Provide deploy docs for GitHub Pages and generic static host; Cloudflare/Vercel optional, no paid dependencies.

### 9.3 Release metadata contract (example schema, not real data)

```json
{
  "schema_version": 1,
  "releases": [{
    "version": "<actual version>", "channel": "preview", "published_at": "<actual ISO date>",
    "commit": "<actual git sha>", "notes_path": "<real relative path>",
    "artifacts": [{"os":"windows","arch":"x86_64","format":"exe","url":"<actual artifact URL>","size_bytes":0,"sha256":"<actual 64 hex digits>","signature_status":"unsigned","minimum_os":"<verified OS>","verification_status":"<actual status>"}]
  }]
}
```
Placeholder data MUST NOT pass production validation. Require nonzero size, valid SHA-256, actual release identity and approved artifact origin, valid URL/relative static path, unique platform/arch/format and channel rules. Production link generation only for published/available verified metadata; local CI previews may reference local artifacts explicitly. A missing manifest renders honest unavailable state. Website must not sign or generate claims from user agent. Release artifacts remain separate from frontend dependencies.

## 10. Production test and acceptance system

Use existing test structure and adapt commands rather than inventing executable commands. At baseline discover exact runnable commands and save them to `docs/v2/commands.md`; common Rust gates include `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` (document supported feature combinations), `cargo test --workspace --locked`, `cargo build --release --locked`. Run real platform install smoke, conformance and browser workflow checks separately. A smoke test only establishes the behavior it exercises. Each proof record includes date, commit, dirty status, OS/architecture, tool versions, invocation, exit status, result counts, log path and known exclusions. Retain raw data without secrets.

| Suite | Evidence required | Frequency |
|---|---|---|
| Unit/property | typed state, parsing, URL/epoch, security and resource invariants | each change |
| Integration | local multi-origin HTTPS, navigation/cookies/cache/storage, IPC, downloads | each relevant change and CI |
| Fuzz/regression | malformed input, resource limits, IPC, image/font/JS corpus | regression per PR, extended scheduled |
| WPT/Test262 | pinned exact test set, pass/fail/skip/timeout by feature | baseline and each engine gate |
| Reftest | deterministic fixture screenshots, defined tolerance, pinned fonts | render changes |
| Desktop UX | real app interaction, accessibility, DPI, errors and recovery | both target OS release gates |
| Installer | fresh OS, standard user, install/launch/upgrade/uninstall | each release artifact |
| Performance | repeated matched workloads and complete process family data | baseline and candidate |
| Website | build, route/link, manifest, responsive visual and keyboard/axe | website changes |
| Security review | sandbox, site/origin, update, profile/privacy, external audit | before online/stable release as applicable |

### 10.1 Severity and stop conditions

P0: sandbox escape, cross-origin/private data leak, untrusted execution outside sandbox, updater integrity bypass, profile data loss, crash on ordinary supported workflows, inability to install/launch on claimed platform. Blocks corresponding release. P1: serious usability, rendering or performance issue with workaround; fix before beta if representative workflow affected. P2: isolated cosmetics, optional integration, rare nonblocking issue; document and triage. No severity downgrade to hit a date. Stop online browsing tests and disable public online mode if security gate fails. Never bypass OS security to green a test. If external infrastructure cannot run, create reproducible manual/CI check and mark BLOCKED. Stable requires native OS results, independent review and signed update/distribution policy; no automatic promotion from preview.

## 11. Implementation sequence and prompt ownership

The order is dependency-driven, not calendar promises. First audit existing completion, then skip proven work. Parallelize only independent files/worktrees; coordinate interface contracts and integrate in a single review path. Preserve user-owned changes and check merge conflicts. Each stage records completed requirements, failures, risks and exact next action.

| Stage | Owner prompt | Exit gate |
|---|---|---|
| V2-0 Baseline and gap audit | P01 | Reproducible baseline and current capability inventory; no guessed current state |
| V2-1 Security and runtime correctness | P02 | SEC and ARCH blocking tests for each enabled OS; offline mode if not met |
| V2-2 Engine and core workflows | P03 | Pinned conformance/workflow matrix; fix highest-impact failures first |
| V2-3 Native desktop polish | P04 | UI contracts and real Linux/Windows screenshots and interaction evidence |
| V2-4 Performance and memory | P05 | Resource policy correctness and matched benchmark report; targets vs actual |
| V2-5 Windows and Linux packaging | P06 | Native artifacts and install/upgrade/uninstall tests; unsigned preview label |
| V2-6 Site polish | P07 | Shared release manifest, responsive routes, mega menu, download/changelog gates |
| V2-7 Final QA and release decision | P08 | Full evidence, no blockers in declared tier, candidate report |

Stages V2-2/3 can iterate together. V2-4 starts profiling early, but optimization follows correctness. V2-5 can start CI scaffolding early. Site may use validated fixture schema and honest unavailable states before artifacts exist, then integrate real release data. No web expansion until product blockers are addressed. Never reduce the native effort target just to perfect marketing.

## 12. Master Premier checklist

- [ ] Current checkout audited, v1 work retained; baseline and requirements traceability generated (AUD-01–07).
- [ ] No forbidden embedded engine or hidden fallback; dependency inventory and architecture boundaries reviewed (ARCH-01–06).
- [ ] Linux and Windows online security gates passed independently or unsafe online mode unavailable (SEC-01–10).
- [ ] Critical web compatibility failures corrected; published capability matrix and exact WPT/Test262 counts (ENG-01–09).
- [ ] All promised native controls functional, predictable and accessible; representative workflows on both OSes (UI-01–14).
- [ ] Memory dashboard/policy genuinely connected to runtime; protected state preserved; raw benchmark evidence (PERF-01–08).
- [ ] Clean install, launch, upgrade, uninstall native Linux packages (LX-01–03).
- [ ] Standard-user Windows installer and portable ZIP validated, unsigned preview warning if no certificate (WIN-01–05).
- [ ] Release CI, hashes, provenance, documented channels and safe update behavior (REL-01–04).
- [ ] Website in same repo; coherent homepage/features/security/performance/download/changelog/docs/legal routes, functional mega menu, real release metadata and accessibility (WEB-01–10).
- [ ] Release tier decision explicit, known limitations published, docs match actual evidence, no misleading comparison or capability claims.
- [ ] Owner manual checks and external review remain listed if not performed. Release/publish only with explicit authorization.

## 13. Required deliverables from Codex

1. Actual changes to native source, tests, tooling, packaging and existing site, with concise diffs and requirements IDs.
2. `docs/v2/baseline.md`, `gap-matrix.md`, `decision-log.md`, `requirements.json`, `commands.md`, `site-reference.md`, `release-candidate.md`, evidence records; adapt existing equivalent files instead of duplicating them.
3. Native release build artifacts for verified targets, or CI build configuration and exact blocked steps. Installer package manifest, checksums, SBOM and license notices generated from actual files.
4. Website production build and screenshot review, real route/link and download/changelog metadata test results. No deployment unless authorized.
5. Final report: what changed; requirement IDs by PASS/FAIL/BLOCKED/DEFERRED; commands and results; Linux vs Windows evidence; memory and compatibility results against pinned Chrome; security findings; artifacts and actual locations; remaining work prioritized. Do not claim parity or production readiness if a gate fails. Avoid promising future work without evidence.

## 14. References and unresolved owner decisions

Original Aeris plan v0.1 (2026-12-08): independent Rust engine, M0–M13, memory targets and release security policy. Preserve substantive constraints. Current repository and actual current implementation not available to this planner; verify from local checkout before coding. No native tests, package builds, rendered design screenshots or benchmarks were run while preparing this specification.

Research sources (inspect and pin actual revisions during execution):
- Chromium RenderingNG architecture: https://developer.chrome.com/docs/chromium/renderingng-architecture
- Chromium process model and site isolation: https://chromium.googlesource.com/chromium/src.git/+/HEAD/docs/process_model_and_site_isolation.md
- Web standards: https://html.spec.whatwg.org/ ; https://fetch.spec.whatwg.org/ ; https://www.w3.org/TR/CSS/ ; https://tc39.es/ecma262/
- Conformance suites: https://github.com/web-platform-tests/wpt ; https://github.com/tc39/test262
- Visual reference: https://www.jetbrains.com/air/ (retrieved page content, not visual screenshot)
- Template reference: https://openshadcnblocks.pages.dev/templates (retrieved catalog, licenses and visuals still to verify)
- Platform references to inspect as appropriate: official Linux kernel sandbox documentation, Microsoft AppContainer/restricted token/job objects documentation, installer vendor documentation, freedesktop desktop entry specification, WCAG 2.2, existing library docs.

Proposed decisions subject to actual repo: retain Aeris name pending trademark/license checks; Windows x86_64 and Linux x86_64 first; 85/15 product/site allocation; unsigned Windows preview allowed but not stable; optional `.deb` + portable tarball and Windows EXE/MSI + ZIP; static frontend with existing stack preferred, free host fallback; no new browser engine dependency. If existing choices differ, record ADR and preserve safe proven behavior. Do not ask for routine decisions when reversible; stop for actual authorization/security/licensing conflicts. No fabricated URLs, credentials, results or product claims.
