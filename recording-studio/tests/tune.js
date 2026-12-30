"use strict";
// What the page makes of the notes of a voice: the maqam, and how near the notes come to it and to the beat.
// The page itself runs here without a browser. test_tune.py starts this with Node.

const assert = require("node:assert/strict"), fs = require("node:fs"), path = require("node:path"), test = require("node:test"), vm = require("node:vm");

const element = { dataset: {}, style: { setProperty() {} }, classList: { toggle() {} }, append() {}, remove() {}, setAttribute() {} };
const page = vm.createContext({ localStorage: { getItem: () => null, setItem() {} }, document: { documentElement: element, body: element, getElementById: () => element, addEventListener() {}, querySelectorAll: () => [],
    createElement: () => ({ ...element }), createRange: () => ({ setStart() {}, setEnd() {}, getBoundingClientRect: () => ({ left: 0 }) }) }, getComputedStyle: () => ({ writingMode: "vertical-lr" }), CanvasRenderingContext2D: class {},
  matchMedia: () => ({ addEventListener() {} }), addEventListener() {}, setInterval() {}, requestAnimationFrame() {} });
for (const name of ["theme", "icons", "words", "app", "timeline", "keys", "tune"]) vm.runInContext(fs.readFileSync(path.join(__dirname, "../web", `${name}.js`), "utf8"), page, { filename: `${name}.js` });
const { SCALES, degreesOf, nearestDegree, guessScale, arrange, changesIn, tunes, wishes, keep, open } = vm.runInContext(`({ SCALES, degreesOf, nearestDegree, guessScale, arrange, changesIn, tunes, wishes, keep,
  open: (tracks) => { whole = { current: { project: { rate: 48000, tempo: 60, beats: 4, tracks } } }; } })`, page);

/** The same accidents every time. */
function luck(seed) {
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  return { random, normal: () => Math.sqrt(-2 * Math.log(random())) * Math.cos(2 * Math.PI * random()) };
}
const note = (from, to, pitch, more = {}) => ({ from, to, pitch, swing: 20, slide: false, shift: 0, steady: 0, moved: 0, hand: 0, ...more });

/** A track with one voice on it, that sang these notes. Beside another track the singer had something to sing to. */
function sung(notes, how = {}, alone = false) {
  const track = { id: 1, clips: [{ take: 1, at: 0, from: 0, length: 1e9 }] };
  open(alone ? [track] : [track, { id: 2, clips: [{ take: 2, at: 0, from: 0, length: 1 }] }]);
  tunes.clear();
  tunes.set(1, keep({ take: 1, state: "ready", curve: [], notes }));
  wishes.set(1, { scale: "bayati", root: 2, tuning: 440, near: 0, own: false, grid: 0, time: 100, ...how });
  return track;
}

/** A melody that walks through a maqam and ends on its root. The singer misses every note by a little. */
function melody(scale, root, seed, { count = 40, wrong = 12, higher = 0 } = {}) {
  const { random, normal } = luck(seed), all = [...degreesOf({ scale, root })], degrees = all.map((degree) => (degree - all[0] + 1200) % 1200).sort((first, second) => first - second), notes = [];
  let place = 0, time = 0;
  for (let index = 0; index < count; index += 1) {
    place = index === count - 1 ? 0 : Math.max(-1, Math.min(8, place + Math.round(normal() * 1.3)));
    const pitch = 4800 + all[0] + degrees[(place + 7) % 7] + 1200 * Math.floor(place / 7) + higher + normal() * wrong, long = Math.round(15 + random() * 60);
    notes.push(note(time, time += long, Math.round(pitch)));
  }
  return notes;
}
const maqams = Object.keys(SCALES).filter((name) => SCALES[name][1].length);

test("the notes of a maqam, with its quarter tones", () => {
  assert.deepEqual([...degreesOf({ scale: "bayati", root: 2 })], [200, 350, 500, 700, 900, 1000, 0]);
  assert.deepEqual([...degreesOf({ scale: "rast", root: 0 })], [0, 200, 350, 500, 700, 900, 1050]);
  assert.equal(degreesOf({ scale: "quarters" }).length, 24);
  assert.equal(degreesOf({ scale: "piano" })[11], 1100);
  assert.equal(Math.round(degreesOf({ scale: "ajam", root: 0, tuning: 442 })[0] * 10), 79);
  const { place, off } = nearestDegree(6340, degreesOf({ scale: "bayati", root: 2 }));
  assert.deepEqual([place, off], [6350, -10]);
});

test("a maqam is found in the singing, wherever it begins", () => {
  for (const scale of maqams) for (const [round, root] of [SCALES[scale][0], (SCALES[scale][0] + 5) % 12].entries()) {
    const notes = melody(scale, root, 11 + round), found = guessScale(sung(notes)), far = (it, how) => Math.abs(nearestDegree(it.pitch, degreesOf(how)).off);
    // Two maqams may differ only in a note that was not sung: what was sung has to be in the one that is found.
    assert.ok(notes.every((it) => far(it, found) <= far(it, { scale, root })), `${scale} on ${root} was taken for ${found.scale} on ${found.root}`);
  }
});

test("somebody who sang alone may be a little low, and the notes of the maqam are then low too", () => {
  for (const higher of [-32, 28]) {
    const found = guessScale(sung(melody("bayati", 2, 5, { higher }), {}, true));
    assert.deepEqual([found.scale, found.root], ["bayati", 2]);
    assert.ok(Math.abs(1200 * Math.log2(found.tuning / 440) - higher) < 12, `${higher} cents were taken for ${found.tuning} Hz`);
    assert.equal(guessScale(sung(melody("bayati", 2, 5, { higher }))).tuning, 440, "beside instruments the A is theirs");
  }
});

test("singing that follows no maqam is not given one", () => {
  for (let seed = 1; seed < 6; seed += 1) {
    const { random } = luck(seed * 977);
    assert.equal(guessScale(sung([...Array(40).keys()].map((index) => note(index * 40, index * 40 + 30, Math.round(5400 + 1500 * random()))))).scale, "piano");
  }
  assert.equal(guessScale(sung([])).scale, "piano");
});

test("notes come as near to the maqam as they are asked to", () => {
  const notes = () => [note(0, 40, 6230), note(40, 46, 6300), note(46, 90, 6340), note(90, 130, 6590), note(200, 240, 6480, { hand: 1, shift: 7 }), note(300, 340, 6520, { swing: 90 })];
  let track = sung(notes(), { near: 100 });
  arrange(track);
  let [first, between, second, far, hand, ornament] = tunes.get(1).notes;
  assert.deepEqual([first.shift, second.shift], [-30, 10]);
  assert.ok(between.shift > -30 && between.shift < 10, "what lies between two notes goes from the one to the other");
  assert.equal(far.shift, 0, "a note far from every note of the maqam was sung on purpose");
  assert.equal(hand.shift, 7, "a note that somebody moved stays where it was put");
  assert.equal(ornament.shift, 0);
  assert.equal(changesIn(tunes.get(1)), 3);
  track = sung(notes(), { near: 50 });
  arrange(track);
  assert.equal(tunes.get(1).notes[0].shift, -15);
});

test("a singer who always sings a note a little low may keep it", () => {
  const notes = [...Array(6).keys()].flatMap((index) => [note(index * 100, index * 100 + 40, 6335 + (index % 2 ? 4 : -4)), note(index * 100 + 50, index * 100 + 90, 6500 + (index - 2) * 9)]);
  arrange(sung(notes, { near: 100, own: true }));
  assert.ok(notes.filter((_, index) => index % 2 === 0).every((it) => Math.abs(it.pitch + it.shift - 6335) <= 4));
});

test("notes come to the beat, and none is moved far", () => {
  // At 60 beats a minute a beat is 100 steps.
  const notes = [note(94, 100, 6100, { slide: true }), note(100, 160, 6200), note(204, 260, 6350), note(341, 390, 6500), note(412, 470, 6500, { hand: 2, moved: 15 })];
  arrange(sung(notes, { grid: 1 }));
  assert.deepEqual(notes.map((it) => it.moved), [0, 60, -40, 0, 15], "the studio moves a slide with its note");
  arrange(sung(notes, { grid: 0 }));
  assert.deepEqual(notes.map((it) => it.moved), [0, 0, 0, 0, 15]);
});
