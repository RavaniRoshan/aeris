# Risk register

| ID | Risk | Likelihood | Impact | Mitigation | Owner | Status |
|---|---|---|---|---|---|---|
| RK1 | Conformance suites unavailable offline | resolved for HTML parsing (2026-12-08) | High | html5lib + WPT parsing vendored and pinned; Test262/WPT CSS still to pin | owner | partially mitigated |
| RK2 | Supplied prototype missing | certain | Medium: M0 gate cannot be met as written | Rebuilt from scratch; documented deviation | owner | open |
| RK3 | Tokenizer state switching by tag name | resolved | - | Tree builder now drives tokenizer state (pull tokenizer) | html | closed |
| RK4 | Only Linux (WSL2) available | certain | Windows/macOS untested, sandbox spikes impossible | No platform claims; CI with other OS runners later | release | open |
| RK5 | Scope: Chromium-class engine + JS VM | certain | multi-year, multi-person | Milestone gates; never claim parity | owner | open |
| RK6 | No windowing crate cached offline | certain | desktop smoke blocked or needs own X11 client | ADR for minimal X11 wire client vs winit when network allowed | ui | open |
