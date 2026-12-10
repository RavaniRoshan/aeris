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

const TOP_LINKS: { href: string; label: string }[] = [
  { href: 'features.html', label: 'Features' },
  { href: 'architecture.html', label: 'Architecture' },
  { href: 'roadmap.html', label: 'Roadmap' },
  { href: 'community.html', label: 'Community' },
  { href: 'changelog.html', label: 'Changelog' },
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
      <div className="site-topbar">
        <div className="site-header__inner">
          <a className="site-header__brand site-header__brand--top" href="./" aria-label="Aeris home">
            <Logo />
          </a>
          <nav className="site-nav site-nav--top" aria-label="Project">
            {TOP_LINKS.map((l) => (
              <a key={l.href + l.label} className="site-nav__toplink" href={l.href}>{l.label}</a>
            ))}
          </nav>
        </div>
      </div>
      <div className="site-productbar">
        <div className="site-header__inner">
          <span className="product-word" aria-hidden="true">aeris</span>
          <a className="visually-hidden" href="./">Aeris overview</a>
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
            <a className="btn btn--dark btn--sm" href="download.html">Download Aeris</a>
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
            <p className="site-footer__ver">Developer preview {VERSION} · Linux x86_64</p>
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
        <div className="site-footer__rule" aria-hidden="true" />
        <div className="site-footer__social">
          <a href={REPO_URL} aria-label="GitHub repository">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56v-2.17c-3.2.7-3.87-1.36-3.87-1.36-.52-1.33-1.28-1.69-1.28-1.69-1.04-.71.08-.7.08-.7 1.15.08 1.76 1.19 1.76 1.19 1.03 1.76 2.69 1.25 3.35.96.1-.75.4-1.25.73-1.54-2.55-.29-5.23-1.28-5.23-5.68 0-1.26.45-2.28 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.17 1.18a11 11 0 0 1 5.78 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.83 1.19 3.09 0 4.41-2.69 5.38-5.25 1.28 1.06.55 2.24 0 1.6-.01 3.2 0 .3.21.67.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5Z"/></svg>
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
          <p>Copyright © 2026 Aeris contributors.</p>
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
