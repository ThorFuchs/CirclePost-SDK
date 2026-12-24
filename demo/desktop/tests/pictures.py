#!/usr/bin/env python3
"""Takes the pictures of the app for computers that the documentation shows (Linux).

    cargo build && xvfb-run -a python3 tests/pictures.py --port PORT --out DIRECTORY

PORT is a local CirclePost server for https://delivery.example:8443. This is not
a test: window.py checks more, but with names that would puzzle a reader.
"""

import argparse
import os
import pathlib
import tempfile

from window import HERE, SERVER, Window


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    options = parser.parse_args()
    options.out.mkdir(parents=True, exist_ok=True)
    app = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "debug" / Window.PROGRAM
    windows = []
    with tempfile.TemporaryDirectory() as scratch:
        scratch = pathlib.Path(scratch)
        (scratch / "via").mkdir()
        try:
            for name in ("anna", "eva"):
                windows.append(Window(app, name, ["--home", scratch / name, "--via", scratch / "via", "--plain-file-keys", "--loopback-port", options.port]))
            chat(*windows, options.out)
        finally:
            for window in windows:
                window.close()


def chat(anna, eva, out):
    anna.click("Neuer Circle")
    anna.type("Dein Name", "Anna")
    anna.type("Die anderen", "Eva")
    anna.type("Server", SERVER)
    anna.click("Circle gründen")
    anna.click("Code zeigen")
    code = anna.code()
    eva.click("Beitreten")
    eva.type("Code vom anderen Bildschirm", code)
    eva.click("Weiter")
    anna.sees("Zeigt das andere Gerät dieselben vier Ziffern?")
    anna.shot(out, "digits")
    anna.click("Ja, dieselben Ziffern")
    eva.sees("Tritt nur bei, wenn das andere Gerät dieselben Ziffern zeigt.")
    eva.click("Beitreten", "#view")
    for window in (anna, eva):
        window.until("the chat", lambda: window.script("return !!document.querySelector('.compose')"))
    anna.type("Nachricht", "Hallo Eva")
    anna.click("Senden")
    eva.until("the message", lambda: eva.messages() == ["Hallo Eva"])
    eva.type("Nachricht", "Hallo Anna")
    eva.click("Senden")
    anna.until("the answer", lambda: anna.messages() == ["Hallo Eva", "Hallo Anna"])
    anna.shot(out, "chat")


if __name__ == "__main__":
    main()
