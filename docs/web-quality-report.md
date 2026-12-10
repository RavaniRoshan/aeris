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

## Anti-slop rebuild — Direction A "The Lattice" (2026-12-10, later)
- Supersedes the Air-referenced sections above for the homepage/chrome.
  Three prototype directions were built and screenshot-screened
  (`web/prototypes/`, `/tmp/audit-live/dir-*`); rationale in
  docs/web-design-research.md. Selected: The Lattice (test-report grammar:
  § numbering, FIG./PLATE captions, mono annotations, tabular figures,
  one teal accent, squared buttons, single header + status strip).
- Removed: pixel display face + font asset, duplicate top navigation bar,
  competitor comparison tabs, painterly washes/circles, hero bleed framing,
  repeated feature-card grid on the homepage. Stageshow demos relabeled as
  a DEMO annex (§4); real captures (FIG. 01, PLATE I/II) are the evidence.
- Visual QA: 3 refinement passes × (1440 + 390) over home/features/
  performance/security/architecture/download/roadmap, every slice inspected.
  Fixes: interior page heads unified (numbered kickers), ruled § headings,
  demo stage height containment, download head aligned with PageHead.
- Automated QA (`web/qa.mjs`, Playwright): 14 routes × light/dark — one h1,
  `<main>`, img alt, no overflow, no console errors (a malformed footer SVG
  path was found and fixed); computed contrast ≥4.5 on body/muted/lede/
  kicker/status-bar/button pairs after token fixes (muted #5b6660→#4c5751,
  statusbar gets an explicit themed background); mega menu Enter/Escape +
  focus return PASS; theme persistence PASS; mobile menu PASS.
- Lighthouse and axe-core: NOT RUN — neither is installed in this
  environment and the npm registry times out (`npm view lighthouse` →
  ETIMEDOUT). Scores are not claimed; run them where the registry is
  reachable. Screen-reader (NVDA/VoiceOver) pass still outstanding.
- Bundle: entry JS 357 KB raw / 104 KB gzip; entry CSS 115 KB raw;
  homepage prerender 51 KB. Fonts: system stacks only (mono for annotation).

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

## Air-pattern homepage + Starlight docs QA (2026-12-10)

- Production build: `npm run build` passes (TypeScript, Vite, prerender,
  Astro/Starlight, merge-docs). Published docs are under `dist/docs/`.
- Visual QA: homepage/docs/download screenshots inspected at 1440, 1000, and
  390px. Two capture-environment issues were diagnosed and corrected before
  judging design: a pre-existing server already occupied the first local port,
  and Starlight assets require the `/aeris/` base path locally.
- Interaction QA: 4 surface tabs present; tab focus reaches Memory governor;
  reduced-motion context reports carousel scroll-behavior `auto`. The
  programmatic click assertion for the selected tab returned null in the
  headless probe, so selection state is only partially verified by automation;
  markup exposes aria-selected/controls and the click handler scrolls the
  corresponding slide. Treat automated selection-state proof as incomplete.
- Lighthouse/axe-core remain not run in this environment; do not claim scores.
