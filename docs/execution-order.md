# Execution order (derived from plan.md sections 13 and 16)

1. **M0 foundation** (partial): repo, pinned toolchain log, tests with logs, status doc. Open: desktop smoke (no prototype exists; needs a windowing ADR first), CI, cargo-deny/audit, research ledger, risk register, license decision.
2. **ADRs** (docs/adr): engine independence, DOM ownership/arena, IPC, sandbox targets, graphics API, JS VM value/string representation, storage, memory accounting. Each with alternatives and a falsification experiment.
3. **M1 HTML/DOM** in small slices, tests first:
   a. tokenizer subset (done, see status)
   b. character references table + raw-text states
   c. arena DOM + tree construction (insertion modes) + DOM snapshot output
   d. encoding sniffing, streaming input
   e. pin html5lib-tests/WPT revision and run it with published denominator
4. Then, only behind explicit interfaces: M3 JS core (standalone), M2 CSS/layout/CPU raster, M4 sandbox spikes. Converge at M5.
5. M6 online gate stays closed until all section 8 conditions are demonstrated.
