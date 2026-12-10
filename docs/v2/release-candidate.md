# Release candidate decision (2026-12-09, P08)

Tier by OS:
- **Linux x86_64: Development/Preview (offline).** Installable `.deb` + tarball verified end-to-end;
  loopback/local-file browsing only. Online gate remains CLOSED (no Internet policy, no Windows/macOS
  sandbox). Not Beta/Stable: no independent security audit, unsigned, no signed update path.
- **Windows x86_64: BLOCKED.** No native runner in this environment; CI gate exists and fails closed.
  No Windows artifact is claimed. Any future Windows package is an unsigned preview with SmartScreen
  warning, never "stable" without a certificate + native verification.

Evidence summary (this session):
- Workspace tests 192/192, clippy `-D warnings` clean, fmt clean.
- Acceptance: see `docs/v2/evidence/acceptance-final.log` (20 steps).
- WPT CSS2 4677/6257, flexbox 593/1029, Test262 78459/103010 — all with 0 regressions vs prior baselines.
- Packages: `dist/aeris_0.0.1_amd64.deb`, `dist/aeris-0.0.1-linux-x86_64.tar.gz`, `dist/SHA256SUMS`, `dist/sbom.cdx.json` (verified `sha256sum -c` OK).
- Site builds (`npm run build`) and renders in Aeris itself (landing + download screenshots).
- One-tab family PSS ~17.3 MiB (Aeris-only; paired Chrome comparison BLOCKED, no superiority claim).

Known limitations (unchanged, documented in docs/implementation-status.md):
no Internet browsing, no Windows/macOS shell or sandbox, unsigned artifacts, no license chosen,
CSS grid/@font-face/SVG-iframe/WASM/WebGL/service workers unsupported, no independent security audit.

Next actions (priority order):
1. Run the Windows CI job (`windows` in ci.yml) on a real runner; record native results.
2. Paired Chrome family benchmark on a native Linux desktop (unblocks PERF-06).
3. Continue WPT CSS2 failure clusters (@font-face loading is the largest single lever).
4. Owner decisions: project license, signing, release publication.
