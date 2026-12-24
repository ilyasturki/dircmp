#!/usr/bin/env python3
"""Compare what two dircmp binaries print and answer on the same trees.

usage: parity.py [--memory 2G] [--timeout 20] [--json FILE] <reference> <candidate> <trees>...

A tree is a folder holding `left` and `right`; any other folder is searched for them one level down.
Exits 1 when a difference is found.
"""

import argparse
import concurrent.futures
import difflib
import itertools
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

LARGE_ENTRIES = 5000
LARGE_BYTES = 1 << 30
FILES_PER_TREE = 25


def options(large):
    follow = [[], ["--follow-symlinks"]]
    only = [[], ["--only", "modified"], ["--only", "left-only"], ["--only=right-only"]]
    if large:
        return [["check", "--stat"], ["diff", "--stat"], ["diff", "--format", "flat"]]
    formats = [[], ["--format", "tree"], ["--format", "flat"], ["--format=json"], ["--stat"]]
    found = [["diff", *f, *o, *l] for f, o, l in itertools.product(formats, only, follow)]
    found += [["check", *s, *l] for s, l in itertools.product([[], ["--stat"]], follow)]
    for ignore in [
        ["--noIgnore"],
        ["--no-ignore"],
        ["--ignore", "*.json"],
        ["--ignore", "a*", "--ignore=!a10"],
        ["--ignore", "sub/", "--ignore", "/m"],
        ["--ignore", "**/f"],
        ["--ignore", "trail\\ "],
        ["--ignore", "readme"],
        ["--noIgnore", "--ignore", "*"],
    ]:
        found += [["diff", "--format", "flat", *ignore], ["check", "--stat", *ignore]]
    return found


def measure(tree):
    entries = size = 0
    for folder, folders, files in os.walk(tree):
        entries += len(folders) + len(files)
        for name in files:
            try:
                size += os.lstat(os.path.join(folder, name)).st_size
            except OSError:
                pass
    return entries, size


def shared_files(tree):
    found = []
    for name in sorted(os.listdir(tree / "left") if os.access(tree / "left", os.R_OK) else []):
        try:
            sides = [tree / side / name for side in ("left", "right")]
            small = all(path.is_file() and path.stat().st_size < 1 << 20 for path in sides)
        except OSError:
            continue
        if small:
            found.append(name)
    return found[:FILES_PER_TREE]


def jobs_of(tree):
    entries, size = measure(tree)
    large = entries > LARGE_ENTRIES or size > LARGE_BYTES
    left, right = str(tree / "left"), str(tree / "right")
    jobs = [[*option, left, right] for option in options(large)]
    if not large:
        for name in shared_files(tree):
            pair = [str(tree / side / name) for side in ("left", "right")]
            jobs += [["diff", *pair], ["check", "--stat", *pair]]
    return jobs


def run(binary, arguments, home, limits):
    env = {
        "HOME": home,
        "PATH": os.environ["PATH"],
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        **{f"XDG_{kind}_HOME": f"{home}/{kind.lower()}" for kind in ("CONFIG", "DATA", "CACHE")},
    }
    command = [binary, *arguments]
    if limits.memory:
        env |= {k: v for k, v in os.environ.items() if k in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")}
        cap = ["-p", f"MemoryMax={limits.memory}", "-p", "MemorySwapMax=0"]
        command = ["systemd-run", "--user", "--scope", "-q", "--collect", *cap, "--", *command]
    with subprocess.Popen(
        command,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        start_new_session=True,
    ) as process:
        try:
            out, err = process.communicate(timeout=limits.timeout)
            code = process.returncode
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            out, err = process.communicate()
            code = f"no answer in {limits.timeout} s"
    return {"code": code, "out": out.decode(errors="backslashreplace"), "err": err.decode(errors="backslashreplace")}


def describe(before, after):
    lines = []
    if before["code"] != after["code"]:
        lines.append(f"exit: {before['code']} -> {after['code']}")
    for stream in ("out", "err"):
        old, new = (side[stream].splitlines() for side in (before, after))
        changed = [
            line
            for line in difflib.unified_diff(old[:2000], new[:2000], lineterm="", n=0)
            if not line.startswith(("---", "+++", "@@"))
        ]
        lines += [f"{stream}: {line!r}" for line in changed[:6]]
        if len(changed) > 6:
            lines.append(f"{stream}: … {len(changed) - 6} more lines")
    return lines


def main():
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("reference")
    parser.add_argument("candidate")
    parser.add_argument("trees", nargs="+", type=Path)
    parser.add_argument("--memory")
    parser.add_argument("--timeout", type=float, default=20)
    parser.add_argument("--json", type=Path)
    limits = parser.parse_args()
    sys.stdout.reconfigure(errors="backslashreplace")
    binaries = [shutil.which(os.path.abspath(path)) for path in (limits.reference, limits.candidate)]
    if None in binaries:
        sys.exit("Both binaries must exist and be executable")

    trees = []
    for folder in map(Path.absolute, limits.trees):
        inside = [folder] if (folder / "left").is_dir() else sorted(folder.iterdir())
        trees += [tree for tree in inside if (tree / "left").is_dir() and (tree / "right").is_dir()]
    jobs = [(tree, arguments) for tree in trees for arguments in jobs_of(tree)]

    differences = []
    with tempfile.TemporaryDirectory() as home, concurrent.futures.ThreadPoolExecutor(8) as pool:
        both = lambda job: [run(binary, job[1], home, limits) for binary in binaries]
        for (tree, arguments), (before, after) in zip(jobs, pool.map(both, jobs)):
            if before != after:
                shown = " ".join(argument.replace(f"{tree}/", "") for argument in arguments)
                differences.append(
                    {"tree": tree.name, "command": shown, "before": before, "after": after}
                )
                print(f"{tree.name}: dircmp {shown}")
                print("\n".join(f"    {line}" for line in describe(before, after)), flush=True)
    if limits.json:
        limits.json.write_text(json.dumps(differences, indent=1))
    print(f"{len(jobs)} commands on {len(trees)} trees, {len(differences)} answered differently")
    sys.exit(bool(differences))


if __name__ == "__main__":
    main()
