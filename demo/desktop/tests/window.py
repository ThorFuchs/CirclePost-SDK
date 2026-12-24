#!/usr/bin/env python3
"""Two windows of circlepost-chat-tauri form a Circle and chat (Linux).

    cargo build && xvfb-run -a python3 tests/window.py [--port PORT] [--shots DIRECTORY]

It drives the real app through WebKitWebDriver (Debian: webkit2gtk-driver).
PORT is a local CirclePost server for https://delivery.example:8443; without
one the test ends where the Circle would be registered.
"""

import argparse
import base64
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent.parent
SERVER = "https://delivery.example:8443"
ELEMENT = "element-6066-11e4-a52e-4f735466cecf"
WAIT = 60


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Window:
    """One start of the app."""

    PROGRAM = "circlepost-chat-tauri"

    def __init__(self, app, name, arguments):
        self.name = name
        options = {"binary": str(app), "args": [str(a) for a in arguments]}
        self.drive("WebKitWebDriver", {"webkitgtk:browserOptions": options})

    def drive(self, driver, options):
        port = free_port()
        environment = {**os.environ, "TAURI_WEBVIEW_AUTOMATION": "true"}
        self.driver = subprocess.Popen([driver, f"--port={port}"], env=environment)
        self.url = f"http://127.0.0.1:{port}"
        wanted = {"capabilities": {"alwaysMatch": options}}
        for _ in range(50):
            try:
                session = self.call("POST", "/session", wanted)
                break
            except urllib.error.URLError:
                time.sleep(0.1)
        else:
            raise RuntimeError(f"no {driver}")
        self.url += f"/session/{session['sessionId']}"

    def call(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.url + path, data, {"Content-Type": "application/json"}, method=method)
        # No proxy: this never leaves the computer.
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=WAIT) as answer:
            return json.load(answer)["value"]

    def script(self, source, *arguments):
        return self.call("POST", "/execute/sync", {"script": source, "args": list(arguments)})

    def later(self, source):
        """The result of a promise, or the reason why it failed."""
        source = f"const done = arguments[0]; ({source}).then(v => done(['ok', v]), e => done(['failed', String(e?.code ?? e)]))"
        return self.call("POST", "/execute/async", {"script": source, "args": []})

    def text(self):
        return self.script("return document.body.innerText")

    def until(self, what, check):
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            found = check()
            if found:
                return found
            time.sleep(0.1)
        raise AssertionError(f"{self.name} does not see: {what}\n---\n{self.text()}")

    def sees(self, text):
        self.until(text, lambda: text in self.text())

    def click(self, label, within="body"):
        """Clicks the button with this label, as a person does. A new state
        may replace it in between."""

        def click():
            find = "return [...document.querySelectorAll(arguments[1] + ' button')].find(b => !b.disabled && b.innerText.split('\\n')[0] === arguments[0])"
            element = self.script(find, label, within)
            try:
                if element:
                    self.call("POST", f"/element/{element[ELEMENT]}/click", {})
                return element
            except urllib.error.HTTPError:
                return None

        self.until(f"the button {label}", click)

    def type(self, field, text):
        find = "return [...document.querySelectorAll('input, textarea')].find(e => (e.getAttribute('aria-label') ?? e.closest('label').innerText).startsWith(arguments[0]))"
        element = self.until(f"the field {field}", lambda: self.script(find, field))[ELEMENT]
        self.call("POST", f"/element/{element}/clear", {})
        self.call("POST", f"/element/{element}/value", {"text": text})

    def code(self):
        return self.until("a code", lambda: self.script("return document.querySelector('.code')?.innerText"))

    def messages(self):
        return self.script("return [...document.querySelectorAll('#log li')].map(l => l.querySelector('.text')?.innerText)")

    def shot(self, directory, name):
        if directory:
            (directory / f"{name}.png").write_bytes(base64.b64decode(self.call("GET", "/screenshot")))

    def close(self):
        try:
            self.call("DELETE", "")
        finally:
            self.driver.terminate()
            self.driver.wait()

    @classmethod
    def confined(cls, start, anna):
        """The page can use the chat and nothing else."""
        equal(anna.later("window.__TAURI__.core.invoke('plugin:circlepost|run', {command: {command: 'erase'}})")[0], "failed")
        equal(anna.later("window.__TAURI__.event.listen('x', () => {})")[0], "failed")
        anna.script("location.href = 'http://127.0.0.1:9/'")

        second = start("anna")
        second.sees("Der Chat ist schon in einem anderen Fenster offen.")
        second.close()


def equal(found, wanted):
    if found != wanted:
        raise AssertionError(f"{found!r} is not {wanted!r}")


def main(kind):
    if sys.platform != "linux":
        sys.exit("this test needs Linux")
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int)
    parser.add_argument("--shots", type=pathlib.Path)
    options = parser.parse_args()
    shots = options.shots
    if shots:
        shots.mkdir(parents=True, exist_ok=True)
    app = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "debug" / kind.PROGRAM
    windows = []
    with tempfile.TemporaryDirectory() as scratch:
        scratch = pathlib.Path(scratch)
        (scratch / "via").mkdir()

        def start(name):
            arguments = ["--home", scratch / name, "--via", scratch / "via", "--plain-file-keys", "--loopback-port", options.port or 9]
            windows.append(kind(app, name, arguments))
            return windows[-1]

        try:
            run(kind, start, options.port, shots)
        finally:
            for window in windows:
                if window.driver.poll() is None:
                    window.close()
    print("ok")


def run(kind, start, server, shots):
    anna, eva = start("anna"), start("eva")

    kind.confined(start, anna)
    equal(anna.later("fetch('http://127.0.0.1:9/')")[0], "failed")
    equal(anna.script("const s = document.createElement('script'); s.textContent = 'window.injected = 1'; document.body.append(s); return window.injected ?? null"), None)

    # Names are text, whatever is in them.
    strange = "Eva <b>& Co</b>"
    anna.click("Neuer Circle")
    anna.type("Dein Name", "Anna")
    anna.type("Die anderen", strange)
    anna.type("Server", SERVER)
    anna.shot(shots, "1-create")
    anna.click("Circle gründen")
    anna.sees(strange)
    equal(anna.script("return document.querySelectorAll('b').length"), 0)

    eva.click("Beitreten")
    eva.type("Code vom anderen Bildschirm", "123")
    eva.click("Weiter")
    eva.sees("Das ist kein gültiger Code.")
    anna.click("Code zeigen")
    code = anna.code()
    anna.shot(shots, "2-code")
    eva.type("Code vom anderen Bildschirm", code)
    eva.click("Weiter")
    anna.sees("Zeigt das andere Gerät dieselben vier Ziffern?")
    equal(anna.code(), eva.code())
    anna.shot(shots, "3-compare")
    anna.click("Ja, dieselben Ziffern")
    eva.sees("Tritt nur bei, wenn das andere Gerät dieselben Ziffern zeigt.")
    eva.sees(SERVER)
    eva.shot(shots, "4-consent")
    eva.click("Beitreten", "#view")
    if not server:
        for window in (anna, eva):
            window.sees("Wird beim Server angemeldet")
        return

    for window in (anna, eva):
        window.until("the chat", lambda: window.script("return !!document.querySelector('.compose')"))
    text = "Grüße € <img src=x onerror='window.injected = 1'>"
    anna.type("Nachricht", text)
    anna.click("Senden")
    anna.sees("gespeichert")
    # A message that arrives does not disturb what is being typed.
    eva.type("Nachricht", "Hallo Anna")
    eva.until("the message", lambda: eva.messages() == [text])
    equal(eva.script("return [document.activeElement.value, window.injected ?? null]"), ["Hallo Anna", None])
    eva.click("Senden")
    anna.until("the answer", lambda: anna.messages() == [text, "Hallo Anna"])
    anna.shot(shots, "5-chat")

    # Everything is still there after a new start.
    anna.close()
    anna = start("anna")
    anna.click(strange)
    anna.until("the messages", lambda: anna.messages() == [text, "Hallo Anna"])

    eva.click("Verlassen")
    eva.sees("schließt ihn für alle")
    eva.shot(shots, "6-leave")
    eva.click("Verlassen und schließen")
    for window in (anna, eva):
        window.sees("Dieser Circle ist geschlossen.")
    eva.click("Entfernen")
    eva.click("Ja, löschen")
    eva.sees("Gründe einen Circle oder tritt einem bei.")


if __name__ == "__main__":
    main(Window)
