import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = dirname(fileURLToPath(import.meta.url))

// Served from https://<owner>.github.io/aeris/, so assets use relative URLs.
const pages = [
  'index', 'features', 'performance', 'security', 'architecture',
  'download', 'changelog', 'docs', 'roadmap', 'community',
  'about', 'privacy', 'license', '404',
]
export default defineConfig({
  base: './',
  plugins: [react()],
  build: {
    rollupOptions: {
      input: Object.fromEntries(
        pages.map((p) => [p, resolve(__dirname, `${p}.html`)]),
      ),
    },
  },
})
