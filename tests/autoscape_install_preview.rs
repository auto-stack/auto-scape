//! PLAN-018 Windows 可安装预览版：安装载荷在没有开发工具的路径上运行。
//!
//! 把 exe 与它随包携带的资源放进一个目录，清掉 PATH 里的 Rust/Git 和 provider
//! 环境变量后启动。有 `resources/` 时 Gallery、Todo 与教程都从安装目录读，
//! provider 直接加载已编译的缓存；没有 `resources/` 时同一台机器需要编译器。
//! 启动前按应用 README 预构建 ui980 provider（`auto-scape.exe --prep-only`）。

#![cfg(windows)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

fn source_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut bytes = 0;
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            bytes += copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
            bytes += entry.metadata()?.len();
        }
    }
    Ok(bytes)
}

/// An install directory holding the executable, with or without its resources.
/// It sits on the build's own volume so the large executable is linked, not copied.
fn stage(tag: &str, with_resources: bool) -> (tempfile::TempDir, PathBuf) {
    let staging = source_root().join("target/preview-staging");
    std::fs::create_dir_all(&staging).unwrap();
    let tmp = tempfile::Builder::new().prefix(&format!("p018-{tag}-")).tempdir_in(&staging).unwrap();
    let install = tmp.path().join("AutoScape");
    let resources = install.join("resources");
    std::fs::create_dir_all(&resources).unwrap();
    let built = source_root().join("target");
    let provider = built.join("ace-node-desktop/out/f0_text_provider.dll");
    assert!(
        provider.is_file(),
        "prepared provider missing at {}: run `auto-scape.exe --prep-only` before the tests",
        provider.display()
    );
    std::fs::hard_link(built.join("debug/auto-scape.exe"), install.join("auto-scape.exe")).unwrap();
    if with_resources {
        let source = source_root();
        copy_tree(&source.join("../auto-lang/experimental/ase-m0/fixtures"), &resources.join("ase-m0/fixtures")).unwrap();
        copy_tree(&source.join("../auto-ui/examples/ui/013-todo"), &resources.join("ui/013-todo")).unwrap();
        copy_tree(&built.join("ace-node-desktop"), &resources.join("ace-node-desktop")).unwrap();
        std::fs::write(
            resources.join("release-manifest.json"),
            serde_json::to_vec_pretty(&serde_json::json!({ "app": "auto-scape", "purpose": "test staging" })).unwrap(),
        )
        .unwrap();
    }
    (tmp, install)
}

/// Runs the staged executable the way a user's machine would: no Rust, Git or
/// MSVC on the PATH, and no provider variables from the developer's shell.
fn run(install: &Path, home: &Path, script: &str) -> (std::process::Output, Value) {
    let evidence = home.join("evidence.json");
    std::fs::create_dir_all(home).unwrap();
    let output = Command::new(install.join("auto-scape.exe"))
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(home.join("config"))
        .arg("--evidence")
        .arg(&evidence)
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg("20000")
        .arg("--min-frames")
        .arg("4")
        .arg("--exit-on-script")
        .env("PATH", r"C:\Windows\System32;C:\Windows")
        .env_remove("ACE_NODE_DESKTOP_PREPARED_RUSTC")
        .env_remove("ACE_NODE_DESKTOP_ROOT")
        .env_remove("AC741_RUSTC")
        .env_remove("ASE_M0_TEXT_ROOT")
        .env_remove("AUTOSCAPE_HOME")
        .current_dir(home)
        .output()
        .expect("start the staged auto-scape");
    let json: Value = serde_json::from_slice(&std::fs::read(&evidence).unwrap_or_default()).unwrap_or(Value::Null);
    (output, json)
}

/// Addresses that actually opened; a refused commit is recorded too, but is no opening.
fn commits(evidence: &Value) -> Vec<String> {
    evidence["before_window_close"]["nav_log"]
        .as_array()
        .map(|log| {
            log.iter()
                .filter(|e| e["action"] == "commit" && e["outcome"].as_str().is_some_and(|o| o.starts_with("committed")))
                .map(|e| e["address"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn nav_text(evidence: &Value) -> String {
    evidence["before_window_close"]["nav_log"].to_string()
}

#[test]
fn p018_v01_payload_runs_gallery_and_todo_without_a_toolchain() {
    let t0 = Instant::now();
    let (tmp, install) = stage("payload", true);
    let home = tmp.path().join("home");
    let (output, evidence) = run(
        &install,
        &home,
        "1:open:Counter,3:open:Todo,5:tutorial:auto.demo.todo",
    );
    let before = &evidence["before_window_close"];
    assert!(
        output.status.success(),
        "exit {:?}\nstderr: {}\nevidence: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
        serde_json::to_string(&before["nav_log"]).unwrap_or_default()
    );
    assert_eq!(
        commits(&evidence),
        ["app://auto.demo.counter/", "app://auto.demo.todo/"],
        "{:?}",
        before["nav_log"]
    );
    let preview = &before["tabs"][0]["preview"];
    assert_eq!(preview["path"], "README.md", "the Todo tutorial comes from the payload");
    // Everything was read from the install directory, not from a source checkout.
    // The host reports canonical paths, which Windows writes with a `\\?\` prefix.
    let plain = |value: &str| value.strip_prefix("\\\\?\\").unwrap_or(value).to_owned();
    let install_plain = plain(&install.to_string_lossy());
    let starts_with_install =
        |key: &str| before[key].as_str().is_some_and(|value| Path::new(&plain(value)).starts_with(&install_plain));
    assert!(starts_with_install("fixture_root"), "{}", before["fixture_root"]);
    assert!(starts_with_install("todo_project"), "{}", before["todo_project"]);
    assert_eq!(
        evidence["app"]["resources"].as_str().map(Path::new),
        Some(install.join("resources").as_path())
    );
    assert!(before["errors"].as_array().is_none_or(|e| e.is_empty()), "{}", before["errors"]);
    eprintln!("p018_v01_payload elapsed: {:.2}s", t0.elapsed().as_secs_f64());
    assert!(t0.elapsed().as_secs_f64() <= 10.0, "{:.2}s", t0.elapsed().as_secs_f64());
}

/// Control: the same machine, the same executable and no compiler on the PATH,
/// but no resources beside the executable. Todo is an `.at` package and needs
/// the ACE provider; without the shipped cache it must be compiled, which
/// cannot happen here. Counter and Clock are no control: they are compiled
/// into the executable.
#[test]
fn p018_v01_without_resources_todo_needs_a_compiler() {
    let t0 = Instant::now();
    let (tmp, install) = stage("control", false);
    let home = tmp.path().join("home");
    let (output, evidence) = run(&install, &home, "1:open:Todo");
    assert!(
        output.status.success() || output.status.code() == Some(3),
        "exit {:?}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let committed = commits(&evidence);
    assert!(
        !committed.iter().any(|a| a.contains("todo")),
        "Todo opened without a compiler or a shipped provider: {committed:?}; nav: {}",
        nav_text(&evidence)
    );
    // The refusal names the missing compiler: that is what the payload avoids.
    assert!(nav_text(&evidence).contains("rustc"), "{}", nav_text(&evidence));
    assert!(evidence["app"]["resources"].is_null());
    eprintln!("p018_v01_control elapsed: {:.2}s", t0.elapsed().as_secs_f64());
    assert!(t0.elapsed().as_secs_f64() <= 10.0, "{:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p018_v01_version_names_the_build() {
    let output = Command::new(env!("CARGO_BIN_EXE_auto-scape"))
        .arg("--version")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    assert!(output.status.success(), "{text}");
    assert!(text.starts_with(&format!("auto-scape {} ", env!("CARGO_PKG_VERSION"))), "{text}");
}
