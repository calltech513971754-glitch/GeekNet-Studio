//! GeekNet Recording Studio. One program: the studio with its pages, the engine that it starts for the sound,
//! and a few commands for whoever stands at the computer.

mod activity;
mod band;
mod card;
#[cfg(unix)]
mod chain;
#[cfg(unix)]
mod clap;
mod copies;
mod disk;
mod dsp;
mod engine;
mod files;
#[cfg(unix)]
mod foreign;
mod formats;
mod instruments;
mod korg;
mod library;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
mod midi;
mod model;
mod pack;
mod pages;
mod plug;
#[cfg(unix)]
mod rack;
#[cfg(not(unix))]
#[path = "norack.rs"]
mod rack;
mod sample;
mod server;
mod share;
mod shelf;
mod smf;
mod studio;
mod tape;
mod tune;
mod users;
#[cfg(unix)]
mod vst3;
mod wav;
#[cfg(unix)]
mod wire;

use crate::copies::run_copies;
use crate::server::{App, VERSION, router};
use crate::studio::{Studio, lock, run_engine, run_shelf};
use crate::users::{Role, Users};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::error::Error;
use std::io::{BufRead, IsTerminal, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 8490;
/// No letters that look like others.
const LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

const HELP: &str = "geeknet-recording run [--open]        run the studio, and open it in a browser
geeknet-recording user NAME           create a user, or give a new password
geeknet-recording remove-user NAME    remove a user
geeknet-recording network on|off      let other computers of the network open it
geeknet-recording port NUMBER         choose the port, 1024 to 65535
geeknet-recording version

--data FOLDER                         where the projects and the settings are";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Net {
    network: bool,
    port: Option<u16>,
}

fn main() {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    let mut folder = data_folder();
    if let Some(at) = words.iter().position(|word| word == "--data") {
        if at + 1 >= words.len() {
            return stop("--data needs a folder");
        }
        folder = PathBuf::from(words.remove(at + 1));
        words.remove(at);
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["engine"] => {
            engine::main();
            Ok(())
        }
        #[cfg(unix)]
        ["plugs"] => {
            chain::main();
            Ok(())
        }
        #[cfg(unix)]
        ["try-plugs", kind, path, skip] => {
            let kind = if *kind == "clap" { plug::Kind::Clap } else { plug::Kind::Vst3 };
            chain::check(kind, Path::new(path), skip.parse().unwrap_or(0));
            Ok(())
        }
        ["run"] => run(&folder, false, &Default::default()),
        // Opened with a double click.
        #[cfg(target_os = "macos")]
        [] if mac::is_application() => mac::application(folder),
        [] | ["run", "--open"] => run(&folder, true, &Default::default()),
        ["user", name] => user(&folder, name),
        ["remove-user", name] => Users::load(&folder).map_err(Into::into).and_then(|users| users.remove(name).map_err(explain)),
        ["network", state @ ("on" | "off")] => change(&folder, |net| net.network = *state == "on"),
        ["port", number] => match number.parse() {
            Ok(number @ 1024..) => change(&folder, |net| net.port = Some(number)),
            _ => Err("The port is a number from 1024 to 65535.".into()),
        },
        ["version" | "--version"] => {
            println!("{VERSION}");
            Ok(())
        }
        _ => {
            println!("{HELP}");
            Ok(())
        }
    };
    if let Err(error) = done {
        stop(&error.to_string());
    }
}

fn stop(why: &str) {
    eprintln!("{why}");
    std::process::exit(1);
}

fn explain(code: &'static str) -> Box<dyn Error> {
    match code {
        "bad_name" => "A name has 2 to 32 letters or digits.",
        "short_password" => "The password needs at least 10 characters.",
        "last_admin" => "This is the only administrator. Create another one first.",
        "not_found" => "There is no such user.",
        code => code,
    }
    .into()
}

/// systemd names the folder of a service; for a person it is in their own home.
fn data_folder() -> PathBuf {
    let named = ["GEEKNET_RECORDING_DATA", "STATE_DIRECTORY"].iter().find_map(std::env::var_os);
    named.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("GeekNet Recording"))
}

fn known(folder: &Path) -> std::io::Result<Net> {
    Ok(disk::read_json(&folder.join("server.json"))?.unwrap_or_default())
}

fn change(folder: &Path, change: impl FnOnce(&mut Net)) -> Result<(), Box<dyn Error>> {
    disk::private_folder(folder)?;
    let mut net = known(folder)?;
    change(&mut net);
    disk::write_json(&folder.join("server.json"), &net)?;
    println!("Saved. It counts from the next start of the studio.");
    Ok(())
}

fn ask_quietly(question: &str) -> std::io::Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let hidden = std::io::stdin().is_terminal() && Command::new("stty").arg("-echo").status().is_ok_and(|status| status.success());
    let mut answer = String::new();
    let read = std::io::stdin().lock().read_line(&mut answer);
    if hidden {
        let _ = Command::new("stty").arg("echo").status();
        println!();
    }
    read?;
    Ok(answer.trim_end_matches(['\r', '\n']).to_string())
}

fn user(folder: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    disk::private_folder(folder)?;
    let users = Users::load(folder)?;
    let password = ask_quietly("Password, at least 10 characters: ")?;
    if password != ask_quietly("The same password again: ")? {
        return Err("The passwords are not the same.".into());
    }
    let known = users.list().iter().any(|user| user["name"].as_str().is_some_and(|known| known.eq_ignore_ascii_case(name)));
    let (result, what) = if known { (users.reset(name, &password), "user_reset") } else { (users.add(name, &password, Role::Admin), "user_added") };
    result.map_err(explain)?;
    activity::Activity::new(folder).add("", "", what, json!(name));
    println!("Saved. The second step of the sign-in is set up at the next sign-in.");
    Ok(())
}

/// A certificate of its own, so that nobody on the network can listen in.
fn certificate(folder: &Path, names: &[String]) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    let (certificate, key) = (folder.join("tls.crt"), folder.join("tls.key"));
    if !certificate.exists() || !key.exists() {
        let mut about = rcgen::CertificateParams::new(names.to_vec())?;
        about.distinguished_name.push(rcgen::DnType::CommonName, "geeknet-recording");
        about.not_before = rcgen::date_time_ymd(2026, 1, 1);
        about.not_after = rcgen::date_time_ymd(2046, 1, 1);
        let pair = rcgen::KeyPair::generate()?;
        disk::write(&key, pair.serialize_pem().as_bytes())?;
        disk::write(&certificate, about.self_signed(&pair)?.pem().as_bytes())?;
    }
    Ok((certificate, key))
}

/// Where the studio is, and the code for the first administrator until there is one.
#[derive(Clone, Debug, PartialEq)]
struct Door {
    network: bool,
    port: u16,
    code: Option<String>,
}

impl Door {
    fn here(&self) -> String {
        format!("{}://localhost:{}", if self.network { "https" } else { "http" }, self.port)
    }

    /// The code as it is easy to read.
    fn code(&self) -> Option<String> {
        self.code.as_ref().map(|code| format!("{}-{}", &code[..4], &code[4..]))
    }
}

/// What whoever sits at this computer sees of a running studio, and can do to it from there.
#[derive(Default)]
struct Front {
    door: Mutex<Option<Door>>,
    again: tokio::sync::Notify, // the network was switched on or off
    refused: Mutex<Option<String>>, // why that could not be done
    studio: std::sync::OnceLock<studio::Shared>,
}

impl Front {
    fn door(&self) -> Option<Door> {
        self.door.lock().unwrap_or_else(|broken| broken.into_inner()).clone()
    }

    fn show(&self, door: Door) {
        show_on_console(&door);
        *self.door.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(door);
    }
}

/// What the computer's own screen says above the login line. The login screen fills in \4.
fn show_on_console(door: &Door) {
    let Some(folder) = std::env::var_os("RUNTIME_DIRECTORY") else { return };
    let mut text = String::from("\nGeekNet Recording Studio\n");
    if door.network {
        text += &format!("Open in a browser on this network:  https://\\4:{}\n", door.port);
    }
    if let Some(code) = door.code() {
        text += &format!("Setup code:  {code}\n");
    }
    let path = PathBuf::from(folder).join("console.issue");
    if std::fs::write(&path, text + "\n").is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
        }
    }
}

/// The chosen port; or, when nobody chose one and it is taken, one of the next.
fn listen(net: &Net) -> std::io::Result<std::net::TcpListener> {
    let on = |port: u16| std::net::TcpListener::bind(SocketAddr::from((if net.network { [0, 0, 0, 0] } else { [127, 0, 0, 1] }, port)));
    match net.port {
        Some(port) => on(port),
        None => on(PORT).or_else(|error| (PORT + 1..PORT + 10).find_map(|port| on(port).ok()).ok_or(error)),
    }
}

fn run(folder: &Path, open: bool, front: &Arc<Front>) -> Result<(), Box<dyn Error>> {
    disk::private_folder(folder)?;
    let _alone = alone(folder)?;
    let net = known(folder)?;
    let host = sysinfo::System::host_name().unwrap_or_default();
    let names: Vec<String> = [host.clone(), format!("{host}.local"), "localhost".into()].into_iter().filter(|name| !name.is_empty() && !name.starts_with('.')).collect();
    let users = Users::load(folder)?;
    let code: Option<String> = users.none().then(|| disk::random_bytes::<8>().iter().map(|byte| LETTERS[*byte as usize % LETTERS.len()] as char).collect());
    let studio = Arc::new(Mutex::new(Studio::load(folder)?));
    let korg = korg::Korg::load(&folder.join("korg"))?;
    let library = library::Library::load(&folder.join("library"))?;
    let listener = listen(&net)?;
    let door = Door { network: net.network, port: listener.local_addr()?.port(), code: code.clone() };
    let here = door.here();
    println!("GeekNet Recording Studio {VERSION}: {here}");
    if let Some(code) = door.code() {
        println!("Setup code: {code}");
    }
    front.show(door);
    let _ = front.studio.set(studio.clone());
    let done = front.clone();
    let app = Arc::new(App {
        studio: studio.clone(),
        users,
        korg: Mutex::new(korg),
        library: Mutex::new(library),
        voices: Default::default(),
        sample: Default::default(),
        activity: activity::Activity::new(folder),
        tls: net.network.into(),
        setup: Mutex::new(code),
        setup_done: Box::new(move || done.door().into_iter().for_each(|door| done.show(Door { code: None, ..door }))),
        names,
    });
    server::furnish(&app);
    run_engine(&studio, std::env::current_exe()?);
    run_shelf(&studio, std::env::current_exe()?);
    run_copies(&studio);
    look_after(&studio, folder);
    if open {
        #[cfg(target_os = "macos")]
        let _ = Command::new("open").arg(&here).spawn();
        #[cfg(not(target_os = "macos"))]
        let _ = Command::new("xdg-open").arg(&here).spawn();
    }
    let ended = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?.block_on(answer(app, listener, folder, front));
    Studio::close(&studio);
    ended
}

/// Two studios on one folder would write over each other.
fn alone(folder: &Path) -> Result<std::fs::File, Box<dyn Error>> {
    let file = std::fs::File::create(folder.join("running"))?;
    file.try_lock().map_err(|_| ALREADY)?;
    Ok(file)
}

const ALREADY: &str = "The studio is running already.";

/// Answers until the studio is asked to stop. When the network is switched on or off meanwhile, it goes on answering
/// there. Nothing else of the studio notices, and a recording runs on.
async fn answer(app: Arc<App>, mut listener: std::net::TcpListener, folder: &Path, front: &Front) -> Result<(), Box<dyn Error>> {
    let port = listener.local_addr()?.port();
    let locks = |network: bool| if network { certificate(folder, &app.names).map(Some) } else { Ok(None) };
    let there = |net: Net| -> Result<_, Box<dyn Error>> { Ok((listen(&Net { port: Some(port), ..net })?, locks(net.network)?)) };
    let mut tls = locks(app.tls.load(Relaxed))?;
    let mut stop = std::pin::pin!(asked_to_stop());
    loop {
        listener.set_nonblocking(true)?;
        let handle = axum_server::Handle::new();
        let mut serving = std::pin::pin!(serve(app.clone(), listener, tls.clone(), handle.clone()));
        let again = tokio::select! {
            done = &mut serving => return done,
            _ = &mut stop => false,
            _ = front.again.notified() => true,
        };
        handle.graceful_shutdown(Some(Duration::from_secs(1)));
        serving.await?;
        if !again {
            return Ok(());
        }
        (listener, tls) = match known(folder).map_err(Into::into).and_then(there) {
            Ok(found) => found,
            Err(error) => {
                *front.refused.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(error.to_string());
                there(Net { network: tls.is_some(), port: None })?
            }
        };
        app.tls.store(tls.is_some(), Relaxed);
        front.door().into_iter().for_each(|door| front.show(Door { network: tls.is_some(), ..door }));
    }
}

async fn serve(app: Arc<App>, listener: std::net::TcpListener, tls: Option<(PathBuf, PathBuf)>, handle: axum_server::Handle<SocketAddr>) -> Result<(), Box<dyn Error>> {
    let service = router(app).into_make_service_with_connect_info::<SocketAddr>();
    // Whoever connects and says nothing does not keep a place.
    let patience = Duration::from_secs(20);
    match tls {
        Some((certificate, key)) => {
            #[allow(deprecated)] // the newer one needs a C compiler, and brings nothing inside a home network
            let _ = rustls::crypto::ring::default_provider().install_default();
            let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(certificate, key).await?;
            // Only HTTP/1.1, which has the header that says how the studio was called, and the socket for the meters.
            let mut one = (*config.get_inner()).clone();
            one.alpn_protocols = vec![b"http/1.1".to_vec()];
            config.reload_from_config(Arc::new(one));
            let mut server = axum_server::from_tcp_rustls(listener, config)?.handle(handle);
            server.http_builder().http1().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(patience);
            server.serve(service).await?;
        }
        None => {
            let mut server = axum_server::from_tcp(listener)?.handle(handle);
            server.http_builder().http1().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(patience);
            server.serve(service).await?;
        }
    }
    Ok(())
}

async fn asked_to_stop() {
    #[cfg(unix)]
    if let Ok(mut ended) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = ended.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Saves what was changed, and watches the computer.
fn look_after(studio: &studio::Shared, folder: &Path) {
    let saving = studio.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            lock(&saving).save();
        }
    });
    let (studio, folder) = (studio.clone(), folder.canonicalize().unwrap_or(folder.to_path_buf()));
    std::thread::spawn(move || {
        let (mut system, mut disks) = (sysinfo::System::new(), sysinfo::Disks::new_with_refreshed_list());
        loop {
            system.refresh_cpu_usage();
            system.refresh_memory();
            disks.refresh(true);
            let disk = disks.iter().filter(|disk| folder.starts_with(disk.mount_point())).max_by_key(|disk| disk.mount_point().as_os_str().len());
            let (free, size) = disk.map_or((u64::MAX, 0), |disk| (disk.available_space(), disk.total_space()));
            let computer = json!({
                "processor": system.global_cpu_usage().round(),
                "memory": if system.total_memory() > 0 { (system.used_memory() * 100 / system.total_memory()) as u32 } else { 0 },
                "free": if size > 0 { json!(free) } else { json!(null) },
                "size": size,
            });
            lock(&studio).tend(computer, if size > 0 { free } else { u64::MAX });
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
