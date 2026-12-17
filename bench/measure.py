#!/usr/bin/env python3
"""Memory benchmark: this browser vs Chrome, same pages, same machine (Linux only).

Starts a browser with a fresh profile, waits a fixed time, then adds up PSS (proportional
set size, from /proc/<pid>/smaps_rollup) over the browser's whole process tree. PSS counts
shared pages once across the processes sharing them, so the sum is the real total.

Scenarios:
  empty           one empty tab
  1tab            the first URL of urls.txt
  10tabs          the first ten URLs, all loaded
  10tabs-discard  ten tabs, then every background tab is discarded (this browser only)

Example:
  python3 bench/measure.py --browser ours --binary target/release/rust-gpui-browser \
      --scenario 10tabs --runs 3 --out results.jsonl
"""
import argparse
import json
import os
import shutil
import signal
import subprocess
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def process_tree(root):
    children = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat") as f:
                stat = f.read()
            ppid = int(stat[stat.rfind(")") + 2:].split()[1])
        except OSError:
            continue
        children.setdefault(ppid, []).append(int(entry))
    found, stack = [], [root]
    while stack:
        pid = stack.pop()
        found.append(pid)
        stack.extend(children.get(pid, []))
    return found


def pss_kb(pid):
    """PSS of one process in kB: (total, anonymous, file-backed, shared memory).

    The anonymous part is what the process allocated itself. The file-backed part is
    program code and data files mapped from disk; how much of it is counted depends on how
    much of those files the kernel happens to have cached, so it varies between boots.
    """
    fields = {"Pss:": 0, "Pss_Anon:": 0, "Pss_File:": 0, "Pss_Shmem:": 0}
    try:
        with open(f"/proc/{pid}/smaps_rollup") as f:
            for line in f:
                name, _, rest = line.partition(" ")
                if name in fields:
                    fields[name] = int(rest.split()[0])
    except OSError:
        pass
    return tuple(fields.values())


def process_type(pid):
    """Chromium helper processes carry --type=<kind>; the main process does not."""
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            args = f.read().split(b"\0")
    except OSError:
        return None
    for arg in args:
        if arg.startswith(b"--type="):
            return arg[len(b"--type="):].decode()
    return "main"


def measure(root):
    by_type = {}
    parts = [0, 0, 0]
    count = 0
    for pid in process_tree(root):
        kind = process_type(pid)
        kb, *split = pss_kb(pid)
        if kind is None or kb == 0:
            continue
        count += 1
        by_type[kind] = by_type.get(kind, 0) + kb
        parts = [total + part for total, part in zip(parts, split)]
    by_type = {kind: round(kb / 1024, 1) for kind, kb in sorted(by_type.items())}
    parts = dict(zip(("anon", "file", "shmem"), (round(kb / 1024, 1) for kb in parts)))
    return round(sum(by_type.values()), 1), count, by_type, parts


def command(args, urls, profile):
    if args.browser == "ours":
        cmd = [os.path.abspath(args.binary), "--report-ready"]
        cmd += [f"--url={url}" for url in urls]
        if args.scenario == "10tabs-discard":
            cmd.append("--discard-background-when-loaded")
        env = dict(os.environ, BROWSER_PROFILE_DIR=profile)
        return cmd, env
    cmd = [
        args.binary,
        f"--user-data-dir={profile}",
        "--no-first-run",
        "--no-default-browser-check",
        "--no-sandbox",  # this browser's prototype also runs Chromium unsandboxed
        "--window-size=1280,800",
    ]
    proxy = os.environ.get("HTTPS_PROXY") or os.environ.get("https_proxy")
    if proxy:
        cmd.append(f"--proxy-server={proxy}")
    cmd += urls or ["about:blank"]
    return cmd, dict(os.environ)


def run_once(args, urls):
    profile = tempfile.mkdtemp(prefix="bench-profile-")
    cmd, env = command(args, urls, profile)
    log = tempfile.NamedTemporaryFile(prefix="bench-log-", suffix=".txt", delete=False)
    started = time.time()
    proc = subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    try:
        time.sleep(args.wait)
        total, count, by_type, parts = measure(proc.pid)
        with open(log.name, errors="replace") as f:
            markers = [line.strip() for line in f if line.startswith(("READY", "DISCARDED"))]
        return {
            "browser": args.browser,
            "scenario": args.scenario,
            "tabs": max(len(urls), 1),
            "wait_s": args.wait,
            "pss_mb": total,
            "processes": count,
            "pss_parts_mb": parts,
            "by_type_mb": by_type,
            "markers": markers,
            "alive": proc.poll() is None,
            "elapsed_s": round(time.time() - started, 1),
        }
    finally:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()
        time.sleep(2)
        shutil.rmtree(profile, ignore_errors=True)
        os.unlink(log.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--browser", choices=["ours", "chrome"], required=True)
    parser.add_argument("--binary", required=True, help="path to the browser executable")
    parser.add_argument("--scenario", choices=["empty", "1tab", "10tabs", "10tabs-discard"], required=True)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--wait", type=int, default=60, help="seconds from launch to measurement")
    parser.add_argument("--urls", default=os.path.join(HERE, "urls.txt"))
    parser.add_argument("--out", help="append one JSON line per run to this file")
    args = parser.parse_args()
    if args.browser == "chrome" and args.scenario == "10tabs-discard":
        parser.error("Chrome has no command-line switch to discard tabs; not measured")

    with open(args.urls) as f:
        all_urls = [line.strip() for line in f if line.strip()]
    urls = {"empty": [], "1tab": all_urls[:1]}.get(args.scenario, all_urls[:10])

    for run in range(1, args.runs + 1):
        result = dict(run_once(args, urls), run=run)
        print(json.dumps(result), flush=True)
        if args.out:
            with open(args.out, "a") as f:
                f.write(json.dumps(result) + "\n")


if __name__ == "__main__":
    main()
