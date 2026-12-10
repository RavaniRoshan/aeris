# Web design research (Phase A)

Captured 2026-12-10 with Playwright/Chromium screenshots (`/tmp/site-audit/` during the session).

## Primary reference: https://www.jetbrains.com/air/

Observed (1440px desktop + 390px mobile captures):

- Two-tier header: near-black global bar, then a light subnav with the product wordmark left,
  section links, and a black pill CTA right ("Try Air").
- Hero: warm off-white paper background; enormous left-aligned headline spanning ~55% width,
  product name set in a distinctive dotted/display face, rest in clean sans; short two-line
  supporting paragraph; black pill primary CTA + text-link secondary with arrow.
- Huge negative space; a faint oversized circular line motif bleeds off the right edge.
- Below the hero copy: a context selector ("Choose where you work:" + pill tabs), then a
  **full-bleed product screenshot** that bleeds off the bottom/edges — the product is the visual.
- Sections alternate light/dark with large type and generous vertical rhythm; screenshots are
  presented in browser/device frames at large scale, never as small centered thumbnails.
- Mobile: same hierarchy stacked; headline scales down but stays dominant; screenshot remains large.

Takeaways applied to Aeris: warm paper canvas, left-aligned editorial headline with a distinctive
treatment for the product word, black pill CTA, oversized real product screenshot bleeding off the
hero, generous whitespace, alternating light/dark sections, restrained motion.

## Secondary references

- https://openshadcnblocks.pages.dev/templates — catalog inspected via fetch; patterns noted for
  mega-menu grouping, download cards, changelog rows, docs layout. Licenses vary per template;
  we adopt *patterns* only, with original Aeris code/content (no template code copied).
- Chrome/Firefox/Brave/Arc/Zen homepages: download-first heroes, platform cards, feature sections
  anchored by real screenshots. Linear/Cursor/Vercel: precise type scales, hairline borders,
  dark sections with restrained gradients. Used as supporting references only; JetBrains Air
  remains the dominant direction per brief.

## Current Aeris site audit (before rebuild)

- Two routes only (`/` landing, `/download.html`); React+Vite, client-only rendering (blank without JS).
- Header is a plain link row (now with a functional mega menu from the previous session, but no
  editorial treatment); hero is a centered text column with a small animated illustration;
  conformance table and limits list as plain sections. No features/performance/security/docs/
  changelog/roadmap/community/about/privacy/license/404 routes. No dark theme. Conformance and
  benchmark claims were accurate (previous session) but presentation was generic.
- Reusable: Vite build, Pages workflow, hero kit (Stageshow, MIT — retained for the interactive
  product demo), `data.ts` facts (updated to measured values).
