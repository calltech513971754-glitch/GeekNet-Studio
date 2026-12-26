"use strict";

// Copies of the projects on another computer: how they stand, where they go, and bringing one back.

let copies = null;          // as the studio told it last
let copiesForm = false;     // the settings are open

async function readCopies() {
  try { copies = await ask("copies"); } catch (error) { toast(error.message); }
  refresh();
}

const copyFault = ({ code, song }) => [song && `${song}: `, code === "unfinished" ? t("copies_unfinished") : problem(code)].filter(Boolean).join("");
const copiesPlace = ({ kind, host, share: shared, folder, path }) => kind === "share" ? `\\\\${[host, shared, ...folder.split("/")].filter(Boolean).join("\\")}` : path;

/** On the dashboard: when it was last known that everything is there. Today it is the hour, and before that the day. */
function copiesFact() {
  const { fault, checked, lost } = whole.copies, [[day, hour], [today]] = [checked, Date.now() / 1000].map((time) => dayAndHour(time).split(/[,،] /));
  const words = leftward(day === today ? hour : day);
  return h("span", { className: `lamp ${fault || lost || !checked ? "wait" : "good"}` }, fault ? t("copies_failed") : checked ? words : t("copies_never"));
}

function copiesSettings() {
  copiesForm = false;
  readCopies();
  const element = h("div", { className: "part" }, h("h2", {}, t("settings_copies")), h("p", {}, t("copies_help")), h("p", { className: "muted" }, t("copies_only")),
    // What is being typed stays, whatever is copied meanwhile.
    part("div", "part", () => copies && (copiesForm || !copies.plan?.on ? [copiesForm, copies.plan, copies.offers] : [{ ...copies, at_work: Boolean(copies.at_work) }, recording]), () => {
      if (!copies) return h("p", { className: "empty" }, t("loading"));
      if (!copies.offers.length) return h("div", { className: "card" }, h("p", {}, problem("share_tool")));
      if (copiesForm || !copies.plan?.on) return is("admin") ? copiesPlan() : h("p", { className: "muted" }, t("copies_none"), " ", t("admin_only"));
      return copiesState();
    }));
  // It looks again while something is copied, and whenever the studio says that something changed.
  let seen = JSON.stringify(whole.copies);
  const clock = setInterval(() => {
    if (!element.isConnected) return clearInterval(clock);
    const said = JSON.stringify(whole?.copies);
    if (copies?.at_work || copies?.asked || said !== seen) { seen = said; readCopies(); }
  }, 1000);
  return element;
}

function copiesState() {
  const { plan, fault, checked, asked, projects: songs } = copies, waits = songs.some((song) => song.waits), lost = songs.some((song) => song.lost > 0);
  const lamp = (kind, words) => h("p", { role: "status" }, h("span", { className: `lamp ${kind}` }, words));
  const work = part("div", "part", () => copies.at_work, () => copies.at_work && copiesWork());
  return [h("div", { className: "card" },
    copies.at_work ? work : asked ? lamp("wait", t(recording ? "copies_after" : "copies_soon")) : fault ? [h("p", { className: "error", role: "status" }, copyFault(fault)), h("p", { className: "muted" }, t("copies_again"))]
      : waits ? lamp("wait", t("copies_waits")) : checked ? lamp(lost ? "wait" : "good", t(lost ? "copies_good_but" : "copies_good", date(checked))) : lamp("wait", t("copies_soon")),
    h("p", { className: "muted" }, ltr(copiesPlace(plan.place)), " · ", t("copies_kept", plan.keep)),
    is("admin") && h("details", {}, h("summary", {}, t("copies_password_show")), h("p", {}, ltr(plan.password)), h("p", { className: "muted" }, t("copies_password_help"))),
    h("div", { className: "actions" },
      button(t("copies_now"), async () => { try { await ask("copies", { do: "now" }); } catch (error) { toast(error.message); } readCopies(); }, "main", { symbol: "refresh", disabled: recording || asked || Boolean(copies.at_work) }),
      button(t("copies_restore"), restoreCopy, "", { symbol: "disk", disabled: recording }),
      is("admin") && button(t("copies_change"), () => { copiesForm = true; refresh(); }),
      is("admin") && button(t("copies_off"), () => confirmed(t("copies_off_question"), t(plan.place.kind === "share" ? "copies_off_help" : "copies_off_folder"), t("copies_off"), async () => { try { await ask("copies", { do: "off" }); } catch (error) { toast(error.message); } readCopies(); }))),
    recording && h("p", { className: "muted" }, t("copies_while"))),
  h("h3", {}, t("page_projects")), songs.length ? h("ul", { className: "list" }, songs.map((song) => h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, song.name)),
    h("span", { className: "muted" }, song.copied ? [t("copies_at", date(song.copied)), " · ", ltr(size(song.size))] : t("copies_never")),
    song.lost > 0 && h("span", { className: "error" }, t("copies_lost", song.lost))),
  song.damaged ? h("span", { className: "lamp wait" }, t("copies_damaged")) : song.waits && song.copied && h("span", { className: "lamp wait" }, t("copies_changed"))))) : h("p", { className: "muted" }, t("no_projects"))];
}

function copiesWork() {
  const { does, name, part: done } = copies.at_work, words = t(`copies_${does}`, name);
  return h("div", { className: "toolbar", role: "status" }, words, h("progress", { max: 1, value: done, "aria-label": words }));
}

/** Where the copies go. What is known already stays, and only an administrator sees this. */
function copiesPlan() {
  const { plan } = copies, folder = copies.offers[0] === "folder", old = plan?.place ?? {};
  const text = (name, value, more = {}) => h("input", { name, className: "ltr", required: true, value: value ?? "", autocomplete: "off", spellcheck: false, ...more });
  const known = plan?.on && !folder, state = h("p", { className: "muted", role: "status" });
  const place = folder ? field(t("copies_path"), text("path", old.path, { maxLength: 1000 }), t(copies.windows ? "copies_path_windows_help" : "copies_path_help")) : [
    h("div", { className: "columns" }, field(t("copies_host"), text("host", old.host, { maxLength: 253, inputMode: "url" }), t("copies_host_help")),
      field(t("copies_share"), text("share", old.share, { maxLength: 80 }), t("copies_share_help")),
      field(t("copies_folder"), text("folder", old.folder ?? "GeekNet", { required: false, maxLength: 200 }), t("copies_folder_help"))),
    h("div", { className: "columns" }, field(t("copies_user"), text("user", old.user, { maxLength: 100 }), t("copies_user_help")),
      field(t("copies_secret"), text("secret", "", { type: "password", required: !known, maxLength: 100, autocomplete: "new-password" }), known && t("copies_secret_help")))];
  return h("div", { className: "card" }, form([place, h("div", { className: "columns" },
    field(t("copies_password"), text("password", plan?.password ?? strongPassword(), { minLength: 12, maxLength: 100 }), t("copies_password_help")),
    field(t("copies_keep"), text("keep", plan?.keep ?? 5, { type: "number", min: 1, max: 30 }), t("copies_keep_help"))), state], t("copies_save"), async (data) => {
    const word = (name) => data.get(name).trim(), secret = data.get("secret");
    state.textContent = t("copies_trying");
    try {
      await ask("copies", { do: "save", place: folder ? { kind: "folder", path: word("path") } : { kind: "share", host: word("host"), share: word("share"), folder: word("folder").replace(/\\/g, "/").replace(/^\/+|\/+$/g, ""), user: word("user") },
        secret: secret || null, password: word("password"), keep: Number(word("keep")) });
    } finally { state.textContent = ""; }
    copiesForm = false;
    toast(t("copies_saved"));
    readCopies();
  }, plan?.on ? button(t("cancel"), () => { copiesForm = false; refresh(); }) : []));
}

/** Brings a project back from there. It comes in beside the others, as from a file. */
async function restoreCopy() {
  const state = h("div", { className: "part", role: "status" }, h("p", { className: "muted" }, t("copies_reads"))), closed = new AbortController();
  const box = dialog(t("copies_restore"), [h("p", {}, t("unpack_help")), state], [], "wide");
  let ticket = null;
  box.addEventListener("close", () => { closed.abort(); if (ticket) ask("pack", { do: "drop", file: ticket }).catch(() => {}); });
  const done = (name) => { ticket = null; box.close(); toast(t("unpack_done", name)); if (page === "projects") readProjects(); };
  let found;
  try { found = (await ask("copies", { do: "there" }, closed.signal)).copies; } catch (error) { return state.replaceChildren(h("p", { className: "error" }, error.message)); }
  if (!found.length) return state.replaceChildren(h("p", { className: "empty" }, t("copies_empty")));
  let search = "";
  const list = h("ul", { className: "list" }), error = h("p", { className: "error", role: "alert" });
  const bring = async ({ file, song }) => {
    const bar = h("progress", { max: 1, value: 0, "aria-label": t("copies_fetch", song) }), words = h("span", {}, t("copies_fetch", song));
    // First the file comes, and then it is opened.
    const clock = setInterval(async () => {
      try { await Promise.all([load(), readCopies()]); } catch { return; /* the connection says so itself */ }
      if (packing !== null) words.textContent = t("unpack_works");
      bar.value = packing !== null ? 0.5 + packing / 2 : copies?.at_work?.does === "fetch" ? copies.at_work.part / 2 : bar.value;
    }, 500);
    error.textContent = "";
    state.replaceChildren(h("div", { className: "toolbar" }, words, bar));
    let answer;
    try { answer = await ask("copies", { do: "restore", file }, closed.signal); } catch (fault) { error.textContent = fault.message; return state.replaceChildren(error, all); } finally { clearInterval(clock); }
    if (answer.name) return done(answer.name);
    ticket = answer.file;
    state.replaceChildren(openPack(ticket, t("copies_other_password"), closed.signal, done));
    state.querySelector("input").focus();
  };
  const show = () => {
    const some = found.filter(({ song, day }) => `${song} ${day}`.toLowerCase().includes(search));
    list.replaceChildren(...some.map((copy) => h("li", {}, h("div", { className: "what" }, h("b", {}, h("bdi", {}, copy.song)),
      h("span", { className: "muted" }, ltr(`${copy.day.split("-").reverse().map(Number).join(".")}, ${copy.time.slice(0, 5).replace(".", ":")}`), " · ", ltr(size(copy.size))),
      copy.lacks && h("span", { className: "error" }, t("copies_lacks"))),
    button(t("copies_bring"), () => bring(copy), "small", { "aria-label": `${t("copies_bring")}: ${copy.song}, ${copy.day}` }))));
    if (!some.length) list.replaceChildren(h("li", {}, t("nothing_found")));
  };
  const all = h("div", { className: "part" }, found.length > 8 && h("input", { type: "search", placeholder: t("project_search"), "aria-label": t("project_search"), oninput: (event) => { search = event.target.value.trim().toLowerCase(); show(); } }), list);
  show();
  state.replaceChildren(all);
}
