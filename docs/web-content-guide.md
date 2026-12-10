# Web content guide

Rules that keep the site honest (enforced by review, not tooling):

1. Numbers come from recorded runs (`docs/implementation-status.md`, `docs/v2/evidence/`).
   Update `web/src/site/content.ts`, never hardcode figures in components.
2. Never list a capability the engine does not have. Unsupported = said so, in place.
3. No fabricated releases: changelog entries require a real published artifact (version, date,
   filename, size). Windows/macOS cards say "not available yet" until artifacts exist.
4. No testimonials, logos, download counts or comparative claims without a measured,
   reproducible benchmark on record.
5. Screenshots must be real renders (`aeris-headless render` or the desktop `--smoke` path);
   illustrations (hero demo) are captioned as illustrations.
6. Plain language, sentence case, active voice. One job per element.
