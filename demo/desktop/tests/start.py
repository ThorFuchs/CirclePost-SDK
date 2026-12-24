#!/usr/bin/env python3
"""The app starts, opens the chat and keeps running. For systems without a
WebDriver for the window."""

import os
import pathlib
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent.parent
target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target"))
app = target / "debug" / ("circlepost-chat-tauri" + (".exe" if os.name == "nt" else ""))

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
    home = pathlib.Path(scratch) / "home"
    process = subprocess.Popen([app, "--home", home, "--via", scratch, "--plain-file-keys", "--loopback-port", "9"])
    try:
        end = time.monotonic() + 60
        while not (home / "chat.sqlite").exists():
            if process.poll() is not None or time.monotonic() > end:
                sys.exit(f"the chat was not opened (exit code {process.poll()})")
            time.sleep(0.2)
        time.sleep(5)
        if process.poll() is not None:
            sys.exit(f"the app ended (exit code {process.returncode})")
    finally:
        process.kill()
        process.wait()
print("ok")
