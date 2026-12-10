import { useEffect, useRef, useState, type ReactNode } from 'react'
import { REPO_URL, STATUS_URL, VERSION } from './content'

export type PageId =
  | 'home' | 'features' | 'performance' | 'security' | 'architecture'
  | 'download' | 'changelog' | 'docs' | 'roadmap' | 'community'
  | 'about' | 'privacy' | 'license' | '404'

type MenuItem = { href: string; title: string; desc: string; page?: PageId }
type Menu = { id: string; label: string; items: MenuItem[] }

const MENUS: Menu[] = [
  {
    id: 'product',
    label: 'Product',
    items: [
      { href: './', title: 'Overview', desc: 'Why Aeris exists and what it does', page: 'home' },
      { href: 'features.html', title: 'Features', desc: 'What the engine does today', page: 'features' },
      { href: 'performance.html', title: 'Performance', desc: 'Memory model and measured results', page: 'performance' },
      { href: 'security.html', title: 'Security', desc: 'Isolation model and honest limitations', page: 'security' },
      { href: 'architecture.html', title: 'Architecture', desc: 'Process model and subsystems', page: 'architecture' },
    ],
  },
  {
    id: 'download',
    label: 'Download',
    items: [
      { href: 'download.html', title: 'Download Aeris', desc: 'Linux packages, checksums, install steps', page: 'download' },
      { href: 'download.html#windows', title: 'Windows', desc: 'Not available yet — what will ship first', page: 'download' },
      { href: 'changelog.html', title: 'Changelog', desc: 'Release history and known issues', page: 'changelog' },
    ],
  },
  {
    id: 'resources',
    label: 'Resources',
    items: [
      { href: 'docs.html', title: 'Documentation', desc: 'Build, run and understand Aeris', page: 'docs' },
      { href: 'roadmap.html', title: 'Roadmap', desc: 'Implemented, in progress, proposed', page: 'roadmap' },
      { href: 'community.html', title: 'Community', desc: 'Contributing and reporting issues', page: 'community' },
      { href: STATUS_URL, title: 'Implementation status', desc: 'Facts, denominators, deviations' },
    ],
  },
]

function Logo() {
  return (
    <span className="brand">
      <img src="img/aeris.svg" width="24" height="24" alt="" />
      <span>Aeris</span>
    </span>
  )
}

export function Header({ current }: { current: PageId }) {
  const [open, setOpen] = useState<string | null>(null)
  const [mobile, setMobile] = useState(false)
  const [theme, setTheme] = useState<string>(() =>
    typeof document !== 'undefined' ? (document.documentElement.dataset.theme ?? 'system') : 'system',
  )
  const ref = useRef<HTMLElement>(null)
  const btnRefs = useRef<Record<string, HTMLButtonElement | null>>({})

  useEffect(() => {
    if (!open && !mobile) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        const was = open
        setOpen(null)
        setMobile(false)
        if (was) btnRefs.current[was]?.focus()
      }
    }
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(null)
    }
    document.addEventListener('keydown', onKey)
    document.addEventListener('mousedown', onDown)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('mousedown', onDown)
    }
  }, [open, mobile])

  const cycleTheme = () => {
    const next = theme === 'system' ? 'light' : theme === 'light' ? 'dark' : 'system'
    setTheme(next)
    const root = document.documentElement
    if (next === 'system') {
      delete root.dataset.theme
      try { localStorage.removeItem('aeris-theme') } catch { /* private mode */ }
    } else {
      root.dataset.theme = next
      try { localStorage.setItem('aeris-theme', next) } catch { /* private mode */ }
    }
  }

  return (
    <header className="site-header" ref={ref}>
      <div className="site-header__inner">
        <a className="site-header__brand" href="./" aria-label="Aeris home">
          <Logo />
        </a>
        <nav className="site-nav" aria-label="Main">
          {MENUS.map((menu) => (
            <span className="site-nav__group" key={menu.id}>
              <button
                type="button"
                className="site-nav__btn"
                ref={(el) => { btnRefs.current[menu.id] = el }}
                aria-expanded={open === menu.id}
                aria-haspopup="true"
                onClick={() => setOpen(open === menu.id ? null : menu.id)}
                onMouseEnter={() => open && setOpen(menu.id)}
              >
                {menu.label}
                <span className="site-nav__chev" aria-hidden="true">▾</span>
              </button>
              {open === menu.id && (
                <span className="mega" role="menu" aria-label={menu.label}>
                  {menu.items.map((item) => (
                    <a
                      key={item.href + item.title}
                      href={item.href}
                      role="menuitem"
                      className="mega__item"
                      aria-current={item.page && item.page === current ? 'page' : undefined}
                      onClick={() => setOpen(null)}
                    >
                      <span className="mega__title">{item.title}</span>
                      <span className="mega__desc">{item.desc}</span>
                    </a>
                  ))}
                </span>
              )}
            </span>
          ))}
          <a className="site-nav__link" href={REPO_URL}>Source</a>
        </nav>
        <span className="site-header__actions">
          <button
            type="button"
            className="theme-btn"
            onClick={cycleTheme}
            aria-label={`Theme: ${theme}. Activate to change theme.`}
            title={`Theme: ${theme}`}
          >
            {theme === 'dark' ? '☀' : '☾'}<span className="theme-btn__label">{theme}</span>
          </button>
          <a className="btn btn--dark btn--sm" href="download.html">Download</a>
          <button
            type="button"
            className="burger"
            aria-expanded={mobile}
            aria-label={mobile ? 'Close menu' : 'Open menu'}
            onClick={() => setMobile(!mobile)}
          >
            {mobile ? '✕' : '☰'}
          </button>
        </span>
      </div>
      {mobile && (
        <nav className="mobile-nav" aria-label="Main">
          {MENUS.map((menu) => (
            <details key={menu.id} open>
              <summary>{menu.label}</summary>
              {menu.items.map((item) => (
                <a key={item.href + item.title} href={item.href}>{item.title}</a>
              ))}
            </details>
          ))}
          <a href={REPO_URL}>Source</a>
          <a href="download.html">Download Aeris</a>
        </nav>
      )}
    </header>
  )
}

export function Footer() {
  return (
    <footer className="site-footer">
      <div className="site-footer__grid">
        <div className="site-footer__brand">
          <Logo />
          <p>
            An independent web browser written from scratch in Rust — its own HTML parser, CSS
            engine, layout, JavaScript engine and renderer sandbox.
          </p>
          <p className="site-footer__ver">Developer preview {VERSION} · Linux x86_64</p>
        </div>
        <nav aria-label="Product">
          <h3>Product</h3>
          <a href="features.html">Features</a>
          <a href="performance.html">Performance</a>
          <a href="security.html">Security</a>
          <a href="architecture.html">Architecture</a>
        </nav>
        <nav aria-label="Download">
          <h3>Download</h3>
          <a href="download.html">Linux packages</a>
          <a href="download.html#windows">Windows status</a>
          <a href="changelog.html">Changelog</a>
        </nav>
        <nav aria-label="Resources">
          <h3>Resources</h3>
          <a href="docs.html">Documentation</a>
          <a href="roadmap.html">Roadmap</a>
          <a href={STATUS_URL}>Implementation status</a>
          <a href="community.html">Community</a>
        </nav>
        <nav aria-label="Project">
          <h3>Project</h3>
          <a href="about.html">About</a>
          <a href="privacy.html">Privacy</a>
          <a href="license.html">License</a>
          <a href={`${REPO_URL}/issues`}>Report an issue</a>
        </nav>
      </div>
      <div className="site-footer__base">
        <p>
          Aeris is an independent project. No project license has been chosen yet, so all rights are
          reserved for now; third-party crate licenses ship with each download.
        </p>
        <a href={REPO_URL}>github.com/RavaniRoshan/aeris</a>
      </div>
    </footer>
  )
}

export function PageShell({ current, title, children }: { current: PageId; title?: string; children: ReactNode }) {
  return (
    <>
      <a className="skip-link" href="#main">Skip to content</a>
      <Header current={current} />
      <main id="main" tabIndex={-1}>
        {children}
      </main>
      <Footer />
    </>
  )
}
