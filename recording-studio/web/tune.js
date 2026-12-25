"use strict";
// Pitch and time of a voice: the notes that were sung, beside the lines of a maqam, and how near they come to them.
// The studio finds the notes and moves them. Where a note belongs is decided here, by the people who hear it.
// Pitch is in cents: 100 is a half tone, 50 a quarter tone, and 6000 is middle C. The steps of a voice are 10 ms long.

const tunes = new Map();       // take → its voice: {take, state, error, curve, notes, how, saved, kept, asked}
const wishes = new Map();      // track → the maqam, and how near to it and to the beat
const tuneSteps = new Map();   // track → what can be taken back here, before it is in the song: {back, ahead, last}
let picked = [];               // the notes that are chosen
let tuneBoxes = [];            // where every note was drawn: {note, x, y, wide, tall}
let tuneFrame = null;          // what a hand draws around notes
let tuneSpan = null;           // the lowest and the highest pitch on the screen
let tuneBusy = null;           // the studio makes new takes: what to wait for

const FAR = 60;                // further than this from every note of the maqam, it was probably sung on purpose
const GRIDS = [0, 1, 2, 3, 4]; // notes in a beat
const asNote = ([from, to, pitch, swing, slide, shift, steady, moved, hand]) => ({ from, to, pitch, swing, slide, shift, steady, moved, hand });
const asPlan = (notes) => notes.map((note) => [note.from, note.to, note.pitch, note.swing, note.slide, note.shift, note.steady, note.moved, note.hand]);
const isMoved = (note) => Boolean(note.shift || note.steady || note.moved);
const changesOf = (notes) => new Set(notes.filter(isMoved).map((note) => [note.from, note.to, note.pitch, note.shift, note.steady, note.moved].join()));
const limited = (value, most) => Math.max(-most, Math.min(most, Math.round(value)));

function forgetTunes() {
  for (const kept of [tunes, wishes, tuneSteps]) kept.clear();
  [picked, tuneBoxes, tuneFrame, tuneSpan] = [[], [], null, null];
}

// ---------------------------------------------------------------- what was sung

/** The voices that are heard on a track. */
const voicesOf = (track) => [...new Set(track?.clips.map((clip) => clip.take))].map((take) => tunes.get(take)).filter(Boolean);

/** Asks for the notes of what is heard on a track and was not listened to yet. */
function listenTo(track) {
  if (track && !tuneBusy && !recording) for (const { take } of track.clips) if (!tunes.has(take)) hearTake(track.id, take);
}
async function hearTake(track, take) {
  const voice = { take, state: "works", notes: [], kept: new Set() };
  tunes.set(take, voice);
  try {
    const { curve, notes, plan, how } = await ask(`voice?track=${track}&take=${take}`);
    keep(Object.assign(voice, { state: "ready", curve, how, notes: (plan ?? notes).map(asNote) }));
  } catch (error) { Object.assign(voice, { state: "failed", error: error.message }); }
  tuneSpan = null;
  refresh();
}
/** Remembers how the notes are in the song. */
const keep = (voice) => Object.assign(voice, { saved: JSON.stringify(asPlan(voice.notes)), kept: changesOf(voice.notes) });

/** How many notes of a voice are not in the song the way they are here. */
function changesIn({ notes, kept }) {
  const changes = changesOf(notes), fresh = [...changes].filter((change) => !kept.has(change)).length;
  return Math.max(fresh, kept.size - changes.size + fresh);
}
const waiting = (track) => voicesOf(track).reduce((sum, voice) => sum + changesIn(voice), 0);

/** Every note that is heard on a track, and its place in the song. */
function heardNotes(track) {
  const hop = project().rate / 100;
  return track.clips.flatMap((clip) => (tunes.get(clip.take)?.notes ?? []).map((note) => ({ note, at: clip.at - clip.from + note.from * hop, end: clip.at - clip.from + note.to * hop }))
    .filter(({ at, end }) => end > clip.at && at < clip.at + clip.length)).sort((first, second) => first.at - second.at);
}

/** The notes that were sung in one breath, one right after the other. */
function breathsOf(notes) {
  const breaths = [];
  for (const note of notes) if (breaths.at(-1)?.at(-1).to === note.from) breaths.at(-1).push(note); else breaths.push([note]);
  return breaths;
}

/** Sets the page to what was made of the voices before, or to what the singing sounds like. */
function settle(track) {
  const voices = voicesOf(track);
  if (!voices.some((voice) => voice.state === "ready") || voices.some((voice) => voice.state === "works") || waiting(track)) return;
  const made = voices.findLast((voice) => voice.how)?.how;
  wishes.set(track.id, made ? { ...made } : { ...(wishes.get(track.id) ?? { ...guessScale(track), guessed: true, own: false, time: 50 }), near: 0, grid: 0 });
}

// ---------------------------------------------------------------- the maqam

const hasRoot = (scale) => Boolean(SCALES[scale]?.[1].length);
/** How much higher everything is than with an A of 440 Hz, in cents. */
const higher = (how) => 1200 * Math.log2((how.tuning || 440) / 440);

/** The notes of a maqam in one octave, in cents above C. The first one is its root. */
function degreesOf(how) {
  const [, steps, low] = SCALES[how.scale] ?? [], quarters = how.scale === "quarters";
  const all = hasRoot(how.scale) ? steps.map((step) => (how.root + step) * 100 - (low.includes(step) ? 50 : 0)) : [...Array(quarters ? 24 : 12).keys()].map((index) => index * (quarters ? 50 : 100));
  return all.map((degree) => (degree + higher(how) + 1200) % 1200);
}

/** The note of the maqam that is nearest to a pitch, and how far above it the pitch is. */
function nearestDegree(pitch, degrees) {
  let best = null;
  for (const degree of degrees) {
    const place = degree + 1200 * Math.round((pitch - degree) / 1200), off = pitch - place;
    if (!best || Math.abs(off) < Math.abs(best.off)) best = { place, degree, off };
  }
  return best;
}

/** A note that is held. What is shorter, or swings further than a half tone, is an ornament and goes with the notes beside it. */
const isHeld = (note) => !note.slide && note.to - note.from >= 8 && note.swing <= 70;

/** The value that a part of all others are below, where each counts as much as its weight. */
function weighed(list, share = 0.5) {
  const sorted = [...list].sort((first, second) => first[0] - second[0]), goal = sorted.reduce((sum, [, weight]) => sum + weight, 0) * share;
  let sum = 0;
  return sorted.find(([, weight]) => (sum += weight) >= goal)?.[0] ?? 0;
}

/** The maqam that the singing is most like, its root, and where the A is: somebody who sings alone does not sing with an A of 440 Hz. */
function guessScale(track, names = Object.keys(SCALES).filter(hasRoot), tuning = project().tracks.some((other) => other !== track && other.clips.length) ? 440 : null) {
  const held = heardNotes(track).map(({ note }) => note).filter((note) => isHeld(note) && note.to - note.from >= 12), long = held.reduce((sum, note) => sum + note.to - note.from, 0);
  let best = { cost: Infinity, off: Infinity, scale: names[0], root: SCALES[names[0]][0], offset: 0 };
  // How long every pitch was sung, whatever its octave, in steps of 5 cents.
  const sung = new Float64Array(240), step = (pitch) => ((Math.round(pitch / 5) % 240) + 240) % 240;
  for (const note of held) sung[step(note.pitch)] += (note.to - note.from) / long;
  const offsets = tuning ? [Math.round(higher({ tuning }) / 5) * 5] : [...Array(20).keys()].map((index) => index * 5 - 50);
  if (held.length > 2) for (const scale of names) {
    const degrees = degreesOf({ scale, root: 0 }), far = [...sung.keys()].map((place) => Math.min(FAR, Math.abs(nearestDegree(place * 5, degrees).off)));
    for (let root = 0; root < 12; root += 1) for (const offset of offsets) {
      let off = 0;
      for (let place = 0; place < 240; place += 1) if (sung[place]) off += sung[place] * far[step(place * 5 - root * 100 - offset)];
      // The last long note is mostly the root, and most songs are where the maqam usually is.
      const last = Math.abs(nearestDegree(held.at(-1).pitch, [degrees[0] + root * 100 + offset]).off) > 50, cost = off + 4 * last + (root !== SCALES[scale][0]) + (tuning ? 0 : Math.abs(offset) * 0.15);
      if (cost < best.cost) best = { cost, off, scale, root, offset };
    }
  }
  const { scale, root, off, offset } = best;
  // Singing that is far from every maqam follows none of them, and a few notes are near one of them by chance. In a maqam that somebody chose, only its root was looked for.
  if (names.length > 1 && off > Math.min(26, 18 + held.length / 7)) return { scale: "piano", root: 0, tuning: tuning ?? 440 };
  return { scale, root, tuning: tuning ?? (Math.abs(offset) < 10 ? 440 : Math.round(440 * 2 ** (offset / 1200))) };
}

/** Where this singer sings the notes of the maqam, those that were sung often enough to tell. */
function ownDegrees(track, degrees) {
  const sung = new Map(degrees.map((degree) => [degree, []]));
  for (const { note } of heardNotes(track)) {
    const { degree, off } = nearestDegree(note.pitch, degrees);
    if (isHeld(note) && Math.abs(off) <= FAR) sung.get(degree).push([off, note.to - note.from]);
  }
  return new Map([...sung].filter(([, list]) => list.length >= 4).map(([degree, list]) => [degree, limited(weighed(list), 30)]));
}

/** Moves every note that nobody set by hand as near to the maqam and to the beat as it was asked for. */
function arrange(track) {
  const how = wishes.get(track.id), degrees = degreesOf(how), own = how.own ? ownDegrees(track, degrees) : new Map(), beat = how.grid ? beatFrames() / how.grid : 0;
  for (const voice of voicesOf(track)) {
    const clip = track.clips.find((other) => other.take === voice.take);
    let last = null, late = 0;
    for (const breath of breathsOf(voice.notes)) {
      const [high, starts] = [new Set(), new Set()], sung = breath.filter((note) => !note.slide);
      for (const note of sung) {
        if (!(note.hand & 1)) {
          if (!isHeld(note)) continue;
          const { degree, off } = nearestDegree(note.pitch, degrees);
          note.shift = Math.abs(off) > FAR ? 0 : Math.round(((own.get(degree) ?? 0) - off) * how.near / 100);
        }
        high.add(note);
      }
      for (const note of sung) {
        if (!(note.hand & 2)) {
          if (note !== sung[0] && note.to - note.from < 12) continue;
          // A slide up into the first note belongs to it.
          const at = clip.at - clip.from + (note === sung[0] ? breath[0] : note).from * project().rate / 100, goal = beat && Math.round(at / beat) * beat, by = (goal - at) / project().rate * 1000;
          if (goal !== last) [last, late] = [goal, Math.abs(by) <= 150 ? Math.round(by * how.time / 100) : 0];
          note.moved = beat ? late : 0;
        }
        starts.add(note);
      }
      fillBetween(sung, "shift", high);
      fillBetween(sung, "moved", starts);
    }
  }
}
/** What lies between two notes goes from the one to the other, and what is only beside one goes with it. */
function fillBetween(notes, key, set) {
  notes.forEach((note, index) => {
    if (set.has(note)) return;
    const before = notes.slice(0, index).findLast((other) => set.has(other)), after = notes.slice(index).find((other) => set.has(other));
    note[key] = before && after ? Math.round(before[key] + (after[key] - before[key]) * (note.from - before.from) / (after.from - before.from)) : (before ?? after)?.[key] ?? 0;
  });
}

// ---------------------------------------------------------------- changes, and the way back

const tuneState = (id) => [wishes.get(id), voicesOf(trackOf(id)).map((voice) => [voice.take, asPlan(voice.notes)])];

/** Keeps how everything is, before a hand changes it. What goes on in one movement is one step. */
function rememberTune(id, kind) {
  if (!tuneSteps.has(id)) tuneSteps.set(id, { back: [], ahead: [], last: null });
  remember(tuneSteps.get(id), tuneState(id), kind);
}

const canStep = (again = false) => page === "song" && panel === "tune" && !tuneBusy && Boolean(tuneSteps.get(chosenTrack()?.id)?.[again ? "ahead" : "back"].length);
/** Takes back the last change that is not in the song yet. The song itself has its own steps, further back. */
function stepTune(again) {
  if (!canStep(again)) return false;
  const id = chosenTrack().id, chosenNow = new Map(voicesOf(trackOf(id)).map((voice) => [voice, voice.notes.filter((note) => picked.includes(note)).map((note) => note.from)]));
  const [how, plans] = stepped(tuneSteps.get(id), tuneState(id), again);
  wishes.set(id, how);
  for (const [take, plan] of plans) if (tunes.has(take)) tunes.get(take).notes = plan.map(asNote);
  picked = [...chosenNow].flatMap(([voice, places]) => voice.notes.filter((note) => places.some((place) => place >= note.from && place < note.to)));
  refresh();
  drawTune();
  return true;
}

function setWish(id, change, kind = Object.keys(change)[0]) {
  rememberTune(id, kind);
  wishes.set(id, { ...wishes.get(id), ...change });
  showTune(id);
}
function showTune(id) {
  arrange(trackOf(id));
  refresh();
  drawTune();
}

/** Changes the chosen notes by hand. 1 is their pitch and 2 their place: from then on, that stays whatever the page is set to. */
function setPicked(kind, change, hand = 0) {
  const id = chosenTrack().id;
  rememberTune(id, kind);
  for (const note of picked) Object.assign(note, typeof change === "function" ? change(note) : change, { hand: note.hand | hand });
  showTune(id);
}

/** Lets the studio make takes in which the notes are where they are here, and brings them into the song. */
function updateSong(id) {
  tuneBusy ??= (async () => {
    const { guessed, ...how } = wishes.get(id), voices = voicesOf(trackOf(id)).filter(changesIn);
    try {
      const { takes } = await ask("voice", { track: id, how, plans: voices.map((voice) => [voice.take, voice.notes.some(isMoved) ? asPlan(voice.notes) : []]) });
      voices.forEach((voice, index) => {
        tunes.set(takes[index], keep({ ...voice, take: takes[index], how: voice.notes.some(isMoved) ? how : null }));
        Object.assign(voice, { notes: JSON.parse(voice.saved).map(asNote), asked: false });      // the take from before is as it was, for whoever goes back to it
      });
      tuneSteps.delete(id);
      toast(t("tune_done"));
    } catch (error) { toast(error.message); }
    try { await load(); } catch { /* the connection says so itself */ }
  })().finally(() => { tuneBusy = null; refresh(); });
  refresh();
  return tuneBusy;
}
/** What the notes show is what is heard: whatever was moved comes into the song first. */
async function bringTunes() {
  if (tuneBusy) await tuneBusy;
  for (const track of project().tracks) if (waiting(track)) await updateSong(track.id);
}
addEventListener("beforeunload", (event) => { if (me && project()?.tracks.some(waiting)) event.preventDefault(); });

// ---------------------------------------------------------------- the panel

/** As near as it needs to be to take hold of a note. */
function nearTune() {
  const wide = songArea.ruler?.clientWidth, clips = chosenTrack()?.clips ?? [], clip = clips.find((other) => other.at + other.length > cursor) ?? clips[0];
  songArea.lanes?.scrollTo({ top: songArea.lanes.querySelector(".lane-head.chosen")?.offsetTop ?? 0 });
  if (!wide || !clip || view.scale >= wide / 16) return;
  view = { from: Math.max(0, inSeconds(Math.max(clip.at, Math.min(cursor, clip.at + clip.length))) - 0.5), scale: wide / 12 };
  drawSong();
}

const playedIn = (track) => is("musician") && track?.takes.find((take) => take.notes && track.clips.some((clip) => clip.take === take.id));
function tunePanel() {
  const id = chosenTrack()?.id, here = () => trackOf(id);
  if (!here()?.clips.length) return h("p", { className: "empty" }, t("tune_empty"));
  tuneSpan = null;
  // A finger on a note moves the note, and up or down beside the notes it moves the page.
  const canvas = h("canvas", { tabIndex: 0, role: "application", "aria-label": t("tune_canvas"), onpointerdown: tunePressed, onkeydown: tuneKey, onwheel: tuneWheel,
    ontouchstart: (event) => { if (noteUnder(event.touches[0], true)) event.preventDefault(); },
    onpointermove: (event) => { if (!event.buttons) canvas.style.cursor = noteUnder(event) ? "grab" : "default"; } });
  const panel = h("div", { className: "tune" }), line = h("div", { className: "playhead" }), box = h("div", { className: "notes" }, canvas, line);
  Object.assign(tunePanel, { canvas, line });
  new ResizeObserver(() => drawTune()).observe(box);
  const states = () => voicesOf(here()).map((voice) => [voice.take, voice.state, voice.error]);
  // First the voices themselves, because everything else shows something of them.
  part("i", "", () => [here()?.clips, states(), project()?.tempo, project()?.beats, Boolean(tuneBusy), recording, document.documentElement.dataset.theme], () => {
    listenTo(here());
    if (here()) settle(here());
    picked = picked.filter((note) => voicesOf(here()).some((voice) => voice.notes.includes(note)));
    requestAnimationFrame(drawTune);
    return [];
  });
  parts.at(-1).element = panel;
  const off = () => !engineer() || Boolean(tuneBusy), set = (key) => (value) => setWish(id, { [key]: value });
  panel.append(
    h("div", { className: "side" },
      h("div", { className: "wishes" },
        part("div", "part", () => [states(), recording], () => [
          !voicesOf(here()).length && recording && h("p", { className: "muted" }, problem("recording")),
          voicesOf(here()).some((voice) => voice.state === "works") && h("p", { className: "muted", role: "status" }, t("tune_works")),
          ...voicesOf(here()).filter((voice) => voice.state === "failed").map((voice) => [h("p", { className: "error" }, voice.error), button(t("tune_again"), () => { tunes.delete(voice.take); refresh(); }, "small")])]),
        part("div", "part", () => [{ ...wishes.get(id), near: 0, time: 0 }, off()], () => tuneSettings(id, off(), set)),
        // What was played on keys is better corrected in its notes than in its sound.
        part("div", "part", () => [playedIn(here())?.id, recording, language], () => { const take = playedIn(here()); return take ? [h("p", { className: "muted" }, t("notes_hint")), h("div", { className: "actions" }, notesButton(here(), take))] : []; })),
      part("div", "send", () => [wishes.has(id), states(), waiting(here()), isBehind(here()), off()], () => tuneSending(id, off()))),
    h("div", { className: "roll" }, h("div", { className: "about" },
      part("span", "said", () => [states(), picked, wishes.get(id)?.scale, wishes.get(id)?.root], () => noteWords(id), { role: "status" }),
      part("div", "tools", () => [Math.min(picked.length, 2), off(), !picked.length && [wishes.has(id), voicesOf(here()).some((voice) => voice.notes.some(isMoved))]], () => noteTools(id, off()))), box));
  return panel;
}

function tuneSettings(id, off, set) {
  const how = wishes.get(id), near = { min: 0, max: 100, step: 1, text: (value) => `${value}%`, rest: 0, disabled: off };
  if (!how) return [];
  const names = [...Object.keys(SCALES).filter(hasRoot).map((name) => [name, t(`scale_${name}`)]), ["piano", t("tune_semitones")], ["quarters", t("tune_quarters")]];
  return [
    h("div", { className: "columns" },
      field(t("scale"), choice(t("scale"), names, how.scale, (scale) => setWish(id, { scale, guessed: false, ...(hasRoot(scale) ? guessScale(trackOf(id), [scale], how.tuning || 440) : {}) }), { disabled: off })),
      hasRoot(how.scale) && field(t("scale_root"), choice(t("scale_root"), NOTES[language].map((name, index) => [index, name]), how.root, (root) => setWish(id, { root: Number(root), guessed: false }), { disabled: off })),
      h("div", { title: t("tune_tuning_help") }, field(t("tune_tuning"), h("input", { type: "number", className: "ltr", min: 415, max: 466, step: 1, value: how.tuning || 440, disabled: off, onchange: (event) => setWish(id, { tuning: Math.min(466, Math.max(415, Math.round(Number(event.target.value)) || 440)), guessed: false }) })))),
    how.guessed && h("p", { className: "muted" }, t(hasRoot(how.scale) ? "tune_guessed" : "tune_unknown")),
    knob(t("tune_near"), () => wishes.get(id)?.near, set("near"), near),
    h("div", { title: t("tune_own_help") }, check(t("tune_own"), how.own, set("own"), { disabled: off })),
    field(t("tune_grid"), choice(t("tune_grid"), GRIDS.map((grid) => [grid, t(`tune_grid_${grid}`)]), how.grid, (grid) => setWish(id, { grid: Number(grid) }), { disabled: off })),
    how.grid > 0 && knob(t("tune_time"), () => wishes.get(id)?.time, set("time"), near)];
}

/** Whether there is a recording that the settings have not touched, beside others that they have. */
function isBehind(track) {
  const how = wishes.get(track?.id), voices = voicesOf(track).filter((voice) => voice.state === "ready");
  return Boolean(how && (how.near || how.grid) && voices.some((voice) => !voice.how && !voice.asked && voice.notes.length && !voice.notes.some(isMoved)) && !waiting(track));
}

function tuneSending(id, off) {
  const waits = waiting(trackOf(id)), voices = voicesOf(trackOf(id));
  if (!wishes.has(id) || !voices.some((voice) => voice.notes.length)) return [];
  return [h("p", { className: "muted", role: "status" }, tuneBusy ? t("tune_making") : waits ? t("tune_waits", waits) : t(isBehind(trackOf(id)) ? "tune_behind" : "tune_same")),
    isBehind(trackOf(id)) ? button(t("tune_apply"), () => { for (const voice of voices) voice.asked = true; setWish(id, {}, "apply"); }, "main", { disabled: off }) : button(t("tune_send"), () => updateSong(id), "main", { disabled: off || !waits })];
}

/** Everything as it was sung. What was made before stays in the song until it is updated. */
function resetTune(id) {
  rememberTune(id, "reset");
  for (const voice of voicesOf(trackOf(id))) for (const note of voice.notes) Object.assign(note, { shift: 0, steady: 0, moved: 0, hand: 0 });
  wishes.set(id, { ...wishes.get(id), near: 0, grid: 0 });
  showTune(id);
}

/** The name of a pitch, to the nearest quarter tone. */
function pitchName(pitch) {
  const quarters = Math.round(pitch / 50);
  return `${noteName(Math.ceil(quarters / 2))}${quarters % 2 ? "½♭" : ""}`;
}
const cents = (off) => Math.round(off) ? t(off < 0 ? "tune_low" : "tune_high", Math.abs(Math.round(off))) : t("tune_exact");

/** What is said of the chosen notes: how it was sung, and what becomes of it. */
function noteWords(id) {
  const how = wishes.get(id), note = picked[0];
  if (!how) return "\u00a0";
  if (!heardNotes(trackOf(id)).length) return h("span", { className: "muted" }, voicesOf(trackOf(id)).some((voice) => voice.state === "ready") ? t("tune_nothing") : "\u00a0");
  if (!note) return h("span", { className: "muted" }, t("tune_hint"));
  if (picked.length > 1) return h("b", {}, t("tune_count", picked.length));
  const [sung, now] = [note.pitch, note.pitch + note.shift].map((pitch) => nearestDegree(pitch, degreesOf(how)));
  const name = ({ place }) => pitchName(place - higher(how));
  return [h("b", {}, h("bdi", {}, name(sung))), h("span", {}, t("tune_sung", cents(sung.off))),
    note.shift !== 0 && h("span", {}, t("tune_now", `${now.place === sung.place ? "" : `${name(now)}, `}${cents(now.off)}`)),
    note.moved !== 0 && h("span", {}, t(note.moved < 0 ? "tune_early" : "tune_late", Math.abs(note.moved))),
    !(note.hand & 1) && isHeld(note) && Math.abs(sung.off) > FAR && h("span", { className: "lamp wait" }, t("tune_far"))];
}

/** What can be done with the chosen notes. Where there is little room, only the icons are seen. */
function noteTools(id, off) {
  if (!picked.length) return wishes.has(id) && button(t("tune_reset"), () => resetTune(id), "small", { disabled: off || !voicesOf(trackOf(id)).some((voice) => voice.notes.some(isMoved)) });
  const tool = (symbol, words, action) => h("button", { type: "button", className: "small", title: t(words), onclick: action, disabled: off }, icon(symbol), h("span", {}, t(words)));
  return [small("up", t("tune_up"), () => shiftPicked(5), "small", { disabled: off }), small("down", t("tune_down"), () => shiftPicked(-5), "small", { disabled: off }),
    h("div", { title: t("tune_steady_help") }, knob(t("tune_steady"), () => picked[0]?.steady, (steady) => setPicked("steady", { steady }), { min: 0, max: 100, step: 5, text: (value) => `${value}%`, rest: 0, disabled: off })),
    picked.length === 1 && [tool("split", "tune_split", splitNote), tool("join", "tune_join", joinNotes)],
    tool("mic", "tune_as_sung", () => setPicked("sung", { shift: 0, steady: 0, moved: 0 }, 3)), tool("snap", "tune_by_wish", () => setPicked("wish", { steady: 0, hand: 0 }))];
}
const shiftPicked = (by) => setPicked("shift", (note) => ({ shift: limited(note.shift + by, 1200) }), 1);

/** Puts other notes in the place of some that stand one after the other. */
function replaceNotes(kind, first, count, make) {
  const track = chosenTrack(), voice = voicesOf(track).find((other) => other.notes.includes(first)), at = voice.notes.indexOf(first);
  rememberTune(track.id, kind);
  const made = make(voice.notes.slice(at, at + count)).map((note) => ({ ...note, slide: false, pitch: pitchOf(voice.curve, note) }));
  voice.notes.splice(at, count, ...made);
  picked = made.slice(-1);
  showTune(track.id);
}
/** The chosen note becomes two, where the line of the song stands. */
function splitNote() {
  const [note] = picked, track = chosenTrack(), clip = track.clips.find((other) => cursor >= other.at && cursor < other.at + other.length && tunes.get(other.take)?.notes.includes(note));
  const step = clip && Math.round((cursor - clip.at + clip.from) / (project().rate / 100));
  if (!note || !clip || step < note.from + 5 || step > note.to - 5) return toast(t("tune_split_where"));
  replaceNotes("split", note, 1, () => [{ ...note, to: step }, { ...note, from: step }]);
}
function joinNotes() {
  const [note] = picked, voice = voicesOf(chosenTrack()).find((other) => other.notes.includes(note)), next = voice?.notes[voice.notes.indexOf(note) + 1];
  if (next?.from !== note.to) return toast(t("tune_join_none"));
  replaceNotes("join", note, 2, () => [{ ...note, to: next.to }]);
}
/** The pitch of a note, without its edges. */
function pitchOf(curve, { from, to }) {
  const edge = Math.min(6, Math.floor((to - from) / 5)), sung = curve.slice(from + edge, to - edge).filter(Boolean);
  return Math.round(sung.reduce((sum, pitch) => sum + pitch, 0) / Math.max(1, sung.length));
}

// ---------------------------------------------------------------- the picture

/** What is shown from the lowest to the highest: where nearly all of the singing is, and at least an octave. */
function spanOf(track) {
  if (tuneSpan) return tuneSpan;
  const held = heardNotes(track).filter(({ note }) => isHeld(note)).map(({ note }) => [note.pitch + note.shift, note.to - note.from]);
  if (!held.length) return [5400, 7200];
  const [low, high] = [weighed(held, 0.01), weighed(held, 0.99)], more = Math.max(200, (1200 - high + low) / 2);
  return tuneSpan = [low - more, high + more];
}

/** How far every step of a voice is moved, in cents and in milliseconds, nearly as the studio does it. */
function courseOf({ curve, notes }) {
  const shift = new Float32Array(curve.length), late = new Float32Array(curve.length);
  for (const breath of breathsOf(notes)) {
    const sung = breath.filter((note) => !note.slide);
    let index = -1;
    for (const note of sung.length ? breath : []) {
      if (!note.slide) index += 1;
      const here = sung[Math.max(index, 0)], next = sung[index + 1] ?? here;
      for (let step = note.from; step < note.to; step += 1) {
        late[step] = here === next ? here.moved : here.moved + (next.moved - here.moved) * (step - here.from) / (next.from - here.from);
        shift[step] = note.slide ? here.shift + (next.shift - here.shift) * (step - note.from) / (note.to - note.from) : note.shift - (note.steady ? (calmAt(curve, step, note) - note.pitch) * note.steady / 100 : 0);
      }
    }
  }
  return { shift, late };
}
/** The pitch at one place without the vibrato, which goes round about once in a fifth of a second. */
function calmAt(curve, step, { from, to }) {
  const near = curve.slice(Math.max(from, step - 9), Math.min(to, step + 10)).filter(Boolean);
  return near.reduce((sum, pitch) => sum + pitch, 0) / Math.max(1, near.length);
}

function drawTune() {
  const { canvas } = tunePanel, track = chosenTrack();
  if (!canvas?.isConnected || !track) return;
  const { context, width, height } = fit(canvas), how = wishes.get(track.id);
  if (!width) return;
  const [low, high] = spanOf(track), up = (pitch) => (high - pitch) / (high - low) * height, across = (frames) => (inSeconds(frames) - view.from) * view.scale;
  const rtl = document.documentElement.dir === "rtl", letters = 12 * (Number(localStorage.getItem("size")) || 1);
  context.fillStyle = ink("hairline");
  for (const { x, bar } of grid(width)) { context.globalAlpha = bar === null ? 0.5 : 1; context.fillRect(Math.round(x), 0, 1, height); }
  const degrees = how ? degreesOf(how) : [], lines = [];
  degrees.forEach((degree, index) => {
    for (let pitch = degree + 1200 * Math.ceil((low - degree) / 1200); pitch <= high; pitch += 1200) lines.push({ y: up(pitch), name: pitchName(pitch - higher(how)), root: hasRoot(how.scale) && !index, half: how.scale === "quarters" && index % 2 > 0 });
  });
  for (const { y, root, half } of lines) {
    context.globalAlpha = root ? 0.75 : half ? 0.14 : 0.3;
    context.fillStyle = ink(root ? "line" : "muted");
    context.fillRect(0, Math.round(y) - (root ? 1 : 0), width, root ? 2 : 1);
  }
  tuneBoxes = [];
  const tall = Math.max(9, Math.min(18, 70 / (high - low) * height));
  for (const clip of track.clips) if (tunes.get(clip.take)?.curve) drawVoice(context, tunes.get(clip.take), clip, { up, across, degrees, tall, height, width });
  // The names stand at the edge where people begin to read, over everything else.
  context.font = `600 ${letters}px Heebo, sans-serif`;
  [context.textAlign, context.direction] = rtl ? ["right", "rtl"] : ["left", "ltr"];
  let free = Infinity;
  for (const { y, name, root, half } of lines.sort((first, second) => second.y - first.y)) {
    if (half || free - y < letters + 3 || y < letters / 2) continue;
    free = y;
    const wide = context.measureText(name).width + 10;
    context.globalAlpha = 0.86;
    context.fillStyle = ink("solid");
    context.fillRect(rtl ? width - wide : 0, y - letters / 2 - 1, wide, letters + 2);
    context.globalAlpha = 1;
    context.fillStyle = ink(root ? "ink" : "muted");
    context.fillText(name, rtl ? width - 5 : 5, y + letters * 0.36);
  }
  if (tuneFrame) {
    context.fillStyle = context.strokeStyle = ink("line");
    context.globalAlpha = 0.14;
    context.fillRect(...tuneFrame);
    context.globalAlpha = 1;
    context.strokeRect(...tuneFrame);
  }
  context.globalAlpha = 1;
  moveTuneLine();
}

/** One clip: a bar for every note where it will be, the pitch as it was sung, and over it the pitch that will be heard. */
function drawVoice(context, voice, clip, { up, across, degrees, tall, height, width }) {
  const [from, to] = [across(clip.at), across(clip.at + clip.length)], hop = project().rate / 100, begin = clip.at - clip.from;
  if (to < 0 || from > width) return;
  context.save();
  context.beginPath();
  context.rect(from, 0, to - from, height);
  context.clip();
  context.globalAlpha = 0.05;
  context.fillStyle = ink("line");
  context.fillRect(from, 0, to - from, height);
  const { shift, late } = courseOf(voice), place = (step, by = 0) => across(begin + step * hop) + by / 1000 * view.scale;
  const [first, last] = [Math.floor((inFrames(view.from) - begin) / hop) - 110, Math.ceil((inFrames(view.from + width / view.scale) - begin) / hop) + 110], skip = Math.max(1, Math.floor(50 / view.scale));
  for (const note of voice.notes) {
    if (note.slide || note.to < first || note.from > last) continue;
    const [start, end] = [Math.max(from, place(note.from, late[note.from])), Math.min(to, place(note.to, late[note.to - 1]))], y = up(note.pitch + note.shift) - tall / 2, mine = picked.includes(note);
    if (end - start < 1) continue;
    const color = degrees.length && !(note.hand & 1) && isHeld(note) && Math.abs(nearestDegree(note.pitch, degrees).off) > FAR ? "warning" : "line";
    context.beginPath();
    context.roundRect(start + 0.5, y, Math.max(2, end - start - 1), tall, 4);
    context.globalAlpha = mine ? 0.62 : 0.32;
    context.fillStyle = ink(color);
    context.fill();
    context.globalAlpha = 1;
    context.lineWidth = mine ? 2 : 1;
    context.strokeStyle = ink(mine ? "ink" : color);
    context.stroke();
    tuneBoxes.push({ note, x: start, y, wide: end - start, tall });
  }
  const draw = (moved) => {
    let on = false;
    context.beginPath();
    for (let step = Math.max(0, Math.ceil(first / skip) * skip); step < Math.min(voice.curve.length, last); step += skip) {
      const pitch = voice.curve[step], [x, y] = moved ? [place(step + 0.5, late[step]), up(pitch + shift[step])] : [place(step + 0.5), up(pitch)];
      if (!pitch || moved && Math.abs(shift[step]) < 1 && !late[step]) { on = false; continue; }
      if (on) context.lineTo(x, y); else context.moveTo(x, y);
      on = true;
    }
    context.stroke();
  };
  context.lineJoin = "round";
  context.strokeStyle = ink("ink");
  [context.globalAlpha, context.lineWidth] = [0.45, 1.2];
  draw(false);
  [context.globalAlpha, context.lineWidth] = [1, 1.8];
  draw(true);
  context.restore();
}

function moveTuneLine() {
  const { canvas, line } = tunePanel;
  if (!canvas?.isConnected || !project()) return;
  placeLine(line, canvas.clientWidth);
}

// ---------------------------------------------------------------- the hand

function noteUnder(event, finger = event.pointerType === "touch") {
  const box = tunePanel.canvas.getBoundingClientRect(), [x, y] = [event.clientX - box.left, event.clientY - box.top];
  const far = (found) => Math.abs(found.y + found.tall / 2 - y);
  return tuneBoxes.filter((found) => x >= found.x - 2 && x <= found.x + found.wide + 2 && far(found) <= found.tall / 2 + (finger ? 12 : 4)).sort((first, second) => far(first) - far(second))[0]?.note;
}

/** A press chooses a note. A drag up or down moves its pitch, to the side its time. One that begins beside the notes draws a frame around some, and a finger there moves the picture. */
function tunePressed(event) {
  const track = chosenTrack(), how = wishes.get(track?.id), { canvas } = tunePanel;
  if (event.button || tuneBusy || !how) return;
  const note = noteUnder(event), more = event.shiftKey || event.ctrlKey || event.metaKey, before = more ? picked : [], box = canvas.getBoundingClientRect(), [low, high] = spanOf(track), perPixel = (high - low) / box.height;
  canvas.focus({ preventScroll: true, focusVisible: false });
  if (note && more) picked = picked.includes(note) ? picked.filter((other) => other !== note) : [...picked, note];
  else if (!note || !picked.includes(note)) picked = note ? [note] : before;
  const starts = picked.map((other) => [other, other.shift, other.moved]), from = view.from, show = () => { refresh(); drawTune(); };
  let way = null;
  show();
  held(event, (moved) => {
    const [across, down] = [moved.clientX - event.clientX, moved.clientY - event.clientY];
    if (!way) {
      if (Math.hypot(across, down) < 5) return;
      way = !note ? event.pointerType === "touch" ? "picture" : "frame" : !engineer() || !picked.includes(note) ? "none" : Math.abs(across) > Math.abs(down) ? "time" : "pitch";
      if (["time", "pitch"].includes(way)) rememberTune(track.id, event.timeStamp);
    }
    if (way === "picture") return lookFrom(from - across / view.scale);
    if (way === "frame") {
      const [x, y, wide, tall] = tuneFrame = [Math.min(event.clientX, moved.clientX) - box.left, Math.min(event.clientY, moved.clientY) - box.top, Math.abs(across), Math.abs(down)];
      const inside = tuneBoxes.filter((other) => other.x < x + wide && other.x + other.wide > x && other.y < y + tall && other.y + other.tall > y).map((other) => other.note);
      picked = [...new Set([...before, ...inside])];
      return show();
    }
    if (way === "pitch") {
      const goal = note.pitch + starts.find(([other]) => other === note)[1] - down * perPixel, { off } = nearestDegree(goal, degreesOf(how));
      const by = -down * perPixel - (!moved.altKey && Math.abs(off) < Math.max(10, 3 * perPixel) ? off : 0);
      for (const [other, shift] of starts) Object.assign(other, { shift: limited(shift + by, 1200), hand: other.hand | 1 });
    } else if (way === "time") for (const [other, , late] of starts) Object.assign(other, { moved: limited(late + across / view.scale * 1000, 1000), hand: other.hand | 2 });
    if (way !== "none") showTune(track.id);
  }, () => {
    // A click also puts the line of the song there: to play from it, or to split the note.
    if (!way && !more) { picked = note ? [note] : []; if (!now.playing) putCursor(timeAt(event, canvas)); }
    tuneFrame = null;
    show();
  });
}

/** The wheel moves the picture up and down, with Alt it comes nearer. To the sides it is the same as over the tracks. */
function tuneWheel(event) {
  if (event.ctrlKey || event.metaKey || event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return wheel(event);
  event.preventDefault();
  const { canvas } = tunePanel, [low, high] = spanOf(chosenTrack()), wide = high - low, place = high - event.offsetY / canvas.clientHeight * wide;
  const by = event.altKey ? Math.min(4800, Math.max(500, wide * Math.exp(event.deltaY / 400))) / wide : 1, down = event.altKey ? 0 : event.deltaY / canvas.clientHeight * wide;
  const next = [place + (low - place) * by - down, place + (high - place) * by - down];
  if (next[0] > 1200 && next[1] < 10800) tuneSpan = next;
  drawTune();
}

function tuneKey(event) {
  const track = chosenTrack(), how = wishes.get(track?.id), may = engineer() && !tuneBusy && picked.length;
  const go = (step) => {
    const all = heardNotes(track).filter(({ note }) => !note.slide), at = all.findIndex(({ note }) => note === picked.at(step > 0 ? -1 : 0)), next = all[at < 0 ? all.findIndex(({ end }) => end > cursor) : at + step];
    if (!next) return;
    picked = [next.note];
    if (!now.playing) putCursor(next.at);
    const x = (inSeconds(next.at) - view.from) * view.scale;
    if (x < 0 || x > tunePanel.canvas.clientWidth - 40) { view.from = Math.max(0, inSeconds(next.at) - 1); drawSong(); }
  };
  // The next note of the maqam, above or below.
  const degree = (way) => setPicked("degree", (note) => {
    const here = note.pitch + note.shift, places = degreesOf(how).map((place) => place + 1200 * (way > 0 ? Math.ceil((here + 3 - place) / 1200) : Math.floor((here - 3 - place) / 1200)));
    return { shift: limited((way > 0 ? Math.min(...places) : Math.max(...places)) - note.pitch, 1200) };
  }, 1);
  const pitch = (way) => may && (event.shiftKey ? degree(way) : shiftPicked(way * (event.altKey ? 1 : 5))), asSung = () => may && setPicked("sung", { shift: 0, steady: 0, moved: 0 }, 3);
  const keys = { ArrowLeft: () => go(-1), ArrowRight: () => go(1), ArrowUp: () => pitch(1), ArrowDown: () => pitch(-1), Escape: () => { picked = []; }, Delete: asSung, Backspace: asSung, KeyS: () => may && splitNote() };
  const all = event.code === "KeyA" && (event.ctrlKey || event.metaKey);
  if (!how || !all && (event.ctrlKey || event.metaKey || !keys[event.code])) return;
  // The same keys mean something else for the whole song.
  event.preventDefault();
  event.stopPropagation();
  if (all) picked = heardNotes(track).map(({ note }) => note).filter((note) => !note.slide); else keys[event.code]();
  refresh();
  drawTune();
}
