"use strict";
// One sound of the library, made ready for keys and drums: where it begins and ends, the part that goes round while a key
// is held, its level and its pitch. This page draws it and says what to make. The studio makes it, as a new sound.

let shaped = null;           // the sound that is open: {item, name, sound, shape, back, ahead, last, view, grip, into}
let sounding = null;         // what is heard now: {context, loud, made, as, shape, began}
let soundAgain;              // it begins again a moment after the last change

const STRIDE = 64;           // so many frames share a lowest and a highest point, for the picture of a long sound
const LEAST = 16;            // frames between two handles
const SEAM = 0.012;          // seconds on both sides of the place where the sound goes back

/** A WAV file as the studio sends it: the samples, and what it says about its pitch and its round. */
function readWav(buffer) {
  const data = new DataView(buffer), bytes = new Uint8Array(buffer), word = (at) => data.getUint32(at, true);
  const channels = data.getUint16(22, true), rate = word(24), frames = word(40) / 3 / channels;
  const sides = Array.from({ length: channels }, (_, side) => {
    const samples = new Float32Array(frames);
    for (let index = 0, at = 44 + side * 3; index < frames; index += 1, at += channels * 3) samples[index] = ((bytes[at] << 8 | bytes[at + 1] << 16 | bytes[at + 2] << 24) >> 8) / 8388608;
    return samples;
  });
  const [low, high] = [0, 1].map(() => new Float32Array(Math.ceil(frames / STRIDE)));
  for (const side of sides) for (let index = 0; index < frames; index += 1) {
    const block = index >> 6, sample = side[index];
    if (sample < low[block]) low[block] = sample; else if (sample > high[block]) high[block] = sample;
  }
  const more = 52 + word(40) + word(40) % 2, marks = more + 36 <= buffer.byteLength;
  return { rate, frames, sides, low, high, pitch: marks && !word(more + 4) ? word(more + 12) * 100 + Math.round(word(more + 16) / 42949672.96) : null, around: marks && word(more + 28) ? [word(more + 44), word(more + 48) + 1] : null };
}

async function askSound(path, body) {
  const response = await fetch(`/api/${path}`, body && { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }).catch(() => { throw new Error(t("connection_lost")); });
  if (response.ok) return readWav(await response.arrayBuffer());
  if (response.status === 401) signIn(t("error_signed_out"));
  throw new Error(problem((await response.json().catch(() => ({}))).error ?? "internal"));
}

/** "Oud" is followed by "Oud 2" and "Oud 3". In "Sol 3" the number is the note, unless there is a "Sol" as well. */
function nextName(name) {
  const taken = (name) => library?.items.some((item) => item.about.name === name), [, before, number] = /^(.*\S) (\d+)$/.exec(name) ?? [];
  const [stem, last] = taken(before) ? [before, Number(number)] : [name, 1];
  for (let next = last + 1; ; next += 1) { const found = `${stem} ${next}`.slice(-100); if (!taken(found)) return found; }
}

/** Opens a sound, or goes on with the one that was open. into: gets what is made of it, when an instrument asked. */
async function openSample(item, into = null) {
  const mine = shaped = shaped?.item.id === item.id && shaped.sound ? shaped : { item, name: nextName(item.about.name), sound: null, shape: null, back: [], ahead: [], last: null, view: null, grip: "start" };
  mine.into = into;
  show("sample");
  if (mine.sound) return;
  try {
    const sound = await askSound(`sample/${item.id}`), { pitch, around } = sound;
    // A round that the file brought with it is smooth already.
    Object.assign(mine, { sound, shape: { start: 0, end: sound.frames, around, cross: around ? 0 : 20, fade_in: 0, fade_out: 0, gain: 0, cents: 0, pitch } });
  } catch (error) {
    if (shaped !== mine) return;
    shaped = null;
    toast(error.message);
    if (page === "sample") show("library");
    return;
  }
  showSample();
  if (mine.shape.pitch === null && mine.sound.frames < 20 * mine.sound.rate && !["backing", "drums"].includes(item.about.kind)) findPitch(true);
}

// ---------------------------------------------------------------- changes, and taking them back

function setShape(change, kind = Object.keys(change).join()) {
  remember(shaped, shaped.shape, kind);
  shaped.shape = { ...shaped.shape, ...change };
  showSample(true);
}
function stepShape(again) {
  const shape = stepped(shaped, shaped.shape, again);
  if (!shape) return;
  shaped.shape = shape;
  showSample(true);
}
function showSample(changed = false) {
  refresh();
  drawSample();
  if (!changed || sounding?.as !== "made") return;
  clearTimeout(soundAgain);
  soundAgain = setTimeout(() => { if (sounding?.as === "made") hearSample("made"); }, 250);
}

/** Where a handle may be. What is after the round is never heard, so the end goes along with it. */
function moveGrip(name, frame, kind = name) {
  const { sound, shape } = shaped, { start, end, around } = shape, between = (low, high) => Math.round(Math.max(low, Math.min(high, frame)));
  if (name === "start") return setShape({ start: between(0, (around ? around[0] : end - LEAST)) }, kind);
  if (name === "end") return setShape({ end: between((around ? around[1] : start + LEAST), sound.frames) }, kind);
  const place = name === "from" ? [between(start, around[1] - LEAST), around[1]] : [around[0], between(around[0] + LEAST, sound.frames)];
  setShape({ around: place, end: Math.max(end, place[1]) }, kind);
}

// ---------------------------------------------------------------- what is known about it

/** The highest point between two frames, from 0 to 1. */
function loudest(from, to) {
  const { sides, low, high } = shaped.sound, [first, last] = [Math.ceil(from / STRIDE), Math.floor(to / STRIDE)];
  let most = 0;
  for (let block = first; block < last; block += 1) most = Math.max(most, high[block], -low[block]);
  for (const side of sides) for (const [begin, stop] of first < last ? [[from, first * STRIDE], [last * STRIDE, to]] : [[from, to]]) for (let index = begin; index < stop; index += 1) most = Math.max(most, Math.abs(side[index]));
  return most;
}
const heardEnd = () => shaped.shape.around?.[1] ?? shaped.shape.end;
const inDecibels = (most) => most > 0 ? 20 * Math.log10(most) : -99;

/** How alike the wave is around both ends of the round: 1 is without any difference. What is after the end can be missing. */
function matchAt([from, to]) {
  const { sides, rate, frames } = shaped.sound, near = Math.round(rate * 0.02), before = Math.min(near, from, to - from), after = Math.min(near, frames - to);
  let [both, power] = [0, 0];
  for (const side of sides) for (let index = -before; index < after; index += 1) {
    const [one, two] = [side[from + index], side[to + index]];
    both += one * two;
    power += one * one + two * two;
  }
  return power > 0 ? Math.max(0, 2 * both / power) : 0;
}

/** From where to where it is louder than nearly nothing. */
function cutSilence() {
  const { sides, rate, frames } = shaped.sound, least = Math.max(loudest(0, frames) * 0.003, 0.0001), loud = (index) => sides.some((side) => Math.abs(side[index]) > least);
  let [first, last] = [0, frames - 1];
  while (first < last && !loud(first)) first += 1;
  while (last > first && !loud(last)) last -= 1;
  if (last - first < LEAST) return toast(t("sample_silent"));
  const { around } = shaped.shape, start = Math.max(0, first - Math.round(rate * 0.002)), end = Math.min(frames, last + Math.round(rate * 0.02));
  setShape(around ? { start: Math.min(start, around[0]) } : { start, end }, "silence");
}

async function askShape(what, quiet) {
  const mine = shaped;
  mine.busy = what;
  refresh();
  try {
    const found = await ask(`sample/${mine.item.id}`, { do: what, shape: mine.shape });
    return shaped === mine ? found : null;
  } catch (error) { if (!quiet) toast(error.message); return null; } finally { mine.busy = null; refresh(); }
}
async function findPitch(quiet = false) {
  const found = await askShape("pitch", quiet);
  if (found?.pitch) { if (!quiet || shaped.shape.pitch === null) setShape({ pitch: found.pitch }, "pitch"); } else if (found && !quiet) toast(t("sample_no_pitch"));
}
/** Near the handles, or anywhere when there is no round yet. */
async function findRound() {
  const found = await askShape("round");
  if (found) setShape({ around: found.around, cross: Math.max(shaped.shape.cross, 20) }, "round");
}
function setRound(on) {
  if (!on) return setShape({ around: null });
  if (shaped.round) return setShape({ around: shaped.round });
  findRound();
}

/** Middle C is C 4. The sign of the lowest octave stays before its number in every language. */
const keyName = (key) => `${noteName(key)} ${key < 12 ? "\u200e−1" : Math.floor(key / 12) - 1}`;
/** The pitch as people say it: the nearest key, and how far from it. */
function pitchWords(pitch) {
  const key = Math.round(pitch / 100), off = pitch - key * 100;
  return `${keyName(key)}${off ? `, ${cents(off)}` : ""}`;
}

async function keepSample() {
  const { item, shape, name } = shaped, mine = shaped;
  if (!name.trim()) return toast(t("sample_nameless"));
  mine.busy = "keep";
  refresh();
  try {
    const made = await ask(`sample/${item.id}`, { do: "keep", shape, name });
    toast(t("sample_kept", made.about.name));
    mine.name = nextName(name);
    if (mine.into && shaped === mine) mine.into(made);
  } catch (error) { toast(error.message); }
  mine.busy = null;
  refresh();
}

// ---------------------------------------------------------------- listening

/** Where the device that shows this page lets sounds out. To be asked for in the moment of the press: Safari lets a sound
    begin then, and no more when the studio has taken long to answer. */
function deviceSound(rate, context) {
  if (!context) try { context = new AudioContext({ sampleRate: rate }); } catch { context = new AudioContext(); }
  // An iPhone or an iPad that is switched to silent plays what somebody asked to hear.
  if (navigator.audioSession) navigator.audioSession.type = "playback";
  context.resume().catch(() => { /* it was closed meanwhile */ });
  return context;
}

function hushSample() {
  clearTimeout(soundAgain);
  if (!sounding) return;
  const { context, loud } = sounding;
  sounding = null;
  if (loud) loud.gain.setTargetAtTime(0, context.currentTime, 0.02);
  setTimeout(() => context.close(), 150);
}
async function hearSample(as) {
  hush();
  hushSample();
  const { item, sound, shape } = shaped;
  // At the rate of the sound itself, so that its round stays exact.
  const context = deviceSound(sound.rate), mine = sounding = { context, as, shape };
  refresh();
  try {
    const made = as === "made" ? await askSound(`sample/${item.id}`, { do: "hear", shape }) : { ...sound, around: null };
    if (sounding !== mine) return;
    const buffer = context.createBuffer(made.sides.length, made.frames, made.rate), source = context.createBufferSource(), loud = context.createGain();
    made.sides.forEach((side, index) => buffer.copyToChannel(side, index));
    source.buffer = buffer;
    if (made.around) Object.assign(source, { loop: true, loopStart: made.around[0] / made.rate, loopEnd: made.around[1] / made.rate });
    source.onended = () => { if (sounding === mine) { hushSample(); refresh(); } };
    source.connect(loud).connect(context.destination);
    source.start();
    Object.assign(mine, { made, loud, began: context.currentTime });
    followSample();
  } catch (error) {
    if (sounding !== mine) return;
    hushSample();
    toast(error.message);
  }
  refresh();
}
const toggleSample = (as = "made") => { if (sounding?.as === as) { hushSample(); refresh(); } else hearSample(as); };

function followSample() {
  const { line, canvas } = samplePage;
  if (!line) return;
  line.hidden = !sounding?.made || page !== "sample";
  if (line.hidden) return;
  const { context, made: { rate, around }, began, as, shape } = sounding;
  let frame = Math.max(0, context.currentTime - began - (context.outputLatency || 0)) * rate;
  if (around && frame >= around[1]) frame = around[0] + (frame - around[0]) % (around[1] - around[0]);
  const x = acrossSample(as === "made" ? shape.start + frame * 2 ** (shape.cents / 1200) : frame);
  line.hidden = x < 0 || x > canvas.clientWidth;
  line.style.left = `${x}px`;
  requestAnimationFrame(followSample);
}

// ---------------------------------------------------------------- the page

function samplePage() {
  if (!shaped) return libraryPage();
  const canvas = h("canvas", { tabIndex: 0, role: "application", "aria-label": t("sample_picture"), title: t("sample_picture"), onpointerdown: samplePressed, onpointermove: (event) => { if (!event.buttons) canvas.style.cursor = gripUnder(event) ? "ew-resize" : ""; }, onwheel: sampleWheel, onkeydown: sampleKey });
  const line = h("div", { className: "playhead", hidden: true }), seam = h("canvas", { role: "img", "aria-label": t("sample_seam") });
  Object.assign(samplePage, { canvas, line, seam });
  for (const picture of [canvas, seam]) new ResizeObserver(drawSample).observe(picture);
  const ready = () => Boolean(shaped?.sound), off = () => !ready() || Boolean(shaped.busy);
  const listen = (as, words) => button(t(sounding?.as === as ? "sample_stop" : words), () => toggleSample(as), "", { symbol: sounding?.as === as ? "stop" : "play", disabled: !ready() });
  const zoom = (symbol, words, action) => small(symbol, t(words), action, "small", { disabled: !ready() });
  return [pageHead(h("bdi", {}, shaped.item.about.name), shaped.into ? button(t("sample_back_built"), () => show("instrument"), "", { symbol: "keys" }) : button(t("sample_back"), () => show("library"), "", { symbol: "library" }),
    part("span", "", () => [off(), shaped?.busy === "keep"], () => button(t(shaped.busy === "keep" ? "sample_keeping" : "sample_save"), keepSample, "main", { disabled: off() }))),
    h("div", { className: "sample" },
      part("div", "toolbar", () => [ready(), sounding?.as, shaped?.back.length > 0, shaped?.ahead.length > 0], () => [listen("made", "sample_listen"), listen("came", "sample_listen_came"), h("span", { className: "space" }), h("div", { className: "toolbar" },
        stepButtons(shaped, stepShape), zoom("zoomout", "zoom_out", () => zoomSample(1 / 2)), zoom("zoomin", "zoom_in", () => zoomSample(2)), button(t("sample_whole"), () => { shaped.view = null; drawSample(); }, "small", { disabled: !ready() }))]),
      h("div", { className: "wave" }, canvas, line, part("p", "muted", ready, () => ready() ? [] : t("loading"))),
      h("div", { className: "strip" },
        part("section", "", () => [ready(), shaped?.shape && [shaped.shape.start, shaped.shape.end, shaped.shape.fade_in, shaped.shape.fade_out, shaped.shape.around]], sampleEdges),
        h("section", {}, part("div", "part", () => [off(), shaped?.shape && [shaped.shape.around, shaped.shape.start]], sampleRound), part("div", "", () => Boolean(shaped?.shape?.around), () => shaped?.shape?.around && h("div", { className: "seam" }, seam))),
        part("section", "", ready, sampleLevel),
        part("section", "", () => [off(), language], samplePitch),
        part("section", "", () => [off(), shaped?.name], sampleKeeping)))];
}

const setTime = (label, frames, set, disabled = false) => field(label, h("input", { type: "number", className: "ltr", min: 0, step: "any", value: (frames / shaped.sound.rate).toFixed(4), disabled,
  onchange: (event) => { const seconds = Number(event.target.value); if (event.target.value && Number.isFinite(seconds)) set(seconds * shaped.sound.rate); else refresh(); } }));

function sampleEdges() {
  const title = h("h3", {}, t("sample_edges"));
  if (!shaped.sound) return title;
  const { start, end, fade_in, fade_out, around } = shaped.shape, { rate } = shaped.sound;
  const fade = (label, name, more) => setTime(label, shaped.shape[name] / 1000 * rate, (frames) => setShape({ [name]: Math.max(0, Math.min(120000, frames / rate * 1000)) }), more);
  return [title, h("div", { className: "columns" }, setTime(t("sample_start"), start, (frames) => moveGrip("start", frames)), setTime(t("sample_end"), around ? around[1] : end, (frames) => moveGrip("end", frames), Boolean(around)),
    fade(t("sample_fade_in"), "fade_in"), fade(t("sample_fade_out"), "fade_out", Boolean(around))),
  h("div", { className: "actions" }, button(t("sample_silence"), cutSilence, "small", { symbol: "split" })), around && h("p", { className: "muted" }, t("sample_end_round"))];
}

function sampleRound() {
  const title = h("h3", {}, t("sample_round"));
  if (!shaped.sound) return title;
  const { around, start } = shaped.shape, disabled = Boolean(shaped.busy);
  if (around) shaped.round = around;
  return [title, check(t("sample_round_on"), Boolean(around), setRound, { disabled }), around && [
    h("div", { className: "columns" }, setTime(t("sample_from"), around[0], (frames) => moveGrip("from", frames)), setTime(t("sample_to"), around[1], (frames) => moveGrip("to", frames))),
    h("div", { title: t("sample_cross_help") }, knob(t("sample_cross"), () => shaped?.shape?.cross, (cross) => setShape({ cross }), { min: 0, max: 500, step: 1, text: (value) => `${Math.round(value)} ms`, rest: 20 })),
    h("div", { className: "actions" }, button(t(shaped.busy === "round" ? "sample_searching" : "sample_round_find"), findRound, "small", { symbol: "loop", disabled }), h("span", { className: "muted" }, t("sample_match", `${Math.round(matchAt(around) * 100)}%`)))],
  !around && h("p", { className: "muted" }, t("sample_round_help")), around && around[0] === start && h("p", { className: "muted" }, t("sample_cross_none"))];
}

// A slider stands outside the parts that its own value draws anew. Otherwise it is lost under the hand that moves it.
function sampleLevel() {
  const title = h("h3", {}, t("sample_level"));
  if (!shaped.sound) return title;
  return [title, knob(t("sample_gain"), () => shaped?.shape?.gain, (value) => setShape({ gain: value }), { min: -40, max: 40, step: 0.5, text: decibels, rest: 0 }),
    part("div", "actions", () => shaped?.shape && [shaped.shape.start, heardEnd(), shaped.shape.gain], () => {
      const { start, gain } = shaped.shape, most = inDecibels(loudest(start, heardEnd()));
      return [button(t("sample_normalize", "−1 dB"), () => setShape({ gain: Math.max(-60, Math.min(60, -1 - most)) }, "normalize"), "small", { symbol: "up", disabled: most < -80 }),
        most + gain > 0.05 ? h("span", { className: "lamp wait" }, t("sample_too_loud")) : h("span", { className: "muted" }, t("sample_peak", decibels(most + gain, -90)))];
    })];
}

function samplePitch() {
  const title = h("h3", {}, t("sample_pitch"));
  if (!shaped.sound) return title;
  const disabled = Boolean(shaped.busy), pitches = () => shaped?.shape && [shaped.shape.pitch, shaped.shape.cents], signed = (value) => `${value > 0 ? "+" : value < 0 ? "−" : ""}${Math.abs(value)}`;
  const steps = () => Math.round(shaped.shape.cents / 100), fine = () => shaped.shape.cents - steps() * 100, by = (cents) => ({ cents: Math.max(-2400, Math.min(2400, cents)) });
  return [title, part("div", "columns", () => shaped?.shape?.pitch, () => {
    const { pitch } = shaped.shape, key = pitch === null ? null : Math.round(pitch / 100);
    return [field(t("sample_key"), choice(t("sample_key"), [["", t("sample_key_none")], ...Array.from({ length: 128 }, (_, number) => [number, keyName(number)])], key ?? "", (value) => setShape({ pitch: value === "" ? null : Number(value) * 100 + (pitch === null ? 0 : pitch - key * 100) }), { disabled })),
      field(t("sample_cents"), h("input", { type: "number", className: "ltr", min: -50, max: 50, step: 1, value: pitch === null ? "" : pitch - key * 100, disabled: disabled || pitch === null, onchange: (event) => setShape({ pitch: key * 100 + Math.max(-50, Math.min(50, Math.round(Number(event.target.value)))) }) }))];
  }), part("div", "actions", pitches, () => {
    const { pitch, cents } = shaped.shape, key = Math.round((pitch + cents) / 100), left = pitch === null ? 0 : pitch + cents - key * 100;
    return [button(t(shaped.busy === "pitch" ? "sample_searching" : "sample_pitch_find"), () => findPitch(), "small", { symbol: "listen", disabled }),
      left !== 0 && button(t("sample_tune", keyName(key)), () => setShape({ cents: cents - left }, "exact"), "small", { symbol: "snap", disabled })];
  }), knob(t("sample_steps"), () => shaped?.shape && steps(), (value) => setShape(by(value * 100 + fine()), "steps"), { min: -24, max: 24, step: 1, text: signed, rest: 0, disabled }),
  knob(t("sample_fine"), () => shaped?.shape && fine(), (value) => setShape(by(steps() * 100 + value), "fine"), { min: -49, max: 50, step: 1, text: signed, rest: 0, disabled }),
  part("p", "muted", pitches, () => { const { pitch, cents } = shaped.shape; return [cents && pitch !== null ? t("sample_becomes", pitchWords(pitch + cents)) : t("sample_pitch_help")]; })];
}

function sampleKeeping() {
  const title = h("h3", {}, t("sample_keep"));
  if (!shaped.sound) return title;
  return [title, h("form", { className: "part", onsubmit: (event) => { event.preventDefault(); keepSample(); } }, field(t("sample_name"), h("input", { value: shaped.name, maxLength: 100, required: true, dir: "auto", oninput: (event) => { shaped.name = event.target.value; } })),
    h("div", { className: "actions again" }, h("button", { type: "submit", disabled: Boolean(shaped.busy) }, t("sample_save")))), h("p", { className: "muted" }, t("sample_safe")),
    h("div", { className: "actions" }, button(t("korg_file_open"), sampleForKorg, "small", { symbol: "korg", disabled: Boolean(shaped.busy) }))];
}

/** As it sounds now, as a file for a KORG. It does not have to be kept in the library for that. */
function sampleForKorg() {
  const { item, shape, name } = shaped;
  korgFile({ name: name.trim() || item.about.name, sound: { id: item.id, shape, frames: Math.round((heardEnd() - shape.start) / 2 ** (shape.cents / 1200)) } });
}

// ---------------------------------------------------------------- the picture

/** The frame at the left edge, and how many pixels a frame has. */
function sampleView() {
  const { sound, view } = shaped, width = samplePage.canvas.clientWidth || 1, least = width / sound.frames;
  if (!view || view.scale <= least) return { from: 0, scale: least };
  return { from: Math.max(0, Math.min(sound.frames - width / view.scale, view.from)), scale: view.scale };
}
const acrossSample = (frame, view = sampleView()) => (frame - view.from) * view.scale;

function zoomSample(factor, x = samplePage.canvas.clientWidth / 2) {
  const { from, scale } = sampleView(), next = Math.min(24, scale * factor);
  shaped.view = { scale: next, from: from + x / scale - x / next };
  shaped.view = sampleView();
  drawSample();
}
function sampleWheel(event) {
  if (!shaped?.sound) return;
  event.preventDefault();
  const { from, scale } = sampleView(), side = event.shiftKey ? event.deltaY || event.deltaX : event.deltaX;
  if (Math.abs(side) > Math.abs(event.deltaY) || event.shiftKey) { shaped.view = { from: from + side / scale, scale }; shaped.view = sampleView(); drawSample(); } else zoomSample(Math.exp(-event.deltaY / 300), event.offsetX);
}

function drawSample() {
  const { canvas, seam } = samplePage;
  if (!canvas?.isConnected || !shaped?.sound || page !== "sample") return;
  const { context, width, height } = fit(canvas);
  if (!width) return;
  const { sound: { sides, low, high, rate, frames }, shape: { start, around, gain, fade_in, fade_out }, grip } = shaped, end = heardEnd(), view = sampleView();
  const letters = 12 * (Number(localStorage.getItem("size")) || 1), top = letters + 8, middle = (top + height) / 2, tall = (height - top) / 2 - 2, loud = 10 ** (gain / 20);
  const x = (frame) => acrossSample(frame, view);
  // The time above.
  const step = [1, 2, 5].flatMap((part) => [-4, -3, -2, -1, 0, 1].map((power) => part * 10 ** power)).sort((one, two) => one - two).find((seconds) => seconds * rate * view.scale > letters * 5.5) ?? 50;
  context.font = `${letters}px Heebo, sans-serif`;
  context.textAlign = "left";
  for (let index = Math.ceil(view.from / rate / step); x(index * step * rate) < width; index += 1) {
    const place = Math.round(x(index * step * rate));
    context.fillStyle = ink("hairline");
    context.fillRect(place, 0, 1, height);
    context.fillStyle = ink("muted");
    context.fillText(Number((index * step).toFixed(4)), place + 4, letters);
  }
  if (around) {
    context.fillStyle = ink("line");
    context.globalAlpha = 0.14;
    context.fillRect(x(around[0]), top, x(around[1]) - x(around[0]), height - top);
    context.globalAlpha = 1;
  }
  // The sound as it will be: with its level and its fades. What is cut away is pale, and what is too loud is red.
  const [rise, fall] = [fade_in, around ? 0 : fade_out].map((fade) => fade / 1000 * rate), bend = (part) => Math.sin(Math.PI / 2 * Math.max(0, Math.min(1, part))) ** 2;
  const level = (frame) => frame < start || frame >= end ? 1 : loud * (rise ? bend((frame - start) / rise) : 1) * (fall ? bend((end - frame) / fall) : 1);
  const y = (value) => middle - Math.max(-1, Math.min(1, value)) * tall, inside = (frame) => frame >= start && frame < end;
  const paint = (heard) => { context.fillStyle = context.strokeStyle = ink(heard ? "line" : "muted"); context.globalAlpha = heard ? 1 : 0.45; };
  if (view.scale < 0.5) {
    for (let column = 0; column < width; column += 1) {
      const [first, last] = [Math.floor(view.from + column / view.scale), Math.min(frames, Math.ceil(view.from + (column + 1) / view.scale))];
      let [least, most] = [0, 0];
      if (last - first > STRIDE * 2) for (let block = first >> 6; block < Math.min(low.length, (last >> 6) + 1); block += 1) { least = Math.min(least, low[block]); most = Math.max(most, high[block]); }
      else for (const side of sides) for (let index = first; index < last; index += 1) { if (side[index] < least) least = side[index]; if (side[index] > most) most = side[index]; }
      const center = (first + last) / 2, by = level(center), above = y(most * by);
      paint(inside(center));
      if (inside(center) && Math.max(most, -least) * by > 1) context.fillStyle = ink("program");
      context.fillRect(column, above, 1, Math.max(1, y(least * by) - above));
    }
  } else sides.forEach((side, index) => {
    const [first, last] = [Math.max(0, Math.floor(view.from)), Math.min(frames, Math.ceil(view.from + width / view.scale) + 1)];
    for (const [from, to] of [[first, start], [Math.max(first, start - 1), end], [end - 1, last]]) {
      paint(from !== first || first >= start);
      if (index) context.globalAlpha *= 0.55;
      context.beginPath();
      for (let frame = Math.max(first, from); frame < Math.min(last, to); frame += 1) context.lineTo(x(frame), y(side[frame] * level(frame)));
      context.stroke();
      if (view.scale > 6) for (let frame = Math.max(first, from); frame < Math.min(last, to); frame += 1) context.fillRect(x(frame) - 1.5, y(side[frame] * level(frame)) - 1.5, 3, 3);
    }
  });
  context.globalAlpha = 1;
  context.fillStyle = ink("hairline");
  context.fillRect(0, middle, width, 1);
  // The handles: the edges above, the round below.
  const flag = (name, frame, side, color, below) => {
    const place = Math.round(x(frame)), size = 15;
    context.fillStyle = ink(color);
    context.fillRect(place - 1, top, 2, height - top);
    context.beginPath();
    const [from, to] = below ? [height, height - size] : [top, top + size];
    context.moveTo(place - side, from);
    context.lineTo(place + side * size, from);
    context.lineTo(place - side, to);
    context.fill();
    if (grip === name && document.activeElement === canvas) { context.strokeStyle = ink("ink"); context.lineWidth = 1; context.strokeRect(place - 3.5, top + 0.5, 7, height - top - 1); }
  };
  flag("start", start, 1, "ink");
  if (around) { flag("from", around[0], 1, "line", true); flag("to", around[1], -1, "line", true); } else flag("end", end, -1, "ink");
  if (seam.isConnected) drawSeam(seam);
}

/** The last moments before the sound goes back and the first ones after it, as they will be heard. */
function drawSeam(canvas) {
  const { context, width, height } = fit(canvas), { sound: { sides: [side], rate, frames }, shape: { start, around: [from, to], cross: slow } } = shaped;
  const half = Math.min(Math.round(rate * SEAM), to - from), cross = Math.min(Math.round(slow / 1000 * rate), from - start, to - from), before = to - half, y = (value) => height / 2 - value * height * 0.44;
  let [both, one, two] = [0, 0, 0];
  for (let index = 0; index < cross; index += 1) { const [a, b] = [side[to - cross + index], side[from - cross + index]]; both += a * b; one += a * a; two += b * b; }
  const same = one * two > 0 ? Math.max(0, Math.min(1, both / Math.sqrt(one * two))) : 1;
  const heard = Array.from({ length: half * 2 }, (_, index) => {
    const frame = index < half ? before + index : from + index - half, place = (frame - to + cross + 0.5) / cross;
    return index >= half || place < 0 || !cross ? side[Math.min(frame, frames - 1)] : (side[frame] * (1 - place) + side[frame - to + from] * place) / Math.sqrt((1 - place) ** 2 + place ** 2 + 2 * same * place * (1 - place));
  });
  const most = Math.max(0.001, ...heard.map(Math.abs));
  context.fillStyle = ink("hairline");
  context.fillRect(0, height / 2, width, 1);
  context.fillStyle = ink("muted");
  context.fillRect(width / 2, 0, 1, height);
  context.strokeStyle = ink("line");
  context.lineWidth = 1.5;
  context.beginPath();
  heard.forEach((value, index) => context.lineTo(index / heard.length * width, y(value / most)));
  context.stroke();
}

// ---------------------------------------------------------------- the hand

const gripPlaces = ({ start, end, around } = shaped.shape) => around ? { start, from: around[0], to: around[1] } : { start, end };

function gripUnder(event) {
  if (!shaped?.sound) return null;
  const box = samplePage.canvas.getBoundingClientRect(), [x, y] = [event.clientX - box.left, event.clientY - box.top], reach = event.pointerType === "touch" ? 24 : 9;
  // Where two are close to each other, the upper half belongs to the edges and the lower half to the round.
  const far = ([name, frame]) => Math.abs(acrossSample(frame) - x) + (["from", "to"].includes(name) === y > box.height / 2 ? 0 : reach / 2);
  const [near] = Object.entries(gripPlaces()).sort((one, two) => far(one) - far(two));
  return Math.abs(acrossSample(near[1]) - x) <= reach ? near[0] : null;
}

/** A handle goes with the hand. Beside the handles the picture does. */
function samplePressed(event) {
  if (event.button || !shaped?.sound) return;
  const name = gripUnder(event), { from, scale } = sampleView(), place = name && gripPlaces()[name];
  if (name) shaped.grip = name;
  samplePage.canvas.focus({ preventScroll: true, focusVisible: false });
  held(event, (moved) => {
    const across = (moved.clientX - event.clientX) / scale;
    if (name) return moveGrip(name, place + across, `${name}${event.timeStamp}`);
    shaped.view = { from: from - across, scale };
    shaped.view = sampleView();
    drawSample();
  }, drawSample);
  drawSample();
}

function sampleKey(event) {
  if (!shaped?.sound || event.ctrlKey || event.metaKey) return;
  const names = Object.keys(gripPlaces()), rate = shaped.sound.rate, by = event.altKey ? 1 : rate / (event.shiftKey ? 100 : 1000);
  if (!names.includes(shaped.grip)) shaped.grip = names[0];
  const move = (way) => { const { grip } = shaped; moveGrip(grip, gripPlaces()[grip] + way * by); lookAtGrip(); };
  const keys = { ArrowLeft: () => move(-1), ArrowRight: () => move(1), ArrowDown: () => { shaped.grip = names[(names.indexOf(shaped.grip) + 1) % names.length]; lookAtGrip(); }, ArrowUp: () => { shaped.grip = names.at(names.indexOf(shaped.grip) - 1); lookAtGrip(); } };
  if (!keys[event.code]) return;
  event.preventDefault();
  event.stopPropagation();
  keys[event.code]();
}
function lookAtGrip() {
  const place = gripPlaces()[shaped.grip], x = acrossSample(place), width = samplePage.canvas.clientWidth;
  if (x < 0 || x > width) shaped.view = { ...sampleView(), from: place - width / 2 / sampleView().scale };
  drawSample();
}

// Before the keys of the song, which mean something else.
addEventListener("keydown", (event) => {
  if (page !== "sample" || !me || !shaped?.sound || document.querySelector("dialog") || event.target.closest?.("input:not([type=range], [type=checkbox]), select, textarea")) return;
  const keys = event.ctrlKey || event.metaKey ? { KeyZ: () => stepShape(event.shiftKey), KeyY: () => stepShape(true) }
    : { Space: event.target.closest?.("button, a, summary, input") ? null : () => { if (!event.repeat) toggleSample(); }, Equal: () => zoomSample(2), NumpadAdd: () => zoomSample(2), Minus: () => zoomSample(1 / 2), NumpadSubtract: () => zoomSample(1 / 2) };
  if (!keys[event.code]) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  keys[event.code]();
}, true);
