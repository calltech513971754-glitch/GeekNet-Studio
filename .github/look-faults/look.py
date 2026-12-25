"""Shows the page of faults in a real Chrome, with made-up data, and prints the pictures."""
import base64, pathlib, subprocess, sys
web = pathlib.Path("studio/web"); html = (web / "index.html").read_text()
STUB = '''<script>
const q = new URLSearchParams(location.search.slice(1) || location.hash.slice(1));
localStorage.setItem("language", q.get("l")); localStorage.setItem("theme", q.get("t")); localStorage.setItem("seen_version", "0.15.0");
window.sent = null;
window.fetch = async (u, o) => { if (u === "/api/setup") return { json: async () => ({ needed: false }) };
  if (u.startsWith("/api/stream")) return new Promise(() => {}); window.sent = JSON.parse(o.body); return { ok: true, status: 200, json: async () => ({ number: 7 }) }; };
</script>'''
DRIVE = '''<script>
(async () => { await new Promise((r) => setTimeout(r, 200));
state = { version: "0.15.0", channel: "", channels: [], me: { name: "yosef", role: "admin" }, sources: [], scenes: [], destinations: [], library: [], background: {}, recording: { on: false }, time: 1.798e9,
 support: { number: "GS-AAAA-BBBB-CCCC", reports: [{ id: "1", time: 1.798e9, user: "yosef", text: "[improvement] A button between two cameras", number: 5, version: "0.15.0" }, { id: "2", time: 1.798e9, user: "", text: "[automatic] ValueError", number: null, version: "0.15.0" }] } };
show("faults");
const shot = async (color, w, hh) => { const c = h("canvas", { width: w, height: hh }), x = c.getContext("2d"); x.fillStyle = color; x.fillRect(0, 0, w, hh); return new Promise((r) => c.toBlob(r, "image/png")); };
const files = [new File([await shot("#285", 1600, 900)], "a.png", { type: "image/png" }), new File([await shot("#a43", 700, 1000)], "b.png", { type: "image/png" })];
const f = document.querySelector("input[type=file]"), d = new DataTransfer(); files.forEach((x) => d.items.add(x)); f.files = d.files; f.dispatchEvent(new Event("change"));
await new Promise((r) => setTimeout(r, 600));
if (q.get("send")) { const w = document.querySelector("textarea"); w.value = "x y z"; w.dispatchEvent(new Event("input")); document.querySelector("form.fault").requestSubmit(); await new Promise((r) => setTimeout(r, 4000));
  try { const i = new Image(); i.src = "data:image/jpeg;base64," + window.sent.shot; await i.decode(); i.style.height = "680px"; const p = document.createElement("p"); p.textContent = `${window.sent.text} / ${window.sent.shot.length} / ${i.naturalWidth}x${i.naturalHeight}`; document.documentElement.innerHTML = "<body style='background:#777'></body>"; document.body.append(p, i); }
  catch (e) { document.title = String(e); document.querySelector("h1").textContent = `${e} ${JSON.stringify(window.sent).slice(0, 300)}`; } }
})();
</script>'''
page = html.replace("<head>", "<head>" + STUB, 1).replace("</body>", DRIVE + "</body>", 1)
assert STUB in page and DRIVE in page
(web / "look.html").write_text(page)
server = subprocess.Popen([sys.executable, "-m", "http.server", "8123", "-d", str(web), "-b", "127.0.0.1"], stderr=subprocess.DEVNULL)
try:
    for name, query, size in (("he", "l=he&t=dark", "1280,1000"), ("en-light", "l=en&t=light", "1280,1000"), ("ar-phone", "l=ar&t=dark", "500,1100"), ("joined", "l=en&t=dark&send=1", "900,900")):
        out = f"/tmp/{name}.png"
        subprocess.run(["google-chrome", "--headless=new", "--no-sandbox", "--hide-scrollbars", f"--window-size={size}", "--virtual-time-budget=90000", f"--screenshot={out}", f"http://127.0.0.1:8123/look.html?{query}"], check=False, stderr=subprocess.DEVNULL, timeout=60)
        subprocess.run(["convert", out, "-resize", "900x900", "-quality", "70", out[:-3] + "jpg"], check=False)
        data = pathlib.Path(out[:-3] + "jpg")
        print(f"PICTURE {name}", base64.b64encode((data if data.exists() else pathlib.Path(out)).read_bytes()).decode(), flush=True)
finally:
    server.kill()
