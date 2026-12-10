# Web quality report (2026-12-10 rebuild)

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
