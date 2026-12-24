#!/usr/bin/env python3
"""Two browsers with circlepost-chat-local form a Circle and chat (Linux).

    cargo build && python3 tests/browser.py [--port PORT] [--shots DIRECTORY]

The same steps as tests/window.py, in Chrome through chromedriver. CHROME and
CHROMEDRIVER name them if they are not in the search path.
"""

import os
import pathlib
import shutil
import signal
import stat
import subprocess
import tempfile
import time

import window
from window import equal

GONE = "Das Programm mit dem Chat läuft nicht mehr."
NO_SESSION = "Diese Seite hat keinen Zugang zum Chat."


class Browser(window.Window):
    """One start of the program and the browser with its page."""

    PROGRAM = "circlepost-chat-local"

    def __init__(self, app, name, arguments):
        self.name = name
        self.app, self.arguments = app, arguments
        # Stands for the person's browser and notes what it was asked to open.
        self.scratch = tempfile.TemporaryDirectory()
        self.opened = pathlib.Path(self.scratch.name) / "opened"
        opener = pathlib.Path(self.scratch.name) / "browser"
        opener.write_text(f'#!/bin/sh\necho "$1" >> "{self.opened}"\n')
        opener.chmod(0o700)
        self.program = subprocess.Popen(
            [app, *map(str, arguments)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            env={**os.environ, "BROWSER": str(opener)},
        )
        chrome = os.environ.get("CHROME") or shutil.which("google-chrome") or shutil.which("chromium")
        # What comes from the network here is this computer's own page.
        options = {"binary": chrome, "args": ["--headless", "--no-sandbox", "--window-size=1000,760", "--no-proxy-server"]}
        self.drive(os.environ.get("CHROMEDRIVER", "chromedriver"), {"goog:chromeOptions": options})
        self.address = self.printed()
        page = self.asked(1)
        equal(stat.S_IMODE(os.stat(page).st_mode), 0o600)
        self.go(f"file://{page}")
        self.sees("Neuer Circle")

    def printed(self):
        """The address in the terminal."""
        for line in self.program.stdout:
            if line.startswith("http://"):
                return line.strip()
        raise AssertionError(f"{self.name}: no address")

    def asked(self, times):
        """The file that the browser was asked to open last."""
        lines = lambda: self.opened.read_text().split("\n")[:-1] if self.opened.exists() else []
        self.until("the browser is asked", lambda: len(lines()) == times)
        return lines()[-1]

    def go(self, address):
        self.call("POST", "/url", {"url": address})

    def close(self):
        if self.program.poll() is None:
            self.program.send_signal(signal.SIGINT)
            equal(self.program.wait(timeout=20), 0)
            self.sees(GONE)
            # Nothing is left of the way in.
            equal([p for p in self.opened.read_text().split() if os.path.exists(p)], [])
        super().close()
        self.scratch.cleanup()

    @classmethod
    def confined(cls, start, anna):
        origin = anna.address.split("#")[0]
        # Neither token nor session is where others could find it.
        equal(anna.script("return [location.href, document.cookie, localStorage.length]"), [origin, "", 0])
        # The program knows the commands and nothing else.
        equal(anna.later("fetch('/api/run', {method: 'POST', headers: {'Content-Type': 'application/json', 'CirclePost-Session': sessionStorage.getItem('session')}, body: '{\"command\":\"erase\"}'}).then(a => a.status)"), ["ok", 422])
        equal(anna.later("fetch('/api/state').then(a => a.status)"), ["ok", 401])
        # The chat is open once.
        second = subprocess.run([anna.app, *map(str, anna.arguments), "--no-browser"], capture_output=True, text=True, timeout=20)
        equal((second.returncode, second.stderr), (1, "the chat is open already\n"))

        # The page survives being loaded again, in this tab.
        anna.call("POST", "/refresh", {})
        anna.sees("Neuer Circle")

        # Enter makes a new address, which works once.
        anna.program.stdin.write("\n")
        anna.program.stdin.flush()
        address = anna.printed()
        anna.asked(2)
        tab = anna.call("GET", "/window")
        other = anna.call("POST", "/window/new", {"type": "tab"})["handle"]
        anna.call("POST", "/window", {"handle": other})
        anna.go(address)
        anna.sees("Neuer Circle")
        anna.script("sessionStorage.clear()")
        anna.go("about:blank")
        anna.go(address)
        anna.sees(NO_SESSION)
        # Another page can open the address and gets nothing from it.
        anna.go("data:text/html,<p>foreign")
        for request in ("fetch('ORIGIN')", "fetch('ORIGINapi/state')", "fetch('ORIGINsession', {method: 'POST', body: '{}'})"):
            equal(anna.later(request.replace("ORIGIN", origin))[0], "failed")
        equal(anna.later(f"fetch('{origin}api/run', {{method: 'POST', mode: 'no-cors', body: '{{}}'}})")[0], "failed")
        anna.call("DELETE", "/window")
        anna.call("POST", "/window", {"handle": tab})


if __name__ == "__main__":
    window.main(Browser)
