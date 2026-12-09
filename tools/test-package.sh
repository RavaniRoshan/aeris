#!/usr/bin/env bash
# Build the Linux package, install it into a temporary prefix, run the installed binaries,
# uninstall, and check nothing is left behind. Exit 0 on success.
set -euo pipefail
cd "$(dirname "$0")/.."
bash tools/package-linux.sh > /dev/null
tgz=$(ls dist/aeris-*-linux-*.tar.gz | head -1)
(cd dist && sha256sum -c SHA256SUMS)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$tgz" -C "$tmp"
pkg=$(ls -d "$tmp"/aeris-*/)
PREFIX="$tmp/prefix" sh "$pkg/install.sh"
"$tmp/prefix/bin/aeris-headless" render tests/fixtures/m2-render.html "$tmp/out.png"
echo 'console.log(6 * 7)' > "$tmp/a.js"
[ "$("$tmp/prefix/bin/aeris-js" "$tmp/a.js")" = "42" ]
if [ -n "${DISPLAY:-}" ]; then
  AERIS_PROFILE="$tmp/profile" timeout 60 "$tmp/prefix/bin/aeris-desktop" --smoke tests/fixtures/m2-render.html | grep -q "smoke: PASS"
fi
PREFIX="$tmp/prefix" sh "$tmp/prefix/share/aeris/uninstall.sh"
left=$(find "$tmp/prefix" -type f | wc -l)
[ "$left" = "0" ] || { echo "files left after uninstall: $left"; exit 1; }
echo "package: PASS ($tgz)"
