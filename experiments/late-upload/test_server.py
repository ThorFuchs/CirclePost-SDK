"""python3 -m unittest test_server, in this directory."""
import base64
import contextlib
import hashlib
import http.client
import io
import json
import os
import tempfile
import threading
import time
import unittest

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import server


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


class ServerTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.server = server.Server(("127.0.0.1", 0), server.Handler)
        self.server.store = server.Store(self.folder.name)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.port = self.server.server_address[1]
        self.key = Ed25519PrivateKey.generate()

    def call(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=20)
        try:
            connection.request(method, path, body, headers or {})
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()

    def start(self, **changes):
        self.run_ = {
            "run": b64(os.urandom(16)), "fileID": b64(os.urandom(16)), "memberID": b64(os.urandom(16)),
            "keyID": b64(os.urandom(16)), "publicKey": b64(self.key.public_key().public_bytes_raw()),
            "origin": f"http://127.0.0.1:{self.port}", "parts": 2, "partBytes": 100000, "mode": "test",
            "device": "test", "os": "test", "deviceTime": time.time(),
        } | changes
        self.assertEqual(self.call("POST", "/runs", json.dumps(self.run_))[0], 200)

    def signed(self, part, content, created=None, lifetime=86400):
        run, created = self.run_, int(created or time.time())
        path = f"/v1/circles/{run['run']}/files/{run['fileID']}/parts/{part}"
        digest = f"sha-256=:{base64.b64encode(hashlib.sha256(content).digest()).decode()}:"
        params = (f'{server.COMPONENTS};created={created};expires={created + lifetime};keyid="{run["keyID"]}"'
                  f';nonce="{b64(os.urandom(16))}";tag="circlepost-v1"')
        base = (f'"@method": PUT\n"@target-uri": {run["origin"]}{path}\n"circlepost-member-id": {run["memberID"]}\n'
                f'"content-digest";sf: {digest}\n"content-type": application/octet-stream\n"@signature-params": {params}')
        return path, {"CirclePost-Member-ID": run["memberID"], "Content-Type": "application/octet-stream",
                      "Content-Digest": digest, "Signature-Input": f"sig={params}",
                      "Signature": f"sig=:{base64.b64encode(self.key.sign(base.encode())).decode()}:"}

    def put(self, part, **options):
        content = os.urandom(self.run_["partBytes"])
        path, headers = self.signed(part, content, **options)
        return self.call("PUT", path, content, headers)[0]

    def result(self, events=()):
        store = self.server.store
        return server.evaluate(store.run(self.run_["run"]), store.arrivals(self.run_["run"]), list(events))

    def test_fresh_parts(self):
        self.start()
        self.assertEqual([self.put(0), self.put(1)], [200, 200])
        result = self.result([{"at": time.time() - 5, "name": "handover"}])
        self.assertTrue(result["complete"] and result["today"] and result["fresh"])
        self.assertEqual((result["lifetime"], result["lastPartAfter"]), (3600, 5))
        self.assertEqual(self.call("GET", f"/runs/{self.run_['run']}")[1], {"storedParts": [0, 1]})

    def test_old_signature_is_stored_and_reported(self):
        self.start()
        self.put(0)
        self.assertEqual(self.put(1, created=time.time() - 7000), 200)
        result = self.result()
        self.assertFalse(result["today"] or result["fresh"])
        self.assertEqual(result["lifetime"], 21600)

    def test_clock_of_the_device(self):
        self.start(deviceTime=time.time() + 1000)
        self.put(0, created=time.time() + 1000)
        self.assertLess(self.result()["ageAtHeader"][1], 3)

    def test_break_and_repetition(self):
        self.start(breakPart=0, parts=1)
        content = os.urandom(100000)
        path, headers = self.signed(0, content)
        with self.assertRaises((http.client.HTTPException, OSError)):
            self.call("PUT", path, content, headers)
        self.assertEqual(self.call("PUT", path, content, headers)[0], 200)
        result = self.result()
        self.assertEqual((result["cutOff"], result["repeatedSignatures"]), (1, 1))
        self.assertTrue(result["fresh"] and not result["today"])

    def test_slow(self):
        self.start(kbit=800, parts=1)
        began = time.time()
        self.put(0)
        self.assertGreater(time.time() - began, 0.9)

    def test_refusals(self):
        self.start()
        content = os.urandom(100000)
        path, headers = self.signed(0, content)
        self.assertEqual(self.call("PUT", path[:-1] + "1", content, headers)[0], 401)
        self.assertEqual(self.call("PUT", path, os.urandom(100000), headers)[0], 401)
        self.assertEqual(self.call("PUT", path, content[1:], headers)[0], 401)
        self.assertEqual(self.call("PUT", path[:-1] + "2", content, headers)[0], 404)
        self.assertEqual(self.call("PUT", path, content, headers | {"Signature": "sig=:AAAA:"})[0], 401)
        self.assertEqual(self.call("POST", "/runs", json.dumps(self.run_ | {"parts": 1}))[0], 409)
        self.assertEqual(self.call("POST", "/runs", "{}")[0], 400)
        self.assertEqual(self.result()["stored"], 0)

    def test_added_fields_and_report(self):
        self.start()
        for part in (0, 1):
            content = os.urandom(100000)
            path, headers = self.signed(part, content)
            self.call("PUT", path, content, headers | {"Range": "bytes=0-"})
        self.assertEqual(self.call("POST", f"/runs/{self.run_['run']}/events", json.dumps([{"at": 1, "name": "launch"}]))[0], 200)
        self.assertIn("Range", self.result()["harmful"])
        text = io.StringIO()
        with contextlib.redirect_stdout(text):
            server.report(self.folder.name)
        self.assertIn("parts stored: 2 of 2", text.getvalue())
        self.assertIn("CP-AP-001 refuses ['Range']", text.getvalue())


if __name__ == "__main__":
    unittest.main()
