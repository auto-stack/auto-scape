use std::path::PathBuf;
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
    {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_bin = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(&kits_bin).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=assets/autoscape.ico");
    println!("cargo:rerun-if-changed=assets/autoscape.rc");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // The desktop client runs ACE on the main thread, as does auto-ui-tool.
    const STACK_SIZE: usize = 64 * 1024 * 1024;
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => {
            println!("cargo:rustc-link-arg-bin=auto-scape=/STACK:{STACK_SIZE}");
            if let Some(rc) = find_rc_exe() {
                if let Ok(out_dir) = std::env::var("OUT_DIR") {
                    let res_path = PathBuf::from(&out_dir).join("autoscape.res");
                    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
                    let rc_path = PathBuf::from(manifest_dir).join("assets").join("autoscape.rc");
                    if rc_path.is_file() {
                        let status = Command::new(rc)
                            .arg("/nologo")
                            .arg("/fo")
                            .arg(&res_path)
                            .arg(&rc_path)
                            .status();
                        if status.is_ok_and(|s| s.success()) && res_path.is_file() {
                            println!("cargo:rustc-link-arg-bin=auto-scape={}", res_path.display());
                        }
                    }
                }
            }
        }
        Ok("gnu") => println!("cargo:rustc-link-arg-bin=auto-scape=-Wl,--stack,{STACK_SIZE}"),
        _ => {}
    }
}
