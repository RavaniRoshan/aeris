# Benchmarks (reproducible baselines)

No performance claims are made beyond the numbers recorded here. Every entry lists the command, the build, and the machine. Comparisons with other engines are not published until they are run on the same machine with the same harness.

## JS interpreter micro-benchmarks

Machine: AMD Ryzen 7 4800H (8 cores / 16 threads), Linux, single run, wall clock from `Date.now()` inside the script.
Build: `cargo build --release -p aeris-js-shell` (rust 1.99.0, default release profile).
Command: `./target/release/aeris-js --max-steps 10000000000 bench/js/micro.js`

| Date | Commit | fib(25) | 3M-iteration loop on globals | 200k object allocs + for-of | 20k string concats |
|---|---|---|---|---|---|
| 2026-12-09 | before dispatch-loop change | 145 ms | 4256 ms | 914 ms | 51 ms |
| 2026-12-09 | dispatch loop + number fast path + shared string constants (805e5db) | 84 ms | 1856 ms | 568 ms | 39 ms |
| 2026-12-09 | before fix (HEAD of modules work, 2bc1aa1), 3 runs | 96-105 ms | 2581-3389 ms | 637-686 ms | 41-45 ms |
| 2026-12-09 | global data-property fast path, 3 runs | 74-80 ms | 912-994 ms | 466-500 ms | 32-36 ms |
| 2026-12-09 | v2 session (03fbccf + uncommitted), 1 run | 72 ms | 863 ms | 483 ms | 31 ms |

Regression found and fixed: global variable loops became about 35% slower after 805e5db. A bisect on the same machine measured loop3M at 1986-2197 ms at 94fb02c, 2201-2298 ms after TypedArrays (7f513d3), and 2578-2744 ms after the Proxy internal-method dispatch (841acc2). The cause was GetGlobal/SetGlobal doing a full prototype-chain existence check (`x_has_property`) and then a separate `get`. The fix reads and writes own data properties of the global object in place after one lookup, and keeps the spec path for accessors, missing properties and non-writable properties. Test262 after the fix: 0 regressions, 4 former timeouts now pass.

`bench/js/local-loop.js` (3M iterations on function locals, 60M bytecode instructions): 0.49 s total process time, about 8 ns per instruction.

Known bottlenecks (not yet addressed): global variable access goes through generic property lookup with string hashing; every scope with bindings allocates a heap environment; no inline caches; stack-based bytecode with an operand Vec.

## Harness: `tools/bench.py`

Builds release binaries and runs each benchmark 5 times in randomized order (seed 42). It records wall time (process launch to exit) and peak RSS (GNU time `%M` of the measured process; the headless renderer runs the whole engine in one process). Results go to `logs/bench/<UTC>.json` with machine, commit, toolchain and raw samples. Power settings are not controlled (laptop), so treat differences under about 10% as noise.

Machine: AMD Ryzen 7 4800H, 16 threads, 7.3 GiB RAM, Linux. Build: release, rust 1.99.0. File: `logs/bench/2026-12-09T103055Z.json` (commit after the fast-path fix).

| Benchmark | Wall median | Wall p95 | Peak RSS median |
|---|---|---|---|
| js/micro (fib25, loop3M, 200k objects, 20k concats) | 1.656 s | 1.677 s | 147.3 MiB |
| js/local-loop (3M iterations on locals) | 0.641 s | 0.668 s | 4.9 MiB |
| js/objects (tests/js/bench-objects.js) | 0.512 s | 0.526 s | 10.2 MiB |
| render bench/pages/dom-5000.html (5000 script-created nodes) | 0.545 s | 0.573 s | 143.1 MiB |
| render bench/pages/flex-800.html (800 wrapping flex items) | 0.250 s | 0.255 s | 54.0 MiB |
| render bench/pages/table-500r.html (500-row table) | 0.325 s | 0.366 s | 100.4 MiB |
| render bench/pages/text-1000p.html (1000 paragraphs) | 1.599 s | 1.726 s | 180.5 MiB |
| render tests/fixtures/m2-render.html | 0.085 s | 0.288 s | 26.3 MiB |

Render timings include process start, system font discovery, parse, style, layout, rasterization of the whole document height (capped) and PNG encoding. Peak RSS for long pages is dominated by the full-document raster (1024 px wide RGBA). The interactive browser rasterizes per tab in the browser process, and the renderer process memory is reported on `aeris:memory`. Not measured yet: multi-tab memory, responsiveness, energy, network, the plan's section 6 workloads, and any comparison with other browsers.

## Process-family memory (PSS, one offline tab)

Harness: `/tmp/family-aeris.py` (process-tree walk + `smaps_rollup` PSS sum; the repo's
`tools/bench-family.py` paired harness is BLOCKED on this machine — see below).
Fixture: `bench/pages/family-idle.html` (one tab, offline). Machine: WSL2 Linux x86_64,
7.6 GiB RAM. Raw data: `docs/v2/evidence/bench-aeris-family.json`.

| Run | Processes | PSS sum |
|---|---|---|
| 1 | 2 (browser + renderer) | 17,394 KiB |
| 2 | 2 | 17,276 KiB |
| 3 | 2 | 17,424 KiB |

No Chromium comparison: `tools/bench-family.py` aborts in its own preflight
(`X get_image failed` from PIL ImageGrab on this XWayland display) and the snap
chromium cannot start (snap mount-namespace error). The paired Chrome comparison
remains BLOCKED until a native Linux desktop with a working X11 grab (or an
Xvfb with a writable `/tmp/.X11-unix`, which WSL2 denies) is available. No
memory-superiority claim is made from the Aeris-only numbers.

