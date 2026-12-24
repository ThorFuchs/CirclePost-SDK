#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run the commands of the guides and compare what they print.

    python3 frame/run-guides.py --out runs.json docs/guides/*.md

Every ```bash block runs in the root of the checkout, with an empty home
directory. A ```text block right after it holds the expected output; "…" there
stands for any text, such as an ID or a time. Comments, which GitHub does not
show, say what differs:

    <!-- run: background until "listen" -->   leave the next block running once it has printed this text
    <!-- run: stop -->                        stop what runs in the background and compare the next ```text block with
                                              everything it has printed since the last comparison
    <!-- run: not here, REASON -->            do not run the next block
    <!-- run: last line -->                   compare only the last line, for builds
    <!-- run: in DIRECTORY -->                run the next block in this directory, made if needed
"""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import signal
import subprocess
import sys
import tempfile
import time

BLOCK = re.compile(r"^<!-- run: (?P<note>.*?) -->$|^```(?P<kind>bash|text)\n(?P<body>.*?)^```$", re.M | re.S)
WAIT = 900


class Failure(Exception):
    pass


def matches(expected, actual):
    pattern = r"(?s:.*?)".join(re.escape(part) for part in expected.strip().split("…"))
    return re.fullmatch(pattern, actual.strip()) is not None


class Background:
    def __init__(self, command, cwd, env, until, log):
        self.log, self.seen = log, 0
        self.process = subprocess.Popen(["bash", "-euo", "pipefail", "-c", command], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                        stdout=log.open("w"), stderr=subprocess.STDOUT, start_new_session=True)
        end = time.monotonic() + WAIT
        while until not in log.read_text():
            if self.process.poll() is not None or time.monotonic() > end:
                self.stop()
                raise Failure(f"did not print {until!r}:\n{log.read_text()}")
            time.sleep(.1)

    def new(self):
        text = self.log.read_text()
        fresh, self.seen = text[self.seen:], len(text)
        return fresh

    def stop(self):
        if self.process.poll() is None:
            os.killpg(self.process.pid, signal.SIGINT)
            try:
                self.process.wait(30)
            except subprocess.TimeoutExpired:
                os.killpg(self.process.pid, signal.SIGKILL)


def run(path, root):
    """The number of commands blocks that ran, and the reasons of those that did not."""
    ran, skipped, background, printed, note = 0, [], None, None, ""
    with tempfile.TemporaryDirectory() as home:
        # Tools keep their own caches; everything a guide writes to ~ goes away.
        keep = {"HOME": home, "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
                "CARGO_HOME": os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))}
        env = {**os.environ, **keep}
        try:
            for block in BLOCK.finditer(path.read_text(encoding="utf-8")):
                if block["note"] is not None:
                    note = block["note"]
                    if note == "stop":
                        background.stop()
                        printed, background, note = background.new(), None, ""
                    continue
                if block["kind"] == "text":
                    if printed is None:
                        raise Failure("a text block without a command before it")
                    if not matches(block["body"], printed):
                        raise Failure(f"expected:\n{block['body']}\nprinted:\n{printed}")
                    printed = None
                    continue
                command, cwd = block["body"], root
                if note.startswith("not here, "):
                    skipped.append(note.removeprefix("not here, "))
                    printed, note = None, ""
                    continue
                if note.startswith("in "):
                    cwd = Path(note.removeprefix("in ").replace("~", home, 1))
                    cwd.mkdir(parents=True, exist_ok=True)
                until = re.fullmatch(r'background until "(.+)"', note)
                if until:
                    if background:
                        raise Failure("something runs in the background already")
                    background = Background(command, cwd, env, until[1], Path(home) / ".background.log")
                    printed = background.new()
                else:
                    result = subprocess.run(["bash", "-euo", "pipefail", "-c", command], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=WAIT)
                    if result.returncode:
                        raise Failure(f"exit code {result.returncode}: {command}\n{result.stdout}")
                    printed = result.stdout
                    if note == "last line":
                        printed = printed.rstrip().rsplit("\n", 1)[-1]
                ran, note = ran + 1, ""
        finally:
            if background:
                background.stop()
    return ran, list(dict.fromkeys(skipped))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path)
    parser.add_argument("guides", nargs="+", type=Path)
    args = parser.parse_args()
    root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    results, failed = {}, False
    for path in args.guides:
        name = path.resolve().relative_to(root).as_posix()
        try:
            ran, skipped = run(path, root)
            results[name] = {"ran": ran, "notRun": skipped}
            print(f"PASS {name}: {ran} blocks" + (f", not run: {'; '.join(skipped)}" if skipped else ""), flush=True)
        except (Failure, subprocess.TimeoutExpired) as error:
            failed = True
            print(f"FAIL {name}: {error}", flush=True)
    if failed:
        sys.exit(1)
    if args.out:
        args.out.write_text(json.dumps({"commit": commit, "platform": f"{platform.system().replace('Darwin', 'macOS')} {platform.machine()}", "guides": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()
