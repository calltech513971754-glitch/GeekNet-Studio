"use strict";

// ---------------------------------------------------------------- small tools

const app = document.getElementById("app");
let language = localStorage.getItem("language") in LANGUAGES ? localStorage.getItem("language") : "he";
let page = "production";
let state = null;
let recordings = [];
let users = [];
let sourceFilter = "all";
let sourceSearch = "";
let settingsSection = "theme";
let streamControl = null;
let wantedChannel = localStorage.getItem("channel");     // the server decides whether it may be opened
const PANELS = ["picture", "sound", "files", "green"];
let panel = PANELS.includes(localStorage.getItem("panel")) ? localStorage.getItem("panel") : "picture";
let upload = null;       // {name, done, request} while a file is being sent
let listening = null;
let parts = [];          // [function that picks data, function that draws, last data]

function t(key, value) {
  const entry = WORDS[key];
  const words = entry ? entry[Object.keys(LANGUAGES).indexOf(language)] : key;
  // Isolated, so an English name does not disturb a Hebrew sentence.
  return value === undefined ? words : words.replace("{}", `\u2068${value}\u2069`);
}

function h(tag, options = {}, ...children) {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(options)) {
    if (key.startsWith("on")) element.addEventListener(key.slice(2), value);
    else if (key in element && key !== "list") element[key] = value;
    else if (value !== undefined && value !== null) element.setAttribute(key, value);
  }
  element.append(...children.flat().filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", `icon ${name}`);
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
const avatar = (symbol) => h("span", { className: "avatar" }, icon(symbol));
const field = (label, input, hint) =>
  h("label", { className: "field" }, label, input, hint && h("span", { className: "muted" }, hint));
const options = (list, selected) =>
  list.map(([value, label]) => h("option", { value, selected: String(value) === String(selected) }, label));

let toastTimer;
function toast(message) {
  const box = document.getElementById("toast");
  box.textContent = message;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { box.textContent = ""; }, 6000);
}

// Always about the channel that is on the screen, not one that is still opening.
async function post(name, body = {}) {
  if (state?.channel) body = { channel: state.channel, ...body };
  let response, data;
  try {
    response = await fetch(`/api/${name}`, {
      method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
    data = await response.json();
  } catch {
    throw new Error(t("connection_lost"));
  }
  if (response.ok) return data;
  if (response.status === 401 && name !== "login") signIn(t("signed_out"));
  throw Object.assign(new Error(t(data.error === "on_program" ? "on_program_error" : data.error)), { code: data.error });
}

async function act(name, body) {
  try { await post(name, body); return true; } catch (error) { toast(error.message); return false; }
}

const clockTime = (seconds) => new Date(seconds * 1000).toLocaleTimeString("he-IL");
function elapsed(since) {
  const total = Math.max(0, Math.floor(state.time - since));
  return [total / 3600, total / 60 % 60, total % 60].map((n) => String(Math.floor(n)).padStart(2, "0")).join(":");
}

// ---------------------------------------------------------------- signing in

// Both versions of the logo are in the page; the theme shows the one that fits.
const brandImage = (name, more) => [["on-dark", ""], ["on-light", "-light"]].map(([when, suffix]) =>
  h("img", { ...more, className: `${more.className ?? ""} ${when}`, src: `/${name}${suffix}.png` }));

function themePicker() {
  const choices = THEMES.map((name) => h("button", { type: "button", onclick: () => {
    localStorage.setItem("theme", name);
    setTheme(name);
    mark();
  } }, h("span", { className: `swatch ${name}` }), t(`theme_${name}`)));
  function mark() {
    choices.forEach((choice, index) =>
      choice.setAttribute("aria-pressed", String(THEMES[index] === document.documentElement.dataset.theme)));
  }
  mark();
  return h("div", { className: "themes", role: "group", "aria-label": t("theme") }, choices);
}

function languagePicker(redraw) {
  return h("select", { "aria-label": t("language"), onchange: (event) => {
    language = event.target.value;
    localStorage.setItem("language", language);
    setLanguage();
    redraw();
  } }, options(Object.entries(LANGUAGES), language));
}

function setLanguage() {
  document.documentElement.lang = language;
  document.documentElement.dir = language === "en" ? "ltr" : "rtl";
}

function step(title, content, submitLabel, submit, message = "") {
  const error = h("p", { className: "error", role: "alert" }, message);
  const send = h("button", { type: "submit", className: "main" }, submitLabel);
  const form = h("form", { onsubmit: async (event) => {
    event.preventDefault();
    send.disabled = true;
    error.textContent = "";
    try { await submit(new FormData(form)); } catch (problem) { error.textContent = problem.message; }
    send.disabled = false;
  } }, h("h1", {}, title), content, error, h("div", { className: "actions" }, send));
  app.replaceChildren(h("main", { className: "sign-in" },
    brandImage("logo", { className: "logo", alt: "GeekNet, Network of Things", width: 1290, height: 304 }), form));
  form.querySelector("input")?.focus();
}

function signIn(message = "") {
  streamControl?.abort();
  stopListening();
  state = null;
  page = "production";
  users = [];
  recordings = [];
  document.getElementById("toast").textContent = "";
  for (const id of Object.keys(pictures)) delete pictures[id];
  for (const id of Object.keys(waiting)) delete waiting[id];
  sourceFilter = "all";
  sourceSearch = "";
  reports = { ...NO_REPORTS };
  fault = noFault();
  comingFrom = "production";
  guideTopic = 0;
  upload?.request.abort();
  document.querySelector("dialog")?.remove();
  step(t("sign_in"), [
    field(t("user"), h("input", { name: "name", className: "ltr", autocomplete: "username", required: true })),
    field(t("password"), h("input", { name: "password", type: "password", className: "ltr", autocomplete: "current-password", required: true })),
    field(t("language"), languagePicker(() => signIn(message))),
  ], t("next"), async (data) => {
    codeStep(await post("login", { name: data.get("name"), password: data.get("password") }));
  }, message);
}

// A studio from the installation disc has no users yet. The code is on the computer's own screen.
function firstSetup() {
  step(t("setup"), [
    h("p", {}, t("setup_help")),
    field(t("setup_code"), h("input", { name: "code", className: "ltr", autocomplete: "off", required: true, maxLength: 12 })),
    field(t("user"), h("input", { name: "name", className: "ltr", autocomplete: "username", required: true, maxLength: 32 }), t("bad_user")),
    field(t("password"), h("input", { name: "password", type: "password", className: "ltr", autocomplete: "new-password", required: true }), t("new_password_help")),
    field(t("language"), languagePicker(firstSetup)),
  ], t("setup_create"), async (data) => {
    const account = { name: data.get("name").trim(), password: data.get("password") };
    await post("setup", { ...account, code: data.get("code") });
    codeStep(await post("login", account));
  });
}

async function begin() {
  try { if ((await (await fetch("/api/setup")).json()).needed) return firstSetup(); } catch { /* the stream shows that there is no connection */ }
  open();
}

function codeStep(found) {
  const code = h("input", { name: "code", className: "ltr", autocomplete: "one-time-code", required: true, maxLength: 20 });
  const enrolling = found.step === "enroll";
  step(t(enrolling ? "enroll" : "sign_in"), [
    enrolling && h("p", {}, t("enroll_help")),
    enrolling && h("img", { src: found.qr, alt: "QR" }),
    enrolling && h("p", { className: "muted" }, t("enroll_manual"), h("br"), h("bdi", { className: "ltr" }, found.secret)),
    field(t("code"), code, enrolling ? null : t("code_help")),
  ], t("enter"), async (data) => {
    const result = await post("login", { ticket: found.ticket, code: data.get("code") });
    if (result.recovery.length) showRecovery(result.recovery); else open();
  });
}

function showRecovery(codes) {
  step(t("recovery"), [h("p", {}, t("recovery_help")),
    h("ul", { className: "codes ltr" }, codes.map((code) => h("li", {}, code)))],
    t("recovery_done"), async () => open());
}

// ---------------------------------------------------------------- live connection

async function open() {
  streamControl?.abort();
  const control = streamControl = new AbortController();
  while (!control.signal.aborted) {
    try {
      const response = await fetch(`/api/stream?channel=${encodeURIComponent(wantedChannel ?? "")}`, { signal: control.signal });
      if (response.status === 401) return signIn();
      await readStream(response.body.getReader());
    } catch { /* tried again below */ }
    if (control.signal.aborted) return;
    if (state) toast(t("connection_lost"));
    await new Promise((resolve) => setTimeout(resolve, 2000));
  }
}

// Message: name length (1 byte), name, body length (4 bytes), body.
async function readStream(reader) {
  let buffer = new Uint8Array(0);
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    const joined = new Uint8Array(buffer.length + value.length);
    joined.set(buffer); joined.set(value, buffer.length);
    let at = 0;
    for (;;) {
      const nameEnd = at + 1 + joined[at];
      if (joined.length < at + 1 || joined.length < nameEnd + 4) break;
      const size = new DataView(joined.buffer, nameEnd, 4).getUint32(0);
      const end = nameEnd + 4 + size;
      if (joined.length < end) break;
      receive(new TextDecoder().decode(joined.subarray(at + 1, nameEnd)), joined.slice(nameEnd + 4, end));
      at = end;
    }
    buffer = joined.slice(at);
  }
}

async function receive(name, body) {
  if (name === "state") {
    const before = state;
    state = JSON.parse(new TextDecoder().decode(body));
    if (state.version !== NEWS[0].version && sessionStorage.getItem("reloaded") !== state.version) {
      sessionStorage.setItem("reloaded", state.version);      // the studio was updated: so must this page
      return location.reload();
    }
    if (before && state.channel !== before.channel) { recordings = []; if (listening) { stopListening(); if (state.channel) listen(); } }
    if (state.me.role !== before?.me.role || state.channel !== before.channel) draw(); else refresh();
    return;
  }
  if (name === "levels") return showLevels(JSON.parse(new TextDecoder().decode(body)));
  const canvas = pictures[name];
  if (!canvas?.isConnected) { waiting[name] = body; return; }     // drawn once it is on the page
  const image = await createImageBitmap(new Blob([body], { type: "image/jpeg" }));
  if (canvas.width !== image.width) { canvas.width = image.width; canvas.height = image.height; }
  canvas.getContext("2d").drawImage(image, 0, 0);
  image.close();
}

// ---------------------------------------------------------------- drawing

// A part is redrawn only when its own data changes, so typing is never interrupted.
function part(tag, className, pick, drawPart) {
  const element = h(tag, { className });
  parts.push({ pick, last: null, draw: () => {
    // A tile keeps the focus, or the next Enter, meant for the list, would run AUTO.
    const held = element.contains(document.activeElement) && document.activeElement.dataset.tile;
    element.replaceChildren(...[drawPart()].flat().filter(Boolean));
    if (held) [...element.children].find((item) => item.dataset.tile === held)?.focus({ preventScroll: true });
  } });
  return element;
}

function refresh() {
  for (const item of parts) {
    const data = JSON.stringify(item.pick());
    if (data !== item.last) { item.last = data; item.draw(); }
  }
  for (const [name, body] of Object.entries(waiting)) {
    if (pictures[name]?.isConnected) { delete waiting[name]; receive(name, body); }
  }
  for (const slider of app.querySelectorAll("[data-fader]")) {
    if (slider === document.activeElement) continue;
    const key = slider.dataset.fader;
    const volume = key === "master" ? state.master.volume : heard().find((source) => source.id === key)?.audio.volume;
    if (volume !== undefined && Number(slider.value) !== volume) {
      slider.value = volume;
      slider.nextSibling.textContent = volume <= LOWEST ? "−∞" : `${volume} dB`;
    }
  }
}

// The server decides what each role may do; the interface only leaves out what would be refused.
const ROLES = ["viewer", "operator", "admin"];
const is = (needed) => ROLES.indexOf(state.me.role) >= ROLES.indexOf(needed);

const PAGE_NAMES = { outputs: "outputs_short", users: "users_short", faults: "faults_short" };

function draw() {
  parts = [];
  const pages = { production: productionPage, ...(is("admin") && { sources: sourcesPage }),
    ...(is("operator") && { outputs: outputsPage }), ...(is("admin") && { users: usersPage, reports: reportsPage }),
    faults: faultsPage, settings: settingsPage, guide: guidePage };
  if (!(page in pages)) page = "production";
  const content = [state.channel || !["production", "sources", "outputs"].includes(page) ? pages[page]()
    : h("p", { className: "empty no-channel" }, t("no_channel"))].flat().filter(Boolean);
  app.replaceChildren(h("div", { className: "studio" }, rail(),
    page === "production" && state.channel ? h("main", { className: "production" }, content) : h("main", {}, pageHead(page), h("div", { className: "page-body" }, content)),
    dock(Object.keys(pages).filter((name) => name !== "settings" && name !== "guide"))));
  refresh();
}

function show(name) {
  if (page !== "faults") comingFrom = page;
  page = name;
  draw();
}

function openChannel(id) {
  wantedChannel = id;
  localStorage.setItem("channel", id);
  open();
}

// Shown only when there is something to choose from.
function channelPicker() {
  return part("div", "channels", () => [state.channels, state.channel], () => state.channels.length > 1 && [
    h("span", { className: "muted" }, t("tv_channel")),
    state.channels.map((item) => h("button", { type: "button", title: item.name, onclick: () => openChannel(item.id), "aria-pressed": String(item.id === state.channel) },
      h("span", { className: `lamp ${item.live ? "live" : item.recording ? "record" : ""}` }, h("bdi", {}, item.name)),
      (item.live || item.recording) && h("span", { className: "hidden-text" }, t(item.live ? "live" : "recording"))))].flat());
}

const pageHead = (name) => h("header", { className: "page-head" },
  h("div", {}, h("h1", {}, t(name)), h("p", { className: "muted" }, t(`${name}_help`))),
  h("img", { src: "/logo-light.png", alt: "GeekNet" }));

function rail() {
  return h("aside", { className: "rail" },
    h("button", { type: "button", className: "home", title: t("production"), "aria-label": `GeekNet Studio, ${t("production")}`, onclick: () => show("production") },
      h("img", { src: "/icon.png", alt: "" })),
    h("hr"),
    is("admin") && h("button", { type: "button", className: "add", title: t("add_source"), "aria-label": t("add_source"), onclick: () => sourceDialog() }, icon("plus")),
    listenButton(),
    h("span", { className: "space" }),
    railItem("leave", t("sign_out"), async () => { await act("logout"); signIn(); }),
    railItem("settings", t("settings"), () => show("settings"), { "aria-current": page === "settings" ? "page" : null }),
    railItem("guide", t("guide"), () => show("guide"), { "aria-current": page === "guide" ? "page" : null }),
    newsButton(),
    part("div", "on-air numbers", airTime, onAir),
    h("span", { className: "version" }, `v${state.version}`, state.trial && h("div", {}, t("trial_version"))));
}

const railItem = (symbol, label, onclick, more) =>
  h("button", { type: "button", className: "item", title: label, onclick, ...more }, icon(symbol), h("span", {}, label));

function dock(names) {
  return h("nav", { className: "dock", "aria-label": t("main_navigation") }, names.map((name) =>
    h("button", { type: "button", onclick: () => show(name), "aria-current": name === page ? "page" : null },
      icon(name), h("span", {}, t(PAGE_NAMES[name] ?? name)),
      name === "sources" && part("b", "badge", offlineCount, offlineBadge))));
}

const isLost = (source) => source.status !== "online" && source.status !== "waiting";
const offlineCount = () => state.sources.filter(isLost).length;
const offlineBadge = () => offlineCount() ? [String(offlineCount()), h("span", { className: "hidden-text" }, t("filter_offline"))] : null;

// What all the destinations of this channel are doing, in one word.
function streaming() {
  const active = state.destinations.filter((item) => item.on), live = active.filter((item) => item.since);
  return { lamp: !active.length ? "" : active.every((item) => item.status === "live") ? "live" : "wait",
    word: t(!active.length ? "off_air" : active.find((item) => item.status !== "live")?.status ?? "live"),
    names: active.map((item) => `${item.name}: ${t(item.status)}`).join("\n"),
    since: live.length ? Math.min(...live.map((item) => item.since)) : null };
}

const airTime = () => [state.recording, state.destinations, state.recording.on || state.destinations.some((item) => item.on) ? state.time | 0 : 0];

function onAir() {
  const { lamp, word, names, since } = streaming();
  return [
    h("div", { title: names }, h("span", { className: `lamp ${lamp}` }), word, since && h("span", { className: "ltr" }, elapsed(since))),
    state.recording.on && h("div", {}, h("span", { className: "lamp record" }), t("recording"),
      state.recording.since && h("span", { className: "ltr" }, elapsed(state.recording.since))),
  ];
}

// Kept between redraws, so a picture never blinks when something around it changes.
const pictures = {};
const waiting = {};     // the newest picture of each camera that is not on the page now
function pictureOf(id, width, height, label) {
  return pictures[id] ??= h("canvas", { "data-picture": id, width, height, role: "img", "aria-label": label });
}

const allScenes = () => [...state.sources, ...state.scenes];
// The channel's own files are switched and mixed like a camera.
const PLAYER = "player";
const filesSource = () => state.library.length || state.background.version ? [{ id: PLAYER, name: t("files"), status: state.player.on ? "playing" : "stopped", audio: state.player.audio, has_sound: true }] : [];
const heard = () => [...state.sources, ...filesSource()];
const nameOf = (id) => [...allScenes(), ...filesSource()].find((item) => item.id === id)?.name ?? t("nothing");

// ---------------------------------------------------------------- production

function monitor(kind, title) {
  return h("section", { className: `monitor ${kind}` },
    h("div", { className: "title" }, h("b", {}, title),
      part("span", "", () => [state[kind], isGone(state[kind])], () => [isGone(state[kind]) && h("b", { className: "error" }, t("no_picture"), " · "),
        h("bdi", {}, state[kind] ? nameOf(state[kind]) : t("nothing"))])),
    pictureOf(kind, 640, 360, title),
    kind === "program" && meter("program"),
    kind === "program" && part("p", "muted", () => state.delay, () => state.delay.seconds ? t("delay_now", state.delay.seconds) : null));
}

// The sign changes every second and the buttons do not, so a press is never lost.
function broadcastBar() {
  const recording = () => h("button", { type: "button", className: state.recording.on ? "danger" : "", onclick: () => act("record", { on: !state.recording.on }) },
    icon(state.recording.on ? "stop" : "record"), t(state.recording.on ? "record_stop" : "record_start"));
  return h("div", { className: "broadcast" },
    part("div", "signs numbers", airTime, () => {
      const { lamp, word, names, since } = streaming();
      return [h("strong", { className: `sign ${lamp}`, title: names }, word, since && h("bdi", { className: "ltr" }, elapsed(since))),
        state.recording.on && h("strong", { className: "sign record" }, h("span", { className: "lamp record" }), t("recording"),
          state.recording.since && h("bdi", { className: "ltr" }, elapsed(state.recording.since)))];
    }),
    is("operator") && part("div", "actions", () => [state.destinations.map((item) => [item.id, item.name, item.on]), state.recording.on], () => {
      const on = state.destinations.filter((item) => item.on), off = state.destinations.filter((item) => !item.on);
      return [!on.length || off.length ? button(t("go_live"), () => off.length ? goLive(off) : show("outputs"), "", { symbol: "outputs" }) : null,
        on.length ? button(t("end_live"), () => endLive(on), "danger", { symbol: "stop" }) : null, recording()];
    }));
}

/** Asks before Program goes out, and where to when there are several destinations. */
function streamDialog(items, command, question, which, submit, content, danger) {
  const boxes = items.map((item) => h("input", { type: "checkbox", checked: danger || items.length === 1 }));
  dialog(items.length === 1 ? t(question, items[0].name) : t(which),
    h("div", { className: "content" }, items.length > 1 && items.map((item, index) => h("label", { className: "check" }, boxes[index], h("bdi", {}, item.name))), content),
    t(submit), async () => {
      const chosen = items.filter((item, index) => boxes[index].checked);
      if (!chosen.length) throw new Error(t("choose_destination"));
      for (const item of chosen) await post(command, { id: item.id });
    }, danger);
}

const goLive = (items) => streamDialog(items, "destination-start", "go_live_question", "go_live_where", "go_live",
  [isGone(state.program) && h("p", { className: "error" }, t("go_live_lost")), h("p", {}, t("go_live_help"))], false);
const endLive = (items) => streamDialog(items, "destination-stop", "end_live_question", "end_live_which", "end_live", h("p", {}, t("end_live_help")), true);

/** Whether no camera of it has a picture. */
function isGone(id) {
  const members = state.scenes.find((scene) => scene.id === id)?.sources ?? [id];
  const found = state.sources.filter((source) => members.includes(source.id));
  return found.length > 0 && found.every((source) => source.status !== "online");
}

/** CUT and AUTO. The studio itself checks the camera, because this page may be a moment behind. */
async function take(name) {
  try { await post(name, { check: true }); } catch (error) {
    if (error.code !== "preview_lost") toast(error.message);
    else if (!document.querySelector("dialog")) dialog(t("preview_lost"), h("p", {}, t("preview_lost_help")), t("preview_lost_take"), () => post(name), true);
  }
}

function productionPage() {
  const monitors = h("div", { className: "monitors" }, monitor("preview", "PREVIEW"), monitor("program", "PROGRAM"));
  const several = state.channels.length > 1 ? "stage several" : "stage";
  if (!is("operator")) return [sidePanel(), h("div", { className: several }, channelPicker(), broadcastBar(), monitors), h("div", { className: "tools" })];
  return [sidePanel(), h("div", { className: several }, channelPicker(), broadcastBar(), guestStrip(), monitors,
    part("div", "switch", () => state.hidden, () => [
      button("CUT", () => take("cut"), "main"),
      button("AUTO", () => take("auto")),
      button(t(state.hidden ? "show" : "hide"), () => act("hide", { on: !state.hidden }), "hide-picture",
        { "aria-pressed": String(state.hidden), symbol: state.hidden ? "show" : "hide" })])),
  h("div", { className: "tools" },
    h("div", { className: "panels" }, PANELS.map((name) => button(t(name), () => {
      panel = name;
      localStorage.setItem("panel", name);
      draw();
    }, "", { "aria-pressed": String(panel === name), symbol: name }))),
    ...(panel === "sound" ? [mixer()] : panel === "files" ? [filesPanel()] : panel === "green" ? [greenPanel()] : [
      h("div", { className: "controls" }, transitionControls(), rotationControls(), overlayControls(), lowerControls(), tickerControls(), captionControls(), slideControls(), logoControls()),
      h("p", { className: "muted" }, t("shortcuts"))]))];
}

// ---------------------------------------------------------------- remote guests

async function copyLink(source) {
  try { await navigator.clipboard.writeText(source.guest.link); toast(t("guest_copied")); } catch { prompt(t("guest_copy"), source.guest.link); }
}

const guestLine = (source) => source.guest.name ? t("guest_here", source.guest.name) : t(source.guest.room ? "guest_room" : "guest_no_room");

/** Who asks to come in, and who is in. Above the monitors, because a guest is waiting for an answer. */
function guestStrip() {
  const send = (source, action, guest) => act("guest", { id: source.id, action, guest });
  return part("div", "guests", () => state.sources.map((source) => source.guest && [source.id, source.name, source.guest]), () => state.sources.filter((source) => source.guest).flatMap((source) => [
    ...source.guest.waiting.map((guest) => h("div", { className: "asks", role: "alert" }, h("span", {}, h("b", {}, h("bdi", {}, guest.name)), " ", t("guest_asks", source.name)),
      button(t("guest_admit"), () => send(source, "admit", guest.id), "main"), button(t("guest_refuse"), () => send(source, "refuse", guest.id)))),
    source.guest.name && h("div", {}, h("span", { className: `lamp ${source.guest.since ? "good" : "wait"}` }, h("bdi", {}, source.guest.name), " · ", h("bdi", {}, source.name)),
      button(t("guest_end"), () => send(source, "end"), "danger")),
    !source.guest.name && !source.guest.waiting.length && source.guest.room && h("div", {}, h("span", { className: "muted" }, t("guest_free", source.name)), button(t("guest_copy"), () => copyLink(source), "quiet")),
  ].filter(Boolean)));
}

const FILTERS = { all: "all", offline: "offline", scenes: "scenes" };

// The cameras: search, filters and the list itself.
function sidePanel() {
  const filters = Object.entries(FILTERS).map(([name, symbol]) => h("button", { type: "button", title: t(`filter_${name}`),
    "aria-label": t(`filter_${name}`), onclick: () => { sourceFilter = name; mark(); refresh(); } }, icon(symbol),
    name === "offline" && part("b", "badge", offlineCount, offlineBadge)));
  function mark() {
    filters.forEach((item, index) => item.setAttribute("aria-pressed", String(Object.keys(FILTERS)[index] === sourceFilter)));
  }
  mark();
  return h("section", { className: "side-panel", "aria-label": t("sources") },
    h("div", {}, h("input", { type: "search", value: sourceSearch, placeholder: t("search_sources"), "aria-label": t("search_sources"), dir: "auto",
      oninput: (event) => { sourceSearch = event.target.value; refresh(); } })),
    h("div", { className: "filters" }, filters),
    is("admin") && part("div", "pair", () => state.sources.length > 1, () => [
      button(t("add_source"), () => sourceDialog(), "", { symbol: "sources" }),
      button(t("add_scene"), () => sceneDialog(), "", { symbol: "scenes", disabled: state.sources.length < 2 })]),
    part("div", "tiles", () => [[...allScenes(), ...filesSource()].map((item) => [item.id, item.name, item.status]), state.program, state.preview, sourceFilter, sourceSearch], tiles));
}

function matches(item) {
  if (sourceFilter === "scenes" && item.status) return false;
  if (item.id === PLAYER && sourceFilter !== "all") return false;
  if (sourceFilter === "offline" && (!item.status || !isLost(item))) return false;
  return item.name.toLowerCase().includes(sourceSearch.trim().toLowerCase());
}

// ---------------------------------------------------------------- sound

const LOWEST = -60;     // decibels; the bottom of every fader and meter
const meter = (id) => h("div", { className: "meter", "aria-hidden": "true" }, h("i", { "data-level": id }));

function showLevels(levels) {
  for (const bar of app.querySelectorAll("[data-level]")) {
    const level = levels[bar.dataset.level] ?? LOWEST;
    bar.style.transform = `scaleX(${Math.max(0, 1 - level / LOWEST)})`;
    bar.classList.toggle("loud", level > -6);
  }
}

function fader(key, volume, send) {
  let timer = null;
  const words = (value) => Number(value) <= LOWEST ? "−∞" : `${value} dB`;
  const shown = h("span", { className: "muted numbers ltr" }, words(volume));
  const slider = h("input", { type: "range", min: LOWEST, max: 12, step: 1, "data-fader": key, "aria-label": t("volume"),
    oninput: () => {
      shown.textContent = words(slider.value);
      timer ??= setTimeout(() => { timer = null; send(Number(slider.value)); }, 120);
    } });
  slider.value = volume;
  return h("div", { className: "fader" }, slider, shown);
}

const shaped = (audio) => Boolean(audio.low || audio.mid || audio.high || audio.cut);

// send: gets only what changed.
function equalizerDialog(title, audio, send) {
  const bands = ["low", "mid", "high"].map((band) => {
    const words = () => `${slider.value > 0 ? "+" : ""}${slider.value} dB`;
    let timer = null;
    const slider = h("input", { type: "range", min: -12, max: 12, step: 1, "aria-label": t(band), oninput: () => {
      shown.textContent = words();
      timer ??= setTimeout(() => { timer = null; send({ [band]: Number(slider.value) }); }, 120);
    } });
    slider.value = audio[band];
    const shown = h("span", { className: "muted numbers ltr" }, words());
    return { band, row: field(t(band), h("div", { className: "fader" }, slider, shown)), reset() { slider.value = 0; shown.textContent = words(); } };
  });
  const cut = h("input", { type: "checkbox", checked: audio.cut, onchange: () => send({ cut: cut.checked }) });
  dialog(`${t("equalizer")}: ${title}`, [...bands.map((item) => item.row), h("label", { className: "check" }, cut, t("equalizer_cut")),
    button(t("equalizer_reset"), () => { bands.forEach((item) => item.reset()); cut.checked = false; send({ low: 0, mid: 0, high: 0, cut: false }); }, "quiet"),
    h("p", { className: "muted" }, t("equalizer_help"))], t("close"), () => {}, false, false);
}

function mixer() {
  return h("div", {},
    part("div", "mixer", () => heard().map((source) => [source.id, source.name, source.has_sound, source.audio.mode, shaped(source.audio)]), () => heard().map((source) => {
      const mode = h("select", { "aria-label": `${t("sound")}: ${source.name}`, onchange: () => act("audio", { id: source.id, mode: mode.value }) },
        options(["off", "follow", "on"].map((key) => [key, t(`audio_${key}`)]), source.audio.mode));
      return h("section", { className: source.audio.mode === "off" ? "quiet" : "" },
        h("h2", { title: source.name }, h("bdi", {}, source.name)),
        source.has_sound ? [mode, fader(source.id, source.audio.volume, (volume) => act("audio", { id: source.id, volume })), meter(source.id),
          button(t("equalizer"), () => equalizerDialog(source.name, heard().find((item) => item.id === source.id).audio, (changes) => act("audio", { id: source.id, ...changes })), "", { "aria-pressed": String(shaped(source.audio)) })] : h("p", { className: "muted" }, t("no_sound")));
    }).flat()),
    part("div", "row master", () => [state.master.muted, shaped(state.master)], () => [h("h2", {}, t("master")),
      fader("master", state.master.volume, (volume) => act("master", { volume })),
      button(t(state.master.muted ? "muted" : "mute"), () => act("master", { muted: !state.master.muted }), "",
        { "aria-pressed": String(state.master.muted) }),
      button(t("equalizer"), () => equalizerDialog(t("master"), state.master, (changes) => act("master", changes)), "", { "aria-pressed": String(shaped(state.master)) })]),
    h("p", { className: "muted" }, t("sound_help")));
}

function listenButton() {
  const toggle = railItem("listen", t("listen_short"), () => {
    if (listening) stopListening(); else listen();
    label();
  });
  const label = () => { toggle.title = t(listening ? "listening" : "listen"); toggle.setAttribute("aria-pressed", String(Boolean(listening))); };
  label();
  return toggle;
}

function stopListening() {
  listening?.control.abort();
  listening?.output.close();
  listening = null;
}

async function listen() {
  const mine = listening = { control: new AbortController(), output: new AudioContext({ sampleRate: 48000 }) };
  try {
    const response = await fetch(`/api/listen?channel=${encodeURIComponent(state.channel ?? "")}`, { signal: mine.control.signal });
    if (!response.ok) throw new Error();
    const reader = response.body.getReader();
    let rest = new Uint8Array(0), at = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      const joined = new Uint8Array(rest.length + value.length);
      joined.set(rest); joined.set(value, rest.length);
      const frames = joined.length >> 2;
      rest = joined.slice(frames * 4);
      if (!frames) continue;
      const samples = new Int16Array(joined.buffer, 0, frames * 2);
      const block = mine.output.createBuffer(2, frames, 48000);
      for (const channel of [0, 1]) {
        const target = block.getChannelData(channel);
        for (let index = 0; index < frames; index += 1) target[index] = samples[index * 2 + channel] / 32768;
      }
      const now = mine.output.currentTime;
      if (at < now + 0.02 || at > now + 0.6) at = now + 0.15;      // late, or too far behind: start over
      const player = new AudioBufferSourceNode(mine.output, { buffer: block });
      player.connect(mine.output.destination);
      player.start(at);
      at += block.duration;
    }
  } catch { /* stopped, or the connection ended */ }
  if (listening === mine) { stopListening(); if (state) draw(); }
}

function tiles() {
  if (!state.sources.length && !filesSource().length) {
    return h("div", { className: "empty" }, h("p", {}, t("no_sources")), is("admin") && button(t("add_source"), () => sourceDialog(), "main"));
  }
  const found = [...allScenes(), ...filesSource()].map((item, index) => [item, index + 1]).filter(([item]) => matches(item));
  if (!found.length) return h("p", { className: "empty" }, t("nothing_found"));
  return found.map(([item, number]) => {
    const place = item.id === state.program ? "program" : item.id === state.preview ? "preview" : "";
    const label = place ? t(place === "program" ? "on_program" : "in_preview") : t(item.status ?? item.kind);
    const choose = is("operator") ? { type: "button", "data-tile": item.id, onclick: () => act("preview", { id: item.id }) } : {};
    return h(is("operator") ? "button" : "div", { ...choose, className: `tile ${place}`, title: item.name },
      h("span", { className: "number numbers" }, number),
      pictureOf(item.id, 320, 180, ""),
      h("div", { className: "title" }, h("span", {}, h("bdi", {}, item.name)), h("b", {}, label)));
  });
}

function transitionControls() {
  return part("section", "", () => state.transition, () => {
    const kind = h("select", { onchange: save }, options([["mix", t("mix")], ["wipe", t("wipe")]], state.transition.kind));
    const duration = h("input", { type: "number", min: 0.2, max: 5, step: 0.1, value: state.transition.duration, onchange: save });
    function save() { act("transition", { kind: kind.value, duration: Number(duration.value) }); }
    return [h("h2", {}, t("transition")), h("div", { className: "row" }, field(t("kind"), kind), field(t("seconds"), duration))];
  });
}

function rotationControls() {
  return part("section", "", () => state.rotation, () => {
    const on = h("input", { type: "checkbox", checked: state.rotation.on, onchange: save });
    const seconds = h("input", { type: "number", min: 3, max: 3600, value: state.rotation.seconds, onchange: save });
    function save() { act("rotation", { on: on.checked, seconds: Number(seconds.value) }); }
    return [h("h2", {}, t("rotation")), h("label", { className: "check" }, on, t("rotation_on")), field(t("seconds"), seconds)];
  });
}

const saveOverlays = (changes) => act("overlays", changes);

function overlayControls() {
  return part("section", "", () => [state.overlays.clock, state.overlays.names], () => [
    h("h2", {}, t("overlays")),
    ["clock", "names"].map((key) => h("label", { className: "check" },
      h("input", { type: "checkbox", checked: state.overlays[key], onchange: (event) => saveOverlays({ [key]: event.target.checked }) }), t(key))),
  ].flat());
}

function lowerControls() {
  return part("section", "", () => state.overlays.lower, () => {
    const lower = state.overlays.lower;
    const title = h("input", { value: lower.title, maxLength: 80, dir: "auto" });
    const subtitle = h("input", { value: lower.subtitle, maxLength: 120, dir: "auto" });
    const save = (on) => saveOverlays({ lower: { on, title: title.value, subtitle: subtitle.value } });
    return [h("h2", {}, t("lower")), h("div", { className: "row" }, field(t("title"), title), field(t("subtitle"), subtitle)),
      h("div", { className: "actions" },
        button(t(lower.on ? "update_title" : "show_title"), () => save(true)),
        lower.on && button(t("hide_title"), () => save(false)))];
  });
}

function tickerControls() {
  return part("section", "", () => state.overlays.ticker, () => {
    const ticker = state.overlays.ticker;
    const words = h("textarea", { value: ticker.text, maxLength: 1000, rows: 2, dir: "auto", "aria-label": t("ticker_text"), placeholder: t("ticker_text") });
    const speed = h("select", { "aria-label": t("ticker_speed"), onchange: () => save(ticker.on) }, options([1, 2, 3].map((value) => [value, t(`speed_${value}`)]), ticker.speed));
    const save = (on) => saveOverlays({ ticker: { on, text: words.value, speed: Number(speed.value) } });
    return [h("h2", {}, t("ticker")), words, field(t("ticker_speed"), speed), h("div", { className: "actions" },
      button(t(ticker.on ? "update_title" : "show_ticker"), () => words.value.trim() ? save(true) : toast(t("ticker_empty"))),
      ticker.on && button(t("hide_ticker"), () => save(false)))];
  });
}

function captionControls() {
  return part("section", "", () => [state.captions, state.captioning], () => {
    const { percent, problem } = state.captioning[state.captions.language];
    const on = h("input", { type: "checkbox", checked: state.captions.on, onchange: save });
    const spoken = h("select", { onchange: save }, options(Object.entries(LANGUAGES), state.captions.language));
    async function save() {
      const wanted = { on: on.checked, language: spoken.value }, { ready, bytes, supported } = state.captioning[wanted.language];
      if (!wanted.on || ready || !supported) return await act("captions", wanted) || again();
      dialog(t("captions"), h("p", {}, t("captions_download", Math.round(bytes / 1e6))), t("captions_get"), () => post("captions", wanted));
      again();
    }
    function again() { on.checked = state.captions.on; spoken.value = state.captions.language; }
    return [h("h2", {}, t("captions")), h("label", { className: "check" }, on, t("captions_on")), field(t("captions_language"), spoken),
      h("p", { className: problem ? "error" : "muted" }, percent !== null ? t("captions_loading", percent) : t(problem || "captions_help"))];
  });
}

function slideControls() {
  return part("section", "", () => state.slide, () => {
    const on = h("input", { type: "checkbox", checked: state.slide.on, onchange: save });
    const words = h("input", { value: state.slide.text, maxLength: 80, dir: "auto", onchange: save });
    function save() { act("slide", { on: on.checked, text: words.value }); }
    return [h("h2", {}, t("slide")), h("label", { className: "check" }, on, t("slide_on")), field(t("slide_text"), words, t("slide_help"))];
  });
}

// ---------------------------------------------------------------- files

const length = (seconds) => [seconds / 3600, seconds / 60 % 60, seconds % 60].map((n) => String(Math.floor(n)).padStart(2, "0")).join(":");

function sendFile(file) {
  if (upload) return;
  // XMLHttpRequest, because fetch cannot tell how much was sent.
  const request = new XMLHttpRequest();
  upload = { name: file.name, done: 0, request };
  const end = (message) => { upload = null; if (message) toast(message); if (state) refresh(); };
  request.upload.onprogress = (event) => { upload.done = Math.floor(event.loaded / event.total * 100); if (state) refresh(); };
  request.onload = () => {
    let error;
    try { error = JSON.parse(request.responseText).error; } catch { error = "internal"; }
    end(error ? t(error) : t("file_added", file.name));
  };
  request.onerror = () => end(t("connection_lost"));
  request.onabort = () => end();
  request.open("POST", `/api/upload?channel=${encodeURIComponent(state.channel)}&name=${encodeURIComponent(file.name.slice(0, 120))}`);
  request.setRequestHeader("Content-Type", "application/octet-stream");
  request.send(file);
  refresh();
}

function filesPanel() {
  const chooser = h("input", { type: "file", accept: "video/*,audio/*,.mkv,.ts,.flv,.flac", hidden: true, onchange: () => {
    if (chooser.files.length) sendFile(chooser.files[0]);
    chooser.value = "";
  } });
  const playing = () => state.player.on ? state.library.find((item) => item.id === state.player.file) : null;
  return h("div", { className: "files" }, chooser,
    part("div", "toolbar", () => [state.player.on, state.player.loop, state.library.some((item) => item.listed), upload?.name], () => [
      state.player.on ? button(t("stop_files"), () => act("player", { on: false }), "danger", { symbol: "stop" })
        : button(t("play_files"), () => act("player", { on: true }), "main", { symbol: "play", disabled: !state.library.some((item) => item.listed) }),
      button(t("upload_file"), () => chooser.click(), "", { symbol: "upload", disabled: Boolean(upload) }),
      h("label", { className: "check" }, h("input", { type: "checkbox", checked: state.player.loop, onchange: (event) => act("player", { loop: event.target.checked }) }), t("loop_files"))]),
    part("div", "progress", () => [upload?.name, upload?.done], () => upload && [
      h("span", {}, t(upload.done < 100 ? "uploading" : "checking_file"), " ", h("bdi", {}, upload.name)), h("progress", { max: 100, value: upload.done }), h("span", { className: "numbers" }, `${upload.done}%`),
      button(t("cancel"), () => upload?.request.abort(), "quiet")]),
    part("p", "muted numbers", () => [playing()?.id, state.player.position], () => playing() && [`${t("playing")}: `, h("bdi", {}, playing().name), " · ",
      h("bdi", { className: "ltr" }, `${length(Math.min(state.player.position, playing().seconds))} / ${length(playing().seconds)}`)]),
    part("ul", "list", () => [state.library, state.player.on, state.player.file], () => state.library.length ? state.library.map((item, index) => h("li", { className: item === playing() ? "now" : "" },
      h("label", { className: "check" }, h("input", { type: "checkbox", checked: item.listed, "aria-label": `${t("in_list")}: ${item.name}`, onchange: (event) => act("file-set", { id: item.id, listed: event.target.checked }) })),
      icon(item.audio ? "music" : "file"),
      h("div", { className: "what" }, h("bdi", {}, item.name), h("div", { className: "muted numbers" }, h("bdi", { className: "ltr" }, length(item.seconds)), " · ", h("bdi", { className: "ltr" }, `${(item.bytes / 1e6).toFixed(1)} MB`), item.audio && ` · ${t("sound_alone")}`)),
      button(t("play_from_here"), () => act("player", { on: true, file: item.id }), "", { symbol: "play" }),
      index > 0 && button("", () => act("file-set", { id: item.id, up: true }), "quiet", { symbol: "up", title: t("move_up"), "aria-label": `${t("move_up")}: ${item.name}` }),
      button(t("remove"), () => confirmRemove(item.name, "file-remove", { id: item.id }), "quiet", { symbol: "remove", disabled: item === playing() })))
      : h("li", { className: "empty" }, t("no_files"))),
    part("section", "background", () => state.background, () => {
      const file = imageChooser("background", 1920, 1080, "image/jpeg");
      return [h("h2", {}, t("background")), file, h("div", { className: "row" }, state.background.version > 0 && imageOf("background", state.background.version),
        button(t(state.background.version ? "replace_background" : "add_background"), () => file.click(), "", { symbol: "picture" }),
        state.background.version > 0 && button(t("remove"), () => act("background", { image: null }), "quiet")),
      h("p", { className: "muted" }, t("background_help"))];
    }),
    h("p", { className: "muted" }, t("files_help")));
}

// ---------------------------------------------------------------- green screen

function greenPanel() {
  const videos = () => state.library.filter((item) => !item.audio);
  return h("div", {},
    part("div", "controls", () => [{ ...state.green, strength: 0 }, state.sources.map((source) => [source.id, source.name]), videos().map((item) => [item.id, item.name])], () => {
      const green = state.green;
      const boxes = state.sources.map((source) => h("input", { type: "checkbox", value: source.id, checked: green.sources.includes(source.id),
        onchange: () => act("green", { sources: boxes.filter((box) => box.checked).map((box) => box.value) }) }));
      const group = (label, list) => list.length > 0 && h("optgroup", { label }, options(list.map((item) => [item.id, item.name]), green.behind));
      const behind = h("select", { onchange: () => act("green", { behind: behind.value }) }, options([["image", t("behind_image")]], green.behind),
        group(t("behind_video"), videos()), group(t("sources"), state.sources));
      const color = h("select", { onchange: () => act("green", { color: color.value }) }, options([["green", t("green_color")], ["blue", t("blue_color")]], green.color));
      const file = imageChooser("green-image", 1920, 1080, "image/jpeg");
      let timer = null;
      const strength = h("input", { type: "range", min: 0, max: 100, value: green.strength, oninput: () => {
        timer ??= setTimeout(() => { timer = null; act("green", { strength: Number(strength.value) }); }, 120);
      } });
      return [
        h("section", {}, h("h2", {}, t("green_cameras")), state.sources.length ? h("div", {}, state.sources.map((source, index) =>
          h("label", { className: "check" }, boxes[index], h("bdi", {}, source.name)))) : h("p", { className: "muted" }, t("no_sources"))),
        h("section", {}, h("h2", {}, t("behind")), field(t("behind_what"), behind), file, green.version > 0 && imageOf("green", green.version),
          h("div", { className: "actions" }, button(t(green.version ? "replace_background" : "add_background"), () => file.click(), "", { symbol: "picture" }),
            button(t("upload_file"), () => { panel = "files"; draw(); }, "quiet", { symbol: "files" }))),
        h("section", {}, h("h2", {}, t("green_tuning")), field(t("screen_color"), color), field(t("strength"), strength, t("strength_help")))];
    }),
    h("p", { className: "muted" }, t("green_help")));
}

// The client's logo, made small enough to send. The server decodes it again and keeps only the pixels.
async function readImage(file, width, height, type) {
  let image;
  try { image = await createImageBitmap(file); } catch { throw new Error(t("bad_image")); }
  const scale = Math.min(1, width / image.width, height / image.height);
  const canvas = h("canvas", { width: Math.max(1, Math.round(image.width * scale)), height: Math.max(1, Math.round(image.height * scale)) });
  canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL(type, 0.92).split(",")[1];
}

// A hidden file box that sends the chosen picture.
function imageChooser(command, ...limits) {
  const file = h("input", { type: "file", accept: "image/png,image/jpeg,image/webp", hidden: true, "data-image": command, onchange: async () => {
    if (!file.files.length) return;
    try { await post(command, { image: await readImage(file.files[0], ...limits) }); } catch (error) { toast(error.message); }
    file.value = "";
  } });
  return file;
}

const imageOf = (kind, version) => h("img", { className: `client-${kind}`, alt: t(kind === "logo" ? "client_logo" : kind === "green" ? "behind_image" : "background"),
  src: `/api/${kind}?channel=${encodeURIComponent(state.channel)}&version=${version}` });

function logoControls() {
  return part("section", "", () => state.logo, () => {
    const logo = state.logo;
    const file = imageChooser("logo", 800, 400, "image/png");
    return [h("h2", {}, t("client_logo")), file,
      logo.version > 0 ? [
        h("label", { className: "check" }, h("input", { type: "checkbox", checked: logo.on, onchange: (event) => act("logo", { on: event.target.checked }) }), t("logo_on")),
        imageOf("logo", logo.version)] : h("p", { className: "muted" }, t("logo_help")),
      h("div", { className: "actions" }, button(t(logo.version ? "replace_logo" : "add_logo"), () => file.click(), "", { symbol: "picture" }),
        logo.version > 0 && button(t("remove"), () => act("logo", { image: null }), "quiet"))].flat();
  });
}

document.addEventListener("keydown", (event) => {
  if (!state?.channel || !is("operator") || page !== "production" || event.ctrlKey || event.altKey || event.metaKey || event.repeat) return;
  if (document.querySelector("dialog") || event.target.closest("input, select, textarea")) return;
  // Space and Enter press the button that has the focus: a tile chooses its camera for Preview, like a click.
  const pressed = event.target.closest("button, a") && (event.code === "Space" || event.key === "Enter");
  if (pressed) return;
  if (event.code === "Space") { event.preventDefault(); take("cut"); }
  else if (event.key === "Enter") { event.preventDefault(); take("auto"); }
  else if (/^[1-9]$/.test(event.key)) {
    const item = [...allScenes(), ...filesSource()][Number(event.key) - 1];
    if (item) act("preview", { id: item.id });
  }
});

// After a click with a mouse or a finger the keys belong to the switcher again. Without this,
// Space after a click on "hide" would show the picture. From the keyboard, detail is 0.
document.addEventListener("click", (event) => {
  if (page === "production" && event.detail > 0) event.target.closest?.(".production button, .rail button, .dock button")?.blur();
});

// ---------------------------------------------------------------- dialogs

function newsButton() {
  const seen = () => localStorage.getItem("seen_version") === state.version;
  const open = railItem("news", t("whats_new"), () => {
    localStorage.setItem("seen_version", state.version);
    open.className = "item";
    const box = h("dialog", { onclose: () => box.remove() }, h("form", { method: "dialog" }, h("h1", {}, t("whats_new")),
      h("div", { className: "news", tabIndex: 0 }, NEWS.map((entry) => h("section", {},
        h("h2", {}, t("version", entry.version), h("span", { className: "muted numbers ltr" }, entry.date.split("-").reverse().join("."))),
        h("ul", {}, (state.trial && entry === NEWS[0] ? [WORDS.trial_news] : entry.changes).map((change) => h("li", {}, change[Object.keys(LANGUAGES).indexOf(language)])))))),
      h("div", { className: "actions" }, h("button", { type: "submit", className: "main", autofocus: true }, t("close")),
        button(t("report_fault"), () => { box.close(); show("faults"); }, "", { symbol: "fault" }))));
    app.append(box);
    box.showModal();
  }, { className: seen() ? "item" : "item new" });
  return open;
}

// ---------------------------------------------------------------- faults and ideas

// What is written here stays when the screen changes. It goes when it is sent, or when the person signs out.
const noFault = () => ({ kind: "bug", words: "", contact: "", details: true, pictures: [] });
let fault = noFault();
let adding = Promise.resolve();     // the pictures that are still being read, so that a quick send does not leave them out
let comingFrom = "production";      // the screen before this one, which is what a screenshot shows
const MAX_PICTURES = 4, MAX_SHOT = 3_900_000;
const IDEA = "[improvement]";       // in English, for whoever sorts the reports

// A report carries one picture, so several are put one below the other, each with its number.
async function joinPictures(pictures) {
  if (pictures.length < 2) return pictures[0]?.data ?? null;
  const images = await Promise.all(pictures.map(async ({ data }) => {
    const image = h("img", { src: `data:image/jpeg;base64,${data}` });
    await image.decode();
    return image;
  }));
  const bar = 48, width = Math.max(...images.map((image) => image.naturalWidth));
  const canvas = h("canvas", { width, height: images.reduce((sum, image) => sum + bar + image.naturalHeight, 0) });
  const context = canvas.getContext("2d");
  context.font = "bold 32px sans-serif";
  context.textBaseline = "middle";
  let top = 0;
  images.forEach((image, index) => {
    context.fillStyle = "#fff";
    context.fillText(`(${index + 1})`, 16, top + bar / 2);
    context.drawImage(image, 0, top + bar);
    top += bar + image.naturalHeight;
  });
  for (const quality of [0.9, 0.75, 0.6, 0.4]) {
    const data = canvas.toDataURL("image/jpeg", quality).split(",")[1];
    if (data.length * 0.75 < MAX_SHOT) return data;
  }
  throw new Error(t("bad_image"));
}

const faultText = () => [`${fault.kind === "idea" ? `${IDEA} ` : ""}${fault.words.trim()}`,
  ...fault.pictures.map(({ note }, index) => note.trim() && `(${index + 1}) ${note.trim()}`)].filter(Boolean).join("\n\n");

function faultForm() {
  const pictures = h("div", { className: "shots" });
  const file = h("input", { type: "file", accept: "image/png,image/jpeg,image/webp", multiple: true, hidden: true,
    onchange: () => { const chosen = [...file.files]; file.value = ""; chosen.forEach(add); } });
  const shown = h("pre", { className: "ltr details", hidden: true, tabIndex: 0 });
  const error = h("p", { className: "error", role: "alert" });
  const send = h("button", { type: "submit", className: "main" }, t("fault_send"));
  const words = h("textarea", { rows: 5, maxLength: 4000, required: true, dir: "auto", value: fault.words, oninput: () => { fault.words = words.value; } });
  const kinds = ["bug", "idea"].map((kind) => h("label", { className: "check" }, h("input", { type: "radio", name: "kind", value: kind, checked: fault.kind === kind,
    onchange: () => { fault.kind = kind; words.placeholder = t(`${kind}_example`); } }), t(`kind_${kind}`)));
  words.placeholder = t(`${fault.kind}_example`);

  function drawPictures() {
    pictures.replaceChildren(...fault.pictures.map((picture, index) => h("div", { className: "shot" },
      h("img", { src: `data:image/jpeg;base64,${picture.data}`, alt: t("fault_picture_number", index + 1) }),
      field(t("fault_picture_number", index + 1), h("input", { maxLength: 200, dir: "auto", value: picture.note, placeholder: t("fault_note_example"),
        oninput: (event) => { picture.note = event.target.value; } })),
      button(t("remove"), () => { fault.pictures.splice(index, 1); drawPictures(); }, "quiet", { symbol: "remove", "aria-label": `${t("remove")}: ${t("fault_picture_number", index + 1)}` }))),
    ...fault.pictures.length ? [h("p", { className: "muted" }, t("fault_picture_note"))] : []);
  }
  const add = (picture) => adding = adding.then(async () => {
    if (fault.pictures.length >= MAX_PICTURES) return toast(t("fault_enough_pictures", MAX_PICTURES));
    const draft = fault;
    try { draft.pictures.push({ data: await readImage(picture, 1920, 1920, "image/jpeg"), note: "" }); } catch (problem) { return toast(problem.message); }
    if (pictures.isConnected) drawPictures(); else if (state && page === "faults") draw();
  });
  // The browser asks which window. The screen before this one comes back while the picture is taken.
  async function capture() {
    let stream;
    try { stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false }); } catch { return; }
    const video = h("video", { muted: true });
    try {
      video.srcObject = stream;
      show(comingFrom);
      await video.play();
      await new Promise((resolve) => setTimeout(resolve, 1000));
      const canvas = h("canvas", { width: video.videoWidth, height: video.videoHeight });
      canvas.getContext("2d").drawImage(video, 0, 0);
      await add(await new Promise((resolve) => canvas.toBlob(resolve, "image/png")));
    } finally {
      stream.getTracks().forEach((track) => track.stop());
      if (state) show("faults");
    }
  }
  drawPictures();
  return h("form", { className: "card fault", onpaste: (event) => {
    const picture = [...event.clipboardData.files].find((item) => item.type.startsWith("image/"));
    if (picture) { event.preventDefault(); add(picture); }
  }, onsubmit: async (event) => {
    event.preventDefault();
    send.disabled = true;
    error.textContent = "";
    try {
      await adding;
      const { number } = await post("report", { text: faultText(), contact: fault.contact, shot: await joinPictures(fault.pictures), details: fault.details, language });
      toast(number ? t("fault_sent", `#${number}`) : t("fault_waiting"));
      fault = noFault();
      if (page === "faults") draw();
    } catch (problem) { error.textContent = problem.message; }
    send.disabled = false;
  } },
    h("div", { className: "row", role: "radiogroup", "aria-label": t("fault_kind") }, kinds),
    field(t("fault_what"), words),
    h("div", { className: "actions" }, navigator.mediaDevices?.getDisplayMedia && button(t("fault_capture"), capture, "", { symbol: "all" }),
      button(t("fault_attach"), () => file.click(), "", { symbol: "picture" }), file),
    pictures,
    h("div", { className: "row" }, h("label", { className: "check" }, h("input", { type: "checkbox", checked: fault.details,
      onchange: (event) => { fault.details = event.target.checked; } }), t("fault_details")),
      button(t("fault_show"), async () => {
        if (shown.hidden) try { shown.textContent = JSON.stringify(await post("report-details", { language }), null, 2); } catch (problem) { return toast(problem.message); }
        shown.hidden = !shown.hidden;
      }, "quiet")),
    shown,
    field(t("fault_contact"), h("input", { maxLength: 150, dir: "auto", value: fault.contact, placeholder: t("fault_contact_example"), oninput: (event) => { fault.contact = event.target.value; } })),
    h("p", { className: "muted" }, t("fault_who", state.support.number)),
    error, h("div", { className: "actions" }, send));
}

function faultsPage() {
  return [
    faultForm(),
    heading(t("faults_sent")),
    part("ul", "list", () => state.support.reports, () => state.support.reports.length ? state.support.reports.map((item) => {
      const idea = item.text.startsWith(IDEA);
      return h("li", {}, avatar(idea ? "edit" : "fault"),
        h("div", { className: "what" }, h("bdi", {}, idea ? item.text.slice(IDEA.length).trim() : item.text), h("div", { className: "muted" }, t(`kind_${idea ? "idea" : "bug"}`), " · ",
          item.user ? h("bdi", {}, item.user) : t("the_studio"), " · ", h("bdi", { className: "ltr numbers" }, fullTime(item.time)), " · ", t("version", item.version))),
        h("div", { className: "state" }, h("span", { className: `lamp ${item.number === null ? "wait" : "good"}` }, item.number === null ? t("fault_queued") : t("fault_number", `#${item.number}`))));
    }) : h("li", { className: "empty" }, t("no_faults"))),
  ];
}

function aboutPage() {
  const admin = is("admin");
  const change = (key) => (event) => act("update", { [key]: event.target.checked });
  const tick = (key, label) => h("label", { className: "check" }, h("input", { type: "checkbox", checked: state.support[key], onchange: change(key) }), t(label));
  const install = () => {
    const live = state.channels.some((item) => item.live || item.recording);
    dialog(t("update_question", state.support.available), h("p", {}, t(live ? "update_live_help" : "update_help")), t("update_now"),
      async () => { await post("update", { action: "install", interrupt: live }); toast(t("update_started")); }, live);
  };
  return part("div", "about", () => [state.support, state.channels.map((item) => [item.live, item.recording])], () => {
    const support = state.support;
    return [
      h("ul", { className: "list" },
        h("li", {}, avatar("news"), h("div", { className: "what" }, "GeekNet Studio", h("div", { className: "muted" }, t("version", state.version), state.trial && ` · ${t("trial_version")}`))),
        h("li", {}, avatar("password"), h("div", { className: "what" }, h("bdi", { className: "ltr numbers" }, support.number), h("div", { className: "muted" }, t("studio_number"))),
          button(t("copy"), async () => { try { await navigator.clipboard.writeText(support.number); toast(t("copied")); } catch { toast(support.number); } }))),
      admin && [heading(t("updates"), !support.available && support.service && button(t("update_check"), async (event) => {
        event.target.disabled = true;
        await act("update", { action: "check" });
      }, "", { symbol: "refresh" }), support.available && support.service && button(t("update_now"), install, "main", { symbol: "download", disabled: support.installing })),
      h("p", {}, support.installing ? t("update_started") : !support.service ? t(support.keys ? "update_by_hand" : "update_no_keys") : support.available ? [t("update_ready", support.available), support.waiting && support.automatic_updates && ` ${t("update_waiting")}`]
        : support.error ? t(support.error) : support.checked ? t("update_none") : t("update_soon")),
      support.failed && h("p", { className: "error" }, t("update_failed", support.failed), " ", button(t("report_fault"), () => { fault.words ||= t("update_failed", support.failed); show("faults"); }, "quiet")),
      support.refused && h("p", { className: "error" }, t("update_refused"), " ", button(t("report_fault"), () => { fault.words ||= t("update_refused"); show("faults"); }, "quiet")),
      support.service && [tick("automatic_updates", "update_automatic"), support.automatic_updates && [tick("interrupt", "update_interrupt"), tick("trial", "update_trial"), h("p", { className: "muted" }, t("update_trial_help"))]]],
      heading(t("faults"), button(t("report_fault"), () => show("faults"), "main", { symbol: "fault" })),
      admin && [tick("automatic_reports", "fault_automatic"), tick("office", "office_tick"), h("p", { className: "muted" }, t("office_help"),
        support.office && ` ${support.office_seen ? t(support.approved ? "office_approved" : "office_waiting") : t("office_soon")}`)],
    ].flat(3);
  });
}

function dialog(title, content, submitLabel, submit, danger = false, cancel = true) {
  const error = h("p", { className: "error", role: "alert" });
  const send = h("button", { type: "submit", className: danger ? "danger" : "main" }, submitLabel);
  const form = h("form", { onsubmit: async (event) => {
    event.preventDefault();
    send.disabled = true;
    try { await submit(); box.close(); } catch (problem) { error.textContent = problem.message; }
    send.disabled = false;
  } }, h("h1", {}, title), content, error,
    h("div", { className: "actions" }, send, cancel && button(t("cancel"), () => box.close(), "quiet")));
  const box = h("dialog", { onclose: () => box.remove() }, form);
  app.append(box);
  box.showModal();
}

const confirmRemove = (name, command, body, after, note) =>
  dialog(t("remove_question", name), note ? [h("p", {}, note)] : [], t("remove"), async () => { await post(command, body); after?.(); }, true);

// Main-stream RTSP paths of common devices.
const DEVICES = {
  hikvision: ["Hikvision", (channel) => `/Streaming/Channels/${channel}01`],
  dahua: ["Dahua", (channel) => `/cam/realmonitor?channel=${channel}&subtype=0`],
  tapo: ["TP-Link Tapo", () => "/stream1"],
  reolink: ["Reolink", (channel) => `/h264Preview_${String(channel).padStart(2, "0")}_main`],
};

// found: a camera that discovery found on the network.
function sourceDialog(source, found) {
  const start = source ? source.kind : found ? found.device ?? "rtsp" : "hikvision";
  const name = h("input", { value: source?.name ?? found?.name ?? "", required: true, maxLength: 80, dir: "auto" });
  const device = h("select", { onchange: arrange }, options([
    ...Object.entries(DEVICES).map(([key, value]) => [key, value[0]]),
    ["rtsp", t("other_rtsp")], ["http", t("web_video")], ["guest", t("guest_kind")], ["test", t("test")]], start));
  const host = h("input", { className: "ltr", value: found?.address ?? "", placeholder: "192.168.1.20" });
  const channel = h("input", { type: "number", min: 1, max: 256, value: 1 });
  const url = h("input", { className: "ltr", value: source?.url ?? (found ? `rtsp://${found.address}:554/` : ""), placeholder: "rtsp://192.168.1.20:554/stream1" });
  const user = h("input", { className: "ltr", value: source?.user ?? "", autocomplete: "off" });
  const password = h("input", { type: "password", className: "ltr", autocomplete: "new-password" });
  const fields = {
    host: field(t("host"), host), channel: field(t("channel"), channel), url: field(t("address"), url),
    user: field(t("device_user"), user), password: field(t("device_password"), password, source?.has_password && t("keep_secret")),
  };
  const help = h("p", { className: "muted" }, t("guest_help"));
  function arrange() {
    const known = device.value in DEVICES;
    fields.host.hidden = !known;
    fields.channel.hidden = !known || device.value === "tapo";
    const plain = device.value === "test" || device.value === "guest";
    fields.url.hidden = known || plain;
    fields.user.hidden = fields.password.hidden = plain;
    help.hidden = device.value !== "guest";
  }
  arrange();
  dialog(t(source ? "edit_source" : "add_source"), [field(t("name"), name), field(t("device"), device), help, ...Object.values(fields)],
    t("save"), async () => {
      const known = DEVICES[device.value];
      const place = host.value.trim();
      await post("source-save", {
        id: source?.id, name: name.value, kind: known ? "rtsp" : device.value,
        url: known ? `rtsp://${place}${place.includes(":") ? "" : ":554"}${known[1](Number(channel.value))}` : url.value.trim(),
        user: user.value, password: password.value });
    });
}

function discoverDialog() {
  const list = h("div", { className: "found" }, h("p", { className: "muted" }, t("discover_wait")));
  dialog(t("discover"), [list, h("p", { className: "muted" }, t("discover_help"))], t("close"), () => {}, false, false);
  (async () => {
    try {
      const response = await fetch("/api/discover"), body = await response.json();
      if (!response.ok) throw new Error(t(body.error));
      list.replaceChildren(body.cameras.length ? h("ul", { className: "list" }, body.cameras.map((item) => h("li", {}, avatar("sources"),
        h("div", { className: "what" }, h("bdi", {}, [DEVICES[item.device]?.[0], item.model || item.name].filter(Boolean).join(" ") || t("discover_unknown")),
          h("div", { className: "muted" }, h("bdi", { className: "ltr" }, item.address), !item.rtsp && ` · ${t("discover_no_rtsp")}`)),
        item.known ? h("span", { className: "muted" }, t("discover_known"))
          : button(t("discover_add"), () => { list.closest("dialog").close(); sourceDialog(null, item); }, "", { symbol: "plus" }))))
        : h("p", {}, t("discover_none")));
    } catch (error) { list.replaceChildren(h("p", { className: "error" }, error.message)); }
  })();
}

// The parts of a camera's picture that nobody may see. Drawn with a finger, a mouse or the keyboard.
function privateDialog(source) {
  const areas = (source.private?.areas ?? []).map((area) => [...area]);
  const style = h("select", {}, options([["blur", t("private_blur")], ["cover", t("private_cover")]], source.private?.style));
  const picture = h("img", { alt: source.name, draggable: false });
  const board = h("div", { className: "private-board", dir: "ltr" }, picture);
  const none = h("p", { className: "muted", hidden: true }, t("private_no_picture"));
  const load = () => { picture.src = `/api/camera?id=${encodeURIComponent(source.id)}&at=${Date.now()}`; };
  picture.addEventListener("load", () => { none.hidden = true; });
  picture.addEventListener("error", () => { none.hidden = false; });
  let chosen = -1;
  const between = (value, low, high) => Math.min(high, Math.max(low, value));
  const place = (box, [x, y, width, height]) => Object.assign(box.style,
    { left: `${x * 100}%`, top: `${y * 100}%`, width: `${width * 100}%`, height: `${height * 100}%` });
  // where: what the pointer holds. "move", or "size" for the corner.
  function drag(event, index, where) {
    event.preventDefault();
    event.stopPropagation();
    const size = board.getBoundingClientRect(), start = [...areas[index]], from = [event.clientX, event.clientY];
    const move = (now) => {
      const across = (now.clientX - from[0]) / size.width, down = (now.clientY - from[1]) / size.height;
      const area = areas[index];
      if (where === "move") {
        area[0] = between(start[0] + across, 0, 1 - area[2]);
        area[1] = between(start[1] + down, 0, 1 - area[3]);
      } else {
        // Beyond its own corner the area grows to the other side.
        const x = between(start[0] + start[2] + across, 0, 1), y = between(start[1] + start[3] + down, 0, 1);
        area[0] = Math.min(start[0], x); area[2] = Math.abs(x - start[0]);
        area[1] = Math.min(start[1], y); area[3] = Math.abs(y - start[1]);
      }
      place(board.querySelectorAll(".private-area")[index], area);
    };
    const end = () => {
      removeEventListener("pointermove", move); removeEventListener("pointerup", end); removeEventListener("pointercancel", end);
      if (areas[index][2] < 0.01 || areas[index][3] < 0.01) { areas.splice(index, 1); chosen = -1; }
      show();
    };
    addEventListener("pointermove", move); addEventListener("pointerup", end); addEventListener("pointercancel", end);
  }
  function keys(event, index) {
    const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[event.key], area = areas[index];
    if (event.key === "Delete" || event.key === "Backspace") { event.preventDefault(); remove(index); return; }
    if (!step) return;
    event.preventDefault();
    const at = event.shiftKey ? 2 : 0;
    for (const side of [0, 1]) area[at + side] = between(area[at + side] + step[side], at ? 0.02 : 0, 1 - area[side + 2 - at]);
    place(event.currentTarget, area);
  }
  function remove(index) { areas.splice(index, 1); chosen = -1; show(); }
  const erase = button(t("private_remove"), () => remove(chosen), "quiet", { symbol: "remove" });
  const add = button(t("private_add"), () => { if (areas.length < 12) { areas.push([0.35, 0.35, 0.3, 0.3]); chosen = areas.length - 1; show(); board.lastChild.focus(); } }, "", { symbol: "plus" });
  function show() {
    board.replaceChildren(picture, ...areas.map((area, index) => {
      const box = h("div", { className: `private-area${index === chosen ? " chosen" : ""}`, tabIndex: 0, role: "group", "aria-label": t("private_area", index + 1),
        onpointerdown: (event) => { select(index); drag(event, index, "move"); }, onfocus: () => select(index), onkeydown: (event) => keys(event, index) },
        h("span", { className: "corner", onpointerdown: (event) => { select(index); drag(event, index, "size"); } }));
      place(box, area);
      return box;
    }));
    erase.disabled = chosen < 0;
    add.disabled = areas.length >= 12;
  }
  function select(index) {
    chosen = index;
    board.querySelectorAll(".private-area").forEach((box, at) => box.classList.toggle("chosen", at === index));
    erase.disabled = false;
  }
  board.addEventListener("pointerdown", (event) => {
    if (areas.length >= 12) return;
    const size = board.getBoundingClientRect();
    areas.push([between((event.clientX - size.left) / size.width, 0, 1), between((event.clientY - size.top) / size.height, 0, 1), 0, 0]);
    chosen = areas.length - 1;
    show();
    drag(event, chosen, "size");
  });
  show();
  load();
  const timer = setInterval(() => { if (board.isConnected) load(); else clearInterval(timer); }, 2000);
  dialog(t("private_title", source.name), [h("p", {}, t("private_help")), board, none, h("div", { className: "actions" }, add, erase),
    field(t("private_how"), style, t("private_how_help"))], t("save"),
  async () => { await post("source-private", { id: source.id, areas, style: style.value }); toast(t(areas.length ? "private_saved" : "private_none")); });
}

function sceneDialog(scene) {
  const name = h("input", { value: scene?.name ?? "", required: true, maxLength: 80, dir: "auto" });
  const kind = h("select", { onchange: arrange }, options([["grid", t("grid")], ["pip", t("pip")]], scene?.kind));
  const checks = state.sources.map((source) => h("input", { type: "checkbox", value: source.id,
    checked: scene ? scene.sources.includes(source.id) : true }));
  const list = state.sources.map((source) => [source.id, source.name]);
  const large = h("select", {}, options(list, scene?.sources[0]));
  const small = h("select", {}, options(list, scene?.sources[1] ?? list[1]?.[0]));
  const several = h("div", {}, checks.map((check, index) =>
    h("label", { className: "check" }, check, h("bdi", {}, state.sources[index].name))));
  const pair = h("div", { className: "row" }, field(t("main_source"), large), field(t("inset_source"), small));
  function arrange() { several.hidden = kind.value === "pip"; pair.hidden = !several.hidden; }
  arrange();
  dialog(t(scene ? "edit_scene" : "add_scene"), [field(t("name"), name), field(t("kind"), kind), several, pair], t("save"), async () => {
    const sources = kind.value === "pip" ? [large.value, small.value] : checks.filter((c) => c.checked).map((c) => c.value);
    if (kind.value === "pip" && large.value === small.value) throw new Error(t("pip_needs_two"));
    await post("scene-save", { id: scene?.id, name: name.value, kind: kind.value, sources });
  });
}

function destinationDialog(item) {
  const name = h("input", { value: item?.name ?? "", required: true, maxLength: 80, dir: "auto" });
  const platform = h("select", { onchange: arrange }, options(["youtube", "facebook", "custom"].map((key) => [key, t(key)]), item?.platform));
  const server = h("input", { className: "ltr", value: item?.server ?? "", placeholder: "rtmps://example.com/live" });
  const key = h("input", { type: "password", className: "ltr", autocomplete: "off" });
  const serverField = field(t("server"), server);
  function arrange() { serverField.hidden = platform.value !== "custom"; }
  arrange();
  dialog(t(item ? "edit_destination" : "add_destination"),
    [field(t("name"), name), field(t("platform"), platform), serverField, field(t("key"), key, item && t("keep_secret"))],
    t("save"), () => post("destination-save", { id: item?.id, name: name.value, platform: platform.value,
      server: server.value.trim(), key: key.value.trim() }));
}

// ---------------------------------------------------------------- sources, outputs, settings

const heading = (title, ...actions) => h("div", { className: "heading" }, h("h1", {}, title), actions.some(Boolean) && h("div", { className: "actions" }, actions));
const LAMPS = { online: "good", live: "live", connecting: "wait", retrying: "wait" };

function status(item) {
  return h("div", { className: "state" }, h("span", { className: `lamp ${LAMPS[item.status] ?? ""}` }, t(item.status)),
    item.error && !["online", "live", "off"].includes(item.status) && h("div", { className: "error" }, t(item.error)));
}

function sourcesPage() {
  return [
    h("div", { className: "toolbar" }, button(t("add_source"), () => sourceDialog(), "main", { symbol: "plus" }), button(t("discover"), discoverDialog, "", { symbol: "search" })),
    part("ul", "list", () => state.sources, () => state.sources.length ? state.sources.map((source, index) => h("li", {},
      state.sources.length > 1 ? h("select", { className: "place numbers", title: t("place", source.name), "aria-label": t("place", source.name),
        onchange: (event) => act("source-move", { id: source.id, place: Number(event.target.value) }) }, options(state.sources.map((_, place) => [place + 1, place + 1]), index + 1)) : avatar("sources"),
      h("div", { className: "what" }, h("bdi", {}, source.name), h("div", { className: "muted" },
        source.kind === "test" ? t("test") : source.guest ? guestLine(source) : h("bdi", { className: "ltr" }, source.url), source.private && ` · ${t("private_count", source.private.areas.length)}`)),
      status(source),
      source.guest && button(t("guest_copy"), () => copyLink(source), "main", { symbol: "guest" }),
      source.guest && button(t("guest_new"), () => dialog(t("guest_new_question"), h("p", {}, t("guest_new_help")), t("guest_new"), () => post("guest", { id: source.id, action: "new-link" })), "", { symbol: "refresh" }),
      button(t("private"), () => privateDialog(source), "", { symbol: "hide" }),
      button(t("edit"), () => sourceDialog(source), "", { symbol: "edit" }),
      button(t("remove"), () => confirmRemove(source.name, "source-remove", { id: source.id }), "quiet", { symbol: "remove" })))
      : h("li", { className: "empty" }, t("no_sources"))),
    part("div", "", () => state.sources.length > 1, () => heading(t("scenes"),
      button(t("add_scene"), () => sceneDialog(), "", { symbol: "plus", disabled: state.sources.length < 2 }))),
    part("ul", "list", () => [state.scenes, state.sources.map((source) => source.name)], () => state.scenes.length
      ? state.scenes.map((scene) => h("li", {}, avatar("scenes"),
        h("div", { className: "what" }, h("bdi", {}, scene.name),
          h("div", { className: "muted" }, t(scene.kind), ": ", scene.sources.map((id, index) => [index ? ", " : "", h("bdi", {}, nameOf(id))]).flat())),
        button(t("edit"), () => sceneDialog(scene), "", { symbol: "edit" }),
        button(t("remove"), () => confirmRemove(scene.name, "scene-remove", { id: scene.id }), "quiet", { symbol: "remove" })))
      : h("li", { className: "empty" }, t("no_scenes"))),
  ];
}

async function loadRecordings() {
  try { recordings = (await (await fetch(`/api/recordings?channel=${encodeURIComponent(state.channel)}`)).json()).recordings ?? []; } catch { return; }
  refresh();
}

function outputsPage() {
  loadRecordings();
  let shown = state.recording.since;
  return [
    channelPicker(),
    heading(t("destinations"), is("admin") && button(t("add_destination"), () => destinationDialog(), "main", { symbol: "plus" })),
    part("ul", "list", () => state.destinations, () => state.destinations.length ? state.destinations.map((item) => h("li", {}, avatar("outputs"),
      h("div", { className: "what" }, h("bdi", {}, item.name), h("div", { className: "muted" }, t(item.platform),
        item.server && [" ", h("bdi", { className: "ltr" }, item.server)])),
      h("div", { className: "state" }, status(item), item.kbps > 0 && h("div", { className: "muted numbers" }, h("bdi", {}, `${item.kbps} kbps`))),
      item.on ? button(t("end_live"), () => endLive([item]), "danger")
        : button(t("go_live"), () => goLive([item])),
      is("admin") && !item.on && button(t("edit"), () => destinationDialog(item), "", { symbol: "edit" }),
      is("admin") && !item.on && button(t("remove"), () => confirmRemove(item.name, "destination-remove", { id: item.id }), "quiet", { symbol: "remove" })))
      : h("li", { className: "empty" }, t("no_destinations"))),
    part("div", "", () => state.delay, () => {
      const seconds = h("select", { onchange: () => act("delay", { seconds: Number(seconds.value) }) },
        options([[0, t("delay_none")], ...[10, 20, 30].map((value) => [value, t(`delay_${value}`)])], state.delay.seconds));
      return [heading(t("delay")), h("div", { className: "card" }, field(t("delay_label"), seconds, t("delay_help")))];
    }),
    part("div", "", () => [state.recording, state.free_gb], () => {
      // The file appears once pictures reach it, and gets its final size shortly after the end.
      if (shown !== state.recording.since) { shown = state.recording.since; setTimeout(loadRecordings, 1000); }
      return [heading(t("recording"), button(t(state.recording.on ? "record_stop" : "record_start"),
        () => act("record", { on: !state.recording.on }), state.recording.on ? "danger" : "", { symbol: state.recording.on ? "stop" : "record" })),
      h("p", { className: "muted" }, t("free", state.free_gb))];
    }),
    part("div", "actions", () => [state.replay >= 5, state.clip], () => {
      if (state.clip && !state.clip.making && clipSeen !== state.clip.name) { clipSeen = state.clip.name; setTimeout(loadRecordings, 100); }
      return [state.clip?.making ? h("span", { className: "muted" }, t("clip_making"))
        : state.replay >= 5 && button(t("clip_last"), () => clipDialog(), "", { symbol: "cut" })];
    }),
    part("ul", "list", () => recordings, () => recordings.length ? recordings.map((item) => h("li", {}, avatar("file"),
      h("div", { className: "what" }, h("bdi", { className: "ltr" }, item.name),
        h("div", { className: "muted numbers" }, h("bdi", {}, `${(item.bytes / 1e6).toFixed(1)} MB`), item.active && ` · ${t("recording_now")}`, item.deleted_channel && ` · ${t("deleted_channel")}`)),
      h("a", { href: `/recordings/${item.name}?download`, className: "download" }, icon("download"), t("download")),
      !item.active && !item.deleted_channel && button(t("to_files"), async () => { if (await act("recording-play", { name: item.name })) toast(t("file_added", item.name)); }, "", { symbol: "files" }),
      !item.active && !item.deleted_channel && !item.name.includes("-clip") && button(t("clip"), () => clipDialog(item), "", { symbol: "cut" }),
      is("admin") && !item.active && button(t("remove"), () => confirmRemove(item.name, "recording-remove", { name: item.name }, loadRecordings), "quiet", { symbol: "remove" })))
      : h("li", { className: "empty" }, t("no_recordings"))),
    is("admin") && cleaningControls(),
    scheduleSection(),
  ];
}

let clipSeen = null;

// recording: one that is finished; without it, what was just on air.
function clipDialog(recording) {
  const shape = h("select", {}, options(["tall", "tall_whole", "wide"].map((value) => [value, t(`clip_${value}`)]), "tall"));
  let time, make;
  if (recording) {
    const video = h("video", { src: `/recordings/${recording.name}`, controls: true, preload: "metadata", playsInline: true });
    const second = (value) => h("input", { type: "number", min: 0, step: 0.1, value, required: true });
    const start = second(0), seconds = Object.assign(second(30), { min: 1, max: 180 });
    const here = (input, value) => button(t(input === start ? "clip_start_here" : "clip_end_here"), () => { input.value = Math.max(input === start ? 0 : 1, value()).toFixed(1); });
    time = [video, h("div", { className: "actions" }, here(start, () => video.currentTime), here(seconds, () => Math.min(180, video.currentTime - start.value))),
      h("div", { className: "row" }, field(t("clip_start"), start), field(t("clip_seconds"), seconds))];
    make = () => ({ name: recording.name, start: Number(start.value), seconds: Number(seconds.value) });
  } else {
    const seconds = h("select", {}, options([15, 30, 60].map((value) => [value, t(`clip_last_${value}`)]), 30));
    time = [field(t("clip_seconds"), seconds)];
    make = () => ({ seconds: Number(seconds.value) });
  }
  dialog(t("clip"), [...time, field(t("clip_shape"), shape), h("p", { className: "muted" }, t("clip_help"))], t("clip_make"),
    () => post("clip", { ...make(), shape: shape.value }));
}

const SCHEDULED = ["show", "play", "live", "live-stop", "record", "record-stop"];
const dayName = (day) => new Date(2026, 1, 1 + day).toLocaleDateString(language, { weekday: "short" });       // 1.2.2026 is a Sunday

function scheduledTargets(action) {
  return { show: allScenes().map((item) => [item.id, item.name]),
    play: [["", t("schedule_list")], ...state.library.map((item) => [item.id, item.name])],
    live: state.destinations.map((item) => [item.id, item.name]),
    "live-stop": [["", t("schedule_all")], ...state.destinations.map((item) => [item.id, item.name])] }[action];
}

function scheduleDialog(item) {
  const action = h("select", { onchange: arrange }, options(SCHEDULED.map((name) => [name, t(`schedule_${name}`)]), item?.action));
  const target = h("select"), what = field(t("schedule_target"), target);
  const time = h("input", { type: "time", required: true, value: item?.time ?? "20:00" });
  const repeat = h("select", { onchange: arrange }, options([["days", t("schedule_weekly")], ["date", t("schedule_once")]], item?.date ? "date" : "days"));
  const days = [0, 1, 2, 3, 4, 5, 6].map((day) => h("input", { type: "checkbox", checked: item && !item.date ? item.days.includes(day) : true }));
  const week = h("fieldset", { className: "days" }, h("legend", {}, t("schedule_week")), days.map((box, day) => h("label", { className: "check" }, box, dayName(day))));
  const date = h("input", { type: "date", value: item?.date || new Date().toLocaleDateString("sv") }), once = field(t("schedule_date"), date);
  function arrange() {
    const targets = scheduledTargets(action.value);
    what.hidden = !targets;
    target.replaceChildren(...options(targets ?? [], item?.target));
    week.hidden = repeat.value !== "days";
    once.hidden = repeat.value !== "date";
  }
  arrange();
  dialog(t(item ? "schedule_edit" : "schedule_add"), [field(t("schedule_action"), action), what, h("div", { className: "row" }, field(t("schedule_hour"), time), field(t("schedule_repeat"), repeat)), week, once],
    t("save"), () => post("schedule-save", { id: item?.id, on: item?.on ?? true, action: action.value, target: what.hidden ? "" : target.value, time: time.value,
      days: repeat.value === "days" ? days.flatMap((box, day) => box.checked ? [day] : []) : [], date: repeat.value === "date" ? date.value : "" }));
}

function scheduleSection() {
  const when = (item) => item.date ? new Date(`${item.date}T12:00`).toLocaleDateString("he-IL") : item.days.length === 7 ? t("schedule_daily") : item.days.map(dayName).join(", ");
  return h("div", {}, heading(t("schedule"), button(t("schedule_add"), () => scheduleDialog(), "", { symbol: "plus" })),
    h("p", { className: "muted" }, t("schedule_help")),
    part("ul", "list", () => [state.schedule, state.destinations.map((item) => item.name), state.library.length, allScenes().map((item) => item.name)], () => state.schedule.length ? state.schedule.map((item) => {
      const found = scheduledTargets(item.action)?.find(([id]) => id === item.target);
      return h("li", { className: item.on ? "" : "quiet" }, h("b", { className: "numbers" }, item.time),
        h("div", { className: "what" }, h("bdi", {}, t(`schedule_${item.action}`)), found && [": ", h("bdi", {}, found[1])],
          scheduledTargets(item.action) && !found && h("span", { className: "error" }, " ", t("schedule_missing")), h("div", { className: "muted" }, when(item))),
        h("label", { className: "check" }, h("input", { type: "checkbox", checked: item.on, onchange: (event) => act("schedule-save", { ...item, on: event.target.checked }) }), t("schedule_on")),
        button(t("edit"), () => scheduleDialog(item), "", { symbol: "edit" }),
        button(t("remove"), () => confirmRemove(`${item.time} ${t(`schedule_${item.action}`)}`, "schedule-remove", { id: item.id }), "quiet", { symbol: "remove" }));
    }) : h("li", { className: "empty" }, t("schedule_none"))));
}

function cleaningControls() {
  return part("div", "", () => state.recordings, () => {
    const clean = h("input", { type: "checkbox", checked: state.recordings.clean, onchange: () => save() });
    const days = h("select", { onchange: () => save() }, options([[0, t("clean_never")], ...[7, 14, 30, 90].map((value) => [value, t("clean_after", value)])], state.recordings.days));
    async function save() { await act("recordings", { clean: clean.checked, days: Number(days.value) }); }
    return h("div", { className: "card cleaning" }, h("label", { className: "check" }, clean, t("clean_full")), field(t("clean_days"), days, t("clean_help")));
  });
}

async function loadUsers() {
  try { users = (await (await fetch("/api/users")).json()).users ?? []; } catch { return; }
  if (state) refresh();
}

function userDialog(user) {
  const name = h("input", { className: "ltr", required: true, maxLength: 32, autocomplete: "off" });
  const role = h("select", { onchange: explain }, options(ROLES.map((key) => [key, t(key)]), user?.role ?? "operator"));
  const roleHelp = h("span", { className: "muted" });
  const password = h("input", { type: "password", className: "ltr", autocomplete: "new-password", required: !user });
  const reset = h("input", { type: "checkbox" });
  const every = h("input", { type: "checkbox", checked: user ? !user.channels : state.channels.length === 1, onchange: explain });
  const some = state.channels.map((item) => h("input", { type: "checkbox", value: item.id, checked: Boolean(user?.channels?.includes(item.id)) }));
  const chosen = h("div", {}, some.map((box, index) => h("label", { className: "check" }, box, h("bdi", {}, state.channels[index].name))));
  const access = h("fieldset", {}, h("legend", {}, t("user_channels")), h("label", { className: "check" }, every, t("every_channel")), chosen);
  function explain() {
    roleHelp.textContent = t(`${role.value}_help`);
    access.hidden = role.value === "admin";     // administrators have all of them
    chosen.hidden = every.checked;
  }
  explain();
  dialog(user ? t("edit_user", user.name) : t("add_user"), [
    !user && field(t("user"), name),
    h("label", { className: "field" }, t("role"), role, roleHelp),
    access,
    field(t(user ? "new_password" : "password"), password, t(user ? "keep_secret" : "user_password_help")),
    user?.enrolled && h("label", { className: "check" }, reset, t("reset_code")),
  ], t("save"), async () => {
    await post("user-save", { name: user?.name ?? name.value.trim(), new: !user, role: role.value,
      channels: role.value === "admin" || every.checked ? null : some.filter((box) => box.checked).map((box) => box.value),
      password: password.value, reset: reset.checked });
    loadUsers();
  });
}

function channelDialog(channel) {
  const name = h("input", { value: channel?.name ?? "", required: true, maxLength: 80, dir: "auto" });
  dialog(t(channel ? "edit_channel" : "add_channel"), [field(t("name"), name), !channel && h("p", { className: "muted" }, t("channel_help"))], t("save"),
    () => post("channel-save", { id: channel?.id, name: name.value }));
}

function channelList() {
  const producers = (id) => users.filter((user) => user.role !== "viewer" && (!user.channels || user.channels.includes(id))).map((user) => user.name);
  return part("ul", "list", () => [state.channels, users], () => state.channels.map((item) => h("li", {}, avatar("outputs"),
    h("div", { className: "what" }, h("bdi", {}, item.name),
      h("div", { className: "muted" }, t("produced_by"), " ", producers(item.id).map((name, index) => [index ? ", " : "", h("bdi", {}, name)]).flat())),
    h("div", { className: "state" }, h("span", { className: `lamp ${item.live ? "live" : ""}` }, t(item.live ? "live" : "off_air")), item.recording && h("div", {}, h("span", { className: "lamp record" }, t("recording")))),
    button(t("open_channel"), () => { page = "production"; if (item.id === state.channel) draw(); else openChannel(item.id); }, "", { symbol: "production" }),
    button(t("edit"), () => channelDialog(item), "", { symbol: "edit" }),
    state.channels.length > 1 && button(t("remove"), () => confirmRemove(item.name, "channel-remove", { id: item.id }, null, t("remove_channel_help")), "quiet", { symbol: "remove" }))));
}

function usersPage() {
  loadUsers();
  return [
    heading(t("channels"), button(t("add_channel"), () => channelDialog(), "", { symbol: "plus" })),
    channelList(),
    heading(t("users_list"), button(t("add_user"), () => userDialog(), "main", { symbol: "plus" })),
    part("ul", "list", () => [users, state.me, state.channels.map((item) => item.name)], () => users.map((user) => h("li", {}, avatar("user"),
      h("div", { className: "what" }, h("bdi", {}, user.name), user.name === state.me.name && h("span", { className: "muted" }, ` (${t("you")})`),
        h("div", { className: "muted" }, t(user.role), " · ", user.channels
          ? user.channels.map((id) => state.channels.find((item) => item.id === id)?.name).filter(Boolean).map((name, index) => [index ? ", " : "", h("bdi", {}, name)]).flat() : t("every_channel"))),
      h("div", { className: "state" }, h("span", { className: `lamp ${user.enrolled ? "good" : ""}` }, t(user.enrolled ? "enrolled" : "not_enrolled"))),
      button(t("edit"), () => userDialog(user), "", { symbol: "edit" }),
      user.name !== state.me.name && button(t("remove"), () => confirmRemove(user.name, "user-remove", { name: user.name }, loadUsers), "quiet", { symbol: "remove" })))),
    heading(t("roles_help")),
    h("ul", { className: "list" }, ROLES.map((key) => h("li", {}, h("b", {}, t(key)), h("span", { className: "what" }, t(`${key}_help`))))),
  ];
}

// ---------------------------------------------------------------- reports

const REPORT_GROUPS = ["people", "broadcast", "channels", "files", "cameras", "production", "system"];
const REPORT_ICONS = { people: "user", broadcast: "outputs", channels: "outputs", files: "files", cameras: "sources", production: "production", system: "settings" };
const TRANSLATED = ["kind", "mode", "platform", "role"];     // values that are codes, not text people typed
const NO_REPORTS = { words: "", user: "", group: "", entries: null, more: false };
let reports = { ...NO_REPORTS };

const pickWord = (entry) => entry[Object.keys(LANGUAGES).indexOf(language)];
const didWhat = (action) => WORDS.did[action] ? pickWord(WORDS.did[action]) : action;
const fieldName = (name) => WORDS.fields[name] ? pickWord(WORDS.fields[name]) : name;
const aboutWhat = (target) => target === "(files)" ? t("files") : target;
const whoDid = (user) => user === "" ? t("the_studio") : user === "(console)" ? t("the_console") : user === "(schedule)" ? t("schedule") : user;
const fullTime = (seconds) => new Date(seconds * 1000).toLocaleString("he-IL", { dateStyle: "short", timeStyle: "medium" });

function fieldValue(name, value) {
  if (value === null || value === "") return "–";
  if (typeof value === "boolean") return t(value ? "yes" : "no");
  if (name === "behind" && value === "(image)") return t("behind_image");
  if (name === "captions_language") return LANGUAGES[value];
  if (name === "schedule_action") return t(`schedule_${value}`);
  if (name === "private_style") return t(`private_${value}`);
  if (name === "color") return t(`${value}_color`);
  if (name === "channels" && value === "*") return t("every_channel");
  return name === "mode" ? t(`audio_${value}`) : TRANSLATED.includes(name) ? t(value) : String(value);
}

function changeParts([name, before, after]) {
  if (before === null && after === null) return [fieldName(name), t("replaced")];
  return [fieldName(name), before === null || before === "" ? null : fieldValue(name, before), fieldValue(name, after)];
}

function reportGroup(action) {
  if (/^(sign-|password|user-|denied)/.test(action)) return "people";
  if (/^(destination|record|clip|schedule)/.test(action)) return "broadcast";
  if (/^channel/.test(action)) return "channels";
  if (/^(file|player)/.test(action)) return "files";
  if (/^(source|scene|discover|guest)/.test(action)) return "cameras";
  return /^(video|backup|restore|studio-|too_slow|disk_full|settings_damaged|update|fault|alerts)/.test(action) ? "system" : "production";
}

async function fetchReports(before, limit) {
  const query = new URLSearchParams({ limit, words: reports.words, group: reports.group });
  if (reports.user) query.set("user", reports.user === "(studio)" ? "" : reports.user);
  if (before) query.set("before", before);
  const response = await fetch(`/api/activity?${query}`);
  if (!response.ok) throw new Error(t("connection_lost"));
  return response.json();
}

async function loadReports(older = false) {
  const wanted = JSON.stringify([reports.words, reports.user, reports.group]);
  try {
    const found = await fetchReports(older ? reports.entries.at(-1).time : null, 100);
    if (wanted !== JSON.stringify([reports.words, reports.user, reports.group])) return;    // the filter changed meanwhile
    reports.entries = older ? [...reports.entries, ...found.entries] : found.entries;
    reports.more = found.more;
  } catch (error) { toast(error.message); return; }
  if (state) refresh();
}

async function downloadReports() {
  const rows = [["time", "user", "tv_channel", "action", "subject", "changes", "from_address"].map((key) => t(key))];
  try {
    for (let before = null, more = true; more;) {
      const found = await fetchReports(before, 5000);
      rows.push(...found.entries.map((entry) => [fullTime(entry.time), whoDid(entry.user), entry.channel ?? "", didWhat(entry.action), aboutWhat(entry.target),
        entry.changes.map((change) => {
          const [name, first, second] = changeParts(change);
          return `${name}: ${second === undefined ? first : first === null ? second : `${first} > ${second}`}`;
        }).join("; "), entry.address]));
      more = found.more;
      before = found.entries.at(-1)?.time;
    }
  } catch (error) { toast(error.message); return; }
  // A leading = + - @ would make Excel run the text as a formula.
  const cell = (value) => `"${(/^[=+\-@\t\r]/.test(value) ? `'${value}` : value).replaceAll('"', '""')}"`;
  const file = new Blob(["\ufeff", rows.map((row) => row.map(cell).join(",")).join("\r\n")], { type: "text/csv" });
  const link = h("a", { href: URL.createObjectURL(file), download: `geeknet-studio-reports-${new Date().toISOString().slice(0, 10)}.csv` });
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}

function reportsPage() {
  loadReports();
  if (!users.length) loadUsers();
  let timer;
  const search = h("input", { type: "search", value: reports.words, placeholder: t("reports_search"), "aria-label": t("reports_search"), dir: "auto",
    oninput: () => { clearTimeout(timer); timer = setTimeout(() => { reports.words = search.value; loadReports(); }, 300); } });
  const choose = (key, label, list) => h("select", { "aria-label": label, onchange: (event) => { reports[key] = event.target.value; loadReports(); } },
    options(list, reports[key]));
  return [
    h("div", { className: "toolbar filters-row" }, search,
      part("div", "", () => users.map((user) => user.name), () => choose("user", t("user"), [["", t("every_user")],
        ...users.map((user) => [user.name, user.name]), ["(studio)", t("the_studio")], ["(console)", t("the_console")], ["(schedule)", t("schedule")]])),
      choose("group", t("action"), [["", t("every_action")], ...REPORT_GROUPS.map((name) => [name, t(`group_${name}`)])]),
      button(t("refresh"), () => loadReports(), "", { symbol: "refresh" }),
      button(t("download_reports"), downloadReports, "main", { symbol: "download" })),
    part("ul", "list reports", () => reports.entries, () => !reports.entries ? [] : reports.entries.length ? reports.entries.map((entry) => h("li", {},
      avatar(REPORT_ICONS[reportGroup(entry.action)]),
      h("div", { className: "what" }, h("b", {}, didWhat(entry.action)), entry.target && [" · ", h("bdi", {}, aboutWhat(entry.target))],
        entry.channel && h("div", { className: "muted" }, `${t("tv_channel")}: `, h("bdi", {}, entry.channel)),
        entry.changes.length > 0 && h("div", { className: "muted" }, entry.changes.map((change) => {
          const [name, first, second] = changeParts(change);
          return h("span", { className: "change" }, `${name}: `, first !== null && h("bdi", {}, first),
            second !== undefined && [first !== null && (language === "en" ? " → " : " ← "), h("bdi", {}, second)]);
        }))),
      h("div", { className: "who" }, h("bdi", {}, whoDid(entry.user)),
        h("div", { className: "muted numbers" }, h("bdi", { className: "ltr" }, fullTime(entry.time)), entry.address && [" · ", h("bdi", { className: "ltr" }, entry.address)]))))
      : h("li", { className: "empty" }, t("no_reports"))),
    part("p", "older", () => reports.more, () => reports.more && button(t("load_older"), () => loadReports(true))),
  ];
}

// ---------------------------------------------------------------- the guide

let guideTopic = 0;

// **name** in a guide text becomes bold.
const guideText = (entry) => pickWord(entry).split("**").map((piece, index) => index % 2 ? h("b", {}, piece) : piece);

function guidePage() {
  const topics = GUIDE.filter((topic) => is(topic.role));
  const topic = topics[guideTopic] ?? topics[guideTopic = 0];
  const go = (index) => { guideTopic = index; draw(); };
  const next = topics[guideTopic + 1];
  return h("div", { className: "settings" },
    h("nav", { className: "card sections", "aria-label": t("guide") }, topics.map((item, index) =>
      button(pickWord(item.title), () => go(index), "", { symbol: item.symbol, "aria-current": String(item === topic) }))),
    h("article", { className: "card guide" }, h("h1", {}, pickWord(topic.title)),
      h("ol", {}, topic.steps.map((text) => h("li", {}, h("div", {}, guideText(text))))),
      topic.tip && h("p", { className: "tip" }, guideText(topic.tip)),
      h("div", { className: "actions" }, topic.go && button(t("open_screen"), () => show(topic.go), "main", { symbol: topic.go }),
        next && button(t("next_topic", pickWord(next.title)), () => go(guideTopic + 1)))));
}

function passwordDialog() {
  const current = h("input", { type: "password", className: "ltr", autocomplete: "current-password", required: true });
  const next = h("input", { type: "password", className: "ltr", autocomplete: "new-password", required: true });
  dialog(t("change_password"), [field(t("current_password"), current), field(t("new_password"), next, t("new_password_help"))],
    t("change_password"), async () => {
      await post("password", { current: current.value, new: next.value });
      toast(t("saved"));
    });
}

// ---------------------------------------------------------------- the computer

const gigabytes = (bytes) => `${(bytes / 1e9).toFixed(bytes < 1e10 ? 1 : 0)} GB`;
const megabits = (kilobits) => `${(kilobits / 1000).toFixed(1)} Mbps`;
const howLong = (seconds) => seconds >= 172800 ? t("days_long", Math.floor(seconds / 86400)) : seconds >= 7200 ? t("hours_long", Math.floor(seconds / 3600)) : seconds >= 120 ? t("minutes_long", Math.floor(seconds / 60)) : t("minute_long");

function systemPage() {
  const box = h("div", { className: "about" }, h("p", { className: "muted" }, t("system_loading")));
  // what: shown when it is not as it should be.
  const line = (name, value, what, note) => h("li", {}, h("div", { className: "what" }, h("bdi", {}, name), note && h("div", { className: "muted" }, note)),
    h("bdi", { className: "numbers" }, value), what !== null && h("span", { className: what ? "error" : "muted" }, what || t("system_good")));
  function show(found) {
    const memory = found.memory.used / found.memory.total, full = found.disk.free / found.hour;
    const slow = found.fps !== null && found.fps < found.wanted_fps * 0.97;
    const cameras = found.cameras.map((item) => {
      const online = item.status === "online";
      return h("li", {}, avatar("sources"), h("div", { className: "what" }, h("bdi", {}, item.name),
        h("div", { className: "muted" }, item.outages ? t("outages", item.outages) : t("outages_none"), item.last && [" · ", t("outage_last", clockTime(item.last))])),
      h("span", { className: online ? "muted" : "error" }, online && item.since ? t("connected_for", howLong(found.time - item.since)) : t(item.error && item.status === "offline" ? item.error : item.status)));
    });
    box.replaceChildren(
      h("ul", { className: "list" },
        line(t("system_cpu"), `${found.cpu}%`, found.cpu > 85 && t("system_busy"), t("system_cores", found.cores)),
        line(t("system_pace"), found.fps === null ? "–" : `${found.fps} / ${found.wanted_fps}`, slow && t("system_slow"), t("system_pace_help")),
        line(t("system_memory"), `${gigabytes(found.memory.used)} / ${gigabytes(found.memory.total)}`, memory > 0.9 && t("system_busy")),
        found.heat !== null && line(t("system_heat"), `${found.heat}°C`, found.heat > 88 && t("system_hot")),
        line(t("system_disk"), gigabytes(found.disk.free), full < 5 && t("system_full"), t("system_disk_help", howLong(full * 3600))),
        line(t("system_sent"), megabits(found.sent), found.live > 0 && found.sent < found.needed * 0.7 && t("system_upload"), found.live ? t("system_needed", megabits(found.needed)) : t("system_not_live")),
        line(t("system_received"), megabits(found.received), null),
        found.video_fixes !== null && line(t("system_fixes"), "", !found.video_fixes && t("system_fixes_missing"), found.video_fixes ? null : t("system_fixes_help")),
        line(t("system_up"), howLong(found.up), null, t("system_studio_up", howLong(found.studio_up)))),
      ...(found.destinations.length ? [heading(t("destinations")), h("ul", { className: "list" }, found.destinations.map((item) => h("li", {}, avatar("outputs"),
        h("div", { className: "what" }, h("bdi", {}, item.name), item.channel && h("div", { className: "muted" }, h("bdi", {}, item.channel))),
        h("bdi", { className: "numbers" }, megabits(item.kbps)), h("span", { className: item.status === "live" ? "muted" : "error" }, t(item.status)))))] : []),
      heading(t("sources")), h("ul", { className: "list" }, cameras.length ? cameras : h("li", { className: "empty" }, t("no_sources"))));
  }
  (async () => {
    await null;     // the page is built first, and only then is the box on it
    while (box.isConnected) {
      try {
        const found = await (await fetch("/api/system")).json();
        if (found.memory) show({ ...found, time: Date.now() / 1000 });
      } catch { /* the page already says that the connection is lost */ }
      await new Promise((resolve) => setTimeout(resolve, 3000));
    }
  })();
  return box;
}

function backupPage() {
  const password = (autocomplete) => h("input", { type: "password", required: true, minLength: 10, maxLength: 200, autocomplete });
  const first = password("new-password"), second = password("new-password"), error = h("p", { className: "error", role: "alert" });
  const save = h("form", { className: "card", onsubmit: async (event) => {
    event.preventDefault();
    error.textContent = "";
    if (first.value !== second.value) { error.textContent = t("backup_different"); return; }
    try {
      const response = await fetch("/api/backup", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ password: first.value }) });
      if (!response.ok) throw new Error(t((await response.json()).error));
      const address = URL.createObjectURL(await response.blob());
      h("a", { href: address, download: `geeknet-studio-${new Date().toLocaleDateString("sv")}.backup` }).click();
      setTimeout(() => URL.revokeObjectURL(address), 60000);
      first.value = second.value = "";
      toast(t("backup_saved"));
    } catch (problem) { error.textContent = problem.message; }
  } }, h("div", { className: "row" }, field(t("backup_password"), first, t("backup_password_help")), field(t("backup_again"), second)), error,
  h("div", { className: "actions" }, h("button", { type: "submit", className: "main" }, icon("download"), t("backup_download"))));
  const file = h("input", { type: "file", accept: ".backup", hidden: true, onchange: () => {
    const chosen = file.files[0];
    file.value = "";
    if (!chosen) return;
    const old = password("off");
    dialog(t("restore_question"), [h("p", {}, t("restore_help")), h("p", { className: "muted" }, h("bdi", {}, chosen.name)), field(t("backup_password"), old)], t("restore_now"), async () => {
      const data = await new Promise((resolve, reject) => {
        const reader = Object.assign(new FileReader(), { onload: () => resolve(reader.result.split(",")[1] ?? ""), onerror: () => reject(new Error(t("not_a_backup"))) });
        reader.readAsDataURL(chosen);
      });
      await post("restore", { file: data, password: old.value });
      toast(t("restored"));
    }, true);
  } });
  return h("div", { className: "about" }, h("p", {}, t("backup_help")), save, heading(t("restore")), h("p", { className: "muted" }, t("restore_about")),
    h("div", { className: "actions" }, button(t("restore_choose"), () => file.click(), "", { symbol: "upload" }), file));
}

const SETTINGS = {
  theme: ["picture", () => themePicker()],
  language: ["language", () => languagePicker(draw)],
  my_account: ["user", () => h("ul", { className: "list" }, h("li", {}, avatar("user"),
    h("div", { className: "what" }, h("bdi", {}, state.me.name), h("div", { className: "muted" }, t(state.me.role))),
    button(t("change_password"), passwordDialog, "", { symbol: "password" })))],
  picture_quality: ["production", videoSettings, "admin"],
  alerts: ["alerts", alertsPage, "admin"],
  system: ["system", systemPage, "admin"],
  backup: ["download", backupPage, "admin"],
  about: ["news", aboutPage],
  events: ["events", () => part("ul", "list", () => state.events, () => state.events.map((event) =>
    h("li", {}, h("span", { className: "muted numbers ltr" }, clockTime(event.time)), h("span", {}, t(event.code, event.name)))))],
};

function phoneDialog(found) {
  dialog(t("alerts_phone"), [
    h("ol", { className: "steps" },
      h("li", {}, t("alerts_step1")),
      h("li", {}, t("alerts_step2"), h("img", { src: found.qr, alt: "QR", className: "qr" })),
      h("li", {}, t("alerts_step3"), h("div", { className: "row" }, h("bdi", { className: "ltr address" }, found.address),
        button(t("copy"), async () => { try { await navigator.clipboard.writeText(found.address); toast(t("copied")); } catch { toast(found.address); } })))),
    h("p", { className: "muted" }, t("alerts_secret"))],
  t("alerts_test"), async () => { await post("alerts-test"); toast(t("alerts_test_sent")); });
}

function alertsPage() {
  const change = (values) => act("alerts", { ...values, language });
  const tick = (key) => h("label", { className: "check" }, h("input", { type: "checkbox", checked: state.alerts[key], onchange: (event) => change({ [key]: event.target.checked }) }), t(`alerts_${key}`));
  const phone = async () => { try { phoneDialog(await post("alerts-phone")); } catch (error) { toast(error.message); } };
  return part("div", "about", () => state.alerts, () => {
    const alerts = state.alerts;
    return [
      h("p", {}, t("alerts_help")),
      tick("on"),
      alerts.on && [
        h("div", { className: "actions" }, button(t("alerts_phone"), phone, "main", { symbol: "plus" }),
          button(t("alerts_test"), async () => { if (await act("alerts-test")) toast(t("alerts_test_sent")); }, "", { symbol: "alerts" })),
        h("p", { className: alerts.error ? "error" : "muted" }, alerts.error ? t(alerts.error) : alerts.sent ? t("alerts_sent", fullTime(alerts.sent)) : t("alerts_none")),
        h("div", { className: "card" }, tick("cameras"), tick("streams"), tick("computer"),
          field(t("alerts_seconds"), h("select", { onchange: (event) => change({ seconds: Number(event.target.value) }) },
            options([15, 30, 60, 300].map((value) => [value, t(`alerts_after_${value}`)]), alerts.seconds)), t("alerts_seconds_help"))),
        h("p", { className: "muted" }, t("alerts_privacy")),
        h("div", { className: "actions" }, button(t("alerts_new"), () => dialog(t("alerts_new_question"), h("p", {}, t("alerts_new_help")), t("alerts_new"),
          async () => { await post("alerts", { new_address: true, language }); await phone(); }, true), "quiet"))],
    ].flat().filter(Boolean);
  });
}

function videoSettings() {
  return part("div", "", () => [state.video, state.nvenc], () => {
      const locked = state.video.locked;
      const height = h("select", {}, options([[720, "\u20661280 × 720\u2069"], [1080, "\u20661920 × 1080\u2069"]], state.video.height));
      const fps = h("select", {}, options([25, 30, 50, 60].map((n) => [n, n]), state.video.fps));
      const bitrate = h("input", { type: "number", min: 1000, max: 50000, value: state.video.bitrate || "" });
      const encoder = h("select", {}, options([["libx264", t("cpu")], ...(state.nvenc ? [["h264_nvenc", "NVIDIA"]] : [])], state.video.encoder));
      return h("form", { className: "card", onsubmit: async (event) => {
        event.preventDefault();
        if (await act("video", { height: Number(height.value), fps: Number(fps.value), bitrate: Number(bitrate.value) || 0, encoder: encoder.value })) toast(t("saved"));
      } },
        h("div", { className: "row" }, field(t("size"), height), field(t("fps"), fps), field(t("encoder"), encoder)),
        field(t("bitrate"), bitrate, t("bitrate_now", state.video.effective_bitrate)),
        h("div", { className: "row" }, h("button", { type: "submit", className: "main", disabled: locked }, t("save_video")),
          locked && h("span", { className: "muted" }, t("video_locked"))));
    });
}

function settingsPage() {
  const names = Object.keys(SETTINGS).filter((name) => is(SETTINGS[name][2] ?? "viewer"));
  if (!names.includes(settingsSection)) settingsSection = names[0];
  return h("div", { className: "settings" },
    h("nav", { className: "card sections", "aria-label": t("settings") }, names.map((name) =>
      button(t(name), () => { settingsSection = name; draw(); }, "", { symbol: SETTINGS[name][0], "aria-current": String(name === settingsSection) }))),
    h("section", {}, heading(t(settingsSection)), SETTINGS[settingsSection][1]()));
}

setLanguage();
begin();
