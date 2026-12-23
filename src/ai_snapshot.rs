//! LLM-friendly semantic snapshots, Ref IDs, incremental diffs, Set-of-Marks (SoM),
//! actionability checks, smart wait, JS dialog policy, and trace recording (PLAN-028).

use crate::browser_shell::{AutoscapeHost, ShellAppKind};
use auto_ape::UiNode;
use auto_host_runtime::state_file::atomic_write;
use auto_ui_runtime::ui::ace_node_desktop::current_session;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Semantic Snapshot & Ref IDs
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RefTarget {
    AppButton { click_index: usize },
    CatalogApp { canonical: String },
    ApeAction { ape_tab_id: String, action: String },
    WebSelector { selector: String },
    DocBlock { block_index: usize },
    TextOnly,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SemanticNode {
    pub ref_id: String,
    pub role: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub interactive: bool,
    pub visible: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f64; 4]>,
    pub target: RefTarget,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SemanticSnapshot {
    pub snapshot_id: u64,
    pub kernel: String,
    pub tab_id: usize,
    pub url: String,
    pub title: String,
    pub nodes: Vec<SemanticNode>,
    pub compact_text: String,
    pub estimated_tokens: usize,
}

impl SemanticSnapshot {
    pub fn find_ref(&self, ref_id: &str) -> Option<&SemanticNode> {
        self.nodes.iter().find(|n| n.ref_id == ref_id)
    }
}

pub fn format_compact_text(url: &str, title: &str, kernel: &str, nodes: &[SemanticNode]) -> String {
    let mut out = format!("# [{kernel}] {title} ({url})\n");
    for n in nodes {
        let mut flags = String::new();
        if !n.enabled {
            flags.push_str(" disabled");
        }
        if !n.visible {
            flags.push_str(" hidden");
        }
        let val_s = match n.value.as_deref().filter(|v| !v.is_empty()) {
            Some(v) => format!(" value={v:?}"),
            None => String::new(),
        };
        if n.name.is_empty() {
            out.push_str(&format!("{} [{}{}{}]\n", n.ref_id, n.role, val_s, flags));
        } else {
            out.push_str(&format!(
                "{} [{} {:?}{}{}]\n",
                n.ref_id, n.role, n.name, val_s, flags
            ));
        }
    }
    out
}

fn push_node(
    nodes: &mut Vec<SemanticNode>,
    next_ref: &mut usize,
    role: impl Into<String>,
    name: impl Into<String>,
    value: Option<String>,
    interactive: bool,
    visible: bool,
    enabled: bool,
    bounds: Option<[f64; 4]>,
    target: RefTarget,
) {
    let ref_id = format!("@e{}", *next_ref);
    *next_ref += 1;
    nodes.push(SemanticNode {
        ref_id,
        role: role.into(),
        name: name.into(),
        value,
        interactive,
        visible,
        enabled,
        bounds,
        target,
    });
}

fn walk_ape_ui_node(
    node: &UiNode,
    ape_tab_id: &str,
    nodes: &mut Vec<SemanticNode>,
    next_ref: &mut usize,
) {
    match node {
        UiNode::Column { children } | UiNode::Row { children } => {
            for child in children {
                walk_ape_ui_node(child, ape_tab_id, nodes, next_ref);
            }
        }
        UiNode::Text { value } => {
            push_node(
                nodes,
                next_ref,
                "text",
                value.clone(),
                None,
                false,
                true,
                true,
                None,
                RefTarget::TextOnly,
            );
        }
        UiNode::Badge { label } => {
            push_node(
                nodes,
                next_ref,
                "status",
                label.clone(),
                None,
                false,
                true,
                true,
                None,
                RefTarget::TextOnly,
            );
        }
        UiNode::Button { label, action } => {
            push_node(
                nodes,
                next_ref,
                "button",
                label.clone(),
                None,
                true,
                true,
                true,
                None,
                RefTarget::ApeAction {
                    ape_tab_id: ape_tab_id.to_string(),
                    action: action.clone(),
                },
            );
        }
        UiNode::Input {
            id,
            value,
            placeholder,
        } => {
            push_node(
                nodes,
                next_ref,
                "textbox",
                placeholder.clone().unwrap_or_default(),
                Some(value.clone()),
                true,
                true,
                true,
                None,
                RefTarget::ApeAction {
                    ape_tab_id: ape_tab_id.to_string(),
                    action: id.clone(),
                },
            );
        }
        _ => {}
    }
}

pub fn capture_host_snapshot(host: &AutoscapeHost, snapshot_id: u64) -> SemanticSnapshot {
    let tab = host.active_tab();
    let tab_id = tab.id;
    let url = tab.committed_address().unwrap_or("about:blank").to_string();
    let title = tab.title().to_string();
    let mut nodes = Vec::new();
    let mut next_ref = 1usize;

    let kernel = match tab.committed.as_ref().map(|p| &p.target.kind) {
        Some(ShellAppKind::Node { .. }) => {
            if let Some((texts, states, buttons)) = current_session(|s| {
                (s.texts.clone(), s.states.clone(), s.buttons.clone())
            }) {
                for row in texts {
                    for t in row {
                        if !t.trim().is_empty() {
                            push_node(
                                &mut nodes,
                                &mut next_ref,
                                "text",
                                t,
                                None,
                                false,
                                true,
                                true,
                                None,
                                RefTarget::TextOnly,
                            );
                        }
                    }
                }
                for row in states {
                    for (k, v) in row {
                        push_node(
                            &mut nodes,
                            &mut next_ref,
                            "state",
                            k,
                            Some(v.to_string()),
                            false,
                            true,
                            true,
                            None,
                            RefTarget::TextOnly,
                        );
                    }
                }
                for (click_index, (label, _msg)) in buttons.into_iter().enumerate() {
                    push_node(
                        &mut nodes,
                        &mut next_ref,
                        "button",
                        label,
                        None,
                        true,
                        true,
                        true,
                        None,
                        RefTarget::AppButton { click_index },
                    );
                }
            }
            "native_app"
        }
        Some(ShellAppKind::Gallery) => {
            for entry in host.filtered_catalog() {
                push_node(
                    &mut nodes,
                    &mut next_ref,
                    "link",
                    format!("{} ({})", entry.title, entry.identity),
                    Some(entry.canonical()),
                    true,
                    true,
                    true,
                    None,
                    RefTarget::CatalogApp {
                        canonical: entry.canonical(),
                    },
                );
            }
            "gallery"
        }
        Some(ShellAppKind::WebDoc) => {
            let body = tab
                .committed
                .as_ref()
                .and_then(|p| p.web.as_ref())
                .map(|w| w.body.as_str())
                .unwrap_or("");
            for (block_index, block) in body
                .split("\n\n")
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .enumerate()
            {
                let (role, text) = if let Some(h) = block.strip_prefix('#') {
                    ("heading", h.trim_start_matches('#').trim())
                } else if block.starts_with("- ") {
                    ("listitem", block.trim_start_matches("- ").trim())
                } else if block.starts_with("> ") {
                    ("blockquote", block.trim_start_matches("> ").trim())
                } else {
                    ("paragraph", block)
                };
                push_node(
                    &mut nodes,
                    &mut next_ref,
                    role,
                    text.chars().take(160).collect::<String>(),
                    None,
                    false,
                    true,
                    true,
                    None,
                    RefTarget::DocBlock { block_index },
                );
            }
            "autodown"
        }
        Some(ShellAppKind::ApeToolTab { ape_tab_id, .. }) => {
            if let Some(snap) = host.ape_host().tab_snapshot(ape_tab_id) {
                if let Some(root) = snap.view.as_ref() {
                    walk_ape_ui_node(root, ape_tab_id, &mut nodes, &mut next_ref);
                }
            }
            "ape_tool"
        }
        Some(ShellAppKind::WebView) => {
            push_node(
                &mut nodes,
                &mut next_ref,
                "document",
                tab.webview_title.as_deref().unwrap_or(&title).to_string(),
                Some(tab.webview_url.as_deref().unwrap_or(&url).to_string()),
                false,
                true,
                true,
                Some([
                    0.0,
                    0.0,
                    host.viewport().width as f64,
                    host.viewport().height as f64,
                ]),
                RefTarget::WebSelector {
                    selector: "body".to_string(),
                },
            );
            "webview2"
        }
        Some(ShellAppKind::History) => "history",
        Some(ShellAppKind::Settings) => "settings",
        Some(ShellAppKind::Start) => "start",
        Some(ShellAppKind::Blank) | None => "blank",
    };

    let compact_text = format_compact_text(&url, &title, kernel, &nodes);
    let estimated_tokens = (compact_text.len() / 4).max(1);
    SemanticSnapshot {
        snapshot_id,
        kernel: kernel.to_string(),
        tab_id,
        url,
        title,
        nodes,
        compact_text,
        estimated_tokens,
    }
}

/// Parses Chrome CDP `Accessibility.getFullAXTree` JSON into a compact AutoScape snapshot.
pub fn parse_cdp_ax_tree_to_snapshot(
    snapshot_id: u64,
    tab_id: usize,
    url: &str,
    title: &str,
    ax_json: &serde_json::Value,
) -> SemanticSnapshot {
    let mut nodes = Vec::new();
    let mut next_ref = 1usize;

    if let Some(arr) = ax_json.get("nodes").and_then(|v| v.as_array()) {
        for raw in arr {
            if raw.get("ignored").and_then(|v| v.as_bool()).unwrap_or(false) {
                continue;
            }
            let role = raw
                .get("role")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if role.is_empty() || matches!(role, "none" | "InlineTextBox" | "LineBreak") {
                continue;
            }
            let name = raw
                .get("name")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let value = raw
                .get("value")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if matches!(role, "generic" | "StaticText") && name.is_empty() && value.is_none() {
                continue;
            }
            let interactive = matches!(
                role,
                "button"
                    | "link"
                    | "textbox"
                    | "searchbox"
                    | "checkbox"
                    | "radio"
                    | "combobox"
                    | "listbox"
                    | "option"
                    | "menuitem"
                    | "tab"
                    | "switch"
            );
            let mut enabled = true;
            let mut visible = true;
            if let Some(props) = raw.get("properties").and_then(|v| v.as_array()) {
                for p in props {
                    let pname = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let pval = p.get("value").and_then(|v| v.get("value"));
                    if pname == "disabled" && pval.and_then(|v| v.as_bool()) == Some(true) {
                        enabled = false;
                    }
                    if pname == "hidden" && pval.and_then(|v| v.as_bool()) == Some(true) {
                        visible = false;
                    }
                }
            }
            let backend_id = raw.get("backendDOMNodeId").and_then(|v| v.as_u64());
            let target = match (interactive, backend_id) {
                (true, Some(bid)) => RefTarget::WebSelector {
                    selector: format!("[data-backend-node-id='{bid}']"),
                },
                (true, None) => RefTarget::WebSelector {
                    selector: format!("[aria-label=\"{}\"]", name.replace('"', "")),
                },
                (false, _) => RefTarget::TextOnly,
            };
            push_node(
                &mut nodes,
                &mut next_ref,
                role,
                name,
                value,
                interactive,
                visible,
                enabled,
                None,
                target,
            );
        }
    }

    let compact_text = format_compact_text(url, title, "webview2_ax", &nodes);
    let estimated_tokens = (compact_text.len() / 4).max(1);
    SemanticSnapshot {
        snapshot_id,
        kernel: "webview2_ax".to_string(),
        tab_id,
        url: url.to_string(),
        title: title.to_string(),
        nodes,
        compact_text,
        estimated_tokens,
    }
}

// ---------------------------------------------------------------------------
// Incremental Diff
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangedNode {
    pub ref_id: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SemanticSnapshotDiff {
    pub from_snapshot_id: u64,
    pub to_snapshot_id: u64,
    pub added: Vec<SemanticNode>,
    pub removed_refs: Vec<String>,
    pub changed: Vec<ChangedNode>,
    pub compact_diff: String,
}

fn node_sig(n: &SemanticNode) -> String {
    format!(
        "[{} {:?} value={:?} enabled={} visible={}]",
        n.role, n.name, n.value, n.enabled, n.visible
    )
}

pub fn diff_snapshots(prev: &SemanticSnapshot, curr: &SemanticSnapshot) -> SemanticSnapshotDiff {
    let prev_map: BTreeMap<&str, &SemanticNode> =
        prev.nodes.iter().map(|n| (n.ref_id.as_str(), n)).collect();
    let curr_map: BTreeMap<&str, &SemanticNode> =
        curr.nodes.iter().map(|n| (n.ref_id.as_str(), n)).collect();

    let mut added = Vec::new();
    let mut changed = Vec::new();
    let mut removed_refs = Vec::new();
    let mut lines = Vec::new();

    for n in &curr.nodes {
        match prev_map.get(n.ref_id.as_str()) {
            None => {
                lines.push(format!("+ {} {}", n.ref_id, node_sig(n)));
                added.push(n.clone());
            }
            Some(old) => {
                let s_old = node_sig(old);
                let s_new = node_sig(n);
                if s_old != s_new {
                    lines.push(format!("~ {} {} -> {}", n.ref_id, s_old, s_new));
                    changed.push(ChangedNode {
                        ref_id: n.ref_id.clone(),
                        before: s_old,
                        after: s_new,
                    });
                }
            }
        }
    }
    for old in &prev.nodes {
        if !curr_map.contains_key(old.ref_id.as_str()) {
            lines.push(format!("- {} {}", old.ref_id, node_sig(old)));
            removed_refs.push(old.ref_id.clone());
        }
    }

    let compact_diff = if lines.is_empty() {
        "(no changes)".to_string()
    } else {
        lines.join("\n")
    };

    SemanticSnapshotDiff {
        from_snapshot_id: prev.snapshot_id,
        to_snapshot_id: curr.snapshot_id,
        added,
        removed_refs,
        changed,
        compact_diff,
    }
}

// ---------------------------------------------------------------------------
// Set-of-Marks (SoM)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SomMark {
    pub ref_id: String,
    pub role: String,
    pub name: String,
    pub bounds: [f64; 4],
}

pub fn extract_som_marks_from_snapshot(snap: &SemanticSnapshot) -> Vec<SomMark> {
    let mut marks = Vec::new();
    for (idx, node) in snap.nodes.iter().filter(|n| n.interactive && n.visible).enumerate() {
        let bounds = node
            .bounds
            .unwrap_or([16.0, (idx as f64) * 36.0 + 16.0, 120.0, 28.0]);
        marks.push(SomMark {
            ref_id: node.ref_id.clone(),
            role: node.role.clone(),
            name: node.name.clone(),
            bounds,
        });
    }
    marks
}

pub fn build_som_overlay_script(enable: bool) -> String {
    if !enable {
        return "(() => { const el = document.getElementById('__autoscape_som_overlay'); if (el) el.remove(); return { marks: [] }; })()".to_string();
    }
    "(() => { \
        const old = document.getElementById('__autoscape_som_overlay'); if (old) old.remove(); \
        const host = document.createElement('div'); \
        host.id = '__autoscape_som_overlay'; \
        host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;'; \
        document.documentElement.appendChild(host); \
        const els = Array.from(document.querySelectorAll('a,button,input,select,textarea,[role=button],[role=link]')); \
        const marks = []; let idx = 1; \
        for (const el of els) { \
            const r = el.getBoundingClientRect(); \
            if (r.width <= 0 || r.height <= 0) continue; \
            const ref_id = '@e' + (idx++); \
            const box = document.createElement('div'); \
            box.style.cssText = `position:fixed;left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px;border:2px solid #e11d48;box-sizing:border-box;`; \
            const tag = document.createElement('span'); \
            tag.textContent = ref_id; \
            tag.style.cssText = 'position:absolute;left:0;top:-16px;background:#e11d48;color:#fff;font:bold 11px monospace;padding:0 3px;'; \
            box.appendChild(tag); host.appendChild(box); \
            marks.push({ ref_id, role: el.tagName.toLowerCase(), name: (el.innerText || el.getAttribute('aria-label') || '').trim().slice(0, 60), bounds: [r.left, r.top, r.width, r.height] }); \
        } \
        return { marks }; \
    })()"
    .to_string()
}

// ---------------------------------------------------------------------------
// Actionability Check
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionabilityCheck {
    pub actionable: bool,
    pub reasons: Vec<String>,
}

pub fn check_actionability(node: &SemanticNode) -> ActionabilityCheck {
    let mut reasons = Vec::new();
    if !node.interactive {
        reasons.push(format!("node {} (role `{}`) is not interactive", node.ref_id, node.role));
    }
    if !node.visible {
        reasons.push(format!("node {} is hidden", node.ref_id));
    }
    if !node.enabled {
        reasons.push(format!("node {} is disabled", node.ref_id));
    }
    if let Some([_, _, w, h]) = node.bounds {
        if w <= 0.0 || h <= 0.0 {
            reasons.push(format!("node {} has empty bounds ({w}x{h})", node.ref_id));
        }
    }
    ActionabilityCheck {
        actionable: reasons.is_empty(),
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Smart Wait
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitCondition {
    RefExists(String),
    TextContains(String),
    UrlContains(String),
    KernelIs(String),
    NetworkIdle,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaitOutcome {
    pub matched: bool,
    pub elapsed_ms: u64,
    pub polls: usize,
    pub snapshot: SemanticSnapshot,
}

pub fn wait_for_condition(
    host: &mut AutoscapeHost,
    cond: &WaitCondition,
    timeout_ms: u64,
    next_snap_id: &mut u64,
) -> WaitOutcome {
    let bounded = timeout_ms.clamp(10, 30_000);
    let started = Instant::now();
    let deadline = started + Duration::from_millis(bounded);
    let mut polls = 0usize;

    loop {
        polls += 1;
        host.poll_ape_updates();
        let _ = host.step();
        let snap_id = *next_snap_id;
        *next_snap_id += 1;
        let snap = capture_host_snapshot(host, snap_id);
        let matched = match cond {
            WaitCondition::RefExists(r) => snap.find_ref(r).is_some(),
            WaitCondition::TextContains(needle) => {
                snap.compact_text.to_lowercase().contains(&needle.to_lowercase())
            }
            WaitCondition::UrlContains(part) => {
                snap.url.to_lowercase().contains(&part.to_lowercase())
            }
            WaitCondition::KernelIs(k) => snap.kernel.eq_ignore_ascii_case(k),
            WaitCondition::NetworkIdle => host.web_in_flight() == 0,
        };
        if matched || Instant::now() >= deadline {
            return WaitOutcome {
                matched,
                elapsed_ms: started.elapsed().as_millis() as u64,
                polls,
                snapshot: snap,
            };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------------------
// Dialog Policy & Trace Recorder
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "text", rename_all = "snake_case")]
pub enum DialogPolicy {
    #[default]
    AutoDismiss,
    AutoAccept,
    AcceptWithText(String),
    Queue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogRecord {
    pub kind: String,
    pub message: String,
    pub handled_as: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceStep {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub context_id: String,
    pub tool: String,
    pub args: serde_json::Value,
    pub ok: bool,
    pub elapsed_ms: u64,
    pub before_url: String,
    pub after_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_diff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TraceRecorder {
    next_seq: u64,
    steps: Vec<TraceStep>,
}

impl TraceRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        context_id: &str,
        tool: &str,
        args: serde_json::Value,
        ok: bool,
        elapsed_ms: u64,
        before_url: String,
        after_url: String,
        snapshot_diff: Option<String>,
        error: Option<String>,
    ) -> u64 {
        self.next_seq += 1;
        let seq = self.next_seq;
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if self.steps.len() >= 1024 {
            self.steps.remove(0);
        }
        self.steps.push(TraceStep {
            seq,
            timestamp_ms,
            context_id: context_id.to_string(),
            tool: tool.to_string(),
            args,
            ok,
            elapsed_ms,
            before_url,
            after_url,
            snapshot_diff,
            error,
        });
        seq
    }

    pub fn steps(&self) -> &[TraceStep] {
        &self.steps
    }

    pub fn export_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "autoscape.trace/1",
            "steps_count": self.steps.len(),
            "steps": self.steps,
        })
    }

    pub fn export_to_file(&self, path: &Path) -> std::io::Result<usize> {
        let bytes = serde_json::to_vec_pretty(&self.export_json())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        atomic_write(path, &bytes)?;
        Ok(bytes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cdp_ax_tree_compression_and_actionability() {
        let ax = json!({
            "nodes": [
                {"ignored": true, "role": {"value": "button"}, "name": {"value": "Ghost"}},
                {"ignored": false, "role": {"value": "generic"}, "name": {"value": ""}},
                {"ignored": false, "role": {"value": "button"}, "name": {"value": "Submit"}, "backendDOMNodeId": 10, "properties": []},
                {"ignored": false, "role": {"value": "button"}, "name": {"value": "Disabled"}, "backendDOMNodeId": 11, "properties": [{"name": "disabled", "value": {"value": true}}]},
                {"ignored": false, "role": {"value": "textbox"}, "name": {"value": "Email"}, "value": {"value": "a@b.c"}, "backendDOMNodeId": 12, "properties": []},
                {"ignored": false, "role": {"value": "heading"}, "name": {"value": "Welcome"}}
            ]
        });
        let snap = parse_cdp_ax_tree_to_snapshot(1, 1, "https://example.org", "Login", &ax);
        assert_eq!(snap.nodes.len(), 4);
        assert!(snap.compact_text.contains("@e1 [button \"Submit\"]"));
        assert!(!snap.compact_text.contains("Ghost"));

        assert!(check_actionability(&snap.nodes[0]).actionable);
        assert!(!check_actionability(&snap.nodes[1]).actionable); // disabled
        assert!(!check_actionability(&snap.nodes[3]).actionable); // heading non-interactive
    }

    #[test]
    fn diff_som_and_trace_export() {
        let ax1 = json!({"nodes": [{"role":{"value":"button"},"name":{"value":"Count 0"},"backendDOMNodeId":1}]});
        let ax2 = json!({"nodes": [
            {"role":{"value":"button"},"name":{"value":"Count 1"},"backendDOMNodeId":1},
            {"role":{"value":"link"},"name":{"value":"Done"},"backendDOMNodeId":2}
        ]});
        let s1 = parse_cdp_ax_tree_to_snapshot(1, 1, "https://a", "A", &ax1);
        let s2 = parse_cdp_ax_tree_to_snapshot(2, 1, "https://a", "A", &ax2);
        let d = diff_snapshots(&s1, &s2);
        assert_eq!(d.changed.len(), 1);
        assert_eq!(d.added.len(), 1);
        assert!(d.compact_diff.contains("Count 1"));

        let marks = extract_som_marks_from_snapshot(&s2);
        assert_eq!(marks.len(), 2);
        assert!(build_som_overlay_script(true).contains("__autoscape_som_overlay"));
        assert!(build_som_overlay_script(false).contains("remove()"));

        let dir = tempfile::tempdir().unwrap();
        let mut tr = TraceRecorder::new();
        tr.record(
            "default",
            "click",
            json!({"ref_id": "@e1"}),
            true,
            12,
            "https://a".into(),
            "https://a".into(),
            Some(d.compact_diff),
            None,
        );
        let out = dir.path().join("trace.json");
        let n = tr.export_to_file(&out).unwrap();
        assert!(n > 20);
        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
        assert_eq!(parsed["steps_count"], 1);
    }
}
