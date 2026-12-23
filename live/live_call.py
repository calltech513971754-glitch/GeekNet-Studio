"""One real call through the real server: a studio, a guest in Chrome, first directly and then through the relay."""
import json, os, subprocess, sys, time
sys.path[:0] = ["tests", "system", "."]
from studio import office
LIVE = os.environ.get("CLOUD") or office.CLOUD
import numpy as np
import test_studio as T
if hasattr(T, "setUpModule"): T.setUpModule()
S = T.StudioTest; S.setUpClass(); studio = S.studio
office.CLOUD = LIVE
print("studio", studio.support.number, flush=True)
end = time.time() + 900
while not studio.office.approved and time.time() < end:
    try: studio.office.beat()
    except Exception as error: print("beat", type(error).__name__, error, flush=True)
    time.sleep(0 if studio.office.approved else 5)
assert studio.office.approved, "nobody approved"
print("approved", flush=True)
S.command("source-save", {"name": "Guest", "kind": "guest"})
source = studio.state["sources"][-1]; worker = studio.workers[source["id"]]
assert T.wait_for(lambda: worker.room, 30), worker.error
print("room open", flush=True)
from studio import guests
failed = 0
for mode in ("all", "relay"):
    guest = subprocess.Popen(["node", os.path.join(os.path.dirname(os.path.abspath(__file__)), "live_guest.mjs"), guests.link(source), mode])
    try:
        assert T.wait_for(lambda: worker.waiting, 60), "nobody asked"
        S.command("guest", {"id": source["id"], "action": "admit", "guest": next(iter(worker.waiting))}); asked = time.time()
        assert T.wait_for(lambda: worker.current() is not None, 40), f"no picture, {worker.status()}"
        print(mode, "first picture after", round(time.time() - asked, 1), "s", flush=True)
        S.command("preview", {"id": source["id"]}); S.command("cut"); S.command("audio", {"id": source["id"], "mode": "on"})
        S.channel.mixer.take_levels(); seen, last, loud, start = 0, None, [], time.time()
        while time.time() - start < 10:
            frame = worker.current()
            if frame is not None and frame is not last: seen, last = seen + 1, frame
            if len(loud) < time.time() - start: loud.append(round(S.channel.mixer.take_levels().get("program", -99)))
            time.sleep(0.01)
        print(mode, "pictures a second", round(seen / 10, 1), "size", last.shape, "contrast", int(np.std(last)), "sound dB", loud, flush=True)
    except AssertionError as error:
        failed += 1; print(mode, "FAILED:", error, flush=True)
    guest.wait(60); T.wait_for(lambda: worker.status() == "waiting", 25); print(mode, "after:", worker.status(), flush=True)
try: studio.office.beat(off=True)
except Exception: pass
S.tearDownClass(); os._exit(failed)
