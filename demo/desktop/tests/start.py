#!/usr/bin/env python3
"""Both programs start, open the chat and keep running. For systems without a
WebDriver for the window."""

import os
import pathlib
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent.parent
target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target"))


def check(name, *arguments):
    app = target / "debug" / (name + (".exe" if os.name == "nt" else ""))
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        home = pathlib.Path(scratch) / "home"
        process = subprocess.Popen([app, "--home", home, "--via", scratch, "--plain-file-keys", "--loopback-port", "9", *arguments], stdin=subprocess.DEVNULL)
        try:
            end = time.monotonic() + 60
            while not (home / "chat.sqlite").exists():
                if process.poll() is not None or time.monotonic() > end:
                    sys.exit(f"{name}: the chat was not opened (exit code {process.poll()})")
                time.sleep(0.2)
            time.sleep(5)
            if process.poll() is not None:
                sys.exit(f"{name}: the program ended (exit code {process.returncode})")
        finally:
            process.kill()
            process.wait()


check("circlepost-chat-tauri")
check("circlepost-chat-local", "--no-browser")
print("ok")
