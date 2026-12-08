# ADR 0004: Desktop windowing for the M0/M2 smoke path

Status: accepted for development smoke testing on Linux only. Must be revisited before M7 (desktop alpha).

## Context
No windowing crate (winit, softbuffer, x11rb, smithay) is available offline, and network downloads are blocked. M0 requires a native desktop rendering of a local fixture.

## Decision
`crates/platform` implements a minimal X11 core-protocol client in safe Rust over the Unix socket `/tmp/.X11-unix/X<n>` from `$DISPLAY`. Requests used: CreateWindow, MapWindow, CreateGC, PutImage (ZPixmap, depth 24/32bpp only), GetImage (smoke verification), ChangeProperty (title, WM_PROTOCOLS), InternAtom, GetKeyboardMapping, GetInputFocus (sync). Events: Expose, ConfigureNotify, KeyPress, ButtonPress, ClientMessage (WM_DELETE_WINDOW). Only the "no authorization" setup path is implemented; MIT-MAGIC-COOKIE auth returns an explicit unsupported error.

## Alternatives
- winit + softbuffer: the expected long-term choice for Windows/macOS/Wayland; requires network to fetch and an ADR/license review.
- x11rb: well-tested, but not cached.
- Wayland native: needed for many Linux desktops; deferred.

## Consequences / limitations
- Linux X11 (including WSLg/XWayland) only. Windows and macOS have **no** desktop path yet.
- No HiDPI, IME, clipboard or accessibility (AT-SPI). These are release blockers for M7.
- Input is read in the browser UI process; no page content runs scripts yet, so no isolation boundary is affected.

## Falsification
`aeris-desktop --smoke <file>` must read back pixels from the server window (GetImage) and compare them with the CPU raster; mismatch fails the smoke test.
