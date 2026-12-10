import { useEffect, useState } from 'react'
import { Footer, Header } from './Layout'
import { REPO, REPO_URL } from './data'

type Asset = { name: string; size: number; browser_download_url: string }
type Release = { name: string; tag_name: string; draft: boolean; published_at: string | null; assets: Asset[] }
type Found =
  | { state: 'loading' }
  | { state: 'none' }
  | { state: 'error' }
  | { state: 'ok'; name: string; date: string; tgz?: Asset; deb?: Asset; sums?: Asset; sbom?: Asset }

const RELEASES = `${REPO_URL}/releases`

function useLatestRelease(): Found {
  const [found, setFound] = useState<Found>({ state: 'loading' })
  useEffect(() => {
    let live = true
    // Includes prereleases: the developer preview is published as one.
    fetch(`https://api.github.com/repos/${REPO}/releases?per_page=10`, { headers: { Accept: 'application/vnd.github+json' } })
      .then((r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`)
        return r.json() as Promise<Release[]>
      })
      .then((list) => {
        if (!live) return
        const rel = list.find((r) => !r.draft)
        if (!rel) return setFound({ state: 'none' })
        const find = (n: string) => rel.assets.find((a) => a.name === n)
        setFound({
          state: 'ok',
          name: rel.name || rel.tag_name,
          date: (rel.published_at ?? '').slice(0, 10),
          tgz: find('aeris-linux-x86_64.tar.gz'),
          deb: rel.assets.find((a) => a.name.endsWith('.deb')),
          sums: find('SHA256SUMS'),
          sbom: find('sbom.cdx.json'),
        })
      })
      .catch(() => live && setFound({ state: 'error' }))
    return () => {
      live = false
    }
  }, [])
  return found
}

function detectOs(): 'linux' | 'windows' | 'mac' | '' {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  const p = nav.userAgentData?.platform || navigator.platform || navigator.userAgent || ''
  if (/win/i.test(p)) return 'windows'
  if (/mac|iphone|ipad/i.test(p)) return 'mac'
  if (/linux|x11|cros/i.test(p)) return 'linux'
  return ''
}

export function Download() {
  const rel = useLatestRelease()
  const [os, setOs] = useState<string>('')
  useEffect(() => setOs(detectOs()), [])
  const href = (a?: Asset) => a?.browser_download_url ?? RELEASES
  const ok = rel.state === 'ok' ? rel : null
  const status =
    rel.state === 'loading'
      ? 'Looking up the newest release.'
      : rel.state === 'none'
        ? 'No release has been published yet. Build from source in the meantime.'
        : rel.state === 'error'
          ? 'Could not reach GitHub to find the newest release. The links open the releases page instead.'
          : `${rel.name}, published ${rel.date}${rel.tgz ? `, ${(rel.tgz.size / 1048576).toFixed(1)} MB` : ''}.`

  return (
    <>
      <Header current="download" />
      <main>
        <section className="dl-head">
          <h1>Download Aeris</h1>
          <p className="lede">
            The developer preview runs on Linux. It opens local HTML files and servers on your own machine, and it is meant for trying the engine, not for
            everyday browsing.
          </p>
        </section>

        <section className="platforms" aria-label="Platforms">
          <article className="platform platform--available" data-mine={os === 'linux' || undefined}>
            <div className="platform__head">
              <h2>Linux, x86_64</h2>
              {os === 'linux' && <span className="platform__mine">Your system</span>}
            </div>
            <p>
              Needs X11 or XWayland and a kernel that allows unprivileged user namespaces and seccomp. The renderer refuses to start without its sandbox.
            </p>
            <div className="actions">
              <a className="button" href={href(ok?.tgz)}>
                Download for Linux
              </a>
              <a className="link-quiet" href={href(ok?.deb)}>
                .deb package
              </a>
              <a className="link-quiet" href={href(ok?.sums)}>
                SHA256SUMS
              </a>
              <a className="link-quiet" href={href(ok?.sbom)}>
                SBOM
              </a>
            </div>
            <p className="note" aria-live="polite">
              {status}
            </p>
          </article>
          <article className="platform" id="windows" data-mine={os === 'windows' || undefined}>
            <div className="platform__head">
              <h2>Windows</h2>
              {os === 'windows' && <span className="platform__mine">Your system</span>}
            </div>
            <p className="note">
              Not available yet. The window shell and the renderer sandbox exist only for Linux so far, and a Windows build needs its own sandbox before it
              ships. When it ships it will be an unsigned preview first (Windows SmartScreen will warn); it will never be labeled signed or stable without a
              certificate and a native verification run.
            </p>
          </article>
          <article className="platform" data-mine={os === 'mac' || undefined}>
            <div className="platform__head">
              <h2>macOS</h2>
              {os === 'mac' && <span className="platform__mine">Your system</span>}
            </div>
            <p className="note">Not available yet, for the same reason: there is no macOS window shell or sandbox yet.</p>
          </article>
        </section>

        <section className="section" aria-labelledby="install">
          <h2 id="install">Install on Linux</h2>
          <ol className="steps">
            <li>
              <p>Check the download against the published checksums, from the folder holding both files:</p>
              <pre>
                <code>sha256sum --ignore-missing -c SHA256SUMS</code>
              </pre>
            </li>
            <li>
              <p>
                Unpack it and run the installer. It installs into <code>~/.local</code> and does not need root:
              </p>
              <pre>
                <code>{'tar -xzf aeris-linux-x86_64.tar.gz\ncd aeris-*-linux-x86_64\n./install.sh'}</code>
              </pre>
            </li>
            <li>
              <p>Or install the Debian package (Ubuntu/Debian, amd64):</p>
              <pre>
                <code>{'sudo apt install ./aeris_0.0.1_amd64.deb'}</code>
              </pre>
            </li>
            <li>
              <p>Open a local page, or a server on your machine:</p>
              <pre>
                <code>{'aeris-desktop ~/page.html\naeris-desktop http://127.0.0.1:8000/'}</code>
              </pre>
            </li>
          </ol>
          <p className="section__intro">
            To uninstall, run <code>~/.local/share/aeris/uninstall.sh</code>. Your profile (cookies and local storage) stays unless you add <code>--purge</code>.
          </p>
        </section>

        <section className="section" aria-labelledby="source">
          <h2 id="source">Build from source</h2>
          <p className="section__intro">
            With the Rust toolchain pinned in <code>rust-toolchain.toml</code>:
          </p>
          <pre className="section__intro">
            <code>{`git clone ${REPO_URL}\ncd aeris\ncargo run --release -p aeris-desktop -- tests/fixtures/m2-render.html`}</code>
          </pre>
          <p className="section__intro">
            The package also includes <code>aeris-headless</code>, which renders a page to PNG, and <code>aeris-js</code>, a JavaScript shell.
          </p>
        </section>
      </main>
      <Footer>
        <p>
          Release files are unsigned, and no independent security audit has happened yet. Report problems on the <a href={`${REPO_URL}/issues`}>issue tracker</a>.
        </p>
      </Footer>
    </>
  )
}
