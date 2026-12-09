# ADR 0010: Network stack (HTTP/1.1, TLS) and the loopback-only policy

Status: accepted (M6 phase 1; the online gate stays closed).

## Context
M6 needs URL parsing, HTTP and TLS. Writing a TLS implementation would be high-risk and is not
part of the engine-independence goal (ADR 0001 covers the rendering engine and the JS VM).
plan.md section 8 forbids public Internet navigation until the online gate is met. AGENTS.md
forbids loading arbitrary Internet content before that.

## Decision
New crate `aeris-net`, used only by the browser process. Renderers never get sockets: their
seccomp policy already denies `socket`, and resources reach them through the browser over IPC.

| Concern | Library | License |
|---|---|---|
| URL parsing (WHATWG) | `url` 2.5 (+ idna, percent-encoding, form_urlencoded) | MIT OR Apache-2.0 |
| HTTP/1.1 response parsing | `httparse` 1.10 | MIT OR Apache-2.0 |
| TLS 1.2/1.3 | `rustls` 0.23, `ring` provider, no aws-lc | Apache-2.0 OR ISC OR MIT; ring: Apache-2.0 AND ISC |
| Certificate verification | `rustls-webpki` | ISC |
| Trust anchors | `webpki-roots` (Mozilla CA list) | CDLA-Permissive-2.0 |
| gzip/deflate | `flate2` with the pure-Rust miniz_oxide backend | MIT OR Apache-2.0 |

The HTTP client itself (requests, chunked framing, limits, redirects) is our own code.

- **Policy:** `HostPolicy::LoopbackOnly` is the only host policy. Domain names other than
  `localhost`/`*.localhost` are rejected before DNS resolution, so no lookup leaks browsing
  intent. IP literals must be loopback (127/8, ::1, IPv4-mapped loopback). The checked address
  is the one connected to.
- **Limits:**
  - 64 KiB of response headers and at most 128 headers;
  - 32 MiB of body, enforced again after decompression (zip-bomb guard);
  - 20 redirects;
  - 30 s overall deadline per fetch.
  - Redirects to non-HTTP(S) schemes are blocked.
- **`file:` URLs:** allowed only under an explicit root directory, with canonicalized paths.
- **`data:` URLs:** decoded per the Fetch Standard (forgiving base64).

ring contains C and assembly for its cryptographic primitives. That is foreign code inside the
trusted browser process; it is accepted because ring is widely deployed and fuzzed, and the
alternative (aws-lc) is larger.

## Not implemented
- Cookies, HTTP cache, HTTP/2 and HTTP/3, proxies, authentication.
- Request bodies (GET only), Brotli, connection reuse.
- HSTS, OCSP and CT checks (webpki validates the chain and the name only).
- Certificate error UI.

These are release blockers for the online gate and are listed in docs/implementation-status.md.

## Alternatives
- **`hyper` + `tokio`:** a mature HTTP stack, but it brings an async runtime into the browser
  process before we have a scheduling design (M9 resource governor). Reconsider for HTTP/2.
- **OS TLS (OpenSSL/SChannel/SecureTransport):** per-platform behavior and dynamic library
  trust; rustls gives one audited code path.
- **`rustls-platform-verifier` for OS trust stores:** deferred. Enterprise roots matter only
  once online.

## Falsification
`crates/net/src/tests.rs`, run against in-process loopback servers, covers:
- Content-Length, chunked (with extensions and trailers), close-delimited and 100-Continue
  bodies; gzip.
- A 2 MiB gzip bomb rejected by a 1 MiB limit; a 100 KB header rejected.
- Redirect loops, and a redirect to `file:` blocked.
- Truncated bodies rejected; the deadline enforced.
- Public hosts and private (RFC 1918) addresses blocked without DNS.
- HTTPS succeeds with a test CA for both `localhost` and `127.0.0.1`, and fails with a
  certificate error without it.
- `data:` URLs, and `file:` root confinement.
