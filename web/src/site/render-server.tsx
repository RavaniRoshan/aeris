import { renderToString } from 'react-dom/server'
import { App } from './App'
import type { PageId } from './Layout'

export function render(page: PageId): string {
  return renderToString(<App page={page} />)
}
