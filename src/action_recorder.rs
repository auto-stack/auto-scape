//! Action Recorder & Parameterized Replay Bundle Exporter (PLAN-029, Tier 2C).
//!
//! Records browser/agent tool actions, lets users parameterize input values into
//! `{{var}}` placeholders, resolves bindings for replay, and exports an APE
//! plugin manifest JSON bundle.
//!
//! Zero external crate dependencies.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordedAction {
    pub seq: usize,
    pub tool: String,
    pub url: String,
    pub params: Value,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterSpec {
    pub name: String,
    pub default_value: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordedFlow {
    pub name: String,
    pub version: String,
    pub parameters: Vec<ParameterSpec>,
    pub actions: Vec<RecordedAction>,
}

pub struct ActionRecorder {
    active_name: Option<String>,
    actions: Vec<RecordedAction>,
    parameters: Vec<ParameterSpec>,
    last_flow: Option<RecordedFlow>,
}

impl Default for ActionRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionRecorder {
    pub fn new() -> Self {
        Self {
            active_name: None,
            actions: Vec::new(),
            parameters: Vec::new(),
            last_flow: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.active_name.is_some()
    }

    pub fn start(&mut self, name: &str) {
        self.active_name = Some(name.trim().to_string());
        self.actions.clear();
        self.parameters.clear();
    }

    pub fn record(&mut self, tool: &str, url: &str, params: &Value) {
        if self.active_name.is_none() {
            return;
        }
        let seq = self.actions.len() + 1;
        self.actions.push(RecordedAction {
            seq,
            tool: tool.to_string(),
            url: url.to_string(),
            params: params.clone(),
            timestamp_ms: now_ms(),
        });
    }

    pub fn parameterize_field(
        &mut self,
        seq: usize,
        param_key: &str,
        param_name: &str,
        default_value: &str,
        description: &str,
    ) -> Result<(), String> {
        let placeholder = format!("{{{{{param_name}}}}}");
        let list = if self.active_name.is_some() {
            &mut self.actions
        } else if let Some(flow) = self.last_flow.as_mut() {
            &mut flow.actions
        } else {
            return Err("no active or completed recording to parameterize".into());
        };
        let action = list
            .iter_mut()
            .find(|a| a.seq == seq)
            .ok_or_else(|| format!("recorded action seq {seq} not found"))?;
        let obj = action
            .params
            .as_object_mut()
            .ok_or_else(|| format!("action seq {seq} params is not an object"))?;
        obj.insert(param_key.to_string(), Value::String(placeholder));

        let spec = ParameterSpec {
            name: param_name.to_string(),
            default_value: default_value.to_string(),
            description: description.to_string(),
        };
        if self.active_name.is_some() {
            if !self.parameters.iter().any(|p| p.name == param_name) {
                self.parameters.push(spec);
            }
        } else if let Some(flow) = self.last_flow.as_mut() {
            if !flow.parameters.iter().any(|p| p.name == param_name) {
                flow.parameters.push(spec);
            }
        }
        Ok(())
    }

    pub fn stop(&mut self) -> Result<RecordedFlow, String> {
        let name = self
            .active_name
            .take()
            .ok_or_else(|| "recorder is not currently active".to_string())?;
        let flow = RecordedFlow {
            name,
            version: "1.0.0".into(),
            parameters: std::mem::take(&mut self.parameters),
            actions: std::mem::take(&mut self.actions),
        };
        self.last_flow = Some(flow.clone());
        Ok(flow)
    }

    pub fn current_flow(&self) -> Option<RecordedFlow> {
        if let Some(name) = &self.active_name {
            Some(RecordedFlow {
                name: name.clone(),
                version: "1.0.0".into(),
                parameters: self.parameters.clone(),
                actions: self.actions.clone(),
            })
        } else {
            self.last_flow.clone()
        }
    }

    pub fn export_ape_plugin_manifest(&self) -> Result<Value, String> {
        let flow = self
            .current_flow()
            .ok_or_else(|| "no recorded flow available to export".to_string())?;
        Ok(flow_to_ape_plugin_manifest(&flow))
    }

    pub fn export_typescript(&self) -> Result<String, String> {
        let flow = self
            .current_flow()
            .ok_or_else(|| "no recorded flow available to export".to_string())?;
        Ok(flow_to_typescript(&flow))
    }

    pub fn export_auto_script(&self) -> Result<String, String> {
        let flow = self
            .current_flow()
            .ok_or_else(|| "no recorded flow available to export".to_string())?;
        Ok(flow_to_auto_script(&flow))
    }
}

fn sanitize_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "param".to_string()
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

fn ts_string_or_param(raw: &str, param_map: &BTreeMap<String, String>) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")) {
        let key = inner.trim();
        if let Some(ident) = param_map.get(key) {
            return format!("params.{ident}");
        }
    }
    if trimmed.contains("{{") && trimmed.contains("}}") {
        let mut tpl = trimmed
            .replace('\\', "\\\\")
            .replace('`', "\\`")
            .replace("${", "\\${");
        for (k, ident) in param_map {
            let needle = format!("{{{{{k}}}}}");
            if tpl.contains(&needle) {
                tpl = tpl.replace(&needle, &format!("${{params.{ident}}}"));
            }
        }
        return format!("`{tpl}`");
    }
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".into())
}

/// Exports a recorded flow as an executable TypeScript script compatible with
/// `devtools_console::strip_typescript_to_js(...)` and WebView2 `Runtime.evaluate`.
pub fn flow_to_typescript(flow: &RecordedFlow) -> String {
    let mut param_map = BTreeMap::new();
    let mut lines = Vec::new();
    lines.push(format!(
        "// AutoScape Recorded Flow: {} v{}",
        flow.name, flow.version
    ));

    if !flow.parameters.is_empty() {
        lines.push("interface FlowParams {".to_string());
        for p in &flow.parameters {
            let ident = sanitize_ident(&p.name);
            param_map.insert(p.name.clone(), ident.clone());
            lines.push(format!("  {ident}: string;"));
        }
        lines.push("}".to_string());
        lines.push("const params: FlowParams = {".to_string());
        for p in &flow.parameters {
            let ident = &param_map[&p.name];
            let def_json = serde_json::to_string(&p.default_value).unwrap_or_else(|_| "\"\"".into());
            lines.push(format!("  {ident}: {def_json},"));
        }
        lines.push("};".to_string());
    }

    lines.push("(async (): Promise<void> => {".to_string());
    for act in &flow.actions {
        let tool = act.tool.as_str();
        let target_url = if !act.url.is_empty() {
            act.url.as_str()
        } else {
            act.params.get("url").and_then(|v| v.as_str()).unwrap_or("")
        };
        lines.push(format!("  // Step {}: {tool}", act.seq));
        match tool {
            "browser_navigate" | "navigate" | "tab_open" => {
                let u = act
                    .params
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or(target_url);
                let expr = ts_string_or_param(u, &param_map);
                lines.push(format!("  location.href = {expr};"));
            }
            "browser_click" | "click" => {
                let sel = act
                    .params
                    .get("selector")
                    .and_then(|v| v.as_str())
                    .unwrap_or("button");
                let expr = ts_string_or_param(sel, &param_map);
                lines.push(format!(
                    "  const el{}: HTMLElement | null = document.querySelector({expr});",
                    act.seq
                ));
                lines.push(format!("  if (el{}) el{}.click();", act.seq, act.seq));
            }
            "browser_type" | "type" | "type_text" | "fill" => {
                let sel = act
                    .params
                    .get("selector")
                    .and_then(|v| v.as_str())
                    .unwrap_or("input, textarea");
                let txt = act
                    .params
                    .get("text")
                    .or_else(|| act.params.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let sel_expr = ts_string_or_param(sel, &param_map);
                let txt_expr = ts_string_or_param(txt, &param_map);
                lines.push(format!(
                    "  const input{}: HTMLInputElement | null = document.querySelector({sel_expr});",
                    act.seq
                ));
                lines.push(format!(
                    "  if (input{}) {{ input{}.value = {txt_expr}; input{}.dispatchEvent(new Event('input', {{ bubbles: true }})); }}",
                    act.seq, act.seq, act.seq
                ));
            }
            "browser_eval" | "eval" => {
                let expr = act
                    .params
                    .get("expression")
                    .or_else(|| act.params.get("code"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("undefined");
                lines.push(format!("  {expr};"));
            }
            "browser_scroll" | "scroll" => {
                let y = act.params.get("y").and_then(|v| v.as_i64()).unwrap_or(400);
                lines.push(format!("  window.scrollBy(0, {y});"));
            }
            "clip_save_page" => {
                lines.push("  console.log('[AutoScape] clip_save_page:', location.href);".to_string());
            }
            _ => {
                let pjson = serde_json::to_string(&act.params).unwrap_or_else(|_| "{}".into());
                lines.push(format!("  console.log('[AutoScape] {tool}', {pjson});"));
            }
        }
    }
    lines.push("})();".to_string());
    lines.join("\n")
}

/// Exports a recorded flow as an Auto script compatible with
/// `devtools_console::eval_auto_script(...)` and `ace_av::language_source_worker::serve`.
pub fn flow_to_auto_script(flow: &RecordedFlow) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "// AutoScape Recorded Flow: {} v{}",
        flow.name, flow.version
    ));
    lines.push("fn main() int {".to_string());
    for p in &flow.parameters {
        let ident = sanitize_ident(&p.name);
        let def_json = serde_json::to_string(&p.default_value).unwrap_or_else(|_| "\"\"".into());
        lines.push(format!("  let p_{ident} = {def_json}"));
    }
    for act in &flow.actions {
        lines.push(format!(
            "  // step {}: {} ({})",
            act.seq, act.tool, act.url
        ));
    }
    lines.push(format!("  return {}", flow.actions.len()));
    lines.push("}".to_string());
    lines.join("\n")
}

pub fn flow_to_ape_plugin_manifest(flow: &RecordedFlow) -> Value {
    let slug: String = flow
        .name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let plugin_id = format!("auto.recorded.{}", slug.trim_matches('-'));
    json!({
        "manifest_version": 1,
        "id": plugin_id,
        "name": flow.name,
        "version": flow.version,
        "kind": "recorded_automation",
        "permissions": ["browser.ai.snapshot", "browser.adp"],
        "contributes": {
            "ui.editor_tab": [{
                "id": format!("{plugin_id}.runner"),
                "title": format!("Run: {}", flow.name),
            }]
        },
        "parameters": flow.parameters,
        "steps": flow.actions,
    })
}

pub fn resolve_flow_actions(
    flow: &RecordedFlow,
    bindings: &BTreeMap<String, String>,
) -> Result<Vec<RecordedAction>, String> {
    let mut effective = BTreeMap::new();
    for p in &flow.parameters {
        effective.insert(
            p.name.clone(),
            bindings
                .get(&p.name)
                .cloned()
                .unwrap_or_else(|| p.default_value.clone()),
        );
    }
    for (k, v) in bindings {
        effective.insert(k.clone(), v.clone());
    }

    let resolved = flow
        .actions
        .iter()
        .map(|act| {
            let mut copy = act.clone();
            copy.params = substitute_value(&act.params, &effective);
            copy
        })
        .collect();
    Ok(resolved)
}

fn substitute_value(val: &Value, bindings: &BTreeMap<String, String>) -> Value {
    match val {
        Value::String(s) => {
            let mut out = s.clone();
            for (k, v) in bindings {
                let needle = format!("{{{{{k}}}}}");
                if out.contains(&needle) {
                    out = out.replace(&needle, v);
                }
            }
            Value::String(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(|i| substitute_value(i, bindings)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), substitute_value(v, bindings)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_parameterize_export_and_replay() {
        let mut rec = ActionRecorder::new();
        rec.start("Counter Flow");
        rec.record("tab_open", "app://auto.demo.counter/", &json!({"url": "app://auto.demo.counter/"}));
        rec.record("type_text", "app://auto.demo.counter/", &json!({"text": "hello"}));
        rec.parameterize_field(2, "text", "greeting", "hi", "Message to type").unwrap();
        let flow = rec.stop().unwrap();
        assert_eq!(flow.actions.len(), 2);
        let manifest = flow_to_ape_plugin_manifest(&flow);
        assert_eq!(manifest["id"], "auto.recorded.counter-flow");
        assert_eq!(manifest["steps"][1]["params"]["text"], "{{greeting}}");

        let mut bindings = BTreeMap::new();
        bindings.insert("greeting".into(), "AutoScape!".into());
        let replay = resolve_flow_actions(&flow, &bindings).unwrap();
        assert_eq!(replay[1].params["text"], "AutoScape!");
    }

    #[test]
    fn export_typescript_and_auto_roundtrip() {
        let mut rec = ActionRecorder::new();
        rec.start("Search Flow");
        rec.record(
            "browser_navigate",
            "https://example.com/",
            &json!({"url": "https://example.com/search"}),
        );
        rec.record(
            "browser_type",
            "https://example.com/search",
            &json!({"selector": "#q", "text": "rust"}),
        );
        rec.record(
            "browser_click",
            "https://example.com/search",
            &json!({"selector": "button[type=submit]"}),
        );
        rec.parameterize_field(2, "text", "query", "autoscape", "Search term")
            .unwrap();
        let ts = rec.export_typescript().unwrap();
        assert!(ts.contains("interface FlowParams"));
        assert!(ts.contains("query: \"autoscape\""));
        assert!(ts.contains("params.query"));
        let js = crate::devtools_console::strip_typescript_to_js(&ts).unwrap();
        assert!(!js.contains("interface FlowParams"));
        assert!(!js.contains(": HTMLElement"));
        assert!(js.contains("params.query"));

        let auto_src = rec.export_auto_script().unwrap();
        assert!(auto_src.contains("let p_query = \"autoscape\""));
        let ctx = crate::devtools_console::AutoPageEvalContext::default();
        let outcome = crate::devtools_console::eval_auto_script(&auto_src, &ctx);
        assert!(outcome.ok, "auto script failed: {}", outcome.output);
        assert_eq!(outcome.output, "3");
    }
}
