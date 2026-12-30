"use strict";
// The KORG: what is connected, backups of its data with their check sums, new sets made of banks, and what is
// known about every model. The original backups are never changed.

let korg = null;                 // {sets, models, styles}
let korgSection = "connection";
let setOpen = null;              // the set whose files are shown
let setsAbout = {};              // id → its files
let plan = { name: "", model: "pa4x", base: "", pieces: [] };
let planned = null;              // what the new set would hold
let compared = null;

/** The KORG that files are made for. An empty one: it is not in the list. */
function korgModel() {
  const kept = localStorage.getItem("korg-model");
  return kept === "" || korg.models.some(({ id }) => id === kept) ? kept : "pa4x";
}
const modelField = (model, change) => field(t("model"), choice(t("model"), [...korg.models.map(({ id, name }) => [id, name]), ["", t("korg_file_other")]], model, (model) => { localStorage.setItem("korg-model", model); change(model); }));
const modelName = (id) => korg?.models.find((model) => model.id === id)?.name ?? t("model_unknown");
async function readKorg() {
  try { korg = await ask("korg"); korgStyles = korg.styles; } catch (error) { toast(error.message); }
  refresh();
}
async function korgDo(what, more = {}) { return ask("korg", { do: what, ...more }); }

function korgPage() {
  readKorg();
  const sections = { connection: korgConnection, sets: korgSets, build: korgBuild, styles: korgRhythms, models: korgModels, links: korgLinks };
  return [pageHead(t("page_korg")), h("div", { className: "page-body" }, h("div", { className: "settings" },
    h("nav", { className: "sections", "aria-label": t("page_korg") }, Object.keys(sections).map((name) => h("button", { type: "button", "aria-current": String(name === korgSection), onclick: () => { korgSection = name; draw(); } }, t(`korg_${name}`)))),
    h("div", { className: "part" }, sections[korgSection]())))];
}

// ---------------------------------------------------------------- over the cable

const hexes = (bytes) => bytes.map((byte) => byte.toString(16).toUpperCase().padStart(2, "0")).join(" ");
/** KORG's own number is 42 hex; the numbers after it say which instrument answered. */
function identity(bytes) {
  if (bytes[0] !== 0xF0 || bytes[1] !== 0x7E || bytes[3] !== 0x06 || bytes[4] !== 0x02) return null;
  if (bytes[5] !== 0x42) return t("korg_other_maker");
  return t("korg_answered", `${hexes(bytes.slice(6, 10))} · ${bytes.slice(10, 14).reverse().join(".")}`);
}

/** A Pa on its USB cable. KORG's manuals give it two names, KEYBOARD for what it says and SOUND for what it is told. On
    Linux one name can be both. */
function korgAtHand({ inputs = [], outputs = [] } = {}) {
  for (const korg_in of inputs) {
    const korg_out = [korg_in.replace(/ KEYBOARD$/, " SOUND"), korg_in].find((name) => outputs.includes(name));
    if (korg_out && (korg_out !== korg_in || /\b(korg|pa-?\d)/i.test(korg_in))) return { name: korg_in.replace(/^.*:| (KEYBOARD|SOUND)$/g, ""), wires: { korg_in, korg_out } };
  }
}

function korgConnection() {
  const may = is("engineer"), send = (more) => act("korg", { ask: more });
  const number = (name, label, value, min, max) => field(label, h("input", { type: "number", className: "ltr", name, min, max, value, required: true }));
  return [h("h2", {}, t("korg_connection")), h("p", {}, t("korg_connect_help")), part("div", "card", () => [whole.midi, whole.wires, me.role], () => {
    const { wires } = whole, ports = (list, own) => [["", t("midi_none")], ...[...new Set([...(list ?? []), ...(own ? [own] : [])])].map((name) => [name, name])];
    const set = (change) => act("wires", { wires: { ...wires, ...change } }), lamp = (on) => h("span", { className: `lamp ${on ? "good" : "wait"}` }, t(on ? "midi_connected" : "midi_away"));
    const found = may && !(wires.korg_in && wires.korg_out) && korgAtHand(whole.midi ?? {});
    return [found && h("div", { className: "actions" }, h("span", { className: "lamp good" }, t("korg_found", found.name)), button(t("korg_use", found.name), () => set(found.wires), "main")),
      h("div", { className: "columns" },
      field(t("korg_from"), choice(t("korg_from"), ports(whole.midi?.inputs, wires.korg_in), wires.korg_in ?? "", (value) => set({ korg_in: value || null }), { disabled: !may }), wires.korg_in && lamp(whole.midi?.korg?.[0])),
      field(t("korg_to"), choice(t("korg_to"), ports(whole.midi?.outputs, wires.korg_out), wires.korg_out ?? "", (value) => set({ korg_out: value || null }), { disabled: !may }), wires.korg_out && lamp(whole.midi?.korg?.[1]))),
      !(whole.midi?.inputs?.length || whole.midi?.outputs?.length) && h("p", { className: "muted" }, t("midi_nothing")),
      check(t("korg_clock"), wires.clock, (clock) => set({ clock }), { disabled: !may }), h("p", { className: "muted" }, t("korg_clock_help"))];
  }),
  may && part("div", "card", () => Boolean(whole.wires.korg_out), () => [h("h3", {}, t("korg_remote")), h("div", { className: "actions" }, button(t("korg_who"), () => send({ what: "who" }), "", { symbol: "search" }), button(t("korg_start"), () => send({ what: "start" }), "", { symbol: "play" }), button(t("korg_stop"), () => send({ what: "stop" }), "", { symbol: "stop" }), button(t("korg_quiet"), () => send({ what: "quiet" }))),
    form([h("p", { className: "muted" }, t("korg_choose_help")), h("div", { className: "columns" }, number("channel", t("midi_channel"), 1, 1, 16), number("high", "Bank MSB (CC 0)", 0, 0, 127), number("low", "Bank LSB (CC 32)", 0, 0, 127), number("program", "Program", 0, 0, 127))], t("korg_choose"),
      async (data) => { await ask("do", { do: "korg", ask: { what: "choose", ...Object.fromEntries(["channel", "high", "low", "program"].map((name) => [name, Number(data.get(name))])) } }); })]),
  h("h3", {}, t("korg_said")), part("ul", "list", () => whole.korg, () => whole.korg.length ? [...whole.korg].reverse().map((line) => h("li", {}, h("div", { className: "what" }, identity(line.bytes) && h("b", {}, identity(line.bytes)), ltr(hexes(line.bytes))), h("span", { className: "muted" }, date(line.time)))) : h("li", { className: "empty" }, t("korg_silent"))),
  h("p", { className: "muted" }, t("korg_real"))];
}

// ---------------------------------------------------------------- backups

/** The buttons that bring a backup here, for those who may. */
function addSets() {
  if (!is("engineer")) return null;
  const folder = h("input", { type: "file", webkitdirectory: true, multiple: true, hidden: true, onchange: () => { const files = [...folder.files]; folder.value = ""; bringSets(files); } });
  const zip = h("input", { type: "file", accept: ".zip", hidden: true, onchange: () => { const [file] = zip.files; zip.value = ""; if (file) bringZip(file); } });
  return [button(t("set_add_folder"), () => folder.click(), "main", { symbol: "upload" }), button(t("set_add_zip"), () => zip.click(), "", { symbol: "upload" }), folder, zip];
}

function korgSets() {
  const may = is("engineer");
  return [h("div", { className: "toolbar" }, h("h2", {}, t("korg_sets")), addSets()),
    h("p", {}, t("sets_help")),
    part("div", "part", () => [korg?.sets, setOpen, setsAbout[setOpen], compared, me.role], () => {
      if (!korg) return h("p", { className: "empty" }, t("loading"));
      if (!korg.sets.length) return h("p", { className: "empty" }, t("no_sets"));
      return h("ul", { className: "list" }, korg.sets.map((set) => h("li", { className: setOpen === set.id ? "now" : "" }, h("div", { className: "what" }, h("b", {}, h("bdi", {}, set.name)),
        h("span", { className: "muted" }, set.model ? modelName(set.model) : t("model_unknown"), " · ", t("files_count", set.count ?? set.files?.length ?? 0), " · ", ltr(size(set.size ?? 0)), " · ", date(set.created), set.kind === "made" && [" · ", t("set_made")]),
        set.note && h("span", {}, h("bdi", {}, set.note)), set.checked && h("span", { className: set.checked[1] ? "muted" : "error" }, t(set.checked[1] ? "set_same" : "set_changed", date(set.checked[0])))),
        button(t(setOpen === set.id ? "set_close" : "set_show"), () => openSet(setOpen === set.id ? null : set.id), "small"),
        is("musician") && button(t("set_verify"), async () => { try { const { changed } = await korgDo("verify", { id: set.id }); toast(changed.length ? t("set_files_changed", changed.join(", ")) : t("set_all_same")); readKorg(); } catch (error) { toast(error.message); } }, "small", { symbol: "verify" }),
        may && h("a", { className: "button small", href: `/api/korg/${set.id}/zip`, download: "" }, icon("download"), "ZIP"),
        may && small("edit", t("set_edit"), () => editSet(set), "small quiet"),
        is("admin") && small("remove", t("set_remove"), () => confirmed(t("set_remove_question", set.name), t("set_remove_help"), t("set_remove"), async () => { try { await korgDo("remove", { id: set.id }); } catch (error) { toast(error.message); } readKorg(); }), "small quiet"),
        setOpen === set.id && setsAbout[set.id] && h("div", { className: "scroll-x wide" }, filesTable(setsAbout[set.id].files)))));
    }),
    part("div", "part", () => [korg?.sets.map((set) => [set.id, set.name]), compared], () => korg?.sets.length > 1 && [h("h3", {}, t("sets_compare")), form(h("div", { className: "columns" }, ["one", "two"].map((name, index) =>
      field(t(`compare_${name}`), h("select", { name }, options(korg.sets.map((set) => [set.id, set.name]), korg.sets[index].id))))), t("sets_compare"), async (data) => { compared = await korgDo("compare", { one: data.get("one"), two: data.get("two") }); refresh(); }),
      compared && h("div", { className: "card" }, h("p", {}, t("compare_same", compared.same)), [["first", compared.first], ["second", compared.second], ["different", compared.different.map((file) => file.path)]].map(([name, files]) =>
        files.length > 0 && h("div", {}, h("b", {}, t(`compare_${name}`)), h("ul", {}, files.map((path) => h("li", {}, ltr(path)))))))])];
}

/** What a folder of a set holds, in the words of the instrument. */
const FOLDERS = ["STYLE", "SOUND", "PERFORM", "PAD", "SONGBOOK", "GLOBAL", "PCM", "SONG", "KEYBOARDSET", "MULTISMP", "SAMPLES"];
function filesTable(files, more) {
  const groups = new Map();
  for (const file of files) {
    const folder = file.path.includes("/") ? file.path.split("/")[0].toUpperCase() : "";
    groups.set(folder, [...(groups.get(folder) ?? []), file]);
  }
  return h("table", { className: "data" }, h("tbody", {}, [...groups].flatMap(([folder, list]) => [h("tr", {}, h("th", { scope: "rowgroup", colSpan: more ? 3 : 2 }, FOLDERS.includes(folder) ? t(`folder_${folder}`) : "", " ", ltr(folder))),
    ...list.map((file) => h("tr", {}, h("td", {}, ltr(file.path.split("/").slice(1).join("/") || file.path), factoryBank(file.path) && h("span", { className: "muted" }, ` · ${t("factory")}`)), h("td", { className: "size" }, size(file.size)), more && h("td", {}, more(file))))])));
}
const factoryBank = (path) => /^(STYLE|PAD)\/BANK\d+\./i.test(path);

async function openSet(id) {
  setOpen = id;
  if (id && !setsAbout[id]) { try { setsAbout[id] = await ask(`korg/${id}`); } catch (error) { toast(error.message); } }
  refresh();
}

const modelChoice = (name, selected, all = false) => h("select", { name }, options([...(all ? [] : [["", t("model_unknown")]]), ...korg.models.filter((model) => !all || model.set === "SET").map((model) => [model.id, model.name])], selected));
function editSet(set) {
  const box = dialog(t("set_edit"), form([field(t("set_name"), h("input", { name: "name", required: true, maxLength: 100, value: set.name })), field(t("model"), modelChoice("model", set.model)), field(t("set_note"), h("textarea", { name: "note", rows: 3, maxLength: 1000, value: set.note }))],
    t("save"), async (data) => { await korgDo("edit", { id: set.id, name: data.get("name"), model: data.get("model"), note: data.get("note") }); box.close(); readKorg(); }));
}

/** Asks once for the model, because the files do not say it. */
function askModel(title) {
  return new Promise((resolve) => {
    let answer = null;
    const box = dialog(title, form([h("p", {}, t("set_model_help")), field(t("model"), modelChoice("model", "pa4x"))], t("set_add"), async (data) => { answer = data.get("model"); box.close(); }));
    box.addEventListener("close", () => resolve(answer));
  });
}

/** A folder with one set or with several: each .SET folder becomes a backup of its own. */
async function bringSets(files) {
  const sets = new Map();
  for (const file of files) {
    const path = file.webkitRelativePath.split("/"), place = path.findIndex((name) => /\.(SET|KST)$/i.test(name));
    const name = path[place < 0 ? 0 : place], inside = path.slice((place < 0 ? 0 : place) + 1).join("/");
    if (!inside || /(^|\/)(\.|Thumbs\.db|desktop\.ini)/i.test(inside)) continue;
    const key = path.slice(0, (place < 0 ? 0 : place) + 1).join("/");
    if (!sets.has(key)) sets.set(key, { name, files: [] });
    sets.get(key).files.push([inside, file]);
  }
  if (!sets.size) return toast(problem("empty_set"));
  const model = await askModel(t("sets_adding", sets.size));
  if (model === null) return;
  for (const set of sets.values()) {
    let id;
    try {
      ({ id } = await korgDo("begin"));
      let done = 0;
      for (const [path, file] of set.files) { await upload(`korg-file?${new URLSearchParams({ id, path })}`, file); done += 1; toast(`${withoutEnding(set.name)}: ${outOf(done, set.files.length)}`); }
      await korgDo("finish", { id, name: set.name, model });
      toast(t("set_added", withoutEnding(set.name)));
    } catch (error) { toast(`${withoutEnding(set.name)}: ${error.message}`); if (id) korgDo("drop", { id }).catch(() => {}); }
  }
  readKorg();
}
async function bringZip(file) {
  const model = await askModel(withoutEnding(file.name));
  if (model === null) return;
  toast(t("import_works", withoutEnding(file.name)));
  try { await upload(`korg-zip?${new URLSearchParams({ name: file.name, model })}`, file, (part) => toast(`${t("import_works", withoutEnding(file.name))} ${Math.round(part * 100)}%`)); toast(t("set_added", withoutEnding(file.name))); } catch (error) { toast(error.message); }
  readKorg();
}

// ---------------------------------------------------------------- a new set out of banks

function korgBuild() {
  const change = (more) => { plan = { ...plan, ...more }; planned = null; refresh(); };
  const body = () => ({ name: plan.name, model: plan.model, base: plan.base || null, pieces: plan.pieces.map(({ set, path, to }) => ({ set, path, to })) });
  return [h("h2", {}, t("korg_build")), h("p", {}, t("build_help")), part("div", "part", () => [korg?.sets.map((set) => [set.id, set.name]), plan, setsAbout, planned, me.role], () => {
    if (!korg) return h("p", { className: "empty" }, t("loading"));
    if (!korg.sets.length) return [h("p", { className: "empty" }, t("no_sets")), h("div", { className: "actions" }, addSets())];
    const from = plan.source ?? korg.sets[0].id;
    if (!setsAbout[from]) ask(`korg/${from}`).then((about) => { setsAbout = { ...setsAbout, [from]: about }; refresh(); }).catch((error) => toast(error.message));
    const chosenFile = (file) => plan.pieces.find((piece) => piece.set === from && piece.path === file.path);
    return [h("div", { className: "card" }, h("div", { className: "columns" },
      field(t("set_name"), h("input", { value: plan.name, maxLength: 100, onchange: (event) => change({ name: event.target.value }) })),
      field(t("build_model"), choice(t("build_model"), korg.models.filter((model) => model.set === "SET").map((model) => [model.id, model.name]), plan.model, (model) => change({ model }))),
      field(t("build_base"), choice(t("build_base"), [["", t("build_empty")], ...korg.sets.map((set) => [set.id, set.name])], plan.base, (base) => change({ base })), t("build_base_help")))),
      h("h3", {}, t("build_pieces")), field(t("build_from"), choice(t("build_from"), korg.sets.map((set) => [set.id, set.name]), from, (source) => change({ source }))),
      setsAbout[from] && h("div", { className: "list scroll-x" }, filesTable(setsAbout[from].files, (file) => {
        if (factoryBank(file.path)) return h("span", { className: "muted" }, t("factory_not_copied"));
        const piece = chosenFile(file), bank = file.path.match(/^(.*?)(\d+)(\.[^.]+)$/);
        return h("div", { className: "toolbar" }, check(t("build_take"), Boolean(piece), (on) => change({ pieces: on ? [...plan.pieces, { set: from, path: file.path, to: file.path }] : plan.pieces.filter((other) => other !== piece) })),
          piece && bank && h("label", { className: "toolbar" }, t("build_to"), h("input", { type: "number", className: "ltr bank", min: 1, max: 40, value: Number(piece.to.match(/(\d+)\.[^.]+$/)[1]), onchange: (event) => {
            const number = Math.min(40, Math.max(1, Math.round(Number(event.target.value)) || 1));
            change({ pieces: plan.pieces.map((other) => other === piece ? { ...piece, to: `${bank[1]}${String(number).padStart(bank[2].length, "0")}${bank[3]}` } : other) });
          } })));
      })),
      h("div", { className: "toolbar" }, h("span", {}, t("build_chosen", plan.pieces.length)), h("span", { className: "space" }), plan.pieces.length > 0 && button(t("build_clear"), () => change({ pieces: [] }), "quiet"),
        button(t("build_preview"), async () => { try { planned = await korgDo("preview", { plan: { ...body(), name: plan.name || "SET" } }); refresh(); } catch (error) { toast(error.message); } }, "main", { symbol: "search", disabled: !plan.pieces.length && !plan.base })),
      planned && h("div", { className: "card" }, h("h3", {}, t("build_result")), h("p", {}, t("files_count", planned.count), " · ", ltr(size(planned.size))),
        [["added", planned.added.map((item) => item.path)], ["replaced", planned.replaced.map((item) => item.path)], ["left_out", planned.left_out]].map(([name, files]) => files.length > 0 && h("div", {}, h("b", { className: name === "replaced" ? "error" : "" }, t(`build_${name}`)), h("ul", {}, files.map((path) => h("li", {}, ltr(path)))))),
        planned.notes.map((note) => h("p", {}, korgNote(note, plan.model))),
        is("engineer") && form(planned.replaced.length > 0 && h("label", { className: "check" }, h("input", { type: "checkbox", name: "replace", required: true }), t("build_replace")), t("build_make"), async () => {
          if (!plan.name.trim()) throw new Error(t("build_name_first"));
          await korgDo("make", { plan: { ...body(), replace: planned.replaced.length > 0 } });
          [plan, planned, korgSection] = [{ ...plan, name: "", pieces: [] }, null, "sets"];
          toast(t("build_made"));
          draw();
        }))];
  })];
}
const korgNote = (note, model) => [t(`korg_note_${note.code}`, note.set ?? modelName(model)), note.files?.length > 0 && note.files.length < 30 && h("span", { className: "muted" }, " ", ltr(note.files.join(", ")))];

// ---------------------------------------------------------------- sounds and instruments as files

/** The files that a model takes, the best one first. No model imports a drum kit, so its sounds go there one by one. A
    model whose manual was not read is offered all of them. */
function korgKinds(model, drums) {
  const takes = korg.models.find(({ id }) => id === model)?.samples;
  return (drums ? ["wav", "kmp", "sf2"] : ["kmp", "sf2", "wav"]).filter((kind) => kind === "wav" || !takes || takes[kind]);
}

/** What is done with the file on the instrument, in the words of KORG's manuals. */
const korgSteps = (model, kind, { drums, one, stereo }) => [
  one || kind === "sf2" ? "copy" : `unpack_${kind}`, model === "pa5x" ? "open_pa5x" : "open",
  kind !== "wav" ? model === "pa5x" ? "import_pa5x" : "import" : one ? "load" : model === "pa5x" ? drums ? "folder_drums" : "folder" : "load_all",
  kind === "kmp" && stereo && "both", kind === "wav" && !drums && !one && "zones",
  one ? "use" : `${kind === "wav" && drums ? "kit" : "sound"}${model === "pa5x" ? "_pa5x" : ""}`,
].filter(Boolean).map((step) => t(`korg_step_${step}`));

/** Makes a file for a KORG. instrument: a whole one. Otherwise it is one sound: its id, its shape, and how long it is. */
async function korgFile({ name, instrument = null, sound = null }) {
  const [short, look] = await Promise.all([korgDo("name", { name }), instrument && ask(`instruments/${instrument.id}`), korg || readKorg()]).catch((error) => { toast(error.message); return []; });
  if (!short || !korg) return;
  const drums = Boolean(instrument?.drums), one = Boolean(sound), { frames, stereo, missing } = look ?? { frames: [sound.frames], stereo: 0, missing: 0 };
  const chosen = { model: korgModel(), kind: null, stereo: false };
  const kinds = () => one ? ["wav"] : korgKinds(chosen.model, drums), kind = () => kinds().includes(chosen.kind) ? chosen.kind : kinds()[0];
  const change = (more) => { Object.assign(chosen, more); state.textContent = ""; refresh(); };
  const state = h("p", { className: "muted", role: "status" });
  dialog(t("korg_file_title", name), [
    form([
      h("div", { className: "columns" },
        modelField(chosen.model, (model) => change({ model })),
        field(t("korg_file_name"), h("input", { name: "name", className: "ltr", required: true, maxLength: 16, pattern: "[A-Za-z0-9 _\\-]*[A-Za-z0-9][A-Za-z0-9 _\\-]*", title: t("korg_file_name_help"), value: short.name, autocomplete: "off", spellcheck: false }), t("korg_file_name_help"))),
      part("div", "part", () => [chosen, language], () => {
        const takes = korg.models.find(({ id }) => id === chosen.model)?.samples, most = takes?.frames || 1048576, long = frames.filter((count) => count > most).length;
        return [!one && field(t("korg_file_kind"), choice(t("korg_file_kind"), kinds().map((kind) => [kind, t(`korg_kind_${kind}`)]), kind(), (kind) => change({ kind })), t(`korg_kind_${kind()}_${drums ? "kit" : "help"}`)),
          stereo > 0 && kind() !== "wav" && h("div", {}, check(t("korg_file_stereo", stereo), chosen.stereo, (stereo) => change({ stereo })), h("p", { className: "muted" }, t("korg_file_stereo_help"))),
          h("p", { className: "muted" }, takes ? t("korg_file_manual", modelName(chosen.model)) : t("korg_file_no_manual")),
          long > 0 && h("p", {}, h("span", { className: "lamp wait" }, t(one ? "korg_file_long_one" : "korg_file_long", one ? korgSeconds(most) : long), !one && [" ", t("korg_file_cut", korgSeconds(most))])),
          missing > 0 && h("p", {}, h("span", { className: "lamp wait" }, t("korg_file_missing", missing)))];
      }),
    ], t("korg_file_make"), async (data) => {
      const as = kind(), name = data.get("name").trim().replace(/ +/g, " "), file = `${name}.${one ? "wav" : as === "sf2" ? "sf2" : "zip"}`;
      state.textContent = t("korg_file_works");
      try {
        if (one) await keepFile(`sample/${sound.id}`, file, { do: "korg", shape: sound.shape, name, model: chosen.model });
        else await keepFile(`instruments/${instrument.id}/file?${new URLSearchParams({ as, name, model: chosen.model, stereo: chosen.stereo && as !== "wav" })}`, file);
        state.textContent = t("korg_file_ready", file);
      } catch (error) { state.textContent = ""; throw error; }
    }), state,
    part("div", "part", () => [chosen, language], () => [h("h3", {}, t("korg_import_title")), h("ol", {}, korgSteps(chosen.model, kind(), { drums, one, stereo: chosen.stereo }).map((line) => h("li", {}, line))), h("p", { className: "muted" }, t("korg_file_source"))])]);
}
/** How long so many frames are, at the highest rate that a KORG takes. */
const korgSeconds = (frames) => (frames / 48000).toFixed(1);

// ---------------------------------------------------------------- rhythms, models and links

/** The meter and the tempo as the KORG will show them, by the rule of smf.rs: where a beat is an eighth, the tempo counts quarters. */
const meterOf = ({ beats, steps, tempo }) => steps === 2 && beats > 4 ? `${beats}/8 · ${tempo / 2} BPM` : `${beats}/4 · ${tempo} BPM`;

/** A model takes a whole rhythm from one file, or its parts one after the other, or a program by KORG makes a style of the
    parts. The first kind is the one to begin with. A model whose manual was not read is offered both. */
const rhythmKinds = (rhythms) => ({ parts: ["parts"], program: ["parts"] })[rhythms] ?? ["whole", "parts"];
let rhythmKind = null;           // what was chosen, where there is a choice

/** How the chosen model takes a rhythm: the fields to choose it, whether the parts are apart, and the steps at the instrument.
    back: it goes into the rhythm that it came from. That is possible where "Import SMF" is. */
function rhythmWay(back = false) {
  const model = korgModel(), rhythms = korg.models.find(({ id }) => id === model)?.rhythms ?? "unknown", kinds = rhythmKinds(rhythms), kind = kinds.includes(rhythmKind) ? rhythmKind : kinds[0];
  const steps = kind === "whole" ? kind : model === "pa5x" ? model : rhythms === "program" ? rhythms : "parts";
  const returns = steps !== "program", also = back && returns ? "_back" : "";
  return { apart: kind === "parts", returns,
    fields: h("div", { className: "columns" }, modelField(model, () => refresh()),
      kinds.length > 1 && field(t("korg_file_kind"), choice(t("korg_file_kind"), kinds.map((kind) => [kind, t(`rhythm_as_${kind}`)]), kind, (kind) => { rhythmKind = kind; refresh(); }), t(`rhythm_as_${kind}_help`))),
    steps: [h("h3", {}, t("korg_import_title")), h("ol", {}, t(`rhythm_steps_${steps}${also}`).split("\n").map((line) => h("li", {}, line))),
      h("p", { className: "muted" }, steps === "pa5x" || steps === "program" ? t(`rhythm_source_${steps}`) : rhythms === "unknown" ? t("rhythm_source_unknown") : t(`rhythm_source${also}`, modelName(model)))] };
}

function korgRhythms() {
  const file = h("input", { type: "file", accept: ".mid,.midi", hidden: true, onchange: async () => {
    const [chosen] = file.files;
    file.value = "";
    if (chosen) openScore(chosen.name.replace(/\.midi?$/i, ""), { do: "open", data: [...new Uint8Array(await chosen.arrayBuffer())] });
  } });
  return [h("h2", {}, t("korg_styles")), h("p", {}, t("korg_styles_help")),
    part("div", "part", () => [korgStyles.length, whole.styles, korg?.models, rhythmKind, localStorage.getItem("korg-model"), me.role], () => {
      if (!korg) return h("p", { className: "empty" }, t("loading"));
      const { apart, fields, steps } = rhythmWay();
      return [fields, h("ul", { className: "list" }, allStyles().map((style) => h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, styleName(style))), h("span", { className: "muted" }, ltr(meterOf(style)))),
        is("musician") && button(t("rhythm_korg"), () => saveRhythm(style, apart), "small", { symbol: "download" })))), steps];
    }),
    is("musician") && h("div", { className: "card" }, h("h3", {}, t("score_from_korg")), h("p", {}, t("score_from_korg_help")), h("ol", {}, t("score_from_korg_steps").split("\n").map((line) => h("li", {}, line))),
      h("div", { className: "actions" }, button(t("score_open_file"), () => file.click(), "main", { symbol: "upload" }), file), h("p", { className: "muted" }, t("score_from_korg_source")))];
}

const korgModels = () => [h("h2", {}, t("korg_models")), h("p", {}, t("korg_models_help")),
  part("div", "list scroll-x", () => korg?.models, () => h("table", { className: "data" }, h("thead", {}, h("tr", {}, ["model", "model_format", "model_backup", "model_build", "model_rhythm", "model_samples", "model_real"].map((name) => h("th", { scope: "col" }, t(name))))),
    h("tbody", {}, (korg?.models ?? []).map((model) => h("tr", {}, h("td", {}, h("b", {}, ltr(model.name))), h("td", {}, ltr(model.set)), h("td", {}, t("model_yes")), h("td", {}, t(model.set !== "SET" ? "model_no" : model.manual ? "model_manual" : "model_no_manual")), h("td", {}, t(`rhythms_${model.rhythms}`)),
      h("td", {}, model.samples ? ltr(["WAV", model.samples.kmp && "KMP", model.samples.sf2 && "SF2"].filter(Boolean).join(" · ")) : t("model_no_manual")), h("td", {}, h("span", { className: `lamp ${model.tested ? "good" : "wait"}` }, t(model.tested ? "model_tested" : "model_not_tested"))))))))];

/** What is offered where, as these pages said it on 24 and 25 December 2026. models: the ones that have something of their own
    there. None: the page is about all of them. */
const LINKS = [
  { name: "bonusware", address: "https://www.korg.com/us/features/arrangers/bonusware/", models: ["pa4x", "pa4x-oriental", "pa3x", "pa3xle", "pa1000", "pa900", "pa700", "pa700-oriental", "pa600", "pa600qt", "pa300", "havian30", "pa50", "microarranger", "pa2xpro", "pa1xpro", "pa1xelite", "pa1x", "pa800", "pa588", "pa500", "pa80", "pa60"] },
  { name: "shop", address: "https://shop.korg.com/PA", models: ["pa5x", "pa4x", "pa3x", "pa2xpro", "pa1000", "pa900", "pa800", "pa700", "pa700-oriental", "pa600", "pa588", "pa500", "pa300", "havian30"] },
  { name: "support", address: "https://www.korg.com/us/support/download/" },
  { name: "pa5x", address: "https://www.korg.com/us/support/download/product/0/895/", models: ["pa5x"] },
  { name: "oriental", address: "https://www.korg.com/us/products/synthesizers/pa4x_oriental/", models: ["pa4x-oriental"] },
  { name: "program", address: "https://www.korg.com/us/support/download/software/1/191/2455/", models: ["pa500", "pa80", "pa60", "pa50", "microarranger"] },
  { name: "manager", address: "https://www.korgpamanager.com/features/" },
];
let linkModel = "";              // only what there is for this one

function korgLinks() {
  const fact = (label, value) => h("div", {}, h("dt", {}, t(label)), h("dd", {}, value));
  const source = ({ name, address, models }) => h("li", {}, h("div", { className: "what" }, h("b", {}, t(`link_${name}`)), h("span", {}, t(`link_${name}_what`)), h("span", { className: "muted" }, ltr(address.replace("https://www.", "").replace("https://", "")))),
    h("a", { className: "button small", href: address, target: "_blank", rel: "noopener noreferrer", "aria-label": `${t("link_open")}: ${t(`link_${name}`)}` }, icon("link"), t("link_open")),
    h("dl", {}, fact("link_models", models && korg ? ltr(models.map((id) => modelName(id).replaceAll(" ", "\u00a0")).join(", ")) : t("link_all_models")), fact("link_license", t(`link_${name}_license`)), fact("link_fits", t(`link_${name}_fits`))));
  return [h("h2", {}, t("korg_links")), h("p", {}, t("links_help")),
    part("div", "part", () => [korg?.models.length, linkModel], () => [
      field(t("link_model"), choice(t("link_model"), [["", t("link_all_models")], ...(korg?.models ?? []).map((model) => [model.id, model.name])], linkModel, (model) => { linkModel = model; refresh(); })),
      h("ul", { className: "list sources" }, LINKS.filter(({ models }) => !linkModel || !models || models.includes(linkModel)).map(source))])];
}
