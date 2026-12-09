import type { ReactNode } from 'react'
import { REPO_URL, STATUS_URL } from './data'

export function Header({ current }: { current: 'home' | 'download' }) {
  return (
    <header className="bar">
      <a className="bar__name" href="./">
        <img src="img/aeris.svg" width="22" height="22" alt="" />
        Aeris
      </a>
      <nav className="bar__nav" aria-label="Main">
        <a href="download.html" aria-current={current === 'download' ? 'page' : undefined}>
          Download
        </a>
        <a href={STATUS_URL}>Status</a>
        <a href={REPO_URL}>Source</a>
      </nav>
    </header>
  )
}

export function Footer({ children }: { children?: ReactNode }) {
  return (
    <footer className="foot">
      {children}
      <p>
        Aeris is an independent project. No license has been chosen yet, so all rights are reserved for now. Third-party crate licenses ship with each
        download.
      </p>
      <p>
        <a href={REPO_URL}>github.com/RavaniRoshan/aeris</a>
      </p>
    </footer>
  )
}
