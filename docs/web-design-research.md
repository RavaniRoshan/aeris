# Web design research (Phase A)

## Anti-slop rebuild — three-direction screening (2026-12-10, later same day)

The Air-referenced build (below) was judged derivative: pixel-font headlines,
duplicated twin navigation, repeating bordered cards, a competitor comparison
tab block, and Stageshow demos presented as screenshots. Three original
directions were prototyped locally (`web/prototypes/`), screenshotted at
1440/390, and screened visually:

- **A — The Lattice** (engineering ledger): hairline rules, mono annotations,
  tabular figures, FIG./§ numbering, one teal accent, screenshots as captioned
  plates. Selected. It is the only direction whose visual language *is* the
  product's claim (measured, pinned, reproducible) rather than a category mood.
- **B — The Field** (dark, screenshot-led): strong hero, but the education/mobile
  headlines clip at 390px and its grammar (centered hero, glowing shot, stat
  band) is the Linear/SaaS default — originality fails the brief.
- **C — The Specimen** (Swiss serif editorial): most distinctive typographically,
  but serif display fights the engineering subject and its table grammar
  duplicates A's without the measurement voice.

What shipped (A): single header bar + honest status strip (preview, platform,
loopback-only, "Windows/macOS not shipped" — on every page); real captures as
FIG. 01 + PLATE I/II with mono captions; §0–§7 numbered sections; subsystem
inventory as a ruled lattice; conformance as a dark ledger with meters and
pinned revisions; Stageshow governor/process demoted to a labeled "§4 Behavior,
demonstrated (DEMO)" annex — the captures are the evidence, demos supplement;
comparison block deleted; pixel font and its 5 KB asset removed; squared
buttons; footer icon path fixed (was console-invalid); muted text darkened
(#5b6660 → #4c5751) and statusbar given an explicit themed background after
measured contrast failures. Three screenshot refinement passes at 1440/390;
QA script: structure/overflow/console on all 14 routes × both schemes,
computed contrast pairs, mega-menu keyboard flow, theme persistence, mobile
menu — all passing 2026-12-10. Lighthouse/axe-core could not run in this
environment (no install; npm registry unreachable) — recorded as not-run in
docs/web-quality-report.md, not claimed.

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

## Long-form Air-pattern rebuild + Starlight docs (2026-12-10)

The user supplied a detailed JetBrains Air recreation brief. The implemented
version deliberately uses Air only for composition and interaction patterns:
long-form order, warm canvas, thin geometry, carousel, large product-led
sections, card systems, dark evidence block, and a four-card closing/download
sequence. It does not use JetBrains fonts, logos, screenshots, illustrations,
copy, or links. Aeris copy, brand mark, captures, and destinations remain
original and factual.

Homepage mapping: hero → surfaces carousel (AerisHero browser reconstruction,
real engine captures, GovernorStage demo, ProcessStage demo) → local-pages
callout → engine features with real captures and a labeled governor demo →
process diagram instead of a repeated screenshot → security/isolation →
dark conformance ledger → subsystem inventory → limitations → four closing
cards (tarball, .deb, verify/run, platform status) → closing product visual →
FAQ. Screenshot QA was run at 1440/1000/390 after correcting a local port
collision and a GitHub Pages base-path issue in Starlight asset URLs. Fixes
included mobile header wrapping, stage containment, repeated screenshot
replacement, and cropped wide shots.

Documentation framework decision: “Bloom” was ambiguous in search results
(several unrelated projects). Astro Starlight was adopted instead because it
is a maintained documentation framework, builds static output, supports
search/sidebar/theme/accessibility primitives, and merges cleanly into the
existing GitHub Pages deployment. The Starlight site lives in
`web/docs-site/`; `npm run build` builds it and merges output to
`dist/docs/`, replacing the former React `docs.html` development stub at the
published `/docs/` route.
