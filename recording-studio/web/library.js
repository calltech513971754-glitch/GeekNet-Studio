"use strict";
// The library: samples, loops, backing tracks, MIDI and KORG files of this studio, and what is known about them.

let library = null;              // {items, kinds, categories, maqams, licenses}
let libraryTab = "files";
let librarySearch = { text: "", category: "", kind: "", maqam: "" };
let librarySort = { by: "added", down: true };
let hearing = null;              // the file that is heard now
const player = new Audio();
player.onended = () => { hearing = null; refresh(); };
player.onerror = () => { if (hearing) { hearing = null; toast(t("library_silent")); refresh(); } };

const SOUND_FILES = ["wav", "aif", "aiff", "flac", "mp3", "m4a", "ogg", "aac"];
const wordOr = (key, value) => value ? t(`${key}_${value}`) : "—";

async function readLibrary() {
  try {
    if (!korg) korg = await ask("korg"); // the names of the models
    library = await ask("library");
  } catch (error) { toast(error.message); }
  refresh();
}
const libraryDo = (what, more) => ask("library", { do: what, ...more });

function libraryPage() {
  readLibrary();
  readInstruments();
  const tabs = h("nav", { className: "page-tabs", "aria-label": t("page_library") }, ["files", "instruments"].map((name) => h("button", { type: "button", "aria-current": String(name === libraryTab), onclick: () => { libraryTab = name; hush(); draw(); } }, t(`library_tab_${name}`))));
  if (libraryTab === "instruments") return [pageHead(t("page_library"), is("engineer") && button(t("instrument_new"), newInstrument, "main", { symbol: "plus" })), tabs,
    h("div", { className: "page-body" }, part("div", "part", () => [instruments, whole.keys.own, whole.keys.kit, recording, me.role], instrumentList))];
  const may = is("engineer"), file = h("input", { type: "file", multiple: true, hidden: true, onchange: () => { const files = [...file.files]; file.value = ""; keepFiles(files); } });
  const filter = (name, list) => choice(t(`library_${name}`), [["", t(`library_all_${name}`)], ...list.map((value) => [value, t(`${{ category: "category", kind: "kind", maqam: "scale" }[name]}_${value}`)])], librarySearch[name], (value) => { librarySearch = { ...librarySearch, [name]: value }; refresh(); });
  return [pageHead(t("page_library"), may && button(t("library_add"), () => file.click(), "main", { symbol: "upload" }), file), tabs,
    h("div", { className: "page-body", ondragover: (event) => { if (may) event.preventDefault(); }, ondrop: (event) => { event.preventDefault(); if (may && event.dataTransfer.files.length) keepFiles([...event.dataTransfer.files]); } },
      part("div", "", () => isUnsaved() && score.title, () => isUnsaved() && h("div", { className: "card aside" }, h("p", {}, t("score_open_still", score.title)), button(t("score_back"), () => show("score"), "", { symbol: "music" }))),
      part("div", "columns", () => Boolean(library), () => library && [
        h("input", { type: "search", placeholder: t("library_search"), "aria-label": t("library_search"), value: librarySearch.text, oninput: (event) => { librarySearch = { ...librarySearch, text: event.target.value }; refresh(); } }),
        filter("category", library.categories.filter(Boolean)), filter("kind", library.kinds), filter("maqam", library.maqams.filter(Boolean))]),
      part("div", "part", () => [library?.items, librarySearch, librarySort, hearing, me.role, whole.current?.id, recording], libraryTable))];
}

/** What is compared when a column is sorted: words by the alphabet, and what is not known goes last. */
const COLUMNS = {
  number: (item) => item.number, name: (item) => item.about.name, kind: (item) => wordOr("kind", item.about.kind), category: (item) => item.about.category && t(`category_${item.about.category}`), tempo: (item) => item.about.tempo,
  maqam: (item) => item.about.maqam && t(`scale_${item.about.maqam}`), model: (item) => item.about.model && modelName(item.about.model), license: (item) => item.about.license && t(`license_${item.about.license}`), size: (item) => item.size, added: (item) => item.added,
};
function libraryTable() {
  if (!library) return h("p", { className: "empty" }, t("loading"));
  const may = is("engineer");
  if (!library.items.length) return h("div", { className: "card" }, h("p", {}, t("library_empty")), may && h("p", { className: "muted" }, t("library_files")));
  const words = librarySearch.text.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const found = library.items.filter(({ number, about, file, kind }) => ["category", "kind", "maqam"].every((name) => !librarySearch[name] || about[name] === librarySearch[name])
    && words.every((word) => /^#\d+$/.test(word) ? number === Number(word.slice(1)) : `${about.name} ${file} ${kind} ${about.tempo ?? ""} ${about.source} ${about.note} ${about.model && modelName(about.model)} ${about.maqam && t(`scale_${about.maqam}`)} ${about.category && t(`category_${about.category}`)}`.toLowerCase().includes(word)));
  const value = COLUMNS[librarySort.by], turn = librarySort.down ? -1 : 1;
  found.sort((one, two) => {
    const [a, b] = [value(one), value(two)], [none, other] = [a, b].map((it) => it === "" || it === null || it === undefined);
    return none || other ? none - other : turn * (typeof a === "number" ? a - b : a.localeCompare(b, language));
  });
  const head = (name) => h("th", { scope: "col", "aria-sort": librarySort.by === name ? (librarySort.down ? "descending" : "ascending") : null },
    h("button", { type: "button", className: "sort", onclick: () => { librarySort = { by: name, down: librarySort.by === name ? !librarySort.down : ["added", "size"].includes(name) }; refresh(); } }, t(`library_${name}`)));
  const shown = found.slice(0, 500);    // more is slow to draw, and nobody reads it
  return [h("p", { className: "muted" }, t("library_count", outOf(shown.length, library.items.length)), " ", t("library_heard_here")),
    !found.length ? h("p", { className: "empty" }, t("nothing_found")) : h("div", { className: "list scroll-x" }, h("table", { className: "data library" },
      h("thead", {}, h("tr", {}, h("th", { scope: "col" }, h("span", { className: "hidden-text" }, t("library_listen"))), Object.keys(COLUMNS).map(head), h("th", {}))),
      h("tbody", {}, shown.map((item) => libraryRow(item, may)))))];
}

function libraryRow(item, may) {
  const { about } = item, sound = SOUND_FILES.includes(item.kind), heard = hearing === item.id;
  // A phone has no room for the columns.
  const brief = [wordOr("kind", about.kind), about.category && t(`category_${about.category}`), about.tempo && ltr(`${about.tempo} BPM`), about.maqam && t(`scale_${about.maqam}`)].filter(Boolean).flatMap((it, index) => index ? [" · ", it] : [it]);
  return h("tr", { className: heard ? "now" : "" },
    h("td", {}, sound && small(heard ? "stop" : "play", t(heard ? "library_stop" : "library_play", about.name), () => hear(item), "small")),
    h("td", { className: "size" }, item.number), h("td", { className: "name" }, h("b", {}, h("bdi", {}, about.name)), h("span", { className: "muted" }, ltr([item.kind.toUpperCase(), item.seconds && duration(item.seconds)].filter(Boolean).join(" · ")), item.marks?.pitch && [" · ", h("bdi", {}, keyName(Math.round(item.marks.pitch / 100)))], item.marks?.around && [" · ", t("sample_round")]), about.note && h("span", { className: "muted" }, h("bdi", {}, about.note)), h("span", { className: "brief" }, h("span", { className: "number" }, ltr(`#${item.number}`), " · "), brief)),
    h("td", {}, wordOr("kind", about.kind)), h("td", {}, wordOr("category", about.category)), h("td", {}, ltr(about.tempo ?? "—")), h("td", {}, wordOr("scale", about.maqam)), h("td", {}, about.model ? ltr(modelName(about.model)) : "—"),
    h("td", {}, wordOr("license", about.license), about.source && h("span", { className: "muted" }, h("bdi", {}, about.source))), h("td", { className: "size" }, size(item.size)), h("td", {}, date(item.added)),
    h("td", {}, h("div", { className: "row-actions" },
      sound && whole.current && small("plus", t("library_use", about.name), () => useItem(item), "small", { disabled: recording }),
      ["mid", "midi"].includes(item.kind) && [small("drum", t("library_rhythm"), () => openRhythm(item), "small"), small("music", t("score_open", about.name), () => openNotes(item), "small")],
      h("a", { className: "button small only", href: `/api/library/${item.id}`, download: item.file, title: t("download"), "aria-label": `${t("download")}: ${about.name}` }, icon("download")),
      may && sound && small("studio", t("sample_open", about.name), () => openSample(item), "small"),
      may && small("edit", t("library_edit"), () => editItem(item), "small quiet"),
      may && small("remove", t("library_remove"), () => usedBy(item) ? toast(t("library_used", usedBy(item).name)) : confirmed(t("library_remove_question", about.name), t("library_remove_help"), t("library_remove"), async () => { try { await libraryDo("remove", { id: item.id }); } catch (error) { toast(error.message); } readLibrary(); }), "small quiet"))));
}

const usedBy = (item) => instruments?.find(({ zones }) => zones.some(({ sound }) => sound === item.id));

function hush() {
  player.pause();
  hearing = null;
}
function hear(item) {
  const again = hearing === item.id;
  hush();
  if (!again) {
    hearing = item.id;
    player.src = `/api/library/${item.id}`;
    player.play().catch(() => { /* onerror says why */ });
  }
  refresh();
}

async function useItem(item) {
  toast(t("import_works", item.about.name));
  try { await libraryDo("use", { id: item.id, at: 0 }); toast(t("import_done", item.about.name)); } catch (error) { toast(error.message); }
}

/** A MIDI file becomes a rhythm of the band. */
async function openRhythm(item) {
  const response = await fetch(`/api/library/${item.id}`);
  if (response.ok && await readRhythm(item.about.name, await response.arrayBuffer())) show("keys");
}

async function keepFiles(files) {
  const kept = [], failed = [];
  for (const [index, file] of files.entries()) {
    const many = files.length > 1 ? `${outOf(index + 1, files.length)} · ` : "";
    try { kept.push(await upload(`library-file?${new URLSearchParams({ name: file.name })}`, file, (part) => toast(`${many}${t("import_works", withoutEnding(file.name))} ${Math.round(part * 100)}%`))); } catch (error) { failed.push(`${withoutEnding(file.name)}: ${error.message}`); }
  }
  toast(failed.length ? failed.slice(0, 3).join(" · ") : t("library_kept", kept.length));
  await readLibrary();
  if (kept.length === 1) editItem(kept[0]);
}

function editItem({ id, file, about }) {
  const select = (name, key, list, none) => h("select", { name }, options([...(none ? [["", t(none)]] : []), ...list.filter(Boolean).map((value) => [value, t(`${key}_${value}`)])], about[name]));
  const box = dialog(t("library_edit"), form([h("p", { className: "muted" }, fileParts(file)), field(t("library_name"), h("input", { name: "name", required: true, maxLength: 100, value: about.name })), h("div", { className: "columns" },
    field(t("library_kind"), select("kind", "kind", library.kinds)), field(t("library_category"), select("category", "category", library.categories, "library_unknown")),
    field(t("library_tempo"), h("input", { name: "tempo", type: "number", className: "ltr", min: 20, max: 400, step: "any", value: about.tempo ?? "" })), field(t("library_maqam"), select("maqam", "scale", library.maqams, "library_unknown")),
    field(t("library_model"), h("select", { name: "model" }, options([["", t("library_any_model")], ...(korg?.models ?? []).map((model) => [model.id, model.name])], about.model))), field(t("library_license"), select("license", "license", library.licenses, "library_unknown"))),
  field(t("library_source"), h("input", { name: "source", maxLength: 300, value: about.source }), t("library_source_help")), field(t("set_note"), h("textarea", { name: "note", rows: 2, maxLength: 1000, value: about.note }))],
  t("save"), async (data) => {
    const text = (name) => data.get(name).trim();
    await libraryDo("edit", { id, about: { ...Object.fromEntries(["name", "kind", "category", "maqam", "model", "license", "source", "note"].map((name) => [name, text(name)])), tempo: text("tempo") ? Number(text("tempo")) : null } });
    box.close();
    readLibrary();
  }));
}
