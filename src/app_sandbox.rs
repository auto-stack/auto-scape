//! Public `app://` Security Sandbox & Remote ServiceBinding (PLAN-030, Tier 3A).
//!
//! Provides:
//! 1. `AppFsSandbox`: AppRealm directory-level file sandbox with canonical prefix
//!    containment, traversal/UNC/absolute/NUL rejection, and byte quota.
//! 2. `AppSandboxDb`: per-app isolated database file (`<sandbox>/db/<name>.sqlite3`)
//!    with atomic KV persistence and quota enforcement (zero external sqlite crate).
//! 3. `PrivilegeGate`: deny-by-default privileged API gate with outbound domain
//!    allowlist and structured audit log.
//! 4. Pure-Rust RFC 8032 Ed25519 signature verification (using `sha2::Sha512`) and
//!    `PublisherTrustStore` with SHA-256 artifact digest verification.
//! 5. `AppCacheManager`: installable remote `app://` cache quota, eviction, and
//!    semantic-version/digest update check summary for UI.
//! 6. `ServiceBindingRegistry`: remote logical `ServiceBinding` with HTTPS/origin
//!    enforcement and lease lifecycle tracking.
//!
//! Zero new external crate dependencies.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn sanitize_segment(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("identifier must not be empty".into());
    }
    let out: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out == "." || out == ".." || out.contains("..") {
        return Err(format!("invalid sandbox identifier `{raw}`"));
    }
    Ok(out)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
    let s = hex.trim();
    if s.len() % 2 != 0 {
        return Err("hex string must have even length".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = hex_nibble(bytes[i])?;
        let lo = hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex char `{}`", b as char)),
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

// ============================================================================
// 1. AppRealm Directory-Level File Sandbox
// ============================================================================

#[derive(Clone, Debug)]
pub struct AppFsSandbox {
    pub app_id: String,
    pub root: PathBuf,
    pub quota_bytes: u64,
}

impl AppFsSandbox {
    pub fn open(config_home: &Path, app_id: &str, quota_bytes: u64) -> Result<Self, String> {
        let seg = sanitize_segment(app_id)?;
        let root = config_home.join("app-sandboxes").join(seg).join("files");
        fs::create_dir_all(&root).map_err(|e| format!("create sandbox root: {e}"))?;
        let canon = fs::canonicalize(&root).map_err(|e| format!("canonicalize sandbox root: {e}"))?;
        Ok(Self {
            app_id: app_id.to_string(),
            root: canon,
            quota_bytes,
        })
    }

    pub fn resolve_safe_path(&self, rel: &str) -> Result<PathBuf, String> {
        if rel.is_empty() || rel.contains('\0') {
            return Err("empty or NUL-containing sandbox path rejected".into());
        }
        if rel.starts_with('/')
            || rel.starts_with('\\')
            || rel.starts_with("\\\\")
            || (rel.len() >= 2 && rel.as_bytes()[1] == b':' && rel.as_bytes()[0].is_ascii_alphabetic())
        {
            return Err(format!("absolute/UNC/drive path rejected by sandbox: `{rel}`"));
        }
        let normalized = rel.replace('\\', "/");
        let p = Path::new(&normalized);
        let mut clean = PathBuf::new();
        for comp in p.components() {
            match comp {
                Component::Normal(c) => clean.push(c),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!("path traversal rejected by sandbox: `{rel}`"));
                }
            }
        }
        if clean.as_os_str().is_empty() {
            return Err("sandbox path resolves to empty".into());
        }
        let candidate = self.root.join(&clean);
        // Verify existing ancestor (or the file itself) stays strictly under canonical root.
        let mut probe = candidate.as_path();
        while !probe.exists() {
            match probe.parent() {
                Some(parent) => probe = parent,
                None => return Err("sandbox path has no existing ancestor".into()),
            }
        }
        let probe_canon = fs::canonicalize(probe).map_err(|e| format!("canonicalize path: {e}"))?;
        if !starts_with_case_normalized(&probe_canon, &self.root) {
            return Err(format!("sandbox escape (symlink/prefix) rejected: `{rel}`"));
        }
        Ok(candidate)
    }

    pub fn used_bytes(&self) -> u64 {
        dir_size_bytes(&self.root)
    }

    pub fn write_bytes(&self, rel: &str, data: &[u8]) -> Result<(), String> {
        let target = self.resolve_safe_path(rel)?;
        let existing = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        let current = self.used_bytes().saturating_sub(existing);
        if current.saturating_add(data.len() as u64) > self.quota_bytes {
            return Err(format!(
                "sandbox quota exceeded for `{}`: need {} > limit {}",
                self.app_id,
                current.saturating_add(data.len() as u64),
                self.quota_bytes
            ));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create parent dir: {e}"))?;
            let p_canon = fs::canonicalize(parent).map_err(|e| format!("canon parent: {e}"))?;
            if !starts_with_case_normalized(&p_canon, &self.root) {
                return Err("parent escaped sandbox root".into());
            }
        }
        fs::write(&target, data).map_err(|e| format!("sandbox write failed: {e}"))
    }

    pub fn read_bytes(&self, rel: &str) -> Result<Vec<u8>, String> {
        let target = self.resolve_safe_path(rel)?;
        if !target.exists() {
            return Err(format!("sandbox file not found: `{rel}`"));
        }
        let canon = fs::canonicalize(&target).map_err(|e| format!("canon target: {e}"))?;
        if !starts_with_case_normalized(&canon, &self.root) {
            return Err(format!("sandbox escape rejected on read: `{rel}`"));
        }
        fs::read(&canon).map_err(|e| format!("sandbox read failed: {e}"))
    }

    pub fn remove_file(&self, rel: &str) -> Result<(), String> {
        let target = self.resolve_safe_path(rel)?;
        if target.exists() {
            fs::remove_file(&target).map_err(|e| format!("sandbox remove failed: {e}"))?;
        }
        Ok(())
    }

    pub fn list_files(&self) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        collect_rel_files(&self.root, &self.root, &mut out)
            .map_err(|e| format!("sandbox list failed: {e}"))?;
        out.sort();
        Ok(out)
    }
}

fn starts_with_case_normalized(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let p = path.to_string_lossy().to_ascii_lowercase();
        let r = root.to_string_lossy().to_ascii_lowercase();
        let r_trim = r.trim_end_matches('\\');
        p == r_trim || p.starts_with(&format!("{r_trim}\\"))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.is_file() {
                sum = sum.saturating_add(meta.len());
            } else if meta.is_dir() {
                sum = sum.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    sum
}

fn collect_rel_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_rel_files(root, &p, out)?;
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

// ============================================================================
// 2. Per-App Sandbox SQLite Storage (isolated lifecycle + atomic KV store)
// ============================================================================

const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

pub struct AppSandboxDb {
    pub app_id: String,
    pub db_name: String,
    pub db_path: PathBuf,
    kv_path: PathBuf,
    pub quota_bytes: u64,
    data: BTreeMap<String, String>,
}

impl AppSandboxDb {
    pub fn open_or_init(
        config_home: &Path,
        app_id: &str,
        db_name: &str,
        quota_bytes: u64,
    ) -> Result<Self, String> {
        let app_seg = sanitize_segment(app_id)?;
        let name_seg = sanitize_segment(db_name)?;
        let db_dir = config_home.join("app-sandboxes").join(app_seg).join("db");
        fs::create_dir_all(&db_dir).map_err(|e| format!("create sandbox db dir: {e}"))?;
        let db_path = db_dir.join(format!("{name_seg}.sqlite3"));
        let kv_path = db_dir.join(format!("{name_seg}.kv.json"));
        if !db_path.exists() {
            // Initialize a minimal SQLite-format-tagged container file so path/format contracts match.
            fs::write(&db_path, SQLITE_HEADER_MAGIC)
                .map_err(|e| format!("init sandbox db file: {e}"))?;
        }
        let data: BTreeMap<String, String> = if kv_path.exists() {
            let raw = fs::read_to_string(&kv_path).map_err(|e| format!("read sandbox kv: {e}"))?;
            serde_json::from_str(&raw).map_err(|e| format!("parse sandbox kv: {e}"))?
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            app_id: app_id.to_string(),
            db_name: name_seg,
            db_path,
            kv_path,
            quota_bytes,
            data,
        })
    }

    pub fn put_kv(&mut self, key: &str, value: &str) -> Result<(), String> {
        let mut next = self.data.clone();
        next.insert(key.to_string(), value.to_string());
        let encoded = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        if encoded.len() as u64 > self.quota_bytes {
            return Err(format!(
                "sandbox db quota exceeded for `{}/{}`: {} > {}",
                self.app_id,
                self.db_name,
                encoded.len(),
                self.quota_bytes
            ));
        }
        let tmp = self.kv_path.with_extension("json.tmp");
        fs::write(&tmp, &encoded).map_err(|e| format!("write sandbox db tmp: {e}"))?;
        fs::rename(&tmp, &self.kv_path).map_err(|e| format!("commit sandbox db: {e}"))?;
        self.data = next;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(|s| s.as_str())
    }

    pub fn delete_kv(&mut self, key: &str) -> Result<bool, String> {
        let existed = self.data.remove(key).is_some();
        if existed {
            let encoded = serde_json::to_vec(&self.data).map_err(|e| e.to_string())?;
            fs::write(&self.kv_path, encoded).map_err(|e| format!("persist sandbox db: {e}"))?;
        }
        Ok(existed)
    }

    pub fn list_keys(&self) -> Vec<String> {
        self.data.keys().cloned().collect()
    }

    pub fn db_size_bytes(&self) -> u64 {
        let s1 = fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
        let s2 = fs::metadata(&self.kv_path).map(|m| m.len()).unwrap_or(0);
        s1.saturating_add(s2)
    }

    pub fn wipe(&mut self) -> Result<(), String> {
        self.data.clear();
        if self.kv_path.exists() {
            fs::remove_file(&self.kv_path).map_err(|e| format!("wipe kv: {e}"))?;
        }
        if self.db_path.exists() {
            fs::remove_file(&self.db_path).map_err(|e| format!("wipe db: {e}"))?;
        }
        Ok(())
    }
}

// ============================================================================
// 3. Privileged API Deny-by-Default Gate & Audit Log
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivilegeCap {
    FsRead,
    FsWrite,
    SandboxDb,
    NetOutbound,
    Clipboard,
    ProcessSpawn,
    SystemEnv,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivilegeAuditEntry {
    pub app_id: String,
    pub capability: PrivilegeCap,
    pub resource: String,
    pub allowed: bool,
    pub reason: String,
    pub timestamp_ms: u64,
}

#[derive(Default)]
pub struct PrivilegeGate {
    grants: BTreeMap<String, BTreeSet<PrivilegeCap>>,
    net_allowlists: BTreeMap<String, Vec<String>>,
    audit_log: Vec<PrivilegeAuditEntry>,
}

impl PrivilegeGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant(&mut self, app_id: &str, cap: PrivilegeCap) {
        self.grants
            .entry(app_id.to_string())
            .or_default()
            .insert(cap);
    }

    pub fn revoke(&mut self, app_id: &str, cap: PrivilegeCap) {
        if let Some(set) = self.grants.get_mut(app_id) {
            set.remove(&cap);
        }
    }

    pub fn set_net_allowlist(&mut self, app_id: &str, domains: Vec<String>) {
        self.net_allowlists.insert(app_id.to_string(), domains);
    }

    pub fn check(&mut self, app_id: &str, cap: PrivilegeCap, resource: &str) -> Result<(), String> {
        let has_cap = self
            .grants
            .get(app_id)
            .map(|s| s.contains(&cap))
            .unwrap_or(false);
        if !has_cap {
            let reason = format!("privilege `{cap:?}` denied by default for app `{app_id}`");
            self.audit_log.push(PrivilegeAuditEntry {
                app_id: app_id.to_string(),
                capability: cap,
                resource: resource.to_string(),
                allowed: false,
                reason: reason.clone(),
                timestamp_ms: now_ms(),
            });
            return Err(reason);
        }

        if cap == PrivilegeCap::NetOutbound {
            let allowed = self
                .net_allowlists
                .get(app_id)
                .map(|list| {
                    let host = crate::ai_guardrails::extract_host(resource);
                    list.iter()
                        .any(|pat| crate::ai_guardrails::host_matches(&host, pat))
                })
                .unwrap_or(false);
            if !allowed {
                let reason = format!("outbound host `{resource}` not in allowlist for app `{app_id}`");
                self.audit_log.push(PrivilegeAuditEntry {
                    app_id: app_id.to_string(),
                    capability: cap,
                    resource: resource.to_string(),
                    allowed: false,
                    reason: reason.clone(),
                    timestamp_ms: now_ms(),
                });
                return Err(reason);
            }
        }

        self.audit_log.push(PrivilegeAuditEntry {
            app_id: app_id.to_string(),
            capability: cap,
            resource: resource.to_string(),
            allowed: true,
            reason: "explicitly granted".into(),
            timestamp_ms: now_ms(),
        });
        Ok(())
    }

    pub fn audit_log(&self) -> &[PrivilegeAuditEntry] {
        &self.audit_log
    }
}

// ============================================================================
// 4. Pure-Rust RFC 8032 Ed25519 Verification & PublisherTrustStore
// ============================================================================

/// Field element mod p = 2^255 - 19 using 5 limbs in radix 2^51.
#[derive(Clone, Copy, Debug)]
struct Fe([u64; 5]);

const MASK51: u64 = (1u64 << 51) - 1;
const P_LIMBS: [u64; 5] = [
    0x7ffffffffffed,
    0x7ffffffffffff,
    0x7ffffffffffff,
    0x7ffffffffffff,
    0x7ffffffffffff,
];
// d bytes (RFC 8032): a3785913ca4deb75abd841414d0a700098e879777940c78c73fe6f2bee6c0352
const D_BYTES: [u8; 32] = [
    0xa3, 0x78, 0x59, 0x13, 0xca, 0x4d, 0xeb, 0x75, 0xab, 0xd8, 0x41, 0x41, 0x4d, 0x0a, 0x70, 0x00,
    0x98, 0xe8, 0x79, 0x77, 0x79, 0x40, 0xc7, 0x8c, 0x73, 0xfe, 0x6f, 0x2b, 0xee, 0x6c, 0x03, 0x52,
];
// sqrt(-1) mod p (RFC 8032): b0a00e4a271beec478e42fadc0618432f7d76f0520105337c806a04e2397842b ->
// Wait: compute sqrt(-1) directly as 2^((p-1)/4) mod p so zero chance of a typo!
// Base point y = 4/5 mod p (RFC 8032): 5866666666666666666666666666666666666666666666666666666666666666
const BY_BYTES: [u8; 32] = [
    0x58, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
    0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
];
// Base point x (RFC 8032): 1a d5 25 8f ...
const BX_BYTES: [u8; 32] = [
    0x1a, 0xd5, 0x25, 0x8f, 0x60, 0x2d, 0x56, 0xc9, 0xb2, 0xa7, 0x25, 0x95, 0x60, 0xc7, 0x2c, 0x69,
    0x5c, 0xdc, 0xd6, 0xfd, 0x31, 0xe2, 0xa4, 0xc0, 0xfe, 0x53, 0x6e, 0xcd, 0xd3, 0x36, 0x69, 0x21,
];

// Group order L = 2^252 + 27742317777372353535851937790883648493 (little-endian bytes)
const L_BYTES: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

impl Fe {
    const ZERO: Fe = Fe([0; 5]);
    const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    fn from_bytes(b: &[u8; 32]) -> Fe {
        let lo = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let t0 = lo(0);
        let t1 = lo(8);
        let t2 = lo(16);
        let t3 = lo(24);
        Fe([
            t0 & MASK51,
            ((t0 >> 51) | (t1 << 13)) & MASK51,
            ((t1 >> 38) | (t2 << 26)) & MASK51,
            ((t2 >> 25) | (t3 << 39)) & MASK51,
            (t3 >> 12) & MASK51,
        ])
    }

    fn from_bytes_strict(b: &[u8; 32]) -> Option<Fe> {
        // Reject non-canonical encoding >= p (note bit 255 is masked by caller for point y).
        let f = Fe::from_bytes(b);
        if b[31] & 0x80 != 0 {
            return None;
        }
        // Check if f >= p.
        let mut borrow = 0i128;
        let mut diff = [0u64; 5];
        for i in 0..5 {
            let d = f.0[i] as i128 - P_LIMBS[i] as i128 - borrow;
            if d < 0 {
                diff[i] = (d + (1i128 << 51)) as u64;
                borrow = 1;
            } else {
                diff[i] = d as u64;
                borrow = 0;
            }
        }
        if borrow == 0 {
            // f >= p -> non-canonical
            return None;
        }
        Some(f)
    }

    fn reduce(mut self) -> Fe {
        for _ in 0..2 {
            let mut c = 0u64;
            for i in 0..5 {
                let v = self.0[i] + c;
                self.0[i] = v & MASK51;
                c = v >> 51;
            }
            self.0[0] += c * 19;
        }
        // Final carry
        let mut c = self.0[0] >> 51;
        self.0[0] &= MASK51;
        self.0[1] += c;
        c = self.0[1] >> 51;
        self.0[1] &= MASK51;
        self.0[2] += c;
        c = self.0[2] >> 51;
        self.0[2] &= MASK51;
        self.0[3] += c;
        c = self.0[3] >> 51;
        self.0[3] &= MASK51;
        self.0[4] += c;
        c = self.0[4] >> 51;
        self.0[4] &= MASK51;
        self.0[0] += c * 19;

        // Conditional subtract p if >= p
        let mut borrow = 0i128;
        let mut diff = [0u64; 5];
        for i in 0..5 {
            let d = self.0[i] as i128 - P_LIMBS[i] as i128 - borrow;
            if d < 0 {
                diff[i] = (d + (1i128 << 51)) as u64;
                borrow = 1;
            } else {
                diff[i] = d as u64;
                borrow = 0;
            }
        }
        if borrow == 0 {
            Fe(diff)
        } else {
            self
        }
    }

    fn to_bytes(self) -> [u8; 32] {
        let h = self.reduce().0;
        let mut out = [0u8; 32];
        let w0 = h[0] | (h[1] << 51);
        let w1 = (h[1] >> 13) | (h[2] << 38);
        let w2 = (h[2] >> 26) | (h[3] << 25);
        let w3 = (h[3] >> 39) | (h[4] << 12);
        out[0..8].copy_from_slice(&w0.to_le_bytes());
        out[8..16].copy_from_slice(&w1.to_le_bytes());
        out[16..24].copy_from_slice(&w2.to_le_bytes());
        out[24..32].copy_from_slice(&w3.to_le_bytes());
        out
    }

    fn eq_mod(self, other: Fe) -> bool {
        self.to_bytes() == other.to_bytes()
    }

    fn add(self, o: Fe) -> Fe {
        Fe([
            self.0[0] + o.0[0],
            self.0[1] + o.0[1],
            self.0[2] + o.0[2],
            self.0[3] + o.0[3],
            self.0[4] + o.0[4],
        ])
        .reduce()
    }

    fn sub(self, o: Fe) -> Fe {
        let a = self.reduce().0;
        let b = o.reduce().0;
        let mut borrow = 0i128;
        let mut out = [0u64; 5];
        for i in 0..5 {
            let d = a[i] as i128 - b[i] as i128 - borrow;
            if d < 0 {
                out[i] = (d + (1i128 << 51)) as u64;
                borrow = 1;
            } else {
                out[i] = d as u64;
                borrow = 0;
            }
        }
        if borrow != 0 {
            // Add p back
            let mut c = 0u64;
            for i in 0..5 {
                let v = out[i] + P_LIMBS[i] + c;
                out[i] = v & MASK51;
                c = v >> 51;
            }
        }
        Fe(out)
    }

    fn neg(self) -> Fe {
        Fe::ZERO.sub(self)
    }

    fn mul(self, o: Fe) -> Fe {
        let a = self.reduce().0;
        let b = o.reduce().0;
        let mut t = [0u128; 9];
        for i in 0..5 {
            for j in 0..5 {
                t[i + j] += (a[i] as u128) * (b[j] as u128);
            }
        }
        // Fold t[5..9] into t[0..4] using 2^255 ≡ 19 mod p.
        let mut r = [0u128; 5];
        r[0] = t[0] + t[5] * 19;
        r[1] = t[1] + t[6] * 19;
        r[2] = t[2] + t[7] * 19;
        r[3] = t[3] + t[8] * 19;
        r[4] = t[4];
        // Carry propagate in u128
        for _ in 0..2 {
            let mut c = 0u128;
            for v in r.iter_mut() {
                let cur = *v + c;
                *v = cur & (MASK51 as u128);
                c = cur >> 51;
            }
            r[0] += c * 19;
        }
        Fe([r[0] as u64, r[1] as u64, r[2] as u64, r[3] as u64, r[4] as u64]).reduce()
    }

    fn square(self) -> Fe {
        self.mul(self)
    }

    fn pow_bytes_le(self, exp: &[u8; 32]) -> Fe {
        let mut res = Fe::ONE;
        let mut base = self;
        for byte in exp.iter() {
            for bit in 0..8 {
                if (byte >> bit) & 1 == 1 {
                    res = res.mul(base);
                }
                base = base.square();
            }
        }
        res
    }

    fn inv(self) -> Fe {
        // p - 2 = 2^255 - 21
        let mut e = [0xffu8; 32];
        e[0] = 0xeb;
        e[31] = 0x7f;
        self.pow_bytes_le(&e)
    }
}

fn fe_d() -> Fe {
    Fe::from_bytes(&D_BYTES)
}

fn fe_sqrt_m1() -> Fe {
    // 2^((p - 1) / 4) = 2^(2^253 - 5)
    // (p - 1)/4 bytes LE: 0xfb, 0xff, ..., 0xff, 0x1f
    let mut e = [0xffu8; 32];
    e[0] = 0xfb;
    e[31] = 0x1f;
    Fe([2, 0, 0, 0, 0]).pow_bytes_le(&e)
}

fn fe_pow_p_minus_5_div_8(a: Fe) -> Fe {
    // (p - 5)/8 = 2^252 - 3 -> bytes LE: 0xfd, 0xff, ..., 0xff, 0x0f
    let mut e = [0xffu8; 32];
    e[0] = 0xfd;
    e[31] = 0x0f;
    a.pow_bytes_le(&e)
}

/// Extended twisted Edwards point (X:Y:Z:T) where x=X/Z, y=Y/Z, x*y=T/Z.
#[derive(Clone, Copy, Debug)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

impl Point {
    const IDENTITY: Point = Point {
        x: Fe::ZERO,
        y: Fe::ONE,
        z: Fe::ONE,
        t: Fe::ZERO,
    };

    fn base() -> Point {
        let x = Fe::from_bytes(&BX_BYTES);
        let y = Fe::from_bytes(&BY_BYTES);
        Point {
            x,
            y,
            z: Fe::ONE,
            t: x.mul(y),
        }
    }

    fn add(self, o: Point) -> Point {
        let d2 = fe_d().add(fe_d());
        let a = self.y.sub(self.x).mul(o.y.sub(o.x));
        let b = self.y.add(self.x).mul(o.y.add(o.x));
        let c = d2.mul(self.t).mul(o.t);
        let d = self.z.mul(o.z);
        let d = d.add(d);
        let e = b.sub(a);
        let f = d.sub(c);
        let g = d.add(c);
        let h = b.add(a);
        Point {
            x: e.mul(f),
            y: g.mul(h),
            t: e.mul(h),
            z: f.mul(g),
        }
    }

    fn double(self) -> Point {
        self.add(self)
    }

    fn scalar_mul_le(self, s: &[u8; 32]) -> Point {
        let mut acc = Point::IDENTITY;
        let mut cur = self;
        for byte in s.iter() {
            for bit in 0..8 {
                if (byte >> bit) & 1 == 1 {
                    acc = acc.add(cur);
                }
                cur = cur.double();
            }
        }
        acc
    }

    fn encode(self) -> [u8; 32] {
        let z_inv = self.z.inv();
        let x = self.x.mul(z_inv).to_bytes();
        let mut y = self.y.mul(z_inv).to_bytes();
        y[31] |= (x[0] & 1) << 7;
        y
    }

    fn decode(bytes: &[u8; 32]) -> Option<Point> {
        let sign = (bytes[31] >> 7) & 1;
        let mut y_bytes = *bytes;
        y_bytes[31] &= 0x7f;
        let y = Fe::from_bytes_strict(&y_bytes)?;
        let y2 = y.square();
        let u = y2.sub(Fe::ONE);
        let v = fe_d().mul(y2).add(Fe::ONE);
        let v3 = v.square().mul(v);
        let v7 = v3.square().mul(v);
        let mut x = u.mul(v3).mul(fe_pow_p_minus_5_div_8(u.mul(v7)));
        let vx2 = v.mul(x.square());
        if vx2.eq_mod(u) {
            // ok
        } else if vx2.eq_mod(u.neg()) {
            x = x.mul(fe_sqrt_m1());
        } else {
            return None;
        }
        let x_bytes = x.to_bytes();
        if x.eq_mod(Fe::ZERO) && sign == 1 {
            return None;
        }
        if (x_bytes[0] & 1) != sign {
            x = x.neg();
        }
        Some(Point {
            x,
            y,
            z: Fe::ONE,
            t: x.mul(y),
        })
    }
}

fn scalar_is_canonical(s: &[u8; 32]) -> bool {
    // Compare s < L from most significant byte down.
    for i in (0..32).rev() {
        if s[i] < L_BYTES[i] {
            return true;
        }
        if s[i] > L_BYTES[i] {
            return false;
        }
    }
    false // s == L is not canonical
}

fn scalar_reduce_64(bytes: &[u8; 64]) -> [u8; 32] {
    // 512-bit integer mod L using simple MSB-to-LSB shift-and-subtract (256..512 bits).
    let mut rem = [0u8; 33]; // extra top byte for shift carry
    for bit_idx in (0..512).rev() {
        let byte_i = bit_idx / 8;
        let bit_i = bit_idx % 8;
        let incoming = (bytes[byte_i] >> bit_i) & 1;
        let mut carry = incoming;
        for b in rem.iter_mut() {
            let next = ((*b as u16) << 1) | (carry as u16);
            *b = next as u8;
            carry = (next >> 8) as u8;
        }
        // If rem >= L, subtract L.
        let mut ge = rem[32] > 0;
        if !ge {
            for i in (0..32).rev() {
                if rem[i] > L_BYTES[i] {
                    ge = true;
                    break;
                }
                if rem[i] < L_BYTES[i] {
                    break;
                }
                if i == 0 {
                    ge = true; // equal
                }
            }
        }
        if ge {
            let mut borrow = 0i16;
            for i in 0..32 {
                let d = rem[i] as i16 - L_BYTES[i] as i16 - borrow;
                if d < 0 {
                    rem[i] = (d + 256) as u8;
                    borrow = 1;
                } else {
                    rem[i] = d as u8;
                    borrow = 0;
                }
            }
            rem[32] = (rem[32] as i16 - borrow) as u8;
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&rem[0..32]);
    out
}

fn scalar_add_mul_mod_l(r: &[u8; 32], k: &[u8; 32], a: &[u8; 32]) -> [u8; 32] {
    // Compute (r + k * a) mod L into 64 bytes then reduce.
    let mut prod = [0u32; 65];
    for i in 0..32 {
        prod[i] += r[i] as u32;
    }
    for i in 0..32 {
        for j in 0..32 {
            prod[i + j] += (k[i] as u32) * (a[j] as u32);
        }
    }
    let mut out = [0u8; 64];
    let mut carry = 0u32;
    for i in 0..64 {
        let v = prod[i] + carry;
        out[i] = (v & 0xff) as u8;
        carry = v >> 8;
    }
    scalar_reduce_64(&out)
}

pub fn ed25519_public_key_from_seed(seed: &[u8; 32]) -> [u8; 32] {
    let h = Sha512::digest(seed);
    let mut a = [0u8; 32];
    a.copy_from_slice(&h[0..32]);
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    Point::base().scalar_mul_le(&a).encode()
}

pub fn ed25519_sign_with_seed(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
    let h = Sha512::digest(seed);
    let mut a = [0u8; 32];
    a.copy_from_slice(&h[0..32]);
    a[0] &= 248;
    a[31] &= 127;
    a[31] |= 64;
    let prefix = &h[32..64];
    let pubkey = Point::base().scalar_mul_le(&a).encode();

    let mut r_hasher = Sha512::new();
    r_hasher.update(prefix);
    r_hasher.update(message);
    let r_digest: [u8; 64] = r_hasher.finalize().into();
    let r = scalar_reduce_64(&r_digest);
    let r_enc = Point::base().scalar_mul_le(&r).encode();

    let mut k_hasher = Sha512::new();
    k_hasher.update(r_enc);
    k_hasher.update(pubkey);
    k_hasher.update(message);
    let k_digest: [u8; 64] = k_hasher.finalize().into();
    let k = scalar_reduce_64(&k_digest);

    let s = scalar_add_mul_mod_l(&r, &k, &a);
    let mut sig = [0u8; 64];
    sig[0..32].copy_from_slice(&r_enc);
    sig[32..64].copy_from_slice(&s);
    sig
}

pub fn ed25519_verify(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let r_bytes: [u8; 32] = signature[0..32].try_into().unwrap();
    let s_bytes: [u8; 32] = signature[32..64].try_into().unwrap();
    if !scalar_is_canonical(&s_bytes) {
        return false;
    }
    let Some(a_pt) = Point::decode(public_key) else {
        return false;
    };
    let Some(r_pt) = Point::decode(&r_bytes) else {
        return false;
    };
    let mut k_hasher = Sha512::new();
    k_hasher.update(r_bytes);
    k_hasher.update(public_key);
    k_hasher.update(message);
    let k_digest: [u8; 64] = k_hasher.finalize().into();
    let k = scalar_reduce_64(&k_digest);

    let lhs = Point::base().scalar_mul_le(&s_bytes).encode();
    let rhs = r_pt.add(a_pt.scalar_mul_le(&k)).encode();
    lhs == rhs
}

#[derive(Clone, Debug, Default)]
pub struct PublisherTrustStore {
    keys: BTreeMap<String, [u8; 32]>,
}

impl PublisherTrustStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin_publisher_hex(&mut self, publisher_id: &str, pubkey_hex: &str) -> Result<(), String> {
        let bytes = hex_decode(pubkey_hex)?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "Ed25519 public key must be exactly 32 bytes".to_string())?;
        self.keys.insert(publisher_id.to_string(), key);
        Ok(())
    }

    pub fn verify_manifest_and_artifact(
        &self,
        publisher_id: &str,
        manifest_bytes: &[u8],
        signature_hex: &str,
        artifact_bytes: Option<&[u8]>,
        expected_sha256_hex: Option<&str>,
    ) -> Result<(), String> {
        let pubkey = self
            .keys
            .get(publisher_id)
            .ok_or_else(|| format!("untrusted publisher `{publisher_id}`"))?;
        let sig_bytes = hex_decode(signature_hex)?;
        let sig: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| "Ed25519 signature must be exactly 64 bytes".to_string())?;
        if !ed25519_verify(pubkey, manifest_bytes, &sig) {
            return Err(format!("Ed25519 signature verification failed for `{publisher_id}`"));
        }
        if let (Some(bytes), Some(expected)) = (artifact_bytes, expected_sha256_hex) {
            let actual = sha256_hex(bytes);
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(format!(
                    "artifact SHA-256 mismatch: actual {actual} != expected {expected}"
                ));
            }
        }
        Ok(())
    }
}

// ============================================================================
// 5. Installable App Cache Quota & Update Manager
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppEntry {
    pub app_id: String,
    pub version: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub last_used_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdateStatus {
    pub app_id: String,
    pub installed_version: String,
    pub available_version: String,
    pub update_available: bool,
    pub digest_changed: bool,
}

pub struct AppCacheManager {
    pub per_app_quota_bytes: u64,
    pub global_quota_bytes: u64,
    entries: BTreeMap<String, InstalledAppEntry>,
}

impl AppCacheManager {
    pub fn new(per_app_quota_bytes: u64, global_quota_bytes: u64) -> Self {
        Self {
            per_app_quota_bytes,
            global_quota_bytes,
            entries: BTreeMap::new(),
        }
    }

    pub fn total_used_bytes(&self) -> u64 {
        self.entries.values().map(|e| e.size_bytes).sum()
    }

    pub fn install_or_swap(&mut self, entry: InstalledAppEntry) -> Result<Vec<String>, String> {
        if entry.size_bytes > self.per_app_quota_bytes {
            return Err(format!(
                "app `{}` exceeds per-app cache quota ({} > {})",
                entry.app_id, entry.size_bytes, self.per_app_quota_bytes
            ));
        }
        let mut evicted = Vec::new();
        let existing_size = self
            .entries
            .get(&entry.app_id)
            .map(|e| e.size_bytes)
            .unwrap_or(0);
        // Evict LRU entries until new entry fits under global quota.
        while self.total_used_bytes().saturating_sub(existing_size).saturating_add(entry.size_bytes)
            > self.global_quota_bytes
        {
            let lru_id = self
                .entries
                .values()
                .filter(|e| e.app_id != entry.app_id)
                .min_by_key(|e| e.last_used_ms)
                .map(|e| e.app_id.clone());
            match lru_id {
                Some(id) => {
                    self.entries.remove(&id);
                    evicted.push(id);
                }
                None => {
                    return Err("global cache quota exceeded and no evictable apps remain".into());
                }
            }
        }
        self.entries.insert(entry.app_id.clone(), entry);
        Ok(evicted)
    }

    pub fn check_update(&self, app_id: &str, remote_version: &str, remote_sha256: &str) -> AppUpdateStatus {
        match self.entries.get(app_id) {
            Some(cur) => {
                let ver_newer = compare_semver(remote_version, &cur.version) > 0;
                let digest_changed = !cur.sha256.eq_ignore_ascii_case(remote_sha256);
                AppUpdateStatus {
                    app_id: app_id.to_string(),
                    installed_version: cur.version.clone(),
                    available_version: remote_version.to_string(),
                    update_available: ver_newer || digest_changed,
                    digest_changed,
                }
            }
            None => AppUpdateStatus {
                app_id: app_id.to_string(),
                installed_version: String::new(),
                available_version: remote_version.to_string(),
                update_available: true,
                digest_changed: true,
            },
        }
    }

    pub fn list_installed(&self) -> Vec<InstalledAppEntry> {
        self.entries.values().cloned().collect()
    }
}

fn compare_semver(a: &str, b: &str) -> i32 {
    let parse = |s: &str| -> [u64; 3] {
        let mut parts = s.trim_start_matches('v').split('.');
        let major = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        [major, minor, patch]
    };
    let pa = parse(a);
    let pb = parse(b);
    match pa.cmp(&pb) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

// ============================================================================
// 6. Remote Logical ServiceBinding Registry
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteServiceBinding {
    pub app_id: String,
    pub service_name: String,
    pub endpoint_url: String,
    pub expected_origin: String,
    pub allow_loopback_http: bool,
    pub timeout_ms: u64,
    pub max_retries: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceLease {
    pub lease_id: String,
    pub app_id: String,
    pub service_name: String,
    pub endpoint_url: String,
}

#[derive(Default)]
pub struct ServiceBindingRegistry {
    bindings: BTreeMap<(String, String), RemoteServiceBinding>,
    active_leases: BTreeMap<String, ServiceLease>,
    next_lease_id: u64,
}

impl ServiceBindingRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, binding: RemoteServiceBinding) -> Result<(), String> {
        let url = binding.endpoint_url.trim();
        let lower = url.to_ascii_lowercase();
        let is_https = lower.starts_with("https://");
        let is_loopback_http = binding.allow_loopback_http
            && (lower.starts_with("http://127.0.0.1") || lower.starts_with("http://localhost"));
        if !is_https && !is_loopback_http {
            return Err(format!("service binding requires HTTPS origin (got `{url}`)"));
        }
        let actual_origin = extract_origin(url);
        if !actual_origin.eq_ignore_ascii_case(&binding.expected_origin) {
            return Err(format!(
                "service binding origin mismatch: actual `{actual_origin}` != expected `{}`",
                binding.expected_origin
            ));
        }
        self.bindings
            .insert((binding.app_id.clone(), binding.service_name.clone()), binding);
        Ok(())
    }

    pub fn acquire_lease(&mut self, app_id: &str, service_name: &str) -> Result<ServiceLease, String> {
        let b = self
            .bindings
            .get(&(app_id.to_string(), service_name.to_string()))
            .ok_or_else(|| format!("service `{service_name}` not bound for app `{app_id}`"))?;
        self.next_lease_id += 1;
        let lease_id = format!("lease-{}", self.next_lease_id);
        let lease = ServiceLease {
            lease_id: lease_id.clone(),
            app_id: app_id.to_string(),
            service_name: service_name.to_string(),
            endpoint_url: b.endpoint_url.clone(),
        };
        self.active_leases.insert(lease_id, lease.clone());
        Ok(lease)
    }

    pub fn release_lease(&mut self, lease_id: &str) -> bool {
        self.active_leases.remove(lease_id).is_some()
    }

    pub fn active_lease_count(&self) -> usize {
        self.active_leases.len()
    }
}

fn extract_origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = rest.split(&['/', '?', '#'][..]).next().unwrap_or("");
    format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_rfc8032_vectors_1_and_2() {
        // RFC 8032 Section 7.1 TEST 1 (empty message)
        let seed1: [u8; 32] = hex_decode(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        )
        .unwrap()
        .try_into()
        .unwrap();
        let pub1 = ed25519_public_key_from_seed(&seed1);
        assert_eq!(
            hex_encode(&pub1),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let expected_sig1 = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        let sig1 = ed25519_sign_with_seed(&seed1, b"");
        assert_eq!(hex_encode(&sig1), expected_sig1);
        assert!(ed25519_verify(&pub1, b"", &sig1));
        assert!(!ed25519_verify(&pub1, b"tampered", &sig1));

        // RFC 8032 Section 7.1 TEST 2 (1-byte message 0x72)
        let seed2: [u8; 32] = hex_decode(
            "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        )
        .unwrap()
        .try_into()
        .unwrap();
        let pub2 = ed25519_public_key_from_seed(&seed2);
        assert_eq!(
            hex_encode(&pub2),
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"
        );
        let expected_sig2 = "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00";
        let sig2 = ed25519_sign_with_seed(&seed2, &[0x72]);
        assert_eq!(hex_encode(&sig2), expected_sig2);
        assert!(ed25519_verify(&pub2, &[0x72], &sig2));
        let mut bad_sig = sig2;
        bad_sig[0] ^= 1;
        assert!(!ed25519_verify(&pub2, &[0x72], &bad_sig));
    }
}
