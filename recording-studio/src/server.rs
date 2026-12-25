//! The pages and what they ask for. They only control the studio: no recorded sound passes through here on its
//! way to the disk.

use crate::copies;
use crate::activity::Activity;
use crate::card;
use crate::disk;
use crate::dsp::amplitude;
use crate::engine::Touch;
use crate::files::Sound;
use crate::formats::{self, Format, How};
use crate::instruments::{Instrument, Loaded};
use crate::korg::{self, Korg, Plan};
use crate::library::{self, Library};
use crate::played::Voice;
use crate::sample::{self, Shape};
use crate::score::{self, Score, Set};
use crate::studio::{self, Act, Shared, lock};
use crate::users::{Next, Role, User, Users, same};
use crate::wav::Marks;
use axum::{Extension, Router};
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as Part, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next as Then};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// An answer that says no: with a code that the pages have the words for.
#[derive(Debug)]
pub struct Failed(StatusCode, &'static str);
type Reply = Result<Response, Failed>;

const COOKIE: &str = "recording-session";
const SAFE_COOKIE: &str = "__Host-recording-session"; // of this name a browser only takes one that came encrypted
const MAX_BODY: usize = 256 << 10;
const MAX_SCORE: usize = 8 << 20; // a rhythm with all its notes, as text
const MAX_FILE: u64 = 4 << 30;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    pub studio: Shared,
    pub korg: Mutex<Korg>,
    pub library: Mutex<Library>,
    pub voices: studio::Voices,
    pub sample: Mutex<Option<Arc<Opened>>>, // the sound that was shaped last
    pub users: Users,
    pub activity: Activity,
    pub network: AtomicBool, // whether other computers may come
    pub pages: Mutex<HashMap<String, std::sync::Weak<Mutex<Page>>>>, // those without a socket
    /// While there is no user yet: shown on the computer's own screen, so whoever has it stands there.
    pub setup: Mutex<Option<String>>,
    pub setup_done: Box<dyn Fn() + Send + Sync>,
    pub names: Vec<String>, // how this computer may be called in a browser
}

/// How a connection came here.
#[derive(Clone, Copy)]
pub struct Way {
    pub tls: bool,
    pub near: bool, // from this computer itself
}

impl Way {
    fn cookie(self, token: &str, seconds: u32) -> String {
        let (name, more) = if self.tls { (SAFE_COOKIE, "; Secure") } else { (COOKIE, "") };
        format!("{name}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={seconds}{more}")
    }
}

pub fn router(app: Arc<App>) -> Router {
    let mut router = Router::new()
        .route("/api/setup", get(setup_needed).post(setup))
        .route("/api/login", post(login))
        .route("/api/code", post(code))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/password", post(password))
        .route("/api/state", get(state))
        .route("/api/live", get(live))
        .route("/api/hear", get(hear))
        .route("/api/say", post(say))
        .route("/api/do", post(act))
        .route("/api/projects", get(projects))
        .route("/api/plugs", get(plugs))
        .route("/api/plugs/{id}", get(plug))
        .route("/api/exports", get(exports))
        .route("/api/levels", get(levels))
        .route("/api/exports/{file}", get(export))
        .route("/api/wave", get(wave))
        .route("/api/voice", get(voice).post(retune))
        .route("/api/users", get(users).post(change_user))
        .route("/api/activity", get(activity))
        .route("/api/health", get(health))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .route("/api/korg", get(korg_list).post(korg_do))
        .route("/api/korg/{id}", get(korg_set))
        .route("/api/korg/{id}/zip", get(korg_zip))
        .route("/api/rhythm", post(rhythm).layer(DefaultBodyLimit::max(MAX_SCORE)))
        .route("/api/notes", post(notes).layer(DefaultBodyLimit::max(MAX_SCORE)))
        .route("/api/import", post(import).layer(DefaultBodyLimit::disable()))
        .route("/api/library", get(library_list).post(library_do))
        .route("/api/library/{id}", get(library_file))
        .route("/api/instruments", get(instruments))
        .route("/api/instruments/{id}", get(instrument_look))
        .route("/api/instruments/{id}/file", get(instrument_file))
        .route("/api/sample/{id}", get(sample_open).post(sample_do))
        .route("/api/library-file", post(library_add).layer(DefaultBodyLimit::disable()))
        .route("/api/copies", get(copies_look).post(copies_do))
        .route("/api/pack", post(pack))
        .route("/api/pack/{file}", get(packed))
        .route("/api/unpack", post(unpack).layer(DefaultBodyLimit::disable()))
        .route("/api/korg-file", post(korg_file).layer(DefaultBodyLimit::disable()))
        .route("/api/korg-zip", post(korg_unzip).layer(DefaultBodyLimit::disable()));
    for (path, kind, data) in crate::pages::PAGES {
        router = router.route(path, get(move || async move { ([(header::CONTENT_TYPE, *kind)], Bytes::from_static(data)) }));
    }
    router.fallback(|| async { wrong("not_found") }).layer(middleware::from_fn_with_state(app.clone(), guard)).with_state(app)
}

impl IntoResponse for Failed {
    fn into_response(self) -> Response {
        (self.0, axum::Json(json!({"error": self.1}))).into_response()
    }
}

fn reply(value: impl serde::Serialize) -> Reply {
    Ok(axum::Json(value).into_response())
}

fn wrong(code: &'static str) -> Failed {
    let status = match code {
        "not_allowed" => StatusCode::FORBIDDEN,
        "signed_out" => StatusCode::UNAUTHORIZED,
        "not_found" => StatusCode::NOT_FOUND,
        "wait" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::BAD_REQUEST,
    };
    Failed(status, code)
}

/// Runs what may wait for a disk or count on a password outside the threads that serve everybody.
async fn work<T: Send + 'static>(job: impl FnOnce() -> Result<T, &'static str> + Send + 'static) -> Result<T, Failed> {
    tokio::task::spawn_blocking(job).await.map_err(|_| Failed(StatusCode::INTERNAL_SERVER_ERROR, "internal"))?.map_err(wrong)
}

/// For an answer that may take minutes. A browser gives up on one that stays silent, Safari after one minute. So after
/// `quiet` it begins, with a space now and then, which JSON allows, and what goes wrong later is in the answer itself.
/// The job is dropped when nobody waits for it any more.
async fn patiently(quiet: Duration, job: impl Future<Output = Result<Value, Failed>> + Send + 'static) -> Reply {
    let mut job = Box::pin(job);
    if let Ok(done) = tokio::time::timeout(quiet, &mut job).await {
        return reply(done?);
    }
    let parts = futures_util::stream::unfold(Some(job), move |job| async move {
        let mut job = job?;
        let part = match tokio::time::timeout(quiet, &mut job).await {
            Err(_) => return Some((Bytes::from_static(b" "), Some(job))),
            Ok(Ok(answer)) => answer,
            Ok(Err(Failed(_, code))) => json!({"error": code}),
        };
        Some((Bytes::from(part.to_string()), None))
    });
    Ok(([(header::CONTENT_TYPE, "application/json")], Body::from_stream(parts.map(Ok::<_, std::convert::Infallible>))).into_response())
}

// ---------------------------------------------------------------- who may ask

/// A page of another site can make a browser send requests here. It cannot make it lie about where they come from.
async fn guard(State(app): State<Arc<App>>, Extension(way): Extension<Way>, mut request: Request, then: Then) -> Response {
    let headers = request.headers();
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or("").to_string();
    if !known_host(&host, &app.names) {
        return Failed(StatusCode::MISDIRECTED_REQUEST, "bad_host").into_response();
    }
    if !way.tls && !way.near {
        let page = request.uri().path_and_query().map_or("/", |page| page.as_str());
        return Redirect::temporary(&format!("https://{host}{page}")).into_response();
    }
    let origin = headers.get(header::ORIGIN).map(|origin| origin.to_str().unwrap_or("?").to_string());
    let here = format!("{}://{host}", if way.tls { "https" } else { "http" });
    let changes = request.method() != Method::GET && request.method() != Method::HEAD;
    let socket = headers.contains_key(header::UPGRADE);
    if origin.as_ref().is_some_and(|origin| *origin != here) || socket && origin.is_none() {
        return Failed(StatusCode::FORBIDDEN, "bad_request").into_response();
    }
    // A form of another site can send text, but neither of these.
    let kind = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or("");
    if changes && !["application/json", "application/octet-stream"].contains(&kind.split(';').next().unwrap_or("").trim()) {
        return Failed(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_request").into_response();
    }
    // From here on there is only the session of this way in. The other one is for the other way.
    let session = cookie(headers, if way.tls { SAFE_COOKIE } else { COOKIE }).and_then(|token| HeaderValue::from_str(&format!("{COOKIE}={token}")).ok());
    request.headers_mut().remove(header::COOKIE);
    if let Some(session) = session {
        request.headers_mut().insert(header::COOKIE, session);
    }
    let mut response = then.run(request).await;
    // What was refused before it reached the studio gets a code as well.
    if response.status().is_client_error() && response.headers().get(header::CONTENT_TYPE).is_none_or(|kind| kind != "application/json") {
        let code = if response.status() == StatusCode::PAYLOAD_TOO_LARGE { "too_large" } else { "bad_request" };
        response = Failed(response.status(), code).into_response();
    }
    let set = [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-resource-policy", "same-origin"),
        ("content-security-policy", "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
    ];
    for (name, value) in set {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

/// An address made of numbers, or one of this computer's names. A site that points its own name at this computer
/// is refused.
fn known_host(host: &str, names: &[String]) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(name, _)| name),
    };
    name.parse::<IpAddr>().is_ok() || names.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok()).flat_map(|value| value.split(';')).find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

fn token(headers: &HeaderMap) -> Option<&str> {
    cookie(headers, COOKIE)
}

fn signed_in(app: &App, headers: &HeaderMap, least: Role) -> Result<User, Failed> {
    let user = token(headers).and_then(|token| app.users.user(token)).ok_or(wrong("signed_out"))?;
    if user.role >= least { Ok(user) } else { Err(wrong("not_allowed")) }
}

fn read<T: DeserializeOwned>(body: &Bytes) -> Result<T, Failed> {
    serde_json::from_slice(body).map_err(|_| wrong("bad_request"))
}

type Where = ConnectInfo<SocketAddr>;

fn address(from: &Where) -> String {
    from.0.ip().to_canonical().to_string()
}

async fn setup_needed(State(app): State<Arc<App>>) -> Reply {
    let needed = app.setup.lock().is_ok_and(|setup| setup.is_some());
    reply(json!({"needed": needed}))
}

#[derive(Deserialize)]
struct Setup {
    code: String,
    name: String,
    password: String,
}

async fn setup(State(app): State<Arc<App>>, from: Where, body: Bytes) -> Reply {
    let (asked, from) = (read::<Setup>(&body)?, address(&from));
    work(move || {
        app.users.attempt(&[&from])?;
        let mut setup = app.setup.lock().map_err(|_| "internal")?;
        let given = asked.code.trim().to_uppercase().replace('-', "");
        if !setup.as_ref().is_some_and(|code| same(code, &given)) || !app.users.none() {
            return Err("bad_setup_code");
        }
        app.users.succeeded(&[&from]);
        app.users.add(&asked.name, &asked.password, Role::Admin)?;
        *setup = None;
        app.activity.add(&asked.name, &from, "user_added", json!(asked.name));
        (app.setup_done)();
        Ok(())
    })
    .await?;
    reply(json!({}))
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
}

async fn login(State(app): State<Arc<App>>, from: Where, body: Bytes) -> Reply {
    let (asked, from) = (read::<Login>(&body)?, address(&from));
    let next: Next = work(move || {
        app.users.password_step(&from, &asked.name, &asked.password).inspect_err(|error| {
            // What was typed as a name may be a password, so it is not written down.
            app.activity.add("", &from, "sign_in_failed", json!(error));
        })
    })
    .await?;
    reply(next)
}

#[derive(Deserialize)]
struct Code {
    ticket: String,
    code: String,
    time: Option<u64>,
}

async fn code(State(app): State<Arc<App>>, Extension(way): Extension<Way>, from: Where, body: Bytes) -> Reply {
    let (asked, from) = (read::<Code>(&body)?, address(&from));
    let (token, recovery) = work(move || {
        let (name, token, recovery) = app.users.code_step(&from, &asked.ticket, &asked.code, asked.time)?;
        app.activity.add(&name, &from, "signed_in", Value::Null);
        Ok((token, recovery))
    })
    .await?;
    Ok(([(header::SET_COOKIE, way.cookie(&token, 43200))], axum::Json(json!({"recovery": recovery}))).into_response())
}

async fn logout(State(app): State<Arc<App>>, Extension(way): Extension<Way>, headers: HeaderMap) -> Reply {
    if let Some(token) = token(&headers) {
        app.users.sign_out(token);
    }
    Ok(([(header::SET_COOKIE, way.cookie("", 0))], axum::Json(json!({}))).into_response())
}

async fn me(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    let user = signed_in(&app, &headers, Role::Preview)?;
    reply(json!({"name": user.name, "role": user.role, "version": VERSION}))
}

#[derive(Deserialize)]
struct Password {
    current: String,
    new: String,
}

async fn password(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    let (user, asked) = (signed_in(&app, &headers, Role::Preview)?, read::<Password>(&body)?);
    let (token, from) = (token(&headers).unwrap_or_default().to_string(), address(&from));
    work(move || {
        app.users.change_password(&from, &token, &user.name, &asked.current, &asked.new)?;
        app.activity.add(&user.name, &from, "password_changed", Value::Null);
        Ok(())
    })
    .await?;
    reply(json!({}))
}

// ---------------------------------------------------------------- people

async fn users(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Admin)?;
    reply(json!({"users": app.users.list()}))
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum ChangeUser {
    Add { name: String, password: String, role: Role },
    Role { name: String, role: Role },
    Reset { name: String, password: String },
    Remove { name: String },
}

async fn change_user(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    let (user, asked, from) = (signed_in(&app, &headers, Role::Admin)?, read::<ChangeUser>(&body)?, address(&from));
    work(move || {
        let (what, name) = match asked {
            ChangeUser::Add { name, password, role } => app.users.add(&name, &password, role).map(|_| ("user_added", name)),
            ChangeUser::Role { name, role } => app.users.set_role(&name, role).map(|_| ("user_role", name)),
            ChangeUser::Reset { name, password } => app.users.reset(&name, &password).map(|_| ("user_reset", name)),
            ChangeUser::Remove { name } => app.users.remove(&name).map(|_| ("user_removed", name)),
        }?;
        app.activity.add(&user.name, &from, what, json!(name));
        Ok(())
    })
    .await?;
    reply(json!({}))
}

async fn activity(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Admin)?;
    reply(json!({"activity": work(move || Ok(app.activity.last(500))).await?}))
}

// ---------------------------------------------------------------- the studio

/// For the updater and the tests, only from this computer itself.
async fn health(State(app): State<Arc<App>>, from: Where) -> Reply {
    if !from.0.ip().to_canonical().is_loopback() {
        return Err(wrong("not_found"));
    }
    let (card, recording) = lock(&app.studio).condition();
    reply(json!({"ok": true, "version": VERSION, "card": card, "recording": recording}))
}

#[derive(Deserialize)]
struct Seen {
    #[serde(default)]
    seen: u64,
}

async fn state(State(app): State<Arc<App>>, headers: HeaderMap, Query(seen): Query<Seen>) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    let state = lock(&app.studio).state(seen.seen);
    reply(state)
}

/// Every plug-in that is installed, also those that do not work, with the reason.
async fn plugs(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let shelf = lock(&app.studio).shelf();
    reply(shelf.list())
}

/// The knobs of one in the open project.
async fn plug(State(app): State<Arc<App>>, headers: HeaderMap, Part(id): Part<u32>) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    let knobs = lock(&app.studio).knobs(id).map_err(wrong)?;
    reply(knobs)
}

async fn projects(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    reply(json!({"projects": work(move || Ok(studio::projects(&app.studio))).await?}))
}

async fn act(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    let act: Act = {
        signed_in(&app, &headers, Role::Preview)?;
        read(&body)?
    };
    let user = signed_in(&app, &headers, act.role())?;
    let from = address(&from);
    let answer = work(move || {
        let (noted, keys) = (act.noted(), matches!(act, Act::Keys { .. }));
        let answer = match act {
            Act::Export { stems, format, peak } => studio::export(&app.studio, stems, format, peak).map(|_| Value::Null),
            act => studio::perform(&app.studio, act),
        }?;
        if keys {
            furnish(&app);
        }
        if let Some((what, more)) = noted {
            app.activity.add(&user.name, &from, what, more);
        }
        Ok(answer)
    })
    .await?;
    reply(answer)
}

/// What a page says without waiting for an answer.
#[derive(Deserialize)]
#[serde(untagged)]
enum Said {
    Touch(Touch),
    Talk { talk: bool },
    /// Keys or the pedal are still down there, or they are not.
    Holds { holds: bool },
}

/// One page that is open, and its line to the studio: the meters and the place in the song, many times a second, and
/// what is played and said there. When the line ends, for whatever reason, the page lets go of all that it held.
pub struct Page {
    app: Arc<App>,
    way: Way,
    token: String,
    user: User,
    count: u32,
    last: String, // what it heard
    holds: Vec<Touch>, // what ends the keys that are down
    held: Instant, // when the page last said something about them
    talks: Option<Instant>, // the microphone at the desk is open, and when the page last said so
}

/// How often a page hears of the studio.
const OFTEN: Duration = Duration::from_millis(40);
/// The page says again every second that keys or the button for the microphone are held, so that a tablet that lost its
/// network does not leave a sound that never ends, or the microphone open.
const HELD: Duration = Duration::from_millis(2500);

impl Page {
    fn new(app: Arc<App>, way: Way, headers: &HeaderMap) -> Result<Arc<Mutex<Page>>, Failed> {
        let user = signed_in(&app, headers, Role::Preview)?;
        let token = token(headers).unwrap_or_default().to_string();
        let page = Arc::new(Mutex::new(Page { app, way, token, user, count: 0, last: String::new(), holds: vec![], held: Instant::now(), talks: None }));
        // Apart from the line, which stands still as soon as nobody takes at its other end what is sent there.
        let watched = Arc::downgrade(&page);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(HELD / 10).await;
                let Some(page) = watched.upgrade() else { return };
                open(&page).forget();
            }
        });
        Ok(page)
    }

    /// Lets go of what the page has not spoken of for too long.
    fn forget(&mut self) {
        if self.talks.is_some_and(|said| said.elapsed() > HELD) {
            self.talk(false);
        }
        if self.held.elapsed() > HELD {
            self.let_go();
        }
    }

    /// What is new since the last time. Err: nobody may listen here any more.
    fn hears(&mut self) -> Result<Option<String>, ()> {
        if !self.way.near && !self.app.network.load(Relaxed) {
            return Err(()); // the studio was closed to the network meanwhile
        }
        self.count += 1;
        if self.count % 50 == 0 {
            // The session may have ended, or the person may do less than before.
            self.user = self.app.users.user(&self.token).ok_or(())?;
        }
        let now = lock(&self.app.studio).live().to_string();
        if now == self.last && self.count % 100 != 0 {
            return Ok(None);
        }
        self.last.clone_from(&now);
        Ok(Some(now))
    }

    fn says(&mut self, said: Said) {
        match said {
            Said::Touch(touch) if self.user.role >= Role::Musician => {
                self.held = Instant::now();
                self.holds.retain(|end| *end != touch && Some(*end) != touch.end() && touch != Touch::Quiet);
                self.holds.extend(touch.end().filter(|end| *end != touch));
                lock(&self.app.studio).touch(touch);
            }
            Said::Talk { talk } if self.user.role >= Role::Engineer => self.talk(talk),
            Said::Holds { holds: true } => self.held = Instant::now(),
            Said::Holds { holds: false } => self.let_go(),
            _ => {}
        }
    }

    fn talk(&mut self, on: bool) {
        if on || self.talks.is_some() {
            lock(&self.app.studio).talk(on);
        }
        self.talks = on.then(Instant::now);
    }

    fn let_go(&mut self) {
        for end in self.holds.drain(..) {
            lock(&self.app.studio).touch(end);
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.talk(false);
        self.let_go();
    }
}

fn ticks() -> tokio::time::Interval {
    let mut clock = tokio::time::interval(OFTEN);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    clock
}

async fn live(State(app): State<Arc<App>>, Extension(way): Extension<Way>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Reply {
    let page = Page::new(app, way, &headers)?;
    Ok(upgrade.max_message_size(4096).on_upgrade(move |socket| converse(page, socket)))
}

async fn converse(page: Arc<Mutex<Page>>, mut socket: WebSocket) {
    let mut clock = ticks();
    loop {
        tokio::select! {
            _ = clock.tick() => {
                let Ok(now) = open(&page).hears() else { return };
                if let Some(now) = now && socket.send(Message::Text(now.into())).await.is_err() {
                    return;
                }
            }
            said = socket.recv() => match said {
                Some(Ok(Message::Text(text))) => serde_json::from_str(&text).into_iter().for_each(|said| open(&page).says(said)),
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            }
        }
    }
}

/// The same line for a browser that refuses the socket, as some of those of an iPad do as long as the certificate is
/// home-made: what the page hears is an answer that never ends, and what it says comes in requests of its own.
async fn hear(State(app): State<Arc<App>>, Extension(way): Extension<Way>, headers: HeaderMap) -> Reply {
    let (page, number) = (Page::new(app.clone(), way, &headers)?, disk::random(16));
    let mut pages = open(&app.pages);
    pages.retain(|_, page| page.strong_count() > 0);
    pages.insert(number.clone(), Arc::downgrade(&page));
    drop(pages);
    let begins = futures_util::stream::once(async move { json!({"page": number}).to_string() });
    let goes_on = futures_util::stream::unfold((page, ticks()), |(page, mut clock)| async move {
        loop {
            clock.tick().await;
            let now = open(&page).hears();
            if let Some(now) = now.ok()? {
                return Some((now, (page, clock)));
            }
        }
    });
    let parts = begins.chain(goes_on).map(|said| Ok::<_, std::convert::Infallible>(format!("data: {said}\n\n")));
    Ok(([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(parts)).into_response())
}

#[derive(Deserialize)]
struct Line {
    page: String,
}

/// What was said there, in its order.
async fn say(State(app): State<Arc<App>>, headers: HeaderMap, Query(line): Query<Line>, body: Bytes) -> Reply {
    let user = signed_in(&app, &headers, Role::Preview)?;
    let page = open(&app.pages).get(&line.page).and_then(std::sync::Weak::upgrade).ok_or(wrong("not_found"))?;
    let mut page = open(&page);
    if token(&headers) != Some(&page.token) {
        return Err(wrong("not_found")); // the page of somebody else
    }
    page.user = user;
    read::<Vec<Said>>(&body)?.into_iter().for_each(|said| page.says(said));
    reply(json!({}))
}

fn open<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

// ---------------------------------------------------------------- files

/// The own volumes of the cards that are chosen.
async fn levels(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let mut chosen = lock(&app.studio).chosen_cards();
    chosen.dedup_by(|a, b| a.0 == b.0);
    let cards = work(move || Ok(chosen.into_iter().map(|(id, name)| json!({"levels": card::levels(&id).unwrap_or_default(), "id": id, "name": name})).collect::<Vec<_>>())).await?;
    reply(json!({"cards": cards}))
}

async fn exports(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    reply(json!({"exports": work(move || Ok(lock(&app.studio).exported())).await?}))
}

async fn export(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Part(file): Part<String>) -> Reply {
    let user = signed_in(&app, &headers, Role::Preview)?;
    let path = lock(&app.studio).exported_file(&file).map_err(wrong)?;
    if !headers.contains_key(header::RANGE) {
        app.activity.add(&user.name, &address(&from), "downloaded", json!(file));
    }
    send(path, &file, &headers).await
}

/// A file, or the part of it that a player asks for.
pub async fn send(path: PathBuf, name: &str, headers: &HeaderMap) -> Reply {
    let mut file = tokio::fs::File::open(&path).await.map_err(|_| wrong("not_found"))?;
    let size = file.metadata().await.map_err(|_| wrong("not_found"))?.len();
    let kind = match path.extension().and_then(|kind| kind.to_str()).unwrap_or("") {
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "aif" | "aiff" => "audio/aiff",
        "m4a" | "aac" => "audio/mp4",
        "ogg" => "audio/ogg",
        "mid" | "midi" => "audio/midi",
        "zip" => "application/zip",
        _ if name.ends_with(".zip") => "application/zip",
        _ => "application/octet-stream",
    };
    let range = headers.get(header::RANGE).and_then(|range| range.to_str().ok()).and_then(|range| range.strip_prefix("bytes=")).and_then(|range| {
        let (first, last) = range.split_once('-')?;
        let (first, last) = match (first.parse::<u64>().ok(), last.parse::<u64>().ok()) {
            (Some(first), last) => (first, last.unwrap_or(size.saturating_sub(1)).min(size.saturating_sub(1))),
            (None, Some(count)) => (size.saturating_sub(count), size.saturating_sub(1)),
            _ => return None,
        };
        (first <= last && first < size).then_some((first, last))
    });
    let (first, last) = range.unwrap_or((0, size.saturating_sub(1)));
    let length = if size == 0 { 0 } else { last - first + 1 };
    file.seek(std::io::SeekFrom::Start(first)).await.map_err(|_| wrong("disk"))?;
    // The name can be in Hebrew or Arabic.
    let encoded: String = name.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect();
    let stream = futures_util::stream::unfold((file.take(length), vec![0u8; 1 << 16]), |(mut file, mut buffer)| async move {
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(count) => Some((Ok::<_, std::io::Error>(Bytes::copy_from_slice(&buffer[..count])), (file, buffer))),
            Err(error) => Some((Err(error), (file, buffer))),
        }
    });
    let mut response = Response::builder()
        .status(if range.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_LENGTH, length)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{encoded}"));
    if range.is_some() {
        response = response.header(header::CONTENT_RANGE, format!("bytes {first}-{last}/{size}"));
    }
    response.body(Body::from_stream(stream)).map_err(|_| Failed(StatusCode::INTERNAL_SERVER_ERROR, "internal"))
}

/// Writes what is sent into a file of its own, as it comes, and never more than there is room for.
pub async fn receive(app: &App, body: Body, limit: u64) -> Result<PathBuf, Failed> {
    let (path, room) = {
        let studio = lock(&app.studio);
        (studio.incoming().join(disk::random(12)), studio.room())
    };
    let result = async {
        let mut file = tokio::fs::File::create_new(&path).await.map_err(|_| wrong("disk"))?;
        let (mut stream, mut size) = (body.into_data_stream(), 0u64);
        while let Some(part) = tokio::time::timeout(Duration::from_secs(60), stream.next()).await.map_err(|_| wrong("broken_off"))? {
            let part = part.map_err(|_| wrong("broken_off"))?;
            size += part.len() as u64;
            if size > limit {
                return Err(wrong("too_large"));
            }
            if size > room {
                return Err(wrong("disk_full"));
            }
            file.write_all(&part).await.map_err(|_| wrong("disk_full"))?;
        }
        file.flush().await.map_err(|_| wrong("disk_full"))?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(error);
    }
    Ok(path)
}

#[derive(Deserialize)]
struct Import {
    name: String,
    #[serde(default)]
    track: Option<u32>,
    #[serde(default)]
    at: i64,
}

async fn import(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Query(asked): Query<Import>, body: Body) -> Reply {
    let user = signed_in(&app, &headers, Role::Musician)?;
    let path = receive(&app, body, MAX_FILE).await?;
    let from = address(&from);
    work(move || {
        let (stem, extension) = asked.name.rsplit_once('.').unwrap_or((&asked.name, ""));
        let title: String = stem.chars().filter(|letter| !letter.is_control()).take(60).collect();
        let source = std::fs::File::open(&path).map_err(|_| "disk");
        let result = source.and_then(|source| studio::import(&app.studio, source, &extension.to_lowercase(), if title.trim().is_empty() { "file" } else { &title }, asked.track, asked.at));
        let _ = std::fs::remove_file(&path);
        result?;
        app.activity.add(&user.name, &from, "imported", json!(asked.name.chars().take(100).collect::<String>()));
        Ok(())
    })
    .await?;
    reply(json!({}))
}

#[derive(Deserialize)]
struct Wave {
    track: u32,
    take: u32,
}

/// The shape of a take, to draw it: for every hundredth of a second the lowest and the highest point, as bytes.
async fn wave(State(app): State<Arc<App>>, headers: HeaderMap, Query(asked): Query<Wave>) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    let (path, take) = lock(&app.studio).take(asked.track, asked.take).map_err(wrong)?;
    let shape = work(move || crate::wav::shape(&path, take.from as u64, take.length as u64).map_err(|_| "file_missing")).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], shape).into_response())
}

/// What was sung in a take: the pitch for every hundredth of a second, the notes, and how they were moved before.
async fn voice(State(app): State<Arc<App>>, headers: HeaderMap, Query(asked): Query<Wave>) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let here = Arc::new(());
    let alive = Arc::downgrade(&here);
    let job = work(move || {
        let heard = studio::hear(&app.studio, &app.voices, asked.track, asked.take, &alive)?;
        let curve: Vec<i32> = heard.voice.curve.iter().map(|pitch| pitch.round() as i32).collect();
        let made = heard.made.as_ref();
        Ok(json!({"of": heard.take.id, "curve": curve, "notes": heard.voice.notes, "plan": made.map(|made| &made.plan), "how": made.map(|made| &made.how)}))
    });
    patiently(Duration::from_secs(4), async move {
        let _here = here;
        job.await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retune {
    track: u32,
    plans: Vec<(u32, Vec<crate::tune::Note>)>, // for every take, its notes and where they go
    how: crate::tune::Wishes,
}

async fn retune(State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let asked: Retune = read(&body)?;
    let here = Arc::new(());
    let alive = Arc::downgrade(&here);
    let job = work(move || Ok(json!({"takes": studio::retune(&app.studio, &app.voices, asked.track, asked.plans, &asked.how, &alive)?})));
    patiently(Duration::from_secs(4), async move {
        let _here = here;
        job.await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Taken {
    track: u32,
    take: u32,
    clip: Option<u32>,  // where in the song, when the take is heard at more than one place
    begin: Option<i64>, // where it began there when the page opened it
}

/// What is done with the notes that were played in a take. now: with the sounds of the keys as they are set now, and
/// otherwise with those that were played.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Notes {
    Open,
    /// A few bars of them, which begin with this step of the take. silent: a bit for every channel that is not heard.
    Hear { score: Score, first: u32, silent: u16, now: bool },
    /// What comes out is heard in the song instead of the take.
    Play { score: Score, now: bool },
    /// As a file for other programs, and for a KORG.
    File { score: Score, name: String },
}

/// What the notes are played with.
fn sets(app: &App, voices: &[(u32, Voice)]) -> Result<Vec<Set>, &'static str> {
    let mut known: Vec<(&String, Arc<Loaded>)> = vec![];
    voices
        .iter()
        .map(|(at, voice)| {
            let mut own = None;
            if let Some(id) = &voice.own {
                if !known.iter().any(|(other, _)| *other == id) {
                    let asked = sounds(app).own(id).ok_or("no_instrument")?;
                    let before: Vec<_> = known.iter().map(|(_, loaded)| loaded.clone()).collect();
                    known.push((id, Arc::new(Loaded::new(&asked, &before).0)));
                }
                own = known.iter().find(|(other, _)| *other == id).map(|(_, loaded)| loaded.clone());
            }
            Ok(Set { at: *at, sound: voice.place(), own, tuning: voice.tuning, volume: amplitude(voice.volume) })
        })
        .collect()
}

async fn notes(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Query(taken): Query<Taken>, body: Bytes) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    let asked = read::<Notes>(&body)?;
    let least = if matches!(asked, Notes::Play { .. }) { Role::Engineer } else { Role::Musician };
    let (user, from) = (signed_in(&app, &headers, least)?, address(&from));
    let Taken { track, take, clip, begin } = taken;
    let score = match &asked {
        Notes::Open => None,
        Notes::Hear { score, .. } | Notes::Play { score, .. } | Notes::File { score, .. } => Some(score),
    };
    if score.is_some_and(|score| !score.valid() || score.parts.len() != 1) || begin.is_some_and(|begin| begin.unsigned_abs() > 1 << 40) {
        return Err(wrong("bad_request"));
    }
    // 77.7 has to be the same tempo as in the song.
    let stood = begin.zip(score).map(|(begin, score)| (begin, score.tempo.to_string().parse().unwrap_or(120.0), score.parts[0].meter.0 as u32));
    let sheet = {
        let app = app.clone();
        work(move || studio::sheet(&app.studio, track, take, clip, stood)).await?
    };
    // The steps have to be those of the take.
    if score.is_some_and(|score| score.division != sheet.score.division) {
        return Err(wrong("bad_request"));
    }
    // Without any, a KORG played, and every channel gets the sound that is nearest to its own.
    let voices = |sheet: &studio::Sheet, now: bool| {
        let studio = lock(&app.studio);
        if now { vec![(0, studio.keys().voice(studio.keys().own.clone()))] } else { sheet.voices.clone() }
    };
    match asked {
        Notes::Open => reply(json!({"score": sheet.score, "first": sheet.bars.first, "begin": sheet.bars.begin, "voices": sheet.voices})),
        Notes::Hear { score, first, silent, now } => {
            let (part, voices) = (&score.parts[0], voices(&sheet, now));
            let begins = voices.iter().rposition(|(at, _)| *at <= first).unwrap_or(0);
            let voices: Vec<_> = voices.into_iter().skip(begins).map(|(at, voice)| (at.saturating_sub(first), voice)).take_while(|(at, _)| *at < part.long).collect();
            let sound = {
                let app = app.clone();
                work(move || {
                    let (sound, marks) = score::hear(&score.parts[0], score.division, score.tempo, &sets(&app, &voices)?, silent, 48_000)?;
                    Ok(crate::wav::file(&sound.sides, sound.rate, 24, &marks))
                })
                .await?
            };
            Ok(([(header::CONTENT_TYPE, "audio/wav")], sound).into_response())
        }
        Notes::Play { score, now } => {
            let (here, voices) = (Arc::new(()), voices(&sheet, now));
            let alive = Arc::downgrade(&here);
            let job = work(move || Ok(json!({"take": studio::replay(&app.studio, &sheet, track, &score.parts[0], &voices, &sets(&app, &voices)?, &alive)?})));
            patiently(Duration::from_secs(4), async move {
                let _here = here;
                job.await
            })
            .await
        }
        Notes::File { mut score, name } => {
            // Another program knows only the sounds of General MIDI.
            let programs = sheet.voices.iter().map(|(at, voice)| (*at, vec![0xC0, crate::smf::program(voice.place())]));
            score.parts[0].rest.extend(programs);
            app.activity.add(&user.name, &from, "downloaded", json!(format!("{}.mid", name.chars().take(100).collect::<String>())));
            Ok(([(header::CONTENT_TYPE, "audio/midi")], score::write(&score)).into_response())
        }
    }
}

/// A project of many hours is larger than any other file that comes in.
const MAX_PACK: u64 = 256 << 30;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum PackDo {
    /// Makes one encrypted file of a whole project.
    Make {
        project: String,
        password: String,
        #[serde(default)]
        day: String,
    },
    /// Brings a project back from such a file, after it was uploaded.
    Open { file: String, password: String },
    Drop { file: String },
}

async fn pack(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    let (user, asked, from) = (signed_in(&app, &headers, Role::Engineer)?, read::<PackDo>(&body)?, address(&from));
    // It is dropped with the answer, or when nobody waits for it any more.
    let here = Arc::new(());
    let alive = Arc::downgrade(&here);
    let job = work(move || {
        let (answer, what) = match asked {
            PackDo::Make { project, password, day } => (studio::pack(&app.studio, &project, &password, &day, &alive)?, "project_packed"),
            PackDo::Open { file, password } => (studio::unpack(&app.studio, &file, &password, &alive)?, "project_unpacked"),
            PackDo::Drop { file } => return lock(&app.studio).drop_coming(&file).map(|_| Value::Null),
        };
        let name = answer["project"].as_str().or(answer["name"].as_str()).unwrap_or("");
        app.activity.add(&user.name, &from, what, json!(name));
        Ok(answer)
    });
    patiently(Duration::from_secs(4), async move {
        let _here = here;
        job.await
    })
    .await
}

async fn packed(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Part(file): Part<String>) -> Reply {
    let user = signed_in(&app, &headers, Role::Engineer)?;
    let (path, name) = lock(&app.studio).packed_file(&file).map_err(wrong)?;
    if !headers.contains_key(header::RANGE) {
        app.activity.add(&user.name, &address(&from), "downloaded", json!(name));
    }
    send(path, &name, &headers).await
}

async fn unpack(State(app): State<Arc<App>>, headers: HeaderMap, body: Body) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let path = receive(&app, body, MAX_PACK).await?;
    reply(json!({"file": path.file_name().and_then(|name| name.to_str())}))
}

// ---------------------------------------------------------------- copies on another computer

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum CopiesDo {
    /// Where they go. It is tried at once, and kept when it works.
    Save(copies::Wanted),
    Off,
    /// Copies now what changed, and not only in the evening.
    Now,
    /// Asks the other computer what it has.
    There,
    Restore { file: String },
}

async fn copies_look(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    let user = signed_in(&app, &headers, Role::Engineer)?;
    reply(work(move || Ok(copies::look(&app.studio, user.role >= Role::Admin))).await?)
}

async fn copies_do(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    let (user, asked, from) = (signed_in(&app, &headers, Role::Engineer)?, read::<CopiesDo>(&body)?, address(&from));
    if matches!(asked, CopiesDo::Save(_) | CopiesDo::Off) {
        signed_in(&app, &headers, Role::Admin)?;
    }
    let here = Arc::new(());
    let alive = Arc::downgrade(&here);
    let job = work(move || {
        let (answer, did) = match asked {
            CopiesDo::Save(wanted) => (copies::save(&app.studio, wanted)?, Some(("copies_on", Value::Null))),
            CopiesDo::Off => (copies::off(&app.studio).map(|_| Value::Null)?, Some(("copies_off", Value::Null))),
            CopiesDo::Now => (copies::ask(&app.studio).map(|_| Value::Null)?, None),
            CopiesDo::There => (copies::there(&app.studio)?, None),
            CopiesDo::Restore { file } => {
                let answer = copies::restore(&app.studio, &file, &alive)?;
                let name = answer["name"].clone();
                (answer, (!name.is_null()).then_some(("copy_restored", name)))
            }
        };
        if let Some((what, about)) = did {
            app.activity.add(&user.name, &from, what, about);
        }
        Ok(answer)
    });
    patiently(Duration::from_secs(4), async move {
        let _here = here;
        job.await
    })
    .await
}

// ---------------------------------------------------------------- the library

fn sounds(app: &App) -> std::sync::MutexGuard<'_, Library> {
    app.library.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Tells the engine of which sounds the instrument of the keys and the kit of the band are made, when they are own ones.
pub fn furnish(app: &App) {
    let chosen = lock(&app.studio).chosen();
    let own = {
        let library = sounds(app);
        [0, 1].map(|slot| chosen[slot].as_ref().and_then(|id| library.own(id)))
    };
    lock(&app.studio).furnish(chosen, own);
}

async fn library_list(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    reply(work(move || Ok(sounds(&app).list())).await?)
}

async fn instruments(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    reply(work(move || Ok(sounds(&app).instruments())).await?)
}

/// What the file of an instrument for a KORG will hold.
async fn instrument_look(State(app): State<Arc<App>>, headers: HeaderMap, Part(id): Part<String>) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    reply(
        work(move || {
            let own = sounds(&app).own(&id).ok_or("not_found")?;
            Ok(formats::look(&own))
        })
        .await?,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForKorg {
    r#as: Format,
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    stereo: bool,
}

async fn instrument_file(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Part(id): Part<String>, Query(asked): Query<ForKorg>) -> Reply {
    let (user, from) = (signed_in(&app, &headers, Role::Engineer)?, address(&from));
    let (path, name) = work(move || {
        let own = sounds(&app).own(&id).ok_or("not_found")?;
        let ForKorg { r#as: format, name, model, stereo } = asked;
        if !formats::valid_name(&name) {
            return Err("bad_korg_name");
        }
        let (target, room) = {
            let studio = lock(&app.studio);
            (studio.incoming().join(disk::random(12)), studio.room())
        };
        // Two sides of 16 bits.
        if formats::look(&own).frames.iter().sum::<u64>() * 4 > room {
            return Err("disk_full");
        }
        let (most, ends) = korg::limits(&model)?;
        let how = How { format, name, stereo, most, ends };
        formats::write(&own, &how, &target)?;
        let name = format!("{}.{}", how.name, format.ending());
        app.activity.add(&user.name, &from, "downloaded", json!(name));
        Ok((target, name))
    })
    .await?;
    let reply = send(path.clone(), &name, &headers).await;
    // It is open already; the disk forgets it when the last byte was sent.
    let _ = tokio::fs::remove_file(path).await;
    reply
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum LibraryDo {
    Edit { id: String, about: library::About },
    Remove { id: String },
    /// Into the open song, as a track of its own.
    Use { id: String, at: i64 },
    /// And from the open song.
    Clip { track: u32, clip: u32 },
    /// The pitch of a sound: what its file says, or what is heard in it.
    Pitch { id: String },
    /// An instrument or a drum kit as it is now. Without a number it is a new one.
    Instrument { instrument: Instrument },
    RemoveInstrument { id: String },
}

async fn library_do(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    let asked: LibraryDo = read(&body)?;
    let least = if matches!(asked, LibraryDo::Use { .. }) { Role::Musician } else { Role::Engineer };
    let (user, from) = (signed_in(&app, &headers, least)?, address(&from));
    let answer = work(move || {
        let mut answer = json!({});
        let (what, name) = match asked {
            LibraryDo::Edit { id, about } => {
                sounds(&app).edit(&id, about)?;
                return Ok(answer);
            }
            LibraryDo::Remove { id } => ("library_removed", sounds(&app).remove(&id)?),
            LibraryDo::Pitch { id } => {
                let (path, item) = sounds(&app).file(&id)?;
                if !Library::is_sound(&item) {
                    return Err("bad_sound");
                }
                let (sound, marks) = sample::open(&path)?;
                // A few seconds are enough to hear it.
                let end = sound.frames().min(sound.rate as usize * 8);
                return Ok(json!({"pitch": marks.pitch.or_else(|| sample::pitch(&sound, 0, end).map(|pitch| pitch.round() as i32))}));
            }
            LibraryDo::Instrument { instrument } => {
                let new = instrument.id.is_empty();
                let kept = sounds(&app).keep_instrument(instrument)?;
                furnish(&app);
                answer = json!(kept);
                if !new {
                    return Ok(answer); // every change of a hand is kept, and that would fill the list
                }
                ("instrument_added", kept.name)
            }
            LibraryDo::RemoveInstrument { id } => {
                let name = sounds(&app).remove_instrument(&id)?;
                furnish(&app);
                ("instrument_removed", name)
            }
            LibraryDo::Use { id, at } => {
                let (path, item) = sounds(&app).file(&id)?;
                if !Library::is_sound(&item) {
                    return Err("bad_sound");
                }
                let title: String = item.about.name.chars().take(60).collect();
                studio::import(&app.studio, std::fs::File::open(path).map_err(|_| "file_missing")?, &item.kind, &title, None, at)?;
                ("imported", item.about.name)
            }
            LibraryDo::Clip { track, clip } => {
                let file = lock(&app.studio).incoming().join(disk::random(12));
                let item = studio::clip(&app.studio, track, clip, &file).and_then(|name| Library::look(&file, &format!("{name}.wav"))).and_then(|mut item| {
                    let mut library = sounds(&app);
                    item.about.name = library.free_name(&item.about.name);
                    library.add(&file, item)
                });
                let _ = std::fs::remove_file(&file);
                let item = item?;
                answer = json!(item);
                ("library_added", item.about.name)
            }
        };
        app.activity.add(&user.name, &from, what, json!(name));
        Ok(answer)
    })
    .await?;
    reply(answer)
}

/// To listen to it, or to keep it.
async fn library_file(State(app): State<Arc<App>>, headers: HeaderMap, Part(id): Part<String>) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    let (path, item) = work(move || sounds(&app).file(&id)).await?;
    send(path, &item.file, &headers).await
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn library_add(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Query(asked): Query<Named>, body: Body) -> Reply {
    let user = signed_in(&app, &headers, Role::Engineer)?;
    let file = receive(&app, body, MAX_FILE).await?;
    let from = address(&from);
    let item = work(move || {
        let result = Library::look(&file, &asked.name).and_then(|item| sounds(&app).add(&file, item));
        let _ = std::fs::remove_file(&file);
        let item = result?;
        app.activity.add(&user.name, &from, "library_added", json!(item.about.name));
        Ok(item)
    })
    .await?;
    reply(item)
}

// ---------------------------------------------------------------- a sound of the library, shaped

/// A sound of the library in memory.
pub struct Opened {
    id: String,
    sound: Sound,
    marks: Marks,
}

/// The page asks for the same sound many times, so the last one is kept.
fn opened(app: &App, id: &str) -> Result<(Arc<Opened>, library::Item), &'static str> {
    let mut last = app.sample.lock().unwrap_or_else(|broken| broken.into_inner());
    let (path, item) = sounds(app).file(id)?;
    if let Some(opened) = last.as_ref().filter(|opened| opened.id == id) {
        return Ok((opened.clone(), item));
    }
    if !Library::is_sound(&item) {
        return Err("bad_sound");
    }
    *last = None;
    let (sound, marks) = sample::open(&path)?;
    let opened = Arc::new(Opened { id: id.into(), sound, marks });
    *last = Some(opened.clone());
    Ok((opened, item))
}

/// Its samples, to draw them and to listen to it as it came.
async fn sample_open(State(app): State<Arc<App>>, headers: HeaderMap, Part(id): Part<String>) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let data = work(move || {
        let (opened, _) = opened(&app, &id)?;
        Ok(crate::wav::file(&opened.sound.sides, opened.sound.rate, 24, &opened.marks))
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], data).into_response())
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum SampleDo {
    /// As it will sound.
    Hear { shape: Shape },
    /// Finds where it can go round without being noticed.
    Round { shape: Shape },
    /// Finds its pitch, in the part that is not cut away. A drum has none.
    Pitch { shape: Shape },
    /// As a new sound of the library, beside the one that it was made of.
    Keep { shape: Shape, name: String },
    /// As a WAV file for a KORG.
    Korg { shape: Shape, name: String, model: String },
}

async fn sample_do(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Part(id): Part<String>, body: Bytes) -> Reply {
    let (user, asked, from) = (signed_in(&app, &headers, Role::Engineer)?, read::<SampleDo>(&body)?, address(&from));
    work(move || {
        let (opened, item) = opened(&app, &id)?;
        let sound = &opened.sound;
        let (SampleDo::Hear { shape } | SampleDo::Round { shape } | SampleDo::Pitch { shape } | SampleDo::Keep { shape, .. } | SampleDo::Korg { shape, .. }) = &asked;
        if !shape.valid(sound.frames()) {
            return Err("bad_request");
        }
        Ok(match &asked {
            SampleDo::Round { shape } => {
                let ((from, to), alike) = sample::smooth(sound, shape).ok_or("no_round")?;
                axum::Json(json!({"around": [from, to], "alike": alike})).into_response()
            }
            SampleDo::Pitch { shape } => {
                axum::Json(json!({"pitch": sample::pitch(sound, shape.start as usize, shape.end as usize).map(|pitch| pitch.round() as i32)})).into_response()
            }
            SampleDo::Hear { shape } => {
                let (made, marks) = sample::render(sound, shape);
                ([(header::CONTENT_TYPE, "audio/wav")], crate::wav::file(&made.sides, made.rate, 24, &marks)).into_response()
            }
            SampleDo::Korg { shape, name, model } => {
                if !formats::valid_name(name) {
                    return Err("bad_korg_name");
                }
                let (made, marks) = sample::render(sound, shape);
                let data = formats::one(made, marks, korg::limits(model)?.0);
                app.activity.add(&user.name, &from, "downloaded", json!(format!("{name}.wav")));
                ([(header::CONTENT_TYPE, "audio/wav")], data).into_response()
            }
            SampleDo::Keep { shape, name } => {
                let (made, marks) = sample::render(sound, shape);
                let data = crate::wav::file(&made.sides, made.rate, 24, &marks);
                let (file, room) = {
                    let studio = lock(&app.studio);
                    (studio.incoming().join(disk::random(12)), studio.room())
                };
                if data.len() as u64 > room {
                    return Err("disk_full");
                }
                let speed = (shape.cents as f64 / 1200.0).exp2();
                let result = std::fs::write(&file, data).map_err(|_| "disk_full").and_then(|_| Library::made(&file, &item, name, speed)).and_then(|item| sounds(&app).add(&file, item));
                let _ = std::fs::remove_file(&file);
                let item = result?;
                app.activity.add(&user.name, &from, "library_added", json!(item.about.name));
                axum::Json(item).into_response()
            }
        })
    })
    .await
}

// ---------------------------------------------------------------- the KORG

fn korgs(app: &App) -> std::sync::MutexGuard<'_, Korg> {
    app.korg.lock().unwrap_or_else(|broken| broken.into_inner())
}

async fn korg_list(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    reply(json!({"sets": work(move || Ok(korgs(&app).list())).await?, "models": korg::models(), "styles": crate::band::styles()}))
}

async fn korg_set(State(app): State<Arc<App>>, headers: HeaderMap, Part(id): Part<String>) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    reply(work(move || korgs(&app).about(&id)).await?)
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum KorgDo {
    Begin,
    Finish { id: String, name: String, model: String },
    Drop { id: String },
    Edit { id: String, name: String, model: String, note: String },
    Remove { id: String },
    Verify { id: String },
    Compare { one: String, two: String },
    Check { id: String, model: String },
    Preview { plan: Plan },
    Make { plan: Plan },
    /// A name in the letters that a KORG can show.
    Name { name: String },
}

async fn korg_do(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    signed_in(&app, &headers, Role::Preview)?;
    let asked: KorgDo = read(&body)?;
    let least = match asked {
        KorgDo::Verify { .. } | KorgDo::Compare { .. } | KorgDo::Check { .. } | KorgDo::Preview { .. } | KorgDo::Name { .. } => Role::Musician,
        KorgDo::Remove { .. } => Role::Admin,
        _ => Role::Engineer,
    };
    let (user, from, room) = (signed_in(&app, &headers, least)?, address(&from), lock(&app.studio).room());
    let answer = work(move || {
        let korg = korgs(&app);
        let note = |what: &str, name: &str| app.activity.add(&user.name, &from, what, json!(name));
        Ok(match asked {
            KorgDo::Begin => json!({"id": korg.begin()?}),
            KorgDo::Finish { id, name, model } => {
                let about = korg.finish(&id, &korg::title(&name), &model, "came", vec![])?;
                note("korg_backup", &about.name);
                json!({"id": about.id})
            }
            KorgDo::Drop { id } => {
                korg.drop_coming(&id);
                Value::Null
            }
            KorgDo::Edit { id, name, model, note } => {
                korg.edit(&id, &name, &model, &note)?;
                Value::Null
            }
            KorgDo::Remove { id } => {
                let name = korg.about(&id).map_or(id.clone(), |about| about.name);
                korg.remove(&id)?;
                note("korg_removed", &name);
                Value::Null
            }
            KorgDo::Verify { id } => json!({"changed": korg.verify(&id)?}),
            KorgDo::Compare { one, two } => korg.compare(&one, &two)?,
            KorgDo::Check { id, model } => json!({"notes": korg.check(&id, &model)?}),
            KorgDo::Preview { plan } => korg.preview(&plan)?,
            KorgDo::Name { name } => json!({"name": formats::latin(&name, 16)}),
            KorgDo::Make { plan } => {
                let about = korg.make(&plan, room)?;
                note("korg_made", &about.name);
                json!({"id": about.id})
            }
        })
    })
    .await?;
    reply(answer)
}

#[derive(Deserialize)]
struct KorgFile {
    id: String,
    path: String,
}

async fn korg_file(State(app): State<Arc<App>>, headers: HeaderMap, Query(asked): Query<KorgFile>, body: Body) -> Reply {
    signed_in(&app, &headers, Role::Engineer)?;
    let file = receive(&app, body, MAX_FILE).await?;
    work(move || {
        let result = korgs(&app).put(&asked.id, &asked.path, &file);
        let _ = std::fs::remove_file(&file);
        result
    })
    .await?;
    reply(json!({}))
}

#[derive(Deserialize)]
struct KorgZip {
    name: String,
    model: String,
}

async fn korg_unzip(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Query(asked): Query<KorgZip>, body: Body) -> Reply {
    let user = signed_in(&app, &headers, Role::Engineer)?;
    let file = receive(&app, body, MAX_FILE).await?;
    let (from, room) = (address(&from), lock(&app.studio).room());
    let ids = work(move || {
        let name = asked.name.strip_suffix(".zip").or(asked.name.strip_suffix(".ZIP")).unwrap_or(&asked.name);
        let result = korgs(&app).unzip(&file, name, &asked.model, room);
        let _ = std::fs::remove_file(&file);
        let sets = result?;
        sets.iter().for_each(|about| app.activity.add(&user.name, &from, "korg_backup", json!(about.name)));
        Ok(sets.into_iter().map(|about| about.id).collect::<Vec<_>>())
    })
    .await?;
    reply(json!({"ids": ids}))
}

async fn korg_zip(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, Part(id): Part<String>) -> Reply {
    let user = signed_in(&app, &headers, Role::Engineer)?;
    let from = address(&from);
    let (path, name) = work(move || {
        let packed = korgs(&app).zip(&id)?;
        app.activity.add(&user.name, &from, "downloaded", json!(packed.1));
        Ok(packed)
    })
    .await?;
    let reply = send(path.clone(), &name, &headers).await;
    // It is open already; the disk forgets it when the last byte was sent.
    let _ = tokio::fs::remove_file(path).await;
    reply
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Rhythm {
    /// A rhythm as a file for the KORG's "Import SMF". parts: every part in a file of its own, in a folder of this name.
    Write { style: Box<crate::band::Style>, parts: Option<String> },
    /// And from such a file, or any other with drums.
    Read { name: String, data: Vec<u8> },
    /// All the notes of a MIDI file, part after part, to change them.
    Open { data: Vec<u8> },
    /// The same of a rhythm of the studio.
    Notes { style: Box<crate::band::Style> },
    /// The first part, as it sounds here. silent: a bit for every channel that is not heard.
    Hear { score: Score, silent: u16 },
    /// As a new file of the library. from: the file that it was made of.
    Keep { score: Score, name: String, from: Option<String> },
    /// As a file for a KORG. apart: every part in a file of its own, in a folder of this name.
    Korg { score: Score, name: String, apart: bool },
}

async fn rhythm(State(app): State<Arc<App>>, from: Where, headers: HeaderMap, body: Bytes) -> Reply {
    signed_in(&app, &headers, Role::Musician)?;
    let asked = read::<Rhythm>(&body)?;
    let least = if matches!(asked, Rhythm::Keep { .. }) { Role::Engineer } else { Role::Musician };
    let (user, from) = (signed_in(&app, &headers, least)?, address(&from));
    let file = |kind: &'static str, data: Vec<u8>| ([(header::CONTENT_TYPE, kind)], data).into_response();
    let written = move |score: Score, how: &dyn Fn(&Score) -> Result<Vec<u8>, &'static str>| if score.valid() { how(&score) } else { Err("bad_request") };
    work(move || {
        Ok(match asked {
            Rhythm::Write { style, .. } | Rhythm::Notes { style } if !style.valid() => return Err("bad_request"),
            Rhythm::Write { style, parts: None } => file("audio/midi", crate::smf::from_style(&style)),
            Rhythm::Write { style, parts: Some(folder) } => file("application/zip", crate::smf::in_parts(&style, &formats::latin(&folder, 16)).map_err(|_| "internal")?),
            Rhythm::Read { name, data } => axum::Json(crate::smf::to_style(&data, &name)?).into_response(),
            Rhythm::Open { data } => axum::Json(score::open(&data)?).into_response(),
            Rhythm::Notes { style } => axum::Json(score::open(&crate::smf::from_style(&style))?).into_response(),
            Rhythm::Hear { score, silent } => file("audio/wav", written(score, &|score| {
                let (sound, marks) = score::hear(&score.parts[0], score.division, score.tempo, &[], silent, 48_000)?;
                Ok(crate::wav::file(&sound.sides, sound.rate, 24, &marks))
            })?),
            Rhythm::Korg { score, name, apart } => {
                let made = if apart { file("application/zip", written(score, &|score| score::in_parts(score, &formats::latin(&name, 16)))?) } else { file("audio/midi", written(score, &score::for_korg)?) };
                app.activity.add(&user.name, &from, "downloaded", json!(format!("{name}.{}", if apart { "zip" } else { "mid" })));
                made
            }
            Rhythm::Keep { score, name, from: source } => {
                let tempo = score.tempo as f64;
                let (data, came) = (written(score, &|score| Ok(score::write(score)))?, lock(&app.studio).incoming().join(disk::random(12)));
                let result = std::fs::write(&came, data).map_err(|_| "disk_full").and_then(|_| {
                    let mut library = sounds(&app);
                    let source = source.and_then(|id| library.file(&id).ok()).map(|(_, item)| item);
                    let item = Library::rhythm(&came, source.as_ref(), &name, tempo)?;
                    library.add(&came, item)
                });
                let _ = std::fs::remove_file(&came);
                let item = result?;
                app.activity.add(&user.name, &from, "library_added", json!(item.about.name));
                axum::Json(item).into_response()
            }
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_work_keeps_talking_and_ends_when_nobody_listens() {
        let quiet = Duration::from_millis(100);
        let after = |time, answer: Result<Value, Failed>| async move {
            tokio::time::sleep(quiet * time).await;
            answer
        };
        let text = async |answer: Reply| String::from_utf8(axum::body::to_bytes(answer.unwrap().into_body(), 1000).await.unwrap().to_vec()).unwrap();
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
            assert_eq!(text(patiently(quiet, after(0, Ok(json!({"size": 5})))).await).await, "{\"size\":5}");
            assert_eq!(patiently(quiet, after(0, Err(wrong("not_found")))).await.unwrap_err().0, StatusCode::NOT_FOUND);
            let long = text(patiently(quiet, after(8, Ok(json!({"size": 5})))).await).await;
            assert!(long.starts_with("  "), "{long:?}");
            assert_eq!(serde_json::from_str::<Value>(&long).unwrap(), json!({"size": 5}));
            assert_eq!(text(patiently(quiet, after(8, Err(wrong("damaged")))).await).await.trim(), "{\"error\":\"damaged\"}");

            let here = Arc::new(());
            let alive = Arc::downgrade(&here);
            let answer = patiently(quiet, async move {
                let _here = here;
                std::future::pending().await
            })
            .await;
            assert_eq!(alive.strong_count(), 1);
            drop(answer);
            assert_eq!(alive.strong_count(), 0);
        });
    }
}
