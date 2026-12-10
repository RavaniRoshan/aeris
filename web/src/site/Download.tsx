import { useEffect, useState } from 'react'
import { PageShell } from './Layout'
import { RELEASES, REPO_URL, VERSION } from './content'

type Os = 'linux' | 'windows' | 'macos' | ''

function detectOs(): Os {
  if (typeof navigator === 'undefined') return ''
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  const p = nav.userAgentData?.platform || navigator.platform || navigator.userAgent || ''
  if (/win/i.test(p)) return 'windows'
  if (/mac|iphone|ipad/i.test(p)) return 'macos'
  if (/linux|x11|cros/i.test(p)) return 'linux'
  return ''
}

export function Download() {
  const [os, setOs] = useState<Os>('')
  const [selected, setSelected] = useState<Os>('')
  useEffect(() => {
    const d = detectOs()
    setOs(d)
    setSelected(d || 'linux')
  }, [])
  const rel = RELEASES[0]
  const linuxArts = rel.artifacts.filter((a) => a.platform === 'linux')
  const pick = selected || os || 'linux'

  return (
    <PageShell current="download">
      <section className="section" style={{ paddingBottom: '1rem' }}>
        <div className="wrap">
          <h1 style={{ fontSize: 'var(--h2-size)', maxWidth: '24ch' }}>Download Aeris</h1>
          <p className="lede" style={{ marginTop: '1.25rem' }}>
            Developer preview {VERSION} for Linux x86_64. It opens local HTML files and servers on
            your own machine — for trying the engine, not everyday browsing yet.
          </p>
          <div className="hero__actions" role="tablist" aria-label="Platform">
            {(['linux', 'windows', 'macos'] as Os[]).map((o) => (
              <button
                key={o}
                type="button"
                role="tab"
                aria-selected={pick === o}
                className={`btn ${pick === o ? 'btn--dark' : 'btn--ghost'} btn--sm`}
                onClick={() => setSelected(o)}
              >
                {o === 'linux' ? 'Linux' : o === 'windows' ? 'Windows' : 'macOS'}
                {os === o ? ' · your system' : ''}
              </button>
            ))}
          </div>
        </div>
      </section>

      <section className="section" style={{ paddingTop: '0.5rem' }} aria-label="Downloads">
        <div className="wrap">
          {pick === 'linux' && (
            <article className={`platform ${os === 'linux' ? 'platform--mine' : ''}`}>
              <div className="platform__head">
                <h2>Linux, x86_64</h2>
                {os === 'linux' && <span className="platform__mine">Your system</span>}
                <span className="badge badge--accent">{rel.channel} · v{rel.version}</span>
              </div>
              <p className="muted" style={{ marginTop: '0.75rem' }}>
                Needs X11 or XWayland and a kernel that allows unprivileged user namespaces and
                seccomp. The renderer refuses to start without its sandbox. Packages are unsigned.
              </p>
              <div className="hero__actions">
                {linuxArts.map((a) => (
                  <a key={a.filename} className="btn btn--dark btn--sm" href={`${REPO_URL}/releases/download/v${rel.version}/${a.filename}`}>
                    {a.format.split('(')[0].trim()}
                    {a.sizeBytes ? ` (${(a.sizeBytes / 1048576).toFixed(1)} MB)` : ''}
                  </a>
                ))}
                <a className="link-arrow" href={`${REPO_URL}/releases/download/v${rel.version}/SHA256SUMS`}>SHA256SUMS ↗</a>
                <a className="link-arrow" href={`${REPO_URL}/releases/download/v${rel.version}/sbom.cdx.json`}>SBOM ↗</a>
              </div>
              <p className="muted">Published {rel.publishedAt}. Verify with <code>sha256sum -c SHA256SUMS</code> before installing.</p>
            </article>
          )}
          {pick === 'windows' && (
            <article className={`platform ${os === 'windows' ? 'platform--mine' : ''}`} id="windows">
              <div className="platform__head">
                <h2>Windows</h2>
                {os === 'windows' && <span className="platform__mine">Your system</span>}
                <span className="badge">not available yet</span>
              </div>
              <p className="muted" style={{ marginTop: '0.75rem' }}>
                There is no Windows build yet: the windowing and sandbox adapters do not exist.
                CI verifies the fail-closed behavior on every push. When builds ship they will be
                unsigned previews first — Windows SmartScreen will warn, and that warning should be
                taken seriously, not bypassed.
              </p>
              <p style={{ marginTop: '1rem' }}>
                <a className="btn btn--ghost btn--sm" href="roadmap.html">See the platform roadmap</a>
              </p>
            </article>
          )}
          {pick === 'macos' && (
            <article className={`platform ${os === 'macos' ? 'platform--mine' : ''}`}>
              <div className="platform__head">
                <h2>macOS</h2>
                {os === 'macos' && <span className="platform__mine">Your system</span>}
                <span className="badge">not available yet</span>
              </div>
              <p className="muted" style={{ marginTop: '0.75rem' }}>
                No macOS build exists yet, for the same reason as Windows: no windowing or sandbox
                adapter. CI gates fail closed on every push until those land.
              </p>
            </article>
          )}
        </div>
      </section>

      <section className="section" style={{ paddingTop: '0.5rem' }} aria-labelledby="install-title">
        <div className="wrap prose">
          <h2 id="install-title">Install on Linux</h2>
          <ol className="steps">
            <li>
              <p>Verify the download against the published checksums:</p>
              <pre><code>{`sha256sum -c SHA256SUMS`}</code></pre>
            </li>
            <li>
              <p>Portable tarball (per-user, no root):</p>
              <pre><code>{`tar -xzf aeris-${VERSION}-linux-x86_64.tar.gz
cd aeris-${VERSION}-linux-x86_64
./install.sh`}</code></pre>
            </li>
            <li>
              <p>Or the Debian package:</p>
              <pre><code>{`sudo apt install ./aeris_${VERSION}_amd64.deb`}</code></pre>
            </li>
            <li>
              <p>Open a local page, or a server on your machine:</p>
              <pre><code>{`aeris-desktop ~/page.html
aeris-desktop http://127.0.0.1:8000/`}</code></pre>
            </li>
          </ol>
          <p className="muted">
            Uninstall with <code>~/.local/share/aeris/uninstall.sh</code> — your profile stays unless
            you add <code>--purge</code>. Report problems on the{' '}
            <a href={`${REPO_URL}/issues`}>issue tracker</a>.
          </p>
          <h2 style={{ marginTop: '3rem' }}>Build from source</h2>
          <pre><code>{`git clone ${REPO_URL}
cd aeris
cargo run --release -p aeris-desktop -- tests/fixtures/m2-render.html`}</code></pre>
          <p className="muted">
            The packages also ship <code>aeris-headless</code> (render a page to PNG) and{' '}
            <code>aeris-js</code> (JavaScript shell). Release files are unsigned and no independent
            security audit has happened yet.
          </p>
        </div>
      </section>
    </PageShell>
  )
}
