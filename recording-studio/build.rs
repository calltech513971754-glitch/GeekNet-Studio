//! LAME asks an Intel processor what it can do, with a function of the C compiler's own library. Rust leaves that library
//! out on a Mac, so it is named here.
use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = |name| env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "macos" || target("CARGO_CFG_TARGET_ARCH") != "x86_64" {
        return;
    }
    let told = Command::new("clang").arg("--print-search-dirs").output().map(|told| told.stdout).unwrap_or_default();
    let told = String::from_utf8_lossy(&told);
    let folders = told.lines().find_map(|line| line.strip_prefix("libraries: =")).unwrap_or_default();
    let mut folders = folders.split(':').map(|folder| format!("{folder}/lib/darwin"));
    if let Some(folder) = folders.find(|folder| Path::new(folder).join("libclang_rt.osx.a").is_file()) {
        println!("cargo:rustc-link-search=native={folder}");
        println!("cargo:rustc-link-lib=clang_rt.osx");
    }
}
