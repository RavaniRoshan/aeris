#!/usr/bin/env bash
# Reproducible acceptance run. Writes logs to logs/acceptance-<date>/. Offline only.
# Usage: tools/acceptance.sh            (desktop smoke is skipped and reported as NOT RUN if no $DISPLAY)
set -uo pipefail
cd "$(dirname "$0")/.."
out="logs/acceptance-$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$out" artifacts
status=0
run() { # name, command...
  local name=$1; shift
  if "$@" > "$out/$name.log" 2>&1; then echo "PASS    $name"; else echo "FAIL    $name (see $out/$name.log)"; status=1; fi
}
{ rustc --version; cargo --version; uname -srm; } > "$out/toolchain.log"
run fmt-check cargo fmt --all -- --check
run clippy cargo clippy --offline --workspace --all-targets -- -D warnings
run tests cargo test --offline --workspace
run deny-engines tools/check-deps.sh
run js-shell sh -c "cargo run --offline -q -p aeris-js-shell -- tests/js/bench-objects.js | grep -q '89999700000 3000 true'"
if [ -d third_party/test262/test ]; then
  run test262 sh -c "cargo build --offline --release -q -p aeris-test262 && ./target/release/aeris-test262 --root third_party/test262 --threads 8 --expect tests/expectations/test262-pass.txt --out $out/test262-results.txt"
else
  echo "NOT RUN test262 (run tools/fetch-test262.sh)"
fi
if [ -f third_party/wpt/fonts/Ahem.ttf ]; then
  run wpt-css2 sh -c "cargo build --offline --release -q -p aeris-wpt-reftest && ulimit -v 8000000 && ./target/release/aeris-wpt-reftest --root third_party/wpt --dir css/CSS2 --threads 8 --expect tests/expectations/wpt-css2-pass.txt --out $out/wpt-css2-results.txt"
  run wpt-flexbox sh -c "ulimit -v 8000000 && ./target/release/aeris-wpt-reftest --root third_party/wpt --dir css/css-flexbox --threads 8 --expect tests/expectations/wpt-flexbox-pass.txt --out $out/wpt-flexbox-results.txt"
else
  echo "NOT RUN wpt-css2 (WPT css/CSS2 + fonts not checked out)"
fi
run governor sh -c "AERIS_PROFILE=$out/profile timeout 120 cargo run --offline -q -p aeris-desktop -- --smoke-governor tests/fixtures/m6-subresources.html"
run package bash tools/test-package.sh
run embed sh -c "cargo run --offline -q -p aeris-embed --example embed -- $out | grep -q 'embed: PASS'"
run render-scripts sh -c "cargo run --offline -q -p aeris-headless -- render tests/fixtures/m5-script.html artifacts/m5-script.png"
run render cargo run --offline -q -p aeris-headless -- render tests/fixtures/m2-render.html artifacts/m2-render.png
if [ -n "${DISPLAY:-}" ]; then
    run desktop-smoke timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke tests/fixtures/m2-render.html
    run desktop-http sh -c '(cd tests/fixtures && exec python3 -m http.server 18765 --bind 127.0.0.1 >/dev/null 2>&1) & pid=$!; sleep 1; timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke http://127.0.0.1:18765/m6-subresources.html; r=$?; kill $pid; exit $r'
    run desktop-link timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke-click tests/fixtures/m7-link.html 50 50
    run desktop-click timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke-click tests/fixtures/m5b-click.html 50 50
    run desktop-hover timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke-hover tests/fixtures/m5b-hover.html 50 50
    run desktop-fragment timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke-click tests/fixtures/m7-fragment.html 50 50
    run desktop-post sh -c 'python3 tools/test-post-server.py 18766 & pid=$!; sleep 1; timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke-click http://127.0.0.1:18766/m6-post.html 50 50; r=$?; kill $pid; exit $r'
else
  echo "NOT RUN desktop-smoke (no DISPLAY)"
fi
grep -h "test result" "$out/tests.log" | awk '{p+=$4; f+=$6; i+=$8} END {printf "tests: %d passed, %d failed, %d ignored\n", p, f, i}' | tee "$out/summary.txt"
exit $status
