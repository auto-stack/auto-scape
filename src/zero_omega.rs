//! AutoScape keeps the APE commands and browser-specific policy application.
//! The profile file, evaluator and PAC compiler are shared with AutoGet.

pub use auto_omega::*;

use crate::proxy_manager::{ProxyManager, ProxyPolicyOwner};

pub(crate) fn controls_policy(manager: &ProxyManager) -> bool {
    match manager.owner() {
        ProxyPolicyOwner::ApePlugin(id) => id == ZERO_OMEGA_PLUGIN_ID,
        ProxyPolicyOwner::Builtin => matches!(
            manager.active_policy(),
            ProxyConfig::PacScript { label, .. } if label.starts_with("ZeroOmega(")
        ),
    }
}

/// The browser stores a compiled PAC in proxy.json. Recompile the shared file
/// on startup without taking over another plugin's policy or re-enabling a
/// disabled browser. Reuse the cache (including its revision) when unchanged.
pub(crate) fn refresh_browser_policy(
    manager: &mut ProxyManager,
    store: &OmegaStore,
    has_cache: bool,
) -> Result<(), String> {
    if !manager.is_enabled() || (has_cache && !controls_policy(manager)) {
        return Ok(());
    }
    if !store.is_enabled() {
        manager.set_enabled(false)?;
        return Ok(());
    }
    let policy = store.compile_profile_to_proxy_config(store.active_profile())?;
    if manager.active_policy() != &policy {
        match manager.owner() {
            ProxyPolicyOwner::ApePlugin(_) => {
                manager.apply_from_plugin(ZERO_OMEGA_PLUGIN_ID, policy)?
            }
            ProxyPolicyOwner::Builtin => manager.apply_builtin(policy)?,
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_shared_rules_only_for_active_omega_owner() {
        let dir = tempfile::tempdir().unwrap();
        let root = || dir.path().to_path_buf();
        let mut store = OmegaStore::open(root());
        store.set_active_profile("auto_switch").unwrap();
        let mut initial = ProxyManager::open(root());
        let original = store
            .compile_profile_to_proxy_config("auto_switch")
            .unwrap();
        initial
            .apply_from_plugin(ZERO_OMEGA_PLUGIN_ID, original.clone())
            .unwrap();
        drop(initial);

        store
            .quick_add_host_rule("auto_switch", "example.test", "proxy")
            .unwrap();
        let mut manager = ProxyManager::open(root());
        let previous_revision = manager.revision();
        refresh_browser_policy(&mut manager, &store, true).unwrap();
        assert_eq!(
            manager.owner(),
            &ProxyPolicyOwner::ApePlugin(ZERO_OMEGA_PLUGIN_ID.into())
        );
        assert_ne!(manager.active_policy(), &original);
        assert_eq!(manager.revision(), previous_revision + 1);
        refresh_browser_policy(&mut manager, &store, true).unwrap();
        assert_eq!(manager.revision(), previous_revision + 1);

        manager.set_enabled(false).unwrap();
        store.set_active_profile("direct").unwrap();
        refresh_browser_policy(&mut manager, &store, true).unwrap();
        assert!(!manager.is_enabled());
        assert!(matches!(
            manager.active_policy(),
            ProxyConfig::PacScript { .. }
        ));

        manager
            .apply_from_plugin("another.plugin", original.clone())
            .unwrap();
        refresh_browser_policy(&mut manager, &store, true).unwrap();
        assert_eq!(manager.active_policy(), &original);
        assert_eq!(
            manager.owner(),
            &ProxyPolicyOwner::ApePlugin("another.plugin".into())
        );
    }
}
