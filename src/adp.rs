//! Auto DevTools Protocol (`adp/v1`) & Dual-Kernel DevTools Router (PLAN-023).
//!
//! Covers all 6 Chrome-DevTools-equivalent Auto diagnostic dimensions for `app://`,
//! `add://`, `ape_tool`, and `native_shell` tabs, plus a bridge to Windows WebView2's
//! built-in Chromium DevTools (`OpenDevToolsWindow`) with cross-engine proxy/download
//! context for `http(s)://` tabs.

use crate::browser_shell::{AutoscapeHost, ShellAppKind, AUTOSCAPE_FRAMES};
use auto_ui_runtime::ui::ace_node_desktop::{current_session, selected_package_view};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::Ordering;

pub const CAP_BROWSER_DEVTOOLS: &str = crate::ape_host::CAP_BROWSER_DEVTOOLS;
pub const ADP_PROTOCOL_VERSION: &str = "adp/2.0";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CdpCallResult {
    pub request_id: u64,
    pub tab_id: usize,
    pub ok: bool,
    pub result: serde_json::Value,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdpRequest {
    pub method: String,
    #[serde(default)]
    pub tab_id: Option<usize>,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdpResponse {
    pub ok: bool,
    pub method: String,
    pub kernel: String,
    pub data: serde_json::Value,
    pub err: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdpAuditEntry {
    pub seq: u64,
    pub actor: String,
    pub method: String,
    pub accepted: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kernel", rename_all = "snake_case")]
pub enum DualKernelDevToolsOutcome {
    ChromiumDevTools {
        tab_id: usize,
        url: String,
        proxy_status: serde_json::Value,
        downloads_count: usize,
    },
    NativeAdp {
        tab_index: Option<usize>,
        ape_tab_id: Option<String>,
        snapshot: AdpResponse,
    },
}

fn kernel_name_for(kind: Option<&ShellAppKind>) -> &'static str {
    match kind {
        Some(ShellAppKind::Node { .. }) => "native_app",
        Some(ShellAppKind::WebDoc) => "autodown",
        Some(ShellAppKind::WebView) => "webview2",
        Some(ShellAppKind::ApeToolTab { .. }) => "ape_tool",
        Some(ShellAppKind::Gallery | ShellAppKind::Start | ShellAppKind::Blank | ShellAppKind::History | ShellAppKind::Settings) | None => {
            "native_shell"
        }
    }
}

fn resolve_target_tab_index(host: &AutoscapeHost, tab_id: Option<usize>) -> Result<usize, String> {
    match tab_id {
        Some(id) => host
            .tabs()
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| format!("tab_id {id} not found")),
        None => {
            if host.tabs().is_empty() {
                Err("no open tabs".into())
            } else {
                Ok(host.active_index())
            }
        }
    }
}

pub fn execute_adp_request(host: &mut AutoscapeHost, req: &AdpRequest) -> AdpResponse {
    match req.method.as_str() {
        "browser.version" => {
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "protocol": ADP_PROTOCOL_VERSION,
                    "product": "AutoScape",
                    "headless": host.is_headless(),
                    "viewport": host.viewport(),
                    "resource_block": host.resource_block(),
                    "resource_stats": host.resource_stats(),
                    "tabs_count": host.tabs().len(),
                }),
                err: String::new(),
            };
        }
        "tabs.list" => {
            let active_idx = host.active_index();
            let list: Vec<serde_json::Value> = host
                .tabs()
                .iter()
                .enumerate()
                .map(|(idx, t)| {
                    let kind = kernel_name_for(t.committed.as_ref().map(|p| &p.target.kind));
                    json!({
                        "tab_id": t.id,
                        "index": idx,
                        "active": idx == active_idx,
                        "kernel": kind,
                        "url": t.committed_address().unwrap_or(""),
                        "title": t.title(),
                        "pinned": t.pinned,
                        "muted": t.muted,
                    })
                })
                .collect();
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({ "tabs": list }),
                err: String::new(),
            };
        }
        "tabs.open" => {
            let tid = host.new_tab();
            let url_opt = req.params.get("url").and_then(|v| v.as_str()).map(str::to_string);
            let nav_err = if let Some(url) = url_opt.as_deref().filter(|u| !u.trim().is_empty()) {
                match host.navigate(url) {
                    Ok(()) => {
                        let _ = host.step();
                        None
                    }
                    Err(err) => Some(err),
                }
            } else {
                None
            };
            let idx = host.active_index();
            let committed_url = host.active_tab().committed_address().unwrap_or("").to_string();
            return match nav_err {
                None => AdpResponse {
                    ok: true,
                    method: req.method.clone(),
                    kernel: kernel_name_for(
                        host.active_tab().committed.as_ref().map(|p| &p.target.kind),
                    )
                    .into(),
                    data: json!({ "tab_id": tid, "index": idx, "url": committed_url }),
                    err: String::new(),
                },
                Some(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: json!({ "tab_id": tid, "index": idx }),
                    err,
                },
            };
        }
        "tabs.select" => {
            let idx = if let Some(id) = req
                .params
                .get("tab_id")
                .and_then(|v| v.as_u64())
                .or_else(|| req.tab_id.map(|v| v as u64))
            {
                host.tabs().iter().position(|t| t.id == id as usize)
            } else {
                req.params.get("index").and_then(|v| v.as_u64()).map(|i| i as usize)
            };
            return match idx {
                Some(i) => match host.select_tab(i) {
                    Ok(()) => AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel: "browser".into(),
                        data: json!({ "index": host.active_index(), "tab_id": host.active_tab().id }),
                        err: String::new(),
                    },
                    Err(err) => AdpResponse {
                        ok: false,
                        method: req.method.clone(),
                        kernel: "browser".into(),
                        data: serde_json::Value::Null,
                        err,
                    },
                },
                None => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "tabs.select requires params.tab_id or params.index".into(),
                },
            };
        }
        "tabs.close" => {
            let idx = if let Some(id) = req
                .params
                .get("tab_id")
                .and_then(|v| v.as_u64())
                .or_else(|| req.tab_id.map(|v| v as u64))
            {
                host.tabs().iter().position(|t| t.id == id as usize)
            } else {
                req.params.get("index").and_then(|v| v.as_u64()).map(|i| i as usize)
            };
            return match idx {
                Some(i) => match host.close_tab(i) {
                    Ok(()) => AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel: "browser".into(),
                        data: json!({ "tabs_count": host.tabs().len() }),
                        err: String::new(),
                    },
                    Err(err) => AdpResponse {
                        ok: false,
                        method: req.method.clone(),
                        kernel: "browser".into(),
                        data: serde_json::Value::Null,
                        err,
                    },
                },
                None => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "tabs.close requires params.tab_id or params.index".into(),
                },
            };
        }
        "page.set_viewport" => {
            let vp_res: Result<crate::headless::HeadlessViewport, String> =
                serde_json::from_value(req.params.clone()).map_err(|e| e.to_string());
            return match vp_res {
                Ok(vp) => {
                    if !(160..=7680).contains(&vp.width) || !(120..=4320).contains(&vp.height) {
                        AdpResponse {
                            ok: false,
                            method: req.method.clone(),
                            kernel: "browser".into(),
                            data: serde_json::Value::Null,
                            err: "viewport dimensions out of bounds".into(),
                        }
                    } else {
                        host.set_viewport(vp);
                        AdpResponse {
                            ok: true,
                            method: req.method.clone(),
                            kernel: "browser".into(),
                            data: json!({ "viewport": host.viewport() }),
                            err: String::new(),
                        }
                    }
                }
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "page.set_resource_block" => {
            let policy_res: Result<crate::headless::ResourceBlockPolicy, String> =
                serde_json::from_value(req.params.clone()).map_err(|e| e.to_string());
            return match policy_res {
                Ok(policy) => {
                    host.set_resource_block(policy);
                    AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel: "browser".into(),
                        data: json!({
                            "resource_block": host.resource_block(),
                            "resource_stats": host.resource_stats(),
                        }),
                        err: String::new(),
                    }
                }
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "page.navigate" => {
            let Some(url) = req.params.get("url").and_then(|v| v.as_str()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "page.navigate requires params.url".into(),
                };
            };
            if let Some(tid) = req.tab_id {
                if let Some(idx) = host.tabs().iter().position(|t| t.id == tid) {
                    let _ = host.select_tab(idx);
                }
            }
            return match host.navigate(url) {
                Ok(()) => {
                    let _ = host.step();
                    AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel: kernel_name_for(
                            host.active_tab().committed.as_ref().map(|p| &p.target.kind),
                        )
                        .into(),
                        data: json!({
                            "tab_id": host.active_tab().id,
                            "url": host.active_tab().committed_address().unwrap_or(url),
                            "title": host.active_tab().title(),
                        }),
                        err: String::new(),
                    }
                }
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "page.back" | "page.forward" | "page.reload" | "page.stop" => {
            let res = match req.method.as_str() {
                "page.back" => host.back(),
                "page.forward" => host.forward(),
                "page.reload" => host.refresh(),
                _ => host.stop(),
            };
            let _ = host.step();
            return match res {
                Ok(()) => AdpResponse {
                    ok: true,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: json!({
                        "tab_id": host.active_tab().id,
                        "url": host.active_tab().committed_address().unwrap_or(""),
                    }),
                    err: String::new(),
                },
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "page.click" => {
            let Some(click_idx) = req.params.get("click_index").and_then(|v| v.as_u64()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "page.click requires params.click_index".into(),
                };
            };
            return match host.click(click_idx as usize) {
                Ok(()) => {
                    let _ = host.step();
                    let m = host.sessions_metrics();
                    AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel: "native_app".into(),
                        data: json!({
                            "clicked": click_idx,
                            "clicks_offered": m.clicks_offered,
                            "dispatches": m.dispatches,
                        }),
                        err: String::new(),
                    }
                }
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "cdp.send" => {
            let Some(cdp_method) = req.params.get("method").and_then(|v| v.as_str()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "cdp.send requires params.method".into(),
                };
            };
            let cdp_params = req
                .params
                .get("params")
                .cloned()
                .unwrap_or_else(|| json!({}));
            return match host.cdp_send_async(req.tab_id, cdp_method, cdp_params) {
                Ok(request_id) => AdpResponse {
                    ok: true,
                    method: req.method.clone(),
                    kernel: "webview2".into(),
                    data: json!({
                        "request_id": request_id,
                        "queued": true,
                        "cdp_method": cdp_method,
                    }),
                    err: String::new(),
                },
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "adp.console.eval" => {
            let Some(code) = req.params.get("code").and_then(|v| v.as_str()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "adp.console.eval requires params.code".into(),
                };
            };
            let lang_override = req
                .params
                .get("lang")
                .and_then(|v| v.as_str())
                .map(crate::devtools_console::ConsoleLang::from_str_lossy);
            return match host.devtools_eval_script(req.tab_id, code, lang_override) {
                Ok(entry) => AdpResponse {
                    ok: entry.ok,
                    method: req.method.clone(),
                    kernel: entry.kernel.clone(),
                    data: serde_json::to_value(&entry).unwrap_or(serde_json::Value::Null),
                    err: if entry.ok {
                        String::new()
                    } else {
                        entry.output.clone()
                    },
                },
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "adp.console.history" => {
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "entries": host.devtools_console_entries(),
                }),
                err: String::new(),
            };
        }
        "adp.console.clear" => {
            host.devtools_clear_console();
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({ "cleared": true }),
                err: String::new(),
            };
        }
        "adp.network.clear" => {
            host.devtools_clear_network_log();
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({ "cleared": true }),
                err: String::new(),
            };
        }
        "adp.network.proxy_domain" => {
            let Some(host_str) = req.params.get("host").and_then(|v| v.as_str()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "adp.network.proxy_domain requires params.host".into(),
                };
            };
            return match host.devtools_proxy_domain_via_zero_omega(host_str) {
                Ok(count) => AdpResponse {
                    ok: true,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: json!({
                        "host": host_str,
                        "rule_count": count,
                        "target": "proxy",
                    }),
                    err: String::new(),
                },
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "adp.state.snapshot_capture" => {
            let trigger = req
                .params
                .get("trigger")
                .and_then(|v| v.as_str())
                .unwrap_or("manual");
            let entry = host.devtools_capture_state_snapshot(trigger);
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: serde_json::to_value(entry).unwrap_or(serde_json::Value::Null),
                err: String::new(),
            };
        }
        "adp.state.timeline" => {
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "timeline": host.devtools_state_timeline_entries(),
                }),
                err: String::new(),
            };
        }
        "adp.userscripts.list" => {
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "snippets": host.devtools_snippets().list(),
                }),
                err: String::new(),
            };
        }
        "adp.userscripts.set_rule" => {
            let Some(id) = req.params.get("id").and_then(|v| v.as_str()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err: "adp.userscripts.set_rule requires params.id".into(),
                };
            };
            let match_pattern = req
                .params
                .get("match_pattern")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let auto_run = req
                .params
                .get("auto_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            return match host.devtools_set_snippet_userscript(id, match_pattern, auto_run) {
                Ok(snip) => AdpResponse {
                    ok: true,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::to_value(snip).unwrap_or(serde_json::Value::Null),
                    err: String::new(),
                },
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel: "browser".into(),
                    data: serde_json::Value::Null,
                    err,
                },
            };
        }
        "adp.userscripts.for_url" => {
            let url = req
                .params
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if host.tabs().is_empty() {
                        String::new()
                    } else {
                        host.active_tab()
                            .webview_url
                            .as_deref()
                            .or_else(|| host.active_tab().committed_address())
                            .unwrap_or("")
                            .to_string()
                    }
                });
            let list: Vec<_> = host
                .devtools_snippets()
                .matching_userscripts(&url)
                .into_iter()
                .cloned()
                .collect();
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "url": url,
                    "count": list.len(),
                    "userscripts": list,
                }),
                err: String::new(),
            };
        }
        "adp.highlights.for_url" => {
            let url = req
                .params
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    if host.tabs().is_empty() {
                        String::new()
                    } else {
                        let tab = match req.tab_id {
                            Some(id) => host.tabs().iter().find(|t| t.id == id),
                            None => Some(host.active_tab()),
                        };
                        tab.and_then(|t| {
                            t.webview_url
                                .as_deref()
                                .or_else(|| t.committed_address())
                                .map(str::to_string)
                        })
                        .unwrap_or_default()
                    }
                });
            let normalized = crate::web_clipper::normalize_clip_url_for_match(&url);
            let highlights = host.clipper().highlights_for_url(&url);
            return AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel: "browser".into(),
                data: json!({
                    "url": url,
                    "normalized_url": normalized,
                    "count": highlights.len(),
                    "highlights": highlights,
                }),
                err: String::new(),
            };
        }
        _ => {}
    }

    let tab_idx = match resolve_target_tab_index(host, req.tab_id) {
        Ok(i) => i,
        Err(err) => {
            return AdpResponse {
                ok: false,
                method: req.method.clone(),
                kernel: "none".into(),
                data: serde_json::Value::Null,
                err,
            };
        }
    };

    let tab = &host.tabs()[tab_idx];
    let committed_kind = tab.committed.as_ref().map(|p| &p.target.kind);
    let kernel = kernel_name_for(committed_kind).to_string();

    match req.method.as_str() {
        "adp.elements.snapshot" => {
            let tab_id = tab.id;
            let canonical = tab.committed_address().unwrap_or("").to_string();
            let title = tab.title().to_string();
            let data = match tab.committed.as_ref().map(|p| &p.target.kind) {
                Some(ShellAppKind::Node { path }) => {
                    let sess = current_session(|s| {
                        json!({
                            "generation": s.generation,
                            "texts": s.texts,
                            "states": s.states,
                            "buttons": s.buttons.iter().map(|(l, m)| json!({"label": l, "msg": m})).collect::<Vec<_>>(),
                        })
                    });
                    json!({
                        "tab_id": tab_id,
                        "canonical": canonical,
                        "title": title,
                        "source_path": path,
                        "has_package_vtree": selected_package_view().is_some(),
                        "session_view": sess,
                    })
                }
                Some(ShellAppKind::WebDoc) => {
                    let web = tab.committed.as_ref().and_then(|p| p.web.as_ref());
                    let body = web.map(|w| w.body.as_str()).unwrap_or("");
                    let line_count = body.lines().count();
                    let block_count = body
                        .split("\n\n")
                        .filter(|blk| !blk.trim().is_empty())
                        .count();
                    json!({
                        "tab_id": tab_id,
                        "canonical": canonical,
                        "title": web.map(|w| w.title.as_str()).unwrap_or(&title),
                        "release": web.map(|w| w.release.as_str()).unwrap_or(""),
                        "sha256_hex": web.map(|w| w.sha256_hex.as_str()).unwrap_or(""),
                        "line_count": line_count,
                        "block_count": block_count,
                    })
                }
                Some(ShellAppKind::WebView) => json!({
                    "tab_id": tab_id,
                    "url": tab.webview_url.as_deref().unwrap_or(&canonical),
                    "title": tab.webview_title.as_deref().unwrap_or(&title),
                    "can_go_back": tab.webview_can_go_back,
                    "can_go_forward": tab.webview_can_go_forward,
                    "webview_crashed": tab.webview_crashed,
                    "chromium_devtools_available": true,
                }),
                Some(ShellAppKind::ApeToolTab {
                    plugin_id,
                    tab_type,
                    ape_tab_id,
                }) => json!({
                    "tab_id": tab_id,
                    "canonical": canonical,
                    "plugin_id": plugin_id,
                    "tab_type": tab_type,
                    "ape_tab_id": ape_tab_id,
                    "snapshot": host.ape_host().tab_snapshot(ape_tab_id),
                }),
                Some(ShellAppKind::Gallery | ShellAppKind::Start | ShellAppKind::Blank | ShellAppKind::History | ShellAppKind::Settings) | None => {
                    json!({
                        "tab_id": tab_id,
                        "canonical": canonical,
                        "title": title,
                    })
                }
            };
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data,
                err: String::new(),
            }
        }
        "adp.console.snapshot" => {
            let tail_len = host.nav_log.len().saturating_sub(64);
            let logs: Vec<serde_json::Value> = host.nav_log[tail_len..]
                .iter()
                .map(|e| {
                    json!({
                        "tick": e.tick,
                        "tab": e.tab,
                        "generation": e.generation,
                        "action": e.action,
                        "address": e.address,
                        "outcome": e.outcome,
                    })
                })
                .collect();
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "nav_log": logs,
                    "errors": host.errors,
                    "preview_log_count": host.preview_log.len(),
                    "eval_entries": host.devtools_console_entries(),
                }),
                err: String::new(),
            }
        }
        "adp.console.dispatch" => {
            let is_node = matches!(
                host.tabs()[tab_idx].committed.as_ref().map(|p| &p.target.kind),
                Some(ShellAppKind::Node { .. })
            );
            if !is_node {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel,
                    data: serde_json::Value::Null,
                    err: "adp.console.dispatch requires a native app:// tab".into(),
                };
            }
            let Some(click_idx) = req.params.get("click_index").and_then(|v| v.as_u64()) else {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel,
                    data: serde_json::Value::Null,
                    err: "adp.console.dispatch missing params.click_index".into(),
                };
            };
            if host.active_index() != tab_idx {
                let _ = host.select_tab(tab_idx);
            }
            match host.click(click_idx as usize) {
                Ok(()) => {
                    let _ = host.step();
                    let m = host.sessions_metrics();
                    AdpResponse {
                        ok: true,
                        method: req.method.clone(),
                        kernel,
                        data: json!({
                            "dispatched_click": click_idx,
                            "clicks_offered": m.clicks_offered,
                            "dispatches": m.dispatches,
                        }),
                        err: String::new(),
                    }
                }
                Err(err) => AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel,
                    data: serde_json::Value::Null,
                    err,
                },
            }
        }
        "adp.state.snapshot" => {
            let source_path = match tab.committed.as_ref().map(|p| &p.target.kind) {
                Some(ShellAppKind::Node { path }) => Some(path.clone()),
                _ => None,
            };
            let m = host.sessions_metrics();
            let sess = current_session(|s| {
                json!({
                    "generation": s.generation,
                    "states": s.states,
                    "texts": s.texts,
                })
            });
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "source_path": source_path,
                    "current_session": sess,
                    "session_metrics": {
                        "loads": m.loads,
                        "ui_lane_opens": m.ui_lane_opens,
                        "clicks_offered": m.clicks_offered,
                        "dispatches": m.dispatches,
                    },
                    "timeline": host.devtools_state_timeline_entries(),
                }),
                err: String::new(),
            }
        }
        "adp.network.snapshot" => {
            let dl = host.downloads_panel();
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "proxy_status": host.proxy_manager().status_json(),
                    "proxy_audit_count": host.proxy_manager().audit_log().len(),
                    "web_in_flight": host.web_in_flight(),
                    "downloads_task_count": dl.tasks.len(),
                    "downloads_available": dl.available,
                    "entries": host.devtools_network_entries(),
                    "total_logged": host.devtools_network_log_len(),
                }),
                err: String::new(),
            }
        }
        "adp.profiler.snapshot" => {
            let m = host.sessions_metrics();
            let ape_metrics = host.ape_host().metrics_snapshot().ok().map(|s| {
                json!({
                    "host_id": s.host_id,
                    "catalog_revision": s.catalog_revision,
                    "plugin_count": s.plugins.len(),
                    "metrics": s.metrics,
                })
            });
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "tick_no": host.tick_no(),
                    "frames_rendered": AUTOSCAPE_FRAMES.load(Ordering::Relaxed),
                    "ase_metrics": {
                        "loads": m.loads,
                        "ui_lane_opens": m.ui_lane_opens,
                        "clicks_offered": m.clicks_offered,
                        "dispatches": m.dispatches,
                    },
                    "ape_metrics": ape_metrics,
                }),
                err: String::new(),
            }
        }
        "adp.application.snapshot" => {
            let plugins = host
                .ape_host()
                .sdk()
                .active_summaries()
                .unwrap_or_default()
                .into_iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "version": p.active_version,
                        "generation": p.generation,
                        "authorized": p.authorized,
                    })
                })
                .collect::<Vec<_>>();
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "config_root": host.store().root().to_string_lossy(),
                    "fixture_root": host.fixture_root().to_string_lossy(),
                    "bookmarks_count": host.bookmarks().len(),
                    "history_count": host.history_count(),
                    "site_permission_rules_count": host.site_permission_rules_count(),
                    "proxy_owner": host.proxy_manager().owner(),
                    "proxy_revision": host.proxy_manager().revision(),
                    "installed_plugins": plugins,
                }),
                err: String::new(),
            }
        }
        "adp.webview.open_devtools" => {
            let is_wv = matches!(
                tab.committed.as_ref().map(|p| &p.target.kind),
                Some(ShellAppKind::WebView)
            );
            if !is_wv {
                return AdpResponse {
                    ok: false,
                    method: req.method.clone(),
                    kernel,
                    data: serde_json::Value::Null,
                    err: "active tab is not a WebView2 page; use native ADP domains".into(),
                };
            }
            let tid = tab.id;
            let url = tab
                .webview_url
                .clone()
                .unwrap_or_else(|| tab.committed_address().unwrap_or("").to_string());
            host.adp_open_webview_devtools(tid);
            AdpResponse {
                ok: true,
                method: req.method.clone(),
                kernel,
                data: json!({
                    "tab_id": tid,
                    "url": url,
                    "proxy_status": host.proxy_manager().status_json(),
                    "downloads_count": host.downloads_panel().tasks.len(),
                }),
                err: String::new(),
            }
        }
        other => AdpResponse {
            ok: false,
            method: req.method.clone(),
            kernel,
            data: serde_json::Value::Null,
            err: format!("unknown ADP method: {other}"),
        },
    }
}
