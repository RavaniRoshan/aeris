# Aeris web design system

## Point of view

Aeris is a browser built by engineers, in the open, that treats memory as a first-class citizen.
The site should feel like an engineering journal crossed with a product launch: warm paper,
editorial type at large scale, hairline rules, and the real product rendered large. One memorable
element — the oversized product screenshot bleeding off the hero — carries the page; everything
else stays quiet and disciplined. Teal (`#176C65`) is the brand accent carried over from the
browser chrome; it appears only for actions and true highlights, never as decoration.

## Tokens (CSS custom properties in `web/src/site/tokens.css`)

Light: paper `#FAF9F6`, surface `#FFFFFF`, ink `#17212B`, muted `#5A6774`, line `#E3E6E4`,
accent `#176C65`, accent-ink `#0E4A45`, on-accent `#FFFFFF`, dark-section `#10141A`.
Dark: paper `#0E1218`, surface `#161C24`, ink `#E8EDF2`, muted `#9AA7B4`, line `#26303C`,
accent `#4FD1B5` (lightened for AA on dark), accent-ink `#06251F`.

Type: display/body = system stack tuned for editorial feel (`-apple-system`/`Segoe UI`/`Inter`
fallback chain, no webfont download — performance budget + offline principle); mono = system mono
for data/numbers. Scale: display `clamp(2.75rem, 6vw, 5rem)`, h2 `clamp(1.9rem, 3.4vw, 2.75rem)`,
body 1.0625rem/1.65, measure ≤ 68ch.

Space: 4px grid; section padding `clamp(4rem, 9vw, 8rem)` vertical; container 72rem; radii:
buttons/pills full, cards 18px, panels 12px. Motion: 160–240ms ease-out reveals (transform/opacity
only), disabled under `prefers-reduced-motion`; no continuous animation except the hero demo kit.

## Components

`Layout` (skip link, header with mega menu + theme toggle, footer), `Button`, `Section`,
`BrowserFrame` (product screenshot in chrome frame), `Stat` (measured numbers only), `Cards`,
`Accordion`, `DownloadCard`, `ChangelogRow`, `DocNav`, `EmptyState`. All interactive components:
visible focus ring (3px accent outline), aria-expanded/controls on menus, Escape handling,
focus return.

## Theme

`data-theme="light|dark"` on `<html>`, resolved inline before first paint from
`localStorage('aeris-theme')` or `prefers-color-scheme`. Toggle in header cycles system→light→dark
and persists explicit choice.

## Imagery

Real screenshots captured from the running/classic Aeris builds in this repo
(`aeris-headless render` of fixtures and of the site itself), plus the Stageshow hero demo
(captioned as illustration). No stock imagery, no fabricated UI.
