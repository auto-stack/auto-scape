//! The native AutoScape application, using AutoUI sessions and ACE execution.

pub mod action_recorder;
pub mod add_doc;
pub mod adp;
pub mod adp_gateway;
pub mod agent_orchestrator;
pub mod ai_guardrails;
pub mod ai_snapshot;
pub mod ape_ext_host;
pub mod ape_host;
pub mod app_link;
pub mod app_sandbox;
pub mod auto_shell;
pub mod browser_migration;
pub mod browser_shell;
pub mod browsing_data;
pub mod copilot_plugin;
pub mod credential_vault;
pub mod daily_browsing;
pub mod downloads;
pub mod headless;
pub mod history_store;
pub mod hitl_handoff;
pub mod install_layout;
pub mod mcp_server;
pub mod net_request;
pub mod page_memory;
pub mod page_tools;
pub mod privacy_shield;
pub mod proxy_manager;
pub mod remote_app;
pub mod session_store;
pub mod site_permissions;
pub mod web_engine;
#[cfg(windows)]
pub mod webview_probe;
pub mod workspace_ux;
