//! What the compiler does not do by itself.
use std::path::{Path, PathBuf};
use std::{env, fs, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match asked("CARGO_CFG_TARGET_OS").as_str() {
        "macos" if asked("CARGO_CFG_TARGET_ARCH") == "x86_64" => for_lame(),
        "windows" => for_windows(),
        _ => {}
    }
}

fn asked(name: &str) -> String {
    env::var(name).unwrap_or_default()
}

/// LAME asks an Intel processor what it can do, with a function of the C compiler's own library. Rust leaves that library
/// out on a Mac, so it is named here.
fn for_lame() {
    let told = Command::new("clang").arg("--print-search-dirs").output().map(|told| told.stdout).unwrap_or_default();
    let told = String::from_utf8_lossy(&told);
    let folders = told.lines().find_map(|line| line.strip_prefix("libraries: =")).unwrap_or_default();
    let mut folders = folders.split(':').map(|folder| format!("{folder}/lib/darwin"));
    if let Some(folder) = folders.find(|folder| Path::new(folder).join("libclang_rt.osx.a").is_file()) {
        println!("cargo:rustc-link-search=native={folder}");
        println!("cargo:rustc-link-lib=clang_rt.osx");
    }
}

/// Puts the picture, the name and the wishes of the program into it, with the tool that every compiler for Windows has.
fn for_windows() {
    println!("cargo:rerun-if-changed=windows");
    let (folder, out) = (Path::new(&asked("CARGO_MANIFEST_DIR")).join("windows"), PathBuf::from(asked("OUT_DIR")));
    let (version, text) = (asked("CARGO_PKG_VERSION"), fs::read_to_string(folder.join("app.rc")).expect("windows/app.rc"));
    let source = out.join("app.rc");
    fs::write(&source, text.replace("NUMBERS", &format!("{},0", version.replace('.', ","))).replace("VERSION\"", &format!("{version}\""))).expect("app.rc");
    let gnu = asked("CARGO_CFG_TARGET_ENV") == "gnu";
    let made = out.join(if gnu { "app.o" } else { "app.res" });
    let mut tool = if gnu {
        let mut tool = Command::new("x86_64-w64-mingw32-windres");
        tool.args(["-O", "coff", "-I"]).arg(&folder).arg("-o").arg(&made);
        tool
    } else {
        let mut tool = Command::new(newest_rc().unwrap_or("rc.exe".into()));
        tool.args(["/nologo", "/i"]).arg(&folder).arg("/fo").arg(&made);
        tool
    };
    match tool.arg(&source).status() {
        Ok(done) if done.success() => println!("cargo:rustc-link-arg={}", made.display()),
        // Whoever only looks whether the code is right needs no such tool. The program would not start without this.
        Err(_) if !cfg!(windows) => println!("cargo:warning=There is no tool here that puts the picture and the name into a program for Windows."),
        failed => panic!("app.rc: {failed:?}"),
    }
}

/// It is in the Windows SDK, in a folder for each version.
fn newest_rc() -> Option<PathBuf> {
    let versions = fs::read_dir(Path::new(&env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin")).ok()?;
    versions.flatten().map(|version| version.path().join(r"x64\rc.exe")).filter(|tool| tool.is_file()).max()
}
