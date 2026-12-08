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
run render-scripts sh -c "cargo run --offline -q -p aeris-headless -- render tests/fixtures/m5-script.html artifacts/m5-script.png"
run render cargo run --offline -q -p aeris-headless -- render tests/fixtures/m2-render.html artifacts/m2-render.png
if [ -n "${DISPLAY:-}" ]; then
  run desktop-smoke timeout 60 cargo run --offline -q -p aeris-desktop -- --smoke tests/fixtures/m2-render.html
else
  echo "NOT RUN desktop-smoke (no DISPLAY)"
fi
grep -h "test result" "$out/tests.log" | awk '{p+=$4; f+=$6; i+=$8} END {printf "tests: %d passed, %d failed, %d ignored\n", p, f, i}' | tee "$out/summary.txt"
exit $status
