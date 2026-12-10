import { AerisHero } from '../hero/AerisHero'
import { GovernorStage } from '../stages/GovernorStage'
import { ProcessStage } from '../stages/ProcessStage'
import { SuitesStage } from '../stages/SuitesStage'
import { PageShell } from './Layout'
import { LIMITS, PARTS, REPO_URL, RELEASES, STATUS_URL, SUITES, fmt, VERSION } from './content'

const RELEASE = RELEASES[0]
const LINUX_ARTS = RELEASE.artifacts.filter((a) => a.platform === 'linux')
const linuxTar = LINUX_ARTS[0]
const mb = (n?: number) => (n ? `${(n / 1048576).toFixed(1)} MB` : '')

const TOTAL_PASSING = SUITES.reduce((acc, s) => acc + s.passing, 0)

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

export function Landing() {
  return (
    <PageShell current="home">
      {/* ---------- hero: the report header ---------- */}
      <section className="hero" aria-labelledby="hero-title">
        <div className="wrap">
          <p className="kicker mono"><span>§0 — Subject</span><span>Independent browser engine</span></p>
          <h1 id="hero-title" className="hero__title">
            An independent browser, <em>measured</em> like one.
          </h1>
          <p className="lede">
            Aeris is a complete browser engine written from scratch in Rust — parser, layout,
            JavaScript, sandbox. This page is its test report: every number below is pinned,
            reproducible, and shown with its denominator.
          </p>
          <div className="hero__actions">
            <a className="btn btn--dark" href="download.html">Download v{VERSION} — Linux</a>
            <a className="btn btn--ghost" href="#record">Read the record</a>
          </div>
          <div className="meta-strip mono" aria-label="Release facts">
            <div><span className="meta-strip__k">Release</span><span className="meta-strip__v"><b>v{VERSION}</b> developer preview</span></div>
            <div><span className="meta-strip__k">Platform</span><span className="meta-strip__v">Linux x86_64 · X11/XWayland</span></div>
            <div><span className="meta-strip__k">Scope</span><span className="meta-strip__v">Local files + loopback</span></div>
            <div><span className="meta-strip__k">Conformance</span><span className="meta-strip__v"><b>{fmt(TOTAL_PASSING)}</b> passing runs</span></div>
          </div>
          <figure className="plate">
            <div className="plate__frame">
              <AerisHero />
            </div>
            <figcaption className="mono">
              <span className="plate__no">FIG. 01</span>
              <span>The desktop shell — its own chrome, new-tab page and renderer diagnostics. Animation; the still below is a capture.</span>
            </figcaption>
          </figure>
        </div>
      </section>

      {/* ---------- plates: real engine output ---------- */}
      <section className="section" aria-labelledby="plates-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§1</span>
            <h2 id="plates-title">Engine output, unretouched</h2>
            <p className="sec-head__aside">
              Captures from the built binary rendering local fixtures. No mockups — this is what
              the engine paints today.
            </p>
          </div>
          <div className="plates">
            <figure className="plate plate--half">
              <div className="plate__frame">
                <img src="img/render-fixture.png" width="1600" height="1200" alt="A local fixture page with styled text, a fixed-width card, centered and pre-formatted text rendered by Aeris" loading="lazy" />
              </div>
              <figcaption className="mono">
                <span className="plate__no">PLATE I</span>
                <span>Parser → style → layout → raster, on a local fixture.</span>
              </figcaption>
            </figure>
            <figure className="plate plate--half">
              <div className="plate__frame">
                <img src="img/render-script.png" width="1600" height="1200" alt="A page whose rows were built by JavaScript running in Aeris, including a timer-added paragraph" loading="lazy" />
              </div>
              <figcaption className="mono">
                <span className="plate__no">PLATE II</span>
                <span>Script-generated rows — DOMContentLoaded, timers, the lot.</span>
              </figcaption>
            </figure>
          </div>
        </div>
      </section>

      {/* ---------- inventory ---------- */}
      <section className="section" id="inside" aria-labelledby="inside-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§2</span>
            <h2 id="inside-title">Subsystem inventory</h2>
            <p className="sec-head__aside">
              Every layer implemented in this repository. Nothing here is a wrapper around
              another vendor&rsquo;s engine.
            </p>
          </div>
          <div className="lattice">
            {PARTS.map((p, i) => (
              <article className="cell" key={p.title}>
                <h3>{p.title}</h3>
                <p>{p.text}</p>
                <p className="cell__ref mono">SYS.{String(i + 1).padStart(2, '0')}</p>
              </article>
            ))}
          </div>
        </div>
      </section>

      {/* ---------- conformance record ---------- */}
      <section className="section section--dark" id="record" aria-labelledby="record-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§3</span>
            <h2 id="record-title">Conformance record</h2>
            <p className="sec-head__aside">
              Official suites at pinned revisions. Runs counted separately in strict and sloppy
              mode; the commands to reproduce them are in the repository.
            </p>
          </div>
          <table className="ledger">
            <thead>
              <tr>
                <th scope="col">Suite</th>
                <th scope="col" className="num">Passing</th>
                <th scope="col" className="num">Total</th>
              </tr>
            </thead>
            <tbody>
              {SUITES.map((s) => {
                const pct = ((s.passing / s.total) * 100).toFixed(1)
                return (
                  <tr key={s.name}>
                    <td>
                      {s.name}
                      <span className="meter" role="img" aria-label={`${pct} percent passing`}>
                        <i style={{ width: `${pct}%` }} />
                      </span>
                      <span className="ledger__note">{s.note}</span>
                    </td>
                    <td className="num">{fmt(s.passing)}</td>
                    <td className="num">{fmt(s.total)}</td>
                  </tr>
                )
              })}
            </tbody>
          </table>
          <p className="record-note mono">
            PINNED · WPT 36adfd3 · TEST262 2e72a64 · FULL DENOMINATORS AND DEVIATIONS:{' '}
            <a href={STATUS_URL}>IMPLEMENTATION STATUS</a>
          </p>
        </div>
      </section>

      {/* ---------- behavior annex: labeled interactive demos ---------- */}
      <section className="section" id="behavior" aria-labelledby="behavior-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§4</span>
            <h2 id="behavior-title">Behavior, demonstrated</h2>
            <p className="sec-head__aside">
              Animated reconstructions of two real behaviors, from the governor&rsquo;s journal
              and the sandbox panel. Labelled as demos — the captures above are the evidence.
            </p>
          </div>
          <div className="demo-grid">
            <figure className="demo">
              <div className="demo__stage">
                <GovernorStage />
              </div>
              <figcaption>
                <span className="demo__tag mono">DEMO — MEMORY GOVERNOR</span>
                <span>
                  Pressure rises; the idle tab trims, then hibernates. The foreground tab is revalidated
                  before every action and never touched. One offline tab measures ≈17.3 MiB PSS on the
                  reference laptop — no paired comparison is claimed.
                </span>
              </figcaption>
            </figure>
            <figure className="demo">
              <div className="demo__stage">
                <ProcessStage />
              </div>
              <figcaption>
                <span className="demo__tag mono">DEMO — PROCESS ISOLATION</span>
                <span>
                  Each tab runs under seccomp and namespaces with no network or filesystem of its own.
                  If the sandbox cannot be established, the tab does not run.
                </span>
              </figcaption>
            </figure>
          </div>
          <div className="annex-suites">
            <SuitesStage />
          </div>
          <p className="muted annex-note">
            The suites board above animates the same pinned numbers as §3 — shown once so the
            arithmetic is visible, cross-checked against the table.
          </p>
        </div>
      </section>

      {/* ---------- limits ---------- */}
      <section className="section section--limits" aria-labelledby="limits-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§5</span>
            <h2 id="limits-title">Known limitations</h2>
            <p className="sec-head__aside">
              Stated at the same size as the claims. The{' '}
              <a href={STATUS_URL}>implementation status</a> lists every supported feature,
              deviation and release blocker; the <a href="roadmap.html">roadmap</a> shows what is
              planned.
            </p>
          </div>
          <div className="lattice lattice--limits">
            {LIMITS.map((l, i) => (
              <p className="cell cell--limit" key={l}>
                <span className="cell__mark mono">L-{String(i + 1).padStart(2, '0')}</span>
                <span>{l}</span>
              </p>
            ))}
          </div>
        </div>
      </section>

      {/* ---------- obtain ---------- */}
      <section className="section" aria-labelledby="obtain-title">
        <div className="wrap">
          <div className="sec-head">
            <span className="sec-no mono">§6</span>
            <h2 id="obtain-title">Obtain the preview</h2>
            <p className="sec-head__aside">
              Developer preview {VERSION} for Linux x86_64 — unsigned packages, checksums and an
              SBOM included. Windows is in verification, not yet shipped.
            </p>
          </div>
          <div className="obtain">
            <div className="obtain__row">
              <div>
                <h3>Portable tarball</h3>
                <p className="mono obtain__file">{linuxTar.filename}</p>
                <p className="muted">
                  {linuxTar.format} · {mb(linuxTar.sizeBytes)} · {linuxTar.signatureStatus} ·{' '}
                  {linuxTar.minimumOs}
                </p>
              </div>
              <a className="btn btn--dark" href={`${REPO_URL}/releases/download/v${RELEASE.version}/${linuxTar.filename}`} download>
                Download
              </a>
            </div>
            <div className="obtain__row">
              <div>
                <h3>Debian package</h3>
                <p className="mono obtain__file">aeris_{VERSION}_amd64.deb</p>
                <p className="muted">Debian/Ubuntu amd64 · unsigned · fonts-dejavu-core</p>
              </div>
              <a className="btn btn--ghost" href={`${REPO_URL}/releases/download/v${RELEASE.version}/aeris_${VERSION}_amd64.deb`} download>
                Download .deb
              </a>
            </div>
            <div className="obtain__row">
              <div>
                <h3>Verify, then run</h3>
                <pre className="obtain__code"><code>{`sha256sum -c SHA256SUMS
./install.sh            # from the extracted tarball
aeris-desktop ~/page.html`}</code></pre>
              </div>
              <a className="btn btn--ghost" href="download.html">All formats &amp; install steps</a>
            </div>
          </div>
          <div className="link-cards">
            <a className="link-card" href="docs.html">Documentation ↗</a>
            <a className="link-card" href="changelog.html">Changelog ↗</a>
            <a className="link-card" href="roadmap.html">Roadmap ↗</a>
            <a className="link-card" href={`${REPO_URL}/issues`}>Report an issue ↗</a>
          </div>
        </div>
      </section>

      {/* ---------- FAQ ---------- */}
      <section className="section section--faq" aria-labelledby="faq-title" style={{ paddingTop: 0 }}>
        <div className="wrap faq-split">
          <div className="faq-split__head">
            <p className="mono faq-split__kicker">§7 — Before you start</p>
            <h2 id="faq-title">Practical questions</h2>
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
