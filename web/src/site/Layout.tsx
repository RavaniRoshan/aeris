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
      <img src="img/aeris.svg" width="22" height="22" alt="" />
      <span>aeris<b className="brand__dot">.</b></span>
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
          <a className="site-nav__link site-nav__link--docs" href="docs.html">Documentation</a>
          <button
            type="button"
            className="theme-btn"
            onClick={cycleTheme}
            aria-label={`Theme: ${theme}. Activate to change theme.`}
            title={`Theme: ${theme}`}
          >
            {theme === 'dark' ? '☀' : '☾'}<span className="theme-btn__label">{theme}</span>
          </button>
          <a className="btn btn--dark btn--sm" href="download.html">Download v{VERSION}</a>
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
          <a href="docs.html">Documentation</a>
          <a href="download.html">Download Aeris</a>
        </nav>
      )}
      <div className="site-statusbar" aria-label="Release status">
        <div className="site-header__inner site-statusbar__inner">
          <span>DEV PREVIEW {VERSION}</span>
          <span>LINUX x86_64</span>
          <span>LOCAL FILES + LOOPBACK ONLY</span>
          <span className="site-statusbar__right">92,738 CONFORMANCE RUNS PASSING · WINDOWS/MACOS NOT SHIPPED</span>
        </div>
      </div>
    </header>
  )
}

type FootGroup = { title: string; label: string; links: { href: string; label: string }[] }
const FOOT_GROUPS: FootGroup[] = [
  {
    title: 'Product', label: 'Product',
    links: [
      { href: './', label: 'Overview' },
      { href: 'features.html', label: 'Features' },
      { href: 'performance.html', label: 'Performance' },
      { href: 'security.html', label: 'Security' },
      { href: 'architecture.html', label: 'Architecture' },
    ],
  },
  {
    title: 'Download', label: 'Download',
    links: [
      { href: 'download.html', label: 'Linux packages' },
      { href: 'download.html#windows', label: 'Windows status' },
      { href: 'changelog.html', label: 'Changelog' },
    ],
  },
  {
    title: 'Resources', label: 'Resources',
    links: [
      { href: 'docs.html', label: 'Documentation' },
      { href: 'roadmap.html', label: 'Roadmap' },
      { href: STATUS_URL, label: 'Implementation status' },
      { href: 'community.html', label: 'Community' },
    ],
  },
  {
    title: 'Project', label: 'Project',
    links: [
      { href: 'about.html', label: 'About' },
      { href: 'privacy.html', label: 'Privacy' },
      { href: 'license.html', label: 'License' },
      { href: `${REPO_URL}/issues`, label: 'Report an issue' },
    ],
  },
]

export function Footer() {
  return (
    <footer className="site-footer">
      <div className="wrap">
        <div className="site-footer__grid">
          <div className="site-footer__brand">
            <Logo />
            <p>
              An independent web browser written from scratch in Rust — its own HTML parser, CSS
              engine, layout, JavaScript engine and renderer sandbox.
            </p>
            <p className="site-footer__ver">Developer preview {VERSION} · Linux x86_64 · loopback only</p>
          </div>
          {FOOT_GROUPS.map((g) => (
            <nav key={g.title} aria-label={g.label}>
              <h3>{g.title}</h3>
              {g.links.map((l) => (
                <a key={l.href + l.label} href={l.href}>{l.label}</a>
              ))}
            </nav>
          ))}
        </div>
        <div className="site-footer__social">
          <a href={REPO_URL} aria-label="GitHub repository">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 .3a12 12 0 0 0-3.8 23.4c.6.1.8-.3.8-.6v-2.2c-3.3.7-4-1.6-4-1.6-.5-1.4-1.3-1.7-1.3-1.7-1.1-.8.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1.1 1.8 2.8 1.3 3.5 1 .1-.8.4-1.3.7-1.6-2.7-.3-5.5-1.3-5.5-5.9 0-1.3.5-2.4 1.2-3.2-.1-.3-.5-1.5.1-3.2 0 0 1-.3 3.3 1.2a11.5 11.5 0 0 1 6 0c2.3-1.5 3.3-1.2 3.3-1.2.6 1.7.2 2.9.1 3.2.8.8 1.2 1.9 1.2 3.2 0 4.6-2.8 5.6-5.5 5.9.4.4.8 1.1.8 2.2v3.3c0 .3.2.7.8.6A12 12 0 0 0 12 .3Z"/></svg>
          </a>
          <span className="site-footer__status">Developer preview {VERSION}</span>
          <a className="site-footer__repo" href={REPO_URL}>github.com/RavaniRoshan/aeris</a>
        </div>
        <div className="site-footer__legal">
          <a href="privacy.html">Privacy</a>
          <a href="license.html">License</a>
          <a href={STATUS_URL}>Implementation status</a>
          <span>
            Aeris is an independent project. No project license has been chosen yet, so all rights
            are reserved for now; third-party crate licenses ship with each download.
          </span>
        </div>
        <div className="site-footer__base">
          <p>© 2026 Aeris contributors.</p>
          <p>Built in Rust, from scratch.</p>
        </div>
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
