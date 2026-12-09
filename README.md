# Aeris

Aeris is a web browser with an engine written from scratch in Rust. The HTML parser, CSS engine, layout, rasterizer, JavaScript engine, DOM bindings and renderer sandbox are all part of this repository. It does not embed Chromium, WebKit, Gecko, Servo, V8 or any other existing browser or JavaScript engine ([ADR 0001](docs/adr/0001-engine-independence.md)).

Website and downloads: https://ravaniroshan.github.io/aeris/

## Status

This is a developer preview (0.0.1) for Linux x86_64 with X11 or XWayland.

- It does not browse the Internet. Only local files and servers on 127.0.0.1 load, until the online security gate in [plan.md](plan.md) section 8 is met.
- Windows and macOS builds do not exist yet.
- No independent security audit has happened, and release files are not signed.

[docs/implementation-status.md](docs/implementation-status.md) lists every supported feature with its test evidence, deviations and release blockers. [docs/goals.md](docs/goals.md) tracks the milestones.

Conformance at pinned suite revisions:

| Suite | Passing | Total |
|---|---:|---:|
| html5lib tokenizer | 7,042 | 7,042 |
| WPT HTML tree construction | 1,967 | 1,973 |
| Test262 (strict and sloppy runs) | 78,228 | 103,010 |
| WPT css/CSS2 reftests | 4,586 | 6,257 |
| WPT css-flexbox reftests | 590 | 1,029 |

## Install

Download `aeris-linux-x86_64.tar.gz` and `SHA256SUMS` from the [releases page](https://github.com/RavaniRoshan/aeris/releases), then:

```sh
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf aeris-linux-x86_64.tar.gz
cd aeris-*-linux-x86_64 && ./install.sh     # installs into ~/.local, no root needed
aeris-desktop ~/page.html
```

The renderer needs unprivileged user namespaces and seccomp, and refuses to start without its sandbox. On Ubuntu 24.04 and later, AppArmor may restrict unprivileged user namespaces.

## Build from source

The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo run --release -p aeris-desktop -- tests/fixtures/m2-render.html
cargo run --release -p aeris-headless -- render page.html out.png
cargo test --workspace
```

`tools/acceptance.sh` runs the full local acceptance suite (format, lint, tests, Test262, WPT, desktop smoke tests). The conformance suites are fetched into `third_party/` by `tools/fetch-test262.sh` and the WPT checkout described in [docs/references.md](docs/references.md).

## Releases and site

- `.github/workflows/ci.yml` runs format, lint, tests, the engine denylist, the package install test and the website build on every push.
- `.github/workflows/release.yml` builds and publishes the Linux package, checksums and SBOM when a `v*` tag matching the crate version is pushed.
- `.github/workflows/pages.yml` builds `web/` (React and Vite: the landing page with an animated product hero, and the download page) and deploys it to GitHub Pages. Run it locally with `cd web && npm ci && npm run dev`.

`crates/net/src/testdata` holds a throwaway certificate authority and key used only by the loopback TLS tests. It is not a real credential.

The website's hero animation uses the Stageshow kit (MIT, vendored in `web/src/kit` with its license, logo artwork removed). The website's npm dependencies are not part of the browser.

## License

No license has been chosen yet, so all rights are reserved for now. Bundled third-party crates keep their own licenses, listed in `THIRD-PARTY-NOTICES.txt` inside each release package.
