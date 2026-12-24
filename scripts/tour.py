#!/usr/bin/env python3
"""Walk through the ten-minute tour and record what three terminals show.

    scripts/tour.py --server-checkout ../CirclePost-Server --out tour.json

The commands below are the ones the documentation prints. Each terminal is an
interactive shell on a pseudo-terminal, so the recording holds what a person
sees: prompt, typed text and output in their real order. The two `git clone`
commands run as printed too, but Git reads the given checkouts instead of
GitHub, so that a pull request tests its own commit.

Only two things in the output are changed: the directory of the run becomes
"~/circlepost-tour", and only the last line of a build is kept. The progress
of `git clone` is left out.

Needs Linux or macOS, Git, cargo and Swift. All data is synthetic and is
deleted at the end. With --reuse the clones and builds of an earlier run with
the same --work are used; the recording then says that it is not complete.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import pty
import re
import select
import shutil
import signal
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
GITHUB = "https://github.com/ThorFuchs/"
SERVER, CLIENT = "CirclePost-Server", "CirclePost-SDK"
ORIGIN = "https://delivery.example:8443"
# The prompt also carries the exit code of the last command, between two
# control characters that no program here prints.
PROMPT = "\\001$?\\002$ "
PROMPTED = re.compile("\x01(\\d+)\x02\\$ $")
SECONDS = 60
BUILD_SECONDS = 1800


class Terminal:
    def __init__(self, directory, environment):
        self.text, self.at = "", 0
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(directory)
            os.execvpe("bash", ["bash", "--noprofile", "--norc", "--noediting", "-i"], environment)
        self.prompt()

    def read(self, until, seconds, what):
        """Waits until `until(new text)` returns something."""
        end = time.monotonic() + seconds
        while True:
            found = until(self.text[self.at:])
            if found is not None:
                return found
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.fd], [], [], left)[0]:
                raise SystemExit(f"timed out waiting for {what} after:\n{self.text[self.at:]}")
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                raise SystemExit(f"the terminal closed while waiting for {what}:\n{self.text[self.at:]}")
            self.text += data.decode("utf-8", "replace").replace("\r\n", "\n")

    def prompt(self, seconds=SECONDS):
        """Waits for the next prompt; the output before it and the exit code."""
        found = self.read(PROMPTED.search, seconds, "the prompt")
        output = self.text[self.at:self.at + found.start()]
        self.at = len(self.text)
        return output, int(found[1])

    def line(self, pattern, seconds=SECONDS):
        """Waits for a pattern in what the running program prints."""
        return self.read(re.compile(pattern, re.M).search, seconds, repr(pattern))

    def type(self, text):
        os.write(self.fd, (text + "\n").encode())

    def interrupt(self):
        os.write(self.fd, b"\x03")

    def close(self):
        try:
            os.killpg(os.tcgetpgrp(self.fd), signal.SIGKILL)
        except OSError:
            pass
        try:
            os.kill(self.pid, signal.SIGKILL)
        except OSError:
            pass
        os.waitpid(self.pid, 0)


class Tour:
    def __init__(self, work, environment):
        self.work, self.steps = work, []
        self.terminals = {n: Terminal(work, environment) for n in ("server", "anna", "eva")}

    def clean(self, text):
        # The home directory of a Mac's temporary files has two names.
        for path in sorted({str(self.work), str(self.work.resolve())}, key=len, reverse=True):
            text = text.replace(path, "~/circlepost-tour")
        return text.rstrip("\n")

    def add(self, terminal, command, output):
        self.steps.append({"terminal": terminal, "command": command, "output": self.clean(output)})
        print(f"[{terminal}] $ {command}\n{self.steps[-1]['output']}\n", flush=True)

    def start(self, terminal, command):
        self.terminals[terminal].type(command)

    def finish(self, terminal, command, seconds=SECONDS, last_line=False, silent=False):
        output, code = self.terminals[terminal].prompt(seconds)
        # The terminal echoes the command before the output.
        assert output.startswith(command + "\n"), output
        output = output[len(command) + 1:]
        if code:
            raise SystemExit(f"exit code {code}: {command}\n{output}")
        if silent:
            output = ""
        elif last_line:
            output = output.rstrip("\n").rsplit("\n", 1)[-1].strip()
        self.add(terminal, command, output)
        return output

    def run(self, terminal, command, **options):
        self.start(terminal, command)
        return self.finish(terminal, command, **options)

    def close(self):
        for terminal in self.terminals.values():
            terminal.close()


def commit(checkout):
    git = lambda *a: subprocess.check_output(["git", "-C", str(checkout), *a], text=True).strip()
    return git("rev-parse", "HEAD"), not git("status", "--porcelain", "--untracked-files=no")


def first_line(*command):
    return subprocess.check_output(command, text=True, stderr=subprocess.DEVNULL).splitlines()[0]


def walk(tour, reuse):
    build = {"seconds": BUILD_SECONDS, "last_line": True}
    environment = 'export PATH="$PWD/CirclePost-SDK/rust/target/debug:$PATH" CIRCLEPOST_HOME="$PWD/profiles"'

    # 1. The server
    if not reuse:
        tour.run("server", f"git clone {GITHUB}{SERVER}.git", seconds=BUILD_SECONDS, silent=True)
    tour.run("server", f"swift build --package-path {SERVER}/server --product circle-provider", **build)
    serve = (f"{SERVER}/server/.build/debug/circle-provider --port 8080 --origin {ORIGIN} --dir store "
             f"--capabilities {SERVER}/vendor/circlepost-spec/capabilities-core.json")
    server = tour.terminals["server"]
    tour.start("server", serve)
    server.line(r'"listen":.*\n')

    # 2. The command line tool
    if not reuse:
        tour.run("anna", f"git clone {GITHUB}{CLIENT}.git", seconds=BUILD_SECONDS, silent=True)
    tour.run("anna", f"cargo build --locked -p circlepost-cli --manifest-path {CLIENT}/rust/Cargo.toml", **build)

    # 3. Two people
    for name in ("anna", "eva"):
        tour.run(name, environment)
        tour.run(name, f"circlepost-cli -p {name} profile create --label {name.title()} "
                       f"--server {ORIGIN} --loopback-port 8080 --keys plain-file")

    # 4. Form a Circle
    new, join = "circlepost-cli -p anna circle new --via meeting Eva", "circlepost-cli -p eva circle join --via meeting"
    anna, eva = tour.terminals["anna"], tour.terminals["eva"]
    tour.start("anna", new)
    code = anna.line(r"^Code for Eva: (\S+)\n")[1]
    tour.start("eva", join)
    eva.line(r"Code or invitation text from the other terminal: $")
    eva.type(code)
    asked = anna.line(r"show the digits (\d{4})\? \[y/n\] $")[1]
    anna.type("y")
    shown = eva.line(r"^Digits to compare with the other terminal: (\d{4})\n")[1]
    assert asked == shown
    eva.line(r"\[y/n\] $")
    eva.type("y")
    tour.finish("anna", new)
    tour.finish("eva", join)

    # 5. Write to each other
    tour.run("anna", 'circlepost-cli -p anna send "Hello Eva"')
    assert "Anna: Hello Eva" in tour.run("eva", "circlepost-cli -p eva pull")
    tour.run("eva", 'circlepost-cli -p eva send "Hello Anna"')
    assert "Eva: Hello Anna" in tour.run("anna", "circlepost-cli -p anna pull")

    # 6. Leave, which closes the Circle
    tour.run("anna", "circlepost-cli -p anna leave --yes")
    tour.run("eva", "circlepost-cli -p eva pull")
    assert "closed" in tour.run("eva", "circlepost-cli -p eva circle list")

    # What the server printed meanwhile, until Ctrl-C.
    server.line(r'/leave".*\n')
    server.interrupt()
    log = server.prompt()[0][len(serve) + 1:].replace("^C", "")
    for secret in ("Hello Eva", "Hello Anna", code):
        assert secret not in log, "the server printed what it must not know"
    tour.add("server", serve, log)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--server-checkout", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--work", type=Path, help="keep the clones and builds in this directory")
    parser.add_argument("--reuse", action="store_true", help="use the clones and builds in --work")
    args = parser.parse_args()
    if args.reuse and not args.work:
        parser.error("--reuse needs --work")
    sources = {CLIENT: ROOT, SERVER: args.server_checkout.resolve()}
    commits = {name: commit(path) for name, path in sources.items()}
    temporary = None if args.work else tempfile.mkdtemp(prefix="circlepost-tour-")
    work = Path(args.work or temporary).resolve()
    work.mkdir(parents=True, exist_ok=True)
    for leftover in ("profiles", "meeting", "store"):
        shutil.rmtree(work / leftover, ignore_errors=True)
    keep = ("PATH", "HOME", "CARGO_HOME", "RUSTUP_HOME", "SSL_CERT_FILE", "HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy", "TMPDIR")
    environment = {k: os.environ[k] for k in keep if k in os.environ}
    environment.update(PS1=PROMPT, PS2="", TERM="dumb", LANG="C.UTF-8", BASH_SILENCE_DEPRECATION_WARNING="1",
                       GIT_CONFIG_COUNT=str(len(sources)))
    for i, (name, path) in enumerate(sources.items()):
        environment.update({f"GIT_CONFIG_KEY_{i}": f"url.{path}.insteadOf", f"GIT_CONFIG_VALUE_{i}": f"{GITHUB}{name}.git"})
    started = time.monotonic()
    tour = Tour(work, environment)
    try:
        walk(tour, args.reuse)
    finally:
        tour.close()
        for leftover in ("profiles", "meeting", "store"):
            shutil.rmtree(work / leftover, ignore_errors=True)
        if temporary:
            shutil.rmtree(temporary, ignore_errors=True)
    recording = {
        "schemaVersion": 1,
        "complete": not args.reuse and all(clean for _, clean in commits.values()),
        "commits": {name: sha for name, (sha, _) in commits.items()},
        "platform": f"{platform.system()} {platform.machine()}",
        "swift": first_line("swift", "--version"),
        "cargo": first_line("cargo", "--version"),
        "seconds": round(time.monotonic() - started),
        "steps": tour.steps,
    }
    args.out.write_text(json.dumps(recording, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"recorded {len(tour.steps)} commands in {args.out}, complete: {recording['complete']}")


if __name__ == "__main__":
    main()
