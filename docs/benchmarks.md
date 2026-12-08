# Benchmarks (reproducible baselines)

No performance claims are made beyond the numbers recorded here. Every entry lists the command, the build, and the machine. Comparisons with other engines are not published until they are run on the same machine with the same harness.

## JS interpreter micro-benchmarks

Machine: AMD Ryzen 7 4800H (8 cores / 16 threads), Linux, single run, wall clock from `Date.now()` inside the script.
Build: `cargo build --release -p aeris-js-shell` (rust 1.99.0, default release profile).
Command: `./target/release/aeris-js --max-steps 10000000000 bench/js/micro.js`

| Date | Commit | fib(25) | 3M-iteration loop on globals | 200k object allocs + for-of | 20k string concats |
|---|---|---|---|---|---|
| 2026-12-09 | before dispatch-loop change | 145 ms | 4256 ms | 914 ms | 51 ms |
| 2026-12-09 | dispatch loop + number fast path + shared string constants | 84 ms | 1856 ms | 568 ms | 39 ms |

`bench/js/local-loop.js` (3M iterations on function locals, 60M bytecode instructions): 0.49 s total process time, about 8 ns per instruction.

Known bottlenecks (not yet addressed): global variable access goes through generic property lookup with string hashing; every scope with bindings allocates a heap environment; no inline caches; stack-based bytecode with an operand Vec.
