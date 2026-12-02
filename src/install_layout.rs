//! Resources that travel with an installed AutoScape (PLAN-018).
//!
//! A packaged build puts everything the executable reads next to it:
//!
//! ```text
//! <install>/auto-scape.exe
//! <install>/resources/release-manifest.json
//! <install>/resources/ase-m0/fixtures/…      Gallery samples (Counter, Clock)
//! <install>/resources/ui/013-todo/…          the Todo project and its tutorial
//! <install>/resources/ace-node-desktop/…     the prepared ACE provider
//! ```
//!
//! Without `resources/` the executable is a source build and keeps resolving
//! the pinned sibling checkouts. With it, nothing outside the install
//! directory is needed: the provider is loaded from its prepared cache and
//! no compiler is invoked.

use std::path::{Path, PathBuf};

pub const MANIFEST_FILE: &str = "release-manifest.json";

/// The source revision a packaged build was made from; `unknown` for a
/// build that did not record one.
pub const SOURCE_REV: &str = match option_env!("AUTOSCAPE_SOURCE_REV") {
    Some(rev) => rev,
    None => "unknown",
};

/// `<exe dir>/resources` of a packaged build.
pub fn install_resources() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?.join("resources");
    root.join(MANIFEST_FILE).is_file().then_some(root)
}

pub fn fixture_root(resources: &Path) -> PathBuf {
    resources.join("ase-m0").join("fixtures")
}

/// Resolves the Gallery fixture root with explicit precedence:
/// CLI `--fixture-root` > env `ASE_M0_TEXT_ROOT` > installed `resources/ase-m0/fixtures`.
pub fn resolve_fixture_root_precedence(
    cli: Option<PathBuf>,
    env_override: Option<String>,
    resources: Option<&Path>,
) -> Option<PathBuf> {
    cli.or_else(|| {
        env_override
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    })
    .or_else(|| resources.map(fixture_root))
}

pub fn todo_project(resources: &Path) -> PathBuf {
    resources.join("ui").join("013-todo")
}

/// The rustc a prepared provider cache was built with, from its build stamp.
pub fn provider_rustc(resources: &Path) -> Result<String, String> {
    let stamp = resources.join("ace-node-desktop").join("out").join("f0-build-stamp.txt");
    let text = std::fs::read_to_string(&stamp).map_err(|e| format!("read {}: {e}", stamp.display()))?;
    text.lines()
        .nth(2)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no rustc identity", stamp.display()))
}

/// Points the ACE provider at the cache shipped beside the executable and
/// names the rustc it was built with, so the provider is loaded instead of
/// compiled. Values already set in the environment win.
pub fn prepare_provider(resources: &Path) -> Result<(), String> {
    let rustc = provider_rustc(resources)?;
    if std::env::var_os("ACE_NODE_DESKTOP_ROOT").is_none() {
        std::env::set_var("ACE_NODE_DESKTOP_ROOT", resources.join("ace-node-desktop"));
    }
    if std::env::var_os("ACE_NODE_DESKTOP_PREPARED_RUSTC").is_none() {
        std::env::set_var("ACE_NODE_DESKTOP_PREPARED_RUSTC", rustc);
    }
    Ok(())
}

/// Applies an install layout found beside the executable. A cache without a
/// readable rustc identity is reported and left alone: the build then needs a
/// compiler on this machine, as a source build does.
pub fn install() -> Option<PathBuf> {
    let resources = install_resources()?;
    if let Err(error) = prepare_provider(&resources) {
        eprintln!("auto-scape: {error}");
    }
    Some(resources)
}

/// `auto-scape <version> (<revision>)`, as the installer and `--version` report it.
pub fn version_text() -> String {
    format!("auto-scape {} ({})", env!("CARGO_PKG_VERSION"), SOURCE_REV)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p018_provider_rustc_is_the_third_stamp_line() {
        let dir = tempfile::tempdir().unwrap();
        assert!(provider_rustc(dir.path()).is_err(), "a missing stamp is a named failure");
        let out = dir.path().join("ace-node-desktop/out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("f0-build-stamp.txt"), "digest\nshim\nrustc 1.98.0 (abc 2026-08-18)\n").unwrap();
        assert_eq!(provider_rustc(dir.path()).unwrap(), "rustc 1.98.0 (abc 2026-08-18)");
        std::fs::write(out.join("f0-build-stamp.txt"), "digest\nshim\n\n").unwrap();
        assert!(provider_rustc(dir.path()).is_err(), "an empty identity names no compiler");
    }

    #[test]
    fn p018_installed_paths_sit_under_resources() {
        let root = Path::new(r"D:\Apps\AutoScape\resources");
        assert_eq!(fixture_root(root), PathBuf::from(r"D:\Apps\AutoScape\resources\ase-m0\fixtures"));
        assert_eq!(todo_project(root), PathBuf::from(r"D:\Apps\AutoScape\resources\ui\013-todo"));
        assert!(version_text().starts_with("auto-scape "));
    }

    #[test]
    fn p018_fixture_root_precedence_prefers_cli_and_env_over_resources() {
        let res = Path::new(r"D:\Apps\AutoScape\resources");
        assert_eq!(
            resolve_fixture_root_precedence(
                Some(PathBuf::from(r"C:\cli")),
                Some(r"C:\env".to_string()),
                Some(res),
            ),
            Some(PathBuf::from(r"C:\cli"))
        );
        assert_eq!(
            resolve_fixture_root_precedence(None, Some(r"C:\env".to_string()), Some(res)),
            Some(PathBuf::from(r"C:\env"))
        );
        assert_eq!(
            resolve_fixture_root_precedence(None, Some("   ".to_string()), Some(res)),
            Some(PathBuf::from(r"D:\Apps\AutoScape\resources\ase-m0\fixtures"))
        );
        assert_eq!(resolve_fixture_root_precedence(None, None, None), None);
    }
}
