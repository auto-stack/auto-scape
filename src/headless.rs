//! Headless runtime primitives for AutoScape (PLAN-027, Tier 2A):
//! - Virtual viewport (`HeadlessViewport`)
//! - AI fast-browse resource blocking (`ResourceBlockPolicy`, `ResourceBlockStats`)
//! - Concurrent isolated/ephemeral browser context pool (`HeadlessContextPool`)

use crate::browser_shell::AutoscapeHost;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Virtual Viewport
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeadlessViewport {
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_scale")]
    pub device_scale_factor: f64,
}

fn default_scale() -> f64 {
    1.0
}

impl Default for HeadlessViewport {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            device_scale_factor: 1.0,
        }
    }
}

impl HeadlessViewport {
    /// Parses `"1280x800"` or `"1440x900@2.0"`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let trimmed = spec.trim();
        let (dims, scale_s) = match trimmed.split_once('@') {
            Some((d, s)) => (d.trim(), Some(s.trim())),
            None => (trimmed, None),
        };
        let (w_s, h_s) = dims
            .split_once(['x', 'X'])
            .ok_or_else(|| format!("invalid viewport `{spec}`: expected <W>x<H>[@<scale>]"))?;
        let width: u32 = w_s
            .trim()
            .parse()
            .map_err(|_| format!("invalid viewport width in `{spec}`"))?;
        let height: u32 = h_s
            .trim()
            .parse()
            .map_err(|_| format!("invalid viewport height in `{spec}`"))?;
        let scale: f64 = match scale_s {
            Some(s) => s
                .parse()
                .map_err(|_| format!("invalid viewport scale in `{spec}`"))?,
            None => 1.0,
        };
        if !(160..=7680).contains(&width) || !(120..=4320).contains(&height) {
            return Err(format!(
                "viewport {width}x{height} out of supported bounds (160..=7680 x 120..=4320)"
            ));
        }
        if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
            return Err(format!(
                "viewport scale {scale} out of supported bounds (0.5..=4.0)"
            ));
        }
        Ok(Self {
            width,
            height,
            device_scale_factor: scale,
        })
    }
}

// ---------------------------------------------------------------------------
// Resource Blocking Policy (AI Fast Mode)
// ---------------------------------------------------------------------------

const TRACKER_HOSTS: &[&str] = &[
    "google-analytics.com",
    "googletagmanager.com",
    "doubleclick.net",
    "facebook.net",
    "hm.baidu.com",
    "cnzz.com",
    "hotjar.com",
    "segment.io",
    "mixpanel.com",
];

/// Returns the built-in tracker host list used by `ResourceBlockPolicy::block_trackers`.
pub fn tracker_hosts() -> &'static [&'static str] {
    TRACKER_HOSTS
}

const IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".ico", ".avif"];
const MEDIA_EXTS: &[&str] = &[".mp4", ".webm", ".mp3", ".ogg", ".wav", ".m3u8"];
const FONT_EXTS: &[&str] = &[".woff", ".woff2", ".ttf", ".otf", ".eot"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceBlockPolicy {
    #[serde(default)]
    pub block_images: bool,
    #[serde(default)]
    pub block_media: bool,
    #[serde(default)]
    pub block_fonts: bool,
    #[serde(default)]
    pub block_trackers: bool,
    #[serde(default)]
    pub blocked_patterns: Vec<String>,
}

impl ResourceBlockPolicy {
    pub fn ai_fast() -> Self {
        Self {
            block_images: true,
            block_media: true,
            block_fonts: true,
            block_trackers: true,
            blocked_patterns: Vec::new(),
        }
    }

    pub fn from_cli_csv(csv: &str) -> Result<Self, String> {
        let mut policy = Self::default();
        for part in csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ai-fast" | "all" => {
                    policy.block_images = true;
                    policy.block_media = true;
                    policy.block_fonts = true;
                    policy.block_trackers = true;
                }
                "images" | "image" => policy.block_images = true,
                "media" | "video" | "audio" => policy.block_media = true,
                "fonts" | "font" => policy.block_fonts = true,
                "trackers" | "tracker" | "ads" => policy.block_trackers = true,
                "none" => {}
                other => return Err(format!("unknown resource block category `{other}`")),
            }
        }
        Ok(policy)
    }

    pub fn should_block(&self, url: &str, resource_type: &str) -> Option<&'static str> {
        let lower_url = url.to_ascii_lowercase();
        let path_part = lower_url.split(['?', '#']).next().unwrap_or(&lower_url);
        let rtype = resource_type.to_ascii_lowercase();

        if self.block_images
            && (rtype == "image" || IMAGE_EXTS.iter().any(|ext| path_part.ends_with(ext)))
        {
            return Some("image");
        }
        if self.block_media
            && (rtype == "media" || MEDIA_EXTS.iter().any(|ext| path_part.ends_with(ext)))
        {
            return Some("media");
        }
        if self.block_fonts
            && (rtype == "font" || FONT_EXTS.iter().any(|ext| path_part.ends_with(ext)))
        {
            return Some("font");
        }
        if self.block_trackers {
            let host = reqwest::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                .unwrap_or_default();
            if TRACKER_HOSTS
                .iter()
                .any(|t| host == *t || host.ends_with(&format!(".{t}")))
            {
                return Some("tracker");
            }
        }
        for pat in &self.blocked_patterns {
            if glob_match_ci(&lower_url, &pat.to_ascii_lowercase()) {
                return Some("pattern");
            }
        }
        None
    }
}

fn glob_match_ci(text: &str, pattern: &str) -> bool {
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('*') {
        return text.contains(pattern);
    }
    let parts: Vec<&str> = pattern.split('*').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    let mut pos = 0usize;
    for part in parts {
        let Some(rel) = text[pos..].find(part) else {
            return false;
        };
        pos += rel + part.len();
    }
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceBlockStats {
    pub blocked_count: u64,
    pub allowed_count: u64,
    pub recent_blocked: Vec<(String, String)>,
}

impl ResourceBlockStats {
    pub fn evaluate(
        &mut self,
        policy: &ResourceBlockPolicy,
        url: &str,
        resource_type: &str,
    ) -> Option<&'static str> {
        if let Some(reason) = policy.should_block(url, resource_type) {
            self.blocked_count += 1;
            if self.recent_blocked.len() >= 64 {
                self.recent_blocked.remove(0);
            }
            self.recent_blocked
                .push((url.to_string(), reason.to_string()));
            Some(reason)
        } else {
            self.allowed_count += 1;
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Concurrent Ephemeral BrowserContext Pool
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ContextCreateOptions {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub ephemeral: bool,
    #[serde(default)]
    pub viewport: Option<HeadlessViewport>,
    #[serde(default)]
    pub resource_block: Option<ResourceBlockPolicy>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextSummary {
    pub id: String,
    pub name: String,
    pub ephemeral: bool,
    pub headless: bool,
    pub config_root: String,
    pub tabs_count: usize,
    pub viewport: HeadlessViewport,
    pub resource_block: ResourceBlockPolicy,
}

pub struct BrowserContext {
    pub id: String,
    pub name: String,
    pub ephemeral: bool,
    temp_root: Option<PathBuf>,
    pub host: AutoscapeHost,
}

impl BrowserContext {
    pub fn summary(&self) -> ContextSummary {
        ContextSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            ephemeral: self.ephemeral,
            headless: self.host.is_headless(),
            config_root: self.host.store().root().to_string_lossy().into_owned(),
            tabs_count: self.host.tabs().len(),
            viewport: *self.host.viewport(),
            resource_block: self.host.resource_block().clone(),
        }
    }

    fn shutdown_and_cleanup(&mut self) {
        let _ = self.host.close_all();
        if self.ephemeral {
            if let Some(dir) = self.temp_root.take() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
}

pub struct HeadlessContextPool {
    fixture_root: PathBuf,
    default_config_root: PathBuf,
    default_headless: bool,
    default_viewport: HeadlessViewport,
    default_resource_block: ResourceBlockPolicy,
    next_seq: u64,
    contexts: BTreeMap<String, BrowserContext>,
}

impl HeadlessContextPool {
    pub fn new(
        fixture_root: PathBuf,
        default_config_root: PathBuf,
        headless: bool,
        viewport: HeadlessViewport,
        resource_block: ResourceBlockPolicy,
    ) -> Self {
        let mut host = AutoscapeHost::with_roots(fixture_root.clone(), default_config_root.clone())
            .with_headless(headless);
        host.set_viewport(viewport);
        host.set_resource_block(resource_block.clone());
        let mut contexts = BTreeMap::new();
        contexts.insert(
            "default".to_string(),
            BrowserContext {
                id: "default".to_string(),
                name: "default".to_string(),
                ephemeral: false,
                temp_root: None,
                host,
            },
        );
        Self {
            fixture_root,
            default_config_root,
            default_headless: headless,
            default_viewport: viewport,
            default_resource_block: resource_block,
            next_seq: 1,
            contexts,
        }
    }

    pub fn from_default_host(host: AutoscapeHost) -> Self {
        let fixture_root = host.fixture_root().to_path_buf();
        let default_config_root = host.store().root().to_path_buf();
        let default_headless = host.is_headless();
        let default_viewport = *host.viewport();
        let default_resource_block = host.resource_block().clone();
        let mut contexts = BTreeMap::new();
        contexts.insert(
            "default".to_string(),
            BrowserContext {
                id: "default".to_string(),
                name: "default".to_string(),
                ephemeral: false,
                temp_root: None,
                host,
            },
        );
        Self {
            fixture_root,
            default_config_root,
            default_headless,
            default_viewport,
            default_resource_block,
            next_seq: 1,
            contexts,
        }
    }

    pub fn create_context(&mut self, opts: ContextCreateOptions) -> Result<ContextSummary, String> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let id = format!("ctx-{seq}");
        let name = opts
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| id.clone());
        let (config_root, temp_root) = if opts.ephemeral {
            let dir = std::env::temp_dir().join(format!(
                "autoscape-ctx-{}-{seq}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            (dir.clone(), Some(dir))
        } else {
            let dir = self.default_config_root.join("contexts").join(&id);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            (dir, None)
        };
        let mut host = AutoscapeHost::with_roots(self.fixture_root.clone(), config_root)
            .with_headless(self.default_headless);
        host.set_viewport(opts.viewport.unwrap_or(self.default_viewport));
        host.set_resource_block(
            opts.resource_block
                .unwrap_or_else(|| self.default_resource_block.clone()),
        );
        let ctx = BrowserContext {
            id: id.clone(),
            name,
            ephemeral: opts.ephemeral,
            temp_root,
            host,
        };
        let summary = ctx.summary();
        self.contexts.insert(id, ctx);
        Ok(summary)
    }

    pub fn list_contexts(&self) -> Vec<ContextSummary> {
        self.contexts.values().map(BrowserContext::summary).collect()
    }

    pub fn with_context_mut<R>(
        &mut self,
        context_id: &str,
        f: impl FnOnce(&mut BrowserContext) -> R,
    ) -> Result<R, String> {
        let ctx = self
            .contexts
            .get_mut(context_id)
            .ok_or_else(|| format!("context `{context_id}` not found"))?;
        Ok(f(ctx))
    }

    pub fn close_context(&mut self, context_id: &str) -> Result<(), String> {
        if context_id == "default" {
            return Err("cannot close default context".to_string());
        }
        let Some(mut ctx) = self.contexts.remove(context_id) else {
            return Err(format!("context `{context_id}` not found"));
        };
        ctx.shutdown_and_cleanup();
        Ok(())
    }

    pub fn shutdown_all(&mut self) {
        let ids: Vec<String> = self.contexts.keys().cloned().collect();
        for id in ids {
            if let Some(mut ctx) = self.contexts.remove(&id) {
                ctx.shutdown_and_cleanup();
            }
        }
    }
}

impl Drop for HeadlessContextPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_parsing_and_bounds() {
        let v1 = HeadlessViewport::parse("1280x720").unwrap();
        assert_eq!(v1.width, 1280);
        assert_eq!(v1.height, 720);
        assert_eq!(v1.device_scale_factor, 1.0);

        let v2 = HeadlessViewport::parse("1440X900@2.0").unwrap();
        assert_eq!(v2.width, 1440);
        assert_eq!(v2.height, 900);
        assert_eq!(v2.device_scale_factor, 2.0);

        assert!(HeadlessViewport::parse("10x10").is_err());
        assert!(HeadlessViewport::parse("1280x720@9.0").is_err());
        assert!(HeadlessViewport::parse("invalid").is_err());
    }

    #[test]
    fn resource_blocking_policy_and_stats() {
        let mut policy = ResourceBlockPolicy::from_cli_csv("ai-fast").unwrap();
        policy.blocked_patterns.push("*/ads/*.js".into());
        let mut stats = ResourceBlockStats::default();

        assert_eq!(
            stats.evaluate(&policy, "https://example.com/a.png?v=1", "other"),
            Some("image")
        );
        assert_eq!(
            stats.evaluate(&policy, "https://example.com/v.mp4", "other"),
            Some("media")
        );
        assert_eq!(
            stats.evaluate(&policy, "https://example.com/f.woff2", "other"),
            Some("font")
        );
        assert_eq!(
            stats.evaluate(&policy, "https://www.google-analytics.com/g.js", "script"),
            Some("tracker")
        );
        assert_eq!(
            stats.evaluate(&policy, "https://site.example/ads/banner.js", "script"),
            Some("pattern")
        );
        assert_eq!(
            stats.evaluate(&policy, "https://example.com/api/data.json", "xhr"),
            None
        );
        assert_eq!(stats.blocked_count, 5);
        assert_eq!(stats.allowed_count, 1);
    }

    #[test]
    fn ephemeral_context_pool_isolates_and_cleans_up() {
        let fx = crate::browser_shell::resolve_fixture_root().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut pool = HeadlessContextPool::new(
            fx,
            root.path().to_path_buf(),
            true,
            HeadlessViewport::default(),
            ResourceBlockPolicy::default(),
        );
        let a = pool
            .create_context(ContextCreateOptions {
                name: Some("agent-a".into()),
                ephemeral: true,
                viewport: Some(HeadlessViewport::parse("1024x768").unwrap()),
                resource_block: Some(ResourceBlockPolicy::ai_fast()),
            })
            .unwrap();
        let b = pool
            .create_context(ContextCreateOptions {
                name: Some("agent-b".into()),
                ephemeral: true,
                viewport: None,
                resource_block: None,
            })
            .unwrap();
        assert_ne!(a.config_root, b.config_root);
        assert!(std::path::Path::new(&a.config_root).exists());
        assert!(std::path::Path::new(&b.config_root).exists());

        pool.with_context_mut(&a.id, |ctx| {
            ctx.host.new_tab();
        })
        .unwrap();
        let b_tabs = pool
            .with_context_mut(&b.id, |ctx| ctx.host.tabs().len())
            .unwrap();
        assert_eq!(b_tabs, 1);

        pool.close_context(&a.id).unwrap();
        assert!(!std::path::Path::new(&a.config_root).exists());
        pool.close_context(&b.id).unwrap();
        assert!(!std::path::Path::new(&b.config_root).exists());
    }
}
