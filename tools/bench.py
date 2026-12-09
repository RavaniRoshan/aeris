#!/usr/bin/env python3
"""Reproducible benchmark harness.

Runs each benchmark N times (default 5) in randomized order, records wall time and peak RSS
(GNU time %M, kilobytes; resident set of the measured process only - for the headless
renderer this is the whole engine in one process), and writes raw samples plus median, p95,
min and max to logs/bench/<UTC timestamp>.json. Machine, commit and toolchain are recorded.
No comparison with other engines is made here.

Usage: tools/bench.py [--runs N]
"""
import json, os, platform, random, statistics, subprocess, sys, time

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
os.chdir(root)
runs = 5
if "--runs" in sys.argv:
    runs = int(sys.argv[sys.argv.index("--runs") + 1])

subprocess.run(["cargo", "build", "--offline", "--release", "-q", "-p", "aeris-headless", "-p", "aeris-js-shell"], check=True)

benches = {
    "js/micro": ["./target/release/aeris-js", "--max-steps", "10000000000", "bench/js/micro.js"],
    "js/local-loop": ["./target/release/aeris-js", "--max-steps", "10000000000", "bench/js/local-loop.js"],
    "js/objects": ["./target/release/aeris-js", "tests/js/bench-objects.js"],
}
for page in sorted(os.listdir("bench/pages")):
    benches[f"render/{page}"] = ["./target/release/aeris-headless", "render", f"bench/pages/{page}", "/tmp/aeris-bench.png", "--width", "1024", "--height", "768"]
benches["render/m2-render.html"] = ["./target/release/aeris-headless", "render", "tests/fixtures/m2-render.html", "/tmp/aeris-bench.png"]

order = [b for b in benches for _ in range(runs)]
random.seed(42)
random.shuffle(order)
samples = {b: [] for b in benches}
for b in order:
    t0 = time.monotonic()
    p = subprocess.run(["/usr/bin/time", "-f", "%M"] + benches[b], capture_output=True, text=True)
    wall = time.monotonic() - t0
    if p.returncode != 0:
        print(f"FAILED {b}: {p.stderr[-300:]}", file=sys.stderr)
        sys.exit(1)
    rss_kb = int(p.stderr.strip().splitlines()[-1])
    samples[b].append({"wall_s": round(wall, 4), "peak_rss_kb": rss_kb})

def summary(xs):
    xs = sorted(xs)
    return {"median": statistics.median(xs), "p95": xs[min(len(xs) - 1, int(round(0.95 * (len(xs) - 1))))],
            "min": xs[0], "max": xs[-1]}

commit = subprocess.run(["git", "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()
dirty = bool(subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], capture_output=True, text=True).stdout.strip())
cpu = next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), "unknown")
mem_kb = next((int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith("MemTotal")), 0)
rustc = subprocess.run(["rustc", "--version"], capture_output=True, text=True).stdout.strip()
result = {
    "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "commit": commit + ("-dirty" if dirty else ""),
    "machine": {"cpu": cpu, "cores": os.cpu_count(), "mem_gib": round(mem_kb / 1048576, 1),
                "os": f"{platform.system()} {platform.release()}", "power": "unknown (not controlled)"},
    "toolchain": rustc, "profile": "release (default)", "runs": runs, "order": "randomized (seed 42)",
    "results": {b: {"wall_s": summary([s["wall_s"] for s in v]), "peak_rss_kb": summary([s["peak_rss_kb"] for s in v]), "samples": v}
                for b, v in samples.items()},
}
os.makedirs("logs/bench", exist_ok=True)
path = f"logs/bench/{result['timestamp_utc'].replace(':', '')}.json"
json.dump(result, open(path, "w"), indent=1)
print(path)
print(f"{'benchmark':32} {'wall median':>12} {'wall p95':>10} {'peak RSS median':>16}")
for b, r in result["results"].items():
    print(f"{b:32} {r['wall_s']['median']:>11.3f}s {r['wall_s']['p95']:>9.3f}s {r['peak_rss_kb']['median']/1024:>14.1f}MiB")
