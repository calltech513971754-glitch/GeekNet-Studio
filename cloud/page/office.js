"use strict";
// The makers' screen: every studio, whether it is connected, its version and its faults.
const LANGUAGES = ["he", "ar", "en"], ROUNDS = 600_000, REFRESH = 30_000;
const WORDS = {
  title: ["האולפנים של הלקוחות", "استوديوهات العملاء", "Customers' studios"],
  sign_in: ["כניסה", "تسجيل الدخول", "Sign in"],
  password: ["סיסמה", "كلمة المرور", "Password"],
  password_again: ["שוב אותה סיסמה", "كلمة المرور مرة أخرى", "The same password again"],
  password_help: ["לפחות 12 תווים, למשל ארבע מילים שלא קשורות זו לזו.", "12 حرفًا على الأقل، مثل أربع كلمات لا علاقة بينها.", "At least 12 characters, such as four unrelated words."],
  otp: ["הקוד מאפליקציית האימות", "الرمز من تطبيق المصادقة", "Code from the authenticator app"],
  setup: ["הגדרת הכניסה למסך", "إعداد الدخول إلى الشاشة", "Set up access to this screen"],
  setup_code: ["קוד ההגדרה", "رمز الإعداد", "Setup code"],
  scan: ["סורקים באפליקציית אימות בטלפון, כמו Google Authenticator. אפשר גם להקליד בה את המפתח:", "امسحه بتطبيق مصادقة في الهاتف، مثل Google Authenticator. يمكن أيضًا كتابة المفتاح فيه:", "Scan with an authenticator app on your phone, such as Google Authenticator. Or type the key into it:"],
  finish: ["שמירה וכניסה", "حفظ ودخول", "Save and sign in"],
  closed: ["המסך עוד לא הוגדר. חסר בו קוד הגדרה.", "لم يتم إعداد هذه الشاشة بعد. ينقصها رمز الإعداد.", "This screen has not been set up yet. It has no setup code."],
  sign_out: ["יציאה", "خروج", "Sign out"],
  language: ["שפה", "اللغة", "Language"],
  waiting: ["מחכים לאישור", "بانتظار الموافقة", "Waiting for approval"],
  waiting_help: ["אולפן מופיע כאן כשהוא מתחבר בפעם הראשונה. משווים את המספר למספר שבאולפן, בהגדרות, תחת \"אודות, עדכונים ותקלות\", נותנים שם ומאשרים. רק אולפן מאושר יכול להזמין אורחים בקישור.", "يظهر الاستوديو هنا عند اتصاله لأول مرة. قارن الرقم بالرقم في شاشة البلاغات والتحديثات في الاستوديو، ثم سمِّه ووافق عليه. الاستوديو الموافق عليه فقط يمكنه دعوة ضيوف برابط.", "A studio appears here when it first connects. Compare its number with the one on the studio's reports and updates page, name it and approve it. Only an approved studio can invite guests by link."],
  studio: ["אולפן", "الاستوديو", "Studio"], state: ["מצב", "الحالة", "State"], version: ["גרסה", "الإصدار", "Version"], faults: ["תקלות", "الأعطال", "Faults"],
  connected: ["מחובר", "متصل", "Connected"], lost: ["לא מחובר מאז {0}", "غير متصل منذ {0}", "Not connected since {0}"],
  off: ["הדיווח כובה באולפן ב-{0}", "أوقف الاستوديو الإبلاغ في {0}", "The studio turned reporting off on {0}"],
  on_air: ["בשידור", "على الهواء", "On air"], running: ["פועל מאז {0}", "يعمل منذ {0}", "Running since {0}"],
  old: ["יש גרסה חדשה יותר", "يوجد إصدار أحدث", "A newer version exists"], trial: ["אולפן ניסיון", "استوديو تجريبي", "Trial studio"],
  none: ["אין", "لا يوجد", "None"], unknown: ["לא ידוע", "غير معروف", "Unknown"],
  fault_camera: ["מצלמות מנותקות: {0}", "كاميرات مفصولة: {0}", "Cameras disconnected: {0}"], fault_stream: ["שידורים שלא מגיעים ליעד: {0}", "بثوث لا تصل إلى وجهتها: {0}", "Streams not reaching their destination: {0}"],
  fault_disk: ["הדיסק כמעט מלא", "القرص شبه ممتلئ", "The disk is almost full"], fault_slow: ["המחשב איטי מדי", "الحاسوب بطيء جدًا", "The computer is too slow"],
  fault_hot: ["המחשב חם מדי", "الحاسوب ساخن جدًا", "The computer is too hot"], fault_update: ["עדכון לא הצליח", "فشل التحديث", "An update failed"], fault_error: ["תקלות בתוכנה ביממה האחרונה: {0}", "أعطال في البرنامج خلال آخر يوم: {0}", "Software faults in the last day: {0}"],
  name: ["שם הלקוח או האולפן", "اسم العميل أو الاستوديو", "Customer or studio name"], approve: ["אישור האולפן", "الموافقة على الاستوديو", "Approve studio"],
  edit: ["עריכה", "تعديل", "Edit"], save: ["שמירת השם", "حفظ الاسم", "Save name"], cancel: ["ביטול", "إلغاء", "Cancel"], saved: ["נשמר", "تم الحفظ", "Saved"],
  remove: ["הסרה מהרשימה", "إزالة من القائمة", "Remove from the list"],
  remove_help: ["האולפן עצמו ימשיך לעבוד. אם הוא עדיין מחובר, הוא יחזור בתוך כמה דקות לרשימת הממתינים.", "سيواصل الاستوديو عمله. إن كان متصلًا فسيعود خلال دقائق إلى قائمة الانتظار.", "The studio itself keeps working. If it is still connected, it returns to the waiting list within minutes."],
  empty: ["אין עדיין אולפנים ברשימה. אולפן שמתחבר לאינטרנט יופיע כאן בתוך כמה דקות.", "لا توجد استوديوهات بعد. أي استوديو يتصل بالإنترنت يظهر هنا خلال دقائق.", "No studios yet. A studio that is connected to the internet appears here within minutes."],
  summary: ["{0} אולפנים, {1} מחוברים, {2} עם תקלות", "{0} استوديوهات، {1} متصلة، {2} بها أعطال", "{0} studios, {1} connected, {2} with faults"],
  error_bad_sign_in: ["הסיסמה או הקוד לא נכונים. כל קוד עובד פעם אחת, אז אפשר לחכות לקוד הבא.", "كلمة المرور أو الرمز غير صحيح. يعمل كل رمز مرة واحدة، فانتظر الرمز التالي.", "Wrong password or code. Each code works once, so wait for the next one."],
  error_bad_code: ["קוד ההגדרה לא נכון, או שכבר השתמשו בו.", "رمز الإعداد غير صحيح أو سبق استخدامه.", "The setup code is wrong or was already used."],
  error_bad_otp: ["הקוד מהאפליקציה לא מתאים. בודקים שהשעה בטלפון נכונה ומנסים את הקוד הבא.", "رمز التطبيق غير مطابق. تأكد من وقت الهاتف وجرب الرمز التالي.", "The app's code does not match. Check the phone's clock and try the next code."],
  error_wait: ["היו יותר מדי ניסיונות. אפשר לנסות שוב בעוד שעה.", "محاولات كثيرة جدًا. حاول بعد ساعة.", "Too many tries. Try again in an hour."],
  error_short: ["הסיסמה צריכה לפחות 12 תווים.", "يجب أن تكون كلمة المرور 12 حرفًا على الأقل.", "The password needs at least 12 characters."],
  error_differ: ["שתי הסיסמאות לא זהות.", "كلمتا المرور غير متطابقتين.", "The two passwords differ."],
  error_signed_out: ["הכניסה הסתיימה. נכנסים שוב.", "انتهت الجلسة. سجّل الدخول مجددًا.", "You were signed out. Sign in again."],
  error_failed: ["אין חיבור לשרת. בודקים את האינטרנט ומנסים שוב.", "لا اتصال بالخادم. تحقق من الإنترنت وحاول مجددًا.", "No connection to the server. Check the internet and try again."],
};
const app = document.getElementById("app"), toast = document.getElementById("toast");
let language = LANGUAGES.includes(localStorage.getItem("language")) ? localStorage.getItem("language") : "he";
let screen = null, list = null, timer = 0;

const t = (key, ...values) => values.reduce((words, value, index) => words.replace(`{${index}}`, value), (WORDS[key] || WORDS.error_failed)[LANGUAGES.indexOf(language)]);
function h(name, options = {}, ...children) {
  const element = Object.assign(document.createElement(name), options);
  element.append(...children.flat(9).filter((child) => child || child === 0));
  return element;
}
const when = (seconds) => new Intl.DateTimeFormat(language === "ar" ? "ar-u-nu-latn" : language === "he" ? "he-IL" : "en-GB", { dateStyle: "short", timeStyle: "short" }).format(seconds * 1000);
const hex = (bytes) => [...new Uint8Array(bytes)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
function say(words) { toast.textContent = words; clearTimeout(say.timer); say.timer = setTimeout(() => { toast.textContent = ""; }, 4000); }

async function ask(path, value) {
  let response, found;
  try {
    response = await fetch(`/office/${path}`, value && { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(value) });
    found = await response.json();
  } catch { throw new Error("failed"); }
  if (!response.ok) throw new Error(found.error);
  return found;
}

/** What the server gets in place of the password. It cannot be turned back into it. */
async function secretOf(password, salt) {
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(password.normalize("NFKC")), "PBKDF2", false, ["deriveBits"]);
  return hex(await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", iterations: ROUNDS, salt: Uint8Array.from(salt.match(/../g), (pair) => parseInt(pair, 16)) }, key, 256));
}

function languages() {
  const choice = h("select", { ariaLabel: t("language") }, ["עברית", "العربية", "English"].map((name, index) => h("option", { value: LANGUAGES[index], selected: LANGUAGES[index] === language }, name)));
  choice.addEventListener("change", () => { language = choice.value; localStorage.setItem("language", language); draw(); });
  return choice;
}
const field = (label, options, help) => h("label", {}, t(label), h("input", { required: true, ...options }), help && h("span", { className: "muted" }, t(help)));
const code = (name) => field("otp", { name, inputMode: "numeric", autocomplete: "one-time-code", maxLength: 6, pattern: "\\d{6}", dir: "ltr" });

/** A form that shows its own error and cannot be sent twice. */
function form(children, button, send) {
  const error = h("p", { className: "error", role: "alert" }), submit = h("button", { className: "main" }, t(button));
  const element = h("form", {}, children, error, submit);
  element.addEventListener("submit", async (event) => {
    event.preventDefault();
    submit.disabled = true;
    error.textContent = "";
    try { await send(Object.fromEntries(new FormData(element))); } catch (problem) { error.textContent = t(`error_${problem.message}`); }
    submit.disabled = false;
  });
  return element;
}

function signIn() {
  return form([field("password", { name: "password", type: "password", autocomplete: "current-password" }), code("otp")], "sign_in", async (found) => {
    await ask("sign-in", { secret: await secretOf(found.password, screen.salt), otp: found.otp });
    await start();
  });
}

function setup() {
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  screen.totp ||= [...crypto.getRandomValues(new Uint8Array(32))].map((byte) => letters[byte % 32]).join("");
  const image = qrcode(0, "M");
  image.addData(`otpauth://totp/GeekNet%20Studio?secret=${screen.totp}&issuer=GeekNet%20Studio`);
  image.make();
  return form([
    field("setup_code", { name: "code", autocomplete: "off", dir: "ltr" }),
    field("password", { name: "password", type: "password", autocomplete: "new-password" }, "password_help"),
    field("password_again", { name: "again", type: "password", autocomplete: "new-password" }),
    h("p", {}, t("scan")), h("code", { dir: "ltr" }, screen.totp.match(/.{4}/g).join(" ")), h("img", { className: "qr", src: image.createDataURL(6, 12), alt: "QR" }),
    code("otp")], "finish", async (found) => {
    if (found.password.length < 12) throw new Error("short");
    if (found.password !== found.again) throw new Error("differ");
    const salt = hex(crypto.getRandomValues(new Uint8Array(16)));
    await ask("setup", { code: found.code, salt, secret: await secretOf(found.password, salt), totp: screen.totp, otp: found.otp });
    await start();
  });
}

const connected = (studio) => !studio.off && list.time - studio.seen < list.beat * 2.5;
const parts = (version) => version.split(".").map(Number);
const older = (one, other) => { const a = parts(one), b = parts(other); for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] < b[i]; return false; };

function edit(studio) {
  const dialog = h("dialog", { ariaLabel: t("edit") }), close = h("button", { type: "button" }, t("cancel")), remove = h("button", { type: "button", className: "danger" }, t("remove"));
  close.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());
  remove.addEventListener("click", async () => {
    try { await ask("delete", { number: studio.number }); dialog.close(); await refresh(); } catch (problem) { failed(problem); }
  });
  dialog.append(form([h("p", {}, number(studio)), field("name", { name: "name", value: studio.name, maxLength: 60 })], studio.approved ? "save" : "approve", async (found) => {
    await ask("save", { number: studio.number, name: found.name });
    dialog.close();
    say(t("saved"));
    await refresh();
  }), h("hr"), h("p", { className: "muted" }, t("remove_help")), h("div", { className: "row" }, remove, close));
  document.body.append(dialog);
  dialog.showModal();
}

const number = (studio) => h("bdi", { className: "numbers", dir: "ltr" }, studio.number);

function row(studio, newest) {
  const there = connected(studio), change = h("button", {}, t(studio.approved ? "edit" : "approve"));
  change.addEventListener("click", () => edit(studio));
  return h("tr", {},
    h("td", {}, studio.name || number(studio), studio.name && h("small", {}, number(studio))),
    h("td", {}, h("span", { className: `lamp ${there ? "good" : studio.off ? "" : "bad"}` }, there ? t("connected") : t(studio.off ? "off" : "lost", when(studio.seen))),
      there && h("small", {}, [studio.on_air && t("on_air"), studio.started && t("running", when(studio.started))].filter(Boolean).join(" · "))),
    h("td", { className: "numbers" }, studio.version || t("unknown"), studio.version && older(studio.version, newest) && h("small", { className: "old" }, t("old")), studio.trial && h("small", {}, t("trial"))),
    h("td", {}, studio.faults.length ? h("ul", { className: "faults" }, studio.faults.map((fault) => h("li", {}, t(`fault_${fault.code}`, fault.count)))) : h("span", { className: "muted" }, t("none"))),
    h("td", {}, change));
}

function table(studios, newest) {
  return h("table", {}, h("thead", {}, h("tr", {}, ["studio", "state", "version", "faults"].map((key) => h("th", { scope: "col" }, t(key))), h("th"))), h("tbody", {}, studios.map((studio) => row(studio, newest))));
}

function studios() {
  const out = h("button", {}, t("sign_out")), known = list.studios.filter((studio) => studio.approved), fresh = list.studios.filter((studio) => !studio.approved);
  out.addEventListener("click", async () => { try { await ask("sign-out", {}); await start(); } catch (problem) { failed(problem); } });
  const newest = known.map((studio) => studio.version).filter(Boolean).reduce((best, version) => (older(best, version) ? version : best), "0.0.0");
  const rank = (studio) => (studio.off ? 3 : !connected(studio) ? 0 : studio.faults.length ? 1 : 2);
  known.sort((one, other) => rank(one) - rank(other) || one.name.localeCompare(other.name, language));
  return [h("header", {}, h("h1", {}, t("title")), languages(), out), h("main", {},
    fresh.length > 0 && h("section", {}, h("h2", {}, `${t("waiting")} (${fresh.length})`), h("p", { className: "muted" }, t("waiting_help")), table(fresh, newest)),
    h("section", {}, known.length ? [h("p", { className: "numbers" }, t("summary", known.length, known.filter(connected).length, known.filter((studio) => studio.faults.length).length)), table(known, newest)]
      : h("p", { className: "muted" }, t("empty"))))];
}

function draw() {
  document.documentElement.lang = language;
  document.documentElement.dir = language === "en" ? "ltr" : "rtl";
  document.title = `GeekNet Studio: ${t("title")}`;
  app.replaceChildren(...(screen.step === "in" ? studios() : [h("div", { className: "narrow" }, languages(), h("h1", {}, t(screen.step === "setup" ? "setup" : "title")),
    screen.step === "setup" ? setup() : screen.step === "sign-in" ? signIn() : h("p", {}, t(screen.step === "closed" ? "closed" : "error_failed")))]));
}

function failed(problem) {
  say(t(`error_${problem.message}`));
  if (problem.message === "signed_out") start();
}

async function refresh() {
  list = await ask("studios", {});
  if (!document.querySelector("dialog[open]")) draw();
}

async function start() {
  clearInterval(timer);
  try {
    screen = await ask("state");
    if (screen.step === "in") {
      await refresh();
      timer = setInterval(() => { if (!document.hidden) refresh().catch(failed); }, REFRESH);
    }
  } catch { screen = { step: "failed" }; }
  draw();
}
start();
