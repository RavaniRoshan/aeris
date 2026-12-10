import { Count, Stage, Text, Window, type Act } from '../kit'
import './suites.css'

// System story, no cursor (gold: subscriptions). Five conformance suites
// arrive as rows; each share bar fills to its measured pass rate; the total
// of passing runs rolls up once at the end. All numbers are the real pinned
// denominators from docs/implementation-status.md.

type Row = { name: string; share: number; label: string }
const ROWS: Row[] = [
  { name: 'HTML tokenizer', share: 7042 / 7046, label: '7,042 / 7,046' },
  { name: 'HTML tree construction', share: 1967 / 1973, label: '1,967 / 1,973' },
  { name: 'WPT CSS2 reftests', share: 4677 / 6257, label: '4,677 / 6,257' },
  { name: 'WPT flexbox reftests', share: 593 / 1029, label: '593 / 1,029' },
  { name: 'Test262 (ECMAScript)', share: 78459 / 103010, label: '78,459 / 103,010' },
]
const TOTAL = ROWS.reduce((n, r) => n + parseInt(r.label.split('/')[0].replace(/,/g, ''), 10), 0)

type S = { step: number }
const START: S = { step: 0 }
const POSTER: S = { step: 7 }

async function script(a: Act<S>) {
  await a.wait(400)
  a.mark('rows')
  for (let i = 1; i <= 5; i++) {
    a.put({ step: i })
    await a.wait(420)
  }
  a.mark('total')
  await a.wait(500)
  a.put({ step: 6 })
  await a.wait(1800)
  await a.wait(2000)
  await a.set({ ...START })
  await a.wait(500)
}

export function SuitesStage() {
  return (
    <Stage<S>
      width={720}
      height={400}
      compact={{ below: 600, width: 358, height: 440 }}
      initial={START}
      poster={POSTER}
      script={script}
      className="su"
    >
      {(s) => (
        <Window title="Conformance — pinned suites" className="su-window">
          <div className="su-panel">
            <div className="su-total">
              <span className="su-total__label">Passing runs</span>
              <Count
                data-in={s.step >= 1 || undefined}
                className="su-total__value"
                value={s.step >= 6 ? TOTAL : 90000}
                duration={1600}
                format={(n) => Math.round(n).toLocaleString('en-US')}
              />
            </div>
            {ROWS.map((r, i) => (
              <div
                key={r.name}
                className="su-row"
                data-in={s.step >= i + 1 || undefined}
                style={{ transitionDelay: `${i * 60}ms` }}
              >
                <Text className="su-name">{r.name}</Text>
                <span className="su-track">
                  <span
                    className="su-fill"
                    data-on={s.step >= i + 1 || undefined}
                    style={{ width: `${Math.round(r.share * 1000) / 10}%` }}
                  />
                </span>
                <span className="su-label">{r.label}</span>
              </div>
            ))}
            <p className="su-note">
              WPT 36adfd3 · Test262 2e72a64 · html5lib c5495c5 — every test counted.
            </p>
          </div>
        </Window>
      )}
    </Stage>
  )
}
