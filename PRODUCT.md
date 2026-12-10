# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Primary: technically literate evaluators, browser-engine contributors, and privacy/performance-minded desktop users who can run a Linux developer preview and judge an engine by evidence rather than marketing claims.

Secondary: maintainers and contributors who need reproducible conformance, memory, security, and release status.

## Product Purpose

Aeris is an independent Rust browser engine and desktop browser. Its purpose is to demonstrate that a complete browser—HTML parsing, CSS/layout, JavaScript, DOM, rendering, process isolation, and resource governance—can be built and measured independently rather than assembled from an existing browser engine.

Success for the website means visitors can quickly understand the real product, inspect actual captures and pinned conformance results, download the current Linux preview, and distinguish implemented behavior from limitations and future work.

## Positioning

Aeris is not a thin shell around CEF, Chromium, Blink, V8, Gecko, Servo, WebKit, or a system WebView. Its mechanism is an original Rust engine plus per-tab sandboxed renderers and a resource governor that budgets memory and reclaims background-tab resources without touching protected foreground work.

## Operating Context

The current product runs on Linux x86_64 with X11/XWayland. It opens local files and loopback servers only; Internet browsing remains disabled until the online security gate is met. Windows and macOS adapters do not yet provide shippable builds and must fail closed. The website is a static React/Vite site with prerendered routes, released through GitHub Pages without a database or mandatory paid service.

## Capabilities and Constraints

Implemented and evidenced: HTML tokenizer/tree construction, CSS cascade/selectors/custom properties/calc, block/inline/table/flex layout, CPU rasterization with shaping/fallback, an independent JavaScript bytecode engine with precise GC, DOM/events/forms/timers/fetch/cookies/localStorage, per-tab process isolation under seccomp/namespaces on Linux, and a resource governor.

Current limits: no Internet browsing; no Windows/macOS builds; no independent security audit; unsigned packages; no project license chosen yet; CSS grid, web fonts, SVG rendering, iframes, HTTP cache, Intl, and Temporal are missing.

The website must never fabricate screenshots, benchmarks, compatibility claims, adoption figures, releases, audits, signatures, or platform availability. Demonstrations must be labeled as demonstrations when they reconstruct behavior rather than showing a capture.

## Brand Commitments

- Aeris is the product name and visual identity.
- JetBrains Air may be used only as a composition/interaction reference—not as a source for JetBrains fonts, logos, screenshots, illustrations, copy, links, or brand assets in the Aeris implementation, absent explicit permission.
- Public claims must remain tied to `web/src/site/content.ts` and repository evidence.
- Windows is not shipped; macOS is not shipped. Unsigned-preview warnings remain explicit.

## Evidence on Hand

- Real engine captures: `web/public/img/render-fixture.png`, `web/public/img/render-script.png`, and the `AerisHero` product stage built from desktop-shell chrome.
- Pinned conformance totals in `web/src/site/content.ts`: 92,738 passing runs across five suites, with denominators and notes.
- Release v0.0.1 metadata for Linux tarball and Debian package, versions, sizes, formats, and known issues.
- Interactive Stageshow reconstructions for the memory governor, process isolation, and conformance suites; these are labeled demonstrations, not substitutes for captures.
- Existing React/Vite routes, prerendering, themes, release metadata, and GitHub Pages deployment.

Explicit absences: no real Windows/macOS screenshots or installers, no independent audit, no signed packages, no chosen project license, no customer/adoption evidence.

## Product Principles

1. Evidence before adjectives: show the engine output and denominators.
2. Fail closed: unsupported capabilities and platforms are stated, not disguised.
3. Control over growth: memory is budgeted per tab and reclaimed deliberately.
4. No borrowed engine or borrowed identity: Aeris should look and behave like its own product.

## Accessibility & Inclusion

Target WCAG 2.2 AA for applicable website interfaces: keyboard-operable navigation and controls, visible focus, semantic structure, descriptive alternatives, sufficient contrast, responsive text, and respect for reduced-motion preferences. Interactive product demonstrations must not be the only way to understand essential content.
