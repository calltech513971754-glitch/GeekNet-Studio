// The pages in a browser that speaks WebDriver, as Safari does: every page in Hebrew and Arabic, two sizes; what scrolls
// sideways, words that are missing, errors; playing a file, the keys, a sound's wave, an export.
// node look.js http://localhost:4444 http://localhost:8490 FOLDER [browser]
const fs = require("fs"), crypto = require("crypto");
const [driver, studio, folder, kind = "safari"] = process.argv.slice(2), { password, secrets } = JSON.parse(fs.readFileSync(`${folder}/studio/ready.json`));
const pause = (time) => new Promise((done) => setTimeout(done, time)), say = (...words) => console.log("PAGES", ...words);
let session = "", problems = 0;
const wrong = (...words) => { problems += 1; say("PROBLEM", ...words); };
async function call(method, path, body) {
  const answer = await (await fetch(`${driver}${session}${path}`, { method, headers: { "Content-Type": "application/json" }, body: method === "POST" ? JSON.stringify(body ?? {}) : undefined })).json();
  if (answer.value?.error) throw new Error(`${path}: ${answer.value.error}: ${answer.value.message}`.slice(0, 400));
  return answer.value;
}
// A function runs in the page, also one that waits.
async function run(what, ...given) {
  const found = await call("POST", "/execute/async", { script: `const done = arguments[arguments.length - 1], given = [...arguments].slice(0, -1); (async () => (${what})(...given))().then((value) => done({ value: value ?? null }), (error) => done({ error: String(error?.stack ?? error) }));`, args: given });
  if (found?.error) throw new Error(found.error);
  return found?.value;
}
async function until(what, name, ...given) {
  for (let count = 0; count < 60; count += 1) { const found = await run(what, ...given).catch(() => null); if (found) return found; await pause(250); }
  throw new Error(`not there: ${name}`);
}
const find = async (selector) => Object.values(await call("POST", "/element", { using: "css selector", value: selector }))[0];
const click = async (selector) => call("POST", `/element/${await find(selector)}/click`);
const type = async (selector, text) => call("POST", `/element/${await find(selector)}/value`, { text });
let count = 0, inside = false;
const shot = async (name) => { fs.writeFileSync(`${folder}/pages/${String(count += 1).padStart(2, "0")}-${name}.png`, Buffer.from(await call("GET", "/screenshot"), "base64")); };
function totp(secret, later = 0) {
  const bits = [...secret].map((letter) => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(letter).toString(2).padStart(5, "0")).join(""), key = Buffer.from(bits.match(/.{8}/g).map((byte) => parseInt(byte, 2))), time = Buffer.alloc(8);
  time.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000) + later));
  const mac = crypto.createHmac("sha1", key).update(time).digest(), at = mac[19] & 15;
  return String((mac.readUInt32BE(at) & 0x7fffffff) % 1000000).padStart(6, "0");
}
const watch = () => run(() => { if (window.wrongs) return; window.wrongs = []; addEventListener("error", (event) => window.wrongs.push(`${event.message} ${event.filename}:${event.lineno}`)); addEventListener("unhandledrejection", (event) => window.wrongs.push(`refused ${event.reason?.stack ?? event.reason}`)); });
const errors = async (where) => { for (const one of await run(() => (window.wrongs ?? []).splice(0))) wrong(where, "ERROR ON THE PAGE", one); };

async function check(name) {
  await pause(500);
  const found = await run(() => {
    const list = [], side = document.scrollingElement.scrollWidth - innerWidth; if (side > 0) list.push(`sideways ${side}`);
    const main = document.querySelector("main"); for (const word of main.innerText.split(/\s+/)) if (/^(undefined|null|NaN|\[object|\{\})|^[a-z]+_[a-z_]+$/.test(word)) list.push(`word ${word}`);
    for (const box of main.querySelectorAll("button, a, label, h1, h2, h3, th, legend")) {
      const style = getComputedStyle(box), place = box.getBoundingClientRect(); if (!place.width || !place.height) continue;
      if (box.scrollWidth > box.clientWidth + 1 && style.overflowX === "visible" && style.display !== "inline" && !box.closest(".map, .ruler, .timeline, table, .tabs")) list.push(`too wide ${box.tagName}.${box.className} ${box.textContent.trim().slice(0, 30)} ${box.scrollWidth}>${box.clientWidth}`);
    }
    for (const row of main.querySelectorAll(".toolbar, .actions, .transport, .head, .columns")) {
      const boxes = [...row.children].map((one) => one.getBoundingClientRect()).filter((one) => one.width && one.height);
      for (let first = 0; first < boxes.length; first += 1) for (let second = first + 1; second < boxes.length; second += 1) { const [a, b] = [boxes[first], boxes[second]]; if (Math.min(a.right, b.right) - Math.max(a.left, b.left) > 2 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 2) list.push(`on each other in ${row.className}: ${row.children[first].textContent.slice(0, 20)} / ${row.children[second].textContent.slice(0, 20)}`); }
    }
    return [...new Set(list)].slice(0, 10);
  });
  for (const one of found) wrong(name, one);
  await errors(name);
  await shot(name);
}

async function part(name, what) {
  if (process.env.PARTS && !process.env.PARTS.split(",").some((one) => name.startsWith(one))) return;
  const began = Date.now();
  try { await what(); say("part", name, `${((Date.now() - began) / 1000).toFixed(1)} s`); } catch (error) { wrong(name, "FAILED", error.message.slice(0, 500)); await shot(`failed-${name}`).catch(() => {}); }
}

(async () => {
  fs.mkdirSync(`${folder}/pages`, { recursive: true });
  const wanted = kind === "safari" ? { browserName: "safari" } : { browserName: "chrome", "goog:chromeOptions": { binary: "/opt/pw-browsers/chromium", args: ["--headless=new", "--no-sandbox", "--autoplay-policy=user-gesture-required"] } };
  const made = await call("POST", "/session", { capabilities: { alwaysMatch: wanted } });
  session = `/session/${made.sessionId}`; say(made.capabilities.browserName, made.capabilities.browserVersion);
  await call("POST", "/timeouts", { script: 60000, pageLoad: 60000 });
  const size = async (width, height) => { await call("POST", "/window/rect", { x: 0, y: 25, width, height }); await pause(700); say("size", JSON.stringify(await run(() => [innerWidth, innerHeight, devicePixelRatio]))); };
  await part("sign in", async () => {
    await size(1440, 900); await call("POST", "/url", { url: studio }); await until(() => !!document.querySelector("form [name=password]"), "the form"); await watch(); await check("sign-in");
    await type("[name=name]", "safari"); await type("[name=password]", password); await click("form button.main");
    await until(() => !!document.querySelector("form [name=code]"), "the code");
    for (const later of [0, 1]) { await run(() => { document.querySelector("form [name=code]").value = ""; }); await type("[name=code]", totp(secrets.safari, later)); await click("form button.main"); await pause(2000); if (await run(() => !!document.querySelector(".studio"))) break; }
    await until(() => !!document.querySelector(".studio"), "the studio"); await pause(1500);
    inside = true; say("line", JSON.stringify(await run(() => ({ straight, live: Boolean(live), lost, card: Boolean(now.card), place: location.href }))));
  });
  if (!inside) throw new Error("not signed in");
  const go = async (name) => { await run((name) => { show(name); }, name); await pause(700); };
  for (const [width, height, languages] of [[1440, 900, ["he", "ar"]], [1024, 768, ["he"]]]) for (const language of languages) await part(`pages ${width} ${language}`, async () => {
    await size(width, height); await run((language) => { localStorage.setItem("language", language); location.reload(); }, language); await pause(1500); await until(() => !!document.querySelector(".studio") && !!whole, "the studio"); await watch();
    for (const name of ["projects", "song", "keys", "library", "korg", "settings", "guide"]) {
      if (!await run((name) => name in PAGES, name)) { say("no page", name); continue; }
      await go(name); await check(`${language}-${width}-${name}`);
      const tabs = "main .sections button, main .desk .tabs button, main .page-tabs button", many = await run((tabs) => document.querySelectorAll(tabs).length, tabs);
      for (let index = 1; index < many; index += 1) { await run((tabs, index) => { document.querySelectorAll(tabs)[index]?.click(); }, tabs, index); await check(`${language}-${width}-${name}-${index}`); }
    }
  });
  await run(() => { localStorage.setItem("language", "he"); location.reload(); }); await pause(1500); await until(() => !!document.querySelector(".studio") && !!whole, "the studio"); await watch(); await size(1440, 900);
  await part("play", async () => {
    await go("song"); await run(() => ask("do", { do: "play", from: 0 })); await pause(1500);
    say("playing", JSON.stringify(await run(() => [now.playing, now.position, now.mix]))); await shot("playing"); await run(() => ask("do", { do: "stop" }));
  });
  await part("keys", async () => {
    await go("keys");
    const box = await run(() => { const place = document.querySelector('.keyboard [data-key="60"]').getBoundingClientRect(); return [Math.round(place.left + place.width / 2), Math.round(place.bottom - 12)]; });
    const hand = (...actions) => call("POST", "/actions", { actions: [{ type: "pointer", id: "hand", parameters: { pointerType: "mouse" }, actions }] });
    await hand({ type: "pointerMove", duration: 0, x: box[0], y: box[1] }, { type: "pointerDown", button: 0 }, { type: "pause", duration: 200 });
    say("held", JSON.stringify(await run(() => [now.mix, [...down.values()], document.querySelectorAll(".keyboard .down").length]))); await shot("key-held");
    await hand({ type: "pointerUp", button: 0 }); await pause(300); say("let go", JSON.stringify(await run(() => [[...down.values()], document.querySelectorAll(".keyboard .down").length])));
  });
  await part("library", async () => {
    await go("library"); await until(() => !!document.querySelector("table.library tbody button"), "the list"); await click("table.library tbody button"); await pause(2000);
    const found = await run(() => [hearing, player.paused, player.currentTime, player.duration, player.error?.code ?? null, player.error?.message ?? null]); say("listening", JSON.stringify(found)); if (!(found[2] > 0.3)) wrong("library", "the file is not heard"); await shot("listening"); await run(() => { hush(); refresh(); });
    await run(() => openSample(library.items[0])); await until(() => Boolean(shaped?.sound) && !shaped.busy, "the wave"); await pause(700); await check("sample"); await errors("sample");
  });
  await part("export", async () => {
    await go("song"); await run((key) => { [...document.querySelectorAll("button")].find((one) => one.textContent.trim() === t(key)).click(); }, "export"); await until(() => !!document.querySelector("dialog audio"), "the export"); await pause(500); await shot("export");
    // A hand has to press something before a page may be heard.
    await run(() => { const head = document.querySelector("dialog h2, dialog h3"); head.id = "press"; head.onclick = () => { document.querySelector("dialog audio").play().then(() => { window.said = "plays"; }, (error) => { window.said = `${error.name} ${error.message}`; }); }; });
    await click("#press"); await pause(2000);
    const found = await run(() => { const sound = document.querySelector("dialog audio"); return [window.said ?? null, sound.currentTime, sound.duration, sound.error?.code ?? null]; }); if (!(found[1] > 0.3)) wrong("export", "the file is not heard");
    say("export", JSON.stringify(found)); await run(() => document.querySelectorAll("dialog").forEach((box) => box.remove()));
  });
  await part("dialogs", async () => {
    for (const [page, key] of [["song", "tempo_change"], ["song", "track_add"], ["projects", "project_new"], ["library", "library_edit"]]) { await go(page); const there = await run((key) => { const one = [...document.querySelectorAll("button")].find((one) => one.textContent.trim() === t(key) || one.title === t(key)); one?.click(); return Boolean(one); }, key); if (!there) { say("no button", key); continue; } await pause(500); await shot(`dialog-${key}`); await run(() => document.querySelectorAll("dialog").forEach((box) => box.remove())); }
  });
  await errors("the end"); say("problems", problems);
  await call("DELETE", "");
  process.exit(0);
})().catch(async (error) => { say("FAILED", error.stack); try { if (session) await call("DELETE", ""); } catch { /* it is gone */ } process.exit(1); });
