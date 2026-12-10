import { AerisHero } from '../hero/AerisHero'
import { PageShell } from './Layout'
import { LIMITS, PARTS, REPO_URL, STATUS_URL, SUITES, fmt, VERSION } from './content'

export function Landing() {
  return (
    <PageShell current="home">
      {/* ---------- hero ---------- */}
      <section className="hero" aria-labelledby="hero-title">
        <div className="wrap">
          <h1 id="hero-title" className="hero__title">
            <span className="hero__word">Aeris</span> is a browser engineered differently.
          </h1>
          <p className="lede" style={{ marginTop: '1.75rem' }}>
            An independent browser written from scratch in Rust — its own HTML parser, CSS engine,
            layout, JavaScript engine and renderer sandbox. No Chromium, WebKit, Gecko, Servo or V8
            underneath: this is the real thing, built to use less memory while doing more.
          </p>
          <div className="hero__actions">
            <a className="btn btn--dark" href="download.html">Download for Linux</a>
            <a className="link-arrow" href="#inside">See what&rsquo;s inside ↓</a>
          </div>
          <p className="hero__note muted">
            Developer preview {VERSION}. Opens local pages and servers on your own machine only —
            Internet access stays disabled until the online security gate is met.
          </p>
        </div>
        <figure className="hero__shot">
          <AerisHero />
        </figure>
        <p className="wrap muted" style={{ marginTop: '0.9rem' }}>
          Illustration built from the desktop shell&rsquo;s real chrome, new-tab page and renderer
          diagnostics. Each new tab starts its own sandboxed renderer process.
        </p>
      </section>

      {/* ---------- inside ---------- */}
      <section className="section" id="inside" aria-labelledby="inside-title">
        <div className="wrap">
          <h2 id="inside-title">What&rsquo;s inside</h2>
          <p className="lede" style={{ marginTop: '1rem' }}>
            Every layer of the browser — parsing, styling, layout, scripting, isolation — is
            implemented for this project, in Rust, and tested against the web&rsquo;s own conformance
            suites.
          </p>
          <div className="grid-3" style={{ marginTop: '2.5rem' }}>
            {PARTS.map((p) => (
              <article className="card" key={p.title}>
                <h3>{p.title}</h3>
                <p className="muted" style={{ margin: 0 }}>{p.text}</p>
              </article>
            ))}
          </div>
        </div>
      </section>

      {/* ---------- resource efficiency ---------- */}
      <section className="section section--dark" aria-labelledby="memory-title">
        <div className="wrap split">
          <div className="split__copy">
            <h2 id="memory-title">Memory is a budget, not a surprise.</h2>
            <p className="lede" style={{ marginTop: '1.25rem' }}>
              Browsers grow tabs until the machine runs out. Aeris accounts for memory per tab,
              per process, and treats most of it as reclaimable — trims and hibernation happen in
              the background, never to the tab you are using.
            </p>
            <ul className="feature-list">
              <li><strong>Measured per tab.</strong> Private memory per renderer process, shown on the <code>aeris:memory</code> dashboard.</li>
              <li><strong>Protected state.</strong> Foreground tabs, unsaved form input and unknown states are never touched automatically.</li>
              <li><strong>Reclaimable first.</strong> Raster caches trim before processes hibernate; hibernation keeps URL, history and scroll.</li>
            </ul>
            <p style={{ marginTop: '1.5rem' }}>
              <a className="btn btn--accent" href="performance.html">How the governor works</a>
            </p>
          </div>
          <figure className="frame">
            <div className="frame__bar"><span className="frame__dots"><i /><i /><i /></span><span>aeris:memory</span></div>
            <img src="img/render-fixture.png" width="800" height="600" loading="lazy"
              alt="A page rendered by Aeris showing a teal heading, paragraphs with bold and italic text, a bordered card, centered text and Greek, Cyrillic and Chinese fallback glyphs." />
            <figcaption>The engine&rsquo;s own render of a local fixture page — no browser engine involved.</figcaption>
          </figure>
        </div>
      </section>

      {/* ---------- conformance ---------- */}
      <section className="section" id="passes" aria-labelledby="passes-title">
        <div className="wrap">
          <h2 id="passes-title">How much of the web it passes</h2>
          <p className="lede" style={{ marginTop: '1rem' }}>
            Results from the official conformance suites at pinned revisions, every test counted.
            The commands to reproduce them are in the repository.
          </p>
          <table className="ledger" style={{ marginTop: '2rem' }}>
            <thead>
              <tr>
                <th scope="col">Suite</th>
                <th scope="col" className="num">Passing</th>
                <th scope="col" className="num">Total</th>
                <th scope="col" className="ledger__meter"><span className="visually-hidden">Share passing</span></th>
              </tr>
            </thead>
            <tbody>
              {SUITES.map((s) => {
                const pct = (s.passing / s.total) * 100
                return (
                  <tr key={s.name}>
                    <td>
                      {s.name}
                      <div className="muted">{s.note}</div>
                    </td>
                    <td className="num">{fmt(s.passing)}</td>
                    <td className="num">{fmt(s.total)}</td>
                    <td className="ledger__meter">
                      <span className="meter" role="img" aria-label={`${pct.toFixed(1)} percent passing`}>
                        <i style={{ width: `${pct}%` }} />
                      </span>
                    </td>
                  </tr>
                )
              })}
            </tbody>
          </table>
          <p className="muted" style={{ marginTop: '1rem' }}>
            Suites pinned at WPT 36adfd3 and Test262 2e72a64. Full denominators and evidence are
            recorded in the <a href={STATUS_URL}>implementation status</a>.
          </p>
        </div>
      </section>

      {/* ---------- security ---------- */}
      <section className="section" aria-labelledby="security-title">
        <div className="wrap split split--flip">
          <div className="split__copy">
            <h2 id="security-title">Isolation before exposure.</h2>
            <p className="lede" style={{ marginTop: '1.25rem' }}>
              Page content never runs in the browser process. Each tab is a separate process under
              seccomp and namespaces, with no network or filesystem access of its own — and Aeris
              stays offline until that model is proven on each platform.
            </p>
            <ul className="feature-list">
              <li><strong>Fail closed.</strong> If the sandbox cannot be established, the tab does not run.</li>
              <li><strong>Brokered everything.</strong> Fonts, subresources, cookies and storage are served by the browser process under policy.</li>
              <li><strong>Honest limits.</strong> No audit yet, unsigned builds, loopback only — stated plainly, not buried.</li>
            </ul>
            <p style={{ marginTop: '1.5rem' }}>
              <a className="btn btn--ghost" href="security.html">Read the security model</a>
            </p>
          </div>
          <figure className="frame">
            <div className="frame__bar"><span className="frame__dots"><i /><i /><i /></span><span>scripted fixture render</span></div>
            <img src="img/render-script.png" width="800" height="600" loading="lazy"
              alt="A scripted fixture page rendered by Aeris inside its sandboxed renderer process." />
            <figcaption>Scripts execute inside the sandboxed renderer; the browser process only receives a validated display list.</figcaption>
          </figure>
        </div>
      </section>

      {/* ---------- limits ---------- */}
      <section className="section" aria-labelledby="limits-title" style={{ paddingTop: 0 }}>
        <div className="wrap">
          <h2 id="limits-title">What it cannot do yet</h2>
          <div className="grid-2" style={{ marginTop: '1.75rem' }}>
            {LIMITS.map((l) => (
              <p key={l} style={{ margin: 0 }}>{l}</p>
            ))}
          </div>
          <p className="muted" style={{ marginTop: '1.5rem' }}>
            The <a href={STATUS_URL}>implementation status</a> lists every supported feature,
            deviation and release blocker. <a href="roadmap.html">Roadmap</a> shows what is planned.
          </p>
        </div>
      </section>

      {/* ---------- final CTA ---------- */}
      <section className="section section--dark" aria-labelledby="cta-title">
        <div className="wrap">
          <h2 id="cta-title">Try the developer preview.</h2>
          <p className="lede" style={{ marginTop: '1.25rem' }}>
            Linux x86_64 today — tarball and .deb, with checksums and an SBOM. Windows is in
            verification, not yet shipped.
          </p>
          <div className="hero__actions">
            <a className="btn btn--accent" href="download.html">Download for Linux</a>
            <a className="link-arrow" href={REPO_URL}>Read the source ↗</a>
          </div>
        </div>
      </section>
    </PageShell>
  )
}
