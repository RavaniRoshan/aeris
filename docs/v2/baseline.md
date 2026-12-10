# Aeris v2 baseline (P01 audit)

Date: 2026-12-09. Branch `main` @ `03fbccf` + large uncommitted worktree (preserved and verified, not discarded).
Environment: Linux x86_64 on WSL2 (kernel 6.18.58.1-microsoft-standard-WSL2), rustc/cargo 1.99.0 (pinned by
`rust-toolchain.toml`), 16 threads, 7.6 GiB RAM, X11 via WSLg (`DISPLAY=:0`). No Xvfb-capable socket creation
in this WSL2 (cannot create `/tmp/.X11-unix/Xn`).

## Incoming state (before this session's edits)

- `cargo test --workspace`: 191/192 pass; 1 failure — new uncommitted layout test
  `p03_overconstrained_blocks_use_containing_block_direction` (see P03 fix).
- Desktop smoke (`--smoke`): PASS 480000/480000, `seccomp=true namespaces=true`.
- Uncommitted prior work (verified this session and kept):
  - storage hardening (exclusive profile lock, 0700/0600 perms, atomic writes, strict load validation),
  - origin storage restricted to tuple origins (no shared `file://` authority),
  - governor revalidation strengthening (target/epoch/lifecycle/protection rechecked at execution),
  - privacy: renderer panic messages and journal no longer embed message/URL content,
  - CSS `:is/:where` forgiving selector lists; `:enabled/:disabled` fieldset/legend/optgroup semantics,
  - desktop cache-trim error-surface restore fix,
  - Linux `.deb` packaging + isolated-root dpkg test; release workflow made build-only (no auto-publish),
  - Windows fail-closed CI gate script (`tools/test-package-windows.ps1`) + sandbox probe,
  - `tools/bench-family.py` paired benchmark harness.

## Conformance baselines (pinned suites, acceptance runs)

| Suite | Revision | Before | After (this session) |
|---|---|---|---|
| WPT css/CSS2 reftests | 36adfd3 | 4586/6257 | **4677/6257** (+91, 0 regressions) |
| WPT css-flexbox reftests | 36adfd3 | 590/1029 | **593/1029** (+3, 0 regressions) |
| Test262 | 2e72a64 | 78228/103010 | **78459/103010** (+231, 0 regressions) |
| html5lib tokenizer | c5495c5 | 7042/7046 | unchanged (7042 pass) |
| WPT HTML tree construction | 36adfd3 | 1967/1973 | unchanged (1967 pass) |

Expectations files updated to the measured values (`tests/expectations/`).

## Dependency audit

`tools/check-deps.sh` denylist clean: no CEF/Chromium/Blink/V8/Gecko/Servo/WebKit/WebView/`wry`/`boa`/`deno_core`
in the shipped graph. Project crates are `#![forbid(unsafe_code)]` except `aeris-sandbox` (`sys.rs` FFI only).

## Commands (see docs/v2/commands.md)

`cargo test --workspace --locked`, `cargo clippy --locked --workspace --all-targets -- -D warnings`,
`cargo fmt --all -- --check`, desktop `--smoke`/`--smoke-governor`, `tools/acceptance.sh`,
`tools/test-package.sh`, `tools/wpt-reftest`, `tools/test262-runner` (via acceptance).
