// Build-time prerender: render every page to static HTML (usable before JS),
// then the client bundle hydrates. Run after `vite build`:
//   node tools/prerender.mjs
// Uses react-dom/server from the bundle's own node_modules via a Vite SSR build.
import { build } from 'vite'
import { readFileSync, writeFileSync, readdirSync } from 'node:fs'
import { dirname, resolve, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const pages = ['home','features','performance','security','architecture','download','changelog','docs','roadmap','community','about','privacy','license','404']
const fileFor = {
  home: 'index.html', features: 'features.html', performance: 'performance.html',
  security: 'security.html', architecture: 'architecture.html', download: 'download.html',
  changelog: 'changelog.html', docs: 'docs.html', roadmap: 'roadmap.html',
  community: 'community.html', about: 'about.html', privacy: 'privacy.html',
  license: 'license.html', '404': '404.html',
}

const ssrOut = resolve(root, 'node_modules/.cache/aeris-ssr')
await build({
  root,
  logLevel: 'warn',
  ssr: { noExternal: true },
  build: {
    ssr: resolve(root, 'src/site/render-server.tsx'),
    outDir: ssrOut,
    emptyOutDir: true,
    rollupOptions: { external: [] },
  },
})
const mod = await import(join(ssrOut, 'render-server.js'))
const dist = resolve(root, 'dist')
for (const page of pages) {
  const file = fileFor[page]
  const htmlPath = join(dist, file)
  let html = readFileSync(htmlPath, 'utf8')
  const body = mod.render(page)
  html = html.replace('<div id="root"></div>', `<div id="root">${body}</div>`)
  writeFileSync(htmlPath, html)
  console.log('prerendered', file, body.length, 'bytes')
}
