//! Live Privacy Shield, URL Tracker Stripping, HTTPS-Only Upgrade & Fingerprint Defense
//! (PLAN-033, Wave 2 of Surpass-Chrome Evolution).
//!
//! Zero external crate dependencies.

use crate::ai_guardrails::extract_host;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "yclid", "mc_eid", "mc_cid", "igshid", "spm",
    "_hsenc", "_hsmi", "mkt_tok", "ref_src", "si",
];

fn is_tracking_param(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("utm_") || TRACKING_PARAMS.iter().any(|p| *p == lower)
}

/// Strips known tracking query parameters while preserving functional params, order, and `#fragment`.
pub fn strip_tracking_params(url: &str) -> (String, Vec<String>) {
    let (without_frag, frag) = match url.split_once('#') {
        Some((l, r)) => (l, Some(r)),
        None => (url, None),
    };
    let Some((base, query)) = without_frag.split_once('?') else {
        return (url.to_string(), Vec::new());
    };
    let mut kept = Vec::new();
    let mut stripped = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let key = pair.split_once('=').map(|(k, _)| k).unwrap_or(pair);
        if is_tracking_param(key) {
            stripped.push(key.to_string());
        } else {
            kept.push(pair);
        }
    }
    if stripped.is_empty() {
        return (url.to_string(), Vec::new());
    }
    let mut out = base.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    (out, stripped)
}

pub fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "localhost"
        || h == "127.0.0.1"
        || h == "::1"
        || h == "[::1]"
        || h.starts_with("127.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpsOnlyMode {
    Off,
    UpgradeWithFallback,
    Strict,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum HttpsUpgradeDecision {
    Keep,
    Upgraded { url: String },
    InterstitialRequired { original_url: String, upgraded_url: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldNavResult {
    pub url: String,
    pub stripped_params: Vec<String>,
    pub https_decision: HttpsUpgradeDecision,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PrivacyShield {
    pub enabled: bool,
    pub https_only: HttpsOnlyMode,
    pub strip_trackers: bool,
    pub fingerprint_defense: bool,
    pub disabled_sites: BTreeSet<String>,
    pub http_exceptions: BTreeSet<String>,
    pub site_blocked_counts: BTreeMap<String, u64>,
    pub total_blocked: u64,
    pub total_trackers_stripped: u64,
}

impl Default for PrivacyShield {
    fn default() -> Self {
        Self {
            enabled: true,
            https_only: HttpsOnlyMode::UpgradeWithFallback,
            strip_trackers: true,
            fingerprint_defense: true,
            disabled_sites: BTreeSet::new(),
            http_exceptions: BTreeSet::new(),
            site_blocked_counts: BTreeMap::new(),
            total_blocked: 0,
            total_trackers_stripped: 0,
        }
    }
}

impl PrivacyShield {
    pub fn is_active_for_url(&self, url: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let host = extract_host(url);
        if host.is_empty() {
            return true;
        }
        !self.disabled_sites.contains(&host)
    }

    pub fn toggle_global(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    pub fn toggle_site(&mut self, host: &str) -> bool {
        let h = host.trim().to_ascii_lowercase();
        if self.disabled_sites.remove(&h) {
            true // now active for site
        } else {
            self.disabled_sites.insert(h);
            false // bypassed for site
        }
    }

    pub fn add_http_exception(&mut self, host: &str) {
        self.http_exceptions.insert(host.trim().to_ascii_lowercase());
    }

    pub fn record_blocked(&mut self, url_or_host: &str) {
        let h = extract_host(url_or_host);
        let key = if h.is_empty() { "unknown".to_string() } else { h };
        *self.site_blocked_counts.entry(key).or_insert(0) += 1;
        self.total_blocked += 1;
    }

    pub fn evaluate_navigation(&mut self, url: &str) -> ShieldNavResult {
        if !self.is_active_for_url(url) {
            return ShieldNavResult {
                url: url.to_string(),
                stripped_params: Vec::new(),
                https_decision: HttpsUpgradeDecision::Keep,
            };
        }
        let (mut next_url, stripped) = if self.strip_trackers {
            strip_tracking_params(url)
        } else {
            (url.to_string(), Vec::new())
        };
        if !stripped.is_empty() {
            self.total_trackers_stripped += stripped.len() as u64;
        }
        let lower = next_url.to_ascii_lowercase();
        let host = extract_host(&next_url);
        let https_decision = if lower.starts_with("http://")
            && !is_loopback_host(&host)
            && !self.http_exceptions.contains(&host)
        {
            match self.https_only {
                HttpsOnlyMode::Off => HttpsUpgradeDecision::Keep,
                HttpsOnlyMode::UpgradeWithFallback => {
                    let upgraded = format!("https://{}", &next_url[7..]);
                    next_url = upgraded.clone();
                    HttpsUpgradeDecision::Upgraded { url: upgraded }
                }
                HttpsOnlyMode::Strict => HttpsUpgradeDecision::InterstitialRequired {
                    original_url: next_url.clone(),
                    upgraded_url: format!("https://{}", &next_url[7..]),
                },
            }
        } else {
            HttpsUpgradeDecision::Keep
        };

        ShieldNavResult {
            url: next_url,
            stripped_params: stripped,
            https_decision,
        }
    }

    pub fn badge_text(&self) -> String {
        if !self.enabled {
            "护盾: 关".into()
        } else if self.total_blocked > 0 || self.total_trackers_stripped > 0 {
            format!(
                "护盾: 拦{}·清{}",
                self.total_blocked, self.total_trackers_stripped
            )
        } else {
            "护盾: 开".into()
        }
    }
}

/// Safe WebView2 injection script that reduces high-entropy fingerprinting vectors.
pub fn build_fingerprint_defense_script() -> &'static str {
    "(() => { try { Object.defineProperty(navigator, 'hardwareConcurrency', { get: () => 4, configurable: true }); Object.defineProperty(navigator, 'deviceMemory', { get: () => 4, configurable: true }); } catch (_) {} })();"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tracking_params_preserves_functional_and_fragment() {
        let (clean, removed) = strip_tracking_params(
            "https://example.com/post?id=42&utm_source=x&fbclid=abc&page=2&si=zzz#comments",
        );
        assert_eq!(clean, "https://example.com/post?id=42&page=2#comments");
        assert_eq!(removed, vec!["utm_source", "fbclid", "si"]);

        let (clean2, removed2) = strip_tracking_params("https://example.com/only?utm_medium=mail#top");
        assert_eq!(clean2, "https://example.com/only#top");
        assert_eq!(removed2, vec!["utm_medium"]);
    }

    #[test]
    fn https_only_upgrades_public_and_exempts_loopback_and_exceptions() {
        let mut shield = PrivacyShield::default();
        let r1 = shield.evaluate_navigation("http://example.com/a?utm_campaign=c");
        assert_eq!(r1.url, "https://example.com/a");
        assert!(matches!(r1.https_decision, HttpsUpgradeDecision::Upgraded { .. }));

        let r2 = shield.evaluate_navigation("http://127.0.0.1:8080/health");
        assert_eq!(r2.url, "http://127.0.0.1:8080/health");
        assert_eq!(r2.https_decision, HttpsUpgradeDecision::Keep);

        shield.add_http_exception("legacy.local");
        let r3 = shield.evaluate_navigation("http://legacy.local/app");
        assert_eq!(r3.https_decision, HttpsUpgradeDecision::Keep);

        shield.https_only = HttpsOnlyMode::Strict;
        let r4 = shield.evaluate_navigation("http://unencrypted.example/");
        assert!(matches!(
            r4.https_decision,
            HttpsUpgradeDecision::InterstitialRequired { .. }
        ));
    }
}
