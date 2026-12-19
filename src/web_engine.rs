//! Cross-Platform `WebEngineBackend` Trait, Multi-Profile / InPrivate & Window Coordinator
//! (PLAN-031, Tier 3B).
//!
//! Also defines `AutoOsSurfaceAttachment` describing the PLAN-005 external desktop
//! composition seam cleanly without claiming an unmerged AutoOS compositor change.
//!
//! Zero external crate dependencies.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnginePlatformKind {
    WindowsWebView2,
    MacOsWkWebView,
    LinuxWebKitGtk,
    HeadlessMock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineCapabilities {
    pub supports_cdp: bool,
    pub supports_print_to_pdf: bool,
    pub supports_zoom: bool,
    pub supports_audio_mute: bool,
    pub supports_in_private: bool,
    pub supports_request_blocking: bool,
}

pub trait WebEngineBackend {
    fn backend_name(&self) -> &str;
    fn platform_kind(&self) -> EnginePlatformKind;
    fn capabilities(&self) -> EngineCapabilities;
    fn navigate(&mut self, url: &str) -> Result<(), String>;
    fn go_back(&mut self) -> Result<(), String>;
    fn go_forward(&mut self) -> Result<(), String>;
    fn reload(&mut self) -> Result<(), String>;
    fn set_zoom(&mut self, factor: f64) -> Result<(), String>;
    fn set_muted(&mut self, muted: bool) -> Result<(), String>;
    fn execute_script(&mut self, script: &str) -> Result<Value, String>;
    fn cdp_send(&mut self, method: &str, params: Value) -> Result<Value, String>;
    fn print_to_pdf(&mut self, out_path: &str) -> Result<(), String>;
    fn close(&mut self) -> Result<(), String>;
}

/// Canonical capability descriptor for the existing Windows WebView2 backend (`src/webview_probe.rs`).
pub fn windows_webview2_capabilities() -> EngineCapabilities {
    EngineCapabilities {
        supports_cdp: true,
        supports_print_to_pdf: true,
        supports_zoom: true,
        supports_audio_mute: true,
        supports_in_private: true,
        supports_request_blocking: true,
    }
}

/// Portable stub backend for non-Windows compilation and trait contract verification.
#[derive(Clone, Debug)]
pub struct StubWebEngineBackend {
    pub history: Vec<String>,
    pub cursor: usize,
    pub zoom: f64,
    pub muted: bool,
    pub closed: bool,
    pub platform: EnginePlatformKind,
}

impl Default for StubWebEngineBackend {
    fn default() -> Self {
        Self::new(EnginePlatformKind::HeadlessMock)
    }
}

impl StubWebEngineBackend {
    pub fn new(platform: EnginePlatformKind) -> Self {
        Self {
            history: vec!["about:blank".into()],
            cursor: 0,
            zoom: 1.0,
            muted: false,
            closed: false,
            platform,
        }
    }

    pub fn current_url(&self) -> &str {
        self.history
            .get(self.cursor)
            .map(|s| s.as_str())
            .unwrap_or("about:blank")
    }
}

impl WebEngineBackend for StubWebEngineBackend {
    fn backend_name(&self) -> &str {
        match self.platform {
            EnginePlatformKind::WindowsWebView2 => "webview2-descriptor",
            EnginePlatformKind::MacOsWkWebView => "wkwebview-stub",
            EnginePlatformKind::LinuxWebKitGtk => "webkitgtk-stub",
            EnginePlatformKind::HeadlessMock => "headless-mock",
        }
    }

    fn platform_kind(&self) -> EnginePlatformKind {
        self.platform
    }

    fn capabilities(&self) -> EngineCapabilities {
        windows_webview2_capabilities()
    }

    fn navigate(&mut self, url: &str) -> Result<(), String> {
        if self.closed {
            return Err("backend is closed".into());
        }
        self.history.truncate(self.cursor + 1);
        self.history.push(url.to_string());
        self.cursor = self.history.len() - 1;
        Ok(())
    }

    fn go_back(&mut self) -> Result<(), String> {
        if self.cursor > 0 {
            self.cursor -= 1;
        }
        Ok(())
    }

    fn go_forward(&mut self) -> Result<(), String> {
        if self.cursor + 1 < self.history.len() {
            self.cursor += 1;
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<(), String> {
        if self.closed {
            return Err("backend is closed".into());
        }
        Ok(())
    }

    fn set_zoom(&mut self, factor: f64) -> Result<(), String> {
        if !(0.25..=5.0).contains(&factor) {
            return Err("zoom factor out of bounds".into());
        }
        self.zoom = factor;
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), String> {
        self.muted = muted;
        Ok(())
    }

    fn execute_script(&mut self, _script: &str) -> Result<Value, String> {
        Ok(Value::Null)
    }

    fn cdp_send(&mut self, method: &str, _params: Value) -> Result<Value, String> {
        Ok(serde_json::json!({ "ok": true, "method": method }))
    }

    fn print_to_pdf(&mut self, _out_path: &str) -> Result<(), String> {
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        self.closed = true;
        Ok(())
    }
}

// ============================================================================
// Multi-Profile & InPrivate Ephemeral Session Manager
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProfileMode {
    Standard { profile_id: String, data_dir: PathBuf },
    InPrivate { ephemeral_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfile {
    pub id: String,
    pub display_name: String,
    pub mode: ProfileMode,
    pub created_at_ms: u64,
    pub ephemeral_history: Vec<String>,
    pub ephemeral_cookies: BTreeMap<String, String>,
}

pub struct ProfileManager {
    base_dir: PathBuf,
    profiles: BTreeMap<String, BrowserProfile>,
    active_profile_id: String,
    next_inprivate_id: u64,
}

impl ProfileManager {
    pub fn new(base_dir: PathBuf) -> Self {
        let mut profiles = BTreeMap::new();
        let default_dir = base_dir.join("profiles").join("default");
        profiles.insert(
            "default".into(),
            BrowserProfile {
                id: "default".into(),
                display_name: "Default".into(),
                mode: ProfileMode::Standard {
                    profile_id: "default".into(),
                    data_dir: default_dir,
                },
                created_at_ms: now_ms(),
                ephemeral_history: Vec::new(),
                ephemeral_cookies: BTreeMap::new(),
            },
        );
        Self {
            base_dir,
            profiles,
            active_profile_id: "default".into(),
            next_inprivate_id: 1,
        }
    }

    pub fn create_profile(&mut self, id: &str, display_name: &str) -> Result<BrowserProfile, String> {
        let clean = id.trim().to_string();
        if clean.is_empty() || self.profiles.contains_key(&clean) {
            return Err(format!("invalid or duplicate profile id `{clean}`"));
        }
        let prof = BrowserProfile {
            id: clean.clone(),
            display_name: display_name.to_string(),
            mode: ProfileMode::Standard {
                profile_id: clean.clone(),
                data_dir: self.base_dir.join("profiles").join(&clean),
            },
            created_at_ms: now_ms(),
            ephemeral_history: Vec::new(),
            ephemeral_cookies: BTreeMap::new(),
        };
        self.profiles.insert(clean, prof.clone());
        Ok(prof)
    }

    pub fn spawn_in_private(&mut self, display_name: &str) -> BrowserProfile {
        let eid = format!("inprivate-{}", self.next_inprivate_id);
        self.next_inprivate_id += 1;
        let prof = BrowserProfile {
            id: eid.clone(),
            display_name: display_name.to_string(),
            mode: ProfileMode::InPrivate {
                ephemeral_id: eid.clone(),
            },
            created_at_ms: now_ms(),
            ephemeral_history: Vec::new(),
            ephemeral_cookies: BTreeMap::new(),
        };
        self.profiles.insert(eid, prof.clone());
        prof
    }

    pub fn switch_active(&mut self, id: &str) -> Result<(), String> {
        if !self.profiles.contains_key(id) {
            return Err(format!("profile `{id}` not found"));
        }
        self.active_profile_id = id.to_string();
        Ok(())
    }

    pub fn active_profile_id(&self) -> &str {
        &self.active_profile_id
    }

    pub fn get(&self, id: &str) -> Option<&BrowserProfile> {
        self.profiles.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut BrowserProfile> {
        self.profiles.get_mut(id)
    }

    /// Removes a profile. For InPrivate profiles, zeroes out ephemeral history/cookies first.
    pub fn close_or_delete_profile(&mut self, id: &str) -> Result<bool, String> {
        if id == "default" {
            return Err("cannot delete default profile".into());
        }
        let Some(mut removed) = self.profiles.remove(id) else {
            return Ok(false);
        };
        let was_in_private = matches!(removed.mode, ProfileMode::InPrivate { .. });
        if was_in_private {
            removed.ephemeral_history.clear();
            removed.ephemeral_cookies.clear();
        }
        if self.active_profile_id == id {
            self.active_profile_id = "default".into();
        }
        Ok(was_in_private)
    }

    pub fn list(&self) -> Vec<BrowserProfile> {
        self.profiles.values().cloned().collect()
    }
}

// ============================================================================
// Multi-Window Coordinator & AutoOS PLAN-005 Surface Attachment Seam
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRecord {
    pub window_id: u64,
    pub profile_id: String,
    pub in_private: bool,
    pub tab_count: usize,
    pub focused: bool,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoOsSurfaceAttachment {
    pub seam_plan: String,
    pub desktop_surface_id: Option<String>,
    pub composition_mode: String,
    pub external_compositor_ready: bool,
    pub note: String,
}

impl Default for AutoOsSurfaceAttachment {
    fn default() -> Self {
        Self {
            seam_plan: "PLAN-005 (AutoOS virtual desktop compositor)".into(),
            desktop_surface_id: None,
            composition_mode: "standalone_native_window".into(),
            external_compositor_ready: false,
            note: "Ready to bind external AutoOS surface handle once AutoOS compositor seam lands.".into(),
        }
    }
}

pub struct WindowCoordinator {
    next_window_id: u64,
    windows: BTreeMap<u64, WindowRecord>,
    pub autoos_surface: AutoOsSurfaceAttachment,
}

impl Default for WindowCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowCoordinator {
    pub fn new() -> Self {
        Self {
            next_window_id: 1,
            windows: BTreeMap::new(),
            autoos_surface: AutoOsSurfaceAttachment::default(),
        }
    }

    pub fn open_window(&mut self, profile: &BrowserProfile, title: &str) -> WindowRecord {
        let wid = self.next_window_id;
        self.next_window_id += 1;
        for w in self.windows.values_mut() {
            w.focused = false;
        }
        let rec = WindowRecord {
            window_id: wid,
            profile_id: profile.id.clone(),
            in_private: matches!(profile.mode, ProfileMode::InPrivate { .. }),
            tab_count: 1,
            focused: true,
            title: title.to_string(),
        };
        self.windows.insert(wid, rec.clone());
        rec
    }

    pub fn focus_window(&mut self, window_id: u64) -> Result<(), String> {
        if !self.windows.contains_key(&window_id) {
            return Err(format!("window `{window_id}` not found"));
        }
        for (id, w) in self.windows.iter_mut() {
            w.focused = *id == window_id;
        }
        Ok(())
    }

    /// Closes a window; if it was the last window bound to an InPrivate profile,
    /// closes & purges that ephemeral profile automatically.
    pub fn close_window(&mut self, window_id: u64, profiles: &mut ProfileManager) -> Result<bool, String> {
        let Some(rec) = self.windows.remove(&window_id) else {
            return Ok(false);
        };
        let mut purged_in_private = false;
        if rec.in_private {
            let still_used = self
                .windows
                .values()
                .any(|w| w.profile_id == rec.profile_id);
            if !still_used {
                purged_in_private = profiles.close_or_delete_profile(&rec.profile_id)?;
            }
        }
        Ok(purged_in_private)
    }

    pub fn list_windows(&self) -> Vec<WindowRecord> {
        self.windows.values().cloned().collect()
    }
}
