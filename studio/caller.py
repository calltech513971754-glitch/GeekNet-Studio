"""The call with a remote guest, in a process of its own, for guests.py: caller.py PICTURES SOUND BACK

The arguments are file descriptors: the guest's pictures (yuv420p of the wanted size) and sound (48 kHz
stereo, 16 bits) go out through the first two, and what the guest sees and hears comes in through the
third, in parts of one letter (V or A), a 32-bit length and the data. Standard input: lines of JSON. The
first says where to connect; the later ones are admit, refuse, hang up and whether the guest is on air.
Standard output: lines of JSON about what happens in the room.

The guest and the studio find each other in a room of cloud/worker.js. Pictures and sound go directly
between them, encrypted (WebRTC), or through a TURN server that cannot read them. No call is made
before a producer admits the guest."""

import asyncio
import contextlib
import fractions
import json
import logging
import os
import struct
import sys
import threading

import av
import numpy as np
import websockets
from aiortc import RTCConfiguration, RTCIceServer, RTCPeerConnection, RTCSessionDescription
from aiortc.mediastreams import MediaStreamError, MediaStreamTrack

BACK_SIZE = (640, 360)
SOUND_SAMPLES = 960             # one Opus packet, 20 ms
GONE, LEFT = 15, 3              # seconds without sound or picture before the guest counts as gone; less after leaving the room
ICE_WAIT = 25


def tell(**words):
    print(json.dumps(words), flush=True)


class Back(MediaStreamTrack):
    """What the studio sends to the guest. The studio sets the pace."""

    def __init__(self, kind):
        super().__init__()
        self.kind, self.time = kind, 0
        self.waiting = asyncio.Queue(2 if kind == "video" else 25)

    def give(self, item):
        if self.waiting.full():
            self.waiting.get_nowait()
        self.waiting.put_nowait(item)

    async def recv(self):
        if self.readyState != "live":
            raise MediaStreamError
        when, data = await self.waiting.get()
        if self.kind == "video":
            width, height = BACK_SIZE
            frame = av.VideoFrame.from_ndarray(np.frombuffer(data, np.uint8).reshape(height * 3 // 2, width), "yuv420p")
            frame.pts, frame.time_base = int(when * 90000), fractions.Fraction(1, 90000)
        else:
            frame = av.AudioFrame.from_ndarray(np.frombuffer(data, np.int16).reshape(1, -1), "s16", "stereo")
            frame.sample_rate, frame.pts, frame.time_base = 48000, self.time, fractions.Fraction(1, 48000)
            self.time += SOUND_SAMPLES
        return frame


class Writer(threading.Thread):
    """Writes the newest item and forgets those it had no time for, so that nothing waits for the reader."""

    def __init__(self, descriptor):
        super().__init__(daemon=True)
        self.pipe, self.item, self.ready = os.fdopen(descriptor, "wb", buffering=0), None, threading.Event()

    def give(self, item):
        self.item = item
        self.ready.set()

    def run(self):
        while self.ready.wait():
            self.ready.clear()
            data = memoryview(self.item)
            while data:
                data = data[self.pipe.write(data):]


def fitted(frame, width, height):
    """The whole picture inside the wanted size, on black. A telephone that turns changes its shape."""
    scale = min(width / frame.width, height / frame.height)
    inner = max(2, round(frame.width * scale / 2) * 2), max(2, round(frame.height * scale / 2) * 2)
    left, top = (width - inner[0]) // 4 * 2, (height - inner[1]) // 4 * 2
    picture = frame.reformat(*inner, "yuv420p").to_ndarray()
    if inner == (width, height):
        return picture
    whole = np.empty((height * 3 // 2, width), np.uint8)
    whole[:height], whole[height:] = 16, 128
    whole[top:top + inner[1], left:left + inner[0]] = picture[:inner[1]]
    # The two color planes follow each other, each half as wide, two of their rows in one row here.
    for plane in range(2):
        source = picture[inner[1]:].reshape(2, inner[1] // 2, inner[0] // 2)[plane]
        target = whole[height:].reshape(2, height // 2, width // 2)[plane]
        target[top // 2:top // 2 + inner[1] // 2, left // 2:left // 2 + inner[0] // 2] = source
    return whole


def servers(found):
    """The library uses one server of each kind, and understands those that work over UDP."""
    result = []
    for item in found if isinstance(found, list) else []:
        urls = item.get("urls") or []
        for url in [urls] if isinstance(urls, str) else urls:
            kind = url.partition(":")[0]
            if kind == "stun" or kind == "turn" and "transport=tcp" not in url and ":53" not in url.replace(":5349", ""):
                if not any(kind == other.urls.partition(":")[0] for other in result):
                    result.append(RTCIceServer(url, item.get("username"), item.get("credential")))
    return result


class Caller:
    def __init__(self, settings, pictures, sound, back):
        self.settings = settings
        self.pictures, self.sound = Writer(pictures), os.fdopen(sound, "wb", buffering=0)
        self.pictures.start()
        self.back = back
        self.socket = self.connection = self.guest = self.state = None
        self.tracks, self.tasks = {}, set()
        self.received, self.patience = 0.0, GONE

    def later(self, work):
        task = asyncio.ensure_future(work)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)

    async def say(self, **words):
        if self.socket:
            with contextlib.suppress(websockets.ConnectionClosed):
                await self.socket.send(json.dumps(words))

    # ---------------------------------------------------------------- the room

    async def room(self):
        """Stays in the room for as long as the studio wants."""
        settings, pause = self.settings, 1
        while True:
            try:
                async with websockets.connect(f"{settings['cloud'].replace('http', 'ws', 1)}/room/{settings['room']}/studio", max_size=100_000, open_timeout=20,
                                              extra_headers={"Authorization": f"Studio {settings['number']}:{settings['key']}"}, user_agent_header="geeknet-studio") as self.socket:
                    pause = 1
                    tell(room=True)
                    if self.state:
                        await self.say(**self.state)
                    async for message in self.socket:
                        await self.message(json.loads(message))
            except websockets.InvalidStatusCode as error:
                tell(room=False, error="guest_not_approved" if error.status_code == 403 else "guest_offline")
            except (OSError, asyncio.TimeoutError, websockets.WebSocketException, ValueError) as error:
                logging.warning("the room: %s", type(error).__name__)
                tell(room=False, error="guest_offline")
            self.socket = None
            await asyncio.sleep(pause)
            pause = min(pause * 2, 60)

    async def message(self, message):
        kind, guest = message.get("type"), str(message.get("guest"))
        if kind == "knock":
            tell(knock=guest, name=str(message.get("name"))[:40])
        elif kind == "leave":
            tell(leave=guest)
            if guest == self.guest:         # a call can outlive the room, for example when the server restarts
                self.patience = LEFT
                if not self.connection:
                    await self.hang_up()
        elif kind == "ice" and guest == self.guest:
            self.ice = servers(message.get("ice"))
        elif kind == "offer" and guest == self.guest and isinstance(message.get("sdp"), str):
            self.later(self.answer(guest, message["sdp"]))

    async def answer(self, guest, offer):
        try:
            connection = await self.call(guest, offer)
        except Exception as error:      # whatever a stranger's browser may send
            logging.warning("the call could not start: %s", type(error).__name__)
            tell(error="guest_failed")
            await self.hang_up()
            return
        await self.say(type="answer", guest=guest, sdp=connection.localDescription.sdp)

    # ---------------------------------------------------------------- the call

    async def call(self, guest, offer):
        await self.end_call()
        connection = self.connection = RTCPeerConnection(RTCConfiguration(self.ice))
        self.received = 0.0

        @connection.on("track")
        def on_track(track):
            self.later(self.receive(connection, track))

        @connection.on("connectionstatechange")
        async def on_change():
            if connection is not self.connection:
                return
            if connection.connectionState == "connected":
                tell(guest=guest)
            elif connection.connectionState in ("failed", "closed"):
                await self.hang_up()

        self.tracks = {kind: Back(kind) for kind in ("video", "audio")}
        await connection.setRemoteDescription(RTCSessionDescription(offer, "offer"))
        for transceiver in connection.getTransceivers():
            if transceiver.kind in self.tracks and not transceiver.sender.track:
                transceiver.sender.replaceTrack(self.tracks[transceiver.kind])
                transceiver.direction = "sendrecv"
        await connection.setLocalDescription(await connection.createAnswer())
        self.later(self.watch(connection))
        return connection

    async def watch(self, connection):
        """The library notices only slowly that the other side is gone."""
        clock = asyncio.get_running_loop().time
        started = clock()
        while connection is self.connection:
            await asyncio.sleep(0.5)
            if connection is not self.connection:
                return
            if not self.received and clock() - started > ICE_WAIT:
                tell(error="guest_failed")
                await self.hang_up()
            elif self.received and clock() - self.received > self.patience:
                await self.hang_up()

    async def receive(self, connection, track):
        size = self.settings["width"], self.settings["height"]
        resampler = av.AudioResampler("s16", "stereo", 48000)
        loop = asyncio.get_running_loop()
        with contextlib.suppress(MediaStreamError):
            while connection is self.connection:
                frame = await track.recv()
                self.received = loop.time()
                if track.kind == "video":
                    self.pictures.give((await loop.run_in_executor(None, fitted, frame, *size)).tobytes())
                else:
                    for part in resampler.resample(frame):
                        self.sound.write(part.to_ndarray().tobytes())

    async def end_call(self):
        connection, self.connection = self.connection, None
        if connection:
            await connection.close()
        for track in self.tracks.values():
            track.stop()
        self.tracks = {}

    async def hang_up(self):
        guest, self.guest = self.guest, None
        await self.end_call()
        if guest:
            await self.say(type="refuse", guest=guest)
            tell(left=guest)

    # ---------------------------------------------------------------- the studio

    async def commands(self, reader):
        while line := await reader.readline():
            request = json.loads(line)
            if "admit" in request:
                if self.guest != request["admit"]:
                    await self.hang_up()
                self.guest, self.ice, self.patience = request["admit"], [], GONE
                await self.say(type="admit", guest=self.guest)
            elif "refuse" in request:
                await self.say(type="refuse", guest=request["refuse"])
            elif "hang_up" in request:
                await self.hang_up()
            elif "on_air" in request:
                self.state = {"type": "state", "on_air": request["on_air"]}
                await self.say(**self.state)

    async def listen_back(self):
        """What the studio sends to the guest. It is read also when there is nobody to send it to."""
        reader = await self.pipe(self.back)
        loop, sound = asyncio.get_running_loop(), b""
        while True:
            kind, length = struct.unpack("<cI", await reader.readexactly(5))
            data = await reader.readexactly(length)
            if not self.tracks:
                sound = b""
            elif kind == b"V":
                self.tracks["video"].give((loop.time(), data))
            else:
                sound += data
                while len(sound) >= SOUND_SAMPLES * 4:
                    self.tracks["audio"].give((0, sound[:SOUND_SAMPLES * 4]))
                    sound = sound[SOUND_SAMPLES * 4:]

    @staticmethod
    async def pipe(descriptor):
        reader = asyncio.StreamReader(limit=2 ** 20)
        await asyncio.get_running_loop().connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), os.fdopen(descriptor, "rb", buffering=0))
        return reader

    async def run(self, reader):
        """Ends when the studio closes the pipes."""
        jobs = [asyncio.ensure_future(job) for job in (self.commands(reader), self.listen_back(), self.room())]
        done, _ = await asyncio.wait(jobs, return_when=asyncio.FIRST_COMPLETED)
        await self.hang_up()
        for job in done:
            job.result()


async def main(*descriptors):
    reader = await Caller.pipe(0)
    settings = json.loads(await reader.readline())
    with contextlib.suppress(asyncio.IncompleteReadError):
        await Caller(settings, *map(int, descriptors)).run(reader)


if __name__ == "__main__":
    logging.basicConfig(level=logging.WARNING, format="%(message)s")
    logging.getLogger("libav").setLevel(logging.CRITICAL)
    asyncio.run(main(*sys.argv[1:]))
    os._exit(0)         # a writer may still wait for a reader that is gone
