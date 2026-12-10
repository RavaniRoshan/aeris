import { Bar, Connector, Roll, Stage, Text, Window, type Act } from '../kit'
import './process.css'

// Panel over product (gold: panel-annotation): the Aeris window behind, a
// small "Isolation" panel straddling its right edge. One leader ties the
// panel's sandbox row to the window's renderer chip. Plays once; the still
// is the payoff.

type S = { linked: boolean; sealed: boolean }

const initial: S = { linked: false, sealed: false }
const poster: S = { linked: true, sealed: true }

async function script(a: Act<S>) {
  await a.wait(600)
  a.mark('seal')
  await a.put({ sealed: true })
  await a.wait(900)
  a.mark('link')
  await a.put({ linked: true })
  await a.wait(2400)
}

export function ProcessStage() {
  return (
    <Stage<S>
      width={720}
      height={420}
      tokens={{ '--ss-native-w': '720px', '--ss-ar': '720 / 420' } as never}
      compact={{ below: 600, width: 358, height: 520 }}
      initial={initial}
      poster={poster}
      script={script}
      play="once"
      className="pr" theme="dark"
    >
      {(s, rect, layout) => {
        const panel = rect('panel')
        const row = rect('sandbox-row')
        const chip = rect('renderer-chip')
        return (
          <>
            <Window url="localhost:8000/docs" className="pr-win">
              <div className="pr-page">
                <Text className="pr-title">Local docs</Text>
                <Bar w="62%" h={9} tone={2} />
                <Bar w="84%" h={9} tone={2} />
                <Bar w="48%" h={9} tone={2} />
                <div className="pr-rows">
                  <Bar w="78%" h={22} r={6} tone={1} />
                  <Bar w="64%" h={22} r={6} tone={1} />
                </div>
                <span className="pr-chip" data-target="renderer-chip" data-sealed={s.sealed || undefined}>
                  <span className="pr-chip-dot" />
                  renderer · seccomp
                </span>
              </div>
            </Window>

            <section className="pr-panel" data-target="panel">
              <Text className="pr-panel-title">Isolation</Text>
              <Text className="pr-hint">What this tab can reach</Text>
              <div className="pr-prow" data-target="sandbox-row" data-sealed={s.sealed || undefined}>
                <Text className="pr-label">Sandbox</Text>
                <span className="pr-value">
                  <Roll>{s.sealed ? 'seccomp + namespaces' : 'pending…'}</Roll>
                </span>
              </div>
              <div className="pr-prow">
                <Text className="pr-label">Network</Text>
                <span className="pr-value">brokered only</span>
              </div>
              <div className="pr-prow">
                <Text className="pr-label">Filesystem</Text>
                <span className="pr-value">none</span>
              </div>
            </section>

            {layout !== 'compact' && panel.width > 0 && chip.width > 0 && (
              <Connector
                show={s.linked}
                from={{ x: row.x + row.width / 2, y: panel.y + panel.height + 6 }}
                to={{ x: chip.x + chip.width + 6, y: chip.y + chip.height / 2 }}
                route="v"
              />
            )}
          </>
        )
      }}
    </Stage>
  )
}
