"""A studio with something in it for somebody who looks at it in Safari and on an iPad, and what it hears meanwhile.
python3 prepare.py PROGRAM FOLDER ADDRESS"""

import atexit
import json
import math
import os
import re
import struct
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[2] / "recording-studio/tests"))
from client import Client
from test_whole import style_file

PROGRAM, FOLDER = sys.argv[1], Path(sys.argv[2])
PASSWORD, RATE = "a password for tests", 48_000


def say(*words):
    print(time.strftime("%H:%M:%S"), "STUDIO", *words, flush=True)


def tone(seconds, *pitches):
    count = int(seconds * RATE)
    data = b"".join(struct.pack("<h", int(sum(9000 / len(pitches) * math.sin(index * pitch * 2 * math.pi / RATE) * math.exp(-5 * (index % (RATE // 2)) / RATE) for pitch in pitches))) for index in range(count))
    return b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, RATE, RATE * 2, 2, 16) + b"data" + struct.pack("<I", len(data)) + data


settings = {**os.environ, "GEEKNET_RECORDING_DATA": str(FOLDER / "data"), "GEEKNET_TEST_CARD": "1"}
FOLDER.mkdir(parents=True, exist_ok=True)
subprocess.run([PROGRAM, "network", "on"], env=settings, check=True)
output = open(FOLDER / "output.txt", "wb")
studio = subprocess.Popen([PROGRAM, "run"], env=settings, stdout=output, stderr=subprocess.STDOUT)
atexit.register(studio.terminate)
admin = Client("http://localhost:8490")
for _ in range(300):
    try:
        admin.get("setup")
        break
    except OSError:
        time.sleep(0.2)
code = re.search(r"Setup code: (\S+)", (FOLDER / "output.txt").read_text())[1]
admin.set_up(code, "admin", PASSWORD)
admin.until(lambda state: "test" in [card["id"] for card in state["whole"]["cards"] or []], 120, "the list of cards")
admin.do("card", input="test", output="test", buffer=256)
admin.until(lambda state: (state["whole"]["card"] or {}).get("output") == "test", 60, "the card for tests")
admin.do("phones", phones={**admin.whole()["phones"], "output": 2, "talk": 3})
admin.post("users", {"do": "add", "name": "tablet", "password": PASSWORD, "role": "engineer"})
tablet = Client(f"https://{sys.argv[3]}:8490").sign_in("tablet", PASSWORD)
admin.upload("library-file", tone(6, 220, 330), name="עוד, לה 3.wav")
admin.upload("library-file", tone(3, 440), name="Kanun 440 take with a rather long name.wav")
drums = [(beat * 384 + 192 * (key == 42), 10, key, 100, 90) for key, beats in ((36, (0, 2)), (38, (1, 3)), (42, (0, 1, 2, 3))) for beat in beats]
style = style_file([("i1cv1", 1, drums), ("v1cv1", 1, [*drums, (0, 9, 36, 100, 700), (768, 9, 43, 90, 700), (0, 12, 60, 80, 300), (0, 12, 64, 80, 300)]), ("e1cv1", 1, drums)])
admin.upload("library-file", style, name="ערב חאפלה.mid")
admin.do("create", name="ליל אהבה", client="להקת הגליל", rate=RATE, tempo=90, beats=4)
admin.do("desk", desk={**admin.whole()["desk"], "count_in": 0, "click": False})
for name, inputs in (("סמיר, קול ראשי", [0]), ("עוד", [100, 101]), ("להקה עם שם ארוך במיוחד", [102, 103])):
    admin.do("add_track", name=name)
    track = admin.project()["tracks"][-1]
    admin.do("track", track=track["id"], name=name, inputs=inputs, armed=True, monitor=False)
line = admin.live()
line.say({"play": "start", "part": "one"})
admin.do("record", **{"from": 0})
admin.until(lambda state: state["now"].get("recording") and state["now"]["position"] > 0, 30, "a recording")
for key in (62, 65, 69, 74):  # while it is recorded, because only that is kept as notes
    line.say({"play": "on", "key": key, "strength": 0.8})
    time.sleep(1.1)
    line.say({"play": "off", "key": key})
    time.sleep(0.4)
admin.do("stop")
admin.until(lambda state: not state["recording"], 15, "the end of the recording")
line.say({"play": "stop"})
line.close()
for track in admin.project()["tracks"]:
    admin.do("track", track=track["id"], name=track["name"], inputs=track["inputs"], armed=False, monitor=False)
admin.do("export", stems=False, format="wav", peak=-1)
admin.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working", 120, "an export")
say("messages", admin.whole()["notes"])
say("recordings with notes", [track["name"] for track in admin.project()["tracks"] if any(take.get("notes") for take in track["takes"])])
(FOLDER / "ready.json").write_text(json.dumps({"cookie": tablet.cookie}))
say("ready")

before, loud, said, strips, flags, song, known = None, 0.0, 0.0, None, None, None, {item["id"] for item in admin.get("library")["items"]}
while not (FOLDER / "stop").exists():
    try:
        now, project = admin.state()["now"], admin.project()
        strips_now = [[track["name"], track["strip"]["volume"], track["strip"]["pan"]] for track in project["tracks"]]
    except OSError as error:
        say("no answer", error)
        time.sleep(1)
        continue
    if song != project["name"]:
        song = project["name"]
        say("the song", song)
    for item in admin.get("library")["items"]:
        if item["id"] not in known:
            known.add(item["id"])
            parts = admin.post("rhythm", {"do": "open", "data": list(admin.get(f"library/{item['id']}"))})["parts"]
            say("a new rhythm in the library:", item["about"]["name"], [(part["name"], sorted(note[:4] for note in part["notes"] if note[1] == 10)) for part in parts])
    if strips != strips_now:
        strips = strips_now
        say("volumes and sides", json.dumps(strips, ensure_ascii=False))
    if flags != (flags_now := {name: now.get(name) for name in ("playing", "talking", "recording")}):
        flags = flags_now
        say(json.dumps(flags))
    loud = max(loud, *now["mix"]) if now.get("mix") else loud
    if time.monotonic() - said > 1 and round(loud, 3) != before:
        say("mix", round(loud, 3))
        before, said = round(loud, 3), time.monotonic()
        loud = 0.0
    time.sleep(0.1)
studio.terminate()
say("end", studio.wait(30))
