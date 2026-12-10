#!/usr/bin/env bash
# Native macOS verification gate (run on a macOS runner). Parallels
# tools/test-package-windows.ps1: core crates that are platform-independent must
# build and test; the renderer sandbox must fail closed as Unsupported (no
# macOS sandbox exists yet); the JS shell and headless renderer must work.
# The desktop smoke is expected to FAIL until a macOS windowing/sandbox adapter
# lands — keeping this job red on that step is deliberate (fail-closed evidence).
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: this gate requires a native macOS host" >&2
  exit 1
fi
rustc -vV | grep -E '^host: .*apple-darwin$' >/dev/null || { echo "error: requires a darwin host (got: $(rustc -vV | grep '^host:'))" >&2; exit 1; }

echo "== core crates (platform-independent) =="
cargo test --locked -p aeris-js -p aeris-html -p aeris-dom -p aeris-css -p aeris-style --lib

echo "== sandbox must fail closed =="
cargo build --locked -q -p aeris-sandbox --lib
cargo build --locked -q -p aeris-js-shell
target_dir="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Probe: compile a tiny checker against the sandbox rlib and assert Unsupported.
cat > "$tmp/check-sandbox.rs" <<'RS'
use aeris_sandbox::{enter_renderer_sandbox, SandboxError};
fn main() {
    match enter_renderer_sandbox() {
        Err(SandboxError::Unsupported(_)) => println!("macOS renderer sandbox reported Unsupported"),
        other => panic!("expected Unsupported (fail-closed), got {other:?}"),
    }
}
RS
# The sandbox crate is a lib named aeris_sandbox; rustc needs the rlib path.
rlib="$(ls "$target_dir/debug/libaeris_sandbox.rlib" 2>/dev/null || ls "$target_dir/debug/deps/libaeris_sandbox-"*.rlib | head -1)"
rustc --edition 2021 "$tmp/check-sandbox.rs" --crate-name check_sandbox \
  --extern "aeris_sandbox=$rlib" -L "dependency=$target_dir/debug/deps" -o "$tmp/check-sandbox"
"$tmp/check-sandbox"

echo "== JS shell smoke =="
printf 'console.log(6 * 7)\n' > "$tmp/local.js"
test "$("$target_dir/debug/aeris-js" "$tmp/local.js")" = "42"

echo "== headless/desktop must fail closed (no macOS sandbox yet) =="
cargo build --locked --release -q -p aeris-desktop -p aeris-headless
set +e
"$target_dir/release/aeris-headless" render tests/fixtures/m2-render.html "$tmp/render.png" 2> "$tmp/headless.err"
code=$?
set -e
if [ "$code" -eq 0 ]; then
  echo "error: headless rendered without a sandbox (must fail closed)" >&2
  exit 1
fi
grep -q "SandboxUnavailable\|sandbox unavailable" "$tmp/headless.err" || {
  echo "error: expected sandbox-unavailable failure, got:" >&2
  cat "$tmp/headless.err" >&2
  exit 1
}
echo "headless failed closed as expected (exit $code)"
echo "macOS gate: PASS (core + fail-closed sandbox verified; desktop adapter pending)"
