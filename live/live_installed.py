"""The same call, with the studio as a customer has it: installed, as a service, used only through its web address."""
import json, os, re, ssl, struct, subprocess, sys, threading, time, urllib.error, urllib.request
sys.path[:0] = ["."]
from studio.store import totp
BASE, OPEN = "https://127.0.0.1:8480/api/", ssl._create_unverified_context()      # its own certificate, on this computer
cookie, state = "", {}
def request(path, body=None):
    made = urllib.request.Request(BASE + path, None if body is None else json.dumps(body).encode(), {"Content-Type": "application/json", "Cookie": cookie})
    try: return urllib.request.urlopen(made, timeout=30, context=OPEN)
    except urllib.error.HTTPError as error: raise SystemExit(f"{path}: {error.code} {error.read()[:200]}")
def follow():
    with request("stream") as stream:
        while head := stream.read(1):
            name = stream.read(head[0]).decode(); body = stream.read(struct.unpack(">I", stream.read(4))[0])
            if name in ("state", "levels"): state[name] = json.loads(body)
            if name == "levels": loud.append(state["levels"].get("program", -99))
loud = []
def until(what, seconds, words):
    end = time.time() + seconds
    while time.time() < end:
        if what(): return print("ok:", words, flush=True)
        time.sleep(0.3)
    source = next((s for s in state.get("state", {}).get("sources", []) if s["kind"] == "guest"), None)
    print("NEVER:", words, source and [source["status"], source["error"], source["guest"]["room"]], flush=True); os._exit(1)
code = re.search(r"Setup code:\s+(\S+)", open("/run/geeknet-studio/console.issue").read())[1]
account = {"name": "tester", "password": os.urandom(12).hex()}
request("setup", {**account, "code": code}).read()
first = json.load(request("login", account))
answer = request("login", {"ticket": first["ticket"], "code": totp(first["secret"], int(time.time()) // 30)}); cookie = answer.headers["Set-Cookie"].split(";")[0]
threading.Thread(target=follow, daemon=True).start()
until(lambda: "state" in state, 20, "signed in")
print("studio", state["state"]["support"]["number"] if "number" in state["state"]["support"] else "", flush=True)
request("source-save", {"name": "Guest", "kind": "guest"}).read()
guest = lambda: next(s for s in state["state"]["sources"] if s["kind"] == "guest")
until(lambda: any(s["kind"] == "guest" for s in state["state"]["sources"]), 20, "a guest source")
until(lambda: guest()["guest"]["room"], 500, "approved by the makers, room open")
for mode in ("all", "relay"):
    browser = subprocess.Popen(["node", "live/live_guest.mjs", guest()["guest"]["link"], mode])
    until(lambda: guest()["guest"]["waiting"], 60, "the guest asks")
    identifier = guest()["id"]; request("guest", {"id": identifier, "action": "admit", "guest": guest()["guest"]["waiting"][0]["id"]}).read(); start = time.time()
    until(lambda: guest()["status"] == "online", 40, mode + " call has a picture"); print("after", round(time.time() - start, 1), "s", flush=True)
    for name, body in (("preview", {"id": identifier}), ("cut", {}), ("audio", {"id": identifier, "mode": "on"})): request(name, body).read()
    loud.clear(); time.sleep(6); print(mode, "loudest on Program:", max(loud), "dB", flush=True)
    browser.wait(60); until(lambda: guest()["status"] == "waiting", 40, "the guest left")
os._exit(0)
