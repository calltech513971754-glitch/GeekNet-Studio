"use strict";

// ---------------------------------------------------------------- small tools

const app = document.getElementById("app");
let language = localStorage.getItem("language") in LANGUAGES ? localStorage.getItem("language") : "he";
let me = null;              // {name, role, version}
let whole = null;           // the project, the desk and the settings; it comes again when something changes
let now = { card: false };  // the meters and the place in the song, many times a second
let computer = null;
let exporting = [];
let recording = false;
let begins = null;          // where the part begins that is recorded now, when the count before it is over
let packing = null;         // how much of a project's file is made or opened
let looking = null;         // how far the search for plug-ins is
let turned = [];            // knobs of plug-ins that somebody turned in the last second, in the plug-ins' own words
let page = "projects";
let parts = [];             // {pick, last, draw}: a part is drawn again only when its own data changes
let followers = [];         // what moves with every message from the studio
let live = null;            // the open connection
let settingsSection = "card";
let settingsData = {};      // users and activities, read when their section opens

CanvasRenderingContext2D.prototype.roundRect ??= CanvasRenderingContext2D.prototype.rect;       // Safari before 16 has no round corners

const project = () => whole?.current?.project;
const ROLES = ["preview", "musician", "engineer", "admin"];
// The server decides what each role may do; the page only leaves out what would be refused.
const is = (needed) => ROLES.indexOf(me?.role) >= ROLES.indexOf(needed);

function t(key, value) {
  const words = WORDS[key]?.[Object.keys(LANGUAGES).indexOf(language)] ?? key;
  // Isolated, so an English name does not disturb a Hebrew sentence.
  return inOrder(value === undefined ? words : words.replace("{}", () => `\u2068${value}\u2069`));
}
const problem = (code) => WORDS[`error_${code}`] ? t(`error_${code}`) : t("error_unknown", code);

function h(tag, options = {}, ...children) {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(options)) {
    if (key.startsWith("on")) element.addEventListener(key.slice(2), value);
    else if (key in element && key !== "list") element[key] = value;
    else if (value !== undefined && value !== null) element.setAttribute(key, value);
  }
  element.append(...children.flat(3).filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", `icon icon-${name}`);
  svg.setAttribute("aria-hidden", "true");
  for (const [tag, attributes] of ICONS[name]) {
    const shape = document.createElementNS(svg.namespaceURI, tag);
    for (const [key, value] of Object.entries(attributes)) shape.setAttribute(key, value);
    svg.append(shape);
  }
  return svg;
}

const button = (label, onclick, className = "", { symbol, ...more } = {}) =>
  h("button", { type: "button", className, onclick, ...more }, symbol && icon(symbol), label);
/** A button that shows only its icon still has its name for a screen reader and under the mouse. */
const small = (symbol, label, onclick, className = "", more = {}) =>
  h("button", { type: "button", className: `only ${className}`, title: label, "aria-label": label, onclick, ...more }, icon(symbol));
const field = (label, input, hint) => h("label", { className: "field" }, label, input, hint && h("span", { className: "muted" }, hint));
const check = (label, checked, onchange, more = {}) =>
  h("label", { className: "check" }, h("input", { type: "checkbox", checked, onchange: (event) => onchange(event.target.checked), ...more }), label);
const options = (list, selected) => list.map(([value, label]) => h("option", { value, selected: String(value) === String(selected) }, label));
/** How many beats a bar has. A rhythm of one's own can have another number than the usual ones. */
const barChoices = (beats) => options([...new Set([2, 3, 4, 5, 6, 7, 8, 9, 10, 12, beats])].sort((a, b) => a - b).map((count) => [count, String(count)]), beats);
const choice = (label, list, selected, onchange, more = {}) =>
  h("select", { "aria-label": label, onchange: (event) => onchange(event.target.value), ...more }, options(list, selected));
const ltr = (text) => h("bdi", { className: "ltr" }, text);
/** An old Safari does not know the marks that keep "90 Hz" together between Hebrew words. It knows the kind that was before them. */
const knowsMarks = (() => {
  const line = h("p", { dir: "rtl" }, "\u20661 a\u2069"), range = document.createRange();
  document.body.append(line);
  const [first, last] = [1, 3].map((at) => { range.setStart(line.firstChild, at); range.setEnd(line.firstChild, at + 1); return range.getBoundingClientRect().left; });
  line.remove();
  return first <= last;
})();
const inOrder = (words) => knowsMarks ? words : words.replace(/[\u2066\u2068]([^\u2066-\u2069]*)\u2069/g, (_, inside) => {
  const around = language === "en" ? "\u200e" : "\u200f";
  return `${around}${/^[^A-Za-z]*[\u0590-\u08ff]/.test(inside) ? "\u202b" : "\u202a"}${inside}\u202c${around}`;
});
const leftward = (words) => inOrder(`\u2066${words}\u2069`);
/** "2 / 5" in every language. Between Hebrew and Arabic words it would turn into "5 / 2". */
const outOf = (done, all) => leftward(`${done} / ${all}`);
/** A file's name in parts, or its ending would stand before a Hebrew name, and the time before the day. */
const fileParts = (file) => {
  const [, name, made, kind] = /^(.*?)(?: - (\d{4}-\d\d-\d\d \d\d\.\d\d(?:\.\d\d)?))?\.(\w{2,9})$/.exec(file) ?? [file, file];
  return [h("bdi", {}, name), kind && [" · ", ltr(kind.toUpperCase())], made && [" · ", ltr(made)]];
};
/** A message about a file does without its ending. */
const withoutEnding = (file) => file.replace(/\.\w{2,9}$/, "");

/** Asks for a file that the studio makes at this moment, and lets the browser keep it. */
async function keepFile(path, name, body) {
  const response = await fetch(`/api/${path}`, body && { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }).catch(() => { throw new Error(t("connection_lost")); });
  if (!response.ok) throw new Error(problem((await response.json().catch(() => ({}))).error ?? "internal"));
  const address = URL.createObjectURL(await response.blob());
  h("a", { href: address, download: name }).click();
  setTimeout(() => URL.revokeObjectURL(address), 10000);
}

let toastTimer;
function toast(message) {
  document.getElementById("toast").textContent = message;
  placeToast();
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { document.getElementById("toast").textContent = ""; }, 6000);
}
/** Over the row that plays, which can have two lines and is not on every page. */
function placeToast() {
  const row = document.querySelector(".transport")?.getBoundingClientRect();
  document.getElementById("toast").style.bottom = row?.height ? `${document.documentElement.clientHeight - row.top + 12}px` : "";
}
addEventListener("resize", placeToast);

/** Puts a text where "paste" finds it, and tells whether that worked. Some browsers only know the older way. */
async function copied(text) {
  try { await navigator.clipboard.writeText(text); return true; } catch { /* the older way */ }
  const box = h("textarea", { value: text, readOnly: true, className: "unseen" });
  document.body.append(box);
  box.select();
  try { return document.execCommand("copy"); } catch { return false; } finally { box.remove(); }
}

/** How many seconds the clock of the studio's computer is ahead of this one's. Without the internet nobody sets it. */
let apart = 0;

async function ask(path, body, signal) {
  let response, data;
  try {
    response = await fetch(`/api/${path}`, body === undefined ? { signal }
      : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), signal });
    apart = Math.round((Date.parse(response.headers.get("Date")) - Date.now()) / 1000) || 0;
    data = await response.json();
  } catch {
    throw new Error(t("connection_lost"));
  }
  if (response.ok && !data?.error) return data; // a long work says at its end what went wrong
  if (response.status === 401 && me) signIn(t("error_signed_out"));
  throw Object.assign(new Error(problem(data.error)), { code: data.error });
}

/** Sends a file as it is. part: told how much of it has gone, from 0 to 1. */
function upload(path, file, part, signal) {
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest();
    request.open("POST", `/api/${path}`);
    request.setRequestHeader("Content-Type", "application/octet-stream");
    request.responseType = "json";
    request.upload.onprogress = (event) => { if (event.lengthComputable) part?.(event.loaded / event.total); };
    request.onload = () => {
      const code = request.response?.error ?? "internal";
      if (request.status < 300) resolve(request.response); else reject(Object.assign(new Error(problem(code)), { code }));
    };
    request.onerror = request.onabort = () => reject(new Error(t("connection_lost")));
    signal?.addEventListener("abort", () => request.abort());
    request.send(file);
  });
}

/** Does something in the studio. Gives back what the server answered, or false. */
async function act(what, more = {}) {
  try { return await ask("do", { do: what, ...more }) ?? true; } catch (error) { toast(error.message); return false; }
}

/** For things that move under a finger: the last value is sent, but not more than 25 times a second. */
const sending = new Map();
function send(key, what, more) {
  const waits = sending.has(key);
  sending.set(key, { what, more });
  if (waits) return;
  setTimeout(() => {
    const last = sending.get(key);
    sending.delete(key);
    act(last.what, last.more);
  }, 40);
}

const pad = (number, digits = 2) => String(Math.floor(number)).padStart(digits, "0");
const duration = (seconds) => `${seconds >= 3600 ? `${Math.floor(seconds / 3600)}:` : ""}${pad(seconds / 60 % 60)}:${pad(seconds % 60)}`;
const LOCALES = { he: "he-IL", ar: "ar-u-nu-latn", en: "en-GB" };
/** From left to right in every language, or the day and the hour change places. */
const dayAndHour = (time) => new Date(time * 1000).toLocaleString(LOCALES[language], { day: "numeric", month: "numeric", year: "numeric", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).replace(/\u200f/g, "");
const date = (time) => leftward(dayAndHour(time));
function size(bytes) {
  const steps = ["B", "KB", "MB", "GB", "TB"];
  let step = 0;
  while (bytes >= 1000 && step < 4) { bytes /= 1024; step += 1; }
  return `${bytes.toFixed(step && bytes < 10 ? 1 : 0)} ${steps[step]}`;
}
const decibels = (value, lowest = -60) => value <= lowest ? "−∞ dB" : `${value > 0 ? "+" : value < 0 ? "−" : ""}${Math.abs(value).toFixed(1)} dB`;

// ---------------------------------------------------------------- taking changes back

/** Before a change of something that keeps its steps in {back, ahead, last}. One movement of a hand is one step. */
function remember(owner, state, kind) {
  const time = Date.now(), { back, last } = owner;
  if (last?.kind !== kind || time - last.time > 800) back.push(JSON.stringify(state));
  if (back.length > 200) back.shift();
  Object.assign(owner, { ahead: [], last: { kind, time } });
}
/** The state before the last change, or after it again. Null: there is none. */
function stepped(owner, state, again) {
  const [from, to] = again ? [owner.ahead, owner.back] : [owner.back, owner.ahead];
  if (!from.length) return null;
  to.push(JSON.stringify(state));
  owner.last = null;
  return JSON.parse(from.pop());
}
const stepButtons = (owner, step) => [small("undo", t("undo"), () => step(false), "small", { disabled: !owner.back.length }), small("redo", t("redo"), () => step(true), "small", { disabled: !owner.ahead.length })];

// ---------------------------------------------------------------- windows over the page

function dialog(title, content, buttons = [], className = "") {
  const box = h("dialog", { className, onclose: () => box.remove(), onclick: (event) => { if (event.target === box) box.close(); } },
    h("div", { className: "part" }, h("div", { className: "toolbar" }, h("h2", {}, title), small("close", t("close"), () => box.close(), "quiet")), content,
      buttons.length > 0 && h("div", { className: "actions" }, buttons)));
  document.body.append(box);
  box.showModal();
  // One can write at once. Only on a tablet its keyboard would come up over the page, so it waits for a finger.
  if (!matchMedia("(pointer: coarse)").matches) {
    const first = box.querySelector("form :is(input, select, textarea):not([hidden])");
    first?.focus();
    first?.select?.();
  }
  return box;
}

/** The keyboard of a tablet lies over the lower half of the page. A question stays in the part that is left. */
function stayInSight({ height, offsetTop, scale } = visualViewport) {
  const all = document.documentElement.clientHeight, covered = scale < 1.02 && all - height > 120;
  for (const [name, value] of [["--above", offsetTop], ["--below", all - height - offsetTop]]) document.documentElement.style.setProperty(name, `${covered ? Math.max(0, Math.round(value)) : 0}px`);
  if (covered && document.activeElement?.closest("dialog")) document.activeElement.scrollIntoView({ block: "nearest" });
}
for (const event of ["resize", "scroll"]) globalThis.visualViewport?.addEventListener(event, () => stayInSight());

/** The button says again what will happen. */
function confirmed(title, text, label, action) {
  const box = dialog(title, h("p", {}, text), [
    button(label, async () => { box.close(); await action(); }, "danger"), button(t("cancel"), () => box.close())]);
}

function form(content, label, submit, more = []) {
  const error = h("p", { className: "error", role: "alert" });
  const main = h("button", { type: "submit", className: "main" }, label);
  const element = h("form", { onsubmit: async (event) => {
    event.preventDefault();
    main.disabled = true;
    error.textContent = "";
    try { await submit(new FormData(element)); } catch (found) { error.textContent = found.message; }
    main.disabled = false;
  } }, content, error, h("div", { className: "actions" }, main, more));
  return element;
}

// ---------------------------------------------------------------- signing in

// Both versions of the logo are in the page; the theme shows the one that fits.
const logo = () => [["on-dark", ""], ["on-light", "-light"]].map(([when, suffix]) =>
  h("img", { className: `logo ${when}`, src: `/logo${suffix}.png`, alt: "GeekNet, Network of Things", width: 1290, height: 304 }));

function setLanguage() {
  document.documentElement.lang = language;
  document.documentElement.dir = language === "en" ? "ltr" : "rtl";
}

function languagePicker(redraw) {
  return choice(t("language"), Object.entries(LANGUAGES), language, (value) => {
    language = value;
    localStorage.setItem("language", language);
    setLanguage();
    redraw();
  });
}

function step(title, content, label, submit, message = "") {
  const element = form([h("h1", {}, title), content], label, submit);
  element.querySelector(".error").textContent = message;
  app.replaceChildren(h("main", { className: "sign-in" }, logo(), element));
  [...element.querySelectorAll("input")].find((input) => !input.value)?.focus();
}

function signIn(message = "") {
  live?.close();
  [me, whole, live] = [null, null, null];
  document.querySelectorAll("dialog").forEach((box) => box.remove());
  step(t("sign_in"), [
    h("p", { className: "muted" }, t("app_name")),
    field(t("user"), h("input", { name: "name", className: "ltr", autocomplete: "username", required: true })),
    field(t("password"), h("input", { name: "password", type: "password", className: "ltr", autocomplete: "current-password", required: true })),
    field(t("language"), languagePicker(() => signIn(message))),
  ], t("next"), async (data) => codeStep(await ask("login", { name: data.get("name").trim(), password: data.get("password") })), message);
}

let setupCode = "";
/** The first administrator. The code is on the computer's own screen. The application on a Mac opens this page with it
    after the #, and it is taken out of the address at once. */
function firstSetup() {
  if (location.hash.startsWith("#setup=")) {
    setupCode = location.hash.slice(7);
    history.replaceState(null, "", "/");
  }
  step(t("setup"), [
    h("p", {}, t("setup_help")),
    field(t("setup_code"), h("input", { name: "code", value: setupCode, className: "ltr", autocomplete: "off", required: true, maxLength: 14 })),
    field(t("user"), h("input", { name: "name", className: "ltr", autocomplete: "username", required: true, maxLength: 32 }), t("error_bad_user")),
    field(t("password"), h("input", { name: "password", type: "password", className: "ltr", autocomplete: "new-password", required: true }), t("error_short_password")),
    field(t("language"), languagePicker(firstSetup)),
  ], t("setup_create"), async (data) => {
    const account = { name: data.get("name").trim(), password: data.get("password") };
    await ask("setup", { ...account, code: data.get("code") });
    codeStep(await ask("login", account));
  });
}

function qrPicture(address) {
  const code = qrcode(0, "M");
  code.addData(address);
  code.make();
  return h("img", { src: code.createDataURL(6, 12), alt: "QR" });
}

function codeStep(found) {
  const enrolling = found.step === "enroll";
  step(t(enrolling ? "enroll" : "sign_in"), [
    enrolling && [h("p", {}, t("enroll_help")), qrPicture(found.address),
      // A phone cannot scan its own screen.
      matchMedia("(pointer: coarse)").matches && h("p", {}, h("a", { href: found.address, className: "button" }, t("enroll_here"))),
      h("p", { className: "muted" }, t("enroll_manual"), h("br"), ltr(found.secret.match(/.{1,4}/g).join(" ")))],
    field(t("code"), h("input", { name: "code", className: "ltr", autocomplete: "one-time-code", inputMode: enrolling ? "numeric" : "text", required: true, maxLength: 20 }), enrolling ? null : t("code_help")),
  ], t("enter"), async (data) => {
    const { recovery } = await ask("code", { ticket: found.ticket, code: data.get("code").trim(), time: Math.floor(Date.now() / 1000) }).catch((error) => {
      if (error.code === "bad_code" && !enrolling && Math.abs(apart) > 60) error.message += ` ${t("code_clock", date(Date.now() / 1000 + apart))}`;
      throw error;
    });
    if (!recovery.length) return begin();
    step(t("recovery"), [h("p", {}, t("recovery_help")), h("ul", { className: "codes ltr" }, recovery.map((code) => h("li", {}, code))),
      h("div", { className: "actions" }, button(t("recovery_copy"), async () => toast(t(await copied(recovery.join("\n")) ? "recovery_copied" : "recovery_select")), "", { symbol: "copy" }))], t("recovery_done"), begin);
  });
}

// ---------------------------------------------------------------- the connection

async function begin() {
  try {
    if ((await ask("setup")).needed) return firstSetup();
    me = await ask("me");
    await load();
  } catch (error) {
    if (error.code === "signed_out") return signIn();
    toast(error.message);
    return setTimeout(begin, 2000);
  }
  const wanted = location.hash.slice(1);
  page = wanted in PAGES || wanted === "mixer" ? wanted : whole.current ? "song" : "projects";
  dismissed = Math.max(0, ...whole.notes.filter((note) => Date.now() / 1000 + apart - note.time > 600).map((note) => note.number));
  draw();
  listen();
}

let loading = null;
async function load() {
  loading ??= (async () => {
    const state = await ask(`state?seen=${whole?.version ?? 0}`);
    [computer, exporting, recording, begins, now, packing, looking] = [state.computer, state.exports, state.recording, state.begins, state.now, state.packing, state.looking];
    if (state.whole) {
      const before = whole?.current?.paused ?? null;
      whole = { ...state.whole, version: state.version };
      if (paused() !== null && paused() !== before) cursor = paused();
    }
  })().finally(() => { loading = null; });
  return loading;
}

/** The line to the studio. Straight, it is a socket. Some iPads refuse one as long as the certificate is home-made. There the
 *  studio speaks in an answer that never ends, and what the page says goes in requests, one after the other. */
function connect(straight, heard, opened, closed) {
  if (straight) {
    let socket;
    // An old Safari does not take this line for one to the studio itself, and refuses it at once.
    try { socket = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/live`); } catch { setTimeout(closed); return { say() {}, close() {} }; }
    socket.onmessage = (event) => heard(JSON.parse(event.data));
    socket.onopen = opened;
    socket.onclose = closed;
    setTimeout(() => { if (socket.readyState === 0) socket.close(); }, 5000);
    return { say: (what) => { if (socket.readyState === 1) socket.send(JSON.stringify(what)); }, close: () => socket.close() };
  }
  const source = new EventSource("/api/hear"), waiting = [];
  let number = null, sending = false;
  source.onmessage = (event) => {
    const said = JSON.parse(event.data);
    if (said.page) { number = said.page; opened(); } else heard(said);
  };
  source.onerror = () => { source.close(); closed(); };
  return {
    async say(what) {
      if (number === null) return;
      waiting.push(what);
      if (sending) return; // it goes with the next request
      sending = true;
      while (waiting.length) await ask(`say?page=${number}`, waiting.splice(0)).catch(() => {});
      sending = false;
    },
    close: () => source.close(),
  };
}

let lost = false, shown = "", straight = true;
function listen() {
  if (live) return;
  let open = false, silence = null;
  // The studio says something at least every four seconds. A line that is silent for longer is dead, also when the
  // browser does not know it yet, as when a tablet was asleep.
  const alive = () => { clearTimeout(silence); silence = setTimeout(over, 10000); };
  const line = live = connect(straight, async (said) => {
    if (live !== line) return;
    alive();
    [now, recording, begins, turned] = [said.now, said.recording, said.begins, said.turned ?? []];
    if (whole && said.version !== whole.version && !loading) {
      const before = whole.current?.id;
      try { await load(); } catch { return; }
      if (whole?.current?.id !== before) { forgetSong(); if (["song", "projects"].includes(page)) draw(); }
      refresh();
    }
    const flags = JSON.stringify([recording, now.playing, now.card, now.loading, now.band?.playing, now.band?.part]);
    if (flags !== shown) { shown = flags; refresh(); }
    stayOn(recording || now.playing || now.band?.playing);
    followers = followers.filter((follower) => follower.element.isConnected);
    for (const follower of followers) follower.move();
  }, () => { open = true; if (lost) { lost = false; refresh(); } }, over);
  alive();
  function over() {
    clearTimeout(silence);
    if (live !== line) return;
    live = null;
    line.close();
    letGo();
    if (!open) straight = !straight;
    if (!open && !straight) return listen(); // the browser may allow only the other one
    lost = true;
    now = { card: false };
    stayOn(false);
    refresh();
    setTimeout(retry, 1000);
  }
}
async function retry() {
  if (!me || live) return;
  try { me = await ask("me"); await load(); refresh(); listen(); } catch { if (me) setTimeout(retry, 2000); }
}
let light = null, mayKeep = false;
/** The screen of a tablet does not go out in the middle of a song. A browser that cannot do that does as it always does. */
function stayOn(on) {
  if (on && !light && !document.hidden) {
    const asked = light = { release() {} };
    navigator.wakeLock?.request("screen").then((lock) => {
      if (light !== asked) return lock.release();
      light = lock;
      lock.addEventListener("release", () => { if (light === lock) light = null; }); // the page was covered
    }, () => {}); // as when the battery is low. The next song asks again
  } else if (!on && light) {
    light.release();
    light = null;
  }
}
/** Safari allows it to a page that asked for it during a touch, and from then on always (bugs.webkit.org, 255363). So the
    first touch asks: a tablet that only shows the song may never touch the button that plays. */
document.addEventListener("click", () => {
  if (!mayKeep) navigator.wakeLock?.request("screen").then((lock) => {
    mayKeep = true;
    lock.release();
    if (light && !("released" in light)) light = null; // it was refused for what plays now
  }, () => {});
}, true);
/** What a hand plays goes straight to the engine. */
const touch = (what) => live?.say(what);

setInterval(async () => { if (me && live && !document.hidden) { try { await load(); refresh(); } catch { /* the connection says so itself */ } } }, 2000);

// ---------------------------------------------------------------- drawing

/** What the keyboard can reach. */
const reach = (element) => [...element.querySelectorAll("button, input, select, textarea, a[href]")];
const same = (first, second) => ["tagName", "type", "title", "ariaLabel"].every((key) => first[key] === second[key]);

function part(tag, className, pick, drawPart, more = {}) {
  const element = h(tag, { className, ...more });
  const draw = () => {
    // Whoever works with the keyboard stays on the button that they pressed, although it is a new one now.
    const on = document.activeElement, place = element.contains(on) ? reach(element).indexOf(on) : -1;
    element.replaceChildren(...[drawPart()].flat(3).filter(Boolean));
    const found = place < 0 ? null : reach(element)[place];
    if (found && same(found, on)) found.focus({ preventScroll: true });
  };
  parts.push({ element, pick, last: null, draw });
  return element;
}

const isShown = (item) => item.last === null || item.element.isConnected;
function refresh() {
  parts = parts.filter(isShown);
  for (const item of parts) {
    if (!isShown(item)) continue; // what was around it is drawn anew
    const data = JSON.stringify(item.pick());
    if (data !== item.last) { item.last = data; item.draw(); }
  }
}

function follow(element, move) {
  followers.push({ element, move });
  return element;
}

const PAGES = { projects: projectsPage, song: () => songPage(), keys: () => keysPage(), library: () => libraryPage(), sample: () => samplePage(), score: () => scorePage(), instrument: () => instrumentPage(), korg: () => korgPage(), settings: settingsPage, guide: () => guidePage() };

function show(name) {
  if (name !== "library") hush();
  if (name !== "sample") hushSample();
  if (name !== "score") hushScore();
  if (down.size) quiet();
  page = name;
  history.replaceState(null, "", `#${name}`);
  draw();
  scrollTo(0, 0);
}

function draw() {
  [parts, followers] = [[], []];
  setLanguage();
  document.title = "GeekNet Recording Studio";
  if (page === "mixer") return app.replaceChildren(h("main", { className: "mixer-page" }, mixerWindow())), refresh();
  app.replaceChildren(h("div", { className: `studio on-${page}` }, rail(), h("main", {}, notices(), PAGES[page]()), transport()));
  refresh();
  placeToast();
}

function rail() {
  const under = { sample: "library", instrument: "library", score: score?.home ?? "library" }[page] ?? page;
  const item = (name, symbol) => h("button", { type: "button", className: "item", onclick: () => show(name), "aria-current": name === under ? "page" : null }, icon(symbol), t(`page_${name}`));
  return h("nav", { className: "rail", "aria-label": t("main_menu") },
    h("a", { className: "home", href: "#projects", onclick: (event) => { event.preventDefault(); show("projects"); } }, h("img", { src: "/icon.png", alt: "GeekNet Recording Studio" })),
    item("projects", "projects"), item("song", "studio"), item("keys", "keys"), is("musician") && item("library", "library"), item("korg", "korg"), h("span", { className: "space" }),
    item("settings", "settings"), item("guide", "guide"),
    h("button", { type: "button", className: "item", onclick: async () => { try { await ask("logout", {}); } catch { /* signed out here in any case */ } signIn(); } }, icon("leave"), t("leave")));
}

const pageHead = (title, ...more) => h("header", { className: "page-head" }, h("h1", {}, title), h("span", { className: "space" }), more);

// ---------------------------------------------------------------- what the studio has to say

let dismissed = 0;
const BAD_NOTES = ["card_lost", "card_changed", "refused", "samples_lost", "card_gaps", "music_late", "recording_stopped", "disk", "damaged", "card_rate", "windows_lost", "windows_rate", "windows_blocks", "engine_failed", "engine_fell", "disk_full", "sounds_missing", "plug_fell", "plug_out", "copy_failed"];
function noteText({ code, more }) {
  if (code === "refused" || code === "recording_stopped") return t(`note_${code}`, problem(more));
  if (code === "copy_failed") return t("note_copy_failed", copyFault(more));
  if (code === "windows_rate") return t("note_windows_rate", `${more} Hz`);
  if (code === "measured") return t("note_measured", `${more.latency?.toFixed?.(1) ?? "?"} ms`);
  return t(`note_${code}`, more ?? "");
}
function notices() {
  return part("div", "", () => [whole.notes, dismissed, lost && [recording]], () => [
    lost && h("div", { className: "notice bad", role: "alert" }, icon("warning"), h("span", {}, t("connection_lost"), recording && [" ", t("connection_recording")])),
    ...whole.notes.filter((note) => note.number > dismissed).slice(-2).map((note) =>
      h("div", { className: `notice ${BAD_NOTES.includes(note.code) ? "bad" : ""}`, role: "status" }, icon(BAD_NOTES.includes(note.code) ? "warning" : "about"), h("span", {}, noteText(note)),
        small("close", t("close"), () => { dismissed = note.number; refresh(); }, "small quiet")))]);
}

/** The dashboard: is it recording, how long there is still room for, and whether the computer keeps up. */
function facts() {
  const fact = (name, content) => h("div", {}, h("dt", {}, t(name)), h("dd", {}, content));
  const moving = (pick) => { const text = ltr(""); return follow(text, () => { const words = pick(); if (text.textContent !== words) text.textContent = words; }); };
  return part("dl", "facts", () => [whole.card, whole.midi?.inputs, whole.copies, project()?.rate, project()?.tempo, project()?.name, recording, paused(), now.playing, Math.round((computer?.free ?? 0) / 1e8)], () => {
    const rate = project()?.rate ?? 48000, armed = Math.max(1, project()?.tracks.filter((track) => track.armed).length ?? 1);
    const left = computer?.free ? computer.free / (rate * 3 * armed) / 3600 : null;
    return [
      fact("fact_state", h("span", { className: `lamp ${recording ? "record" : now.playing ? "good" : whole.card && paused() === null ? "good" : "wait"}` }, t(recording ? "state_recording" : now.playing ? "state_playing" : !whole.card ? "state_no_card" : paused() !== null ? "state_paused" : "state_ready"))),
      project() && fact("fact_time", moving(() => duration((now.position ?? 0) > 0 ? now.position / rate : 0))),
      project() && fact("fact_tempo", ltr(`${project().tempo} BPM`)),
      fact("fact_disk", computer?.free ? [ltr(size(computer.free)), h("span", { className: "muted" }, ` · ${t("hours_left", left > 99 ? "99+" : left.toFixed(1))}`)] : "—"),
      fact("fact_card", whole.card ? [h("bdi", {}, cardName(whole.card.output)), !whole.card.inputs && h("span", { className: "muted" }, ` · ${t("fact_no_microphone")}`)] : t("state_no_card")),
      fact("fact_latency", moving(() => now.latency === null || now.latency === undefined ? "—" : `${now.latency.toFixed(1)} ms`)),
      fact("fact_midi", whole.midi?.inputs?.length ? whole.midi.inputs.map((name, index) => [index > 0 && " · ", h("bdi", {}, name)]) : t("fact_midi_none")),
      whole.copies.on && fact("fact_copies", copiesFact()),
      fact("fact_computer", moving(() => `CPU ${computer?.processor ?? "—"}% · RAM ${computer?.memory ?? "—"}%`)),
    ];
  });
}
const cardName = (id) => whole.cards.find((card) => card.id === id)?.name ?? id;

// ---------------------------------------------------------------- projects

let projects = null;      // the list, with its versions
let projectSearch = "", projectAlbum = "";
async function readProjects() {
  try { projects = (await ask("projects")).projects; } catch (error) { toast(error.message); }
  refresh();
}
const albums = () => [...new Set((projects ?? []).map((item) => item.album).filter(Boolean))].sort((one, two) => one.localeCompare(two));
const chosenAlbum = () => albums().includes(projectAlbum) ? projectAlbum : ""; // its last song may have gone to another one
/** Offers those that there are. */
const albumField = (value) => field(t("project_album"), [h("input", { name: "album", maxLength: 100, value, list: "albums", autocomplete: "off" }), h("datalist", { id: "albums" }, albums().map((name) => h("option", { value: name })))]);

function projectsPage() {
  readProjects();
  const list = part("div", "part", () => [projects, whole.current?.id, projectSearch, chosenAlbum(), recording], () => {
    const found = projects?.filter((item) => (!chosenAlbum() || item.album === chosenAlbum()) && `${item.name} ${item.client ?? ""} ${item.album ?? ""}`.toLowerCase().includes(projectSearch.trim().toLowerCase()));
    if (!found) return h("p", { className: "empty" }, t("loading"));
    if (!projects.length) return h("div", { className: "card" }, h("p", {}, t("no_projects")), is("engineer") && h("div", { className: "actions" }, button(t("project_new"), newProject, "main", { symbol: "plus" })));
    if (!found.length) return h("p", { className: "empty" }, t("nothing_found"));
    return [recording && h("p", { className: "muted" }, t("projects_while")), h("ul", { className: "list" }, found.map((item) => {
      const open = item.id === whole.current?.id;
      return h("li", { className: open ? "now" : "" },
        h("div", { className: "what" }, h("b", {}, h("bdi", {}, item.name)), item.damaged ? h("span", { className: "error" }, t("error_damaged"))
          : h("span", { className: "muted" }, item.client && [h("bdi", {}, item.client), " · "], item.album && [h("bdi", {}, item.album), " · "], t(`stage_${item.stage}`), " · ", ltr(duration(item.length)), " · ", t("tracks_count", item.tracks), " · ", t("changed_at", date(item.changed)))),
        item.unfinished && !open && h("span", { className: "lamp wait" }, t("project_unfinished")),
        is("engineer") && !item.damaged && small("download", t("project_pack", item.name), () => packProject(item), "small quiet", { disabled: recording }),
        open ? button(t("project_show"), () => show("song"), "main small") : !item.damaged && is("musician") && button(t("project_open"), () => openProject(item.id), "small", { disabled: recording }),
        is("admin") && small("remove", t("project_remove"), () => confirmed(t("project_remove_question", item.name), t("project_remove_help"), t("project_remove"),
          async () => { if (await act("discard", { id: item.id })) readProjects(); }), "small quiet", { disabled: recording && open }));
    }))];
  });
  const file = h("input", { type: "file", accept: ".zip", hidden: true, onchange: () => { const [chosenFile] = file.files; file.value = ""; if (chosenFile) unpackProject(chosenFile); } });
  return [pageHead(t("page_projects"), is("engineer") && [part("span", "", () => [whole.copies.on, recording], () => whole.copies.on && button(t("copies_restore"), restoreCopy, "", { symbol: "disk", disabled: recording })),
    button(t("project_unpack"), () => file.click(), "", { symbol: "upload" }), file, button(t("project_new"), newProject, "main", { symbol: "plus" })]),
    h("div", { className: "page-body" }, facts(), h("div", { className: "part" }, h("div", { className: "toolbar find" },
      h("input", { type: "search", placeholder: t("project_search"), "aria-label": t("project_search"), value: projectSearch, oninput: (event) => { projectSearch = event.target.value; refresh(); } }),
      part("span", "", () => [albums(), chosenAlbum()], () => albums().length > 0 && choice(t("project_album"), [["", t("albums_all")], ...albums().map((name) => [name, name])], chosenAlbum(), (value) => { projectAlbum = value; refresh(); }))), list))];
}

/** 100 random bits, in letters that are not mistaken for others. */
const strongPassword = () => [...crypto.getRandomValues(new Uint8Array(20))].map((byte) => "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"[byte % 32]).join("").match(/.{5}/g).join("-");

/** Shows how far the work on a project's file is, until it is stopped. */
function packBar(words) {
  const bar = h("progress", { max: 1, value: 0, "aria-label": words });
  const clock = setInterval(async () => { try { await load(); bar.value = packing ?? 0; } catch { /* the connection says so itself */ } }, 500);
  return { show: h("div", { className: "toolbar" }, words, bar), stop: () => clearInterval(clock) };
}

/** One encrypted file of a whole project, to keep somewhere else. */
function packProject({ id, name }) {
  const state = h("div", { className: "part", role: "status" }), closed = new AbortController();
  const box = dialog(t("pack_title", name), [h("p", {}, t("pack_help")),
    form(field(t("pack_password"), h("input", { name: "password", className: "ltr", required: true, minLength: 12, maxLength: 100, autocomplete: "off", spellcheck: false, value: strongPassword() }), t("pack_password_help")), t("pack_make"), async (data) => {
      const bar = packBar(t("pack_works"));
      state.replaceChildren(bar.show);
      try {
        const made = await ask("pack", { do: "make", project: id, password: data.get("password").trim(), day: new Date().toLocaleDateString("sv") }, closed.signal);
        state.replaceChildren(h("p", {}, t("pack_ready", size(made.size))), ...(made.lost ? [h("p", { className: "error" }, t("pack_lost", made.lost))] : []), h("div", { className: "actions" }, h("a", { className: "button main", href: `/api/pack/${made.file}`, download: made.name }, icon("download"), t("pack_download"))));
      } catch (error) { state.replaceChildren(); throw error; } finally { bar.stop(); }
    }), state]);
  box.addEventListener("close", () => closed.abort());
}

/** And back: the project comes in beside the others, and nothing that is there changes. */
async function unpackProject(file) {
  const bar = h("progress", { max: 1, value: 0, "aria-label": t("unpack_sends") }), state = h("div", { className: "part", role: "status" }, h("div", { className: "toolbar" }, t("unpack_sends"), bar)), closed = new AbortController();
  const box = dialog(t("unpack_title"), [h("p", {}, h("b", {}, fileParts(file.name)), " ", h("span", { className: "muted" }, ltr(size(file.size)))), state]);
  let ticket = null;
  box.addEventListener("close", () => { closed.abort(); if (ticket) ask("pack", { do: "drop", file: ticket }).catch(() => {}); });
  try { ticket = (await upload("unpack", file, (part) => { bar.value = part; }, closed.signal)).file; } catch (error) { return state.replaceChildren(h("p", { className: "error" }, error.message)); }
  state.replaceChildren(openPack(ticket, t("unpack_help"), closed.signal, (name) => { ticket = null; box.close(); toast(t("unpack_done", name)); readProjects(); }));
  state.querySelector("input").focus();
}

/** Asks for the password of a file that has come in already, and opens it. */
function openPack(ticket, help, signal, done) {
  const works = h("div", { className: "part" });
  return h("div", { className: "part" }, form([h("p", {}, help), field(t("pack_password"), h("input", { name: "password", className: "ltr", required: true, autocomplete: "off", spellcheck: false }))], t("unpack_open"), async (data) => {
    const progress = packBar(t("unpack_works"));
    works.replaceChildren(progress.show);
    try { done((await ask("pack", { do: "open", file: ticket, password: data.get("password").trim() }, signal)).name); } finally { progress.stop(); works.replaceChildren(); }
  }), works);
}

/** Notes of a recording that are not in the song yet are lost with another song. */
const leaveSong = (go) => score?.taken ? leaveScore(go) : go();
const openProject = (id) => leaveSong(async () => {
  if (!await act("open", { id })) return;
  await load();
  forgetSong();
  show("song");
});

const newProject = () => leaveSong(askProject);
function askProject() {
  // Only the rates that the chosen card says it can do are offered.
  const chosen = whole.cards.filter((card) => [whole.wanted.input, whole.wanted.output].includes(card.id));
  const rates = [44100, 48000, 96000].filter((rate) => chosen.length === 0 ? rate !== 96000 : chosen.every((card) => card.rates.includes(rate)));
  const box = dialog(t("project_new"), form([
    field(t("project_name"), h("input", { name: "name", required: true, maxLength: 100 })),
    field(t("project_client"), h("input", { name: "client", maxLength: 100 })), albumField(chosenAlbum()),
    h("div", { className: "columns" },
      field(t("rate"), h("select", { name: "rate" }, options((rates.length ? rates : [48000]).map((rate) => [rate, leftward(`${rate / 1000} kHz · 24 bit`)]), 48000))),
      field(t("tempo"), h("input", { name: "tempo", type: "number", className: "ltr", min: 30, max: 300, step: "any", value: 100, required: true })),
      field(t("beats"), h("select", { name: "beats" }, barChoices(4)))),
  ], t("project_create"), async (data) => {
    await ask("do", { do: "create", name: data.get("name"), client: data.get("client"), album: data.get("album"), rate: Number(data.get("rate")), tempo: Number(data.get("tempo")), beats: Number(data.get("beats")) });
    box.close();
    await load();
    forgetSong();
    show("song");
  }));
}

function projectDetails() {
  const song = project();
  const box = dialog(t("project_details"), form([
    field(t("project_name"), h("input", { name: "name", required: true, maxLength: 100, value: song.name })),
    field(t("project_client"), h("input", { name: "client", maxLength: 100, value: song.client })), albumField(song.album ?? ""),
    field(t("project_stage"), h("select", { name: "stage" }, options(["idea", "recording", "editing", "mixing", "done"].map((stage) => [stage, t(`stage_${stage}`)]), song.stage))),
    field(t("project_notes"), h("textarea", { name: "notes", rows: 5, maxLength: 5000, value: song.notes })),
  ], t("save"), async (data) => {
    await ask("do", { do: "details", name: data.get("name"), client: data.get("client"), album: data.get("album"), notes: data.get("notes"), stage: data.get("stage") });
    box.close();
  }));
}

async function projectVersions() {
  await readProjects();
  const kept = projects?.find((item) => item.id === whole.current.id)?.versions ?? [];
  const box = dialog(t("versions"), [h("p", {}, t("versions_help")),
    is("engineer") && form(field(t("version_name"), h("input", { name: "name", required: true, maxLength: 60 })), t("version_keep"), async (data) => {
      await ask("do", { do: "keep", name: data.get("name") });
      box.close();
      toast(t("version_kept"));
    }),
    kept.length > 0 && h("ul", { className: "list" }, kept.map((version) => h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, version.name)), h("span", { className: "muted" }, date(version.time))),
      is("engineer") && button(t("version_restore"), async () => { if (await act("restore", { version: version.file })) { box.close(); toast(t("version_restored")); } }, "small", { disabled: recording }))))]);
}

// ---------------------------------------------------------------- settings

function settingsPage() {
  const sections = { card: cardSettings, midi: midiSettings, look: lookSettings, password: passwordSettings, ...(is("engineer") && { copies: copiesSettings }), ...(is("admin") && { users: userSettings, activity: activitySettings }), about: aboutSettings };
  if (!(settingsSection in sections)) settingsSection = "look";
  return [pageHead(t("page_settings")), h("div", { className: "page-body" }, h("div", { className: "settings" },
    h("nav", { className: "sections", "aria-label": t("page_settings") }, Object.keys(sections).map((name) =>
      h("button", { type: "button", "aria-current": String(name === settingsSection), onclick: () => { settingsSection = name; draw(); } }, t(`settings_${name}`)))),
    h("div", { className: "part" }, sections[settingsSection]())))];
}

function cardSettings() {
  const inputMeters = part("div", "part", () => [whole.card?.inputs], () => {
    const count = Math.min(whole.card?.inputs ?? 0, 64);
    if (!count) return h("p", { className: "muted" }, t("card_no_inputs"));
    return h("div", { className: "columns" }, Array.from({ length: count }, (_, input) => h("div", { className: "field" }, t("input_number", input + 1), meter(() => now.inputs?.[input] ?? 0))));
  });
  return [h("div", { className: "toolbar" }, h("h2", {}, t("settings_card")), button(t("cards_again"), () => act("cards"), "small", { symbol: "refresh" })),
    part("div", "card", () => [whole.cards, whole.wanted, whole.card, recording], () => {
      if (is("engineer")) askLevels();
      const wanted = whole.wanted, chosen = whole.cards.filter((card) => [wanted.input, wanted.output].includes(card.id));
      const most = Math.min(8192, ...chosen.map((card) => card.most || 8192)), least = Math.max(32, ...chosen.map((card) => card.least));
      const buffers = [32, 64, 128, 256, 512, 1024, 2048].filter((frames) => frames === wanted.buffer || frames >= least && frames <= most);
      const set = (change) => { const next = { input: wanted.input, output: wanted.output, buffer: wanted.buffer, ...change }; if (next.output) act("card", next); };
      const locked = { disabled: !is("admin") || recording };
      const rate = project()?.rate ?? 48000;
      return [
        !whole.cards.length && h("p", {}, t("cards_none")),
        h("div", { className: "columns" },
          field(t("card_input"), choice(t("card_input"), [["", t("card_none")], ...whole.cards.filter((card) => card.inputs).map((card) => [card.id, `${card.name} (${card.inputs})`])], wanted.input ?? "", (value) => set({ input: value || null }), locked)),
          field(t("card_output"), choice(t("card_output"), [...(wanted.output ? [] : [["", t("card_none")]]), ...whole.cards.filter((card) => card.outputs).map((card) => [card.id, `${card.name} (${card.outputs})`])], wanted.output ?? "", (value) => set({ output: value }), locked)),
          field(t("card_buffer"), choice(t("card_buffer"), buffers.map((frames) => [frames, leftward(`${frames} · ${(frames * 1000 / rate).toFixed(1)} ms`)]), wanted.buffer, (value) => set({ buffer: Number(value) }), locked), t("card_buffer_help"))),
        h("p", {}, h("span", { className: `lamp ${whole.card ? "good" : "wait"}` }, whole.card ? t("card_works", `${whole.card.rate / 1000} kHz`) : t("state_no_card"))),
        chosen.length > 0 && h("p", { className: "muted" }, t("card_rates"), " ", ltr([44100, 48000, 96000].filter((one) => chosen.every((card) => card.rates.includes(one))).map((one) => `${one / 1000} kHz`).join(" · ") || "—")),
        wanted.input && wanted.output && clockOf(wanted.input) !== clockOf(wanted.output) && h("p", {}, t("card_two")),
        !is("admin") && h("p", { className: "muted" }, t("admin_only"))];
    }),
    phonesSettings(), h("h3", {}, t("card_levels")), inputMeters, is("engineer") && ownLevels(),
    h("h3", {}, t("measure")), h("p", {}, t("measure_help")),
    is("engineer") && h("div", { className: "toolbar" }, field(t("measure_input"), h("input", { type: "number", id: "measure-input", className: "ltr", min: 1, max: 64, value: 1 })),
      button(t("measure_start"), async () => { if (await act("measure", { input: Number(document.getElementById("measure-input").value) - 1 })) toast(t("measure_runs")); }, "", { symbol: "measure" }))];
}

/** The singer's own mix, on outputs of its own, and the microphone in the control room. */
function phonesSettings() {
  return [h("h3", {}, t("phones")), part("div", "card", () => [whole.cards, whole.wanted.output, whole.card, { ...whole.phones, volume: 0, talk_volume: 0 }, recording], () => {
    const { output, talk, only_click } = whole.phones, off = { disabled: !is("engineer") || recording };
    const outputs = Math.min(whole.cards.find((card) => card.id === whole.wanted.output)?.outputs ?? 2, 64), inputs = Math.min(whole.card?.inputs ?? 0, 64);
    const pairs = Array.from({ length: Math.max(0, Math.floor(outputs / 2) - 1) }, (_, index) => index * 2 + 2), voices = Array.from({ length: inputs }, (_, input) => input);
    // What was chosen for another card stays in the list, so that it can be seen.
    if (output !== null && !pairs.includes(output)) pairs.push(output);
    if (talk !== null && !voices.includes(talk)) voices.push(talk);
    return [h("div", { className: "columns" },
      pairs.length > 0 ? field(t("phones_output"), choice(t("phones_output"), [["", t("phones_as_mix")], ...pairs.map((first) => [first, t("output_pair", `${first + 1}+${first + 2}`)])], output ?? "", (value) => setPhones({ output: value ? Number(value) : null }), off), t("phones_help"))
        : h("p", { className: "muted" }, t("phones_two")),
      field(t("talk_input"), choice(t("talk_input"), [["", t("talk_none")], ...voices.map((input) => [input, t("input_number", input + 1)])], talk ?? "", (value) => setPhones({ talk: value === "" ? null : Number(value) }), off), t("talk_help"))),
      output !== null && whole.card && output + 2 > whole.card.outputs && h("p", {}, h("span", { className: "lamp wait" }, t("phones_missing"))),
      output !== null && knob(t("phones_volume"), () => whole.phones.volume, (value) => setPhones({ volume: value }), { ...level, disabled: !is("musician") }),
      output !== null && check(t("phones_click"), only_click, (value) => setPhones({ only_click: value }), { disabled: !is("engineer") }),
      talk !== null && knob(t("talk_volume"), () => whole.phones.talk_volume, (value) => setPhones({ talk_volume: value }), level)];
  })];
}
function setPhones(change) {
  whole.phones = { ...whole.phones, ...change };
  if ("volume" in change) send("phones_volume", "phones_volume", change); else send("phones", "phones", { phones: whole.phones });
}

/** What gives a card its pace: on Linux several parts of one card share it. */
const clockOf = (id) => id.replace(/,DEV=.*/, "");

let levels = null; // the volumes of the cards themselves, as their drivers tell them
async function askLevels() {
  try { levels = (await ask("levels")).cards; } catch { levels = null; }
  refresh();
}
function levelName(name, input) {
  if (/^\d+$/.test(name)) return t(input ? "input_number" : "output_number", name); // on a Mac a plug has only its number
  const [, base, number, boost] = name.match(/^(.*?)( \d+)?( Boost)?$/);
  const known = `${WORDS[`level_${base}`] ? t(`level_${base}`) : base}${number ?? ""}`;
  return boost ? t("level_boost", known) : known;
}
function ownLevels() {
  const control = (card, { name, index, input, volume, on, choice: chosen, choices }) => {
    const set = (change) => send(`level ${card} ${name} ${index} ${input} ${Object.keys(change)}`, "level", { card, setting: { name, index, input, ...change } });
    const label = `${levelName(name, input)}${index ? ` ${index + 1}` : ""}`;
    return h("div", { className: "part" },
      volume !== null && knob(label, () => volume, (value) => set({ volume: value }), { min: 0, max: 1, step: 0.01, text: percent }),
      on !== null && check(volume === null ? label : t("level_on"), on, (value) => set({ on: value }), { "aria-label": `${label}: ${t("level_on")}` }),
      chosen !== null && field(label, choice(label, choices.map((words, number) => [number, words]), chosen, (value) => set({ choice: Number(value) }))));
  };
  return part("div", "part", () => levels, () => levels && [h("h3", {}, t("own_levels")), h("p", { className: "muted" }, t(levels.some((card) => card.levels.length) ? "own_levels_help" : "own_levels_none")),
    levels.filter((card) => card.levels.length).map((card) => h("div", { className: "card" }, levels.length > 1 && h("h3", {}, h("bdi", {}, card.name)), [true, false].map((input) => {
      const some = card.levels.filter((level) => level.input === input);
      return some.length > 0 && h("fieldset", {}, h("legend", {}, t(input ? "own_levels_in" : "own_levels_out")), h("div", { className: "columns" }, some.map((level) => control(card.id, level))));
    })))]);
}

function midiSettings() {
  return [h("h2", {}, t("settings_midi")), h("p", {}, t("midi_help")), part("div", "card", () => [whole.midi, whole.wires], () => {
    const { wires } = whole, inputs = whole.midi?.inputs ?? [];
    const known = [...new Set([...inputs, ...(wires.keyboard ? [wires.keyboard] : [])])];
    return [h("div", { className: "columns" },
      field(t("midi_keyboard"), choice(t("midi_keyboard"), [["", t("midi_none")], ...known.map((name) => [name, name])], wires.keyboard ?? "", (value) => act("wires", { wires: { ...wires, keyboard: value || null } }), { disabled: !is("engineer") })),
      field(t("midi_channel"), choice(t("midi_channel"), [["", t("midi_all")], ...Array.from({ length: 16 }, (_, index) => [index + 1, String(index + 1)])], wires.channel ?? "", (value) => act("wires", { wires: { ...wires, channel: value ? Number(value) : null } }), { disabled: !is("engineer") }))),
      h("p", {}, h("span", { className: `lamp ${whole.midi?.keyboard ? "good" : "wait"}` }, t(whole.midi?.keyboard ? "midi_connected" : inputs.length ? "midi_choose" : "midi_nothing")))];
  })];
}

function lookSettings() {
  const themes = part("div", "themes", () => document.documentElement.dataset.theme, () => THEMES.map((name) =>
    h("button", { type: "button", "aria-pressed": String(name === document.documentElement.dataset.theme), onclick: () => { localStorage.setItem("theme", name); setLook(name, localStorage.getItem("size")); refresh(); } }, h("span", { className: `swatch ${name}` }), t(`theme_${name}`))), { role: "group", "aria-label": t("theme") });
  return [h("h2", {}, t("settings_look")), h("div", { className: "card" }, h("fieldset", {}, h("legend", {}, t("theme")), themes),
    h("div", { className: "columns" },
      field(t("text_size"), choice(t("text_size"), SIZES.map((value, index) => [value, t(`size_${index}`)]), localStorage.getItem("size") ?? SIZES[0], (value) => { localStorage.setItem("size", value); setLook(localStorage.getItem("theme"), value); draw(); })),
      field(t("language"), languagePicker(draw)))),
    h("h3", {}, t("second_screen")), h("p", {}, t("second_screen_help")),
    h("div", { className: "actions" }, h("a", { className: "button", href: "/#mixer", target: "_blank" }, icon("mixer"), t("open_mixer")), h("a", { className: "button", href: "/#keys", target: "_blank" }, icon("keys"), t("open_keys")))];
}

const passwordSettings = () => [h("h2", {}, t("settings_password")), h("div", { className: "card" }, form([
  field(t("password_now"), h("input", { name: "current", type: "password", className: "ltr", autocomplete: "current-password", required: true })),
  field(t("password_new"), h("input", { name: "new", type: "password", className: "ltr", autocomplete: "new-password", required: true }), t("error_short_password")),
], t("password_change"), async (data) => { await ask("password", { current: data.get("current"), new: data.get("new") }); draw(); toast(t("password_changed")); }))];

const roleOptions = () => ROLES.map((role) => [role, t(`role_${role}`)]);
function userSettings() {
  const read = async () => { try { settingsData.users = (await ask("users")).users; } catch (error) { toast(error.message); } refresh(); };
  const change = async (body) => { try { await ask("users", body); } catch (error) { toast(error.message); } read(); };
  read();
  return [h("h2", {}, t("settings_users")), h("ul", { className: "muted" }, ROLES.map((role) => h("li", {}, h("b", {}, t(`role_${role}`)), " · ", t(`role_${role}_help`)))),
    part("ul", "list", () => settingsData.users, () => (settingsData.users ?? []).map((user) => h("li", {},
      h("div", { className: "what" }, h("b", {}, ltr(user.name)), h("span", { className: "muted" }, t(user.enrolled ? "user_enrolled" : "user_waits"))),
      h("div", {}, choice(t("role"), roleOptions(), user.role, (role) => change({ do: "role", name: user.name, role }), { disabled: user.name === me.name })),
      button(t("user_reset"), () => {
        const box = dialog(t("user_reset_title", user.name), form([h("p", {}, t("user_reset_help")), field(t("password_new"), h("input", { name: "password", type: "password", className: "ltr", autocomplete: "new-password", required: true }), t("error_short_password"))],
          t("user_reset"), async (data) => { await ask("users", { do: "reset", name: user.name, password: data.get("password") }); box.close(); read(); }));
      }, "small", { symbol: "password" }),
      small("remove", t("user_remove"), () => confirmed(t("user_remove_question", user.name), t("user_remove_help"), t("user_remove"), () => change({ do: "remove", name: user.name })), "small quiet", { disabled: user.name === me.name })))),
    h("h3", {}, t("user_add")), h("div", { className: "card" }, form(h("div", { className: "columns" },
      field(t("user"), h("input", { name: "name", className: "ltr", required: true, maxLength: 32, autocomplete: "off" }), t("error_bad_user")),
      field(t("password"), h("input", { name: "password", type: "password", className: "ltr", required: true, autocomplete: "new-password" }), t("error_short_password")),
      field(t("role"), h("select", { name: "role" }, options(roleOptions(), "musician")))),
    t("user_add"), async (data) => { await ask("users", { do: "add", name: data.get("name").trim(), password: data.get("password"), role: data.get("role") }); draw(); }))];
}

function activitySettings() {
  (async () => { try { settingsData.activity = (await ask("activity")).activity; } catch (error) { toast(error.message); } refresh(); })();
  return [h("h2", {}, t("settings_activity")), h("p", { className: "muted" }, t("activity_help")),
    part("div", "list scroll-x", () => settingsData.activity, () => h("table", { className: "data" },
      h("thead", {}, h("tr", {}, ["when", "user", "what", "address"].map((name) => h("th", { scope: "col" }, t(`activity_${name}`))))),
      h("tbody", {}, (settingsData.activity ?? []).map((row) => h("tr", {}, h("td", {}, date(row.time)), h("td", {}, ltr(row.user || "—")),
        h("td", {}, t(`did_${row.what}`), row.more !== null && row.what !== "signed_in" && [" · ", ["downloaded", "export_removed", "imported"].includes(row.what) ? fileParts(row.more) : h("bdi", {}, row.what === "sign_in_failed" ? problem(row.more) : String(row.more))]), h("td", {}, ["127.0.0.1", "::1"].includes(row.address) ? t("activity_here") : ltr(row.address)))))))];
}

const aboutSettings = () => [h("h2", {}, t("settings_about")), h("div", { className: "card" }, h("p", {}, ltr(`GeekNet Recording Studio ${me.version}`)), h("p", {}, t("about_local")), h("p", {}, t("about_korg")), h("p", {}, t("about_vst")), h("p", { className: "muted" }, t("about_sounds")),
  h("p", { className: "muted" }, t("about_others")), h("div", { className: "actions" }, h("a", { className: "button", href: "/licenses.txt", target: "_blank", rel: "noopener noreferrer" }, icon("link"), t("about_licenses"))))];

// ---------------------------------------------------------------- the guide

const guidePage = () => [pageHead(t("page_guide")), h("div", { className: "page-body" }, h("div", { className: "guide" },
  GUIDE.map(({ title, steps, text }) => h("section", { className: "part" }, h("h2", {}, title[Object.keys(LANGUAGES).indexOf(language)]),
    text && h("p", {}, text[Object.keys(LANGUAGES).indexOf(language)]), steps && h("ol", {}, steps[Object.keys(LANGUAGES).indexOf(language)].map((line) => h("li", {}, line))))),
  [["shortcuts", SHORTCUTS], ["shortcuts_score", SCORE_KEYS]].map(([title, list]) => h("section", { className: "part" }, h("h2", {}, t(title)), h("table", { className: "data" }, h("tbody", {}, list.map(([keys, words]) =>
    h("tr", {}, h("td", {}, h("kbd", {}, keys)), h("td", {}, t(words))))))))))];

/** A level, in decibels on the screen: from -60 to 0. */
const share = (level) => level <= 0.001 ? 0 : Math.min(1, 1 + 20 * Math.log10(level) / 60);
function meter(read, className = "meter") {
  const bar = h("i");
  let shown = 0;
  follow(bar, () => {
    // It falls slowly enough to be read.
    const level = Math.max(share(read()), shown - 0.035);
    if (Math.abs(level - shown) < 0.002) return;
    shown = level;
    bar.style.clipPath = className === "tall" ? `inset(${100 - level * 100}% 0 0 0)` : `inset(0 ${100 - level * 100}% 0 0)`;
  });
  return h("div", { className, "aria-hidden": "true" }, bar);
}

addEventListener("DOMContentLoaded", () => { setLanguage(); begin(); });
