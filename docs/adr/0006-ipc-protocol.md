# ADR 0006: Browser <-> renderer IPC (M4)

Status: accepted for M4. Revisit for shared memory, multiple frames per renderer, GPU process.

## Decision
- Transport: `socketpair(AF_UNIX, SOCK_STREAM)`; the renderer's end is its stdin. No other descriptors are inherited (std sets CLOEXEC; environment is cleared on spawn).
- Framing: u32 little-endian length + payload, payload <= 64 MiB.
- Schema: two closed enums (`ToRenderer`, `ToBrowser`) with a hand-written codec (`crates/ipc`). Decoding is total: truncated input, unknown tags, invalid booleans/UTF-8, counts larger than the remaining bytes, and trailing bytes are rejected without allocation proportional to claimed sizes.
- Semantic validation in the browser: frame doc id and epoch must match the outstanding request (stale frames are rejected and the renderer is killed), coordinates finite and bounded, glyph font indices inside the browser's catalog, item/glyph counts bounded.
- Fonts: renderer requests `NeedFont{face index}`; the browser serves only faces it enumerated itself. Fallback lookup is also answered by the browser.
- Liveness: 20 s read timeout; timeout or protocol violation kills the renderer; EOF reports the exit status as a crash.
- Test hooks `Probe` and `CrashForTesting` exist in the protocol; only the browser can send them.

## Alternatives
Mojo-style IDL codegen (future, once message count grows); serde+postcard (available, but a small hand codec keeps the trust boundary auditable); shared memory for display lists and fonts (needed for memory goals: today each renderer holds its own copy of used font files).

## Falsification
`crates/ipc` tests (round trip, malformed, prefix truncation, 20k random inputs), `crates/content/tests/isolation.rs` (real sandboxed renderer renders; cannot read /etc/passwd while the test process can; a crash in one renderer leaves another working; load errors are reported and the renderer stays usable).

## Gaps
Single document per renderer, synchronous rendering on the UI thread (a hung renderer blocks input until the 20 s timeout), no site/origin assignment (no network yet), no capability tokens beyond the channel itself, font bytes copied per renderer.
