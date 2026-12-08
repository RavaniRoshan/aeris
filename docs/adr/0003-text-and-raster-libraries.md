# ADR 0003: Text and CPU raster libraries

Status: accepted for M2 (CPU reference path). Revisit before GPU raster (M8) and before release.

## Decision
| Need | Library | Version | License | Unsafe surface |
|---|---|---|---|---|
| Rasterize paths/rects to RGBA | tiny-skia | 0.11.4 | BSD-3-Clause | SIMD internals; widely fuzzed via resvg |
| Font discovery (system fonts, never bundled) | fontdb | 0.23.0 | MIT | `memmap` feature disabled: fonts are read into memory |
| OpenType parsing / glyph outlines | ttf-parser | 0.25.1 | MIT OR Apache-2.0 | forbid(unsafe) upstream |
| Shaping | rustybuzz | 0.20.1 | MIT | safe Rust port of HarfBuzz |
| Bidi detection (reordering later) | unicode-bidi | 0.3.18 | MIT OR Apache-2.0 | none |
| PNG encoding (via tiny-skia) | png | 0.17.16 | MIT OR Apache-2.0 | none |

Transitive set recorded in `Cargo.lock`; all permissive (MIT/Apache-2.0/BSD/Zlib/0BSD). Sources: local cargo registry cache (offline). These are low-level primitives; layout, line breaking, display list and paint ordering are Aeris code.

## Alternatives
- Own rasterizer: deterministic but large effort; tiny-skia is a well-scoped Skia subset port.
- swash/skrifa: comparable; rustybuzz chosen for HarfBuzz-compatible shaping behavior.
- System font APIs (fontconfig/DirectWrite/CoreText) via FFI: needed eventually for platform fallback fidelity; deferred.

## Falsification
- Layout tests must not depend on these libraries: they use a deterministic metrics provider (Ahem-like).
- Rendering smoke must produce non-empty glyph pixels with a system font; if no font is found, rendering fails with an explicit error, not blank text.
