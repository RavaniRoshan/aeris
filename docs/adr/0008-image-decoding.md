# ADR 0008: Image decoding (PNG via the `png` crate)

Status: accepted (PNG only; other formats pending).

## Context
`<img>` and CSS `background-image` need decoded pixels. 1070 WPT css/CSS2 reftests use `<img>` and many more use background images; nearly all test images are PNG (1180 PNG, 3 GIF, 0 JPEG files in css/CSS2/support). Decoders parse untrusted input and are a classic memory-safety attack surface.

## Decision
Decode PNG with `png 0.17.16` (image-rs project; pure safe Rust decoder with fdeflate/miniz_oxide inflate; already in the dependency graph through tiny-skia, so no new third-party code is added). Wrapper crate `aeris-image` enforces limits before allocating: at most 16384 px per side and 64 Mpx per image, and converts every color type/bit depth to premultiplied RGBA8. Decoding runs in the sandboxed renderer in the browser; the embedder supplies bytes (local files in tools, network after M6). Animated PNG uses the first frame.

License: MIT OR Apache-2.0 (png, fdeflate, miniz_oxide, crc32fast) — permissive.

## Alternatives
Own PNG decoder (zlib inflate + filters; more code to audit, no benefit over a widely fuzzed pure-Rust crate); `image` umbrella crate (pulls many codecs we do not need). GIF (`gif`) and JPEG (`zune-jpeg`) are available offline and will get their own ADR entry when enabled.

## Falsification
Unit tests decode valid images of every PNG color type and reject truncated/oversized inputs without panics; WPT reftest results with images.
