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
}
