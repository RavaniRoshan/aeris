# Web deployment

Primary: GitHub Pages via `.github/workflows/pages.yml` (build `web/`, deploy `web/dist/`).
Live at https://ravaniroshan.github.io/aeris/ .

The site is fully static (prerendered HTML + JS bundles, relative asset URLs via `base: './'`), so
it also deploys unchanged to any static host:

```bash
cd web && npm ci && npm run build          # outputs web/dist/
# then serve/copy web/dist/ to: Cloudflare Pages, Netlify, any nginx/Caddy root, S3, etc.
```

No environment variables, database, paid service or card are required. The only runtime external
request is the GitHub Releases API lookup on older download flows; the current download page uses
the build-time release manifest in `web/src/site/content.ts` and needs no network at runtime.

Rollback: revert the commit; Pages redeploys from `main`. The previous working tree remains intact
in git history.
