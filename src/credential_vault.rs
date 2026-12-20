//! Local-First Zero-Knowledge Encrypted Credential Vault, RFC 6238 TOTP &
//! Portable Encrypted Profile Sync (PLAN-034, Wave 3 of Surpass-Chrome Evolution).
//!
//! Uses only `sha2` (already in Cargo.toml) + std:
//! - RFC 4231 HMAC-SHA256 (verified against Test Cases 1 & 2)
//! - PBKDF2-HMAC-SHA256 key derivation
//! - SHA-256 CTR + Encrypt-then-MAC AEAD with constant-time tag verification
//! - RFC 6238 TOTP-SHA1 (verified against Appendix B test vector)
//! - Strict exact-origin autofill isolation (no subdomain spoofing / HTTP downgrade)
//! - AI-safe redacted summaries (zero plaintext password/TOTP secret leakage)
//!
//! Zero new external crate dependencies.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_PBKDF2_ITERS: u32 = 10_000;
const ENVELOPE_VERSION: u32 = 1;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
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
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for i in (0..bytes.len()).step_by(2) {
        let nib = |c: u8| -> Result<u8, String> {
            match c {
                b'0'..=b'9' => Ok(c - b'0'),
                b'a'..=b'f' => Ok(c - b'a' + 10),
                b'A'..=b'F' => Ok(c - b'A' + 10),
                _ => Err("invalid hex character".into()),
            }
        };
        out.push((nib(bytes[i])? << 4) | nib(bytes[i + 1])?);
    }
    Ok(out)
}

// ============================================================================
// 1. Crypto Primitives (HMAC-SHA256, PBKDF2-SHA256, AEAD, HMAC-SHA1, TOTP)
// ============================================================================

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let h = Sha256::digest(key);
        block[..32].copy_from_slice(&h);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32, dk_len: usize) -> Vec<u8> {
    let blocks = dk_len.div_ceil(32);
    let mut dk = Vec::with_capacity(blocks * 32);
    for block_i in 1..=(blocks as u32) {
        let mut msg = Vec::with_capacity(salt.len() + 4);
        msg.extend_from_slice(salt);
        msg.extend_from_slice(&block_i.to_be_bytes());
        let mut u = hmac_sha256(password, &msg);
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_sha256(password, &u);
            for j in 0..32 {
                t[j] ^= u[j];
            }
        }
        dk.extend_from_slice(&t);
    }
    dk.truncate(dk_len);
    dk
}

fn sha256_ctr_xor(enc_key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut counter = 0u64;
    for chunk in data.chunks(32) {
        let mut h = Sha256::new();
        h.update(enc_key);
        h.update(nonce);
        h.update(counter.to_be_bytes());
        let ks = h.finalize();
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ ks[i]);
        }
        counter += 1;
    }
    out
}

pub fn encrypt_aead_sha256(
    enc_key: &[u8; 32],
    mac_key: &[u8; 32],
    nonce: &[u8; 16],
    aad: &[u8],
    plaintext: &[u8],
) -> (Vec<u8>, [u8; 32]) {
    let ct = sha256_ctr_xor(enc_key, nonce, plaintext);
    let mut mac_input = Vec::with_capacity(16 + 8 + aad.len() + ct.len());
    mac_input.extend_from_slice(nonce);
    mac_input.extend_from_slice(&(aad.len() as u64).to_be_bytes());
    mac_input.extend_from_slice(aad);
    mac_input.extend_from_slice(&ct);
    let tag = hmac_sha256(mac_key, &mac_input);
    (ct, tag)
}

pub fn decrypt_aead_sha256(
    enc_key: &[u8; 32],
    mac_key: &[u8; 32],
    nonce: &[u8; 16],
    aad: &[u8],
    ciphertext: &[u8],
    tag: &[u8; 32],
) -> Result<Vec<u8>, String> {
    let mut mac_input = Vec::with_capacity(16 + 8 + aad.len() + ciphertext.len());
    mac_input.extend_from_slice(nonce);
    mac_input.extend_from_slice(&(aad.len() as u64).to_be_bytes());
    mac_input.extend_from_slice(aad);
    mac_input.extend_from_slice(ciphertext);
    let expected = hmac_sha256(mac_key, &mac_input);
    if !ct_eq(&expected, tag) {
        return Err("authentication failed (wrong passphrase or tampered data)".into());
    }
    Ok(sha256_ctr_xor(enc_key, nonce, ciphertext))
}

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;
    let bit_len = (data.len() as u64) * 8;
    let mut buf = data.to_vec();
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let h = sha1_digest(key);
        block[..20].copy_from_slice(&h);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_h = sha1_digest(&inner);

    let mut outer = Vec::with_capacity(64 + 20);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_h);
    sha1_digest(&outer)
}

fn base32_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut bits = 0u32;
    let mut bit_count = 0u32;
    let mut out = Vec::new();
    for ch in input.chars() {
        if ch.is_ascii_whitespace() || ch == '=' || ch == '-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u8 - b'A') as u32,
            '2'..='7' => (ch as u8 - b'2' + 26) as u32,
            other => return Err(format!("invalid base32 char `{other}`")),
        };
        bits = (bits << 5) | val;
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(((bits >> bit_count) & 0xff) as u8);
        }
    }
    Ok(out)
}

pub fn totp_rfc6238_sha1(
    secret_base32: &str,
    unix_secs: u64,
    digits: u32,
    period: u64,
) -> Result<String, String> {
    let key = base32_decode(secret_base32)?;
    totp_rfc6238_sha1_raw(&key, unix_secs, digits, period)
}

pub fn totp_rfc6238_sha1_raw(
    secret: &[u8],
    unix_secs: u64,
    digits: u32,
    period: u64,
) -> Result<String, String> {
    if period == 0 || !(6..=8).contains(&digits) {
        return Err("invalid TOTP parameters".into());
    }
    let counter = unix_secs / period;
    let mac = hmac_sha1(secret, &counter.to_be_bytes());
    let offset = (mac[19] & 0x0f) as usize;
    let code = ((mac[offset] as u32 & 0x7f) << 24)
        | ((mac[offset + 1] as u32) << 16)
        | ((mac[offset + 2] as u32) << 8)
        | (mac[offset + 3] as u32);
    let modulus = 10u32.pow(digits);
    Ok(format!("{:0width$}", code % modulus, width = digits as usize))
}

fn fresh_entropy<const N: usize>(tag: &str) -> [u8; N] {
    let mut h = Sha256::new();
    h.update(tag.as_bytes());
    h.update(now_ms().to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    // Mix stack address entropy as additional local variance (zero external crate).
    let marker = 0u8;
    h.update((&marker as *const u8 as usize).to_le_bytes());
    let d = h.finalize();
    let mut out = [0u8; N];
    out.copy_from_slice(&d[..N]);
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    version: u32,
    iterations: u32,
    salt_hex: String,
    nonce_hex: String,
    ciphertext_hex: String,
    tag_hex: String,
}

fn seal_json<T: Serialize>(value: &T, passphrase: &str, aad: &[u8]) -> Result<EncryptedEnvelope, String> {
    let plain = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let salt: [u8; 16] = fresh_entropy("salt");
    let nonce: [u8; 16] = fresh_entropy("nonce");
    let dk = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, DEFAULT_PBKDF2_ITERS, 64);
    let enc_key: [u8; 32] = dk[0..32].try_into().unwrap();
    let mac_key: [u8; 32] = dk[32..64].try_into().unwrap();
    let (ct, tag) = encrypt_aead_sha256(&enc_key, &mac_key, &nonce, aad, &plain);
    Ok(EncryptedEnvelope {
        version: ENVELOPE_VERSION,
        iterations: DEFAULT_PBKDF2_ITERS,
        salt_hex: hex_encode(&salt),
        nonce_hex: hex_encode(&nonce),
        ciphertext_hex: hex_encode(&ct),
        tag_hex: hex_encode(&tag),
    })
}

fn open_json<T: for<'de> Deserialize<'de>>(
    env: &EncryptedEnvelope,
    passphrase: &str,
    aad: &[u8],
) -> Result<T, String> {
    if env.version != ENVELOPE_VERSION {
        return Err(format!("unsupported vault envelope version {}", env.version));
    }
    let salt = hex_decode(&env.salt_hex)?;
    let nonce_v = hex_decode(&env.nonce_hex)?;
    let ct = hex_decode(&env.ciphertext_hex)?;
    let tag_v = hex_decode(&env.tag_hex)?;
    let nonce: [u8; 16] = nonce_v
        .try_into()
        .map_err(|_| "invalid nonce length".to_string())?;
    let tag: [u8; 32] = tag_v
        .try_into()
        .map_err(|_| "invalid tag length".to_string())?;
    let dk = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, env.iterations, 64);
    let enc_key: [u8; 32] = dk[0..32].try_into().unwrap();
    let mac_key: [u8; 32] = dk[32..64].try_into().unwrap();
    let plain = decrypt_aead_sha256(&enc_key, &mac_key, &nonce, aad, &ct, &tag)?;
    serde_json::from_slice(&plain).map_err(|e| format!("parse decrypted payload: {e}"))
}

// ============================================================================
// 2. Credential Vault (strict exact-origin isolation + AI zero-leak summary)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialEntry {
    pub id: String,
    pub origin: String,
    pub username: String,
    pub password: String,
    pub totp_secret: Option<String>,
    pub passkey_rp_id: Option<String>,
    pub notes: String,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedVaultSummary {
    pub locked: bool,
    pub origin: String,
    pub credential_count: usize,
    pub has_totp: bool,
    pub masked_usernames: Vec<String>,
}

pub fn normalize_exact_origin(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    let Some((scheme, rest)) = s.split_once("://") else {
        return Err(format!("invalid origin `{raw}`"));
    };
    let scheme_l = scheme.to_ascii_lowercase();
    if scheme_l != "https" && scheme_l != "http" {
        return Err(format!("unsupported credential origin scheme `{scheme_l}`"));
    }
    let authority = rest.split(&['/', '?', '#'][..]).next().unwrap_or("").to_ascii_lowercase();
    if authority.is_empty() {
        return Err(format!("missing host in origin `{raw}`"));
    }
    Ok(format!("{scheme_l}://{authority}"))
}

fn mask_username(u: &str) -> String {
    let chars: Vec<char> = u.chars().collect();
    if chars.len() <= 2 {
        "***".into()
    } else {
        format!("{}***{}", chars[0], chars[chars.len() - 1])
    }
}

const DEFAULT_AUTO_LOCK_TIMEOUT_SECS: u64 = 300;

/// Strictly redacted credential match metadata safe for UI badges and IPC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutofillMatchSummary {
    pub id: String,
    pub origin: String,
    pub username: String,
    pub has_totp: bool,
    pub totp_remaining_secs: u64,
}

/// Strictly redacted autofill audit log entry (NEVER contains passwords or TOTP secrets).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutofillAuditRecord {
    pub timestamp_ms: u64,
    pub origin: String,
    pub entry_id: String,
    pub outcome: String,
}

pub struct CredentialVault {
    path: PathBuf,
    master_passphrase: Option<String>,
    entries: Vec<CredentialEntry>,
    auto_lock_timeout_secs: u64,
    last_activity_ms: u64,
}

impl CredentialVault {
    pub fn vault_path(config_home: &Path) -> PathBuf {
        config_home.join("vault.enc.json")
    }

    pub fn locked(path: PathBuf) -> Self {
        Self {
            path,
            master_passphrase: None,
            entries: Vec::new(),
            auto_lock_timeout_secs: DEFAULT_AUTO_LOCK_TIMEOUT_SECS,
            last_activity_ms: 0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn create_or_unlock(path: PathBuf, master_password: &str) -> Result<Self, String> {
        if master_password.is_empty() {
            return Err("master password must not be empty".into());
        }
        if path.exists() {
            let raw = fs::read_to_string(&path).map_err(|e| format!("read vault: {e}"))?;
            let env: EncryptedEnvelope =
                serde_json::from_str(&raw).map_err(|e| format!("parse vault envelope: {e}"))?;
            let entries: Vec<CredentialEntry> = open_json(&env, master_password, b"autoscape-vault-v1")?;
            Ok(Self {
                path,
                master_passphrase: Some(master_password.to_string()),
                entries,
                auto_lock_timeout_secs: DEFAULT_AUTO_LOCK_TIMEOUT_SECS,
                last_activity_ms: now_ms(),
            })
        } else {
            let vault = Self {
                path,
                master_passphrase: Some(master_password.to_string()),
                entries: Vec::new(),
                auto_lock_timeout_secs: DEFAULT_AUTO_LOCK_TIMEOUT_SECS,
                last_activity_ms: now_ms(),
            };
            vault.persist()?;
            Ok(vault)
        }
    }

    pub fn auto_lock_timeout_secs(&self) -> u64 {
        self.auto_lock_timeout_secs
    }

    pub fn set_auto_lock_timeout(&mut self, secs: u64) {
        self.auto_lock_timeout_secs = secs;
    }

    pub fn touch_activity(&mut self, now_ms_val: u64) {
        self.last_activity_ms = now_ms_val;
    }

    /// Automatically locks the vault if unlocked and idle >= `auto_lock_timeout_secs`.
    pub fn check_auto_lock(&mut self, now_ms_val: u64) -> bool {
        if !self.is_unlocked() || self.auto_lock_timeout_secs == 0 {
            return false;
        }
        let elapsed_ms = now_ms_val.saturating_sub(self.last_activity_ms);
        if elapsed_ms >= self.auto_lock_timeout_secs.saturating_mul(1000) {
            self.lock();
            return true;
        }
        false
    }

    pub fn is_unlocked(&self) -> bool {
        self.master_passphrase.is_some()
    }

    pub fn lock(&mut self) {
        if let Some(mut pw) = self.master_passphrase.take() {
            unsafe {
                for b in pw.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
            }
        }
        for e in &mut self.entries {
            unsafe {
                for b in e.password.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
                if let Some(ref mut sec) = e.totp_secret {
                    for b in sec.as_bytes_mut() {
                        std::ptr::write_volatile(b, 0);
                    }
                }
            }
        }
        self.entries.clear();
        self.last_activity_ms = 0;
    }

    fn persist(&self) -> Result<(), String> {
        let Some(pw) = &self.master_passphrase else {
            return Err("vault is locked".into());
        };
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create vault dir: {e}"))?;
        }
        let env = seal_json(&self.entries, pw, b"autoscape-vault-v1")?;
        let bytes = serde_json::to_vec_pretty(&env).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, bytes).map_err(|e| format!("write vault tmp: {e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| format!("commit vault: {e}"))?;
        Ok(())
    }

    pub fn add_or_update(&mut self, mut entry: CredentialEntry) -> Result<(), String> {
        if !self.is_unlocked() {
            return Err("vault is locked".into());
        }
        entry.origin = normalize_exact_origin(&entry.origin)?;
        entry.updated_at_ms = now_ms();
        if let Some(pos) = self.entries.iter().position(|e| e.id == entry.id) {
            self.entries[pos] = entry;
        } else {
            self.entries.push(entry);
        }
        self.persist()
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".into());
        }
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        let removed = self.entries.len() != before;
        if removed {
            self.persist()?;
        }
        Ok(removed)
    }

    /// STRICT exact-origin match (rejects subdomain spoofing and HTTP downgrade).
    pub fn autofill_for_origin(&self, target_url: &str) -> Result<Vec<&CredentialEntry>, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".into());
        }
        let target_origin = normalize_exact_origin(target_url)?;
        Ok(self
            .entries
            .iter()
            .filter(|e| e.origin == target_origin)
            .collect())
    }

    pub fn generate_totp(&self, id: &str, unix_secs: u64) -> Result<String, String> {
        if !self.is_unlocked() {
            return Err("vault is locked".into());
        }
        let entry = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("credential `{id}` not found"))?;
        let secret = entry
            .totp_secret
            .as_deref()
            .ok_or_else(|| format!("credential `{id}` has no TOTP secret"))?;
        totp_rfc6238_sha1(secret, unix_secs, 6, 30)
    }

    /// Returns strictly redacted metadata safe for AI / MCP tools.
    pub fn redacted_summary_for_ai(&self, origin: &str) -> RedactedVaultSummary {
        if !self.is_unlocked() {
            return RedactedVaultSummary {
                locked: true,
                origin: origin.to_string(),
                credential_count: 0,
                has_totp: false,
                masked_usernames: Vec::new(),
            };
        }
        let Ok(norm) = normalize_exact_origin(origin) else {
            return RedactedVaultSummary {
                locked: false,
                origin: origin.to_string(),
                credential_count: 0,
                has_totp: false,
                masked_usernames: Vec::new(),
            };
        };
        let matches: Vec<&CredentialEntry> =
            self.entries.iter().filter(|e| e.origin == norm).collect();
        RedactedVaultSummary {
            locked: false,
            origin: norm,
            credential_count: matches.len(),
            has_totp: matches.iter().any(|e| e.totp_secret.is_some()),
            masked_usernames: matches.iter().map(|e| mask_username(&e.username)).collect(),
        }
    }

    /// Returns strictly redacted exact-origin match summaries for UI rendering.
    /// Returns empty when locked or when `url` fails strict origin validation.
    pub fn matched_summaries_for_url(
        &self,
        url: &str,
        now_secs: u64,
    ) -> Vec<AutofillMatchSummary> {
        if !self.is_unlocked() {
            return Vec::new();
        }
        let Ok(norm) = normalize_exact_origin(url) else {
            return Vec::new();
        };
        let remaining = 30u64.saturating_sub(now_secs % 30);
        self.entries
            .iter()
            .filter(|e| e.origin == norm)
            .map(|e| AutofillMatchSummary {
                id: e.id.clone(),
                origin: e.origin.clone(),
                username: e.username.clone(),
                has_totp: e.totp_secret.is_some(),
                totp_remaining_secs: if e.totp_secret.is_some() { remaining } else { 0 },
            })
            .collect()
    }

    /// Lists all saved entries as strictly redacted summaries (NO passwords/secrets).
    pub fn all_summaries(&self, now_secs: u64) -> Vec<AutofillMatchSummary> {
        if !self.is_unlocked() {
            return Vec::new();
        }
        let remaining = 30u64.saturating_sub(now_secs % 30);
        self.entries
            .iter()
            .map(|e| AutofillMatchSummary {
                id: e.id.clone(),
                origin: e.origin.clone(),
                username: e.username.clone(),
                has_totp: e.totp_secret.is_some(),
                totp_remaining_secs: if e.totp_secret.is_some() { remaining } else { 0 },
            })
            .collect()
    }

    pub fn entry_by_id(&self, id: &str) -> Option<&CredentialEntry> {
        if !self.is_unlocked() {
            return None;
        }
        self.entries.iter().find(|e| e.id == id)
    }
}

/// Builds a safe, double-origin-checked WebView2 DOM autofill script.
///
/// Security invariants:
/// 1. Validates `expected_origin` via `normalize_exact_origin`.
/// 2. Escapes all injected strings strictly via `serde_json::to_string`.
/// 3. Checks `window.location.origin !== expectedOrigin` inside the page BEFORE touching DOM.
/// 4. Uses native `HTMLInputElement.prototype.value` setter and dispatches `input`/`change` events.
/// 5. Return value contains ONLY boolean/origin metadata — NEVER echoes secrets.
pub fn build_webview_autofill_script(
    expected_origin: &str,
    username: &str,
    password: &str,
    totp_code: Option<&str>,
) -> Result<String, String> {
    let norm_origin = normalize_exact_origin(expected_origin)?;
    let origin_js = serde_json::to_string(&norm_origin).map_err(|e| e.to_string())?;
    let user_js = serde_json::to_string(username).map_err(|e| e.to_string())?;
    let pass_js = serde_json::to_string(password).map_err(|e| e.to_string())?;
    let otp_js = match totp_code {
        Some(c) => serde_json::to_string(c).map_err(|e| e.to_string())?,
        None => "null".to_string(),
    };
    Ok(format!(
        r#"(function() {{
  const expectedOrigin = {origin_js};
  if (window.location.origin !== expectedOrigin) {{
    return {{ ok: false, reason: "origin_mismatch", origin: window.location.origin }};
  }}
  const isVisible = (el) => {{
    if (!el || el.disabled || el.readOnly) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  }};
  const setNativeValue = (el, val) => {{
    const desc = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value");
    if (desc && desc.set) {{
      desc.set.call(el, val);
    }} else {{
      el.value = val;
    }}
    el.dispatchEvent(new Event("input", {{ bubbles: true }}));
    el.dispatchEvent(new Event("change", {{ bubbles: true }}));
  }};
  const pwInputs = Array.from(document.querySelectorAll('input[type="password"]')).filter(isVisible);
  const pwEl = pwInputs[0] || null;
  let userEl = null;
  const form = pwEl ? pwEl.form : null;
  const scope = form || document;
  userEl = Array.from(scope.querySelectorAll('input[autocomplete="username"], input[autocomplete="email"], input[type="email"]')).find(isVisible) || null;
  if (!userEl && pwEl) {{
    const all = Array.from(scope.querySelectorAll('input[type="text"], input:not([type])')).filter(isVisible);
    for (let i = all.length - 1; i >= 0; i--) {{
      if (all[i].compareDocumentPosition(pwEl) & Node.DOCUMENT_POSITION_FOLLOWING) {{
        userEl = all[i];
        break;
      }}
    }}
  }}
  const otpEl = Array.from(document.querySelectorAll('input[autocomplete="one-time-code"], input[name*="otp" i], input[name*="totp" i], input[name*="code" i]')).find(isVisible) || null;
  let filledUsername = false;
  let filledPassword = false;
  let filledOtp = false;
  const userVal = {user_js};
  const passVal = {pass_js};
  const otpVal = {otp_js};
  if (userEl && userVal) {{ setNativeValue(userEl, userVal); filledUsername = true; }}
  if (pwEl && passVal) {{ setNativeValue(pwEl, passVal); filledPassword = true; }}
  if (otpEl && otpVal) {{ setNativeValue(otpEl, otpVal); filledOtp = true; }}
  return {{
    ok: true,
    origin: window.location.origin,
    filled_username: filledUsername,
    filled_password: filledPassword,
    filled_otp: filledOtp
  }};
}})()"#
    ))
}

/// Probes visible password and OTP input counts without reading any input values.
pub fn build_login_form_probe_script() -> &'static str {
    r#"(function() {
  const isVisible = (el) => {
    if (!el || el.disabled) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  const password_inputs = Array.from(document.querySelectorAll('input[type="password"]')).filter(isVisible).length;
  const otp_inputs = Array.from(document.querySelectorAll('input[autocomplete="one-time-code"], input[name*="otp" i], input[name*="totp" i], input[name*="code" i]')).filter(isVisible).length;
  return { origin: window.location.origin, password_inputs, otp_inputs };
})()"#
}

pub fn generate_strong_password(len: usize, seed_entropy: &[u8]) -> String {
    const CHARSET: &[u8] =
        b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!@#$%^&*()-_=+";
    let target = len.max(12);
    let mut out = String::with_capacity(target);
    let mut ctr = 0u64;
    while out.len() < target {
        let mut h = Sha256::new();
        h.update(seed_entropy);
        h.update(ctr.to_le_bytes());
        let d = h.finalize();
        for &b in d.iter() {
            if out.len() >= target {
                break;
            }
            out.push(CHARSET[(b as usize) % CHARSET.len()] as char);
        }
        ctr += 1;
    }
    out
}

// ============================================================================
// 3. Portable Encrypted Sync Bundle (no cloud lock-in)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableSyncPayload {
    pub bookmarks_json: String,
    pub workspaces_json: String,
    pub search_engines_json: String,
    pub shield_policy_json: String,
    pub exported_at_ms: u64,
}

pub fn export_encrypted_sync_bundle(
    payload: &PortableSyncPayload,
    passphrase: &str,
    out_path: &Path,
) -> Result<usize, String> {
    if passphrase.is_empty() {
        return Err("sync passphrase must not be empty".into());
    }
    let env = seal_json(payload, passphrase, b"autoscape-sync-v1")?;
    let bytes = serde_json::to_vec_pretty(&env).map_err(|e| e.to_string())?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create sync dir: {e}"))?;
    }
    fs::write(out_path, &bytes).map_err(|e| format!("write sync bundle: {e}"))?;
    Ok(bytes.len())
}

pub fn import_encrypted_sync_bundle(
    in_path: &Path,
    passphrase: &str,
) -> Result<PortableSyncPayload, String> {
    let raw = fs::read_to_string(in_path).map_err(|e| format!("read sync bundle: {e}"))?;
    let env: EncryptedEnvelope =
        serde_json::from_str(&raw).map_err(|e| format!("parse sync envelope: {e}"))?;
    open_json(&env, passphrase, b"autoscape-sync-v1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4231_hmac_sha256_vectors() {
        // Test Case 1
        let key1 = [0x0bu8; 20];
        let data1 = b"Hi There";
        assert_eq!(
            hex_encode(&hmac_sha256(&key1, data1)),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        // Test Case 2
        let key2 = b"Jefe";
        let data2 = b"what do ya want for nothing?";
        assert_eq!(
            hex_encode(&hmac_sha256(key2, data2)),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn rfc6238_totp_appendix_b_vector() {
        let secret = b"12345678901234567890";
        assert_eq!(totp_rfc6238_sha1_raw(secret, 59, 8, 30).unwrap(), "94287082");
        assert_eq!(totp_rfc6238_sha1_raw(secret, 59, 6, 30).unwrap(), "287082");
        assert_eq!(
            totp_rfc6238_sha1_raw(secret, 1111111109, 8, 30).unwrap(),
            "07081804"
        );
    }

    #[test]
    fn autofill_script_escapes_and_guards_origin() {
        let script = build_webview_autofill_script(
            "https://auth.example.com/login",
            "alice\"'\\@example.com",
            "p@ss\n\"word\\123",
            Some("482910"),
        )
        .unwrap();
        assert!(script.contains("window.location.origin !== expectedOrigin"));
        assert!(script.contains("\"https://auth.example.com\""));
        assert!(script.contains("alice\\\"'\\\\@example.com"));
        assert!(script.contains("p@ss\\n\\\"word\\\\123"));
        assert!(script.contains("origin_mismatch"));
        assert!(script.contains("filled_password: filledPassword"));
        assert!(!script.contains("password: passVal"));
        // Reject invalid/non-https/http-mismatch origins? check ftp scheme fails
        assert!(build_webview_autofill_script("ftp://example.com", "a", "b", None).is_err());
    }

    #[test]
    fn auto_lock_and_redacted_summaries() {
        let dir = std::env::temp_dir().join(format!("autoscape-vault-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = CredentialVault::vault_path(&dir);
        let mut vault = CredentialVault::create_or_unlock(path, "Master!23").unwrap();
        vault.set_auto_lock_timeout(60);
        vault.touch_activity(1_000);
        vault
            .add_or_update(CredentialEntry {
                id: "c1".into(),
                origin: "https://auth.example.com".into(),
                username: "alice@example.com".into(),
                password: "SUPER-SECRET-PASSWORD".into(),
                totp_secret: Some("JBSWY3DPEHPK3PXP".into()),
                passkey_rp_id: None,
                notes: String::new(),
                updated_at_ms: 0,
            })
            .unwrap();
        let matches = vault.matched_summaries_for_url("https://auth.example.com/signin", 59);
        assert_eq!(matches.len(), 1);
        let dbg = format!("{matches:?}");
        assert!(!dbg.contains("SUPER-SECRET-PASSWORD"));
        assert!(!dbg.contains("JBSWY3DPEHPK3PXP"));
        assert!(vault
            .matched_summaries_for_url("http://auth.example.com/signin", 59)
            .is_empty());
        assert!(vault
            .matched_summaries_for_url("https://evil.auth.example.com/signin", 59)
            .is_empty());
        assert!(!vault.check_auto_lock(59_999));
        assert!(vault.check_auto_lock(61_000));
        assert!(!vault.is_unlocked());
        let _ = fs::remove_dir_all(&dir);
    }
}
