import { Landing } from './Landing'
import { Download } from './Download'
import {
  About, Architecture, Changelog, Community, Docs, Features,
  License, NotFound, Performance, Privacy, Roadmap, Security,
} from './Pages'
import type { PageId } from './Layout'

const PAGES: Record<PageId, () => JSX.Element> = {
  home: Landing,
  features: Features,
  performance: Performance,
  security: Security,
  architecture: Architecture,
  download: Download,
  changelog: Changelog,
  docs: Docs,
  roadmap: Roadmap,
  community: Community,
  about: About,
  privacy: Privacy,
  license: License,
  '404': NotFound,
}

export function App({ page }: { page: PageId }) {
  const C = PAGES[page]
  return <C />
}
