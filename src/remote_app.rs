//! PLAN-007: 远程 `app://` 源码包与 ACE 字节码包可行性探针。
//!
//! 职责边界：
//! - 保持 `app://auto.*` 与本地登记应用严格本地化（零 DNS / 零 HTTPS）。
//! - 为明确登记的远程发布者 `app://<authority>/<app-route>/` 提供受控 HTTPS
//!   清单与制品下载、发布者/来源校验、SHA-256 完整性校验、运行时兼容性
//!   校验、取消/代次隔离以及独立远程缓存目录。
//! - 源码腿经公开 `NodeDesktopBridge::load` + `open` 启动真实 AGE 会话。
//! - 字节码腿经公开 `WireCodec::LegacyAbc.admit_bytes` 对 `AVAB` 单元做零源码
//!   编译的真实字节校验，并诚实报告当前固定依赖版本在 ACE→AGE 会话挂载
//!   处缺失的公开接缝（不回落源码，不伪装通过）。

use crate::browser_shell::{resolve_address, ResolvedTarget, ShellApp};
use ace_av::component_event_sessions::{
    ComponentEventBytecodeBundle, ComponentEventSessionProgram,
};
use ace_av::wire::WireCodec;
use ace_core::source::age_h0::LegacyWidgetAlias;
use auto_ui_runtime::ui::ace_node_desktop::{
    export_bytecode_view_descriptor, BytecodeViewDescriptor, NodeDesktopBridge,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub const DEFAULT_ACE_PROFILE: &str = "av.core-i32/2";
pub const DEFAULT_AGE_SCHEMA: &str = "age.component/1";
pub const BYTECODE_FORMAT_VERSION: &str = "ace.avab-unit-bundle/1";
pub const BYTECODE_MOUNT_FORMAT_VERSION: &str = "ace.avab.v2";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePublisherEntry {
    pub authority: String,
    pub https_origin: String,
    pub publisher_id: String,
    pub manifest_path_prefix: String,
}

#[derive(Clone, Debug, Default)]
pub struct RemotePublisherRegistry {
    entries: Vec<RemotePublisherEntry>,
}

impl RemotePublisherRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, entry: RemotePublisherEntry) {
        self.entries.push(entry);
    }

    pub fn find_by_authority(&self, authority: &str) -> Option<&RemotePublisherEntry> {
        self.entries.iter().find(|e| e.authority == authority)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteAppAddress {
    pub authority: String,
    pub route: String,
}

impl RemoteAppAddress {
    pub fn canonical(&self) -> String {
        format!("app://{}{}", self.authority, self.route)
    }

    pub fn app_id(&self) -> String {
        let trimmed = self.route.trim_matches('/');
        format!("{}/{}", self.authority, trimmed)
    }
}

#[derive(Clone, Debug)]
pub struct RemoteAppRoute {
    pub canonical: String,
    pub app_id: String,
    pub authority: String,
    pub route: String,
    pub https_origin: String,
    pub manifest_url: String,
    pub expected_publisher: String,
}

#[derive(Clone, Debug)]
pub enum AppRouteTarget {
    Local(ResolvedTarget),
    Remote(RemoteAppRoute),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    AutoSource,
    AceBytecode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAppManifest {
    pub app_id: String,
    pub publisher: String,
    pub version: String,
    pub artifact_kind: ArtifactKind,
    pub artifact_url: String,
    pub artifact_sha256: String,
    pub ace_profile: String,
    pub age_schema: String,
    pub entry_module: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub logical_services: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AceBytecodeUnit {
    pub name: String,
    pub owner_schema: String,
    pub owner_module: String,
    pub abc_bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AceBytecodeBundle {
    pub format_version: String,
    pub entry_module: String,
    pub units: Vec<AceBytecodeUnit>,
}

/// PLAN-024: 可直接挂载完整 `NodeDesktopBridge` 会话的纯 ABC 远程应用包（零 `.at` 源码）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AceRemoteAppBundle {
    pub format_version: String,
    pub entry_module: String,
    pub program: ComponentEventBytecodeBundle,
    pub view: BytecodeViewDescriptor,
}

#[derive(Clone, Debug)]
pub struct AdmissionPolicy {
    pub allowed_ace_profiles: Vec<String>,
    pub allowed_age_schemas: Vec<String>,
    pub max_manifest_bytes: usize,
    pub max_artifact_bytes: usize,
}

impl Default for AdmissionPolicy {
    fn default() -> Self {
        Self {
            allowed_ace_profiles: vec![DEFAULT_ACE_PROFILE.to_string()],
            allowed_age_schemas: vec![DEFAULT_AGE_SCHEMA.to_string()],
            max_manifest_bytes: 64 * 1024,
            max_artifact_bytes: 512 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteAppRefusal {
    UnregisteredLocalIdentity(String),
    UnregisteredRemoteAuthority(String),
    InvalidAddress(String),
    DownloadFailed(String),
    Cancelled(String),
    StaleGeneration(String),
    UnauthorizedPublisher(String),
    IntegrityMismatch(String),
    IncompatibleRuntime(String),
    BytecodeVerifyFailed(String),
    BytecodeAgeSeamMissing(String),
    ExecutionOrMountFailed(String),
}

impl std::fmt::Display for RemoteAppRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnregisteredLocalIdentity(m) => write!(f, "unregistered_local_identity: {m}"),
            Self::UnregisteredRemoteAuthority(m) => {
                write!(f, "unregistered_remote_authority: {m}")
            }
            Self::InvalidAddress(m) => write!(f, "invalid_address: {m}"),
            Self::DownloadFailed(m) => write!(f, "download_failed: {m}"),
            Self::Cancelled(m) => write!(f, "cancelled: {m}"),
            Self::StaleGeneration(m) => write!(f, "stale_generation: {m}"),
            Self::UnauthorizedPublisher(m) => write!(f, "unauthorized_publisher: {m}"),
            Self::IntegrityMismatch(m) => write!(f, "integrity_mismatch: {m}"),
            Self::IncompatibleRuntime(m) => write!(f, "incompatible_runtime: {m}"),
            Self::BytecodeVerifyFailed(m) => write!(f, "bytecode_verify_failed: {m}"),
            Self::BytecodeAgeSeamMissing(m) => write!(f, "bytecode_age_seam_missing: {m}"),
            Self::ExecutionOrMountFailed(m) => write!(f, "execution_or_mount_failed: {m}"),
        }
    }
}

impl std::error::Error for RemoteAppRefusal {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteAppAuditRecord {
    pub https_origin: String,
    pub publisher: String,
    pub app_id: String,
    pub version: String,
    pub artifact_kind: ArtifactKind,
    pub artifact_sha256: String,
    pub public_api_used: Vec<String>,
    pub download_ok: bool,
    pub integrity_ok: bool,
    pub publisher_ok: bool,
    pub compat_ok: bool,
    pub mounted_ok: bool,
    pub source_compiles: u64,
    pub outcome: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn is_valid_authority(authority: &str) -> bool {
    !authority.is_empty()
        && authority
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

/// 严格解析远程 `app://<authority>/<app-route>/` 地址。
pub fn parse_remote_app_uri(input: &str) -> Result<RemoteAppAddress, RemoteAppRefusal> {
    let trimmed = input.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "missing scheme in {trimmed:?}"
        )));
    };
    if scheme != "app" {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "expected app:// scheme, got {scheme:?}"
        )));
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(RemoteAppRefusal::InvalidAddress(
            "query/fragment not supported on app://".to_string(),
        ));
    }
    let Some((authority, tail)) = rest.split_once('/') else {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "remote app URI must include non-root app route: {trimmed:?}"
        )));
    };
    if authority.contains('@') || authority.contains(':') {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "userinfo/port not supported in authority {authority:?}"
        )));
    }
    if !is_valid_authority(authority) {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "invalid authority {authority:?}"
        )));
    }
    let route = format!("/{tail}");
    if route == "/" || route.contains("//") || route.split('/').any(|seg| seg == "..") {
        return Err(RemoteAppRefusal::InvalidAddress(format!(
            "invalid remote app route {route:?}"
        )));
    }
    let normalized_route = if route.ends_with('/') {
        route
    } else {
        format!("{route}/")
    };
    Ok(RemoteAppAddress {
        authority: authority.to_string(),
        route: normalized_route,
    })
}

fn looks_like_local_identity(trimmed: &str, local_apps: &[ShellApp]) -> bool {
    if !trimmed.contains("://") {
        return true;
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("app") {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            if authority.eq_ignore_ascii_case("auto")
                || authority.to_ascii_lowercase().starts_with("auto.")
                || local_apps
                    .iter()
                    .any(|a| a.identity.eq_ignore_ascii_case(authority))
            {
                return true;
            }
        }
    }
    false
}

/// 分流本地 `app://` 与远程 `app://`：
/// - `app://auto.*` 与本地登记应用严格走本地路径，未登记本地名具名拒绝（零网络）。
/// - 远程 `app://<authority>/<app-route>/` 仅解析已登记发布者，不隐式发起 DNS/HTTPS。
pub fn resolve_app_target(
    input: &str,
    local_apps: &[ShellApp],
    remote_registry: &RemotePublisherRegistry,
) -> Result<AppRouteTarget, RemoteAppRefusal> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(RemoteAppRefusal::InvalidAddress("empty address".to_string()));
    }
    if looks_like_local_identity(trimmed, local_apps) {
        return resolve_address(trimmed, local_apps)
            .map(AppRouteTarget::Local)
            .map_err(|e| RemoteAppRefusal::UnregisteredLocalIdentity(e.0));
    }
    let addr = parse_remote_app_uri(trimmed)?;
    let entry = remote_registry
        .find_by_authority(&addr.authority)
        .ok_or_else(|| {
            RemoteAppRefusal::UnregisteredRemoteAuthority(format!(
                "remote authority {:?} is not registered",
                addr.authority
            ))
        })?;
    let origin = entry.https_origin.trim_end_matches('/');
    let prefix = entry.manifest_path_prefix.trim_matches('/');
    let route_trimmed = addr.route.trim_matches('/');
    let manifest_url = if prefix.is_empty() {
        format!("{origin}/{route_trimmed}/manifest.json")
    } else {
        format!("{origin}/{prefix}/{route_trimmed}/manifest.json")
    };
    Ok(AppRouteTarget::Remote(RemoteAppRoute {
        canonical: addr.canonical(),
        app_id: addr.app_id(),
        authority: addr.authority,
        route: addr.route,
        https_origin: origin.to_string(),
        manifest_url,
        expected_publisher: entry.publisher_id.clone(),
    }))
}

pub struct RemoteAppClient {
    http: reqwest::blocking::Client,
}

impl RemoteAppClient {
    pub fn with_ca_pem(ca_pem: &[u8]) -> Result<Self, RemoteAppRefusal> {
        let cert = reqwest::Certificate::from_pem(ca_pem)
            .map_err(|e| RemoteAppRefusal::DownloadFailed(format!("invalid CA pem: {e}")))?;
        let http = reqwest::blocking::Client::builder()
            .tls_built_in_root_certs(false)
            .add_root_certificate(cert)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| RemoteAppRefusal::DownloadFailed(format!("http client build: {e}")))?;
        Ok(Self { http })
    }

    pub fn fetch_bytes(
        &self,
        url: &str,
        expected_origin: &str,
        max_bytes: usize,
        cancel: &AtomicBool,
        current_gen: &AtomicU64,
        expected_gen: u64,
    ) -> Result<Vec<u8>, RemoteAppRefusal> {
        Self::check_liveness(cancel, current_gen, expected_gen)?;
        ensure_same_https_origin(url, expected_origin)?;
        let mut resp = self
            .http
            .get(url)
            .send()
            .map_err(|e| RemoteAppRefusal::DownloadFailed(format!("request {url}: {e}")))?;
        Self::check_liveness(cancel, current_gen, expected_gen)?;
        if !resp.status().is_success() {
            return Err(RemoteAppRefusal::DownloadFailed(format!(
                "HTTP {} for {url}",
                resp.status()
            )));
        }
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            Self::check_liveness(cancel, current_gen, expected_gen)?;
            match resp.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() + n > max_bytes {
                        return Err(RemoteAppRefusal::DownloadFailed(format!(
                            "response exceeded limit ({max_bytes} bytes)"
                        )));
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) => {
                    Self::check_liveness(cancel, current_gen, expected_gen)?;
                    return Err(RemoteAppRefusal::DownloadFailed(format!(
                        "read body {url}: {e}"
                    )));
                }
            }
        }
        Self::check_liveness(cancel, current_gen, expected_gen)?;
        Ok(buf)
    }

    fn check_liveness(
        cancel: &AtomicBool,
        current_gen: &AtomicU64,
        expected_gen: u64,
    ) -> Result<(), RemoteAppRefusal> {
        if cancel.load(Ordering::Relaxed) {
            return Err(RemoteAppRefusal::Cancelled(
                "navigation cancelled".to_string(),
            ));
        }
        if current_gen.load(Ordering::Relaxed) != expected_gen {
            return Err(RemoteAppRefusal::StaleGeneration(format!(
                "superseded generation {expected_gen}"
            )));
        }
        Ok(())
    }

    pub fn fetch_and_validate_package(
        &self,
        route: &RemoteAppRoute,
        policy: &AdmissionPolicy,
        cancel: &AtomicBool,
        current_gen: &AtomicU64,
        expected_gen: u64,
    ) -> Result<(RemoteAppManifest, Vec<u8>, String), RemoteAppRefusal> {
        let manifest_bytes = self.fetch_bytes(
            &route.manifest_url,
            &route.https_origin,
            policy.max_manifest_bytes,
            cancel,
            current_gen,
            expected_gen,
        )?;
        let manifest: RemoteAppManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| {
            RemoteAppRefusal::DownloadFailed(format!("invalid manifest JSON: {e}"))
        })?;
        if manifest.publisher != route.expected_publisher {
            return Err(RemoteAppRefusal::UnauthorizedPublisher(format!(
                "publisher {:?} != expected {:?}",
                manifest.publisher, route.expected_publisher
            )));
        }
        if manifest.app_id != route.app_id {
            return Err(RemoteAppRefusal::UnauthorizedPublisher(format!(
                "manifest app_id {:?} != expected {:?}",
                manifest.app_id, route.app_id
            )));
        }
        if !policy
            .allowed_ace_profiles
            .iter()
            .any(|p| p == &manifest.ace_profile)
        {
            return Err(RemoteAppRefusal::IncompatibleRuntime(format!(
                "unsupported ace_profile {:?}",
                manifest.ace_profile
            )));
        }
        if !policy
            .allowed_age_schemas
            .iter()
            .any(|s| s == &manifest.age_schema)
        {
            return Err(RemoteAppRefusal::IncompatibleRuntime(format!(
                "unsupported age_schema {:?}",
                manifest.age_schema
            )));
        }
        let artifact_url = resolve_manifest_artifact_url(&route.https_origin, &manifest.artifact_url)?;
        let artifact_bytes = self.fetch_bytes(
            &artifact_url,
            &route.https_origin,
            policy.max_artifact_bytes,
            cancel,
            current_gen,
            expected_gen,
        )?;
        let actual_sha = sha256_hex(&artifact_bytes);
        if actual_sha != manifest.artifact_sha256 {
            return Err(RemoteAppRefusal::IntegrityMismatch(format!(
                "sha256 {actual_sha} != expected {}",
                manifest.artifact_sha256
            )));
        }
        Ok((manifest, artifact_bytes, actual_sha))
    }
}

fn ensure_same_https_origin(url: &str, expected_origin: &str) -> Result<(), RemoteAppRefusal> {
    if !url.starts_with("https://") {
        return Err(RemoteAppRefusal::DownloadFailed(format!(
            "non-HTTPS URL rejected: {url:?}"
        )));
    }
    let prefix = format!("{}/", expected_origin.trim_end_matches('/'));
    if url != expected_origin && !url.starts_with(&prefix) {
        return Err(RemoteAppRefusal::UnauthorizedPublisher(format!(
            "cross-origin URL {url:?} outside {expected_origin:?}"
        )));
    }
    Ok(())
}

fn resolve_manifest_artifact_url(
    origin: &str,
    artifact_url: &str,
) -> Result<String, RemoteAppRefusal> {
    if artifact_url.starts_with("http://") || artifact_url.starts_with("https://") {
        ensure_same_https_origin(artifact_url, origin)?;
        return Ok(artifact_url.to_string());
    }
    if artifact_url.starts_with('/') {
        return Ok(format!("{}{}", origin.trim_end_matches('/'), artifact_url));
    }
    Err(RemoteAppRefusal::DownloadFailed(format!(
        "unsupported artifact_url {artifact_url:?}"
    )))
}

pub struct ActiveRemoteSession {
    pub app_id: String,
    pub version: String,
    pub artifact_sha256: String,
    pub ui_session: i32,
    pub bridge: NodeDesktopBridge,
    pub audit: RemoteAppAuditRecord,
}

/// 远程应用槽位：隔离数据/缓存根，保证失败/拒绝/取消不破坏旧会话。
pub struct RemoteAppSlot {
    pub generation: AtomicU64,
    pub active: Option<ActiveRemoteSession>,
    pub remote_cache_root: PathBuf,
}

impl RemoteAppSlot {
    pub fn new(remote_cache_root: PathBuf) -> Self {
        Self {
            generation: AtomicU64::new(0),
            active: None,
            remote_cache_root,
        }
    }

    pub fn bump_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn install_and_mount_source(
        &mut self,
        expected_gen: u64,
        manifest: &RemoteAppManifest,
        source_bytes: &[u8],
        artifact_sha256: &str,
        route: &RemoteAppRoute,
    ) -> Result<RemoteAppAuditRecord, RemoteAppRefusal> {
        if manifest.artifact_kind != ArtifactKind::AutoSource {
            return Err(RemoteAppRefusal::IncompatibleRuntime(
                "install_and_mount_source requires AutoSource artifact".to_string(),
            ));
        }
        if self.generation.load(Ordering::Relaxed) != expected_gen {
            return Err(RemoteAppRefusal::StaleGeneration(format!(
                "stale generation {expected_gen} before compile"
            )));
        }
        let src = std::str::from_utf8(source_bytes).map_err(|e| {
            RemoteAppRefusal::ExecutionOrMountFailed(format!("source not UTF-8: {e}"))
        })?;
        let mut bridge = NodeDesktopBridge::load(src, &manifest.entry_module, 1)
            .map_err(RemoteAppRefusal::ExecutionOrMountFailed)?;
        if self.generation.load(Ordering::Relaxed) != expected_gen {
            return Err(RemoteAppRefusal::StaleGeneration(format!(
                "stale generation {expected_gen} before open"
            )));
        }
        let ui_session = bridge
            .open()
            .map_err(RemoteAppRefusal::ExecutionOrMountFailed)?;

        let cache_dir = self
            .remote_cache_root
            .join(manifest.app_id.replace('/', "_"))
            .join(&manifest.version);
        std::fs::create_dir_all(&cache_dir).map_err(|e| {
            RemoteAppRefusal::ExecutionOrMountFailed(format!("create remote cache dir: {e}"))
        })?;
        std::fs::write(cache_dir.join(&manifest.entry_module), source_bytes).map_err(|e| {
            RemoteAppRefusal::ExecutionOrMountFailed(format!("write remote cache source: {e}"))
        })?;

        if let Some(mut old) = self.active.take() {
            let _ = old.bridge.close_session();
        }
        let audit = RemoteAppAuditRecord {
            https_origin: route.https_origin.clone(),
            publisher: manifest.publisher.clone(),
            app_id: manifest.app_id.clone(),
            version: manifest.version.clone(),
            artifact_kind: ArtifactKind::AutoSource,
            artifact_sha256: artifact_sha256.to_string(),
            public_api_used: vec![
                "NodeDesktopBridge::load".to_string(),
                "NodeDesktopBridge::open".to_string(),
            ],
            download_ok: true,
            integrity_ok: true,
            publisher_ok: true,
            compat_ok: true,
            mounted_ok: true,
            source_compiles: 1,
            outcome: "mounted".to_string(),
        };
        self.active = Some(ActiveRemoteSession {
            app_id: manifest.app_id.clone(),
            version: manifest.version.clone(),
            artifact_sha256: artifact_sha256.to_string(),
            ui_session,
            bridge,
            audit: audit.clone(),
        });
        Ok(audit)
    }

    /// PLAN-024：从已下载校验的 `AceRemoteAppBundle`（`ace.avab.v2`）零源码编译直接挂载
    /// 真实 `NodeDesktopBridge` 会话（`mounted_ok = true`、`source_compiles = 0`）。
    pub fn install_and_mount_bytecode(
        &mut self,
        expected_gen: u64,
        manifest: &RemoteAppManifest,
        bundle_bytes: &[u8],
        artifact_sha256: &str,
        route: &RemoteAppRoute,
    ) -> Result<RemoteAppAuditRecord, RemoteAppRefusal> {
        if manifest.artifact_kind != ArtifactKind::AceBytecode {
            return Err(RemoteAppRefusal::IncompatibleRuntime(
                "install_and_mount_bytecode requires AceBytecode artifact".to_string(),
            ));
        }
        if self.generation.load(Ordering::Relaxed) != expected_gen {
            return Err(RemoteAppRefusal::StaleGeneration(format!(
                "stale generation {expected_gen} before bytecode decode"
            )));
        }
        let bundle: AceRemoteAppBundle = serde_json::from_slice(bundle_bytes).map_err(|e| {
            RemoteAppRefusal::BytecodeVerifyFailed(format!("decode remote ABC bundle: {e}"))
        })?;
        if bundle.format_version != BYTECODE_MOUNT_FORMAT_VERSION {
            return Err(RemoteAppRefusal::IncompatibleRuntime(format!(
                "unsupported remote ABC bundle format {:?}",
                bundle.format_version
            )));
        }
        let program = ComponentEventSessionProgram::from_abc_bundle(&bundle.program)
            .map_err(RemoteAppRefusal::BytecodeVerifyFailed)?;
        let mut bridge = NodeDesktopBridge::load_bytecode(
            program,
            &bundle.view,
            &bundle.entry_module,
            1,
        )
        .map_err(RemoteAppRefusal::ExecutionOrMountFailed)?;
        if self.generation.load(Ordering::Relaxed) != expected_gen {
            return Err(RemoteAppRefusal::StaleGeneration(format!(
                "stale generation {expected_gen} before bytecode open"
            )));
        }
        let ui_session = bridge
            .open()
            .map_err(RemoteAppRefusal::ExecutionOrMountFailed)?;

        let cache_dir = self
            .remote_cache_root
            .join(manifest.app_id.replace('/', "_"))
            .join(&manifest.version);
        std::fs::create_dir_all(&cache_dir).map_err(|e| {
            RemoteAppRefusal::ExecutionOrMountFailed(format!("create remote cache dir: {e}"))
        })?;
        std::fs::write(cache_dir.join("bundle.avab.json"), bundle_bytes).map_err(|e| {
            RemoteAppRefusal::ExecutionOrMountFailed(format!("write remote cache bytecode: {e}"))
        })?;

        if let Some(mut old) = self.active.take() {
            let _ = old.bridge.close_session();
        }
        let audit = RemoteAppAuditRecord {
            https_origin: route.https_origin.clone(),
            publisher: manifest.publisher.clone(),
            app_id: manifest.app_id.clone(),
            version: manifest.version.clone(),
            artifact_kind: ArtifactKind::AceBytecode,
            artifact_sha256: artifact_sha256.to_string(),
            public_api_used: vec![
                "ace_av::component_event_sessions::ComponentEventSessionProgram::from_abc_bundle"
                    .to_string(),
                "auto_ui_runtime::ui::ace_node_desktop::NodeDesktopBridge::load_bytecode"
                    .to_string(),
                "NodeDesktopBridge::open".to_string(),
            ],
            download_ok: true,
            integrity_ok: true,
            publisher_ok: true,
            compat_ok: true,
            mounted_ok: true,
            source_compiles: 0,
            outcome: "mounted_bytecode".to_string(),
        };
        self.active = Some(ActiveRemoteSession {
            app_id: manifest.app_id.clone(),
            version: manifest.version.clone(),
            artifact_sha256: artifact_sha256.to_string(),
            ui_session,
            bridge,
            audit: audit.clone(),
        });
        Ok(audit)
    }

    pub fn close_active(&mut self) -> Result<Option<i32>, String> {
        let Some(mut session) = self.active.take() else {
            return Ok(None);
        };
        let ui_session = session.ui_session;
        session.bridge.close_session()?;
        drop(session);
        Ok(Some(ui_session))
    }
}

/// Producer：从 Auto 源码编译并导出可零源码编译挂载的纯 ABC 远程应用包（`ace.avab.v2`）。
pub fn produce_remote_abc_app_bundle(
    src: &str,
    module_path: &str,
) -> Result<AceRemoteAppBundle, String> {
    let compiled =
        ComponentEventSessionProgram::compile(src, module_path, LegacyWidgetAlias::Reject)?;
    let program = compiled.to_abc_bundle()?;
    let view = export_bytecode_view_descriptor(src)?;
    Ok(AceRemoteAppBundle {
        format_version: BYTECODE_MOUNT_FORMAT_VERSION.to_string(),
        entry_module: module_path.to_string(),
        program,
        view,
    })
}

/// Producer：从 Auto 源码编译并编码真实 `AVAB` v2 字节码单元包。
pub fn produce_counter_abc_bundle(
    src: &str,
    module_path: &str,
) -> Result<AceBytecodeBundle, String> {
    let program =
        ComponentEventSessionProgram::compile(src, module_path, LegacyWidgetAlias::Reject)?;
    let mut units = Vec::with_capacity(program.codes().len());
    for fc in program.codes() {
        let module = fc.unit().module();
        let abc_bytes = WireCodec::LegacyAbc
            .encode(module)
            .map_err(|e| format!("encode AVAB unit `{}`: {e:?}", fc.name()))?;
        units.push(AceBytecodeUnit {
            name: fc.name().to_string(),
            owner_schema: module.owner.schema.clone(),
            owner_module: module.owner.module.clone(),
            abc_bytes,
        });
    }
    Ok(AceBytecodeBundle {
        format_version: BYTECODE_FORMAT_VERSION.to_string(),
        entry_module: module_path.to_string(),
        units,
    })
}

/// 独立消费者：零源码、零源码编译，对下载到的 `AVAB` 单元包执行真实 `admit_bytes` 校验。
pub fn admit_remote_bytecode_bundle(
    bundle: &AceBytecodeBundle,
) -> Result<usize, RemoteAppRefusal> {
    if bundle.format_version != BYTECODE_FORMAT_VERSION {
        return Err(RemoteAppRefusal::IncompatibleRuntime(format!(
            "unsupported bytecode bundle format {:?}",
            bundle.format_version
        )));
    }
    if bundle.units.is_empty() {
        return Err(RemoteAppRefusal::BytecodeVerifyFailed(
            "empty bytecode unit bundle".to_string(),
        ));
    }
    for unit in &bundle.units {
        if !(unit.abc_bytes.starts_with(b"AVAB")
            || unit.abc_bytes.starts_with(b"AVAD")
            || unit.abc_bytes.starts_with(b"AVAU"))
        {
            return Err(RemoteAppRefusal::BytecodeVerifyFailed(format!(
                "unit {:?} missing ABC magic (AVAB/AVAD/AVAU)",
                unit.name
            )));
        }
        let mut decoded = WireCodec::LegacyAbc.decode(&unit.abc_bytes).map_err(|e| {
            RemoteAppRefusal::BytecodeVerifyFailed(format!(
                "unit {:?} decode_abc failed: {e:?}",
                unit.name
            ))
        })?;
        decoded.module.owner.schema = unit.owner_schema.clone();
        decoded.module.owner.module = unit.owner_module.clone();
        WireCodec::LegacyAbc
            .admit_bytes(&unit.abc_bytes, &decoded.module.owner)
            .map_err(|e| {
                RemoteAppRefusal::BytecodeVerifyFailed(format!(
                    "unit {:?} verify_abc_bytes failed: {e:?}",
                    unit.name
                ))
            })?;
    }
    Ok(bundle.units.len())
}

/// 尝试将已校验的 ACE 字节码包挂载为真实 AGE 会话：
/// 在固定版本 `auto-lang c2dc31a5` / `auto-ui 050d70bd` 下，先完成全部单元的
/// `admit_bytes` 校验，再诚实返回具名的 ACE→AGE 公开接缝缺口，不回落源码。
pub fn try_mount_remote_bytecode_session(
    bundle: &AceBytecodeBundle,
    route: &RemoteAppRoute,
    manifest: &RemoteAppManifest,
    artifact_sha256: &str,
) -> Result<RemoteAppAuditRecord, (RemoteAppRefusal, RemoteAppAuditRecord)> {
    match admit_remote_bytecode_bundle(bundle) {
        Ok(unit_count) => {
            let refusal = RemoteAppRefusal::BytecodeAgeSeamMissing(format!(
                "admitted {unit_count} AVAB units with 0 source compiles, but AGE session mount lacks public bytecode seams: \
                 ACE(auto-lang): ComponentEventSessionProgram::from_abc_bundle + portable MirGlobal/component metadata codec; \
                 AGE(auto-ui): serialized ComponentDescription/view descriptor + AceStateEngine::from_program + NodeDesktopBridge::load_bytecode"
            ));
            let audit = RemoteAppAuditRecord {
                https_origin: route.https_origin.clone(),
                publisher: manifest.publisher.clone(),
                app_id: manifest.app_id.clone(),
                version: manifest.version.clone(),
                artifact_kind: ArtifactKind::AceBytecode,
                artifact_sha256: artifact_sha256.to_string(),
                public_api_used: vec![
                    "ace_av::wire::WireCodec::LegacyAbc::admit_bytes".to_string(),
                ],
                download_ok: true,
                integrity_ok: true,
                publisher_ok: true,
                compat_ok: true,
                mounted_ok: false,
                source_compiles: 0,
                outcome: refusal.to_string(),
            };
            Err((refusal, audit))
        }
        Err(refusal) => {
            let audit = RemoteAppAuditRecord {
                https_origin: route.https_origin.clone(),
                publisher: manifest.publisher.clone(),
                app_id: manifest.app_id.clone(),
                version: manifest.version.clone(),
                artifact_kind: ArtifactKind::AceBytecode,
                artifact_sha256: artifact_sha256.to_string(),
                public_api_used: vec![
                    "ace_av::wire::WireCodec::LegacyAbc::admit_bytes".to_string(),
                ],
                download_ok: true,
                integrity_ok: true,
                publisher_ok: true,
                compat_ok: true,
                mounted_ok: false,
                source_compiles: 0,
                outcome: refusal.to_string(),
            };
            Err((refusal, audit))
        }
    }
}

/// PLAN-030 bridge: verify a remote `app://` manifest's Ed25519 publisher signature
/// and optional artifact SHA-256 digest against a pinned `PublisherTrustStore`.
pub fn verify_signed_manifest(
    trust_store: &crate::app_sandbox::PublisherTrustStore,
    publisher_id: &str,
    manifest_bytes: &[u8],
    signature_hex: &str,
    artifact_bytes: Option<&[u8]>,
    expected_sha256_hex: Option<&str>,
) -> Result<(), String> {
    trust_store.verify_manifest_and_artifact(
        publisher_id,
        manifest_bytes,
        signature_hex,
        artifact_bytes,
        expected_sha256_hex,
    )
}
