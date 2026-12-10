#!/usr/bin/env bash
# Build a Linux x86_64 release tarball: binaries, desktop entry, icon, docs, SBOM, notices,
# install/uninstall scripts and SHA-256 checksums. Offline, reproducible inputs (Cargo.lock).
# Output: dist/aeris-<version>-linux-x86_64.tar.gz and dist/SHA256SUMS.
# Not signed: signing keys and release infrastructure are owner decisions (G-M12).
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
arch=$(uname -m)
name="aeris-${version}-linux-${arch}"
[[ $(uname -s) == Linux && $arch == x86_64 && $(dpkg --print-architecture) == amd64 ]] || {
  echo "Linux amd64 packaging host required" >&2
  exit 1
}
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/.package.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
out="$stage/$name"
mkdir -p "$out/bin" "$out/share/applications" "$out/share/icons/hicolor/scalable/apps" "$out/share/doc/aeris"
cargo build --locked --offline --release -q -p aeris-desktop -p aeris-headless -p aeris-js-shell
for b in aeris-desktop aeris-headless aeris-js; do
  install -m 0755 "target/release/$b" "$out/bin/$b"
done
install -m 0644 packaging/linux/aeris.desktop "$out/share/applications/aeris.desktop"
install -m 0644 packaging/linux/aeris.svg "$out/share/icons/hicolor/scalable/apps/aeris.svg"
for d in docs/implementation-status.md docs/goals.md docs/benchmarks.md; do
  install -m 0644 "$d" "$out/share/doc/aeris/"
done
python3 tools/sbom.py > "$out/share/doc/aeris/sbom.cdx.json"
python3 tools/sbom.py --notice > "$out/share/doc/aeris/THIRD-PARTY-NOTICES.txt"
cat > "$out/README.txt" <<TXT
Aeris ${version} (experimental prototype) for Linux ${arch}

This is a development build of an independent browser engine. It is NOT a safe daily-driver
browser: Internet access is disabled (loopback hosts and local files only) until the online
security gate in plan.md section 8 is met, and no independent security audit has happened.

Install (user-local, ~/.local):   ./install.sh
Uninstall (keeps your profile):   ~/.local/share/aeris/uninstall.sh   (add --purge to also
                                  delete ~/.local/share/aeris/profile after confirmation)
Run:  aeris-desktop [file.html | http://127.0.0.1:PORT/]
Requires: an X11 display (Wayland via XWayland), fonts installed via fontconfig paths, a
kernel with seccomp. User/network namespaces provide additional isolation when available.

License: the project license has not been chosen yet (owner decision); see
share/doc/aeris/THIRD-PARTY-NOTICES.txt for the licenses of bundled third-party crates.
TXT
cat > "$out/install.sh" <<'SH'
#!/usr/bin/env sh
# User-local install into ${PREFIX:-$HOME/.local}. Does not need root.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
mkdir -p "$prefix/bin" "$prefix/share/applications" "$prefix/share/icons/hicolor/scalable/apps" "$prefix/share/doc/aeris" "$prefix/share/aeris"
for b in aeris-desktop aeris-headless aeris-js; do install -m 0755 "$here/bin/$b" "$prefix/bin/$b"; done
install -m 0644 "$here/share/applications/aeris.desktop" "$prefix/share/applications/aeris.desktop"
install -m 0644 "$here/share/icons/hicolor/scalable/apps/aeris.svg" "$prefix/share/icons/hicolor/scalable/apps/aeris.svg"
cp "$here"/share/doc/aeris/* "$prefix/share/doc/aeris/"
install -m 0755 "$here/uninstall.sh" "$prefix/share/aeris/uninstall.sh"
echo "Installed Aeris into $prefix (run: aeris-desktop)"
SH
cat > "$out/uninstall.sh" <<'SH'
#!/usr/bin/env sh
# Remove an install made by install.sh. The browser profile (cookies, localStorage) is kept
# unless --purge is given and confirmed.
set -eu
prefix=${PREFIX:-$HOME/.local}
for b in aeris-desktop aeris-headless aeris-js; do rm -f "$prefix/bin/$b"; done
rm -f "$prefix/share/applications/aeris.desktop" "$prefix/share/icons/hicolor/scalable/apps/aeris.svg"
rm -rf "$prefix/share/doc/aeris"
profile=${XDG_DATA_HOME:-$HOME/.local/share}/aeris/profile
if [ "${1:-}" = "--purge" ]; then
  printf 'Delete the profile at %s (cookies, site data)? [y/N] ' "$profile"
  read -r answer
  [ "$answer" = "y" ] && rm -rf "$profile" && echo "Profile deleted."
fi
rm -f "$prefix/share/aeris/uninstall.sh"
rmdir "$prefix/share/aeris" 2>/dev/null || true
echo "Aeris removed from $prefix"
SH
chmod 0755 "$out/install.sh" "$out/uninstall.sh"
# Derive shared-library minimum versions from the shipped ELF binaries.
mkdir -p "$stage/debian" "$stage/root/DEBIAN" "$stage/root/usr"
cp -a "$out/bin" "$out/share" "$stage/root/usr/"
{ echo "Source: aeris"; echo; cat packaging/linux/control; } > "$stage/debian/control"
deps=$(cd "$stage" && dpkg-shlibdeps -O "$out"/bin/*)
[[ $deps == shlibs:Depends=?* ]]
sed -e "s/@VERSION@/$version/g" -e "s/@DEPENDS@/${deps#shlibs:Depends=}/g" \
  packaging/linux/control > "$stage/root/DEBIAN/control"
deb="aeris_${version}_amd64.deb"
export SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
dpkg-deb --root-owner-group -Zxz --build "$stage/root" "$stage/$deb"
tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
  -C "$stage" -czf "$stage/$name.tar.gz" "$name"
(cd "$stage" && sha256sum "$name.tar.gz" "$deb" > SHA256SUMS)
cp "$out/share/doc/aeris/sbom.cdx.json" "$stage/sbom.cdx.json"
for asset in "$deb" "$name.tar.gz" sbom.cdx.json SHA256SUMS; do
  mv "$stage/$asset" "dist/$asset"
done
cat dist/SHA256SUMS
