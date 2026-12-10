import { useEffect, useRef, useState } from 'react'
import { AerisHero } from '../hero/AerisHero'
import { GovernorStage } from '../stages/GovernorStage'
import { ProcessStage } from '../stages/ProcessStage'
import { PageShell } from './Layout'
import { LIMITS, PARTS, REPO_URL, RELEASES, STATUS_URL, SUITES, fmt, VERSION } from './content'

const RELEASE = RELEASES[0]
const linuxArts = RELEASE.artifacts.filter((a) => a.platform === 'linux')
const linuxTar = linuxArts[0]
const linuxDeb = linuxArts[1]
const mb = (bytes?: number) => (bytes ? `${(bytes / 1048576).toFixed(1)} MB` : 'Size unavailable')
const TOTAL_PASSING = SUITES.reduce((sum, suite) => sum + suite.passing, 0)
const TOTAL_TESTS = SUITES.reduce((sum, suite) => sum + suite.total, 0)

const SURFACES = [
  { id: 'browser', label: 'Browser' },
  { id: 'engine', label: 'Engine output' },
  { id: 'memory', label: 'Memory governor' },
  { id: 'isolation', label: 'Isolation' },
] as const

type SurfaceId = (typeof SURFACES)[number]['id']

const FAQ_ITEMS: { q: string; a: string }[] = [
  {
    q: 'Can Aeris browse the web yet?',
    a: 'Not yet. It opens local files and servers on your own machine only. Internet access stays disabled until the online security gate is met—per-OS sandbox evidence first, claims second.',
  },
  {
    q: 'Is it Chromium under the hood?',
    a: 'No. The HTML parser, CSS engine, layout, JavaScript engine with GC, DOM, and renderer sandbox are original Rust code in this repository. CEF, Chromium, Blink, V8, Gecko, Servo, WebKit, system WebViews, and third-party JavaScript engines are forbidden in the shipped runtime.',
  },
  {
    q: 'Which platforms can I run it on?',
    a: 'Linux x86_64 with X11 or XWayland today. Windows and macOS have no windowing or sandbox adapter yet; CI verifies on every push that they fail closed instead of half-working.',
  },
  {
    q: 'How is memory treated differently?',
    a: 'Memory is budgeted per tab and per process, with most of it treated as reclaimable. The governor trims caches first, then hibernates idle tabs, revalidating protection for the foreground tab, unsaved input, and pinned tabs before every action.',
  },
  {
    q: 'Is it audited and signed?',
    a: 'No. No independent security audit has happened and release packages are unsigned. When Windows builds ship, they will be unsigned previews first.',
  },
  {
    q: 'What license is the project under?',
    a: 'None chosen yet. Until one is adopted, all rights are reserved; third-party crate licenses ship with each download in an SBOM.',
  },
]

function SurfacesCarousel() {
  const [active, setActive] = useState<SurfaceId>('browser')
  const trackRef = useRef<HTMLDivElement>(null)

  const select = (id: SurfaceId, scroll = true) => {
    setActive(id)
    if (!scroll || !trackRef.current) return
    const slide = trackRef.current.querySelector<HTMLElement>(`[data-surface="${id}"]`)
    slide?.scrollIntoView({ behavior: 'smooth', inline: 'start', block: 'nearest' })
  }

  useEffect(() => {
    const track = trackRef.current
    if (!track) return
    let frame = 0
    const onScroll = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const slides = Array.from(track.querySelectorAll<HTMLElement>('[data-surface]'))
        const center = track.scrollLeft + track.clientWidth / 2
        let nearest = slides[0]
        let distance = Number.POSITIVE_INFINITY
        for (const slide of slides) {
          const slideCenter = slide.offsetLeft + slide.clientWidth / 2
          const nextDistance = Math.abs(slideCenter - center)
          if (nextDistance < distance) {
            distance = nextDistance
            nearest = slide
          }
        }
        if (nearest) setActive(nearest.dataset.surface as SurfaceId)
      })
    }
    track.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      track.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
    }
  }, [])

  return (
    <section className="surfaces" aria-labelledby="surfaces-title">
      <div className="wrap surfaces__head">
        <h2 id="surfaces-title" className="visually-hidden">Choose a working surface</h2>
        <p className="surfaces__label" id="surfaces-label">Choose where you work:</p>
        <div className="surface-tabs" role="tablist" aria-labelledby="surfaces-label">
          {SURFACES.map((surface) => (
            <button
              key={surface.id}
              type="button"
              role="tab"
              id={`surface-tab-${surface.id}`}
              aria-selected={active === surface.id}
              aria-controls={`surface-panel-${surface.id}`}
              className={`surface-tab${active === surface.id ? ' is-active' : ''}`}
              onClick={() => select(surface.id)}
            >
              {surface.label}
            </button>
          ))}
        </div>
      </div>

      <div className="surface-track" ref={trackRef} aria-label="Aeris surfaces">
        <article
          className="surface-slide surface-slide--browser"
          data-surface="browser"
          role="tabpanel"
          id="surface-panel-browser"
          aria-labelledby="surface-tab-browser"
        >
          <div className="surface-slide__copy">
            <p className="surface-slide__kicker mono">Desktop preview</p>
            <h3>The browser shell, running on local ground.</h3>
            <p>
              Tabs, history, address-bar origins, and renderer diagnostics—without a borrowed
              browser engine underneath. The animation uses the shell’s own chrome and pages.
            </p>
            <a className="text-link" href="download.html">Download the Linux preview <span aria-hidden="true">→</span></a>
          </div>
          <figure className="surface-browser-frame">
            <AerisHero />
            <figcaption className="mono">Interactive reconstruction · Local page and sandboxed renderer</figcaption>
          </figure>
        </article>

        <article
          className="surface-slide surface-slide--output"
          data-surface="engine"
          role="tabpanel"
          id="surface-panel-engine"
          aria-labelledby="surface-tab-engine"
        >
          <div className="surface-slide__copy">
            <p className="surface-slide__kicker mono">Engine output</p>
            <h3>Rendered and scripted by Aeris itself.</h3>
            <p>
              These are captures from the built binary, shown at their natural proportions:
              styled layout, DOM mutation, timers, and script-generated rows from the engine in
              this repository.
            </p>
            <a className="text-link" href="features.html">Inspect implemented features <span aria-hidden="true">→</span></a>
          </div>
          <div className="surface-output-grid">
            <figure className="output-card">
              <img src="img/render-fixture.png" width="1600" height="1200" alt="A local fixture page rendered by Aeris, showing styled text, a fixed-width card, centered text, pre-formatted text, and Unicode fallback" />
              <figcaption className="mono">Capture · render fixture</figcaption>
            </figure>
            <figure className="output-card">
              <img src="img/render-script.png" width="1600" height="1200" alt="A page whose rows were generated by JavaScript in Aeris, including Fibonacci rows and a timer-added paragraph" />
              <figcaption className="mono">Capture · script-generated rows</figcaption>
            </figure>
          </div>
        </article>

        <article
          className="surface-slide surface-slide--governor"
          data-surface="memory"
          role="tabpanel"
          id="surface-panel-memory"
          aria-labelledby="surface-tab-memory"
        >
          <div className="surface-slide__copy">
            <p className="surface-slide__kicker mono">Memory governor</p>
            <h3>Idle tabs give memory back in stages.</h3>
            <p>
              Pressure rises, reclaimable work is trimmed first, and only then does an idle tab
              hibernate. The foreground tab is protected and revalidated before every action.
            </p>
            <a className="text-link" href="performance.html">Read the memory model <span aria-hidden="true">→</span></a>
          </div>
          <figure className="surface-demo-frame">
            <GovernorStage />
            <figcaption className="mono">Demonstration · governor journal behavior</figcaption>
          </figure>
        </article>

        <article
          className="surface-slide surface-slide--isolation"
          data-surface="isolation"
          role="tabpanel"
          id="surface-panel-isolation"
          aria-labelledby="surface-tab-isolation"
        >
          <div className="surface-slide__copy">
            <p className="surface-slide__kicker mono">Process isolation</p>
            <h3>One tab. One renderer. One boundary.</h3>
            <p>
              Each renderer starts under seccomp and namespaces, with brokered network access and
              no filesystem of its own. If the sandbox cannot be established, the tab does not run.
            </p>
            <a className="text-link" href="security.html">Read the security model <span aria-hidden="true">→</span></a>
          </div>
          <figure className="surface-demo-frame">
            <ProcessStage />
            <figcaption className="mono">Demonstration · renderer boundary</figcaption>
          </figure>
        </article>
      </div>
    </section>
  )
}

export function Landing() {
  return (
    <PageShell current="home">
      <section className="air-hero" aria-labelledby="hero-title">
        <svg className="air-hero__geometry" viewBox="0 0 726 784" aria-hidden="true" focusable="false">
          <circle cx="363" cy="392" r="362.5" />
          <line x1="363" y1="0" x2="363" y2="784" />
        </svg>
        <div className="wrap air-hero__inner">
          <div className="air-hero__copy">
            <h1 id="hero-title">
              <span className="air-wordmark">aeris</span> is one complete browser system, built in Rust
            </h1>
            <p className="air-hero__lede">
              Its own parser, layout, JavaScript engine, and sandbox work together beneath one
              desktop shell—measured in the open, and honest about what is not finished yet.
            </p>
            <div className="air-hero__actions">
              <a className="btn btn--dark" href="#try-aeris">Try Aeris</a>
              <a className="text-link" href="docs/">Read a page locally <span aria-hidden="true">↗</span></a>
            </div>
            <p className="air-hero__note">
              Developer preview {VERSION} · Linux x86_64 · local files and loopback servers only
            </p>
          </div>
        </div>
      </section>

      <SurfacesCarousel />

      <section className="air-callout-band" aria-labelledby="callout-title">
        <div className="wrap">
          <div className="air-callout">
            <svg className="orbit-art" viewBox="0 0 234 96" aria-hidden="true" focusable="false">
              <ellipse cx="117" cy="48" rx="104" ry="34" />
              <ellipse cx="117" cy="48" rx="72" ry="24" />
              <circle cx="117" cy="48" r="11" className="orbit-node" />
              <circle cx="42" cy="31" r="5" />
              <circle cx="74" cy="68" r="4" />
              <circle cx="164" cy="25" r="4" />
              <circle cx="193" cy="63" r="5" />
            </svg>
            <div>
              <h2 id="callout-title">Local pages, without a borrowed machine</h2>
              <p>
                Aeris opens files and servers on your own computer. That boundary is deliberate:
                Internet access stays disabled until per-OS confinement evidence exists, so the
                preview can prove its engine and sandbox before exposing them to the open web.
              </p>
            </div>
          </div>
        </div>
      </section>

      <section className="air-section" aria-labelledby="engine-title">
        <div className="wrap">
          <p className="air-kicker">For developers</p>
          <h2 id="engine-title" className="air-section-title">
            Run pages, scripts, and layout—with every layer visible
          </h2>

          <div className="air-lead-feature">
            <div className="air-lead-feature__copy">
              <h3>Open a page. Watch the pipeline work.</h3>
              <p>
                Aeris tokenizes HTML, builds the DOM, computes styles, lays out boxes and flex
                items, executes JavaScript in its own engine, and paints the result with its CPU
                rasterizer.
              </p>
              <p className="muted">
                No Chromium, Blink, V8, Gecko, Servo, WebKit, or system WebView in the shipped
                runtime.
              </p>
            </div>
            <figure className="air-shot air-shot--wide">
              <img src="img/render-fixture.png" width="1600" height="1200" alt="A local fixture rendered by the Aeris engine, showing text styling, layout, a fixed-width card, centered text, and pre-formatted text" loading="lazy" />
              <figcaption className="mono">Actual engine capture · local fixture</figcaption>
            </figure>
          </div>

          <div className="air-two-cards">
            <article className="air-feature-card">
              <div className="air-feature-card__copy">
                <h3>Script the page, in the open</h3>
                <p>
                  DOM events, timers, forms, modules, generators, Proxy, BigInt, typed arrays,
                  and Unicode-aware RegExp run on an independent bytecode engine with a precise
                  garbage collector.
                </p>
              </div>
              <figure className="air-feature-card__media">
                <img src="img/render-script.png" width="1600" height="1200" alt="Script-generated rows and a timer-added paragraph rendered by Aeris" loading="lazy" />
                <figcaption className="mono">Actual capture · JavaScript-generated content</figcaption>
              </figure>
            </article>

            <article className="air-feature-card">
              <div className="air-feature-card__copy">
                <h3>Budget memory before it becomes pressure</h3>
                <p>
                  The governor samples each tab, trims reconstructible caches first, and hibernates
                  idle background tabs only after protection is revalidated. One offline tab measures
                  about 17.3 MiB PSS on the reference laptop.
                </p>
              </div>
              <figure className="air-feature-card__media air-feature-card__media--stage">
                <GovernorStage />
                <figcaption className="mono">Demonstration · trim, then hibernate</figcaption>
              </figure>
            </article>
          </div>

          <div className="air-cta-row">
            <a className="btn btn--dark" href="download.html">Download the preview</a>
            <a className="text-link" href="features.html">Explore implemented features <span aria-hidden="true">→</span></a>
          </div>
        </div>
      </section>

      <section className="air-section air-section--tinted" aria-labelledby="architecture-title">
        <div className="wrap">
          <p className="air-kicker">Architecture</p>
          <h2 id="architecture-title" className="air-section-title">
            A trusted shell. Untrusted pages. Separate processes.
          </h2>
          <p className="air-section-intro">
            The browser process coordinates navigation and profile state. Each tab’s renderer owns
            its document and JavaScript realm behind a kernel boundary; the browser brokers the
            capabilities the page is allowed to use.
          </p>

          <figure className="process-diagram" aria-label="Process diagram: browser process, brokered capabilities, sandboxed renderer process, validated display lists">
            <div className="process-diagram__node"><strong>Browser process</strong><span>Navigation · tabs · profile · permissions</span></div>
            <div className="process-diagram__link" aria-hidden="true"><span className="mono">brokered fonts · subresources · storage</span></div>
            <div className="process-diagram__node process-diagram__node--renderer"><strong>Renderer process</strong><span>One per tab · seccomp + namespaces</span><span className="mono">no network · no filesystem</span></div>
            <div className="process-diagram__link" aria-hidden="true"><span className="mono">validated display lists</span></div>
            <div className="process-diagram__node"><strong>Rasterizer</strong><span>CPU paint in the browser process</span></div>
          </figure>

          <div className="air-three-cards">
            <article>
              <h3>Browser process</h3>
              <p>Navigation commits, tabs, address bar, permissions, and profile coordination. It never parses page HTML.</p>
            </article>
            <article>
              <h3>Renderer processes</h3>
              <p>One sandboxed process per tab, started before page input. Crashes and compromise stay contained.</p>
            </article>
            <article>
              <h3>Governor</h3>
              <p>Per-tab memory sampling with trim, freeze, and hibernate decisions that expire and are journaled locally.</p>
            </article>
          </div>

          <div className="air-cta-row">
            <a className="text-link" href="architecture.html">Read the architecture <span aria-hidden="true">→</span></a>
          </div>
        </div>
      </section>

      <section className="air-section" aria-labelledby="security-title">
        <div className="wrap air-admin-layout">
          <div className="air-admin-copy">
            <p className="air-kicker">Security</p>
            <h2 id="security-title" className="air-section-title">Isolation before exposure</h2>
            <p>
              Aeris treats every renderer as compromised. On Linux, seccomp and namespaces are
              established before page input; fonts, subresources, cookies, and storage are brokered
              by the browser process under policy.
            </p>
            <ul className="air-checklist">
              <li>Fail closed if the sandbox cannot be established.</li>
              <li>No renderer-owned network or filesystem access.</li>
              <li>Bounded, validated display lists before rasterization.</li>
            </ul>
            <p className="muted">
              No independent security audit has happened yet, packages are unsigned, and Windows and
              macOS are not shipped.
            </p>
            <div className="air-cta-row">
              <a className="text-link" href="security.html">Read the security model <span aria-hidden="true">→</span></a>
            </div>
          </div>
          <figure className="air-admin-panel">
            <ProcessStage />
            <figcaption className="mono">Demonstration · seccomp + namespaces boundary</figcaption>
          </figure>
        </div>
      </section>

      <section className="air-section air-section--dark" id="record" aria-labelledby="record-title">
        <div className="wrap">
          <p className="air-kicker air-kicker--dark">Evidence</p>
          <h2 id="record-title" className="air-section-title">Conformance, counted in the open</h2>
          <p className="air-section-intro air-section-intro--dark">
            Official suites at pinned revisions—WPT 36adfd3 and Test262 2e72a64—with every denominator
            shown beside the passing count.
          </p>

          <div className="air-record-layout">
            <table className="ledger ledger--air">
              <thead>
                <tr>
                  <th scope="col">Suite</th>
                  <th scope="col" className="num">Passing</th>
                  <th scope="col" className="num">Total</th>
                </tr>
              </thead>
              <tbody>
                {SUITES.map((suite) => {
                  const pct = ((suite.passing / suite.total) * 100).toFixed(1)
                  return (
                    <tr key={suite.name}>
                      <td>
                        {suite.name}
                        <span className="meter" role="img" aria-label={`${pct} percent passing`}>
                          <i style={{ width: `${pct}%` }} />
                        </span>
                        <span className="ledger__note">{suite.note}</span>
                      </td>
                      <td className="num">{fmt(suite.passing)}</td>
                      <td className="num">{fmt(suite.total)}</td>
                    </tr>
                  )
                })}
              </tbody>
            </table>

            <aside className="air-record-summary" aria-label="Conformance summary">
              <p className="mono">{fmt(TOTAL_PASSING)} / {fmt(TOTAL_TESTS)}</p>
              <h3>Passing runs across five pinned suites.</h3>
              <p>
                The gaps are part of the record: web fonts, CSS grid, SVG rendering, Intl, and
                Temporal are missing, and the gaps are listed rather than smoothed over.
              </p>
              <a className="text-link text-link--light" href="performance.html">See measured performance <span aria-hidden="true">→</span></a>
            </aside>
          </div>
        </div>
      </section>

      <section className="air-section" aria-labelledby="inventory-title">
        <div className="wrap">
          <p className="air-kicker">Subsystem inventory</p>
          <h2 id="inventory-title" className="air-section-title">Every layer, accounted for</h2>
          <div className="lattice lattice--air">
            {PARTS.map((part, index) => (
              <article className="cell" key={part.title}>
                <h3>{part.title}</h3>
                <p>{part.text}</p>
                <p className="cell__ref mono">SYS.{String(index + 1).padStart(2, '0')}</p>
              </article>
            ))}
          </div>
        </div>
      </section>

      <section className="air-section air-section--limits" aria-labelledby="limits-title">
        <div className="wrap">
          <p className="air-kicker">Known limitations</p>
          <h2 id="limits-title" className="air-section-title">What it cannot do yet</h2>
          <div className="lattice lattice--limits">
            {LIMITS.map((limit, index) => (
              <p className="cell cell--limit" key={limit}>
                <span className="cell__mark mono">L-{String(index + 1).padStart(2, '0')}</span>
                <span>{limit}</span>
              </p>
            ))}
          </div>
          <p className="muted air-limits-note">
            The <a href={STATUS_URL}>implementation status</a> lists every supported feature,
            deviation, and release blocker. The <a href="roadmap.html">roadmap</a> shows what is planned.
          </p>
        </div>
      </section>

      <section className="air-try" id="try-aeris" aria-labelledby="try-title">
        <div className="wrap">
          <h2 id="try-title" className="air-section-title air-try__title">Try Aeris today</h2>
          <p className="air-try__intro">
            A Linux developer preview for local pages—with checksums, an SBOM, and its limits stated
            before you install it.
          </p>

          <div className="air-try-grid">
            <article className="air-try-card">
              <div className="air-try-card__media air-try-card__media--fixture">
                <img src="img/render-fixture.png" width="1600" height="1200" alt="A local fixture rendered by Aeris" loading="lazy" />
              </div>
              <div className="air-try-card__body">
                <h3>Portable tarball</h3>
                <p>Per-user install for Linux x86_64. {mb(linuxTar.sizeBytes)} · unsigned.</p>
                <a className="btn btn--dark btn--sm" href={`${REPO_URL}/releases/download/v${RELEASE.version}/${linuxTar.filename}`} download>
                  Download .tar.gz
                </a>
              </div>
            </article>

            <article className="air-try-card">
              <div className="air-try-card__media air-try-card__media--script">
                <img src="img/render-script.png" width="1600" height="1200" alt="Script-generated content rendered by Aeris" loading="lazy" />
              </div>
              <div className="air-try-card__body">
                <h3>Debian package</h3>
                <p>For Debian/Ubuntu amd64. Unsigned; verify it before installation.</p>
                <a className="btn btn--ghost btn--sm" href={`${REPO_URL}/releases/download/v${RELEASE.version}/${linuxDeb.filename}`} download>
                  Download .deb
                </a>
              </div>
            </article>

            <article className="air-try-card">
              <div className="air-try-card__media air-try-card__media--terminal" aria-hidden="true">
                <div className="mini-terminal mono">
                  <span>~$ sha256sum -c SHA256SUMS</span>
                  <span>~$ aeris-desktop ~/page.html</span>
                  <span className="mini-terminal__caret">▌</span>
                </div>
              </div>
              <div className="air-try-card__body">
                <h3>Verify, then run</h3>
                <p>Check the published SHA256SUMS, install per-user, and open a local page or loopback server.</p>
                <a className="btn btn--ghost btn--sm" href="download.html">All install steps</a>
              </div>
            </article>

            <article className="air-try-card">
              <div className="air-try-card__media air-try-card__media--status">
                <div className="platform-status mono" aria-hidden="true">
                  <span>LINUX · AVAILABLE</span>
                  <span>WINDOWS · NOT SHIPPED</span>
                  <span>MACOS · NOT SHIPPED</span>
                </div>
              </div>
              <div className="air-try-card__body">
                <h3>Platform status</h3>
                <p>Windows and macOS adapters do not exist yet. CI verifies that those paths fail closed.</p>
                <a className="btn btn--ghost btn--sm" href="roadmap.html">Platform roadmap</a>
              </div>
            </article>
          </div>

          <div className="air-closing">
            <p className="air-closing__word" aria-hidden="true">get aeris</p>
            <figure className="air-closing__visual">
              <img src="img/render-fixture.png" width="1600" height="1200" alt="Local fixture rendered by the Aeris engine" loading="lazy" />
              <figcaption className="mono">Engine output, not a mockup</figcaption>
            </figure>
          </div>
        </div>
      </section>

      <section className="section section--faq air-faq" aria-labelledby="faq-title">
        <div className="wrap faq-split">
          <div className="faq-split__head">
            <h2 id="faq-title">A few practical questions</h2>
            <p className="muted">Short answers, with the current limits attached.</p>
          </div>
          <div>
            {FAQ_ITEMS.map((item) => (
              <details className="faq" key={item.q}>
                <summary>{item.q}</summary>
                <p className="muted">{item.a}</p>
              </details>
            ))}
          </div>
        </div>
      </section>
    </PageShell>
  )
}
