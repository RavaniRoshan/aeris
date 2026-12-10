#!/usr/bin/env python3
"""One offline tab, two headed browsers. Run via xvfb-run on Linux."""
import argparse
import ctypes
import hashlib
import json
import math
import os
import platform
import signal
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from PIL import ImageGrab

ROOT = Path(__file__).resolve().parents[1]
PAGE = ROOT / "bench/pages/family-idle.html"
RESERVE = 1024 * 1024  # KiB of available host and cgroup memory left free
SAMPLE_COUNT = 3


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def headroom():
    available = next(int(row.split()[1]) for row in Path("/proc/meminfo").read_text().splitlines()
                     if row.startswith("MemAvailable:"))
    base = Path("/sys/fs/cgroup")
    group = next(row[3:] for row in Path("/proc/self/cgroup").read_text().splitlines()
                 if row.startswith("0::"))
    current = base / group.lstrip("/")
    while current.is_relative_to(base):
        limit = (current / "memory.max").read_text().strip()
        if limit != "max":
            used = int((current / "memory.current").read_text())
            available = min(available, (int(limit) - used) // 1024)
        current = current.parent
    return available


def family():
    # This single-purpose sampler launches one browser at a time and adopts
    # orphaned grandchildren via PR_SET_CHILD_SUBREAPER (including crashpad).
    children = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = stat.read_text().rsplit(")", 1)[1].split()
        except (ProcessLookupError, FileNotFoundError, PermissionError):
            continue
        parent = int(fields[1])
        children.setdefault(parent, []).append((int(stat.parent.name), fields))
    live = {}
    todo = [os.getpid()]
    while todo:
        for pid, fields in children.get(todo.pop(), []):
            todo.append(pid)
            if fields[0] != "Z":
                live[pid] = fields
    return live


def snapshot():
    rows = []
    for pid, fields in family().items():
        row = dict(pid=pid, ppid=int(fields[1]), start_ticks=int(fields[19]),
                   cpu_ticks=int(fields[11]) + int(fields[12]), pss_kib=None,
                   private_kib=None, rss_kib=None)
        try:
            lines = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()[1:]
            mem = {line.split()[0]: int(line.split()[1]) for line in lines}
            row.update(pss_kib=mem["Pss:"], rss_kib=mem["Rss:"],
                       private_kib=mem["Private_Clean:"] + mem["Private_Dirty:"])
        except (OSError, KeyError):
            # Sandboxed processes may withhold rollup. Keep this gap visible.
            row["rss_kib"] = int(fields[21]) * os.sysconf("SC_PAGE_SIZE") // 1024
        rows.append(row)
    pss = [row["pss_kib"] for row in rows]
    return dict(processes=rows, pss_kib=sum(pss) if rows and None not in pss else None,
                rss_sum_kib=sum(row["rss_kib"] for row in rows))


def marker_visible():
    screen = ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).convert("RGB")
    return screen.getdata().count((150, 75, 184)) >= 6000


def cleanup(browser):
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for pid in family():
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass
        deadline = time.monotonic() + 2
        while family() and time.monotonic() < deadline:
            time.sleep(0.05)
        if not family():
            break
    browser.wait(timeout=2)
    while True:
        try:
            if not os.waitpid(-1, os.WNOHANG)[0]:
                break
        except ChildProcessError:
            break
    if family():
        raise RuntimeError("browser processes survived cleanup")


def trial(name, binary):
    result = dict(browser=name, headroom_kib=headroom(), samples=[])
    if result["headroom_kib"] < RESERVE + 512 * 1024:
        return dict(result, status="BLOCKED: insufficient launch headroom")
    with tempfile.TemporaryDirectory(prefix="aeris-family-") as tmp:
        env = dict(os.environ, HOME=tmp, AERIS_PROFILE=tmp + "/aeris",
                   XDG_CONFIG_HOME=tmp + "/config", XDG_CACHE_HOME=tmp + "/cache",
                   XDG_DATA_HOME=tmp + "/data", XDG_STATE_HOME=tmp + "/state")
        args = [binary]
        if name == "chrome":
            args.extend(["--user-data-dir=" + tmp + "/chrome", "--ozone-platform=x11",
                         "--window-size=800,600", "--no-first-run", "--no-default-browser-check",
                         "--disable-background-networking", "--disable-sync",
                         "--proxy-server=http://127.0.0.1:9", "--host-resolver-rules=MAP * ~NOTFOUND"])
        args.append(PAGE.as_uri() if name == "chrome" else str(PAGE))
        if marker_visible():
            raise RuntimeError("display already contains fixture marker")
        start = time.monotonic()
        with tempfile.TemporaryFile() as errors:
            browser = subprocess.Popen(args, env=env, stdout=subprocess.DEVNULL, stderr=errors)
            try:
                while time.monotonic() - start < 12:
                    if browser.poll() is not None:
                        result.update(status="FAIL: browser exited", exit_code=browser.returncode)
                        break
                    if headroom() < RESERVE:
                        result["status"] = "BLOCKED: low memory"
                        break
                    if marker_visible():
                        result.setdefault("marker_detected_s", round(time.monotonic() - start, 3))
                        sample = snapshot()
                        sample["elapsed_s"] = round(time.monotonic() - start, 3)
                        result["samples"].append(sample)
                        if sample["rss_sum_kib"] > 1024 * 1024:
                            result["status"] = "BLOCKED: family RSS guard"
                            break
                        if len(result["samples"]) == SAMPLE_COUNT:
                            result["status"] = "PASS"
                            break
                        time.sleep(0.75)
                    else:
                        time.sleep(0.1)
                result.setdefault("status", "FAIL: presentation timeout")
            finally:
                cleanup(browser)
            errors.seek(0)
            err = errors.read(32768).lower()
            result["sandbox_diagnostic"] = any(word in err for word in
                                                [b"no usable sandbox", b"failed to move to new namespace"])
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chrome", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--runs", type=int, choices=range(1, 11), default=5)
    args = parser.parse_args()
    if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) != 0:
        raise RuntimeError("could not enable child subreaper")
    binaries = {"aeris": ROOT / "target/release/aeris-desktop", "chrome": args.chrome.resolve()}
    data = dict(utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                kernel=platform.release(), arch=platform.machine(), ticks_per_s=os.sysconf("SC_CLK_TCK"),
                commit=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                dirty=bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT)),
                chrome_version=subprocess.check_output([binaries["chrome"], "--version"], text=True).strip(),
                sha256={k: digest(p) for k, p in dict(binaries, fixture=PAGE).items()}, trials=[])
    failed = set()
    for n in range(args.runs):
        for name in (["aeris", "chrome"] if n % 2 == 0 else ["chrome", "aeris"]):
            if name in failed:
                continue
            item = trial(name, binaries[name])
            data["trials"].append(item)
            if item["status"] != "PASS":
                failed.add(name)
            args.output.write_text(json.dumps(data, indent=2) + "\n")
            print(n + 1, name, item["status"], flush=True)
    return int(bool(failed))


if __name__ == "__main__":
    raise SystemExit(main())
