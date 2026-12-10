import { PageShell, type PageId } from './Layout'
import { GovernorStage } from '../stages/GovernorStage'
import { ProcessStage } from '../stages/ProcessStage'
import { SuitesStage } from '../stages/SuitesStage'
import { BENCH_URL, LIMITS, PARTS, REPO_URL, ROADMAP, STATUS_URL, SUITES, RELEASES, VERSION, fmt } from './content'

function PageHead({ title, lede, no }: { title: string; lede: string; no?: string }) {
  return (
    <section className="page-head">
      <div className="wrap">
        {no && <p className="kicker mono">§{no} — Aeris {title}</p>}
        <h1>{title}</h1>
        <p className="lede">{lede}</p>
      </div>
    </section>
  )
}

export function Features() {
  return (
    <PageShell current="features">
      <PageHead no="1" title="Features that exist today" lede="Everything below is implemented in the current build and covered by tests. Anything not listed here is either missing or explicitly reported as unsupported by the engine — nothing pretends to work." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap">
          <div className="grid-3">
            {PARTS.map((p) => (
              <article className="card" key={p.title}>
                <h3>{p.title}</h3>
                <p className="muted" style={{ margin: 0 }}>{p.text}</p>
              </article>
            ))}
          </div>
          <h2 style={{ marginTop: '4rem' }}>Browser chrome</h2>
          <div className="grid-2" style={{ marginTop: '1.5rem' }}>
            <article className="card">
              <h3>Everyday browsing</h3>
              <p className="muted" style={{ margin: 0 }}>Tabs with pin/close/restore, back/forward history, reload, address bar with origin display, find-free keyboard-first navigation (Ctrl+L/T/W/Shift+T/R/1–9/Tab/J/H), zoom, bookmarks and history pages.</p>
            </article>
            <article className="card">
              <h3>Memory dashboard</h3>
              <p className="muted" style={{ margin: 0 }}><code>aeris:memory</code> shows per-tab renderer memory, pressure state and recent governor interventions. Background tabs trim or hibernate; your current tab is never touched automatically.</p>
            </article>
          </div>
          <h2 style={{ marginTop: '4rem' }}>Notable gaps</h2>
          <ul className="feature-list" style={{ maxWidth: 'var(--measure)' }}>
            {LIMITS.map((l) => <li key={l}>{l}</li>)}
          </ul>
          <p className="muted">
            Full supported/unsupported lists with evidence: <a href={STATUS_URL}>implementation status</a>.
          </p>
        </div>
      </section>
    </PageShell>
  )
}

export function Performance() {
  return (
    <PageShell current="performance">
      <PageHead no="2" title="Performance and memory" lede="Aeris is built around a resource governor: memory is budgeted per tab and per process, reclaimable caches are trimmed first, and background tabs hibernate under pressure — with your active work always protected." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>The model</h2>
          <p>Every tab&rsquo;s renderer is sampled for private memory. The governor escalates in order: trim reconstructible caches, freeze idle background tabs, hibernate the least-recently-used ones — revalidating protection (foreground, unsaved form input, pinned, unknown state) immediately before any action. Decisions expire after 10 seconds and are journaled locally.</p>
          <figure className="stage-figure" style={{ margin: '2.5rem 0' }}>
            <GovernorStage />
            <figcaption className="muted">Pressure rises → trim → hibernate. Foreground and protected tabs are revalidated before every action.</figcaption>
          </figure>
          <h2 style={{ marginTop: '2.5rem' }}>Measured results</h2>
          <p>JavaScript micro-benchmarks (release build, Ryzen 7 4800H, recorded in <a href={BENCH_URL}>docs/benchmarks.md</a>):</p>
          <table className="ledger">
            <thead><tr><th scope="col">Workload</th><th scope="col" className="num">Time</th></tr></thead>
            <tbody>
              <tr><td>fib(25) recursive</td><td className="num">72 ms</td></tr>
              <tr><td>3M-iteration loop on globals</td><td className="num">863 ms</td></tr>
              <tr><td>200k object allocations + for-of</td><td className="num">483 ms</td></tr>
              <tr><td>20k string concatenations</td><td className="num">31 ms</td></tr>
            </tbody>
          </table>
          <p style={{ marginTop: '1.25rem' }}>One offline tab (browser + renderer processes) measures ≈17.3 MiB PSS on the reference laptop. A paired Chrome comparison is not claimed: the harness is blocked on this machine (see the benchmark notes) and numbers without a matching workload would mislead.</p>
          <h2 style={{ marginTop: '2.5rem' }}>Reproduce</h2>
          <pre><code>{`./target/release/aeris-js --max-steps 10000000000 bench/js/micro.js
python3 tools/bench.py`}</code></pre>
          <p className="muted">Raw samples and methodology: <a href={BENCH_URL}>docs/benchmarks.md</a>.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function Security() {
  return (
    <PageShell current="security">
      <PageHead no="3" title="Security model, stated plainly" lede="Aeris treats every renderer as compromised. This page describes what is enforced today, what is not, and why the browser stays offline until each platform proves its sandbox." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>What is enforced (Linux x86_64)</h2>
          <ul>
            <li><strong>Per-tab processes.</strong> Each tab runs in its own renderer process; a crash or compromise is contained to that tab.</li>
            <li><strong>Kernel sandbox.</strong> seccomp allowlist, namespaces, <code>no_new_privs</code>, zero file-size/core limits — entered before any page input is read. If it cannot be established, the tab does not run.</li>
            <li><strong>Brokered capabilities.</strong> Fonts, subresources, cookies and storage are served by the browser process under policy; the renderer has no network or filesystem access of its own.</li>
            <li><strong>Validated frames.</strong> Display lists from renderers are bounded and checked (stale epochs, invalid geometry) before rasterization.</li>
            <li><strong>Profile hardening.</strong> Exclusive profile lock, private permissions, atomic storage writes; corrupt records are rejected, never silently dropped.</li>
          </ul>
          <figure className="stage-figure" style={{ margin: '2.5rem 0' }}>
            <ProcessStage />
            <figcaption className="muted">The panel names the boundary; the leader ties it to the renderer chip in the page.</figcaption>
          </figure>
          <h2 style={{ marginTop: '2.5rem' }}>What is not true yet</h2>
          <ul>
            <li>No independent security audit has been completed.</li>
            <li>Windows and macOS have no sandbox or windowing yet — CI verifies they fail closed.</li>
            <li>Internet access is disabled (loopback and local files only) until per-OS confinement evidence exists.</li>
            <li>Packages are unsigned; the project license is not yet chosen.</li>
          </ul>
          <h2 style={{ marginTop: '2.5rem' }}>Reporting</h2>
          <p>Report vulnerabilities on the <a href={`${REPO_URL}/issues`}>issue tracker</a>. Please do not attach secrets, profiles or page content to reports.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function Architecture() {
  return (
    <PageShell current="architecture">
      <PageHead no="4" title="Independent Rust architecture" lede="Aeris separates the trusted browser process from untrusted renderers, in the spirit of Chromium&rsquo;s process model — but every layer, including the JavaScript engine, is original Rust code." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap">
          <div className="grid-2">
            {[
              ['Browser process', 'Trusted coordinator: navigation commits, tabs, address bar, permissions, profile. Parses only its own compiled-in chrome and IPC frames — never page HTML.'],
              ['Renderer processes', 'One per tab, sandboxed before input. Own document, style, layout and the JS realm; return validated display lists.'],
              ['Engine crates', 'aeris-html (tokenizer/tree builder), aeris-dom (arena DOM), aeris-css/style, aeris-layout, aeris-text (shaping), aeris-raster (CPU paint).'],
              ['JavaScript engine', 'aeris-js: lexer, parser, bytecode compiler, interpreter and precise mark/sweep GC — typed values, realms, promises, modules, generators.'],
              ['IPC protocol', 'Framed, bounded, versioned messages with doc/epoch validation; stale or oversized frames are rejected and the renderer killed.'],
              ['Resource governor', 'Samples per-tab memory and applies trim/freeze/hibernate under pressure with protection revalidation and a local journal.'],
            ].map(([t, d]) => (
              <article className="card" key={t}>
                <h3>{t}</h3>
                <p className="muted" style={{ margin: 0 }}>{d}</p>
              </article>
            ))}
          </div>
          <figure className="stage-figure" style={{ marginTop: '3rem' }}>
            <SuitesStage />
            <figcaption className="muted">Measured pass rates at pinned revisions — the same numbers as the tables, animated once.</figcaption>
          </figure>
          <p className="muted" style={{ marginTop: '2rem' }}>
            Forbidden by policy (ADR 0001): CEF, Chromium, Blink, V8, Gecko, Servo, WebKit, system
            WebViews and third-party JS engines in the shipped runtime. Audited low-level primitives
            (font shaping, raster, TLS via rustls for loopback) are permitted and recorded in the SBOM.
            Full detail: <a href={STATUS_URL}>implementation status</a>.
          </p>
        </div>
      </section>
    </PageShell>
  )
}

export function Changelog() {
  return (
    <PageShell current="changelog">
      <PageHead no="5" title="Changelog" lede="Release history with downloads and known issues. Versions are never invented — every entry below corresponds to a real published artifact." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          {RELEASES.map((r) => (
            <article className="release" key={r.version} id={`v${r.version}`}>
              <h2>
                Aeris {r.version} <span className="badge badge--accent">{r.channel}</span>
              </h2>
              <p className="muted">
                {r.publishedAt} · commit <code>{r.commit}</code> ·{' '}
                <a href={`${REPO_URL}/releases/tag/v${r.version}`}>GitHub release ↗</a>
              </p>
              <h3 style={{ marginTop: '1.25rem' }}>Changes</h3>
              <ul>
                {r.notes.map((n) => <li key={n}>{n}</li>)}
              </ul>
              <h3 style={{ marginTop: '1.25rem' }}>Artifacts</h3>
              <ul>
                {r.artifacts.map((a) => (
                  <li key={a.filename}>
                    <code>{a.filename}</code> — {a.format}
                    {a.sizeBytes ? ` (${(a.sizeBytes / 1048576).toFixed(1)} MB)` : ''} · {a.signatureStatus}
                  </li>
                ))}
              </ul>
              <h3 style={{ marginTop: '1.25rem' }}>Known issues</h3>
              <ul>
                {r.knownIssues.map((n) => <li key={n}>{n}</li>)}
              </ul>
              <p style={{ marginTop: '1rem' }}>
                <a className="btn btn--dark btn--sm" href="download.html">Download {r.version}</a>
              </p>
            </article>
          ))}
        </div>
      </section>
    </PageShell>
  )
}

export function Docs() {
  const links: [string, string][] = [
    ['Build from source', `${REPO_URL}#build-from-source`],
    ['Implementation status', STATUS_URL],
    ['Benchmarks', BENCH_URL],
    ['Design research', `${REPO_URL}/blob/main/docs/web-design-research.md`],
    ['Design system', `${REPO_URL}/blob/main/docs/web-design-system.md`],
    ['Architecture', `${REPO_URL}/blob/main/docs/web-architecture.md`],
    ['Deployment', `${REPO_URL}/blob/main/docs/web-deployment.md`],
    ['Embedding API', `${REPO_URL}/blob/main/docs/embedding.md`],
  ]
  return (
    <PageShell current="docs">
      <PageHead no="6" title="Documentation" lede="Build, run and understand Aeris. The canonical documents live in the repository; this page indexes them." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap doc-layout">
          <nav className="doc-nav" aria-label="Documentation">
            <a href="download.html">Install</a>
            <a href="architecture.html">Architecture</a>
            <a href="performance.html">Performance</a>
            <a href="security.html">Security</a>
            <a href={STATUS_URL}>Implementation status</a>
          </nav>
          <div className="prose">
            <h2>Quick start</h2>
            <pre><code>{`git clone ${REPO_URL}
cd aeris
cargo run --release -p aeris-desktop -- tests/fixtures/m2-render.html`}</code></pre>
            <h2 style={{ marginTop: '2.5rem' }}>Repository documents</h2>
            <ul>
              {links.map(([t, href]) => (
                <li key={href}><a href={href}>{t} ↗</a></li>
              ))}
            </ul>
            <h2 style={{ marginTop: '2.5rem' }}>Troubleshooting</h2>
            <p><strong>“sandbox unavailable”</strong> — the renderer refuses to run without seccomp/namespaces. On Linux this needs a kernel that permits unprivileged user namespaces (or pass <code>--smoke</code> checks to see the exact failure). Windows/macOS builds do not exist yet.</p>
            <p><strong>Blank window</strong> — Aeris needs X11 or XWayland. Under Wayland, run it through XWayland (<code>xhost +si:localuser:$USER</code> may be required under <code>xvfb-run</code>).</p>
          </div>
        </div>
      </section>
    </PageShell>
  )
}

export function Roadmap() {
  return (
    <PageShell current="roadmap">
      <PageHead no="7" title="Roadmap" lede="What exists, what is being built, and what is only proposed. This page is updated with the code — an item moves here only when tests prove it." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap">
          <div className="grid-2">
            {ROADMAP.map((r) => (
              <article className="card" key={r.area + r.state}>
                <h3>
                  {r.area} <span className="badge badge--accent">{r.state}</span>
                </h3>
                <ul style={{ margin: '0.6rem 0 0' }}>
                  {r.items.map((i) => <li key={i}>{i}</li>)}
                </ul>
              </article>
            ))}
          </div>
          <p className="muted" style={{ marginTop: '2rem' }}>
            Conformance today: {SUITES.map((s) => `${s.name} ${fmt(s.passing)}/${fmt(s.total)}`).join(' · ')}.
          </p>
        </div>
      </section>
    </PageShell>
  )
}

export function Community() {
  return (
    <PageShell current="community">
      <PageHead no="8" title="Community" lede="Aeris is built in the open. The most useful contributions today are conformance fixes, platform verification, and honest bug reports with local reproductions." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>Contribute</h2>
          <p>Clone the repository, run the acceptance suite (<code>bash tools/acceptance.sh</code>), and pick a failing conformance area from the <a href={STATUS_URL}>status document</a>. Every change should keep that suite green and update the denominators it affects.</p>
          <h2 style={{ marginTop: '2rem' }}>Report an issue</h2>
          <p>Use the <a href={`${REPO_URL}/issues`}>issue tracker</a>. Include the failing input (a local HTML file or a loopback URL), the expected behavior, and the relevant log line. Please do not attach profiles, cookies or credentials.</p>
          <h2 style={{ marginTop: '2rem' }}>Security reports</h2>
          <p>See the <a href="security.html">security page</a> for the current model and limitations before reporting.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function About() {
  return (
    <PageShell current="about">
      <PageHead no="WS—01" title="About Aeris" lede="Aeris is an independent browser engine and product, written from scratch in Rust by an open, test-driven process." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>Why</h2>
          <p>Browsers shape what the web can be, yet almost all of them share a handful of engines. Aeris exists to show that a small team can build a real browser engine independently — and to make <strong>memory efficiency</strong> a first-class, measurable property instead of an accident of implementation.</p>
          <h2 style={{ marginTop: '2rem' }}>How it is built</h2>
          <p>Every milestone ships with executable evidence: pinned upstream conformance suites (WPT, Test262, html5lib), exact denominators, and an acceptance flow that must stay green. Unsupported features fail loudly. There are no placeholder APIs returning success.</p>
          <h2 style={{ marginTop: '2rem' }}>Status</h2>
          <p>Developer preview {VERSION} for Linux x86_64. Loopback-only browsing; Windows and macOS are in CI verification (fail-closed gates green). See the <a href="roadmap.html">roadmap</a> and <a href={STATUS_URL}>implementation status</a>.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function Privacy() {
  return (
    <PageShell current="privacy">
      <PageHead no="WS—02" title="Privacy" lede="What Aeris (the browser) and this website collect — which is, by design, as little as possible." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>The browser</h2>
          <ul>
            <li>No telemetry, analytics or crash reporting by default — diagnostics are local files you opt into.</li>
            <li>No accounts, sync or tracking services required for browsing.</li>
            <li>Console output from pages is never printed unless you set <code>AERIS_DEVTOOLS_CONSOLE=1</code>.</li>
            <li>Governor journal records tab ids and reasons, never full URLs or page content.</li>
          </ul>
          <h2 style={{ marginTop: '2rem' }}>This website</h2>
          <p>Static pages served from GitHub Pages. The download page queries the GitHub API from your browser to find the latest release — that request goes to GitHub, like any asset load. No analytics, cookies or fingerprinting scripts are installed by this site.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function License() {
  return (
    <PageShell current="license">
      <PageHead no="WS—03" title="License" lede="The project license has not been chosen yet. This page states the current position precisely so nobody has to guess." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap prose">
          <h2>Project code</h2>
          <p>No project license has been chosen (owner decision, recorded in <code>Cargo.toml</code>). Until one is adopted, all rights are reserved. Source is public for reading and evaluation.</p>
          <h2 style={{ marginTop: '2rem' }}>Third-party components</h2>
          <p>Every distribution ships a CycloneDX SBOM and third-party notices. Bundled crates are permissively licensed (MIT/Apache-2.0 variants, BSD, ISC, Zlib, Unicode-3.0). The website hero kit (Stageshow) is MIT. No Chrome trademarks, proprietary assets or unlicensed fonts are used anywhere.</p>
          <p>When the owner chooses a license (the working suggestion is dual MIT/Apache-2.0), this page and the repository manifests will be updated in the same change.</p>
        </div>
      </section>
    </PageShell>
  )
}

export function NotFound() {
  return (
    <PageShell current="404">
      <PageHead no="ERR—404" title="Page not found" lede="That page doesn’t exist — or it moved. Everything routes from here." />
      <section className="section" style={{ paddingTop: '1rem' }}>
        <div className="wrap">
          <div className="hero__actions">
            <a className="btn btn--dark" href="./">Back to the overview</a>
            <a className="btn btn--ghost" href="download.html">Download Aeris</a>
            <a className="link-arrow" href="docs.html">Read the docs →</a>
          </div>
        </div>
      </section>
    </PageShell>
  )
}
