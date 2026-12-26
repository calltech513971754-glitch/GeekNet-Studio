"use strict";
// The keys: sounds, maqams with quarter tones, and a band that follows the chord.
// The sound itself is made by the engine. This page only says which keys are down.

// In the order of the engine.
const SOUNDS = ["oud", "kanun", "saz", "bouzouki", "violin", "ney", "clarinet", "accordion", "lead", "organ", "piano", "strings", "guitar", "bass"];
const CHORDS = [["major", ""], ["minor", "m"], ["seven", "7"], ["minor7", "m7"], ["sus", "sus4"], ["dim", "dim"], ["augmented", "aug"]];
/** Where players usually start it, its notes from there, and which of them are a quarter tone lower than on a piano. */
const SCALES = {
  piano: [0, [], []], rast: [0, [0, 2, 4, 5, 7, 9, 11], [4, 11]], bayati: [2, [0, 2, 3, 5, 7, 8, 10], [2]], sikah: [4, [0, 1, 3, 5, 7, 8, 10], [0, 7]], huzam: [4, [0, 1, 3, 4, 7, 8, 10], [0]],
  saba: [2, [0, 2, 3, 4, 7, 8, 10], [2]], hijaz: [2, [0, 1, 4, 5, 7, 8, 10], []], hijazkar: [0, [0, 1, 4, 5, 7, 8, 11], []], nahawand: [0, [0, 2, 3, 5, 7, 8, 10], []], kurd: [2, [0, 1, 3, 5, 7, 8, 10], []],
  nikriz: [0, [0, 2, 3, 6, 7, 9, 10], []], ajam: [0, [0, 2, 4, 5, 7, 9, 11], []], jiharkah: [5, [0, 2, 4, 5, 7, 9, 10], []],
};
const NOTES = { he: ["דו", "דו♯", "רה", "מי♭", "מי", "פה", "פה♯", "סול", "לה♭", "לה", "סי♭", "סי"], ar: ["دو", "دو♯", "ري", "مي♭", "مي", "فا", "فا♯", "صول", "لا♭", "لا", "سي♭", "سي"], en: ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"] };
const LETTERS = ["C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];
const BLACK = [1, 3, 6, 8, 10];
const PARTS = ["intro", "one", "two", "three", "four", "fill", "break", "ending"];
const ROWS = [["drum", ".DTkS"], ["riq", ".xo"], ["kick", ".xo"], ["clap", ".xo"], ["bass", ".158"], ["chord", ".Xx"]];
let lowest = 48;                     // the first key on the screen
let chordKind = 0;
let rhythmOpen = false;
let korgStyles = [];                 // the rhythms that come with the studio
const down = new Map();              // a finger or a letter → the key that it holds
let pedalDown = false;

const noteName = (key) => NOTES[language][(key % 12 + 12) % 12];
const styleName = (style) => style.name || t(`style_${style.id}`);
function setKeys(change) {
  whole.keys = { ...whole.keys, ...change };
  refresh();
  send("keys", "keys", { keys: whole.keys });
}
function tuningOf(scale, root) {
  const [, , low] = SCALES[scale], tuning = Array(12).fill(0);
  for (const step of low) tuning[(root + step) % 12] = -50;
  return tuning;
}

function keysPage() {
  if (!korgStyles.length) ask("korg").then((data) => { korgStyles = data.styles; refresh(); }).catch((error) => toast(error.message));
  if (is("musician")) readInstruments();
  const may = is("musician");
  return [pageHead(t("page_keys"), part("span", "", () => [Boolean(whole.card), now.loading], keysLamp)),
    h("div", { className: "keys-page" },
      part("div", "sounds", () => [whole.keys.sound, whole.keys.own, instruments], () => [
        SOUNDS.map((name, index) => h("button", { type: "button", "aria-pressed": String(!whole.keys.own && whole.keys.sound === index), disabled: !may, onclick: () => setKeys({ sound: index, own: null }) }, t(`sound_${name}`))),
        (instruments ?? []).map(({ id, name, drums }) => h("button", { type: "button", "aria-pressed": String(whole.keys.own === id), disabled: !may, onclick: () => setKeys({ own: id }) }, icon(drums ? "drum" : "library"), h("bdi", {}, name))),
        is("engineer") && ownChosen() && small("edit", t("instrument_edit", ownChosen().name), () => openInstrument(whole.keys.own), "quiet")], { role: "group", "aria-label": t("sounds") }),
      part("div", "columns", () => [whole.keys.scale, whole.keys.root, Boolean(ownKit()), language], () => [
        !ownKit() && [field(t("scale"), choice(t("scale"), Object.keys(SCALES).map((name) => [name, t(`scale_${name}`)]), whole.keys.scale, (scale) => setKeys({ scale, root: SCALES[scale][0], tuning: tuningOf(scale, SCALES[scale][0]) }), { disabled: !may })),
          field(t("scale_root"), choice(t("scale_root"), NOTES[language].map((name, index) => [index, name]), whole.keys.root, (root) => setKeys({ root: Number(root), tuning: tuningOf(whole.keys.scale, Number(root)) }), { disabled: !may }))],
        knob(t("keys_volume"), () => whole.keys.volume, (volume) => setKeys({ volume }), { min: -60, max: 6, step: 0.5, text: decibels, rest: 0, disabled: !may }),
        !ownKit() && knob(t("transpose"), () => whole.keys.transpose, (transpose) => setKeys({ transpose }), { min: -12, max: 12, step: 1, text: (value) => `${value > 0 ? "+" : value < 0 ? "−" : ""}${Math.abs(value)}`, rest: 0, disabled: !may })]),
      part("div", "part", () => [Boolean(ownKit()), language], () => ownKit() ? padsPart() : keysPart()),
      bandPart(), toSong(), rhythmPart())];
}
const keysLamp = () => h("span", { className: `lamp ${whole.card && !now.loading ? "good" : "wait"}` }, t(!whole.card ? "state_no_card" : now.loading ? "keys_loading" : "keys_ready"));
/** The instrument of one's own that the keys play, and the same when it is a drum kit. */
const ownChosen = () => instruments?.find((instrument) => instrument.id === whole.keys.own);
const ownKit = () => { const own = ownChosen(); return own?.drums ? own : null; };

function keysPart() {
  return [h("div", { className: "part" }, h("div", { className: "toolbar" }, h("h2", {}, t("keyboard")), small("up", t("octave_up"), () => { lowest = Math.min(84, lowest + 12); quiet(); refresh(); }, "small"), small("down", t("octave_down"), () => { lowest = Math.max(24, lowest - 12); quiet(); refresh(); }, "small"),
        pedal(), button(t("keys_quiet"), quiet, "small")),
    keyboard(), h("p", { className: "muted" }, t("keyboard_help"))), quarters()];
}
/** A drum kit has pads, and no maqam. */
function padsPart() {
  return [h("div", { className: "toolbar" }, h("h2", {}, t("pads")), button(t("keys_quiet"), quiet, "small")),
    playable(part("div", "pads", () => [ownKit()?.zones, language], () => padsOf(ownKit()?.zones ?? []))), h("p", { className: "muted" }, t("pads_help"))];
}
/** One for every sound, in the order of the keys. */
const padsOf = (zones, chosen = -1) => zones.map((zone, index) => h("button", { type: "button", className: `pad${index === chosen ? " chosen" : ""}${[...down.values()].includes(zone.low) ? " down" : ""}`, "data-key": zone.low, onclick: (event) => {
  if (event.detail) return; // a finger was heard already
  press("click", zone.low);
  setTimeout(() => release("click"), 200);
} }, h("b", {}, h("bdi", {}, zone.name)), h("span", { className: "muted" }, keyName(zone.low)), zone.stroke !== null && h("span", { className: "muted" }, t(STROKES[zone.stroke][0]))));

// ---------------------------------------------------------------- the keyboard

function press(from, key, strength = 0.8) {
  if (down.get(from) === key || !is("musician")) return;
  release(from);
  down.set(from, key);
  // While an instrument is made, its keys are heard as they are.
  touch({ play: page === "instrument" ? "try" : "on", key, strength });
  paintKeys();
}
function release(from) {
  const key = down.get(from);
  if (key === undefined) return;
  down.delete(from);
  if (![...down.values()].includes(key)) touch(page === "instrument" ? { play: "try", key, strength: 0 } : { play: "off", key });
  paintKeys();
}
function quiet() { letGo(); touch({ play: "quiet" }); }
/** As the studio does by itself when it hears nothing from the page: a tablet may have lost its network. */
function letGo() { down.clear(); pedalDown = false; paintKeys(); }
setInterval(() => { if (down.size || pedalDown) touch({ holds: true }); }, 1000);
const paintKeys = () => { const held = new Set(down.values()); document.querySelectorAll("[data-key]").forEach((element) => element.classList.toggle("down", held.has(Number(element.dataset.key)))); };

function pedal() {
  const box = check(t("pedal"), pedalDown, (on) => { pedalDown = on; touch({ play: "pedal", down: on }); });
  return follow(box, () => { box.firstChild.checked = pedalDown; });
}

function keyboard() {
  const count = () => innerWidth < 760 ? 13 : innerWidth < 1200 ? 25 : 37;
  const board = part("div", "keyboard", () => [lowest, whole.keys.scale, whole.keys.root, whole.keys.tuning, whole.keys.split, language, count()], () => {
    const [, steps] = SCALES[whole.keys.scale] ?? SCALES.piano, inScale = new Set(steps.map((step) => (whole.keys.root + step) % 12));
    const one = (key, kind) => {
      const pitch = key % 12, classes = [kind, inScale.has(pitch) && "in-scale", whole.keys.tuning[pitch] < 0 && "in-scale quarter", steps.length && pitch === whole.keys.root && "root", whole.keys.split !== null && key < whole.keys.split && "chord-key"];
      const element = h("div", { className: classes.filter(Boolean).join(" ") }, kind === "white" && h("span", {}, noteName(key)));
      element.dataset.key = key;
      return element;
    };
    const whites = [];
    for (let key = lowest; key < lowest + count(); key += 1) {
      if (BLACK.includes(key % 12)) whites.at(-1).append(one(key, "black")); else whites.push(one(key, "white"));
    }
    return whites;
  }, { role: "application", "aria-label": t("keyboard") });
  return playable(board);
}

/** Fingers and the mouse play what has a key on it, and go from one to the next. chosen: told which one was pressed. */
function playable(board, chosen) {
  const keyAt = (event) => { const element = document.elementFromPoint(event.clientX, event.clientY)?.closest?.("[data-key]"); return element && board.contains(element) ? element : null; };
  const play = (event) => {
    const element = keyAt(event);
    if (!element) return release(event.pointerId);
    const box = element.getBoundingClientRect();
    // Lower on the key is louder, as on the long end of a real one.
    press(event.pointerId, Number(element.dataset.key), 0.45 + 0.5 * Math.min(1, Math.max(0, (event.clientY - box.top) / box.height)));
  };
  board.addEventListener("pointerdown", (event) => {
    if (event.button) return;
    event.preventDefault();
    board.setPointerCapture(event.pointerId);
    play(event);
    if (chosen && down.has(event.pointerId)) chosen(down.get(event.pointerId));
  });
  board.addEventListener("pointermove", (event) => { if (down.has(event.pointerId)) play(event); });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) board.addEventListener(end, (event) => release(event.pointerId));
  return board;
}

const LETTER_KEYS = ["KeyA", "KeyW", "KeyS", "KeyE", "KeyD", "KeyF", "KeyT", "KeyG", "KeyY", "KeyH", "KeyU", "KeyJ", "KeyK", "KeyO", "KeyL", "KeyP", "Semicolon"];
addEventListener("keydown", (event) => {
  if (!["keys", "instrument"].includes(page) || !me || event.repeat || event.ctrlKey || event.metaKey || event.altKey || document.querySelector("dialog") || event.target.closest?.("input:not([type=range], [type=checkbox]), select, textarea")) return;
  const index = LETTER_KEYS.indexOf(event.code), kit = page === "keys" ? ownKit() : built?.instrument.drums ? built.instrument : null;
  if (index >= 0 && (!kit || kit.zones[index])) { event.preventDefault(); press(event.code, kit ? kit.zones[index].low : lowest + 12 + index); }
});
addEventListener("keyup", (event) => release(event.code));
addEventListener("blur", () => { if (down.size) quiet(); });
document.addEventListener("visibilitychange", () => { if (document.hidden && down.size) quiet(); });
addEventListener("resize", () => { if (page === "keys" && me) refresh(); });

function quarters() {
  return h("div", { className: "part" }, h("h3", {}, t("quarters")), part("div", "quarters", () => [whole.keys.tuning, language], () => whole.keys.tuning.map((cents, pitch) =>
    h("button", { type: "button", "aria-pressed": String(cents < 0), disabled: !is("musician"), title: t(cents < 0 ? "quarter_low" : "quarter_plain", noteName(pitch)),
      onclick: () => setKeys({ tuning: whole.keys.tuning.map((old, other) => other === pitch ? (old < 0 ? 0 : -50) : old) }) }, noteName(pitch))), { role: "group", "aria-label": t("quarters") }), h("p", { className: "muted" }, t("quarters_help")));
}

// ---------------------------------------------------------------- the band

const allStyles = () => [...korgStyles, ...(whole.styles ?? [])];
function bandPart() {
  const may = is("musician"), disabled = !may;
  const chord = h("div", { className: "chord-name", role: "status" }), beats = h("div", { className: "beats", "aria-hidden": "true" });
  let last = "";
  follow(chord, () => {
    const band = now.band, text = band?.chord ? `${LETTERS[band.chord[0]]}${CHORDS[band.chord[1]]?.[1] ?? ""}` : "—", key = `${text}${Math.floor(band?.beat ?? 0)}${band?.playing}`;
    if (key === last) return;
    last = key;
    chord.textContent = text;
    const count = whole.keys.style.beats;
    if (beats.childElementCount !== count) beats.replaceChildren(...Array.from({ length: count }, () => h("i")));
    [...beats.children].forEach((dot, index) => dot.classList.toggle("on", Boolean(band?.playing) && index === Math.floor(band.beat) % count));
  });
  return h("div", { className: "part" }, h("h2", {}, t("band")), h("div", { className: "card" }, h("div", { className: "band" },
    h("div", { className: "part" },
      part("div", "columns", () => [allStyles().map((style) => [style.id, style.name]), whole.keys.style.id], () => [field(t("style"), choice(t("style"), [...allStyles().map((style) => [style.id, styleName(style)]), ...(allStyles().some((style) => style.id === whole.keys.style.id) ? [] : [[whole.keys.style.id, styleName(whole.keys.style)]])], whole.keys.style.id,
        (id) => { const style = allStyles().find((other) => other.id === id); setKeys({ style, tempo: style.tempo }); }, { disabled }))]),
      knob(t("tempo"), () => whole.keys.tempo, (tempo) => setKeys({ tempo }), { min: 40, max: 240, step: 1, text: (value) => `${value} BPM`, disabled }),
      knob(t("band_volume"), () => whole.keys.band_volume, (band_volume) => setKeys({ band_volume }), { min: -60, max: 6, step: 0.5, text: decibels, rest: -3, disabled }),
      part("div", "", () => [whole.keys.kit, instruments], () => (instruments ?? []).some((own) => own.drums) && field(t("band_drums"), choice(t("band_drums"), [["", t("band_drums_studio")], ...instruments.filter((own) => own.drums).map((own) => [own.id, own.name])], whole.keys.kit ?? "", (kit) => setKeys({ kit: kit || null }), { disabled }))),
      part("div", "", () => [whole.keys.split, Boolean(ownKit())], () => !ownKit() && [check(t("left_hand"), whole.keys.split !== null, (on) => setKeys({ split: on ? 60 : null }), { disabled }), h("p", { className: "muted" }, t("left_hand_help", noteName(whole.keys.split ?? 60)))])),
    h("div", { className: "part" }, h("div", { className: "toolbar" },
      part("div", "toolbar", () => now.band?.playing, () => now.band?.playing ? button(t("band_stop"), () => touch({ play: "stop" }), "big main", { symbol: "stop", disabled }) : button(t("band_start"), () => touch({ play: "start", part: whole.keys.part }), "big main", { symbol: "play", disabled: disabled || !whole.card })),
      button(t("band_wait"), () => { touch({ play: "wait", on: true }); toast(t("band_waits")); }, "big", { disabled }), chord, beats),
      part("div", "parts", () => [now.band?.part, now.band?.playing, whole.keys.part], () => PARTS.map((name) => button(t(`part_${name}`), () => { if (["one", "two", "three", "four"].includes(name)) setKeys({ part: name }); touch({ play: now.band?.playing ? "part" : "start", part: name }); }, "",
        { "aria-pressed": String(now.band?.playing ? now.band.part === name : whole.keys.part === name), disabled: disabled || !whole.card })), { role: "group", "aria-label": t("parts") }),
      h("h3", {}, t("chords")), part("div", "part", () => [chordKind, language], () => [h("div", { className: "sounds" }, CHORDS.map(([name], index) => h("button", { type: "button", "aria-pressed": String(chordKind === index), onclick: () => { chordKind = index; refresh(); } }, t(`chord_${name}`)))),
        h("div", { className: "sounds", dir: "ltr" }, LETTERS.map((name, root) => button(ltr(`${name}${CHORDS[chordKind][1]}`), () => touch({ play: "chord", root, kind: chordKind }), "", { disabled })))])))));
}

/** The keys and the band are recorded like any other input. */
function toSong() {
  return part("div", "part", () => [Boolean(project()), project()?.tracks.map((track) => track.inputs[0]), project()?.tempo, project()?.beats, whole.keys.tempo, whole.keys.style.beats, whole.keys.with_song, recording], () => {
    if (!project()) return [h("h2", {}, t("keys_record")), h("p", {}, t("keys_no_song")), h("div", { className: "actions" }, button(t("projects_show"), () => show("projects")))];
    const has = (input) => project().tracks.some((track) => track.inputs[0] === input);
    const add = async (input, name) => {
      if (!await act("add_track", { name })) return;
      await load();
      const track = project().tracks.at(-1);
      if (await act("track", { track: track.id, name, inputs: [input, input + 1], armed: true, monitor: true })) toast(t("keys_track_added"));
    };
    const locked = { disabled: !engineer() }, { tempo, style: { beats } } = whole.keys;
    return [h("h2", {}, t("keys_record")), h("p", {}, t("keys_record_help")), h("div", { className: "toolbar" },
      button(t(has(100) ? "keys_track_there" : "keys_track"), () => add(100, t("input_keys")), "", { symbol: "plus", disabled: locked.disabled || has(100) }), button(t(has(102) ? "band_track_there" : "band_track"), () => add(102, t("input_band")), "", { symbol: "plus", disabled: locked.disabled || has(102) }),
      check(t("with_song"), whole.keys.with_song, (with_song) => setKeys({ with_song }), { disabled: !is("musician") })),
      h("p", { className: "muted" }, t("band_song_tempo", `${project().tempo} BPM`)),
      (project().tempo !== tempo || project().beats !== beats) && h("div", { className: "actions" }, button([t("song_as_rhythm"), " ", ltr(`${tempo} BPM · ${beats}/4`)], () => act("tempo", { tempo, beats }), "", locked))];
  });
}

// ---------------------------------------------------------------- rhythms of one's own

function rhythmPart() {
  const file = h("input", { type: "file", accept: ".mid,.midi", hidden: true, onchange: async () => {
    const [chosenFile] = file.files;
    file.value = "";
    if (chosenFile) readRhythm(chosenFile.name.replace(/\.midi?$/i, ""), await chosenFile.arrayBuffer());
  } });
  const element = h("details", { className: "part", open: rhythmOpen, ontoggle: () => { rhythmOpen = element.open; refresh(); } }, h("summary", {}, t("rhythm_edit")), part("div", "card", () => [rhythmOpen, whole.keys.style], () => {
    if (!rhythmOpen) return [];
    const style = whole.keys.style, count = style.beats * style.steps, own = style.id.startsWith("own-");
    const change = (more) => setKeys({ style: { ...style, ...(own ? {} : { id: "own-new", name: t("rhythm_new_name", styleName(style)) }), ...more } });
    const row = (label, letters, value, set) => h("tr", {}, h("th", { scope: "row" }, label), Array.from({ length: count }, (_, index) => {
      const letter = value[index] ?? ".";
      return h("td", { className: index % style.steps === 0 ? "beat" : "" }, h("button", { type: "button", className: letter === "." ? "" : "set", "aria-label": `${label} ${index + 1}: ${t(`stroke_${letter === "." ? "none" : letter}`)}`,
        onclick: () => set([...(value.padEnd(count, "."))].map((old, other) => other === index ? letters[(letters.indexOf(letter) + 1) % letters.length] : old).join("")) }, letter === "." ? "" : letter));
    }));
    const free = (rest) => rest.replaceAll(".", "") ? rest : "";
    return [h("p", { className: "muted" }, t("rhythm_help")),
      h("div", { className: "scroll-x" }, h("table", { className: "pattern" }, h("tbody", {}, ROWS.flatMap(([name, letters]) => [0, 1].map((busy) => row(`${t(`row_${name}`)} · ${t(busy ? "row_busy" : "row_calm")}`, letters, style[name][busy], (next) => change({ [name]: style[name].map((old, index) => index === busy ? free(next) : old) }))).concat(
        name === "drum" ? [row(t("row_fill"), ".DTkS", style.fill, (next) => change({ fill: free(next) }))] : []))))),
      h("div", { className: "columns" },
        field(t("rhythm_size"), choice(t("rhythm_size"), [[2, 4], [3, 4], [4, 4], [5, 4], [6, 4], [7, 4], [8, 4], [9, 2], [10, 2], [4, 3]].map(([beats, steps]) => [`${beats}.${steps}`, `${beats} × ${steps}`]).concat([[`${style.beats}.${style.steps}`, `${style.beats} × ${style.steps}`]]).filter(([key], index, all) => all.findIndex(([other]) => other === key) === index), `${style.beats}.${style.steps}`, (value) => {
          const [beats, steps] = value.split(".").map(Number), cut = (text) => free(text.repeat(Math.ceil(beats * steps / Math.max(1, text.length))).slice(0, beats * steps));
          change({ beats, steps, fill: cut(style.fill), ...Object.fromEntries(ROWS.map(([name]) => [name, style[name].map(cut)])) });
        })),
        field(t("rhythm_comp"), choice(t("rhythm_comp"), SOUNDS.map((name, index) => [index, t(`sound_${name}`)]), style.comp, (comp) => change({ comp: Number(comp) }))),
        check(t("rhythm_pad"), style.pad, (pad) => change({ pad })), check(t("rhythm_broken"), style.broken, (broken) => change({ broken }))),
      h("div", { className: "actions" },
        button(t("rhythm_keep"), () => {
          const box = dialog(t("rhythm_keep"), form(field(t("rhythm_name"), h("input", { name: "name", required: true, maxLength: 60, value: styleName(style) })), t("save"), async (data) => {
            const kept = { ...style, name: data.get("name"), tempo: whole.keys.tempo };
            const { id } = await ask("do", { do: "keep_style", style: kept });
            box.close();
            setKeys({ style: { ...kept, id } });
            toast(t("rhythm_kept"));
          }));
        }, "main", { symbol: "save" }),
        button(t("rhythm_korg"), () => saveRhythm({ ...style, tempo: whole.keys.tempo }), "", { symbol: "download" }), button(t("rhythm_open"), () => file.click(), "", { symbol: "upload" }),
        button(t("score_edit"), () => openScore(styleName(style), { do: "notes", style: { ...style, tempo: whole.keys.tempo } }), "", { symbol: "music" }),
        own && whole.styles.some((other) => other.id === style.id) && button(t("rhythm_remove"), () => confirmed(t("rhythm_remove_question", styleName(style)), t("rhythm_remove_help"), t("rhythm_remove"), async () => { await act("remove_style", { id: style.id }); if (korgStyles[0]) setKeys({ style: korgStyles[0], tempo: korgStyles[0].tempo }); }), "danger"))];
  }), file);
  return element;
}

/** Turns a MIDI file into the rhythm that the band plays. */
async function readRhythm(name, data) {
  try {
    const style = await ask("rhythm", { do: "read", name: name.slice(0, 60), data: [...new Uint8Array(data)] });
    setKeys({ style, tempo: style.tempo });
    toast(t("rhythm_read"));
    return true;
  } catch (error) { toast(error.message); return false; }
}

/** A file for "Import SMF" on the instrument, with a name in the letters that a KORG can show. apart: every part of the
    rhythm as a file of its own. */
async function saveRhythm(style, apart = false) {
  try {
    const { name } = await korgDo("name", { name: style.name || WORDS[`style_${style.id}`][2] });
    await keepFile("rhythm", `${name}.${apart ? "zip" : "mid"}`, { do: "write", style, parts: apart ? name : null });
  } catch (error) { toast(error.message); }
}
