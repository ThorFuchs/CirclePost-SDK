#!/usr/bin/env python3
"""Test server of the late upload experiment (CP-E15 section 9). For a trusted local network only.

    python3 server.py serve [--port 8790] [--data data]     receive and log
    python3 server.py report [--data data]                  what the runs showed

It checks the signature of every part and logs when it arrived and how old it was. It never
refuses a part for its age, because the age is what the experiment measures. Content is counted
and hashed, never stored. This is not a Delivery Service.
"""
import argparse
import base64
import hashlib
import json
import re
import socket
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

ID = r"[A-Za-z0-9_-]{22}"
PART = re.compile(rf"/v1/circles/({ID})/files/({ID})/parts/(0|[1-9][0-9]?)")
RUN = re.compile(rf"/runs/({ID})(/events)?")
COMPONENTS = '("@method" "@target-uri" "circlepost-member-id" "content-digest";sf "content-type")'
PARAMS = re.compile(
    re.escape(COMPONENTS) + rf';created=(\d{{1,15}});expires=(\d{{1,15}});keyid="({ID})";nonce="({ID})";tag="circlepost-v1"'
)
MAX_PART = 4194304
MAX_JSON = 1 << 20
# Fields that the apps send on purpose. Everything else was added on the way.
EXPECTED = {"host", "content-length", "content-type", "content-digest", "circlepost-member-id",
            "signature-input", "signature", "cache-control", "x-experiment-signed"}
LIFETIMES = (3600, 21600, 86400)


def unb64(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def check_signature(run, method, path, fields):
    """Returns (created, expires, nonce) of a valid proof, or raises ValueError."""
    def one(name):
        values = fields.get_all(name) or []
        if len(values) != 1:
            raise ValueError(f"{len(values)} fields {name}")
        return values[0]

    given, signature = one("Signature-Input"), one("Signature")
    if not given.startswith("sig="):
        raise ValueError("label")
    params = given[4:]
    match = PARAMS.fullmatch(params)
    if not match:
        raise ValueError("Signature-Input was changed or is malformed")
    if match[3] != run["keyID"] or one("CirclePost-Member-ID") != run["memberID"]:
        raise ValueError("other key or Member")
    base = "\n".join([
        f'"@method": {method}',
        f'"@target-uri": {run["origin"]}{path}',
        f'"circlepost-member-id": {one("CirclePost-Member-ID")}',
        f'"content-digest";sf: {one("Content-Digest")}',
        f'"content-type": {one("Content-Type")}',
        f'"@signature-params": {params}',
    ])
    raw = re.fullmatch(r"sig=:([A-Za-z0-9+/]{86}==):", signature)
    if not raw:
        raise ValueError("Signature was changed or is malformed")
    try:
        Ed25519PublicKey.from_public_bytes(unb64(run["publicKey"])).verify(base64.b64decode(raw[1]), base.encode())
    except InvalidSignature:
        raise ValueError("signature does not verify") from None
    return int(match[1]), int(match[2]), match[4]


class Store:
    """One directory for each run: run.json, arrivals.jsonl and events.json."""

    def __init__(self, root):
        self.root = Path(root)
        self.lock = threading.Lock()
        self.broken = set()

    def run(self, run_id):
        path = self.root / run_id / "run.json"
        return json.loads(path.read_text()) if path.is_file() else None

    def register(self, run):
        with self.lock:
            old = self.run(run["run"])
            if old:
                return all(old.get(key) == value for key, value in run.items() if key != "deviceTime")
            folder = self.root / run["run"]
            folder.mkdir(parents=True)
            run["serverTime"] = time.time()
            (folder / "run.json").write_text(json.dumps(run, indent=1))
            return True

    def events(self, run_id, events):
        with self.lock:
            (self.root / run_id / "events.json").write_text(json.dumps(events, indent=1))

    def arrival(self, run_id, entry):
        with self.lock, open(self.root / run_id / "arrivals.jsonl", "a") as log:
            log.write(json.dumps(entry) + "\n")

    def arrivals(self, run_id):
        path = self.root / run_id / "arrivals.jsonl"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.is_file() else []

    def break_once(self, run_id, part):
        with self.lock:
            fresh = (run_id, part) not in self.broken
            self.broken.add((run_id, part))
            return fresh


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    timeout = 900

    def answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def refuse(self, status, reason):
        # The content was perhaps not read, so the connection cannot go on.
        self.close_connection = True
        self.answer(status, {"error": reason})

    def json_body(self):
        length = int(self.headers.get("Content-Length", "0"))
        if not 0 < length <= MAX_JSON:
            raise ValueError("length")
        return json.loads(self.rfile.read(length))

    def do_GET(self):
        store = self.server.store
        match = RUN.fullmatch(self.path)
        if self.path == "/time":
            return self.answer(200, {"time": time.time()})
        if match and not match[2] and store.run(match[1]):
            done = sorted({a["part"] for a in store.arrivals(match[1]) if a["result"] == "stored"})
            return self.answer(200, {"storedParts": done})
        self.refuse(404, "unknown")

    def do_POST(self):
        store = self.server.store
        try:
            body = self.json_body()
            if self.path == "/runs":
                for key in ("run", "fileID", "memberID", "keyID"):
                    if not re.fullmatch(ID, body[key]):
                        raise ValueError(key)
                if len(unb64(body["publicKey"])) != 32 or not re.fullmatch(r"https?://[^/\s]+", body["origin"]):
                    raise ValueError("publicKey or origin")
                if not 1 <= body["parts"] <= 16 or not 1 <= body["partBytes"] <= MAX_PART:
                    raise ValueError("parts")
                body["kbit"], body["breakPart"] = int(body.get("kbit", 0)), int(body.get("breakPart", -1))
                if not store.register(body):
                    return self.refuse(409, "run exists")
                print(f"run {body['run']}: {body.get('mode')} on {body.get('device')}", flush=True)
                return self.answer(200, {"run": body["run"]})
            match = RUN.fullmatch(self.path)
            if match and match[2] and store.run(match[1]) and isinstance(body, list):
                store.events(match[1], body)
                return self.answer(200, {"events": len(body)})
        except (ValueError, KeyError, TypeError) as error:
            return self.refuse(400, repr(error))
        self.refuse(404, "unknown")

    def do_PUT(self):
        began = time.time()
        store = self.server.store
        match = PART.fullmatch(self.path)
        run = match and store.run(match[1])
        if not run or match[2] != run["fileID"] or int(match[3]) >= run["parts"]:
            return self.refuse(404, "unknown")
        part = int(match[3])
        entry = {
            "part": part,
            "headerAt": began,
            "from": self.client_address[0],
            "signedAt": self.headers.get("X-Experiment-Signed"),
            "added": {k: v for k, v in self.headers.items() if k.lower() not in EXPECTED},
        }
        try:
            entry["created"], entry["expires"], entry["nonce"] = check_signature(run, "PUT", self.path, self.headers)
            length = int(self.headers.get("Content-Length", "-1"))
            if length != run["partBytes"]:
                raise ValueError(f"Content-Length {length}")
        except ValueError as error:
            entry["result"] = f"refused: {error}"
            store.arrival(run["run"], entry)
            print(f"part {part}: {entry['result']}", flush=True)
            return self.refuse(401, str(error))

        stop = length // 2 if part == run["breakPart"] and store.break_once(run["run"], part) else None
        seen, digest = 0, hashlib.sha256()
        try:
            while seen < length:
                chunk = self.rfile.read1(min(16384, length - seen))
                if not chunk:
                    raise ConnectionError("client stopped")
                digest.update(chunk)
                seen += len(chunk)
                if stop and seen >= stop:
                    raise ConnectionError("broken on purpose")
                if run["kbit"]:
                    time.sleep(max(0, began + seen * 8 / (run["kbit"] * 1000) - time.time()))
        except (ConnectionError, TimeoutError, OSError) as error:
            entry |= {"endAt": time.time(), "bytes": seen, "result": f"cut off: {error}"}
            store.arrival(run["run"], entry)
            print(f"part {part}: {entry['result']}", flush=True)
            self.close_connection = True
            try:
                self.connection.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            return
        same = f"sha-256=:{base64.b64encode(digest.digest()).decode()}:" == self.headers["Content-Digest"]
        entry |= {"endAt": time.time(), "bytes": seen, "result": "stored" if same else "refused: other content"}
        store.arrival(run["run"], entry)
        print(f"part {part}: {entry['result']}, signature {began - entry['created']:.0f} s old", flush=True)
        if not same:
            return self.refuse(401, "content")
        self.answer(200, {"part": part})

    def log_message(self, *_):
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def server_bind(self):
        # A small buffer, so that a slow run is slow for the device as well.
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 65536)
        super().server_bind()


def evaluate(run, arrivals, events):
    """The facts of one run and what they mean for the rule in CP-E15 section 9."""
    # The device signs with its own clock. Correct its ages by the difference seen at the start.
    ahead = run["deviceTime"] - run["serverTime"]
    started = [a for a in arrivals if "created" in a and "endAt" in a]
    head = [a["headerAt"] + ahead - a["created"] for a in started]
    end = [a["endAt"] + ahead - a["created"] for a in started]
    nonces = [a["nonce"] for a in started]
    stored = {a["part"] for a in arrivals if a["result"] == "stored"}
    worst = max(end, default=0)
    begun = [e["at"] for e in events if e["name"] == "handover"]
    refused = [f"{a['part']}: {a['result']}" for a in arrivals if a["result"].startswith("refused")]
    return {
        "stored": len(stored),
        "complete": len(stored) == run["parts"],
        "lastPartAfter": round(max(a["headerAt"] for a in started) + ahead - min(begun)) if begun and started else None,
        "ageAtHeader": (round(min(head)), round(max(head))) if head else None,
        "ageAtEnd": (round(min(end)), round(max(end))) if end else None,
        "repeatedSignatures": len(nonces) - len(set(nonces)),
        "cutOff": sum(a["result"].startswith("cut off") for a in arrivals),
        "refused": refused,
        "callbacks": sum(e["name"] == "callback" for e in events),
        "launches": sum(e["name"] == "launch" for e in events),
        "added": sorted({name for a in arrivals for name in a["added"]}),
        "harmful": sorted({n for a in arrivals for n in a["added"]
                           if n.lower() in ("range", "authorization", "cookie", "content-encoding", "trailer")
                           or n.lower().startswith("if-")}),
        # Today's rule: at most 300 seconds until the end, each signature once.
        "today": bool(started) and worst <= 300 and len(nonces) == len(set(nonces)),
        # Candidate B: 300 seconds until the header fields, repetition allowed.
        "fresh": bool(started) and max(head) <= 300,
        "lifetime": next((p for p in LIFETIMES if worst <= p), None) if started else None,
    }


def report(root):
    store, count = Store(root), 0
    folders = [p for p in Path(root).glob("*") if (p / "run.json").is_file()]
    for folder in sorted(folders, key=lambda p: json.loads((p / "run.json").read_text())["serverTime"]):
        run, count = store.run(folder.name), count + 1
        events_file = folder / "events.json"
        events = json.loads(events_file.read_text()) if events_file.is_file() else []
        r = evaluate(run, store.arrivals(folder.name), events)
        yes = lambda value: "yes" if value else "no"  # noqa: E731
        span = lambda value: "none" if value is None else f"{value[0]} to {value[1]} s"  # noqa: E731
        print(f"## {run.get('label') or 'run'} ({run.get('mode')}), {run.get('device')}, {run.get('os')}\n")
        print(f"- run {folder.name}, {time.strftime('%Y-%m-%d %H:%M', time.localtime(run['serverTime']))}, "
              f"kbit/s {run['kbit'] or 'free'}, break in part {run['breakPart'] if run['breakPart'] >= 0 else 'none'}")
        print(f"- parts stored: {r['stored']} of {run['parts']}" + ("" if r["complete"] else "  **not complete, no verdict**"))
        print(f"- last part began after: {'unknown, the app sent no events' if r['lastPartAfter'] is None else str(r['lastPartAfter']) + ' s'}")
        print(f"- age of the signature at the header fields: {span(r['ageAtHeader'])}, at the end: {span(r['ageAtEnd'])}")
        print(f"- same signature again: {r['repeatedSignatures']}, connections cut off: {r['cutOff']}")
        print(f"- callbacks: {r['callbacks']}, launches of the app: {r['launches']}")
        print(f"- added fields: {', '.join(r['added']) or 'none'}" + (f"  **CP-AP-001 refuses {r['harmful']}**" if r["harmful"] else ""))
        for line in r["refused"]:
            print(f"- refused part {line}")
        if r["complete"]:
            print(f"- today's rule would do: {yes(r['today'])}")
            print(f"- 300 s until the header fields would do: {yes(r['fresh'])}")
            print(f"- shortest of 3600, 21600 and 86400 s that would do: {r['lifetime'] or 'none, sign again'}{' s' if r['lifetime'] else ''}")
        print()
    if not count:
        print("No runs yet.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("serve", "report"))
    parser.add_argument("--data", default=Path(__file__).with_name("data"))
    parser.add_argument("--host", default="0.0.0.0")
    parser.add_argument("--port", type=int, default=8790)
    args = parser.parse_args()
    if args.command == "report":
        return report(args.data)
    server = Server((args.host, args.port), Handler)
    server.store = Store(args.data)
    print(f"Listening on port {args.port}. Only for a trusted local network. Stop with Ctrl-C.", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    sys.exit(main())
