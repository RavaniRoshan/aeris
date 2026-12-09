import { AerisHero } from '../hero/AerisHero'
import { Footer, Header } from './Layout'
import { LIMITS, PARTS, REPO_URL, STATUS_URL, SUITES, VERSION } from './data'

const fmt = (n: number) => n.toLocaleString('en-US')

export function Landing() {
  return (
    <>
      <Header current="home" />
      <main>
        <section className="hero" aria-labelledby="hero-title">
          <div className="hero__copy">
            <h1 id="hero-title">A web browser with an engine of its own.</h1>
            <p className="lede">
              Aeris parses HTML, runs the CSS cascade, lays out pages, executes JavaScript and paints pixels with code written for this project in Rust. It does
              not embed Chromium, WebKit, Gecko, Servo, V8 or any other existing engine.
            </p>
            <div className="actions">
              <a className="button" href="download.html">
                Download for Linux
              </a>
              <a className="link-quiet" href={REPO_URL}>
                Read the source
              </a>
            </div>
            <p className="note">Developer preview {VERSION}. Opens local pages and servers on your own machine only.</p>
          </div>
          <figure className="hero__demo">
            <AerisHero />
            <figcaption>
              An illustration of the desktop shell, built from its real tab strip, new-tab page and terminal output. It is not a screen recording. Each new tab
              starts its own sandboxed renderer process.
            </figcaption>
          </figure>
        </section>

        <section className="section" aria-labelledby="inside">
          <h2 id="inside">What is inside</h2>
          <dl className="parts">
            {PARTS.map((p) => (
              <div key={p.name} className="parts__item">
                <dt>{p.name}</dt>
                <dd>{p.text}</dd>
              </div>
            ))}
          </dl>
        </section>

        <section className="section" aria-labelledby="passes">
          <h2 id="passes">How much of the web it passes</h2>
          <p className="section__intro">
            Results from the official conformance suites at pinned revisions, with every test counted. The commands to reproduce them are in the repository.
          </p>
          <table className="ledger">
            <thead>
              <tr>
                <th scope="col">Suite</th>
                <th scope="col" className="num">
                  Passing
                </th>
                <th scope="col" className="num">
                  Total
                </th>
                <th scope="col" className="ledger__meter">
                  <span className="visually-hidden">Share passing</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {SUITES.map((s) => {
                const pct = (s.passing / s.total) * 100
                return (
                  <tr key={s.name}>
                    <td>{s.name}</td>
                    <td className="num">{fmt(s.passing)}</td>
                    <td className="num">{fmt(s.total)}</td>
                    <td className="ledger__meter">
                      <span className="meter" role="img" aria-label={`${pct.toFixed(1)} percent`}>
                        <i style={{ width: `${pct}%` }} />
                      </span>
                    </td>
                  </tr>
                )
              })}
            </tbody>
          </table>
          <p className="note">
            Test262 at 2e72a64 counts strict and sloppy runs separately; most of its failures are Temporal and Intl, which are not implemented yet. WPT is pinned at
            36adfd3.
          </p>
        </section>

        <section className="section proof" aria-labelledby="output">
          <h2 id="output">Real output, unedited</h2>
          <figure>
            <img
              src="img/m2-render.png"
              width="800"
              height="600"
              loading="lazy"
              alt="A test page rendered by Aeris: a teal heading, a paragraph with bold, italic, a link, highlighted text and inline code, a bordered card, a centered line, preformatted text and Greek, Cyrillic and Chinese fallback text."
            />
            <figcaption>
              The engine's own render of <code>tests/fixtures/m2-render.html</code>, written by <code>aeris-headless render</code>. Fonts come from your system,
              including the fallback for Greek, Cyrillic and Chinese.
            </figcaption>
          </figure>
        </section>

        <section className="section" aria-labelledby="limits">
          <h2 id="limits">What it cannot do yet</h2>
          <ul className="limits">
            {LIMITS.map((l) => (
              <li key={l}>{l}</li>
            ))}
          </ul>
          <p className="section__intro">
            The <a href={STATUS_URL}>implementation status</a> lists every supported feature, deviation and release blocker.
          </p>
        </section>

        <section className="cta" aria-label="Download">
          <p className="cta__text">Try the developer preview on Linux.</p>
          <a className="button" href="download.html">
            Download for Linux
          </a>
        </section>
      </main>
      <Footer />
    </>
  )
}
