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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemoryDocument {
    pub doc_id: u64,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub kernel: String,
    pub chunks: Vec<String>,
    pub indexed_at_ms: u64,
    pub word_count: usize,
    #[serde(default)]
    pub embedding: Vec<f32>,
    #[serde(default)]
    pub source_kind: crate::hybrid_memory::MemorySourceKind,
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
    embedding_config: Option<crate::hybrid_memory::EmbeddingProviderConfig>,
    last_embedding_backend: &'static str,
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
            embedding_config: None,
            last_embedding_backend: "local_semantic_128",
        }
    }

    pub fn set_embedding_config(
        &mut self,
        cfg: Option<crate::hybrid_memory::EmbeddingProviderConfig>,
    ) {
        self.embedding_config = cfg;
    }

    pub fn embedding_config(&self) -> Option<&crate::hybrid_memory::EmbeddingProviderConfig> {
        self.embedding_config.as_ref()
    }

    pub fn last_embedding_backend(&self) -> &'static str {
        self.last_embedding_backend
    }

    fn embed_text_with_backend(&self, text: &str) -> (Vec<f32>, &'static str) {
        if let Some(cfg) = &self.embedding_config {
            cfg.embed_with_fallback(text)
        } else {
            (
                crate::hybrid_memory::LocalSemanticEmbedder::embed(text),
                "local_semantic_128",
            )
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
                // Backfill missing dense embeddings for legacy persisted indexes.
                let mut backfilled = false;
                for d in &mut idx.docs {
                    if d.embedding.is_empty() {
                        let full = format!("{} {}", d.title, d.chunks.join(" "));
                        d.embedding = crate::hybrid_memory::LocalSemanticEmbedder::embed(&full);
                        backfilled = true;
                    }
                }
                if backfilled {
                    let _ = idx.save();
                }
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
        self.index_typed_document(
            url,
            title,
            kernel,
            content,
            in_private,
            crate::hybrid_memory::MemorySourceKind::Page,
        )
    }

    pub fn index_typed_document(
        &mut self,
        url: &str,
        title: &str,
        kernel: &str,
        content: &str,
        in_private: bool,
        source_kind: crate::hybrid_memory::MemorySourceKind,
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
        let embed_input = format!("{title} {content}");
        let (embedding, backend) = self.embed_text_with_backend(&embed_input);
        self.last_embedding_backend = backend;
        let doc_id = if let Some(existing) = self.docs.iter_mut().find(|d| d.url == url) {
            existing.title = title.to_string();
            existing.domain = domain;
            existing.kernel = kernel.to_string();
            existing.chunks = chunks;
            existing.indexed_at_ms = now_ms();
            existing.word_count = word_count;
            existing.embedding = embedding;
            existing.source_kind = source_kind;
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
                embedding,
                source_kind,
            });
            id
        };
        let _ = self.save();
        Ok(Some(doc_id))
    }

    pub fn docs(&self) -> &[MemoryDocument] {
        &self.docs
    }

    /// Hybrid BM25 + dense vector semantic search fused via Reciprocal Rank Fusion (RRF).
    pub fn search_hybrid(
        &self,
        query: &str,
        domain_filter: Option<&str>,
        limit: usize,
        _wrap_envelope: bool,
        mode: crate::hybrid_memory::HybridSearchMode,
    ) -> Vec<crate::hybrid_memory::HybridSearchHit> {
        use crate::hybrid_memory::{
            cosine_similarity, rrf_fuse, HybridSearchHit, HybridSearchMode,
            LocalSemanticEmbedder, DEFAULT_BM25_WEIGHT, DEFAULT_VECTOR_WEIGHT, RRF_K,
        };
        let q = query.trim();
        if q.is_empty() || self.docs.is_empty() {
            return Vec::new();
        }
        let allowed_docs: Vec<&MemoryDocument> = self
            .docs
            .iter()
            .filter(|d| {
                domain_filter
                    .map(|f| {
                        d.domain.eq_ignore_ascii_case(f)
                            || d.domain.ends_with(&format!(".{}", f.to_ascii_lowercase()))
                    })
                    .unwrap_or(true)
            })
            .collect();
        if allowed_docs.is_empty() {
            return Vec::new();
        }

        let bm25_hits = self.search(q, domain_filter, allowed_docs.len(), false);
        let mut bm25_map: BTreeMap<u64, (f64, String)> = BTreeMap::new();
        let mut bm25_ranked: Vec<(u64, f64)> = Vec::new();
        for h in bm25_hits {
            bm25_map.insert(h.doc_id, (h.score, h.snippet));
            bm25_ranked.push((h.doc_id, h.score));
        }

        let (q_vec, _q_backend) = self.embed_text_with_backend(q);
        let mut local_q_vec: Option<Vec<f32>> = None;
        let mut vec_map: BTreeMap<u64, f64> = BTreeMap::new();
        let mut vec_ranked: Vec<(u64, f64)> = Vec::new();
        for doc in &allowed_docs {
            let sim = if !doc.embedding.is_empty() && doc.embedding.len() == q_vec.len() {
                cosine_similarity(&q_vec, &doc.embedding)
            } else {
                let lq = local_q_vec.get_or_insert_with(|| LocalSemanticEmbedder::embed(q));
                if doc.embedding.len() == crate::hybrid_memory::EMBEDDING_DIM {
                    cosine_similarity(lq, &doc.embedding)
                } else {
                    let fallback = LocalSemanticEmbedder::embed(&format!(
                        "{} {}",
                        doc.title,
                        doc.chunks.join(" ")
                    ));
                    cosine_similarity(lq, &fallback)
                }
            };
            if sim > 0.01 {
                vec_map.insert(doc.doc_id, sim);
                vec_ranked.push((doc.doc_id, sim));
            }
        }
        vec_ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let doc_by_id: BTreeMap<u64, &MemoryDocument> =
            allowed_docs.iter().map(|d| (d.doc_id, *d)).collect();

        let scored_ids: Vec<(u64, f64)> = match mode {
            HybridSearchMode::Bm25Only => bm25_ranked.clone(),
            HybridSearchMode::VectorOnly => vec_ranked.clone(),
            HybridSearchMode::Hybrid => {
                let mut fused: Vec<(u64, f64)> = rrf_fuse(
                    &bm25_ranked,
                    &vec_ranked,
                    DEFAULT_BM25_WEIGHT,
                    DEFAULT_VECTOR_WEIGHT,
                    RRF_K,
                )
                .into_iter()
                .collect();
                fused.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                fused
            }
        };

        let mut out = Vec::new();
        for (doc_id, hybrid_score) in scored_ids.into_iter().take(limit.max(1)) {
            let Some(doc) = doc_by_id.get(&doc_id) else {
                continue;
            };
            let (bm25_score, snippet) = bm25_map
                .get(&doc_id)
                .cloned()
                .unwrap_or_else(|| {
                    let s: String = doc
                        .chunks
                        .first()
                        .map(|c| c.chars().take(240).collect())
                        .unwrap_or_else(|| doc.title.clone());
                    (0.0, s)
                });
            let vector_score = *vec_map.get(&doc_id).unwrap_or(&0.0);
            out.push(HybridSearchHit {
                doc_id: doc.doc_id,
                url: doc.url.clone(),
                domain: doc.domain.clone(),
                title: doc.title.clone(),
                snippet,
                source_kind: doc.source_kind,
                bm25_score,
                vector_score,
                hybrid_score,
                indexed_at_ms: doc.indexed_at_ms,
            });
        }
        out
    }

    pub fn find_related(
        &self,
        doc_id: u64,
        limit: usize,
    ) -> Vec<crate::hybrid_memory::RelatedDocHit> {
        let Some(anchor) = self.docs.iter().find(|d| d.doc_id == doc_id) else {
            return Vec::new();
        };
        let mut hits: Vec<crate::hybrid_memory::RelatedDocHit> = self
            .docs
            .iter()
            .filter(|d| d.doc_id != doc_id)
            .map(|d| {
                let sim = crate::hybrid_memory::cosine_similarity(&anchor.embedding, &d.embedding);
                crate::hybrid_memory::RelatedDocHit {
                    doc_id: d.doc_id,
                    url: d.url.clone(),
                    title: d.title.clone(),
                    source_kind: d.source_kind,
                    similarity: sim,
                }
            })
            .filter(|h| h.similarity > 0.0)
            .collect();
        hits.sort_by(|a, b| {
            b.similarity
                .partial_cmp(&a.similarity)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit.max(1));
        hits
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
