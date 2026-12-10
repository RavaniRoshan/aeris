# Gap matrix (v2 session)

| ID | Subsystem | Status | Defect / gap | Severity | Verification |
|---|---|---|---|---|---|
| SEC-02 | Windows sandbox | BLOCKED | No AppContainer/restricted-token sandbox; `enter_renderer_sandbox` returns Unsupported on Windows (fail-closed) | P0 for Windows online | `tools/test-package-windows.ps1` on a Windows runner |
| PERF-06 | Paired benchmark | BLOCKED | `bench-family.py` preflight `X get_image failed` on WSLg; snap chromium mount-namespace error | P1 | Native Linux desktop run |
| ENG-02 | CSS layout | PARTIAL | 1574 CSS2 + 435 flexbox reftests still fail (dominated by @font-face 562, scripts-not-run 223, tables/text clusters) | P1 | `aeris-wpt-reftest` per-suite |
| ENG-03 | JS engine | PARTIAL | Test262 78459/103010; Temporal/Intl/SharedArrayBuffer/agents unimplemented (documented unsupported) | P1 | `aeris-test262` |
| ENG-04 | Network | PARTIAL | Loopback-only (online gate closed by design); CORS preflight refused | P0-gated | Isolation suite |
| UI-12 | Accessibility | PARTIAL | No screen-reader (Narrator/NVDA/Orca) manual pass; chrome is engine-rendered HTML | P1 | Manual AT pass |
| WIN-03 | Windows installer | BLOCKED | Portable ZIP script exists; Inno/MSI installer not built (needs native run + license review) | P1 | `tools/package-windows.ps1` on Windows |
| LX-02 | Linux formats | PARTIAL | `.deb` + tarball verified; AppImage/rpm not produced | P2 | `tools/test-package.sh` |
| WEB-08 | Site a11y/perf | PARTIAL | Lighthouse/axe not run (no browser harness wired); manual keyboard menu verified by code + Aeris render | P2 | `cd web && npm run build` + manual |

Fixed this session (regressions found by the new/kept tests):
- CSS 2 §10.3.3 over-constrained margin direction (containing block, not element) + §10.4 recompute.
- Abspos paint order (DOM-order insertion into containing block).
- Groove/ridge/inset/outset shading for black (lighten derivation).
- Collapsed-border model: row-group borders only on group-boundary lines; group/row boxes no longer double-paint; interior 3-D lines unshaded.
- Renderer GC crash on React: rAF callbacks now live in a GC-rooted store (was an unrooted Rust Vec).
- Parser nesting limits retuned (depth 192, stack budget 6MiB) with the 256MiB renderer thread; limits test green.
- JS/DOM gaps blocking React: MutationObserver, ResizeObserver, IntersectionObserver, rAF, matchMedia+MediaQueryList, performance, navigator, AbortController/AbortSignal, URLSearchParams, dataset, ownerDocument, createElementNS, toggleAttribute, Element.closest, HTML*Element aliases, UIEvent family.
