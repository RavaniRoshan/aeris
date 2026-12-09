#!/usr/bin/env python3
"""SBOM (CycloneDX 1.5 JSON, minimal) or third-party notice from Cargo.lock.

Licenses come from each crate's Cargo.toml in the local cargo registry cache (offline).
Workspace crates are listed with license "UNDECIDED" (owner decision pending).
"""
import glob, io, json, os, re, sys, tarfile

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
lock = open(os.path.join(root, "Cargo.lock")).read()
pkgs = []
for block in lock.split("[[package]]")[1:]:
    name = re.search(r'^name = "([^"]+)"', block, re.M).group(1)
    ver = re.search(r'^version = "([^"]+)"', block, re.M).group(1)
    src = re.search(r'^source = "([^"]+)"', block, re.M)
    pkgs.append((name, ver, src.group(1) if src else None))

cache = os.path.expanduser("~/.cargo/registry/cache")
def license_of(name, ver):
    for c in glob.glob(f"{cache}/*/{name}-{ver}.crate"):
        try:
            with tarfile.open(c) as t:
                f = t.extractfile(f"{name}-{ver}/Cargo.toml")
                txt = f.read().decode("utf-8", "replace")
                m = re.search(r'^license\s*=\s*"([^"]+)"', txt, re.M)
                if m:
                    return m.group(1)
                if re.search(r'^license-file', txt, re.M):
                    return "SEE LICENSE FILE"
        except Exception:
            pass
    return "UNKNOWN"

# Only crates actually used on this platform: cargo tree for the shipped binaries.
import subprocess
used = set()
for b in ["aeris-desktop", "aeris-headless", "aeris-js-shell"]:
    out = subprocess.run(["cargo", "tree", "--offline", "-p", b, "-e", "normal", "--prefix", "none", "--target", "x86_64-unknown-linux-gnu"],
                         cwd=root, capture_output=True, text=True).stdout
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 2:
            used.add((parts[0], parts[1].lstrip("v")))

comps = []
for name, ver, src in sorted(pkgs):
    if (name, ver) not in used:
        continue
    lic = license_of(name, ver) if src else "UNDECIDED"
    comps.append({"type": "library", "name": name, "version": ver,
                  "licenses": [{"expression": lic}],
                  "purl": f"pkg:cargo/{name}@{ver}" if src else None})

if "--notice" in sys.argv:
    print("Third-party components bundled in Aeris binaries (from Cargo.lock; licenses from")
    print("crate metadata). Full license texts are in each crate's source distribution.\n")
    for c in comps:
        if c["licenses"][0]["expression"] != "UNDECIDED":
            print(f'{c["name"]} {c["version"]}: {c["licenses"][0]["expression"]}')
else:
    for c in comps:
        if c["purl"] is None:
            del c["purl"]
    print(json.dumps({"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
                      "metadata": {"component": {"type": "application", "name": "aeris"}},
                      "components": comps}, indent=1))
