use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(paths) = env::var("PATH") {
        for dir in env::split_paths(&paths) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(pf86) = env::var("ProgramFiles(x86)") {
        let kits_bin = Path::new(&pf86).join("Windows Kits").join("10").join("bin");
        if let Ok(entries) = std::fs::read_dir(kits_bin) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("x64").join("rc.exe"))
                .filter(|p| p.is_file())
                .collect();
            versions.sort();
            if let Some(latest) = versions.pop() {
                return Some(latest);
            }
        }
    }
    None
}

fn main() {
    slint_build::compile("ui/app.slint").unwrap();

    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/icon_64.png");
    println!("cargo:rerun-if-changed=assets/icon_32.bgra");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let rc = find_rc_exe().expect("rc.exe not found in PATH or Windows Kits 10");
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
        let res_path = out_dir.join("app.res");
        let status = Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg("assets/app.rc")
            .status()
            .expect("Failed to execute rc.exe");
        assert!(status.success(), "rc.exe failed compiling assets/app.rc");
        println!(
            "cargo:rustc-link-arg-bin=ytmusic-lite={}",
            res_path.display()
        );
    }
}
