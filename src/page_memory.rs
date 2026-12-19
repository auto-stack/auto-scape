//! Local Multilingual Semantic Page Memory & Cross-Tab RAG Engine
//! (PLAN-035, Wave 4 of Surpass-Chrome Evolution).
//!
//! Indexes visited pages locally with BM25 ranking over English + CJK tokens,
//! strictly excluding InPrivate sessions and sensitive auth/payment URLs.
//!
//! Zero external crate dependencies.

use crate::ai_guardrails::{extract_host, wrap_untrusted_content, UntrustedContentEnvelope};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SENSITIVE_URL_MARKERS: &[&str] = &[
    "login", "signin", "sign-in", "oauth", "checkout", "payment", "password", "passwd", "token",
    "bank", "billing", "2fa", "mfa",
];

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

pub fn tokenize_multilingual(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let mut prev_cjk: Option<char> = None;

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii_buf.push(ch.to_ascii_lowercase());
            prev_cjk = None;
        } else {
            if !ascii_buf.is_empty() {
                if ascii_buf.len() >= 2 {
                    tokens.push(std::mem::take(&mut ascii_buf));
                } else {
                    ascii_buf.clear();
                }
            }
            if is_cjk(ch) {
                tokens.push(ch.to_string());
                if let Some(p) = prev_cjk {
                    let mut bi = String::with_capacity(8);
                    bi.push(p);
                    bi.push(ch);
                    tokens.push(bi);
                }
                prev_cjk = Some(ch);
            } else {
                prev_cjk = None;
            }
        }
    }
    if ascii_buf.len() >= 2 {
        tokens.push(ascii_buf);
    }
    tokens
}

pub fn is_sensitive_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    SENSITIVE_URL_MARKERS.iter().any(|m| lower.contains(m))
}

fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let step = (max_chars.saturating_mul(4) / 5).max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let end = (start + max_chars).min(chars.len());
        let piece: String = chars[start..end].iter().collect();
        let trimmed = piece.trim().to_string();
        if !trimmed.is_empty() {
            out.push(trimmed);
        }
        if end == chars.len() {
            break;
        }
        start += step;
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryDocument {
    pub doc_id: u64,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub kernel: String,
    pub chunks: Vec<String>,
    pub indexed_at_ms: u64,
    pub word_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemorySearchHit {
    pub doc_id: u64,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub snippet: String,
    pub score: f64,
    pub indexed_at_ms: u64,
    pub envelope: Option<UntrustedContentEnvelope>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrossTabSynthesis {
    pub query: String,
    pub tab_count: usize,
    pub hits: Vec<MemorySearchHit>,
    pub combined_envelope: UntrustedContentEnvelope,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedMemory {
    next_doc_id: u64,
    docs: Vec<MemoryDocument>,
}

pub struct PageMemoryIndex {
    path: Option<PathBuf>,
    next_doc_id: u64,
    docs: Vec<MemoryDocument>,
}

impl Default for PageMemoryIndex {
    fn default() -> Self {
        Self::new_in_memory()
    }
}

impl PageMemoryIndex {
    pub fn new_in_memory() -> Self {
        Self {
            path: None,
            next_doc_id: 1,
            docs: Vec::new(),
        }
    }

    pub fn open(config_home: &Path) -> Self {
        let path = config_home.join("page-memory.json");
        let mut idx = Self::new_in_memory();
        idx.path = Some(path.clone());
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(p) = serde_json::from_str::<PersistedMemory>(&raw) {
                idx.next_doc_id = p.next_doc_id.max(1);
                idx.docs = p.docs;
            }
        }
        idx
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create memory dir: {e}"))?;
        }
        let payload = PersistedMemory {
            next_doc_id: self.next_doc_id,
            docs: self.docs.clone(),
        };
        let bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, bytes).map_err(|e| format!("write memory tmp: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("commit memory: {e}"))?;
        Ok(())
    }

    /// Indexes a page if allowed. Returns `Ok(None)` when skipped (InPrivate or sensitive URL).
    pub fn index_document(
        &mut self,
        url: &str,
        title: &str,
        kernel: &str,
        content: &str,
        in_private: bool,
    ) -> Result<Option<u64>, String> {
        if in_private || url.trim().is_empty() || is_sensitive_url(url) {
            return Ok(None);
        }
        let chunks = chunk_text(content, 600);
        if chunks.is_empty() && title.trim().is_empty() {
            return Ok(None);
        }
        let domain = extract_host(url);
        let word_count = tokenize_multilingual(content).len();
        let doc_id = if let Some(existing) = self.docs.iter_mut().find(|d| d.url == url) {
            existing.title = title.to_string();
            existing.domain = domain;
            existing.kernel = kernel.to_string();
            existing.chunks = chunks;
            existing.indexed_at_ms = now_ms();
            existing.word_count = word_count;
            existing.doc_id
        } else {
            let id = self.next_doc_id;
            self.next_doc_id += 1;
            self.docs.push(MemoryDocument {
                doc_id: id,
                url: url.to_string(),
                domain,
                title: title.to_string(),
                kernel: kernel.to_string(),
                chunks,
                indexed_at_ms: now_ms(),
                word_count,
            });
            id
        };
        let _ = self.save();
        Ok(Some(doc_id))
    }

    pub fn search(
        &self,
        query: &str,
        domain_filter: Option<&str>,
        limit: usize,
        wrap_envelope: bool,
    ) -> Vec<MemorySearchHit> {
        let q_tokens: Vec<String> = tokenize_multilingual(query);
        if q_tokens.is_empty() {
            return Vec::new();
        }
        let q_set: BTreeSet<&str> = q_tokens.iter().map(|s| s.as_str()).collect();
        let docs: Vec<&MemoryDocument> = self
            .docs
            .iter()
            .filter(|d| {
                domain_filter
                    .map(|f| d.domain.eq_ignore_ascii_case(f) || d.domain.ends_with(&format!(".{}", f.to_ascii_lowercase())))
                    .unwrap_or(true)
            })
            .collect();
        if docs.is_empty() {
            return Vec::new();
        }

        // Flatten chunks for BM25 scoring.
        struct ChunkRef<'a> {
            doc: &'a MemoryDocument,
            text: String,
            tf: BTreeMap<String, usize>,
            len: usize,
        }
        let mut chunks = Vec::new();
        let mut df: BTreeMap<String, usize> = BTreeMap::new();
        let mut total_len = 0usize;

        for doc in docs {
            let iter_chunks: Vec<String> = if doc.chunks.is_empty() {
                vec![doc.title.clone()]
            } else {
                doc.chunks
                    .iter()
                    .map(|c| format!("{} {}", doc.title, c))
                    .collect()
            };
            for text in iter_chunks {
                let toks = tokenize_multilingual(&text);
                let len = toks.len().max(1);
                total_len += len;
                let mut tf = BTreeMap::new();
                for tok in toks {
                    *tf.entry(tok).or_insert(0) += 1;
                }
                for q in &q_set {
                    if tf.contains_key(*q) {
                        *df.entry((*q).to_string()).or_insert(0) += 1;
                    }
                }
                chunks.push(ChunkRef { doc, text, tf, len });
            }
        }

        let n_docs = chunks.len() as f64;
        let avgdl = (total_len as f64 / n_docs).max(1.0);
        let k1 = 1.5f64;
        let b = 0.75f64;

        let mut best_by_doc: BTreeMap<u64, MemorySearchHit> = BTreeMap::new();
        for ch in chunks {
            let mut score = 0.0f64;
            for q in &q_set {
                let Some(&f) = ch.tf.get(*q) else {
                    continue;
                };
                let doc_freq = *df.get(*q).unwrap_or(&0) as f64;
                let idf = ((n_docs - doc_freq + 0.5) / (doc_freq + 0.5) + 1.0).ln();
                let tf_f = f as f64;
                let denom = tf_f + k1 * (1.0 - b + b * (ch.len as f64 / avgdl));
                score += idf * (tf_f * (k1 + 1.0)) / denom;
            }
            if score > 0.0 {
                let replace = best_by_doc
                    .get(&ch.doc.doc_id)
                    .map(|prev| score > prev.score)
                    .unwrap_or(true);
                if replace {
                    let snippet: String = ch.text.chars().take(240).collect();
                    let envelope = wrap_envelope
                        .then(|| wrap_untrusted_content(&ch.doc.url, &snippet));
                    best_by_doc.insert(
                        ch.doc.doc_id,
                        MemorySearchHit {
                            doc_id: ch.doc.doc_id,
                            url: ch.doc.url.clone(),
                            domain: ch.doc.domain.clone(),
                            title: ch.doc.title.clone(),
                            snippet,
                            score,
                            indexed_at_ms: ch.doc.indexed_at_ms,
                            envelope,
                        },
                    );
                }
            }
        }

        let mut hits: Vec<MemorySearchHit> = best_by_doc.into_values().collect();
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.url.cmp(&b.url))
        });
        hits.truncate(limit.max(1));
        hits
    }

    pub fn forget_url(&mut self, url: &str) -> bool {
        let before = self.docs.len();
        self.docs.retain(|d| d.url != url);
        let removed = self.docs.len() != before;
        if removed {
            let _ = self.save();
        }
        removed
    }

    pub fn forget_domain(&mut self, domain: &str) -> usize {
        let target = domain.trim().to_ascii_lowercase();
        let before = self.docs.len();
        self.docs.retain(|d| {
            !(d.domain == target || d.domain.ends_with(&format!(".{target}")))
        });
        let removed = before - self.docs.len();
        if removed > 0 {
            let _ = self.save();
        }
        removed
    }

    pub fn clear_all(&mut self) {
        self.docs.clear();
        let _ = self.save();
    }

    pub fn doc_count(&self) -> usize {
        self.docs.len()
    }
}

/// Builds a prompt-injection-isolated cross-tab RAG synthesis across open tabs.
pub fn synthesize_open_tabs(tabs: &[(String, String, String)], query: &str) -> CrossTabSynthesis {
    let mut temp = PageMemoryIndex::new_in_memory();
    for (url, title, body) in tabs {
        let _ = temp.index_document(url, title, "open_tab", body, false);
    }
    let hits = temp.search(query, None, tabs.len().max(1), false);
    let mut combined = String::new();
    for h in &hits {
        combined.push_str(&format!("[{} | {}]\n{}\n\n", h.title, h.url, h.snippet));
    }
    let combined_envelope = wrap_untrusted_content("autoscape://open-tabs", &combined);
    CrossTabSynthesis {
        query: query.to_string(),
        tab_count: tabs.len(),
        hits,
        combined_envelope,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multilingual_bm25_and_privacy_exclusions() {
        let mut idx = PageMemoryIndex::new_in_memory();
        assert_eq!(
            idx.index_document("https://bank.example/login", "Login", "web", "secret", false)
                .unwrap(),
            None
        );
        assert_eq!(
            idx.index_document("https://news.example/a", "Private", "web", "secret", true)
                .unwrap(),
            None
        );
        idx.index_document(
            "https://docs.example/rust",
            "Rust Async Guide",
            "autodown",
            "Tokio runtime provides async task scheduling and futures",
            false,
        )
        .unwrap();
        idx.index_document(
            "https://docs.example/cn",
            "浏览器架构",
            "autodown",
            "AutoScape 使用三内核架构实现高性能语义快照与隐私保护",
            false,
        )
        .unwrap();

        let en_hits = idx.search("async futures", None, 5, true);
        assert_eq!(en_hits[0].url, "https://docs.example/rust");
        assert!(en_hits[0].envelope.is_some());

        let cn_hits = idx.search("语义快照", None, 5, false);
        assert_eq!(cn_hits[0].url, "https://docs.example/cn");
    }
}
