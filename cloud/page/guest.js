"use strict";
// The page a remote guest opens. The producer lets the guest in; only then does a call begin.
const LANGUAGES = ["he", "ar", "en"];
const WORDS = {
  title: ["הצטרפות לשידור", "الانضمام إلى البث", "Join the broadcast"], language: ["שפה", "اللغة", "Language"],
  intro: ["הצוות באולפן יראה וישמע אתכם רק אחרי שיאשר את הכניסה.", "لن يراكم فريق الاستوديو ولن يسمعكم إلا بعد أن يوافق على دخولكم.", "The studio's team sees and hears you only after it lets you in."],
  notice: ["מה שרואים ושומעים מכם באולפן יכול לעלות לשידור חי, ולהיות מוקלט ומפורסם.", "ما يُرى ويُسمع منكم في الاستوديو قد يُبث مباشرة ويُسجَّل ويُنشر.", "What the studio sees and hears from you may be broadcast live, recorded and published."],
  name: ["השם שלכם", "اسمكم", "Your name"], open: ["הפעלת מצלמה ומיקרופון", "تشغيل الكاميرا والميكروفون", "Turn on camera and microphone"],
  camera: ["מצלמה", "الكاميرا", "Camera"], microphone: ["מיקרופון", "الميكروفون", "Microphone"],
  level: ["מדברים, ורואים שהפס זז. כדאי אוזניות.", "تحدثوا وتأكدوا أن الشريط يتحرك. يُفضّل استخدام سماعات.", "Speak and see that the bar moves. Headphones are best."],
  ask: ["בקשת כניסה לאולפן", "طلب الدخول إلى الاستوديو", "Ask to join"],
  waiting: ["הבקשה נשלחה. מחכים לאישור של האולפן.", "أُرسل الطلب. ننتظر موافقة الاستوديو.", "Your request was sent. Waiting for the studio."],
  absent: ["האולפן לא מחובר כרגע. משאירים את הדף פתוח, והבקשה תישלח כשהוא יתחבר.", "الاستوديو غير متصل حاليًا. اتركوا الصفحة مفتوحة وسيُرسل الطلب عند اتصاله.", "The studio is not connected right now. Keep this page open, and your request is sent when it connects."],
  calling: ["האולפן אישר. מתחברים…", "وافق الاستوديو. جارٍ الاتصال…", "The studio let you in. Connecting…"],
  ready: ["אתם באולפן, ועדיין לא בשידור. זה מה שהצופים רואים.", "أنتم في الاستوديو ولستم على الهواء بعد. هذا ما يراه المشاهدون.", "You are in the studio, not on air yet. This is what viewers see."],
  on_air: ["אתם בשידור", "أنتم على الهواء", "You are on air"],
  program: ["השידור", "البث", "The broadcast"], me: ["אתם", "أنتم", "You"],
  mute: ["השתקת המיקרופון", "كتم الميكروفون", "Mute microphone"], unmute: ["הפעלת המיקרופון", "تشغيل الميكروفون", "Unmute microphone"],
  leave: ["יציאה מהאולפן", "مغادرة الاستوديو", "Leave the studio"], again: ["הצטרפות מחדש", "الانضمام مجددًا", "Join again"],
  over: ["השיחה עם האולפן הסתיימה. המצלמה והמיקרופון כבויים.", "انتهت المكالمة مع الاستوديو. الكاميرا والميكروفون مغلقان.", "The call with the studio has ended. Your camera and microphone are off."],
  refused: ["האולפן לא אישר את הכניסה הפעם.", "لم يوافق الاستوديو على الدخول هذه المرة.", "The studio did not let you in this time."],
  error_denied: ["הדפדפן לא קיבל רשות למצלמה ולמיקרופון. לוחצים על הסמל שליד כתובת הדף, מאשרים את שניהם ומנסים שוב.", "لم يحصل المتصفح على إذن الكاميرا والميكروفون. اضغطوا الرمز بجانب عنوان الصفحة ووافقوا على كليهما ثم حاولوا مجددًا.", "The browser has no permission for the camera and microphone. Press the icon next to the page's address, allow both, and try again."],
  error_missing: ["לא נמצאו מצלמה ומיקרופון במכשיר הזה.", "لم يتم العثور على كاميرا وميكروفون في هذا الجهاز.", "This device has no camera and microphone."],
  error_busy: ["תוכנה אחרת משתמשת במצלמה. סוגרים אותה ומנסים שוב.", "برنامج آخر يستخدم الكاميرا. أغلقوه وحاولوا مجددًا.", "Another program is using the camera. Close it and try again."],
  error_call: ["החיבור לאולפן נכשל. מנסים שוב, ואם זה חוזר, עוברים לרשת אחרת.", "فشل الاتصال بالاستوديو. حاولوا مجددًا، وإن تكرر ذلك فجربوا شبكة أخرى.", "The connection to the studio failed. Try again, and if it repeats, try another network."],
};
const app = document.getElementById("app"), room = location.pathname.slice(3);
let language = LANGUAGES.find((item) => item === localStorage.getItem("language")) ?? LANGUAGES.find((item) => navigator.language.startsWith(item)) ?? "he";
let step = "start", problem = "", name = "", onAir = false, there = true;
let stream = null, socket = null, call = null, sound = null, lock = null;
const programView = Object.assign(document.createElement("video"), { autoplay: true, playsInline: true });
const ownView = Object.assign(document.createElement("video"), { autoplay: true, playsInline: true, muted: true, className: "mirror" });
const bar = document.createElement("i");

const t = (key) => WORDS[key][LANGUAGES.indexOf(language)];
function h(tag, options = {}, ...children) {
  const element = Object.assign(document.createElement(tag), options);
  element.append(...children.flat(9).filter(Boolean));
  return element;
}
function button(key, action, className = "") {
  const element = h("button", { type: "button", className }, t(key));
  element.addEventListener("click", action);
  return element;
}
function go(next, trouble = "") { step = next; problem = trouble; draw(); }

function languages() {
  const choice = h("select", { ariaLabel: t("language") }, ["עברית", "العربية", "English"].map((words, index) => h("option", { value: LANGUAGES[index], selected: LANGUAGES[index] === language }, words)));
  choice.addEventListener("change", () => { language = choice.value; localStorage.setItem("language", language); draw(); });
  return choice;
}

// ---------------------------------------------------------------- camera and microphone

const WANTED = { video: { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30, max: 30 } }, audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } };

async function open(camera, microphone) {
  close();
  try {
    stream = await navigator.mediaDevices.getUserMedia({ video: { ...WANTED.video, ...(camera && { deviceId: { exact: camera } }) }, audio: { ...WANTED.audio, ...(microphone && { deviceId: { exact: microphone } }) } });
  } catch (error) {
    return go("start", { NotAllowedError: "error_denied", SecurityError: "error_denied", NotReadableError: "error_busy" }[error.name] ?? "error_missing");
  }
  ownView.srcObject = stream;
  sound ??= new AudioContext();
  sound.resume();
  const meter = sound.createAnalyser(), samples = new Float32Array(meter.fftSize), mine = stream;
  sound.createMediaStreamSource(stream).connect(meter);
  (function show() {
    if (mine !== stream) return;
    meter.getFloatTimeDomainData(samples);
    const peak = samples.reduce((most, sample) => Math.max(most, Math.abs(sample)), 0);
    bar.style.transform = `scaleX(${Math.max(0, 1 + Math.log10(Math.max(peak, 0.001)) / 3)})`;
    requestAnimationFrame(show);
  })();
  devices = await navigator.mediaDevices.enumerateDevices();
  go("check");
}
let devices = [];

function close() {
  stream?.getTracks().forEach((track) => track.stop());
  stream = ownView.srcObject = null;
}

function chooser(kind, label) {
  const now = stream.getTracks().find((track) => kind.startsWith(track.kind))?.getSettings().deviceId;
  const found = devices.filter((item) => item.kind === kind);
  if (found.length < 2) return null;
  const choice = h("select", {}, found.map((item) => h("option", { value: item.deviceId, selected: item.deviceId === now }, item.label)));
  choice.addEventListener("change", () => {
    const other = stream.getTracks().find((track) => !kind.startsWith(track.kind)).getSettings().deviceId;
    open(...(kind === "videoinput" ? [choice.value, other] : [other, choice.value]));
  });
  return h("label", {}, t(label), choice);
}

// ---------------------------------------------------------------- the room and the call

function connect() {
  const mine = socket = new WebSocket(`${location.origin.replace("http", "ws")}/room/${room}/guest`);
  const beat = setInterval(() => mine.readyState === 1 && mine.send("ping"), 30_000);
  mine.onopen = () => mine.send(JSON.stringify({ type: "knock", name }));
  mine.onmessage = ({ data }) => { if (data !== "pong") heard(JSON.parse(data)); };
  mine.onclose = () => {
    clearInterval(beat);
    if (mine === socket && step === "wait") setTimeout(() => mine === socket && step === "wait" && connect(), 3000);
    else if (mine === socket && step === "calling") finish("error_call");
  };
}

async function heard(message) {
  if (message.type === "studio") { there = message.there; if (step === "wait") draw(); }
  else if (message.type === "admit") await start(message.ice);
  else if (message.type === "answer") await call?.setRemoteDescription({ type: "answer", sdp: message.sdp }).catch(() => finish("error_call"));
  else if (message.type === "state") { onAir = message.on_air; if (step === "in") draw(); }
  else if (message.type === "refuse") finish(step === "wait" ? "refused" : step === "calling" ? "error_call" : "over");
}

async function start(iceServers) {
  go("calling");
  const mine = call = new RTCPeerConnection({ iceServers });
  const program = new MediaStream();
  programView.srcObject = program;
  mine.ontrack = ({ track }) => program.addTrack(track);
  mine.onconnectionstatechange = () => {
    if (mine !== call) return;
    if (mine.connectionState === "connected") { go("in"); programView.play().catch(() => {}); }
    else if (["failed", "closed"].includes(mine.connectionState)) finish(step === "in" ? "over" : "error_call");
  };
  try {
    for (const track of stream.getTracks()) mine.addTrack(track, stream);
    await mine.setLocalDescription(await mine.createOffer());
    // One message with every way to reach this browser; a slow server does not hold it up.
    if (mine.iceGatheringState !== "complete") {
      await Promise.race([new Promise((done) => { mine.onicegatheringstatechange = () => mine.iceGatheringState === "complete" && done(); }), new Promise((done) => setTimeout(done, 4000))]);
    }
    if (mine === call) socket.send(JSON.stringify({ type: "offer", sdp: mine.localDescription.sdp }));
  } catch { finish("error_call"); }
  try { lock = await navigator.wakeLock?.request("screen"); } catch { /* the screen may turn off */ }
}

function finish(words) {
  const [oldCall, oldSocket] = [call, socket];
  call = socket = null;
  onAir = false;
  oldCall?.close();
  oldSocket?.close();
  lock?.release();
  lock = null;
  close();
  go("over", words);
}

// ---------------------------------------------------------------- the page

const SCREENS = {
  start() {
    const field = h("input", { value: name, maxLength: 40, required: true, autocomplete: "name" });
    const form = h("form", {}, h("p", {}, t("intro")), h("p", {}, t("notice")), h("label", {}, t("name"), field), problem && h("p", { className: "error", role: "alert" }, t(problem)), h("button", { className: "main" }, t("open")));
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      name = field.value.trim();
      if (name) open();
    });
    return [h("h1", {}, t("title")), form];
  },
  check: () => [h("h1", {}, t("title")), ownView, h("div", { className: "meter", ariaHidden: "true" }, bar), h("p", { className: "muted" }, t("level")),
    chooser("videoinput", "camera"), chooser("audioinput", "microphone"), h("p", {}, t("notice")), button("ask", () => { go("wait"); connect(); }, "main")],
  wait: () => [h("h1", {}, t("title")), h("p", { role: "status" }, t(there ? "waiting" : "absent")), ownView, h("div", { className: "meter", ariaHidden: "true" }, bar), button("leave", () => finish("over"))],
  calling: () => [h("h1", {}, t("title")), h("p", { role: "status" }, t("calling")), ownView],
  in() {
    const microphone = stream.getAudioTracks()[0];
    return [h("p", { role: "status", className: onAir ? "on-air" : "" }, t(onAir ? "on_air" : "ready")),
      h("div", { className: "pair" }, h("figure", {}, programView, h("figcaption", { className: "muted" }, t("program"))),
        h("figure", {}, ownView, h("div", { className: "meter", ariaHidden: "true" }, bar), h("figcaption", { className: "muted" }, t("me")))),
      h("div", { className: "row" }, button(microphone.enabled ? "mute" : "unmute", () => { microphone.enabled = !microphone.enabled; draw(); }, microphone.enabled ? "" : "main"), button("leave", () => finish("over"), "danger"))];
  },
  over: () => [h("h1", {}, t("title")), h("p", { role: "status" }, t(problem)), button("again", () => go("start"), "main")],
};

function draw() {
  document.documentElement.lang = language;
  document.documentElement.dir = language === "en" ? "ltr" : "rtl";
  document.title = `${t("title")}: GeekNet Studio`;
  app.classList.toggle("wide", step === "in");
  app.replaceChildren(...[languages(), SCREENS[step]()].flat().filter(Boolean));
  for (const video of [ownView, programView]) if (video.isConnected && video.srcObject) video.play().catch(() => {});
}
addEventListener("pagehide", () => { socket?.close(); call?.close(); });
draw();
