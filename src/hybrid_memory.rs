//! Hybrid BM25 + Dense Vector Semantic Memory Engine (PLAN-044, Design 35).
//!
//! Zero external crate dependencies:
//! - Deterministic 128-dim L2-normalized local semantic embedder (`LocalSemanticEmbedder`)
//!   combining exact bilingual tokens, ASCII 3/4-grams, CJK unigrams/bigrams, and
//!   curated EN<->ZH concept bridges using signed FNV-1a feature hashing.
//! - Optional OpenAI-compatible HTTP `/v1/embeddings` provider with graceful local fallback.
//! - Reciprocal Rank Fusion (`rrf_fuse`) blending BM25 lexical and cosine vector ranks.

use crate::page_memory::tokenize_multilingual;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const EMBEDDING_DIM: usize = 128;
pub const RRF_K: f64 = 60.0;
pub const DEFAULT_BM25_WEIGHT: f64 = 0.55;
pub const DEFAULT_VECTOR_WEIGHT: f64 = 0.45;

/// Curated bilingual concept projection bridges so cross-lingual queries
/// (`"密码安全"` <-> `"Credential Vault"`, `"split pane"` <-> `"双栏分屏"`) share semantic dims.
const CONCEPT_GROUPS: &[(&str, &[&str])] = &[
    ("concept:auth", &["password", "credential", "credentials", "vault", "totp", "otp", "passkey", "login", "auth", "authentication", "密码", "凭据", "保险库", "动态码", "安全", "认证"]),
    ("concept:split", &["split", "pane", "panes", "dual", "side", "divider", "ratio", "分屏", "双栏", "主栏", "副栏", "并排", "比例"]),
    ("concept:notes", &["note", "notes", "clip", "clipper", "highlight", "annotation", "annotations", "quote", "excerpt", "markdown", "笔记", "剪藏", "批注", "高亮", "摘录", "离线"]),
    ("concept:memory", &["search", "memory", "vector", "embedding", "embeddings", "semantic", "hybrid", "rag", "bm25", "rrf", "retrieve", "检索", "记忆", "向量", "语义", "混合", "搜索"]),
    ("concept:translate", &["translate", "translation", "bilingual", "language", "翻译", "双语", "对照", "语言"]),
    ("concept:privacy", &["privacy", "tracker", "trackers", "shield", "adblock", "block", "https", "隐私", "拦截", "护盾", "广告", "追踪"]),
    ("concept:lens", &["capture", "screenshot", "lens", "autolens", "region", "ocr", "visual", "snapshot", "svg", "截图", "截屏", "区域", "采集", "视觉", "快照"]),
    ("concept:tabs", &["tab", "tabs", "workspace", "workspaces", "hibernate", "hibernation", "pinned", "标签", "页签", "工作区", "休眠", "置顶"]),
    ("concept:browser", &["browser", "webview", "webview2", "dom", "html", "css", "page", "url", "navigation", "浏览器", "网页", "导航", "内核"]),
    ("concept:task", &["task", "process", "monitor", "cpu", "ram", "任务", "进程", "内存", "监控"]),
    ("concept:agent", &["agent", "copilot", "workflow", "mcp", "tool", "automation", "hitl", "助手", "智能体", "工作流", "自动"]),
    ("concept:sync", &["export", "import", "sync", "backup", "bundle", "handoff", "jade", "导出", "导入", "同步", "备份", "迁移"]),
];

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn hash_add(vec: &mut [f32; EMBEDDING_DIM], feature: &str, weight: f32) {
    let h = fnv1a_64(feature.as_bytes());
    let bucket = (h as usize) % EMBEDDING_DIM;
    let sign = if (h >> 63) == 0 { 1.0f32 } else { -1.0f32 };
    vec[bucket] += sign * weight;
}

pub struct LocalSemanticEmbedder;

impl LocalSemanticEmbedder {
    /// Computes a deterministic L2-normalized 128-dim semantic embedding for EN/CJK text.
    pub fn embed(text: &str) -> Vec<f32> {
        let mut raw = [0.0f32; EMBEDDING_DIM];
        let lower = text.to_lowercase();
        let tokens = tokenize_multilingual(&lower);

        // 1. Exact bilingual tokens (unigrams + CJK bigrams).
        for tok in &tokens {
            hash_add(&mut raw, &format!("t:{tok}"), 1.0);

            // 2. Character 3-grams and 4-grams for ASCII words (captures stems/inflections).
            if tok.is_ascii() && tok.len() >= 3 {
                let bytes = tok.as_bytes();
                for n in [3usize, 4usize] {
                    if bytes.len() >= n {
                        for win in bytes.windows(n) {
                            if let Ok(g) = std::str::from_utf8(win) {
                                hash_add(&mut raw, &format!("g{n}:{g}"), 0.35);
                            }
                        }
                    }
                }
            }
        }

        // 3. Curated bilingual concept projection bridges.
        for &(concept, triggers) in CONCEPT_GROUPS {
            let mut matched = false;
            for &kw in triggers {
                if kw.is_ascii() {
                    if tokens.iter().any(|t| t == kw || (kw.len() >= 4 && t.starts_with(kw))) {
                        matched = true;
                        break;
                    }
                } else if lower.contains(kw) {
                    matched = true;
                    break;
                }
            }
            if matched {
                hash_add(&mut raw, concept, 2.4);
                hash_add(&mut raw, &format!("{concept}#2"), 1.6);
            }
        }

        // 4. L2 normalize.
        let norm_sq: f32 = raw.iter().map(|v| v * v).sum();
        if norm_sq > 1e-12 {
            let inv = 1.0 / norm_sq.sqrt();
            for v in &mut raw {
                *v *= inv;
            }
        }
        raw.to_vec()
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f64;
        let yf = y as f64;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    if na <= 1e-12 || nb <= 1e-12 {
        0.0
    } else {
        (dot / (na.sqrt() * nb.sqrt())).clamp(-1.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingProviderConfig {
    pub endpoint_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
}

impl EmbeddingProviderConfig {
    /// Calls an optional OpenAI-compatible HTTP `/v1/embeddings` endpoint and falls back
    /// cleanly to `LocalSemanticEmbedder` on any error or unsupported scheme.
    pub fn embed_with_fallback(&self, text: &str) -> (Vec<f32>, &'static str) {
        if let Ok(vec) = self.try_remote_embed(text) {
            return (vec, "remote_http");
        }
        (LocalSemanticEmbedder::embed(text), "local_semantic_128")
    }

    fn try_remote_embed(&self, text: &str) -> Result<Vec<f32>, String> {
        let rest = self
            .endpoint_url
            .strip_prefix("http://")
            .ok_or_else(|| "remote embedding fallback: only http:// supported offline".to_string())?;
        let (host_port, path) = match rest.split_once('/') {
            Some((hp, p)) => (hp, format!("/{p}")),
            None => (rest, "/v1/embeddings".to_string()),
        };
        let addr = host_port
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| "no socket address".to_string())?;
        let timeout = Duration::from_millis(self.timeout_ms.max(200));
        let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));

        let payload = serde_json::json!({
            "model": self.model,
            "input": text,
        })
        .to_string();
        let auth_hdr = match &self.api_key {
            Some(k) if !k.is_empty() => format!("Authorization: Bearer {k}\r\n"),
            _ => String::new(),
        };
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {host_port}\r\n{auth_hdr}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut resp = String::new();
        stream.read_to_string(&mut resp).map_err(|e| e.to_string())?;
        let (_, body) = resp
            .split_once("\r\n\r\n")
            .ok_or_else(|| "malformed response".to_string())?;
        let val: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        let arr = val
            .get("data")
            .and_then(|d| d.get(0))
            .and_then(|i| i.get("embedding"))
            .and_then(|e| e.as_array())
            .ok_or_else(|| "missing data[0].embedding".to_string())?;
        let out: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
        if out.is_empty() {
            return Err("empty remote embedding".into());
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HybridSearchMode {
    Hybrid,
    Bm25Only,
    VectorOnly,
}

impl Default for HybridSearchMode {
    fn default() -> Self {
        Self::Hybrid
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceKind {
    Page,
    Clip,
    Highlight,
    LensRegion,
}

impl Default for MemorySourceKind {
    fn default() -> Self {
        Self::Page
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HybridSearchHit {
    pub doc_id: u64,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub snippet: String,
    pub source_kind: MemorySourceKind,
    pub bm25_score: f64,
    pub vector_score: f64,
    pub hybrid_score: f64,
    pub indexed_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelatedDocHit {
    pub doc_id: u64,
    pub url: String,
    pub title: String,
    pub source_kind: MemorySourceKind,
    pub similarity: f64,
}

/// Reciprocal Rank Fusion over two ranked lists `(doc_id, score)`.
/// Returns a map from `doc_id` to fused RRF score.
pub fn rrf_fuse(
    bm25_ranked: &[(u64, f64)],
    vec_ranked: &[(u64, f64)],
    w_bm25: f64,
    w_vec: f64,
    k: f64,
) -> BTreeMap<u64, f64> {
    let mut fused: BTreeMap<u64, f64> = BTreeMap::new();
    for (rank, &(doc_id, _)) in bm25_ranked.iter().enumerate() {
        *fused.entry(doc_id).or_insert(0.0) += w_bm25 / (k + (rank as f64) + 1.0);
    }
    for (rank, &(doc_id, _)) in vec_ranked.iter().enumerate() {
        *fused.entry(doc_id).or_insert(0.0) += w_vec / (k + (rank as f64) + 1.0);
    }
    fused
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_lingual_and_morphological_similarity() {
        let vault_en = LocalSemanticEmbedder::embed("Zero-knowledge Credential Vault with TOTP");
        let q_zh = LocalSemanticEmbedder::embed("密码安全");
        let sim_vault = cosine_similarity(&vault_en, &q_zh);

        let unrelated = LocalSemanticEmbedder::embed("Garden flowers and sunny weather");
        let sim_unrelated = cosine_similarity(&unrelated, &q_zh);
        assert!(sim_vault > sim_unrelated + 0.25, "vault={sim_vault} unrelated={sim_unrelated}");

        let auth_a = LocalSemanticEmbedder::embed("authentication");
        let auth_b = LocalSemanticEmbedder::embed("authenticating");
        assert!(cosine_similarity(&auth_a, &auth_b) > 0.35);
    }
}
