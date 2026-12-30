"""Runs the real studio with test pictures and a local RTMP receiver.

    python3 -m unittest discover -s tests -v
"""

import asyncio
import base64
import contextlib
import copy
import errno
import functools
import hashlib
import http.server
import io
import json
import logging
import os
import re
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
import zipfile
from pathlib import Path
from unittest import mock

sys.path[:0] = [str(Path(__file__).parent.parent), str(Path(__file__).parent.parent / "system")]

import av
import numpy as np
import websockets
from aiortc import RTCPeerConnection, RTCSessionDescription
from aiortc.mediastreams import AudioStreamTrack, VideoStreamTrack
from PIL import Image

from studio import VERSION, activity, alerts, backup, captions, channel, clips, delay, discover, engine, guests, media, office, picture, schedule, sound, store, support
import network
import repair
import updater

from studio.engine import Studio
from studio.server import Server

# Nobody answers there. A test that needs an answer brings its own server.
support.REPORT_URL = support.UPDATE_URL = alerts.SERVICE = office.CLOUD = "http://127.0.0.1:9/"


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def wait_for(condition, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if condition():
            return True
        time.sleep(0.1)
    return False


class Relay(http.server.BaseHTTPRequestHandler):
    """Answers like the real report relay (What's New, report-relay/worker.js), and serves updates."""
    received, files, answer = [], {}, 200

    def log_message(self, *_):
        pass

    def reply(self, status, body):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        found = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/studio/beat":         # cloud/worker.js
            self.received.append(found)
            return self.reply(200, b'{"approved": true, "next": 5}')
        good = found["v"] == 1 and found["brand"] in ("calltech", "geeknet") and 3 <= len(found["text"]) <= 5000 \
            and len(found["contact"]) <= 200 and len(found["install"]) <= 20
        status = self.answer if self.answer != 200 else 200 if good else 400
        if status == 200:
            self.received.append(found)
        self.reply(status, json.dumps({"ok": status == 200, "number": len(self.received)}).encode())

    def do_GET(self):
        body = self.files.get(self.path.rpartition("/")[2])
        self.reply(200 if body else 404, body or b"")


class Rooms:
    """Passes messages like the rooms of cloud/worker.js, without its rules about who may enter."""

    def __init__(self):
        self.loop, self.rooms = asyncio.new_event_loop(), {}
        threading.Thread(target=self.loop.run_forever, daemon=True).start()
        self.server = self.run(self._serve())
        self.address = f"http://127.0.0.1:{self.server.sockets[0].getsockname()[1]}"

    def run(self, work):
        return asyncio.run_coroutine_threadsafe(work, self.loop).result(20)

    async def _serve(self):
        return await websockets.serve(self._enter, "127.0.0.1", 0)

    async def _enter(self, socket, path):
        _, _, room, role = path.split("/")
        members = self.rooms.setdefault(room, {})
        name = role if role == "studio" else str(id(socket))
        members[name] = socket
        try:
            async for message in socket:
                found = json.loads(message)
                if role == "guest":
                    await members["studio"].send(json.dumps({**found, "guest": name}))
                elif found["type"] == "state":
                    for other in members.values():
                        await other.send(message)
                elif found["guest"] in members:
                    await members[found["guest"]].send(message)
                    if found["type"] == "admit":
                        await socket.send(json.dumps({"type": "ice", "guest": found["guest"], "ice": []}))
        except websockets.ConnectionClosed:
            pass
        finally:
            del members[name]
            if role == "guest" and "studio" in members:
                await members["studio"].send(json.dumps({"type": "leave", "guest": name}))

    def close(self):
        async def end():
            self.server.close()
            await self.server.wait_closed()
            others = asyncio.all_tasks() - {asyncio.current_task()}
            for task in others:
                task.cancel()
            await asyncio.gather(*others, return_exceptions=True)
        self.run(end())
        self.loop.call_soon_threadsafe(self.loop.stop)


class White(VideoStreamTrack):
    async def recv(self):
        frame = av.VideoFrame.from_ndarray(np.full((360 * 3 // 2, 480), 128, np.uint8), "yuv420p")
        frame.planes[0].update(bytes([235]) * frame.planes[0].buffer_size)
        frame.pts, frame.time_base = await self.next_timestamp()
        return frame


class Tone(AudioStreamTrack):
    async def recv(self):
        frame = await super().recv()
        wave = (np.sin((frame.pts + np.arange(frame.samples)) * 2 * np.pi * 440 / frame.sample_rate) * 12000).astype(np.int16)
        frame.planes[0].update(wave.tobytes())
        return frame


class Caller:
    """A guest's browser: what cloud/page/guest.js does."""

    def __init__(self, rooms, room, name):
        self.rooms, self.heard, self.tracks = rooms, [], []
        self.connection = None
        self.socket = rooms.run(self._open(room, name))
        asyncio.run_coroutine_threadsafe(self._listen(), rooms.loop)

    async def _open(self, room, name):
        socket = await websockets.connect(f"{self.rooms.address.replace('http', 'ws')}/room/{room}/guest")
        await socket.send(json.dumps({"type": "knock", "name": name}))
        return socket

    async def _listen(self):
        with contextlib.suppress(websockets.ConnectionClosed):
            async for message in self.socket:
                found = json.loads(message)
                self.heard.append(found)
                if found["type"] == "admit":
                    self.connection = RTCPeerConnection()
                    self.connection.on("track", self.tracks.append)
                    self.connection.addTrack(White())
                    self.connection.addTrack(Tone())
                    await self.connection.setLocalDescription(await self.connection.createOffer())
                    await self.socket.send(json.dumps({"type": "offer", "sdp": self.connection.localDescription.sdp}))
                elif found["type"] == "answer":
                    await self.connection.setRemoteDescription(RTCSessionDescription(found["sdp"], "answer"))

    def types(self):
        return [item["type"] for item in self.heard]

    def picture(self):
        track = next(track for track in self.tracks if track.kind == "video")
        return self.rooms.run(track.recv())

    async def _close(self):
        await self.socket.close()
        if self.connection:
            await self.connection.close()

    def close(self):
        self.rooms.run(self._close())


def probe(path):
    output = subprocess.run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json",
                             str(path)], stdout=subprocess.PIPE, check=True).stdout
    return json.loads(output)


class PictureTest(unittest.TestCase):
    def test_grid_keeps_cells_inside_the_picture(self):
        for count in range(1, 17):
            for x, y, width, height in picture.grid_cells(count, 1280, 720):
                self.assertTrue(x >= 0 and y >= 0 and x + width <= 1280 and y + height <= 720)
                self.assertFalse(x % 2 or y % 2 or width % 2 or height % 2)

    def test_a_blurred_area_keeps_nothing_and_the_rest_is_untouched(self):
        noise = np.random.default_rng(1).integers(16, 235, (270, 320), np.uint8)
        for area in ((0.1, 0.2, 0.5, 0.5), (0, 0, 1, 1), (0.97, 0.97, 0.03, 0.03), (0.5, 0.5, 0.005, 0.005)):
            found = picture.cover(noise.copy(), [area], "blur")
            x, y, right, bottom = round(area[0] * 320), round(area[1] * 180), round((area[0] + area[2]) * 320), round((area[1] + area[3]) * 180)
            inside, before = picture.planes(found)[0][y:bottom, x:right], picture.planes(noise)[0][y:bottom, x:right]
            if inside.size > 1000:
                self.assertLess(inside.std(), before.std() / 4)
            changed = picture.planes(found)[0] != picture.planes(noise)[0]
            changed[max(0, y - 2):bottom + 3, max(0, x - 2):right + 3] = False
            self.assertFalse(changed.any())

    def test_transitions_start_and_end_on_the_right_picture(self):
        dark, light = picture.blank(320, 180, 16), picture.blank(320, 180, 200)
        for effect in (picture.mix, picture.wipe):
            np.testing.assert_array_equal(effect(dark, light, 0), dark)
            np.testing.assert_array_equal(effect(dark, light, 1), light)

    def test_text_never_leaves_the_picture(self):
        frame = picture.blank(320, 180)
        sprite = picture.label("מצלמה " * 40, 20, 5000)
        for x, y in ((-50, -50), (300, 170), (5000, 5000)):
            sprite.draw(frame, x, y)


def tone(level, samples, frequency=1000):
    wave = np.sin(np.arange(samples) * 2 * np.pi * frequency / sound.RATE) * level
    return (np.repeat(wave[:, None], 2, 1) * 32767).astype(np.int16)


class SoundTest(unittest.TestCase):
    def play(self, share, level=0.5, volume=1.0, master=1.0, blocks=30):
        mixer, buffer, result = sound.Mixer(), sound.Buffer(), []
        wave = tone(level, 1600 * (blocks + 4))
        buffer.write(wave[:1600 * 4].tobytes())
        for index in range(blocks):
            result.append(mixer.mix(1600, {"a": (buffer.read(1600), volume, share, sound.FLAT)}, master))
            buffer.write(wave[1600 * (index + 4):1600 * (index + 5)].tobytes())
        return np.frombuffer(b"".join(result), np.int16).reshape(-1, 2) / 32768, mixer

    def test_sound_that_is_off_never_reaches_the_program(self):
        for share, volume, master in ((0, 1, 1), (1, 0, 1), (1, 1, 0)):
            self.assertEqual(np.abs(self.play(share, volume=volume, master=master)[0]).max(), 0)

    def test_level_is_kept_and_loud_sound_is_limited(self):
        self.assertAlmostEqual(np.abs(self.play(1, 0.5)[0][-8000:]).max(), 0.5, delta=0.01)
        loud = np.abs(self.play(1, 0.9, volume=4)[0])
        self.assertLessEqual(loud.max(), sound.CEILING + 0.001)

    def test_equalizer(self):
        def heard(settings, hertz):
            mixer, wave = sound.Mixer(), np.float32(tone(0.2, 48000, hertz)) / 32767
            blocks = [mixer.mix(1600, {"a": (wave[at:at + 1600], 1.0, 1.0, settings)}, 1.0) for at in range(0, 48000, 1600)]
            result = np.frombuffer(b"".join(blocks), np.int16)[48000:] / 32767
            return 20 * np.log10(result.std() / wave[24000:].std())
        for settings, hertz, expected in (((12, 0, 0, False), 40, 11), ((12, 0, 0, False), 3000, 0), ((0, -12, 0, False), 1500, -12),
                                          ((0, 0, 6, False), 16000, 5.5), ((0, 0, 0, True), 1000, 0)):
            self.assertAlmostEqual(heard(settings, hertz), expected, delta=1, msg=(settings, hertz))
        self.assertLess(heard((0, 0, 0, True), 50), -20)

    def test_equalizer_changes_do_not_click(self):
        item, wave = sound.Equalizer(), np.float32(tone(0.3, 1600 * 6, 300)) / 32767
        settings = [sound.FLAT, sound.FLAT, (12, 6, 0, True), (12, 6, 0, True), sound.FLAT, sound.FLAT]
        output = np.concatenate([item.run(wave[index * 1600:(index + 1) * 1600], chosen) for index, chosen in enumerate(settings)])
        self.assertLess(np.abs(np.diff(output[:, 0])).max(), 0.05)
        self.assertTrue(np.allclose(output[-1600:], wave[-1600:]))

    def test_changes_do_not_click(self):
        output, _ = self.play(1, 0.5)
        steepest = 0.5 * 2 * np.pi * 1000 / sound.RATE
        self.assertLess(np.abs(np.diff(output[:, 0])).max(), steepest * 1.1)

    def test_buffer_does_not_fall_behind(self):
        buffer = sound.Buffer()
        for _ in range(100):
            buffer.write(tone(0.1, 4800).tobytes())
        self.assertLessEqual(len(buffer.waiting), sound.MAX_SAMPLES)


class SecretsTest(unittest.TestCase):
    def test_log_lines_hide_secrets(self):
        media.redactor.add("p@ss w0rd")
        for line in ("rtsp://admin:p%40ss%20w0rd@10.0.0.1/x", "password p@ss w0rd",
                     "rtsp://u:unknown@10.0.0.1/x", "rtmps://a.example.com:443/live2/unknown-key: failed"):
            cleaned = media.redactor.clean(line)
            for secret in ("w0rd", "unknown"):
                self.assertNotIn(secret, cleaned)

    def test_the_lines_below_an_error_hide_them_too(self):
        media.redactor.add("p@ss w0rd")
        written = io.StringIO()
        handler = logging.StreamHandler(written)
        handler.addFilter(media.redactor)
        logger = logging.Logger("here")
        logger.addHandler(handler)
        try:
            raise ValueError("cannot open rtsp://admin:p%40ss%20w0rd@10.0.0.1/x")
        except ValueError:
            logger.exception("it stopped")
        self.assertIn("ValueError: cannot open rtsp://admin:***@10.0.0.1/x", written.getvalue())
        self.assertNotIn("w0rd", written.getvalue())

    def test_a_report_does_not_name_people(self):
        line = support.masked("wrong code for dana from 10.0.0.1, danaport stays", people=["dana"])
        self.assertEqual(line, "wrong code for <user> from <ip>, danaport stays")

    def test_totp_matches_the_rfc(self):
        secret = base64.b32encode(b"12345678901234567890").decode()
        self.assertEqual(store.totp(secret, 59 // 30), "287082")
        self.assertEqual(store.totp(secret, 1111111109 // 30), "081804")


class CertificateTest(unittest.TestCase):
    def data_sent_to(self, host, trusted):
        """What a server with a self-made certificate receives after the handshake."""
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
                        "-nodes", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                        "-keyout", str(folder / "key"), "-out", str(folder / "crt")],
                       check=True, stderr=subprocess.DEVNULL)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "crt", folder / "key")
        listener = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(listener.close)
        received = []

        def serve():
            try:
                connection = context.wrap_socket(listener.accept()[0], server_side=True)
                connection.settimeout(3)
                received.append(connection.recv(100))
                connection.close()
            except OSError:
                pass
        thread = threading.Thread(target=serve, daemon=True)
        thread.start()
        before = media.CA_FILE
        media.CA_FILE = str(folder / "crt") if trusted else before
        try:
            arguments = media.Destination("x", f"rtmps://{host}:{listener.getsockname()[1]}/live/key").arguments()
        finally:
            media.CA_FILE = before
        result = subprocess.run(media.ffmpeg("-f", "lavfi", "-i", "testsrc2=s=320x180", "-t", "1", *arguments),
                                stderr=subprocess.PIPE, timeout=20)
        thread.join(5)
        return b"".join(received), media.error_code(result.stderr.decode())

    def test_stream_key_goes_only_to_a_verified_server(self):
        self.assertEqual(self.data_sent_to("localhost", trusted=False), (b"", "certificate"))
        self.assertTrue(self.data_sent_to("localhost", trusted=True)[0])

    def test_platforms_are_always_verified(self):
        for address in filter(None, store.PLATFORMS.values()):
            self.assertIn("-tls_verify", media.tls_arguments(address))


class StudioTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.folder = Path(tempfile.mkdtemp())
        cls.users = store.Users(cls.folder)
        cls.users.set("operator", "a-long-password")
        cls.studio = Studio(cls.folder)
        cls.channel = cls.studio.channels["program"]
        cls.channel.viewers += 1        # as if somebody watches, or nothing would be drawn
        cls.server = Server(("127.0.0.1", 0), cls.studio, cls.users)
        cls.base = f"http://127.0.0.1:{cls.server.server_address[1]}"
        cls.studio.start()
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        first = cls.request("login", {"name": "operator", "password": "a-long-password"})[1]
        cls.secret = first["secret"]
        code = store.totp(cls.secret, int(time.time()) // 30)
        _, data, headers = cls.request("login", {"ticket": first["ticket"], "code": code})
        cls.recovery, cls.used_code = data["recovery"], code
        cls.cookie = headers["Set-Cookie"].split(";")[0]
        for name in ("כניסה", "Yard"):
            cls.command("source-save", {"name": name, "kind": "test"})
        assert wait_for(lambda: all(s["status"] == "online" for s in cls.studio.snapshot()["sources"]))

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.studio.close()
        shutil.rmtree(cls.folder)

    @classmethod
    def request(cls, path, body=None, headers=(), signed_in=False):
        url = path if path.startswith("http") else f"{cls.base}/{path if body is None else 'api/' + path}"
        data = None if body is None else body if isinstance(body, bytes) else json.dumps(body).encode()
        request = urllib.request.Request(url, data, {"Content-Type": "application/json", **dict(headers)})
        if signed_in:
            request.add_header("Cookie", cls.cookie)
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                raw, status, found = response.read(), response.status, response.headers
        except urllib.error.HTTPError as error:
            raw, status, found = error.read(), error.code, error.headers
        kind = found.get_content_type()
        return status, json.loads(raw) if kind == "application/json" else raw, found

    @classmethod
    def command(cls, name, body=None, expect=None):
        status, data, _ = cls.request(name, body or {}, signed_in=True)
        if expect:
            assert (status, data.get("error")) == (400, expect), (name, body, status, data)
        else:
            assert status == 200, (name, status, data)
        return data

    def ids(self):
        return [source["id"] for source in self.studio.snapshot()["sources"]][:2]

    # ------------------------------------------------------------ security

    def test_everything_needs_a_login(self):
        for name in self.studio.COMMANDS:
            self.assertEqual(self.request(name, {})[0], 401, name)
        for path in ("api/stream", "api/listen", "api/users", "api/recordings", "recordings/program-20260101-000000.mp4"):
            self.assertEqual(self.request(path)[0], 401, path)
        status, _, _ = self.request("cut", {}, [("Cookie", "session=wrong")])
        self.assertEqual(status, 401)

    def test_password_alone_does_not_sign_in(self):
        status, data, headers = self.request("login", {"name": "operator", "password": "a-long-password"})
        self.assertEqual((status, data["step"]), (200, "code"))
        self.assertNotIn("secret", data)
        self.assertNotIn("Set-Cookie", headers)
        # A code that was already used does not work again.
        status, data, _ = self.request("login", {"ticket": data["ticket"], "code": self.used_code})
        self.assertEqual((status, data["error"]), (400, "bad_code"))

    def test_recovery_code_works_once(self):
        for expected in (200, 400):
            ticket = self.request("login", {"name": "operator", "password": "a-long-password"})[1]["ticket"]
            self.assertEqual(self.request("login", {"ticket": ticket, "code": self.recovery[0]})[0], expected)

    def test_guessing_is_stopped(self):
        sessions = type(self.server.sessions)(self.users)
        codes = []
        for _ in range(7):
            try:
                sessions.password_step("10.0.0.9", "operator", "wrong")
            except store.Refused as error:
                codes.append(error.code)
        self.assertEqual(codes, ["bad_login"] * 5 + ["wait"] * 2)

    def test_other_web_sites_cannot_send_commands(self):
        for headers, status in (([("Origin", "https://evil.example")], 403), ([("Content-Type", "text/plain")], 415)):
            self.assertEqual(self.request("cut", {}, headers, signed_in=True)[0], status)

    def test_paths_cannot_escape(self):
        (self.folder / "recordings" / "notes.txt").write_text("x")
        for path in ("recordings/..%2fstate.json", "recordings/../users.json", "recordings/notes.txt",
                     "../store.py", "%2e%2e/store.py", "app.js/../../store.py"):
            self.assertEqual(self.request(path, signed_in=True)[0], 404, path)
        for name in ("../state.json", "notes.txt", "", None, ["x"]):
            self.command("recording-remove", {"name": name}, "not_found")

    def test_bad_input_is_refused(self):
        camera = {"name": "x", "kind": "rtsp"}
        for url in ("", "file:///etc/passwd", "concat:/etc/passwd", "rtsp://", "http://10.0.0.1/x",
                    "rtsp://a b/", "rtsp://h:99999/", "-i", None, 5):
            self.command("source-save", {**camera, "url": url}, "bad_camera_url")
        for name in ("", "   ", "x" * 81, None, "a\x00b"):
            self.command("source-save", {"name": name, "kind": "test"}, "bad_name")
        self.command("source-save", {"name": "x", "kind": "file", "url": "/etc/passwd"}, "bad_request")
        self.command("preview", {"id": "s999"}, "not_found")
        self.command("preview", {"id": {"a": 1}}, "not_found")
        self.command("transition", {"kind": "mix", "duration": -1}, "bad_duration")
        self.command("rotation", {"on": True, "seconds": float("nan")}, "bad_rotation")
        self.command("video", {"height": 99, "fps": 30, "encoder": "libx264"}, "bad_request")
        self.command("destination-save", {"name": "x", "platform": "custom", "server": "http://x", "key": "abcd"}, "bad_server")
        self.command("destination-save", {"name": "x", "platform": "youtube", "key": "a b c d"}, "bad_key")
        self.command("scene-save", {"name": "x", "kind": "pip", "sources": self.ids()[:1]}, "pip_needs_two")
        for body in (b"[]", b"{", b"[" * 60000):
            self.assertEqual(self.request("cut", body, signed_in=True)[0], 400)

    def test_secrets_are_not_shown_and_files_are_private(self):
        self.command("source-save", {"name": "Hidden", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/x",
                                     "user": "admin", "password": "camera-secret"})
        self.command("destination-save", {"name": "Hidden", "platform": "youtube", "key": "stream-secret"})
        shown = json.dumps(self.studio.snapshot())
        source = next(s for s in self.studio.state["sources"] if s["name"] == "Hidden")
        destination = next(d for d in self.channel.state["destinations"] if d["name"] == "Hidden")
        self.assertIn("camera-secret", source["url"])
        for secret in ("camera-secret", "stream-secret"):
            self.assertNotIn(secret, shown)
        for name in ("state.json", "users.json"):
            self.assertEqual((self.folder / name).stat().st_mode & 0o077, 0)
        # Editing keeps the password for the same device, never for another address.
        edit = {"id": source["id"], "name": "Hidden", "kind": "rtsp", "user": "admin", "password": ""}
        self.command("source-save", {**edit, "url": "rtsp://127.0.0.1:9/y"})
        self.assertIn("camera-secret", source["url"])
        self.command("source-save", {**edit, "url": "rtsp://127.0.0.2:9/y"})
        self.assertNotIn("camera-secret", source["url"])
        self.command("destination-save", {"id": destination["id"], "name": "Hidden", "platform": "custom",
                                          "server": "rtmp://127.0.0.1/x", "key": ""}, "bad_key")
        self.command("source-remove", {"id": source["id"]})
        self.command("destination-remove", {"id": destination["id"]})

    def test_new_password_ends_open_sessions(self):
        sessions = type(self.server.sessions)(self.users)
        self.users.set("second", "a-long-password")
        self.addCleanup(self.users.remove, "second")
        for change in (lambda: self.users.set("second", "another-password"), lambda: self.users.remove("second")):
            sessions.tokens["t"] = ("second", self.users.access("second")[0], time.monotonic() + 60)
            self.assertTrue(sessions.user("t"))
            change()
            self.assertFalse(sessions.user("t"))
        self.assertFalse(sessions.user(None))

    def as_role(self, role, name=None, channels=None):
        """A signed-in session of a new user with this role."""
        name = name or f"a-{role}"
        self.users.set(name, "a-long-password", role=role, new=True, channels=channels)
        self.addCleanup(self.users.remove, name)
        token = f"token-{name[2:]}"
        self.server.sessions.tokens[token] = (name, self.users.access(name)[0], time.monotonic() + 600)
        return [("Cookie", f"session={token}")]

    def test_each_role_gets_only_its_own_commands(self):
        run = {"preview", "cut", "auto", "hide", "audio", "master", "transition", "rotation", "overlays", "slide", "delay",
               "logo", "background", "green", "green-image", "player", "file-set", "file-remove", "destination-start", "destination-stop", "record", "clip", "captions", "guest", "schedule-save", "schedule-remove"}
        viewer, operator = self.as_role("viewer"), self.as_role("operator")
        manage = {"user-save", "user-remove", "backup", "restore"}
        for name in set(self.studio.COMMANDS) | manage:
            self.assertEqual(self.request(name, {}, viewer)[0], 403, name)
            if name not in run:
                self.assertEqual(self.request(name, {}, operator)[0], 403, name)
        self.assertEqual(self.request("hide", {"on": False}, operator)[0], 200)
        for path, statuses in (("api/users", (403, 403, 200)), ("api/recordings", (403, 200, 200)),
                               ("recordings/program-20260101-000000.mp4", (403, 404, 404))):
            self.assertEqual((self.request(path, None, viewer)[0], self.request(path, None, operator)[0],
                              self.request(path, signed_in=True)[0]), statuses, path)

    def test_addresses_are_only_for_administrators(self):
        self.command("source-save", {"name": "Far", "kind": "rtsp", "url": "rtsp://127.0.0.7:9/x", "user": "camuser"})
        source = next(s for s in self.studio.state["sources"] if s["name"] == "Far")
        self.addCleanup(self.command, "source-remove", {"id": source["id"]})
        self.assertIn("127.0.0.7", json.dumps(self.studio.snapshot("admin")))
        for role in ("operator", "viewer"):
            shown = json.dumps(self.studio.snapshot(role))
            self.assertNotIn("127.0.0.7", shown)
            self.assertNotIn("camuser", shown)

    def test_managing_users(self):
        save = lambda expect=None, **body: self.command("user-save", body, expect)
        save(name="dana", password="a-long-password", role="viewer", new=True)
        self.addCleanup(self.users.remove, "dana")
        save("user_exists", name="Dana", password="a-long-password", role="viewer", new=True)
        save("short_password", name="dana", password="short")
        save("bad_request", name="dana", role="root")
        save("not_found", name="nobody", role="viewer")
        save("bad_user", name="../x", password="a-long-password", role="viewer", new=True)
        self.users.enroll("dana", self.secret, store.totp(self.secret, int(time.time()) // 30))
        before = self.users.access("dana")[0]
        save(name="dana", role="operator")
        self.assertEqual(self.users.access("dana"), (before, "operator", None))
        save("reset_needs_password", name="dana", reset=True)
        self.assertTrue(self.users.enrolled("dana"))
        save(name="dana", password="another-password", reset=True)
        self.assertFalse(self.users.enrolled("dana"))
        self.assertEqual(self.users.access("dana")[1], "operator")
        listed = self.request("api/users", signed_in=True)[1]["users"]
        self.assertIn({"name": "dana", "role": "operator", "channels": None, "enrolled": False}, listed)
        self.assertNotIn(self.users.access("dana")[0], json.dumps(listed))
        # The only administrator can be neither removed nor demoted.
        self.command("user-remove", {"name": "operator"}, "last_admin")
        save("last_admin", name="operator", role="viewer")
        self.command("user-remove", {"name": "dana"})
        self.command("user-remove", {"name": "dana"}, "not_found")

    def report(self, query=""):
        return self.request(f"api/activity?{query}", signed_in=True)[1]["entries"]

    def test_every_action_is_reported(self):
        operator = self.as_role("operator")
        self.command("source-save", {"name": "Gate", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/a",
                                     "user": "cam", "password": "gate-secret"})
        gate = next(s for s in self.studio.state["sources"] if s["name"] == "Gate")
        self.command("source-save", {"id": gate["id"], "name": "Back gate", "kind": "rtsp",
                                     "url": "rtsp://127.0.0.1:9/a", "user": "cam", "password": "other-secret"})
        self.command("source-remove", {"id": gate["id"]})
        newest = self.report("group=cameras&words=gate")
        actions = [entry["action"] for entry in newest if entry["user"] == "operator"]
        self.assertEqual(actions[:3], ["source-remove", "source-changed", "source-added"])
        changed = next(entry for entry in newest if entry["action"] == "source-changed")
        self.assertEqual((changed["target"], changed["address"]), ("Gate", "127.0.0.1"))
        self.assertEqual(changed["changes"], [["name", "Gate", "Back gate"], ["password", None, None]])
        self.assertAlmostEqual(changed["time"], time.time(), delta=20)
        # Who did it, a slider as one line, and an attempt without permission.
        for on in (True, True, False):
            self.assertEqual(self.request("hide", {"on": on}, operator)[0], 200)
        start = self.channel.state["master"]["volume"]
        for volume in (-3, -7, -11):
            self.assertEqual(self.request("master", {"volume": volume}, operator)[0], 200)
        self.assertEqual(self.request("source-remove", {"id": gate["id"]}, operator)[0], 403)
        mine = [(e["action"], e["changes"]) for e in self.report("user=a-operator&limit=4")]
        self.assertEqual(mine, [("denied", []), ("master", [["volume", start, -11]]), ("show", []), ("hide", [])])
        self.command("master", {"volume": start})
        raw = (self.folder / "activity.jsonl").read_text()
        for secret in ("gate-secret", "other-secret", "a-long-password"):
            self.assertNotIn(secret, raw)
        self.assertEqual((self.folder / "activity.jsonl").stat().st_mode & 0o077, 0)

    def test_private_areas_are_hidden_everywhere(self):
        self.command("source-save", {"name": "רחוב", "kind": "test"})
        source = self.studio.state["sources"][-1]["id"]
        self.addCleanup(lambda: self.command("source-remove", {"id": source}))
        self.assertTrue(wait_for(lambda: self.studio.workers[source].current() is not None))
        for bad in ({"areas": [[0, 0, 2, 1]]}, {"areas": [[0.5, 0, 0.6, 1]]}, {"areas": [[0, 0, 1]]}, {"areas": "all"},
                    {"areas": [[0, 0, 1, 1]], "style": "none"}, {"areas": [[True, 0, 1, 1]]}):
            self.command("source-private", {"id": source, "style": "cover", **bad}, "bad_request")
        self.command("source-private", {"id": source, "style": "cover", "areas": [[0, 0, 1, 1]] * 13}, "too_many")
        self.command("source-private", {"id": source, "areas": [[0.25, 0.25, 0.5, 0.5]], "style": "cover"})
        time.sleep(0.5)
        for frame in (self.studio.workers[source].current(), self.studio.draw_scene(source, 1280, 720)):
            luma = picture.planes(frame)[0]
            self.assertEqual(set(np.unique(luma[180:540, 320:960])), {24})
            self.assertGreater(luma[:170].std(), 20)
        # A new address or name keeps them, and so does a restart.
        self.command("source-save", {"id": source, "name": "רחוב ראשי", "kind": "http", "url": "http://127.0.0.1:9/a"})
        self.assertEqual(self.studio.workers[source].private["areas"], [[0.25, 0.25, 0.5, 0.5]])
        self.assertIn("25% 25% 50%×50%", json.dumps(self.report(), ensure_ascii=False))
        for role in ("viewer", "operator"):
            self.assertIsNone(self.studio.snapshot(role)["sources"][-1]["private"])
        self.command("source-private", {"id": source, "areas": [], "style": "blur"})
        self.assertIsNone(self.studio.workers[source].private)

    def test_a_lost_camera_shows_the_slide_to_viewers_only(self):
        self.command("source-save", {"name": "רחוקה", "kind": "http", "url": "http://127.0.0.1:9/a"})
        source = self.studio.state["sources"][-1]["id"]
        self.addCleanup(lambda: self.command("source-remove", {"id": source}))
        channel = self.studio.channels[self.studio.state["channels"][0]["id"]]
        expected = picture.slide(channel.backdrop, "حالًا نعود")
        self.command("slide", {"on": True, "text": "حالًا نعود"})
        self.assertTrue(np.array_equal(channel._program(source, 1280, 720), expected))
        self.assertFalse(np.array_equal(channel.scene(source, 1280, 720), expected))
        self.command("slide", {"on": False, "text": ""})
        self.assertFalse(np.array_equal(channel._program(source, 1280, 720), expected))
        self.command("slide", {"on": True, "text": "x" * 81}, "long_text")
        self.command("slide", {"on": True, "text": "מיד חוזרים"})

    def test_delay_settings(self):
        self.command("delay", {"seconds": 20})
        channel = self.studio.channels[self.studio.state["channels"][0]["id"]]
        self.assertEqual((channel.encoder.delay.seconds, self.studio.snapshot()["delay"]["seconds"]), (20, 20))
        self.command("delay", {"seconds": 7}, "bad_request")
        with mock.patch.object(delay, "memory", return_value=10 ** 15):
            self.command("delay", {"seconds": 30}, "delay_memory")
        self.command("delay", {"seconds": 0})

    def test_alerts_settings(self):
        with mock.patch.object(self.studio.alerts, "_send", return_value=None) as send:
            self.command("alerts-phone", {}, "alerts_off")
            self.command("alerts", {"on": True, "language": "en"})
            first = self.command("alerts-phone")
            self.assertRegex(first["address"], r"^geeknet(-[0-9a-z]{4}){4}$")
            self.assertTrue(first["qr"].startswith("data:image/png"))
            self.command("alerts-test")
            self.assertTrue(wait_for(lambda: any(call.args[0].get("title") == "Test alert" for call in send.call_args_list)))
            self.assertTrue(wait_for(lambda: any(call.args[0].get("sequence_id") == "alive" for call in send.call_args_list)))
            self.command("alerts", {"seconds": 7}, "bad_request")
            self.command("alerts", {"new_address": True})
            self.assertNotEqual(self.command("alerts-phone")["address"], first["address"])
            self.assertTrue(wait_for(lambda: any(call.args[0] == {"cancel": first["address"]} for call in send.call_args_list)))
            self.command("alerts", {"on": False})
        self.assertNotIn(first["address"], (self.folder / "activity.jsonl").read_text())
        self.assertNotIn(first["address"], json.dumps(self.studio.snapshot()))
        self.assertIsNone(self.studio.snapshot("operator")["alerts"])

    def test_every_command_can_be_reported(self):
        for name in self.studio.COMMANDS:
            for request in ({}, {"id": "nothing"}, {"id": [1]}):
                target, values = self.studio._view(None if name in self.studio.SHARED_COMMANDS else self.channel, name, request)
                self.assertIsInstance(target, str)
                self.assertIsInstance(values, dict)

    def test_sign_in_is_reported_without_what_was_typed(self):
        self.request("login", {"name": "my-secret-password", "password": "x"})
        self.request("login", {"name": "operator", "password": "wrong"})
        failed = [entry["target"] for entry in self.report("group=people") if entry["action"] == "sign-in-failed"]
        self.assertEqual(failed[:2], ["operator", ""])
        self.assertNotIn("my-secret-password", (self.folder / "activity.jsonl").read_text())

    def test_reports_are_only_for_administrators_and_come_in_pages(self):
        for role in ("viewer", "operator"):
            self.assertEqual(self.request("api/activity", None, self.as_role(role))[0], 403)
        self.assertEqual(self.request("api/activity")[0], 401)
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        log = activity.Activity(folder)
        for number in range(5):
            log.add("dana", "cut", str(number))
        with log.path.open("a") as handle:
            handle.write('{"half a li')
        first, more = log.read(limit=3)
        self.assertEqual(([entry["target"] for entry in first], more), (["4", "3", "2"], True))
        rest, more = log.read(before=first[-1]["time"], limit=3)
        self.assertEqual(([entry["target"] for entry in rest], more), (["1", "0"], False))
        for query in ("before=x", "group=x", "limit=x"):
            self.assertEqual(self.request(f"api/activity?{query}", signed_in=True)[0], 400)

    def test_old_reports_are_dropped_in_the_end(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        log, before = activity.Activity(folder), activity.MAX_BYTES
        activity.MAX_BYTES = 1000
        try:
            for number in range(100):
                log.add("dana", "cut", str(number))
        finally:
            activity.MAX_BYTES = before
        self.assertLess(sum(path.stat().st_size for path in folder.iterdir()), 2500)
        self.assertEqual(log.read()[0][0]["target"], "99")

    def test_changing_your_own_password(self):
        mine = self.as_role("viewer")
        self.server.sessions.tokens["other"] = self.server.sessions.tokens["token-viewer"]
        status, data, _ = self.request("password", {"current": "wrong", "new": "my-new-password"}, mine)
        self.assertEqual((status, data["error"]), (400, "bad_current"))
        self.assertEqual(self.request("password", {"current": "a-long-password", "new": "x"}, mine)[1]["error"], "short_password")
        self.assertEqual(self.request("password", {"current": "a-long-password", "new": "my-new-password"}, mine)[0], 200)
        self.assertTrue(self.users.verify("a-viewer", "my-new-password"))
        self.assertEqual(self.server.sessions.user("token-viewer"), ("a-viewer", "viewer", None))
        self.assertIsNone(self.server.sessions.user("other"))

    def test_what_is_new_covers_this_version(self):
        words = (Path(store.__file__).parent / "web" / "words.js").read_text()
        self.assertIn(f'version: "{VERSION}"', words)

    def test_one_computer_cannot_take_every_connection(self):
        held = [socket.create_connection(self.server.server_address) for _ in range(60)]
        try:
            # Not exactly 40: one that an earlier test left behind may end just now.
            self.assertTrue(wait_for(lambda: self.server.connections["127.0.0.1"] >= 35, 5))
            time.sleep(0.3)
            self.assertLessEqual(self.server.connections["127.0.0.1"], 40)
        finally:
            for connection in held:
                connection.close()
        self.assertTrue(wait_for(lambda: self.request("cut", {})[0] == 401
                                 if self.server.connections["127.0.0.1"] < 40 else False, 5))

    def test_damaged_settings_do_not_stop_the_studio(self):
        for content in ('{"sour', "", "[]", '{"sources": 5}', '{"sources": [{}]}'):
            folder = Path(tempfile.mkdtemp())
            self.addCleanup(shutil.rmtree, folder)
            (folder / "state.json").write_text(content)
            found = store.Store(folder)
            self.assertTrue(found.damaged, content)
            self.assertEqual(found.state["sources"], [])
            self.assertEqual(next(folder.glob("state.damaged-*")).read_text(), content)

    # ------------------------------------------------------------ channels

    def add_channel(self, name):
        self.command("channel-save", {"name": name})
        channel = list(self.studio.channels.values())[-1]
        channel.viewers += 1

        def remove():
            if channel.id in self.studio.channels:
                self.command("channel-remove", {"id": channel.id})
        self.addCleanup(remove)
        return channel

    def test_each_channel_is_produced_by_itself(self):
        first, second = self.ids()
        news = self.add_channel("חדשות")
        self.command("preview", {"id": first})
        self.command("cut")
        self.command("preview", {"id": second, "channel": news.id})
        self.command("cut", {"channel": news.id})
        self.command("hide", {"on": True, "channel": news.id})
        self.command("audio", {"id": first, "mode": "on", "channel": news.id})
        self.command("destination-save", {"name": "News", "platform": "youtube", "key": "news-key", "channel": news.id})
        self.assertEqual((self.channel.state["program"], news.state["program"]), (first, second))
        self.assertFalse(self.channel.state["hidden"])
        self.assertEqual(self.channel.audio(first)["mode"], "off")
        shown = self.studio.snapshot("admin", None, news.id)
        self.assertEqual((shown["channel"], shown["program"], shown["hidden"]), (news.id, second, True))
        self.assertEqual([item["name"] for item in shown["destinations"]], ["News"])
        self.assertNotIn("News", json.dumps(self.studio.snapshot()["destinations"]))
        self.assertTrue(wait_for(lambda: news.frame is not None and set(np.unique(news.frame)) == {16, 128}))
        self.assertGreater(self.channel.frame.std(), 10)
        # One key on two channels, one name twice, and a camera that another channel shows.
        self.command("destination-save", {"name": "x", "platform": "youtube", "key": "news-key"}, "key_in_use")
        self.command("channel-save", {"name": "חדשות"}, "channel_exists")
        self.command("source-remove", {"id": second}, "on_program")
        self.command("cut", {"channel": "p999"}, "no_channel")

    def test_two_channels_record_at_the_same_time(self):
        """Different pictures and sound out of the same cameras, each in its own file."""
        first, second = self.ids()
        news = self.add_channel("Two")
        for channel, source, sound_on in ((self.channel, first, "off"), (news, second, "on")):
            self.command("preview", {"id": source, "channel": channel.id})
            self.command("cut", {"channel": channel.id})
            self.command("audio", {"id": source, "mode": sound_on, "channel": channel.id})
            self.command("record", {"on": True, "channel": channel.id})
        self.command("channel-remove", {"id": news.id}, "stop_first")
        self.assertTrue(wait_for(lambda: self.channel.recorder.live_since and news.recorder.live_since))
        time.sleep(3)
        for channel in (self.channel, news):
            self.command("record", {"on": False, "channel": channel.id})
        time.sleep(2)
        loudness = {}
        for channel in (self.channel, news):
            files = self.request(f"api/recordings?channel={channel.id}", signed_in=True)[1]["recordings"]
            self.assertEqual(len(files), 1)
            self.assertTrue(files[0]["name"].startswith(f"{channel.id}-"))
            path = self.folder / "recordings" / files[0]["name"]
            samples = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-f", "s16le", "-"],
                                     stdout=subprocess.PIPE, check=True).stdout
            loudness[channel.id] = int(np.abs(np.frombuffer(samples, np.int16).astype(int)).max())
            self.assertGreater(float(probe(path)["format"]["duration"]), 2)
        self.assertEqual(loudness["program"], 0)
        self.assertGreater(loudness[news.id], 500)
        # After the channel is deleted only an administrator still finds its recordings.
        theirs = files[0]["name"]
        operator = self.as_role("operator", "a-one", ["program"])
        self.command("channel-remove", {"id": news.id})
        self.assertIn(theirs, [item["name"] for item in self.request("api/recordings", signed_in=True)[1]["recordings"]])
        self.assertNotIn(theirs, json.dumps(self.request("api/recordings", None, operator)[1]))
        self.assertEqual(self.request(f"recordings/{theirs}", None, operator)[0], 404)
        for path in (self.folder / "recordings").glob("*.mp4"):
            self.command("recording-remove", {"name": path.name})

    def test_a_user_reaches_only_the_channels_they_were_given(self):
        news = self.add_channel("Newsroom")
        self.command("destination-save", {"name": "Secret plan", "platform": "youtube", "key": "plan-key", "channel": news.id})
        reporter = self.as_role("operator", "a-reporter", [news.id])
        producer = self.as_role("operator", "a-producer", ["program"])
        self.assertEqual(self.request("hide", {"on": True, "channel": "program"}, reporter)[0], 403)
        self.assertEqual(self.request("hide", {"on": True, "channel": news.id}, producer)[0], 403)
        self.assertEqual(self.request("hide", {"on": True}, reporter)[0], 200)       # their only channel
        self.assertEqual((self.channel.state["hidden"], news.state["hidden"]), (False, True))
        shown = json.dumps(self.studio.snapshot("operator", ["program"], news.id))
        for private in ("Newsroom", "Secret plan"):
            self.assertNotIn(private, shown)
        # Asking to watch another channel gives their own.
        request = urllib.request.Request(f"{self.base}/api/stream?channel={news.id}", headers=dict(producer))
        with urllib.request.urlopen(request, timeout=10) as response:
            name = response.read(response.read(1)[0]).decode()
            state = json.loads(response.read(struct.unpack(">I", response.read(4))[0]))
            self.assertEqual((name, state["channel"]), ("state", "program"))
        # Nothing at all once their channel is gone.
        self.command("channel-remove", {"id": news.id})
        self.assertEqual(self.request("cut", {}, reporter)[1]["error"], "no_channel")
        self.assertEqual(self.request("api/listen", None, reporter)[0], 404)
        empty = self.studio.snapshot("operator", [news.id])
        self.assertEqual((empty["channel"], empty["sources"], empty["events"]), (None, [], []))
        self.command("channel-remove", {"id": "program"}, "last_channel")

    def test_choosing_channels_for_a_user(self):
        news = self.add_channel("Radio")
        save = lambda expect=None, **body: self.command("user-save", {"name": "noa", **body}, expect)
        save(password="a-long-password", role="operator", new=True, channels=[news.id])
        self.addCleanup(self.users.remove, "noa")
        self.assertEqual(self.users.access("noa")[1:], ("operator", [news.id]))
        save("choose_channel", role="operator", channels=[])
        for wrong in (["p999"], "program", [["program"]]):
            save("bad_request", role="operator", channels=wrong)
        save(password="another-password", reset=True)
        self.assertEqual(self.users.access("noa")[2], [news.id])        # a reset gives nothing away
        save(role="operator", channels=None)
        added, changed = [next(e for e in self.report("words=noa") if e["action"] == action)
                          for action in ("user-added", "user-changed")]
        self.assertIn(["channels", None, "Radio"], added["changes"])
        self.assertEqual(changed["changes"], [["channels", "Radio", "*"]])
        self.command("hide", {"on": True, "channel": news.id})
        self.assertEqual(self.report("words=radio")[0]["channel"], "Radio")

    def test_logos(self):
        def png(size=(200, 100), color=(255, 0, 0, 255), kind="PNG"):
            output = io.BytesIO()
            Image.new("RGBA", size, color).convert("RGBA" if kind == "PNG" else "RGB").save(output, kind)
            return base64.b64encode(output.getvalue()).decode()
        red = lambda: (self.channel.frame[720 + 180:] > 200).sum()        # the V plane
        self.command("logo", {"on": True}, "not_found")
        for wrong in ("", "x", 5, png(kind="GIF"), png((3000, 10)), base64.b64encode(b"<svg/>").decode()):
            self.command("logo", {"image": wrong}, "bad_image")
        self.command("preview", {"id": self.ids()[0]})
        self.command("cut")
        time.sleep(0.3)
        before = red()
        self.command("logo", {"image": png()})
        self.assertTrue(wait_for(lambda: red() > before + 500, 3))
        self.assertEqual(self.request("api/logo", signed_in=True)[1][:4], b"\x89PNG")
        self.assertEqual((self.channel.image_path("logo")).stat().st_mode & 0o077, 0)
        self.command("logo", {"on": False})
        self.assertTrue(wait_for(lambda: red() < before + 500, 3))
        # GeekNet's own is there either way: a white plate at the top left.
        self.assertGreater(self.channel.frame[33:37, 60:200].min(), 225)
        self.command("logo", {"image": None})
        self.assertEqual(self.request("api/logo", signed_in=True)[0], 404)
        self.assertEqual(self.request("logo", {"image": "A" * 100_000})[0], 401)
        self.assertEqual(self.request("cut", {"x": "A" * 100_000}, signed_in=True)[0], 413)

    def test_running_text(self):
        black = lambda: picture.blank(1280, 720)
        for words in ("Breaking news", "חדשות היום"):
            frames = []
            for moved in (0, 200, 204, 10_000):
                frame = black()
                picture.draw_ticker(frame, words, moved)
                frames.append(frame)
            bar = 720 - picture.ticker_height(720)
            self.assertEqual(set(np.unique(frames[0][:bar])), {16})             # nothing above the bar
            self.assertGreater(frames[1][bar:720].max(), 200)
            self.assertLess(frames[0][bar:720].max(), 100)                      # it starts off the screen
            # Hebrew comes in from the left, English from the right.
            columns = np.flatnonzero((frames[1][bar:720] > 200).any(0))
            self.assertTrue(columns.max() < 220 if words[0] > "z" else columns.min() > 1060)
        self.command("overlays", {"ticker": {"on": True, "text": "שורה  אחת\nועוד אחת", "speed": 3}})
        self.assertEqual(self.channel.state["overlays"]["ticker"]["text"], "שורה אחת ועוד אחת")
        self.assertTrue(self.channel.state["overlays"]["clock"])        # the rest stays
        self.assertFalse(self.channel.state["overlays"]["names"])       # until someone turns them on
        time.sleep(1)
        self.assertGreater(self.channel.frame[680:720].max(), 200)
        self.command("overlays", {"ticker": {"on": True, "text": "x" * 1001, "speed": 1}}, "long_text")
        self.command("overlays", {"ticker": {"on": True, "text": "x", "speed": 9}}, "bad_request")
        self.command("overlays", {"ticker": {"on": False, "text": "", "speed": 2}})

    def upload(self, name, data, headers=(), channel="program"):
        cookie = [] if any(key == "Cookie" for key, _ in headers) else [("Cookie", self.cookie)]
        return self.request(f"upload?channel={channel}&name={name}", data,
                            [("Content-Type", "application/octet-stream"), ("Origin", self.base), *cookie, *headers])[:2]

    def clip(self, color, seconds=2):
        path = self.folder / f"{color}.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color={color}:s=320x180:r=30:d={seconds}",
                        "-f", "lavfi", "-i", f"sine=500:d={seconds}", "-pix_fmt", "yuv420p", str(path)], check=True)
        self.addCleanup(path.unlink)
        return path.read_bytes()

    def test_broadcasting_from_files(self):
        news = self.add_channel("Films")
        run = lambda name, **body: self.command(name, {"channel": news.id, **body})
        for color in ("white", "gray", "black"):
            self.assertEqual(self.upload(f"{color}.mp4", self.clip(color), channel=news.id), (200, {}))
        white, gray, black = [item["id"] for item in news.state["library"]]
        self.assertEqual(self.channel.state["library"], [])         # other channels do not see them
        run("file-set", id=black, listed=False)
        run("file-set", id=gray, up=True)                           # the order is now gray, white
        run("player", loop=False)
        first, second = self.ids()
        run("preview", id=first)
        run("cut")
        run("preview", id="player")
        run("overlays", clock=False)
        run("cut")                                                  # going on air starts the list
        middle = lambda: int(news.frame[300:400, 600:700].mean()) if news.frame is not None else -1
        gray_now = lambda: 110 < middle() < 145 and news.frame[300:400, 600:700].std() < 3
        self.assertTrue(wait_for(gray_now, 5))
        seen = []
        self.assertTrue(wait_for(lambda: seen.append(middle()) or middle() > 225, 5))
        self.assertNotIn(16, seen)                                  # no black between two files
        self.assertEqual(news.audio("player")["mode"], "follow")
        self.assertTrue(wait_for(lambda: news.state["program"] == first, 5))        # the list ended
        self.assertEqual((news.state["player"]["on"], news.state["preview"]), (False, "player"))
        run("player", on=True, file=black)
        self.command("file-remove", {"channel": news.id, "id": black}, "file_playing")
        run("player", on=False)
        run("file-remove", id=black)
        self.assertFalse((self.folder / "library" / black).exists())
        self.command("channel-remove", {"id": news.id})
        self.assertEqual(list((self.folder / "library").iterdir()), [])

    def test_broadcasting_like_a_radio(self):
        """A song with a cover picture, over a background, with its waves moving."""
        path, cover = self.folder / "song.mp3", self.folder / "cover.png"
        Image.new("RGB", (64, 64), "blue").save(cover)
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=400:d=5,volume=4", "-i", str(cover), "-map", "0:a", "-map", "1:v",
                        "-c:v", "copy", "-disposition:v", "attached_pic", str(path)], check=True)
        self.addCleanup(path.unlink)
        self.addCleanup(cover.unlink)
        radio = self.add_channel("Radio one")
        self.assertEqual(self.upload("song.mp3", path.read_bytes(), channel=radio.id), (200, {}))
        self.assertEqual((radio.state["library"][0]["audio"], radio.state["library"][0]["seconds"]), (True, 5))
        output = io.BytesIO()
        Image.new("RGB", (400, 400), (0, 200, 0)).save(output, "JPEG")
        self.command("background", {"channel": radio.id, "image": base64.b64encode(output.getvalue()).decode()})
        self.command("preview", {"channel": radio.id, "id": "player"})
        self.command("cut", {"channel": radio.id})
        green = lambda: radio.frame is not None and abs(int(radio.frame[200, 640]) - 139) < 8
        self.assertTrue(wait_for(green, 3))
        waves = lambda: radio.frame[410:530].copy()
        self.assertTrue(wait_for(lambda: waves().max() > 220, 5))
        first = waves()
        self.assertTrue(wait_for(lambda: (waves() != first).any(), 2))
        self.assertTrue(wait_for(lambda: radio.mixer.take_levels().get("program", -60) > -30, 5))
        self.command("player", {"channel": radio.id, "on": False})
        self.assertTrue(green())
        self.command("background", {"channel": radio.id, "image": None})

    def test_green_screen_keeps_the_people(self):
        def flat(*color):
            return picture.backdrop(Image.new("RGB", (640, 360), color), 640, 360).copy()
        behind = flat(200, 30, 30)
        # The screen in good light, in shadow and washed out, then skin, white, black and a blue shirt.
        for color, stays in (((0, 177, 64), False), ((0, 90, 32), False), ((80, 200, 110), False), ((224, 172, 105), True),
                             ((90, 56, 37), True), ((250, 250, 250), True), ((5, 5, 5), True), ((30, 60, 160), True)):
            front = flat(*color)
            result = picture.replace_screen(front, behind, "green", 50)
            expected = front if stays else behind
            for plane, wanted in zip(picture.planes(result), picture.planes(expected)):
                self.assertLess(abs(plane.astype(int) - wanted).max(), 14, color)

    def test_a_video_behind_the_guests(self):
        first, second = self.ids()
        show = self.add_channel("Talk show")
        run = lambda name, expect=None, **body: self.command(name, {"channel": show.id, **body}, expect)
        for color in ("lime", "white"):
            self.assertEqual(self.upload(f"{color}.mp4", self.clip(color), channel=show.id), (200, {}))
        web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(
            type("Quiet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *_: None}), directory=str(self.folder / "library")))
        threading.Thread(target=web.serve_forever, daemon=True).start()
        self.addCleanup(web.shutdown)
        green, white = [item["id"] for item in show.state["library"]]
        self.command("source-save", {"name": "Guest", "kind": "http", "url": f"http://127.0.0.1:{web.server_address[1]}/{green}"})
        guest = self.studio.state["sources"][-1]["id"]
        self.assertTrue(wait_for(lambda: self.studio.workers[guest].current() is not None))
        run("preview", id=guest)
        run("cut")
        run("overlays", names=False)
        middle = lambda: tuple(int(value) for value in (show.frame[360, 640], show.frame[720 + 90, 320], show.frame[720 + 270, 320])) \
            if show.frame is not None else (0, 0, 0)
        run("green", sources=[guest], behind=white, strength=60)
        self.assertTrue(wait_for(lambda: middle()[0] > 225 and abs(middle()[1] - 128) < 6, 6))
        self.assertEqual(self.channel.state["green"]["sources"], [])        # only on this channel
        run("file-remove", "file_behind", id=white)
        output = io.BytesIO()
        Image.new("RGB", (320, 180), (0, 0, 0)).save(output, "PNG")
        run("green-image", image=base64.b64encode(output.getvalue()).decode())
        self.assertTrue(wait_for(lambda: middle()[0] < 25, 4))
        run("green", behind=second)
        run("green", "not_found", behind="s999")
        run("green", "bad_request", sources=["s999"])
        run("green", "bad_request", color="red")
        self.command("preview", {"channel": show.id, "id": first})
        self.command("cut", {"channel": show.id})
        self.command("source-remove", {"id": guest})
        self.assertEqual(show.state["green"]["sources"], [])

    def test_only_real_videos_are_kept(self):
        secret = self.folder / "users.json"
        playlist = f"#EXTM3U\n#EXT-X-TARGETDURATION:9\n#EXTINF:9,\nfile://{secret}\n#EXT-X-ENDLIST\n".encode()
        for data in (b"x", b"\0" * 5000, playlist, f"ffconcat version 1.0\nfile '{secret}'\n".encode()):
            self.assertEqual(self.upload("a.mp4", data), (400, {"error": "bad_video"}))
        video = self.clip("red", 1)
        self.assertEqual(self.upload("", video)[1], {"error": "bad_name"})
        self.assertEqual(self.upload("a", video, [("Origin", "https://evil.example")])[0], 403)
        self.assertEqual(self.upload("a", video, [("Cookie", "session=wrong")])[0], 401)
        self.assertEqual(self.upload("a", video, self.as_role("viewer"))[0], 403)
        other = self.add_channel("Other")
        self.assertEqual(self.upload("a", video, self.as_role("operator", "a-up", [other.id]))[0], 403)
        self.assertEqual(self.upload("a", video, channel="p999")[0], 403)
        self.assertEqual(self.request("upload?channel=program&name=a", video,
                                      [("Content-Type", "application/octet-stream"), ("Cookie", self.cookie)])[0], 415)
        self.assertEqual(list((self.folder / "library").iterdir()), [])
        self.command("player", {"on": True}, "nothing_to_play")
        self.command("preview", {"id": "player"}, "not_found")

    def test_broadcasting_a_recording(self):
        self.command("record", {"on": True})
        self.assertTrue(wait_for(lambda: self.channel.recorder.live_since))
        name = self.channel.recorder.path.name
        self.command("recording-play", {"name": name}, "stop_first")
        time.sleep(2)
        self.command("record", {"on": False})
        time.sleep(1.5)
        other = self.add_channel("Not mine")
        self.assertEqual(self.request("recording-play", {"name": name}, self.as_role("operator", "a-not", [other.id]))[0], 400)
        self.command("recording-play", {"name": name})
        item, = self.channel.state["library"]
        self.command("recording-remove", {"name": name})        # the library keeps its own
        self.assertGreater((self.folder / "library" / item["id"]).stat().st_size, 1000)
        self.assertGreaterEqual(item["seconds"], 1)
        self.command("player", {"on": True})
        self.assertTrue(wait_for(lambda: self.channel.player.current() is not None, 5))
        self.command("player", {"on": False})
        self.command("file-remove", {"id": item["id"]})

    def test_settings_from_before_channels(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        (folder / "state.json").write_text(json.dumps({
            "next_number": 4, "sources": [{"id": "s1", "number": 1, "name": "Gate", "kind": "test",
                                           "audio": {"mode": "on", "volume": -5}}], "scenes": [],
            "destinations": [{"id": "d2", "name": "YT", "platform": "youtube", "server": "", "key": "old-key", "on": False}],
            "program": "s1", "hidden": True, "master": {"volume": -3, "muted": False}}))
        found = store.Store(folder)
        self.assertFalse(found.damaged)
        channel, = found.state["channels"]
        self.assertEqual((channel["id"], channel["program"], channel["hidden"], channel["master"]["volume"]),
                         ("program", "s1", True, -3))
        self.assertEqual((channel["audio"], channel["destinations"][0]["key"]), ({"s1": {"mode": "on", "volume": -5}}, "old-key"))
        self.assertNotIn("program", found.state)

    # ------------------------------------------------------------ production

    def test_editing_a_source_does_not_freeze_the_program(self):
        self.command("source-save", {"name": "Before", "kind": "test"})
        source = self.studio.state["sources"][-1]
        worker = self.studio.workers[source["id"]]
        self.assertTrue(wait_for(lambda: worker.current() is not None))
        pauses, last, moment = [0], self.channel.frame, time.monotonic()
        done = threading.Event()

        def measure():
            nonlocal last, moment
            while not done.wait(0.002):
                if self.channel.frame is not last:
                    now = time.monotonic()
                    pauses.append(now - moment)
                    last, moment = self.channel.frame, now
        threading.Thread(target=measure, daemon=True).start()
        self.command("source-save", {"id": source["id"], "name": "After", "kind": "test"})
        self.assertIs(self.studio.workers[source["id"]], worker)        # a new name reconnects nothing
        self.command("source-save", {"id": source["id"], "name": "After", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/x"})
        self.command("source-remove", {"id": source["id"]})
        time.sleep(0.5)
        done.set()
        self.assertLess(max(pauses), 0.5)

    def test_switching(self):
        first, second = self.ids()
        self.command("preview", {"id": first})
        self.command("cut")
        self.command("preview", {"id": second})
        self.command("cut")
        state = self.studio.snapshot()
        self.assertEqual((state["program"], state["preview"]), (second, first))
        self.command("transition", {"kind": "wipe", "duration": 0.3})
        self.command("auto")
        self.command("auto", expect="busy")
        time.sleep(0.6)
        self.assertEqual(self.studio.snapshot()["program"], first)
        self.command("source-remove", {"id": first}, "on_program")
        for index in range(80):
            self.command("preview", {"id": (first, second)[index % 2]})
            self.command("cut")

    def test_scenes_and_hidden_picture(self):
        first, second = self.ids()
        for kind in ("grid", "pip"):
            self.command("scene-save", {"name": kind, "kind": kind, "sources": [first, second]})
            scene = self.studio.state["scenes"][-1]["id"]
            self.command("preview", {"id": scene})
            self.command("cut")
            time.sleep(0.2)
            self.assertGreater(self.channel.frame.std(), 10)
        self.command("hide", {"on": True})
        time.sleep(0.2)
        self.assertEqual(set(np.unique(self.channel.frame)), {16, 128})
        self.command("hide", {"on": False})
        self.command("preview", {"id": first})
        self.command("cut")

    def test_monitor_stream(self):
        request = urllib.request.Request(f"{self.base}/api/stream", headers={"Cookie": self.cookie})
        names = set()
        with urllib.request.urlopen(request, timeout=10) as response:
            end = time.monotonic() + 8
            while time.monotonic() < end and len(names) < 7:
                name = response.read(response.read(1)[0]).decode()
                body = response.read(struct.unpack(">I", response.read(4))[0])
                self.assertTrue(name in ("state", "levels") or body.startswith(b"\xff\xd8"))
                names.add(name)
        self.assertLessEqual({"state", "preview", "program", *self.ids()}, names)

    def test_sound_follows_the_picture(self):
        first, second = self.ids()
        self.command("preview", {"id": first})
        self.command("cut")
        self.command("audio", {"id": first, "mode": "follow", "volume": 0})
        level = lambda: self.channel.levels.get("program", 0)
        request = urllib.request.Request(f"{self.base}/api/stream", headers={"Cookie": self.cookie})
        with urllib.request.urlopen(request, timeout=10):       # levels are measured for viewers
            self.assertTrue(wait_for(lambda: level() > -40, 5))
            self.command("hide", {"on": True})
            self.assertTrue(wait_for(lambda: level() == sound.FLOOR_DB, 3))
            self.command("hide", {"on": False})
            self.assertTrue(wait_for(lambda: level() > -40, 3))
            self.command("preview", {"id": second})
            self.command("cut")
            self.assertTrue(wait_for(lambda: level() == sound.FLOOR_DB, 3))
        self.command("audio", {"id": first, "volume": -12})
        self.command("audio", {"id": first, "mode": "off"})
        self.assertEqual(self.channel.audio(first), {**store.DEFAULT_AUDIO, "volume": -12})
        self.command("audio", {"id": first, "mode": "loud", "volume": 0}, "bad_request")
        self.command("audio", {"id": first, "mode": "on", "volume": 99}, "bad_request")

    def test_sound_and_picture_stay_together(self):
        """A camera that flashes and beeps once a second, recorded by its own studio."""
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=white:s=640x360:r=30:d=14",
                        "-f", "lavfi", "-i", "sine=1000:r=48000:d=14",
                        "-vf", "drawbox=t=fill:color=black:enable='gt(mod(t,1),0.2)'",
                        "-af", "volume=0:enable='gt(mod(t,1),0.2)'", "-c:v", "libx264", "-g", "15",
                        "-pix_fmt", "yuv420p", "-c:a", "aac", str(folder / "flash.mkv")], check=True)
        web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(
            type("Quiet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *_: None}),
            directory=str(folder)))
        threading.Thread(target=web.serve_forever, daemon=True).start()
        self.addCleanup(web.shutdown)
        studio = Studio(folder / "data")
        self.addCleanup(studio.close)
        studio.start()
        studio.command("overlays", {"clock": False, "names": False,
                                    "lower": {"on": False, "title": "", "subtitle": ""}})
        studio.command("source-save", {"name": "Flash", "kind": "http",
                                       "url": f"http://127.0.0.1:{web.server_address[1]}/flash.mkv"})
        studio.command("audio", {"id": "s1", "mode": "on", "volume": 0})
        self.assertTrue(wait_for(lambda: studio.workers["s1"].current() is not None))
        studio.command("record", {"on": True})
        self.assertTrue(wait_for(lambda: studio.channels["program"].recorder.live_since))
        time.sleep(6)
        recorder = studio.channels["program"].recorder
        studio.command("record", {"on": False})
        recorder.thread.join(10)
        path = next((folder / "data" / "recordings").iterdir())
        decode = lambda *options: subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), *options, "-"],
                                                 stdout=subprocess.PIPE, check=True).stdout
        light = np.frombuffer(decode("-map", "0:v", "-vf", "fps=30:start_time=0,scale=2:2,format=gray", "-f", "rawvideo"),
                              np.uint8).reshape(-1, 4).mean(1) > 128
        loud = np.abs(np.frombuffer(decode("-map", "0:a", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar", "48000", "-f", "s16le"),
                                    np.int16).astype(int))
        loud = loud[:len(loud) // 480 * 480].reshape(-1, 480).max(1) > 500
        flashes = np.flatnonzero(np.diff(light.astype(int)) == 1) / 30
        beeps = np.flatnonzero(np.diff(loud.astype(int)) == 1) / 100
        self.assertGreaterEqual(len(flashes), 3)
        offsets = [min(beeps - flash, key=abs) for flash in flashes]
        print(f"\nsound is late by {np.round(offsets, 2)} s", file=sys.stderr)
        self.assertLess(max(map(abs, offsets)), 0.16)

    def test_stream_and_record_together(self):
        """A destination that drops and returns must not disturb the recording."""
        port, received = free_port(), self.folder / "received.flv"
        listen = ["ffmpeg", "-v", "error", "-y", "-listen", "1", "-i", f"rtmp://127.0.0.1:{port}/live/test-key", "-c", "copy"]
        receiver = subprocess.Popen([*listen, "-f", "null", "-"], stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.command("destination-save", {"name": "Local", "platform": "custom",
                                          "server": f"rtmp://127.0.0.1:{port}/live", "key": "test-key"})
        identifier = self.channel.state["destinations"][-1]["id"]
        status = lambda: next(d for d in self.studio.snapshot()["destinations"] if d["id"] == identifier)["status"]
        self.command("record", {"on": True})
        self.command("destination-start", {"id": identifier})
        self.command("video", {"height": 1080, "fps": 30, "encoder": "libx264"}, "stop_first")
        self.assertTrue(wait_for(lambda: status() == "live"))
        receiver.kill()
        receiver.wait()
        self.assertTrue(wait_for(lambda: status() == "retrying"))
        receiver = subprocess.Popen([*listen, str(received)], stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.assertTrue(wait_for(lambda: status() == "live"))
        time.sleep(3)
        self.command("destination-stop", {"id": identifier})
        self.command("record", {"on": False})
        receiver.wait(15)
        time.sleep(1)
        recordings = self.request("api/recordings", signed_in=True)[1]["recordings"]
        self.assertEqual(len(recordings), 1)
        for path in (received, self.folder / "recordings" / recordings[0]["name"]):
            streams = {stream["codec_type"]: stream for stream in probe(path)["streams"]}
            self.assertEqual((streams["video"]["codec_name"], streams["video"]["width"]), ("h264", 1280))
            self.assertEqual((streams["audio"]["codec_name"], streams["audio"]["channels"]), ("aac", 2))
            self.assertEqual(subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-f", "null", "-"],
                                            stderr=subprocess.PIPE, check=True).stderr, b"")
        self.assertGreater(float(probe(path)["format"]["duration"]), 6)
        status, data, headers = self.request(f"recordings/{path.name}", None, [("Range", "bytes=4-7")], True)
        self.assertEqual((status, data), (206, b"ftyp"))
        # Viewing is reported, once for all the pieces that a player asks for.
        self.request(f"recordings/{path.name}", None, [("Range", "bytes=0-7")], True)
        self.request(f"recordings/{path.name}?download", None, [("Range", "bytes=0-7")], True)
        self.assertEqual([entry["action"] for entry in self.studio.activity.read(group="broadcast", words=path.name)[0]],
                         ["recording-download", "recording-view"])
        self.command("recording-remove", {"name": path.name})
        self.assertFalse(path.exists())

    def test_the_order_of_the_cameras(self):
        before = [source["id"] for source in self.studio.state["sources"]]
        self.addCleanup(self.studio.state["sources"].sort, key=lambda source: before.index(source["id"]))
        for wrong in (0, len(before) + 1, 1.0, True, "1", None):
            self.command("source-move", {"id": before[0], "place": wrong}, "bad_request")
        self.command("source-move", {"id": "s999", "place": 1}, "not_found")
        self.command("source-move", {"id": before[-1], "place": 1})
        self.assertEqual([source["id"] for source in self.studio.snapshot()["sources"]], [before[-1], *before[:-1]])
        self.assertEqual(self.studio.activity.read()[0][0]["changes"], [["place", len(before), 1]])
        self.assertEqual(json.loads((self.folder / "state.json").read_text())["sources"][0]["id"], before[-1])

    def test_a_lost_camera_goes_on_air_only_after_a_question(self):
        self.command("source-save", {"name": "Lost", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/a"})
        lost, (one, two) = self.studio.state["sources"][-1]["id"], self.ids()
        self.command("preview", {"id": one})
        self.command("cut")
        self.command("preview", {"id": lost})
        for name in ("cut", "auto"):
            self.command(name, {"check": True}, "preview_lost")
        self.assertEqual(self.channel.state["program"], one)
        self.command("cut")
        self.assertEqual(self.channel.state["program"], lost)
        self.assertTrue(wait_for(lambda: self.studio.workers[one].current() is not None))
        self.command("cut", {"check": True})
        self.assertEqual(self.channel.state["program"], one)
        self.command("preview", {"id": two})
        self.command("source-remove", {"id": lost})

    def test_the_schedule_does_what_a_person_would(self):
        one, two = self.ids()
        minute = int(time.time() // 60) + 60 * 24 * 40       # a time that the studio's own clock does not reach
        local = time.localtime(minute * 60)
        clock, date = time.strftime("%H:%M", local), time.strftime("%Y-%m-%d", local)
        self.addCleanup(setattr, self.studio, "minute", int(time.time() // 60))
        keep = self.studio._keep_schedule
        pause = mock.patch.object(self.studio, "_keep_schedule")        # or the studio's own watch would set the minute back
        pause.start()
        self.addCleanup(pause.stop)
        def run(now=minute):
            self.studio.minute = now - 1
            keep(now)
        for item in list(self.channel.state["schedule"]):
            self.command("schedule-remove", {"id": item["id"]})
        self.command("preview", {"id": one})
        self.command("cut")
        self.command("preview", {"id": one})
        daily = {"on": True, "days": list(range(7)), "time": clock}
        self.command("schedule-save", {**daily, "action": "record"})
        self.command("schedule-save", {"on": True, "days": [], "date": date, "time": clock, "action": "show", "target": two})
        for wrong, code in (({"time": "24:00"}, "schedule_time"), ({"days": []}, "schedule_days"), ({"action": "live"}, "schedule_target"),
                            ({"action": "users"}, "bad_request"), ({"days": [7]}, "bad_request"), ({"date": "2026-02-30"}, "schedule_time")):
            self.command("schedule-save", {**daily, "action": "record", **wrong}, code)
        run(minute + 1)
        self.assertIsNone(self.channel.recorder)
        run()
        self.assertEqual((self.channel.state["program"], self.channel.state["preview"]), (two, one))
        self.assertTrue(self.channel.recorder)
        self.assertEqual({item["action"]: item["on"] for item in self.channel.state["schedule"]}, {"record": True, "show": False})
        self.assertEqual(self.studio.activity.read()[0][0]["user"], "(schedule)")
        record = next(item["id"] for item in self.channel.state["schedule"] if item["action"] == "record")
        self.command("schedule-save", {**daily, "id": record, "action": "record-stop"})
        run()
        self.assertFalse(self.channel.recorder and self.channel.recorder.wanted)
        self.command("schedule-save", {**daily, "id": record, "action": "live", "target": "d999"})      # deleted since
        run()
        self.assertEqual(self.studio.snapshot()["events"][0]["code"], "schedule_failed")
        for item in list(self.channel.state["schedule"]):
            self.command("schedule-remove", {"id": item["id"]})
        self.command("schedule-remove", {"id": record}, "not_found")

    def test_a_recording_that_follows_another_one_is_whole(self):
        """The encoder is still finishing the first when the second starts."""
        folder, before = self.folder / "recordings", {path.name for path in (self.folder / "recordings").iterdir()}
        self.command("record", {"on": True})
        self.assertTrue(wait_for(lambda: self.channel.recorder.live_since))
        self.command("record", {"on": False})
        while self.channel.encoder.encoding:
            time.sleep(0.001)
        self.command("record", {"on": True})
        self.assertTrue(wait_for(lambda: self.channel.recorder.live_since))
        self.assertFalse(self.channel.recorder.must_restart)
        self.command("record", {"on": False})
        self.assertTrue(wait_for(lambda: not self.channel.encoder.encoding and not self.channel.encoder.ending))
        time.sleep(1)
        made = [path for path in folder.iterdir() if path.name not in before]
        for path in made:
            path.unlink()
        self.assertEqual(len(made), 2)

    def test_clips(self):
        self.command("clip", {"seconds": 15, "shape": "wide"}, "clip_nothing")
        self.command("record", {"on": True})
        self.assertTrue(wait_for(lambda: self.channel.encoder.replay.seconds() > 6))
        self.command("clip", {"name": self.channel.recorder.path.name, "start": 0, "seconds": 2, "shape": "wide"}, "stop_first")
        recording = self.channel.recorder.path
        done = lambda: not self.studio.clip["making"]
        self.command("clip", {"seconds": 15, "shape": "wide"})
        self.assertTrue(wait_for(done, 40))
        live = self.folder / "recordings" / self.studio.clip["name"]
        self.assertGreater(float(probe(live)["format"]["duration"]), 4)
        self.command("record", {"on": False})
        time.sleep(1.5)
        for shape, size in (("tall", (720, 1280)), ("tall_whole", (720, 1280)), ("wide", (1280, 720))):
            self.command("clip", {"name": recording.name, "start": 1.5, "seconds": 2, "shape": shape})
            self.assertTrue(wait_for(done, 40))
            path = self.folder / "recordings" / self.studio.clip["name"]
            found = probe(path)
            streams = {stream["codec_type"]: stream for stream in found["streams"]}
            self.assertEqual((streams["video"]["width"], streams["video"]["height"]), size)
            self.assertIn("audio", streams)
            self.assertAlmostEqual(float(found["format"]["duration"]), 2, delta=0.3)
            self.assertIn(path.name, [item["name"] for item in self.request("api/recordings", signed_in=True)[1]["recordings"]])
            self.command("recording-remove", {"name": path.name})
        self.command("clip", {"name": recording.name, "start": 5000, "seconds": 2, "shape": "wide"})        # after its end
        self.assertTrue(wait_for(done, 40))
        self.assertEqual(self.studio.snapshot()["events"][0]["code"], "clip_failed")
        self.command("clip", {"name": recording.name, "start": 0, "seconds": 181, "shape": "wide"}, "clip_long")
        self.command("clip", {"name": "../users.json", "start": 0, "seconds": 2, "shape": "wide"}, "not_found")
        self.assertFalse([path for path in (self.folder / "library").iterdir() if path.name.startswith("upload-")])
        for name in (live.name, recording.name):
            self.command("recording-remove", {"name": name})

    def test_captions_are_in_the_picture_of_one_channel(self):
        with mock.patch.object(captions, "supported", lambda language: False):
            self.command("captions", {"on": True, "language": "he"}, "captions_unsupported")
            self.assertFalse(self.channel.state["captions"]["on"])
        self.command("captions", {"on": True, "language": "xx"}, "bad_request")
        self.command("captions", {"on": False, "language": "ar"})
        self.command("overlays", {**self.channel.state["overlays"], "clock": False})
        width, height = self.studio.video["width"], self.studio.video["height"]
        plain = self.channel._overlays(picture.blank(width, height, 120))
        with mock.patch.object(self.studio.captions, "lines", lambda channel, now: ("مرحبا بالجميع", "שלום לכולם")):
            shown = self.channel._overlays(picture.blank(width, height, 120))
        changed = np.argwhere(shown[:height] != plain[:height])
        self.assertGreater(changed[:, 0].min(), height * 0.75)
        self.assertLess(changed[:, 0].max(), height)
        self.assertAlmostEqual(changed[:, 1].mean(), width / 2, delta=20)
        self.command("overlays", {**self.channel.state["overlays"], "clock": True})

    def test_only_administrators_look_for_cameras(self):
        with mock.patch.object(discover, "find", lambda known: [{"address": "192.168.1.9"}]):
            self.assertEqual(self.request("api/discover", None, self.as_role("operator", "a-finder"))[0], 403)
            self.assertEqual(self.request("api/discover", signed_in=True)[1], {"cameras": [{"address": "192.168.1.9"}]})

    # ------------------------------------------------------------ number, faults, updates

    def relay(self, **files):
        relay = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Relay)
        threading.Thread(target=relay.serve_forever, daemon=True).start()
        self.addCleanup(relay.shutdown)
        Relay.received, Relay.files, Relay.answer = [], files, 200
        address = f"http://127.0.0.1:{relay.server_address[1]}/"
        for name, value in (("REPORT_URL", address + "report"), ("UPDATE_URL", address + "latest.json")):
            patch = mock.patch.object(support, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def test_a_report_says_who_and_which_studio_but_no_secrets(self):
        self.relay()
        helper = self.studio.support
        helper.state["times"] = []
        self.command("source-save", {"name": "Bank vault", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/x", "user": "admin", "password": "camera-pass-1"})
        source = self.studio.state["sources"][-1]
        self.addCleanup(self.command, "source-remove", {"id": source["id"]})
        store.log.warning("source Bank vault: rtsp://admin:camera-pass-1@10.1.2.3/x failed for dana@example.com at 10.1.2.3")
        output = io.BytesIO()
        Image.new("RGB", (40, 20), "red").save(output, "PNG")
        answer = self.command("report", {"text": "The picture froze", "contact": "050", "details": True, "language": "he",
                                         "shot": base64.b64encode(output.getvalue()).decode()})
        self.assertEqual(answer["number"], 1)
        sent = Relay.received[0]
        self.assertRegex(sent["install"], r"^GS-[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$")
        self.assertEqual((sent["app"], sent["version"], sent["contact"]), ("GeekNet Studio", VERSION, "operator (admin) · 050"))
        self.assertEqual((sent["tech"]["user"], sent["shot"]["mime"]), ("operator", "image/png"))
        self.assertIn(f"source {source['id']}", " ".join(sent["tech"]["log"]))
        for secret in ("Bank vault", "camera-pass-1", "10.1.2.3", "dana@", "a-long-password"):
            self.assertNotIn(secret, json.dumps(sent["tech"]))
        self.assertEqual(helper.snapshot("operator", False)["reports"][0]["number"], 1)
        self.assertEqual(helper.snapshot("someone", False)["reports"], [])
        self.command("report", {"text": " "}, "report_empty")
        self.command("report", {"text": "abc", "shot": base64.b64encode(b"<svg>").decode()}, "bad_image")

    def test_a_report_waits_for_the_connection(self):
        self.relay()
        helper = self.studio.support
        helper.state["times"] = []
        Relay.answer = 502
        self.assertIsNone(self.command("report", {"text": "No internet here"})["number"])
        waiting = list(helper.outbox.glob("*.json"))
        self.assertEqual(len(waiting), 1)
        Relay.answer = 200
        os.utime(waiting[0], (1, 1))
        helper.send_waiting()
        self.assertEqual((Relay.received[0]["text"], list(helper.outbox.glob("*.json"))), ("No internet here", []))
        helper.state["times"] = [time.time()] * 5
        self.command("report", {"text": "One too many"}, "report_wait")

    def test_own_errors_are_reported_once_without_their_text(self):
        self.relay()
        helper = self.studio.support
        helper.state["seen"] = {}
        for _ in range(3):
            try:
                raise ValueError("secret words of a person")
            except ValueError:
                store.log.exception("something failed")
        self.assertTrue(wait_for(lambda: Relay.received, 5))
        time.sleep(0.3)
        self.assertEqual(len(Relay.received), 1)
        self.assertTrue(Relay.received[0]["text"].startswith("[automatic] ValueError\ntest_studio.py:"))
        self.assertNotIn("secret words", json.dumps(Relay.received[0]["text"]))
        self.command("update", {"automatic_reports": False})
        helper.state["seen"] = {}
        store.log.error("again", exc_info=ValueError("x"))
        time.sleep(0.3)
        self.assertEqual(len(Relay.received), 1)
        self.command("update", {"automatic_reports": True})

    def test_a_guest_comes_in_only_after_the_producer_agrees(self):
        rooms = Rooms()
        self.addCleanup(rooms.close)
        with mock.patch.object(office, "CLOUD", rooms.address):
            self.command("source-save", {"name": "Guest", "kind": "guest"})
        source = self.studio.state["sources"][-1]
        worker = self.studio.workers[source["id"]]
        send = lambda action, guest=None, expect=None: self.command("guest", {"id": source["id"], "action": action, "guest": guest}, expect)
        def seen():
            return next(item for item in self.studio.snapshot()["sources"] if item["id"] == source["id"])
        try:
            self.assertTrue(wait_for(lambda: worker.room, 15))
            self.assertEqual((seen()["status"], seen()["guest"]["waiting"]), ("waiting", []))
            self.assertIn(source["room"], seen()["guest"]["link"])
            self.assertNotIn(source["room"], json.dumps(self.studio.snapshot("viewer")))
            self.assertTrue(source["url"])      # or the version before could not read the settings

            refused = Caller(rooms, source["room"], "Not today")
            self.assertTrue(wait_for(lambda: worker.waiting))
            self.assertTrue(wait_for(lambda: "guest_waiting" in [event["code"] for event in self.studio.snapshot()["events"]]))
            send("refuse", seen()["guest"]["waiting"][0]["id"])
            self.assertTrue(wait_for(lambda: "refuse" in refused.types()))
            self.assertIsNone(refused.connection)
            refused.close()

            guest = Caller(rooms, source["room"], "Dana\u202e <b>")
            self.assertTrue(wait_for(lambda: worker.waiting))
            waiting = seen()["guest"]["waiting"][0]
            self.assertEqual(waiting["name"], "Dana <b>")
            self.assertIsNone(worker.current())
            send("admit", "somebody else", "guest_gone")
            send("admit", waiting["id"])
            self.assertTrue(wait_for(lambda: seen()["status"] == "online", 20))
            self.assertEqual(self.studio.activity.read()[0][0]["action"], "guest-admit")
            frame = worker.current()
            height, width = frame.shape[0] * 2 // 3, frame.shape[1]
            self.assertGreater(frame[height // 2, width // 2], 200)
            self.assertLess(frame[height // 2, 4], 40)              # a narrower picture gets black sides
            self.assertEqual(guest.picture().width, 640)

            # Heard on Program, but never by the guest, who would hear an echo.
            self.command("preview", {"id": source["id"]})
            self.command("cut")
            self.command("audio", {"id": source["id"], "mode": "on"})
            self.assertTrue(wait_for(lambda: {"type": "state", "on_air": True} in guest.heard))
            heard = []
            with mock.patch.object(worker, "give", lambda frame, samples, on_air: heard.append(samples)):
                self.assertTrue(wait_for(lambda: self.channel.mixer.gains.get(source["id"]) == 1))
                self.channel.mixer.take_levels()
                time.sleep(0.5)
                # The studio takes the levels as well, for whoever watches, so they can be empty just now.
                self.assertTrue(wait_for(lambda: self.channel.mixer.take_levels().get("program", -60) > -20, 5))
            self.assertFalse(np.frombuffer(b"".join(heard), np.int16).any())

            guest.close()
            self.assertTrue(wait_for(lambda: seen()["status"] == "waiting" and seen()["guest"]["name"] is None, 20))
            again = Caller(rooms, source["room"], "Dana")
            self.assertTrue(wait_for(lambda: worker.waiting))
            send("admit", seen()["guest"]["waiting"][0]["id"])
            self.assertTrue(wait_for(lambda: seen()["status"] == "online", 20))
            send("end")
            self.assertTrue(wait_for(lambda: "refuse" in again.types() and seen()["status"] == "waiting"))
            send("end", None, "guest_gone")
            before = source["room"]
            with mock.patch.object(office, "CLOUD", rooms.address):
                send("new-link")
            self.assertNotEqual(source["room"], before)
            self.assertTrue(wait_for(lambda: "studio" in rooms.rooms.get(source["room"], {}) and "studio" not in rooms.rooms[before], 20))
            again.close()
        finally:
            self.command("preview", {"id": self.ids()[0]})
            self.command("cut")
            self.command("preview", {"id": self.ids()[1]})
            self.command("source-remove", {"id": source["id"]})

    def test_a_guest_belongs_to_the_channel_that_let_them_in(self):
        other = self.add_channel("Other")
        self.command("source-save", {"name": "Guest", "kind": "guest"})
        source = self.studio.state["sources"][-1]
        self.addCleanup(lambda: self.command("source-remove", {"id": source["id"]}))
        worker, said, room = self.studio.workers[source["id"]], [], source["room"]
        worker.close()          # nothing but this test speaks to it
        def send(action, *allowed):
            self.studio.command("guest", {"id": source["id"], "action": action, "guest": "b", "channel": allowed[0]}, "operator", "someone", "", list(allowed))
        with mock.patch.object(worker, "say", lambda **words: said.append(words)):
            worker.guest = {"id": "a", "name": "Dana", "channel": "program", "since": 1}
            worker.waiting["b"] = "Noa"
            for action in ("end", "new-link", "admit"):
                with self.assertRaises(store.Refused) as refused:
                    send(action, other.id)
                self.assertEqual(refused.exception.code, "not_allowed")
            self.assertEqual((said, source["room"], worker.guest["name"]), ([], room, "Dana"))
            send("refuse", other.id)        # somebody who only waits belongs to nobody yet
            send("end", "program")
            send("end", other.id, "program")
            self.studio.command("guest", {"id": source["id"], "action": "end"})
            self.assertEqual(said, [{"refuse": "b"}] + [{"hang_up": True}] * 3)
            worker.guest = None
            send("new-link", other.id)
            self.assertNotEqual(source["room"], room)

    def test_the_makers_see_that_the_studio_is_there_and_nothing_more(self):
        folder, desk = Path(tempfile.mkdtemp()), self.studio.office
        self.addCleanup(shutil.rmtree, folder)
        self.relay()
        with mock.patch.object(office, "CLOUD", support.REPORT_URL.rsplit("/", 1)[0]):
            self.assertEqual(desk.beat(), 60)
            self.assertTrue(desk.approved)
            sent = Relay.received[-1]
            self.assertEqual(set(sent), {"number", "key", "version", "started", "on_air", "trial", "faults"})
            self.assertEqual((sent["number"], sent["version"], sent["key"]), (self.studio.support.number, VERSION, desk.key()))
            self.assertNotIn("כניסה", json.dumps(sent, ensure_ascii=False))
            with mock.patch.object(self.studio, "disk_is_full", return_value=True):
                self.assertIn({"code": "disk", "count": 1}, desk.facts()["faults"])
            desk.beat(off=True)
            self.assertEqual(set(Relay.received[-1]), {"number", "key", "version", "off"})
        self.assertNotIn(desk.key(), json.dumps(self.studio.snapshot()) + json.dumps(self.studio.support.snapshot("operator", True)))

    def with_keys(self, folder):
        (folder / "signers").write_text("# keys\ngeeknet ssh-ed25519 AAAA test\n")
        patch = mock.patch.object(support, "SIGNERS", folder / "signers")
        patch.start()
        self.addCleanup(patch.stop)

    def test_a_version_without_keys_is_updated_by_hand(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        helper = self.studio.support
        self.relay(**{"latest.json": b'{"version": "99.0.0"}'})
        self.addCleanup(helper.check)
        (folder / "signers").write_text("# geeknet has none yet\n")
        with mock.patch.object(support, "UPDATE_STATUS", folder / "status.json"), mock.patch.object(support, "NIGHT", range(24)), \
                mock.patch.object(helper, "waiting", return_value=False), mock.patch.object(helper, "on_air", return_value=False):
            for signers, keys in ((folder / "signers", False), (folder / "none", False)):
                with mock.patch.object(support, "SIGNERS", signers):
                    helper.check()
                    shown = helper.snapshot("operator", True)
                    self.assertEqual((shown["keys"], shown["service"], helper.may_install()), (keys, False, False))
                    self.command("update", {"action": "install"}, "update_by_hand")
            self.assertFalse((helper.updates / "install").exists())

    def test_updates_are_offered_only_when_newer(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        self.with_keys(folder)
        helper = self.studio.support
        self.relay(**{"latest.json": b'{"version": "99.0.0"}'})
        with mock.patch.object(support, "UPDATE_STATUS", folder / "status.json"):
            self.command("update", {"action": "check"})
            self.assertEqual((helper.available, helper.update_error), ("99.0.0", None))
            with mock.patch.object(helper, "on_air", return_value=True), mock.patch.object(support, "NIGHT", range(24)):
                self.command("update", {"action": "install"}, "update_on_air")
                self.assertFalse(helper.may_install())
                self.command("update", {"interrupt": True})
                self.assertTrue(helper.waiting())
                self.assertFalse(helper.may_install())                  # the trial studios are first
                for found, waiting in (({"time": time.time() - 21 * 3600}, False), ({"first": time.time() - 4 * 86400}, False), ({}, True)):
                    with mock.patch.dict(helper.state["found"], found):
                        self.assertEqual(helper.waiting(), waiting)
                self.command("update", {"trial": True})
                self.assertTrue(wait_for((helper.updates / "install").exists, 25))     # at night, by itself
                self.command("update", {"interrupt": False, "trial": False})
            (helper.updates / "install").unlink()
            self.command("update", {"action": "install"})
            self.assertTrue((helper.updates / "install").exists())
            (folder / "status.json").write_text('{"version": "99.0.0", "result": "failed"}')
            self.command("update", {"action": "check"})
            self.assertIsNone(helper.available)         # one that failed here is not tried again
            with helper.lock:
                helper.state["seen"] = {}
            Relay.received = []
            for _ in range(2):
                helper.report_failed_update()
            self.assertTrue(wait_for(lambda: Relay.received, 5))
            self.assertEqual([report["text"] for report in Relay.received], [f"[automatic] The update from {VERSION} to 99.0.0 did not work, and was undone"])
            for answer in (b'{"version": "0.0.1"}', b'{"version": "../x"}', b"[]", b"{"):
                Relay.files["latest.json"] = answer
                self.command("update", {"action": "check"})
                self.assertIsNone(helper.available)
            self.command("update", {"action": "install"}, "no_update")
        helper.installing = 0.0

    def test_a_refused_version_is_told_and_not_asked_for_all_night(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        self.with_keys(folder)
        helper = self.studio.support
        self.relay(**{"latest.json": b'{"version": "99.0.0"}'})
        self.addCleanup(helper.check)
        shown = lambda: [helper.snapshot("operator", True)[key] for key in ("refused", "installing")]
        with mock.patch.object(support, "UPDATE_STATUS", folder / "status.json"), mock.patch.object(support, "NIGHT", range(24)), \
                mock.patch.object(helper, "waiting", return_value=False), mock.patch.object(helper, "on_air", return_value=False), \
                mock.patch.object(helper, "_loop"):
            helper.check()
            self.assertTrue(helper.may_install())
            helper.install()
            (helper.updates / "install").unlink()
            self.assertEqual(shown(), [False, True])
            (folder / "status.json").write_text(json.dumps({"result": "failed", "version": "98.0.0", "refused": time.time()}))
            self.assertEqual((shown(), helper.may_install(), helper.failed()), ([True, False], False, "98.0.0"))
            self.assertIn({"code": "update", "count": 1}, self.studio.office.facts()["faults"])
            with helper.lock:
                helper.state["seen"] = {f"{VERSION} update 98.0.0": time.time()}
            Relay.received = []
            for _ in range(2):
                helper.report_failed_update()
            self.assertTrue(wait_for(lambda: Relay.received, 5))
            self.assertEqual([report["text"] for report in Relay.received], ["[automatic] A version without a valid signature was offered, and was not installed"])
            (folder / "status.json").write_text(json.dumps({"refused": time.time() - 21 * 3600}))       # the next night
            self.assertEqual((shown(), helper.may_install()), ([False, False], True))
            for damaged in ('{"refused": "x"}', "[]", "{"):
                (folder / "status.json").write_text(damaged)
                self.assertEqual((helper.refused(), helper.failed()), (0, None))

    def test_updates_are_for_administrators(self):
        self.assertEqual(self.request("update", {"action": "check"})[0], 401)
        self.assertNotIn("automatic_updates", self.studio.support.snapshot("viewer.two", False))
        self.users.set("viewer.two", "another-password", role="viewer")
        self.addCleanup(self.users.remove, "viewer.two")
        token = "a-viewer"
        self.server.sessions.tokens[token] = ("viewer.two", self.users.access("viewer.two")[0], time.monotonic() + 60)
        headers = {"Cookie": f"session={token}"}
        self.assertEqual(self.request("update", {"action": "check"}, headers)[0], 403)
        self.assertEqual(self.request("report-details", {}, headers)[1]["user"], "viewer.two")

    def test_first_setup_needs_the_code_from_the_screen(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        users = store.Users(folder)
        server = Server(("127.0.0.1", 0), self.studio, users)
        server.setup_code, shown = "ABCD1234", []
        server.setup_done = lambda: shown.append(True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_address[1]}/api/"
        account = {"name": "first", "password": "a-long-password"}
        self.assertTrue(self.request(base + "setup")[1]["needed"])
        for code in ("ABCD1235", "", None):
            self.assertEqual(self.request(base + "setup", {**account, "code": code})[1]["error"], "bad_setup_code")
        self.assertEqual(self.request(base + "setup", {**account, "password": "short", "code": "ABCD1234"})[1]["error"], "short_password")
        self.assertEqual(self.request(base + "setup", {**account, "code": "abcd-1234"})[0], 200)
        self.assertEqual((users.access("first")[1], shown, self.request(base + "setup")[1]["needed"]), ("admin", [True], False))
        users.remove = None
        server.sessions.failures.clear()
        self.assertEqual(self.request(base + "setup", {**account, "name": "second", "code": "ABCD1234"})[1]["error"], "bad_setup_code")
        self.assertTrue(self.request(base + "health")[1]["ok"])


class AlertsTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.settings = {**store.DEFAULTS["alerts"], "on": True, "topic": "geeknet-test", "language": "en"}
        self.alerts = alerts.Alerts(self.folder.name, lambda: self.settings)

    def said(self):
        found = [(message["title"], message["message"]) for _, message in self.alerts.waiting]
        self.alerts.waiting.clear()
        return found

    def test_only_a_lasting_change_is_told_and_once(self):
        door, stream = ("camera", "s1"), ("stream", "d1")
        def pass_time(start, end, camera, live=True):
            for second in range(start, end):
                self.alerts.watch({door: (camera, "Door"), stream: (live, "YouTube")}, 1_000_000 + second)
        pass_time(0, 100, True)
        pass_time(100, 120, False)
        pass_time(120, 200, True)
        self.assertEqual(self.said(), [])
        pass_time(200, 300, False)
        (title, words), = self.said()
        self.assertEqual((title, words.partition(":")[0]), ("A camera is down", "Door"))
        pass_time(300, 400, True, live=False)
        self.assertEqual([title for title, _ in self.said()], ["The camera is back", "The broadcast is down"])
        # It goes down again soon: told only when it is still down a while later.
        pass_time(400, 900, False, live=False)
        self.assertEqual(self.said(), [])
        pass_time(900, 1200, False, live=False)
        self.assertEqual([title for title, _ in self.said()], ["A camera is down"])
        self.settings["cameras"] = False
        pass_time(1200, 1300, True, live=False)
        self.alerts.watch({door: (True, "Door")}, 1_002_000)        # the stream was ended on purpose
        self.assertEqual(self.said(), [])

    def test_words_exist_in_every_language(self):
        for language, words in alerts.WORDS.items():
            self.settings["language"] = language
            self.assertEqual(set(words), set(alerts.WORDS["en"]))
            for word in words:
                self.alerts.add(word, [("A", 0), ("B", 0)])
            self.assertFalse([message for _, message in self.said() if "{" in message])

    def test_sending_waits_for_the_connection_and_cancels_the_old_address(self):
        received, answers = [], [429, 200]
        class Service(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass
            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                status = answers.pop(0) if answers else 200
                if status == 200:
                    received.append(json.loads(body) if body else (self.command, self.path))
                self.send_response(status)
                self.send_header("Content-Length", "0")
                self.end_headers()
            do_DELETE = do_POST
        self.settings["computer"] = False
        with mock.patch.object(alerts, "SERVICE", f"http://127.0.0.1:{free_port()}"):
            self.alerts.add("test")
            self.assertEqual(self.alerts._work(), 30)
            self.assertEqual((self.alerts.error, len(self.alerts.waiting)), ("alerts_offline", 1))
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Service)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        with mock.patch.object(alerts, "SERVICE", f"http://127.0.0.1:{server.server_address[1]}"):
            self.assertEqual((self.alerts._work(), self.alerts.error), (300, "alerts_limit"))
            self.assertEqual((self.alerts._work(), self.alerts.error, len(self.alerts.waiting)), (5, None, 0))
            self.assertEqual(received.pop()["title"], "Test alert")
            self.settings["computer"] = True
            self.alerts.beat_file.touch()
            os.utime(self.alerts.beat_file, (0, 0))
            self.alerts._work()
            self.alerts._work()
            self.assertEqual([(item["title"], item.get("delay")) for item in received], [("No contact with the studio", "20m"), ("The studio is back", None)])
            before, self.settings = self.settings, {**self.settings, "on": False}
            self.alerts.changed(before)
            self.alerts._work()
            self.assertEqual(received[-1], ("DELETE", "/geeknet-test/alive"))


class NetworkTest(unittest.TestCase):
    """What is typed on the computer's own screen."""

    def test_addresses(self):
        for text, expected in {"192.168.1.50": "192.168.1.50/24", "10.0.0.5/8": "10.0.0.5/8", "192.168.1.0": None, "192.168.1.255": None,
                               "192.168.1.300": None, "127.0.0.1": None, "1.2.3.4/31": None, "x": None, "10.0.0.5: 1": None}.items():
            found = network.address_in(text, 24)
            self.assertEqual(found and str(found), expected, text)
        self.assertEqual(list(map(str, network.addresses_in("1.1.1.1, 8.8.8.8"))), ["1.1.1.1", "8.8.8.8"])
        self.assertIsNone(network.addresses_in("1.1.1.1, x"))
        self.assertEqual([network.port_in(text) for text in ("8480", "443", "70000", "x")], [8480, None, None, None])

    def test_the_question_is_on_the_screen(self):
        with mock.patch("builtins.input", side_effect=["x", ""]) as typed, contextlib.redirect_stdout(io.StringIO()) as screen:
            self.assertEqual(network.ask("Port", 8480, network.port_in, "A number."), 8480)
        self.assertEqual(screen.getvalue(), "  Port [8480]:   A number.\n  Port [8480]: ")
        typed.assert_called_with()          # a prompt given to input() goes to the journal at the first start

    def test_the_port_is_kept_beside_the_other_choice(self):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        for command in (("port", "9000"), ("network", "off")):
            subprocess.run([sys.executable, "-B", "-m", "studio", "--data", str(folder), *command], check=True, capture_output=True, cwd=Path(__file__).parent.parent)
        with mock.patch.object(network, "DATA", folder):
            self.assertEqual((network.port(), network.server()), (9000, {"port": 9000, "network": False}))


class BackupTest(unittest.TestCase):
    """Everything that a backup holds, on a studio of its own that is not running."""

    def studio(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        studio = Studio(folder.name)
        studio._start_media()
        self.addCleanup(studio.close)
        return studio

    def test_round_trip_to_another_computer(self):
        first, second = self.studio(), self.studio()
        first.command("source-save", {"name": "שער", "kind": "rtsp", "url": "rtsp://127.0.0.1:9/x", "user": "viewer", "password": "camera-secret"})
        source = first.state["sources"][0]["id"]
        first.command("source-private", {"id": source, "areas": [[0, 0, 0.5, 0.5]], "style": "blur"})
        first.command("channel-save", {"name": "حدث"})
        first.command("destination-save", {"name": "YouTube", "platform": "youtube", "key": "abcd-stream-secret"})
        first.command("audio", {"id": source, "mode": "on", "low": 5})
        image = io.BytesIO()
        Image.new("RGBA", (60, 40), (200, 0, 0, 255)).save(image, "PNG")
        first.command("logo", {"image": base64.b64encode(image.getvalue()).decode()})
        first.command("preview", {"id": source})
        first.state["channels"][0]["destinations"][0]["on"] = first.state["channels"][0]["recording"] = True
        data = first.make_backup("a-good-password")
        for secret in (b"camera-secret", b"abcd-stream-secret", "שער".encode(), b"youtube"):
            self.assertNotIn(secret, data)

        kept = {"id": "f1", "name": "mine.mp4", "bytes": 5, "seconds": 1, "audio": False, "listed": True}
        second.state["channels"][0]["library"].append(kept)
        second.restore(data, "a-good-password")
        self.assertEqual(second.state["sources"], first.state["sources"])
        self.assertEqual([channel["name"] for channel in second.state["channels"]], ["ראשי", "حدث"])
        channel = second.channels["program"]
        self.assertEqual((channel.state["preview"], channel.audio(source)["low"], channel.state["library"]), (source, 5, [kept]))
        self.assertEqual((channel.state["destinations"][0]["key"], channel.state["destinations"][0]["on"]), ("abcd-stream-secret", False))
        self.assertFalse(channel.state["recording"])
        self.assertIsNotNone(channel.logo)
        self.assertIn(source, second.workers)
        second.command("source-save", {"name": "new", "kind": "test"})
        numbers = re.findall(r'"id": "([a-z]\d+)"', json.dumps(second.state))
        self.assertEqual(len(numbers), len(set(numbers)))
        self.assertEqual(store.Store(second.store.folder).state, second.state)

    def test_a_remote_guest_gets_a_new_link(self):
        studio = self.studio()
        studio.command("source-save", {"name": "guest", "kind": "guest"})
        before = copy.deepcopy(studio.state["sources"][0])
        studio.restore(studio.make_backup("a-good-password"), "a-good-password")
        after = studio.state["sources"][0]
        self.assertNotEqual(after.pop("room"), before.pop("room"))
        self.assertEqual(after, before)

    def test_a_restore_that_fails_changes_nothing(self):
        def png(color):
            image = io.BytesIO()
            Image.new("RGB", (40, 40), color).save(image, "PNG")
            return base64.b64encode(image.getvalue()).decode()
        first, studio = self.studio(), self.studio()
        first.command("logo", {"image": png("red")})
        data = first.make_backup("a-good-password")
        studio.command("source-save", {"name": "mine", "kind": "test"})
        studio.command("logo", {"image": png("blue")})
        before, logo = copy.deepcopy(studio.state), studio.channels["program"].image_path("logo").read_bytes()
        full, real = OSError(errno.ENOSPC, "No space left on device"), store.write_private_bytes
        def for_settings_only(path, data):
            if path.name == "state.json":
                raise full
            real(path, data)
        for failing in (mock.Mock(side_effect=full), for_settings_only):
            with mock.patch.object(store, "write_private_bytes", failing), self.assertRaises(OSError):
                studio.restore(data, "a-good-password")
            self.assertEqual(studio.state, before)
            self.assertEqual(studio.channels["program"].image_path("logo").read_bytes(), logo)
            self.assertEqual(list(studio.workers), [before["sources"][0]["id"]])
            self.assertIsNotNone(studio.snapshot(studio.channels["program"]))
            self.assertEqual([path.name for path in studio.store.folder.glob("images*")], ["images"])
            self.assertEqual(store.Store(studio.store.folder).state, before)
        studio.restore(data, "a-good-password")
        self.assertNotEqual(studio.channels["program"].image_path("logo").read_bytes(), logo)
        self.assertEqual([path.name for path in studio.store.folder.glob("images*")], ["images"])

    def test_images_come_back_after_a_power_cut_in_the_middle(self):
        studio = self.studio()
        (studio.store.images / "logo-program.png").write_bytes(b"mine")
        studio.store.images.rename(studio.store.images_aside)
        (studio.store.folder / "images-left").mkdir()
        self.assertEqual((store.Store(studio.store.folder).images / "logo-program.png").read_bytes(), b"mine")
        self.assertEqual([path.name for path in studio.store.folder.glob("images*")], ["images"])

    def test_uploads_together_leave_room_for_recording(self):
        studio = self.studio()
        with mock.patch.object(studio, "_free_bytes", lambda: 3_000_000_000):
            self.assertTrue(studio.expect(600_000_000))
            self.assertFalse(studio.expect(600_000_000))
            studio.arrived(600_000_000)
            self.assertTrue(studio.expect(600_000_000))

    def test_the_picture_does_not_wait_for_an_image(self):
        studio, free = self.studio(), []
        def cleaning(encoded):
            thread = threading.Thread(target=lambda: free.append(studio.lock.acquire(timeout=1)) or (free[-1] and studio.lock.release()))
            thread.start()
            thread.join()
            return real(encoded)
        real, image = engine.clean_image, io.BytesIO()
        Image.new("RGB", (40, 40)).save(image, "PNG")
        with mock.patch.object(engine, "clean_image", cleaning):
            for name in ("logo", "background", "green-image"):
                studio.command(name, {"image": base64.b64encode(image.getvalue()).decode()})
        self.assertEqual(free, [True] * 3)
        with self.assertRaises(store.Refused):
            studio.command("green-image", {"image": None})

    def test_what_is_refused(self):
        studio = self.studio()
        data, before = studio.make_backup("a-good-password"), copy.deepcopy(studio.state)
        def refused(code, data, password="a-good-password"):
            with self.assertRaises(store.Refused) as caught:
                studio.restore(data, password)
            self.assertEqual(caught.exception.code, code)
            self.assertEqual(studio.state, before)
        refused("backup_wrong_password", data, "a-wrong-password")
        refused("backup_wrong_password", data[:-1] + bytes([data[-1] ^ 1]))
        refused("not_a_backup", b"PK" + data)
        refused("not_a_backup", data[:40])
        refused("backup_password", data, "short")
        changes = {"id": "../../x", "url": "file:///etc/passwd"}
        for key, value in changes.items():
            state = copy.deepcopy(before)
            state["sources"] = [{"id": "s1", "name": "a", "kind": "http", "url": "http://127.0.0.1/a", key: value}]
            with self.assertRaises(store.Refused):
                studio.restore(backup.pack(studio.store, state, "a-good-password"), "a-good-password")
        for change in (lambda state: state["channels"][0].update(id="p1/../x"), lambda state: state["channels"][0]["library"].append({"id": "../users.json"}),
                       lambda state: state["video"].update(encoder="copy"), lambda state: state.update(channels=[]) or state.update(scenes=[{"id": "c1"}]),
                       lambda state: state["channels"][0]["overlays"].update(lower=None),
                       lambda state: state["alerts"].update(language="xx"), lambda state: state["alerts"].update(seconds=1)):
            state = copy.deepcopy(before)
            change(state)
            refused("not_a_backup", backup.pack(studio.store, state, "a-good-password"))

    def test_old_recordings_are_deleted_only_when_asked(self):
        studio, now = self.studio(), time.time()
        def make():
            for path in studio.store.recordings.iterdir():
                path.unlink()
            for days in (0, 3, 10, 40):
                path = studio.store.recordings / f"program-20260101-0000{days:02}.mp4"
                path.write_bytes(b"x")
                os.utime(path, (now - days * 86400 - 60,) * 2)
            (studio.store.recordings / "notes.txt").write_text("mine")
        def left():
            return sorted(int(path.stem[-2:]) for path in studio.store.recordings.glob("*.mp4"))
        for free, wanted, expected in ((1, {"clean": False, "days": 0}, [0, 3, 10, 40]), (10 ** 12, {"clean": True, "days": 0}, [0, 3, 10, 40]),
                                       (1, {"clean": True, "days": 0}, [0]), (10 ** 12, {"clean": False, "days": 30}, [0, 3, 10]), (1, {"clean": False, "days": 7}, [0, 3])):
            make()
            studio.command("recordings", wanted)
            with mock.patch.object(studio, "_free_bytes", return_value=free):
                studio._clean_recordings(now)
            self.assertEqual(left(), expected, wanted)
            self.assertTrue((studio.store.recordings / "notes.txt").exists())
        found = studio.condition()
        self.assertEqual((found["live"], found["memory"]["total"] > 0, 0 <= found["cpu"] <= 100), (0, True, True))


class DelayTest(unittest.TestCase):
    VIDEO = {"width": 320, "height": 180, "fps": 2}

    def test_hiding_reaches_what_nobody_saw_yet(self):
        held = delay.Delay(self.VIDEO)
        self.addCleanup(held.close)
        held.standby = picture.blank(320, 180, 200)
        held.seconds = 10
        def send(number, hides=None):
            time.sleep(0.02)        # the pictures are opened by other threads
            shown, samples = held.exchange(picture.blank(320, 180, 20 + number), bytes([number]) * 8, held.hides if hides is None else hides)
            return round(float(shown[:180].mean())), samples
        self.assertEqual([send(number) for number in range(20)], [(200, bytes(8))] * 20)
        for number in range(20, 25):
            luma, samples = send(number)
            self.assertAlmostEqual(luma, number, delta=1)       # the picture of ten seconds ago, with its sound
            self.assertEqual(samples, bytes([number - 20]) * 8)
        old = held.hides
        held.hide()
        self.assertEqual(send(25, old), (16, bytes(8)))
        self.assertEqual([send(number) for number in range(26, 45)], [(16, bytes(8))] * 19)
        self.assertEqual(send(45), (16, bytes(8)))              # number 25 was on its way when it was hidden
        self.assertEqual(send(46)[1], bytes([26]) * 8)
        held.seconds = 0
        self.assertEqual(send(50), (70, bytes([50]) * 8))
        self.assertFalse(held.waiting)


FAKE_RECOGNIZER = """import json, struct, sys
print("ready", flush=True)
heard = 0
while len(head := sys.stdin.buffer.read(4)) == 4:
    count, = struct.unpack("<i", head)
    heard = 0 if count <= 0 else heard + count
    sys.stdin.buffer.read(max(count, 0) * 4)
    words = {"he": "שלום לכולם", "ar": "مرحبا بالجميع", "en": "Hello everybody"}[sys.argv[3]]
    print(json.dumps({"mark": -count} if count <= 0 else {"text": f"{words} {heard // 1600}"}), flush=True)
"""


class CaptionsTest(unittest.TestCase):
    def test_sound_for_the_model(self):
        """Voices pass, sound that would come back as another tone does not, and nothing is lost at the seams."""
        def heard(frequency):
            voice, wave = captions.Voice(), np.sin(np.arange(48000) / 48000 * 2 * np.pi * frequency) * 16000
            data, found = np.repeat(wave[:, None], 2, axis=1).astype(np.int16), []
            for start in range(0, 48000, 1600):
                found += voice.feed(data[start:start + 1600].tobytes())
            return np.concatenate(found)
        self.assertEqual(len(heard(300)), 16000)
        wanted = np.sin((np.arange(16000) * 3 - 24) / 48000 * 2 * np.pi * 300) * 16000 / 32768
        self.assertLess(np.abs(heard(300) - wanted)[100:].max(), 0.01)
        self.assertLess(np.abs(heard(12000))[100:].max(), 0.01)

    def test_lines_do_not_jump(self):
        words = "אחת שתיים שלוש ארבע חמש שש שבע שמונה תשע עשר אחת עשרה שתים עשרה שלוש עשרה ארבע עשרה חמש עשרה".split()
        shown = [captions.last_lines(" ".join(words[:count])) for count in range(len(words) + 1)]
        self.assertEqual(shown[0], ())
        self.assertLessEqual(max(len(line) for lines in shown for line in lines), captions.LINE_LETTERS)
        for before, after in zip(shown[1:], shown[2:]):
            self.assertTrue(after[-1].startswith(before[-1]) or after[-2] == before[-1])

    def test_downloads_are_continued_and_checked(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        package = io.BytesIO()
        with zipfile.ZipFile(package, "w") as archive:
            for name in captions.LIBRARY_FILES:
                archive.writestr(name, b"library")
        files, asked = {"/library.whl": package.getvalue(), "/encoder": os.urandom(700_000), "/tokens": b"words"}, []
        class Files(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass
            def do_GET(self):
                start = int(re.fullmatch(r"bytes=(\d+)-", self.headers["Range"])[1])
                asked.append((self.path, start))
                self.send_response(206)
                self.end_headers()
                self.wfile.write(files[self.path][start:start + 300_000])       # the line is cut again and again
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Files)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        entry = lambda path: (f"http://127.0.0.1:{server.server_address[1]}{path}", hashlib.sha256(files[path]).hexdigest(), len(files[path]))
        program = Path(folder.name) / "recognizer.py"
        program.write_text(FAKE_RECOGNIZER, encoding="utf-8")
        real, told = subprocess.Popen, []
        def popen(command, **options):
            return real([str(program) if str(word).endswith("recognizer.py") else word for word in command], **options)
        model = {"encoder.onnx": entry("/encoder"), "tokens.txt": entry("/tokens")}
        with mock.patch.object(captions, "LIBRARY", {captions.platform.machine(): entry("/library.whl")}), mock.patch.object(captions, "supported", lambda language: True), \
                mock.patch.object(captions, "MODELS", {"hebrew": model, "many": model}), mock.patch.object(captions.subprocess, "Popen", popen):
            found = captions.Captions(folder.name, told.append)
            self.addCleanup(found.close)
            self.assertEqual(found.status("en")["bytes"], sum(map(len, files.values())))
            found.start("program", "en")
            with self.assertRaisesRegex(store.Refused, "captions_one"):
                found.start("p2", "en")
            self.assertTrue(wait_for(lambda: found.process and not found.waiting, 10))
            self.assertEqual(asked, [("/library.whl", 0), ("/encoder", 0), ("/encoder", 300_000), ("/encoder", 600_000), ("/tokens", 0)])
            self.assertEqual((told, found.status("en")["ready"], found.status("en")["percent"]), (["captions_ready"], True, None))
            self.assertEqual((Path(folder.name) / "captions" / "work" / "tokens.txt").read_bytes(), b"words")
            lines = lambda channel="program": found.lines(channel, time.monotonic())
            second = bytes(4 * 48000)
            found.hear("p2", second, False)
            found.hear("program", second, False)
            self.assertTrue(wait_for(lambda: lines() == ("Hello everybody 10",), 5), lines())
            self.assertEqual(lines("p2"), ())
            self.assertEqual(found.lines("program", time.monotonic() + captions.SHOWN_SECONDS), ())
            found.hear("program", second, True)                     # hidden: nothing of it is left
            self.assertEqual(lines(), ())
            time.sleep(0.3)
            self.assertEqual(lines(), ())
            found.hear("program", second, False)
            self.assertTrue(wait_for(lambda: lines() == ("Hello everybody 10",), 5), lines())
            found.hear("program", second * 10, False)               # more than any computer can do at once
            self.assertEqual((lines(), found.problem), ((), "captions_slow"))
            process = found.process
            found.stop("program")
            self.assertTrue(wait_for(lambda: process.poll() is not None and not found.thread, 5))
            found.start("p2", "he")
            self.assertTrue(wait_for(lambda: found.process and not found.waiting, 5))
            found.process.kill()                                    # it is started again, a minute later
            self.assertTrue(wait_for(lambda: found.problem == "captions_failed", 5))
            self.assertEqual((len(asked), told), (9, ["captions_ready", "captions_ready", "captions_failed"]))      # another language, another model


class ScheduleTest(unittest.TestCase):
    def test_every_minute_counts_once(self):
        item = {"on": True, "date": "", "target": ""}
        sunday = int(time.mktime((2026, 2, 1, 20, 0, 0, 0, 0, -1)) // 60)
        entries = [{**item, "days": [0], "time": "20:00", "action": "live"}, {**item, "days": [0, 3], "time": "20:00", "action": "show"},
                   {**item, "days": [1], "time": "20:00", "action": "record"}, {**item, "days": [0], "time": "20:01", "action": "record", "on": False},
                   {**item, "days": [], "date": "2026-02-01", "time": "20:02", "action": "record-stop"}]
        found = lambda before, now: [item["action"] for item in schedule.due(entries, sunday + before, sunday + now)]
        self.assertEqual(found(-1, 0), ["show", "live"])            # the picture is there before the broadcast
        self.assertEqual(found(0, 0), [])
        self.assertEqual(found(0, 3), ["record-stop"])
        self.assertEqual(found(-1, 2), ["show", "live", "record-stop"])
        self.assertEqual(found(-60, 30), [])                        # it was off at that time
        self.assertEqual(found(5, 0), [])                           # the clock was set back
        self.assertEqual(found(24 * 60 * 7 - 1, 24 * 60 * 7), ["show", "live"])

    def test_everything_happens_once_when_the_clock_changes(self):
        self.addCleanup(time.tzset)
        with mock.patch.dict(os.environ, {"TZ": "Asia/Jerusalem"}):
            time.tzset()
            def runs(year, month, day, clock, **more):
                """The local times at which a daily action runs, on this day."""
                item = {"on": True, "days": list(range(7)), "date": "", "target": "", "action": "record", "time": clock, **more}
                start = int(time.mktime((year, month, day, 0, 0, 0, 0, 0, -1)) // 60)
                end = int(time.mktime((year, month, day + 1, 0, 0, 0, 0, 0, -1)) // 60)
                return [time.strftime("%H:%M %z", time.localtime(minute * 60)) for minute in range(start, end) if schedule.due([item], minute - 1, minute)]
            self.assertEqual(runs(2027, 3, 26, "02:30"), ["03:00 +0300"])       # this time does not exist that night
            self.assertEqual(runs(2027, 3, 26, "02:30", days=[], date="2027-03-26"), ["03:00 +0300"])
            self.assertEqual(runs(2027, 3, 26, "03:00"), ["03:00 +0300"])
            self.assertEqual(runs(2027, 3, 26, "01:59"), ["01:59 +0200"])
            self.assertEqual(runs(2027, 10, 31, "01:30"), ["01:30 +0300"])      # this one comes twice
            self.assertEqual(runs(2027, 10, 31, "02:00"), ["02:00 +0200"])
            self.assertEqual(runs(2027, 10, 30, "01:30"), ["01:30 +0300"])

    def test_a_failed_write_does_not_end_the_watching(self):
        with tempfile.TemporaryDirectory() as folder:
            studio = Studio(folder)
            studio.start()
            try:
                daily = {"on": True, "days": list(range(7)), "date": "", "time": "12:00", "target": ""}
                studio.command("schedule-save", {**daily, "action": "record"})
                studio.command("schedule-save", {**daily, "action": "record-stop"})
                done, both = [], threading.Event()
                def full(name, *_, **__):
                    done.append(name)
                    if len(done) == 2:
                        both.set()
                    raise OSError(28, "No space left on device")
                items = studio.state["channels"][0]["schedule"]
                with mock.patch.object(studio, "command", full), mock.patch.object(schedule, "due", side_effect=[items] + [[]] * 100), \
                        self.assertLogs("studio", "ERROR"):
                    self.assertTrue(both.wait(30))      # the second one had its turn too
                with mock.patch.object(studio.activity, "settle", side_effect=OSError(5, "Input/output error")) as settle:
                    end = time.monotonic() + 15
                    while settle.call_count < 2 and time.monotonic() < end:
                        time.sleep(0.1)
                self.assertGreaterEqual(settle.call_count, 2)
            finally:
                studio.close()

    def test_a_full_disk_does_not_stop_the_others_of_this_minute(self):
        with tempfile.TemporaryDirectory() as folder:
            studio, minute = Studio(folder), int(time.time() // 60)
            local = time.localtime(minute * 60)
            once = {"on": True, "days": [], "date": time.strftime("%Y-%m-%d", local), "time": time.strftime("%H:%M", local), "action": "record", "target": ""}
            items = studio.state["channels"][0]["schedule"] = [{**once, "id": "t1"}, {**once, "id": "t2"}]
            studio.minute, done = minute - 1, []
            with mock.patch.object(studio, "command", lambda name, *_, **__: done.append(name)), \
                    mock.patch.object(studio.store, "save", side_effect=OSError(28, "No space left on device")), self.assertLogs("studio", "ERROR"):
                studio._keep_schedule(minute)
            self.assertEqual((done, [item["on"] for item in items]), (["record", "record"], [False, False]))

    @staticmethod
    def once(minute, action, target=""):
        local = time.localtime(minute * 60)
        return {"on": True, "days": [], "date": time.strftime("%Y-%m-%d", local), "time": time.strftime("%H:%M", local), "action": action, "target": target}

    def switched_off(self, folder, minutes, *items, **channel):
        """A studio with a destination on air and these items, as it is found when it was off for so many minutes."""
        studio, now = Studio(folder), int(time.time() // 60)
        studio.command("destination-save", {"name": "Local", "platform": "custom", "server": "rtmp://127.0.0.1:9/x", "key": "abcd1234"})
        studio.command("alerts", {"on": True, "computer": False})
        for item in items:
            studio.command("schedule-save", item)
        studio.state["channels"][0]["destinations"][0]["on"] = True
        studio.state["channels"][0].update(channel)
        studio.store.save()
        (Path(folder) / "schedule-minute").write_text(str(now - minutes))       # the last thing that a running studio writes
        os.utime(studio.store.path, ((now - minutes) * 60,) * 2)

    @staticmethod
    @contextlib.contextmanager
    def started(folder):
        studio = Studio(folder)
        studio.start()
        try:
            yield studio, studio.channels["program"]
        finally:
            studio.close()

    def test_an_end_that_fell_while_the_studio_was_off(self):
        """Nothing may be on air after the time that was set for its end."""
        with tempfile.TemporaryDirectory() as folder:
            now = int(time.time() // 60)
            start = self.once(now - 7, "record")
            self.switched_off(folder, 60, self.once(now - 9, "live-stop"), start, self.once(now - 90, "record"), self.once(now + 60, "record"))
            went = []
            with mock.patch.object(channel.Channel, "start_destination", lambda *_: went.append(1)), self.started(folder) as (studio, program):
                self.assertEqual((went, program.state["destinations"][0]["on"]), ([], False))
                self.assertFalse(json.loads((Path(folder) / "state.json").read_text())["channels"][0]["destinations"][0]["on"])
                self.assertEqual(studio.activity.read(user="(schedule)")[0][0]["action"], "destination-stop")
                # The start is told about and does not happen. What was due before the studio went off, or is still to come, stays.
                self.assertIsNone(program.recorder)
                self.assertEqual([event["name"] for event in studio.events if event["code"] == "schedule_failed"], [start["time"]])
                self.assertIn(start["time"], studio.alerts.waiting[0][1]["message"])
                self.assertEqual([item["on"] for item in sorted(program.state["schedule"], key=lambda item: (item["date"], item["time"]))], [True, False, False, True])
            with self.started(folder) as (studio, program):
                self.assertNotIn("schedule_failed", [event["code"] for event in studio.events])

    def test_a_recording_goes_on_after_a_restart(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.started(folder) as (studio, program):
                studio.command("record", {"on": True})
            with self.started(folder) as (studio, program):         # the same as after a power cut: nobody stopped it
                self.assertTrue(program.recorder)
                self.assertTrue(program.snapshot()["recording"]["on"])
                studio.command("record", {"on": False})
            with self.started(folder) as (studio, program):
                self.assertIsNone(program.recorder)
                studio.command("record", {"on": True})
                studio.command("alerts", {"on": True, "computer": False})
            with mock.patch.object(Studio, "_free_bytes", return_value=10 ** 9), self.started(folder) as (studio, program):
                self.assertIsNone(program.recorder)
                self.assertEqual(studio.events[-1]["code"], "disk_full")
                self.assertEqual(len(studio.alerts.waiting), 1)
            with self.started(folder) as (studio, program):         # that it stopped was told, so it does not start again by surprise
                self.assertIsNone(program.recorder)

    def test_a_recording_does_not_go_on_after_its_end(self):
        with tempfile.TemporaryDirectory() as folder:
            self.switched_off(folder, 60, self.once(int(time.time() // 60) - 9, "record-stop"), recording=True)
            with self.started(folder) as (studio, program):
                self.assertIsNone(program.recorder)
                self.assertFalse(program.state["recording"])
                self.assertEqual(studio.activity.read(user="(schedule)")[0][0]["action"], "record-stop")

    def test_what_was_live_comes_back_when_no_end_was_missed(self):
        now = int(time.time() // 60)
        def comes_back(minutes, prepare=lambda folder: None):
            with tempfile.TemporaryDirectory() as folder:
                self.switched_off(folder, minutes, self.once(now - 9, "live-stop"))
                prepare(Path(folder))
                with self.started(folder) as (_, program):
                    return program.state["destinations"][0]["on"]
        self.assertFalse(comes_back(60))
        self.assertTrue(comes_back(5))                      # the end was kept, and then somebody went live again
        self.assertTrue(comes_back(-180))                   # the clock was wrong when the studio went off
        self.assertTrue(comes_back(60, lambda folder: (folder / "schedule-minute").unlink()))               # the first start of this version
        self.assertTrue(comes_back(60, lambda folder: os.utime(folder / "state.json", (now * 60,) * 2)))    # a version without the file ran since

    def test_what_was_missed_counts_once(self):
        monday = int(time.mktime((2026, 2, 2, 20, 0, 0, 0, 0, -1)) // 60)
        item = {"on": True, "date": "", "target": "", "time": "20:00"}
        daily, weekly, off = {**item, "days": list(range(7)), "action": "record"}, {**item, "days": [1], "action": "live-stop"}, {**item, "days": [1], "action": "live-stop", "on": False}
        found = lambda before, now: schedule.missed([daily, weekly, off], monday + before, monday + now)
        self.assertEqual(found(-1, 0), [weekly])            # a start in this very minute is still on time
        self.assertEqual(found(-1, 1), [daily, weekly])
        self.assertEqual(found(0, 60), [])
        self.assertEqual(found(0, 3 * 24 * 60), [daily])
        self.assertEqual(found(-9 * 24 * 60, 1), [daily, weekly])
        self.assertEqual(schedule.missed([self.once(monday, "live-stop")], monday - 60, monday + 25 * 24 * 60)[0]["action"], "live-stop")

    def test_a_clock_that_is_set_back_does_not_stop_the_schedule(self):
        with tempfile.TemporaryDirectory() as folder:
            studio, now, done = Studio(folder), int(time.time() // 60), []
            studio.state["channels"][0]["schedule"] = [{**self.once(now + 3, "record"), "id": "t1", "date": "", "days": list(range(7))}]
            with mock.patch.object(studio, "command", lambda name, *_, **__: done.append(name)):
                for ahead, minutes, times in ((180, range(now, now + 10), 1), (0, (now + 3, now + 2, now + 2, now + 3, now + 4), 1)):      # a small step does not repeat it
                    done.clear()
                    studio.minute = now + ahead
                    for minute in minutes:
                        studio._keep_schedule(minute)
                    self.assertEqual(done, ["record"] * times)

    def test_every_destination_ends_even_when_one_fails(self):
        with tempfile.TemporaryDirectory() as folder:
            studio, minute = Studio(folder), int(time.time() // 60)
            for number in "12":
                studio.command("destination-save", {"name": number, "platform": "custom", "server": "rtmp://127.0.0.1:9/x", "key": f"abcd{number}"})
            program = studio.state["channels"][0]
            for destination in program["destinations"]:
                destination["on"] = True
            program["schedule"], studio.minute = [{**self.once(minute, "live-stop"), "id": "t1"}], minute - 1
            with mock.patch.object(studio.store, "save", side_effect=OSError(28, "No space left on device")), self.assertLogs("studio", "ERROR"):
                studio._keep_schedule(minute)
            self.assertEqual([item["on"] for item in program["destinations"]], [False, False])


class DiscoverTest(unittest.TestCase):
    def test_cameras_answer_in_their_own_ways(self):
        """One device on this computer that answers over RTSP, and one that answers over ONVIF only."""
        rtsp = socket.create_server(("127.0.0.2", 0))
        self.addCleanup(rtsp.close)
        def serve():
            with contextlib.suppress(OSError):
                while True:
                    connection, _ = rtsp.accept()
                    with connection:
                        connection.recv(4096)
                        connection.sendall(b'RTSP/1.0 401 Unauthorized\r\nWWW-Authenticate: Digest realm="IP Camera(C1234)", nonce="1"\r\n\r\n')
        onvif = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        onvif.bind(("127.0.0.3", 0))
        self.addCleanup(onvif.close)
        def answer():
            question, sender = onvif.recvfrom(65535)
            assert b"NetworkVideoTransmitter" in question
            onvif.sendto(b"<d:Scopes>onvif://www.onvif.org/name/Reolink%20<b> onvif://www.onvif.org/hardware/RLC-810A</d:Scopes>", sender)
        for target in (serve, answer):
            threading.Thread(target=target, daemon=True).start()
        network_of_this = {"127.0.0.1": discover.ipaddress.ip_network("127.0.0.0/29")}
        with mock.patch.object(discover, "own_networks", lambda: network_of_this), mock.patch.object(discover, "RTSP_PORT", rtsp.getsockname()[1]), \
                mock.patch.object(discover, "GROUP", onvif.getsockname()), mock.patch.object(discover, "ANSWER_SECONDS", 1):
            found = {item["address"]: item for item in discover.find({"127.0.0.2"})}
        self.assertEqual(set(found), {"127.0.0.2", "127.0.0.3"})
        self.assertEqual((found["127.0.0.2"]["device"], found["127.0.0.2"]["rtsp"], found["127.0.0.2"]["known"]), ("hikvision", True, True))
        self.assertEqual((found["127.0.0.3"]["device"], found["127.0.0.3"]["model"], found["127.0.0.3"]["rtsp"]), ("reolink", "RLC-810A", False))


class RepairTest(unittest.TestCase):
    @unittest.skipUnless(shutil.which("gpg"), "gpg is not here")
    def test_only_the_expected_key_is_accepted(self):
        with tempfile.TemporaryDirectory() as folder:
            gpg = ["gpg", "--homedir", folder, "--batch", "-q", "--pinentry-mode", "loopback", "--passphrase", ""]
            subprocess.run([*gpg, "--quick-gen-key", "somebody@example.com", "default", "default", "never"], check=True, stderr=subprocess.DEVNULL)
            key = Path(folder) / "key.asc"
            key.write_bytes(subprocess.run([*gpg, "--armor", "--export"], check=True, stdout=subprocess.PIPE).stdout)
            (found,) = repair.fingerprints(key)
            self.assertRegex(found, "^[0-9A-F]{40}$")
            with mock.patch.object(repair.urllib.request, "urlopen", lambda *_, **__: open(key, "rb")), \
                    mock.patch.object(repair, "KEY", Path(folder) / "installed" / "key.asc"), self.assertRaises(SystemExit):
                repair.install()
            self.assertFalse((Path(folder) / "installed").exists())

    @unittest.skipUnless(shutil.which("sshd") or Path("/usr/sbin/sshd").exists(), "sshd is not here")
    def test_passwords_only_from_the_local_network(self):
        with tempfile.TemporaryDirectory() as folder:
            key, config = Path(folder) / "key", Path(folder) / "config"
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key)], check=True)
            (Path(folder) / "ours").write_text(repair.SSH_TEXT)
            config.write_text(f"HostKey {key}\nInclude {folder}/ours\nPasswordAuthentication yes\nPermitRootLogin yes\nKbdInteractiveAuthentication yes\n")
            for address, wanted in (("192.168.1.7", "yes"), ("10.1.2.3", "yes"), ("100.100.1.1", "yes"), ("fe80::1", "yes"), ("8.8.8.8", "no"), ("172.32.0.1", "no"), ("2001:db8::1", "no")):
                found = subprocess.run(["/usr/sbin/sshd", "-T", "-f", str(config), "-C", f"user=a,host=a,addr={address}"],
                                       capture_output=True, text=True, check=True).stdout
                self.assertIn(f"\npasswordauthentication {wanted}\n", found)
                self.assertIn("\npermitrootlogin no\n", found)
                self.assertIn("\nkbdinteractiveauthentication no\n", found)


class UpdaterTest(unittest.TestCase):
    """The root updater, on folders of its own. The studio is a stand-in that is healthy or not."""

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        for name in ("home", "data/updates", "units", "issue"):
            (self.root / name).mkdir(parents=True)
        self.calls, self.healthy = [], True
        for name, value in {"HOME": self.root / "home", "DATA": self.root / "data", "STATUS": self.root / "status" / "status.json",
                            "UNITS": self.root / "units", "COMMAND": self.root / "command", "NETWORK_COMMAND": self.root / "command2", "REPAIR_COMMAND": self.root / "command3", "OWNER": f"{os.getuid()}:{os.getgid()}", "ISSUE": self.root / "issue" / "x.issue",
                            "START_SECONDS": 0, "STEADY_SECONDS": 0, "install_packages": lambda source: None,
                            "systemctl": lambda *words: self.calls.append(words), "as_studio": lambda *words: updater.run(*words),
                            "fetch": self.fetched,
                            "health": lambda: updater.installed() if self.healthy else None}.items():
            patch = mock.patch.object(updater, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        (self.root / "data" / "state.json").write_text("old settings")
        self.trust("geeknet", "spare")
        self.key("stranger")
        patch = mock.patch.object(updater, "SIGNERS", self.root / "signers")
        patch.start()
        self.addCleanup(patch.stop)
        updater.place(self.version("1.0.0"))

    def key(self, name):
        """A key that is made for this test only."""
        path = self.root / f"{name}.key"
        if not path.exists():
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", name, "-f", str(path)], check=True)
        return path

    def trust(self, *names):
        (self.root / "signers").write_text("# a remark\n" + "".join(
            f'geeknet namespaces="{updater.PURPOSE}" {self.key(name).with_suffix(".key.pub").read_text()}' for name in names))

    def sign(self, data, name="geeknet", purpose=updater.PURPOSE):
        return subprocess.run(["ssh-keygen", "-q", "-Y", "sign", "-f", str(self.key(name)), "-n", purpose],
                              input=data, capture_output=True, check=True).stdout

    def fetched(self, name, _limit):
        if name not in self.release:
            raise urllib.error.HTTPError(name, 404, "Not Found", {}, None)
        return self.release[name]

    def version(self, number):
        folder = self.root / number / "geeknet-studio"
        (folder / "studio").mkdir(parents=True)
        (folder / "system").mkdir()
        (folder / "studio" / "__init__.py").write_text(f'VERSION = "{number}"\n')
        (folder / "system" / "geeknet-studio.service").write_text(number)
        return folder

    def offer(self, number, **latest):
        shutil.rmtree(self.root / number, ignore_errors=True)
        with tarfile.open(self.root / "package", "w:gz") as archive:
            archive.add(self.version(number), "geeknet-studio")
        data = (self.root / "package").read_bytes()
        self.release = {updater.PACKAGE: data, "latest.json": json.dumps(
            {"version": number, "sha256": hashlib.sha256(data).hexdigest(), **latest}).encode()}
        self.release["latest.json.sig"] = self.sign(self.release["latest.json"])
        (self.root / "data" / "updates" / "install").touch()

    def result(self):
        return json.loads(updater.STATUS.read_text())

    def test_a_good_version_replaces_the_old_one(self):
        self.offer("1.1.0")
        updater.update()
        self.assertEqual((updater.installed(), self.result()["result"]), ("1.1.0", "installed"))
        self.assertEqual((self.root / "units" / "geeknet-studio.service").read_text(), "1.1.0")
        self.assertFalse((self.root / "data" / "updates" / "install").exists())
        self.assertEqual(sorted(item.name for item in (self.root / "home" / "versions").iterdir()), ["1.0.0", "1.1.0"])

    def test_a_version_that_does_not_work_is_undone_with_its_settings(self):
        self.offer("1.1.0")
        self.healthy = False
        real = updater.systemctl

        def start(*words):
            real(*words)
            if words[0] == "start" and updater.installed() == "1.1.0":
                (self.root / "data" / "state.json").write_text("new settings")
        with mock.patch.object(updater, "systemctl", start), self.assertRaises(updater.Failed):
            updater.update()
        self.assertEqual((updater.installed(), self.result()["result"], self.result()["version"]), ("1.0.0", "failed", "1.1.0"))
        self.assertEqual((self.root / "data" / "state.json").read_text(), "old settings")
        self.assertEqual((self.root / "units" / "geeknet-studio.service").read_text(), "1.0.0")
        self.assertEqual(self.calls[-1], ("start", updater.SERVICE))

    def test_what_is_refused(self):
        for number, latest in (("0.9.0", {}), ("1.0.0", {}), ("1.1.0", {"sha256": "0" * 64}), ("0.9.0", {"version": "1.2.0"})):
            self.offer(number, **latest)
            with self.assertRaises(updater.Failed):
                updater.update()
            self.assertEqual((updater.installed(), self.calls.count(("stop", updater.SERVICE))), ("1.0.0", 0))
            self.assertFalse((self.root / "data" / "updates" / "install").exists())     # or it would start again at once

    def refuses(self, refused=True):
        updater.STATUS.unlink(missing_ok=True)
        (self.root / "data" / "updates" / "install").touch()
        with self.assertRaises(updater.NotSigned if refused else Exception):
            updater.update()
        self.assertEqual((updater.installed(), self.calls), ("1.0.0", [("daemon-reload",)]))     # the studio never stopped
        self.assertEqual([item.name for item in (self.root / "home" / "versions").iterdir()], ["1.0.0"])
        self.assertFalse((self.root / "data" / "updates" / "install").exists())
        self.assertEqual(updater.STATUS.exists(), refused)

    def test_only_what_geeknet_signed_is_installed(self):
        self.offer("1.1.0")
        good = dict(self.release)
        self.offer("1.2.0")
        other = dict(self.release)
        latest, package, signature = "latest.json", updater.PACKAGE, "latest.json.sig"
        for name, release in {
                "no signature": {latest: good[latest], package: good[package]},
                "an empty signature": {**good, signature: b""},
                "not a signature": {**good, signature: b"-----BEGIN SSH SIGNATURE-----\nAAAA\n-----END SSH SIGNATURE-----\n"},
                "everything replaced, and signed by a stranger": {**other, signature: self.sign(other[latest], "stranger")},
                "the signature of another version": {**other, signature: good[signature]},
                "one more character": {**good, latest: good[latest] + b" "},
                "another version number": {**good, latest: good[latest].replace(b"1.1.0", b"9.1.0")},
                "signed by GeekNet for something else": {**good, signature: self.sign(good[latest], purpose="file")}}.items():
            with self.subTest(name):
                self.release = release
                self.refuses()
        with self.subTest("another package"):
            self.release = {**good, package: other[package]}
            self.refuses(refused=False)
        with self.subTest("no keys here"):
            self.release = good
            (self.root / "signers").write_text("# none\n")
            self.refuses()
        self.trust("geeknet", "spare")
        updater.update()
        self.assertEqual((updater.installed(), "refused" in self.result()), ("1.1.0", False))

    def test_a_lower_version_is_refused_though_it_is_signed(self):
        for number in ("0.9.0", "1.0.0"):
            self.offer(number)
            with self.assertRaisesRegex(updater.Failed, "not newer"):
                updater.update()
            self.assertEqual(updater.installed(), "1.0.0")

    def test_no_connection_is_not_a_missing_signature(self):
        self.offer("1.1.0")
        for error in (urllib.error.HTTPError("x", 503, "Busy", {}, None), urllib.error.URLError("no route")):
            def fetch(name, limit, error=error):
                if name.endswith(".sig"):
                    raise error
                return self.fetched(name, limit)
            with mock.patch.object(updater, "fetch", fetch):
                self.refuses(refused=False)

    def test_a_refusal_keeps_what_is_known_about_the_version_before(self):
        self.offer("1.1.0")
        self.healthy = False
        with self.assertRaises(updater.Failed):
            updater.update()
        self.offer("1.2.0")
        del self.release["latest.json.sig"]
        with self.assertRaises(updater.NotSigned):
            updater.update()
        self.assertEqual((self.result()["result"], self.result()["version"]), ("failed", "1.1.0"))
        self.assertGreater(self.result()["refused"], time.time() - 60)

    def test_a_key_is_replaced(self):
        """The first key is lost: the spare signs the version that brings a new one."""
        self.offer("1.1.0")
        self.release["latest.json.sig"] = self.sign(self.release["latest.json"], "spare")
        updater.update()
        self.trust("new", "spare")          # what version 1.1.0 brought
        self.offer("1.2.0")
        with self.assertRaises(updater.NotSigned):
            updater.update()
        for number, name in (("1.2.0", "new"), ("1.3.0", "spare")):
            self.offer(number)
            self.release["latest.json.sig"] = self.sign(self.release["latest.json"], name)
            updater.update()
            self.assertEqual(updater.installed(), number)

    def test_the_files_of_a_release(self):
        """The same on every computer, never without keys, and checked before the studios get them."""
        here, copies = Path(updater.__file__).parent.parent, []
        signers = (self.root / "signers").read_text()
        for name in ("one", "two"):
            copy_ = self.root / name / "geeknet-studio"
            copy_.mkdir(parents=True)
            for item in ("README.md", "install.sh", "release.sh"):
                shutil.copyfile(here / item, copy_ / item)
            shutil.copytree(here / "system", copy_ / "system", ignore=shutil.ignore_patterns("__pycache__"))
            (copy_ / "studio").mkdir()
            (copy_ / "tests").mkdir()
            (copy_ / "studio" / "__init__.py").write_text('VERSION = "1.1.0"\n')
            (copy_ / "system" / "signers").write_text("# none yet\n")
            made = lambda: subprocess.run(["sh", str(copy_ / "release.sh"), str(self.root / name / "out")], capture_output=True, text=True, check=False)
            self.assertIn("no key", made().stderr)
            by_hand = subprocess.run(["sh", str(copy_ / "release.sh"), str(self.root / name / "by-hand"), "by-hand"], capture_output=True, text=True, check=False)
            self.assertEqual((by_hand.returncode, by_hand.stdout), (0, "1.1.0\n"), by_hand.stderr)
            (copy_ / "system" / "signers").write_text(signers)
            (copy_ / "install.sh").chmod(0o600 if name == "one" else 0o664)
            result = made()
            self.assertEqual((result.returncode, result.stdout), (0, "1.1.0\n"), result.stderr)
            copies.append((self.root / name / "out" / updater.PACKAGE).read_bytes())
            self.assertIn(re.sub(r"(....)(?=.)", r"\1-", hashlib.sha256(copies[-1]).hexdigest()[:20]), result.stderr)
            time.sleep(1.1)
        self.assertEqual(*copies)
        release, now = self.root / "one" / "out", self.root / "now.tar.gz"
        with tarfile.open(now, "w:gz") as archive:
            older = self.version("1.0.5")
            (older / "system" / "signers").write_text(signers)
            archive.add(older, "geeknet-studio")
        check = lambda: subprocess.run([sys.executable, "-I", "-B", updater.__file__, "check", str(release), str(now)], capture_output=True, text=True, check=False)
        data = (release / "latest.json").read_bytes()
        for name, words in (("stranger", "not signed by GeekNet"), ("geeknet", "")):
            (release / "latest.json.sig").write_bytes(self.sign(data, name))
            result = check()
            self.assertEqual((result.returncode == 0, words in result.stderr), (not words, True), result.stderr)
        self.assertEqual(result.stdout, "studios with 1.0.5 would install 1.1.0\n")

    def full_disk(self, **programs):
        """Programs that do what the real ones do on a full disk. Each value is the case in which they fail."""
        folder = self.root / "bin"
        folder.mkdir()
        for name, when in programs.items():
            (folder / name).write_text(f"""#!/bin/sh
for last; do :; done
case "$*" in {when}) [ -d "$last" ] && last="$last/state.json"; [ {name} = cp ] && printf 'old se' > "$last"; echo "{name}: No space left on device" >&2; exit 1;; esac
exec {shutil.which(name)} "$@"
""")
            (folder / name).chmod(0o755)
        patch = mock.patch.dict(os.environ, {"PATH": f"{folder}:{os.environ['PATH']}"})
        patch.start()
        self.addCleanup(patch.stop)

    def settings(self):
        return {path.name: path.read_text() for path in (self.root / "data").glob("*.json")}

    def test_settings_that_cannot_be_copied_are_left_alone(self):
        self.offer("1.1.0")
        self.healthy = False
        (self.root / "data" / "users.json").write_text("users")         # copied after the one that fails
        (self.root / "data" / "before-update").mkdir()
        (self.root / "data" / "before-update" / "state.json").write_text("from an earlier update")
        self.full_disk(cp="*state.json*")
        with self.assertRaises(updater.Failed):
            updater.update()
        self.assertEqual(self.settings(), {"state.json": "old settings", "users.json": "users"})
        self.assertEqual((updater.installed(), self.calls[-1]), ("1.0.0", ("start", updater.SERVICE)))

    def test_the_studio_starts_again_when_its_settings_cannot_be_returned(self):
        self.offer("1.1.0")
        self.healthy = False
        self.full_disk(cp="*before-update/state.json*", mv="*.back*")
        with self.assertRaises(updater.Failed):
            updater.update()
        self.assertEqual(self.settings(), {"state.json": "old settings"})
        self.assertEqual((updater.installed(), self.calls[-1]), ("1.0.0", ("start", updater.SERVICE)))

    def test_without_room_nothing_is_stopped(self):
        self.offer("1.1.0")
        with mock.patch.object(shutil, "disk_usage", return_value=shutil._ntuple_diskusage(10 ** 9, 10 ** 9, 10 ** 7)), self.assertRaises(updater.Failed):
            updater.update()
        self.assertEqual((updater.installed(), self.calls.count(("stop", updater.SERVICE))), ("1.0.0", 0))
        self.assertFalse(updater.STATUS.exists())       # the version is not at fault, and is offered again


if __name__ == "__main__":
    unittest.main()
