//! Immersive Bilingual Translation & Selection Lookup (PLAN-038, Batch 2B).
//!
//! Provides:
//! - Script-ratio language detector (`detect_language`)
//! - `TranslationProvider` trait
//! - `OfflineGlossaryTranslator` (deterministic zero-network tech/web glossary)
//! - `OpenAiCompatibleTranslator` (opt-in HTTP `/v1/chat/completions` via existing `reqwest`)
//! - `translate_autodown_bilingual` (inserts `> [译] ...` while leaving fenced code untouched)
//! - Safe JSON-escaped WebView2 DOM bilingual inject/clear scripts
//! - `lookup_selection_and_optionally_save` integrating with `PageMemoryIndex`
//!
//! Zero new external crate dependencies.

use crate::page_memory::PageMemoryIndex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LangCode {
    Auto,
    ZhCn,
    En,
    Ja,
    Ko,
}

impl LangCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ZhCn => "zh-CN",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" => Self::ZhCn,
            "en" | "en-us" | "en-gb" => Self::En,
            "ja" | "jp" => Self::Ja,
            "ko" | "kr" => Self::Ko,
            _ => Self::Auto,
        }
    }
}

pub fn detect_language(text: &str) -> LangCode {
    let mut cjk = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    for ch in text.chars() {
        let code = ch as u32;
        if (0x3040..=0x30FF).contains(&code) {
            kana += 1;
        } else if (0xAC00..=0xD7AF).contains(&code) {
            hangul += 1;
        } else if (0x4E00..=0x9FFF).contains(&code) || (0x3400..=0x4DBF).contains(&code) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if kana > 0 {
        LangCode::Ja
    } else if hangul > 0 && hangul >= cjk {
        LangCode::Ko
    } else if cjk > 0 && cjk * 2 >= latin {
        LangCode::ZhCn
    } else if latin > 0 {
        LangCode::En
    } else {
        LangCode::Auto
    }
}

pub trait TranslationProvider {
    fn translate_batch(&self, texts: &[String], target: LangCode) -> Result<Vec<String>, String>;
}

/// Deterministic zero-network bilingual glossary translator (ideal for offline fallback & tests).
#[derive(Clone, Debug, Default)]
pub struct OfflineGlossaryTranslator;

const EN_ZH_GLOSSARY: &[(&str, &str)] = &[
    ("browser", "浏览器"),
    ("memory", "内存"),
    ("privacy", "隐私"),
    ("security", "安全"),
    ("tab hibernation", "页签休眠"),
    ("hello world", "你好世界"),
    ("performance", "性能"),
    ("encryption", "加密"),
    ("translation", "翻译"),
];

impl TranslationProvider for OfflineGlossaryTranslator {
    fn translate_batch(&self, texts: &[String], target: LangCode) -> Result<Vec<String>, String> {
        let out = texts
            .iter()
            .map(|t| {
                let lower = t.to_ascii_lowercase();
                if target == LangCode::ZhCn {
                    let mut tr = t.clone();
                    let mut matched = false;
                    for (en, zh) in EN_ZH_GLOSSARY {
                        if lower.contains(en) {
                            matched = true;
                            tr = format!("{tr} ({zh})");
                            break;
                        }
                    }
                    if matched {
                        tr
                    } else {
                        format!("[zh-CN] {t}")
                    }
                } else {
                    format!("[{}] {t}", target.as_str())
                }
            })
            .collect();
        Ok(out)
    }
}

/// Opt-in OpenAI-compatible translation client reusing existing `reqwest::blocking::Client`.
#[derive(Clone, Debug)]
pub struct OpenAiCompatibleTranslator {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub timeout_ms: u64,
}

impl TranslationProvider for OpenAiCompatibleTranslator {
    fn translate_batch(&self, texts: &[String], target: LangCode) -> Result<Vec<String>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let endpoint = format!(
            "{}/v1/chat/completions",
            self.base_url.trim_end_matches('/')
        );
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(self.timeout_ms.max(500)))
            .build()
            .map_err(|e| format!("build http client: {e}"))?;
        let mut results = Vec::with_capacity(texts.len());
        for text in texts {
            let body = json!({
                "model": self.model,
                "messages": [
                    {
                        "role": "system",
                        "content": format!("Translate strictly into {}. Output only the translation.", target.as_str())
                    },
                    { "role": "user", "content": text }
                ]
            });
            let mut req = client.post(&endpoint).json(&body);
            if !self.api_key.is_empty() {
                req = req.bearer_auth(&self.api_key);
            }
            let resp = req.send().map_err(|e| format!("translation request failed: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("translation endpoint returned HTTP {}", resp.status()));
            }
            let v: serde_json::Value = resp
                .json()
                .map_err(|e| format!("parse translation response: {e}"))?;
            let content = v["choices"][0]["message"]["content"]
                .as_str()
                .ok_or_else(|| "missing choices[0].message.content in translation response".to_string())?;
            results.push(content.trim().to_string());
        }
        Ok(results)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BilingualDocument {
    pub source_lang: LangCode,
    pub target_lang: LangCode,
    pub translated_blocks: usize,
    pub skipped_code_blocks: usize,
    pub markdown: String,
}

/// Translates AutoDown/Markdown prose and headings into bilingual form while leaving fenced code blocks untouched.
pub fn translate_autodown_bilingual(
    markdown: &str,
    target: LangCode,
    provider: &dyn TranslationProvider,
) -> Result<BilingualDocument, String> {
    let source_lang = detect_language(markdown);
    let mut in_fence = false;
    let mut skipped_code_blocks = 0usize;
    let mut out_lines: Vec<String> = Vec::new();
    let mut to_translate: Vec<(usize, String)> = Vec::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if !in_fence {
                skipped_code_blocks += 1;
            }
            in_fence = !in_fence;
            out_lines.push(line.to_string());
            continue;
        }
        out_lines.push(line.to_string());
        if in_fence || trimmed.is_empty() || trimmed.starts_with("> [译]") {
            continue;
        }
        let clean_src = trimmed.trim_start_matches('#').trim();
        if !clean_src.is_empty() {
            to_translate.push((out_lines.len() - 1, clean_src.to_string()));
        }
    }

    let sources: Vec<String> = to_translate.iter().map(|(_, s)| s.clone()).collect();
    let translated = if sources.is_empty() {
        Vec::new()
    } else {
        provider.translate_batch(&sources, target)?
    };
    if translated.len() != sources.len() {
        return Err("translation provider returned mismatched item count".into());
    }

    let mut final_lines = Vec::with_capacity(out_lines.len() + translated.len());
    let mut tr_iter = to_translate.into_iter().zip(translated.into_iter()).peekable();
    for (idx, line) in out_lines.into_iter().enumerate() {
        final_lines.push(line);
        if let Some(((target_idx, _), _)) = tr_iter.peek() {
            if *target_idx == idx {
                let (_, tr_text) = tr_iter.next().unwrap();
                final_lines.push(format!("> [译] {tr_text}"));
            }
        }
    }

    Ok(BilingualDocument {
        source_lang,
        target_lang: target,
        translated_blocks: sources.len(),
        skipped_code_blocks,
        markdown: final_lines.join("\n"),
    })
}

/// Safe JSON-serialized WebView2 DOM script that appends bilingual translations below paragraphs.
pub fn build_webview_bilingual_inject_script(pairs: &[(String, String)]) -> String {
    let encoded = serde_json::to_string(pairs).unwrap_or_else(|_| "[]".into());
    format!(
        "(() => {{ const pairs = {encoded}; for (const [src, dst] of pairs) {{ for (const el of document.querySelectorAll('p,h1,h2,h3,li')) {{ if (el.innerText && el.innerText.trim() === src.trim() && !el.nextElementSibling?.classList?.contains('autoscape-bilingual-tr')) {{ const s = document.createElement('div'); s.className = 'autoscape-bilingual-tr'; s.style.opacity = '0.78'; s.style.marginTop = '2px'; s.textContent = dst; el.insertAdjacentElement('afterend', s); }} }} }} }})();"
    )
}

pub fn build_webview_bilingual_clear_script() -> &'static str {
    "(() => { document.querySelectorAll('.autoscape-bilingual-tr').forEach(el => el.remove()); })();"
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionLookupResult {
    pub source_text: String,
    pub translated_text: String,
    pub source_lang: LangCode,
    pub target_lang: LangCode,
    pub saved_doc_id: Option<u64>,
}

pub fn lookup_selection_and_optionally_save(
    url: &str,
    title: &str,
    selection: &str,
    target: LangCode,
    provider: &dyn TranslationProvider,
    memory: Option<&mut PageMemoryIndex>,
) -> Result<SelectionLookupResult, String> {
    let trimmed = selection.trim();
    if trimmed.is_empty() {
        return Err("selection text must not be empty".into());
    }
    let source_lang = detect_language(trimmed);
    let tr = provider.translate_batch(&[trimmed.to_string()], target)?;
    let translated_text = tr.into_iter().next().unwrap_or_default();
    let saved_doc_id = if let Some(mem) = memory {
        let note = format!("{trimmed}\n→ {translated_text}");
        mem.index_document(url, title, "bilingual_note", &note, false)?
    } else {
        None
    };
    Ok(SelectionLookupResult {
        source_text: trimmed.to_string(),
        translated_text,
        source_lang,
        target_lang: target,
        saved_doc_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages_and_preserves_code_fences() {
        assert_eq!(detect_language("Hello browser world"), LangCode::En);
        assert_eq!(detect_language("浏览器与隐私保护"), LangCode::ZhCn);
        assert_eq!(detect_language("こんにちは世界"), LangCode::Ja);
        assert_eq!(detect_language("안녕하세요 브라우저"), LangCode::Ko);

        let md = "# Title\n\nTab hibernation saves memory.\n\n```rust\nfn main() {}\n```\n";
        let doc = translate_autodown_bilingual(md, LangCode::ZhCn, &OfflineGlossaryTranslator).unwrap();
        assert_eq!(doc.translated_blocks, 2);
        assert_eq!(doc.skipped_code_blocks, 1);
        assert!(doc.markdown.contains("> [译] Tab hibernation saves memory. (内存)"));
        assert!(doc.markdown.contains("fn main() {}\n```"));
        assert!(!doc.markdown.contains("> [译] fn main()"));
    }
}
