# Web quality report (2026-12-10 rebuild)

## Build
- `cd web && npm run build` → tsc strict clean; Vite multi-page build (14 entries) + prerender
  injection (10–35 KB static HTML per page; homepage 34.5 KB body). Largest JS chunk 242 KB
  (78 KB gzip) — the Stageshow hero kit + React; below-fold pages share it.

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
