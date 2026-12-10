import { StrictMode } from 'react'
import { createRoot, hydrateRoot } from 'react-dom/client'
import './site/site.css'
import { App } from './site/App'
import type { PageId } from './site/Layout'

export function mount(page: PageId) {
  const el = document.getElementById('root')!
  const tree = (
    <StrictMode>
      <App page={page} />
    </StrictMode>
  )
  // Prerendered pages ship static HTML inside #root; hydrate when present.
  if (el.firstElementChild) {
    hydrateRoot(el, tree)
  } else {
    createRoot(el).render(tree)
  }
}
