#!/usr/bin/env bash
# Exercise both package formats in disposable roots as the current user.
set -euo pipefail
cd "$(dirname "$0")/.."
bash tools/package-linux.sh
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
name="aeris-${version}-linux-x86_64"
deb="$PWD/dist/aeris_${version}_amd64.deb"
(cd dist && sha256sum -c SHA256SUMS)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data"
export AERIS_PROFILE="$XDG_DATA_HOME/aeris/profile"
mkdir -p "$AERIS_PROFILE"
echo preserve > "$AERIS_PROFILE/marker"
fixture="$PWD/tests/fixtures/m2-render.html"
cd "$tmp"
echo 'console.log(6 * 7)' > a.js

smoke() {
  local bin=$1
  "$bin/aeris-headless" render "$fixture" "$tmp/out.png"
  test -s "$tmp/out.png"
  test "$("$bin/aeris-js" a.js)" = 42
  if [[ -n ${DISPLAY:-} ]]; then
    timeout 60 "$bin/aeris-desktop" --smoke "$fixture" | tee desktop.log
    grep -Fxq 'smoke: PASS' desktop.log
  else
    echo "Desktop smoke NOT RUN (no DISPLAY)"
  fi
}

tar -xzf "$(dirname "$deb")/$name.tar.gz"
export PREFIX="$tmp/Aeris portable Δ"
sh "$name/install.sh"
sh "$name/install.sh"
smoke "$PREFIX/bin"
sh "$PREFIX/share/aeris/uninstall.sh"
test -z "$(find "$PREFIX" -type f -print -quit)"
test "$(cat "$AERIS_PROFILE/marker")" = preserve

# Use dpkg's real dependency and ownership database in an isolated root.
root="$tmp/Aeris Debian Δ"
mkdir -p "$root/var/lib/dpkg"
cp /var/lib/dpkg/status "$root/var/lib/dpkg/status"
dpkg_cmd=(dpkg --root="$root" --force-not-root --log="$tmp/dpkg.log")
"${dpkg_cmd[@]}" -i "$deb"
"${dpkg_cmd[@]}" -i "$deb"
test "$(dpkg-query --admindir="$root/var/lib/dpkg" -W -f='${Status}' aeris)" = "install ok installed"
smoke "$root/usr/bin"
"${dpkg_cmd[@]}" -r aeris
test -z "$(find "$root/usr" -type f -print -quit 2>/dev/null)"
test "$(cat "$AERIS_PROFILE/marker")" = preserve
echo "package: PASS (tar user install and dpkg isolated-root install, reinstall, smoke and remove)"
