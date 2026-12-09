# Rehearsal: Aeris hero (`AerisHero.tsx`)

Gold:
- `linear` (wide hero). Kept: a 960×460 stage, a window one gutter (32px) in from the top and left that bleeds off the right and bottom, realistic fidelity, a `compact` design at 358.
- `hero-demo` (terminal satellite). Kept: a smaller second object over the window's quiet margin, and named beats.
- Changed: the chrome is Aeris's own (`apps/aeris-desktop/src/ui.rs`): a flat 32px tab strip on #DEE1E6, a 40px toolbar with text buttons, the "Not secure" and "Aeris" origin labels, and the real new-tab page text. The terminal lines are the shell's real stderr format, `renderer pid=… seccomp=true namespaces=true`. The window title is the real X11 title format.

Beats:
1. Click "+" (a new tab grows out of the strip).
2. Type `localhost/pipeline` into the address bar.
3. Press Enter (keycap). The tab's renderer reports in the terminal.
4. The page paints, and the tab title and address update.
5. Payoff holds for about 2.9s.
6. Ctrl+W closes the tab, which returns to the first tab.

The loop is about 10s. The terminal is a conveyor: each loop adds one renderer line and the oldest scrolls away, because data never rewinds. This is the cause of the one standing `loop seam` warning.

Captured:
- Wide loop (`shots/wide.png`) and 390 loop (`shots/390.png`), 18 frames 800ms apart.
- `--states` at both widths (`shots/states.png`, `shots/states-390.png`).
- `--reduced` poster at both widths.
- `--at typed` zooms.
- Host page layout audit at 1280 and 390 (`tools/stageshow/layout.mjs`, no issues).
- Full-page screenshots of both pages at 1280 and 390.
- Light theme only; the page has no dark look.

Gate:
- Wide loop: `rehearsal passed (necessary, not sufficient: references/verify.md and the fresh eye in review.md still stand)`.
- 390 loop, both `--states` sheets and both posters: the same line.
- Every loop film is still marked `inconclusive`, because headless sampling gaps exceeded 27ms.

Film lines found and fixed, in order:
- `uneven gutters` / `uneven inset`: the window grew to 1000px and now bleeds off the right edge.
- `loose stack` / `near aligned`: the tab strip and toolbar became sibling rows. The button text now lines up with the tab title.
- `settle snap` on the address: typing moved to its own measured layer (`data-typing data-snap`), and the shown address and origin label became `States` (fixed footprint).
- `vanishes with no exit` (`Swap`): replaced with `States`.
- `appears with no entrance` (terminal line): the line is mounted closed, then opened with `Collapse`.
- `covers` (cursor on "+"): the cursor now aims inside the button, off the glyph.
- `steps in its box` ("+" pushed by the growing tab): the "+" got a lasting layer.
- 390 `framing` (narrow window, cut words, terminal docked over the page): redesigned compact. The window bleeds off the right, the terminal straddles over the page's empty foot, the address truncates in its own field, and the keycaps sit in the empty title bar.

Review (fresh-eye sub-agent, before the last round), finding and response:
1. Empty upper-right of the page (wide): added a page sidebar ("On this page" / "Source").
2. The 390 terminal docked and hid the page: the terminal now runs off the right edge below the page's short content.
3. The browser looked inactive (grey lights) next to a coloured terminal: swapped them, so the browser has colour lights and the terminal grey.
4. The terminal had empty rows and scrolled anyway: sized to 3 rows (2 at compact), scrolling only when full.
5. The payoff line looked like the old ones: the newest renderer line is brighter, and older ones dim.
6. Keycaps sat far from their target and over the window edge: wide puts them bottom centre over empty page; compact puts them in the title bar. The kit times their exit.
7. The click missed "+" with no press state: re-aimed, and given a pressed fill.
8. The new tab arrived as a white sliver: it grows in the strip colour, turns white, then its title fades in.
9. Page swaps dipped to near-empty: the old page now stays until the new opaque page has faded in over it.
10. Cursor over "Not secure" at payoff: the cursor rests on the empty tab strip.

Found because of the review: the desktop shell printed the renderer line only for the first tab. It now prints one line per renderer process (`apps/aeris-desktop/src/browser.rs`). Before, the governor smoke test (3 tabs plus a restore) printed 0 such lines; now it prints 4. That makes the hero's per-tab line true.

Assumptions:
- The docs pages are sample content, labelled as an illustration in the figure caption.
- The desktop shell has no hover states; the "+" pressed fill is an illustration aid.

Unresolved: none from the gate.

Not checked:
- Live rAF pacing on a real display.
- Pause, offscreen and hidden-tab behaviour in a real browser.
- Toggling reduced motion during playback.
- Touch input.
- Browsers other than headless Chromium 1255.
- A second fresh-eye review after the last fixes.
