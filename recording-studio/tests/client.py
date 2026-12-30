"""A person at a browser, for the tests: signs in to a recording studio and works with it. Standard library only."""

import base64
import hmac
import http.client
import json
import os
import socket
import ssl
import struct
import time
from urllib.parse import urlencode, urlsplit


def one_time_code(secret, later=0):
    """What the authenticator app shows."""
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    mac = hmac.digest(key, struct.pack(">Q", int(time.time() + later) // 30), "sha1")
    place = mac[19] & 15
    return f"{(int.from_bytes(mac[place:place + 4], 'big') & 0x7FFFFFFF) % 1_000_000:06}"


class Refused(Exception):
    def __init__(self, status, code):
        super().__init__(f"{status} {code}")
        self.status, self.code = status, code


class Client:
    def __init__(self, address):
        self.address, self.where = address, urlsplit(address)
        self.cookie, self.secret, self.recovery = None, None, []

    def connect(self, timeout=60):
        if self.where.scheme == "http":
            return http.client.HTTPConnection(self.where.hostname, self.where.port, timeout=timeout)
        context = ssl.create_default_context()
        context.check_hostname, context.verify_mode = False, ssl.CERT_NONE      # its certificate is self-made
        return http.client.HTTPSConnection(self.where.hostname, self.where.port, timeout=timeout, context=context)

    def send(self, method, path, body=None, headers=None):
        """Gives back the status, the headers and the body, whatever they are."""
        connection = self.connect()
        try:
            try:
                connection.request(method, path, body, {**({"Cookie": self.cookie} if self.cookie else {}), **(headers or {})})
            except (BrokenPipeError, ConnectionResetError):
                pass      # it was refused before all of it was sent: the answer is there already
            response = connection.getresponse()
            return response.status, response.headers, response.read()
        finally:
            connection.close()

    def ask(self, method, path, body=None, kind="application/json"):
        status, headers, data = self.send(method, path, body, {"Content-Type": kind} if method == "POST" else None)
        if cookie := headers.get("Set-Cookie"):
            self.cookie = cookie.split(";")[0]
        if headers.get_content_type() != "application/json":
            return data
        answer = json.loads(data)
        if status >= 400 or isinstance(answer, dict) and "error" in answer:      # a long work says it at its end
            raise Refused(status, answer["error"])
        return answer

    def get(self, path, **query):
        return self.ask("GET", f"/api/{path}" + (f"?{urlencode(query)}" if query else ""))

    def post(self, path, data=None):
        return self.ask("POST", f"/api/{path}", json.dumps(data or {}))

    def upload(self, path, data, /, **query):
        return self.ask("POST", f"/api/{path}?{urlencode(query)}", data, "application/octet-stream")

    def do(self, what, **more):
        return self.post("do", {"do": what, **more})

    # ------------------------------------------------------------ signing in

    def sign_in(self, name, password):
        """The first time it also sets up the second step, like a person with a phone."""
        found = self.post("login", {"name": name, "password": password})
        self.secret = found.get("secret", self.secret)
        for later in (0, 30):       # a code works once, and the studio takes the next one half a minute early
            try:
                self.recovery = self.post("code", {"ticket": found["ticket"], "code": one_time_code(self.secret, later), "time": int(time.time())})["recovery"] or self.recovery
                return self
            except Refused as error:
                if error.code != "bad_code" or later:
                    raise
        return self

    def set_up(self, code, name, password):
        self.post("setup", {"code": code, "name": name, "password": password})
        return self.sign_in(name, password)

    # ------------------------------------------------------------ the studio

    def state(self):
        return self.get("state")

    def whole(self):
        return self.state()["whole"]

    def project(self):
        return self.whole()["current"]["project"]

    def until(self, check, seconds, what):
        """Waits until check(state) gives something, and gives it back."""
        end = time.monotonic() + seconds
        while True:
            state = self.state()
            if found := check(state):
                return found
            if time.monotonic() > end:
                known = {name: state["whole"].get(name) for name in ("notes", "wanted", "card", "cards")}
                raise AssertionError(f"not within {seconds} seconds: {what}; {known}; now: {str(state['now'])[:200]}")
            time.sleep(0.05)

    def record(self, start, seconds):
        """Records for a while, and waits until it is part of the project."""
        self.do("record", **{"from": start})
        self.until(lambda state: state["now"].get("recording"), 30, "recording")
        time.sleep(0.2)  # the count before it has begun, and the place of what was played before is forgotten
        self.until(lambda state: state["now"]["position"] >= start, 30, "the end of the count")
        time.sleep(seconds)
        self.do("stop")
        self.until(lambda state: not state["recording"], 15, "the end of the recording")

    def live(self):
        return Live(self)

    def other(self):
        return Other(self)


class Live:
    """The socket for the meters and the keys."""

    def __init__(self, client, origin=None):
        connection = client.connect(10)
        connection.connect()
        self.socket = connection.sock
        host = f"{client.where.hostname}:{client.where.port}"
        lines = [f"GET /api/live HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin or client.address}\r\nConnection: Upgrade\r\nUpgrade: websocket",
                 f"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\nCookie: {client.cookie}\r\n\r\n"]
        self.socket.sendall("\r\n".join(lines).encode())
        self.file = self.socket.makefile("rb")
        self.status = int(self.file.readline().split()[1])
        while self.file.readline().strip():
            pass

    def hear(self):
        """The next message, or None when the studio closed the line."""
        while True:
            head = self.file.read(2)
            if len(head) < 2 or head[0] & 15 == 8:
                return None
            size = head[1] & 127
            if size > 125:
                size = int.from_bytes(self.file.read(2 if size == 126 else 8), "big")
            data = self.file.read(size)
            if head[0] & 15 == 1:
                return json.loads(data)

    def say(self, what):
        data, mask = json.dumps(what).encode(), os.urandom(4)
        assert len(data) < 126
        self.socket.sendall(bytes([0x81, 0x80 | len(data)]) + mask + bytes(byte ^ mask[index % 4] for index, byte in enumerate(data)))

    def close(self):
        try:
            self.socket.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.file.close()
        self.socket.close()


class Other:
    """The same for a browser that refuses the socket: an answer that never ends, and requests."""

    def __init__(self, client):
        self.client, self.connection = client, client.connect(10)
        self.connection.request("GET", "/api/hear", headers={"Cookie": client.cookie or ""})
        self.answer = self.connection.getresponse()
        self.status = self.answer.status
        self.page = self.hear()["page"] if self.status == 200 else None

    def hear(self):
        """The next message, or None when the studio ended the answer."""
        try:
            line = self.answer.readline()
        except http.client.IncompleteRead:
            return None
        if not line:
            return None
        assert line.startswith(b"data: ") and self.answer.readline() == b"\n", line
        return json.loads(line[6:])

    def say(self, *what):
        self.client.ask("POST", f"/api/say?page={self.page}", json.dumps(what))

    def close(self):
        self.answer.close()
        self.connection.close()
