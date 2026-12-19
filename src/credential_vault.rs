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

fn normalize_exact_origin(raw: &str) -> Result<String, String> {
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

pub struct CredentialVault {
    path: PathBuf,
    master_passphrase: Option<String>,
    entries: Vec<CredentialEntry>,
}

impl CredentialVault {
    pub fn vault_path(config_home: &Path) -> PathBuf {
        config_home.join("vault.enc.json")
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
            })
        } else {
            let vault = Self {
                path,
                master_passphrase: Some(master_password.to_string()),
                entries: Vec::new(),
            };
            vault.persist()?;
            Ok(vault)
        }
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
            }
        }
        self.entries.clear();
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
}
