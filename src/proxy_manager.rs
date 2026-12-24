//! Controlled `browser.proxy` host primitive, safe PAC compiler, and localhost PAC server (PLAN-022).
//!
//! Incorporates PLAN-020 empirical WebView2 findings:
//! - `--proxy-pac-url` overrides `--proxy-server` when both are supplied, so we always emit
//!   mutually exclusive WebView2 proxy arguments.
//! - Unreachable external `--proxy-pac-url` silently falls back to `DIRECT` in Chromium/WebView2;
//!   therefore `AutoSwitch` is always served from a host-owned loopback `LocalPacServer`
//!   (`127.0.0.1:0/proxy.pac`) whose script is compiled & validated by the host.

use auto_host_runtime::state_file::atomic_write;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const MAX_PROXY_HOST_BYTES: usize = 253;
pub const MAX_BYPASS_ENTRIES: usize = 64;
pub const MAX_BYPASS_ENTRY_BYTES: usize = 128;
pub const MAX_PAC_RULES: usize = 256;
pub const MAX_PATTERN_BYTES: usize = 253;
pub const MAX_PAC_SCRIPT_BYTES: usize = 2 * 1024 * 1024;
/// PLAN-054: Verified working default proxy combination (global SOCKS5 `127.0.0.1:10808`).
pub const DEFAULT_PROXY_HOST: &str = "127.0.0.1";
pub const DEFAULT_PROXY_PORT: u16 = 10808;
pub const DEFAULT_PROXY_HOST_PORT: &str = "127.0.0.1:10808";

pub fn default_proxy_config() -> ProxyConfig {
    ProxyConfig::Fixed {
        endpoint: ProxyEndpoint {
            scheme: ProxyScheme::Socks5,
            host: DEFAULT_PROXY_HOST.into(),
            port: DEFAULT_PROXY_PORT,
        },
        bypass_list: vec!["localhost".into(), "127.0.0.1".into()],
    }
}
const LOCAL_PROXY_PROBE_TIMEOUT: Duration = Duration::from_millis(200);

/// Best-effort protocol probe for loopback proxy ports.
/// Returns `Some(ProxyScheme::Socks5)` only when a loopback host replies to a
/// standard SOCKS5 no-auth greeting (`0x05 0x01 0x00`) with version byte `0x05`.
/// Non-loopback hosts return `None` immediately without opening any socket.
pub fn probe_local_proxy_protocol(host: &str, port: u16) -> Option<ProxyScheme> {
    if port == 0 {
        return None;
    }
    let normalized = host.trim().to_ascii_lowercase();
    let ip = match normalized.as_str() {
        "127.0.0.1" | "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        "::1" | "[::1]" => IpAddr::V6(Ipv6Addr::LOCALHOST),
        _ => return None,
    };
    let addr = SocketAddr::new(ip, port);
    let mut stream = TcpStream::connect_timeout(&addr, LOCAL_PROXY_PROBE_TIMEOUT).ok()?;
    let _ = stream.set_read_timeout(Some(LOCAL_PROXY_PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(LOCAL_PROXY_PROBE_TIMEOUT));
    stream.write_all(&[0x05, 0x01, 0x00]).ok()?;
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).ok()?;
    (reply[0] == 0x05).then_some(ProxyScheme::Socks5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyScheme {
    Http,
    Https,
    Socks4,
    Socks5,
}

impl ProxyScheme {
    pub fn cli_scheme(self) -> &'static str {
        match self {
            ProxyScheme::Http => "http",
            ProxyScheme::Https => "https",
            ProxyScheme::Socks4 => "socks4",
            ProxyScheme::Socks5 => "socks5",
        }
    }

    pub fn pac_keyword(self) -> &'static str {
        match self {
            ProxyScheme::Http => "PROXY",
            ProxyScheme::Https => "HTTPS",
            ProxyScheme::Socks4 => "SOCKS",
            ProxyScheme::Socks5 => "SOCKS5",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyEndpoint {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProxyTarget {
    Direct,
    Fixed(ProxyEndpoint),
}

impl ProxyTarget {
    fn pac_directive(&self) -> String {
        match self {
            ProxyTarget::Direct => "DIRECT".to_string(),
            ProxyTarget::Fixed(ep) => format!("{} {}:{}", ep.scheme.pac_keyword(), ep.host, ep.port),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyRule {
    pub pattern: String,
    pub target: ProxyTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProxyConfig {
    Direct,
    System,
    Fixed {
        endpoint: ProxyEndpoint,
        #[serde(default)]
        bypass_list: Vec<String>,
    },
    /// PLAN-050: per-protocol mapping (e.g. `https=socks5://127.0.0.1:1080;http=http://127.0.0.1:7890`).
    ProtocolMap {
        #[serde(default)]
        http: Option<ProxyEndpoint>,
        #[serde(default)]
        https: Option<ProxyEndpoint>,
        #[serde(default)]
        fallback: Option<ProxyEndpoint>,
        #[serde(default)]
        bypass_list: Vec<String>,
    },
    AutoSwitch {
        rules: Vec<ProxyRule>,
        fallback: ProxyTarget,
    },
    /// PLAN-051: full custom PAC script (used by ZeroOmega Switch/RuleList/Pac profiles).
    PacScript {
        script: String,
        #[serde(default)]
        label: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "owner", content = "plugin_id", rename_all = "snake_case")]
pub enum ProxyPolicyOwner {
    Builtin,
    ApePlugin(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyAuditEntry {
    pub revision: u64,
    pub actor: String,
    pub accepted: bool,
    pub reason: String,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedProxyState {
    version: u32,
    revision: u64,
    #[serde(default = "default_true")]
    enabled: bool,
    last_builtin_policy: ProxyConfig,
    active_policy: ProxyConfig,
    owner: ProxyPolicyOwner,
}

// ---------------------------------------------------------------------------
// Strict Input Validation & Safe PAC Compiler
// ---------------------------------------------------------------------------

fn validate_host(host: &str) -> Result<(), String> {
    if host.is_empty() || host.len() > MAX_PROXY_HOST_BYTES {
        return Err("proxy host must be 1..=253 bytes".into());
    }
    if !host.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
    }) {
        return Err(format!("invalid characters in proxy host `{host}`"));
    }
    Ok(())
}

fn validate_endpoint(ep: &ProxyEndpoint) -> Result<(), String> {
    validate_host(&ep.host)?;
    if ep.port == 0 {
        return Err("proxy port must be 1..=65535".into());
    }
    Ok(())
}

fn validate_target(target: &ProxyTarget) -> Result<(), String> {
    match target {
        ProxyTarget::Direct => Ok(()),
        ProxyTarget::Fixed(ep) => validate_endpoint(ep),
    }
}

fn validate_bypass_entry(entry: &str) -> Result<(), String> {
    if entry.is_empty() || entry.len() > MAX_BYPASS_ENTRY_BYTES {
        return Err("bypass entry must be 1..=128 bytes".into());
    }
    if !entry.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'*' | b':' | b'/' | b'<' | b'>')
    }) {
        return Err(format!("invalid characters in bypass entry `{entry}`"));
    }
    Ok(())
}

fn validate_rule_pattern(pattern: &str) -> Result<(), String> {
    if pattern.is_empty() || pattern.len() > MAX_PATTERN_BYTES {
        return Err("rule pattern must be 1..=253 bytes".into());
    }
    let rest = pattern.strip_prefix("*.").unwrap_or(pattern);
    if rest.is_empty() || rest.contains('*') {
        return Err(format!("invalid wildcard in rule pattern `{pattern}`"));
    }
    if !rest
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return Err(format!("invalid characters in rule pattern `{pattern}`"));
    }
    Ok(())
}

pub fn validate_proxy_config(cfg: &ProxyConfig) -> Result<(), String> {
    match cfg {
        ProxyConfig::Direct | ProxyConfig::System => Ok(()),
        ProxyConfig::Fixed {
            endpoint,
            bypass_list,
        } => {
            validate_endpoint(endpoint)?;
            if bypass_list.len() > MAX_BYPASS_ENTRIES {
                return Err(format!("bypass_list exceeds {MAX_BYPASS_ENTRIES} entries"));
            }
            for entry in bypass_list {
                validate_bypass_entry(entry)?;
            }
            Ok(())
        }
        ProxyConfig::ProtocolMap {
            http,
            https,
            fallback,
            bypass_list,
        } => {
            if http.is_none() && https.is_none() && fallback.is_none() {
                return Err("protocol_map requires at least one of http, https, or fallback".into());
            }
            if let Some(ep) = http {
                validate_endpoint(ep)?;
            }
            if let Some(ep) = https {
                validate_endpoint(ep)?;
            }
            if let Some(ep) = fallback {
                validate_endpoint(ep)?;
            }
            if bypass_list.len() > MAX_BYPASS_ENTRIES {
                return Err(format!("bypass_list exceeds {MAX_BYPASS_ENTRIES} entries"));
            }
            for entry in bypass_list {
                validate_bypass_entry(entry)?;
            }
            Ok(())
        }
        ProxyConfig::AutoSwitch { rules, fallback } => {
            if rules.len() > MAX_PAC_RULES {
                return Err(format!("auto_switch rules exceed {MAX_PAC_RULES} entries"));
            }
            validate_target(fallback)?;
            for rule in rules {
                validate_rule_pattern(&rule.pattern)?;
                validate_target(&rule.target)?;
            }
            Ok(())
        }
        ProxyConfig::PacScript { script, .. } => {
            if script.trim().is_empty() {
                return Err("PAC script must not be empty".into());
            }
            if script.len() > MAX_PAC_SCRIPT_BYTES {
                return Err(format!("PAC script exceeds {MAX_PAC_SCRIPT_BYTES} bytes"));
            }
            if script.contains('\0') {
                return Err("PAC script must not contain NUL bytes".into());
            }
            if !script.contains("FindProxyForURL") {
                return Err("PAC script must define FindProxyForURL".into());
            }
            Ok(())
        }
    }
}

pub fn compile_pac_script(rules: &[ProxyRule], fallback: &ProxyTarget) -> Result<String, String> {
    if rules.len() > MAX_PAC_RULES {
        return Err(format!("auto_switch rules exceed {MAX_PAC_RULES} entries"));
    }
    validate_target(fallback)?;
    let mut out = String::from("function FindProxyForURL(url, host) {\n  var h = (host || '').toLowerCase();\n");
    for rule in rules {
        validate_rule_pattern(&rule.pattern)?;
        validate_target(&rule.target)?;
        let pat_lower = rule.pattern.to_ascii_lowercase();
        let directive = rule.target.pac_directive();
        if let Some(suffix) = pat_lower.strip_prefix("*.") {
            out.push_str(&format!(
                "  if (h === '{suffix}' || h.endsWith('.{suffix}')) return '{directive}';\n"
            ));
        } else {
            out.push_str(&format!(
                "  if (h === '{pat_lower}') return '{directive}';\n"
            ));
        }
    }
    out.push_str(&format!("  return '{}';\n}}\n", fallback.pac_directive()));
    Ok(out)
}

// ---------------------------------------------------------------------------
// Host-Owned Loopback PAC HTTP Server
// ---------------------------------------------------------------------------

struct LocalPacServer {
    port: u16,
    script: Arc<RwLock<String>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LocalPacServer {
    fn start(initial_script: String) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("bind local PAC server failed: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("nonblocking PAC server failed: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("PAC local_addr failed: {e}"))?
            .port();
        let script = Arc::new(RwLock::new(initial_script));
        let stop = Arc::new(AtomicBool::new(false));
        let sc = Arc::clone(&script);
        let st = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("autoscape-local-pac".into())
            .spawn(move || {
                while !st.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut buf = [0u8; 1024];
                            let _ = stream.read(&mut buf);
                            let body = sc.read().map(|g| g.clone()).unwrap_or_else(|_| {
                                "function FindProxyForURL(u, h) { return 'DIRECT'; }\n".to_string()
                            });
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("spawn PAC server thread failed: {e}"))?;

        Ok(Self {
            port,
            script,
            stop,
            handle: Some(handle),
        })
    }

    fn update_script(&self, new_script: String) {
        if let Ok(mut guard) = self.script.write() {
            *guard = new_script;
        }
    }

    fn url(&self, revision: u64) -> String {
        format!("http://127.0.0.1:{}/proxy.pac?rev={revision}", self.port)
    }
}

impl Drop for LocalPacServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

// ---------------------------------------------------------------------------
// ProxyManager
// ---------------------------------------------------------------------------

pub struct ProxyManager {
    config_path: PathBuf,
    enabled: bool,
    last_builtin_policy: ProxyConfig,
    active_policy: ProxyConfig,
    owner: ProxyPolicyOwner,
    revision: u64,
    pac_server: Option<LocalPacServer>,
    audit_log: Vec<ProxyAuditEntry>,
    pub load_error: Option<String>,
}

impl ProxyManager {
    pub fn open(config_root: PathBuf) -> Self {
        let config_path = config_root.join("proxy.json");
        let mut load_error = None;
        let (enabled, last_builtin_policy, active_policy, owner, revision) =
            match std::fs::read_to_string(&config_path) {
                Ok(raw) => match serde_json::from_str::<PersistedProxyState>(&raw) {
                    Ok(st) if validate_proxy_config(&st.active_policy).is_ok()
                        && validate_proxy_config(&st.last_builtin_policy).is_ok() =>
                    {
                        (
                            st.enabled,
                            st.last_builtin_policy,
                            st.active_policy,
                            st.owner,
                            st.revision.max(1),
                        )
                    }
                    Ok(_) => {
                        load_error = Some(
                            "invalid persisted proxy.json; falling back to default SOCKS5 127.0.0.1:10808"
                                .into(),
                        );
                        (
                            true,
                            default_proxy_config(),
                            default_proxy_config(),
                            ProxyPolicyOwner::Builtin,
                            1,
                        )
                    }
                    Err(e) => {
                        load_error = Some(format!(
                            "corrupt proxy.json ({e}); falling back to default SOCKS5 127.0.0.1:10808"
                        ));
                        (
                            true,
                            default_proxy_config(),
                            default_proxy_config(),
                            ProxyPolicyOwner::Builtin,
                            1,
                        )
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                    true,
                    default_proxy_config(),
                    default_proxy_config(),
                    ProxyPolicyOwner::Builtin,
                    1,
                ),
                Err(e) => {
                    load_error = Some(format!(
                        "read proxy.json failed ({e}); falling back to default SOCKS5 127.0.0.1:10808"
                    ));
                    (
                        true,
                        default_proxy_config(),
                        default_proxy_config(),
                        ProxyPolicyOwner::Builtin,
                        1,
                    )
                }
            };

        let mut mgr = Self {
            config_path,
            enabled,
            last_builtin_policy,
            active_policy,
            owner,
            revision,
            pac_server: None,
            audit_log: Vec::new(),
            load_error,
        };
        if let Err(e) = mgr.sync_pac_server() {
            mgr.load_error = Some(e);
        }
        mgr
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<u64, String> {
        let prev = self.enabled;
        let prev_rev = self.revision;
        self.enabled = enabled;
        self.revision = self.revision.saturating_add(1);
        if let Err(err) = self.persist() {
            self.enabled = prev;
            self.revision = prev_rev;
            self.audit_log.push(ProxyAuditEntry {
                revision: self.revision,
                actor: "builtin:toggle".into(),
                accepted: false,
                reason: err.clone(),
            });
            return Err(err);
        }
        self.audit_log.push(ProxyAuditEntry {
            revision: self.revision,
            actor: "builtin:toggle".into(),
            accepted: true,
            reason: if enabled { "enabled" } else { "disabled" }.into(),
        });
        Ok(self.revision)
    }

    pub fn toggle_enabled(&mut self) -> Result<bool, String> {
        let next = !self.enabled;
        self.set_enabled(next)?;
        Ok(next)
    }

    /// Returns the persisted `host:port` string from `active_policy` (falling back
    /// to `last_builtin_policy`) so the UI input reflects the real configured endpoint.
    pub fn configured_host_port(&self) -> String {
        fn extract(cfg: &ProxyConfig) -> Option<String> {
            match cfg {
                ProxyConfig::Fixed { endpoint, .. } => {
                    Some(format!("{}:{}", endpoint.host, endpoint.port))
                }
                ProxyConfig::ProtocolMap {
                    https,
                    fallback,
                    http,
                    ..
                } => https
                    .as_ref()
                    .or(fallback.as_ref())
                    .or(http.as_ref())
                    .map(|ep| format!("{}:{}", ep.host, ep.port)),
                _ => None,
            }
        }
        extract(&self.active_policy)
            .or_else(|| extract(&self.last_builtin_policy))
            .unwrap_or_default()
    }

    pub fn summary_badge(&self) -> String {
        if !self.enabled {
            return "代理: 关".into();
        }
        match &self.active_policy {
            ProxyConfig::Direct => "代理: 直连".into(),
            ProxyConfig::System => "代理: 系统".into(),
            ProxyConfig::Fixed { endpoint, .. } => match endpoint.scheme {
                ProxyScheme::Socks5 => "代理: SOCKS5".into(),
                ProxyScheme::Socks4 => "代理: SOCKS4".into(),
                ProxyScheme::Https => "代理: HTTPS".into(),
                ProxyScheme::Http => "代理: HTTP".into(),
            },
            ProxyConfig::ProtocolMap { https, http, fallback, .. } => {
                if let Some(ep) = https {
                    if ep.scheme == ProxyScheme::Socks5 {
                        return "代理: HTTPS→SOCKS5".into();
                    }
                    return format!("代理: HTTPS→{}", ep.scheme.cli_scheme().to_ascii_uppercase());
                }
                if http.is_some() || fallback.is_some() {
                    return "代理: 协议映射".into();
                }
                "代理: 关".into()
            }
            ProxyConfig::AutoSwitch { .. } => "代理: 自动分流".into(),
            ProxyConfig::PacScript { label, .. } => {
                if label.trim().is_empty() {
                    "代理: PAC".into()
                } else {
                    format!("代理: {label}")
                }
            }
        }
    }

    /// Returns a single upstream proxy URL for host `reqwest` clients when enabled.
    pub fn reqwest_proxy_url(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        match &self.active_policy {
            ProxyConfig::Fixed { endpoint, .. } => Some(format!(
                "{}://{}:{}",
                endpoint.scheme.cli_scheme(),
                endpoint.host,
                endpoint.port
            )),
            ProxyConfig::ProtocolMap {
                https,
                http,
                fallback,
                ..
            } => https
                .as_ref()
                .or(fallback.as_ref())
                .or(http.as_ref())
                .map(|ep| format!("{}://{}:{}", ep.scheme.cli_scheme(), ep.host, ep.port)),
            ProxyConfig::Direct
            | ProxyConfig::System
            | ProxyConfig::AutoSwitch { .. }
            | ProxyConfig::PacScript { .. } => None,
        }
    }

    pub fn active_policy(&self) -> &ProxyConfig {
        &self.active_policy
    }

    pub fn last_builtin_policy(&self) -> &ProxyConfig {
        &self.last_builtin_policy
    }

    pub fn owner(&self) -> &ProxyPolicyOwner {
        &self.owner
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn audit_log(&self) -> &[ProxyAuditEntry] {
        &self.audit_log
    }

    pub fn pac_url(&self) -> Option<String> {
        if matches!(
            self.active_policy,
            ProxyConfig::AutoSwitch { .. } | ProxyConfig::PacScript { .. }
        ) {
            self.pac_server.as_ref().map(|s| s.url(self.revision))
        } else {
            None
        }
    }

    fn sync_pac_server(&mut self) -> Result<(), String> {
        let maybe_script = match &self.active_policy {
            ProxyConfig::AutoSwitch { rules, fallback } => Some(compile_pac_script(rules, fallback)?),
            ProxyConfig::PacScript { script, .. } => Some(script.clone()),
            _ => None,
        };
        if let Some(script) = maybe_script {
            if let Some(srv) = &self.pac_server {
                srv.update_script(script);
            } else {
                self.pac_server = Some(LocalPacServer::start(script)?);
            }
        }
        Ok(())
    }

    fn persist(&self) -> Result<(), String> {
        if let Some(parent) = self.config_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create proxy config dir failed: {e}"))?;
        }
        let payload = PersistedProxyState {
            version: 1,
            revision: self.revision,
            enabled: self.enabled,
            last_builtin_policy: self.last_builtin_policy.clone(),
            active_policy: self.active_policy.clone(),
            owner: self.owner.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| format!("serialize proxy.json failed: {e}"))?;
        atomic_write(&self.config_path, &bytes)
            .map_err(|e| format!("write proxy.json failed: {e}"))?;
        Ok(())
    }

    fn apply_validated(
        &mut self,
        actor: &str,
        owner: ProxyPolicyOwner,
        cfg: ProxyConfig,
        update_builtin_fallback: bool,
    ) -> Result<u64, String> {
        if let Err(err) = validate_proxy_config(&cfg) {
            self.audit_log.push(ProxyAuditEntry {
                revision: self.revision,
                actor: actor.to_string(),
                accepted: false,
                reason: err.clone(),
            });
            return Err(err);
        }

        let prev_active = self.active_policy.clone();
        let prev_builtin = self.last_builtin_policy.clone();
        let prev_owner = self.owner.clone();
        let prev_rev = self.revision;
        let prev_enabled = self.enabled;

        if !matches!(cfg, ProxyConfig::Direct) {
            self.enabled = true;
        }
        self.active_policy = cfg.clone();
        if update_builtin_fallback {
            self.last_builtin_policy = cfg;
        }
        self.owner = owner;
        self.revision = self.revision.saturating_add(1);

        if let Err(err) = self.sync_pac_server().and_then(|_| self.persist()) {
            self.enabled = prev_enabled;
            self.active_policy = prev_active;
            self.last_builtin_policy = prev_builtin;
            self.owner = prev_owner;
            self.revision = prev_rev;
            let _ = self.sync_pac_server();
            self.audit_log.push(ProxyAuditEntry {
                revision: self.revision,
                actor: actor.to_string(),
                accepted: false,
                reason: err.clone(),
            });
            return Err(err);
        }

        self.audit_log.push(ProxyAuditEntry {
            revision: self.revision,
            actor: actor.to_string(),
            accepted: true,
            reason: "applied".into(),
        });
        Ok(self.revision)
    }

    pub fn apply_builtin(&mut self, cfg: ProxyConfig) -> Result<u64, String> {
        self.apply_validated("builtin", ProxyPolicyOwner::Builtin, cfg, true)
    }

    pub fn apply_from_plugin(&mut self, plugin_id: &str, cfg: ProxyConfig) -> Result<u64, String> {
        self.apply_validated(
            plugin_id,
            ProxyPolicyOwner::ApePlugin(plugin_id.to_string()),
            cfg,
            false,
        )
    }

    pub fn record_refusal(&mut self, actor: &str, reason: impl Into<String>) {
        self.audit_log.push(ProxyAuditEntry {
            revision: self.revision,
            actor: actor.to_string(),
            accepted: false,
            reason: reason.into(),
        });
    }

    pub fn revert_if_owned_by(&mut self, plugin_id: &str) -> bool {
        if self.owner != ProxyPolicyOwner::ApePlugin(plugin_id.to_string()) {
            return false;
        }
        let fallback = self.last_builtin_policy.clone();
        let _ = self.apply_validated(
            &format!("revert:{plugin_id}"),
            ProxyPolicyOwner::Builtin,
            fallback,
            false,
        );
        true
    }

    /// Emits mutually exclusive WebView2 CLI proxy flags (never combining
    /// `--proxy-server` and `--proxy-pac-url`, per PLAN-020).
    pub fn webview2_proxy_args(&self) -> Vec<String> {
        if !self.enabled {
            return vec!["--no-proxy-server".into()];
        }
        match &self.active_policy {
            ProxyConfig::Direct => vec!["--no-proxy-server".into()],
            ProxyConfig::System => Vec::new(),
            ProxyConfig::Fixed {
                endpoint,
                bypass_list,
            } => {
                let mut args = vec![format!(
                    "--proxy-server={}://{}:{}",
                    endpoint.scheme.cli_scheme(),
                    endpoint.host,
                    endpoint.port
                )];
                if !bypass_list.is_empty() {
                    args.push(format!("--proxy-bypass-list={}", bypass_list.join(";")));
                }
                args
            }
            ProxyConfig::ProtocolMap {
                http,
                https,
                fallback,
                bypass_list,
            } => {
                let mut parts = Vec::new();
                if let Some(ep) = https {
                    parts.push(format!("https={}://{}:{}", ep.scheme.cli_scheme(), ep.host, ep.port));
                }
                if let Some(ep) = http {
                    parts.push(format!("http={}://{}:{}", ep.scheme.cli_scheme(), ep.host, ep.port));
                }
                if let Some(ep) = fallback {
                    parts.push(format!("{}://{}:{}", ep.scheme.cli_scheme(), ep.host, ep.port));
                }
                if parts.is_empty() {
                    return vec!["--no-proxy-server".into()];
                }
                let mut args = vec![format!("--proxy-server={}", parts.join(";"))];
                if !bypass_list.is_empty() {
                    args.push(format!("--proxy-bypass-list={}", bypass_list.join(";")));
                }
                args
            }
            ProxyConfig::AutoSwitch { .. } | ProxyConfig::PacScript { .. } => {
                if let Some(url) = self.pac_url() {
                    vec![format!("--proxy-pac-url={url}")]
                } else {
                    Vec::new()
                }
            }
        }
    }

    pub fn status_json(&self) -> serde_json::Value {
        let mode = match &self.active_policy {
            ProxyConfig::Direct => "direct",
            ProxyConfig::System => "system",
            ProxyConfig::Fixed { .. } => "fixed",
            ProxyConfig::ProtocolMap { .. } => "protocol_map",
            ProxyConfig::AutoSwitch { .. } => "auto_switch",
            ProxyConfig::PacScript { .. } => "pac_script",
        };
        serde_json::json!({
            "revision": self.revision,
            "enabled": self.enabled,
            "badge": self.summary_badge(),
            "owner": self.owner,
            "mode": mode,
            "pac_url": self.pac_url(),
            "proxy_args": self.webview2_proxy_args(),
            "reqwest_proxy_url": self.reqwest_proxy_url(),
        })
    }
}
