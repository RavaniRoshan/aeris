# Exact commands (discovered, not invented)

All run from the repository root unless noted. Toolchain pinned by `rust-toolchain.toml` (1.99.0).

| Purpose | Command |
|---|---|
| Unit/integration tests | `cargo test --workspace --locked` |
| Lint | `cargo clippy --locked --workspace --all-targets -- -D warnings` |
| Format check | `cargo fmt --all -- --check` |
| Engine denylist | `bash tools/check-deps.sh` |
| Desktop smoke (needs DISPLAY) | `AERIS_PROFILE=$(mktemp -d) timeout 60 ./target/release/aeris-desktop --smoke tests/fixtures/m2-render.html` |
| Governor smoke | `AERIS_PROFILE=$(mktemp -d) timeout 60 ./target/release/aeris-desktop --smoke-governor tests/fixtures/m6-subresources.html` |
| Headless render | `./target/release/aeris-headless render <local-file.html> <out.png>` |
| JS shell | `./target/release/aeris-js <file.js>` |
| Full acceptance (20 steps) | `bash tools/acceptance.sh` |
| WPT CSS2 | `./target/release/aeris-wpt-reftest --root third_party/wpt --dir css/CSS2 --threads 8 --expect tests/expectations/wpt-css2-pass.txt --out <file>` |
| WPT flexbox | same with `--dir css/css-flexbox` |
| Test262 | `ulimit -v 8000000; ./target/release/aeris-test262 --root third_party/test262 --threads 8 --expect tests/expectations/test262-pass.txt --out <file>` |
| Linux package test | `bash tools/test-package.sh` |
| Linux package build | `bash tools/package-linux.sh` |
| Windows gate (native Windows only) | `pwsh ./tools/test-package-windows.ps1` |
| Windows portable ZIP (native Windows only) | `pwsh ./tools/package-windows.ps1` |
| Site build | `cd web && npm run build` |
| JS micro-benchmarks | `./target/release/aeris-js --max-steps 10000000000 bench/js/micro.js` |
| Bench harness | `python3 tools/bench.py` |
