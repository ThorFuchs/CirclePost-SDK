#!/usr/bin/env python3
"""Two terminals with circlepost-chat-terminal form Circles and chat (Linux).

    cargo build && python3 tests/terminal.py [--port PORT]

The terminals are tmux. PORT is a local CirclePost server for
https://delivery.example:8443; without one the test ends where the Circles
would be registered.
"""

import argparse
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent.parent
SERVER = "https://delivery.example:8443"
WAIT = 30


def equal(found, wanted):
    if found != wanted:
        raise AssertionError(f"{found!r} is not {wanted!r}")


class Terminal:
    """A shell in a terminal, in which the chat is started."""

    def __init__(self, socket, name, command):
        self.tmux = ["tmux", "-u", "-f", "/dev/null", "-S", str(socket)]
        self.name, self.command = name, command
        self.call("new-session", "-d", "-s", name, "-x", "90", "-y", "40", "sh")
        self.start()

    def call(self, *arguments):
        return subprocess.run([*self.tmux, *arguments], check=True, capture_output=True, text=True, timeout=10).stdout

    def start(self):
        self.keys(f"clear; {self.command}", "Enter")
        self.sees("Neuer Circle")

    def text(self, *options):
        return self.call("capture-pane", "-p", "-t", self.name, *options)

    def keys(self, *keys):
        """Texts, and names of keys as tmux has them."""
        for key in keys:
            self.call("send-keys", "-t", self.name, *([key] if re.fullmatch(r"(C-.|M-Enter|Enter|Escape|Tab|Home|Down|Up|PPage)", key) else ["-l", key]))

    def paste(self, text):
        subprocess.run([*self.tmux, "load-buffer", "-"], input=text, text=True, check=True, timeout=10)
        self.call("paste-buffer", "-p", "-d", "-t", self.name)

    def until(self, what, check):
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            found = check()
            if found:
                return found
            time.sleep(0.05)
        raise AssertionError(f"{self.name} does not see: {what}\n---\n{self.text()}")

    def sees(self, text):
        self.until(text, lambda: text in self.text())

    def choose(self, label):
        """Goes to the button or field with this label."""

        # A chosen button is shown in reverse, the label of a chosen field in color.
        chosen = re.compile(r"\x1b\[([\d;]*;)?7m\[ {0}|\x1b\[38;5;6m{0}".format(re.escape(label)))

        def there():
            if chosen.search(self.text("-e")):
                return True
            self.keys("Tab")
            time.sleep(0.05)
            return False

        self.until(f"the choice {label}", there)

    def press(self, label):
        self.choose(label)
        self.keys("Enter")

    def big(self, pattern):
        """A code or digits on a line of their own."""
        return self.until(pattern, lambda: re.search(rf"^.*│ +({pattern})\s*$", self.text(), re.M)).group(1)

    def alone(self):
        """The text for somebody else, as the terminal copies it."""
        self.sees("zurück geht es mit Enter.")
        lines = self.text("-J").rstrip().split("\n")
        equal(lines[-2].strip(), "")
        self.keys("Enter")
        self.sees("Neuer Circle")
        return lines[-1].strip()

    def ended(self, secrets):
        """The shell is back, and nothing of the chat is left in the terminal."""
        self.keys("echo $((6 * 7)) back", "Enter")
        self.sees("42 back")
        everything = self.text("-S", "-")
        for secret in secrets:
            if secret in everything:
                raise AssertionError(f"{secret!r} is still there\n{everything}")


def main():
    if sys.platform != "linux":
        sys.exit("this test needs Linux")
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int)
    server = parser.parse_args().port
    app = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "debug" / "circlepost-chat-terminal"
    with tempfile.TemporaryDirectory() as scratch:
        scratch = pathlib.Path(scratch)
        (scratch / "via").mkdir()
        socket = scratch / "tmux"

        def command(name):
            arguments = [app, "--home", scratch / name, "--via", scratch / "via", "--plain-file-keys", "--loopback-port", server or 9]
            return shlex.join(map(str, arguments))

        try:
            run(*(Terminal(socket, name, command(name)) for name in ("anna", "eva")), server)
        finally:
            subprocess.run(["tmux", "-S", str(socket), "kill-server"], capture_output=True)
    print("ok")


def create(anna, name):
    anna.keys("Escape", "Home", "Enter")
    anna.sees("Die anderen, eine Person pro Zeile")
    anna.choose("Dein Name")
    if "> Anna" not in anna.text():
        anna.keys("Anna")
    anna.choose("Die anderen")
    anna.paste(name)
    anna.choose("Server")
    if SERVER not in anna.text():
        anna.keys(SERVER)
    anna.press("Circle gründen")
    anna.sees("Lade eine Person nach der anderen ein.")


def run(anna, eva, server):
    second = subprocess.run(["script", "-qec", anna.command, "/dev/null"], capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=20)
    equal((second.returncode, second.stdout.strip()), (1, "Der Chat ist schon in einem anderen Fenster offen."))

    # A name with a sequence that would clear the screen.
    create(anna, "Eva \x1b[2J& Co")
    anna.sees("& Co")
    eva.keys("Home", "Down", "Enter")
    eva.choose("Code vom anderen")
    eva.keys("123", "Enter")
    eva.sees("Das ist kein gültiger Code.")
    anna.press("Code zeigen")
    code = anna.big(r"\w{3}-\w{4}-\w{4}")
    eva.keys("C-e", *["C-h"] * 3, code, "Enter")
    digits = anna.big(r"\d{4}")
    equal(eva.big(r"\d{4}"), digits)
    # Enter alone does not say that they are the same.
    anna.keys("Enter")
    anna.press("Ja, dieselben Ziffern")
    eva.sees("Tritt nur bei")
    eva.sees(SERVER)
    eva.press("Beitreten ]")
    if server:
        chat(anna, eva)
    else:
        for terminal in (anna, eva):
            terminal.sees("Wird beim Server angemeldet")

    # A second Circle, with texts instead of a network.
    create(anna, "Eva")
    anna.press("Ohne gemeinsames WLAN")
    invitation = anna.alone()
    eva.keys("Escape", "Home", "Down", "Enter")
    eva.choose("Einladungstext")
    # Broken up, as a mail program might do.
    eva.paste("\n".join(invitation[i:i + 60] for i in range(0, len(invitation), 60)))
    eva.press("Einladung annehmen")
    answer = eva.alone()
    anna.choose("Antwort der Person")
    anna.paste(answer)
    anna.press("Antwort übernehmen")
    eva.press("Beitreten ]")
    for terminal in (anna, eva):
        terminal.until("the Circle", lambda: "> Nachricht" in terminal.text() if server else terminal.text().count("Wird beim Server") >= 2)

    anna.keys("C-c")
    anna.ended([code, invitation[:40], "Neuer Circle", "Grüße"])
    pid = subprocess.run(["pgrep", "-f", eva.command.split(" --")[0] + ".*" + "/eva "], capture_output=True, text=True).stdout.split()
    subprocess.run(["kill", pid[-1]], check=True)
    eva.ended([answer[:40], "Neuer Circle", "Grüße"])


def chat(anna, eva):
    for terminal in (anna, eva):
        terminal.sees("> Nachricht")
    # From the button that has just vanished to the field.
    anna.keys("Escape", "Enter")
    anna.paste("Grüße €\nzweite Zeile")
    anna.sees("  zweite Zeile")
    anna.keys("Enter")
    anna.sees("Du · gespeichert")
    eva.keys("Escape", "Enter", "Hallo")
    eva.sees("Grüße €")
    eva.sees("> Hallo")
    eva.keys("M-Enter", "Anna", "Enter")
    anna.sees("Hallo")
    # In a narrow terminal there is one side at a time.
    anna.call("resize-window", "-t", anna.name, "-x", "40", "-y", "15")
    anna.until("one side", lambda: "Neuer Circle" not in anna.text() and "Hallo" in anna.text())
    anna.call("resize-window", "-t", anna.name, "-x", "90", "-y", "40")

    # Everything is still there after a new start.
    anna.keys("C-c")
    anna.ended(["Grüße", "Hallo"])
    anna.start()
    anna.keys("Home", "Down", "Down")
    anna.sees("Grüße €")
    eva.press("Verlassen ]")
    eva.sees("schließt ihn für alle")
    eva.press("Verlassen und schließen")
    for terminal in (anna, eva):
        terminal.sees("Dieser Circle ist geschlossen.")
    eva.press("Entfernen")
    eva.press("Ja, löschen")
    eva.sees("Gründe einen Circle oder tritt einem bei.")


if __name__ == "__main__":
    main()
