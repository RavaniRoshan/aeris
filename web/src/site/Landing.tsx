import { useState } from 'react'
import { AerisHero } from '../hero/AerisHero'
import { GovernorStage } from '../stages/GovernorStage'
import { ProcessStage } from '../stages/ProcessStage'
import { SuitesStage } from '../stages/SuitesStage'
import { PageShell } from './Layout'
import { LIMITS, PARTS, REPO_URL, RELEASES, STATUS_URL, SUITES, fmt, VERSION } from './content'

const RELEASE = RELEASES[0]
const LINUX_ARTS = RELEASE.artifacts.filter((a) => a.platform === 'linux')
const linuxTar = LINUX_ARTS[0]
const linuxDeb = LINUX_ARTS.find((a) => a.filename.endsWith('.deb')) ?? LINUX_ARTS[1]
const mb = (n?: number) => (n ? `${(n / 1048576).toFixed(1)} MB` : '')

const COMPARE_TABS = ['Your current browser', 'Chrome', 'Firefox', 'Safari'] as const
type CmpTab = (typeof COMPARE_TABS)[number]

const COMPARE_ROWS: Record<CmpTab, { label: string; aeris: string; other: string }[]> = {
  'Your current browser': [
    { label: 'What runs the page', aeris: 'Its own Rust engine — parser, layout, JavaScript', other: 'A shared third-party engine underneath' },
    { label: 'Tab memory', aeris: 'Budgeted per tab; idle tabs trim, then hibernate', other: 'Grows until the machine runs out' },
    { label: 'If a tab is compromised', aeris: 'Contained to that tab’s sandboxed process', other: 'Depends on the vendor’s sandbox' },
    { label: 'Conformance evidence', aeris: '92,738 passing runs, every denominator pinned', other: 'Not published per build' },
  ],
  Chrome: [
    { label: 'Engine', aeris: 'Original Rust engine, built for this project', other: 'Blink + V8' },
    { label: 'Tab memory', aeris: 'Governor trims and hibernates background tabs', other: 'Per-site process model, no user-visible budget' },
    { label: 'Open-source license', aeris: 'Not chosen yet — stated plainly', other: 'BSD-3-Clause' },
    { label: 'Status today', aeris: 'Developer preview, Linux only, loopback pages', other: 'Stable on every platform' },
  ],
  Firefox: [
    { label: 'Engine', aeris: 'Original Rust engine, built for this project', other: 'Gecko (SpiderMonkey)' },
    { label: 'Tab memory', aeris: 'Governor trims and hibernates background tabs', other: 'Tab discarding under browser control' },
    { label: 'Open-source license', aeris: 'Not chosen yet — stated plainly', other: 'MPL-2.0' },
    { label: 'Status today', aeris: 'Developer preview, Linux only, loopback pages', other: 'Stable on every platform' },
  ],
  Safari: [
    { label: 'Engine', aeris: 'Original Rust engine, built for this project', other: 'WebKit (JavaScriptCore)' },
    { label: 'Tab memory', aeris: 'Governor trims and hibernates background tabs', other: 'Memory managed by the OS and the engine' },
    { label: 'Open-source license', aeris: 'Not chosen yet — stated plainly', other: 'LGPL / BSD mixture' },
    { label: 'Status today', aeris: 'Developer preview, macOS only, loopback pages', other: 'Stable on Apple platforms' },
  ],
}

const FAQ_ITEMS: { q: string; a: string }[] = [
  {
    q: 'Can Aeris browse the web yet?',
    a: 'Not yet. It opens local files and servers on your own machine only. Internet access stays disabled until the online security gate is met — per-OS sandbox evidence first, claims second.',
  },
  {
    q: 'Is it Chromium under the hood?',
    a: 'No. The HTML parser, CSS engine, layout, JavaScript engine (with GC), DOM and renderer sandbox are original Rust code in this repository. Forbidden by policy: CEF, Chromium, Blink, V8, Gecko, Servo, WebKit and system WebViews in the shipped runtime.',
  },
  {
    q: 'Which platforms can I run it on?',
    a: 'Linux x86_64 with X11 or XWayland today. Windows and macOS have no windowing or sandbox adapter yet — CI verifies on every push that they fail closed instead of half-working.',
  },
  {
    q: 'How is memory treated differently?',
    a: 'Memory is budgeted per tab and per process, and most of it is treated as reclaimable. A governor samples each tab, trims caches first, then hibernates idle tabs — revalidating protection (foreground, unsaved input, pinned) before every action. Your current tab is never touched automatically.',
  },
  {
    q: 'Is it audited and signed?',
    a: 'No. No independent security audit has happened and release packages are unsigned. When Windows builds ship they will be unsigned previews first.',
  },
  {
    q: 'What license is the project under?',
    a: 'None chosen yet (owner decision, recorded in Cargo.toml) — all rights reserved until one is adopted. Third-party crate licenses ship with each download in an SBOM.',
  },
]

function Compare() {
  const [tab, setTab] = useState<CmpTab>('Your current browser')
  const rows = COMPARE_ROWS[tab]
  return (
    <div>
      <div className="cmp__tabs" role="tablist" aria-label="Compare Aeris with">
        {COMPARE_TABS.map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            className={`chip${tab === t ? ' chip--active' : ''}`}
            onClick={() => setTab(t)}
          >
            {t}
          </button>
        ))}
      </div>
      <div className="cmp__panel">
        <table className="cmp__table">
          <thead>
            <tr>
              <th scope="col"><span className="visually-hidden">Criterion</span></th>
              <th scope="col" className="cmp__aeris">
                <span className="cmp__brand">
                  <img src="img/aeris.svg" width="20" height="20" alt="" /> Aeris
                </span>
              </th>
              <th scope="col">{tab}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.label}>
                <th scope="row">{r.label}</th>
                <td className="cmp__aeris">{r.aeris}</td>
                <td>{r.other}</td>
              </tr>
            ))}
            <tr>
              <th scope="row"><span className="visually-hidden">Action</span></th>
              <td className="cmp__aeris cmp__cta">
                <a className="btn btn--dark btn--sm" href="download.html">Download Aeris</a>
              </td>
              <td aria-hidden="true" />
            </tr>
          </tbody>
        </table>
      </div>
      <p className="muted" style={{ marginTop: '1rem' }}>
        Comparison describes architecture and public status, not benchmark results. Aeris is a
        developer preview; the established browsers are stable products — that gap is stated, not
        hidden.
      </p>
    </div>
  )
}

export function Landing() {
  return (
    <PageShell current="home">
      {/* ---------- hero ---------- */}
      <section className="hero" aria-labelledby="hero-title">
        <div className="wrap">
          <h1 id="hero-title" className="hero__title">
            A browser engineered
            <span className="hl-pixel">differently.</span>
          </h1>
          <p className="lede" style={{ marginTop: '1.5rem' }}>
            Aeris is an independent browser built from scratch in Rust — its own HTML parser, CSS
            engine, layout, JavaScript engine and renderer sandbox at work on local pages, with
            memory budgeted per tab instead of left to grow.
          </p>
          <div className="hero__actions">
            <a className="btn btn--dark" href="download.html">Download for Linux</a>
            <a className="btn btn--ghost" href="#governor">See it work</a>
          </div>
          <p className="hero__note muted">
            Developer preview {VERSION}. Opens local pages and servers on your own machine only —
            Internet access stays disabled until the online security gate is met.
          </p>
        </div>
        <div className="hero__paint" aria-hidden="true">
          <figure className="hero__shot">
            <AerisHero />
          </figure>
        </div>
        <p className="wrap muted hero__caption">
          Illustration built from the desktop shell&rsquo;s real chrome, new-tab page and renderer
          diagnostics. Each new tab starts its own sandboxed renderer process.
        </p>
      </section>

      {/* ---------- governor feature ---------- */}
      <section className="section" id="governor" aria-labelledby="governor-title">
        <div className="wrap">
          <div className="sec-head">
            <h2 id="governor-title">
              Memory is a budget,
              <span className="hl-pixel">not a surprise.</span>
            </h2>
            <p className="sec-head__aside">
              Browsers let tabs grow until the machine runs out. Aeris accounts for memory per tab
              — and treats most of it as reclaimable.
            </p>
          </div>
          <div className="grid-2">
            <article className="fcard">
              <h3>Pressure rises. Idle tabs give back.</h3>
              <div className="fcard__stage fcard__stage--bleed">
                <GovernorStage />
              </div>
              <p>
                The governor samples every tab&rsquo;s private memory. Under pressure it trims
                reconstructible caches first, then hibernates the least-recently-used tabs —
                rechecking protection before every action.
              </p>
              <p className="muted">
                Foreground tabs, unsaved form input and pinned tabs are never touched
                automatically. Decisions expire after 10 seconds and are journaled locally.
              </p>
            </article>
            <article className="fcard">
              <h3>One process per tab. Nothing shared.</h3>
              <div className="fcard__stage fcard__stage--bleed">
                <ProcessStage />
              </div>
              <p>
                Page content never runs in the browser process. Each tab is its own renderer under
                seccomp and namespaces, with no network or filesystem access of its own.
              </p>
              <p className="muted">
                If the sandbox cannot be established, the tab does not run. Fonts, subresources,
                cookies and storage are brokered by the browser process under policy.
              </p>
            </article>
          </div>
        </div>
      </section>

      {/* ---------- budget story ---------- */}
      <section className="section section--story" aria-labelledby="story-title">
        <div className="wrap story__inner">
          <div className="story__copy">
            <h2 id="story-title">
              Built to stay
              <span className="hl-pixel">small.</span>
            </h2>
            <ul className="story__list">
              <li>
                <strong>Trim before you freeze.</strong> Raster caches are reconstructible, so
                they go first. Hibernate keeps URL, history and scroll — the tab is restored,
                not lost.
              </li>
              <li>
                <strong>One offline tab, measured.</strong> Browser plus renderer comes to about
                17.3 MiB PSS on the reference laptop. No paired comparison is claimed — numbers
                without a matching workload would mislead.
              </li>
              <li>
                <strong>Journaled, locally.</strong> Every intervention is written to{' '}
                <code>governor.log</code> with origins only — never full URLs or page content.
              </li>
            </ul>
            <p style={{ marginTop: '1.75rem' }}>
              <a className="btn btn--dark btn--sm" href="performance.html">How the governor works</a>
            </p>
          </div>
          <div className="story__wash" aria-hidden="true">
            <span className="story__meter" />
            <span className="story__meter story__meter--trim" />
            <span className="story__meter story__meter--hib" />
            <p className="story__readout">
              68.3 MiB across 3 tabs — 21.4 MiB protected and active, the rest reclaimable.
            </p>
          </div>
        </div>
      </section>

      {/* ---------- conformance ---------- */}
      <section className="section" id="passes" aria-labelledby="passes-title">
        <div className="wrap">
          <div className="sec-head">
            <h2 id="passes-title">
              How much of the web
              <span className="hl-pixel">it passes.</span>
            </h2>
            <p className="sec-head__aside">
              Official conformance suites at pinned revisions, every test counted. Reproduce them
              with the commands in the repository.
            </p>
          </div>
          <div className="grid-2">
            <div className="stage-figure">
              <SuitesStage />
              <p className="muted">The same numbers as the table, animated once.</p>
            </div>
            <div>
              <table className="ledger">
                <thead>
                  <tr>
                    <th scope="col">Suite</th>
                    <th scope="col" className="num">Passing</th>
                    <th scope="col" className="num">Total</th>
                  </tr>
                </thead>
                <tbody>
                  {SUITES.map((s) => (
                    <tr key={s.name}>
                      <td>
                        {s.name}
                        <div className="muted">{s.note}</div>
                      </td>
                      <td className="num">{fmt(s.passing)}</td>
                      <td className="num">{fmt(s.total)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="muted" style={{ marginTop: '1rem' }}>
                Suites pinned at WPT 36adfd3 and Test262 2e72a64. Full denominators and evidence:
                the <a href={STATUS_URL}>implementation status</a>.
              </p>
            </div>
          </div>
        </div>
      </section>

      {/* ---------- inside the engine ---------- */}
      <section className="section" id="inside" aria-labelledby="inside-title">
        <div className="wrap">
          <div className="sec-head">
            <h2 id="inside-title">
              Still original,
              <span className="hl-pixel">every layer.</span>
            </h2>
            <p className="sec-head__aside">
              Parsing, styling, layout, scripting, isolation — each implemented for this project,
              in Rust, and tested against the web&rsquo;s own suites.
            </p>
          </div>
          <div className="grid-2">
            {PARTS.map((p) => (
              <article className="card" key={p.title}>
                <h3>{p.title}</h3>
                <p className="muted" style={{ margin: 0 }}>{p.text}</p>
              </article>
            ))}
          </div>
        </div>
      </section>

      {/* ---------- limits strip ---------- */}
      <section className="section section--limits" aria-labelledby="limits-title">
        <div className="wrap">
          <h2 id="limits-title" className="visually-hidden">What Aeris cannot do yet</h2>
          <div className="limits__head">
            <p className="limits__title" aria-hidden="true">What it cannot do yet</p>
          </div>
          <div className="grid-2">
            {LIMITS.map((l) => (
              <p key={l} style={{ margin: 0 }}>{l}</p>
            ))}
          </div>
          <p className="muted" style={{ marginTop: '1.5rem' }}>
            The <a href={STATUS_URL}>implementation status</a> lists every supported feature,
            deviation and release blocker. The <a href="roadmap.html">roadmap</a> shows what is
            planned.
          </p>
        </div>
      </section>

      {/* ---------- compare ---------- */}
      <section className="section" aria-labelledby="compare-title">
        <div className="wrap">
          <h2 id="compare-title">
            Compared
            <span className="hl-pixel">honestly.</span>
          </h2>
          <div style={{ marginTop: '2rem' }}>
            <Compare />
          </div>
        </div>
      </section>

      {/* ---------- get started ---------- */}
      <section className="section" aria-labelledby="start-title">
        <div className="wrap">
          <h2 id="start-title">
            Put Aeris to the test.
            <span className="hl-pixel">For free.</span>
          </h2>
          <p className="lede" style={{ marginTop: '1rem' }}>
            Developer preview {VERSION} for Linux x86_64 — unsigned packages, checksums and an SBOM
            included. Windows is in verification, not yet shipped.
          </p>
          <div className="steps3" style={{ marginTop: '2.5rem' }}>
            <article className="step-card">
              <h3>Download Aeris</h3>
              <p className="muted">Pick the package for your distribution.</p>
              <div className="step-card__chips">
                <span className="chip chip--static chip--active">tar.gz — portable</span>
                <span className="chip chip--static">.deb — Debian/Ubuntu</span>
              </div>
              <div className="split-btn">
                <a className="split-btn__main" href={`${REPO_URL}/releases/download/v${RELEASE.version}/${linuxTar.filename}`} download>
                  Download
                </a>
                <a className="split-btn__fmt" href="download.html">.tar.gz ▾</a>
              </div>
              <p style={{ marginTop: '0.9rem' }}>
                {linuxTar.sizeBytes ? `${mb(linuxTar.sizeBytes)} · ` : ''}unsigned ·{' '}
                <a className="link-arrow" href="download.html">All formats and checksums →</a>
              </p>
            </article>
            <article className="step-card">
              <h3>Verify, then install</h3>
              <p className="muted">Every release ships SHA256SUMS. One command checks your download:</p>
              <pre className="step-card__code"><code>sha256sum -c SHA256SUMS</code></pre>
              <p className="muted">
                Or install the Debian package: <code>sudo apt install ./aeris_{VERSION}_amd64.deb</code>
              </p>
            </article>
            <article className="step-card">
              <h3>Open a local page</h3>
              <p className="muted">Point it at a file on disk, or a server on your own machine:</p>
              <pre className="step-card__code"><code>{`aeris-desktop ~/page.html
aeris-desktop http://127.0.0.1:8000/`}</code></pre>
              <p className="muted">Internet access stays disabled until the online security gate is met.</p>
            </article>
          </div>

          <article className="gov-banner">
            <div>
              <h3>Follow the evidence, not the claims.</h3>
              <p className="muted" style={{ marginTop: '0.5rem' }}>
                Test denominators, deviations and release blockers — recorded next to the code in
                the implementation status.
              </p>
            </div>
            <a className="btn btn--ghost" href={STATUS_URL}>Read the status</a>
          </article>

          <div className="link-cards">
            <a className="link-card" href="docs.html">Documentation ↗</a>
            <a className="link-card" href="changelog.html">Changelog ↗</a>
            <a className="link-card" href="roadmap.html">Roadmap ↗</a>
            <a className="link-card" href={`${REPO_URL}/issues`}>Report an issue ↗</a>
          </div>
        </div>
      </section>

      {/* ---------- FAQ ---------- */}
      <section className="section" aria-labelledby="faq-title" style={{ paddingTop: 0 }}>
        <div className="wrap faq-split">
          <div className="faq-split__head">
            <p className="muted" style={{ marginBottom: '0.5rem' }}>Before you start</p>
            <h2 id="faq-title">A few practical questions</h2>
          </div>
          <div>
            {FAQ_ITEMS.map((f) => (
              <details className="faq" key={f.q}>
                <summary>{f.q}</summary>
                <p className="muted">{f.a}</p>
              </details>
            ))}
          </div>
        </div>
      </section>
    </PageShell>
  )
}
