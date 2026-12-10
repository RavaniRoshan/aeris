import { useEffect, useRef, useState, type ReactNode } from 'react'
import { REPO_URL, STATUS_URL } from './data'

type MenuId = 'product' | 'download' | 'resources' | null

const MENUS: Record<Exclude<MenuId, null>, { label: string; links: [string, string][] }> = {
  product: {
    label: 'Product',
    links: [
      ['./#inside', 'What is inside'],
      ['./#passes', 'Conformance results'],
      ['./#limits', 'Limitations'],
      [STATUS_URL, 'Implementation status'],
    ],
  },
  download: {
    label: 'Download',
    links: [
      ['download.html', 'Linux x86_64 (tarball + .deb)'],
      ['download.html#windows', 'Windows (preview)'],
      [`${REPO_URL}/releases`, 'All releases'],
    ],
  },
  resources: {
    label: 'Resources',
    links: [
      [STATUS_URL, 'Status document'],
      [`${REPO_URL}/blob/main/docs/benchmarks.md`, 'Benchmarks'],
      [`${REPO_URL}/blob/main/README.md`, 'README'],
      [`${REPO_URL}/issues`, 'Issue tracker'],
    ],
  },
}

export function Header({ current }: { current: 'home' | 'download' }) {
  const [open, setOpen] = useState<MenuId>(null)
  const [mobileOpen, setMobileOpen] = useState(false)
  const rootRef = useRef<HTMLElement>(null)

  useEffect(() => {
    if (!open && !mobileOpen) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setOpen(null)
        setMobileOpen(false)
      }
    }
    const onClick = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(null)
      }
    }
    document.addEventListener('keydown', onKey)
    document.addEventListener('mousedown', onClick)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('mousedown', onClick)
    }
  }, [open, mobileOpen])

  const toggle = (id: Exclude<MenuId, null>) => setOpen((o) => (o === id ? null : id))

  return (
    <header className="bar" ref={rootRef}>
      <a className="bar__name" href="./">
        <img src="img/aeris.svg" width="22" height="22" alt="" />
        Aeris
      </a>
      <nav className="bar__nav" aria-label="Main">
        {(Object.entries(MENUS) as [Exclude<MenuId, null>, (typeof MENUS)[Exclude<MenuId, null>]][]).map(
          ([id, menu]) => (
            <span className="bar__menu" key={id}>
              <button
                type="button"
                className="bar__menu-btn"
                aria-expanded={open === id}
                aria-haspopup="true"
                onClick={() => toggle(id)}
              >
                {menu.label} <span aria-hidden="true">{open === id ? '▴' : '▾'}</span>
              </button>
              {open === id && (
                <span className="bar__panel" role="menu">
                  {menu.links.map(([href, text]) => (
                    <a key={href + text} href={href} role="menuitem" onClick={() => setOpen(null)}>
                      {text}
                    </a>
                  ))}
                </span>
              )}
            </span>
          ),
        )}
        <a href="download.html" aria-current={current === 'download' ? 'page' : undefined}>
          Download
        </a>
        <a href={REPO_URL}>Source</a>
      </nav>
      <button
        type="button"
        className="bar__burger"
        aria-expanded={mobileOpen}
        aria-label={mobileOpen ? 'Close menu' : 'Open menu'}
        onClick={() => setMobileOpen(!mobileOpen)}
      >
        {mobileOpen ? '✕' : '☰'}
      </button>
      {mobileOpen && (
        <nav className="bar__mobile" aria-label="Main">
          <a href="./">Home</a>
          <a href="download.html">Download</a>
          <a href="./#inside">What is inside</a>
          <a href="./#passes">Conformance results</a>
          <a href={STATUS_URL}>Status</a>
          <a href={REPO_URL}>Source</a>
        </nav>
      )}
    </header>
  )
}

export function Footer({ children }: { children?: ReactNode }) {
  return (
    <footer className="foot">
      {children}
      <nav className="foot__cols" aria-label="Footer">
        <div>
          <h3>Product</h3>
          <a href="./#inside">What is inside</a>
          <a href="./#passes">Conformance</a>
          <a href="./#limits">Limitations</a>
        </div>
        <div>
          <h3>Download</h3>
          <a href="download.html">Linux x86_64</a>
          <a href="download.html#windows">Windows (preview)</a>
          <a href={`${REPO_URL}/releases`}>All releases</a>
        </div>
        <div>
          <h3>Project</h3>
          <a href={STATUS_URL}>Status</a>
          <a href={`${REPO_URL}/blob/main/docs/benchmarks.md`}>Benchmarks</a>
          <a href={`${REPO_URL}/issues`}>Issues</a>
        </div>
      </nav>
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
