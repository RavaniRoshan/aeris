# Risk register

| ID | Risk | Likelihood | Impact | Mitigation | Owner | Status |
|---|---|---|---|---|---|---|
| RK1 | Conformance suites cannot be downloaded in current environment | certain (now) | High: no denominators for M1/M2/M3 gates | Request network permission; until then hand tests only, no conformance claims | project owner | open |
| RK2 | Supplied prototype missing | certain | Medium: M0 gate cannot be met as written | Rebuilt from scratch; documented deviation | owner | open |
| RK3 | Tokenizer state switching done by tag name, not tree builder | known | Wrong output inside SVG/MathML once foreign content exists | Move switching into tree builder before enabling foreign content | html | open |
| RK4 | Only Linux (WSL2) available | certain | Windows/macOS untested, sandbox spikes impossible | No platform claims; CI with other OS runners later | release | open |
| RK5 | Scope: Chromium-class engine + JS VM | certain | multi-year, multi-person | Milestone gates; never claim parity | owner | open |
| RK6 | No windowing crate cached offline | certain | desktop smoke blocked or needs own X11 client | ADR for minimal X11 wire client vs winit when network allowed | ui | open |
