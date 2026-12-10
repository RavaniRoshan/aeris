import { Bar, Count, Roll, Stage, Text, Window, type Act } from '../kit'
import './governor.css'

// The resource governor at work, inside Aeris's own memory dashboard.
// Cursorless system story (gold: payout-flow): pressure rises, an idle
// background tab is trimmed, then hibernated — the foreground tab is never
// touched. Poster = the payoff held on screen.

type TabRow = { title: string; state: string; mem: string; protected_: boolean }
type S = { step: number; pressure: string; rows: TabRow[] }

const ROWS: TabRow[] = [
  { title: 'Docs — local fixtures', state: 'Active', mem: '21.4', protected_: true },
  { title: 'News reader (loopback)', state: 'Active', mem: '34.1', protected_: false },
  { title: 'Reference — idle', state: 'Active', mem: '12.8', protected_: false },
]

const START: S = { step: 0, pressure: 'Normal', rows: ROWS }
const POSTER: S = {
  step: 6,
  pressure: 'High',
  rows: [
    ROWS[0],
    { ...ROWS[1], state: 'Trimmed' },
    { ...ROWS[2], state: 'Hibernated' },
  ],
}

const script = async (a: Act<S>) => {
  await a.wait(500)
  a.mark('rows')
  a.put({ step: 1 }) // rows stagger in
  await a.wait(1400)
  a.mark('pressure')
  a.put({ step: 2, pressure: 'Moderate' })
  await a.wait(1100)
  a.put({ step: 3, pressure: 'High' }) // pressure rises; nothing happens yet
  await a.wait(1200)
  a.mark('trim')
  a.put({
    step: 4,
    rows: [ROWS[0], { ...ROWS[1], state: 'Trimmed' }, ROWS[2]],
  })
  await a.wait(1400)
  a.mark('hibernate')
  a.put({
    step: 5,
    rows: [ROWS[0], { ...ROWS[1], state: 'Trimmed' }, { ...ROWS[2], state: 'Hibernated' }],
  })
  await a.wait(1600)
  a.mark('payoff')
  a.put({ step: 6 }) // payoff holds: foreground untouched
  await a.wait(2200)
  // Reset with a visible cause: the hibernated tab is activated again.
  a.put({ step: 0, pressure: 'Normal', rows: ROWS })
  await a.wait(600)
}

export function GovernorStage() {
  return (
    <Stage<S>
      width={720}
      height={420}
      tokens={{ '--ss-native-w': '720px', '--ss-ar': '720 / 420' } as never}
      compact={{ below: 600, width: 358, height: 460 }}
      initial={START}
      poster={POSTER}
      script={script}
      className="gov" theme="dark"
    >
      {(s) => (
        <Window url="aeris:memory" className="gov-window">
          <div className="gov-panel">
            <div className="gov-head">
              <span className="gov-title">Memory</span>
              <span className={`gov-pressure gov-pressure--${s.pressure.toLowerCase()}`}>
                <span className="gov-dot" />
                <span className="gov-pressure__text">Pressure:&nbsp;<Roll variant="fade">{s.pressure}</Roll></span>
              </span>
            </div>
            <div className="gov-cols gov-cols--head">
              <span>Tab</span><span>State</span><span className="gov-num">Private</span>
            </div>
            {s.rows.map((r, i) => (
              <div
                key={r.title}
                className="gov-row"
                data-in={s.step >= 1 || undefined}
                data-dim={r.state === 'Hibernated' || undefined}
                style={{ transitionDelay: `${i * 120}ms` }}
              >
                <span className="gov-name">
                  {r.protected_ && <span className="gov-pin" aria-hidden="true">●</span>}
                  <Text className={r.state === 'Hibernated' ? 'gov-faint' : undefined}>{r.title}</Text>
                </span>
                <span className="gov-state" data-state={r.state}>{r.state}</span>
                <span className="gov-num">{r.mem} MiB</span>
              </div>
            ))}
            <div className="gov-journal">
              <span className="gov-journal__head">Recent interventions</span>
              <span className="gov-journal__line" data-in={s.step >= 4 || undefined}>TrimCaches · tab 2 · applied</span>
              <span className="gov-journal__line" data-in={s.step >= 5 || undefined}>Hibernate · tab 3 · applied</span>
              <span className="gov-journal__line gov-journal__total">Total private 68.3 MiB · 3 tabs</span>
            </div>
            <div className="gov-foot" data-in={s.step >= 6 || undefined}>
              <span className="gov-foot__note">Foreground tab untouched. Governor log · <code>governor.log</code> in your profile — origins only, never URLs.</span>
            </div>
            <div className="gov-more" aria-hidden="true">
              <span className="gov-more__line" />
              <span className="gov-more__line gov-more__line--short" />
            </div>
          </div>
        </Window>
      )}
    </Stage>
  )
}
