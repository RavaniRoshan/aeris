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
out=dist/$name
rm -rf "dist/$name" "dist/$name.tar.gz"
mkdir -p "$out/bin" "$out/share/applications" "$out/share/icons/hicolor/scalable/apps" "$out/share/doc/aeris"
cargo build --offline --release -q -p aeris-desktop -p aeris-headless -p aeris-js-shell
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
kernel with unprivileged user namespaces and seccomp (the renderer refuses to run unsandboxed).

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
# Reproducibility: fixed mtimes and ownership in the archive.
tar --sort=name --mtime='2026-01-01 00:00Z' --owner=0 --group=0 --numeric-owner -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && sha256sum "$name.tar.gz" > SHA256SUMS)
echo "dist/$name.tar.gz"
cat dist/SHA256SUMS
