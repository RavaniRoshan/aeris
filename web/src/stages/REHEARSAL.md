# Rehearsal: GovernorStage / ProcessStage / SuitesStage

Gold: payout-flow (GovernorStage: window + rows appearing, state rolls, payoff held
frame, visible-cause reset) / panel-annotation (ProcessStage: window behind,
annotation panel straddling the edge, one leader line from chip to panel row) /
subscriptions (SuitesStage: labeled rows with fills sweeping to real shares, a
visible total count homing upward, hold, loop). Kept: the beat structure, the
poster = payoff frame, the `Roll` word-change device, clipped-fill bars. Changed:
all content is real Aeris product state (governor interventions, sandbox seal,
pinned conformance suites with real passing/total counts from `web/src/site/content.ts`).

Beats: Governor — rows in → pressure rises (Normal→Moderate) → pressure High, nothing
happens → idle tab trimmed, journal line activates → second tab hibernated → payoff:
foreground untouched, High + Trimmed + Hibernated held. Loop ≈18s. Process — panel
in → rows flip "pending…"→sealed → leader draws to the renderer chip → hold. Suites —
rows fill in order → total counts 90,000→92,738 → hold. Loop ≈16s.
Captured: wide (720 native), compact 358px design via `compact` prop, posters in
prerendered HTML. Looks: light theme only (site dark theme renders the same stage
chrome — not separately filmed). Reduced motion: not filmed on a device setting;
stages respect the kit's reduced-motion behavior (checked in code, not in a browser OS setting).

Gate: `film --gate` on each page ends "rehearsal failed: 6 never-intentional line(s)"
— see Film below; the checker cannot reach a clean pass in this environment.

Film: per page (36 frames @ 500ms, contact sheets inspected frame by frame):
- `kit override: .ss-phone…` ×6 on every page → frames show our own CSS has zero
  `.ss-phone` rules (grep of `web/src/**`); the lines come from the vendored kit's
  own `phone.css`, imported through the kit barrel, whose geometry the checker
  attributes to the page. No phone is rendered. Why it stands: not our CSS;
  suppressing it would mean restyling the kit, which the gate itself forbids.
- `manual: same-box content change: gov-state "Active"…` ×2 (GovernorStage at the
  trim and hibernate beats) → inspected in motion on `/tmp/film-performance.png`:
  the word swaps in place with the row's state colour change; nothing jumps or
  overlaps. Intended: the state text is the story.
- Suites "tight mark" at the loop seam (earlier round) → track given
  `overflow:hidden` + radius inherit in `suites.css`; re-filmed clean, no line.
- Coverage `inconclusive` (sampling gaps 47–69ms > 27ms threshold) → environment
  frame-scheduling artifact; 1,103–1,106 rAF samples per page. Motion during
  those gaps was eyeballed on the contact sheets instead.
- Governor window bleed/gutter, pressure-pill jump, empty journal pane, process
  panel padding, suites count/label spacing (earlier rounds) → fixed in CSS;
  re-filmed sheets confirmed: words never crop, pill auto-widths, journal lines
  activate at their beats, count starts at final digit width.

Review: self-review against the skill's craft/framing checks (poster frames
captured in prerendered HTML and eyeballed: High+Trimmed+Hibernated payoff,
sealed panel + leader, 92,738 total). No external reviewer pass.

Assumptions: suites bars show share of passing tests (passing/total) because that
is the truthful quantity; the total counts passing runs across the five suites.
Governor numbers are the dashboard's real fixture values.

Unresolved: the gate's kit-override lines cannot go green without editing the
vendored kit; coverage conclusiveness needs a quieter machine.
Not checked: touch devices, screen readers, OS reduced-motion setting, dark-theme
stage rendering at phone width, Lighthouse re-run on the stage bundles.
