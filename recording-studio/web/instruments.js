"use strict";
// Instruments and drum kits that people make of the sounds of the library: which keys play which sound. Every change
// is kept at once, and the keys play the instrument while it is made.

let instruments = null;      // all that the studio has
let built = null;            // the one that is open: {instrument, kept, chosen, back, ahead, last, waits, sending}

const MOST_SOUNDS = 128;
const LONGEST_SOUND = 120;   // seconds
// The strokes of the rhythms in the order of the engine: what each is called here, and the words for it in names of files.
const STROKES = [
  ["stroke_D", "dum", "dom", "doum", "doom", "דום", "دم", "دوم"], ["stroke_T", "tek", "tak", "tik", "טק", "תק", "تك", "تاك"], ["stroke_k", "ka", "kah", "קה", "קא", "كا"], ["stroke_S", "slap", "סלאפ", "سلاب"],
  ["row_riq", "riq", "rik", "req", "ריק", "رق"], ["stroke_soft", "shaker", "שייקר", "شيكر"], ["row_kick", "kick", "davul", "tabl", "קיק", "طبل"], ["row_clap", "clap", "claps", "מחיאה", "מחיאות", "تصفيق"],
];
const ALL_KEYS = Array.from({ length: 128 }, (_, key) => key);
const within = (value, low, high) => Math.max(low, Math.min(high, value));

async function readInstruments() {
  try { ({ instruments } = await ask("instruments")); } catch (error) { toast(error.message); }
  refresh();
}

/** Opens it, and gives it to the keys. Somebody else may have changed it, so it is read again. */
async function openInstrument(id) {
  await readInstruments();
  const found = instruments?.find((instrument) => instrument.id === id);
  if (!found) return toast(t("error_not_found"));
  if (built?.instrument.id !== id || !built.waits) built = { instrument: found, kept: found, chosen: 0, back: [], ahead: [], last: null, waits: null, sending: null };
  if (whole.keys.own !== id && !recording) setKeys({ own: id });
  show("instrument");
}

function newInstrument() {
  const box = dialog(t("instrument_new"), form([
    field(t("instrument_name"), h("input", { name: "name", required: true, maxLength: 60, dir: "auto" })),
    field(t("instrument_kind"), h("select", { name: "kind" }, options([["tones", t("instrument_tones")], ["kit", t("instrument_kit")]])), t("instrument_kind_help")),
  ], t("instrument_create"), async (data) => {
    const { id } = await libraryDo("instrument", { instrument: { name: data.get("name"), drums: data.get("kind") === "kit" } });
    box.close();
    await openInstrument(id);
    addSounds();
  }));
}

function removeInstrument({ id, name }) {
  confirmed(t("instrument_remove_question", name), t("instrument_remove_help"), t("instrument_remove"), async () => {
    try { await libraryDo("remove_instrument", { id }); } catch (error) { toast(error.message); }
    if (built?.instrument.id === id) built = null;
    libraryTab = "instruments";
    show("library");
  });
}

/** In the library: what people made. */
function instrumentList() {
  if (!instruments) return h("p", { className: "empty" }, t("loading"));
  const may = is("engineer");
  if (!instruments.length) return h("div", { className: "card" }, h("p", {}, t("instruments_empty")), may && h("div", { className: "actions" }, button(t("instrument_new"), newInstrument, "", { symbol: "plus" })));
  return h("ul", { className: "list" }, instruments.map((instrument) => {
    const { id, name, drums, zones } = instrument, uses = [whole.keys.own === id && t("instrument_on_keys"), whole.keys.kit === id && t("instrument_in_band")].filter(Boolean);
    return h("li", {}, icon(drums ? "drum" : "keys"), h("div", { className: "what" }, h("b", {}, h("bdi", {}, name)), h("span", { className: "muted" }, [t(drums ? "instrument_kit" : "instrument_tones"), t("instrument_sounds", zones.length), ...uses].join(" · "))),
      button(t("instrument_play"), () => { setKeys({ own: id }); show("keys"); }, "small", { symbol: "keys", disabled: recording }),
      may && small("edit", t("instrument_edit", name), () => openInstrument(id), "small quiet"), may && small("remove", t("instrument_remove"), () => removeInstrument(instrument), "small quiet"));
  }));
}

// ---------------------------------------------------------------- changes

const zonesOf = () => built?.instrument.zones ?? [];
const chosenZone = () => zonesOf()[built?.chosen];

/** change: gets a copy of the instrument and the chosen sound in it. It may give back the sound that is chosen then. */
function changeBuilt(kind, change) {
  remember(built, { instrument: built.instrument, chosen: built.chosen }, kind);
  const instrument = structuredClone(built.instrument), before = instrument.zones[built.chosen], wanted = change(instrument, before) ?? before;
  instrument.zones.sort((one, two) => one.low - two.low);
  const place = instrument.zones.indexOf(wanted);
  Object.assign(built, { instrument, chosen: place < 0 ? within(built.chosen, 0, Math.max(0, instrument.zones.length - 1)) : place });
  keepBuilt(built);
  refresh();
}
const setZone = (kind, change) => changeBuilt(kind, (_, zone) => { Object.assign(zone, change); });

function stepBuilt(again) {
  const state = stepped(built, { instrument: built.instrument, chosen: built.chosen }, again);
  if (!state) return;
  Object.assign(built, state);
  keepBuilt(built);
  refresh();
}

/** Sends what it is now, a moment after the last change. What the studio refuses is taken back. */
function keepBuilt(mine, wait = 250) {
  clearTimeout(mine.waits);
  mine.waits = setTimeout(() => {
    const { instrument } = mine;
    mine.sending = Promise.resolve(mine.sending).then(async () => {
      if (instrument !== mine.instrument) return; // a newer one is on its way
      try {
        await libraryDo("instrument", { instrument });
        [mine.kept, mine.waits] = [instrument, instrument === mine.instrument ? null : mine.waits];
        instruments = instruments?.map((other) => other.id === instrument.id ? instrument : other);
      } catch (error) {
        if (!error.code) return keepBuilt(mine, 3000); // the page says that there is no connection
        toast(error.message);
        if (error.code === "not_found" && built === mine) { built = null; return show("library"); }
        if (instrument === mine.instrument) { mine.back.pop(); Object.assign(mine, { instrument: mine.kept, chosen: within(mine.chosen, 0, Math.max(0, mine.kept.zones.length - 1)), last: null, waits: null }); }
      }
      refresh();
    });
  }, wait);
}

/** Every sound gets the keys that are nearest to its pitch, from the lowest to the highest. The border between two that
    lie side by side already stays where it is. */
function layOut(zones, [lowest, highest]) {
  const count = zones.length, first = within(Math.min(lowest, Math.round(zones[0].pitch / 100)), 0, 128 - count), last = Math.max(highest, Math.round(zones[count - 1].pitch / 100), first + count - 1);
  const borders = [first];
  zones.forEach((zone, index) => {
    const next = zones[index + 1], border = !next ? last + 1 : zone.high + 1 === next.low ? next.low : Math.floor((zone.pitch + next.pitch) / 200) + 1;
    borders.push(within(border, borders[index] + 1, last + 2 - count + index)); // nobody is without a key
  });
  zones.forEach((zone, index) => { [zone.low, zone.high] = [borders[index], borders[index + 1] - 1]; });
}
const reachOf = (zones) => zones.length ? [Math.min(...zones.map((zone) => zone.low)), Math.max(...zones.map((zone) => zone.high))] : [0, 127];

function arrangeSounds() {
  changeBuilt("arrange", (instrument) => {
    const reach = reachOf(instrument.zones);
    instrument.zones.sort((one, two) => one.pitch - two.pitch).forEach((zone) => { zone.low = zone.high = -9; });
    layOut(instrument.zones, reach);
  });
}

/** The stroke that the name of a file tells. Null: none. */
function strokeIn(name) {
  const words = name.toLowerCase().split(/[^\p{L}]+/u), stroke = STROKES.findIndex(([, ...known]) => known.some((word) => words.includes(word)));
  return stroke < 0 ? null : stroke;
}

function putSounds(fresh) {
  const room = MOST_SOUNDS - zonesOf().length;
  if (fresh.length > room) toast(t("built_many", MOST_SOUNDS));
  changeBuilt("add", (instrument) => {
    const { zones } = instrument, reach = reachOf(zones), added = fresh.slice(0, room), order = ({ name }) => strokeIn(name) ?? STROKES.length;
    if (instrument.drums) added.sort((one, two) => order(one) - order(two));
    for (const zone of added) {
      if (instrument.drums) {
        // The keys of most pads begin with 36.
        const free = [...ALL_KEYS.slice(36), ...ALL_KEYS.slice(0, 36).reverse()].find((key) => zones.every((other) => other.low !== key)), stroke = strokeIn(zone.name);
        zones.push(Object.assign(zone, { low: free, high: free, stroke: zones.some((other) => other.stroke === stroke) ? null : stroke }));
      } else {
        const place = zones.findIndex((other) => other.pitch > zone.pitch);
        zones.splice(place < 0 ? zones.length : place, 0, zone);
      }
    }
    if (!instrument.drums) layOut(zones, reach);
    return added[0];
  });
}

function removeSound() {
  changeBuilt("remove", (instrument, zone) => {
    const reach = reachOf(instrument.zones);
    instrument.zones = instrument.zones.filter((other) => other !== zone);
    if (!instrument.drums && instrument.zones.length) layOut(instrument.zones, reach);
  });
}

/** Moves one end of the chosen sound. The sound beside it goes along, and keeps one key at least. */
function moveEdge(side, key, kind = side) {
  const zones = zonesOf(), { chosen } = built, zone = zones[chosen], low = side === "low", step = low ? -1 : 1, beside = zones[chosen + step];
  key = low ? within(key, beside ? beside.low + 1 : 0, zone.high) : within(key, zone.low, beside ? beside.high - 1 : 127);
  if (key === zone[side]) return refresh();
  changeBuilt(kind, (instrument, mine) => {
    const other = instrument.zones[chosen + step], end = low ? "high" : "low";
    if (other && (other[end] === mine[side] + step || (low ? other.high >= key : other.low <= key))) other[end] = key + step;
    mine[side] = key;
  });
}

/** On a pad there is one sound. Two of them change places. */
function movePad(key) {
  changeBuilt("key", ({ zones }, zone) => {
    const other = zones.find((other) => other.low === key);
    if (other) other.low = other.high = zone.low;
    zone.low = zone.high = key;
  });
}
function setStroke(stroke) {
  changeBuilt("stroke", ({ zones }, zone) => {
    for (const other of zones) if (stroke !== null && other.stroke === stroke) other.stroke = null;
    zone.stroke = stroke;
  });
}

/** In the page for one sound. What is made of it there takes its place here. */
function shapeSound(item) {
  const mine = built;
  openSample(item, (made) => {
    if (built !== mine) return;
    show("instrument");
    setZone("sound", { sound: made.id, name: made.about.name, pitch: made.marks?.pitch ?? chosenZone().pitch });
    toast(t("built_replaced", made.about.name));
  });
}

// ---------------------------------------------------------------- choosing sounds

/** "oud_G3_take1" tells its note. */
function noteIn(name) {
  const [, letter, sign, octave] = name.match(/(?:^|[^\p{L}])([A-G])([#♯b♭s]?)(-?\d)(?!\d)/iu) ?? [];
  if (!letter) return null;
  const key = { c: 0, d: 2, e: 4, f: 5, g: 7, a: 9, b: 11 }[letter.toLowerCase()] + (sign ? "#♯sS".includes(sign) ? 1 : -1 : 0) + (Number(octave) + 1) * 12;
  return key >= 0 && key < 128 ? key * 100 : null;
}

function addSounds() {
  const mine = built, { drums } = mine.instrument, marked = new Set(), fresh = new Set(), state = h("p", { className: "muted", role: "status" });
  let [text, busy] = ["", false];
  const works = (on, words = "") => { [busy, state.textContent] = [on, words]; refresh(); };
  const found = () => {
    const words = text.trim().toLowerCase().split(/\s+/).filter(Boolean);
    return (library?.items ?? []).filter(({ kind, seconds, about, file }) => SOUND_FILES.includes(kind) && !(seconds > LONGEST_SOUND) && words.every((word) => `${about.name} ${file} ${about.note}`.toLowerCase().includes(word)))
      .sort((one, two) => fresh.has(two.id) - fresh.has(one.id) || one.about.name.localeCompare(two.about.name, language, { numeric: true }));
  };
  const bring = async (files) => {
    const failed = [];
    for (const [index, file] of files.entries()) {
      const said = (part) => works(true, `${outOf(index + 1, files.length)} · ${t("import_works", withoutEnding(file.name))} ${Math.round(part * 100)}%`);
      said(0);
      try {
        const item = await upload(`library-file?${new URLSearchParams({ name: file.name })}`, file, said);
        if (item.seconds > LONGEST_SOUND) failed.push(`${withoutEnding(file.name)}: ${t("error_sample_long")}`); else { fresh.add(item.id); marked.add(item.id); }
      } catch (error) {
        const known = error.code === "already_there" && library.items.filter((item) => item.size === file.size).sort((one, two) => (two.file === file.name) - (one.file === file.name))[0];
        if (known) { fresh.add(known.id); marked.add(known.id); } else failed.push(`${withoutEnding(file.name)}: ${error.message}`);
      }
    }
    await readLibrary();
    works(false, failed.slice(0, 3).join(" · "));
  };
  const add = async () => {
    const items = found().filter(({ id }) => marked.has(id)).concat(library.items.filter(({ id }) => marked.has(id) && !found().some((item) => item.id === id))), zones = [], unknown = [];
    for (const [index, { id, about, marks }] of items.entries()) {
      let pitch = marks?.pitch ?? null;
      if (pitch === null && !drums) {
        works(true, t("built_listens", outOf(index + 1, items.length)));
        try { ({ pitch } = await libraryDo("pitch", { id })); } catch (error) { return works(false, `${about.name}: ${error.message}`); }
        pitch ??= noteIn(about.name);
        if (pitch === null) unknown.push(about.name);
      }
      zones.push({ sound: id, name: about.name, low: -9, high: -9, pitch: within(pitch ?? 6000, 0, 12700), volume: 0, pan: 0, stroke: null });
    }
    if (!box.open || built !== mine) return;
    box.close();
    putSounds(zones);
    if (unknown.length) toast(t("built_unknown", unknown.slice(0, 3).join(", ")));
  };
  const file = h("input", { type: "file", multiple: true, hidden: true, accept: SOUND_FILES.map((ending) => `.${ending}`).join(), onchange: () => { const files = [...file.files]; file.value = ""; if (files.length) bring(files); } });
  const rows = part("div", "pick", () => [library?.items.length, text, [...marked], hearing, busy], () => {
    const items = found();
    if (!library) return h("p", { className: "empty" }, t("loading"));
    if (!items.length) return h("p", { className: "empty" }, t(text ? "nothing_found" : "built_no_sounds"));
    return h("ul", { className: "list" }, items.slice(0, 300).map((item) => h("li", {},
      check(h("span", { className: "what" }, h("b", {}, h("bdi", {}, item.about.name)), h("span", { className: "muted" }, ltr([item.kind.toUpperCase(), item.seconds && `${item.seconds.toFixed(1)} s`].filter(Boolean).join(" · ")), item.marks?.pitch && [" · ", h("bdi", {}, pitchWords(item.marks.pitch))])),
        marked.has(item.id), (on) => { if (on) marked.add(item.id); else marked.delete(item.id); refresh(); }, { disabled: busy }),
      small(hearing === item.id ? "stop" : "play", t(hearing === item.id ? "library_stop" : "library_play", item.about.name), () => hear(item), "small quiet"))));
  });
  const all = () => found().slice(0, 300).every(({ id }) => marked.has(id));
  const box = dialog(t("built_add_title"), [
    h("div", { className: "toolbar find" }, h("input", { type: "search", placeholder: t("built_search"), "aria-label": t("built_search"), oninput: (event) => { text = event.target.value; refresh(); } }), part("span", "", () => busy, () => button(t("built_upload"), () => file.click(), "", { symbol: "upload", disabled: busy })), file),
    rows, state,
    part("div", "toolbar", () => [marked.size, busy, text, library?.items.length], () => [button(t("built_add", marked.size), add, "main", { disabled: busy || !marked.size }), h("span", { className: "space" }),
      found().length > 1 && button(t(all() ? "built_mark_none" : "built_mark_all"), () => { const ids = found().slice(0, 300).map(({ id }) => id); if (all()) ids.forEach((id) => marked.delete(id)); else ids.forEach((id) => marked.add(id)); refresh(); }, "small quiet", { disabled: busy })])], [], "wide");
  box.addEventListener("close", hush);
  readLibrary();
}

// ---------------------------------------------------------------- the page

function instrumentPage() {
  if (!built || !is("engineer")) return libraryPage();
  readLibrary();
  const { drums } = built.instrument, plays = () => whole.keys.own === built?.instrument.id;
  return [pageHead(part("bdi", "", () => built?.instrument.name, () => built.instrument.name), button(t("sample_back"), () => { libraryTab = "instruments"; show("library"); }, "", { symbol: "library" }), button(t("built_add_title"), addSounds, "main", { symbol: "plus" })),
    h("div", { className: "build" },
      part("div", "toolbar", () => [plays(), Boolean(whole.card), now.loading, recording, built?.back.length, built?.ahead.length, built?.kept === built?.instrument, zonesOf().length > 1], () => [
        plays() ? keysLamp() : button(t("built_play"), () => setKeys({ own: built.instrument.id }), "small", { symbol: "keys", disabled: recording }),
        h("span", { className: "muted", role: "status" }, t(built.kept === built.instrument ? "built_kept" : "built_keeping")), h("span", { className: "space" }),
        !drums && zonesOf().length > 1 && button(t("built_arrange"), arrangeSounds, "small", { symbol: "snap", title: t("built_arrange_help") }), h("div", { className: "toolbar" }, stepButtons(built, stepBuilt))]),
      part("div", "", () => zonesOf().length > 0, () => !zonesOf().length ? h("p", { className: "empty" }, t(drums ? "built_empty_kit" : "built_empty")) : drums
        ? playable(part("div", "pads", () => [zonesOf(), built?.chosen, language], () => padsOf(zonesOf(), built.chosen)), chooseKey) : keyMap()),
      h("div", { className: "strip" },
        !drums && part("section", "", () => [zonesOf(), built?.chosen, language], soundList),
        part("section", "", () => [chosenZone() && { ...chosenZone(), volume: 0, pan: 0 }, library?.items.length, hearing, language], soundPart),
        part("section", "", () => [built?.instrument.name, whole.keys.kit, zonesOf().length > 0, language], wholePart)))];
}

function chooseZone(index) {
  built.chosen = index;
  refresh();
  document.querySelector(".zone[aria-pressed=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
}
/** What was heard is what the page shows. */
function chooseKey(key) {
  const index = zonesOf().findIndex((zone) => zone.low <= key && key <= zone.high);
  if (index >= 0 && index !== built.chosen) { built.chosen = index; refresh(); }
}

const across = (key) => `${key / 1.28}%`;
/** All the keys, and the sounds above them. */
function keyMap() {
  const origins = () => zonesOf().map(({ pitch }) => Math.round(pitch / 100));
  const keys = part("div", "keyboard", () => [origins(), language], () => ALL_KEYS.map((key) => {
    // The white keys share the room below the black one between them.
    const black = BLACK.includes(key % 12), [before, after] = black ? [0, 0] : [-1, 1].map((step) => key + step in ALL_KEYS && BLACK.includes((key + step) % 12) ? 0.5 : 0);
    return h("div", { className: `${black ? "black" : "white"}${origins().includes(key) ? " origin" : ""}`, "data-key": key, style: `left: ${across(key - before)}; width: ${across(1 + before + after)}` }, key % 12 === 0 && h("span", {}, keyName(key)));
  }), { role: "application", "aria-label": t("keyboard") });
  const zones = part("div", "zones", () => [zonesOf(), built?.chosen, language], () => zonesOf().map(({ name, low, high, pitch }, index) => {
    const chosen = index === built.chosen;
    const edge = (side, key) => h("span", { className: `edge ${side}`, style: `left: ${across(key)}`, title: t("built_edge"), onpointerdown: (event) => edgePressed(event, side) });
    return [h("button", { type: "button", className: "zone", "aria-pressed": String(chosen), title: `${name} · ${keysBetween(low, high)}`, style: `left: ${across(low)}; width: calc(${across(high - low + 1)} - 1px)`, onclick: () => chooseZone(index) },
      h("b", {}, keyName(Math.round(pitch / 100))), h("bdi", {}, name)), chosen && [edge("low", low), edge("high", high + 1)]];
  }));
  const map = h("div", { className: "map-scroll" }, h("div", { className: "map" }, zones, playable(keys, chooseKey)));
  // A narrow window begins with the sounds, and not with the lowest key.
  requestAnimationFrame(() => { const [low, high] = reachOf(zonesOf()), middle = high - low > 90 ? 64 : (low + high) / 2; map.scrollLeft = map.scrollWidth * middle / 128 - map.clientWidth / 2; });
  return map;
}
const keysBetween = (low, high) => low === high ? keyName(low) : `${keyName(low)} – ${keyName(high)}`;

function edgePressed(event, side) {
  if (event.button) return;
  event.preventDefault();
  const { width } = event.target.closest(".map").getBoundingClientRect(), first = chosenZone()[side], kind = `${side}${event.timeStamp}`;
  held(event, (moved) => moveEdge(side, first + Math.round((moved.clientX - event.clientX) / width * 128), kind), () => {});
}

function soundList() {
  return zonesOf().length > 0 && [h("h3", {}, t("built_sounds")), h("ul", { className: "list" }, zonesOf().map(({ name, low, high, pitch }, index) => h("li", {}, h("button", { type: "button", "aria-pressed": String(index === built.chosen), onclick: () => chooseZone(index) },
    h("bdi", {}, name), h("span", { className: "muted" }, `${keyName(Math.round(pitch / 100))} · ${keysBetween(low, high)}`)))))];
}

/** The sound that was chosen: its keys, its pitch and its level. */
function soundPart() {
  const zone = chosenZone();
  if (!zone) return [];
  const { drums } = built.instrument, item = library?.items.find(({ id }) => id === zone.sound), root = Math.round(zone.pitch / 100), heard = hearing === zone.sound;
  const keyChoice = (label, key, set) => field(label, choice(label, ALL_KEYS.map((key) => [key, keyName(key)]), key, (value) => set(Number(value))));
  return [h("h3", {}, h("bdi", {}, zone.name)),
    library && !item && h("p", {}, h("span", { className: "lamp wait" }, t("built_missing"))),
    h("div", { className: "actions" }, item && [button(t(heard ? "sample_stop" : "library_listen"), () => hear(item), "small", { symbol: heard ? "stop" : "play" }), button(t("built_shape"), () => shapeSound(item), "small", { symbol: "studio" })],
      button(t("built_remove"), removeSound, "small", { symbol: "remove" })),
    drums ? h("div", { className: "columns" }, keyChoice(t("built_key"), zone.low, movePad), field(t("built_stroke"), choice(t("built_stroke"), [["", t("built_stroke_none")], ...STROKES.map(([words], index) => [index, t(words)])], zone.stroke ?? "", (value) => setStroke(value === "" ? null : Number(value))), t("built_stroke_help")))
      : [h("div", { className: "columns" }, keyChoice(t("sample_key"), root, (key) => setZone("pitch", { pitch: key * 100 + zone.pitch - root * 100 })),
        field(t("sample_cents"), h("input", { type: "number", className: "ltr", min: -50, max: 50, step: 1, value: zone.pitch - root * 100, onchange: (event) => setZone("pitch", { pitch: within(root * 100 + within(Math.round(Number(event.target.value)), -50, 50), 0, 12700) }) }))),
      h("div", { className: "columns" }, keyChoice(t("built_from"), zone.low, (key) => moveEdge("low", key)), keyChoice(t("built_to"), zone.high, (key) => moveEdge("high", key)))],
    knob(t("volume"), () => chosenZone()?.volume, (volume) => setZone("volume", { volume }), { min: -36, max: 18, step: 0.5, text: decibels, rest: 0 }),
    knob(t("pan"), () => chosenZone()?.pan, (pan) => setZone("pan", { pan }), { min: -1, max: 1, step: 0.05, text: side, rest: 0 })];
}

const lasts = (time) => time < 1000 ? `${Math.round(time)} ms` : `${(time / 1000).toFixed(1)} s`;
/** A slider for a time: small steps where it is short. */
function timeKnob(label, name, least, most, rest) {
  const time = (place) => Math.round(least + (most - least) * (place / 100) ** 3), place = (time) => Math.cbrt((time - least) / (most - least)) * 100;
  return knob(label, () => built && place(built.instrument[name]), (value) => changeBuilt(name, (instrument) => { instrument[name] = time(value); }), { min: 0, max: 100, step: "any", text: (value) => lasts(time(value)), rest: place(rest) });
}

function wholePart() {
  const { id, name, drums } = built.instrument;
  return [h("h3", {}, t(drums ? "built_whole_kit" : "built_whole")),
    field(t("instrument_name"), h("input", { value: name, maxLength: 60, required: true, dir: "auto", onchange: ({ target }) => { const text = target.value.trim(); if (text) changeBuilt("name", (instrument) => { instrument.name = text; }); else target.value = name; } })),
    drums ? [check(t("kit_in_band"), whole.keys.kit === id, (on) => setKeys({ kit: on ? id : null })), h("p", { className: "muted" }, t("kit_in_band_help"))]
      : [timeKnob(t("built_attack"), "attack", 0, 2000, 0), timeKnob(t("built_release"), "release", 5, 5000, 150)],
    h("div", { className: "actions" }, zonesOf().length > 0 && button(t("korg_file_open"), () => korgFile({ name: built.instrument.name, instrument: built.instrument }), "small", { symbol: "korg" }),
      button(t("instrument_remove"), () => removeInstrument(built.instrument), "small danger", { symbol: "remove" }))];
}

// Before the keys of the song, which mean something else.
addEventListener("keydown", (event) => {
  if (page !== "instrument" || !me || !built || !(event.ctrlKey || event.metaKey) || !["KeyZ", "KeyY"].includes(event.code) || document.querySelector("dialog") || event.target.closest?.("input:not([type=range], [type=checkbox]), select, textarea")) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  stepBuilt(event.shiftKey || event.code === "KeyY");
}, true);
