# Web quality report (2026-12-10 rebuild; Air-reference rebuild same day)

## JetBrains Air reference rebuild (2026-12-10)
- Homepage and shared chrome rebuilt to the full-page JetBrains Air reference
  (`JetBrains-Air-…png`, read region-by-region at full fidelity): twin black
  bars (corporate top bar + sticky product bar with pixel wordmark), cream
  ground, hairline borders, two-line display headlines (grotesque sans +
  pixel second line), oversized circle devices, painterly washes, feature
  cards in Air anatomy (title → stage bleeding off the bottom → body →
  muted footnote), black comparison block with cream inset Aeris column,
  three-step get-started, FAQ split, full-bleed black footer.
- Second display face: **Silkscreen** (SIL OFL 1.1), subset to 5.1 KB woff2
  in `web/public/fonts/` with license file; loaded via `@font-face` with a
  runtime-relative URL (absolute `/aeris/…` 404s anywhere else). Original
  Aeris identity/content throughout — no JetBrains assets, copy or claims.
- Homepage sections in reference order: hero (real Stageshow browser stage
  bleeding out of frame over a blue wash) → governor/process feature cards
  (compact stage designs in definite card slots) → "Built to stay small"
  story with measured ≈17.3 MiB PSS and no invented comparison →
  conformance stage + real table (92,738 total from `content.ts`) → engine
  cards → honest limits strip → interactive comparison (tabs: current
  browser / Chrome / Firefox / Safari — architecture facts only, no fake
  benchmarks) → get-started steps with the real tarball/.deb, checksums and
  run commands → status banner + link cards → FAQ accordion (native
  `<details>`, chevron rotation) → black multi-group footer.
- Visual QA: desktop 1440 + mobile 390 screenshots inspected individually
  every round; defects found and fixed: pixel-face glyph metrics (sized to
  the sans line), stage fit in card slots (kit measures a stale parent
  width — fixed with a definite 358px slot + compact governor columns),
  split-button wrap, mobile header fit. Checks per round: one `<h1>`,
  `Aeris Pixel` computed on all 7 pixel lines, no horizontal overflow.
- Bundle: entry 361 KB raw / 104 KB gzip (React + stageshow kit + homepage).
  Lighthouse still not run in this environment; screen-reader pass still
  outstanding. Interior pages keep their prior facts/content verbatim.

## Build
- `cd web && npm run build` → tsc strict clean; Vite multi-page build (14 entries) + prerender
  injection (10–35 KB static HTML per page; homepage 34.5 KB body). Largest JS chunk 350 KB
  (102 KB gzip) — React + the Stageshow kit (hero, governor, process and suites stages); below-fold pages share it.

## Automated checks (Playwright/Chromium, local dist server)
- All 14 routes: exactly one `<h1>`, `<main>` landmark present, zero missing img alt text,
  zero horizontal overflow at 1280px, zero console/page errors.
- Mega menu: keyboard focus → Enter expands (`aria-expanded=true`, panel visible) → Escape
  collapses and returns focus. PASS.
- No-JS: every page ships prerendered HTML (verified in dist output before hydration).

## Visual QA (screenshots inspected individually)
- Desktop 1440 + mobile 390 for all 14 routes; dark-mode homepage (system scheme).
- Hero: editorial headline, black pill CTA, circle motif, product screenshot bleeding into the
  first viewport (Air composition). Mobile: motif repositioned off the headline.
- Dark theme: intentional dark surfaces/accents, no contrast collapse observed.
- Fixes applied during QA: hero type/spacing tightened so the screenshot peeks into the first
  viewport at 900px height; mobile circle moved off the headline.

## Not measured / remaining
- Lighthouse scores not run in this environment (no lab-hosted profile); targets (≥95, LCP ≤2.5s,
  CLS ≤0.1) are recorded as targets in docs/web-design-system.md, not claimed as results.
  Static prerender + system fonts + lazy below-fold images are the main performance levers in place.
- Screen-reader pass (NVDA/VoiceOver) not performed; semantics follow native elements +
  aria-expanded/controls/current, verified structurally.

## Stageshow product stages (2026-12-10)
- Three animated product stages added: `GovernorStage` (memory dashboard: pressure rises,
  idle tabs trimmed then hibernated, foreground untouched), `ProcessStage` (isolation
  panel sealing "pending…"→"seccomp + namespaces" with a leader line to the renderer chip),
  `SuitesStage` (five pinned-suite bars + total rolling to 92,738 from real counts in
  `web/src/site/content.ts`). Placed on homepage (governor, process), /performance,
  /security, /architecture. Posters are prerendered into static HTML, so pages read
  correctly with no JS.
- Gate rehearsal (`film.mjs --gate`, 36 frames @ 500ms/page, Chromium): every stage page
  ends "rehearsal failed: 6 never-intentional line(s)" — all six are `kit override:
  .ss-phone…` lines from the vendored kit's own `phone.css` (zero `.ss-phone` rules exist
  in our CSS by grep; no phone is rendered). Two `manual:` lines flag the governor's
  in-place state-text changes; inspected in motion — clean swaps, intended. Coverage was
  `inconclusive` (47–69ms sampling gaps in this environment); contact sheets inspected
  frame by frame instead. Full record: `web/src/stages/REHEARSAL.md`.
- Screenshots inspected individually: payoff (High + Trimmed + Hibernated), sealed
  process panel, 92,738 total — all match the real product values.
- Not checked: touch devices, screen readers, OS reduced-motion toggle, dark-theme stage
  rendering at phone width, Lighthouse re-run after the bundle grew (242→350 KB raw).
