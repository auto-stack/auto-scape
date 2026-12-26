//! AutoScape `.at` 七区浏览器外壳运行时桥接。
//!
//! 职责边界（PLAN-001）：
//! - `src/front/app.at` + `src/front/types.at` 经 ACE `PackageStateEngine`
//!   编译并在 AV 中运行，持有七区视图树、地址输入草稿、菜单/工具栏/页签/收藏/
//!   目录界面投影及快捷键绑定。
//! - [`crate::browser_shell::AutoscapeHost`] 作为单一权威状态源，负责地址解析、
//!   导航代次/提交、每页历史、收藏持久化、应用会话与释放。
//! - 本模块只做：`.at` 编译/挂载、宿主状态投影同步、ACE/AV 事件派发后按
//!   `cmd_seq` 执行宿主操作、以及将 `PackageFrame::view()` 投影为原生 `View`
//!   并把真实内容视口接入 `<outlet>`。

use crate::browser_shell::{
    address_input_id, with_shell_host, AutoscapeHost, ShellAction, ShellAppKind, ShellMenu,
    AUTOSCAPE_FRAMES, NARROW_WINDOW_PX,
};
use ace_av::age_component::LegacyWidgetAlias;
use ace_av::age_package::{WidgetElement, WidgetEvent, WidgetViewItem};
use ace_core::source::age_package::{compile_age_package_widget_runtime_lazy, WidgetLazyMode};
use ace_core::source::packages::{PackageModuleInput, PACKAGES_CAPABILITY};
use auto_ui_runtime::ui::ace_node_desktop::{
    current_session, selected_package_view, NodeDesktopMsg,
};
use auto_ui_runtime::ui::ace_package_bridge::{PackageFrame, PackageStateEngine};
use auto_ui_runtime::ui::ace_state_bridge::{AceStateValue, DispatchOutcome};
use auto_ui_runtime::ui::ase_gallery::PreviewKind;
use auto_ui_runtime::ui::component::FocusRequest;
use auto_ui_runtime::ui::style::Style;
use auto_ui_runtime::ui::{Component, View};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

pub const AUTO_SHELL_SOURCE_PATH: &str = "src/front/app.at";
pub const AUTO_SHELL_TYPES_PATH: &str = "src/front/types.at";
const SHELL_INSTANCE_ID: &str = "autoscape-shell";

const FRONT_TYPES_AT: &str = include_str!("front/types.at");
const FRONT_APP_AT: &str = include_str!("front/app.at");

/// 浏览器启动可选外壳形态（PLAN-001 默认 `Auto`；`Rust` 保留基线对照）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Auto,
    Rust,
}

#[derive(Clone, Debug)]
pub enum ShellAutoMsg {
    AutoEvent {
        revision: u64,
        message: String,
        args: Vec<AceStateValue>,
    },
    AutoInput {
        revision: u64,
        message: String,
        text: String,
    },
    FrameClick(usize),
    Package(NodeDesktopMsg),
    ApeTabEvent {
        ape_tab_id: String,
        action: String,
    },
    ShellTick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabSyncRow {
    index: i32,
    id: i32,
    title: String,
    display_title: String,
    active: bool,
    pending: bool,
    pinned: bool,
    group_id: String,
    group_name: String,
    group_color: String,
    group_collapsed: bool,
    is_group_first: bool,
    group_count: i32,
    dragging: bool,
    row_style: String,
    grip_style: String,
    pill_style: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabGroupSyncRow {
    id: String,
    name: String,
    color: String,
    collapsed: bool,
    count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabUiSyncRow {
    tab_menu_open: bool,
    tab_menu_index: i32,
    tab_menu_title: String,
    tab_menu_group_id: String,
    group_editor_open: bool,
    group_editor_id: String,
    group_editor_name: String,
    group_editor_color: String,
    tab_dragging: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BookmarkSyncRow {
    index: i32,
    title: String,
    address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CatalogSyncRow {
    identity: String,
    title: String,
    meta: String,
    canonical: String,
    summary: String,
    has_tutorial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourceSyncRow {
    identity: String,
    index: i32,
    button_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NavSyncRow {
    active_tab: i32,
    committed_addr: String,
    pending: bool,
    failure_text: String,
    status_line: String,
    can_go_back: bool,
    can_go_forward: bool,
    address_scheme: String,
    address_focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChromeSyncRow {
    narrow: bool,
    show_bar: bool,
    panel_open: bool,
    open_menu: String,
    hover_hint: String,
    preview_error: String,
    custom_titlebar: bool,
    window_maximized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ViewportSyncRow {
    show_outlet: bool,
    show_gallery: bool,
    catalog_filter: String,
    address_fallback: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecoverySyncRow {
    visible: bool,
    crashed: bool,
    summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistorySyncRow {
    id: i32,
    title: String,
    address: String,
    display: String,
    visited: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryStateSyncRow {
    visible: bool,
    filter: String,
    has_more: bool,
    clear_confirm: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SyncSnapshot {
    tabs: Vec<TabSyncRow>,
    bookmarks: Vec<BookmarkSyncRow>,
    catalog: Vec<CatalogSyncRow>,
    sources: Vec<SourceSyncRow>,
    nav: NavSyncRow,
    chrome: ChromeSyncRow,
    viewport: ViewportSyncRow,
    recovery: RecoverySyncRow,
    history: Vec<HistorySyncRow>,
    history_state: HistoryStateSyncRow,
    site_permissions: SitePermissionsSync,
    downloads: DownloadsSync,
    browsing_data: BrowsingDataSync,
    daily: DailySyncRow,
    omnibox_suggestions: Vec<OmniboxSuggestionSyncRow>,
    proxy_panel: ProxyPanelSyncRow,
    extensions_panel: ExtensionsPanelSyncRow,
    devtools_panel: DevToolsPanelSyncRow,
    devtools_console: DevToolsConsoleSyncRow,
    devtools_entries: Vec<DevToolsEntrySyncRow>,
    devtools_snippets: Vec<DevToolsSnippetSyncRow>,
    devtools_snippet_match: String,
    devtools_network_meta: DevToolsNetworkMetaSyncRow,
    devtools_network_items: Vec<DevToolsNetworkItemSyncRow>,
    devtools_state_diffs: Vec<DevToolsStateDiffSyncRow>,
    page_tools: PageToolsSyncRow,
    workspace_ux: WorkspaceUxSyncRow,
    palette_items: Vec<PaletteSyncRow>,
    privacy_shield: PrivacyShieldSyncRow,
    copilot_sidebar: CopilotSidebarSyncRow,
    bilingual: BilingualSyncRow,
    task_manager: TaskManagerSyncRow,
    task_rows: Vec<TaskManagerRowSync>,
    vault: VaultSyncRow,
    vault_entries: Vec<VaultEntrySyncRow>,
    clipper: ClipperSyncRow,
    clips: Vec<ClipSyncRow>,
    top_sites: Vec<TopSiteSyncRow>,
    top_sites_hidden_count: i32,
    top_sites_visual_epoch: u64,
    show_start: bool,
    settings_core: SettingsCoreSyncRow,
    settings_ai: SettingsAiSyncRow,
    settings_section: String,
    window_chrome: WindowChromeSyncRow,
    login_prompt: LoginPromptSyncRow,
    vault_save: VaultSaveSyncRow,
    loading_view: LoadingViewSyncRow,
    proxy_quick: ProxyQuickSyncRow,
    zero_omega: ZeroOmegaSyncRow,
    zero_omega_extras: ZeroOmegaExtrasSyncRow,
    omega_rules: Vec<OmegaRuleSyncRow>,
    zero_omega_failed: ZeroOmegaFailedSyncRow,
    omega_failed_items: Vec<OmegaFailedDomainSyncRow>,
    tab_search: TabSearchSyncRow,
    tab_search_items: Vec<TabSearchItemSyncRow>,
    tab_groups: Vec<TabGroupSyncRow>,
    tab_ui: TabUiSyncRow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabSearchSyncRow {
    open: bool,
    query: String,
    open_count: i32,
    closed_count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabSearchItemSyncRow {
    index: i32,
    title: String,
    address: String,
    active: bool,
    closed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ZeroOmegaSyncRow {
    plugin_active: bool,
    active_profile: String,
    profile_count: i32,
    popup_open: bool,
    current_host: String,
    current_route: String,
    default_profile: String,
    feedback: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ZeroOmegaExtrasSyncRow {
    has_rulelist: bool,
    rulelist_summary: String,
    rulelist_url: String,
    test_result: String,
    failure_web_host: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OmegaRuleSyncRow {
    index: i32,
    kind_label: String,
    pattern: String,
    target: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ZeroOmegaFailedSyncRow {
    failed_view: bool,
    domain_count: i32,
    total_count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OmegaFailedDomainSyncRow {
    pattern: String,
    count: i32,
    last_error: String,
    selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProxyQuickSyncRow {
    enabled: bool,
    badge: String,
    endpoint_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LoadingViewSyncRow {
    visible: bool,
    target_url: String,
    label: String,
    suppress_pending_banner: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LoginPromptSyncRow {
    visible: bool,
    origin: String,
    matched_count: i32,
    vault_locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VaultSaveSyncRow {
    visible: bool,
    origin: String,
    username: String,
    is_update: bool,
    locked: bool,
    error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowChromeSyncRow {
    in_private: bool,
    fullscreen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SettingsCoreSyncRow {
    visible: bool,
    theme: String,
    search_engine: String,
    bilingual_lang: String,
    https_only: bool,
    shield_enabled: bool,
    vault_timeout: i32,
    status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SettingsAiSyncRow {
    ai_url: String,
    ai_model: String,
    ai_key_configured: bool,
    ai_key_hint: String,
    notes_url: String,
    download_dir: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TopSiteSyncRow {
    title: String,
    address: String,
    domain: String,
    visits: i32,
    pinned: bool,
    preview_src: String,
    icon_src: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClipperSyncRow {
    open: bool,
    status: String,
    count: i32,
    clip_mode: String,
    notes_fp_status_label: String,
    notes_fp_online: bool,
    download_media: bool,
    auto_sync_notes: bool,
    tags_input: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClipSyncRow {
    id: String,
    title: String,
    domain: String,
    highlights: i32,
    synced: bool,
    media_badge: String,
    mode_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VaultSyncRow {
    open: bool,
    unlocked: bool,
    badge: String,
    status: String,
    totp_preview: String,
    active_origin: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VaultEntrySyncRow {
    id: String,
    origin: String,
    username: String,
    has_totp: bool,
    totp_rem: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TaskManagerSyncRow {
    open: bool,
    summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TaskManagerRowSync {
    index: i32,
    category: String,
    title: String,
    status: String,
    mem: String,
    can_hibernate: bool,
    can_terminate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BilingualSyncRow {
    active: bool,
    status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CopilotSidebarSyncRow {
    open: bool,
    status: String,
    response: String,
    hitl_count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PrivacyShieldSyncRow {
    enabled: bool,
    blocked: i32,
    badge: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspaceUxSyncRow {
    palette_open: bool,
    palette_query: String,
    split_active: bool,
    split_summary: String,
    active_workspace: String,
    hibernated_count: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaletteSyncRow {
    index: i32,
    kind: String,
    title: String,
    subtitle: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PageToolsSyncRow {
    in_reader_mode: bool,
    export_status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DailySyncRow {
    zoom_percent: i32,
    search_engine_key: String,
    find_open: bool,
    find_query: String,
    find_summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OmniboxSuggestionSyncRow {
    index: i32,
    kind: String,
    title: String,
    target: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProxyPanelSyncRow {
    open: bool,
    status: String,
    error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ApePluginSyncRow {
    id: String,
    version: String,
    authorized: bool,
    has_tab: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExtensionsPanelSyncRow {
    open: bool,
    tier: String,
    error: String,
    plugins: Vec<ApePluginSyncRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsPanelSyncRow {
    open: bool,
    domain: String,
    snapshot: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsConsoleSyncRow {
    lang: String,
    input: String,
    active_is_webview: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsEntrySyncRow {
    id: i32,
    lang: String,
    input: String,
    output: String,
    ok: bool,
    pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsSnippetSyncRow {
    id: String,
    name: String,
    lang: String,
    match_pattern: String,
    auto_run: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsNetworkMetaSyncRow {
    filter: String,
    failed_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsNetworkItemSyncRow {
    id: String,
    method: String,
    host: String,
    url: String,
    status: i32,
    rtype: String,
    duration: String,
    failed: bool,
    error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DevToolsStateDiffSyncRow {
    seq: i32,
    trigger: String,
    summary: String,
    field_count: i32,
}

/// PLAN-019：浏览数据与隐私面板。
#[derive(Clone, Debug, PartialEq, Eq)]
struct BrowsingDataSync {
    available: bool,
    open: bool,
    /// The site the panel acts on, as text; empty when the page is no web site.
    site: String,
    error: String,
    /// The category awaiting confirmation, if any.
    pending: Option<crate::browsing_data::DataKind>,
    pending_id: i32,
    /// Per-category outcome lines of the newest report.
    results: Vec<(String, String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SitePermissionsSync {
    available: bool,
    open: bool,
    inline_prompt: Option<crate::site_permissions::PermissionPrompt>,
    error: String,
    rules: Vec<crate::site_permissions::SiteRule>,
}

/// PLAN-017：工具栏下载按钮与快速面板。有网页 HWND 时由宿主浮层呈现，这里同步状态与非网页页签内联面板。
#[derive(Clone, Debug, PartialEq, Eq)]
struct DownloadsSync {
    panel: crate::downloads::Panel,
    inline_open: bool,
}

pub struct AutoShellRuntime {
    engine: PackageStateEngine,
    shortcuts: BTreeMap<String, String>,
    source_sha256: String,
    types_sha256: String,
    last_sync: Option<SyncSnapshot>,
    last_cmd_seq: i32,
    last_focus_seq: i32,
    pending_focus: bool,
    ace_dispatches: u64,
    host_commands: u64,
    pending_vault_origin: String,
    pending_vault_user: String,
    pending_vault_pass: String,
    pending_vault_totp: String,
    pending_hl_quote: String,
    pending_hl_note: String,
    pending_setting_ai_url: Option<String>,
    pending_setting_ai_model: Option<String>,
    pending_setting_ai_key: Option<String>,
    pending_setting_notes_url: Option<String>,
    pending_setting_download_dir: Option<String>,
    pending_start_query: String,
    pending_top_site_origin: Option<String>,
    pending_top_site_title: String,
    pending_top_site_url: String,
    pending_omega_pattern: String,
    pending_omega_cond_type: String,
    pending_omega_test_url: String,
    pending_omega_rulelist_url: String,
    pending_omega_rulelist_input: String,
    pending_omega_bak_input: String,
}

impl std::fmt::Debug for AutoShellRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutoShellRuntime")
            .field("source_sha256", &self.source_sha256)
            .field("ace_dispatches", &self.ace_dispatches)
            .field("host_commands", &self.host_commands)
            .field("revision", &self.revision())
            .finish()
    }
}

fn sha256_hex(text: &str) -> String {
    let digest: [u8; 32] = Sha256::new().chain_update(text.as_bytes()).finalize().into();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn package_units() -> Vec<PackageModuleInput> {
    vec![
        PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "types".into(),
            source: FRONT_TYPES_AT.into(),
            provider: None,
        },
        PackageModuleInput {
            package: "app".into(),
            version: "0.1.0".into(),
            id: "main".into(),
            source: FRONT_APP_AT.into(),
            provider: None,
        },
    ]
}

fn extract_shortcuts(units: &[PackageModuleInput]) -> Result<BTreeMap<String, String>, String> {
    // Shortcut metadata lives in `description`; lazy compilation yields the exact same
    // bind/message tables without eagerly compiling every handler body.
    let compiled = compile_age_package_widget_runtime_lazy(
        units,
        "app::main",
        LegacyWidgetAlias::Accept,
        &[
            PACKAGES_CAPABILITY.into(),
            "av.text.scan/1".to_string(),
        ],
        &WidgetLazyMode::LazyStartup,
    )
    .map_err(|diags| {
        diags
            .iter()
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    let entry = compiled
        .description
        .components
        .iter()
        .find(|c| c.module == "app::main")
        .ok_or_else(|| "app::main component missing from package compilation".to_string())?;
    let mut map = BTreeMap::new();
    for row in &entry.members {
        if row.role != "bind" {
            continue;
        }
        let Ok(key) = serde_json::from_str::<String>(&row.name) else {
            continue;
        };
        let Some(message) = row.text.as_ref() else {
            continue;
        };
        if !key.is_empty()
            && !key.contains(':')
            && entry
                .messages
                .iter()
                .any(|m| m.name == *message && m.payload.is_empty())
            && entry.handler_msgs.iter().any(|h| h == message)
        {
            map.insert(key, message.clone());
        }
    }
    Ok(map)
}

fn menu_to_key(menu: Option<ShellMenu>) -> String {
    match menu {
        Some(ShellMenu::File) => "file".into(),
        Some(ShellMenu::View) => "view".into(),
        Some(ShellMenu::Nav) => "nav".into(),
        Some(ShellMenu::Favorites) => "favorites".into(),
        Some(ShellMenu::Window) => "window".into(),
        None => String::new(),
    }
}

fn key_to_menu(key: &str) -> Option<ShellMenu> {
    match key {
        "file" => Some(ShellMenu::File),
        "view" => Some(ShellMenu::View),
        "nav" => Some(ShellMenu::Nav),
        "favorites" => Some(ShellMenu::Favorites),
        "window" => Some(ShellMenu::Window),
        _ => None,
    }
}

pub const MAX_TAB_TITLE_UNITS: usize = 18;
pub const MAX_STATUS_LINE_UNITS: usize = 36;

/// PLAN-053: Caps the bottom status bar text visual width (CJK/non-ASCII = 2,
/// ASCII = 1) so long navigation errors never push right-side controls off-screen.
/// Emits plain `...` with no `\u{EE03}` hint protocol.
pub fn format_status_line_display(raw: &str, narrow: bool) -> String {
    let budget = if narrow { 18 } else { MAX_STATUS_LINE_UNITS };
    let units: usize = raw.chars().map(|ch| if ch.is_ascii() { 1 } else { 2 }).sum();
    if units <= budget {
        return raw.to_string();
    }
    let prefix_budget = budget.saturating_sub(3);
    let mut used = 0usize;
    let mut out = String::new();
    for ch in raw.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > prefix_budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    format!("{}...", out.trim_end())
}

/// Formats a tab title for display:
/// - In narrow mode, preserves the legacy 6-char + `…` truncation contract.
/// - In regular mode, limits visual width (CJK/non-ASCII = 2 units, ASCII = 1 unit)
///   to `MAX_TAB_TITLE_UNITS`, appending literal `...` and attaching the full original
///   title via AutoUI's `\u{EE03}<tooltip>` hint protocol when truncated.
pub fn format_tab_display_title(title: &str, pending: bool, narrow: bool) -> String {
    if narrow {
        let base = if title.chars().count() > 6 {
            let prefix: String = title.chars().take(6).collect();
            format!("{prefix}…")
        } else {
            title.to_string()
        };
        return if pending {
            format!("{base}…")
        } else {
            base
        };
    }

    let units: usize = title
        .chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum();
    let suffix = if pending { "..." } else { "" };
    let needs_trunc = units > MAX_TAB_TITLE_UNITS
        || (pending && units + 3 > MAX_TAB_TITLE_UNITS);
    if needs_trunc {
        let budget = MAX_TAB_TITLE_UNITS.saturating_sub(3);
        let mut used = 0usize;
        let mut out = String::new();
        for ch in title.chars() {
            let w = if ch.is_ascii() { 1 } else { 2 };
            if used + w > budget {
                break;
            }
            out.push(ch);
            used += w;
        }
        let trimmed = out.trim_end();
        format!("{trimmed}...\u{EE03}{title}")
    } else if !suffix.is_empty() {
        format!("{title}{suffix}\u{EE03}{title}")
    } else {
        title.to_string()
    }
}

/// PLAN-078: Compute validated Tailwind style strings for tab row, drag grip,
/// and group header pill using only tokens supported by `auto-ui-runtime`.
pub fn tab_group_styles(
    color: &str,
    active: bool,
    grouped: bool,
    dragging: bool,
) -> (String, String, String) {
    let c = crate::page_tools::normalize_tab_group_color(color);
    let row_style = if dragging {
        "h-8 max-w-[210px] px-1.5 gap-1 items-center rounded-md border border-primary bg-primary/25 hover:bg-primary/25".to_string()
    } else if grouped && active {
        format!("h-8 max-w-[210px] px-1.5 gap-1 items-center rounded-md border border-{c}-500 bg-{c}-500/15 hover:bg-{c}-500/25")
    } else if grouped {
        format!("h-8 max-w-[210px] px-1.5 gap-1 items-center rounded-md border border-{c}-500 bg-transparent hover:bg-{c}-500/15")
    } else if active {
        "h-8 max-w-[210px] px-1.5 gap-1 items-center rounded-md bg-primary/15 hover:bg-primary/25".to_string()
    } else {
        "h-8 max-w-[210px] px-1.5 gap-1 items-center rounded-md bg-transparent hover:bg-background".to_string()
    };
    let grip_style = if grouped {
        format!("w-1.5 h-4 rounded-full bg-{c}-500 shrink-0")
    } else {
        "w-1 h-3 rounded-full bg-border shrink-0".to_string()
    };
    let pill_style = format!(
        "h-7 px-2 py-0 rounded-full border border-{c}-500 bg-{c}-500/15 text-xs font-medium text-{c}-700 hover:bg-{c}-500/25 shrink-0"
    );
    (row_style, grip_style, pill_style)
}

fn truncate_tab_title(title: &str, pending: bool, narrow: bool) -> String {
    format_tab_display_title(title, pending, narrow)
}

fn snapshot_from_host(host: &AutoscapeHost, narrow: bool) -> SyncSnapshot {
    let active = host.active_index();
    let dragging_id = host.dragging_tab_id();
    let mut group_counts: std::collections::HashMap<String, i32> =
        std::collections::HashMap::new();
    for tab in host.tabs() {
        if let Some(gid) = tab.group_id.as_deref() {
            *group_counts.entry(gid.to_string()).or_insert(0) += 1;
        }
    }
    let mut seen_groups: std::collections::HashSet<String> = std::collections::HashSet::new();
    let tabs = host
        .tabs()
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let pending = tab.pending.is_some();
            let title = tab.title().to_string();
            let mut prefix = String::new();
            if tab.pinned {
                prefix.push_str("📌 ");
            }
            if tab.muted {
                prefix.push_str("🔇 ");
            } else if tab.playing_audio {
                prefix.push_str("🔊 ");
            }
            let decorated = if prefix.is_empty() {
                title.clone()
            } else {
                format!("{prefix}{title}")
            };
            let group_meta = tab
                .group_id
                .as_deref()
                .and_then(|gid| host.tab_groups().iter().find(|g| g.id == gid));
            let grouped = group_meta.is_some();
            let (group_id, group_name, group_color, group_collapsed, is_group_first, group_count) =
                if let Some(g) = group_meta {
                    let is_first = seen_groups.insert(g.id.clone());
                    let count = group_counts.get(&g.id).copied().unwrap_or(1);
                    (
                        g.id.clone(),
                        g.name.clone(),
                        g.color.clone(),
                        g.collapsed,
                        is_first,
                        count,
                    )
                } else {
                    (
                        String::new(),
                        String::new(),
                        "indigo".to_string(),
                        false,
                        false,
                        0,
                    )
                };
            let is_active = index == active;
            let is_dragging = dragging_id == Some(tab.id);
            let (row_style, grip_style, pill_style) =
                tab_group_styles(&group_color, is_active, grouped, is_dragging);
            TabSyncRow {
                index: index as i32,
                id: tab.id as i32,
                display_title: truncate_tab_title(&decorated, pending, narrow),
                title,
                active: is_active,
                pending,
                pinned: tab.pinned,
                group_id,
                group_name,
                group_color,
                group_collapsed,
                is_group_first,
                group_count,
                dragging: is_dragging,
                row_style,
                grip_style,
                pill_style,
            }
        })
        .collect();
    let tab_groups = host
        .tab_groups()
        .iter()
        .map(|g| TabGroupSyncRow {
            id: g.id.clone(),
            name: g.name.clone(),
            color: g.color.clone(),
            collapsed: g.collapsed,
            count: group_counts.get(&g.id).copied().unwrap_or(0),
        })
        .collect();
    let menu_idx = host.tab_menu_tab_index();
    let (tab_menu_title, tab_menu_group_id) = host
        .tabs()
        .get(menu_idx)
        .map(|t| {
            (
                t.title().to_string(),
                t.group_id.clone().unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let editor_color = host
        .tab_groups()
        .iter()
        .find(|g| g.id == host.group_editor_id())
        .map(|g| g.color.clone())
        .unwrap_or_else(|| "indigo".to_string());
    let tab_ui = TabUiSyncRow {
        tab_menu_open: host.tab_menu_open(),
        tab_menu_index: menu_idx as i32,
        tab_menu_title,
        tab_menu_group_id,
        group_editor_open: host.group_editor_open(),
        group_editor_id: host.group_editor_id().to_string(),
        group_editor_name: host.group_editor_name_draft().to_string(),
        group_editor_color: editor_color,
        tab_dragging: dragging_id.is_some(),
    };

    let bookmarks = host
        .bookmarks()
        .iter()
        .enumerate()
        .map(|(index, bm)| BookmarkSyncRow {
            index: index as i32,
            title: bm.title.clone(),
            address: bm.address.clone(),
        })
        .collect();

    let filter = host.catalog_filter().to_string();
    let mut catalog = Vec::new();
    let mut sources = Vec::new();
    for entry in host.filtered_catalog() {
        catalog.push(CatalogSyncRow {
            identity: entry.identity.clone(),
            title: entry.title.clone(),
            meta: format!("{} · v{}", entry.category, entry.version),
            canonical: entry.canonical(),
            summary: entry.summary.clone(),
            has_tutorial: entry.tutorial.is_some(),
        });
        for (index, doc) in entry.sources.iter().enumerate() {
            sources.push(SourceSyncRow {
                identity: entry.identity.clone(),
                index: index as i32,
                button_label: format!("源码·{}", doc.label),
            });
        }
    }

    let tab = host.active_tab();
    let display_addr = tab.display_address().unwrap_or_default().to_string();
    let active_is_webview = host.tab_is_webview_visible(tab);
    let streaming_webview = tab
        .pending
        .as_ref()
        .is_some_and(|p| p.is_webview && p.webview_streaming);
    let pending_from_empty_home = !streaming_webview
        && tab.pending.as_ref().is_some_and(|pending| {
            !matches!(pending.target.kind, ShellAppKind::Settings)
        })
        && tab.committed.as_ref().is_none_or(|p| {
            matches!(
                p.target.kind,
                ShellAppKind::Start | ShellAppKind::Blank | ShellAppKind::Gallery | ShellAppKind::Settings
            )
        });
    let show_loading_page = pending_from_empty_home;
    let committed_is_guest = tab.committed.as_ref().is_some_and(|p| {
        matches!(p.target.kind, ShellAppKind::Node { .. })
    });
    let has_web = tab.committed.as_ref().is_some_and(|p| p.web.is_some());
    let has_webview = tab
        .committed
        .as_ref()
        .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView))
        || streaming_webview;
    let has_preview = tab.preview.is_some();
    let has_ape_tool = tab
        .committed
        .as_ref()
        .is_some_and(|p| matches!(p.target.kind, ShellAppKind::ApeToolTab { .. }));
    let show_outlet = !show_loading_page
        && (has_web
            || has_webview
            || has_preview
            || committed_is_guest
            || has_ape_tool
            || host.split_view().active);
    let show_history = !show_loading_page && AutoscapeHost::tab_is_history(tab);
    let show_settings = !show_loading_page && AutoscapeHost::tab_is_settings(tab);
    let show_start = !show_loading_page
        && !show_outlet
        && !show_history
        && !show_settings
        && tab
            .committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::Start));
    let show_gallery = !show_loading_page
        && !show_outlet
        && !show_history
        && !show_settings
        && !show_start
        && tab
            .committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::Gallery));
    let effective_kind = tab
        .pending
        .as_ref()
        .map(|p| &p.target.kind)
        .or_else(|| tab.committed.as_ref().map(|p| &p.target.kind));
    let address_scheme = match effective_kind {
        Some(ShellAppKind::WebView) => {
            if display_addr.starts_with("http://") {
                "http"
            } else {
                "https"
            }
        }
        Some(ShellAppKind::WebDoc) => "add",
        Some(
            ShellAppKind::Gallery
            | ShellAppKind::Node { .. }
            | ShellAppKind::History
            | ShellAppKind::Settings
            | ShellAppKind::ApeToolTab { .. },
        ) => "app",
        Some(ShellAppKind::Start) => "start",
        Some(ShellAppKind::Blank) | None => "blank",
    }
    .to_string();

    let nav = NavSyncRow {
        active_tab: active as i32,
        committed_addr: display_addr.clone(),
        pending: tab.pending.is_some(),
        failure_text: tab
            .failure
            .as_ref()
            .map(|f| f.message.clone())
            .unwrap_or_default(),
        status_line: format_status_line_display(&host.status_line(), narrow),
        can_go_back: tab.cursor > 0,
        can_go_forward: tab.cursor + 1 < tab.history.len(),
        address_scheme,
        address_focused: host.address_focused(),
    };

    let chrome = ChromeSyncRow {
        narrow,
        show_bar: host.effective_favorites_bar_visible(),
        panel_open: host.favorites_panel_open(),
        open_menu: menu_to_key(host.open_menu()),
        hover_hint: host.hover_hint().unwrap_or_default().to_string(),
        preview_error: tab.preview_error.clone().unwrap_or_default(),
        custom_titlebar: host.custom_titlebar_enabled(),
        window_maximized: host.window_maximized(),
    };

    let viewport = ViewportSyncRow {
        show_outlet,
        show_gallery,
        catalog_filter: filter,
        address_fallback: display_addr.clone(),
    };

    let recovery = match host.recovery_candidate() {
        Some(cand) => RecoverySyncRow {
            visible: true,
            crashed: cand.crashed,
            summary: host.session_recovery_summary(),
        },
        None => RecoverySyncRow {
            visible: false,
            crashed: false,
            summary: String::new(),
        },
    };

    let history_state = HistoryStateSyncRow {
        visible: show_history,
        filter: host.history_filter().to_string(),
        has_more: host.history_view_has_more(),
        clear_confirm: host.history_clear_confirm(),
    };
    let history = if show_history {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        host.history_view_records()
            .iter()
            .map(|r| HistorySyncRow {
                id: r.id as i32,
                title: r.title.clone(),
                address: r.address.clone(),
                display: r.display.clone(),
                visited: crate::history_store::format_visited_with_bucket(r.visited_ms, now_ms),
            })
            .collect()
    } else {
        Vec::new()
    };

    let site_permissions = SitePermissionsSync {
        available: host.site_permissions_available(),
        open: host.site_permission_panel(),
        // The trusted owned popup covers the WebView HWND once it is visible.
        inline_prompt: host.site_permission_prompt().filter(|_| !has_webview).cloned(),
        error: host.site_permission_error().to_string(),
        rules: if host.site_permission_panel() {
            host.site_permission_rules().to_vec()
        } else {
            Vec::new()
        },
    };

    SyncSnapshot {
        tabs,
        bookmarks,
        catalog,
        sources,
        nav,
        chrome,
        viewport,
        recovery,
        history,
        history_state,
        site_permissions,
        // The trusted owned popup covers the WebView HWND once it is visible.
        downloads: {
            let panel = host.downloads_panel();
            let inline_open = panel.open && !has_webview;
            DownloadsSync { panel, inline_open }
        },
        browsing_data: BrowsingDataSync {
            available: host.browsing_data_available(),
            open: host.browsing_panel(),
            site: host.browsing_site().map_or_else(String::new, |site| site.origin()),
            error: host.browsing_error().to_owned(),
            pending: host.browsing_pending().map(|pending| pending.kinds[0]),
            pending_id: host.browsing_pending().map_or(0, |pending| pending.id),
            results: host
                .browsing_report()
                .map(|report| {
                    report
                        .results
                        .iter()
                        .map(|result| {
                            (result.kind.label().to_owned(), result.outcome.label().to_owned(), result.reason.clone())
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        daily: DailySyncRow {
            zoom_percent: host.current_zoom_percent(),
            search_engine_key: host.search_engine().key().to_string(),
            find_open: host.find_state().open,
            find_query: host.find_state().query.clone(),
            find_summary: host.find_state().summary(),
        },
        omnibox_suggestions: host
            .omnibox_suggestions()
            .iter()
            .enumerate()
            .map(|(i, s)| OmniboxSuggestionSyncRow {
                index: i as i32,
                kind: s.kind.label().to_string(),
                title: s.title.clone(),
                target: s.target.clone(),
            })
            .collect(),
        proxy_panel: ProxyPanelSyncRow {
            open: host.proxy_panel_open(),
            status: host.proxy_panel_status().to_string(),
            error: host.proxy_panel_error().to_string(),
        },
        extensions_panel: ExtensionsPanelSyncRow {
            open: host.extensions_panel_open(),
            tier: match host.ape_host().execution_tier() {
                crate::ape_host::ApeExecutionTier::Tier1InProcess => "Tier 1".to_string(),
                crate::ape_host::ApeExecutionTier::Tier2ExtensionHostProcess => "Tier 2".to_string(),
            },
            error: host.extensions_panel_error().to_string(),
            plugins: if host.extensions_panel_open() {
                host.ape_host()
                    .sdk()
                    .active_summaries()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| ApePluginSyncRow {
                        has_tab: true,
                        id: p.id,
                        version: p.active_version,
                        authorized: p.authorized,
                    })
                    .collect()
            } else {
                Vec::new()
            },
        },
        devtools_panel: DevToolsPanelSyncRow {
            open: host.devtools_panel_open(),
            domain: host.devtools_domain().to_string(),
            snapshot: host.devtools_snapshot_json().to_string(),
        },
        devtools_console: DevToolsConsoleSyncRow {
            lang: host.devtools_console_lang().as_str().to_string(),
            input: host.devtools_console_input().to_string(),
            active_is_webview: host.devtools_active_is_webview(),
        },
        devtools_entries: if host.devtools_panel_open() && host.devtools_domain() == "console" {
            host.devtools_console_entries()
                .iter()
                .map(|e| DevToolsEntrySyncRow {
                    id: e.id as i32,
                    lang: e.lang.label().to_string(),
                    input: e.input.clone(),
                    output: e.output.clone(),
                    ok: e.ok,
                    pending: e.pending_cdp_req.is_some(),
                })
                .collect()
        } else {
            Vec::new()
        },
        devtools_snippets: if host.devtools_panel_open() && host.devtools_domain() == "console" {
            host.devtools_snippets()
                .list()
                .iter()
                .map(|s| DevToolsSnippetSyncRow {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    lang: s.lang.label().to_string(),
                    match_pattern: s.match_pattern.clone(),
                    auto_run: s.auto_run,
                })
                .collect()
        } else {
            Vec::new()
        },
        devtools_snippet_match: host.devtools_snippet_match_input().to_string(),
        devtools_network_meta: DevToolsNetworkMetaSyncRow {
            filter: host.devtools_network_filter().to_string(),
            failed_only: host.devtools_network_failed_only(),
        },
        devtools_network_items: if host.devtools_panel_open() && host.devtools_domain() == "network"
        {
            host.devtools_network_entries()
                .into_iter()
                .map(|e| DevToolsNetworkItemSyncRow {
                    id: e.request_id,
                    method: e.method,
                    host: e.host,
                    url: e.url,
                    status: e.status as i32,
                    rtype: e.resource_type,
                    duration: format!("{}ms", e.duration_ms),
                    failed: e.failed,
                    error: e.error_text,
                })
                .collect()
        } else {
            Vec::new()
        },
        devtools_state_diffs: if host.devtools_panel_open() && host.devtools_domain() == "state" {
            host.devtools_state_timeline_entries()
                .into_iter()
                .map(|t| DevToolsStateDiffSyncRow {
                    seq: t.seq as i32,
                    trigger: t.trigger.clone(),
                    summary: t.diff_summary(),
                    field_count: t.field_count as i32,
                })
                .collect()
        } else {
            Vec::new()
        },
        page_tools: PageToolsSyncRow {
            in_reader_mode: host.in_reader_mode(),
            export_status: host.last_export_status().to_string(),
        },
        workspace_ux: WorkspaceUxSyncRow {
            palette_open: host.palette_open(),
            palette_query: host.palette_query().to_string(),
            split_active: host.split_view().active,
            split_summary: host.split_view().summary(),
            active_workspace: host.workspaces().active_id().to_string(),
            hibernated_count: host.hibernation().hibernated_count() as i32,
        },
        palette_items: host
            .palette_results()
            .iter()
            .enumerate()
            .map(|(i, e)| PaletteSyncRow {
                index: i as i32,
                kind: e.kind.label().to_string(),
                title: e.title.clone(),
                subtitle: e.subtitle.clone(),
            })
            .collect(),
        privacy_shield: PrivacyShieldSyncRow {
            enabled: host.privacy_shield().enabled,
            blocked: (host.privacy_shield().total_blocked
                + host.privacy_shield().total_trackers_stripped) as i32,
            badge: host.privacy_shield().badge_text(),
        },
        copilot_sidebar: CopilotSidebarSyncRow {
            open: host.copilot_open(),
            status: host.copilot_status().to_string(),
            response: host.copilot_response().to_string(),
            hitl_count: 0,
        },
        bilingual: BilingualSyncRow {
            active: host.bilingual_active(),
            status: host.bilingual_status().to_string(),
        },
        task_manager: TaskManagerSyncRow {
            open: host.task_manager_open(),
            summary: host.task_manager_snapshot().summary(),
        },
        task_rows: if host.task_manager_open() {
            host.task_manager_snapshot()
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| TaskManagerRowSync {
                    index: i as i32,
                    category: r.category.label().to_string(),
                    title: r.title.clone(),
                    status: r.status.clone(),
                    mem: crate::task_manager::format_kb(r.memory_kb),
                    can_hibernate: r.can_hibernate,
                    can_terminate: r.can_terminate,
                })
                .collect()
        } else {
            Vec::new()
        },
        vault: VaultSyncRow {
            open: host.vault_panel_open(),
            unlocked: host.vault().is_unlocked(),
            badge: host.vault_badge_text(),
            status: host.vault_status().to_string(),
            totp_preview: host.vault_totp_preview().to_string(),
            active_origin: crate::credential_vault::normalize_exact_origin(
                &host.active_tab_url_string(),
            )
            .unwrap_or_default(),
        },
        vault_entries: if host.vault_panel_open() && host.vault().is_unlocked() {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let matched = host.vault_matched_entries();
            let list = if matched.is_empty() {
                host.vault().all_summaries(now_secs)
            } else {
                matched
            };
            list.into_iter()
                .map(|e| VaultEntrySyncRow {
                    id: e.id,
                    origin: e.origin,
                    username: e.username,
                    has_totp: e.has_totp,
                    totp_rem: e.totp_remaining_secs as i32,
                })
                .collect()
        } else {
            Vec::new()
        },
        clipper: ClipperSyncRow {
            open: host.clipper_panel_open(),
            status: host.clipper_status().to_string(),
            count: host.clipper().list_clips(None).len() as i32,
            clip_mode: host.clip_mode().as_str().to_string(),
            notes_fp_status_label: host.notes_fp_status_label().to_string(),
            notes_fp_online: host.notes_fp_online(),
            download_media: host.clip_download_media(),
            auto_sync_notes: host.clip_auto_sync_notes(),
            tags_input: host.clip_tags_input().to_string(),
        },
        clips: if host.clipper_panel_open() {
            host.clipper()
                .list_clips(None)
                .into_iter()
                .map(|c| {
                    let img_n = c
                        .media
                        .iter()
                        .filter(|m| m.kind == crate::web_clipper::ClipMediaKind::Image)
                        .count();
                    let vid_n = c
                        .media
                        .iter()
                        .filter(|m| m.kind == crate::web_clipper::ClipMediaKind::Video)
                        .count();
                    let media_badge = match (img_n, vid_n) {
                        (0, 0) => "纯文".to_string(),
                        (i, 0) => format!("{i}图"),
                        (0, v) => format!("{v}视频"),
                        (i, v) => format!("{i}图{v}视频"),
                    };
                    ClipSyncRow {
                        id: c.clip_id,
                        title: c.title,
                        domain: c.domain,
                        highlights: c.highlights.len() as i32,
                        synced: c.notes_receipt.as_ref().is_some_and(|r| r.ok),
                        media_badge,
                        mode_label: c.clip_mode.label_zh().to_string(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        },
        top_sites: if show_start || show_history {
            host.top_sites(8)
                .into_iter()
                .map(|s| {
                    let visuals = crate::top_site_visuals::resolve_visuals(
                        host.config_root(),
                        &s.title,
                        &s.address,
                    );
                    TopSiteSyncRow {
                        title: s.title,
                        address: s.address,
                        domain: visuals.domain,
                        visits: s.visit_count as i32,
                        pinned: s.pinned,
                        preview_src: visuals.preview_src,
                        icon_src: visuals.icon_src,
                    }
                })
                .collect()
        } else {
            Vec::new()
        },
        top_sites_hidden_count: host.dismissed_top_sites_count() as i32,
        top_sites_visual_epoch: host.top_sites_visual_epoch(),
        show_start,
        tab_search: TabSearchSyncRow {
            open: host.tab_search_open(),
            query: host.tab_search_query().to_string(),
            open_count: if host.tab_search_open() {
                host.tab_search_open_tabs().len() as i32
            } else {
                0
            },
            closed_count: if host.tab_search_open() {
                host.tab_search_closed_tabs(8).len() as i32
            } else {
                0
            },
        },
        tab_search_items: if host.tab_search_open() {
            let mut items = Vec::new();
            for (idx, title, addr, active) in host.tab_search_open_tabs() {
                items.push(TabSearchItemSyncRow {
                    index: idx as i32,
                    title,
                    address: addr,
                    active,
                    closed: false,
                });
            }
            for (recent_idx, title, addr) in host.tab_search_closed_tabs(8) {
                items.push(TabSearchItemSyncRow {
                    index: recent_idx as i32,
                    title,
                    address: addr,
                    active: false,
                    closed: true,
                });
            }
            items
        } else {
            Vec::new()
        },
        tab_groups,
        tab_ui,
        settings_core: {
            let r = host.redacted_settings();
            SettingsCoreSyncRow {
                visible: show_settings,
                theme: r.theme.as_str().to_string(),
                search_engine: r.default_search_engine,
                bilingual_lang: r.bilingual_target_lang,
                https_only: r.https_only,
                shield_enabled: r.privacy_shield_enabled,
                vault_timeout: r.vault_auto_lock_secs as i32,
                status: host.settings_status().to_string(),
            }
        },
        settings_ai: {
            let r = host.redacted_settings();
            SettingsAiSyncRow {
                ai_url: r.ai_base_url,
                ai_model: r.ai_model,
                ai_key_configured: r.ai_api_key_configured,
                ai_key_hint: r.ai_api_key_hint,
                notes_url: r.notes_fp_url,
                download_dir: r.download_dir,
            }
        },
        window_chrome: WindowChromeSyncRow {
            in_private: host.is_in_private(),
            fullscreen: host.is_fullscreen(),
        },
        login_prompt: LoginPromptSyncRow {
            visible: host.login_prompt_visible(),
            origin: host.login_prompt_origin().to_string(),
            matched_count: host.login_prompt_matched_count() as i32,
            vault_locked: !host.vault().is_unlocked(),
        },
        vault_save: match host.pending_credential_save_for_active_tab() {
            Some(p) => VaultSaveSyncRow {
                visible: true,
                origin: p.origin.clone(),
                username: p.username.clone(),
                is_update: p.is_update,
                locked: host.vault_save_requires_master_password(),
                error: host.vault_save_error().to_string(),
            },
            None => VaultSaveSyncRow {
                visible: false,
                origin: String::new(),
                username: String::new(),
                is_update: false,
                locked: host.vault_save_requires_master_password(),
                error: String::new(),
            },
        },
        loading_view: {
            const SPINNER: [&str; 4] = ["⠋", "⠙", "⠹", "⠸"];
            let frame = SPINNER[(host.tick_no() / 2) % SPINNER.len()];
            let dots = match (host.tick_no() / 4) % 3 {
                0 => ".",
                1 => "..",
                _ => "...",
            };
            LoadingViewSyncRow {
                visible: show_loading_page,
                target_url: display_addr,
                label: format!("{frame} 正在加载页面{dots}"),
                suppress_pending_banner: active_is_webview,
            }
        },
        proxy_quick: ProxyQuickSyncRow {
            enabled: host.proxy_enabled(),
            badge: host.proxy_badge(),
            endpoint_hint: host.proxy_configured_host_port(),
        },
        zero_omega: {
            let (current_host, current_route) = host.omega_current_host_and_route();
            ZeroOmegaSyncRow {
                plugin_active: host.zero_omega_plugin_installed(),
                active_profile: host.zero_omega().active_profile().to_string(),
                profile_count: host.zero_omega().profile_count() as i32,
                popup_open: host.omega_popup_open(),
                current_host,
                current_route,
                default_profile: host.zero_omega().switch_default_profile("auto_switch"),
                feedback: host.omega_feedback().to_string(),
            }
        },
        zero_omega_extras: {
            let (has_rulelist, rulelist_summary, rulelist_url) =
                match host.zero_omega().rule_list_summary("gfwlist") {
                    Some((total, white, src_url, _)) => (
                        true,
                        format!("已加载 {total} 条（含白名单 {white} 条）"),
                        src_url,
                    ),
                    None => (false, "未导入规则集".to_string(), String::new()),
                };
            ZeroOmegaExtrasSyncRow {
                has_rulelist,
                rulelist_summary,
                rulelist_url,
                test_result: host.omega_test_result().to_string(),
                failure_web_host: host.active_tab_failed_web_host().unwrap_or_default(),
            }
        },
        omega_rules: if (show_settings && host.settings_section() == "proxy")
            || host.omega_popup_open()
        {
            host.zero_omega()
                .switch_rules("auto_switch")
                .into_iter()
                .enumerate()
                .map(|(i, r)| OmegaRuleSyncRow {
                    index: i as i32,
                    kind_label: r.condition.condition_kind_label().to_string(),
                    pattern: r.condition.condition_pattern().to_string(),
                    target: r.profile_name,
                })
                .collect()
        } else {
            Vec::new()
        },
        zero_omega_failed: ZeroOmegaFailedSyncRow {
            failed_view: host.omega_popup_failed_view(),
            domain_count: host.active_tab_failed_domain_count() as i32,
            total_count: host.active_tab_failed_resource_total() as i32,
        },
        omega_failed_items: if host.omega_popup_open()
            || (host.active_tab_failed_domain_count() > 0 && host.omega_popup_failed_view())
        {
            host.active_tab_failed_resources()
                .into_iter()
                .map(|i| OmegaFailedDomainSyncRow {
                    pattern: i.pattern,
                    count: i.count as i32,
                    last_error: i.last_error,
                    selected: i.selected,
                })
                .collect()
        } else {
            Vec::new()
        },
        settings_section: host.settings_section().to_string(),
    }
}

fn state_int(states: &[(String, AceStateValue)], name: &str) -> Option<i32> {
    states.iter().find_map(|(k, v)| match (k == name, v) {
        (true, AceStateValue::Int(i)) => Some(*i),
        _ => None,
    })
}

fn state_str(states: &[(String, AceStateValue)], name: &str) -> String {
    states
        .iter()
        .find_map(|(k, v)| match (k == name, v) {
            (true, AceStateValue::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

impl AutoShellRuntime {
    pub fn new() -> Result<Self, String> {
        // Both paths compile the static embedded `.at` sources in LazyStartup mode.
        // Cache the extracted bind map once per process and overlap lazy metadata
        // extraction with lazy engine construction to keep startup cheap.
        static SHORTCUTS_CACHE: OnceLock<BTreeMap<String, String>> = OnceLock::new();
        let units = package_units();
        let (shortcuts, engine_res) = if let Some(cached) = SHORTCUTS_CACHE.get() {
            (
                Ok(cached.clone()),
                PackageStateEngine::new(units, "app::main", LegacyWidgetAlias::Accept),
            )
        } else {
            let shortcut_units = units.clone();
            std::thread::scope(|s| {
                let handle = s.spawn(|| extract_shortcuts(&shortcut_units));
                let engine = PackageStateEngine::new(units, "app::main", LegacyWidgetAlias::Accept);
                let shortcuts = handle
                    .join()
                    .map_err(|_| "shortcut extraction thread panicked".to_string())
                    .and_then(|res| res);
                (shortcuts, engine)
            })
        };
        let shortcuts = shortcuts?;
        let _ = SHORTCUTS_CACHE.set(shortcuts.clone());
        let mut engine = engine_res?;
        engine.mount(SHELL_INSTANCE_ID, Vec::new())?;
        Ok(Self {
            engine,
            shortcuts,
            source_sha256: sha256_hex(FRONT_APP_AT),
            types_sha256: sha256_hex(FRONT_TYPES_AT),
            last_sync: None,
            last_cmd_seq: 0,
            last_focus_seq: 0,
            pending_focus: false,
            ace_dispatches: 0,
            host_commands: 0,
            pending_vault_origin: String::new(),
            pending_vault_user: String::new(),
            pending_vault_pass: String::new(),
            pending_vault_totp: String::new(),
            pending_hl_quote: String::new(),
            pending_hl_note: String::new(),
            pending_setting_ai_url: None,
            pending_setting_ai_model: None,
            pending_setting_ai_key: None,
            pending_setting_notes_url: None,
            pending_setting_download_dir: None,
            pending_start_query: String::new(),
            pending_top_site_origin: None,
            pending_top_site_title: String::new(),
            pending_top_site_url: String::new(),
            pending_omega_pattern: String::new(),
            pending_omega_cond_type: "HostWildcardCondition".to_string(),
            pending_omega_test_url: String::new(),
            pending_omega_rulelist_url: String::new(),
            pending_omega_rulelist_input: String::new(),
            pending_omega_bak_input: String::new(),
        })
    }

    pub fn from_host(host: &AutoscapeHost, narrow: bool) -> Result<Self, String> {
        let mut rt = Self::new()?;
        rt.sync_from_host(host, narrow)?;
        Ok(rt)
    }

    pub fn shortcuts(&self) -> &BTreeMap<String, String> {
        &self.shortcuts
    }

    pub fn source_sha256(&self) -> &str {
        &self.source_sha256
    }

    pub fn frame(&self) -> Option<Arc<PackageFrame>> {
        self.engine.package_frame(SHELL_INSTANCE_ID)
    }

    pub fn revision(&self) -> u64 {
        self.frame().map_or(0, |f| f.revision)
    }

    pub fn ace_dispatches(&self) -> u64 {
        self.ace_dispatches
    }

    pub fn host_commands(&self) -> u64 {
        self.host_commands
    }

    pub fn states(&self) -> Vec<(String, AceStateValue)> {
        self.engine.read_all(SHELL_INSTANCE_ID).unwrap_or_default()
    }

    pub fn take_focus_pending(&mut self) -> bool {
        let pending = self.pending_focus;
        self.pending_focus = false;
        pending
    }

    pub fn sync_from_host(&mut self, host: &AutoscapeHost, narrow: bool) -> Result<(), String> {
        let snap = snapshot_from_host(host, narrow);
        let prev = self.last_sync.as_ref();

        if prev.is_none_or(|p| p.tabs != snap.tabs) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearTabs")?;
            for t in &snap.tabs {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushTab",
                    &[
                        AceStateValue::Int(t.index),
                        AceStateValue::Int(t.id),
                        AceStateValue::Str(t.title.clone()),
                        AceStateValue::Str(t.display_title.clone()),
                        AceStateValue::Bool(t.active),
                        AceStateValue::Bool(t.pending),
                        AceStateValue::Bool(t.pinned),
                        AceStateValue::Str(t.group_id.clone()),
                        AceStateValue::Str(t.group_name.clone()),
                        AceStateValue::Str(t.group_color.clone()),
                        AceStateValue::Bool(t.group_collapsed),
                        AceStateValue::Bool(t.is_group_first),
                        AceStateValue::Int(t.group_count),
                        AceStateValue::Bool(t.dragging),
                        AceStateValue::Str(t.row_style.clone()),
                        AceStateValue::Str(t.grip_style.clone()),
                        AceStateValue::Str(t.pill_style.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.tab_groups != snap.tab_groups) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearTabGroups")?;
            for g in &snap.tab_groups {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushTabGroup",
                    &[
                        AceStateValue::Str(g.id.clone()),
                        AceStateValue::Str(g.name.clone()),
                        AceStateValue::Str(g.color.clone()),
                        AceStateValue::Bool(g.collapsed),
                        AceStateValue::Int(g.count),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.tab_ui != snap.tab_ui) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncTabUi",
                &[
                    AceStateValue::Bool(snap.tab_ui.tab_menu_open),
                    AceStateValue::Int(snap.tab_ui.tab_menu_index),
                    AceStateValue::Str(snap.tab_ui.tab_menu_title.clone()),
                    AceStateValue::Str(snap.tab_ui.tab_menu_group_id.clone()),
                    AceStateValue::Bool(snap.tab_ui.group_editor_open),
                    AceStateValue::Str(snap.tab_ui.group_editor_id.clone()),
                    AceStateValue::Str(snap.tab_ui.group_editor_name.clone()),
                    AceStateValue::Str(snap.tab_ui.group_editor_color.clone()),
                    AceStateValue::Bool(snap.tab_ui.tab_dragging),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.bookmarks != snap.bookmarks) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearBookmarks")?;
            for b in &snap.bookmarks {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushBookmark",
                    &[
                        AceStateValue::Int(b.index),
                        AceStateValue::Str(b.title.clone()),
                        AceStateValue::Str(b.address.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.catalog != snap.catalog) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearCatalog")?;
            for c in &snap.catalog {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushCatalog",
                    &[
                        AceStateValue::Str(c.identity.clone()),
                        AceStateValue::Str(c.title.clone()),
                        AceStateValue::Str(c.meta.clone()),
                        AceStateValue::Str(c.canonical.clone()),
                        AceStateValue::Str(c.summary.clone()),
                        AceStateValue::Bool(c.has_tutorial),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.sources != snap.sources) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearSources")?;
            for s in &snap.sources {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushSource",
                    &[
                        AceStateValue::Str(s.identity.clone()),
                        AceStateValue::Int(s.index),
                        AceStateValue::Str(s.button_label.clone()),
                    ],
                )?;
            }
        }

        let tab_switched = prev.is_some_and(|p| {
            p.nav.active_tab != snap.nav.active_tab
                || p.nav.committed_addr != snap.nav.committed_addr
        });
        if prev.is_none_or(|p| p.nav != snap.nav) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncNav",
                &[
                    AceStateValue::Int(snap.nav.active_tab),
                    AceStateValue::Str(snap.nav.committed_addr.clone()),
                    AceStateValue::Bool(snap.nav.pending),
                    AceStateValue::Str(snap.nav.failure_text.clone()),
                    AceStateValue::Str(snap.nav.status_line.clone()),
                    AceStateValue::Bool(tab_switched),
                    AceStateValue::Bool(snap.nav.can_go_back),
                    AceStateValue::Bool(snap.nav.can_go_forward),
                    AceStateValue::Str(snap.nav.address_scheme.clone()),
                    AceStateValue::Bool(snap.nav.address_focused),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.chrome != snap.chrome) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncChrome",
                &[
                    AceStateValue::Bool(snap.chrome.narrow),
                    AceStateValue::Bool(snap.chrome.show_bar),
                    AceStateValue::Bool(snap.chrome.panel_open),
                    AceStateValue::Str(snap.chrome.open_menu.clone()),
                    AceStateValue::Str(snap.chrome.hover_hint.clone()),
                    AceStateValue::Str(snap.chrome.preview_error.clone()),
                    AceStateValue::Bool(snap.chrome.custom_titlebar),
                    AceStateValue::Bool(snap.chrome.window_maximized),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.viewport != snap.viewport) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncViewport",
                &[
                    AceStateValue::Bool(snap.viewport.show_outlet),
                    AceStateValue::Bool(snap.viewport.show_gallery),
                    AceStateValue::Str(snap.viewport.catalog_filter.clone()),
                    AceStateValue::Str(snap.viewport.address_fallback.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.show_start != snap.show_start) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncStartPage",
                &[AceStateValue::Bool(snap.show_start)],
            )?;
        }

        if prev.is_none_or(|p| p.recovery != snap.recovery) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncRecovery",
                &[
                    AceStateValue::Bool(snap.recovery.visible),
                    AceStateValue::Bool(snap.recovery.crashed),
                    AceStateValue::Str(snap.recovery.summary.clone()),
                ],
            )?;
        }

        let history_changed = prev.is_none_or(|p| p.history != snap.history);
        let temp_hide_history = history_changed
            && snap.history.len() > 10
            && prev.is_some_and(|p| p.history_state.visible);
        if temp_hide_history {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncHistory",
                &[
                    AceStateValue::Bool(false),
                    AceStateValue::Str(snap.history_state.filter.clone()),
                    AceStateValue::Bool(snap.history_state.has_more),
                    AceStateValue::Bool(snap.history_state.clear_confirm),
                ],
            )?;
        }
        if history_changed {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearHistoryItems")?;
            for h in &snap.history {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushHistoryItem",
                    &[
                        AceStateValue::Int(h.id),
                        AceStateValue::Str(h.title.clone()),
                        AceStateValue::Str(h.address.clone()),
                        AceStateValue::Str(h.display.clone()),
                        AceStateValue::Str(h.visited.clone()),
                    ],
                )?;
            }
        }

        if temp_hide_history || prev.is_none_or(|p| p.history_state != snap.history_state) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncHistory",
                &[
                    AceStateValue::Bool(snap.history_state.visible),
                    AceStateValue::Str(snap.history_state.filter.clone()),
                    AceStateValue::Bool(snap.history_state.has_more),
                    AceStateValue::Bool(snap.history_state.clear_confirm),
                ],
            )?;
        }

        let browsing = &snap.browsing_data;
        if prev.is_none_or(|previous| previous.browsing_data != *browsing) {
            let pending = browsing.pending;
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncBrowsingData",
                &[
                    AceStateValue::Bool(browsing.available),
                    AceStateValue::Bool(browsing.open),
                    AceStateValue::Str(browsing.site.clone()),
                    AceStateValue::Str(browsing.error.clone()),
                    AceStateValue::Str(pending.map_or_else(String::new, |kind| kind.command().to_owned())),
                    AceStateValue::Int(browsing.pending_id),
                ],
            )?;
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearBrowsingResults")?;
            for (kind, outcome, reason) in &browsing.results {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushBrowsingResult",
                    &[
                        AceStateValue::Str(kind.clone()),
                        AceStateValue::Str(outcome.clone()),
                        AceStateValue::Str(reason.clone()),
                    ],
                )?;
            }
        }

        let site = &snap.site_permissions;
        if prev.is_none_or(|previous| previous.site_permissions != *site) {
            let prompt = site.inline_prompt.as_ref();
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncSitePermissions",
                &[
                    AceStateValue::Bool(site.available),
                    AceStateValue::Bool(site.open),
                    AceStateValue::Int(prompt.map_or(0, |p| p.id)),
                    AceStateValue::Str(prompt.map_or_else(String::new, |p| p.key.origin.clone())),
                    AceStateValue::Str(prompt.map_or("", |p| p.key.kind.label()).to_string()),
                    AceStateValue::Str(site.error.clone()),
                ],
            )?;
            if prev.is_none_or(|previous| previous.site_permissions.rules != site.rules) {
                self.engine.dispatch(SHELL_INSTANCE_ID, "ClearSitePermissionItems")?;
                for rule in &site.rules {
                    self.engine.dispatch_with_args(
                        SHELL_INSTANCE_ID,
                        "PushSitePermissionItem",
                        &[
                            AceStateValue::Str(rule.key.origin.clone()),
                            AceStateValue::Int(rule.key.kind.number()),
                            AceStateValue::Str(rule.key.kind.label().to_string()),
                            AceStateValue::Str(rule.decision.label().to_string()),
                        ],
                    )?;
                }
            }
        }

        if prev.is_none_or(|p| p.downloads != snap.downloads) {
            let panel = &snap.downloads.panel;
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDownloads",
                &[
                    AceStateValue::Bool(panel.available),
                    AceStateValue::Bool(panel.open),
                    AceStateValue::Bool(snap.downloads.inline_open),
                    AceStateValue::Bool(panel.active()),
                    AceStateValue::Bool(panel.unread),
                    AceStateValue::Str(panel.error.clone()),
                ],
            )?;
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearDownloadTasks")?;
            for (index, task) in panel.tasks.iter().enumerate() {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushDownloadTask",
                    &[
                        AceStateValue::Int(index as i32),
                        AceStateValue::Str(task.file_name()),
                        AceStateValue::Str(task.label().to_owned()),
                        AceStateValue::Str(crate::downloads::progress_label(task)),
                        AceStateValue::Str(crate::downloads::progress_bar_style(task)),
                        AceStateValue::Bool(task.in_progress()),
                        AceStateValue::Bool(task.can_resume()),
                        AceStateValue::Bool(!task.is_final()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.daily != snap.daily) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDaily",
                &[
                    AceStateValue::Int(snap.daily.zoom_percent),
                    AceStateValue::Str(snap.daily.search_engine_key.clone()),
                    AceStateValue::Bool(snap.daily.find_open),
                    AceStateValue::Str(snap.daily.find_query.clone()),
                    AceStateValue::Str(snap.daily.find_summary.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.omnibox_suggestions != snap.omnibox_suggestions) {
            self.engine
                .dispatch(SHELL_INSTANCE_ID, "ClearOmniboxSuggestions")?;
            for s in &snap.omnibox_suggestions {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushOmniboxSuggestion",
                    &[
                        AceStateValue::Int(s.index),
                        AceStateValue::Str(s.kind.clone()),
                        AceStateValue::Str(s.title.clone()),
                        AceStateValue::Str(s.target.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.proxy_panel != snap.proxy_panel) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncProxyPanel",
                &[
                    AceStateValue::Bool(snap.proxy_panel.open),
                    AceStateValue::Str(snap.proxy_panel.status.clone()),
                    AceStateValue::Str(snap.proxy_panel.error.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.extensions_panel != snap.extensions_panel) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncExtensionsPanel",
                &[
                    AceStateValue::Bool(snap.extensions_panel.open),
                    AceStateValue::Str(snap.extensions_panel.tier.clone()),
                    AceStateValue::Str(snap.extensions_panel.error.clone()),
                ],
            )?;
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearApePlugins")?;
            for plug in &snap.extensions_panel.plugins {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushApePlugin",
                    &[
                        AceStateValue::Str(plug.id.clone()),
                        AceStateValue::Str(plug.version.clone()),
                        AceStateValue::Bool(plug.authorized),
                        AceStateValue::Bool(plug.has_tab),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.devtools_panel != snap.devtools_panel) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDevToolsPanel",
                &[
                    AceStateValue::Bool(snap.devtools_panel.open),
                    AceStateValue::Str(snap.devtools_panel.domain.clone()),
                    AceStateValue::Str(snap.devtools_panel.snapshot.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.devtools_console != snap.devtools_console) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDevToolsConsole",
                &[
                    AceStateValue::Str(snap.devtools_console.lang.clone()),
                    AceStateValue::Str(snap.devtools_console.input.clone()),
                    AceStateValue::Bool(snap.devtools_console.active_is_webview),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.devtools_entries != snap.devtools_entries) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearDevToolsEntries", &[])?;
            for e in &snap.devtools_entries {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushDevToolsEntry",
                    &[
                        AceStateValue::Int(e.id),
                        AceStateValue::Str(e.lang.clone()),
                        AceStateValue::Str(e.input.clone()),
                        AceStateValue::Str(e.output.clone()),
                        AceStateValue::Bool(e.ok),
                        AceStateValue::Bool(e.pending),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.devtools_snippet_match != snap.devtools_snippet_match) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDevToolsSnippetMatch",
                &[AceStateValue::Str(snap.devtools_snippet_match.clone())],
            )?;
        }

        if prev.is_none_or(|p| p.devtools_snippets != snap.devtools_snippets) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearDevToolsSnippets", &[])?;
            for s in &snap.devtools_snippets {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushDevToolsSnippet",
                    &[
                        AceStateValue::Str(s.id.clone()),
                        AceStateValue::Str(s.name.clone()),
                        AceStateValue::Str(s.lang.clone()),
                        AceStateValue::Str(s.match_pattern.clone()),
                        AceStateValue::Bool(s.auto_run),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.devtools_network_meta != snap.devtools_network_meta) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncDevToolsNetworkMeta",
                &[
                    AceStateValue::Str(snap.devtools_network_meta.filter.clone()),
                    AceStateValue::Bool(snap.devtools_network_meta.failed_only),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.devtools_network_items != snap.devtools_network_items) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearDevToolsNetworkItems", &[])?;
            for n in &snap.devtools_network_items {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushDevToolsNetworkItem",
                    &[
                        AceStateValue::Str(n.id.clone()),
                        AceStateValue::Str(n.method.clone()),
                        AceStateValue::Str(n.host.clone()),
                        AceStateValue::Str(n.url.clone()),
                        AceStateValue::Int(n.status),
                        AceStateValue::Str(n.rtype.clone()),
                        AceStateValue::Str(n.duration.clone()),
                        AceStateValue::Bool(n.failed),
                        AceStateValue::Str(n.error.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.devtools_state_diffs != snap.devtools_state_diffs) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearDevToolsStateDiffs", &[])?;
            for d in &snap.devtools_state_diffs {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushDevToolsStateDiff",
                    &[
                        AceStateValue::Int(d.seq),
                        AceStateValue::Str(d.trigger.clone()),
                        AceStateValue::Str(d.summary.clone()),
                        AceStateValue::Int(d.field_count),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.page_tools != snap.page_tools) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncPageTools",
                &[
                    AceStateValue::Bool(snap.page_tools.in_reader_mode),
                    AceStateValue::Str(snap.page_tools.export_status.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.workspace_ux != snap.workspace_ux) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncWorkspaceUx",
                &[
                    AceStateValue::Bool(snap.workspace_ux.palette_open),
                    AceStateValue::Str(snap.workspace_ux.palette_query.clone()),
                    AceStateValue::Bool(snap.workspace_ux.split_active),
                    AceStateValue::Str(snap.workspace_ux.split_summary.clone()),
                    AceStateValue::Str(snap.workspace_ux.active_workspace.clone()),
                    AceStateValue::Int(snap.workspace_ux.hibernated_count),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.palette_items != snap.palette_items) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearPaletteItems", &[])?;
            for item in &snap.palette_items {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushPaletteItem",
                    &[
                        AceStateValue::Int(item.index),
                        AceStateValue::Str(item.kind.clone()),
                        AceStateValue::Str(item.title.clone()),
                        AceStateValue::Str(item.subtitle.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.privacy_shield != snap.privacy_shield) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncPrivacyShield",
                &[
                    AceStateValue::Bool(snap.privacy_shield.enabled),
                    AceStateValue::Int(snap.privacy_shield.blocked),
                    AceStateValue::Str(snap.privacy_shield.badge.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.copilot_sidebar != snap.copilot_sidebar) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncCopilotSidebar",
                &[
                    AceStateValue::Bool(snap.copilot_sidebar.open),
                    AceStateValue::Str(snap.copilot_sidebar.status.clone()),
                    AceStateValue::Str(snap.copilot_sidebar.response.clone()),
                    AceStateValue::Int(snap.copilot_sidebar.hitl_count),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.bilingual != snap.bilingual) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncBilingualTranslate",
                &[
                    AceStateValue::Bool(snap.bilingual.active),
                    AceStateValue::Str(snap.bilingual.status.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.task_manager != snap.task_manager) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncTaskManager",
                &[
                    AceStateValue::Bool(snap.task_manager.open),
                    AceStateValue::Str(snap.task_manager.summary.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.task_rows != snap.task_rows) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearTaskRows", &[])?;
            for row in &snap.task_rows {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushTaskRow",
                    &[
                        AceStateValue::Int(row.index),
                        AceStateValue::Str(row.category.clone()),
                        AceStateValue::Str(row.title.clone()),
                        AceStateValue::Str(row.status.clone()),
                        AceStateValue::Str(row.mem.clone()),
                        AceStateValue::Bool(row.can_hibernate),
                        AceStateValue::Bool(row.can_terminate),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.vault != snap.vault) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncVault",
                &[
                    AceStateValue::Bool(snap.vault.open),
                    AceStateValue::Bool(snap.vault.unlocked),
                    AceStateValue::Str(snap.vault.badge.clone()),
                    AceStateValue::Str(snap.vault.status.clone()),
                    AceStateValue::Str(snap.vault.totp_preview.clone()),
                    AceStateValue::Str(snap.vault.active_origin.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.vault_entries != snap.vault_entries) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearVaultEntries", &[])?;
            for e in &snap.vault_entries {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushVaultEntry",
                    &[
                        AceStateValue::Str(e.id.clone()),
                        AceStateValue::Str(e.origin.clone()),
                        AceStateValue::Str(e.username.clone()),
                        AceStateValue::Bool(e.has_totp),
                        AceStateValue::Int(e.totp_rem),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.clipper != snap.clipper) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncClipperRich",
                &[
                    AceStateValue::Bool(snap.clipper.open),
                    AceStateValue::Str(snap.clipper.status.clone()),
                    AceStateValue::Int(snap.clipper.count),
                    AceStateValue::Str(snap.clipper.clip_mode.clone()),
                    AceStateValue::Str(snap.clipper.notes_fp_status_label.clone()),
                    AceStateValue::Bool(snap.clipper.notes_fp_online),
                    AceStateValue::Bool(snap.clipper.download_media),
                    AceStateValue::Bool(snap.clipper.auto_sync_notes),
                    AceStateValue::Str(snap.clipper.tags_input.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.clips != snap.clips) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearClips", &[])?;
            for c in &snap.clips {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushClip",
                    &[
                        AceStateValue::Str(c.id.clone()),
                        AceStateValue::Str(c.title.clone()),
                        AceStateValue::Str(c.domain.clone()),
                        AceStateValue::Int(c.highlights),
                        AceStateValue::Bool(c.synced),
                        AceStateValue::Str(c.media_badge.clone()),
                        AceStateValue::Str(c.mode_label.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.top_sites_hidden_count != snap.top_sites_hidden_count) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncTopSitesMeta",
                &[AceStateValue::Int(snap.top_sites_hidden_count)],
            )?;
        }

        if prev.is_none_or(|p| {
            p.top_sites != snap.top_sites
                || p.top_sites_visual_epoch != snap.top_sites_visual_epoch
        }) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearTopSites", &[])?;
            for s in &snap.top_sites {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushTopSite",
                    &[
                        AceStateValue::Str(s.title.clone()),
                        AceStateValue::Str(s.address.clone()),
                        AceStateValue::Str(s.domain.clone()),
                        AceStateValue::Int(s.visits),
                        AceStateValue::Bool(s.pinned),
                        AceStateValue::Str(s.preview_src.clone()),
                        AceStateValue::Str(s.icon_src.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.tab_search != snap.tab_search) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncTabSearch",
                &[
                    AceStateValue::Bool(snap.tab_search.open),
                    AceStateValue::Str(snap.tab_search.query.clone()),
                    AceStateValue::Int(snap.tab_search.open_count),
                    AceStateValue::Int(snap.tab_search.closed_count),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.tab_search_items != snap.tab_search_items) {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, "ClearTabSearchItems", &[])?;
            for item in &snap.tab_search_items {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushTabSearchItem",
                    &[
                        AceStateValue::Int(item.index),
                        AceStateValue::Str(item.title.clone()),
                        AceStateValue::Str(item.address.clone()),
                        AceStateValue::Bool(item.active),
                        AceStateValue::Bool(item.closed),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.settings_core != snap.settings_core) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncSettingsCore",
                &[
                    AceStateValue::Bool(snap.settings_core.visible),
                    AceStateValue::Str(snap.settings_core.theme.clone()),
                    AceStateValue::Str(snap.settings_core.search_engine.clone()),
                    AceStateValue::Str(snap.settings_core.bilingual_lang.clone()),
                    AceStateValue::Bool(snap.settings_core.https_only),
                    AceStateValue::Bool(snap.settings_core.shield_enabled),
                    AceStateValue::Int(snap.settings_core.vault_timeout),
                    AceStateValue::Str(snap.settings_core.status.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.settings_ai != snap.settings_ai) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncSettingsAi",
                &[
                    AceStateValue::Str(snap.settings_ai.ai_url.clone()),
                    AceStateValue::Str(snap.settings_ai.ai_model.clone()),
                    AceStateValue::Bool(snap.settings_ai.ai_key_configured),
                    AceStateValue::Str(snap.settings_ai.ai_key_hint.clone()),
                    AceStateValue::Str(snap.settings_ai.notes_url.clone()),
                    AceStateValue::Str(snap.settings_ai.download_dir.clone()),
                    AceStateValue::Str(String::new()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.window_chrome != snap.window_chrome) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncWindowChrome",
                &[
                    AceStateValue::Bool(snap.window_chrome.in_private),
                    AceStateValue::Bool(snap.window_chrome.fullscreen),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.login_prompt != snap.login_prompt) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncLoginPrompt",
                &[
                    AceStateValue::Bool(snap.login_prompt.visible),
                    AceStateValue::Str(snap.login_prompt.origin.clone()),
                    AceStateValue::Int(snap.login_prompt.matched_count),
                    AceStateValue::Bool(snap.login_prompt.vault_locked),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.vault_save != snap.vault_save) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncVaultSave",
                &[
                    AceStateValue::Bool(snap.vault_save.visible),
                    AceStateValue::Str(snap.vault_save.origin.clone()),
                    AceStateValue::Str(snap.vault_save.username.clone()),
                    AceStateValue::Bool(snap.vault_save.is_update),
                    AceStateValue::Bool(snap.vault_save.locked),
                    AceStateValue::Str(snap.vault_save.error.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.loading_view != snap.loading_view) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncLoadingView",
                &[
                    AceStateValue::Bool(snap.loading_view.visible),
                    AceStateValue::Str(snap.loading_view.target_url.clone()),
                    AceStateValue::Str(snap.loading_view.label.clone()),
                    AceStateValue::Bool(snap.loading_view.suppress_pending_banner),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.proxy_quick != snap.proxy_quick) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncProxyQuick",
                &[
                    AceStateValue::Bool(snap.proxy_quick.enabled),
                    AceStateValue::Str(snap.proxy_quick.badge.clone()),
                    AceStateValue::Str(snap.proxy_quick.endpoint_hint.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.zero_omega != snap.zero_omega) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncZeroOmega",
                &[
                    AceStateValue::Bool(snap.zero_omega.plugin_active),
                    AceStateValue::Str(snap.zero_omega.active_profile.clone()),
                    AceStateValue::Int(snap.zero_omega.profile_count),
                    AceStateValue::Bool(snap.zero_omega.popup_open),
                    AceStateValue::Str(snap.zero_omega.current_host.clone()),
                    AceStateValue::Str(snap.zero_omega.current_route.clone()),
                    AceStateValue::Str(snap.zero_omega.default_profile.clone()),
                    AceStateValue::Str(snap.zero_omega.feedback.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.zero_omega_extras != snap.zero_omega_extras) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncZeroOmegaExtras",
                &[
                    AceStateValue::Bool(snap.zero_omega_extras.has_rulelist),
                    AceStateValue::Str(snap.zero_omega_extras.rulelist_summary.clone()),
                    AceStateValue::Str(snap.zero_omega_extras.rulelist_url.clone()),
                    AceStateValue::Str(snap.zero_omega_extras.test_result.clone()),
                    AceStateValue::Str(snap.zero_omega_extras.failure_web_host.clone()),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.omega_rules != snap.omega_rules) {
            self.engine.dispatch(SHELL_INSTANCE_ID, "ClearOmegaRules")?;
            for r in &snap.omega_rules {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushOmegaRule",
                    &[
                        AceStateValue::Int(r.index),
                        AceStateValue::Str(r.kind_label.clone()),
                        AceStateValue::Str(r.pattern.clone()),
                        AceStateValue::Str(r.target.clone()),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.zero_omega_failed != snap.zero_omega_failed) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncZeroOmegaFailed",
                &[
                    AceStateValue::Bool(snap.zero_omega_failed.failed_view),
                    AceStateValue::Int(snap.zero_omega_failed.domain_count),
                    AceStateValue::Int(snap.zero_omega_failed.total_count),
                ],
            )?;
        }

        if prev.is_none_or(|p| p.omega_failed_items != snap.omega_failed_items) {
            self.engine
                .dispatch(SHELL_INSTANCE_ID, "ClearOmegaFailedItems")?;
            for item in &snap.omega_failed_items {
                self.engine.dispatch_with_args(
                    SHELL_INSTANCE_ID,
                    "PushOmegaFailedItem",
                    &[
                        AceStateValue::Str(item.pattern.clone()),
                        AceStateValue::Int(item.count),
                        AceStateValue::Str(item.last_error.clone()),
                        AceStateValue::Bool(item.selected),
                    ],
                )?;
            }
        }

        if prev.is_none_or(|p| p.settings_section != snap.settings_section) {
            self.engine.dispatch_with_args(
                SHELL_INSTANCE_ID,
                "SyncSettingsSection",
                &[AceStateValue::Str(snap.settings_section.clone())],
            )?;
        }

        self.last_sync = Some(snap);
        Ok(())
    }

    pub fn dispatch_ui_event(
        &mut self,
        host: &mut AutoscapeHost,
        narrow: bool,
        expected_revision: Option<u64>,
        message: &str,
        args: &[AceStateValue],
    ) -> Result<(), String> {
        if let Some(expected) = expected_revision {
            let current = self.revision();
            if expected != current {
                return Err(format!(
                    "auto-shell stale frame revision {expected} != current {current}"
                ));
            }
        }
        let outcome = if args.is_empty() {
            self.engine.dispatch(SHELL_INSTANCE_ID, message)?
        } else {
            self.engine
                .dispatch_with_args(SHELL_INSTANCE_ID, message, args)?
        };
        self.ace_dispatches += 1;

        let states = match outcome {
            DispatchOutcome::Delivered(states) => states,
            DispatchOutcome::Dropped(reason) => {
                return Err(format!("auto-shell dispatch dropped: {reason:?}"))
            }
            DispatchOutcome::InFlight => {
                return Err("auto-shell dispatch unexpectedly in-flight".into())
            }
        };

        let focus_seq = state_int(&states, "focus_seq").unwrap_or(self.last_focus_seq);
        let has_frame_focus = self
            .frame()
            .is_some_and(|f| !f.focus_requests().is_empty());
        if focus_seq != self.last_focus_seq || has_frame_focus {
            self.last_focus_seq = focus_seq;
            self.pending_focus = true;
            host.request_address_focus();
        }

        let cmd_seq = state_int(&states, "cmd_seq").unwrap_or(self.last_cmd_seq);
        if cmd_seq != self.last_cmd_seq {
            self.last_cmd_seq = cmd_seq;
            let kind = state_str(&states, "cmd_kind");
            let arg = state_str(&states, "cmd_arg");
            let raw_index = state_int(&states, "cmd_index").unwrap_or(0);
            let index = raw_index.max(0) as usize;
            let proxy_input = state_str(&states, "proxy_input");
            self.host_commands += 1;
            let exec_res = if kind == "split_ratio_step" {
                host.split_adjust_ratio((raw_index as f32) / 100.0);
                Ok(())
            } else {
                self.execute_host_command(host, &kind, &arg, index, &proxy_input)
            };
            if let Err(err) = self.sync_from_host(host, narrow) {
                record_sync_error(host, &err);
            }
            return exec_res;
        }

        Ok(())
    }

    pub fn dispatch_shortcut(
        &mut self,
        host: &mut AutoscapeHost,
        narrow: bool,
        key: &str,
    ) -> Result<bool, String> {
        let Some(message) = self.shortcuts.get(key).cloned() else {
            return Ok(false);
        };
        self.dispatch_ui_event(host, narrow, None, &message, &[])?;
        Ok(true)
    }

    pub fn dispatch_script_action(
        &mut self,
        host: &mut AutoscapeHost,
        narrow: bool,
        action: &ShellAction,
    ) -> Result<(), String> {
        match action {
            ShellAction::Navigate(addr) | ShellAction::BarOpen(addr) => {
                self.dispatch_ui_event(
                    host,
                    narrow,
                    None,
                    "EditAddress",
                    &[AceStateValue::Str(addr.clone())],
                )?;
                self.dispatch_ui_event(host, narrow, None, "SubmitAddress", &[])
            }
            ShellAction::Back => self.dispatch_ui_event(host, narrow, None, "Back", &[]),
            ShellAction::Forward => self.dispatch_ui_event(host, narrow, None, "Forward", &[]),
            ShellAction::Refresh => self.dispatch_ui_event(host, narrow, None, "Refresh", &[]),
            ShellAction::Stop => self.dispatch_ui_event(host, narrow, None, "Stop", &[]),
            ShellAction::NewTab => self.dispatch_ui_event(host, narrow, None, "NewTab", &[]),
            ShellAction::SelectTab(index) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "SelectTab",
                &[AceStateValue::Int(*index as i32)],
            ),
            ShellAction::CloseTab(index) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "CloseTab",
                &[AceStateValue::Int(*index as i32)],
            ),
            ShellAction::FavoriteAdd => {
                self.dispatch_ui_event(host, narrow, None, "FavoriteAdd", &[])
            }
            ShellAction::FavoriteDelete(index) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "FavoriteDelete",
                &[AceStateValue::Int(*index as i32)],
            ),
            ShellAction::FavoriteOpen(index) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "FavoriteOpen",
                &[AceStateValue::Int(*index as i32)],
            ),
            ShellAction::ToggleBar => {
                self.dispatch_ui_event(host, narrow, None, "ToggleFavoritesBar", &[])
            }
            ShellAction::TogglePanel => {
                self.dispatch_ui_event(host, narrow, None, "ToggleFavoritesPanel", &[])
            }
            ShellAction::HoverIn(addr) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "HoverIn",
                &[AceStateValue::Str(addr.clone())],
            ),
            ShellAction::HoverOut => self.dispatch_ui_event(host, narrow, None, "HoverOut", &[]),
            ShellAction::CatalogFilter(q) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "FilterCatalog",
                &[AceStateValue::Str(q.clone())],
            ),
            ShellAction::PreviewTutorial(id) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "PreviewTutorial",
                &[AceStateValue::Str(id.clone())],
            ),
            ShellAction::PreviewSource(id, idx) => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "PreviewSource",
                &[
                    AceStateValue::Str(id.clone()),
                    AceStateValue::Int(*idx as i32),
                ],
            ),
            ShellAction::ClosePreview => {
                self.dispatch_ui_event(host, narrow, None, "ClosePreview", &[])
            }
            ShellAction::Click(target) => host.click(*target),
            ShellAction::PackageInput {
                message,
                occurrence,
                text,
            } => host.package_input(message, *occurrence, text.clone()),
            ShellAction::FocusAddressBar => {
                let _ = host.execute_script_action(action);
                self.dispatch_ui_event(host, narrow, None, "FocusAddress", &[])
            }
            ShellAction::ToggleWindowMenu => self.dispatch_ui_event(
                host,
                narrow,
                None,
                "MenuToggle",
                &[AceStateValue::Str("window".into())],
            ),
            ShellAction::RestoreSession => {
                self.dispatch_ui_event(host, narrow, None, "RestoreSession", &[])
            }
            ShellAction::DismissSessionRecovery => {
                self.dispatch_ui_event(host, narrow, None, "DismissSessionRecovery", &[])
            }
            ShellAction::RetryFailed => {
                self.dispatch_ui_event(host, narrow, None, "RetryFailed", &[])
            }
            ShellAction::WebViewWait(_)
            | ShellAction::WebViewWaitErr(_)
            | ShellAction::WebViewWaitEval(_)
            | ShellAction::WebViewEval { .. }
            | ShellAction::WebViewClick(_)
            | ShellAction::DownloadsPanel(_)
            | ShellAction::DownloadWait { .. }
            | ShellAction::DownloadControl { .. }
            | ShellAction::DownloadState(_)
            | ShellAction::DownloadControlLast(_)
            | ShellAction::DownloadPopupWait(_)
            | ShellAction::DownloadPopupClick(_)
            | ShellAction::DownloadCenter
            | ShellAction::BrowsingOpen
            | ShellAction::BrowsingClear(_)
            | ShellAction::BrowsingCancel
            | ShellAction::BrowsingWaitReport
            | ShellAction::FocusWebView
            | ShellAction::ResizeWindow { .. }
            | ShellAction::WebViewCrashRenderer
            | ShellAction::WebViewCrashGpu
            | ShellAction::WebViewCrashBrowser
            | ShellAction::ReopenClosedTab
            | ShellAction::FindOpen(_)
            | ShellAction::FindNext
            | ShellAction::FindPrev
            | ShellAction::FindClose
            | ShellAction::ZoomIn
            | ShellAction::ZoomOut
            | ShellAction::ZoomReset
            | ShellAction::OpenDevTools
            | ShellAction::OpenProxyPanel
            | ShellAction::OpenExtensionsPanel
            | ShellAction::PinActiveTab
            | ShellAction::MuteActiveTab
            | ShellAction::EnterReaderMode
            | ShellAction::ExportPage(_)
            | ShellAction::ExportBookmarksHtml(_) => host.execute_script_action(action),
        }
    }

    fn execute_host_command(
        &mut self,
        host: &mut AutoscapeHost,
        kind: &str,
        arg: &str,
        index: usize,
        proxy_input: &str,
    ) -> Result<(), String> {
        if host.open_menu() == Some(ShellMenu::Window)
            && !matches!(
                kind,
                "menu_toggle" | "menu_close" | "hover_in" | "hover_out"
            )
        {
            host.close_menu();
        }
        if host.downloads_panel().open
            && !matches!(
                kind,
                "download_panel" | "open_downloads_panel" | "download_control" | "download_center" | "hover_in" | "hover_out"
            )
        {
            host.set_downloads_panel(false);
        }
        match kind {
            "menu_toggle" => {
                if let Some(menu) = key_to_menu(arg) {
                    host.toggle_menu(menu);
                }
                Ok(())
            }
            "menu_close" => {
                host.close_menu();
                Ok(())
            }
            "new_tab" => {
                host.new_tab();
                Ok(())
            }
            "select_tab" => host.select_tab(index),
            "close_tab" => host.close_tab(index),
            "close_active_tab" => host.close_tab(host.active_index()),
            "toggle_bar" => {
                host.toggle_favorites_bar();
                Ok(())
            }
            "toggle_panel" => {
                host.toggle_favorites_panel();
                Ok(())
            }
            "back" => host.back(),
            "forward" => host.forward(),
            "refresh" => host.refresh(),
            "stop" => host.stop(),
            "refresh_or_stop" => {
                let pending = host.active_tab().pending.is_some();
                if pending {
                    host.stop()
                } else {
                    host.refresh()
                }
            }
            "retry_failed" => host.retry_failed(),
            "focus_address" => {
                host.request_address_focus();
                Ok(())
            }
            "submit_address" => {
                host.address_edited(arg.to_string());
                host.navigate_omnibox(arg)
            }
            "edit_address" => {
                host.address_edited(arg.to_string());
                host.update_omnibox_query(arg);
                Ok(())
            }
            "pick_omnibox_suggestion" => host.pick_omnibox_suggestion(index),
            "reopen_closed_tab" => host.reopen_closed_tab().map(|_| ()),
            "find_open" => {
                host.open_find();
                Ok(())
            }
            "find_close" => {
                host.close_find();
                Ok(())
            }
            "find_query" => {
                host.set_find_query(arg);
                Ok(())
            }
            "find_next" => {
                host.find_next();
                Ok(())
            }
            "find_prev" => {
                host.find_prev();
                Ok(())
            }
            "zoom_in" => {
                let _ = host.zoom_in();
                Ok(())
            }
            "zoom_out" => {
                let _ = host.zoom_out();
                Ok(())
            }
            "zoom_reset" => {
                let _ = host.zoom_reset();
                Ok(())
            }
            "set_search_engine" => {
                if let Some(engine) = crate::daily_browsing::SearchEngine::from_preset(arg) {
                    host.set_search_engine(engine);
                }
                Ok(())
            }
            "proxy_open" => {
                host.open_proxy_panel();
                Ok(())
            }
            "proxy_close" => {
                host.close_proxy_panel();
                Ok(())
            }
            "proxy_apply" => {
                let _ = host.apply_builtin_proxy_mode(arg, proxy_input);
                Ok(())
            }
            "extensions_open" => {
                host.open_extensions_panel();
                Ok(())
            }
            "extensions_close" => {
                host.close_extensions_panel();
                Ok(())
            }
            "extensions_open_tab" => host.open_extension_tool_tab(arg).map(|_| ()),
            "extensions_toggle_auth" => host.toggle_extension_auth(arg, index != 0),
            "devtools_open" => host.open_devtools_entry().map(|_| ()),
            "devtools_close" => {
                host.close_devtools_panel();
                Ok(())
            }
            "devtools_domain" => {
                host.select_devtools_domain(arg);
                Ok(())
            }
            "devtools_refresh" => {
                host.refresh_devtools_snapshot();
                Ok(())
            }
            "open_devtools_console" => {
                host.open_devtools_console();
                Ok(())
            }
            "open_chromium_devtools" => host.open_chromium_devtools_for_active(),
            "devtools_set_console_lang" => {
                host.devtools_set_console_lang(
                    crate::devtools_console::ConsoleLang::from_str_lossy(arg),
                );
                Ok(())
            }
            "devtools_edit_console_input" => {
                host.devtools_set_console_input(arg);
                Ok(())
            }
            "devtools_run_console" => {
                let code = host.devtools_console_input().to_string();
                let lang = host.devtools_console_lang();
                let _ = host.devtools_eval_script(None, &code, Some(lang))?;
                Ok(())
            }
            "devtools_clear_console" => {
                host.devtools_clear_console();
                Ok(())
            }
            "devtools_save_snippet" => host.devtools_save_snippet("").map(|_| ()),
            "devtools_load_snippet" => host.devtools_load_snippet(arg),
            "devtools_delete_snippet" => host.devtools_delete_snippet(arg).map(|_| ()),
            "devtools_edit_snippet_match" => {
                host.devtools_set_snippet_match_input(arg);
                Ok(())
            }
            "devtools_toggle_snippet_auto_run" => {
                host.devtools_toggle_snippet_auto_run(arg).map(|_| ())
            }
            "devtools_network_filter" => {
                host.devtools_set_network_filter(arg);
                Ok(())
            }
            "devtools_network_toggle_failed" => {
                host.devtools_toggle_network_failed_only();
                Ok(())
            }
            "devtools_network_clear" => {
                host.devtools_clear_network_log();
                Ok(())
            }
            "devtools_proxy_domain" => host.devtools_proxy_domain_via_zero_omega(arg).map(|_| ()),
            "devtools_state_capture" => {
                let _ = host.devtools_capture_state_snapshot("manual");
                Ok(())
            }
            "devtools_state_clear" => {
                host.devtools_clear_state_timeline();
                Ok(())
            }
            "escape_overlay" => {
                host.escape_overlay();
                Ok(())
            }
            "pin_active_tab" => host.toggle_pin_tab(host.active_index()).map(|_| ()),
            "mute_active_tab" => host.toggle_mute_tab(host.active_index()).map(|_| ()),
            "enter_reader_mode" => host.enter_reader_mode(),
            "exit_reader_mode" => host.exit_reader_mode(),
            "export_page_default" => host.export_active_page_default().map(|_| ()),
            "export_bookmarks_default" => {
                let path = host.store().root().join("exports").join("bookmarks.html");
                host.export_bookmarks_html(&path).map(|_| ())
            }
            "open_command_palette" => {
                host.open_command_palette();
                Ok(())
            }
            "toggle_tab_search" => {
                host.toggle_tab_search();
                Ok(())
            }
            "close_tab_search" => {
                host.close_tab_search();
                Ok(())
            }
            "edit_tab_search_query" => {
                host.set_tab_search_query(arg.to_string());
                Ok(())
            }
            "tab_search_select_first" => host.tab_search_select_first(),
            "tab_search_pick_open" => host.tab_search_select_tab(index),
            "tab_search_pick_closed" => host.tab_search_reopen_closed(index).map(|_| ()),
            "tab_search_close_tab" => host.close_tab(index),
            "close_command_palette" => {
                host.close_command_palette();
                Ok(())
            }
            "edit_palette_query" => {
                host.update_palette_query(arg.to_string());
                Ok(())
            }
            "run_palette_item" => host.execute_palette_item(index),
            "toggle_split_view" => host.toggle_split_view().map(|_| ()),
            "swap_split_panes" => {
                host.swap_split_panes();
                Ok(())
            }
            "split_ratio_step" => Ok(()),
            "split_set_ratio" => {
                host.set_split_ratio((index as f32) / 100.0);
                Ok(())
            }
            "split_focus_pane" => host.split_focus_pane(index != 0),
            "split_close" => {
                host.split_close();
                Ok(())
            }
            "switch_workspace" => host.switch_workspace(arg).map(|_| ()),
            "hibernate_idle_tabs" => {
                let _ = host.hibernate_idle_tabs(host.hibernation().idle_threshold_secs, 64_000);
                Ok(())
            }
            "toggle_privacy_shield" => {
                let _ = host.toggle_privacy_shield();
                Ok(())
            }
            "toggle_copilot_sidebar" => {
                let _ = host.toggle_copilot_sidebar();
                Ok(())
            }
            "edit_copilot_prompt" => {
                host.edit_copilot_prompt(arg.to_string());
                Ok(())
            }
            "submit_copilot_prompt" => {
                host.submit_copilot_prompt();
                Ok(())
            }
            "toggle_bilingual_translate" => {
                let _ = host.toggle_bilingual_translate();
                Ok(())
            }
            "open_task_manager" => {
                host.open_task_manager();
                Ok(())
            }
            "close_task_manager" => {
                host.close_task_manager();
                Ok(())
            }
            "refresh_task_manager" => {
                host.refresh_task_manager();
                Ok(())
            }
            "task_manager_hibernate" => host.task_manager_hibernate(index),
            "task_manager_end" => host.task_manager_terminate(index),
            "toggle_vault_panel" => {
                let _ = host.toggle_vault_panel();
                Ok(())
            }
            "close_vault_panel" => {
                host.close_vault_panel();
                Ok(())
            }
            "vault_unlock" => host.vault_unlock(arg),
            "vault_lock" => {
                host.vault_lock();
                self.pending_vault_pass.clear();
                self.pending_vault_totp.clear();
                Ok(())
            }
            "vault_edit_origin" => {
                self.pending_vault_origin = arg.to_string();
                Ok(())
            }
            "vault_edit_user" => {
                self.pending_vault_user = arg.to_string();
                Ok(())
            }
            "vault_edit_pass" => {
                self.pending_vault_pass = arg.to_string();
                Ok(())
            }
            "vault_edit_totp" => {
                self.pending_vault_totp = arg.to_string();
                Ok(())
            }
            "vault_save_entry" => {
                let origin = (!self.pending_vault_origin.trim().is_empty())
                    .then_some(self.pending_vault_origin.as_str());
                let totp = (!self.pending_vault_totp.trim().is_empty())
                    .then_some(self.pending_vault_totp.as_str());
                let res = host
                    .vault_add_for_active_origin(
                        origin,
                        &self.pending_vault_user,
                        &self.pending_vault_pass,
                        totp,
                    )
                    .map(|_| ());
                self.pending_vault_pass.clear();
                self.pending_vault_totp.clear();
                if res.is_ok() {
                    self.pending_vault_user.clear();
                }
                res
            }
            "vault_autofill" => host.vault_autofill_active_tab(arg).map(|_| ()),
            "vault_copy_totp" => host.vault_generate_totp_preview(arg).map(|_| ()),
            "vault_delete" => host.vault_delete(arg).map(|_| ()),
            "toggle_clipper_panel" => {
                let _ = host.toggle_clipper_panel();
                Ok(())
            }
            "close_clipper_panel" => {
                host.close_clipper_panel();
                Ok(())
            }
            "clip_active_page" => host.start_live_clip_active_page(),
            "set_clip_mode" => {
                host.set_clip_mode(crate::web_clipper::ClipMode::from_str_lossy(arg));
                Ok(())
            }
            "edit_clip_tags" => {
                host.set_clip_tags_input(arg);
                Ok(())
            }
            "edit_clip_note" => {
                host.set_clip_note_input(arg);
                Ok(())
            }
            "toggle_clip_download_media" => {
                let next = !host.clip_download_media();
                host.set_clip_download_media(next);
                Ok(())
            }
            "toggle_clip_auto_sync" => {
                let next = !host.clip_auto_sync_notes();
                host.set_clip_auto_sync_notes(next);
                Ok(())
            }
            "open_clip_preview" => host.open_clip_in_tab(arg).map(|_| ()),
            "export_clip_jade" => host.export_clip_to_jade_default(arg).map(|_| ()),
            "delete_clip" => host.delete_clip(arg).map(|_| ()),
            "open_autonotes_app" => {
                let _ = host.open_autonotes_app();
                Ok(())
            }
            "probe_autonotes" => {
                let _ = host.probe_notes_capability();
                Ok(())
            }
            "edit_highlight_quote" => {
                self.pending_hl_quote = arg.to_string();
                Ok(())
            }
            "edit_highlight_note" => {
                self.pending_hl_note = arg.to_string();
                Ok(())
            }
            "add_clip_highlight" => {
                let res = host
                    .add_highlight_to_clip(
                        arg,
                        &self.pending_hl_quote,
                        &self.pending_hl_note,
                        "yellow",
                    )
                    .map(|_| ());
                self.pending_hl_quote.clear();
                self.pending_hl_note.clear();
                res
            }
            "sync_clip_notes" => host.sync_clip_with_offline_fallback(arg, "").map(|_| ()),
            "top_site_pin" => {
                let (title, addr) = match arg.split_once('\n') {
                    Some((t, a)) => (t, a),
                    None => (arg, arg),
                };
                host.pin_top_site(title, addr)
            }
            "top_site_unpin" => {
                let _ = host.unpin_top_site(arg);
                Ok(())
            }
            "top_site_dismiss" => {
                let _ = host.dismiss_top_site(arg);
                Ok(())
            }
            "top_site_restore_hidden" => {
                let _ = host.restore_dismissed_top_sites();
                Ok(())
            }
            "top_site_start_add" => {
                self.pending_top_site_origin = None;
                self.pending_top_site_title.clear();
                self.pending_top_site_url.clear();
                Ok(())
            }
            "top_site_start_edit" => {
                let (title, addr) = match arg.split_once('\n') {
                    Some((t, a)) => (t, a),
                    None => ("", arg),
                };
                self.pending_top_site_origin = Some(addr.to_string());
                self.pending_top_site_title = title.to_string();
                self.pending_top_site_url = addr.to_string();
                Ok(())
            }
            "top_site_cancel_edit" => {
                self.pending_top_site_origin = None;
                self.pending_top_site_title.clear();
                self.pending_top_site_url.clear();
                Ok(())
            }
            "edit_top_site_title" => {
                self.pending_top_site_title = arg.to_string();
                Ok(())
            }
            "edit_top_site_url" => {
                self.pending_top_site_url = arg.to_string();
                Ok(())
            }
            "top_site_save_edit" => {
                let old = self.pending_top_site_origin.take();
                let title = std::mem::take(&mut self.pending_top_site_title);
                let url = std::mem::take(&mut self.pending_top_site_url);
                host.save_top_site_shortcut(old.as_deref(), &title, &url)
            }
            "top_site_move_left" => {
                let _ = host.move_top_site(arg, -1);
                Ok(())
            }
            "top_site_move_right" => {
                let _ = host.move_top_site(arg, 1);
                Ok(())
            }
            "history_clear_range" => {
                if let Some(range) = crate::history_store::HistoryClearRange::from_key(arg) {
                    let _ = host.history_clear_range(range);
                    Ok(())
                } else {
                    Err(format!("unknown history clear range `{arg}`"))
                }
            }
            "open_settings" => {
                host.open_settings();
                Ok(())
            }
            "open_settings_shortcuts" => {
                host.open_settings_section("shortcuts");
                Ok(())
            }
            "open_gallery" => host.navigate("app://auto.gallery/"),
            "go_home" => host.go_home(),
            "hard_refresh" => host.hard_refresh(),
            "open_downloads_panel" => {
                host.set_downloads_panel(!host.downloads_panel().open);
                Ok(())
            }
            "edit_start_query" => {
                self.pending_start_query = arg.to_string();
                Ok(())
            }
            "submit_start_query" => {
                let q = if !arg.trim().is_empty() {
                    arg.trim().to_string()
                } else {
                    self.pending_start_query.trim().to_string()
                };
                self.pending_start_query.clear();
                if q.is_empty() {
                    Ok(())
                } else {
                    host.navigate_omnibox(&q)
                }
            }
            "select_tab_slot" => {
                if index >= 1 {
                    host.select_tab_slot(index as usize);
                }
                Ok(())
            }
            "select_settings_section" => {
                host.select_settings_section(arg);
                Ok(())
            }
            "set_setting_theme" => {
                let mut next = host.settings().clone();
                next.theme = crate::settings_store::ThemeMode::from_key(arg);
                host.apply_and_save_settings(next)
            }
            "set_setting_search_engine" => {
                let mut next = host.settings().clone();
                next.default_search_engine = arg.to_string();
                host.apply_and_save_settings(next)
            }
            "set_setting_bilingual_lang" => {
                let mut next = host.settings().clone();
                next.bilingual_target_lang = arg.to_string();
                host.apply_and_save_settings(next)
            }
            "toggle_setting_https_only" => {
                let mut next = host.settings().clone();
                next.https_only = !next.https_only;
                host.apply_and_save_settings(next)
            }
            "set_setting_vault_timeout" => {
                let mut next = host.settings().clone();
                next.vault_auto_lock_secs = index as u64;
                host.apply_and_save_settings(next)
            }
            "edit_setting_ai_url" => {
                self.pending_setting_ai_url = Some(arg.to_string());
                Ok(())
            }
            "edit_setting_ai_model" => {
                self.pending_setting_ai_model = Some(arg.to_string());
                Ok(())
            }
            "edit_setting_ai_key" => {
                self.pending_setting_ai_key = Some(arg.to_string());
                Ok(())
            }
            "edit_setting_notes_url" => {
                self.pending_setting_notes_url = Some(arg.to_string());
                Ok(())
            }
            "edit_setting_download_dir" => {
                self.pending_setting_download_dir = Some(arg.to_string());
                Ok(())
            }
            "save_settings" => {
                let mut next = host.settings().clone();
                if let Some(u) = self.pending_setting_ai_url.take() {
                    next.ai.base_url = u;
                }
                if let Some(m) = self.pending_setting_ai_model.take() {
                    next.ai.model = m;
                }
                if let Some(k) = self.pending_setting_ai_key.take() {
                    if !k.trim().is_empty() {
                        next.ai.api_key = k;
                    }
                }
                if let Some(n) = self.pending_setting_notes_url.take() {
                    next.notes_fp_url = n;
                }
                if let Some(d) = self.pending_setting_download_dir.take() {
                    next.download_dir = d;
                }
                host.apply_and_save_settings(next)
            }
            "reset_settings" => {
                self.pending_setting_ai_url = None;
                self.pending_setting_ai_model = None;
                self.pending_setting_ai_key = None;
                self.pending_setting_notes_url = None;
                self.pending_setting_download_dir = None;
                host.reset_settings_to_defaults()
            }
            "new_window" => host.spawn_new_window(false, None).map(|_| ()),
            "new_inprivate_window" => host.spawn_new_window(true, None).map(|_| ()),
            "toggle_fullscreen" => {
                let _ = host.toggle_fullscreen();
                Ok(())
            }
            "next_tab" => {
                host.cycle_tab(1);
                Ok(())
            }
            "prev_tab" => {
                host.cycle_tab(-1);
                Ok(())
            }
            "move_tab_left" => host.move_active_tab_by(-1),
            "move_tab_right" => host.move_active_tab_by(1),
            "open_tab_menu" => host.open_tab_menu(index.max(0) as usize),
            "close_tab_menu" => {
                host.close_tab_menu();
                Ok(())
            }
            "create_tab_group_active" => {
                let idx = host.active_index();
                host.create_group_with_tab(idx, "", "").map(|_| ())
            }
            "create_tab_group_tab" => host.create_group_with_tab(index.max(0) as usize, "", "").map(|_| ()),
            "assign_tab_to_group" => {
                let gid = (!arg.trim().is_empty()).then(|| arg.to_string());
                let res = host.assign_tab_group(index.max(0) as usize, gid);
                host.close_tab_menu();
                res
            }
            "remove_tab_from_group" => {
                let res = host.assign_tab_group(index.max(0) as usize, None);
                host.close_tab_menu();
                res
            }
            "open_tab_group_editor" => host.open_tab_group_editor(arg),
            "close_tab_group_editor" => {
                host.close_tab_group_editor();
                Ok(())
            }
            "edit_tab_group_name" => {
                host.set_group_editor_name_draft(arg.to_string());
                Ok(())
            }
            "save_tab_group_name" => {
                if !arg.trim().is_empty() {
                    host.set_group_editor_name_draft(arg.to_string());
                }
                host.save_tab_group_editor_name()
            }
            "set_tab_group_color" => {
                if let Some((gid, color)) = arg.split_once('|') {
                    host.set_tab_group_color(gid, color)
                } else {
                    Ok(())
                }
            }
            "toggle_tab_group_collapsed" => host.toggle_tab_group_collapsed(arg).map(|_| ()),
            "new_tab_in_group" => host.new_tab_in_group(arg).map(|_| ()),
            "ungroup_tab_group" => host.ungroup_tab_group(arg).map(|_| ()),
            "close_tab_group" => host.close_tab_group(arg).map(|_| ()),
            "move_tab_by" => {
                let delta = arg.trim().parse::<isize>().unwrap_or(0);
                let res = host.move_tab_by(index.max(0) as usize, delta);
                host.close_tab_menu();
                res
            }
            "pin_tab_at" => {
                let res = host.toggle_pin_tab(index.max(0) as usize).map(|_| ());
                host.close_tab_menu();
                res
            }
            "mute_tab_at" => {
                let res = host.toggle_mute_tab(index.max(0) as usize).map(|_| ());
                host.close_tab_menu();
                res
            }
            "duplicate_tab_at" => {
                let res = host.duplicate_tab_at(index.max(0) as usize).map(|_| ());
                host.close_tab_menu();
                res
            }
            "tab_drag_start" => host.start_tab_drag(index.max(0) as usize),
            "tab_drag_over" => host.hover_tab_drag(index.max(0) as usize).map(|_| ()),
            "tab_drag_end" => {
                let _ = host.finish_tab_drag();
                Ok(())
            }
            "tab_drag_cancel" => {
                let _ = host.cancel_tab_drag();
                Ok(())
            }
            "duplicate_active_tab" => host.duplicate_active_tab().map(|_| ()),
            "detach_active_tab" => host.detach_active_tab_to_new_window().map(|_| ()),
            "login_prompt_fill" => host.login_prompt_fill_or_open_vault().map(|_| ()),
            "login_prompt_dismiss" => {
                host.dismiss_login_prompt();
                Ok(())
            }
            "vault_save_confirm" => {
                let mp = (!arg.trim().is_empty()).then_some(arg);
                host.vault_confirm_pending_save(mp).map(|_| ())
            }
            "vault_save_dismiss" => {
                host.vault_dismiss_pending_save();
                Ok(())
            }
            "vault_reset_dpapi" => host.vault_reset_to_dpapi_and_save().map(|_| ()),
            "toggle_proxy_enabled" => host.toggle_proxy_enabled().map(|_| ()),
            "install_zero_omega" => host.install_builtin_zero_omega_plugin().map(|_| ()),
            "omega_select_profile" => host.zero_omega_activate_profile(arg).map(|_| ()),
            "omega_quick_add_host" => host.zero_omega_quick_add_active_host("proxy").map(|_| ()),
            "toggle_omega_popup" => {
                host.toggle_omega_popup();
                Ok(())
            }
            "close_omega_popup" => {
                host.close_omega_popup();
                Ok(())
            }
            "omega_quick_add_and_retry" => host.zero_omega_quick_add_and_retry("proxy").map(|_| ()),
            "omega_quick_add_target" => host.zero_omega_quick_add_and_retry(arg).map(|_| ()),
            "omega_edit_rule_pattern" => {
                self.pending_omega_pattern = arg.to_string();
                Ok(())
            }
            "omega_select_cond_type" => {
                self.pending_omega_cond_type = arg.to_string();
                Ok(())
            }
            "omega_add_rule" => {
                let res = host
                    .zero_omega_add_switch_rule(
                        &self.pending_omega_cond_type,
                        &self.pending_omega_pattern,
                        arg,
                    )
                    .map(|_| ());
                if res.is_ok() {
                    self.pending_omega_pattern.clear();
                }
                res
            }
            "omega_remove_rule" => host.zero_omega_remove_switch_rule(index).map(|_| ()),
            "omega_toggle_rule_target" => host.zero_omega_toggle_switch_rule_target(index).map(|_| ()),
            "omega_set_switch_default" => host.zero_omega_set_switch_default(arg),
            "omega_edit_test_url" => {
                self.pending_omega_test_url = arg.to_string();
                Ok(())
            }
            "omega_run_test_url" => host.zero_omega_test_url(&self.pending_omega_test_url).map(|_| ()),
            "omega_edit_rulelist_url" => {
                self.pending_omega_rulelist_url = arg.to_string();
                Ok(())
            }
            "omega_fetch_rulelist" => host
                .zero_omega_fetch_rule_list_url(&self.pending_omega_rulelist_url, "proxy")
                .map(|_| ()),
            "omega_edit_rulelist_input" => {
                self.pending_omega_rulelist_input = arg.to_string();
                Ok(())
            }
            "omega_import_rulelist" => {
                let res = host
                    .zero_omega_import_rule_list(&self.pending_omega_rulelist_input, None, "proxy")
                    .map(|_| ());
                if res.is_ok() {
                    self.pending_omega_rulelist_input.clear();
                }
                res
            }
            "omega_clear_rulelist" => host.zero_omega_clear_rule_list().map(|_| ()),
            "omega_edit_bak_input" => {
                self.pending_omega_bak_input = arg.to_string();
                Ok(())
            }
            "omega_import_bak" => host.zero_omega_import_bak(&self.pending_omega_bak_input).map(|_| ()),
            "omega_export_bak" => {
                let custom = (!self.pending_omega_bak_input.trim().is_empty())
                    .then_some(self.pending_omega_bak_input.as_str());
                host.zero_omega_export_bak(custom).map(|_| ())
            }
            "open_omega_failed_view" => {
                host.open_omega_failed_view();
                Ok(())
            }
            "close_omega_failed_view" => {
                host.close_omega_failed_view();
                Ok(())
            }
            "omega_toggle_failed_domain" => {
                host.toggle_failed_resource_selected(arg);
                Ok(())
            }
            "omega_add_selected_failed" => host
                .zero_omega_add_selected_failed_resources(arg)
                .map(|_| ()),
            "omega_clear_failed" => {
                host.clear_active_tab_failed_resources();
                Ok(())
            }
            "open_address" => host.navigate(arg),
            "hover_in" => {
                host.hover_in(arg.to_string());
                Ok(())
            }
            "hover_out" => {
                host.hover_out();
                Ok(())
            }
            "fav_add" => host.add_favorite(),
            "fav_open" => host.open_favorite(index),
            "fav_del" => host.remove_favorite(index),
            "catalog_filter" => {
                host.set_catalog_filter(arg.to_string());
                Ok(())
            }
            "preview_tutorial" => host.open_preview(arg, PreviewKind::Tutorial),
            "preview_source" => host.open_preview(arg, PreviewKind::Source(index)),
            "close_preview" => {
                host.close_preview();
                Ok(())
            }
            "window_minimize" => {
                host.window_minimize();
                Ok(())
            }
            "window_maximize_toggle" => {
                host.window_maximize_toggle();
                Ok(())
            }
            "window_close" => {
                host.window_close();
                Ok(())
            }
            "restore_session" => host.restore_session(),
            "dismiss_session_recovery" => host.dismiss_session_recovery(),
            "open_history" => {
                host.open_history();
                Ok(())
            }
            "history_search" => {
                host.history_search(arg.to_string());
                Ok(())
            }
            "history_open" => host.history_open_record(index as u64),
            "history_delete" => {
                host.history_delete_record(index as u64);
                Ok(())
            }
            "history_load_more" => {
                host.history_load_more();
                Ok(())
            }
            "history_clear_all" => {
                host.history_clear_request();
                Ok(())
            }
            "history_clear_confirm" => {
                host.history_clear_confirmed();
                Ok(())
            }
            "history_clear_cancel" => {
                host.history_clear_cancel();
                Ok(())
            }
            "site_permissions_open" => {
                host.open_site_permissions();
                Ok(())
            }
            "site_permissions_close" => {
                host.close_site_permissions();
                Ok(())
            }
            "site_permission_revoke" => {
                host.revoke_site_permission(arg, index as i32);
                Ok(())
            }
            "browsing_data_open" => {
                host.open_browsing_data();
                Ok(())
            }
            "browsing_data_close" => {
                host.close_browsing_data();
                Ok(())
            }
            "browsing_data_request" => {
                if let Some(kind) = crate::browsing_data::DataKind::from_command(arg) {
                    host.request_browsing_clear(kind);
                }
                Ok(())
            }
            "browsing_data_cancel" => {
                host.cancel_browsing_clear();
                Ok(())
            }
            "browsing_data_confirm" => {
                host.confirm_browsing_clear(index as i32);
                Ok(())
            }
            "site_permission_answer" => {
                if let Some(answer) = crate::site_permissions::PermissionAnswer::from_command(arg) {
                    host.answer_site_permission(index as i32, answer);
                }
                Ok(())
            }
            "download_panel" => {
                if arg == "toggle" {
                    host.set_downloads_panel(!host.downloads_panel().open);
                }
                Ok(())
            }
            "download_control" => {
                // `index` is the task's row in the panel as the shell last saw it.
                host.control_download(index, arg);
                Ok(())
            }
            "download_center" => {
                host.open_download_center();
                Ok(())
            }
            other => Err(format!("unknown auto-shell host command `{other}`")),
        }
    }

    pub fn evidence(&self) -> serde_json::Value {
        serde_json::json!({
            "shell_source": "auto",
            "source_path": AUTO_SHELL_SOURCE_PATH,
            "types_path": AUTO_SHELL_TYPES_PATH,
            "source_sha256": self.source_sha256,
            "types_sha256": self.types_sha256,
            "mount_mode": "ace-package-outlet",
            "ace_dispatches": self.ace_dispatches,
            "host_commands": self.host_commands,
            "frame_revision": self.revision(),
            "shortcuts": self.shortcuts,
        })
    }
}

static AUTO_SHELL: OnceLock<RwLock<Option<AutoShellRuntime>>> = OnceLock::new();

pub fn install_auto_shell(runtime: AutoShellRuntime) {
    let cell = AUTO_SHELL.get_or_init(|| RwLock::new(None));
    *cell.write().unwrap() = Some(runtime);
}

pub fn with_auto_shell<R>(f: impl FnOnce(&mut AutoShellRuntime) -> R) -> Option<R> {
    let cell = AUTO_SHELL.get()?;
    let mut guard = cell.write().ok()?;
    guard.as_mut().map(f)
}

pub fn auto_shell_evidence() -> serde_json::Value {
    with_auto_shell(|rt| rt.evidence()).unwrap_or_else(|| serde_json::json!(null))
}

/// 将 `PackageFrame::view()` 投影为原生 `View<ShellAutoMsg>`，并将 `<outlet>`
/// 替换为宿主真实内容视口（WebDoc / 预览 / guest AutoFrame）。
pub fn project_auto_view(frame: &PackageFrame, outlet: &View<ShellAutoMsg>) -> View<ShellAutoMsg> {
    let items = project_items(frame.revision, frame.view(), outlet);
    View::col().children(items).build()
}

fn prop<'a>(element: &'a WidgetElement, key: &str) -> Option<&'a str> {
    element
        .properties
        .iter()
        .rev()
        .find_map(|(k, v)| (k == key).then_some(v.as_str()))
}

fn event_args_to_ace(event: &WidgetEvent) -> Vec<AceStateValue> {
    event.args.iter().map(AceStateValue::from).collect()
}

fn event_to_msg(revision: u64, event: &WidgetEvent) -> ShellAutoMsg {
    ShellAutoMsg::AutoEvent {
        revision,
        message: event.message.clone(),
        args: event_args_to_ace(event),
    }
}

fn project_items(
    revision: u64,
    items: &[WidgetViewItem],
    outlet: &View<ShellAutoMsg>,
) -> Vec<View<ShellAutoMsg>> {
    items
        .iter()
        .filter_map(|item| match item {
            WidgetViewItem::Text(text) => Some(View::text(text.clone())),
            WidgetViewItem::Element(el) => Some(project_element(revision, el, outlet)),
            WidgetViewItem::Timer(_) => None,
        })
        .collect()
}

fn project_element(
    revision: u64,
    element: &WidgetElement,
    outlet: &View<ShellAutoMsg>,
) -> View<ShellAutoMsg> {
    if element.tag == "outlet" {
        return outlet.clone();
    }
    let style_str = prop(element, "style").or_else(|| prop(element, "class"));
    let parsed_style = style_str.and_then(|s| Style::parse(s).ok());
    if element.tag == "input" {
        let placeholder = prop(element, "placeholder").unwrap_or_default();
        let value = prop(element, "value").unwrap_or_default();
        let mut input = View::input(placeholder).value(value);
        if prop(element, "password") == Some("true")
            || prop(element, "type").is_some_and(|t| t.eq_ignore_ascii_case("password"))
        {
            input = input.password();
        }
        if let Some(s) = style_str {
            input = input.style(s);
        }
        if let Some(ev) = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("oninput"))
        {
            let msg = ev.message.clone();
            input = input.on_text(move |text| ShellAutoMsg::AutoInput {
                revision,
                message: msg.clone(),
                text,
            });
        }
        if let Some(ev) = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onenter"))
        {
            input = input.on_submit(event_to_msg(revision, ev));
        }
        return input.build();
    }

    if element.tag == "button" {
        let label = element
            .label
            .as_deref()
            .or_else(|| prop(element, "text"))
            .unwrap_or_default()
            .to_owned();
        if let Some(ev) = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onclick"))
        {
            let on_right_click = element
                .events
                .iter()
                .find(|e| {
                    e.key.eq_ignore_ascii_case("oncontextmenu")
                        || e.key.eq_ignore_ascii_case("onrightclick")
                })
                .map(|rev| event_to_msg(revision, rev));
            return View::Button {
                label,
                onclick: event_to_msg(revision, ev),
                style: parsed_style,
                on_right_click,
                content: None,
                disabled: prop(element, "disabled") == Some("true"),
                keyboard: None,
            };
        }
        return View::text(label);
    }

    if element.tag == "image" {
        let src = prop(element, "src").unwrap_or_default().to_owned();
        let fit = prop(element, "fit").unwrap_or("contain");
        let fit_class = match fit {
            "cover" => "object-cover",
            "fill" => "object-fill",
            "none" => "object-none",
            "scale-down" => "object-scale-down",
            _ => "object-contain",
        };
        let mut merged = parsed_style.unwrap_or_default();
        if let Ok(extra) = Style::parse(fit_class) {
            merged.classes.extend(extra.classes);
        }
        return View::Image {
            src,
            style: Some(merged),
        };
    }

    if element.tag == "text" && element.children.is_empty() {
        let content = element
            .label
            .as_deref()
            .or_else(|| prop(element, "text"))
            .unwrap_or_default()
            .to_owned();
        return View::Text {
            content,
            style: parsed_style,
            selectable: false,
        };
    }

    let children = project_items(revision, &element.children, outlet);
    if element.tag == "mouse-area" {
        let content = View::col().children(children).build();
        let on_enter = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseenter"))
            .map(|ev| event_to_msg(revision, ev));
        let on_exit = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseleave"))
            .map(|ev| event_to_msg(revision, ev));
        let on_click = element
            .events
            .iter()
            .find(|e| {
                e.key.eq_ignore_ascii_case("onmousedown")
                    || e.key.eq_ignore_ascii_case("onclick")
            })
            .map(|ev| event_to_msg(revision, ev));
        let on_release = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseup"))
            .map(|ev| event_to_msg(revision, ev));
        let on_context_menu = element
            .events
            .iter()
            .find(|e| {
                e.key.eq_ignore_ascii_case("oncontextmenu")
                    || e.key.eq_ignore_ascii_case("onrightclick")
            })
            .map(|ev| event_to_msg(revision, ev));
        return View::MouseArea {
            content: Box::new(content),
            on_click,
            on_enter,
            on_exit,
            on_double_click: None,
            on_context_menu,
            on_release,
            on_move: None,
            logical_extent: None,
            style: parsed_style,
        };
    }

    if element.tag == "grid" {
        let cols = prop(element, "cols")
            .or_else(|| prop(element, "columns"))
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4)
            .max(1);
        let gap = prop(element, "gap")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(16);
        return View::Grid {
            cols,
            gap,
            cells: children,
            style: parsed_style,
        };
    }

    if element.tag != "row"
        && style_str.is_some_and(|s| {
            s.split_whitespace()
                .any(|tok| matches!(tok, "overflow-y-auto" | "overflow-auto"))
        })
    {
        let inner = View::col().children(children).build();
        let mut sb =
            View::scrollable(inner).axes(auto_ui_runtime::ui::scroll::ScrollAxes::Y);
        if let Some(style) = parsed_style {
            sb = sb.with_style(style);
        }
        return sb.build();
    }

    let builder = if element.tag == "row" {
        View::row()
    } else {
        View::col()
    };
    let builder = if let Some(style) = parsed_style {
        builder.with_style(style)
    } else {
        builder
    };
    let built = builder.children(children).build();
    if element.tag == "row" {
        let on_click = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmousedown"))
            .map(|ev| event_to_msg(revision, ev));
        let on_enter = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseenter"))
            .map(|ev| event_to_msg(revision, ev));
        let on_exit = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseleave"))
            .map(|ev| event_to_msg(revision, ev));
        let on_release = element
            .events
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case("onmouseup"))
            .map(|ev| event_to_msg(revision, ev));
        let on_context_menu = element
            .events
            .iter()
            .find(|e| {
                e.key.eq_ignore_ascii_case("oncontextmenu")
                    || e.key.eq_ignore_ascii_case("onrightclick")
            })
            .map(|ev| event_to_msg(revision, ev));
        if on_click.is_some()
            || on_enter.is_some()
            || on_exit.is_some()
            || on_release.is_some()
            || on_context_menu.is_some()
        {
            return View::MouseArea {
                content: Box::new(built),
                on_click,
                on_enter,
                on_exit,
                on_double_click: None,
                on_context_menu,
                on_release,
                on_move: None,
                logical_extent: None,
                style: None,
            };
        }
    }
    built
}

fn record_sync_error(host: &mut AutoscapeHost, err: &str) {
    let msg = format!("auto-shell sync: {err}");
    if host.errors.last().map(String::as_str) != Some(msg.as_str()) {
        host.errors.push(msg);
    }
}

fn render_single_tab_content(
    host: &AutoscapeHost,
    tab: &crate::browser_shell::ShellTab,
    is_active_tab: bool,
    frame_revision: u64,
) -> View<ShellAutoMsg> {
    if let Some(web) = tab.committed.as_ref().and_then(|p| p.web.as_ref()) {
        let mut doc = View::col().spacing(6).padding(12);
        doc = doc
            .child(View::text_styled(
                format!("{} — {}（release {}）", web.title, web.address, web.release),
                "text-sm",
            ))
            .child(View::text_styled(
                format!("sha256 {}", web.sha256_hex),
                "text-xs",
            ))
            .child(auto_ui_runtime::ui::autodown_render::render_document::<
                ShellAutoMsg,
            >(&web.body, true));
        return doc.build();
    }

    if let Some(preview) = &tab.preview {
        let mut doc = View::col().spacing(6).padding(12);
        let head = View::row()
            .spacing(6)
            .child(View::button_styled(
                "返回目录",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "ClosePreview".into(),
                    args: Vec::new(),
                },
                "px-2 py-1 rounded bg-muted text-foreground",
            ))
            .child(View::text_styled(
                format!(
                    "{} · {} · v{}",
                    preview.title, preview.kind_label, preview.version
                ),
                "font-bold",
            ))
            .build();
        doc = doc
            .child(head)
            .child(View::text_styled(
                format!("来源修订 {}", preview.revision),
                "text-xs",
            ))
            .child(View::text_styled(
                format!(
                    "{} · sha256 {} · {} 字节",
                    preview.path, preview.sha256, preview.bytes
                ),
                "text-xs",
            ));
        if preview.kind == PreviewKind::Tutorial {
            doc = doc.child(auto_ui_runtime::ui::autodown_render::render_document::<
                ShellAutoMsg,
            >(&preview.body, true));
        } else {
            doc = doc.child(View::text_styled(preview.body.clone(), "font-mono"));
        }
        return doc.build();
    }

    if let Some(ShellAppKind::ApeToolTab {
        plugin_id,
        ape_tab_id,
        ..
    }) = tab.committed.as_ref().map(|p| &p.target.kind)
    {
        if let Some(snap) = host.ape_host().tab_snapshot(ape_tab_id) {
            let mut col = View::col().spacing(8).padding(12);
            col = col.child(View::text_styled(
                format!("{} · {} ({:?})", snap.title, plugin_id, snap.status),
                "text-sm font-semibold",
            ));
            if !snap.err.is_empty() {
                col = col.child(View::text_styled(
                    format!("故障: {}", snap.err),
                    "text-xs text-destructive",
                ));
            }
            if let Some(node) = snap.view.as_ref() {
                let tid = ape_tab_id.clone();
                col = col.child(crate::ape_host::project_ui_node_to_view(
                    node,
                    &move |action| ShellAutoMsg::ApeTabEvent {
                        ape_tab_id: tid.clone(),
                        action: action.to_string(),
                    },
                ));
            }
            return col.build();
        }
        return View::col()
            .padding(12)
            .child(View::text(format!("APE 工具页签 {plugin_id} 不可用")))
            .build();
    }

    let committed_is_guest = tab.committed.as_ref().is_some_and(|p| {
        matches!(p.target.kind, ShellAppKind::Node { .. })
    });
    if committed_is_guest && is_active_tab {
        if let Some(view) = selected_package_view() {
            return view.map_msg(ShellAutoMsg::Package);
        }
        if let Some((texts, states, buttons, generation)) = current_session(|s| {
            (
                s.texts.clone(),
                s.states.clone(),
                s.buttons.clone(),
                s.generation,
            )
        }) {
            let mut frame = View::col().spacing(6).padding(12);
            frame = frame.child(View::text_styled(
                format!("frame session generation {generation}"),
                "text-sm",
            ));
            for i in 0..texts.len().max(states.len()) {
                for (leaf, text) in texts.get(i).into_iter().flatten().enumerate() {
                    frame = frame.child(View::text(format!("t{leaf}: {text}")));
                }
                for (name, value) in states.get(i).into_iter().flatten() {
                    frame = frame.child(View::text(format!("{name} = {value}")));
                }
            }
            let mut row = View::row().spacing(6);
            for (target, (label, _msg)) in buttons.iter().enumerate() {
                row = row.child(View::button_styled(
                    label.clone(),
                    ShellAutoMsg::FrameClick(target),
                    "px-2 py-1 rounded bg-secondary text-secondary-foreground",
                ));
            }
            return frame.child(row.build()).build();
        }
    }

    #[cfg(windows)]
    if host.is_desktop_webview_tab(tab) {
        let key = crate::webview_probe::desktop_surface_key(tab.id);
        return View::image_styled(format!("live-surface://{key}"), "w-full h-full");
    }

    if let Some(committed) = tab.committed.as_ref() {
        return View::col()
            .spacing(4)
            .padding(12)
            .child(View::text_styled(committed.target.display.clone(), "text-sm font-semibold"))
            .child(View::text_styled(committed.target.canonical.clone(), "text-xs text-muted-foreground"))
            .build();
    }

    View::empty()
}

fn render_split_pane_box(
    host: &AutoscapeHost,
    tab: &crate::browser_shell::ShellTab,
    is_secondary: bool,
    frame_revision: u64,
) -> View<ShellAutoMsg> {
    let is_active = host.active_tab().id == tab.id;
    let label = if is_secondary {
        format!("副栏: {}", tab.title())
    } else {
        format!("主栏: {}", tab.title())
    };
    let pane_idx = if is_secondary { 1 } else { 0 };
    View::col()
        .style("flex-1 h-full border rounded overflow-auto bg-background")
        .child(
            View::row()
                .spacing(6)
                .padding(4)
                .style(if is_active {
                    "w-full items-center border-b bg-indigo-50 dark:bg-indigo-950"
                } else {
                    "w-full items-center border-b bg-muted"
                })
                .child(View::button_styled(
                    label,
                    ShellAutoMsg::AutoEvent {
                        revision: frame_revision,
                        message: "SplitFocusPane".into(),
                        args: vec![AceStateValue::Int(pane_idx)],
                    },
                    "h-6 px-2 rounded bg-transparent text-xs font-medium",
                ))
                .child(View::text_styled(
                    tab.committed_address().unwrap_or("about:blank").to_string(),
                    "text-xs text-muted-foreground",
                ))
                .build(),
        )
        .child(render_single_tab_content(host, tab, is_active, frame_revision))
        .build()
}

pub fn render_outlet_content(host: &AutoscapeHost, frame_revision: u64) -> View<ShellAutoMsg> {
    if let Some((primary, secondary)) = host.split_pane_tabs() {
        let pct = (host.split_view().ratio * 100.0).round() as i32;
        let divider = View::col()
            .spacing(4)
            .padding(2)
            .style("w-10 h-full shrink-0 items-center justify-center border-x bg-muted")
            .child(View::text_styled(format!("{pct}%"), "text-xs font-mono"))
            .child(View::button_styled(
                "⇄",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "SplitSwap".into(),
                    args: Vec::new(),
                },
                "h-6 w-8 p-0 rounded bg-background text-xs",
            ))
            .child(View::button_styled(
                "◀",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "SplitRatioStep".into(),
                    args: vec![AceStateValue::Int(-5)],
                },
                "h-6 w-8 p-0 rounded bg-background text-xs",
            ))
            .child(View::button_styled(
                "50",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "SplitSetRatio".into(),
                    args: vec![AceStateValue::Int(50)],
                },
                "h-6 w-8 p-0 rounded bg-background text-xs",
            ))
            .child(View::button_styled(
                "▶",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "SplitRatioStep".into(),
                    args: vec![AceStateValue::Int(5)],
                },
                "h-6 w-8 p-0 rounded bg-background text-xs",
            ))
            .child(View::button_styled(
                "✕",
                ShellAutoMsg::AutoEvent {
                    revision: frame_revision,
                    message: "SplitClose".into(),
                    args: Vec::new(),
                },
                "h-6 w-8 p-0 rounded bg-destructive/10 text-destructive text-xs",
            ))
            .build();
        return View::row()
            .style("w-full h-full gap-0")
            .child(render_split_pane_box(host, primary, false, frame_revision))
            .child(divider)
            .child(render_split_pane_box(host, secondary, true, frame_revision))
            .build();
    }
    let tab = host.active_tab();
    render_single_tab_content(host, tab, true, frame_revision)
}

/// AutoScape `.at` 外壳窗口组件（默认产品入口）。
#[derive(Debug, Default)]
pub struct AutoscapeAutoWindow;

impl Component for AutoscapeAutoWindow {
    type Msg = ShellAutoMsg;

    fn on(&mut self, msg: ShellAutoMsg) {
        let narrow = auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
        match msg {
            ShellAutoMsg::AutoEvent {
                revision,
                message,
                args,
            } => {
                let _ = with_shell_host(|host| {
                    let _ = with_auto_shell(|rt| {
                        if let Err(err) =
                            rt.dispatch_ui_event(host, narrow, Some(revision), &message, &args)
                        {
                            host.errors.push(format!("auto-shell {message}: {err}"));
                        }
                    });
                });
            }
            ShellAutoMsg::AutoInput {
                revision,
                message,
                text,
            } => {
                let _ = with_shell_host(|host| {
                    let _ = with_auto_shell(|rt| {
                        if let Err(err) = rt.dispatch_ui_event(
                            host,
                            narrow,
                            Some(revision),
                            &message,
                            &[AceStateValue::Str(text)],
                        ) {
                            host.errors.push(format!("auto-shell {message}: {err}"));
                        }
                    });
                });
            }
            ShellAutoMsg::FrameClick(target) => {
                let _ = with_shell_host(|host| host.click(target));
            }
            ShellAutoMsg::Package(pkg_msg) => {
                let _ = with_shell_host(|host| host.package_message(pkg_msg));
            }
            ShellAutoMsg::ApeTabEvent { ape_tab_id, action } => {
                let _ = with_shell_host(|host| {
                    if let Err(err) =
                        host.dispatch_ape_tab_event(&ape_tab_id, &action, serde_json::Value::Null)
                    {
                        host.errors.push(format!("ape tab event {action}: {err}"));
                    }
                });
            }
            ShellAutoMsg::ShellTick => {
                let _ = with_shell_host(|host| {
                    host.poll_ape_updates();
                    host.step_with_script(|h, action| {
                        if let Some(res) = with_auto_shell(|rt| {
                            rt.dispatch_script_action(h, narrow, action)
                        }) {
                            res
                        } else {
                            h.execute_script_action(action)
                        }
                    });
                    let _ = with_auto_shell(|rt| {
                        if let Err(err) = rt.sync_from_host(host, narrow) {
                            record_sync_error(host, &err);
                        }
                    });
                });
            }
        }
    }

    fn tick_interval_ms(&self) -> Option<u32> {
        let override_ms = auto_ui_runtime::ui::ace_node_desktop::tick_interval_override_ms();
        Some(
            with_shell_host(|host| host.shell_tick_interval_ms(override_ms))
                .unwrap_or(crate::browser_shell::SHELL_TICK_IDLE_MS),
        )
    }

    /// Requests for the desktop bus, such as "open AutoGet", leave through
    /// here: the desktop client forwards them to the host.
    fn drain_desktop_commands(&mut self) -> Vec<String> {
        crate::app_link::take()
    }

    fn tick_msg(&self) -> Option<ShellAutoMsg> {
        Some(ShellAutoMsg::ShellTick)
    }

    fn key_bindings(&self) -> std::collections::HashMap<String, String> {
        with_auto_shell(|rt| {
            rt.shortcuts()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default()
    }

    fn key_message(&self, key: &str) -> Option<ShellAutoMsg> {
        with_auto_shell(|rt| {
            let message = rt.shortcuts().get(key)?.clone();
            Some(ShellAutoMsg::AutoEvent {
                revision: rt.revision(),
                message,
                args: Vec::new(),
            })
        })
        .flatten()
    }

    fn take_focus_request(&mut self) -> Option<FocusRequest> {
        let auto_focus = with_auto_shell(|rt| rt.take_focus_pending()).unwrap_or(false);
        with_shell_host(|host| {
            if auto_focus {
                host.request_address_focus();
            }
            host.take_focus_request()
        })
        .flatten()
    }

    fn on_desktop_visibility(&mut self, visible: bool) -> bool {
        with_shell_host(|host| host.on_desktop_visibility(visible)).unwrap_or(false)
    }

    fn on_desktop_scale(&mut self, scale: f32) -> bool {
        with_shell_host(|host| host.on_desktop_scale(scale)).unwrap_or(false)
    }

    fn on_desktop_viewport_size(&mut self, width: f32, height: f32) -> bool {
        with_shell_host(|host| host.on_desktop_viewport_size(width, height)).unwrap_or(false)
    }

    fn on_desktop_raw_input(
        &mut self,
        input: &auto_ui_runtime::ui::desktop_protocol::message::InputMsg,
    ) -> bool {
        let narrow = auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
        with_shell_host(|host| host.handle_desktop_raw_input(input, narrow)).unwrap_or(false)
    }

    fn desktop_ime_request(
        &self,
    ) -> Option<auto_ui_runtime::ui::desktop_protocol::message::ImeReq> {
        let narrow = auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
        with_shell_host(|host| host.desktop_ime_request(narrow)).flatten()
    }

    fn view(&self) -> View<ShellAutoMsg> {
        AUTOSCAPE_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let narrow = auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
        with_shell_host(|host| {
            with_auto_shell(|rt| {
                let _ = rt.sync_from_host(host, narrow);
                if let Some(frame) = rt.frame() {
                    let outlet = render_outlet_content(host, frame.revision);
                    project_auto_view(&frame, &outlet)
                } else {
                    View::col()
                        .padding(16)
                        .child(View::text("AutoScape .at frame unavailable"))
                        .build()
                }
            })
            .unwrap_or_else(|| {
                View::col()
                    .padding(16)
                    .child(View::text("AutoScape .at shell not installed"))
                    .build()
            })
        })
        .unwrap_or_else(|| {
            View::col()
                .padding(16)
                .child(View::text("AutoScape host not installed"))
                .build()
        })
    }
}

/// 测试辅助：在已发布的 `PackageFrame::view()` 中查找带匹配事件键与消息的 `WidgetEvent`。
pub fn find_frame_event<'a>(
    items: &'a [WidgetViewItem],
    event_key: &str,
    message: &str,
    label_filter: Option<&str>,
) -> Option<&'a WidgetEvent> {
    for item in items {
        let WidgetViewItem::Element(el) = item else {
            continue;
        };
        let label_matches = label_filter.is_none_or(|expected| {
            el.label.as_deref() == Some(expected)
                || prop(el, "text") == Some(expected)
                || prop(el, "placeholder") == Some(expected)
        });
        if label_matches {
            if let Some(ev) = el
                .events
                .iter()
                .find(|e| e.key.eq_ignore_ascii_case(event_key) && e.message == message)
            {
                return Some(ev);
            }
        }
        if let Some(found) = find_frame_event(&el.children, event_key, message, label_filter) {
            return Some(found);
        }
    }
    None
}

/// 测试辅助：收集 `PackageFrame::view()` 中的所有可见文本叶子（用于断定七区内容）。
pub fn collect_frame_texts(items: &[WidgetViewItem], out: &mut Vec<String>) {
    for item in items {
        match item {
            WidgetViewItem::Text(t) => out.push(t.clone()),
            WidgetViewItem::Element(el) => {
                if let Some(lbl) = &el.label {
                    out.push(lbl.clone());
                } else if let Some(text) = prop(el, "text") {
                    out.push(text.to_string());
                }
                collect_frame_texts(&el.children, out);
            }
            WidgetViewItem::Timer(_) => {}
        }
    }
}

pub fn shell_input_id_for_test() -> String {
    address_input_id()
}


#[cfg(test)]
mod shortcut_lazy_tests {
    use super::*;

    #[test]
    fn p058_shortcuts_extracted_with_lazy_compile_match_bindings() {
        let map = extract_shortcuts(&package_units()).expect("shortcut extraction");
        assert!(map.len() >= 30, "expected Chrome-aligned shortcuts from app.at, got {}", map.len());
        assert_eq!(map.get("Ctrl+L").map(String::as_str), Some("FocusAddress"));
        assert_eq!(map.get("Alt+D").map(String::as_str), Some("FocusAddress"));
        assert_eq!(map.get("F6").map(String::as_str), Some("FocusAddress"));
        assert_eq!(map.get("Ctrl+T").map(String::as_str), Some("NewTab"));
        assert_eq!(map.get("Ctrl+W").map(String::as_str), Some("CloseActiveTab"));
        assert_eq!(map.get("Ctrl+F4").map(String::as_str), Some("CloseActiveTab"));
        assert_eq!(map.get("Ctrl+Tab").map(String::as_str), Some("NextTab"));
        assert_eq!(map.get("Ctrl+Shift+Tab").map(String::as_str), Some("PrevTab"));
        assert_eq!(map.get("Ctrl+1").map(String::as_str), Some("SelectTab1"));
        assert_eq!(map.get("Ctrl+9").map(String::as_str), Some("SelectLastTab"));
        assert_eq!(map.get("Ctrl+Shift+A").map(String::as_str), Some("ToggleTabSearch"));
        assert_eq!(map.get("Alt+ArrowLeft").map(String::as_str), Some("Back"));
        assert_eq!(map.get("Alt+ArrowRight").map(String::as_str), Some("Forward"));
        assert_eq!(map.get("Alt+Home").map(String::as_str), Some("GoHome"));
        assert_eq!(map.get("Ctrl+J").map(String::as_str), Some("OpenDownloadsPanel"));
        assert_eq!(map.get("Ctrl+Shift+B").map(String::as_str), Some("ToggleFavoritesBar"));
        assert_eq!(map.get("Ctrl+Shift+I").map(String::as_str), Some("OpenDevTools"));
        assert_eq!(map.get("F5").map(String::as_str), Some("Refresh"));
        assert_eq!(map.get("Ctrl+Shift+R").map(String::as_str), Some("HardRefresh"));
        assert_eq!(map.get("Ctrl+F5").map(String::as_str), Some("HardRefresh"));
        assert_eq!(map.get("F11").map(String::as_str), Some("ToggleFullscreen"));
        assert_eq!(map.get("Ctrl+N").map(String::as_str), Some("NewWindow"));
        for (k, v) in &map {
            assert!(!k.is_empty() && !k.contains(':'));
            assert!(!v.is_empty());
        }
    }
}
