"use strict";
// A rhythm in notes: its parts, their tracks and every note, as a KORG writes a style into a MIDI file. Nothing here makes
// music by itself, so a part that is missing stays missing. What is changed is kept as a new file.
// The notes that were played in a recording open here too. They have one part, which stands on the bars of the song, and
// they go back into the song.

let score = null;            // what is open: {now, title, name, from, home, taken, part, channel, picked, back, ahead, last, kept, quiet, alone, folded, view, down, turn}
                             // taken: the recording that the notes are from, {track, take, begin, first, voices, now}
let heardPart = null;        // what is heard now: {context, part, span, source, loud, began, offset, round, clock}
let hearAgain;               // it follows the last change a moment later
let scoreTool = "pen";
let scoreGrid = 4;           // so many steps in a quarter note, or 0
let scoreAll = true;         // the sound and the level of a track are set for all parts
let scoreStrength = 100;     // of the next note
let scoreBoxes = [];         // where every note was drawn: {note, x, y, wide, tall}
let scoreFrame = null;       // what a hand draws around notes
let scoreCopied = null;      // {notes, part, channel, long}

// The channels of a KORG's tracks, in the order in which it shows them, and the elements of its styles.
const TRACKS = new Map([[10, "DRUM"], [11, "PERC"], [9, "BASS"], [12, "ACC 1"], [13, "ACC 2"], [14, "ACC 3"], [15, "ACC 4"], [16, "ACC 5"]]);
const ELEMENTS = ["i1", "i2", "v1", "v2", "v3", "v4", "f1", "f2", "e1", "e2"];
const ELEMENT_WORDS = { i: "part_intro", f: "part_fill", b: "part_break", e: "part_ending" };
const FINE = [["1/4", 1], ["1/8", 2], ["1/8 T", 3], ["1/16", 4], ["1/16 T", 6], ["1/32", 8], ["1/32 T", 12]];
const METERS = ["2/4", "3/4", "4/4", "5/4", "6/4", "3/8", "5/8", "6/8", "7/8", "9/8", "10/8", "12/8"];
const LONGEST_PART = 32;     // bars, as KORG's manuals say
const SCORE_KEYS = [["Space", "score_listen"], ["B", "score_key_tool"], ["← →", "score_key_side"], ["↑ ↓", "score_key_pitch"], ["Enter", "score_key_add"], ["Delete", "score_key_remove"], ["Q", "score_snap"], ["Ctrl + A", "score_key_all"], ["Ctrl + C, X, V", "score_key_copy"], ["Ctrl + D", "score_key_again"], ["Ctrl + S", "score_save"], ["Alt", "score_key_free"]];
const chordsOf = (element) => element[0] === "v" ? 6 : 2; // so many chord variations has an element
const CONTROLS = { 1: "Modulation", 2: "Breath", 7: "Volume", 10: "Pan", 11: "Expression", 16: "Ribbon", 64: "Damper", 71: "Resonance", 74: "Cutoff", 91: "Reverb", 93: "Chorus" };
const READ = [1, 2, 7, 10, 11, 12, 13, 16, 64, 71, 74, 80, 81, 82]; // what a KORG reads of them in a style. The studio writes 7 as 11

const isDrums = (channel) => channel === 10 || channel === 11;
const trackName = (channel) => TRACKS.get(channel) ?? t("score_channel", channel);
const scorePart = () => score.now.parts[score.part];
const isUnsaved = () => Boolean(score) && score.now !== score.kept;
const barOf = ({ meter: [beats, whole] }) => score.now.division * 4 * beats / whole;
const stepOf = () => scoreGrid ? score.now.division / scoreGrid : 1;
/** The nearest line of the grid, or the one before or after. What is on one already stays there. */
function onGrid(tick, round = Math.round) {
  const step = stepOf(), near = Math.round(tick / step);
  return Math.round((Math.abs(near * step - tick) <= 0.5 ? near : round(tick / step)) * step);
}

/** "v2cv1" is the first chord variation of the second variation. */
function placeOf(name) {
  const [, element, chord] = /^([a-z][1-9])cv([1-9])$/.exec(name) ?? [];
  return element ? { element, chord: Number(chord) } : null;
}
const elementName = ([kind, number]) => kind === "v" ? `${t("part_one").replace(/\s*1$/, "")} ${number}` : ELEMENT_WORDS[kind] ? `${t(ELEMENT_WORDS[kind])} ${number}` : `${kind}${number}`;
function partName({ name }) {
  const place = placeOf(name);
  if (!place) return name || t("score_nameless");
  const more = place.chord > 1 || score.now.parts.some((part) => part.name !== name && placeOf(part.name)?.element === place.element);
  return `${elementName(place.element)}${more ? ` · CV${place.chord}` : ""}`;
}
/** What a drum is called by General MIDI, or the name of a key. */
const soundName = (channel, key) => isDrums(channel) ? DRUM_NAMES[key]?.[Object.keys(LANGUAGES).indexOf(language)] ?? keyName(key) : tunedName(key);
/** The name of a key, with its quarter tone where the keys of the studio have one. */
function tunedName(key) {
  const { taken } = score, { tuning, transpose } = whole.keys, cents = taken?.now ? tuning[((key - transpose) % 12 + 12) % 12] : taken?.voices[0]?.[1].tuning[key % 12];
  return Math.round((cents ?? 0) / 50) ? keyName(key).replace(noteName(key), pitchName(key * 100 + cents)) : keyName(key);
}

// ---------------------------------------------------------------- opening, changing, taking back

/** Whoever has changed what is open is asked before it is gone. */
const leaveScore = (go) => isUnsaved() ? confirmed(t("score_lose", score.title), t(score.taken ? "notes_lose_help" : "score_lose_help"), t("score_lose_do"), go) : go();
/** read: gives what is to be open now, as the studio has it. */
const openAs = (read) => leaveScore(async () => {
  try {
    const next = await read();
    hushScore();
    score = { from: null, part: 0, channel: 10, picked: [], back: [], ahead: [], last: null, kept: next.now, quiet: [], alone: [], folded: [true, false], view: null, down: null, turn: 0, ...next };
    score.channel = channelsOf().find((channel) => countOf(channel)) ?? score.channel;
    show("score");
  } catch (error) { toast(error.message); }
});
/** Opens a rhythm: a MIDI file, or a rhythm of the studio. */
const openScore = (name, asked, from = null) => openAs(async () => {
  const now = await ask("rhythm", asked);
  return { now, title: name, name: from ? nextName(name) : name, from, home: ["keys", "korg"].includes(page) ? page : "library", part: Math.max(0, now.parts.findIndex((part) => part.name.startsWith("v"))) };
});
/** Opens the notes of a recording. clip: where it is heard, when that is at more than one place. */
async function openTaken(track, take, clip) {
  if (score?.taken?.take === take && isUnsaved()) return show("score");
  await openAs(async () => {
    const { score: now, first, begin, voices } = await ask(takenAt({ track, take, clip }), { do: "open" });
    return { now, title: takenTitle(track, take), home: "song", taken: { track, take, begin, first, voices, now: false }, channel: 1, view: "first" };
  });
}
const takenTitle = (track, take) => `${inOrder(`\u2068${trackOf(track).name}\u2069`)} · ${takeName(trackOf(track), take)}`;
/** Where the studio is asked about them. begin: they stay on the bars on which they were opened, also when the song has changed.
    before: the takes that this one was made of. The song may have gone a step back since then. */
function takenAt({ track, take, clip, begin, before = [] }) {
  const there = [take, ...before].find((id) => trackOf(track)?.takes.some((other) => other.id === id)) ?? take;
  return `notes?${new URLSearchParams(Object.entries({ track, take: there, clip, begin }).filter(([, value]) => value !== undefined))}`;
}
async function openNotes(item) {
  if (score?.from === item.id) return show("score");
  const response = await fetch(`/api/library/${item.id}`).catch(() => null);
  if (!response?.ok) return toast(t("connection_lost"));
  await openScore(item.about.name, { do: "open", data: [...new Uint8Array(await response.arrayBuffer())] }, item.id);
}
addEventListener("beforeunload", (event) => { if (me && isUnsaved()) event.preventDefault(); });

/** Every state is kept whole: what did not change is the same object in all of them. kind: the same word soon after is one
    step, and so is the same number, which one movement of a hand has. */
function setScore(kind, change) {
  const time = Date.now(), { back, last } = score;
  if (last?.kind !== kind || typeof kind === "string" && time - last.time > 800) back.push(scoreState());
  if (back.length > 200) back.shift();
  Object.assign(score, { ahead: [], last: { kind, time }, turn: score.turn + 1 }, change);
  showScore(true);
}
const scoreState = () => ({ now: score.now, part: score.part, channel: score.channel, picked: score.picked });
function stepScore(again) {
  const [from, to] = again ? [score.ahead, score.back] : [score.back, score.ahead];
  if (!from.length) return;
  to.push(scoreState());
  Object.assign(score, from.pop(), { last: null, turn: score.turn + 1 });
  showScore(true);
  // A file that came in may have left the picture at quite another height.
  if (!areSeen() && countOf(score.channel)) seeNote(score.picked[0] ?? notesOf()[0]);
}
function showScore(changed = false) {
  refresh();
  drawScore();
  if (!changed || !heardPart) return;
  clearTimeout(hearAgain);
  hearAgain = setTimeout(() => { if (heardPart) hearPart(); }, 250);
}

const withParts = (change, now = score.now) => ({ ...now, parts: now.parts.map(change) });
const withPart = (change, now = score.now) => withParts((part, index) => index === score.part ? { ...part, ...change } : part, now);
/** The rhythm with other notes in the place of these ones, which are chosen then. change: gives the new one, or null. */
function replaced(notes, change, now = score.now) {
  const made = new Map(notes.map((note) => [note, change(note)]));
  return { now: withPart({ notes: now.parts[score.part].notes.flatMap((note) => !made.has(note) ? [note] : made.get(note) ? [made.get(note)] : []) }, now), picked: [...made.values()].filter(Boolean) };
}
const changePicked = (kind, change) => { if (score.picked.length) setScore(kind, replaced(score.picked, change)); };
const removePicked = (kind = "remove") => changePicked(kind, () => null);

/** Another part or another track is looked at. That is no change of the rhythm. */
function lookAtScore(change) {
  Object.assign(score, { picked: [], turn: score.turn + 1 }, "part" in change && change.part !== score.part ? { view: null } : {}, "channel" in change && change.channel !== score.channel ? { down: null } : {}, change);
  if (heardPart && heardPart.part !== score.part) hearPart(true);
  showScore();
}

/** All the tracks of a KORG, and what else plays in this rhythm. Of a recording only what plays in it, the hands first. */
function channelsOf() {
  const used = new Set(score.now.parts.flatMap((part) => part.notes.map((note) => note[1])));
  if (score.taken) used.add(score.channel);
  const others = [...used].filter((channel) => !TRACKS.has(channel)).sort((one, two) => one - two);
  return score.taken ? [...others, ...[...TRACKS.keys()].filter((channel) => used.has(channel))] : [...TRACKS.keys(), ...others];
}
const countOf = (channel, part = scorePart()) => part.notes.reduce((sum, note) => sum + (note[1] === channel), 0);
const notesOf = (channel = score.channel) => scorePart().notes.filter((note) => note[1] === channel);

function moveNotes(ticks, steps, kind) {
  const { picked } = score, { long } = scorePart(), [first, last, low, high] = [Math.min(...picked.map((note) => note[0])), Math.max(...picked.map((note) => note[0])), Math.min(...picked.map((note) => note[2])), Math.max(...picked.map((note) => note[2]))];
  const [by, up] = [Math.max(-first, Math.min(long - 1 - last, ticks)), Math.max(-low, Math.min(127 - high, steps))];
  if (picked.length && (by || up)) changePicked(kind, ([at, channel, key, strength, wide]) => [at + by, channel, key + up, strength, wide]);
}
/** Every note goes to the nearest line of the grid: the chosen ones, or all of the track. */
function snapNotes() {
  const { long } = scorePart(), some = score.picked.length > 0, notes = some ? score.picked : notesOf();
  if (!scoreGrid) return toast(t("score_snap_none"));
  const { now, picked } = replaced(notes, ([at, ...more]) => [Math.min(onGrid(at), onGrid(long - 1, Math.floor)), ...more]);
  setScore("snap", { now, picked: some ? picked : [] });
}
function copyNotes(cut = false) {
  const { picked, part, channel } = score;
  if (!picked.length) return;
  const beat = score.now.division * 4 / scorePart().meter[1], first = Math.floor(Math.min(...picked.map((note) => note[0])) / beat) * beat;
  scoreCopied = { notes: picked, part, channel, long: Math.max(beat, Math.ceil((Math.max(...picked.map((note) => note[0] + 1)) - first) / beat) * beat) };
  toast(t("score_copied", picked.length));
  if (cut) removePicked("cut"); else refresh();
}
/** At the same place in another part or track, and after itself where it stands already. */
function pasteNotes(copied = scoreCopied) {
  if (!copied) return;
  const { long, notes } = scorePart(), there = new Set(notes.map(([at, channel, key]) => `${at} ${channel} ${key}`)), as = (by) => copied.notes.map(([at, , ...more]) => [at + by, score.channel, ...more]).filter(([at]) => at < long);
  let by = 0;
  while (as(by).some(([at, channel, key]) => there.has(`${at} ${channel} ${key}`))) by += copied.long;
  const picked = as(by);
  if (!picked.length) return toast(t("score_paste_none"));
  setScore(`paste${by}`, { now: withPart({ notes: [...notes, ...picked] }), picked });
}

// ---------------------------------------------------------------- listening

const isSilent = (channel) => score.alone.length ? !score.alone.includes(channel) : score.quiet.includes(channel);
/** first: the step of a recording with which the part begins. */
const askPart = (part, silent, first) => { const { now, taken } = score, asked = { do: "hear", score: { ...now, parts: [part] }, silent }; return taken ? askSound(takenAt(taken), { ...asked, first, now: taken.now }) : askSound("rhythm", asked); };
/** What is heard: the whole part, or the bars of a recording that are seen now, for a minute at most. */
function heardSpan(place) {
  const part = scorePart(), bar = barOf(part);
  if (!score.taken) return { begin: 0, long: part.long };
  const { left, right, from, scale } = scoreArea(), end = Math.round((from + (right - left) / scale) / bar), most = Math.max(1, Math.floor(60 / (bar / score.now.division * 60 / score.now.tempo)));
  const first = Math.min(part.long / bar - 1, place === undefined ? Math.round(from / bar) : Math.floor(place / bar));
  return { begin: first * bar, long: Math.max(1, Math.min(end - first, most)) * bar };
}
/** These bars as a part of their own. What still sounds from before is in it, and what its channels were told before. */
function cutPart({ begin, long }) {
  const part = scorePart(), end = begin + long, told = new Map(), after = [];
  if (!begin && long === part.long) return part;
  for (const [at, bytes] of [...part.rest].sort((one, two) => one[0] - two[0])) {
    if (at <= begin) told.set(bytes[0] >> 4 === 11 ? bytes.slice(0, 2).join() : bytes[0], [0, bytes]); else if (at < end) after.push([at - begin, bytes]);
  }
  const notes = part.notes.filter(([at, , , , wide]) => at < end && at + wide > begin).map(([at, channel, key, strength, wide]) => [Math.max(0, at - begin), channel, key, strength, Math.min(end, at + wide) - Math.max(begin, at)]);
  return { ...part, long, notes, rest: [...told.values(), ...after], tempi: [] };
}
function bufferOf(context, { sides, frames, rate }) {
  const buffer = context.createBuffer(sides.length, frames, rate);
  sides.forEach((side, index) => buffer.copyToChannel(side, index));
  return buffer;
}
/** The seconds from the beginning of a part to a place in it, and back: its tempo may change on the way. */
function timesIn({ tempi }, { tempo, division }) {
  const turns = [{ at: 0, time: 0, pace: 60 / tempo / division }];
  for (const [at, next] of [...tempi].sort((one, two) => one[0] - two[0])) {
    const last = turns.at(-1);
    turns.push({ at, time: last.time + (at - last.at) * last.pace, pace: 60 / next / division });
  }
  const from = (what, value) => turns.findLast((turn) => turn[what] <= value) ?? turns[0];
  return { time: (tick) => { const { at, time, pace } = from("at", tick); return time + (tick - at) * pace; }, tick: (seconds) => { const { at, time, pace } = from("time", seconds); return at + (seconds - time) / pace; } };
}
/** Where the part is that is heard, in steps of the file, or null. */
function heardTick(time = heardPart?.context.currentTime) {
  if (!heardPart?.source) return null;
  const { began, offset, round, clock, from } = heardPart, seconds = time - began + offset;
  return { tick: from + clock.tick(Math.max(0, seconds) % round), first: seconds < round };
}

function hushScore() {
  clearTimeout(hearAgain);
  if (!heardPart) return;
  const { context, loud } = heardPart;
  heardPart = null;
  loud?.gain.setTargetAtTime(0, context.currentTime, 0.02);
  setTimeout(() => context.close(), 150);
  drawScore();
}
/** The part goes round. What is changed meanwhile comes in at the same place. fresh: another part, from its beginning or
    from a place in it. */
async function hearPart(fresh = false, place) {
  if (!heardPart) {
    hush();
    hushSample();
    heardPart = { context: deviceSound(48000), source: null };
    fresh = true;
  }
  const mine = heardPart, ticket = mine.ticket = {}, span = mine.span = score.taken && !fresh ? mine.span : heardSpan(place), part = cutPart(span), clock = timesIn(part, score.now);
  mine.part = score.part;
  refresh();
  drawScore();
  try {
    const sound = await askPart(part, channelsOf().filter(isSilent).reduce((bits, channel) => bits | 1 << channel - 1, 0), span.begin);
    if (heardPart !== mine || mine.ticket !== ticket) return;
    const { context } = mine, source = context.createBufferSource(), loud = context.createGain(), round = sound.around[0] / sound.rate, at = context.currentTime + 0.02;
    const { tick, first } = fresh || !mine.source ? { tick: place ?? span.begin, first: true } : heardTick(at);
    source.buffer = bufferOf(context, sound);
    Object.assign(source, { loop: true, loopStart: round, loopEnd: round * 2 });
    source.connect(loud).connect(context.destination);
    loud.gain.setValueAtTime(tick === span.begin ? 1 : 0, at);
    loud.gain.linearRampToValueAtTime(1, at + 0.008);
    // What rang over the end of the part goes on ringing.
    const offset = clock.time(tick - span.begin) % round + (first ? 0 : round);
    source.start(at, offset);
    mine.loud?.gain.setTargetAtTime(0, at, 0.004);
    mine.source?.stop(at + 0.05);
    Object.assign(mine, { source, loud, began: at, offset, round, clock, from: span.begin });
    if (!mine.followed) { mine.followed = true; followScore(); }
  } catch (error) {
    if (heardPart !== mine) return;
    hushScore();
    toast(error.message);
  }
  refresh();
}
const toggleScore = () => { if (heardPart) { hushScore(); refresh(); } else hearPart(); };

/** One note alone, for whoever writes it. Not over the part. */
async function tryNote(key, strength = scoreStrength) {
  if (heardPart) return;
  const { division } = score.now, { channel } = score, context = tryNote.context = deviceSound(48000, tryNote.context), rest = scorePart().rest.filter(([at, [status, which]]) => !at && (status & 15) === channel - 1 && (status >= 0xC0 || [7, 11].includes(which)));
  try {
    const sound = await askPart({ name: "", meter: scorePart().meter, long: division, notes: [[0, channel, key, strength, Math.round(division * 0.8)]], rest, tempi: [] }, 0, score.taken && Math.round(scoreArea().from)), source = context.createBufferSource();
    if (heardPart) return;
    source.buffer = bufferOf(context, sound);
    source.connect(context.destination);
    source.start();
  } catch (error) { toast(error.message); }
}

function followScore() {
  if (!heardPart || page !== "score") return;
  // Of a recording only what was seen is heard, so the picture stays.
  placeScoreLine(heardPart.part === score.part ? heardTick()?.tick : undefined, !score.taken);
  requestAnimationFrame(followScore);
}
/** With the notes of a recording the line shows where the song is, as long as nothing is heard here. */
function moveScoreLine(follows = now.playing) {
  if (page !== "score" || !score || heardPart) return;
  const { taken, now: { tempo, division } } = score;
  placeScoreLine(taken && project() ? position() / (project().rate * 60 / tempo / division) - taken.first * barOf(scorePart()) : undefined, follows);
}
/** tick: the step at which the line stands. The picture goes along if it may, unless a hand is on it. */
function placeScoreLine(tick, follows) {
  const { line } = scorePage, on = tick >= 0 && tick <= scorePart().long, { left, right, scale, from, top } = scoreArea(), x = left + (tick - from) * scale;
  if (on && follows && score.view && !scorePage.down && (x > right || x < left - 1)) return lookScore(tick, score.down);
  line.hidden = !on || x < left - 1 || x > right;
  Object.assign(line.style, { left: `${x}px`, top: `${top}px` });
}

// ---------------------------------------------------------------- the page

function scorePage() {
  if (!score) return libraryPage();
  const canvas = h("canvas", { tabIndex: 0, role: "application", "aria-label": t("score_picture"), onpointerdown: scorePressed, onwheel: scoreWheel, onkeydown: scoreKey,
    onpointermove: (event) => { if (!event.buttons) canvas.style.cursor = scoreCursor(event); } });
  const line = h("div", { className: "playhead", hidden: true });
  Object.assign(scorePage, { canvas, line });
  new ResizeObserver(drawScore).observe(canvas);
  follow(line, moveScoreLine);
  const at = () => [score.turn, score.part, score.channel, language, me.role], { taken, home } = score;
  if (taken && is("musician")) readInstruments();
  return [pageHead(taken ? score.title : h("bdi", {}, score.title), button(t(home === "library" ? "sample_back" : `score_back_${home}`), () => show(home), "", home === "korg" ? {} : { symbol: home === "song" ? "studio" : home }), !taken && button(t("korg_file_open"), scoreForKorg, "", { symbol: "korg" }),
    is("engineer") && part("span", "", () => Boolean(score.busy), () => button(t(scoreDoes()), sendScore, "main", { disabled: Boolean(score.busy) }))),
  h("div", { className: `score${taken ? " taken" : ""}` },
    part("div", "toolbar", () => [Boolean(heardPart), score.back.length > 0, score.ahead.length > 0, scoreTool, scoreGrid, score.folded, isDrums(score.channel), score.now.tempo, language], scoreBar),
    !taken && part("div", "score-parts", () => [score.now.parts.map((part) => part.name), score.part, language], scoreParts),
    h("div", { className: "score-body" },
      part("div", "score-tracks", () => [channelsOf().map((channel) => countOf(channel)), score.channel, score.quiet, score.alone, score.part, language], () => taken && channelsOf().length < 2 ? [] : scoreTracks(), { role: "group", "aria-label": t(taken ? "notes_channels" : "score_tracks") }),
      h("div", { className: "roll" }, h("div", { className: "about" }, part("span", "said", () => [...at(), scoreTool, score.picked], scoreSaid, { role: "status" }), part("div", "tools", () => [Math.min(score.picked.length, 1), Boolean(scoreCopied), isDrums(score.channel), language], scoreTools)),
        h("div", { className: "notes" }, canvas, line))),
    h("div", { className: "strip" },
      h("section", {}, taken && part("div", "part", () => [score.taken, whole.keys.sound, whole.keys.own, instruments, language], takenSound), !taken?.voices.length && [part("div", "part", at, scoreTrackHead), part("div", "", () => [score.part, score.channel, levelOfTrack()?.which, language], scoreLevel)], part("div", "part", at, scoreTrackMore)),
      !taken && part("section", "", at, scorePartFields), part("section", "", () => [score.busy, score.kept === score.now, language, me.role], taken ? takenSong : scoreKeeping), taken && part("section", "", () => language, takenFile)))];
}
/** What the button of the page does, and what it says: a rhythm goes into the library, and the notes of a recording into the song. */
const scoreDoes = () => score.busy ? score.taken ? "notes_putting" : "sample_keeping" : score.taken ? "notes_put" : "score_save";
const sendScore = () => score.taken ? putTaken() : keepScore();

/** The whole rhythm gets faster or slower. An ending that slows down does it by as much as before. */
function setTempo(value) {
  const tempo = Math.round(Number(value) * 100) / 100, times = tempo / score.now.tempo;
  if (!(tempo >= 20 && tempo <= 400)) return refresh();
  setScore("tempo", { now: { ...withParts((part) => part.tempi.length ? { ...part, tempi: part.tempi.map(([at, old]) => [at, Math.max(10, Math.min(500, Math.round(old * times * 100) / 100))]) } : part), tempo } });
}
function scoreBar() {
  const drums = isDrums(score.channel), kind = drums ? 0 : 1, zoom = (symbol, words, action) => small(symbol, t(words), action, "small");
  const tool = (name, symbol) => h("button", { type: "button", className: "small", title: t(`score_${name}_help`), "aria-pressed": String(scoreTool === name), onclick: () => { scoreTool = name; showScore(); } }, icon(symbol), t(`score_${name}`));
  return [button(t(heardPart ? "sample_stop" : score.taken ? "notes_listen" : "score_listen"), toggleScore, "", { symbol: heardPart ? "stop" : "play" }),
    !score.taken && h("label", { className: "toolbar" }, t("tempo"), h("input", { type: "number", className: "ltr bank", min: 20, max: 400, step: "any", value: Math.round(score.now.tempo * 100) / 100, onchange: (event) => setTempo(event.target.value) })),
    h("div", { className: "toolbar", role: "group", "aria-label": t("score_tool") }, tool("pen", "edit"), tool("choose", "choose")),
    h("label", { className: "toolbar" }, t("score_grid"), choice(t("score_grid"), [...FINE.map(([name, steps]) => [steps, leftward(name)]), [0, t("score_grid_none")]], scoreGrid, (steps) => { scoreGrid = Number(steps); showScore(); })),
    check(t("score_fold"), score.folded[kind], (on) => { score.folded = score.folded.map((old, index) => index === kind ? on : old); score.down = null; showScore(); }),
    h("span", { className: "space" }), h("div", { className: "toolbar" }, stepButtons(score, stepScore), zoom("zoomout", "zoom_out", () => zoomScore(1 / 2)), zoom("zoomin", "zoom_in", () => zoomScore(2)), button(t(score.taken ? "notes_whole" : "score_whole"), () => { score.view = null; drawScore(); }, "small"))];
}

/** The parts in the order of a style, and what has no place there after them. Below them, the chord variations of the chosen one. */
function scoreParts() {
  const places = score.now.parts.map((part, index) => ({ part, index, place: placeOf(part.name) })), order = (element) => (ELEMENTS.indexOf(element) + 1 || 99) * 100;
  places.sort((one, two) => (one.place ? order(one.place.element) + one.place.chord : 1e5 + one.index) - (two.place ? order(two.place.element) + two.place.chord : 1e5 + two.index));
  const { place } = places.find(({ index }) => index === score.part), of = (element) => places.filter((other) => other.place?.element === element);
  const choose = (label, index, pressed) => h("button", { type: "button", "aria-pressed": String(pressed), onclick: () => lookAtScore({ part: index }) }, h("bdi", {}, label));
  const chords = place ? of(place.element) : [];
  return [h("div", { className: "sounds", role: "group", "aria-label": t("parts") }, [...new Set(places.filter((other) => other.place).map((other) => other.place.element))].map((element) => choose(elementName(element), of(element)[0].index, place?.element === element)),
    places.filter((other) => !other.place).map(({ part, index }) => choose(partName(part), index, index === score.part)), button(t("score_part_new"), newPart, "quiet", { symbol: "plus" })),
  chords.length > 1 && h("div", { className: "sounds", role: "group", "aria-label": "Chord Variation" }, h("span", { className: "muted" }, ltr("Chord Variation")), chords.map((other) => choose(`CV${other.place.chord}`, other.index, other.index === score.part)))];
}

function scoreTracks() {
  const flip = (list, channel) => list.includes(channel) ? list.filter((other) => other !== channel) : [...list, channel];
  const toggle = (letter, name, list, channel) => h("button", { type: "button", className: name, title: t(name), "aria-label": `${t(name)}: ${trackName(channel)}`, "aria-pressed": String(score[list].includes(channel)), onclick: () => { score[list] = flip(score[list], channel); showScore(true); } }, letter);
  return channelsOf().map((channel) => h("div", { className: `score-track ${channel === score.channel ? "chosen" : ""}` },
    h("button", { type: "button", className: "name", "aria-pressed": String(channel === score.channel), onclick: () => lookAtScore({ channel }) }, h("bdi", {}, trackName(channel)), h("span", { className: "muted numbers" }, countOf(channel) || "")),
    h("div", { className: "switches" }, toggle("M", "mute", "quiet", channel), toggle("S", "solo", "alone", channel))));
}

/** The first bar that is seen: a part begins with 1, and a recording where it stands in the song. */
const firstBar = () => (score.taken?.first ?? 0) + 1;
/** The place in the part, as a KORG counts it: the bar, the beat, and the steps after it. */
function tickName(tick) {
  const { meter: [, whole] } = scorePart(), beat = score.now.division * 4 / whole, bar = barOf(scorePart()), left = Math.round(tick % bar % beat * 384 / score.now.division);
  return ltr(`${Math.floor(tick / bar) + firstBar()}.${Math.floor(tick % bar / beat) + 1}${left ? `.${pad(left, 3)}` : ""}`);
}
function scoreSaid() {
  const { picked, channel } = score, [note] = picked;
  if (!note) return h("span", { className: "muted" }, t(notesOf().length || scoreTool === "pen" ? `score_${scoreTool}_help` : "score_track_empty"));
  if (picked.length > 1) return h("b", {}, t("score_count", picked.length));
  return [h("b", {}, h("bdi", {}, soundName(channel, note[2]))), isDrums(channel) && soundName(channel, note[2]) !== keyName(note[2]) && h("bdi", { className: "muted" }, keyName(note[2])), h("span", {}, tickName(note[0])), h("span", {}, t("score_strong", note[3]))];
}
/** What can be done with the chosen notes. Where there is little room, only the icons are seen. */
function scoreTools() {
  const some = score.picked.length > 0, tool = (symbol, words, action, more = {}) => h("button", { type: "button", className: "small", title: t(words), onclick: action, ...more }, icon(symbol), h("span", {}, t(words)));
  const move = (words, by) => h("button", { type: "button", className: "small", title: t(words), "aria-label": t(words), onclick: () => { moveNotes(0, by, "pitch"); if (score.picked.length === 1) tryNote(score.picked[0][2], score.picked[0][3]); } }, ltr(`${by > 0 ? "+" : "−"}${Math.abs(by)}`));
  return [some && !isDrums(score.channel) && h("div", { className: "switches ltr", role: "group", "aria-label": t("transpose") }, move("octave_down", -12), move("score_down", -1), move("score_up", 1), move("octave_up", 12)),
    some && knob(t("score_strength"), () => score?.picked[0]?.[3], (strength) => { scoreStrength = strength; changePicked("strength", ([at, channel, key, , wide]) => [at, channel, key, strength, wide]); }, { min: 1, max: 127, step: 1, text: String, disabled: false }),
    tool("snap", "score_snap", snapNotes), some && tool("copy", "score_copy", () => copyNotes()), scoreCopied && tool("paste", "score_paste", () => pasteNotes()), some && tool("remove", "score_remove", () => removePicked())];
}

// ---------------------------------------------------------------- one track

/** What a channel is told at the beginning of a part: [0xC0] is its program, and [0xB0, 0] what controller 0 says. */
function toldFirst(part, channel, [status, which]) {
  const first = Math.min(...part.notes.filter((note) => note[1] === channel).map((note) => note[0]), part.long);
  return part.rest.find(([at, bytes]) => at <= first && bytes[0] === (status | channel - 1) && (which === undefined || bytes[1] === which));
}
/** Says something else there. all: in every part in which the track has anything. */
function tellTrack(kind, wishes) {
  const { channel, part: mine } = score, mark = channel - 1;
  setScore(kind, { now: withParts((part, index) => {
    if (index !== mine && (!scoreAll || !countOf(channel, part) && !part.rest.some(([, bytes]) => (bytes[0] & 15) === mark))) return part;
    const old = wishes.map(([what]) => toldFirst(part, channel, what));
    return { ...part, rest: [...wishes.map(([[status, which], value]) => [0, which === undefined ? [status | mark, value] : [status | mark, which, value]]), ...part.rest.filter((event) => !old.includes(event))] };
  }) });
}
/** The volume of a channel, or its expression, which is what a KORG reads. */
function levelOfTrack() {
  const which = [7, 11].find((which) => toldFirst(scorePart(), score.channel, [0xB0, which])) ?? 11;
  return { which, value: toldFirst(scorePart(), score.channel, [0xB0, which])?.[1][2] ?? 127 };
}
function scoreTrackHead() {
  const { channel } = score, value = (what) => toldFirst(scorePart(), channel, what)?.[1].at(-1), known = [[0xB0, 0], [0xB0, 32], [0xC0]].map(value);
  const number = (label, index) => field(label, h("input", { type: "number", className: "ltr", min: 0, max: 127, value: known[index] ?? "", onchange: (event) => {
    const next = known.map((old, other) => other === index ? Math.max(0, Math.min(127, Math.round(Number(event.target.value)))) : old ?? 0);
    tellTrack(`sound${index}`, [[[0xB0, 0], next[0]], [[0xB0, 32], next[1]], [[0xC0], next[2]]]);
  } }));
  return [h("h3", {}, t("score_track", trackName(channel))), !score.taken && !TRACKS.has(channel) && h("p", {}, h("span", { className: "lamp wait" }, t("score_not_korg"))),
    h("div", { className: "columns three" }, number("CC 0", 0), number("CC 32", 1), number("Program", 2)), h("p", { className: "muted" }, t("score_sound_help"), " ", !score.taken && t("score_here"))];
}
const scoreLevel = () => knob(t("score_level"), () => score && levelOfTrack().value, (value) => tellTrack("level", [[[0xB0, levelOfTrack().which], value]]), { min: 0, max: 127, step: 1, text: String, disabled: false });

/** What else a channel is told, besides its sound and its level. */
function controlsOf(part, channel) {
  const start = [[0xB0, 0], [0xB0, 32], [0xC0], [0xB0, 7], [0xB0, 11]].map((what) => toldFirst(part, channel, what));
  return part.rest.filter((event) => (event[1][0] & 15) === channel - 1 && !start.includes(event));
}
/** Their names, with how often each one comes. */
function namesOfControls(events) {
  const count = new Map();
  for (const [, [status, which]] of events) {
    const name = { 10: "Poly After Touch", 12: "Program Change", 13: "After Touch", 14: "Pitch Bend" }[status >> 4] ?? `${CONTROLS[which] ? `${CONTROLS[which]} ` : ""}CC ${which}`;
    count.set(name, (count.get(name) ?? 0) + 1);
  }
  return [...count].map(([name, times]) => `${name} × ${times}`).join(", ");
}
const isRead = ([, [status, which]]) => status >> 4 === 11 ? READ.includes(which) : status >> 4 !== 10;
function scoreTrackMore() {
  const { channel, taken } = score, found = controlsOf(scorePart(), channel), unread = taken ? [] : found.filter((event) => !isRead(event));
  return [!taken && check(t("score_all"), scoreAll, (on) => { scoreAll = on; refresh(); }),
    !taken && field(t("score_move"), choice(t("score_move"), [["", t("score_move_choose")], ...[...new Set([...TRACKS.keys(), ...channelsOf()])].filter((other) => other !== channel).map((other) => [other, `${trackName(other)}${score.now.parts.some((part) => countOf(other, part)) ? " ♪" : ""}`])], "", (other) => other && swapTracks(Number(other))), t("score_move_help")),
    found.length > 0 && [h("p", { className: "muted" }, t(taken ? "notes_controls" : "score_controls", namesOfControls(found))), unread.length > 0 && h("p", { className: "muted" }, t("score_controls_not", namesOfControls(unread))),
      h("div", { className: "actions" }, button(t("score_controls_remove"), () => setScore("controls", { now: withPart({ rest: scorePart().rest.filter((event) => !found.includes(event)) }) }), "small", { symbol: "remove" }))]];
}
/** Two tracks change places in the whole rhythm, so nothing gets lost and nothing is mixed. */
function swapTracks(other) {
  const { channel } = score, to = (old) => old === channel ? other : old === other ? channel : old;
  const now = withParts((part) => ({ ...part, notes: part.notes.map((note) => to(note[1]) === note[1] ? note : [note[0], to(note[1]), ...note.slice(2)]),
    rest: part.rest.map((event) => { const [status, ...more] = event[1], next = status & 0xF0 | to((status & 15) + 1) - 1; return next === status ? event : [event[0], [next, ...more]]; }) }));
  setScore("swap", { now, channel: other, picked: [], down: null });
}

// ---------------------------------------------------------------- one part

/** A part goes to a place. Whatever stood there goes to where this one was. */
function placePart(name) {
  const mine = scorePart(), other = score.now.parts.findIndex((part) => part !== mine && part.name === name && placeOf(name));
  setScore("place", { now: withParts((part, index) => part === mine ? { ...part, name } : index === other ? { ...part, name: mine.name } : part) });
  if (other >= 0) toast(t("score_swapped", partName(score.now.parts[other])));
}
function setMeter(meter) {
  const part = scorePart(), next = meter.split("/").map(Number), bar = barOf({ meter: next });
  setScore("meter", { now: withPart({ meter: next, long: Math.round(Math.ceil(part.long / bar - 1e-9) * bar) }) });
}
/** What is cut off is gone, but it can be taken back. */
function setBars(value) {
  const part = scorePart(), bars = Math.max(1, Math.min(128, Math.round(Number(value)) || 1)), long = Math.round(bars * barOf(part)), keep = (event) => event[0] < long;
  setScore("bars", { now: withPart({ long, notes: part.notes.filter(keep), rest: part.rest.filter(keep), tempi: part.tempi.filter(keep) }), picked: [], view: null });
}
function doublePart() {
  const { long, notes, rest, tempi } = scorePart(), again = (events) => [...events, ...events.map(([at, ...more]) => [at + long, ...more])];
  const tempo = !tempi.length || tempi.some(([at]) => !at) ? [] : [[long, score.now.tempo]];
  setScore(Date.now(), { now: withPart({ long: long * 2, notes: again(notes), rest: again(rest), tempi: [...again(tempi), ...tempo].sort((one, two) => one[0] - two[0]) }), picked: [], view: null });
}
function removePart() {
  const parts = score.now.parts.filter((_, index) => index !== score.part);
  setScore(Date.now(), { now: { ...score.now, parts }, part: Math.max(0, score.part - 1), picked: [], view: null });
  if (heardPart) hearPart(true);
}
function scorePartFields() {
  const part = scorePart(), place = placeOf(part.name), bars = Math.round(part.long / barOf(part) * 100) / 100, meter = part.meter.join("/"), elements = [...ELEMENTS, ...(place && !ELEMENTS.includes(place.element) ? [place.element] : [])];
  const chords = place && Array.from({ length: Math.max(chordsOf(place.element), place.chord) }, (_, index) => [index + 1, `CV${index + 1}`]);
  return [h("h3", {}, h("bdi", {}, partName(part))), h("div", { className: "columns" },
    field(t("score_place"), choice(t("score_place"), [["", t("score_no_place")], ...elements.map((element) => [element, elementName(element)])], place?.element ?? "", (element) => placePart(element ? `${element}cv${Math.min(chordsOf(element), place?.chord ?? 1)}` : partName(part)))),
    place ? field(ltr("Chord Variation"), choice("Chord Variation", chords, place.chord, (chord) => placePart(`${place.element}cv${chord}`)))
      : field(t("score_part_name"), h("input", { value: part.name, maxLength: 40, dir: "auto", onchange: (event) => placePart(event.target.value.trim()) })),
    field(t("score_meter"), choice(t("score_meter"), [...new Set([...METERS, meter])].map((name) => [name, name]), meter, setMeter)),
    field(t("score_bars"), h("input", { type: "number", className: "ltr", min: 1, max: 128, step: 1, value: bars, onchange: (event) => setBars(event.target.value) }))),
  bars > LONGEST_PART && place && h("p", {}, h("span", { className: "lamp wait" }, t("score_long"))),
  h("p", { className: "muted" }, t(place ? "score_chord_help" : "score_place_help")),
  part.tempi.length > 0 && [h("p", {}, t("score_tempi", part.tempi.length)), h("div", { className: "actions" }, button(t("score_tempi_remove"), () => setScore("tempi", { now: withPart({ tempi: [] }) }), "small", { symbol: "remove" }))],
  h("div", { className: "actions" }, button(t("score_double"), doublePart, "small", { symbol: "copy", disabled: bars > 64 }), button(t("score_part_remove"), removePart, "small danger", { disabled: score.now.parts.length < 2 }))];
}

/** A new part begins as a copy of the open one, or empty with the same sounds. Nothing is made up. */
function newPart() {
  const mine = scorePart(), taken = new Set(score.now.parts.map((part) => part.name));
  const free = ELEMENTS.flatMap((element) => Array.from({ length: chordsOf(element) }, (_, index) => `${element}cv${index + 1}`)).filter((name) => !taken.has(name));
  // First what the rhythm does not have at all, after the open part.
  const news = free.filter((name) => name.endsWith("cv1")), here = ELEMENTS.indexOf(placeOf(mine.name)?.element), first = news.find((name) => ELEMENTS.indexOf(placeOf(name).element) > here) ?? news[0] ?? free[0] ?? "";
  const called = (name) => { const { element, chord } = placeOf(name); return `${elementName(element)} · CV${chord}`; };
  const box = dialog(t("score_part_new"), form([
    field(t("score_place"), h("select", { name: "place" }, options([...free.map((name) => [name, called(name)]), ["", t("score_no_place")]], first))),
    field(t("score_part_from"), h("select", { name: "from" }, options([["copy", t("score_part_copy", partName(mine))], ["empty", t("score_part_empty")]], "copy")))], t("score_part_add"), async (data) => {
    const empty = data.get("from") === "empty", part = { ...mine, name: data.get("place"), ...(empty ? { notes: [], rest: mine.rest.filter(([at]) => !at), tempi: [] } : {}) };
    box.close();
    setScore(Date.now(), { now: { ...score.now, parts: [...score.now.parts, part] }, part: score.now.parts.length, picked: [], view: null });
    if (heardPart) hearPart(true);
  }));
}

// ---------------------------------------------------------------- keeping it, and for a KORG

async function keepScore() {
  const mine = score, { now, name, from } = score;
  if (!name.trim()) return toast(t("score_unnamed"));
  mine.busy = true;
  refresh();
  try {
    const made = await ask("rhythm", { do: "keep", score: now, name, from });
    Object.assign(mine, { kept: now, title: made.about.name, name: nextName(made.about.name), from: made.id });
    toast(t("score_kept", made.about.name));
    if (score === mine && page === "score") draw();
  } catch (error) { toast(error.message); }
  mine.busy = false;
  refresh();
}
function scoreKeeping() {
  const busy = Boolean(score.busy);
  return [h("h3", {}, t("sample_keep")), is("engineer") ? [h("form", { className: "part", onsubmit: (event) => { event.preventDefault(); keepScore(); } },
    field(t("score_name"), h("input", { value: score.name, maxLength: 100, required: true, dir: "auto", oninput: (event) => { score.name = event.target.value; } })),
    h("div", { className: "actions again" }, h("button", { type: "submit", disabled: busy }, t(busy ? "sample_keeping" : "score_save")))), h("p", { className: "muted" }, t("score_safe"))] : h("p", { className: "muted" }, t("score_keeper"))];
}

/** What comes into the file and what does not, the file itself, and the steps at the instrument. A rhythm that goes back to
    the one that it came from takes other steps, or the KORG forgets its settings. */
async function scoreForKorg() {
  let back = score.home === "korg";
  const { now } = score, name = isUnsaved() && score.name.trim() || score.title, [short] = await Promise.all([korgDo("name", { name }), korg || readKorg()]).catch((error) => { toast(error.message); return []; });
  if (!short || !korg) return;
  const placed = now.parts.filter((part) => placeOf(part.name)), names = (parts) => parts.map(partName).join(", "), away = now.parts.filter((part) => !placeOf(part.name)), silent = placed.filter((part) => !part.notes.length);
  const lost = channelsOf().filter((channel) => channel < 9 && placed.some((part) => countOf(channel, part))), long = placed.filter((part) => part.long / barOf(part) > LONGEST_PART), warn = (words) => h("p", {}, h("span", { className: "lamp wait" }, words));
  if (!placed.length) return dialog(t("korg_file_title", name), h("p", {}, problem("no_place")));
  const places = placed.map((part) => placeOf(part.name)), groups = [...new Set(places.map(({ element }) => element))].map((element) => {
    const chords = places.filter((place) => place.element === element).map(({ chord }) => `CV${chord}`);
    return `${elementName(element)}${chords.join() === "CV1" ? "" : ` (${chords.join(", ")})`}`;
  });
  dialog(t("korg_file_title", name), [h("p", {}, t("score_file_parts", groups.join(", "))), away.length > 0 && warn(t("score_file_away", names(away))), lost.length > 0 && warn(t("score_file_lost", lost.join(", "))), long.length > 0 && warn(t("score_file_long", names(long))), silent.length > 0 && warn(t("score_file_silent", names(silent))),
    part("div", "part", () => [rhythmKind, localStorage.getItem("korg-model"), language, back], () => {
      const { apart, returns, fields, steps } = rhythmWay(back);
      return [fields, returns && field(t("rhythm_goal"), choice(t("rhythm_goal"), [["new", t("rhythm_goal_new")], ["back", t("rhythm_goal_back")]], back ? "back" : "new", (goal) => { back = goal === "back"; refresh(); })), h("div", { className: "actions" }, button(t("rhythm_korg"), async () => {
        try { await keepFile("rhythm", `${short.name}.${apart ? "zip" : "mid"}`, { do: "korg", score: now, name: short.name, apart }); } catch (error) { toast(error.message); }
      }, "main", { symbol: "download" })), steps];
    })]);
  refresh();
}

// ---------------------------------------------------------------- the notes of a recording

const voiceName = ({ sound, own }) => own ? instruments?.find(({ id }) => id === own)?.name ?? t("notes_own") : t(`sound_${SOUNDS.includes(sound) ? sound : SOUNDS[0]}`);
/** With which sounds the notes are heard, here and in the song. */
function takenSound() {
  const { voices, now } = score.taken, names = [...new Set(voices.map(([, voice]) => voiceName(voice)))];
  return [h("h3", {}, t("notes_sound")), choice(t("notes_sound"), [["", names.length ? t("notes_as_played", names.join(", ")) : t("notes_nearest")], ["now", t("notes_as_now", voiceName({ sound: SOUNDS[whole.keys.sound], own: whole.keys.own }))]], now ? "now" : "", (value) => {
    score.taken = { ...score.taken, now: Boolean(value) };
    showScore(true);
  }), h("p", { className: "muted" }, t(names.length ? "notes_sound_help" : "notes_korg_help"))];
}

/** The studio plays them again. What comes out is heard in the song where the recording was. */
async function putTaken() {
  const mine = score, { now, taken } = score;
  mine.busy = true;
  refresh();
  try {
    const { take } = await ask(takenAt(taken), { do: "play", score: now, now: taken.now }), { voices } = await ask(takenAt({ ...taken, take }), { do: "open" });
    await load();
    Object.assign(mine, { kept: now, title: takenTitle(taken.track, take), taken: { ...taken, take, before: [taken.take, ...taken.before ?? []], voices, now: false }, busy: false });
    toast(t("notes_in_song"));
    if (score === mine && page === "score") draw();
  } catch (error) { toast(error.message); }
  mine.busy = false;
  refresh();
}
function takenSong() {
  return [h("h3", {}, t("notes_song")), h("p", { className: "muted" }, t("notes_safe")),
    is("engineer") ? h("div", { className: "actions again" }, button(t(scoreDoes()), sendScore, "", { disabled: Boolean(score.busy) })) : h("p", { className: "muted" }, t("notes_putter"))];
}

/** A MIDI file from another program comes in the place of these notes. It begins with the first bar that is seen here. */
async function bringTaken(file) {
  try {
    const { parts, division } = await ask("rhythm", { do: "open", data: [...new Uint8Array(await file.arrayBuffer())] }), times = score.now.division / division, { long } = scorePart(), [notes, rest] = [[], []];
    let begin = 0;
    for (const part of parts) {
      const place = (at) => Math.round((begin + at) * times);
      notes.push(...part.notes.map(([at, channel, key, strength, wide]) => [place(at), channel, key, strength, Math.max(1, place(at + wide) - place(at))]));
      rest.push(...part.rest.map(([at, bytes]) => [place(at), bytes]));
      begin += part.long;
    }
    const kept = notes.filter(([at]) => at < long);
    if (!kept.length) return toast(t("notes_file_empty"));
    setScore(Date.now(), { now: withPart({ notes: kept, rest: rest.filter(([at]) => at < long) }), channel: kept.some((note) => note[1] === score.channel) ? score.channel : kept[0][1], picked: [], view: "first", down: null });
    toast(t(kept.length < notes.length ? "notes_file_cut" : "notes_file_in", kept.length));
  } catch (error) { toast(error.message); }
}
function takenFile() {
  const file = h("input", { type: "file", accept: ".mid,.midi", hidden: true, onchange: async () => {
    const [chosen] = file.files;
    file.value = "";
    if (chosen) await bringTaken(chosen);
  } });
  return [h("h3", {}, t("notes_file")), h("p", { className: "muted" }, t("notes_file_help")), h("div", { className: "actions" },
    button(t("notes_file_out"), async () => { const { title, now, taken } = score; try { await keepFile(takenAt(taken), `${title}.mid`, { do: "file", score: now, name: title }); } catch (error) { toast(error.message); } }, "small", { symbol: "download" }),
    button(t("notes_file_bring"), () => file.click(), "small", { symbol: "upload" }), file)];
}

// ---------------------------------------------------------------- the picture

/** The keys that have a line, from the highest to the lowest: all of them, or only where something plays in this rhythm. */
function scoreRows() {
  const { channel, folded, now } = score, drums = isDrums(channel), kind = `${channel} ${folded}`, last = score.rows;
  if (last?.kind === kind && last.now === now) return last.rows;
  const all = () => Array.from({ length: 128 }, (_, index) => 127 - index);
  const seen = () => {
    const used = now.parts.flatMap((part) => part.notes.filter((note) => note[1] === channel).map((note) => note[2]));
    // A line stays while this track is open, although its last note has gone to another one.
    const before = last?.kind === kind ? last.rows : used.length ? [] : drums ? [36, 38, 39, 42, 46, 54, 60, 62, 63, 64, 70] : [48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72];
    return [...new Set([...before, ...used])].sort((one, two) => two - one);
  };
  score.rows = { kind, now, rows: folded[drums ? 0 : 1] ? seen() : all() };
  return score.rows.rows;
}

/** Where everything is: the names at the edge where people begin to read, the time beside them, and the strengths below. */
function scoreArea() {
  const { clientWidth: width, clientHeight: height } = scorePage.canvas, letters = 12 * (Number(localStorage.getItem("size")) || 1), rtl = document.documentElement.dir === "rtl", rows = scoreRows(), drums = isDrums(score.channel), { long } = scorePart();
  const names = Math.round(Math.min(width * 0.34, letters * (drums ? 11 : 4.6))), [left, right] = rtl ? [10, width - names] : [names, width - 10], top = letters + 10, bottom = height - Math.round(Math.max(40, Math.min(76, height * 0.18))), seen = bottom - top;
  // A recording is long: at first only a few bars are seen, from its first note on.
  if (score.view === "first") {
    const bar = barOf(scorePart()), begins = Math.floor(Math.min(...scorePart().notes.map((note) => note[0]), long - 1) / bar) * bar;
    score.view = { scale: (right - left) / bar / Math.max(1, Math.min(8, Math.round((right - left) / 130))), from: begins };
  }
  const tall = Math.max(matchMedia("(pointer: coarse)").matches ? 28 : 18, Math.min(30, seen / rows.length)), most = Math.max(0, rows.length * tall - seen);
  if (score.down === null) {
    // At first the middle of what plays is in the middle.
    const places = notesOf().map((note) => rows.indexOf(note[2])).filter((row) => row >= 0), middle = places.length ? (Math.min(...places) + Math.max(...places) + 1) / 2 : rows.length === 128 ? 127 - (score.channel === 9 ? 40 : 64) : 0;
    score.down = middle * tall - seen / 2;
  }
  const down = Math.max(0, Math.min(most, score.down)), least = (right - left) / long, scale = Math.max(least, score.view?.scale ?? 0), from = Math.max(0, Math.min(long - (right - left) / scale, score.view?.from ?? 0));
  return { width, height, letters, rtl, rows, drums, long, left, right, top, bottom, tall, most, down, least, scale, from };
}
function lookScore(from, down) {
  if (score.view) score.view = { ...score.view, from };
  score.down = down;
  const area = scoreArea();
  if (score.view) score.view.from = area.from;
  score.down = area.down;
  drawScore();
}
function zoomScore(factor, x) {
  const { left, right, scale, from, least } = scoreArea(), place = Math.max(left, Math.min(right, x ?? (left + right) / 2)), next = Math.min(480 / score.now.division, scale * factor);
  score.view = next <= least * 1.001 ? null : { scale: next, from: from + (place - left) / scale - (place - left) / next };
  drawScore();
}
function scoreWheel(event) {
  if (!score) return;
  const { from, scale, down } = scoreArea(), side = event.shiftKey ? event.deltaY || event.deltaX : event.deltaX;
  if (event.ctrlKey || event.metaKey || event.altKey) { event.preventDefault(); return zoomScore(Math.exp(-event.deltaY / 300), event.offsetX); }
  if (event.shiftKey || Math.abs(side) > Math.abs(event.deltaY)) lookScore(from + side / scale, down); else lookScore(from, down + event.deltaY);
  const now = scoreArea();
  // Where nothing is left to see, the wheel moves the page.
  if (now.from !== from || now.down !== down) event.preventDefault();
}

function drawScore() {
  const { canvas } = scorePage;
  if (!canvas?.isConnected || !score || page !== "score") return;
  const { context, width, height } = fit(canvas);
  if (!width) return;
  const { letters, rtl, rows, drums, long, left, right, top, bottom, tall, down, scale, from } = scoreArea(), { channel, picked } = score, mine = new Set(picked), bar = barOf(scorePart()), beat = score.now.division * 4 / scorePart().meter[1];
  const x = (tick) => left + (tick - from) * scale, inside = (x0, y0, x1, y1, draw) => { context.save(); context.beginPath(); context.rect(x0, y0, x1 - x0, y1 - y0); context.clip(); draw(); context.restore(); };
  context.font = `${letters}px Heebo, sans-serif`;
  // The lines of the keys. On a keyboard the black ones are darker.
  inside(left, top, right, bottom, () => rows.forEach((key, index) => {
    const y = Math.round(top + index * tall - down);
    if (y > bottom || y + tall < top) return;
    if (!drums && BLACK.includes(key % 12)) { context.fillStyle = ink("hover"); context.fillRect(left, y, right - left, tall); }
    context.fillStyle = ink("hairline");
    context.fillRect(left, Math.round(y + tall) - 1, right - left, 1);
  }));
  // The time: steps of the grid, beats and bars.
  const line = (tick, color, strong) => { context.globalAlpha = strong; context.fillStyle = ink(color); context.fillRect(Math.round(x(tick)), top, 1, height - top); };
  inside(left, 0, right + 1, height, () => {
    const lines = (every, color, strong) => { if (every * scale >= 7) for (let index = Math.max(0, Math.floor(from / every)); index * every <= long && x(index * every) <= right; index += 1) line(index * every, color, strong); };
    if (scoreGrid) lines(stepOf(), "hairline", 0.8);
    lines(beat, "border", 1);
    lines(bar, "muted", 0.8);
    line(long, "muted", 0.8);
    context.globalAlpha = 1;
    context.fillStyle = ink("muted");
    context.textAlign = "left";
    const each = [beat, bar, bar * 2, bar * 4, bar * 8].find((every) => every * scale >= letters * 2.6) ?? bar * 16;
    for (let tick = Math.floor(from / each) * each; tick < long - 1 && x(tick) < right; tick += each) context.fillText(tick % bar < 1 ? Math.round(tick / bar) + firstBar() : `${Math.floor(tick / bar + 1e-6) + firstBar()}.${Math.round(tick % bar / beat) + 1}`, x(tick) + 4, letters + 1);
    // The bars of a recording that go round now.
    if (!score.taken || !heardPart?.span) return;
    context.globalAlpha = 0.22;
    context.fillStyle = ink("line");
    context.fillRect(x(heardPart.span.begin), 0, heardPart.span.long * scale, top);
    context.globalAlpha = 1;
  });
  // The notes: the stronger, the fuller. Their strengths stand below, at the same place.
  scoreBoxes = [];
  const all = notesOf(channel), quiet = isSilent(channel);
  inside(left - 1, top, right + 1, bottom, () => {
    for (const note of all) {
      const [at, , key, strength, wide] = note, row = rows.indexOf(key), start = x(at), y = top + row * tall - down, end = x(Math.min(long, at + wide));
      if (row < 0 || end < left || start > right) continue;
      const box = { note, x: start, y: y + 2, wide: Math.max(6, end - start - 1), tall: tall - 4 };
      scoreBoxes.push(box);
      if (y > bottom || y + tall < top) continue;
      context.beginPath();
      context.roundRect(box.x + 0.5, box.y, box.wide, box.tall, 3);
      context.globalAlpha = (quiet ? 0.25 : 0.35) + (quiet ? 0.1 : 0.6) * strength / 127;
      context.fillStyle = ink("line");
      context.fill();
      context.globalAlpha = 1;
      if (!mine.has(note)) continue;
      context.lineWidth = 2;
      context.strokeStyle = ink("ink");
      context.stroke();
    }
  });
  context.fillStyle = ink("border");
  context.fillRect(0, bottom, width, 1);
  inside(left - 3, bottom, right + 3, height, () => {
    const deep = height - bottom - 8;
    for (const note of [...all].sort((one, two) => mine.has(one) - mine.has(two))) {
      const place = Math.round(x(note[0])), y = height - 2 - deep * note[3] / 127;
      if (place < left - 3 || place > right) continue;
      context.fillStyle = ink(mine.has(note) ? "ink" : "line");
      context.fillRect(place, y, 2, height - y);
      context.beginPath();
      context.arc(place + 1, y, 3, 0, 7);
      context.fill();
    }
  });
  // The names stand in a column of their own.
  const [begin, end] = rtl ? [right, width] : [0, left], middle = (y) => y + tall / 2 + letters * 0.36;
  context.fillStyle = ink("solid");
  context.fillRect(begin, 0, end - begin, height);
  context.fillStyle = ink("border");
  context.fillRect(rtl ? right : left - 1, 0, 1, height);
  [context.textAlign, context.direction] = rtl ? ["right", "rtl"] : ["left", "ltr"];
  const edge = rtl ? width - 6 : 6, room = end - begin - 10;
  inside(begin, top, end, bottom, () => rows.forEach((key, index) => {
    const y = top + index * tall - down;
    if (y > bottom || y + tall < top) return;
    context.fillStyle = ink(!drums && key % 12 === 0 ? "ink" : "muted");
    context.fillText(soundName(channel, key), edge, middle(y), room);
  }));
  context.fillStyle = ink("muted");
  context.fillText(t("score_strength"), edge, (bottom + height) / 2 + letters * 0.36, room);
  if (scoreFrame) {
    context.fillStyle = context.strokeStyle = ink("line");
    context.globalAlpha = 0.14;
    context.fillRect(...scoreFrame);
    context.globalAlpha = 1;
    context.lineWidth = 1;
    context.strokeRect(...scoreFrame);
  }
  moveScoreLine(false);
}

// ---------------------------------------------------------------- the hand

function noteAt(x, y, finger) {
  const reach = finger ? 8 : 2, far = (box) => Math.max(0, box.x - x, x - box.x - box.wide) + Math.abs(box.y + box.tall / 2 - y);
  return scoreBoxes.filter((box) => x >= box.x - reach && x <= box.x + box.wide + reach && y >= box.y - 2 && y <= box.y + box.tall + 2).sort((one, two) => far(one) - far(two))[0];
}
/** The last part of a note that is wide enough makes it longer or shorter. */
const atItsEnd = (box, x, finger) => box.wide >= (finger ? 36 : 16) && x > box.x + box.wide - Math.min(finger ? 18 : 8, box.wide / 3);
const placeIn = (event) => { const box = scorePage.canvas.getBoundingClientRect(); return [event.clientX - box.left, event.clientY - box.top]; };
function scoreCursor(event) {
  if (!score) return "";
  const [x, y] = placeIn(event), { left, right, top, bottom } = scoreArea();
  if (x < left - 2 || x > right + 2) return "pointer";
  if (y > bottom) return "ns-resize";
  if (y < top) return "pointer";
  const box = noteAt(x, y);
  return box ? atItsEnd(box, x) ? "ew-resize" : "grab" : scoreTool === "pen" ? "crosshair" : "default";
}

function scorePressed(event) {
  if (event.button || !score) return;
  const area = scoreArea(), { left, right, top, bottom, rows, tall, down, scale, from, long } = area, [x, y] = placeIn(event), finger = event.pointerType === "touch", row = Math.floor((y - top + down) / tall);
  scorePage.canvas.focus({ preventScroll: true, focusVisible: false });
  if (y > bottom) return paintStrength(event, area);
  if (y < top) { if (x >= left && x <= right) hearFrom(Math.max(0, onGrid(from + (x - left) / scale, Math.floor))); return; }
  if (x < left - 2 || x > right + 2) { if (rows[row] !== undefined) tryNote(rows[row]); return; }
  const more = event.shiftKey || event.ctrlKey || event.metaKey, box = noteAt(x, y, finger), before = score.picked, ticket = event.timeStamp;
  let note = box?.note, base = score.now, way = null, kind = null, made = false;
  if (note && more) return lookAtScore({ picked: before.includes(note) ? before.filter((other) => other !== note) : [...before, note] });
  if (!note && !more && scoreTool === "pen" && rows[row] !== undefined) {
    const at = Math.max(0, Math.min(long - 1, onGrid(from + (x - left) / scale, Math.floor))), wide = Math.max(1, Math.round(scoreGrid ? stepOf() : score.now.division / 4));
    const same = notesOf().find((other) => other[0] === at && other[2] === rows[row]);
    if (same) return lookAtScore({ picked: [same] });
    note = [at, score.channel, rows[row], scoreStrength, Math.min(wide, long - at)];
    setScore(ticket, { now: withPart({ notes: [...scorePart().notes, note] }), picked: [note] });
    tryNote(note[2]);
    [base, made, kind] = [score.now, true, "wide"];
  } else if (!(note && before.includes(note))) Object.assign(score, { picked: note ? [note] : more ? before : [] });
  const starts = score.picked, view = [from, down], { canvas } = scorePage, touch = canvas.getBoundingClientRect();
  if (!made) kind = !note ? finger ? "picture" : "frame" : atItsEnd(box, x, finger) ? "wide" : "move";
  scorePage.down = true;
  let heard = note?.[2];
  showScore();
  held(event, (moved) => {
    const [across, deep] = [moved.clientX - event.clientX, moved.clientY - event.clientY];
    if (!way && Math.hypot(across, deep) < (finger ? 9 : 4)) return;
    way = kind;
    if (way === "picture") return lookScore(view[0] - across / scale, view[1] - deep);
    if (way === "frame") {
      const [ex, ey] = [moved.clientX - touch.left, moved.clientY - touch.top], [x0, y0, wide, high] = scoreFrame = [Math.min(x, ex), Math.min(y, ey), Math.abs(ex - x), Math.abs(ey - y)];
      const inside = scoreBoxes.filter((other) => other.x < x0 + wide && other.x + other.wide > x0 && other.y < y0 + high && other.y + other.tall > y0).map((other) => other.note);
      score.picked = [...new Set([...(more ? before : []), ...inside])];
      return showScore();
    }
    const free = moved.altKey || !scoreGrid, near = (tick, round) => free ? Math.round(tick) : onGrid(tick, round);
    if (way === "wide") {
      // A new note goes as far as the hand, and another one with it.
      const end = made ? near(from + (moved.clientX - touch.left - left) / scale, Math.ceil) : near(note[0] + note[4] + across / scale), by = Math.max(end - note[0], free ? 1 : Math.round(stepOf())) - note[4];
      return setScore(ticket, replaced(starts, ([at, channel, key, strength, wide]) => [at, channel, key, strength, Math.max(1, Math.min(long - at, wide + by))], base));
    }
    // All of them move together, until one is at an edge.
    const times = starts.map((other) => other[0]), places = starts.map((other) => rows.indexOf(other[2])), within = (goal, all, most) => Math.max(-Math.min(...all), Math.min(most - Math.max(...all), goal));
    const by = within(Math.abs(across) < 4 ? 0 : near(note[0] + across / scale) - note[0], times, long - 1), lower = within(Math.round(deep / tall), places, rows.length - 1), key = rows[rows.indexOf(note[2]) + lower];
    setScore(ticket, replaced(starts, ([at, channel, key, ...more]) => [at + by, channel, rows[rows.indexOf(key) + lower], ...more], base));
    if (key !== heard) tryNote(heard = key, note[3]);
  }, () => {
    scorePage.down = false;
    scoreFrame = null;
    // The pen takes a note away when it only touches it.
    if (!way && !made && note && scoreTool === "pen") return setScore(ticket, replaced([note], () => null));
    if (!way && !made && note) { score.picked = [note]; tryNote(note[2], note[3]); }
    showScore();
  });
}

/** Below, a hand draws how strong the notes are: the chosen ones, or all that it passes. */
function paintStrength(event, { left, right, bottom, scale, from, height }) {
  const ticket = event.timeStamp, only = score.picked.length ? new Set(score.picked.map((note) => note.slice(0, 3).join())) : null, touch = scorePage.canvas.getBoundingClientRect();
  let last = event.clientX - touch.left;
  const paint = (moved) => {
    const [x, y] = [moved.clientX - touch.left, moved.clientY - touch.top], [low, high] = [Math.min(x, last) - 5, Math.max(x, last) + 5], strength = Math.max(1, Math.min(127, Math.round((height - 2 - y) / (height - bottom - 8) * 127)));
    last = x;
    const under = notesOf().filter((note) => { const place = left + (note[0] - from) * scale; return place >= low && place <= high && place <= right && (!only || only.has(note.slice(0, 3).join())); });
    if (!under.length) return;
    const made = new Map(under.map((note) => [note, [note[0], note[1], note[2], strength, note[4]]]));
    scoreStrength = strength;
    setScore(ticket, { now: withPart({ notes: scorePart().notes.map((note) => made.get(note) ?? note) }), picked: score.picked.map((note) => made.get(note) ?? note) });
  };
  held(event, paint, () => {});
  paint(event);
}
const hearFrom = (tick) => { hushScore(); hearPart(true, tick); };

function scoreKey(event) {
  if (!score) return;
  const { picked } = score, step = Math.max(1, Math.round(scoreGrid ? stepOf() : score.now.division / 96)), command = event.ctrlKey || event.metaKey, all = notesOf().sort((one, two) => one[0] - two[0] || one[2] - two[2]);
  const go = (way) => {
    const at = all.indexOf(way > 0 ? picked.at(-1) : picked[0]), next = all[at < 0 ? way > 0 ? 0 : all.length - 1 : Math.max(0, Math.min(all.length - 1, at + way))];
    if (!next) return;
    lookAtScore({ picked: [next] });
    seeNote(next);
    tryNote(next[2], next[3]);
  };
  const long = (way) => changePicked("long", ([at, channel, key, strength, wide]) => [at, channel, key, strength, Math.max(1, Math.min(scorePart().long - at, wide + way * step))]);
  const side = (way) => event.altKey ? moveNotes(way * step, 0, "time") : event.shiftKey ? long(way) : go(way);
  const pitch = (way) => {
    if (!picked.length) return;
    const rows = scoreRows(), next = rows[rows.indexOf(picked[0][2]) - way];
    moveNotes(0, event.shiftKey ? way * 12 : picked.length === 1 && next !== undefined ? next - picked[0][2] : way, "pitch");
    if (score.picked.length) { seeNote(score.picked[0]); tryNote(score.picked[0][2], score.picked[0][3]); }
  };
  // After the chosen note, on the same key. Without one, at the beginning.
  const add = () => {
    const rows = scoreRows(), [last] = picked.slice(-1), part = scorePart(), at = last ? Math.min(part.long - 1, onGrid(last[0] + step)) : 0, note = [at, score.channel, last?.[2] ?? rows[Math.floor(rows.length / 2)], last?.[3] ?? scoreStrength, Math.min(last?.[4] ?? step, part.long - at)];
    if (part.notes.some((other) => other[0] === at && other[1] === note[1] && other[2] === note[2])) return;
    setScore(event.timeStamp, { now: withPart({ notes: [...part.notes, note] }), picked: [note] });
    seeNote(note);
    tryNote(note[2], note[3]);
  };
  const keys = command ? { KeyA: () => lookAtScore({ picked: all }), KeyC: () => copyNotes(), KeyX: () => copyNotes(true), KeyV: () => pasteNotes(), KeyD: () => { const kept = scoreCopied; copyNotes(); pasteNotes(); scoreCopied = kept; } }
    : { ArrowLeft: () => side(-1), ArrowRight: () => side(1), ArrowUp: () => pitch(1), ArrowDown: () => pitch(-1), Delete: () => removePicked(), Backspace: () => removePicked(), Escape: () => lookAtScore({}), Enter: add, Insert: add, KeyQ: snapNotes, KeyB: () => { scoreTool = scoreTool === "pen" ? "choose" : "pen"; showScore(); } };
  if (!keys[event.code]) return;
  event.preventDefault();
  event.stopPropagation();
  keys[event.code]();
}
/** Whether at least one of these notes is on the picture. */
function areSeen(notes = notesOf()) {
  const { rows, tall, down, top, bottom, left, right, from, scale } = scoreArea(), until = from + (right - left) / scale;
  return notes.some(([at, , key, , wide]) => { const y = rows.indexOf(key) * tall - down; return at < until && at + wide > from && y >= 0 && y + tall <= bottom - top; });
}
/** Moves the picture until a note is on it. */
function seeNote([at, , key]) {
  const { rows, tall, down, top, bottom, left, right, from, scale } = scoreArea(), y = rows.indexOf(key) * tall, wide = (right - left) / scale;
  lookScore(at < from || at > from + wide * 0.95 ? at - wide * 0.1 : from, y < down ? y : y + tall > down + bottom - top ? y + tall - bottom + top : down);
}

// Before the keys of the song, which mean something else.
addEventListener("keydown", (event) => {
  if (page !== "score" || !me || !score || document.querySelector("dialog") || event.target.closest?.("input:not([type=range], [type=checkbox]), select, textarea")) return;
  const keys = event.ctrlKey || event.metaKey ? { KeyZ: () => stepScore(event.shiftKey), KeyY: () => stepScore(true), KeyS: () => { if (is("engineer") && (isUnsaved() || !score.from) && !score.busy) sendScore(); } }
    : { Space: event.target.closest?.("button, a, summary, input") ? null : () => { if (!event.repeat) toggleScore(); }, Equal: () => zoomScore(2), NumpadAdd: () => zoomScore(2), Minus: () => zoomScore(1 / 2), NumpadSubtract: () => zoomScore(1 / 2) };
  if (!keys[event.code]) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  keys[event.code]();
}, true);
