# Web architecture

Stack (unchanged from the working site, deliberately): React 18 + Vite 6 + TypeScript,
multi-page build (14 HTML entries), deployed as static files to GitHub Pages.

- `web/src/site/content.ts` — single source of truth for every fact/number/release. Pages import it;
  update numbers there and everywhere follows.
- `web/src/site/tokens.css` — design tokens (light/dark/system). `site.css` uses tokens only.
- `web/src/site/Layout.tsx` — header (mega menus, theme toggle, mobile drawer), footer, PageShell.
- `web/src/site/App.tsx` — page registry; `web/src/entry.tsx` mounts/hydrates the right page.
- `web/src/site/render-server.tsx` + `web/tools/prerender.mjs` — build-time prerender:
  `npm run build` = `tsc --noEmit && vite build && node tools/prerender.mjs`.
  Every page ships static HTML (usable before JS / with JS disabled); the client bundle hydrates it.
- `web/public/` — images, `robots.txt`, `sitemap.xml` (regenerate when routes change).
- Hero demo: vendored Stageshow kit (`web/src/kit`, MIT, see its LICENSE) + `AerisHero`.

Adding a route: create `src/pages/<name>.tsx` (`mount('<name>')`), `<name>.html`, register in
`App.tsx`, `vite.config.ts`, `tools/prerender.mjs`, sitemap, and nav/footer.
