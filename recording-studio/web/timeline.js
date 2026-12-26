"use strict";
// The song: its tracks beside the time, what is chosen under them, and the transport.
// Places in a project are frames; on the screen they are seconds.

let view = { from: 0, scale: 40 };            // seconds at the left edge, and pixels for a second
let chosen = { track: null, clip: null };
let cursor = 0;                                // where the next play begins, in frames
let playedFrom = 0;
let panel = "strip";                           // strip, clip, takes, tune, mixer, master
let snap = localStorage.getItem("snap") !== "no";
let ears = null;                               // whether the mixer shows what the singer hears. null: nobody chose yet
let speaking = null;                           // what holds the microphone in the control room open: {by, timer}
let drag = null;                               // what is moved right now: {track, clip, at, length, to}
let marking = null;                            // the part that is marked right now, in frames
let rolled = null;                             // the running recording, for its picture
const shapes = new Map();                      // take → the lowest and highest points, 100 of each in a second
const canvases = new Map();                    // track → its picture

const inSeconds = (frames) => frames / project().rate;
const inFrames = (seconds) => Math.round(seconds * project().rate);
const beatFrames = () => project().rate * 60 / project().tempo;
const snapped = (frames, free = false) => Math.max(0, snap && !free ? Math.round(Math.round(frames / beatFrames()) * beatFrames()) : Math.round(frames));
const trackOf = (id) => project()?.tracks.find((track) => track.id === id);
const chosenTrack = () => trackOf(chosen.track) ?? project()?.tracks[0];
const chosenClip = () => trackOf(chosen.track)?.clips.find((clip) => clip.id === chosen.clip);
const position = () => now.playing ? now.position : cursor;
const engineer = () => is("engineer") && !recording;

function forgetSong() {
  view = { from: 0, scale: 40 };
  chosen = { track: null, clip: null };
  [cursor, playedFrom, drag, marking, rolled] = [0, 0, null, null, null];
  shapes.clear();
  forgetTunes();
  // The notes of a recording belong to its song.
  if (!score?.taken) return;
  hushScore();
  score = null;
  if (page === "score") show("song");
}

/** Bars and beats, the way that musicians count: from 1. */
function bars(frames) {
  const beats = Math.floor(frames / beatFrames() + 1e-6), count = project().beats;
  return `${Math.floor(beats / count) + 1}.${(beats % count + count) % count + 1}`;
}
function clockText(frames) {
  const seconds = Math.abs(inSeconds(frames));
  return `${frames < 0 ? "−" : ""}${pad(seconds / 60)}:${pad(seconds % 60)}.${pad(seconds * 1000 % 1000, 3)}`;
}

// ---------------------------------------------------------------- the page

function songPage() {
  if (!project()) return [pageHead(t("page_song")), h("div", { className: "page-body" }, h("div", { className: "card" }, h("p", {}, t("no_song")), h("div", { className: "actions" }, button(t("projects_show"), () => show("projects"), "main"))))];
  const file = h("input", { type: "file", accept: ".wav,.mp3,.flac,.m4a,.aac,.ogg,.aif,.aiff,audio/*", hidden: true, multiple: true, onchange: () => { bringIn([...file.files]); file.value = ""; } });
  const canUndo = (again) => (whole.current[again ? "redo" : "undo"] || canStep(again)) && !recording;
  const head = part("header", "page-head", () => [project().name, project().client, project().album, project().stage, project().rate, canUndo(), canUndo(true), recording, exporting], () => [
    h("h1", {}, h("bdi", {}, project().name)), h("span", { className: "muted" }, project().client && [h("bdi", {}, project().client), " · "], project().album && [h("bdi", {}, project().album), " · "], t(`stage_${project().stage}`), " · ", ltr(`${project().rate / 1000} kHz`)),
    h("span", { className: "space" }), h("div", { className: "tools" },
    is("engineer") && [small("undo", t("undo"), () => undo(), "", { disabled: !canUndo() }), small("redo", t("redo"), () => undo(true), "", { disabled: !canUndo(true) })],
    is("musician") && button(t("import"), () => file.click(), "", { symbol: "upload", disabled: recording }),
    is("engineer") && button(t("versions"), projectVersions, "", { symbol: "save" }),
    is("engineer") && button(t("project_details"), projectDetails, "", { symbol: "edit" }),
    button(exporting.some((item) => item.state === "working") ? `${t("export_works")} ${Math.round(exporting.at(-1).part * 100)}%` : t("export"), exportDialog, "", { symbol: "export" }))]);
  return [head, file, songArea(), desk()];
}

/** One step back, or forward again. What is not in the song yet goes first. */
const undo = (again = false) => stepTune(again) || engineer() && act(again ? "redo" : "undo");

function songArea() {
  canvases.clear();
  const ruler = h("canvas", { "aria-label": t("ruler"), role: "img" });
  const rulerBox = h("div", { className: "ruler", onpointerdown: rulerPressed }, ruler);
  const line = h("div", { className: "playhead" });
  const lanes = part("div", "lanes", () => [project().tracks.map((track) => [track.id, track.name, track.inputs, track.armed, track.monitor, track.strip.muted, track.strip.solo]), recording, me.role], () => [
    project().tracks.map((track) => [laneHead(track), lane(track)]),
    project().tracks.length ? null : h("p", { className: "no-tracks" }, t("no_tracks")),
    is("engineer") && h("div", { className: "add-track" }, button(t("track_add"), addTrack, "small", { symbol: "plus", disabled: recording })), line]);
  const scroll = h("input", { type: "range", min: 0, step: "any", "aria-label": t("scroll_time"), oninput: () => { view.from = Number(scroll.value); drawSong(); } });
  const zoom = (factor) => { zoomAround(position() / project().rate, factor); };
  const box = h("div", { className: "song", onwheel: wheel, ondragover: (event) => event.preventDefault(), ondrop: (event) => { event.preventDefault(); if (is("musician") && event.dataTransfer.files.length) bringIn([...event.dataTransfer.files]); } },
    h("div", { className: "corner" }, small("zoomout", t("zoom_out"), () => zoom(1 / 1.5), "small quiet"), small("zoomin", t("zoom_in"), () => zoom(1.5), "small quiet"),
      part("span", "", () => snap, () => small("snap", t("snap"), () => { snap = !snap; localStorage.setItem("snap", snap ? "yes" : "no"); refresh(); }, "small", { "aria-pressed": String(snap) }))),
    rulerBox, lanes, h("div", { className: "scroll-corner" }), h("div", { className: "scroll" }, scroll));
  Object.assign(songArea, { ruler, line, scroll, lanes });
  new ResizeObserver(() => drawSong()).observe(rulerBox);
  // The pictures are drawn when their own data changes; the line moves many times a second.
  part("i", "", () => [project()?.tracks.map((track) => [track.id, track.clips, track.takes.length, track.strip.muted]), project()?.tempo, project()?.beats, whole.desk.around, whole.desk.looped, whole.desk.punch, chosen, document.documentElement.dataset.theme, recording], () => { requestAnimationFrame(drawSong); return []; });
  parts.at(-1).element = box;
  // Only the mark moves to another track. A lane that is under the hand must stay the same element.
  part("i", "", () => chosenTrack()?.id, () => { for (const head of lanes.querySelectorAll(".lane-head")) head.classList.toggle("chosen", Number(head.dataset.track) === chosenTrack()?.id); return []; });
  parts.at(-1).element = box;
  follow(box, movePlayhead);
  return box;
}

function laneHead(track) {
  const on = (key, value) => act("track", { track: track.id, name: track.name, inputs: track.inputs, armed: track.armed, monitor: track.monitor, [key]: value });
  const strip = (key) => act("strip", { track: track.id, strip: { ...track.strip, [key]: !track.strip[key] } });
  const toggle = (letter, name, pressed, action, className, disabled) => h("button", { type: "button", className, title: t(name), "aria-label": `${t(name)}: ${track.name}`, "aria-pressed": String(pressed), onclick: action, disabled }, letter);
  return h("div", { className: `lane-head ${track.id === chosenTrack()?.id ? "chosen" : ""}`, "data-track": track.id, onclick: (event) => { if (!event.target.closest("button")) choose(track.id); } },
    h("button", { type: "button", className: "name", onclick: () => choose(track.id), ondblclick: () => trackDialog(track) }, h("bdi", {}, track.name)),
    h("span", { className: "input" }, inputName(track.inputs)),
    h("div", { className: "switches" },
      toggle(icon("record"), "arm", track.armed, () => on("armed", !track.armed), "arm", !engineer()),
      toggle("M", "mute", track.strip.muted, () => strip("muted"), "mute", !is("engineer")),
      toggle("S", "solo", track.strip.solo, () => strip("solo"), "solo", !is("engineer")),
      toggle(icon("listen"), "monitor", track.monitor, () => on("monitor", !track.monitor), "monitor", !engineer())),
    h("div", { className: "meters" }, meter(() => levelOf(track.id))));
}
const levelOf = (id) => now.tracks?.[project()?.tracks.findIndex((track) => track.id === id)]?.[0] ?? 0;

function inputName(inputs) {
  if (!inputs.length) return t("input_none");
  if (inputs[0] === 100) return t("input_keys");
  if (inputs[0] === 102) return t("input_band");
  return t("input_short", inputs.map((input) => input + 1).join("+"));
}

function lane(track) {
  const canvas = h("canvas", { role: "img", "aria-label": t("lane_label", track.name) });
  canvases.set(track.id, canvas);
  return h("div", { className: "lane", onpointerdown: (event) => lanePressed(event, track.id), onpointermove: (event) => { if (!drag) canvas.style.cursor = cursorFor(event, track.id); } }, canvas);
}

function choose(track, clip = null) {
  const newPanel = clip !== null && panel !== "mixer" ? "clip" : panel === "clip" ? "strip" : panel;
  [chosen, panel] = [{ track, clip }, newPanel];
  refresh();
}

async function addTrack() {
  const found = await act("add_track", { name: t("track_name", project().tracks.length + 1) });
  if (!found) return;
  await load();
  choose(project().tracks.at(-1).id);
  refresh();
  trackDialog(project().tracks.at(-1), true);
}

/** Its name, and what is recorded on it. */
function trackDialog(track, fresh = false) {
  if (!engineer()) return;
  const count = Math.min(whole.card?.inputs ?? 0, 64);
  const inputs = [["", t("input_none")], ...Array.from({ length: count }, (_, index) => [String(index), t("input_number", index + 1)]),
    ...Array.from({ length: Math.floor(count / 2) }, (_, index) => [`${index * 2},${index * 2 + 1}`, t("input_pair", `${index * 2 + 1}+${index * 2 + 2}`)]), ["100,101", t("input_keys_long")], ["102,103", t("input_band_long")]];
  const value = track.inputs.join(",");
  if (!inputs.some(([key]) => key === value)) inputs.push([value, inputName(track.inputs)]);
  const box = dialog(t(fresh ? "track_new" : "track_change"), form([
    field(t("track_title"), h("input", { name: "name", required: true, maxLength: 60, value: track.name })),
    field(t("track_input"), h("select", { name: "input" }, options(inputs, fresh && count ? "0" : value)), t(count || !whole.card ? "track_input_help" : "error_no_microphone")),
    h("label", { className: "check" }, h("input", { type: "checkbox", name: "monitor", checked: track.monitor }), t("monitor_long")),
    ...(whole.wires.korg_in || track.notes ? [h("label", { className: "check" }, h("input", { type: "checkbox", name: "notes", checked: Boolean(track.notes) }), t("track_notes")), h("p", { className: "muted" }, t("track_notes_help"))] : []),
  ], t("save"), async (data) => {
    const chosenInputs = data.get("input") ? data.get("input").split(",").map(Number) : [];
    await ask("do", { do: "track", track: track.id, name: data.get("name"), inputs: chosenInputs, armed: chosenInputs.length > 0 && (fresh || track.armed), monitor: data.get("monitor") === "on", notes: data.get("notes") === "on" });
    box.close();
  }));
}

/** Files that were chosen or dropped become tracks, one after the other. */
async function bringIn(files) {
  for (const file of files) {
    toast(t("import_works", withoutEnding(file.name)));
    try {
      await upload(`import?${new URLSearchParams({ name: file.name, at: cursor })}`, file, (part) => toast(`${t("import_works", withoutEnding(file.name))} ${Math.round(part * 100)}%`));
      toast(t("import_done", withoutEnding(file.name)));
    } catch (error) { return toast(`${withoutEnding(file.name)}: ${error.message}`); }
  }
}

// ---------------------------------------------------------------- drawing the time

/** The colors of the theme, as a canvas understands them. */
const inks = {};
function ink(name) {
  const theme = document.documentElement.dataset.theme;
  if (inks.theme !== theme) { Object.keys(inks).forEach((key) => delete inks[key]); inks.theme = theme; }
  if (!inks[name]) {
    const probe = h("i", { hidden: true });
    probe.style.color = `var(--${name})`;
    document.body.append(probe);
    inks[name] = getComputedStyle(probe).color;
    probe.remove();
  }
  return inks[name];
}

function fit(canvas) {
  const { clientWidth: width, clientHeight: height } = canvas, ratio = devicePixelRatio || 1;
  if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) [canvas.width, canvas.height] = [Math.round(width * ratio), Math.round(height * ratio)];
  const context = canvas.getContext("2d");
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.clearRect(0, 0, width, height);
  return { context, width, height };
}

/** The lines of the beats, as many as there is room for. Gives back every bar with its place. */
function* grid(width) {
  const beat = 60 / project().tempo, count = project().beats;
  const step = [1, count, count * 2, count * 4, count * 8, count * 16, count * 32, count * 64, count * 128].find((beats) => beats * beat * view.scale >= (beats === 1 ? 14 : 46)) ?? count * 256;
  for (let index = Math.ceil(view.from / beat / step) * step; ; index += step) {
    const x = (index * beat - view.from) * view.scale;
    if (x > width) return;
    yield { x, bar: index % count === 0 ? index / count + 1 : null };
  }
}

const songLength = () => Math.max(30, inSeconds(whole.current.length) * 1.1 + 10, inSeconds(position()) + 5);

function drawSong() {
  if (page !== "song" || !project() || !songArea.ruler?.isConnected) return;
  const { context, width, height } = fit(songArea.ruler);
  if (!width) return;
  songArea.scroll.max = Math.max(0, songLength() - width / view.scale * 0.5);
  songArea.scroll.value = view.from;
  shade(context, width, height, true);
  context.fillStyle = context.strokeStyle = ink("muted");
  context.font = `${Math.round(11.5 * (Number(localStorage.getItem("size")) || 1))}px Heebo, sans-serif`;
  let last = -100;
  for (const { x, bar } of grid(width)) {
    context.globalAlpha = bar === null ? 0.35 : 0.8;
    context.fillRect(Math.round(x), bar === null ? height - 5 : height - 12, 1, 12);
    if (bar === null || x - last < 44) continue;
    context.globalAlpha = 1;
    context.fillText(String(bar), x + 4, height - 6);
    context.fillText(duration(view.from + x / view.scale), x + 4, 13);
    last = x;
  }
  for (const track of project().tracks) drawLane(track);
  movePlayhead();
  drawTune();
}

function shade(context, width, height, strong) {
  const region = marking ?? whole.desk.around;
  if (!region) return;
  const [from, to] = region.map((frames) => (inSeconds(frames) - view.from) * view.scale);
  context.fillStyle = ink("line");
  context.globalAlpha = strong ? 0.32 : 0.09;
  context.fillRect(from, 0, Math.max(1, to - from), height);
  context.globalAlpha = strong ? 1 : 0.5;
  context.fillRect(from, 0, 1.5, height);
  context.fillRect(to - 1.5, 0, 1.5, height);
  context.globalAlpha = 1;
}

function shapeOf(track, take) {
  const found = shapes.get(take.id);
  if (found) return found.length === undefined ? null : found;
  shapes.set(take.id, {});
  fetch(`/api/wave?track=${track.id}&take=${take.id}`).then(async (response) => {
    if (!response.ok) return;
    shapes.set(take.id, new Int8Array(await response.arrayBuffer()));
    drawSong();
  }).catch(() => shapes.delete(take.id));
  return null;
}

function drawLane(track) {
  const canvas = canvases.get(track.id);
  if (!canvas?.isConnected) return;
  const { context, width, height } = fit(canvas);
  context.fillStyle = ink("hairline");
  for (const { x, bar } of grid(width)) { context.globalAlpha = bar === null ? 0.5 : 1; context.fillRect(Math.round(x), 0, 1, height); }
  context.globalAlpha = 1;
  shade(context, width, height, false);
  for (const clip of track.clips) {
    const moved = drag?.clip === clip.id && drag.track === track.id;
    if (moved && drag.to !== track.id) continue;
    drawClip(context, track, track, moved ? { ...clip, ...drag.now } : clip, height, width);
  }
  if (drag && drag.to === track.id && drag.track !== track.id) {
    const from = trackOf(drag.track), clip = from.clips.find((other) => other.id === drag.clip);
    if (clip) drawClip(context, track, from, { ...clip, ...drag.now }, height, width);
  }
  if (rolled && track.armed) {
    const from = (inSeconds(rolled.from) - view.from) * view.scale, to = (inSeconds(now.position ?? 0) - view.from) * view.scale;
    context.fillStyle = ink("program");
    context.globalAlpha = 0.18;
    context.fillRect(from, 4, Math.max(1, to - from), height - 8);
    context.globalAlpha = 0.9;
    for (const [place, level] of rolled.levels[track.id] ?? []) { const tall = Math.max(1, level * (height - 16)); context.fillRect((inSeconds(place) - view.from) * view.scale, (height - tall) / 2, 1.5, tall); }
    context.globalAlpha = 1;
  }
}

function drawClip(context, lane, source, clip, height, width) {
  const from = (inSeconds(clip.at) - view.from) * view.scale, wide = inSeconds(clip.length) * view.scale;
  if (from > width || from + wide < 0) return;
  const selected = chosen.clip === clip.id && chosen.track === source.id, quiet = lane.strip.muted ? 0.4 : 1, [top, tall] = [4, height - 8];
  context.save();
  context.beginPath();
  context.roundRect(from, top, Math.max(2, wide), tall, 5);
  context.globalAlpha = (selected ? 0.3 : 0.16) * quiet;
  context.fillStyle = ink("line");
  context.fill();
  context.globalAlpha = quiet;
  context.strokeStyle = selected ? ink("ink") : ink("line");
  context.lineWidth = selected ? 2 : 1;
  context.stroke();
  context.clip();
  const take = source.takes.find((other) => other.id === clip.take), shape = take && shapeOf(source, take);
  if (shape) {
    const hundredth = project().rate / 100, first = clip.from / hundredth, perPixel = 100 / view.scale, middle = top + tall / 2, tallest = (tall / 2 - 3) / 127;
    context.fillStyle = ink("ink");
    context.globalAlpha = 0.78 * quiet;
    const [fadeIn, fadeOut] = [clip.fade_in, clip.fade_out].map((frames) => inSeconds(frames) * view.scale);
    for (let x = Math.max(0, Math.floor(from)); x < Math.min(width, from + wide); x += 1) {
      const begin = Math.max(0, Math.floor(first + (x - from) * perPixel)), end = Math.max(begin + 1, Math.floor(first + (x + 1 - from) * perPixel));
      let low = 0, high = 0;
      for (let index = begin; index < end && index * 2 + 1 < shape.length; index += 1) { low = Math.min(low, shape[index * 2]); high = Math.max(high, shape[index * 2 + 1]); }
      const gain = Math.min(1, fadeIn ? (x - from) / fadeIn : 1, fadeOut ? (from + wide - x) / fadeOut : 1);
      context.fillRect(x, middle - high * tallest * gain, 1, Math.max(1, (high - low) * tallest * gain));
    }
  }
  if (selected && is("engineer")) {
    // Handles for the fades, at the top corners.
    context.globalAlpha = 1;
    context.fillStyle = ink("ink");
    for (const x of handles(clip, from, wide)) { context.beginPath(); context.arc(x, top + 8, 5, 0, 7); context.fill(); }
  }
  context.restore();
}
const handles = (clip, from, wide) => [from + Math.max(8, inSeconds(clip.fade_in) * view.scale), from + wide - Math.max(8, inSeconds(clip.fade_out) * view.scale)];

/** Where the song is. The line never stands out over the edge, or what is under it could be moved sideways. */
function placeLine(line, canvas) {
  const x = (inSeconds(position()) - view.from) * view.scale, width = canvas.clientWidth, left = Math.min(Math.max(x - 1, 0), width - 2);
  line.hidden = x < 0 || x > width;
  line.style.left = `${left}px`;
  if (line.hidden) return;
  // Chrome 109 counts from the wrong side of the bar that scrolls, when a page runs from right to left.
  const off = canvas.getBoundingClientRect().left + left - line.getBoundingClientRect().left;
  if (Math.abs(off) > 1) line.style.marginLeft = `${(parseFloat(line.style.marginLeft) || 0) + off}px`;
}

function movePlayhead() {
  if (!songArea.line?.isConnected || !project()) return;
  const width = songArea.ruler.clientWidth;
  if (now.playing) {
    const x = (inSeconds(now.position) - view.from) * view.scale;
    const page = Math.max(0, inSeconds(now.position) - 24 / view.scale);
    if (!drag && !marking && (x > width - 24 || x < 0) && Math.abs(page - view.from) * view.scale > 1) { view.from = page; return drawSong(); }
    if (now.recording && begins !== null) {
      rolled ??= { from: begins, levels: {}, last: 0 };
      if (now.position < rolled.last) rolled.levels = {};      // the loop begins again
      rolled.last = now.position;
      for (const track of project().tracks) if (track.armed && now.position >= begins) (rolled.levels[track.id] ??= []).push([now.position, track.inputs[0] < 100 ? now.inputs?.[track.inputs[0]] ?? 0 : (now.mix?.[0] ?? 0)]);
      project().tracks.filter((track) => track.armed).forEach(drawLane);
    }
  }
  if (!now.recording && rolled) { rolled = null; requestAnimationFrame(drawSong); }
  placeLine(songArea.line, songArea.ruler);
  songArea.line.style.height = `${songArea.lanes.scrollHeight}px`;
  moveTuneLine();
}

function zoomAround(seconds, factor) {
  const x = Math.min(Math.max((seconds - view.from) * view.scale, 0), songArea.ruler.clientWidth);
  const time = view.from + x / view.scale;
  view.scale = Math.min(800, Math.max(1.5, view.scale * factor));
  view.from = Math.max(0, time - x / view.scale);
  drawSong();
}

function wheel(event) {
  if (event.ctrlKey || event.metaKey) {
    event.preventDefault();
    const x = event.clientX - songArea.ruler.getBoundingClientRect().left;
    return zoomAround(view.from + x / view.scale, Math.exp(-event.deltaY / 300));
  }
  const across = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.shiftKey ? event.deltaY : 0;
  if (!across) return;
  event.preventDefault();
  lookFrom(view.from + across / view.scale);
}

function lookFrom(time) {
  view.from = Math.min(Math.max(0, time), Number(songArea.scroll.max));
  drawSong();
}

// ---------------------------------------------------------------- the hand on the time

const timeAt = (event, element) => inFrames(Math.max(0, view.from + (event.clientX - element.getBoundingClientRect().left) / view.scale));

/** Follows the hand until it lets go. The whole page listens, because the lanes can be drawn anew meanwhile. */
function held(event, move, up) {
  const element = document.documentElement;
  element.setPointerCapture(event.pointerId);
  const end = (last) => { element.removeEventListener("pointermove", move); element.removeEventListener("pointerup", end); element.removeEventListener("pointercancel", end); up(last); };
  element.addEventListener("pointermove", move);
  element.addEventListener("pointerup", end);
  element.addEventListener("pointercancel", end);
}

/** A click puts the line there. A drag marks a part of the song: for a loop, or to sing it again. */
function rulerPressed(event) {
  const element = event.currentTarget, first = timeAt(event, element), x = event.clientX;
  held(event, (moved) => {
    if (!marking && Math.abs(moved.clientX - x) < 6 || recording || !is("musician")) return;
    const other = timeAt(moved, element);
    marking = [snapped(Math.min(first, other), moved.altKey), snapped(Math.max(first, other), moved.altKey)];
    drawSong();
  }, () => {
    const region = marking;
    marking = null;
    if (!region) return putCursor(snapped(first, event.altKey));
    if (region[1] - region[0] >= project().rate / 10) { cursor = region[0]; act("desk", { desk: { ...whole.desk, around: region } }); }
    drawSong();
  });
}

function putCursor(frames) {
  cursor = Math.max(0, Math.round(frames));
  if (now.playing && !recording) act("play", { from: cursor });
  movePlayhead();
}

function hit(event, track) {
  const element = canvases.get(track.id), place = timeAt(event, element), y = event.clientY - element.getBoundingClientRect().top;
  const clip = [...track.clips].reverse().find((other) => place >= other.at && place < other.at + other.length);
  if (!clip) return { place };
  const from = (inSeconds(clip.at) - view.from) * view.scale, wide = inSeconds(clip.length) * view.scale, x = event.clientX - element.getBoundingClientRect().left;
  if (chosen.clip === clip.id && y < 24) { const [first, last] = handles(clip, from, wide); if (Math.abs(x - first) < 9) return { place, clip, what: "in" }; if (Math.abs(x - last) < 9) return { place, clip, what: "out" }; }
  const edge = Math.min(8, wide / 4);
  return { place, clip, what: x - from < edge ? "start" : from + wide - x < edge ? "end" : "whole" };
}
const cursorFor = (event, id) => !engineer() ? "default" : { in: "ew-resize", out: "ew-resize", start: "ew-resize", end: "ew-resize", whole: "grab" }[hit(event, trackOf(id)).what] ?? "default";

function lanePressed(event, id) {
  if (event.button) return;
  const track = trackOf(id), { place, clip, what } = hit(event, track), x = event.clientX;
  choose(id, clip?.id ?? null);
  if (!clip || !engineer()) { if (!now.playing) putCursor(snapped(place, event.altKey)); return; }
  held(event, (moved) => {
    if (!drag && Math.abs(moved.clientX - x) < 4 && Math.abs(moved.clientY - event.clientY) < 12) return;
    const by = inFrames((moved.clientX - x) / view.scale), end = clip.at + clip.length;
    drag ??= { track: id, clip: clip.id, to: id, now: {} };
    if (what === "whole") {
      drag.to = [...canvases].find(([, canvas]) => { const box = canvas.getBoundingClientRect(); return canvas.isConnected && moved.clientY >= box.top && moved.clientY < box.bottom; })?.[0] ?? drag.to;
      drag.now = { at: snapped(clip.at + by, moved.altKey) };
    } else if (what === "start") {
      const at = Math.min(Math.max(snapped(clip.at + by, moved.altKey), clip.at - clip.from, 0), end - 64);
      drag.now = { at, from: clip.from + at - clip.at, length: end - at };
    } else if (what === "end") {
      const take = track.takes.find((other) => other.id === clip.take);
      drag.now = { length: Math.min(Math.max(snapped(end + by, moved.altKey) - clip.at, 64), take.length - clip.from) };
    } else if (what === "in") drag.now = { fade_in: Math.min(Math.max(0, clip.fade_in + by), Math.floor(clip.length / 2)) };
    else drag.now = { fade_out: Math.min(Math.max(0, clip.fade_out - by), Math.floor(clip.length / 2)) };
    drawSong();
  }, async (last) => {
    const moved = drag;
    if (!moved) { if (!now.playing) putCursor(snapped(place, event.altKey)); return; }
    if (last.type !== "pointercancel") {
      const next = { ...clip, ...moved.now };
      if (what === "whole") await act("move_clip", { track: id, clip: clip.id, to: moved.to, at: next.at });
      else if (what === "start" || what === "end") await act("trim", { track: id, clip: clip.id, at: next.at, length: next.length });
      else await act("fade", { track: id, clip: clip.id, fade_in: next.fade_in, fade_out: next.fade_out });
      try { await load(); } catch { /* the connection says so itself */ }
      if (moved.to !== id) chosen = { track: moved.to, clip: null };
    }
    drag = null;
    refresh();
    drawSong();
  });
}

// ---------------------------------------------------------------- what is chosen

function desk() {
  const tabs = { strip: "tab_strip", clip: "tab_clip", takes: "tab_takes", ...(is("engineer") ? { tune: "tab_tune" } : {}), mixer: "tab_mixer", master: "tab_master" };
  return h("div", { className: "desk" },
    part("div", "tabs", () => [panel, chosenTrack()?.name], () => [Object.entries(tabs).map(([name, words]) =>
      button(t(words), () => { [panel, openPlug] = [name, null]; refresh(); if (name === "tune") nearTune(); }, "", { "aria-pressed": String(panel === name) })),
      chosenTrack() && ["strip", "takes", "clip", "tune"].includes(panel) && h("span", { className: "muted" }, h("bdi", {}, chosenTrack().name))]),
    part("div", "", () => [panel, plugHere()?.id, panel === "mixer" ? mixerShows() : panel === "master" ? "" : [chosenTrack()?.id, chosenTrack()?.side],
      panel === "clip" && [chosenClip(), whole.desk.around, project().tracks.map((track) => track.name)], panel === "takes" && [chosenTrack()?.takes, chosenTrack()?.clips, whole.desk.around],
      panel === "tune" && Boolean(chosenTrack()?.clips.length), panel === "strip" && [chosenTrack()?.inputs, chosenTrack()?.name, whole.presets], recording, me.role],
    () => plugHere() ? plugPanel(plugHere()) : ({ strip: stripPanel, clip: clipPanel, takes: takesPanel, tune: tunePanel, mixer: mixerPanel, master: masterPanel })[panel]()));
}

/** Safari before 17.4 and Chrome before 123 do not turn a slider with the direction of its writing. They have an older name for one that stands. */
const sliderTurns = (() => {
  const input = h("input", { type: "range" });
  input.style.writingMode = "vertical-lr";
  document.body.append(input);
  const turned = getComputedStyle(input).writingMode !== "horizontal-tb";
  input.remove();
  return turned;
})();
function fader({ input }, ...meters) {
  if (!sliderTurns) { input.classList.add("older"); input.setAttribute("orient", "vertical"); }
  return h("div", { className: "fader" }, input, meters);
}

/** A slider that follows the studio, except while a hand is on it. */
function slider(label, get, set, { min, max, step: by, text, disabled = !is("engineer"), rest }) {
  let touched = 0;
  const output = h("output", {}, text(get() ?? min));
  const input = h("input", { type: "range", min, max, step: by, value: get(), "aria-label": label, disabled,
    oninput: () => { [touched, last.value] = [Date.now(), null]; output.textContent = text(Number(input.value)); set(Number(input.value)); },
    ondblclick: () => { if (rest === undefined || disabled) return; input.value = rest; input.dispatchEvent(new Event("input")); } });
  const last = { value: get() };
  follow(input, () => {
    const value = get();
    if (value === undefined || value === last.value || Date.now() - touched < 400) return;
    [last.value, input.value, output.textContent] = [value, value, text(value)];
  });
  return { input, output };
}
function knob(label, get, set, more) {
  const { input, output } = slider(label, get, set, more);
  return h("label", { className: "knob" }, h("span", {}, label), input, output);
}
const percent = (value) => `${Math.round(value * 100)}%`;
const side = (value) => Math.abs(value) < 0.01 ? t("pan_middle") : `${t(value < 0 ? "pan_left" : "pan_right")} ${Math.round(Math.abs(value) * 100)}`;
const level = { min: -60, max: 12, step: 0.1, text: decibels, rest: 0 };

/** Changes one thing of a track, and shows it at once. */
function setStrip(id, change) {
  const track = trackOf(id);
  track.strip = { ...track.strip, ...change };
  send(`strip${id}`, "strip", { track: id, strip: track.strip });
}
function setMaster(change) {
  project().master = { ...project().master, ...change };
  send("master", "master", { master: project().master });
}

/** The equalizer: the curve that the five bands make together. */
function curve(read) {
  const canvas = h("canvas", { className: "curve", role: "img", "aria-label": t("equalizer") });
  let last = "";
  follow(canvas, () => {
    const { tones, cut } = read(), key = JSON.stringify([tones, cut, canvas.clientWidth, document.documentElement.dataset.theme]);
    if (key === last || !canvas.clientWidth) return;
    last = key;
    const { context, width, height } = fit(canvas), place = (hertz) => Math.log(hertz / 30) / Math.log(18000 / 30) * width;
    context.fillStyle = ink("hairline");
    for (const hertz of [100, 1000, 10000]) context.fillRect(place(hertz), 0, 1, height);
    context.fillRect(0, height / 2, width, 1);
    context.fillStyle = ink("muted");
    context.font = "11px Heebo, sans-serif";
    for (const [hertz, text] of [[100, "100 Hz"], [1000, "1 kHz"], [10000, "10 kHz"]]) {
      const from = place(hertz) + 4, wide = context.measureText(text).width;
      context.fillText(text, from + wide < width ? from : from - 8 - wide, height - 5);
    }
    context.strokeStyle = ink("line");
    context.lineWidth = 2;
    context.beginPath();
    for (let x = 0; x <= width; x += 2) {
      const gain = response(30 * (18000 / 30) ** (x / width), tones, cut);
      context.lineTo(x, height / 2 - Math.max(-18, Math.min(18, gain)) / 18 * (height / 2 - 4));
    }
    context.stroke();
  });
  return canvas;
}
const BANDS = [100, 300, 1000, 3500, 10000];
/** How much one frequency is raised, with the same filters as in the engine. */
function response(hertz, tones, cut) {
  const rate = project()?.rate ?? 48000, turn = 2 * Math.PI * Math.min(hertz, rate * 0.49) / rate;
  let sum = 0;
  const add = (b0, b1, b2, a0, a1, a2) => {
    const power = (x, y, z) => (x + y * Math.cos(turn) + z * Math.cos(2 * turn)) ** 2 + (y * Math.sin(turn) + z * Math.sin(2 * turn)) ** 2;
    sum += 10 * Math.log10(Math.max(1e-9, power(b0, b1, b2) / power(a0, a1, a2)));
  };
  tones.forEach((gain, index) => {
    if (Math.abs(gain) < 0.01) return;
    const w = 2 * Math.PI * Math.min(BANDS[index], rate * 0.45) / rate, c = Math.cos(w), a = 10 ** (gain / 40), middle = index > 0 && index < 4;
    const alpha = Math.sin(w) / (2 * (middle ? 0.9 : 0.7071)), edge = 2 * Math.sqrt(a) * alpha;
    if (middle) add(1 + alpha * a, -2 * c, 1 - alpha * a, 1 + alpha / a, -2 * c, 1 - alpha / a);
    else { const s = index ? -1 : 1; add(a * (a + 1 - s * (a - 1) * c + edge), s * 2 * a * (a - 1 - s * (a + 1) * c), a * (a + 1 - s * (a - 1) * c - edge), a + 1 + s * (a - 1) * c + edge, -s * 2 * (a - 1 + s * (a + 1) * c), a + 1 + s * (a - 1) * c - edge); }
  });
  if (cut) { const w = 2 * Math.PI * 90 / rate, c = Math.cos(w), alpha = Math.sin(w) / (2 * 0.7071); add((1 + c) / 2, -1 - c, (1 + c) / 2, 1 + alpha, -2 * c, 1 - alpha); }
  return sum;
}
const equalizer = (get, set) => ["tone_0", "tone_1", "tone_2", "tone_3", "tone_4"].map((name, index) =>
  knob(t(name), () => get()?.[index], (value) => set(get().map((old, other) => other === index ? value : old)), { min: -15, max: 15, step: 0.5, text: (value) => decibels(value, -99), rest: 0 }));

function stripPanel() {
  const track = chosenTrack();
  if (!track) return h("p", { className: "empty" }, t("no_track_yet"));
  const id = track.id, get = (key) => () => trackOf(id)?.strip[key], set = (key) => (value) => setStrip(id, { [key]: value });
  const mark = (label, key) => {
    const box = check(label, track.strip[key], (value) => setStrip(id, { [key]: value }), { disabled: !is("engineer") });
    follow(box, () => { const input = box.firstChild, value = trackOf(id)?.strip[key]; if (value !== undefined && input.checked !== value) input.checked = value; });
    return box;
  };
  const preset = h("select", { "aria-label": t("preset") }, options([["", t("preset_choose")], ...whole.presets.map((item) => [item.id, item.name])], ""));
  return h("div", { className: "strip" },
    h("section", {}, h("h3", {}, t("part_level")), knob(t("volume"), get("volume"), set("volume"), level), knob(t("pan"), get("pan"), set("pan"), { min: -1, max: 1, step: 0.02, text: side, rest: 0 }), mark(t("cut"), "cut"),
      h("p", { className: "muted" }, t("track_input"), ": ", inputName(track.inputs)),
      is("engineer") && h("div", { className: "actions" }, button(t("track_change"), () => trackDialog(trackOf(id)), "small", { symbol: "edit", disabled: recording }),
        small("up", t("track_up"), () => act("move_track", { track: id, to: Math.max(0, project().tracks.findIndex((other) => other.id === id) - 1) }), "small", { disabled: recording }),
        small("down", t("track_down"), () => act("move_track", { track: id, to: project().tracks.findIndex((other) => other.id === id) + 1 }), "small", { disabled: recording }),
        small("remove", t("track_remove"), () => confirmed(t("track_remove_question", track.name), t("track_remove_help"), t("track_remove"), () => act("remove_track", { track: id })), "small", { disabled: recording }))),
    h("section", {}, h("h3", {}, t("equalizer")), curve(() => ({ tones: trackOf(id)?.strip.tones ?? [0, 0, 0, 0, 0], cut: trackOf(id)?.strip.cut })), equalizer(get("tones"), set("tones"))),
    h("section", {}, h("h3", {}, t("part_voice")),
      knob(t("press"), get("press"), set("press"), { min: 0, max: 1, step: 0.01, text: percent, rest: 0 }), knob(t("ess"), get("ess"), set("ess"), { min: 0, max: 1, step: 0.01, text: percent, rest: 0 }),
      knob(t("gate"), get("gate"), set("gate"), { min: -80, max: 0, step: 1, text: (value) => value <= -80 ? t("off") : decibels(value, -99), rest: -80 }),
      h("h3", {}, t("part_space")), knob(t("room"), get("room"), set("room"), { min: 0, max: 1, step: 0.01, text: percent, rest: 0 }), knob(t("echo"), get("echo"), set("echo"), { min: 0, max: 1, step: 0.01, text: percent, rest: 0 })),
    plugSection(id),
    h("section", {}, h("h3", {}, t("part_compare")), h("p", { className: "muted" }, t("compare_help")),
      h("div", { className: "actions" }, button(track.side ? t("side_b") : t("side_a"), () => act("side", { track: id }), "small", { symbol: "compare", disabled: !is("engineer") }), mark(t("bypass"), "bypass")),
      is("engineer") && [h("h3", {}, t("presets")), preset, h("div", { className: "actions" },
        button(t("preset_use"), () => preset.value && act("use_preset", { track: id, preset: preset.value }), "small"),
        button(t("preset_keep"), () => {
          const box = dialog(t("preset_keep"), form([h("p", {}, t("preset_help")), field(t("preset_name"), h("input", { name: "name", required: true, maxLength: 60, value: track.name }))], t("preset_keep"),
            async (data) => { await ask("do", { do: "keep_preset", name: data.get("name"), track: id }); box.close(); }));
        }, "small", { symbol: "save" }),
        small("remove", t("preset_remove"), () => { const found = whole.presets.find((item) => item.id === preset.value); if (found) confirmed(t("preset_remove_question", found.name), t("preset_remove_help"), t("preset_remove"), () => act("remove_preset", { preset: found.id })); }, "small quiet"))]));
}

function clipPanel() {
  const track = trackOf(chosen.track), clip = chosenClip();
  if (!clip) return h("p", { className: "empty" }, t("clip_none"));
  const off = !engineer(), number = (label, value, set) => field(label, h("input", { type: "number", className: "ltr", min: 0, step: "any", value: value.toFixed(3), disabled: off, onchange: (event) => { const seconds = Number(event.target.value); if (Number.isFinite(seconds)) set(seconds); } }));
  const trim = (start, end) => act("trim", { track: track.id, clip: clip.id, at: inFrames(start), length: inFrames(end) - inFrames(start) });
  const [start, end] = [inSeconds(clip.at), inSeconds(clip.at + clip.length)];
  return h("div", { className: "strip" },
    h("section", {}, h("h3", {}, t("clip_place")), h("div", { className: "columns" },
      number(t("clip_at"), start, (value) => act("move_clip", { track: track.id, clip: clip.id, to: track.id, at: inFrames(value) })),
      field(t("clip_track"), choice(t("clip_track"), project().tracks.map((other) => [other.id, other.name]), track.id, async (to) => { await act("move_clip", { track: track.id, clip: clip.id, to: Number(to), at: clip.at }); choose(Number(to)); }, { disabled: off })))),
    h("section", {}, h("h3", {}, t("clip_edges")), h("div", { className: "columns" }, number(t("clip_start"), start, (value) => trim(value, end)), number(t("clip_end"), end, (value) => trim(start, value)))),
    h("section", {}, h("h3", {}, t("clip_fades")), h("div", { className: "columns" },
      number(t("fade_in"), inSeconds(clip.fade_in), (value) => act("fade", { track: track.id, clip: clip.id, fade_in: inFrames(value), fade_out: clip.fade_out })),
      number(t("fade_out"), inSeconds(clip.fade_out), (value) => act("fade", { track: track.id, clip: clip.id, fade_in: clip.fade_in, fade_out: inFrames(value) })))),
    h("section", {}, h("h3", {}, t("clip_do")), h("div", { className: "actions" }, button(t("split"), splitHere, "small", { symbol: "split", disabled: off }), button(t("clip_remove"), removeClip, "small", { symbol: "remove", disabled: off }),
      button(t("clip_mark"), () => act("desk", { desk: { ...whole.desk, around: [clip.at, clip.at + clip.length] } }), "small", { symbol: "punch", disabled: recording }),
      is("engineer") && button(t("clip_keep"), keepClip, "small", { symbol: "library" }), notesButton(track, track.takes.find((take) => take.id === clip.take), clip.id)), h("p", { className: "muted" }, t("clip_safe"))));
}
/** Opens the notes that were played in a recording, if somebody played any. */
const notesButton = (track, take, clip) => take?.notes && is("musician") && button(t("score_edit"), () => openTaken(track.id, take.id, clip), "small", { symbol: "music", disabled: recording });
/** A piece of the song becomes a sound of the library, to make a sample or a loop of it. */
async function keepClip() {
  try { toast(t("sample_kept", (await ask("library", { do: "clip", track: chosen.track, clip: chosen.clip })).about.name)); } catch (error) { toast(error.message); }
}
async function splitHere() {
  const track = chosenTrack();
  if (track && engineer()) await act("split", { track: track.id, at: position() });
}
async function removeClip() {
  const clip = chosenClip();
  if (!clip || !engineer()) return;
  if (await act("remove_clip", { track: chosen.track, clip: clip.id })) { chosen = { track: chosen.track, clip: null }; toast(t("clip_removed")); refresh(); }
}

/** What was made of a recording has the number of that recording. */
function takeName(track, id) {
  const take = track.takes.find((take) => take.id === id), source = (take) => take.tuned ? source(track.takes.find((other) => other.id === take.tuned.of) ?? { id: take.tuned.of }) : take.played ?? take.id;
  return t(take.tuned ? "take_tuned" : take.played ? "take_played" : "take_number", track.takes.filter((other) => !other.tuned && !other.played).findIndex((other) => other.id === source(take)) + 1);
}
/** Every recording that was made on the track. One of them, or a part of each, is heard. */
function takesPanel() {
  const track = chosenTrack();
  if (!track?.takes.length) return h("p", { className: "empty" }, t("no_takes"));
  const region = whole.desk.around, heard = new Set(track.clips.map((clip) => clip.take));
  return h("div", { className: "strip" }, h("section", {}, h("p", { className: "muted" }, t("takes_help")), h("ul", { className: "list" }, [...track.takes].reverse().map((take) =>
    h("li", { className: heard.has(take.id) ? "now" : "" }, h("div", { className: "what" }, h("b", {}, takeName(track, take.id)),
      h("span", { className: "muted" }, date(take.created), " · ", ltr(`${clockText(Math.max(0, take.at))} – ${clockText(take.at + take.length)}`))),
      heard.has(take.id) && h("span", { className: "lamp good" }, t("take_heard")), notesButton(track, take),
      button(t("take_use"), () => act("choose", { track: track.id, take: take.id, start: Math.max(0, take.at), end: take.at + take.length }), "small", { disabled: !engineer() }),
      region && button(t("take_use_part"), () => act("choose", { track: track.id, take: take.id, start: region[0], end: region[1] }), "small", { disabled: !engineer() || region[1] <= take.at || region[0] >= take.at + take.length }))))));
}

/** Whether the singer has a mix of their own: the card needs outputs for it. */
const ownMix = () => whole.phones.output !== null && whole.phones.output + 2 <= (whole.card?.outputs ?? 0);
const showsEars = () => ownMix() && (ears ?? !is("engineer"));
const mixerShows = () => [ownMix(), showsEars(), project()?.tracks.map((track) => [track.id, track.name])];
const setPressed = (element, on) => { if (element.getAttribute("aria-pressed") !== String(on)) element.setAttribute("aria-pressed", String(on)); };

function mixerPanel() {
  const name = (track) => h("button", { type: "button", className: "name", onclick: () => { chosen = { track: track.id, clip: null }; if (page === "song") panel = "strip"; refresh(); } }, h("bdi", {}, track.name));
  return [ownMix() && h("div", { className: "toolbar views" }, h("div", { className: "actions", role: "group", "aria-label": t("mixer_shows") },
    button(t("mix_main"), () => { ears = false; refresh(); }, "small", { "aria-pressed": String(!showsEars()) }), button(t("phones"), () => { ears = true; refresh(); }, "small", { "aria-pressed": String(showsEars()), symbol: "listen" })),
    showsEars() && h("span", { className: "muted" }, t("phones_mix_help"))),
  h("div", { className: "mixer" }, showsEars() ? earsMixer(name) : mainMixer(name))];
}

/** How loud every track is in the singer's headphones. A singer may set it too, on a tablet beside the microphone. */
function earsMixer(name) {
  const mine = { ...level, disabled: !is("musician") };
  const channel = (track) => {
    const id = track.id, set = (value) => { trackOf(id).cue = value; send(`cue${id}`, "cue", { track: id, level: value }); };
    const volume = slider(`${t("phones")}: ${track.name}`, () => trackOf(id)?.cue ?? trackOf(id)?.strip.volume, set, mine);
    const same = h("button", { type: "button", className: "small", "aria-label": `${t("as_in_mix")}: ${track.name}`, "aria-pressed": String(track.cue === null), disabled: mine.disabled, onclick: () => set(trackOf(id).cue === null ? trackOf(id).strip.volume : null) }, t("as_in_mix"));
    follow(same, () => setPressed(same, (trackOf(id)?.cue ?? null) === null));
    return h("div", { className: "channel" }, name(track), same, fader(volume), volume.output);
  };
  const volume = slider(t("phones_volume"), () => whole.phones.volume, (value) => setPhones({ volume: value }), mine);
  return [project().tracks.map(channel), h("div", { className: "channel" }, h("b", {}, t("phones_all")), fader(volume, meter(() => now.phones?.[0] ?? 0, "tall"), meter(() => now.phones?.[1] ?? 0, "tall")), volume.output)];
}

function mainMixer(name) {
  const channel = (track) => {
    const id = track.id, volume = slider(`${t("volume")}: ${track.name}`, () => trackOf(id)?.strip.volume, (value) => setStrip(id, { volume: value }), level);
    const pan = slider(`${t("pan")}: ${track.name}`, () => trackOf(id)?.strip.pan, (value) => setStrip(id, { pan: value }), { min: -1, max: 1, step: 0.02, text: side, rest: 0 });
    pan.input.dir = "ltr";
    const toggle = (letter, name, key) => {
      const element = h("button", { type: "button", className: name, title: t(name), "aria-label": `${t(name)}: ${track.name}`, "aria-pressed": String(track.strip[key]), disabled: !is("engineer"), onclick: () => setStrip(id, { [key]: !trackOf(id).strip[key] }) }, letter);
      return follow(element, () => setPressed(element, trackOf(id)?.strip[key]));
    };
    return h("div", { className: "channel" }, name(track),
      h("div", { className: "switches" }, toggle("M", "mute", "muted"), toggle("S", "solo", "solo")), pan.input, pan.output,
      fader(volume, meter(() => levelOf(id), "tall")), volume.output);
  };
  const volume = slider(t("master"), () => project()?.master.volume, (value) => setMaster({ volume: value }), level);
  return [project().tracks.map(channel), h("div", { className: "channel" }, h("b", {}, t("master")), fader(volume, meter(() => now.mix?.[0] ?? 0, "tall"), meter(() => now.mix?.[1] ?? 0, "tall")), volume.output)];
}
/** The mixer alone, for a second screen or a tablet. */
const mixerWindow = () => [notices(), h("header", { className: "page-head" }, h("h1", {}, t("tab_mixer"))), part("div", "alone", mixerShows, () => project() ? mixerPanel() : h("p", { className: "empty" }, t("no_song"))), transport()];

function masterPanel() {
  const get = (key) => () => project()?.master[key], set = (key) => (value) => setMaster({ [key]: value });
  const limit = check(t("limit"), project().master.limit, (value) => setMaster({ limit: value }), { disabled: !engineer() });
  follow(limit, () => { const value = project()?.master.limit; if (value !== undefined && limit.firstChild.checked !== value) limit.firstChild.checked = value; });
  const reduced = ltr("");
  follow(reduced, () => { reduced.textContent = now.reduction > 0.05 ? `−${now.reduction.toFixed(1)} dB` : ""; });
  return h("div", { className: "strip" },
    h("section", {}, h("h3", {}, t("master")), knob(t("volume"), get("volume"), set("volume"), level), knob(t("press"), get("press"), set("press"), { min: 0, max: 1, step: 0.01, text: percent, rest: 0 }), h("div", { className: "toolbar" }, limit, h("span", { className: "muted" }, reduced)),
      knob(t("ceiling"), get("ceiling"), set("ceiling"), { min: -12, max: 0, step: 0.1, text: (value) => decibels(value, -99), rest: -1 })),
    h("section", {}, h("h3", {}, t("equalizer")), curve(() => ({ tones: project()?.master.tones ?? [0, 0, 0, 0, 0], cut: false })), equalizer(get("tones"), set("tones"))),
    h("section", {}, h("h3", {}, t("part_space")), h("p", { className: "muted" }, t("space_help")), knob(t("room_seconds"), get("room_seconds"), set("room_seconds"), { min: 0.3, max: 6, step: 0.1, text: (value) => t("seconds", value.toFixed(1)), rest: 1.8 }),
      knob(t("echo_beats"), get("echo_beats"), set("echo_beats"), { min: 0.125, max: 2, step: 0.125, text: (value) => t("beats_count", value), rest: 0.75 }), knob(t("echo_back"), get("echo_back"), set("echo_back"), { min: 0, max: 0.85, step: 0.01, text: percent, rest: 0.35 })),
    plugSection(null));
}

// ---------------------------------------------------------------- export

/** Of "Song - 2026-12-25 10.28.22.wav" only the song. When it was made, and which kind it is, stand beside it. Before 0.4.3 it was a number. */
const exportName = (file) => file.replace(/ - (\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d|\d{10})\.\w+$/, "");

async function exportDialog() {
  const list = h("div", { className: "part" }), state = h("div", { className: "part" });
  const box = dialog(t("export"), [
    is("engineer") && form([h("div", { className: "columns" },
      field(t("export_what"), h("select", { name: "what" }, options([["mix", t("export_mix")], ["stems", t("export_stems")]], "mix"))),
      field(t("export_format"), h("select", { name: "format" }, options([["wav", "WAV · 24 bit"], ["flac", "FLAC · 24 bit"], ["mp3", "MP3 · 320 kbps"]], "wav"))),
      field(t("export_level"), h("select", { name: "peak" }, options([["", t("export_as_is")], ...["-1", "-0.3", "-3"].map((peak) => [peak, leftward(`${peak.replace("-", "−")} dB`)])], "")))),
      h("p", { className: "muted" }, t("export_help"))], t("export_start"), async (data) => { await bringTunes(); await ask("do", { do: "export", stems: data.get("what") === "stems", format: data.get("format"), peak: data.get("peak") ? Number(data.get("peak")) : null }); await load(); progress(); }),
    state, h("h3", {}, t("export_files")), list], [], "wide");
  const read = async () => {
    const { exports } = await ask("exports");
    list.replaceChildren(exports.length ? h("ul", { className: "list" }, exports.map((item) => {
      const address = `/api/exports/${encodeURIComponent(item.file)}`;
      return h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, exportName(item.file))), h("span", { className: "muted" }, ltr(`${item.file.split(".").at(-1).toUpperCase()} · ${size(item.size)}`), " · ", date(item.time))),
        h("audio", { controls: true, preload: "metadata", src: address }), h("a", { className: "button small", href: address, download: item.file }, icon("download"), t("download")),
        is("engineer") && small("remove", t("export_remove"), async () => { if (await act("remove_export", { file: item.file })) read(); }, "small quiet"));
    })) : h("p", { className: "muted" }, t("export_none")));
  };
  const progress = () => {
    const last = exporting.at(-1);
    state.replaceChildren(...!last ? [] : last.state === "working" ? [h("div", { className: "toolbar" }, h("progress", { value: last.part, max: 1 }), ltr(`${Math.round(last.part * 100)}%`), button(t("export_cancel"), () => act("cancel_export"), "small"))]
      : last.state === "failed" ? [h("p", { className: "error" }, last.plug ? t("export_plug", findPlug(last.plug)?.name ?? "") : problem(last.error))] : [h("p", {}, t("export_done"))]);
    if (last?.state === "working") return setTimeout(async () => { if (!box.isConnected) return; try { await load(); progress(); } catch { /* the connection says so itself */ } }, 300);
    read();
  };
  progress();
}

// ---------------------------------------------------------------- the transport

const setDesk = (change) => act("desk", { desk: { ...whole.desk, ...change } });
async function playOrStop() {
  if (!project() || !is("musician")) return;
  if (now.playing || recording) return stopPlaying();
  await bringTunes();
  playedFrom = whole.desk.looped && whole.desk.around ? whole.desk.around[0] : cursor;
  await act("play", { from: playedFrom });
}
/** Where the song stays when it is stopped. In the count before a recording, that is where the recording would have begun. */
const stopsAt = () => Math.max(0, now.position ?? cursor, begins ?? 0);
async function stopPlaying() {
  if (now.playing || recording) { cursor = stopsAt(); return act("stop"); }
  if (paused() !== null) await act("stop"); // it does not go on any more
  putCursor(playedFrom === cursor ? 0 : playedFrom);
}
/** Where a recording that was paused goes on. Meanwhile everything can be heard and changed. */
const paused = () => whole.current?.paused ?? null;
async function startRecording() {
  if (!project() || !is("musician")) return;
  if (recording) return stopPlaying();
  if (paused() === null) playedFrom = cursor;
  if (page !== "song" && page !== "keys") show("song");
  await act("record", { from: paused() ?? cursor });
}
async function pauseRecording() {
  if (!recording) return paused() !== null && startRecording();
  if (!is("musician") || whole.desk.looped) return;
  cursor = stopsAt();
  await act("pause");
}
function toStart() { putCursor(whole.desk.around && cursor > whole.desk.around[0] ? whole.desk.around[0] : 0); view.from = Math.max(0, inSeconds(cursor) - 1); drawSong(); }
function toggleLoop(key) {
  const around = whole.desk.around ?? [snapped(cursor), snapped(cursor + beatFrames() * project().beats * 4)];
  const on = !whole.desk[key];
  setDesk({ around, looped: key === "looped" ? on : on ? false : whole.desk.looped, punch: key === "punch" ? on : on ? false : whole.desk.punch });
}

function transport() {
  if (!project()) return part("div", "", () => Boolean(project()), () => { if (project()) requestAnimationFrame(draw); return []; });
  const time = h("b"), place = h("span");
  const clock = follow(h("div", { className: "clock", role: "timer", "aria-label": t("clock") }, time, place), () => {
    if (!project()) return;
    const at = position() ?? 0, text = clockText(at);
    if (time.textContent !== text) time.textContent = text;
    const words = at < (begins ?? 0) ? t("count_in_runs") : paused() !== null && !now.playing && !recording ? t("state_paused") : t("bar_beat", bars(at));
    if (place.textContent !== words) place.textContent = words;
  });
  const may = is("musician");
  return part("div", "transport", () => [Boolean(now.playing), recording, paused(), whole.desk, project()?.tempo, project()?.beats, me?.role, Boolean(whole.card), Boolean(project()), mayTalk()], () => project() ? [
    h("div", { className: "group" }, small("start", t("to_start"), toStart, "", { disabled: recording }), small("stop", t("stop"), stopPlaying, "", { disabled: !may }),
      recording ? small("pause", t("pause"), pauseRecording, "", { disabled: !may || whole.desk.looped })
        : small("play", t("play"), playOrStop, "", { "aria-pressed": String(Boolean(now.playing)), disabled: !may || !whole.card }),
      paused() !== null && !recording ? button(t("record_on"), startRecording, "record", { symbol: "record", disabled: !may || !whole.card })
        : small("record", t(recording ? "record_stop" : "record"), startRecording, "record", { "aria-pressed": String(recording), disabled: !may || !whole.card })),
    clock,
    h("div", { className: "group" }, small("loop", t("loop"), () => toggleLoop("looped"), "", { "aria-pressed": String(whole.desk.looped), disabled: !may || recording }), small("punch", t("punch"), () => toggleLoop("punch"), "", { "aria-pressed": String(whole.desk.punch), disabled: !may || recording }),
      small("click", t("click"), () => setDesk({ click: !whole.desk.click }), "", { "aria-pressed": String(whole.desk.click), disabled: !may || recording })),
    mayTalk() && talkButton(),
    h("div", {}, choice(t("count_in"), [0, 1, 2, 4].map((count) => [count, t(`count_in_${count}`)]), whole.desk.count_in, (value) => setDesk({ count_in: Number(value) }), { disabled: !may || recording })),
    button(ltr(`${project().tempo} BPM · ${project().beats}/4`), tempoDialog, "quiet", { disabled: !engineer(), title: t("tempo_change") }),
    h("div", { className: "main-meter" }, meter(() => now.mix?.[0] ?? 0), meter(() => now.mix?.[1] ?? 0))] : [], { role: "group", "aria-label": t("transport") });
}

// The microphone in the control room is open only while a finger, the mouse or a key holds the button. The page says so
// again every second; without that the studio closes it by itself.
const mayTalk = () => is("engineer") && whole.phones.talk !== null && Boolean(whole.card);
function speak(by) {
  if (speaking) return;
  speaking = { by, timer: setInterval(() => touch({ talk: true }), 1000) };
  touch({ talk: true });
}
function beSilent(by = speaking?.by) {
  if (!speaking || by !== speaking.by) return;
  clearInterval(speaking.timer);
  speaking = null;
  touch({ talk: false });
}
for (const name of ["pointerup", "pointercancel"]) addEventListener(name, (event) => beSilent(event.pointerId));
addEventListener("keyup", (event) => beSilent(event.code));
addEventListener("blur", () => beSilent());
document.addEventListener("visibilitychange", () => { if (document.hidden) beSilent(); });

function talkButton() {
  const holds = (event) => ["Space", "Enter"].includes(event.code);
  const element = h("button", { type: "button", className: "talk", title: t("talk_hold"), "aria-label": t("talk_hold"), "aria-pressed": String(Boolean(now.talking)),
    onpointerdown: (event) => { if (!event.button) speak(event.pointerId); }, oncontextmenu: (event) => event.preventDefault(),
    onkeydown: (event) => { if (holds(event)) { event.preventDefault(); if (!event.repeat) speak(event.code); } }, onkeyup: (event) => { if (holds(event)) event.preventDefault(); },
    // A screen reader cannot hold: it opens the microphone, and closes it the next time.
    onclick: (event) => { if (event.detail) return; if (speaking) beSilent(); else speak("click"); } }, icon("mic"), t("talk"));
  return follow(element, () => setPressed(element, Boolean(now.talking)));
}

function tempoDialog() {
  const taps = [];
  const tempo = h("input", { name: "tempo", type: "number", className: "ltr", min: 30, max: 300, step: "any", value: project().tempo, required: true });
  const box = dialog(t("tempo_change"), form([h("div", { className: "columns" }, field(t("tempo"), tempo), field(t("beats"), h("select", { name: "beats" }, barChoices(project().beats)))),
    h("div", { className: "actions" }, button(t("tempo_tap"), () => {
      const time = performance.now();
      if (taps.length && time - taps.at(-1) > 2500) taps.length = 0;
      taps.push(time);
      if (taps.length > 2) tempo.value = (60000 * (taps.length - 1) / (time - taps[0])).toFixed(1);
    })), h("p", { className: "muted" }, t("tempo_help"))], t("tempo_change"), async (data) => { await ask("do", { do: "tempo", tempo: Number(data.get("tempo")), beats: Number(data.get("beats")) }); box.close(); }));
}

// ---------------------------------------------------------------- the keyboard of the computer

const SHORTCUTS = [["Space", "play"], ["R", "record"], ["P", "pause"], ["Home", "to_start"], ["S", "split"], ["Delete", "clip_remove"], ["Ctrl + Z", "undo"], ["Ctrl + Shift + Z", "redo"], ["L", "loop"], ["C", "click"], ["T", "talk_hold"], ["+ −", "zoom_in"], ["← →", "shortcut_arrows"], ["↑ ↓", "shortcut_pitch"], ["Alt", "shortcut_alt"]];
addEventListener("keydown", (event) => {
  if (!me || !project() || document.querySelector("dialog") || event.target.closest?.("input:not([type=range], [type=checkbox]), select, textarea")) return;
  const command = event.ctrlKey || event.metaKey, letters = page === "song" || page === "projects";
  if (event.code === "KeyZ" && command) { event.preventDefault(); undo(event.shiftKey); return; }
  if (event.code === "KeyY" && command) { event.preventDefault(); undo(true); return; }
  if (command || event.altKey) return;
  if (event.code === "Space" && !event.target.closest?.("button, a, summary, input:not([type=range])")) { event.preventDefault(); if (!event.repeat) playOrStop(); return; }
  if (event.code === "KeyT" && ["song", "mixer"].includes(page) && mayTalk()) { event.preventDefault(); if (!event.repeat) speak(event.code); return; }
  if (page !== "song" || event.target.closest?.("input[type=range]")) return;
  const step = beatFrames() * (event.shiftKey ? 1 : project().beats);
  const keys = { KeyR: startRecording, KeyP: pauseRecording, Home: toStart, KeyS: splitHere, Delete: removeClip, Backspace: removeClip, KeyL: () => is("musician") && toggleLoop("looped"), KeyC: () => is("musician") && !recording && setDesk({ click: !whole.desk.click }),
    Equal: () => zoomAround(inSeconds(position()), 1.5), NumpadAdd: () => zoomAround(inSeconds(position()), 1.5), Minus: () => zoomAround(inSeconds(position()), 1 / 1.5), NumpadSubtract: () => zoomAround(inSeconds(position()), 1 / 1.5),
    ArrowLeft: () => putCursor(Math.ceil(cursor / step - 1.001) * step), ArrowRight: () => putCursor(Math.floor(cursor / step + 1.001) * step) };
  if (letters && keys[event.code]) { event.preventDefault(); keys[event.code](); }
});
