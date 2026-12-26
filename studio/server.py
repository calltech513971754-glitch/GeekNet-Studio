"""The web server: login, commands, the monitor stream and recordings."""

import base64
import collections
import hmac
import json
import logging
import queue
import re
import secrets
import ssl
import struct
import tempfile
import threading
import time
from http.cookies import CookieError, SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs

from . import TRIAL, VERSION, backup
from .activity import GROUPS
from .picture import qr_code
from .store import KEEP, Refused, User, allowed
from .support import SETTINGS

log = logging.getLogger("studio")

WEB = Path(__file__).parent / "web"
PAGES = {
    "/": ("index.html", "text/html; charset=utf-8"),
    "/app.js": ("app.js", "text/javascript; charset=utf-8"),
    "/theme.js": ("theme.js", "text/javascript; charset=utf-8"),
    "/guide.js": ("guide.js", "text/javascript; charset=utf-8"),
    "/icons.js": ("icons.js", "text/javascript; charset=utf-8"),
    "/words.js": ("words.js", "text/javascript; charset=utf-8"),
    "/style.css": ("style.css", "text/css; charset=utf-8"),
    "/logo.png": ("logo.png", "image/png"),
    "/logo-light.png": ("logo-light.png", "image/png"),
    "/heebo-hebrew.woff2": ("heebo-hebrew.woff2", "font/woff2"),
    "/heebo-latin.woff2": ("heebo-latin.woff2", "font/woff2"),
    "/icon.png": ("icon.png", "image/png"),
}
SESSION_SECONDS = 7 * 24 * 3600
TICKET_SECONDS = 600
MAX_BODY = 64 * 1024
MAX_IMAGE_BODY = 3 * 1024 * 1024
MAX_REPORT_BODY = 6 * 1024 * 1024      # a fault report may hold a picture
MAX_FILE_BYTES = 50_000_000_000
MAX_CONNECTIONS = 300
MAX_CONNECTIONS_EACH = 40     # from one address, so one computer cannot lock out the others
MAX_FAILURES = 5
LOCK_SECONDS = 60


class Sessions:
    """Signing in takes two steps: a password, then a code from an authenticator app."""

    def __init__(self, users):
        self.users = users
        self.lock = threading.Lock()
        self.tokens = {}        # session token -> (name, password version, end time)
        self.tickets = {}       # between the two steps: ticket -> (name, new secret, end time)
        self.failures = {}      # address or user -> (count, time of the last one)

    def attempt(self, *keys):
        """Count an attempt before checking it, so parallel guesses cannot slip through."""
        now = time.monotonic()
        with self.lock:
            self.failures = {key: value for key, value in self.failures.items()
                             if now - value[1] < LOCK_SECONDS}
            if any(self.failures.get(key, (0, 0))[0] >= MAX_FAILURES for key in keys):
                raise Refused("wait")
            for key in keys:
                self.failures[key] = (self.failures.get(key, (0, 0))[0] + 1, now)

    def _succeeded(self, *keys):
        with self.lock:
            for key in keys:
                self.failures.pop(key, None)

    def password_step(self, address, name, password):
        self.attempt(address)
        if not isinstance(name, str) or not isinstance(password, str) or len(password) > 200 \
                or not self.users.verify(name, password):
            log.warning("failed login from %s", address)
            raise Refused("bad_login")
        self._succeeded(address)
        now, ticket = time.monotonic(), secrets.token_urlsafe(32)
        secret = None if self.users.enrolled(name) else base64.b32encode(secrets.token_bytes(20)).decode()
        with self.lock:
            self.tickets = {key: value for key, value in self.tickets.items() if value[2] > now}
            self.tickets[ticket] = (name, secret, now + TICKET_SECONDS)
        if not secret:
            return {"step": "code", "ticket": ticket}
        return {"step": "enroll", "ticket": ticket, "secret": secret, "qr": qr_code(
            f"otpauth://totp/GeekNet%20Studio:{name}?secret={secret}&issuer=GeekNet%20Studio")}

    def code_step(self, address, ticket, code):
        """Returns a session token and, the first time, the recovery codes."""
        found = self.tickets.get(ticket) if isinstance(ticket, str) else None
        if not found or found[2] < time.monotonic():
            raise Refused("signed_out")
        name, secret, _ = found
        keys = (address, f"user:{name}")
        self.attempt(*keys)
        recovery = []
        if secret:
            recovery = self.users.enroll(name, secret, code)
        elif not self.users.verify_code(name, code):
            log.warning("wrong code for %s from %s", name, address)
            raise Refused("bad_code")
        self._succeeded(*keys)
        now, token = time.monotonic(), secrets.token_urlsafe(32)
        with self.lock:
            self.tickets.pop(ticket, None)
            self.tokens = {key: value for key, value in self.tokens.items() if value[2] > now}
            self.tokens[token] = (name, self.users.access(name)[0], now + SESSION_SECONDS)
        log.info("%s signed in from %s", name, address)
        return token, recovery

    def user(self, token):
        """A User, or None. A new password, or removing the user, ends the sessions that were
        open; a new role or new channels apply at once."""
        name, version, end = self.tokens.get(token, (None, None, 0))
        if end <= time.monotonic():
            return None
        current, role, channels = self.users.access(name)
        return User(name, role, channels) if current is not None and current == version else None

    def change_password(self, address, token, name, current, new):
        """Someone at an unlocked screen must still know the old one. Other sessions end."""
        keys = (address, f"user:{name}")
        self.attempt(*keys)
        if not isinstance(current, str) or len(current) > 200 or not self.users.verify(name, current):
            raise Refused("bad_current")
        self._succeeded(*keys)
        self.users.set(name, new if isinstance(new, str) else "")
        with self.lock:
            if token in self.tokens:
                self.tokens[token] = (name, self.users.access(name)[0], self.tokens[token][2])

    def logout(self, token):
        with self.lock:
            self.tokens.pop(token, None)


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 64

    def __init__(self, address, studio, users, tls=None):
        super().__init__(address, Handler)
        self.studio = studio
        self.sessions = Sessions(users)
        studio.support.people = lambda: [user["name"] for user in users.list()]
        self.connections = collections.Counter()
        self.connections_lock = threading.Lock()
        self.opened = {}            # (user, recording, action): when it was last reported
        self.setup_code = None      # while there is no user yet: shown on the computer's own screen
        self.tls = None
        if tls:
            self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            self.tls.load_cert_chain(*tls)

    def process_request(self, request, client_address):
        address = client_address[0]
        with self.connections_lock:
            refused = (self.connections[address] >= MAX_CONNECTIONS_EACH
                       or self.connections.total() >= MAX_CONNECTIONS)
            if not refused:
                self.connections[address] += 1
        if refused:
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except RuntimeError:        # no thread could be started
            self._disconnected(address)
            raise

    def _disconnected(self, address):
        with self.connections_lock:
            self.connections[address] -= 1
            if not self.connections[address]:
                del self.connections[address]

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._disconnected(client_address[0])

    def finish_request(self, request, client_address):
        # Runs in the connection's own thread, so a slow handshake blocks nobody else.
        request.settimeout(30)
        if self.tls:
            try:
                request = self.tls.wrap_socket(request, server_side=True)
            except (OSError, ssl.SSLError):
                return
        super().finish_request(request, client_address)

    def setup_done(self):
        """Replaced by whoever shows the code on the screen."""

    def handle_error(self, request, client_address):
        log.debug("connection from %s ended", client_address, exc_info=True)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "studio"
    sys_version = ""

    def log_message(self, *_):
        pass

    # ------------------------------------------------------------ helpers

    def token(self):
        try:
            cookie = SimpleCookie(self.headers.get("Cookie", "")).get("session")
        except CookieError:
            return None
        return cookie.value if cookie else None

    def head(self, status, content_type, length=None, headers=()):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        if length is not None:
            self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy",
                         "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; "
                         "base-uri 'none'; form-action 'self'")
        for name, value in headers:
            self.send_header(name, value)
        self.end_headers()

    def reply(self, status, data, headers=()):
        body = json.dumps(data, ensure_ascii=False).encode()
        self.head(status, "application/json; charset=utf-8", len(body), headers)
        self.wfile.write(body)

    def refuse(self, status, code):
        self.close_connection = True
        self.reply(status, {"error": code}, [("Connection", "close")])

    def note(self, user, action, target="", changes=(), merge=False, channel=""):
        self.server.studio.activity.add(user, action, target, changes, self.client_address[0], merge, channel)

    def query(self):
        found = parse_qs(self.path.partition("?")[2], keep_blank_values=True)
        return {key: values[0] for key, values in found.items()}

    def channel(self, user):
        """The channel in the address if this user may open it, or else their first one."""
        return self.server.studio.channel_for(user.channels, self.query().get("channel"))

    def signed_in(self, needed="viewer"):
        """The signed-in User, or None after refusing the request."""
        user = self.server.sessions.user(self.token())
        if user and allowed(user.role, needed):
            return user
        if user:
            self.note(user.name, "denied", self.path.partition("?")[0], merge=True)
        self.refuse(*((403, "not_allowed") if user else (401, "signed_out")))
        return None

    # ------------------------------------------------------------ requests

    def do_GET(self):
        path = self.path.partition("?")[0]
        if path in PAGES:
            name, content_type = PAGES[path]
            body = (WEB / name).read_bytes()
            self.head(200, content_type, len(body))
            self.wfile.write(body)
        elif path == "/api/health":
            # Only for this computer: the updater asks whether the new version works.
            if self.client_address[0] not in ("127.0.0.1", "::1"):
                return self.refuse(404, "not_found")
            self.reply(200, {"version": VERSION, "ok": self.server.studio.healthy()})
        elif path == "/api/setup":
            self.reply(200, {"needed": self.server.setup_code is not None})
        elif path == "/api/stream":
            if self.signed_in():
                self.stream()
        elif path == "/api/listen":
            user = self.signed_in()
            if user:
                channel = self.channel(user)
                if not channel:
                    return self.refuse(404, "no_channel")
                self.note(user.name, "listen", channel=self.server.studio.said(channel))
                self.listen(channel)
        elif path in ("/api/logo", "/api/background", "/api/green"):
            user = self.signed_in()
            if user:
                self.image(self.channel(user), path[len("/api/"):])
        elif path == "/api/camera":
            if self.signed_in("admin"):
                self.camera(self.query().get("id"))
        elif path == "/api/system":
            if self.signed_in("admin"):
                self.reply(200, self.server.studio.condition())
        elif path == "/api/discover":
            if self.signed_in("admin"):
                self.note(self.server.sessions.user(self.token()).name, "discover")
                try:
                    self.reply(200, {"cameras": self.server.studio.find_cameras()})
                except Refused as error:
                    self.reply(400, {"error": error.code})
        elif path == "/api/users":
            if self.signed_in("admin"):
                self.reply(200, {"users": self.server.sessions.users.list()})
        elif path == "/api/activity":
            if self.signed_in("admin"):
                self.activity()
        elif path == "/api/recordings":
            user = self.signed_in("operator")
            if user:
                self.reply(200, {"recordings": self.server.studio.list_recordings(
                    self.channel(user), user.role == "admin")})
        elif path.startswith("/recordings/"):
            user = self.signed_in("operator")
            if user:
                self.recording(path[len("/recordings/"):], user)
        else:
            self.refuse(404, "not_found")
        return None

    def do_POST(self):
        # Other web sites cannot send JSON here, and a browser always names the sending site.
        origin = self.headers.get("Origin")
        scheme = "https" if self.server.tls else "http"
        if origin and origin != f"{scheme}://{self.headers.get('Host')}":
            return self.refuse(403, "bad_request")
        if self.path.partition("?")[0] == "/api/upload":
            return self.upload(bool(origin))
        if self.headers.get_content_type() != "application/json":
            return self.refuse(415, "bad_request")
        length = self.headers.get("Content-Length", "")
        # Only people who may change an image can send more than a little.
        large = self.path in ("/api/logo", "/api/background", "/api/green-image") and length.isdigit() and int(length) > MAX_BODY
        if large and not self.signed_in("operator"):
            return None
        report, restore = self.path == "/api/report", self.path == "/api/restore"
        if (report and not self.signed_in()) or (restore and not self.signed_in("admin")):
            return None
        if not length.isdigit() or int(length) > (backup.MAX_BYTES if restore else MAX_REPORT_BODY if report else MAX_IMAGE_BODY if large else MAX_BODY):
            return self.refuse(413, "bad_request")
        try:
            request = json.loads(self.rfile.read(int(length)))
        except (ValueError, RecursionError):
            return self.refuse(400, "bad_request")
        if not isinstance(request, dict):
            return self.refuse(400, "bad_request")

        user = None
        try:
            if self.path == "/api/login":
                return self.login(request)
            if self.path == "/api/setup":
                return self.first_setup(request)
            user = self.signed_in()
            if not user:
                return None
            if self.path == "/api/logout":
                self.server.sessions.logout(self.token())
                self.note(user.name, "sign-out")
                return self.reply(200, {})
            if not self.path.startswith("/api/"):
                raise Refused("not_found")
            name = self.path[len("/api/"):]
            if name == "password":
                self.server.sessions.change_password(self.client_address[0], self.token(), user.name,
                                                     request.get("current"), request.get("new"))
                self.note(user.name, "password")
                return self.reply(200, {})
            if name in ("report", "report-details", "update"):
                return self.reply(200, self.support(name, user, request))
            if name in ("backup", "restore"):
                return self.backup(name, user, request)
            if name == "recording-play":
                return self.recording_to_library(user, request)
            if name in ("user-save", "user-remove"):
                return self.manage_users(name, user, request)
            return self.reply(200, self.server.studio.command(
                name, request, user.role, user.name, self.client_address[0], user.channels))
        except Refused as error:
            if error.code == "not_allowed":
                self.note(user.name, "denied", self.path, merge=True)
            return self.reply(403 if error.code == "not_allowed" else 400, {"error": error.code})
        except Exception:
            log.exception("command %s failed", self.path)
            return self.reply(500, {"error": "internal"})

    def first_setup(self, request):
        """The first administrator of a studio that was installed without questions. The code on the
        computer's own screen proves that whoever is asking stands next to it."""
        server, address = self.server, self.client_address[0]
        server.sessions.attempt(address)
        code = request.get("code")
        if not server.setup_code or server.sessions.users.list() or not isinstance(code, str) \
                or not hmac.compare_digest(code.strip().upper().replace("-", "").encode(), server.setup_code.encode()):
            raise Refused("bad_setup_code")
        if not isinstance(request.get("password"), str):
            raise Refused("short_password")
        server.sessions.users.set(request.get("name"), request["password"], role="admin", new=True)
        server.setup_code = None
        server.setup_done()
        self.note("", "user-added", request["name"])
        return self.reply(200, {})

    def support(self, name, user, request):
        support = self.server.studio.support
        browser = self.headers.get("User-Agent", "")
        if name == "report-details":
            return support.details(user.name, user.role, request.get("language", ""), browser)
        if name == "report":
            number = support.report(user.name, user.role, request, browser)
            self.note(user.name, "fault-report", f"#{number}" if number else "")
            return {"number": number}
        if not allowed(user.role, "admin"):
            raise Refused("not_allowed")
        action = request.get("action")
        if action == "check":
            support.check()
        elif action == "install":
            support.install(user.name, self.client_address[0], request.get("interrupt") is True)
        else:
            support.settings(request)
            self.note(user.name, "update-settings", changes=[
                [key, None, request[key]] for key in SETTINGS if key in request])
        return {}

    def upload(self, named_origin):
        """A video or sound file for a channel's library, as the whole body. Nothing is kept until
        it is complete and proves to be one."""
        studio = self.server.studio
        user = self.signed_in("operator")
        if not user:
            return None
        length, query = self.headers.get("Content-Length", ""), self.query()
        channel = studio.channel_for(user.channels, query.get("channel"))
        if not named_origin or self.headers.get_content_type() != "application/octet-stream":
            return self.refuse(415, "bad_request")
        if not channel or channel.id != query.get("channel"):
            return self.refuse(403, "not_allowed")
        if not length.isdigit() or not 0 < int(length) <= MAX_FILE_BYTES:
            return self.refuse(413, "too_large")
        left = int(length)
        if not studio.expect(left):
            return self.refuse(400, "library_full")
        path = None
        try:
            descriptor, path = tempfile.mkstemp(prefix="upload-", dir=studio.store.library)
            path = Path(path)
            with open(descriptor, "wb") as handle:
                while left > 0:
                    data = self.rfile.read(min(left, 1 << 20))
                    if not data:
                        self.close_connection = True
                        return None
                    handle.write(data)
                    studio.arrived(len(data))
                    left -= len(data)
                    if studio.disk_is_full():       # filled by something else, and recordings come first
                        return self.refuse(400, "library_full")
            user = self.server.sessions.user(self.token())      # a long upload may outlast the permission
            if not user or not allowed(user.role, "operator") or studio.channel_for(user.channels, channel.id) is not channel:
                return self.refuse(403, "not_allowed")
            studio.add_file(channel, path, query.get("name"), user.name, self.client_address[0])
            return self.reply(200, {})
        except Refused as error:
            return self.reply(400, {"error": error.code})
        except OSError as error:
            log.error("an upload failed: %s", error)
            return self.refuse(500, "internal")
        finally:
            studio.arrived(left)
            if path:
                Path(path).unlink(missing_ok=True)

    def backup(self, name, user, request):
        if not allowed(user.role, "admin"):
            raise Refused("not_allowed")
        studio, address = self.server.studio, self.client_address[0]
        if name == "backup":
            data = studio.make_backup(request.get("password"), user.name, address)
            self.head(200, "application/octet-stream", len(data))
            self.wfile.write(data)
            return None
        try:
            data = base64.b64decode(request.get("file"), validate=True)
        except (TypeError, ValueError):
            raise Refused("not_a_backup") from None
        try:
            studio.restore(data, request.get("password"), user.name, address)
        except OSError as error:
            log.error("the backup was not restored: %s", error)
            raise Refused("restore_failed") from None
        return self.reply(200, {})

    def recording_to_library(self, user, request):
        studio = self.server.studio
        channel = studio.channel_for(user.channels, request.get("channel"))
        if not allowed(user.role, "operator") or not channel or request.get("channel") not in (None, channel.id):
            raise Refused("not_allowed")
        studio.add_recording(channel, request.get("name"), user.name, self.client_address[0], user.channels)
        return self.reply(200, {})

    def manage_users(self, command, user, request):
        if not allowed(user.role, "admin"):
            raise Refused("not_allowed")
        users, name = self.server.sessions.users, request.get("name")
        _, role, had = users.access(name) if isinstance(name, str) else (None, None, None)
        if command == "user-remove":
            if not users.remove(name):
                raise Refused("not_found")
            self.note(user.name, "user-removed", name)
        else:
            users.set(name, request.get("password") or None, request.get("reset") is True,
                      request.get("role"), request.get("new") is True, self.chosen_channels(request))
            changes = [["role", role, users.access(name)[1]]] if role != users.access(name)[1] else []
            has = users.access(name)[2]
            if had != has:
                changes.append(["channels", self.channel_names(had) if role else None, self.channel_names(has)])
            changes += [[field, None, None] for field, given in (
                ("password", request.get("password")), ("reset", request.get("reset") is True)) if given]
            if changes:
                self.note(user.name, "user-changed" if role else "user-added", name, changes)
        return self.reply(200, {})

    def chosen_channels(self, request):
        """null is every channel, also ones added later."""
        chosen = request.get("channels", KEEP)
        if chosen is KEEP or chosen is None:
            return chosen
        known = self.server.studio.channels
        if not isinstance(chosen, list) or not all(isinstance(item, str) and item in known for item in chosen):
            raise Refused("bad_request")
        if not chosen:
            raise Refused("choose_channel")
        return [item for item in known if item in chosen]

    def channel_names(self, chosen):
        known = self.server.studio.channels
        return "*" if chosen is None else ", ".join(known[item].state["name"] for item in chosen if item in known)

    def login(self, request):
        """The code step sets the session cookie; the password step never does."""
        address, sessions = self.client_address[0], self.server.sessions
        name = request.get("name")
        if "ticket" in request:
            ticket = request["ticket"]
            name = sessions.tickets.get(ticket, (None,))[0] if isinstance(ticket, str) else None
        try:
            if "ticket" not in request:
                return self.reply(200, sessions.password_step(address, name, request.get("password")))
            token, recovery = sessions.code_step(address, request["ticket"], request.get("code"))
        except Refused as error:
            if error.code in ("bad_login", "bad_code"):
                # An unknown name is not kept: people sometimes type their password there.
                known = isinstance(name, str) and sessions.users.exists(name)
                self.note("", "sign-in-failed", name if known else "")
            raise
        self.note(name, "sign-in")
        secure = "; Secure" if self.server.tls else ""
        cookie = (f"session={token}; HttpOnly; SameSite=Strict; Path=/; "
                  f"Max-Age={SESSION_SECONDS}{secure}")
        return self.reply(200, {"recovery": recovery}, [("Set-Cookie", cookie)])

    def activity(self):
        query = self.query()
        try:
            before = float(query["before"]) if "before" in query else None
            limit = min(max(int(query.get("limit", 100)), 1), 5000)
        except ValueError:
            return self.refuse(400, "bad_request")
        group = query.get("group") or None
        if group is not None and group not in GROUPS:
            return self.refuse(400, "bad_request")
        entries, more = self.server.studio.activity.read(before, limit, query.get("user"), group, query.get("words", ""))
        return self.reply(200, {"entries": entries, "more": more})

    def stream(self):
        """State and monitor pictures on one connection.

        Each message is: name length (1 byte), name, body length (4 bytes), body.
        A slow viewer simply gets fewer pictures, because only the newest is sent."""
        self.close_connection = True
        self.head(200, "application/octet-stream", headers=[("Connection", "close")])
        studio, token, wanted = self.server.studio, self.token(), self.query().get("channel")
        sent, last_state, channel = {}, 0.0, None
        try:
            while not studio.closing.is_set() and (user := self.server.sessions.user(token)):
                before, channel = channel, studio.channel_for(user.channels, wanted)
                if channel is not before:       # also when the channel was deleted or taken away
                    studio.watch(before, channel)
                    last_state = 0.0
                message = []
                if time.monotonic() - last_state > 0.2:
                    last_state = time.monotonic()
                    message.append(("state", json.dumps({
                        **studio.snapshot(user.role, user.channels, channel and channel.id), "version": VERSION, "trial": TRIAL,
                        "support": studio.support.snapshot(user.name, user.role == "admin"),
                        "me": {"name": user.name, "role": user.role}}).encode()))
                if channel:
                    message.append(("levels", json.dumps(channel.levels).encode()))
                    for name, (version, image) in list(studio.images.items()):
                        owner, _, place = name.rpartition("/")
                        if owner in ("", channel.id) and sent.get(name) != version:
                            sent[name] = version
                            message.append((place, image))
                self.wfile.write(b"".join(
                    bytes([len(name)]) + name.encode() + struct.pack(">I", len(body)) + body
                    for name, body in message))
                with studio.changed:
                    studio.changed.wait(1)
        except OSError:
            pass
        finally:
            studio.watch(channel, None)

    def listen(self, channel):
        """The channel's sound as it is sent out: 48 kHz stereo, 16-bit little-endian."""
        self.close_connection = True
        self.head(200, "application/octet-stream", headers=[("Connection", "close")])
        studio, token = self.server.studio, self.token()
        blocks = queue.Queue(maxsize=30)
        channel.listeners.append(blocks)
        try:
            while not studio.closing.is_set() and (user := self.server.sessions.user(token)) \
                    and studio.channel_for(user.channels, channel.id) is channel:
                try:
                    self.wfile.write(blocks.get(timeout=1))
                except queue.Empty:
                    continue
        except OSError:
            pass
        finally:
            channel.listeners.remove(blocks)

    def camera(self, identifier):
        """One camera's picture now, as every channel gets it: with its private areas hidden."""
        body = self.server.studio.camera_picture(identifier)
        if not body:
            return self.refuse(404, "not_found")
        self.head(200, "image/jpeg", len(body))
        return self.wfile.write(body)

    def image(self, channel, kind):
        path = channel and channel.image_path(kind)
        if not path or not path.is_file():
            return self.refuse(404, "not_found")
        body = path.read_bytes()
        self.head(200, "image/png", len(body))
        return self.wfile.write(body)

    def note_recording(self, user, name, action, always):
        """A player asks for many pieces of one recording, so viewing is reported once an hour."""
        opened, now = self.server.opened, time.monotonic()
        with self.server.connections_lock:
            for key in [key for key, moment in opened.items() if moment < now - 3600]:
                del opened[key]
            if (user.name, name, action) in opened and not always:
                return
            opened[user.name, name, action] = now
        studio = self.server.studio
        self.note(user.name, action, name, channel=studio.said(studio.channels.get(name.partition("-")[0])))

    def recording(self, name, user):
        studio = self.server.studio
        try:
            path = studio.recording_path(name, user.channels)
        except Refused as error:
            return self.refuse(404, error.code)
        size = path.stat().st_size
        start, end, status, headers = 0, size - 1, 200, [("Accept-Ranges", "bytes")]
        wanted = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if wanted:
            start = int(wanted[1])
            end = min(int(wanted[2]) if wanted[2] else end, size - 1)
            if start > end:
                return self.refuse(416, "bad_request")
            status = 206
            headers.append(("Content-Range", f"bytes {start}-{end}/{size}"))
        download = self.path.endswith("?download")
        self.note_recording(user, path.name, "recording-download" if download else "recording-view", download and start == 0)
        if download:
            headers.append(("Content-Disposition", f'attachment; filename="{path.name}"'))
        self.head(status, "video/mp4", end - start + 1, headers)
        with path.open("rb") as handle:
            handle.seek(start)
            left = end - start + 1
            while left > 0:
                data = handle.read(min(left, 262144))
                if not data:
                    break
                self.wfile.write(data)
                left -= len(data)
        return None
