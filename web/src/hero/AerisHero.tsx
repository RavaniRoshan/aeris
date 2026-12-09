import { Collapse, Prompt, Stage, States, Text, Window, type Act, type Rect } from '../kit'
import './hero.css'

// The landing page hero: a new tab, a loopback address typed into it, the page rendered,
// and the terminal reporting the tab's own sandboxed renderer process. The chrome, the
// new-tab page, the window title and the terminal lines are the desktop shell's real
// strings (apps/aeris-desktop/src/ui.rs, main.rs, browser.rs); the docs pages are sample
// content of the kind Aeris renders (block, list and flex layout).

type Page = 'docs' | 'newtab' | 'pipeline'
type Line = { id: number; kind: 'prompt' | 'renderer'; pid: number; open: boolean }

type S = {
  /** The second tab exists (kept mounted so it closes with an exit). */
  tab2: boolean
  active: 0 | 1
  tab2Loaded: boolean
  /** The address bar is being edited (Aeris shows "Aeris" and a teal caret). */
  editing: boolean
  typed: string
  page: Page
  lines: Line[]
  nextPid: number
  nextId: number
}

const DOCS_URL = 'http://localhost/docs/index.html'
const TYPED = 'localhost/pipeline'
const PIPELINE_URL = 'http://localhost/pipeline'

const initial: S = {
  tab2: false,
  active: 0,
  tab2Loaded: false,
  editing: false,
  typed: '',
  page: 'docs',
  lines: [
    { id: 0, kind: 'prompt', pid: 0, open: true },
    { id: 1, kind: 'renderer', pid: 48213, open: true },
  ],
  nextPid: 48230,
  nextId: 2,
}

// The payoff: two tabs, the new page rendered, the new tab's renderer reported.
const POSTER: S = {
  ...initial,
  tab2: true,
  active: 1,
  tab2Loaded: true,
  page: 'pipeline',
  lines: [...initial.lines, { id: 2, kind: 'renderer', pid: 48230, open: true }],
}

/** Rest on empty chrome: the tab strip's free end (wide), the title bar (compact). */
const REST = { wide: { x: 760, y: 86 }, compact: { x: 300, y: 36 } }
/** Rows the terminal shows; older lines scroll away (a conveyor, never a rewind). */
const KEEP = 3

async function script(a: Act<S>) {
  await a.wait(900)

  // The + button: a new tab with the address bar ready for input
  await a.move({ at: 'newtab', x: 0.86, y: 0.82 })
  await a.wait(250)
  await a.click()
  await a.set({ tab2: true, active: 1, editing: true, typed: '', page: 'newtab' })
  await a.move('rest')
  await a.wait(300)

  // Type a loopback address and press Enter
  await a.type('typed', TYPED, { interval: 55 })
  a.mark('typed')
  await a.wait(350)
  await a.key('enter')
  // Loading spawns the tab's own renderer, which reports in before the page paints.
  // When the rows are full the oldest scrolls away as the new line arrives.
  const keep = a.layout === 'compact' ? 2 : KEEP
  let id = -1
  await a.set((s) => {
    id = s.nextId
    const open = s.lines.filter((l) => l.open)
    const leave = open.length >= keep ? open[0].id : -1
    return {
      editing: false,
      lines: [...s.lines.map((l) => (l.id === leave ? { ...l, open: false } : l)), { id, kind: 'renderer' as const, pid: s.nextPid, open: false }],
      nextPid: s.nextPid + 17,
      nextId: s.nextId + 1,
    }
  })
  await a.set((s) => ({ lines: s.lines.map((l) => (l.id === id ? { ...l, open: true } : l)) }))
  await a.wait(160)
  await a.set({ page: 'pipeline', tab2Loaded: true })
  // The payoff once everything has landed: page, tab title, address and the new line
  await a.wait(600)
  a.mark('payoff')
  await a.wait(2300)

  // Ctrl+W closes the tab and the first one comes back, as the shell does
  await a.key('ctrl+w')
  await a.set({ tab2: false, active: 0, page: 'docs' })
  await a.wait(600)
  // Hidden now: reset the closed tab and drop lines that scrolled away
  await a.snap((s) => ({ tab2Loaded: false, typed: '', lines: s.lines.filter((l) => l.open) }))
  await a.wait(500)
}

export function AerisHero() {
  return (
    <Stage
      width={960}
      height={460}
      compact={{ below: 640, width: 358, height: 357 }}
      accent="#176C65"
      greys="cool"
      fidelity="realistic"
      initial={initial}
      poster={POSTER}
      script={script}
      cursor={{ at: REST }}
      keys={{ wide: 'bottom', compact: 'top' }}
      className="ah"
    >
      {(s, rect, layout) => {
        const compact = layout === 'compact'
        const lastRenderer = [...s.lines].reverse().find((l) => l.kind === 'renderer' && l.open)?.id
        return (
          <>
            {/* The shell's X11 window title; left out in the phone column, where the bar holds the keycaps */}
            <Window title={compact ? '' : 'Aeris (offline prototype) - index.html'} lights="color" className="ah-window">
              <div className="ah-app">
                <Chrome s={s} rect={rect} />
                <div className="ah-viewport" data-crop>
                  <DocsPage show={s.page === 'docs'} />
                  <NewTabPage show={s.page === 'newtab'} />
                  <PipelinePage show={s.page === 'pipeline'} />
                </div>
              </div>
            </Window>

            <Window chrome="terminal" title="~ - bash" lights="grey" className="ah-term" body={{ className: 'ah-term__body' }}>
              {s.lines.map((l) => (
                <Collapse key={l.id} open={l.open}>
                  {l.kind === 'prompt' ? (
                    <Prompt path="~">aeris-desktop localhost/docs/index.html</Prompt>
                  ) : (
                    <div className="ss-term__line ah-term__out" data-latest={l.id === lastRenderer || undefined}>
                      renderer pid={l.pid} seccomp=<span className="ok">true</span> namespaces=<span className="ok">true</span>
                    </div>
                  )}
                </Collapse>
              ))}
            </Window>

            <span data-target="rest" className="ah-rest" style={{ left: REST[layout].x, top: REST[layout].y }} />
          </>
        )
      }}
    </Stage>
  )
}

/** Aeris's own chrome (ui.rs chrome_html): flat tabs on #DEE1E6, text buttons, the origin label. */
function Chrome({ s, rect }: { s: S; rect: (name: string) => Rect }) {
  const onNewTab = s.active === 1
  const editing = onNewTab && s.editing
  const plain = editing || (onNewTab && s.page === 'newtab')
  const view = onNewTab ? (s.page === 'pipeline' ? 'pipeline' : 'empty') : 'docs'
  // Typing starts one word space after "Aeris", measured, not after the box that also
  // holds the wider "Not secure"
  const addr = rect('addr')
  const plainLabel = rect('origin-plain')
  const typeAt = plainLabel.width ? plainLabel.x + plainLabel.width + 9 - addr.x : 0
  return (
    <>
      <div className="ah-tabs">
        <span className="ah-tab" data-active={s.active === 0}>
          <span className="ah-tab__title">Aeris docs</span>
        </span>
        <span className="ah-tab ah-tab--new" data-open={s.tab2} data-active={s.active === 1}>
          <span className="ah-tab__title" data-crop>
            <States align="start" value={s.tab2Loaded ? 'loaded' : 'blank'} states={{ blank: 'New tab', loaded: 'Rendering pipeline' }} />
          </span>
        </span>
        <span className="ah-newtab" data-target="newtab" data-cursor="pointer">
          +
        </span>
      </div>
      <div className="ah-toolbar">
        <span className="ah-btn" data-disabled>
          Back
        </span>
        <span className="ah-btn ah-btn--fwd" data-disabled>
          Forward
        </span>
        <span className="ah-btn">Reload</span>
        <div className="ah-addr" data-editing={editing || undefined} data-target="addr">
          <span className="ah-origin" data-tone={plain ? 'plain' : 'warn'}>
            <States
              align="start"
              value={plain ? 'plain' : 'warn'}
              states={{ plain: <span data-target="origin-plain">Aeris</span>, warn: 'Not secure' }}
            />
          </span>
          <span className="ah-url" data-crop>
            {/* The address shown, per page; typing happens on its own layer above it */}
            <span className="ah-url__view" data-hidden={editing || undefined}>
              <States align="start" value={view} states={{ docs: DOCS_URL, pipeline: PIPELINE_URL, empty: '' }} />
            </span>
          </span>
          <span className="ah-url__edit" data-typing data-snap data-show={editing || undefined} aria-hidden={!editing} style={{ left: typeAt }}>
            {s.typed}
            <span className="ah-caret">|</span>
          </span>
        </div>
      </div>
    </>
  )
}

function DocsPage({ show }: { show: boolean }) {
  return (
    <div className="ah-page" data-show={show || undefined} aria-hidden={!show}>
      <div className="ah-main">
        <div className="ah-h1 ah-h1--rule">Aeris docs</div>
        <p className="ah-p">Local documentation, served from this machine.</p>
        <ul className="ah-links">
          <li>
            <span className="ah-link">Rendering pipeline</span>
          </li>
          <li>
            <span className="ah-link">Sandbox and IPC</span>
          </li>
          <li>
            <span className="ah-link">Resource governor</span>
          </li>
          <li>
            <span className="ah-link">Conformance results</span>
          </li>
        </ul>
        <p className="ah-p ah-p--muted">
          <Text filler>Each page is parsed, styled and laid out by the engine.</Text>
        </p>
      </div>
      <aside className="ah-aside">
        <div className="ah-aside__label">On this page</div>
        <ul>
          <li>Build</li>
          <li>Run</li>
          <li>Test</li>
        </ul>
      </aside>
    </div>
  )
}

/** The real new-tab page (ui.rs new_tab_page), word for word. */
function NewTabPage({ show }: { show: boolean }) {
  return (
    <div className="ah-page ah-page--internal" data-show={show || undefined} aria-hidden={!show}>
      <div className="ah-main">
        <div className="ah-h1">Aeris</div>
        <p className="ah-p">
          Type a local file path (for example <code>/home/me/page.html</code>) or a loopback URL (<code>http://127.0.0.1:8000/</code>) and press Enter.
        </p>
        <p className="ah-p ah-p--muted ah-p--wide">Internet access is disabled until the online security gate is met.</p>
      </div>
    </div>
  )
}

function PipelinePage({ show }: { show: boolean }) {
  return (
    <div className="ah-page" data-show={show || undefined} aria-hidden={!show}>
      <div className="ah-main">
        <div className="ah-h1 ah-h1--rule">Rendering pipeline</div>
        <p className="ah-p">HTML → DOM → style → layout → display list → raster</p>
        <ol className="ah-steps">
          <li>Tokenize the HTML and build the DOM</li>
          <li>Cascade and compute styles</li>
          <li>Lay out boxes, lines and flex items</li>
          <li>Build the display list</li>
          <li>Rasterize it in the browser process</li>
        </ol>
      </div>
      <aside className="ah-aside">
        <div className="ah-aside__label">Source</div>
        <ul>
          <li>crates/html</li>
          <li>crates/style</li>
          <li>crates/layout</li>
        </ul>
      </aside>
    </div>
  )
}
