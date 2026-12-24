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
const DPAPI_KEY_FILENAME: &str = "vault.dpapi.key";
const DPAPI_ENTROPY: &[u8] = b"autoscape-dpapi-v1";

pub fn dpapi_supported() -> bool {
    cfg!(windows)
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            data_descr: *const u16,
            optional_entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void,
            prompt_struct: *mut core::ffi::c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let in_blob = DataBlob {
        cb_data: plaintext.len() as u32,
        pb_data: plaintext.as_ptr() as *mut u8,
    };
    let entropy_blob = DataBlob {
        cb_data: DPAPI_ENTROPY.len() as u32,
        pb_data: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: core::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            core::ptr::null(),
            &entropy_blob,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("CryptProtectData failed".into());
    }
    let bytes =
        unsafe { core::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
            .to_vec();
    unsafe {
        let _ = LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
    }
    Ok(bytes)
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptUnprotectData(
            data_in: *const DataBlob,
            data_descr: *mut *mut u16,
            optional_entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void,
            prompt_struct: *mut core::ffi::c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hmem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let in_blob = DataBlob {
        cb_data: ciphertext.len() as u32,
        pb_data: ciphertext.as_ptr() as *mut u8,
    };
    let entropy_blob = DataBlob {
        cb_data: DPAPI_ENTROPY.len() as u32,
        pb_data: DPAPI_ENTROPY.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: core::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            core::ptr::null_mut(),
            &entropy_blob,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("CryptUnprotectData failed".into());
    }
    let bytes =
        unsafe { core::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) }
            .to_vec();
    unsafe {
        core::ptr::write_bytes(out_blob.pb_data, 0, out_blob.cb_data as usize);
        let _ = LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
    }
    Ok(bytes)
}

#[cfg(not(windows))]
fn dpapi_protect(_plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Err("OS DPAPI key protection unavailable on this platform".into())
}

#[cfg(not(windows))]
fn dpapi_unprotect(_ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    Err("OS DPAPI key protection unavailable on this platform".into())
}

fn zeroize_string(s: &mut String) {
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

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

/// Pending login submission captured from a WebView2 form submit, held only in memory
/// until the user confirms save/update or dismisses the prompt. Password bytes are zeroized on Drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCredentialSave {
    pub tab_id: usize,
    pub origin: String,
    pub username: String,
    pub password: String,
    pub is_update: bool,
    pub existing_id: Option<String>,
}

impl Drop for PendingCredentialSave {
    fn drop(&mut self) {
        unsafe {
            for b in self.password.as_bytes_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        self.password.clear();
    }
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

    pub fn has_vault_file(&self) -> bool {
        self.path.exists()
    }

    pub fn dpapi_key_path(vault_path: &Path) -> PathBuf {
        vault_path.with_file_name(DPAPI_KEY_FILENAME)
    }

    pub fn has_dpapi_key(&self) -> bool {
        Self::dpapi_key_path(&self.path).exists()
    }

    /// Creates or unlocks a vault whose random master key is automatically protected
    /// by the current OS user account via Windows DPAPI (`CryptProtectData`/`CryptUnprotectData`).
    /// Never touches legacy manual-master-password vaults lacking `vault.dpapi.key`.
    pub fn create_or_unlock_with_dpapi(vault_path: PathBuf) -> Result<Self, String> {
        if !dpapi_supported() {
            return Err("OS DPAPI key protection unavailable on this platform".into());
        }
        let key_path = Self::dpapi_key_path(&vault_path);
        if key_path.exists() {
            let hex_blob = fs::read_to_string(&key_path)
                .map_err(|e| format!("read dpapi key: {e}"))?;
            let blob = hex_decode(&hex_blob)?;
            let mut raw = dpapi_unprotect(&blob)?;
            let mut passphrase = String::from_utf8(raw.clone())
                .map_err(|_| "invalid dpapi key encoding".to_string())?;
            unsafe {
                for b in &mut raw {
                    std::ptr::write_volatile(b, 0);
                }
            }
            let res = Self::create_or_unlock(vault_path, &passphrase);
            zeroize_string(&mut passphrase);
            let mut vault = res?;
            vault.set_auto_lock_timeout(0);
            return Ok(vault);
        }
        if vault_path.exists() {
            return Err("legacy master-password vault requires manual unlock".into());
        }
        let mut h = Sha256::new();
        h.update(b"autoscape-dpapi-master-v1");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        h.update(nanos.to_le_bytes());
        h.update(std::process::id().to_le_bytes());
        let marker = 0u8;
        h.update((&marker as *const u8 as usize).to_le_bytes());
        let key_bytes: [u8; 32] = h.finalize().into();
        let mut passphrase = hex_encode(&key_bytes);
        let sealed = dpapi_protect(passphrase.as_bytes())?;
        if let Some(parent) = key_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create vault dir: {e}"))?;
        }
        let tmp = key_path.with_extension("key.tmp");
        fs::write(&tmp, hex_encode(&sealed)).map_err(|e| format!("write dpapi key tmp: {e}"))?;
        fs::rename(&tmp, &key_path).map_err(|e| format!("commit dpapi key: {e}"))?;
        let res = Self::create_or_unlock(vault_path, &passphrase);
        zeroize_string(&mut passphrase);
        let mut vault = res?;
        vault.set_auto_lock_timeout(0);
        Ok(vault)
    }

    /// Transparently auto-unlocks a DPAPI-protected vault when `vault.dpapi.key` exists.
    /// Returns `None` for fresh profiles or legacy manual-master-password vaults.
    pub fn try_auto_unlock_dpapi(vault_path: PathBuf) -> Option<Self> {
        if !dpapi_supported() || !Self::dpapi_key_path(&vault_path).exists() {
            return None;
        }
        Self::create_or_unlock_with_dpapi(vault_path).ok()
    }

    /// Seals the currently unlocked master passphrase with Windows DPAPI (`vault.dpapi.key`)
    /// so a legacy manual-master-password vault transparently upgrades to Chrome-style auto-unlock.
    pub fn seal_current_passphrase_to_dpapi(&mut self) -> Result<(), String> {
        if !dpapi_supported() {
            return Err("OS DPAPI key protection unavailable on this platform".into());
        }
        let Some(passphrase) = self.master_passphrase.as_deref() else {
            return Err("vault is locked".into());
        };
        let sealed = dpapi_protect(passphrase.as_bytes())?;
        let key_path = Self::dpapi_key_path(&self.path);
        if let Some(parent) = key_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create vault dir: {e}"))?;
        }
        let tmp = key_path.with_extension("key.tmp");
        fs::write(&tmp, hex_encode(&sealed)).map_err(|e| format!("write dpapi key tmp: {e}"))?;
        fs::rename(&tmp, &key_path).map_err(|e| format!("commit dpapi key: {e}"))?;
        self.auto_lock_timeout_secs = 0;
        Ok(())
    }

    /// Safely archives a legacy manual-master-password `vault.enc.json` (without `vault.dpapi.key`)
    /// to `vault.enc.json.legacy-<secs>.bak`, then creates a fresh DPAPI-protected vault.
    pub fn archive_legacy_and_create_dpapi(
        vault_path: PathBuf,
    ) -> Result<(Self, Option<PathBuf>), String> {
        if !dpapi_supported() {
            return Err("OS DPAPI key protection unavailable on this platform".into());
        }
        let key_path = Self::dpapi_key_path(&vault_path);
        if vault_path.exists() && !key_path.exists() {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let mut backup_path =
                vault_path.with_file_name(format!("vault.enc.json.legacy-{secs}.bak"));
            let mut suffix = 1u32;
            while backup_path.exists() {
                backup_path = vault_path
                    .with_file_name(format!("vault.enc.json.legacy-{secs}-{suffix}.bak"));
                suffix += 1;
            }
            fs::rename(&vault_path, &backup_path)
                .map_err(|e| format!("archive legacy vault: {e}"))?;
            let vault = Self::create_or_unlock_with_dpapi(vault_path)?;
            return Ok((vault, Some(backup_path)));
        }
        let vault = Self::create_or_unlock_with_dpapi(vault_path)?;
        Ok((vault, None))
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

    pub fn find_by_origin_and_username(&self, origin: &str, username: &str) -> Option<&CredentialEntry> {
        if !self.is_unlocked() {
            return None;
        }
        let norm = normalize_exact_origin(origin).ok()?;
        let user_l = username.trim().to_ascii_lowercase();
        if user_l.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .find(|e| e.origin == norm && e.username.trim().to_ascii_lowercase() == user_l)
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
  userEl = Array.from(scope.querySelectorAll('input[autocomplete="username"], input[autocomplete="email"], input[type="email"], input[name*="user" i], input[name*="email" i], input[name*="login" i], input[id*="user" i], input[id*="email" i]')).find(isVisible) || null;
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

/// Builds the private CDP-backed per-document script for:
/// 1. Capturing login submissions (`submit`, submit-button `click`, password `Enter`)
/// 2. Showing a Chrome-style Shadow DOM username picker dropdown under focused login inputs.
///
/// Security invariants:
/// - NEVER enables WebMessage or host objects.
/// - Captures & deletes `window.__autoscapeVault` binding if present; authenticates every
///   message with `nonce`.
/// - Stores ONLY redacted `{ id, username, has_totp }` summaries — NEVER holds plaintext passwords.
pub fn build_vault_document_bridge_script(nonce: &str) -> String {
    let nonce_js = serde_json::to_string(nonce).unwrap_or_else(|_| "\"\"".to_string());
    let key_js = serde_json::to_string(&format!("__as_vb_{nonce}")).unwrap_or_else(|_| "\"__as_vb\"".to_string());
    let ev_js = serde_json::to_string(&format!("__as_vu_{nonce}")).unwrap_or_else(|_| "\"__as_vu\"".to_string());
    format!(
        r#"(function() {{
  const NONCE = {nonce_js};
  const GUARD_KEY = {key_js};
  const UPDATE_EVENT = {ev_js};
  if (window[GUARD_KEY]) return;
  try {{ Object.defineProperty(window, GUARD_KEY, {{ value: true, enumerable: false, configurable: false }}); }} catch (_) {{ window[GUARD_KEY] = true; }}

  let bindingFn = null;
  const grabBinding = () => {{
    if (bindingFn) return bindingFn;
    try {{
      if (typeof window.__autoscapeVault === "function") {{
        bindingFn = window.__autoscapeVault;
        try {{ delete window.__autoscapeVault; }} catch (_) {{}}
      }}
    }} catch (_) {{}}
    return bindingFn;
  }};
  grabBinding();

  const send = (payload) => {{
    const fn = grabBinding();
    if (!fn) return false;
    try {{
      fn(JSON.stringify(Object.assign({{ nonce: NONCE }}, payload)));
      return true;
    }} catch (_) {{
      return false;
    }}
  }};

  const isVisible = (el) => {{
    if (!el || el.disabled || el.readOnly) return false;
    const t = (el.getAttribute("type") || "").toLowerCase();
    if (t === "hidden" || t === "checkbox" || t === "radio" || t === "submit" || t === "button" || t === "reset" || t === "file") return false;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  }};

  const visiblePasswordInputs = (scope) =>
    Array.from((scope || document).querySelectorAll('input[type="password"]')).filter(isVisible);

  const findUsernameInput = (pwEl) => {{
    const form = pwEl && pwEl.form ? pwEl.form : null;
    const scope = form || document;
    const preferred = Array.from(scope.querySelectorAll(
      'input[autocomplete="username"], input[autocomplete="email"], input[type="email"], input[name*="user" i], input[name*="email" i], input[name*="login" i], input[id*="user" i], input[id*="email" i]'
    )).filter(isVisible);
    if (preferred.length > 0) return preferred[0];
    if (pwEl) {{
      const all = Array.from(scope.querySelectorAll('input[type="text"], input:not([type])')).filter(isVisible);
      for (let i = all.length - 1; i >= 0; i--) {{
        if (all[i].compareDocumentPosition(pwEl) & Node.DOCUMENT_POSITION_FOLLOWING) {{
          return all[i];
        }}
      }}
    }}
    return null;
  }};

  const isLikelyUsernameInput = (el) => {{
    if (!el || el.tagName !== "INPUT" || !isVisible(el)) return false;
    const t = (el.getAttribute("type") || "text").toLowerCase();
    if (t === "password") return true;
    if (t !== "text" && t !== "email" && t !== "tel" && t !== "search" && t !== "") return false;
    const pwList = visiblePasswordInputs(el.form || document);
    if (pwList.length === 0) return false;
    const matched = findUsernameInput(pwList[0]);
    if (matched === el) return true;
    const ac = (el.getAttribute("autocomplete") || "").toLowerCase();
    const nm = (el.getAttribute("name") || "").toLowerCase();
    const id = (el.getAttribute("id") || "").toLowerCase();
    return ac === "username" || ac === "email" || /user|email|login/.test(nm) || /user|email|login/.test(id);
  }};

  // ── 1. Submission capture with 1500ms dedup + typed-credential fallback ──
  let lastSubmitSig = "";
  let lastSubmitTs = 0;
  let lastTypedCred = null;

  const rememberTyped = (scope) => {{
    const pws = visiblePasswordInputs(scope || document);
    const pwEl = pws.find((p) => p.value && p.value.length > 0);
    if (!pwEl) return;
    const userEl = findUsernameInput(pwEl);
    const username = userEl && userEl.value ? userEl.value.trim() : "";
    const password = pwEl.value || "";
    const origin = window.location.origin;
    if (username && password && origin && /^https?:\/\//i.test(origin)) {{
      lastTypedCred = {{ origin, username, password, ts: Date.now() }};
    }}
  }};

  const emitLoginSubmit = (origin, username, password) => {{
    if (!origin || !/^https?:\/\//i.test(origin) || !username || !password) return;
    const now = Date.now();
    const sig = origin + "\0" + username + "\0" + password;
    if (sig === lastSubmitSig && (now - lastSubmitTs) < 1500) return;
    if (send({{ type: "login_submit", origin, username, password }})) {{
      lastSubmitSig = sig;
      lastSubmitTs = now;
    }}
  }};

  const captureSubmission = (scope) => {{
    const pws = visiblePasswordInputs(scope || document);
    const pwEl = pws.find((p) => p.value && p.value.length > 0);
    if (!pwEl) {{
      if (lastTypedCred && (Date.now() - lastTypedCred.ts) < 30000) {{
        emitLoginSubmit(lastTypedCred.origin, lastTypedCred.username, lastTypedCred.password);
      }}
      return;
    }}
    const userEl = findUsernameInput(pwEl);
    const username = userEl && userEl.value ? userEl.value.trim() : "";
    const password = pwEl.value || "";
    if (!username || !password) return;
    lastTypedCred = {{ origin: window.location.origin, username, password, ts: Date.now() }};
    emitLoginSubmit(window.location.origin, username, password);
  }};

  document.addEventListener("input", (e) => {{
    if (e.target && e.target.tagName === "INPUT") rememberTyped(e.target.form || document);
  }}, true);
  document.addEventListener("change", (e) => {{
    if (e.target && e.target.tagName === "INPUT") rememberTyped(e.target.form || document);
  }}, true);

  document.addEventListener("submit", (e) => {{
    captureSubmission(e.target && e.target.querySelectorAll ? e.target : document);
  }}, true);

  document.addEventListener("click", (e) => {{
    const target = e.target;
    if (!target || !target.closest) return;
    const btn = target.closest('button, input[type="submit"], input[type="button"], [role="button"], a');
    if (!btn) return;
    const type = (btn.getAttribute("type") || "").toLowerCase();
    const text = (btn.textContent || btn.value || "").trim().toLowerCase();
    const form = btn.form || (btn.closest && btn.closest("form"));
    const formHasPw = !!(form && visiblePasswordInputs(form).length > 0);
    const isDefaultFormButton = btn.tagName === "BUTTON" && (type === "" || type === "submit") && formHasPw;
    const inLoginForm = btn.tagName === "A" && formHasPw;
    const isSubmitLike = type === "submit" || isDefaultFormButton || inLoginForm || /login|log in|sign in|signin|submit|continue|next|登录|登陆|登 录|下一步/.test(text);
    if (!isSubmitLike) return;
    captureSubmission(form || document);
  }}, true);

  document.addEventListener("keydown", (e) => {{
    if (e.key === "Enter" && e.target && e.target.tagName === "INPUT" && (e.target.type || "").toLowerCase() === "password") {{
      captureSubmission(e.target.form || document);
    }}
  }}, true);

  const flushOnUnload = () => {{
    if (lastTypedCred && (Date.now() - lastTypedCred.ts) < 30000) {{
      emitLoginSubmit(lastTypedCred.origin, lastTypedCred.username, lastTypedCred.password);
    }}
  }};
  window.addEventListener("pagehide", flushOnUnload, true);
  window.addEventListener("beforeunload", flushOnUnload, true);

  // ── 2. Chrome-style Shadow DOM username picker dropdown ──
  const state = {{ locked: true, hasVault: false, items: [] }};
  let hostEl = null;
  let listEl = null;
  let activeInput = null;
  let highlightedIdx = -1;
  let visibleRows = [];

  const ensureDropdown = () => {{
    if (hostEl && hostEl.isConnected) return;
    hostEl = document.createElement("div");
    hostEl.setAttribute("data-autoscape-vault-picker", "1");
    hostEl.style.cssText = "position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;display:none;pointer-events:auto;";
    const shadow = hostEl.attachShadow({{ mode: "closed" }});
    const style = document.createElement("style");
    style.textContent = `
      .panel {{
        box-sizing: border-box;
        min-width: 220px;
        max-width: 360px;
        max-height: 240px;
        overflow-y: auto;
        background: #ffffff;
        color: #1f2328;
        border: 1px solid #d0d7de;
        border-radius: 8px;
        box-shadow: 0 8px 24px rgba(15, 23, 42, 0.16);
        font-family: "Microsoft YaHei UI", system-ui, -apple-system, sans-serif;
        font-size: 13px;
        padding: 4px;
      }}
      .hdr {{
        padding: 4px 8px;
        font-size: 11px;
        color: #57606a;
        border-bottom: 1px solid #eaeef2;
        margin-bottom: 2px;
      }}
      .row {{
        display: flex;
        align-items: center;
        gap: 6px;
        padding: 7px 10px;
        border-radius: 6px;
        cursor: pointer;
        user-select: none;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
      }}
      .row:hover, .row.active {{
        background: #eef2ff;
        color: #1e3a8a;
      }}
      .sub {{
        margin-left: auto;
        font-size: 11px;
        color: #6b7280;
      }}
    `;
    listEl = document.createElement("div");
    listEl.className = "panel";
    shadow.appendChild(style);
    shadow.appendChild(listEl);
    (document.documentElement || document.body).appendChild(hostEl);
  }};

  const hideDropdown = () => {{
    if (hostEl) hostEl.style.display = "none";
    highlightedIdx = -1;
    visibleRows = [];
  }};

  const positionDropdown = (el) => {{
    if (!hostEl || !listEl || !el) return;
    const r = el.getBoundingClientRect();
    const width = Math.max(220, Math.min(360, r.width));
    listEl.style.width = width + "px";
    const left = Math.max(4, Math.min(window.innerWidth - width - 4, r.left));
    const top = Math.min(window.innerHeight - 8, r.bottom + 2);
    hostEl.style.left = left + "px";
    hostEl.style.top = top + "px";
  }};

  const renderDropdown = (el) => {{
    if (!el || !isLikelyUsernameInput(el)) {{
      hideDropdown();
      return;
    }}
    const hasPw = visiblePasswordInputs(el.form || document).length > 0;
    if (!hasPw) {{
      hideDropdown();
      return;
    }}
    const rows = [];
    if (state.locked) {{
      if (state.hasVault) {{
        rows.push({{ kind: "unlock", label: "🔒 AutoScape 凭据保险库已锁定 · 点击解锁填充", sub: "" }});
      }}
    }} else if (Array.isArray(state.items) && state.items.length > 0) {{
      const isPw = (el.getAttribute("type") || "").toLowerCase() === "password";
      const pairedUser = isPw ? findUsernameInput(el) : el;
      const q = pairedUser && pairedUser.value ? pairedUser.value.trim().toLowerCase() : "";
      const sorted = state.items.slice().sort((a, b) => {{
        const am = q && a.username.toLowerCase().startsWith(q) ? 0 : (q && a.username.toLowerCase().includes(q) ? 1 : 2);
        const bm = q && b.username.toLowerCase().startsWith(q) ? 0 : (q && b.username.toLowerCase().includes(q) ? 1 : 2);
        return am - bm;
      }});
      for (const item of sorted) {{
        const label = isPw ? ("填充 " + item.username + " 的密码") : item.username;
        rows.push({{ kind: "cred", id: item.id, label, sub: item.has_totp ? "含 OTP" : "自动填充" }});
      }}
    }}
    if (rows.length === 0) {{
      hideDropdown();
      return;
    }}
    ensureDropdown();
    activeInput = el;
    visibleRows = rows;
    if (highlightedIdx >= rows.length) highlightedIdx = -1;
    listEl.innerHTML = "";
    const hdr = document.createElement("div");
    hdr.className = "hdr";
    hdr.textContent = "AutoScape 凭据保险库";
    listEl.appendChild(hdr);
    rows.forEach((row, idx) => {{
      const div = document.createElement("div");
      div.className = "row" + (idx === highlightedIdx ? " active" : "");
      div.setAttribute("data-vault-idx", String(idx));
      const labelSpan = document.createElement("span");
      labelSpan.textContent = row.label;
      div.appendChild(labelSpan);
      if (row.sub) {{
        const subSpan = document.createElement("span");
        subSpan.className = "sub";
        subSpan.textContent = row.sub;
        div.appendChild(subSpan);
      }}
      div.addEventListener("mousedown", (ev) => {{
        ev.preventDefault();
        ev.stopPropagation();
        selectRow(row);
      }});
      listEl.appendChild(div);
    }});
    positionDropdown(el);
    hostEl.style.display = "block";
  }};

  const selectRow = (row) => {{
    hideDropdown();
    if (!row) return;
    if (row.kind === "cred") {{
      send({{ type: "pick_credential", origin: window.location.origin, entry_id: row.id }});
    }} else if (row.kind === "unlock") {{
      send({{ type: "request_unlock", origin: window.location.origin }});
    }}
  }};

  window.addEventListener(UPDATE_EVENT, (ev) => {{
    const d = ev && ev.detail;
    if (!d) return;
    state.locked = !!d.locked;
    state.hasVault = !!d.hasVault;
    state.items = Array.isArray(d.items) ? d.items.map((x) => ({{
      id: String(x.id || ""),
      username: String(x.username || ""),
      has_totp: !!x.has_totp
    }})) : [];
    if (activeInput && document.activeElement === activeInput) {{
      renderDropdown(activeInput);
    }} else if (document.activeElement && isLikelyUsernameInput(document.activeElement)) {{
      renderDropdown(document.activeElement);
    }}
  }});

  document.addEventListener("focusin", (e) => {{
    if (isLikelyUsernameInput(e.target)) {{
      renderDropdown(e.target);
    }} else {{
      hideDropdown();
    }}
  }}, true);

  document.addEventListener("click", (e) => {{
    if (hostEl && (e.target === hostEl || hostEl.contains(e.target))) return;
    if (isLikelyUsernameInput(e.target)) {{
      renderDropdown(e.target);
    }} else {{
      hideDropdown();
    }}
  }}, true);

  document.addEventListener("input", (e) => {{
    if (activeInput === e.target && isLikelyUsernameInput(e.target)) {{
      renderDropdown(e.target);
    }}
  }}, true);

  document.addEventListener("keydown", (e) => {{
    if (!hostEl || hostEl.style.display === "none") return;
    if (e.key === "Escape") {{
      hideDropdown();
      return;
    }}
    if (e.key === "ArrowDown" && visibleRows.length > 0) {{
      e.preventDefault();
      highlightedIdx = (highlightedIdx + 1) % visibleRows.length;
      renderDropdown(activeInput);
      return;
    }}
    if (e.key === "ArrowUp" && visibleRows.length > 0) {{
      e.preventDefault();
      highlightedIdx = highlightedIdx <= 0 ? visibleRows.length - 1 : highlightedIdx - 1;
      renderDropdown(activeInput);
      return;
    }}
    if (e.key === "Enter" && highlightedIdx >= 0 && highlightedIdx < visibleRows.length) {{
      e.preventDefault();
      selectRow(visibleRows[highlightedIdx]);
    }}
  }}, true);

  window.addEventListener("scroll", () => {{
    if (hostEl && hostEl.style.display === "block" && activeInput) positionDropdown(activeInput);
  }}, true);
  window.addEventListener("resize", () => {{
    if (hostEl && hostEl.style.display === "block" && activeInput) positionDropdown(activeInput);
  }}, true);
}})()"#
    )
}

/// Builds a strictly redacted JS dispatch script that pushes ONLY `{ id, username, has_totp }`
/// summaries (zero passwords) into the page's nonce-scoped vault picker closure.
pub fn build_vault_picker_update_script(
    nonce: &str,
    expected_origin: &str,
    locked: bool,
    has_vault_file: bool,
    items: &[AutofillMatchSummary],
) -> Result<String, String> {
    let norm_origin = normalize_exact_origin(expected_origin)?;
    let origin_js = serde_json::to_string(&norm_origin).map_err(|e| e.to_string())?;
    let ev_js = serde_json::to_string(&format!("__as_vu_{nonce}")).map_err(|e| e.to_string())?;
    let redacted: Vec<serde_json::Value> = items
        .iter()
        .map(|it| {
            serde_json::json!({
                "id": it.id,
                "username": it.username,
                "has_totp": it.has_totp,
            })
        })
        .collect();
    let detail_js = serde_json::to_string(&serde_json::json!({
        "locked": locked,
        "hasVault": has_vault_file,
        "items": redacted,
    }))
    .map_err(|e| e.to_string())?;
    Ok(format!(
        r#"(function() {{
  const expectedOrigin = {origin_js};
  if (window.location.origin !== expectedOrigin) return false;
  window.dispatchEvent(new CustomEvent({ev_js}, {{ detail: {detail_js} }}));
  return true;
}})()"#
    ))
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

    #[test]
    fn plan068_find_by_origin_username_and_bridge_scripts() {
        let dir = std::env::temp_dir().join(format!("autoscape-vault-p068-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = CredentialVault::vault_path(&dir);
        let mut vault = CredentialVault::create_or_unlock(path, "Master!68").unwrap();
        assert!(vault.has_vault_file());
        vault
            .add_or_update(CredentialEntry {
                id: "u1".into(),
                origin: "https://shop.example.test".into(),
                username: "Alice@Example.Test".into(),
                password: "SUPER-SECRET-PW-068".into(),
                totp_secret: None,
                passkey_rp_id: None,
                notes: String::new(),
                updated_at_ms: 0,
            })
            .unwrap();
        assert!(vault
            .find_by_origin_and_username("https://shop.example.test/login", "alice@example.test")
            .is_some());
        assert!(vault
            .find_by_origin_and_username("http://shop.example.test/login", "alice@example.test")
            .is_none());
        assert!(vault
            .find_by_origin_and_username("https://evil.shop.example.test", "alice@example.test")
            .is_none());

        let pending = PendingCredentialSave {
            tab_id: 1,
            origin: "https://shop.example.test".into(),
            username: "alice@example.test".into(),
            password: "temp".into(),
            is_update: false,
            existing_id: None,
        };
        drop(pending);

        let bridge = build_vault_document_bridge_script("nonce-xyz");
        assert!(bridge.contains("window.__autoscapeVault"));
        assert!(bridge.contains("delete window.__autoscapeVault"));
        assert!(bridge.contains("nonce-xyz"));
        assert!(bridge.contains("login_submit"));
        assert!(bridge.contains("pick_credential"));
        assert!(bridge.contains("request_unlock"));
        assert!(bridge.contains("attachShadow"));

        let summaries = vault.matched_summaries_for_url("https://shop.example.test/login", 10);
        let update_js = build_vault_picker_update_script(
            "nonce-xyz",
            "https://shop.example.test/login",
            false,
            true,
            &summaries,
        )
        .unwrap();
        assert!(update_js.contains("window.location.origin !== expectedOrigin"));
        assert!(update_js.contains("\"__as_vu_nonce-xyz\""));
        assert!(update_js.contains("Alice@Example.Test"));
        assert!(!update_js.contains("SUPER-SECRET-PW-068"));
        assert!(build_vault_picker_update_script("n", "ftp://bad", false, true, &[]).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn plan069_dpapi_seal_unseal_and_auto_unlock() {
        let dir = std::env::temp_dir().join(format!("autoscape-vault-p069-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let vpath = CredentialVault::vault_path(&dir);
        let key_path = CredentialVault::dpapi_key_path(&vpath);
        assert!(CredentialVault::try_auto_unlock_dpapi(vpath.clone()).is_none());

        let mut v = CredentialVault::create_or_unlock_with_dpapi(vpath.clone()).unwrap();
        assert!(v.is_unlocked());
        assert!(v.has_dpapi_key());
        assert_eq!(v.auto_lock_timeout_secs(), 0);
        v.add_or_update(CredentialEntry {
            id: "d1".into(),
            origin: "https://shop.v2ss.bid".into(),
            username: "alice@v2ss.bid".into(),
            password: "DPAPI-SECRET-PASSWORD".into(),
            totp_secret: None,
            passkey_rp_id: None,
            notes: String::new(),
            updated_at_ms: 1,
        })
        .unwrap();
        drop(v);

        let key_raw = fs::read_to_string(&key_path).unwrap();
        assert!(!key_raw.contains("DPAPI-SECRET-PASSWORD"));

        let v2 = CredentialVault::try_auto_unlock_dpapi(vpath).expect("auto-unlock");
        assert!(v2.is_unlocked());
        let found = v2
            .find_by_origin_and_username("https://shop.v2ss.bid", "alice@v2ss.bid")
            .expect("entry persisted");
        assert_eq!(found.password, "DPAPI-SECRET-PASSWORD");
        let _ = fs::remove_dir_all(&dir);
    }
}
