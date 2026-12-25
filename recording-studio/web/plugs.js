"use strict";
// Plug-ins of other makers: the ones that a track or the whole mix goes through, their knobs, and the choice of what is
// installed on the studio's computer. A plug-in's own window is not shown: its knobs are, in the panel under the song.

let openPlug = null;         // the plug-in whose knobs are open
let plugView = null;         // {id, knobs, seen, group, text, rows}: what is shown of it
let installed = null;        // {number, plugs, files, folders}, read when somebody wants to choose

const MOST_PLUGS = 8;
// The ones that tell the most about their knobs come first.
const PLUG_KINDS = { vst3: "VST3", clap: "CLAP", au: "Audio Unit" };
// What plug-ins do, in the words of all kinds.
const PLUG_WORK = {
  eq: ["equalizer", "eq", "filter"], level: ["compressor", "limiter", "gate", "expander", "dynamics", "de-esser", "transient-shaper", "mastering"], reverb: ["reverb"], delay: ["delay"],
  motion: ["chorus", "flanger", "phaser", "tremolo", "modulation", "frequency-shifter"], drive: ["distortion"], pitch: ["pitch-shifter", "pitch-correction", "pitch shift"], tools: ["analyzer", "utility", "tools"],
};
// What only changes the picture in a plug-in's own window, which is not shown here.
const PLUG_PICTURES = [[/^LSP\b/, /\b(visibility|graph|hue|zoom|inspect\w*|FFT reactivity|filter select|shift gain)\b/i]];

/** track: null for the whole mix. */
const chainOf = (track) => (track === null ? project()?.plugs : trackOf(track)?.plugs) ?? [];
const chainHere = () => panel === "master" ? null : chosenTrack()?.id;
const findPlug = (id) => [...project()?.plugs ?? [], ...project()?.tracks.flatMap((track) => track.plugs ?? []) ?? []].find((plug) => plug.id === id);
/** The one that is open, when it belongs to what the panel shows. */
const plugHere = () => ["strip", "master"].includes(panel) && chainHere() !== undefined ? chainOf(chainHere()).find((plug) => plug.id === openPlug) : undefined;
/** How it is at the moment. One that fell too often is out, and that is all there is to say. */
const plugState = (id) => { const state = whole.plugs[id] ?? { state: "loading" }; return state.state === "out" ? { ...state, error: "plug_out" } : state; };
const inMilliseconds = (frames) => `${(frames / (project()?.rate ?? 48000) * 1000).toFixed(1)} ms`;
/** Some makers name the kind once more beside their own name. */
const plugMaker = (maker) => maker.replace(/ (CLAP|VST3?)$/i, "");

/** event: the press that asked for it. One that came from the keyboard takes the focus along, into the panel and back. */
function showPlug(id, event) {
  const before = openPlug;
  openPlug = id;
  refresh();
  const desk = document.querySelector(".desk"), row = document.querySelector(`.plugs [data-plug="${before}"]`);
  desk?.scrollTo(0, 0);
  // On a phone the page itself scrolls, and the knobs would begin below its edge.
  if (id !== null) desk?.scrollIntoView(); else row?.scrollIntoView({ block: "nearest" });
  if (event?.detail === 0) (id === null ? row : desk?.querySelector(".plug button"))?.focus();
}

// ---------------------------------------------------------------- the plug-ins of a track or of the mix

function plugSection(track) {
  if (whole.shelf === null && !chainOf(track).length) return null;
  return h("section", { className: "plugs" }, h("h3", {}, t("plugs")),
    part("div", "part", () => [chainOf(track).map(({ id, name, on, wet }) => [id, name, on, wet, { ...plugState(id), knobs: 0 }]), whole.shelf === null, recording, me.role, track !== null && trackOf(track)?.monitor], () => {
      const chain = chainOf(track), may = is("engineer"), fixed = !may || recording;
      const delay = chain.reduce((sum, { id }) => sum + (plugState(id).delay ?? 0), 0);
      const row = (plug, place) => {
        const { state, error, mono, delay } = plugState(plug.id), broken = ["failed", "out"].includes(state);
        const about = state === "loading" ? t("loading") : [plugMaker(plug.maker), plug.wet < 1 && `${t("plug_wet")} ${percent(plug.wet)}`, mono && t("plug_mono"), delay > 0 && t("plug_delay", inMilliseconds(delay))].filter(Boolean).join(" · ");
        return h("li", {}, h("input", { type: "checkbox", checked: plug.on, "aria-label": t("plug_on", plug.name), title: t("plug_on", plug.name), disabled: !may, onchange: (event) => act("plug_on", { plug: plug.id, on: event.target.checked }) }),
          broken ? h("div", { className: "what" }, h("b", {}, h("bdi", {}, plug.name)))
            : h("button", { type: "button", className: "what", title: t("plug_open", plug.name), "data-plug": plug.id, onclick: (event) => showPlug(plug.id, event) }, h("b", {}, h("bdi", {}, plug.name)), h("span", { className: "muted" }, about)),
          small("up", t("plug_up", plug.name), () => act("move_plug", { plug: plug.id, to: place - 1 }), "small quiet", { disabled: fixed || place === 0 }),
          small("down", t("plug_down", plug.name), () => act("move_plug", { plug: plug.id, to: place + 1 }), "small quiet", { disabled: fixed || place === chain.length - 1 }),
          small("remove", t("plug_remove", plug.name), async () => { if (await act("remove_plug", { plug: plug.id })) toast(t("plug_removed", plug.name)); }, "small quiet", { disabled: fixed }),
          error && whole.shelf && h("div", { className: "wide toolbar" }, h("span", { className: "error" }, problem(error)), broken && may && button(t("plug_again"), () => act("plug_again", { plug: plug.id }), "small", { symbol: "refresh", disabled: recording })));
      };
      return [chain.length > 0 && h("ul", { className: "list" }, chain.map(row)),
        whole.shelf === null ? h("p", { className: "error" }, t("plugs_not_here")) : [
          (track === null || !chain.length) && h("p", { className: "muted" }, t(track === null ? "plugs_master_help" : "plugs_track_help")),
          track !== null && trackOf(track)?.monitor && delay > 0 && h("p", { className: "muted" }, t("plugs_live", inMilliseconds(delay))),
          chain.length > 0 && plugLoad(chain[0].id),
          may && h("div", { className: "actions" }, button(t("plug_add"), () => addPlug(track), "small", { symbol: "plus", disabled: recording || chain.length >= MOST_PLUGS, title: chain.length >= MOST_PLUGS ? t("error_too_many_plugs") : "" }))]];
    }));
}

/** How much of the processor the chain needs that begins with this one, and whether that is too much. */
function plugLoad(first) {
  const text = h("p", { className: "muted" });
  let [seen, until] = [null, 0];
  return follow(text, () => {
    const { load, late } = now.plugs?.find((chain) => chain.plug === first) ?? {};
    if (seen !== null && late > seen) until = Date.now() + 5000;
    seen = late ?? null;
    const words = load === undefined ? "" : until > Date.now() ? t("plugs_late") : t("plugs_load", `${Math.round(load * 100)}%`);
    if (text.textContent !== words) { text.textContent = words; text.className = until > Date.now() ? "error" : "muted"; }
  });
}

// ---------------------------------------------------------------- the knobs of one

/** One that gives its knobs in the order of their numbers, which mean nothing, has no order of its own: then by name. */
function sortKnobs(knobs) {
  const scattered = knobs.length > 3 && knobs[0].id > 1e5 && knobs.every((knob, index) => !index || knob.id > knobs[index - 1].id);
  return scattered ? [...knobs].sort((one, two) => one.name.localeCompare(two.name, "en", { numeric: true })) : knobs;
}

/** The groups that the maker made, or else those with the same number in their names, like the bands of an equalizer. */
function groupKnobs(knobs) {
  const by = (pick) => knobs.reduce((groups, knob) => groups.set(pick(knob), [...groups.get(pick(knob)) ?? [], knob]), new Map());
  const own = by((knob) => knob.group), numbers = by((knob) => knob.name.match(/(?:^|\s|#)(\d{1,2})(?=\s|$)/)?.[1] ?? "");
  if (own.size > 1 && knobs.length >= own.size * 2) return own;
  if (numbers.size > 2 && knobs.length >= numbers.size * 3) return new Map([...numbers].sort(([one], [two]) => Number(one || -1) - Number(two || -1)));
  return new Map([["", knobs]]);
}

/** Some write six digits after the point. */
const shorter = (text) => text.replace(/-?\d+\.\d{3,}/g, (number) => String(Number(Math.abs(number) < 1 ? Number(number).toPrecision(2) : Number(number).toFixed(2))));

async function readKnobs(view) {
  if (view.reads) return;
  view.reads = true;
  try {
    const { knobs, changed } = await ask(`plugs/${view.id}`);
    const maker = findPlug(view.id)?.maker ?? "", picture = PLUG_PICTURES.find(([name]) => name.test(maker))?.[1];
    [view.seen, view.knobs] = [changed, sortKnobs(knobs.filter((knob) => !picture?.test(knob.name)))];
    for (const knob of view.knobs) view.rows.get(knob.id)?.show(knob.value, knob.text);
    refresh();
  } catch { /* the connection says so itself */ }
  view.reads = false;
}

const YES_NO = /^(on|off|yes|no|true|false|enabled|disabled|0|1)$/i;

/** One knob, as the plug-in describes it. show: tells it what the plug-in says now. */
function plugKnob(view, knob) {
  const { id, name, least, most, steps, choices } = knob, disabled = !is("engineer"), step = steps ? (most - least) / steps : 0;
  let touched = 0;
  const set = (value) => { touched = Date.now(); send(`turn${view.id} ${id}`, "turn", { plug: view.id, knob: id, value }); };
  const rests = () => Date.now() - touched > 400, label = h("bdi", {}, name);
  if (knob.shows) {
    const output = h("output", {}, shorter(knob.text));
    return { element: h("div", { className: "knob" }, h("span", {}, label), output), show: (_, text) => { output.textContent = shorter(text); } };
  }
  if (steps === 1 && choices.every((choice) => YES_NO.test(choice.trim()))) {
    const element = check(label, knob.value > least, (on) => set(on ? most : least), { disabled }), input = element.firstChild;
    return { element, show: (value) => { if (rests()) input.checked = value > least; } };
  }
  if (choices.length > 1) {
    const place = (value) => String(Math.round((value - least) / step));
    const input = choice(name, choices.map((words, index) => [index, words]), place(knob.value), (index) => set(Math.min(most, least + index * step)), { disabled });
    return { element: h("label", { className: "knob" }, h("span", {}, label), input), show: (value) => { if (rests()) input.value = place(value); } };
  }
  const output = h("output", {}, shorter(knob.text));
  const input = h("input", { type: "range", min: least, max: most, step: step || "any", value: knob.value, "aria-label": name, "aria-valuetext": shorter(knob.text), disabled, oninput: () => set(Number(input.value)),
    ondblclick: () => { if (disabled) return; input.value = knob.usual; set(knob.usual); } });
  return { element: h("label", { className: "knob" }, h("span", {}, label), input, output), show: (value, text) => {
    if (rests()) input.value = value;
    const words = shorter(text);
    if (output.textContent !== words) { output.textContent = words; input.setAttribute("aria-valuetext", words); }
  } };
}

/** In the panel under the song, in place of the track's own page. */
function plugPanel({ id }) {
  if (plugView?.id !== id) plugView = { id, knobs: null, seen: -1, group: null, text: "", rows: new Map(), reads: false };
  const view = plugView, may = is("engineer"), state = () => plugState(id);
  const presets = () => whole.plug_presets.filter((preset) => preset.kind === findPlug(id)?.kind && preset.code === findPlug(id)?.code);
  const head = part("div", "toolbar", () => { const plug = findPlug(id); return [plug?.on, state().state, state().error, presets(), me.role, recording]; }, () => {
    const plug = findPlug(id), { error, mono, delay } = state();
    if (!plug) return [];
    const preset = h("select", { "aria-label": t("preset") }, options([["", t("preset_choose")], ...presets().map((item) => [item.id, item.name])], ""));
    const chosenPreset = () => presets().find((item) => item.id === preset.value);
    return [button(t(panel === "master" ? "plug_back_master" : "plug_back"), (event) => showPlug(null, event), "small"),
      h("div", { className: "who" }, h("h3", {}, h("bdi", {}, plug.name)), h("span", { className: "muted" }, [plugMaker(plug.maker), PLUG_KINDS[plug.kind], mono && t("plug_mono"), delay > 0 && t("plug_delay", inMilliseconds(delay))].filter(Boolean).join(" · "))),
      check(t("plug_works"), plug.on, (on) => act("plug_on", { plug: id, on }), { disabled: !may }),
      knob(t("plug_wet"), () => findPlug(id)?.wet ?? 1, (wet) => { if (findPlug(id)) findPlug(id).wet = wet; send(`wet${id}`, "plug_wet", { plug: id, wet }); }, { min: 0, max: 1, step: 0.01, text: percent, rest: 1 }),
      error && h("span", { className: "error" }, problem(error)), ["failed", "out"].includes(state().state) && may && button(t("plug_again"), () => act("plug_again", { plug: id }), "small", { symbol: "refresh", disabled: recording }), h("span", { className: "space" }),
      may && h("div", { className: "actions" }, presets().length > 0 && [preset, button(t("plug_preset_use"), () => { if (chosenPreset()) act("use_plug_preset", { plug: id, preset: preset.value }); }, "small"),
        small("remove", t("preset_remove"), () => { const found = chosenPreset(); if (found) confirmed(t("preset_remove_question", found.name), t("plug_preset_remove_help"), t("preset_remove"), () => act("remove_plug_preset", { preset: found.id })); }, "small quiet")],
        button(t("preset_keep"), () => {
          const box = dialog(t("preset_keep"), form([h("p", {}, t("plug_preset_help")), field(t("plug_preset_name"), h("input", { name: "name", required: true, maxLength: 60, dir: "auto" }))], t("preset_keep"),
            async (data) => { await ask("do", { do: "keep_plug_preset", plug: id, name: data.get("name") }); box.close(); }));
        }, "small", { symbol: "save" }))];
  });
  const shape = () => view.knobs?.map((knob) => [knob.id, knob.name, knob.group, knob.least, knob.most, knob.steps, knob.choices.length, knob.shows]);
  const choose = (group) => { view.group = group; refresh(); };
  const tools = part("div", "toolbar", () => [shape(), view.group], () => {
    const groups = [...groupKnobs(view.knobs ?? []).keys()], words = (group) => group.replaceAll("/", " › ") || t("plug_rest");
    if (groups.length > 1 && !groups.includes(view.group)) view.group = groups[0];
    return [groups.length > 9 ? h("label", { className: "toolbar" }, t("plug_groups"), choice(t("plug_groups"), groups.map((group) => [group, words(group)]), view.group, choose))
      : groups.length > 1 && h("div", { className: "actions", role: "group", "aria-label": t("plug_groups") }, groups.map((group) => button(h("bdi", {}, words(group)), () => choose(group), "small", { "aria-pressed": String(view.group === group) }))),
      view.knobs?.length > 16 && h("input", { type: "search", value: view.text, placeholder: t("plug_search"), "aria-label": t("plug_search"), oninput: (event) => { view.text = event.target.value; refresh(); } })];
  });
  const knobs = part("div", "", () => [shape(), view.group, view.text, me.role, state().state], () => {
    view.rows.clear();
    if (!view.knobs || !view.knobs.length && state().state === "loading") return h("p", { className: "empty" }, t("loading"));
    if (!view.knobs.length) return h("p", { className: "empty" }, t("plug_no_knobs"));
    const wanted = view.text.trim().toLowerCase().split(/\s+/).filter(Boolean), groups = groupKnobs(view.knobs);
    const shown = wanted.length ? view.knobs.filter(({ name, group }) => wanted.every((word) => `${name} ${group}`.toLowerCase().includes(word))) : groups.get(view.group) ?? view.knobs;
    if (!shown.length) return h("p", { className: "empty" }, t("nothing_found"));
    return h("div", { className: "knobs" }, shown.map((knob) => { const row = plugKnob(view, knob); view.rows.set(knob.id, row); return row.element; }));
  });
  readKnobs(view);
  return follow(h("div", { className: "plug" }, h("div", { className: "bar" }, head, tools), knobs), () => {
    for (const { plug, knob, value, text } of turned) if (plug === id) {
      view.rows.get(knob)?.show(value, text);
      const known = view.knobs?.find((other) => other.id === knob);
      if (known) [known.value, known.text] = [value, text];
    }
    if ((whole.plugs[id]?.knobs ?? -1) > view.seen) readKnobs(view);
  });
}

// ---------------------------------------------------------------- choosing one

async function readInstalled() {
  const { number } = whole.shelf;
  if (installed?.number === number) return;
  try { installed = { number, ...await ask("plugs") }; } catch (error) { toast(error.message); }
  refresh();
}

const WORKS = [...Object.keys(PLUG_WORK), "other"];
const workOf = (does) => WORKS.find((work) => does.some((word) => PLUG_WORK[work]?.includes(word))) ?? "other";

function addPlug(track) {
  let [text, kind, work, busy, looks] = ["", "", "", false, false];
  const plays = ({ does }) => does.includes("instrument");
  const good = () => (installed?.plugs ?? []).filter((plug) => !plug.error);
  const kinds = () => Object.keys(PLUG_KINDS).filter((name) => installed?.folders.some((folder) => folder.kind === name));
  /** Many come as more than one kind. One of them is enough. */
  const once = (plugs) => [...kinds().flatMap((name) => plugs.filter((plug) => plug.kind === name)).reduce((found, plug) => { const same = `${plug.name}|${plugMaker(plug.maker)}`.toLowerCase(); return found.has(same) ? found : found.set(same, plug); }, new Map()).values()];
  const effects = () => { const right = good().filter((plug) => !plays(plug) && (!kind || plug.kind === kind)); return kind ? right : once(right); };
  const found = () => {
    const words = text.trim().toLowerCase().split(/\s+/).filter(Boolean);
    return effects().filter((plug) => (!work || workOf(plug.does) === work) && words.every((word) => `${plug.name} ${plug.maker} ${plug.does.join(" ")}`.toLowerCase().includes(word)))
      .sort((one, two) => WORKS.indexOf(workOf(one.does)) - WORKS.indexOf(workOf(two.does)) || one.name.localeCompare(two.name, "en", { numeric: true }));
  };
  const add = async (plug) => {
    busy = true;
    refresh();
    try {
      const { id } = await ask("do", { do: "add_plug", track, kind: plug.kind, code: plug.code });
      await load();
      box.close();
      if ((track === null) === (panel === "master")) showPlug(id);
    } catch (error) { busy = false; state.textContent = error.message; refresh(); }
  };
  const look = async () => {
    const before = whole.version;
    looks = true;
    refresh();
    if (await act("look_for_plugs")) do {
      await new Promise((resolve) => setTimeout(resolve, 300));
      try { await load(); } catch { break; }
      refresh();
    } while (box.isConnected && (looking || whole.version === before));
    looks = false;
    refresh();
  };
  const state = h("p", { className: "error", role: "alert" });
  const rows = part("div", "pick", () => [installed?.number, whole.shelf.number, text, kind, work, busy], () => {
    if (installed?.number !== whole.shelf.number) readInstalled();
    if (!installed) return h("p", { className: "empty" }, t("loading"));
    if (!good().length) return h("p", { className: "empty" }, t("plugs_none"));
    const shown = found();
    if (!shown.length) return h("p", { className: "empty" }, t("nothing_found"));
    return h("ul", { className: "list" }, shown.map((plug) => h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, plug.name)),
      h("span", { className: "muted" }, [t(`does_${workOf(plug.does)}`), plugMaker(plug.maker), PLUG_KINDS[plug.kind], plug.mono && t("plug_mono")].filter(Boolean).join(" · "))),
      button(t("plug_add_this"), () => add(plug), "small", { "aria-label": t("plug_add_named", plug.name), disabled: busy }))));
  });
  const works = part("div", "toolbar", () => [installed?.number, looks, looking], () => [
    looks ? [looking && h("progress", { value: looking.done, max: Math.max(1, looking.all) }), h("span", { className: "muted", role: "status" }, looking ? t("plugs_looking", `${looking.done} / ${looking.all}`) : t("loading"))]
      : [button(t("plugs_look"), look, "small", { symbol: "refresh", disabled: recording }), installed && good().some(plays) && h("span", { className: "muted" }, t("plugs_instruments"))]]);
  const broken = part("div", "", () => installed?.number, () => {
    const list = [...installed?.files.map((file) => [file.file.split("/").pop(), file.file, file]) ?? [], ...installed?.plugs.filter((plug) => plug.error).map((plug) => [plug.name, plug.file, plug]) ?? []];
    return list.length ? h("details", {}, h("summary", {}, t("plugs_failed", list.length)), h("ul", { className: "list" }, list.map(([name, file, { kind, error, why }]) => h("li", {}, h("div", { className: "what" },
      h("b", {}, h("bdi", {}, name), " ", h("span", { className: "muted" }, PLUG_KINDS[kind])), h("span", {}, problem(error)), h("span", { className: "muted" }, ltr(why || file))))))) : [];
  });
  const places = part("div", "", () => [installed?.number, Boolean(installed && !good().length)], () => h("details", { open: Boolean(installed && !good().length) }, h("summary", {}, t("plugs_folders")),
    h("div", { className: "part" }, h("p", { className: "muted" }, t("plugs_folders_help", kinds().map((name) => PLUG_KINDS[name]).join(", "))), h("ul", { className: "list" }, installed?.folders.map(({ kind, path }) => h("li", {}, h("b", {}, PLUG_KINDS[kind]), ltr(path)))))));
  const box = dialog(t("plug_add"), [
    h("div", { className: "toolbar find" }, h("input", { type: "search", placeholder: t("plugs_find"), "aria-label": t("plugs_find"), oninput: (event) => { text = event.target.value; refresh(); } }),
      choice(t("plugs_does"), [["", t("does_all")], ...WORKS.map((name) => [name, t(`does_${name}`)])], "", (value) => { work = value; refresh(); }),
      part("div", "", () => kinds().join(), () => choice(t("plugs_kind"), [["", t("plugs_all_kinds")], ...kinds().map((name) => [name, PLUG_KINDS[name]])], kind, (value) => { kind = value; refresh(); }))),
    rows, state, works, broken, places], [], "wide");
  refresh();
}
