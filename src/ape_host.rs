//! AutoScape APE Host (PLAN-021, Phase 1):
//!
//! - Layer 1 (Plugin Package): `ApeHostSdk` bound to `host_id = "autoscape"` and
//!   `ExtensionRegistry::autoscape_default()`, plus per-plugin persistent settings.
//! - Layer 2 (Execution Session): Background worker thread executing `EditorTabCodeRunner`
//!   (`ace-av-core` AV/ABC sandbox with `EditorTabExecConfig` budgets & `CancelFlag`).
//!   The UI thread never runs plugin logic or shares raw pointers with AV.
//! - Layer 3 (View Instance): `EditorTabManager` managing independent `tab_id` instances,
//!   monotonic `request_gen` staleness filtering, single-tab reclamation, and `last_good_view`
//!   preservation on fault/over-budget.

use auto_ape::{
    derive_settings_form, validate_and_persist_setting, validate_editor_tab_permissions,
    validate_tab_descriptor, ApeHostSdk, Catalog, Contribution, EditorTabCodeRunner,
    EditorTabExecConfig, EditorTabManager, EditorTabReply, EditorTabRequest, EditorTabViewSnapshot,
    Error as ApeError, ExtensionRegistry, HostMetricsSnapshot, Package, Payload, TabDescriptor,
    UiNode, UI_EDITOR_TAB_POINT,
};
use auto_ui_runtime::ui::View;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::Instant;

pub const CAP_BROWSER_PROXY: &str = "browser.proxy";
pub const CAP_BROWSER_DEVTOOLS: &str = "browser.devtools";
pub const CAP_BROWSER_NET_REQUEST: &str = crate::net_request::CAP_BROWSER_NET_REQUEST;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApeExecutionTier {
    Tier1InProcess,
    Tier2ExtensionHostProcess,
}

#[derive(Clone, Debug)]
pub struct CommittedTabUpdate {
    pub tab_id: String,
    pub plugin_id: String,
    pub host_action: Option<serde_json::Value>,
}

enum WorkerCmd {
    Run {
        tab_id: String,
        req_gen: u64,
        plugin_id: String,
        runner: Arc<EditorTabCodeRunner>,
        req: EditorTabRequest,
        cfg: EditorTabExecConfig,
        cancel: Arc<AtomicBool>,
    },
    Shutdown,
}

struct WorkerResult {
    tab_id: String,
    req_gen: u64,
    plugin_id: String,
    elapsed_ms: u64,
    outcome: Result<EditorTabReply, ApeError>,
}

/// AutoScape APE Host (Tier-1 background AV worker or Tier-2 out-of-process extension host).
pub struct AutoscapeApeHost {
    tier: ApeExecutionTier,
    sdk: ApeHostSdk,
    tabs: EditorTabManager,
    runners: HashMap<(String, String, u64), Arc<EditorTabCodeRunner>>,
    exec_config: EditorTabExecConfig,
    host_context: serde_json::Map<String, serde_json::Value>,
    worker_tx: Mutex<Option<mpsc::Sender<WorkerCmd>>>,
    worker_rx: Mutex<mpsc::Receiver<WorkerResult>>,
    worker_thread_id: Option<ThreadId>,
    worker_handle: Option<JoinHandle<()>>,
    ext_host: Option<crate::ape_ext_host::ExtensionHostProcess>,
    ext_rx: Option<Mutex<mpsc::Receiver<crate::ape_ext_host::ExtHostAsyncCompletion>>>,
    ext_faulted_epoch: Option<u64>,
}

impl AutoscapeApeHost {
    pub fn open(ape_root: impl AsRef<Path>) -> Result<Self, ApeError> {
        let sdk = ApeHostSdk::open("autoscape", ape_root, ExtensionRegistry::autoscape_default())?;
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResult>();
        let (tid_tx, tid_rx) = mpsc::channel::<ThreadId>();

        let handle = thread::Builder::new()
            .name("autoscape-ape-worker".into())
            .spawn(move || {
                let _ = tid_tx.send(thread::current().id());
                while let Ok(cmd) = cmd_rx.recv() {
                    match cmd {
                        WorkerCmd::Shutdown => break,
                        WorkerCmd::Run {
                            tab_id,
                            req_gen,
                            plugin_id,
                            runner,
                            req,
                            cfg,
                            cancel,
                        } => {
                            let t0 = Instant::now();
                            let outcome = runner.run_with_cancel(&req, &cfg, &cancel);
                            let elapsed_ms = t0.elapsed().as_millis() as u64;
                            let _ = res_tx.send(WorkerResult {
                                tab_id,
                                req_gen,
                                plugin_id,
                                elapsed_ms,
                                outcome,
                            });
                        }
                    }
                }
            })
            .map_err(|e| ApeError::Io(e))?;

        let worker_thread_id = tid_rx.recv().ok();

        Ok(Self {
            tier: ApeExecutionTier::Tier1InProcess,
            sdk,
            tabs: EditorTabManager::new(),
            runners: HashMap::new(),
            exec_config: EditorTabExecConfig::default(),
            host_context: serde_json::Map::new(),
            worker_tx: Mutex::new(Some(cmd_tx)),
            worker_rx: Mutex::new(res_rx),
            worker_thread_id,
            worker_handle: Some(handle),
            ext_host: None,
            ext_rx: None,
            ext_faulted_epoch: None,
        })
    }

    /// PLAN-024: Opens an APE host backed by a dedicated out-of-process Tier-2
    /// extension host subprocess (`ext_host_exe --ape-ext-host`).
    pub fn open_tier2(ape_root: impl AsRef<Path>, ext_host_exe: PathBuf) -> Result<Self, ApeError> {
        let sdk = ApeHostSdk::open("autoscape", ape_root, ExtensionRegistry::autoscape_default())?;
        let (_cmd_tx, _cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (_res_tx, res_rx) = mpsc::channel::<WorkerResult>();
        let (ext_tx, ext_rx) = mpsc::channel::<crate::ape_ext_host::ExtHostAsyncCompletion>();
        let ext_host = crate::ape_ext_host::ExtensionHostProcess::spawn(ext_host_exe, ext_tx)?;

        Ok(Self {
            tier: ApeExecutionTier::Tier2ExtensionHostProcess,
            sdk,
            tabs: EditorTabManager::new(),
            runners: HashMap::new(),
            exec_config: EditorTabExecConfig::default(),
            host_context: serde_json::Map::new(),
            worker_tx: Mutex::new(None),
            worker_rx: Mutex::new(res_rx),
            worker_thread_id: None,
            worker_handle: None,
            ext_host: Some(ext_host),
            ext_rx: Some(Mutex::new(ext_rx)),
            ext_faulted_epoch: None,
        })
    }

    pub fn execution_tier(&self) -> ApeExecutionTier {
        self.tier
    }

    pub fn ext_host_epoch(&self) -> Option<u64> {
        self.ext_host.as_ref().map(|h| h.epoch())
    }

    pub fn ext_host_pid(&self) -> Option<u32> {
        self.ext_host.as_ref().and_then(|h| h.pid())
    }

    pub fn ext_host_alive(&self) -> bool {
        self.ext_host.as_ref().is_some_and(|h| h.is_alive())
    }

    /// Test/fault-injection helper to terminate the child extension host OS process.
    pub fn force_kill_extension_host_for_test(&mut self) -> Result<u32, ApeError> {
        let Some(ext) = self.ext_host.as_mut() else {
            return Err(ApeError::Resource("not running in Tier-2 extension host mode".into()));
        };
        ext.force_kill_child()
    }

    /// Restarts the Tier-2 extension host subprocess under an incremented epoch.
    pub fn restart_extension_host(&mut self) -> Result<(u64, u32), ApeError> {
        let Some(ext) = self.ext_host.as_mut() else {
            return Err(ApeError::Resource("not running in Tier-2 extension host mode".into()));
        };
        let res = ext.restart()?;
        self.ext_faulted_epoch = None;
        Ok(res)
    }

    fn fault_tabs_if_ext_host_dead(&mut self) -> Option<String> {
        let (dead, epoch) = match self.ext_host.as_ref() {
            Some(ext) if !ext.is_alive() => (true, ext.epoch()),
            _ => (false, 0),
        };
        if !dead {
            return None;
        }
        let reason = format!("extension host process crashed (epoch {epoch})");
        if self.ext_faulted_epoch != Some(epoch) {
            self.ext_faulted_epoch = Some(epoch);
            self.tabs.fault_active_tabs(&reason);
        }
        Some(reason)
    }

    pub fn sdk(&self) -> &ApeHostSdk {
        &self.sdk
    }

    pub fn worker_thread_id(&self) -> Option<ThreadId> {
        self.worker_thread_id
    }

    pub fn exec_config(&self) -> &EditorTabExecConfig {
        &self.exec_config
    }

    pub fn set_exec_config(&mut self, cfg: EditorTabExecConfig) {
        self.exec_config = cfg;
    }

    pub fn set_host_context(&mut self, key: &str, value: serde_json::Value) {
        self.host_context.insert(key.to_string(), value);
    }

    pub fn has_capability(&self, plugin_id: &str, cap: &str) -> bool {
        let Ok(cat) = self.sdk.catalog() else {
            return false;
        };
        if cat.is_authorized(plugin_id) != Some(true) {
            return false;
        }
        let Some(granted) = cat.granted_permissions(plugin_id) else {
            return false;
        };
        auto_ape::abi::require_capability(granted, cap).is_ok()
    }

    pub fn open_tab_count(&self) -> usize {
        self.tabs.open_count()
    }

    pub fn tab_snapshot(&self, tab_id: &str) -> Option<EditorTabViewSnapshot> {
        self.tabs.get_view(tab_id)
    }

    pub fn list_tab_snapshots(&self) -> Vec<EditorTabViewSnapshot> {
        self.tabs.list_snapshots()
    }

    pub fn metrics_snapshot(&self) -> Result<HostMetricsSnapshot, ApeError> {
        self.sdk.metrics_snapshot()
    }

    // -----------------------------------------------------------------------
    // Layer 1: Package admission, lifecycle & shared plugin settings
    // -----------------------------------------------------------------------

    fn validate_pkg_admission(&self, pkg: &Package) -> Result<(), ApeError> {
        let granted: Vec<String> = pkg.permissions().iter().cloned().collect();
        for contrib in pkg.contributions() {
            if contrib.point == UI_EDITOR_TAB_POINT {
                validate_editor_tab_permissions(&contrib.point, contrib.payload, &granted)?;
                if pkg.publisher().is_some() && contrib.payload == Payload::Source {
                    return Err(ApeError::Permission(
                        "third-party source payload is refused on ui.editor_tab/v1".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn install_package(&mut self, path: &Path) -> Result<Catalog, ApeError> {
        let rev = self.sdk.store().catalog()?.revision();
        let reg = self.sdk.registry().clone();
        self.sdk.store().apply_with(
            rev,
            auto_ape::Command::Install(path),
            |pkg, _| {
                reg.verify_package("autoscape", pkg)?;
                self.validate_pkg_admission(pkg)
            },
        )
    }

    pub fn sideload(&mut self, apkg_path: &Path) -> Result<Catalog, ApeError> {
        let rev = self.sdk.store().catalog()?.revision();
        let reg = self.sdk.registry().clone();
        auto_ape::sideload_apepkg(self.sdk.store(), rev, apkg_path, |pkg, _| {
            reg.verify_package("autoscape", pkg)?;
            self.validate_pkg_admission(pkg)
        })
    }

    pub fn update_package(&mut self, path: &Path) -> Result<Catalog, ApeError> {
        let rev = self.sdk.store().catalog()?.revision();
        let reg = self.sdk.registry().clone();
        let cat = self.sdk.store().apply_with(
            rev,
            auto_ape::Command::Update(path),
            |pkg, _| {
                reg.verify_package("autoscape", pkg)?;
                self.validate_pkg_admission(pkg)
            },
        )?;
        self.reconcile_catalog(&cat);
        Ok(cat)
    }

    pub fn revoke(&mut self, plugin_id: &str) -> Result<Catalog, ApeError> {
        let cat = self.sdk.revoke(plugin_id)?;
        self.reconcile_catalog(&cat);
        Ok(cat)
    }

    pub fn authorize(&mut self, plugin_id: &str) -> Result<Catalog, ApeError> {
        self.sdk.authorize(plugin_id)
    }

    pub fn uninstall(&mut self, plugin_id: &str) -> Result<Catalog, ApeError> {
        let cat = self.sdk.uninstall(plugin_id)?;
        self.reconcile_catalog(&cat);
        self.runners.retain(|(pid, _, _), _| pid != plugin_id);
        if let Some(ext) = self.ext_host.as_mut() {
            ext.evict_plugin(plugin_id);
        }
        Ok(cat)
    }

    pub fn reconcile_catalog(&mut self, cat: &Catalog) -> Vec<String> {
        let retired = self.tabs.reconcile_catalog(cat);
        self.runners.retain(|(_, _, gen_num), _| cat.is_active(*gen_num));
        retired
    }

    pub fn plugin_settings_json(&self, plugin_id: &str) -> Result<serde_json::Value, ApeError> {
        let cat = self.sdk.catalog()?;
        let entries = cat.select_all_for_point(UI_EDITOR_TAB_POINT)?;
        let Some((pkg, _, _)) = entries.into_iter().find(|(p, _, _)| p.id() == plugin_id) else {
            return Ok(serde_json::json!({}));
        };
        let storage = self.sdk.store().plugin_storage(plugin_id, &cat).ok();
        let fields = derive_settings_form(pkg.settings(), storage.as_ref())?;
        let mut map = serde_json::Map::new();
        for f in fields {
            map.insert(f.key, f.value);
        }
        for (k, v) in &self.host_context {
            map.insert(k.clone(), v.clone());
        }
        Ok(serde_json::Value::Object(map))
    }

    pub fn set_plugin_setting(
        &mut self,
        plugin_id: &str,
        key: &str,
        value: serde_json::Value,
    ) -> Result<(), ApeError> {
        let cat = self.sdk.catalog()?;
        let entries = cat.select_all_for_point(UI_EDITOR_TAB_POINT)?;
        let (pkg, _, _) = entries
            .into_iter()
            .find(|(p, _, _)| p.id() == plugin_id)
            .ok_or_else(|| ApeError::Resource(format!("active plugin `{plugin_id}` not found")))?;
        let spec = pkg
            .settings()
            .get(key)
            .ok_or_else(|| ApeError::Resource(format!("setting `{key}` not declared")))?;
        let storage = self.sdk.store().plugin_storage(plugin_id, &cat)?;
        validate_and_persist_setting(key, spec, &value, &storage)
    }

    // -----------------------------------------------------------------------
    // Layers 2 & 3: Runner preparation, tool-tab open, async events & polling
    // -----------------------------------------------------------------------

    fn find_tab_contribution(
        &self,
        cat: &Catalog,
        plugin_id: &str,
    ) -> Result<(Package, Contribution, u64, BTreeSet<String>), ApeError> {
        let entries = cat.select_all_for_point(UI_EDITOR_TAB_POINT)?;
        let (pkg, contrib, gen_num) = entries
            .into_iter()
            .find(|(p, _, _)| p.id() == plugin_id)
            .ok_or_else(|| {
                ApeError::Resource(format!(
                    "active plugin `{plugin_id}` with `{UI_EDITOR_TAB_POINT}` not found"
                ))
            })?;
        let granted_vec: Vec<String> = cat
            .granted_permissions(plugin_id)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        validate_editor_tab_permissions(&contrib.point, contrib.payload, &granted_vec)?;
        if pkg.publisher().is_some() && contrib.payload == Payload::Source {
            return Err(ApeError::Permission(
                "third-party source payload is refused on ui.editor_tab/v1".into(),
            ));
        }
        let granted: BTreeSet<String> = granted_vec.into_iter().collect();
        Ok((pkg.clone(), contrib, gen_num, granted))
    }

    fn ensure_runner(
        &mut self,
        pkg: &Package,
        contrib: &Contribution,
        gen_num: u64,
    ) -> Result<Arc<EditorTabCodeRunner>, ApeError> {
        let key = (pkg.id().to_string(), contrib.id.clone(), gen_num);
        if let Some(existing) = self.runners.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let bytes = self.sdk.store().read_contribution_payload(pkg, contrib)?;
        let runner = Arc::new(EditorTabCodeRunner::prepare(contrib.payload, &bytes)?);
        self.runners.insert(key, Arc::clone(&runner));
        Ok(runner)
    }

    fn tier2_runner_key(pkg: &Package, contrib: &Contribution, gen_num: u64) -> String {
        format!("{}::{}::{}", pkg.id(), contrib.id, gen_num)
    }

    fn ensure_tier2_prepared(
        &mut self,
        pkg: &Package,
        contrib: &Contribution,
        gen_num: u64,
    ) -> Result<String, ApeError> {
        if let Some(reason) = self.fault_tabs_if_ext_host_dead() {
            return Err(ApeError::Resource(reason));
        }
        let key = Self::tier2_runner_key(pkg, contrib, gen_num);
        let bytes = self.sdk.store().read_contribution_payload(pkg, contrib)?;
        let res = self
            .ext_host
            .as_mut()
            .expect("tier2 ext host")
            .ensure_prepared(&key, contrib.payload, &bytes);
        if res.is_err() {
            let _ = self.fault_tabs_if_ext_host_dead();
        }
        res?;
        Ok(key)
    }

    /// Opens a native APE tool tab instance. Multiple instances of the same plugin
    /// share package-level settings while maintaining independent per-tab state.
    pub fn open_tool_tab(
        &mut self,
        plugin_id: &str,
        tab_type: &str,
        initial_state: serde_json::Value,
    ) -> Result<EditorTabViewSnapshot, ApeError> {
        let cat = self.sdk.catalog()?;
        let (pkg, contrib, gen_num, granted) = self.find_tab_contribution(&cat, plugin_id)?;

        match contrib.payload {
            Payload::Resource => {
                let bytes = self.sdk.store().read_contribution_payload(&pkg, &contrib)?;
                let desc: TabDescriptor = serde_json::from_slice(&bytes)
                    .map_err(|e| ApeError::Resource(format!("invalid tab descriptor: {e}")))?;
                if desc.tab_type != tab_type {
                    return Err(ApeError::Resource(format!(
                        "tab_type mismatch: requested `{tab_type}`, descriptor has `{}`",
                        desc.tab_type
                    )));
                }
                validate_tab_descriptor(&desc, Some(&granted))?;
                self.tabs.open_tab(
                    plugin_id,
                    &contrib.id,
                    gen_num,
                    &desc,
                    &granted,
                    initial_state,
                    None,
                )
            }
            Payload::Source | Payload::Abc => {
                let desc = TabDescriptor {
                    tab_type: tab_type.to_string(),
                    title: format!("{} ({})", pkg.id(), tab_type),
                    icon: None,
                    activation: vec![],
                    supports_multiple_instances: true,
                    view: Some(UiNode::Text {
                        value: "Loading...".into(),
                    }),
                };
                validate_tab_descriptor(&desc, Some(&granted))?;
                self.tabs.can_open(plugin_id, &desc, &granted)?;

                let settings = self.plugin_settings_json(plugin_id)?;
                let req = EditorTabRequest {
                    op: "open".into(),
                    tab_id: "pending".into(),
                    tab_type: tab_type.to_string(),
                    request_gen: 1,
                    init: initial_state.clone(),
                    state: initial_state.clone(),
                    action: None,
                    payload: None,
                    settings,
                };
                let cfg = self.exec_config;

                let initial_reply = match self.tier {
                    ApeExecutionTier::Tier1InProcess => {
                        let runner = self.ensure_runner(&pkg, &contrib, gen_num)?;
                        let cancel = Arc::new(AtomicBool::new(false));
                        // Execute initial `open` on a worker thread so AV never runs on the UI thread.
                        let runner_c = Arc::clone(&runner);
                        let cancel_c = Arc::clone(&cancel);
                        thread::spawn(move || runner_c.run_with_cancel(&req, &cfg, &cancel_c))
                            .join()
                            .unwrap_or_else(|_| Err(ApeError::Result))
                    }
                    ApeExecutionTier::Tier2ExtensionHostProcess => {
                        let key = self.ensure_tier2_prepared(&pkg, &contrib, gen_num)?;
                        let res = self
                            .ext_host
                            .as_ref()
                            .expect("tier2 ext host")
                            .run_sync(&key, &req, &cfg);
                        if res.is_err() {
                            let _ = self.fault_tabs_if_ext_host_dead();
                        }
                        res
                    }
                };

                self.sdk.record_invocation(
                    plugin_id,
                    0,
                    initial_reply.as_ref().err().map(|e| e.to_string()),
                );

                self.tabs.open_tab(
                    plugin_id,
                    &contrib.id,
                    gen_num,
                    &desc,
                    &granted,
                    initial_state,
                    Some(initial_reply),
                )
            }
            other => Err(ApeError::Compatibility(format!(
                "unsupported payload {:?} for ui.editor_tab/v1",
                other
            ))),
        }
    }

    /// Dispatches an async UI action for `tab_id` to the background AV worker
    /// (or Tier-2 extension host subprocess). Returns the assigned monotonic `request_gen`.
    pub fn dispatch_tab_event(
        &mut self,
        tab_id: &str,
        action: &str,
        payload: serde_json::Value,
    ) -> Result<u64, ApeError> {
        if self.tier == ApeExecutionTier::Tier2ExtensionHostProcess {
            if let Some(reason) = self.fault_tabs_if_ext_host_dead() {
                return Err(ApeError::Resource(reason));
            }
        }
        let plugin_id = self
            .tabs
            .get_view(tab_id)
            .ok_or_else(|| ApeError::Resource(format!("tab `{tab_id}` not found")))?
            .plugin_id;
        let settings = self.plugin_settings_json(&plugin_id)?;
        let (req_gen, cancel, req, pid, cid, pkg_gen) =
            self.tabs.begin_event(tab_id, action, &payload, settings)?;

        match self.tier {
            ApeExecutionTier::Tier1InProcess => {
                let runner = if let Some(r) = self.runners.get(&(pid.clone(), cid.clone(), pkg_gen)) {
                    Arc::clone(r)
                } else {
                    let cat = self.sdk.catalog()?;
                    let (pkg, contrib, active_gen, _) = self.find_tab_contribution(&cat, &pid)?;
                    if active_gen != pkg_gen {
                        return Err(ApeError::Conflict("plugin generation retired".into()));
                    }
                    self.ensure_runner(&pkg, &contrib, pkg_gen)?
                };

                let tx_guard = self.worker_tx.lock().unwrap();
                let tx = tx_guard
                    .as_ref()
                    .ok_or_else(|| ApeError::Resource("APE worker stopped".into()))?;
                tx.send(WorkerCmd::Run {
                    tab_id: tab_id.to_string(),
                    req_gen,
                    plugin_id: pid,
                    runner,
                    req,
                    cfg: self.exec_config,
                    cancel,
                })
                .map_err(|_| ApeError::Resource("APE worker channel closed".into()))?;
                Ok(req_gen)
            }
            ApeExecutionTier::Tier2ExtensionHostProcess => {
                let cat = self.sdk.catalog()?;
                let (pkg, contrib, active_gen, _) = self.find_tab_contribution(&cat, &pid)?;
                if active_gen != pkg_gen {
                    return Err(ApeError::Conflict("plugin generation retired".into()));
                }
                let key = self.ensure_tier2_prepared(&pkg, &contrib, pkg_gen)?;
                let send_res = self
                    .ext_host
                    .as_ref()
                    .expect("tier2 ext host")
                    .submit_async(
                        tab_id.to_string(),
                        req_gen,
                        pid,
                        &key,
                        &req,
                        &self.exec_config,
                    );
                if let Err(err) = send_res {
                    let _ = self.fault_tabs_if_ext_host_dead();
                    return Err(err);
                }
                Ok(req_gen)
            }
        }
    }

    /// Non-blocking drain of completed worker results into `EditorTabManager`,
    /// returning each newly committed update (with any one-shot `host_action`).
    /// Stale or closed-tab replies are automatically discarded.
    pub fn poll_completed_updates(&mut self) -> Vec<CommittedTabUpdate> {
        let mut committed = Vec::new();
        let mut drained: Vec<WorkerResult> = {
            let rx = self.worker_rx.lock().unwrap();
            let mut items = Vec::new();
            while let Ok(res) = rx.try_recv() {
                items.push(res);
            }
            items
        };
        if let Some(ext_rx) = &self.ext_rx {
            let rx = ext_rx.lock().unwrap();
            while let Ok(res) = rx.try_recv() {
                drained.push(WorkerResult {
                    tab_id: res.tab_id,
                    req_gen: res.req_gen,
                    plugin_id: res.plugin_id,
                    elapsed_ms: res.elapsed_ms,
                    outcome: res.outcome,
                });
            }
        }
        for res in drained {
            let err_str = res.outcome.as_ref().err().map(|e| e.to_string());
            self.sdk.record_invocation(&res.plugin_id, res.elapsed_ms, err_str);
            if let Ok(true) = self
                .tabs
                .commit_async_result(&res.tab_id, res.req_gen, res.outcome)
            {
                let host_action = self
                    .tabs
                    .get_view(&res.tab_id)
                    .and_then(|s| s.host_action);
                committed.push(CommittedTabUpdate {
                    tab_id: res.tab_id,
                    plugin_id: res.plugin_id,
                    host_action,
                });
            }
        }
        if self.tier == ApeExecutionTier::Tier2ExtensionHostProcess {
            let _ = self.fault_tabs_if_ext_host_dead();
        }
        committed
    }

    pub fn poll_completed(&mut self) -> usize {
        self.poll_completed_updates().len()
    }

    pub fn close_tool_tab(&mut self, tab_id: &str) -> bool {
        self.tabs.close_tab(tab_id)
    }
}

impl Drop for AutoscapeApeHost {
    fn drop(&mut self) {
        if let Some(tx) = self.worker_tx.lock().unwrap().take() {
            let _ = tx.send(WorkerCmd::Shutdown);
        }
        if let Some(h) = self.worker_handle.take() {
            let _ = h.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Checked Declarative AutoUI Projection (Zero iframe / Zero raw HTML)
// ---------------------------------------------------------------------------

/// Projects a validated APE `UiNode` tree into an AutoUI `View<M>`.
pub fn project_ui_node_to_view<M: Clone + std::fmt::Debug + 'static>(
    node: &UiNode,
    on_action: &impl Fn(&str) -> M,
) -> View<M> {
    match node {
        UiNode::Column { children } => {
            let mut col = View::col().spacing(6);
            for child in children {
                col = col.child(project_ui_node_to_view(child, on_action));
            }
            col.build()
        }
        UiNode::Row { children } => {
            let mut row = View::row().spacing(6);
            for child in children {
                row = row.child(project_ui_node_to_view(child, on_action));
            }
            row.build()
        }
        UiNode::Text { value } => View::text(value.clone()),
        UiNode::Button { label, action } => {
            View::button_styled(label.clone(), on_action(action), "px-2 py-1 rounded bg-muted text-foreground")
        }
        UiNode::Badge { label } => View::text_styled(format!("[{label}]"), "text-xs px-1 rounded bg-muted"),
        UiNode::Input {
            value, placeholder, ..
        } => {
            let shown = if value.is_empty() {
                placeholder.clone().unwrap_or_default()
            } else {
                value.clone()
            };
            View::text(shown)
        }
        UiNode::Toggle { label, checked, .. } => {
            let mark = if *checked { "[x]" } else { "[ ]" };
            View::text(format!("{mark} {label}"))
        }
        UiNode::Select { value, .. } => View::text(format!("Select: {value}")),
        UiNode::Divider => View::text_styled("---", "text-muted-foreground"),
        UiNode::List { items } => {
            let mut col = View::col().spacing(4);
            for item in items {
                col = col.child(project_ui_node_to_view(item, on_action));
            }
            col.build()
        }
        UiNode::Table {
            columns,
            rows,
            total_rows,
            offset,
            row_action,
            ..
        } => {
            let mut col = View::col().spacing(4);
            let mut header = View::row().spacing(8);
            for c in columns {
                header = header.child(View::text_styled(c.title.clone(), "font-bold text-xs"));
            }
            col = col.child(header.build());
            for r in rows {
                let mut row_view = View::row().spacing(8);
                for cell in &r.cells {
                    row_view = row_view.child(View::text(cell.text.clone()));
                }
                if let Some(act) = row_action {
                    row_view = row_view.child(View::button_styled(
                        "Open",
                        on_action(&format!("{act}:{}", r.row_id)),
                        "px-2 py-0.5 rounded bg-muted text-foreground",
                    ));
                }
                col = col.child(row_view.build());
            }
            col = col.child(View::text_styled(
                format!("Showing {}..{} of {}", offset, offset + rows.len(), total_rows),
                "text-xs text-muted-foreground",
            ));
            col.build()
        }
    }
}
