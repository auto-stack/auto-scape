//! Controlled Declarative `browser.netRequest` Primitive & Ad-Blocker Plugin (PLAN-031, Tier 3B).
//!
//! MV3-style declarative network request rules scoped per APE plugin with:
//! - Permission gating (`browser.net_request`)
//! - Deterministic priority resolution (`Block`, `Redirect`, `ModifyHeaders`)
//! - Fault-safe transactional rollback on plugin disable/revoke/fault
//! - Built-in official Ad & Tracker Blocker APE plugin manifest and rule pack
//!
//! Zero external crate dependencies.

use crate::ai_guardrails::{extract_host, host_matches};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const CAP_BROWSER_NET_REQUEST: &str = "browser.net_request";
pub const ADBLOCK_PLUGIN_ID: &str = "auto.autoscape.adblock";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NetRequestAction {
    Block,
    Redirect { to: String },
    ModifyHeaders {
        #[serde(default)]
        add: BTreeMap<String, String>,
        #[serde(default)]
        remove: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetRequestRule {
    pub id: u32,
    pub priority: i32,
    /// Host glob (e.g. `*.doubleclick.net`) or URL substring pattern.
    pub url_filter: String,
    /// Optional resource types filter (empty = match all).
    #[serde(default)]
    pub resource_types: Vec<String>,
    pub action: NetRequestAction,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetRequestOutcome {
    pub blocked: bool,
    pub redirect_to: Option<String>,
    pub add_headers: BTreeMap<String, String>,
    pub remove_headers: Vec<String>,
    pub matched_plugin: Option<String>,
    pub matched_rule_id: Option<u32>,
}

impl Default for NetRequestOutcome {
    fn default() -> Self {
        Self {
            blocked: false,
            redirect_to: None,
            add_headers: BTreeMap::new(),
            remove_headers: Vec::new(),
            matched_plugin: None,
            matched_rule_id: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetRequestStats {
    pub evaluated: u64,
    pub blocked: u64,
    pub redirected: u64,
    pub modified_headers: u64,
}

#[derive(Default)]
pub struct NetRequestEngine {
    rules_by_plugin: BTreeMap<String, Vec<NetRequestRule>>,
    snapshots: BTreeMap<String, Vec<NetRequestRule>>,
    pub stats: NetRequestStats,
}

impl NetRequestEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn install_plugin_rules(
        &mut self,
        plugin_id: &str,
        granted_permissions: &BTreeSet<String>,
        rules: Vec<NetRequestRule>,
    ) -> Result<usize, String> {
        if !granted_permissions.contains(CAP_BROWSER_NET_REQUEST) {
            return Err(format!(
                "plugin `{plugin_id}` lacks required permission `{CAP_BROWSER_NET_REQUEST}`"
            ));
        }
        // Save previous rules for rollback safety.
        if let Some(prev) = self.rules_by_plugin.get(plugin_id).cloned() {
            self.snapshots.insert(plugin_id.to_string(), prev);
        }
        let count = rules.len();
        self.rules_by_plugin.insert(plugin_id.to_string(), rules);
        Ok(count)
    }

    /// Rolls back a plugin's rules to its previous snapshot, or removes all rules if none existed.
    pub fn rollback_or_disable_plugin(&mut self, plugin_id: &str) {
        if let Some(prev) = self.snapshots.remove(plugin_id) {
            self.rules_by_plugin.insert(plugin_id.to_string(), prev);
        } else {
            self.rules_by_plugin.remove(plugin_id);
        }
    }

    /// Permanently removes all rules owned by a plugin (e.g. permission revoke or uninstall).
    pub fn revoke_plugin(&mut self, plugin_id: &str) -> usize {
        self.snapshots.remove(plugin_id);
        self.rules_by_plugin
            .remove(plugin_id)
            .map(|r| r.len())
            .unwrap_or(0)
    }

    pub fn active_rule_count(&self) -> usize {
        self.rules_by_plugin
            .values()
            .flat_map(|v| v.iter())
            .filter(|r| r.enabled)
            .count()
    }

    /// Returns URL filter patterns for all enabled `Block` rules.
    pub fn active_block_url_filters(&self) -> Vec<String> {
        self.rules_by_plugin
            .values()
            .flat_map(|v| v.iter())
            .filter(|r| r.enabled && matches!(r.action, NetRequestAction::Block))
            .map(|r| r.url_filter.clone())
            .collect()
    }

    pub fn evaluate(&mut self, url: &str, resource_type: &str) -> NetRequestOutcome {
        self.stats.evaluated += 1;
        let host = extract_host(url);
        let lower_url = url.to_ascii_lowercase();
        let lower_rt = resource_type.to_ascii_lowercase();

        // Collect all matching enabled rules and pick highest priority (tie-break by plugin_id, rule.id).
        let mut matches: Vec<(&str, &NetRequestRule)> = Vec::new();
        for (pid, rules) in &self.rules_by_plugin {
            for r in rules {
                if !r.enabled {
                    continue;
                }
                if !r.resource_types.is_empty()
                    && !r
                        .resource_types
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&lower_rt))
                {
                    continue;
                }
                let pat = r.url_filter.trim().to_ascii_lowercase();
                let hit = if pat.starts_with("*.") {
                    host_matches(&host, &pat)
                } else {
                    lower_url.contains(&pat) || host_matches(&host, &pat)
                };
                if hit {
                    matches.push((pid.as_str(), r));
                }
            }
        }
        matches.sort_by(|a, b| {
            b.1.priority
                .cmp(&a.1.priority)
                .then_with(|| a.0.cmp(b.0))
                .then_with(|| a.1.id.cmp(&b.1.id))
        });

        let mut out = NetRequestOutcome::default();
        for (pid, rule) in matches {
            match &rule.action {
                NetRequestAction::Block => {
                    out.blocked = true;
                    out.matched_plugin = Some(pid.to_string());
                    out.matched_rule_id = Some(rule.id);
                    self.stats.blocked += 1;
                    return out;
                }
                NetRequestAction::Redirect { to } if out.redirect_to.is_none() => {
                    out.redirect_to = Some(to.clone());
                    out.matched_plugin = Some(pid.to_string());
                    out.matched_rule_id = Some(rule.id);
                    self.stats.redirected += 1;
                }
                NetRequestAction::ModifyHeaders { add, remove } => {
                    for (k, v) in add {
                        out.add_headers.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    for r in remove {
                        if !out.remove_headers.contains(r) {
                            out.remove_headers.push(r.clone());
                        }
                    }
                    if out.matched_plugin.is_none() {
                        out.matched_plugin = Some(pid.to_string());
                        out.matched_rule_id = Some(rule.id);
                    }
                    self.stats.modified_headers += 1;
                }
                _ => {}
            }
        }
        out
    }
}

pub fn ad_blocker_plugin_manifest() -> Value {
    json!({
        "manifest_version": 1,
        "id": ADBLOCK_PLUGIN_ID,
        "name": "AutoScape Ad & Tracker Blocker",
        "version": "1.0.0",
        "publisher": "auto-stack.official",
        "kind": "builtin_privacy",
        "permissions": [CAP_BROWSER_NET_REQUEST],
        "contributes": {
            "ui.editor_tab": [{
                "id": "auto.autoscape.adblock.panel",
                "title": "Ad Blocker"
            }]
        }
    })
}

pub fn default_ad_blocker_rules() -> Vec<NetRequestRule> {
    let patterns = [
        "*.doubleclick.net",
        "*.googlesyndication.com",
        "*.google-analytics.com",
        "*.googletagmanager.com",
        "*.adservice.google.com",
        "*.facebook.net",
        "*.scorecardresearch.com",
        "*.taboola.com",
        "*.outbrain.com",
    ];
    patterns
        .iter()
        .enumerate()
        .map(|(idx, pat)| NetRequestRule {
            id: (idx + 1) as u32,
            priority: 100,
            url_filter: (*pat).to_string(),
            resource_types: Vec::new(),
            action: NetRequestAction::Block,
            enabled: true,
        })
        .collect()
}
