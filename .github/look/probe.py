"""What a browser does with a computer whose certificate nobody signed, after its warning was accepted: a page that tries
it and tells; and at /studio one that opens the studio for somebody who has signed in already.
python3 probe.py CERTIFICATE KEY PORT READY"""

import base64
import hashlib
import io
import json
import math
import struct
import ssl
import sys
import time
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PAGE = """<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Checks</title>
<body style="font: 20px sans-serif; margin: 2rem">
<button id="start" style="font: inherit; padding: 1rem 2rem">Start the checks</button>
<p><a href="/sound.wav?for=download" download="sound.wav">Keep the file</a></p>
<pre id="said" style="white-space: pre-wrap"></pre>
<script>
const found = {}, wait = (time) => new Promise((done) => setTimeout(done, time));
const tell = (name, value) => { found[name] = value; document.getElementById("said").textContent = JSON.stringify(found, null, 1); fetch("/found", { method: "POST", body: JSON.stringify({ [name]: value }) }); };
const most = (time, promise) => Promise.race([promise, wait(time).then(() => "nothing in " + time + " ms")]);
tell("browser", [navigator.userAgent, "secure " + isSecureContext, "fingers " + navigator.maxTouchPoints, innerWidth + "x" + innerHeight, devicePixelRatio, "coarse " + matchMedia("(pointer: coarse)").matches].join(" | "));
onerror = (what) => tell("error on the page", String(what));
(async () => {
  tell("socket", await most(8000, new Promise((done) => { const began = performance.now(), line = new WebSocket("wss://" + location.host + "/live"); line.onmessage = (event) => done("heard " + event.data); line.onclose = (event) => done("closed " + event.code + " after " + Math.round(performance.now() - began) + " ms"); })));
  tell("events", await most(8000, new Promise((done) => { const began = performance.now(), times = [], line = new EventSource("/hear"); line.onmessage = () => { times.push(Math.round(performance.now() - began)); if (times.length === 10) { line.close(); done("heard at " + times.join(" ")); } }; line.onerror = () => { line.close(); done("error after " + times.length); }; })));
  tell("requests", await most(8000, (async () => { const began = performance.now(); for (let count = 0; count < 20; count += 1) await fetch("/found", { method: "POST", body: "{}" }); return Math.round((performance.now() - began) / 20 * 10) / 10 + " ms for one"; })()));
})();
const blob = fetch("/sound.wav?for=blob").then((answer) => answer.blob()).then((data) => { const player = new Audio(URL.createObjectURL(data)); return player; });
let ready = null; blob.then((player) => { ready = player; tell("blob", "there"); }, (error) => tell("blob", String(error)));
const hears = async (name, player) => {
  const events = []; for (const one of ["loadedmetadata", "canplay", "playing", "stalled", "suspend", "error", "ended"]) player.addEventListener(one, () => events.push(one));
  const said = player.play().then(() => "plays", (error) => "refused: " + error.name + " " + error.message);
  const what = await most(6000, said); await wait(1200);
  tell(name, what + "; at " + player.currentTime.toFixed(2) + " of " + player.duration + "; error " + (player.error ? player.error.code + " " + player.error.message : "none") + "; " + events.join(" "));
};
document.getElementById("start").onclick = () => {
  const context = new AudioContext();
  hears("audio, by its address", new Audio("/sound.wav?for=audio"));
  if (ready) hears("audio, from memory", ready);
  context.resume().then(async () => { const data = await (await fetch("/sound.wav?for=context")).arrayBuffer(); const sound = await context.decodeAudioData(data); tell("audio context", context.state + ", " + sound.duration + " s"); }, (error) => tell("audio context", String(error)));
};
</script>"""


LIGHT = """<p><button id="light" style="font: 30px sans-serif">Keep the light</button></p><script>
const tell = (name, value) => fetch("/found", { method: "POST", body: JSON.stringify({ [name]: value }) });
const keep = async (name) => { try { const lock = await navigator.wakeLock.request("screen"); await tell(name, "the screen stays on: " + !lock.released); await lock.release(); } catch (error) { await tell(name, error.name + " " + error.message); } };
tell("light", "secure " + isSecureContext + ", known " + ("wakeLock" in navigator));
keep("light before a touch");
// A sound for which the answer takes long: does it begin?
const later = async (name, seconds, resumes) => {
  const context = new AudioContext({ sampleRate: 48000 });
  if (resumes) context.resume().catch((error) => tell(name + ", asked in the touch", error.name));
  const data = await (await fetch("/late?" + seconds)).arrayBuffer(), buffer = context.createBuffer(1, 48000, 48000), source = context.createBufferSource();
  source.buffer = buffer; source.loop = true; source.connect(context.destination); source.start();
  const before = context.currentTime;
  await new Promise((done) => setTimeout(done, 1500));
  await tell(name, context.state + ", " + (context.currentTime - before).toFixed(2) + " seconds on after 1.5; the answer took " + seconds);
};
document.getElementById("light").onclick = () => {
  keep("light in a touch");
  tell("sound", "audioSession " + navigator.audioSession?.type);
  later("sound, soon", 0, false); later("sound, soon, resumed", 0, true); later("sound, late", 6, false); later("sound, late, resumed", 6, true);
};
</script>"""


def tone():
    out = io.BytesIO()
    with wave.open(out, "wb") as file:
        file.setnchannels(1), file.setsampwidth(2), file.setframerate(48000)
        file.writeframes(b"".join(struct.pack("<h", int(6000 * math.sin(index * 440 * 2 * math.pi / 48000))) for index in range(48000 * 6)))
    return out.getvalue()


SOUND = tone()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *what):
        pass

    def say(self, *what):
        print("PROBE", *what, flush=True)

    def answer(self, body, kind="text/html; charset=utf-8", status=200, **more):
        self.send_response(status)
        for name, value in {"Content-Type": kind, "Content-Length": len(body), **{key.replace("_", "-"): value for key, value in more.items()}}.items():
            self.send_header(name, str(value))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/":
            self.say("page", self.headers.get("User-Agent"))
            self.answer(PAGE.encode())
        elif path == "/studio":
            self.say("studio")
            place = f"https://{self.headers['Host'].split(':')[0]}:8490/"
            self.answer(f'<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Door</title><body style="margin: 4rem"><a href="{place}" style="font: 30px sans-serif">Open the studio</a>{LIGHT}'.encode(),
                        Set_Cookie=f"{COOKIE}; HttpOnly; SameSite=Strict; Path=/; Max-Age=43200; Secure")
        elif path == "/late":
            time.sleep(float(self.path.split("?")[1]))
            self.answer(b"0" * 1000)
        elif path == "/live":
            self.say("asked for the socket")
            key = base64.b64encode(hashlib.sha1((self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
            self.wfile.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {key}\r\n\r\n".encode() + b"\x81\x05hello")
            time.sleep(3)
            self.close_connection = True
        elif path == "/hear":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            for count in range(40):
                part = f"data: {count}\n\n".encode()
                self.wfile.write(f"{len(part):x}\r\n".encode() + part + b"\r\n")
                time.sleep(0.04)
            self.wfile.write(b"0\r\n\r\n")
        elif path == "/sound.wav":
            asked = self.headers.get("Range")
            self.say(self.path, "range", asked, "|", self.headers.get("User-Agent"))
            if asked:
                first, last = asked.removeprefix("bytes=").split("-")
                first, last = int(first), min(int(last or len(SOUND) - 1), len(SOUND) - 1)
                self.answer(SOUND[first:last + 1], "audio/wav", 206, Accept_Ranges="bytes", Content_Range=f"bytes {first}-{last}/{len(SOUND)}")
            else:
                self.answer(SOUND, "audio/wav", Accept_Ranges="bytes")
        else:
            self.answer(b"", status=404)

    def do_POST(self):
        said = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        for name, value in said.items():
            self.say(f"FOUND {name}: {value}")
        self.answer(b"{}", "application/json")


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, address):
        error = sys.exc_info()[1]
        print("PROBE", type(error).__name__, error, flush=True)


if __name__ == "__main__":
    certificate, key, port, ready = sys.argv[1:]
    COOKIE = json.load(open(ready))["cookie"]
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certificate, key)
    server = Server(("0.0.0.0", int(port)), Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    print("PROBE ready", flush=True)
    server.serve_forever()
