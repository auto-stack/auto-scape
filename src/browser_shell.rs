//! PLAN-1118 AutoScape 本地浏览器七区外壳。
//!
//! 接缝合同（T-01 冻结，见 auto-lang `docs/plans/1118-*.md` §8 T-01）：
//!
//! - **七区**：标题/菜单栏（文件/查看/导航/收藏）、地址栏（后退/前进/
//!   刷新-停止/输入 + `Ctrl+L`）、右侧工具栏（收藏当前页/收藏面板/窗口
//!   菜单）、页签行（`Ctrl+T` 新建、`Ctrl+W` 关闭、点击切换）、收藏栏
//!   （`Ctrl+D` 添加、打开、删除、重启保留）、中央内容区（guest AutoFrame
//!   或内建 Gallery 目录——非 guest 原生内容进入同一视口）、底部状态栏
//!   （已提交来源、加载/错误阶段、悬停目录链接目标）。
//! - **导航**：每页签独立 `nav_generation`（进行中请求代次）、已提交地址、
//!   历史游标与视口。受理导航 = 代次推进 + **分段装载**（`begin_open` 真实
//!   编译成票据）；挂载 = 下一 tick `mount_open` 前核代次与容量——停止/
//!   新请求/关页使旧票据失效（drop 即引擎释放，零 session/零 UI 效果）。
//!   成功的新目标提交一次（标题/地址/历史截断前进/视口）；后退/前进只移
//!   游标，未驻留的历史页按原地址显式重开（不加历史）；刷新不加历史。
//!   失败保留已提交页面并单独给出失败请求与重试入口。
//! - **身份与解析**：冻结注册表 `app://auto.demo.counter/`（Counter）、
//!   `app://auto.demo.clock/`（Clock）、`app://auto.gallery/`（内建目录，
//!   零 guest/零编译/零监听）。地址输入归一化：trim → 显示名（大小写不
//!   敏感）/裸 identity → `app://<identity>/`（补根路由）→ ase-m0
//!   `parse_app_uri` 单一语法源严格解析 → 冻结表 lookup；未登记具名拒，
//!   已提交地址不变。
//! - **会话层**：原样复用 [`AseSessionHost`]（两活上限/选中车道/close
//!   代次/Clock 唤醒）；每页签至多一个 guest 会话，导航替换在新目标可
//!   呈现后释放旧会话；容量不足具名拒并保留已提交页面。
//! - **收藏/配置**：`~/.config/autoos/apps/autoscape/bookmarks.json`
//!   （env `AUTOSCAPE_HOME` 覆盖根，隔离测试），原子写经既有
//!   `auto_host_runtime::state_file::atomic_write`；读写失败向外壳报告并
//!   保留最后有效配置。
//!
//! 本模块不复制 FFI/解析/窗口，不修改 980/981 模块；观察口与负控共用
//! 同一真实调用边界。

use ase_m0::autoweb::WebAddress;
use auto_ui_runtime::ui::ace_node_desktop::{
    current_session, selected_package_view, NodeDesktopMsg, StepOutcome,
};
use auto_ui_runtime::ui::ase_gallery::{
    self, CatalogEntry, Preview, PreviewKind, TODO_IDENTITY, TODO_SESSION_KEY,
};
use auto_ui_runtime::ui::ase_m0_sessions::{AseApp, AseOpenTicket, AseSessionHost};
use auto_ui_runtime::ui::autoweb_nav::{AutowebNavOptions, WebNavWorker};
use auto_ui_runtime::ui::component::FocusRequest;
use auto_ui_runtime::ui::{Component, View};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

/// 冻结的 Counter 演示身份（源：auto-lang `experimental/ase-m0/fixtures/
/// counter-a/main.at`）。
pub const SHELL_IDENTITY_COUNTER: &str = "auto.demo.counter";
/// 冻结的 Clock 演示身份（源：`fixtures/clock/main.at`）。
pub const SHELL_IDENTITY_CLOCK: &str = "auto.demo.clock";
/// 冻结的内建 Gallery 目录身份（元数据页，零 guest）。
pub const SHELL_IDENTITY_GALLERY: &str = "auto.gallery";
/// PLAN-010：空白新页签规范地址。
pub const SHELL_ADDRESS_BLANK: &str = "about:blank";
/// PLAN-058：默认启动页规范地址（标签页标题显示「新标签页」）。
pub const SHELL_ADDRESS_START: &str = "about:start";

/// PLAN-014：浏览历史页地址（Auto 原生内部视图）。
pub const SHELL_ADDRESS_HISTORY: &str = "app://auto.history/";
/// PLAN-046：统一设置页地址（`app://auto.settings/`）。
pub const SHELL_ADDRESS_SETTINGS: &str = "app://auto.settings/";
/// PLAN-054：设置页分区别名（统一打开独立 `浏览器设置` Tab 并切到对应分区）。
pub const SHELL_ADDRESS_SETTINGS_PROXY: &str = "app://auto.settings/proxy";
pub const SHELL_ADDRESS_SETTINGS_EXTENSIONS: &str = "app://auto.settings/extensions";
pub const SHELL_ADDRESS_EXTENSIONS: &str = "app://auto.extensions/";
pub const SHELL_ADDRESS_SETTINGS_PRIVACY: &str = "app://auto.settings/privacy";
pub const SHELL_ADDRESS_SETTINGS_PERMISSIONS: &str = "app://auto.settings/permissions";
pub const SHELL_ADDRESS_SETTINGS_SHORTCUTS: &str = "app://auto.settings/shortcuts";
/// 冻结的 Todo 演示身份（PLAN-1128；原 Gallery 013，经 1111/1112 本地绑定）。
pub use auto_ui_runtime::ui::ase_gallery::TODO_IDENTITY as SHELL_IDENTITY_TODO;

/// 外壳身份 → 会话层 app key（Todo 的 1111/1112 登记 key 为 `todo`，其余
/// 与身份同名）。
fn session_key_of(identity: &str) -> &str {
    if identity == TODO_IDENTITY {
        TODO_SESSION_KEY
    } else {
        identity
    }
}

/// 窄窗判据（逻辑 px）：低于此宽度收藏栏自动收纳、页签标题截断（次要
/// 工具经窗口菜单 ⋯ 保持可达）。
pub const NARROW_WINDOW_PX: f32 = 720.0;

// ---------------------------------------------------------------------------
// 地址与应用身份
// ---------------------------------------------------------------------------

/// 外壳冻结登记表的一项。
#[derive(Clone, Debug)]
pub struct ShellApp {
    pub identity: String,
    pub display: String,
    pub kind: ShellAppKind,
}

#[derive(Clone, Debug)]
pub enum ShellAppKind {
    /// 普通 Node 应用（真实 ASE 会话；源为显式路径）。
    Node { path: String },
    /// 内建目录页（元数据渲染，零装载）。
    Gallery,
    /// AutoWeb 只读网络文档（PLAN-1119；HTTPS/`autoweb://` 同一导航入口）。
    WebDoc,
    /// PLAN-004：Windows 系统 WebView2 网页页签（仅 `--webview-probe` 模式启用）。
    WebView,
    /// PLAN-058：默认启动页（`about:start`，零 guest / 零 WebView2）。
    Start,
    /// PLAN-010：空白页签（`about:blank`，零 guest / 零 WebView2）。
    Blank,
    /// PLAN-014：浏览历史页（`app://auto.history/`，Auto 原生内部视图，
    /// 零 guest / 零 WebView2；不生成访问记录）。
    History,
    /// PLAN-046：统一设置页（`app://auto.settings/`，Auto 原生内部视图）。
    Settings,
    /// PLAN-021：APE 原生工具页签（`ape://<plugin_id>/<tab_type>#<ape_tab_id>`）。
    ApeToolTab {
        plugin_id: String,
        tab_type: String,
        ape_tab_id: String,
    },
}

impl ShellApp {
    pub fn canonical(&self) -> String {
        format!("app://{}/", self.identity)
    }
}

/// 一个已解析的导航目标（提交/历史/收藏记录的规范形态）。
#[derive(Clone, Debug)]
pub struct ResolvedTarget {
    pub identity: String,
    pub display: String,
    pub canonical: String,
    pub kind: ShellAppKind,
    /// 网络目标的已解析地址（`WebDoc` 恒有；本地/ADD 目标为 None）。
    pub web: Option<WebAddress>,
    /// PLAN-006：`add://` 直读 AutoDown 目标。
    pub add: Option<crate::add_doc::AddAddress>,
}

/// 解析失败（具名；不改变已提交状态）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveRefusal(pub String);

/// 输入归一化 + 严格解析 + 冻结表 lookup（T-01 冻结规则）。
///
/// - trim 后为空 → 具名拒。
/// - 网络写法（`https://`/`autoweb://`/`http://`）→ ase-m0
///   `parse_web_address` 单一语法源（别名映射/降级拒/userinfo 拒/片段
///   剥离），不走 app 表（PLAN-1119）。
/// - 含 `://` → 原样交严格解析（scheme 非 `app` 具名拒）。
/// - 不含 scheme → 先试显示名（大小写不敏感），再按裸 identity 补
///   `app://<input>/`（输入尾部 `/` 保留），随后严格解析。
/// - 严格解析复用 ase-m0 `parse_app_uri`（单一语法源：小写 authority、
///   仅根路由、无 userinfo/port/query/fragment）。
/// - 解析通过但身份未登记 → 具名拒。
pub fn resolve_address(input: &str, apps: &[ShellApp]) -> Result<ResolvedTarget, ResolveRefusal> {
    resolve_address_with_webview(input, apps, false)
}

fn parse_webview_url(input: &str) -> Result<ResolvedTarget, ResolveRefusal> {
    let Some((_, rest)) = input.split_once("://") else {
        return Err(ResolveRefusal(format!("resolve: invalid web URL {input:?}")));
    };
    if rest.is_empty()
        || rest.starts_with('/')
        || input.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ResolveRefusal(format!("resolve: invalid web URL {input:?}")));
    }
    let url = reqwest::Url::parse(input)
        .map_err(|e| ResolveRefusal(format!("resolve: invalid web URL {input:?}: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.cannot_be_a_base() {
        return Err(ResolveRefusal(format!("resolve: invalid web URL {input:?}")));
    }
    let Some(host) = url.host_str().filter(|h| !h.is_empty()) else {
        return Err(ResolveRefusal(format!("resolve: web URL missing host {input:?}")));
    };
    Ok(ResolvedTarget {
        identity: format!("webview:{host}"),
        display: host.to_string(),
        canonical: url.as_str().to_string(),
        kind: ShellAppKind::WebView,
        web: None,
        add: None,
    })
}

fn looks_like_bare_web_host(input: &str) -> bool {
    if input.is_empty()
        || input.contains("://")
        || input.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let authority = input.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !h.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return false,
        None => authority,
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
}

/// PLAN-004 / PLAN-010：`webview_enabled == true` 时将 `http://` 与 `https://`
/// 路由到系统 WebView2，并对裸域名/主机（如 `bilibili.com`、`localhost:8080`）
/// 默认按 HTTPS-First 补全 `https://`；`false` 时保持默认 PLAN-1119 路由语义不变。
pub fn resolve_address_with_webview(
    input: &str,
    apps: &[ShellApp],
    webview_enabled: bool,
) -> Result<ResolvedTarget, ResolveRefusal> {
    let input = input.trim();
    if input.is_empty() {
        return Err(ResolveRefusal("empty address".to_string()));
    }
    if input.eq_ignore_ascii_case(SHELL_ADDRESS_START) {
        return Ok(ResolvedTarget {
            identity: "about.start".to_string(),
            display: "新标签页".to_string(),
            canonical: SHELL_ADDRESS_START.to_string(),
            kind: ShellAppKind::Start,
            web: None,
            add: None,
        });
    }
    if input.eq_ignore_ascii_case(SHELL_ADDRESS_BLANK) {
        return Ok(ResolvedTarget {
            identity: "about.blank".to_string(),
            display: "新标签页".to_string(),
            canonical: SHELL_ADDRESS_BLANK.to_string(),
            kind: ShellAppKind::Blank,
            web: None,
            add: None,
        });
    }
    if input.trim_end_matches('/').eq_ignore_ascii_case("app://auto.history") {
        return Ok(ResolvedTarget {
            identity: "auto.history".to_string(),
            display: "浏览历史".to_string(),
            canonical: SHELL_ADDRESS_HISTORY.to_string(),
            kind: ShellAppKind::History,
            web: None,
            add: None,
        });
    }
    let settings_trimmed = input.trim_end_matches('/');
    if settings_trimmed.eq_ignore_ascii_case("app://auto.settings") {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if settings_trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PROXY) {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS_PROXY.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if settings_trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_EXTENSIONS)
        || settings_trimmed.eq_ignore_ascii_case("app://auto.extensions")
    {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS_EXTENSIONS.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if settings_trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PRIVACY) {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS_PRIVACY.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if settings_trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PERMISSIONS) {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS_PERMISSIONS.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if settings_trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_SHORTCUTS) {
        return Ok(ResolvedTarget {
            identity: "auto.settings".to_string(),
            display: "浏览器设置".to_string(),
            canonical: SHELL_ADDRESS_SETTINGS_SHORTCUTS.to_string(),
            kind: ShellAppKind::Settings,
            web: None,
            add: None,
        });
    }
    if let Some((scheme, _)) = input.split_once("://") {
        if scheme.eq_ignore_ascii_case("add") {
            let addr = crate::add_doc::parse_add_address(input).map_err(ResolveRefusal)?;
            return Ok(ResolvedTarget {
                identity: format!("add:{}", addr.web.host),
                display: addr.web.host.clone(),
                canonical: addr.display_address(),
                kind: ShellAppKind::WebDoc,
                web: None,
                add: Some(addr),
            });
        }
    }
    if webview_enabled {
        if let Some((scheme, _)) = input.split_once("://") {
            let scheme_lower = scheme.to_ascii_lowercase();
            if matches!(scheme_lower.as_str(), "http" | "https") {
                return parse_webview_url(input);
            }
        }
    }
    // PLAN-1119：网络写法先行——协议层具名拒绝（含 http 降级拒）。
    if let Some((scheme, _)) = input.split_once("://") {
        if matches!(
            scheme.to_ascii_lowercase().as_str(),
            "https" | "autoweb" | "http"
        ) {
            let address = ase_m0::autoweb::parse_web_address(input)
                .map_err(|e| ResolveRefusal(format!("resolve: {e}")))?;
            return Ok(ResolvedTarget {
                identity: format!("web:{}", address.host),
                display: address.host.clone(),
                canonical: address.display_address(),
                kind: ShellAppKind::WebDoc,
                web: Some(address),
                add: None,
            });
        }
    }
    let candidate = if input.contains("://") {
        // 根路由缺省补全：`app://identity` → `app://identity/`（地址栏友好
        // 归一化；其余语法面仍交严格解析拒绝）。
        match input.split_once("://") {
            Some((scheme, authority)) if scheme == "app" && !authority.contains('/') => {
                format!("{input}/")
            }
            _ => input.to_string(),
        }
    } else if let Some(app) = apps
        .iter()
        .find(|a| a.display.eq_ignore_ascii_case(input) || a.identity.eq_ignore_ascii_case(input))
    {
        app.canonical()
    } else if webview_enabled && looks_like_bare_web_host(input) {
        return parse_webview_url(&format!("https://{input}"));
    } else {
        format!("app://{input}/")
    };
    let parsed =
        ase_m0::parse_app_uri(&candidate).map_err(|e| ResolveRefusal(format!("resolve: {e}")))?;
    let app = apps
        .iter()
        .find(|a| a.identity == parsed.identity)
        .ok_or_else(|| {
            ResolveRefusal(format!(
                "resolve: identity {:?} is not registered (supported: {:?})",
                parsed.identity,
                apps.iter().map(|a| a.identity.as_str()).collect::<Vec<_>>()
            ))
        })?;
    Ok(ResolvedTarget {
        identity: app.identity.clone(),
        display: app.display.clone(),
        canonical: app.canonical(),
        kind: app.kind.clone(),
        web: None,
        add: None,
    })
}

/// PLAN-025: Interactive omnibox resolver that preserves strict protocol refusal
/// (delegates to [`resolve_address_with_webview`] first) and routes plain text
/// queries to the configured [`SearchEngine`] only when WebView2 is enabled and
/// input is not an explicit/forbidden URI scheme.
pub fn resolve_address_with_search(
    input: &str,
    apps: &[ShellApp],
    webview_enabled: bool,
    search: Option<&crate::daily_browsing::SearchEngine>,
) -> Result<ResolvedTarget, ResolveRefusal> {
    match resolve_address_with_webview(input, apps, webview_enabled) {
        Ok(target) => Ok(target),
        Err(refusal) => {
            let trimmed = input.trim();
            if webview_enabled
                && !trimmed.is_empty()
                && !crate::daily_browsing::is_explicit_or_forbidden_scheme(trimmed)
            {
                if let Some(engine) = search {
                    let url = engine.build_search_url(trimmed);
                    if let Ok(mut target) = parse_webview_url(&url) {
                        target.display = format!("{trimmed} - {}", engine.label());
                        return Ok(target);
                    }
                }
            }
            Err(refusal)
        }
    }
}

/// 权威 fixture 根解析：env `ASE_M0_TEXT_ROOT` → 组内 auto-lang 兄弟树
/// （与 ase_m0_sessions 测试同型；两级皆缺 → None，具名准备失败）。
pub fn resolve_fixture_root() -> Option<PathBuf> {
    if let Ok(root) = std::env::var("ASE_M0_TEXT_ROOT") {
        if !root.trim().is_empty() {
            return Some(PathBuf::from(root));
        }
    }
    let sibling =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../auto-lang/experimental/ase-m0/fixtures");
    sibling.exists().then(|| sibling)
}

/// 组装冻结登记表（Counter/Clock 指向 fixture_root 下的权威源）。
pub fn shell_app_table(fixture_root: &Path) -> Vec<ShellApp> {
    let node = |identity: &str, display: &str, file: &str| ShellApp {
        identity: identity.to_string(),
        display: display.to_string(),
        kind: ShellAppKind::Node {
            path: fixture_root.join(file).to_string_lossy().to_string(),
        },
    };
    vec![
        node(SHELL_IDENTITY_COUNTER, "Counter", "counter-a/main.at"),
        node(SHELL_IDENTITY_CLOCK, "Clock", "clock/main.at"),
        ShellApp {
            identity: SHELL_IDENTITY_GALLERY.to_string(),
            display: "Gallery".to_string(),
            kind: ShellAppKind::Gallery,
        },
    ]
}

// ---------------------------------------------------------------------------
// 收藏与配置（宿主用户配置目录；独立于 app 数据根）
// ---------------------------------------------------------------------------

/// 收藏路由提示（PLAN-006：旧配置缺省 `route` 时保留历史 AutoWeb 语义，
/// 不按 URL 扩展名猜测，也不将旧 HTTPS 收藏静默变为普通 WebView 网站）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BookmarkRoute {
    AutowebLegacy,
    AddDoc,
    WebView,
    App,
}

fn default_open_as() -> String {
    "tab".to_string()
}

/// 一条收藏（标题 + 规范地址 + 打开方式；M0 冻结 open_as="tab"）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub address: String,
    #[serde(default = "default_open_as")]
    pub open_as: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<BookmarkRoute>,
}

/// 收藏存储 owner：`<root>/bookmarks.json`，原子写。
#[derive(Clone, Debug)]
pub struct BookmarkStore {
    root: PathBuf,
}

/// 收藏配置根：env `AUTOSCAPE_HOME` → 该目录本身；缺省
/// `~/.config/autoos/apps/autoscape`（与 desktop_config 同布局约定）。
pub fn autoscape_config_root() -> Option<PathBuf> {
    if let Ok(home) = std::env::var("AUTOSCAPE_HOME") {
        if !home.trim().is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    Some(
        dirs::home_dir()?
            .join(".config")
            .join("autoos")
            .join("apps")
            .join("autoscape"),
    )
}

/// 读取结果：文件缺席 = 空表（Ok）；坏 JSON = 具名错误 + 空表可用
/// （盘上旧有效写入不被覆盖，等待下次成功保存修复）。
#[derive(Debug)]
pub enum BookmarkLoad {
    Loaded(Vec<Bookmark>),
    Missing(Vec<Bookmark>),
    Corrupt {
        message: String,
        fallback: Vec<Bookmark>,
    },
}

impl BookmarkStore {
    pub fn new(root: PathBuf) -> Self {
        BookmarkStore { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self) -> PathBuf {
        self.root.join("bookmarks.json")
    }

    pub fn load(&self) -> BookmarkLoad {
        match std::fs::read_to_string(self.path()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BookmarkLoad::Missing(Vec::new()),
            Err(e) => BookmarkLoad::Corrupt {
                message: format!("read {}: {e}", self.path().display()),
                fallback: Vec::new(),
            },
            Ok(text) => match serde_json::from_str::<Vec<Bookmark>>(&text) {
                Ok(list) => BookmarkLoad::Loaded(list),
                Err(e) => BookmarkLoad::Corrupt {
                    message: format!("parse {}: {e}", self.path().display()),
                    fallback: Vec::new(),
                },
            },
        }
    }

    /// 原子写（tempfile 同目录 + rename；失败保留盘上旧内容）。
    pub fn save(&self, bookmarks: &[Bookmark]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_string_pretty(bookmarks)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        auto_host_runtime::state_file::atomic_write(&self.path(), bytes.as_bytes())
    }
}

// ---------------------------------------------------------------------------
// 页签与导航
// ---------------------------------------------------------------------------

/// 历史记录路由身份（PLAN-008：同一页签内跨应用、文档与网页重开时保留路由边界）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRoute {
    App,
    AddDoc,
    WebView,
    AutowebLegacy,
}

/// 一条历史记录（地址 + 提交时标题 + 内容路由）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub address: String,
    pub title: String,
    pub route: HistoryRoute,
}

/// 已提交的网络只读文档页（PLAN-1119；一次可呈现时与地址/历史/视口
/// 一起提交——已下载描述不构成已打开文档）。
#[derive(Clone, Debug)]
pub struct WebDocPage {
    /// 保留写法的地址（历史/收藏形态）。
    pub address: String,
    /// 规范 https URL。
    pub canonical: String,
    pub title: String,
    pub release: String,
    pub app_id: String,
    /// 已验证的 AutoDown 源（sha256 与描述声明一致 + 只读准入通过）。
    pub body: String,
    pub sha256_hex: String,
    /// PLAN-079: Local base directory for resolving relative offline media
    /// paths (`assets/...`, `./...`) in AutoDown clips and local `.ad` docs.
    pub base_dir: Option<PathBuf>,
    /// PLAN-079: Offline cached media assets attached to this clip (images + videos).
    pub media_assets: Vec<crate::web_clipper::ClipMediaAsset>,
}

/// 已提交页面（导航在新目标可呈现时一次提交）。
#[derive(Clone, Debug)]
pub struct CommittedPage {
    pub target: ResolvedTarget,
    /// 该页签持有的 guest 会话（Gallery/新页签/网络文档为 None）。
    pub session: Option<usize>,
    /// 网络只读文档内容（`WebDoc` 提交时恒有；本地目标为 None）。
    pub web: Option<WebDocPage>,
}

/// 导航受理模式（决定成功提交时的历史语义）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    /// 新目标（地址栏/目录卡片/收藏）：成功且地址不同 → 截断前进并追加。
    New,
    /// 刷新：不加历史。
    Refresh,
    /// 后退/前进命中的未驻留历史页：按原地址显式重开，不加历史、不动游标。
    Reopen,
}

/// 进行中的导航（每页签至多一个；generation 不匹配即整票失效）。
pub const SHELL_TICK_FAST_MS: u32 = 20;
pub const SHELL_TICK_IDLE_MS: u32 = 200;
pub const SHELL_TICK_CLOCK_MS: u32 = 100;

pub struct PendingNav {
    pub generation: u64,
    pub target: ResolvedTarget,
    pub mode: NavMode,
    /// `NavMode::Reopen` 目标游标（仅提交成功时落位）。
    pub target_cursor: Option<usize>,
    /// guest 目标的已装载票据（Gallery/WebDoc 为 None）。
    pub ticket: Option<AseOpenTicket>,
    /// 网络目标的取消旗标（PLAN-1119；置位后 worker 在下一 chunk/跳中止）。
    pub web: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// PLAN-004：系统 WebView2 进行中请求标记。
    pub is_webview: bool,
    /// PLAN-056：`ContentLoading` 已到达、文档正在流式解析与绘制（无需再等 `NavigationCompleted`）。
    pub webview_streaming: bool,
    /// PLAN-014：成功提交时是否计入全局浏览历史（会话/故障恢复等
    /// 非用户主动访问置 false）。
    pub visit: bool,
}

/// 最近一次失败请求（独立展示 + 重试入口；不动已提交页面）。
#[derive(Clone, Debug)]
pub struct NavFailure {
    pub address: String,
    pub message: String,
    pub generation: u64,
    pub is_crash: bool,
}

/// PLAN-066: Aggregated failed subresource domain for ZeroOmega AutoSwitch quick-add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedResourceDomain {
    pub pattern: String,
    pub sample_host: String,
    pub count: usize,
    pub last_error: String,
    pub selected: bool,
}

/// 一个页签（轻量元数据；与实际驻留会话分离）。
pub struct ShellTab {
    pub id: usize,
    pub history: Vec<HistoryEntry>,
    pub cursor: usize,
    pub committed: Option<CommittedPage>,
    pub pending: Option<PendingNav>,
    pub failure: Option<NavFailure>,
    pub nav_generation: u64,
    /// PLAN-066: Failed subresource domains captured for the current navigation.
    pub failed_resources: std::collections::BTreeMap<String, FailedResourceDomain>,
    /// PLAN-013：惰性恢复目标（后台页签首次选中时才装载）。
    pub deferred_restore: Option<crate::session_store::SavedTab>,
    /// PLAN-013：WebView2 渲染进程或共享浏览器进程故障标记。
    pub webview_crashed: bool,
    pub webview_env_gen: u64,
    /// PLAN-1128：目录页上的教程/源码预览（非 guest；不改变已提交地址与
    /// 历史）。导航离开目录时清空。
    pub preview: Option<Preview>,
    /// 最近一次预览拒绝（具名；已提交页面与历史不动）。
    pub preview_error: Option<String>,
    /// PLAN-004 / PLAN-008：WebView2 网页段内历史与标题投影。
    pub webview_can_go_back: bool,
    pub webview_can_go_forward: bool,
    pub webview_segment_synced: bool,
    pub webview_title: Option<String>,
    pub webview_url: Option<String>,
    /// PLAN-026：页签固定、分组、音频/静音与阅读模式返回地址。
    pub pinned: bool,
    pub group_id: Option<String>,
    pub playing_audio: bool,
    pub muted: bool,
    pub reader_source_url: Option<String>,
}

impl ShellTab {
    fn new_gallery(id: usize) -> Self {
        ShellTab {
            id,
            history: Vec::new(),
            cursor: 0,
            committed: None,
            pending: None,
            failure: None,
            nav_generation: 0,
            failed_resources: std::collections::BTreeMap::new(),
            deferred_restore: None,
            webview_crashed: false,
            webview_env_gen: 0,
            preview: None,
            preview_error: None,
            webview_can_go_back: false,
            webview_can_go_forward: false,
            webview_segment_synced: false,
            webview_title: None,
            webview_url: None,
            pinned: false,
            group_id: None,
            playing_audio: false,
            muted: false,
            reader_source_url: None,
        }
    }

    /// 页签标题（提交地址的显示名；无提交 = Gallery）。
    /// PLAN-049：在空白页/Gallery 上发起新导航时立即显示目标显示名或 URL，避免仍显示“新标签页”。
    pub fn title(&self) -> &str {
        if let Some(saved) = self.deferred_restore.as_ref() {
            return &saved.title;
        }
        if let Some(pending) = self.pending.as_ref() {
            let from_empty_home = self.committed.as_ref().is_none_or(|p| {
                matches!(
                    p.target.kind,
                    ShellAppKind::Start | ShellAppKind::Blank | ShellAppKind::Gallery
                )
            });
            if from_empty_home {
                if !pending.target.display.trim().is_empty() {
                    return &pending.target.display;
                }
                if !pending.target.canonical.trim().is_empty() {
                    return &pending.target.canonical;
                }
            }
        }
        if let Some(title) = self.webview_title.as_deref().filter(|t| !t.is_empty()) {
            if self
                .committed
                .as_ref()
                .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView))
            {
                return title;
            }
        }
        self.history
            .get(self.cursor)
            .map(|entry| entry.title.as_str())
            .unwrap_or("Gallery")
    }

    /// PLAN-049 / PLAN-053：地址栏实时显示的地址（优先加载中的 `pending` 目标 URL，
    /// 其次在空白页上保留最近一次导航失败的目标 URL，最后返回已提交地址）。
    pub fn display_address(&self) -> Option<&str> {
        if let Some(pending) = self.pending.as_ref() {
            let url = pending.target.canonical.as_str();
            if !url.trim().is_empty() {
                return Some(url);
            }
        }
        if self
            .committed
            .as_ref()
            .is_none_or(|p| matches!(p.target.kind, ShellAppKind::Start | ShellAppKind::Blank))
        {
            if let Some(failure) = self.failure.as_ref() {
                let url = failure.address.as_str();
                if !url.trim().is_empty() {
                    return Some(url);
                }
            }
        }
        self.committed_address()
    }

    pub fn committed_address(&self) -> Option<&str> {
        self.committed
            .as_ref()
            .map(|page| page.target.canonical.as_str())
    }
}

/// 一条导航事件（证据面）。
#[derive(Clone, Debug)]
pub struct NavEvent {
    pub tick: usize,
    pub tab: usize,
    pub generation: u64,
    pub action: &'static str,
    pub address: String,
    pub outcome: String,
}

/// 一条预览尝试（证据面：身份/类别/路径/摘要/核验结果；失败具名）。
#[derive(Clone, Debug)]
pub struct PreviewEvent {
    pub tick: usize,
    pub identity: String,
    pub kind: String,
    pub path: String,
    pub sha256: String,
    pub verified: bool,
    pub message: Option<String>,
}

/// 菜单（七区：标题/菜单栏）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMenu {
    File,
    View,
    Nav,
    Favorites,
    Window,
}

/// 外壳脚本动作（e2e exe 与 CPU 测试同一边界；窗口按钮同一 on 消息面）。
#[derive(Clone, Debug)]
pub enum ShellAction {
    Navigate(String),
    Back,
    Forward,
    Refresh,
    Stop,
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    Click(usize),
    FavoriteAdd,
    FavoriteDelete(usize),
    /// 从收藏打开（索引序；与收藏栏按钮同一消息面）。
    FavoriteOpen(usize),
    /// 地址栏提交（编辑态写入 + 统一导航入口；与回车同一消息面）。
    BarOpen(String),
    ToggleBar,
    TogglePanel,
    HoverIn(String),
    HoverOut,
    /// PLAN-1128：目录关键词筛选（空 = 全部）。
    CatalogFilter(String),
    /// 打开登记教程预览（身份；零 guest）。
    PreviewTutorial(String),
    /// 打开第 idx 份登记源码预览（身份，索引；零 guest）。
    PreviewSource(String, usize),
    /// 关闭预览回到目录索引。
    ClosePreview,
    /// 包视图业务输入（真实 980 typed 队列；与脚本同一边界）。
    PackageInput {
        message: String,
        occurrence: usize,
        text: Option<String>,
    },
    /// PLAN-004：WebView2 探针脚本动作（仅 `--webview-probe` 使用）。
    WebViewWait(String),
    WebViewWaitErr(String),
    WebViewWaitEval(String),
    WebViewEval {
        key: String,
        script: String,
    },
    /// 真实鼠标点击页面元素（仅 `--webview-probe`）。
    WebViewClick(String),
    /// PLAN-017：打开或关闭下载快速面板、控制其中一个任务、打开下载中心
    /// （与外壳按钮走同一条宿主路径）。
    DownloadsPanel(bool),
    /// 等到刚发起的那个下载（没有则面板第一行）处于给定状态。
    DownloadState(String),
    DownloadControlLast(String),
    DownloadControl { index: usize, action: String },
    /// 等到网页上的原生下载浮层可见且包含目标按钮，再对其投递点击消息。
    DownloadPopupWait(String),
    DownloadPopupClick(String),
    DownloadCenter,
    /// PLAN-019：`browsing:<kind>` 打开面板并确认清除该类别；`browsing:cancel`
    /// 取消待确认操作。与外壳按钮走同一条宿主路径。
    BrowsingOpen,
    BrowsingClear(String),
    BrowsingCancel,
    /// PLAN-019：等到任何一次清除报告到达，供脚本在结果落定后收尾。
    BrowsingWaitReport,
    DownloadWait { step: String, size: Option<u64> },
    FocusAddressBar,
    FocusWebView,
    ToggleWindowMenu,
    ResizeWindow {
        width: i32,
        height: i32,
    },
    /// PLAN-013：会话恢复与故障重试脚本动作。
    RestoreSession,
    DismissSessionRecovery,
    RetryFailed,
    WebViewCrashRenderer,
    WebViewCrashGpu,
    WebViewCrashBrowser,
    /// PLAN-025：日用浏览、查找、缩放、代理/扩展/DevTools 脚本动作。
    ReopenClosedTab,
    FindOpen(String),
    FindNext,
    FindPrev,
    FindClose,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    OpenDevTools,
    OpenProxyPanel,
    OpenExtensionsPanel,
    /// PLAN-026：页签固定/静音、阅读模式、导出 PDF/文档、导出书签 HTML。
    PinActiveTab,
    MuteActiveTab,
    EnterReaderMode,
    ExportPage(String),
    ExportBookmarksHtml(String),
}

/// AutoScape 浏览器宿主：冻结登记表 + 页签表 + 导航状态机 + 收藏 +
/// guest 会话层（[`AseSessionHost`] 原样复用）。
pub struct AutoscapeHost {
    apps: Vec<ShellApp>,
    fixture_root: PathBuf,
    store: BookmarkStore,
    sessions: AseSessionHost,
    tabs: Vec<ShellTab>,
    active: usize,
    next_tab_id: usize,
    bookmarks: Vec<Bookmark>,
    /// PLAN-1128：轻量目录登记（Counter/Clock/Todo；不内嵌执行闭包）。
    catalog: Vec<CatalogEntry>,
    /// 目录关键词筛选（标题/分类/关键词/身份/摘要，大小写不敏感）。
    catalog_filter: String,
    /// 预览真实读取计量（V-02：目录/搜索零读取，预览只读其局部资料）。
    catalog_reads: u64,
    catalog_bytes: u64,
    /// 预览尝试日志（成功/拒绝均具名；不改已提交页面）。
    pub preview_log: Vec<PreviewEvent>,
    /// 已登记 Todo 工程根（未登记 → None；目录/Todo 条目仍可出现）。
    todo_project: Option<PathBuf>,
    show_favorites_bar: bool,
    favorites_bar_new_tab_only: bool,
    favorites_panel_open: bool,
    open_menu: Option<ShellMenu>,
    site_permission_prompt: Option<crate::site_permissions::PermissionPrompt>,
    site_permission_rules: Vec<crate::site_permissions::SiteRule>,
    /// The last download panel seen on the UI thread, for evidence gathered elsewhere.
    downloads_seen: std::sync::RwLock<crate::downloads::Panel>,
    /// Test-only override for `.at` shell rendering checks without a live service.
    downloads_override: Option<crate::downloads::Panel>,
    site_permission_error: String,
    /// PLAN-019：浏览数据与隐私面板的待确认操作、最近结果与站点范围。
    browsing_pending: Option<crate::browsing_data::ClearRequest>,
    browsing_report: Option<crate::browsing_data::ClearReport>,
    browsing_error: String,
    browsing_site: Option<crate::browsing_data::SiteScope>,
    browsing_next_id: i32,
    /// 地址栏编辑态（None = 显示已提交来源）。
    address_editing: Option<String>,
    /// 状态栏悬停目标（MouseArea enter/exit 驱动）。
    hover_hint: Option<String>,
    /// PLAN-1119：网络导航选项（信任根/限额；测试注入隔离 CA）。
    web_options: AutowebNavOptions,
    /// PLAN-1119：网络导航 worker（首次网络导航时惰性启动）。
    web_worker: Option<WebNavWorker>,
    /// PLAN-006：`add://` 直读 AutoDown worker（首次 `add://` 导航时惰性启动）。
    add_worker: Option<crate::add_doc::AddDocWorker>,
    /// PLAN-004：Windows 系统 WebView2 探针（仅 `--webview-probe` 启用）。
    #[cfg(windows)]
    webview_options: Option<crate::webview_probe::WebViewProbeOptions>,
    #[cfg(windows)]
    webview_commands: Vec<crate::webview_probe::WebViewCommand>,
    #[cfg(windows)]
    webview_sync_started: bool,
    #[cfg(windows)]
    webview_evidence: Option<serde_json::Value>,
    #[cfg(windows)]
    webview_evidence_idle_synced: bool,
    /// PLAN-011：自定义无标题栏模式（独立窗口默认启用；测试可显式覆写）。
    custom_titlebar_override: Option<bool>,
    /// PLAN-012：地址栏焦点态测试覆写。
    address_focused_override: Option<bool>,
    /// 待执行的地址栏聚焦（take_focus_request 消费一次）。
    focus_epoch: Arc<AtomicU64>,
    focus_address: bool,
    pub nav_log: Vec<NavEvent>,
    pub errors: Vec<String>,
    script: Vec<(usize, ShellAction)>,
    script_cursor_tick: usize,
    tick_no: usize,
    /// 脚本收口要求关窗：下一个 tick 在主线程执行 `close_all`（资源终态）。
    shutdown_requested: bool,
    shutdown_result: Option<Result<(), String>>,
    /// PLAN-013：会话快照持久化与恢复状态。
    session_store: crate::session_store::SessionStore,
    session_lock: Option<crate::session_store::SessionLock>,
    is_session_writer: bool,
    recovery_candidate: Option<crate::session_store::SessionRecoveryCandidate>,
    has_user_browsed: bool,
    session_load_state: String,
    session_last_save_error: Option<String>,
    session_writes_count: u64,
    session_restored_count: u64,
    session_dismissed: bool,
    session_write_error_override: Option<String>,
    last_crashed_env_gen: u64,
    /// PLAN-014：全局浏览历史（独立 `history.json`；单写入者复用 SessionLock）。
    history_store: crate::history_store::HistoryStore,
    history: crate::history_store::HistoryData,
    settings_store: crate::settings_store::SettingsStore,
    settings: crate::settings_store::BrowserSettings,
    settings_status: String,
    top_sites_store: crate::history_store::TopSitesStore,
    top_sites_prefs: crate::history_store::TopSitesPrefs,
    top_sites_visual_epoch: Arc<AtomicU64>,
    favicon_fetch_attempted: std::collections::HashSet<String>,
    history_dirty: bool,
    history_dirty_since: Option<std::time::Instant>,
    history_load_state: String,
    history_last_save_error: Option<String>,
    history_writes_count: u64,
    history_save_error_override: Option<String>,
    /// PLAN-014：历史页查询状态（过滤器、已加载页、清空确认）。
    history_filter: String,
    history_view_records: Vec<crate::history_store::HistoryRecord>,
    history_view_has_more: bool,
    history_clear_confirm: bool,
    /// PLAN-021：AutoScape APE 宿主（Tier-1 三层解耦 + 后台 AV 工作线程）。
    ape_host: crate::ape_host::AutoscapeApeHost,
    /// PLAN-022：受控 `browser.proxy` 宿主原语与本地 PAC 服务。
    proxy_manager: crate::proxy_manager::ProxyManager,
    zero_omega: crate::zero_omega::OmegaStore,
    /// PLAN-063：ZeroOmega 快捷浮层、状态反馈、URL 测试结果与最近浏览网页追踪。
    omega_popup_open: bool,
    /// PLAN-066：快捷浮层是否处于「失败资源域名」批量加规则视图。
    omega_popup_failed_view: bool,
    omega_feedback: String,
    omega_test_result: String,
    last_web_url: Option<String>,
    /// PLAN-023：受控 ADP（Auto DevTools Protocol）审计与最近一次响应。
    adp_audit: Vec<crate::adp::AdpAuditEntry>,
    adp_next_seq: u64,
    adp_last_response: serde_json::Value,
    /// PLAN-025：日用浏览能力状态与 Proxy/APE/DevTools 原生面板状态。
    closed_tabs: crate::daily_browsing::ClosedTabStack,
    search_store: crate::daily_browsing::SearchEngineStore,
    search_engine: crate::daily_browsing::SearchEngine,
    zoom: crate::daily_browsing::ZoomManager,
    find_state: crate::daily_browsing::FindInPageState,
    omnibox_query: String,
    omnibox_suggestions: Vec<crate::daily_browsing::OmniboxSuggestion>,
    /// PLAN-054：统一设置页当前分区（general / proxy / extensions / privacy / permissions）。
    settings_section: String,
    proxy_panel_error: String,
    proxy_panel_status: String,
    extensions_panel_error: String,
    devtools_panel_open: bool,
    devtools_domain: String,
    devtools_snapshot_json: String,
    /// PLAN-073：双核交互式 DevTools 脚本控制台（TS on WebView2 + Auto on Auto Pages）。
    devtools_console_lang: crate::devtools_console::ConsoleLang,
    devtools_console_input: String,
    devtools_console_entries: Vec<crate::devtools_console::ConsoleEntry>,
    devtools_console_next_id: u64,
    devtools_pending_cdp: std::collections::BTreeMap<u64, u64>,
    devtools_snippets: crate::devtools_console::ConsoleSnippetStore,
    devtools_snippet_match_input: String,
    last_injected_userscripts: Vec<String>,
    /// PLAN-075：实时 DevTools Network 瀑布日志与 AutoUI 状态时间旅行 Diff。
    devtools_network_log: crate::devtools_console::DevToolsNetworkLog,
    devtools_network_filter: String,
    devtools_network_failed_only: bool,
    devtools_state_timeline: crate::devtools_console::DevToolsStateTimeline,
    /// PLAN-026：书签伴生元数据、页签分组与最近导出状态。
    bookmark_meta: crate::page_tools::BookmarkMetaStore,
    bookmark_meta_map: std::collections::BTreeMap<String, crate::page_tools::BookmarkEntryMeta>,
    tab_groups: Vec<crate::page_tools::TabGroup>,
    next_group_id: usize,
    last_export_status: String,
    /// PLAN-027：Headless 运行态、虚拟视口、资源阻断与通用 CDP 响应缓存。
    headless: bool,
    viewport: crate::headless::HeadlessViewport,
    resource_block: crate::headless::ResourceBlockPolicy,
    resource_stats: crate::headless::ResourceBlockStats,
    cdp_next_req_id: u64,
    cdp_responses: std::collections::BTreeMap<u64, crate::adp::CdpCallResult>,
    /// PLAN-031：受控声明式 `browser.netRequest` 拦截引擎。
    net_request_engine: crate::net_request::NetRequestEngine,
    /// PLAN-033：实时隐私护盾（追踪参数剥离、HTTPS-Only、指纹防御、拦截计数）。
    privacy_shield: crate::privacy_shield::PrivacyShield,
    /// PLAN-035：本地多语言语义页面记忆与跨页签 RAG 索引。
    page_memory: crate::page_memory::PageMemoryIndex,
    /// PLAN-036：实时 AI Copilot 侧栏状态。
    copilot_open: bool,
    copilot_prompt: String,
    copilot_status: String,
    copilot_response: String,
    /// PLAN-038：沉浸式双语对照翻译状态。
    bilingual_active: bool,
    bilingual_target: crate::bilingual_translate::LangCode,
    bilingual_status: String,
    /// PLAN-039：内置任务管理器（`Shift+Esc`）状态。
    task_manager_open: bool,
    task_manager_snapshot: crate::task_manager::TaskManagerSnapshot,
    /// PLAN-040：最近一次整页长截屏路径。
    last_capture_path: String,
    /// PLAN-041：零知识凭据保险库与严格同源自动填充状态。
    vault: crate::credential_vault::CredentialVault,
    vault_panel_open: bool,
    vault_status: String,
    vault_totp_preview: String,
    pending_credential_save: Option<crate::credential_vault::PendingCredentialSave>,
    vault_save_error: String,
    autofill_audit: Vec<crate::credential_vault::AutofillAuditRecord>,
    /// PLAN-043 / PLAN-072：离线网页剪藏、高亮批注、富 AutoDown 与 AutoNotes OS (`notes.fpack/1`) 桥接。
    clipper: crate::web_clipper::WebClipperStore,
    clipper_panel_open: bool,
    clipper_status: String,
    notes_fp_url: String,
    clip_mode: crate::web_clipper::ClipMode,
    clip_tags_input: String,
    clip_note_input: String,
    clip_download_media: bool,
    clip_auto_sync_notes: bool,
    notes_fp_online: bool,
    notes_fp_status_label: String,
    last_replayed_highlights_count: usize,
    /// PLAN-032：工作区、分屏视图、智能页签休眠与命令面板状态。
    workspaces: crate::workspace_ux::WorkspaceManager,
    split_view: crate::workspace_ux::SplitViewState,
    hibernation: crate::workspace_ux::TabHibernationManager,
    palette_open: bool,
    palette_query: String,
    palette_results: Vec<crate::workspace_ux::PaletteEntry>,
    tab_search_open: bool,
    tab_search_query: String,
    /// PLAN-078：标签右键菜单、分组编辑器浮层与拖拽排序状态机。
    tab_menu_open: bool,
    tab_menu_tab_index: usize,
    group_editor_open: bool,
    group_editor_id: String,
    group_editor_name_draft: String,
    dragging_tab_id: Option<usize>,
    drag_origin_index: Option<usize>,
    drag_origin_group_id: Option<Option<String>>,
    /// PLAN-047：无痕模式、全屏视频/窗口与多窗口状态。
    in_private: bool,
    fullscreen_active: bool,
    fullscreen_tab_id: Option<usize>,
    /// PLAN-048：导航后登录表单自动检测与状态栏快捷填充/保存提示状态。
    login_prompt_visible: bool,
    login_prompt_origin: String,
    login_prompt_password_inputs: usize,
    login_prompt_otp_inputs: usize,
    login_prompt_matched_count: usize,
    /// PLAN-062：虚拟桌面离屏 WebView2 合成状态。
    desktop_viewport: (f32, f32),
    desktop_scale: f32,
    desktop_visible: bool,
    desktop_webview_focused: bool,
    desktop_cursor_xy: (f32, f32),
    desktop_webview_ime_rect: Option<[f32; 4]>,
    desktop_surface_frames: std::collections::HashMap<usize, u64>,
}

impl AutoscapeHost {
    /// 真实根构造（fixture 根 + 配置根显式注入；缺席具名入 errors）。
    pub fn with_roots(fixture_root: PathBuf, config_root: PathBuf) -> Self {
        let apps = shell_app_table(&fixture_root);
        let session_apps: Vec<AseApp> = apps
            .iter()
            .filter_map(|app| match &app.kind {
                ShellAppKind::Node { path } => Some(AseApp {
                    key: app.identity.clone(),
                    path: path.clone(),
                }),
                ShellAppKind::Gallery
                | ShellAppKind::WebDoc
                | ShellAppKind::WebView
                | ShellAppKind::History
                | ShellAppKind::Start
                | ShellAppKind::Blank
                | ShellAppKind::Settings
                | ShellAppKind::ApeToolTab { .. } => None,
            })
            .collect();
        let mut errors = Vec::new();
        for app in &apps {
            if let ShellAppKind::Node { path } = &app.kind {
                if !Path::new(path).exists() {
                    errors.push(format!(
                        "preparation: fixture for {} missing at {path} (ASE_M0_TEXT_ROOT or \
                         the group sibling auto-lang tree)",
                        app.identity
                    ));
                }
            }
        }
        let store = BookmarkStore::new(config_root.clone());
        let bookmark_meta = crate::page_tools::BookmarkMetaStore::new(config_root.clone());
        let bookmark_meta_map = bookmark_meta.load();
        let search_store = crate::daily_browsing::SearchEngineStore::new(config_root.clone());
        let search_engine = search_store.load();
        let zoom = crate::daily_browsing::ZoomManager::load(config_root.clone());
        // Only the main profile shares Omega. Explicit test roots, private windows
        // and headless contexts must never change another profile's proxy settings.
        let proxy_root = if autoscape_config_root().as_ref() == Some(&config_root) {
            auto_omega::config_root().unwrap_or_else(|| config_root.clone())
        } else {
            config_root.clone()
        };
        let mut proxy_manager = crate::proxy_manager::ProxyManager::open(proxy_root.clone());
        let zero_omega = match auto_omega::OmegaStore::try_open(proxy_root.clone()) {
            Ok(Some(store)) => {
                if let Err(err) = crate::zero_omega::refresh_browser_policy(
                    &mut proxy_manager,
                    &store,
                    proxy_root.join("proxy.json").exists(),
                ) {
                    errors.push(format!("zero_omega: {err}"));
                }
                store
            }
            Ok(None) => auto_omega::OmegaStore::new(proxy_root),
            Err(err) => {
                errors.push(format!("zero_omega: {err}"));
                auto_omega::OmegaStore::new(proxy_root)
            }
        };
        if let Some(err) = proxy_manager.load_error.take() {
            errors.push(format!("proxy_manager: {err}"));
        }
        let mut ape_host = match crate::ape_host::AutoscapeApeHost::open(config_root.join("ape")) {
            Ok(host) => host,
            Err(err) => {
                errors.push(format!("ape host init: {err}"));
                let fallback = std::env::temp_dir().join(format!(
                    "autoscape-ape-fallback-{}",
                    std::process::id()
                ));
                crate::ape_host::AutoscapeApeHost::open(fallback)
                    .expect("fallback APE host dir must open")
            }
        };
        ape_host.set_host_context("__browser_proxy", proxy_manager.status_json());
        let bookmarks = match store.load() {
            BookmarkLoad::Loaded(list) | BookmarkLoad::Missing(list) => list,
            BookmarkLoad::Corrupt { message, fallback } => {
                errors.push(format!("bookmarks: {message}; starting from empty list"));
                fallback
            }
        };
        let session_store = crate::session_store::SessionStore::new(config_root.clone());
        let (session_lock, is_session_writer) =
            match crate::session_store::SessionLock::try_acquire(&config_root) {
                Ok(Some(lock)) => (Some(lock), true),
                Ok(None) => (None, false),
                Err(error) => {
                    errors.push(format!("session lock: {error}"));
                    (None, false)
                }
            };
        let mut recovery_candidate = None;
        let session_load_state = if !is_session_writer {
            "secondary_read_only".to_string()
        } else {
            match session_store.load() {
                crate::session_store::SessionLoad::Missing => "missing".to_string(),
                crate::session_store::SessionLoad::Corrupt(message) => {
                    errors.push(format!("session: {message}"));
                    "corrupt".to_string()
                }
                crate::session_store::SessionLoad::UnsupportedVersion { version, message } => {
                    errors.push(format!("session: {message}"));
                    format!("unsupported_version_{version}")
                }
                crate::session_store::SessionLoad::Loaded(snap) => {
                    let crashed = !snap.clean_shutdown;
                    let recoverable = !snap.tabs.is_empty()
                        && (snap.tabs.len() > 1
                            || (snap.tabs[0].address != SHELL_ADDRESS_START
                                && snap.tabs[0].address != "app://auto.gallery/"));
                    if recoverable {
                        recovery_candidate = Some(
                            crate::session_store::SessionRecoveryCandidate {
                                snapshot: snap,
                                crashed,
                            },
                        );
                        if crashed {
                            "loaded_crashed".to_string()
                        } else {
                            "loaded_clean".to_string()
                        }
                    } else {
                        "loaded_empty".to_string()
                    }
                }
            }
        };
        let mut sessions = AseSessionHost::new(session_apps.clone());
        if sessions
            .app_keys()
            .iter()
            .any(|k| *k == SHELL_IDENTITY_CLOCK)
        {
            match sessions.with_clock_app(SHELL_IDENTITY_CLOCK.to_string()) {
                Ok(host) => sessions = host,
                Err(error) => {
                    errors.push(format!("clock registration: {error}"));
                    sessions = AseSessionHost::new(session_apps);
                }
            }
        }
        let history_store = crate::history_store::HistoryStore::new(config_root.clone());
        let settings_store = crate::settings_store::SettingsStore::new(config_root.clone());
        let settings = settings_store.load();
        let top_sites_store = crate::history_store::TopSitesStore::new(config_root.clone());
        let top_sites_prefs = top_sites_store.load();
        let (history, history_load_state) = match history_store.load() {
            crate::history_store::HistoryLoad::Loaded(data) => {
                let state = if is_session_writer {
                    "loaded".to_string()
                } else {
                    "loaded_secondary_read_only".to_string()
                };
                (data, state)
            }
            crate::history_store::HistoryLoad::Missing => (
                crate::history_store::HistoryData::default(),
                "missing".to_string(),
            ),
            crate::history_store::HistoryLoad::Corrupt(message) => {
                errors.push(format!("history: {message}; starting from empty history"));
                (
                    crate::history_store::HistoryData::default(),
                    "corrupt".to_string(),
                )
            }
            crate::history_store::HistoryLoad::UnsupportedVersion { version, message } => {
                errors.push(format!("history: {message}"));
                (
                    crate::history_store::HistoryData::default(),
                    format!("unsupported_version_{version}"),
                )
            }
        };
        let mut net_request_engine = crate::net_request::NetRequestEngine::new();
        let mut adblock_perms = std::collections::BTreeSet::new();
        adblock_perms.insert(crate::net_request::CAP_BROWSER_NET_REQUEST.to_string());
        let _ = net_request_engine.install_plugin_rules(
            crate::net_request::ADBLOCK_PLUGIN_ID,
            &adblock_perms,
            crate::net_request::default_ad_blocker_rules(),
        );
        let mut shell = AutoscapeHost {
            apps,
            fixture_root: fixture_root.clone(),
            store,
            sessions,
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            bookmarks,
            catalog: ase_gallery::fixture_entries(&fixture_root),
            catalog_filter: String::new(),
            catalog_reads: 0,
            catalog_bytes: 0,
            preview_log: Vec::new(),
            todo_project: None,
            show_favorites_bar: true,
            favorites_bar_new_tab_only: true,
            favorites_panel_open: false,
            open_menu: None,
            site_permission_prompt: None,
            site_permission_rules: Vec::new(),
            downloads_seen: std::sync::RwLock::new(crate::downloads::platform::snapshot()),
            downloads_override: None,
            site_permission_error: String::new(),
            browsing_pending: None,
            browsing_report: None,
            browsing_error: String::new(),
            browsing_site: None,
            browsing_next_id: 0,
            address_editing: None,
            hover_hint: None,
            web_options: AutowebNavOptions::default(),
            web_worker: None,
            add_worker: None,
            #[cfg(windows)]
            webview_options: None,
            #[cfg(windows)]
            webview_commands: Vec::new(),
            #[cfg(windows)]
            webview_sync_started: false,
            #[cfg(windows)]
            webview_evidence: None,
            #[cfg(windows)]
            webview_evidence_idle_synced: false,
            custom_titlebar_override: None,
            address_focused_override: None,
            focus_epoch: Arc::new(AtomicU64::new(0)),
            focus_address: false,
            nav_log: Vec::new(),
            errors,
            script: Vec::new(),
            script_cursor_tick: 0,
            tick_no: 0,
            shutdown_requested: false,
            shutdown_result: None,
            session_store,
            session_lock,
            is_session_writer,
            recovery_candidate,
            has_user_browsed: false,
            session_load_state,
            session_last_save_error: None,
            session_writes_count: 0,
            session_restored_count: 0,
            session_dismissed: false,
            session_write_error_override: None,
            last_crashed_env_gen: 0,
            history_store,
            history,
            settings_store,
            settings: settings.clone(),
            settings_status: "已加载".into(),
            top_sites_store,
            top_sites_prefs,
            top_sites_visual_epoch: Arc::new(AtomicU64::new(0)),
            favicon_fetch_attempted: std::collections::HashSet::new(),
            history_dirty: false,
            history_dirty_since: None,
            history_load_state,
            history_last_save_error: None,
            history_writes_count: 0,
            history_save_error_override: None,
            history_filter: String::new(),
            history_view_records: Vec::new(),
            history_view_has_more: false,
            history_clear_confirm: false,
            ape_host,
            proxy_manager,
            zero_omega,
            omega_popup_open: false,
            omega_popup_failed_view: false,
            omega_feedback: String::new(),
            omega_test_result: String::new(),
            last_web_url: None,
            adp_audit: Vec::new(),
            adp_next_seq: 0,
            adp_last_response: serde_json::Value::Null,
            closed_tabs: crate::daily_browsing::ClosedTabStack::new(),
            search_store,
            search_engine,
            zoom,
            find_state: crate::daily_browsing::FindInPageState::default(),
            omnibox_query: String::new(),
            omnibox_suggestions: Vec::new(),
            settings_section: "general".to_string(),
            proxy_panel_error: String::new(),
            proxy_panel_status: String::new(),
            extensions_panel_error: String::new(),
            devtools_panel_open: false,
            devtools_domain: "elements".to_string(),
            devtools_snapshot_json: String::new(),
            devtools_console_lang: crate::devtools_console::ConsoleLang::Auto,
            devtools_console_input: String::new(),
            devtools_console_entries: Vec::new(),
            devtools_console_next_id: 1,
            devtools_pending_cdp: std::collections::BTreeMap::new(),
            devtools_snippets: crate::devtools_console::ConsoleSnippetStore::open(&config_root),
            devtools_snippet_match_input: String::new(),
            last_injected_userscripts: Vec::new(),
            devtools_network_log: crate::devtools_console::DevToolsNetworkLog::default(),
            devtools_network_filter: String::new(),
            devtools_network_failed_only: false,
            devtools_state_timeline: crate::devtools_console::DevToolsStateTimeline::default(),
            bookmark_meta,
            bookmark_meta_map,
            tab_groups: Vec::new(),
            next_group_id: 1,
            last_export_status: String::new(),
            headless: false,
            viewport: crate::headless::HeadlessViewport::default(),
            resource_block: crate::headless::ResourceBlockPolicy::default(),
            resource_stats: crate::headless::ResourceBlockStats::default(),
            cdp_next_req_id: 1,
            cdp_responses: std::collections::BTreeMap::new(),
            net_request_engine,
            privacy_shield: crate::privacy_shield::PrivacyShield::default(),
            page_memory: crate::page_memory::PageMemoryIndex::open(&config_root),
            copilot_open: false,
            copilot_prompt: String::new(),
            copilot_status: "护盾·隔离就绪".into(),
            copilot_response: String::new(),
            bilingual_active: false,
            bilingual_target: crate::bilingual_translate::LangCode::ZhCn,
            bilingual_status: "双语: 关".into(),
            task_manager_open: false,
            task_manager_snapshot: crate::task_manager::TaskManagerSnapshot::default(),
            last_capture_path: String::new(),
            vault: crate::credential_vault::CredentialVault::locked(
                crate::credential_vault::CredentialVault::vault_path(&config_root),
            ),
            vault_panel_open: false,
            vault_status: "已锁定".into(),
            vault_totp_preview: String::new(),
            pending_credential_save: None,
            vault_save_error: String::new(),
            autofill_audit: Vec::new(),
            clipper: crate::web_clipper::WebClipperStore::open(&config_root),
            clipper_panel_open: false,
            clipper_status: "就绪".into(),
            notes_fp_url: crate::web_clipper::NotesCapabilityConfig::discover("", &config_root)
                .base_url,
            clip_mode: crate::web_clipper::ClipMode::Article,
            clip_tags_input: String::new(),
            clip_note_input: String::new(),
            clip_download_media: true,
            clip_auto_sync_notes: false,
            notes_fp_online: false,
            notes_fp_status_label: "AutoNotes 未检测".into(),
            last_replayed_highlights_count: 0,
            workspaces: crate::workspace_ux::WorkspaceManager::open(&config_root),
            split_view: crate::workspace_ux::SplitViewState::default(),
            hibernation: crate::workspace_ux::TabHibernationManager::default(),
            palette_open: false,
            palette_query: String::new(),
            palette_results: Vec::new(),
            tab_search_open: false,
            tab_search_query: String::new(),
            tab_menu_open: false,
            tab_menu_tab_index: 0,
            group_editor_open: false,
            group_editor_id: String::new(),
            group_editor_name_draft: String::new(),
            dragging_tab_id: None,
            drag_origin_index: None,
            drag_origin_group_id: None,
            in_private: false,
            fullscreen_active: false,
            fullscreen_tab_id: None,
            login_prompt_visible: false,
            login_prompt_origin: String::new(),
            login_prompt_password_inputs: 0,
            login_prompt_otp_inputs: 0,
            login_prompt_matched_count: 0,
            desktop_viewport: (1180.0, 760.0),
            desktop_scale: 1.0,
            desktop_visible: true,
            desktop_webview_focused: false,
            desktop_cursor_xy: (0.0, 0.0),
            desktop_webview_ime_rect: None,
            desktop_surface_frames: std::collections::HashMap::new(),
        };
        let vault_path = crate::credential_vault::CredentialVault::vault_path(&config_root);
        if let Some(unlocked) =
            crate::credential_vault::CredentialVault::try_auto_unlock_dpapi(vault_path)
        {
            shell.vault = unlocked;
            shell.vault_status = "已解锁（系统保护）".into();
        }
        let has_settings_file = shell.settings_store.path().exists();
        shell.apply_settings_runtime(&settings, has_settings_file);
        shell.open_initial_start_tab();
        shell
    }

    /// 默认根构造（fixture 根解析 + 配置根缺省/env）。
    pub fn new() -> Result<Self, String> {
        let fixture_root = resolve_fixture_root().ok_or(
            "preparation failure: ASE fixtures root not found (ASE_M0_TEXT_ROOT or the group \
             sibling auto-lang tree)",
        )?;
        let config_root = autoscape_config_root()
            .ok_or_else(|| "preparation failure: home directory unavailable".to_string())?;
        Ok(Self::with_roots(fixture_root, config_root))
    }

    /// PLAN-1119：网络导航选项注入（测试注入隔离测试 CA 与更小限额；
    /// 生产缺省=系统可信根 + 冻结限额）。
    pub fn with_autoweb_options(mut self, options: AutowebNavOptions) -> Self {
        self.web_options = options;
        self
    }

    #[cfg(windows)]
    pub fn with_webview_probe(mut self, options: crate::webview_probe::WebViewProbeOptions) -> Self {
        self.webview_options = options.enabled.then_some(options);
        self
    }

    pub fn webview_probe_enabled(&self) -> bool {
        #[cfg(windows)]
        {
            self.webview_options.as_ref().is_some_and(|o| o.enabled)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn with_custom_titlebar(mut self, enabled: bool) -> Self {
        self.custom_titlebar_override = Some(enabled);
        self
    }

    // ── PLAN-047: InPrivate Window, Fullscreen & Daily-Driver Tab/Window UX ──

    pub fn with_in_private(mut self, in_private: bool) -> Self {
        self.in_private = in_private;
        if in_private {
            self.vault.lock();
            self.vault_status = "已锁定".into();
        }
        self
    }

    pub fn is_in_private(&self) -> bool {
        self.in_private
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen_active
    }

    pub fn set_fullscreen(&mut self, active: bool) {
        self.fullscreen_active = active;
        self.fullscreen_tab_id = if active {
            Some(self.active_tab().id)
        } else {
            None
        };
    }

    pub fn toggle_fullscreen(&mut self) -> bool {
        let next = !self.fullscreen_active;
        self.set_fullscreen(next);
        next
    }

    pub fn cycle_tab(&mut self, delta: isize) {
        let len = self.tabs.len();
        if len <= 1 {
            return;
        }
        let next = (self.active as isize + delta).rem_euclid(len as isize) as usize;
        self.activate_tab_index(next);
    }

    pub fn move_active_tab_by(&mut self, delta: isize) -> Result<(), String> {
        let len = self.tabs.len();
        if len <= 1 {
            return Ok(());
        }
        let target = (self.active as isize + delta).clamp(0, (len - 1) as isize) as usize;
        if target == self.active {
            return Ok(());
        }
        self.move_tab(self.active, target)
    }

    pub fn duplicate_active_tab(&mut self) -> Result<usize, String> {
        self.duplicate_tab_at(self.active)
    }

    pub fn duplicate_tab_at(&mut self, index: usize) -> Result<usize, String> {
        if index >= self.tabs.len() {
            return Err(format!("duplicate tab refused: index {index} out of range"));
        }
        let url = self.tabs[index]
            .committed_address()
            .unwrap_or(SHELL_ADDRESS_BLANK)
            .to_string();
        let group_id = self.tabs[index].group_id.clone();
        let new_id = self.new_tab();
        let _ = self.navigate(&url);
        let idx = self
            .tabs
            .iter()
            .position(|t| t.id == new_id)
            .unwrap_or(self.active);
        if let Some(gid) = group_id {
            if let Ok(()) = self.assign_tab_group(idx, Some(gid)) {
                return Ok(self.active);
            }
        }
        Ok(idx)
    }

    pub fn build_new_window_args(in_private: bool, startup_url: Option<&str>) -> Vec<String> {
        let mut args = vec!["--new-window".to_string()];
        if in_private {
            args.push("--inprivate".to_string());
        }
        if let Some(url) = startup_url.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--startup-url".to_string());
            args.push(url.to_string());
        }
        args
    }

    pub fn spawn_new_window(
        &self,
        in_private: bool,
        startup_url: Option<&str>,
    ) -> Result<u32, String> {
        let exe = std::env::current_exe().map_err(|e| format!("locate executable: {e}"))?;
        let args = Self::build_new_window_args(in_private, startup_url);
        let child = std::process::Command::new(exe)
            .args(&args)
            .spawn()
            .map_err(|e| format!("spawn new window: {e}"))?;
        Ok(child.id())
    }

    pub fn detach_active_tab_to_new_window(&mut self) -> Result<u32, String> {
        let url = self
            .active_tab()
            .committed_address()
            .map(str::to_string);
        let pid = self.spawn_new_window(self.in_private, url.as_deref())?;
        if self.tabs.len() > 1 {
            let _ = self.close_tab(self.active);
        }
        Ok(pid)
    }

    pub fn with_address_focused(mut self, focused: bool) -> Self {
        self.address_focused_override = Some(focused);
        self
    }

    pub fn address_focused(&self) -> bool {
        if let Some(ov) = self.address_focused_override {
            return ov;
        }
        auto_ui_runtime::ui::iced::focus_target::is_input_focused(&address_input_id())
    }

    pub fn custom_titlebar_enabled(&self) -> bool {
        if let Some(ov) = self.custom_titlebar_override {
            return ov;
        }
        #[cfg(windows)]
        {
            self.webview_options
                .as_ref()
                .is_some_and(|o| o.enabled && !o.desktop_mode)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn window_maximized(&self) -> bool {
        #[cfg(windows)]
        {
            crate::webview_probe::is_host_maximized()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn window_minimize(&mut self) {
        #[cfg(windows)]
        if self.webview_options.as_ref().is_some_and(|o| o.enabled && !o.desktop_mode) {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::WindowMinimize);
        }
        self.log("window", "", "minimize".to_string());
    }

    pub fn window_maximize_toggle(&mut self) {
        #[cfg(windows)]
        if self.webview_options.as_ref().is_some_and(|o| o.enabled && !o.desktop_mode) {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::WindowMaximizeToggle);
        }
        self.log("window", "", "maximize_toggle".to_string());
    }

    pub fn window_close(&mut self) {
        #[cfg(windows)]
        if self.webview_options.as_ref().is_some_and(|o| o.enabled && !o.desktop_mode) {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::WindowClose);
        }
        self.log("window", "", "close".to_string());
    }

    /// 估算页签行左侧（品牌图标 + 全部页签 + `+` 按钮）占用的逻辑宽度（dip），用于无标题栏拖拽命中测试。
    pub fn estimate_tab_strip_drag_left_dip(&self, narrow: bool) -> f32 {
        // px-2 (8) + brand icon button (32) + gap-1 (4)
        let mut x = 44.0_f32;
        for tab in &self.tabs {
            let title = tab.title();
            let units: usize = if narrow {
                let c = title.chars().count();
                c.min(6) + if c > 6 { 1 } else { 0 }
            } else {
                title
                    .chars()
                    .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                    .sum::<usize>()
                    .min(18)
            };
            let title_w: f32 = if narrow {
                (units as f32) * 11.0 + 16.0
            } else {
                (units as f32) * 8.0 + 16.0
            };
            // px-1.5 (12) + gap-1 (4) + close (20) + border (2) + strip gap-1 (4)
            x += title_w.min(172.0) + 42.0;
        }
        // `+` 按钮 (32) + 安全缓冲 (12)
        x + 44.0
    }

    /// PLAN-1128：登记原 Gallery 013 工程（轻量：目录条目 + 会话层台账）。
    /// 运行闭包在首次显式 Todo 导航时才准备；`data_root` 为显式授予的数据
    /// 根（None = 1112 的内存模式）。目录/搜索/预览不触发准备。
    pub fn with_todo_project(
        mut self,
        project: PathBuf,
        code_root: PathBuf,
        data_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        let project = project
            .canonicalize()
            .map_err(|error| format!("Todo project root: {error}"))?;
        let entry = ase_gallery::todo_entry(&project);
        let sessions = std::mem::replace(&mut self.sessions, AseSessionHost::new(Vec::new()));
        self.sessions = sessions.with_todo_project(&project, code_root, data_root.as_deref())?;
        self.apps.push(ShellApp {
            identity: TODO_IDENTITY.to_string(),
            display: "Todo".to_string(),
            kind: ShellAppKind::Node {
                path: project
                    .join("src/front/app.at")
                    .to_string_lossy()
                    .into_owned(),
            },
        });
        self.catalog.retain(|entry| entry.identity != TODO_IDENTITY);
        self.catalog.push(entry);
        self.todo_project = Some(project);
        Ok(self)
    }

    /// 目录登记（Counter/Clock/Todo 声明序）。
    pub fn catalog(&self) -> &[CatalogEntry] {
        &self.catalog
    }

    pub fn catalog_filter(&self) -> &str {
        &self.catalog_filter
    }

    /// 关键词筛选（空 = 全部）。
    pub fn set_catalog_filter(&mut self, text: String) {
        self.catalog_filter = text;
    }

    /// 当前筛选结果的登记项。
    pub fn filtered_catalog(&self) -> Vec<&CatalogEntry> {
        self.catalog
            .iter()
            .filter(|entry| entry.matches(&self.catalog_filter))
            .collect()
    }

    /// 预览造成的真实读取计量（次/字节；目录与搜索恒为零增长）。
    pub fn catalog_read_meter(&self) -> (u64, u64) {
        (self.catalog_reads, self.catalog_bytes)
    }

    pub fn active_preview(&self) -> Option<&Preview> {
        self.tabs[self.active].preview.as_ref()
    }

    pub fn preview_error(&self) -> Option<&str> {
        self.tabs[self.active].preview_error.as_deref()
    }

    pub fn todo_project(&self) -> Option<&Path> {
        self.todo_project.as_deref()
    }

    /// 打开一条目录资料的只读预览（教程/源码）。只读该一份文件并核登记
    /// 摘要；不创建 guest、不装配 Todo 闭包、不改已提交地址与历史。
    pub fn open_preview(&mut self, identity: &str, kind: PreviewKind) -> Result<(), String> {
        let Some(entry) = self
            .catalog
            .iter()
            .find(|entry| entry.identity == identity)
            .cloned()
        else {
            let message = format!("preview refused: identity {identity:?} is not in the catalog");
            self.tabs[self.active].preview_error = Some(message.clone());
            return Err(message);
        };
        self.catalog_reads += 1;
        match ase_gallery::open_preview(&entry, kind) {
            Ok(preview) => {
                self.catalog_bytes += preview.bytes as u64;
                self.tabs[self.active].preview_error = None;
                self.tabs[self.active].preview = Some(preview.clone());
                self.preview_log.push(PreviewEvent {
                    tick: self.tick_no,
                    identity: preview.identity,
                    kind: preview.kind_label,
                    path: preview.path,
                    sha256: preview.sha256,
                    verified: true,
                    message: None,
                });
                Ok(())
            }
            Err(error) => {
                self.tabs[self.active].preview = None;
                self.tabs[self.active].preview_error = Some(error.clone());
                let doc = match kind {
                    PreviewKind::Tutorial => entry.tutorial.clone(),
                    PreviewKind::Source(index) => entry.sources.get(index).cloned(),
                };
                self.preview_log.push(PreviewEvent {
                    tick: self.tick_no,
                    identity: entry.identity,
                    kind: kind.label(),
                    path: doc.as_ref().map(|doc| doc.path.clone()).unwrap_or_default(),
                    sha256: doc.map(|doc| doc.sha256).unwrap_or_default(),
                    verified: false,
                    message: Some(error.clone()),
                });
                Err(error)
            }
        }
    }

    /// 从收藏打开（索引序；与收藏栏按钮同一消息面）。
    ///
    /// PLAN-006：保留旧 HTTPS 收藏（缺省 `route`）的原始 AutoWeb 只读意图，
    /// 禁止按 URL 扩展名猜类型，也不将旧收藏静默变为普通 WebView 网站。
    pub fn open_favorite(&mut self, index: usize) -> Result<(), String> {
        let Some((address, route)) = self
            .bookmarks
            .get(index)
            .map(|b| (b.address.clone(), b.route))
        else {
            return Err(format!(
                "favorite open refused: index {index} out of range ({} bookmarks)",
                self.bookmarks.len()
            ));
        };
        let lower = address.trim().to_ascii_lowercase();
        let webview_override = match route {
            Some(BookmarkRoute::WebView) => Some(self.webview_probe_enabled()),
            Some(BookmarkRoute::AutowebLegacy) => Some(false),
            Some(BookmarkRoute::AddDoc) | Some(BookmarkRoute::App) => None,
            None => {
                if lower.starts_with("https://") || lower.starts_with("autoweb://") {
                    Some(false)
                } else {
                    None
                }
            }
        };
        self.navigate_with_mode_and_webview(&address, NavMode::New, None, webview_override)
    }

    /// 关闭预览（回到目录索引；已提交地址/历史不动）。
    pub fn close_preview(&mut self) {
        self.tabs[self.active].preview = None;
        self.tabs[self.active].preview_error = None;
    }

    /// frame 业务输入（真实包动作：文本或激活；同窗口输入同一队列）。
    pub fn package_input(
        &mut self,
        message: &str,
        occurrence: usize,
        text: Option<String>,
    ) -> Result<(), String> {
        self.sessions.package_input(message, occurrence, text)
    }

    /// 包事件入真实 980 typed 队列（包视图 on 消息与脚本同一边界）。
    pub fn package_message(&mut self, message: NodeDesktopMsg) {
        self.sessions.package_message(message);
    }

    /// PLAN-1119 / PLAN-006：网络导航 worker 观察口（在途计数/事件 drain 由 step 承担）。
    pub fn web_in_flight(&self) -> usize {
        self.web_worker.as_ref().map_or(0, |w| w.in_flight())
            + self.add_worker.as_ref().map_or(0, |w| w.in_flight())
    }

    pub fn shell_tick_interval_ms(&self, override_ms: Option<u32>) -> u32 {
        if let Some(ms) = override_ms.filter(|ms| *ms > 0) {
            return ms;
        }
        #[cfg(windows)]
        let wv_busy = crate::webview_probe::webview_probe_has_pending_work();
        #[cfg(not(windows))]
        let wv_busy = false;
        #[cfg(windows)]
        let wv_cmd_busy = self.webview_options.is_some() && !self.webview_commands.is_empty();
        #[cfg(not(windows))]
        let wv_cmd_busy = false;
        let nav_pending = self.tabs.iter().any(|t| t.pending.is_some());
        #[cfg(windows)]
        let desktop_wv_streaming = self.is_desktop_mode()
            && self.desktop_visible
            && (self.tab_is_webview_visible(self.active_tab())
                || self.tabs.iter().any(|t| t.pending.as_ref().is_some_and(|p| p.is_webview)));
        #[cfg(not(windows))]
        let desktop_wv_streaming = false;
        if desktop_wv_streaming {
            return 16;
        }
        if nav_pending || self.web_in_flight() > 0 || wv_cmd_busy || wv_busy || !self.script_done() {
            return SHELL_TICK_FAST_MS;
        }
        if self.sessions.clock_wake().is_some() {
            return SHELL_TICK_CLOCK_MS;
        }
        SHELL_TICK_IDLE_MS
    }

    // ----- 观察面 -----

    pub fn apps(&self) -> &[ShellApp] {
        &self.apps
    }

    pub fn fixture_root(&self) -> &Path {
        &self.fixture_root
    }

    pub fn sessions_metrics(&self) -> &auto_ui_runtime::ui::ase_m0_sessions::AseMetrics {
        &self.sessions.metrics
    }

    pub fn tick_no(&self) -> usize {
        self.tick_no
    }

    pub fn site_permission_rules_count(&self) -> usize {
        self.site_permission_rules.len()
    }

    pub fn history_count(&self) -> usize {
        self.history.entries.len()
    }

    pub fn store(&self) -> &BookmarkStore {
        &self.store
    }

    pub fn tabs(&self) -> &[ShellTab] {
        &self.tabs
    }

    pub fn active_tab(&self) -> &ShellTab {
        &self.tabs[self.active]
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    pub fn favorites_bar_visible(&self) -> bool {
        self.show_favorites_bar
    }

    pub fn favorites_bar_new_tab_only(&self) -> bool {
        self.favorites_bar_new_tab_only
    }

    pub fn set_favorites_bar_new_tab_only(&mut self, only: bool) {
        self.favorites_bar_new_tab_only = only;
        self.settings.favorites_bar_new_tab_only = only;
        let _ = self.settings_store.save(&self.settings);
    }

    pub fn toggle_favorites_bar_new_tab_only(&mut self) -> bool {
        let next = !self.favorites_bar_new_tab_only;
        self.set_favorites_bar_new_tab_only(next);
        next
    }

    pub fn active_tab_is_new_tab(&self) -> bool {
        let tab = self.active_tab();
        if tab.pending.is_some() {
            return false;
        }
        tab.committed.as_ref().is_none_or(|p| {
            matches!(
                p.target.kind,
                ShellAppKind::Start | ShellAppKind::Blank | ShellAppKind::Gallery
            )
        })
    }

    pub fn effective_favorites_bar_visible(&self) -> bool {
        self.show_favorites_bar && (!self.favorites_bar_new_tab_only || self.active_tab_is_new_tab())
    }

    /// PLAN-049：在新页签打开目标 URL 并立即切换过去（地址栏即时显示目标 URL，内容区显示加载中）。
    pub fn new_tab_with_url(&mut self, url: &str) -> Result<usize, String> {
        let new_id = self.new_tab();
        self.navigate(url)?;
        Ok(new_id)
    }

    pub fn favorites_panel_open(&self) -> bool {
        self.favorites_panel_open
    }

    pub fn open_menu(&self) -> Option<ShellMenu> {
        self.open_menu
    }

    pub fn hover_hint(&self) -> Option<&str> {
        self.hover_hint.as_deref()
    }

    pub fn address_editing(&self) -> Option<&str> {
        self.address_editing.as_deref()
    }

    /// 状态栏文本：悬停目标 > 失败阶段 > 加载阶段 > 已提交来源。
    pub fn status_line(&self) -> String {
        if !self.site_permission_error.is_empty() {
            return self.site_permission_error.clone();
        }
        if let Some(hint) = &self.hover_hint {
            return format!("目标: {hint}");
        }
        let tab = self.active_tab();
        if let Some(failure) = &tab.failure {
            return format!("错误: {}", failure.message);
        }
        if tab.pending.is_some() {
            return format!(
                "加载中: {}",
                tab.pending
                    .as_ref()
                    .map(|p| p.target.canonical.clone())
                    .unwrap_or_default()
            );
        }
        tab.committed
            .as_ref()
            .map(|page| match page.target.kind {
                ShellAppKind::Node { .. } => {
                    format!("本地应用 {}", page.target.canonical)
                }
                ShellAppKind::Gallery => format!("本地目录 {}", page.target.canonical),
                ShellAppKind::WebDoc => format!("网络文档 {}", page.target.canonical),
                ShellAppKind::WebView => {
                    if page.target.canonical.starts_with("http://") {
                        format!("不安全 · 网页 {}", page.target.canonical)
                    } else {
                        format!("安全网页 {}", page.target.canonical)
                    }
                }
                ShellAppKind::Start => format!("启动页 {}", page.target.canonical),
                ShellAppKind::Blank => format!("空白页 {}", page.target.canonical),
                ShellAppKind::History => format!("浏览历史 {}", page.target.canonical),
                ShellAppKind::Settings => format!("浏览器设置 {}", page.target.canonical),
                ShellAppKind::ApeToolTab { ref plugin_id, .. } => {
                    format!("APE 工具插件 {plugin_id}")
                }
            })
            .unwrap_or_else(|| "就绪".to_string())
    }

    fn log(&mut self, action: &'static str, address: impl Into<String>, outcome: String) {
        let tab = self.tabs[self.active].id;
        let generation = self.tabs[self.active].nav_generation;
        self.nav_log.push(NavEvent {
            tick: self.tick_no,
            tab,
            generation,
            action,
            address: address.into(),
            outcome,
        });
    }

    // ----- 页签 -----

    /// 新建初始 Gallery 目录页签（启动首签使用；元数据零装载）。
    pub fn new_gallery_tab(&mut self) -> usize {
        let mut tab = ShellTab::new_gallery(self.next_tab_id);
        self.next_tab_id += 1;
        let gallery = self
            .apps
            .iter()
            .find(|a| a.identity == SHELL_IDENTITY_GALLERY)
            .cloned();
        if let Some(app) = gallery {
            tab.committed = Some(CommittedPage {
                target: ResolvedTarget {
                    identity: app.identity.clone(),
                    display: app.display.clone(),
                    canonical: app.canonical(),
                    kind: app.kind.clone(),
                    web: None,
                    add: None,
                },
                session: None,
                web: None,
            });
            tab.history.push(HistoryEntry {
                address: app.canonical(),
                title: app.display.clone(),
                route: HistoryRoute::App,
            });
            tab.cursor = 0;
        }
        let id = tab.id;
        self.tabs.push(tab);
        self.activate_tab_index(self.tabs.len() - 1);
        id
    }

    /// PLAN-021：只读访问 APE 宿主。
    pub fn ape_host(&self) -> &crate::ape_host::AutoscapeApeHost {
        &self.ape_host
    }

    /// PLAN-021：可变访问 APE 宿主（安装/授权/撤权/配置等）。
    pub fn ape_host_mut(&mut self) -> &mut crate::ape_host::AutoscapeApeHost {
        &mut self.ape_host
    }

    /// PLAN-024：将 APE 宿主切换到独立 OS 扩展进程模式（Tier 2）。
    pub fn enable_tier2_extension_host(
        &mut self,
        ext_host_exe: PathBuf,
    ) -> Result<(u64, u32), String> {
        let mut next =
            crate::ape_host::AutoscapeApeHost::open_tier2(self.store.root().join("ape"), ext_host_exe)
                .map_err(|e| e.to_string())?;
        next.set_host_context("__browser_proxy", self.proxy_manager.status_json());
        self.ape_host = next;
        let epoch = self.ape_host.ext_host_epoch().unwrap_or(1);
        let pid = self
            .ape_host
            .ext_host_pid()
            .ok_or_else(|| "tier-2 extension host missing pid".to_string())?;
        Ok((epoch, pid))
    }

    pub fn ape_ext_host_pid(&self) -> Option<u32> {
        self.ape_host.ext_host_pid()
    }

    pub fn ape_ext_host_epoch(&self) -> Option<u64> {
        self.ape_host.ext_host_epoch()
    }

    pub fn ape_ext_host_alive(&self) -> bool {
        self.ape_host.ext_host_alive()
    }

    pub fn restart_ape_extension_host(&mut self) -> Result<(u64, u32), String> {
        self.ape_host
            .restart_extension_host()
            .map_err(|e| e.to_string())
    }

    /// PLAN-022：只读访问受控代理策略管理器。
    pub fn proxy_manager(&self) -> &crate::proxy_manager::ProxyManager {
        &self.proxy_manager
    }

    /// PLAN-031：只读访问受控 `browser.netRequest` 声明式拦截引擎。
    pub fn net_request_engine(&self) -> &crate::net_request::NetRequestEngine {
        &self.net_request_engine
    }

    /// PLAN-031：可变访问 `browser.netRequest` 声明式拦截引擎。
    pub fn net_request_engine_mut(&mut self) -> &mut crate::net_request::NetRequestEngine {
        &mut self.net_request_engine
    }

    /// PLAN-031：评估一次网络请求（插件 `browser.netRequest` 规则）。
    pub fn evaluate_net_request(
        &mut self,
        url: &str,
        resource_type: &str,
    ) -> crate::net_request::NetRequestOutcome {
        if !self.privacy_shield.is_active_for_url(url) {
            return crate::net_request::NetRequestOutcome::default();
        }
        let outcome = self.net_request_engine.evaluate(url, resource_type);
        if outcome.blocked {
            self.privacy_shield.record_blocked(url);
        }
        outcome
    }

    // ── PLAN-033: Live Privacy Shield ──

    pub fn privacy_shield(&self) -> &crate::privacy_shield::PrivacyShield {
        &self.privacy_shield
    }

    pub fn privacy_shield_mut(&mut self) -> &mut crate::privacy_shield::PrivacyShield {
        &mut self.privacy_shield
    }

    pub fn toggle_privacy_shield(&mut self) -> bool {
        let enabled = self.privacy_shield.toggle_global();
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SetPrivacyShield { enabled });
        }
        enabled
    }

    pub fn toggle_site_shield(&mut self, host: &str) -> bool {
        self.privacy_shield.toggle_site(host)
    }

    // ── PLAN-035: Local Semantic Page Memory ──

    pub fn page_memory(&self) -> &crate::page_memory::PageMemoryIndex {
        &self.page_memory
    }

    pub fn page_memory_mut(&mut self) -> &mut crate::page_memory::PageMemoryIndex {
        &mut self.page_memory
    }

    // ── PLAN-036: Live AI Copilot Sidebar ──

    pub fn copilot_open(&self) -> bool {
        self.copilot_open
    }

    pub fn copilot_prompt(&self) -> &str {
        &self.copilot_prompt
    }

    pub fn copilot_status(&self) -> &str {
        &self.copilot_status
    }

    pub fn copilot_response(&self) -> &str {
        &self.copilot_response
    }

    pub fn toggle_copilot_sidebar(&mut self) -> bool {
        self.copilot_open = !self.copilot_open;
        self.copilot_open
    }

    pub fn edit_copilot_prompt(&mut self, text: String) {
        self.copilot_prompt = text;
    }

    pub fn submit_copilot_prompt(&mut self) {
        let q = self.copilot_prompt.trim().to_string();
        if q.is_empty() {
            return;
        }
        let url = self
            .active_tab()
            .committed_address()
            .unwrap_or("about:blank")
            .to_string();
        let mem_hits = self.page_memory.search_hybrid(
            &q,
            None,
            3,
            false,
            crate::hybrid_memory::HybridSearchMode::Hybrid,
        );
        let page_text = if mem_hits.is_empty() {
            format!("Active tab: {} ({})", self.active_tab().title(), url)
        } else {
            mem_hits
                .iter()
                .map(|h| format!("[{}] {}", h.title, h.snippet))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if !self.settings.ai.base_url.trim().is_empty() {
            match crate::settings_store::ask_openai_compatible_copilot(
                &self.settings.ai,
                &q,
                &url,
                &page_text,
            ) {
                Ok(reply) => {
                    self.copilot_status = format!("LLM 在线 ({})", self.settings.ai.model);
                    self.copilot_response = reply;
                    self.copilot_prompt.clear();
                    return;
                }
                Err(_) => {
                    let bundle = crate::copilot_plugin::build_copilot_bundle(
                        &crate::copilot_plugin::CopilotCommand::AskPage {
                            url,
                            page_text,
                            question: q,
                        },
                    );
                    self.copilot_status = "护盾·离线回退".into();
                    self.copilot_response = bundle.user_prompt.chars().take(240).collect();
                    self.copilot_prompt.clear();
                    return;
                }
            }
        }
        let bundle = crate::copilot_plugin::build_copilot_bundle(
            &crate::copilot_plugin::CopilotCommand::AskPage {
                url,
                page_text,
                question: q.clone(),
            },
        );
        let sig_count = bundle
            .context_envelope
            .as_ref()
            .map(|e| e.injection_signals.len())
            .unwrap_or(0);
        self.copilot_status = if sig_count > 0 {
            format!("已隔离注入信号 {sig_count} 项")
        } else {
            format!("记忆命中 {} 条 · 已加边界", mem_hits.len())
        };
        self.copilot_response = bundle.user_prompt.chars().take(240).collect();
        self.copilot_prompt.clear();
    }

    // ── PLAN-038: Immersive Bilingual Translation ──

    pub fn bilingual_active(&self) -> bool {
        self.bilingual_active
    }

    pub fn bilingual_status(&self) -> &str {
        &self.bilingual_status
    }

    pub fn toggle_bilingual_translate(&mut self) -> bool {
        self.bilingual_active = !self.bilingual_active;
        self.bilingual_status = if self.bilingual_active {
            format!("双语: {}", self.bilingual_target.as_str())
        } else {
            "双语: 关".into()
        };
        self.bilingual_active
    }

    pub fn translate_selection_and_save(
        &mut self,
        selection: &str,
        save_to_memory: bool,
    ) -> Result<crate::bilingual_translate::SelectionLookupResult, String> {
        let url = self
            .active_tab()
            .committed_address()
            .unwrap_or("about:blank")
            .to_string();
        let title = format!("划词: {}", self.active_tab().title());
        let effective_save = save_to_memory && !self.in_private;
        let mem = effective_save.then_some(&mut self.page_memory);
        if !self.settings.ai.base_url.trim().is_empty() {
            let remote = crate::bilingual_translate::OpenAiCompatibleTranslator {
                base_url: self.settings.ai.base_url.clone(),
                api_key: self.settings.ai.api_key.clone(),
                model: self.settings.ai.model.clone(),
                timeout_ms: self.settings.ai.timeout_ms,
            };
            if let Ok(res) = crate::bilingual_translate::lookup_selection_and_optionally_save(
                &url,
                &title,
                selection,
                self.bilingual_target,
                &remote,
                None,
            ) {
                if effective_save {
                    let _ = self.page_memory.index_document(
                        &url,
                        &title,
                        "selection_lookup",
                        &format!("{selection}\n{}", res.translated_text),
                        self.in_private,
                    );
                }
                return Ok(res);
            }
        }
        let provider = crate::bilingual_translate::OfflineGlossaryTranslator;
        crate::bilingual_translate::lookup_selection_and_optionally_save(
            &url,
            &title,
            selection,
            self.bilingual_target,
            &provider,
            mem,
        )
    }

    // ── PLAN-048: WebView2 Selection Context Menu & Login Form Prompt Loop ──

    pub fn handle_context_selection_action(
        &mut self,
        action: &str,
        selection_text: &str,
        page_url: &str,
        page_title: &str,
    ) -> Result<String, String> {
        let text = selection_text.trim();
        if text.is_empty() {
            return Err("selection text is empty".into());
        }
        let fallback_url = self.active_tab_url_string();
        let effective_url = if page_url.trim().is_empty() {
            if fallback_url.trim().is_empty() {
                "about:blank"
            } else {
                fallback_url.as_str()
            }
        } else {
            page_url.trim()
        };
        let fallback_title = self.active_tab().title().to_string();
        let effective_title = if page_title.trim().is_empty() {
            if fallback_title.trim().is_empty() {
                effective_url
            } else {
                fallback_title.as_str()
            }
        } else {
            page_title.trim()
        };

        match action {
            "translate" => {
                let res = self.translate_selection_and_save(text, !self.in_private)?;
                let preview: String = res.translated_text.chars().take(120).collect();
                self.bilingual_status = format!("划词译文: {preview}");
                self.copilot_response = res.translated_text.clone();
                Ok(res.translated_text)
            }
            "clip_highlight" => {
                let existing_id = self
                    .clipper
                    .list_clips(None)
                    .into_iter()
                    .find(|c| c.url == effective_url)
                    .map(|c| c.clip_id);
                let clip_id = if let Some(id) = existing_id {
                    id
                } else {
                    let rec = self.clipper.clip_page(
                        effective_url,
                        effective_title,
                        "",
                        text,
                        vec!["selection".into()],
                    )?;
                    let _ = self.page_memory.index_typed_document(
                        effective_url,
                        effective_title,
                        "selection_clip",
                        text,
                        self.in_private,
                        crate::hybrid_memory::MemorySourceKind::Clip,
                    );
                    rec.clip_id
                };
                let hl = self.add_highlight_to_clip(&clip_id, text, "右键划词批注", "yellow")?;
                let _ = self.page_memory.index_typed_document(
                    effective_url,
                    effective_title,
                    "selection_highlight",
                    &format!("{text}\n{}", hl.note),
                    self.in_private,
                    crate::hybrid_memory::MemorySourceKind::Highlight,
                );
                let active_tid = self.active_tab().id;
                let _ = self.replay_highlights_for_tab(active_tid, effective_url);
                self.clipper_status = format!("已高亮并剪藏 {clip_id}");
                Ok(clip_id)
            }
            "lens_capture" => {
                let snap =
                    crate::autolens::extract_lens_context(effective_url, effective_title, text);
                let kw = snap.keywords.join(", ");
                let body = format!("{}\n{}", snap.summary, kw);
                let _ = self.page_memory.index_typed_document(
                    effective_url,
                    effective_title,
                    "lens_selection",
                    &body,
                    self.in_private,
                    crate::hybrid_memory::MemorySourceKind::LensRegion,
                );
                let summary = format!(
                    "AutoLens 已采集选区 {} (关键词: {})",
                    snap.capture_id,
                    if kw.is_empty() { "无" } else { kw.as_str() }
                );
                self.clipper_status = summary.clone();
                self.copilot_response = summary.clone();
                Ok(summary)
            }
            other => Err(format!("unknown selection action `{other}`")),
        }
    }

    pub fn last_replayed_highlights_count(&self) -> usize {
        self.last_replayed_highlights_count
    }

    /// Queries persisted highlights for `url` (normalized) and queues DOM replay
    /// on WebView2 when highlights exist.
    pub fn replay_highlights_for_tab(&mut self, tab_id: usize, url: &str) -> usize {
        let items = self.clipper.highlights_for_url(url);
        self.last_replayed_highlights_count = items.len();
        #[cfg(windows)]
        if !items.is_empty() && self.webview_probe_enabled() {
            if let Ok(items_json) = serde_json::to_string(&items) {
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::ReplayHighlights {
                        tab_id,
                        items_json,
                    });
            }
        }
        #[cfg(not(windows))]
        let _ = tab_id;
        items.len()
    }

    /// Handles actions emitted by the in-page Shadow-DOM selection popover bridge.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_selection_popover_action(
        &mut self,
        tab_id: usize,
        action: &str,
        quote: &str,
        selection_html: &str,
        color: &str,
        note: &str,
        prefix: &str,
        suffix: &str,
        page_url: &str,
        page_title: &str,
        clip_id: &str,
        highlight_id: &str,
    ) -> Result<String, String> {
        let fallback_url = self.active_tab_url_string();
        let effective_url = if page_url.trim().is_empty() {
            if fallback_url.trim().is_empty() {
                "about:blank"
            } else {
                fallback_url.as_str()
            }
        } else {
            page_url.trim()
        };
        let fallback_title = self.active_tab().title().to_string();
        let effective_title = if page_title.trim().is_empty() {
            if fallback_title.trim().is_empty() {
                effective_url
            } else {
                fallback_title.as_str()
            }
        } else {
            page_title.trim()
        };

        match action {
            "highlight" => {
                let effective_note = if note.trim().is_empty() {
                    "划词高亮"
                } else {
                    note.trim()
                };
                let (clip, hl) = self.clipper.add_or_append_selection_highlight(
                    effective_url,
                    effective_title,
                    quote,
                    effective_note,
                    color,
                    prefix,
                    suffix,
                )?;
                let _ = self.page_memory.index_typed_document(
                    effective_url,
                    effective_title,
                    "selection_highlight",
                    &format!("{quote}\n{}", hl.note),
                    self.in_private,
                    crate::hybrid_memory::MemorySourceKind::Highlight,
                );
                let _ = self.replay_highlights_for_tab(tab_id, effective_url);
                self.clipper_status = format!("已高亮 {}（{}）", hl.highlight_id, clip.clip_id);
                Ok(hl.highlight_id)
            }
            "clip_selection" => {
                let html = if !selection_html.trim().is_empty() {
                    selection_html.to_string()
                } else {
                    format!(
                        "<p>{}</p>",
                        crate::page_tools::html_escape(quote.trim())
                    )
                };
                let wrapped = format!(
                    "<html><head><title>{}</title></head><body>{html}</body></html>",
                    crate::page_tools::html_escape(effective_title)
                );
                let rec = self.clip_from_html(
                    effective_url,
                    &wrapped,
                    crate::web_clipper::ClipMode::Selection,
                    "",
                    "",
                    "",
                    note,
                    vec!["selection".into()],
                    self.clip_download_media,
                    0,
                )?;
                Ok(rec.clip_id)
            }
            "translate" => self.handle_context_selection_action(
                "translate",
                quote,
                effective_url,
                effective_title,
            ),
            "ask_ai" => {
                let res = self.handle_context_selection_action(
                    "lens_capture",
                    quote,
                    effective_url,
                    effective_title,
                )?;
                self.copilot_open = true;
                Ok(res)
            }
            "lens_capture" => self.handle_context_selection_action(
                "lens_capture",
                quote,
                effective_url,
                effective_title,
            ),
            "delete_highlight" => {
                let removed = self.clipper.delete_highlight(clip_id, highlight_id)?;
                if removed {
                    self.clipper_status = format!("已移除高亮 {highlight_id}");
                }
                Ok(if removed { "deleted" } else { "not_found" }.to_string())
            }
            other => Err(format!("unknown selection popover action `{other}`")),
        }
    }

    pub fn login_prompt_visible(&self) -> bool {
        self.login_prompt_visible
    }

    pub fn login_prompt_origin(&self) -> &str {
        &self.login_prompt_origin
    }

    pub fn login_prompt_password_inputs(&self) -> usize {
        self.login_prompt_password_inputs
    }

    pub fn login_prompt_otp_inputs(&self) -> usize {
        self.login_prompt_otp_inputs
    }

    pub fn login_prompt_matched_count(&self) -> usize {
        self.login_prompt_matched_count
    }

    fn refresh_login_prompt_matches(&mut self) {
        self.check_vault_auto_lock();
        if !self.login_prompt_visible || !self.vault.is_unlocked() {
            self.login_prompt_matched_count = 0;
            return;
        }
        self.login_prompt_matched_count = self
            .vault
            .autofill_for_origin(&self.login_prompt_origin)
            .map(|v| v.len())
            .unwrap_or(0);
    }

    pub fn on_login_form_detected(
        &mut self,
        origin: &str,
        password_inputs: usize,
        otp_inputs: usize,
    ) -> bool {
        if password_inputs == 0 && otp_inputs == 0 {
            return false;
        }
        let Ok(norm) = crate::credential_vault::normalize_exact_origin(origin) else {
            return false;
        };
        self.login_prompt_origin = norm.clone();
        self.login_prompt_password_inputs = password_inputs;
        self.login_prompt_otp_inputs = otp_inputs;
        self.login_prompt_visible = true;
        self.refresh_login_prompt_matches();
        let tab_id = self.active_tab().id;
        self.push_vault_picker_state_to_tab(tab_id, &norm);
        true
    }

    pub fn pending_credential_save_for_active_tab(
        &self,
    ) -> Option<&crate::credential_vault::PendingCredentialSave> {
        let active_id = self.active_tab().id;
        self.pending_credential_save
            .as_ref()
            .filter(|p| p.tab_id == active_id)
    }

    pub fn vault_save_error(&self) -> &str {
        &self.vault_save_error
    }

    /// Captures a submitted login form into memory for the Chrome-style save/update banner.
    /// Skips InPrivate mode, empty fields, invalid origins, and already-saved identical credentials.
    pub fn on_credential_submit_captured(
        &mut self,
        tab_id: usize,
        origin: &str,
        username: &str,
        password: &str,
    ) -> bool {
        if self.in_private {
            return false;
        }
        let user_t = username.trim();
        if user_t.is_empty() || password.is_empty() {
            return false;
        }
        let Ok(norm) = crate::credential_vault::normalize_exact_origin(origin) else {
            return false;
        };
        self.check_vault_auto_lock();
        let (is_update, existing_id) = if self.vault.is_unlocked() {
            if let Some(existing) = self.vault.find_by_origin_and_username(&norm, user_t) {
                if existing.password == password {
                    return false;
                }
                (true, Some(existing.id.clone()))
            } else {
                (false, None)
            }
        } else {
            (false, None)
        };
        self.pending_credential_save = Some(crate::credential_vault::PendingCredentialSave {
            tab_id,
            origin: norm,
            username: user_t.to_string(),
            password: password.to_string(),
            is_update,
            existing_id,
        });
        self.vault_save_error.clear();
        self.login_prompt_visible = false;
        true
    }

    pub fn vault_save_requires_master_password(&self) -> bool {
        if self.vault.is_unlocked() {
            return false;
        }
        if crate::credential_vault::dpapi_supported()
            && (self.vault.has_dpapi_key() || !self.vault.has_vault_file())
        {
            return false;
        }
        true
    }

    pub fn vault_confirm_pending_save(
        &mut self,
        master_password: Option<&str>,
    ) -> Result<String, String> {
        self.check_vault_auto_lock();
        if !self.vault.is_unlocked() {
            let pw = master_password.unwrap_or("").trim();
            if pw.is_empty() && !self.vault_save_requires_master_password() {
                let path = self.vault.path().to_path_buf();
                match crate::credential_vault::CredentialVault::create_or_unlock_with_dpapi(path) {
                    Ok(v) => {
                        self.vault = v;
                        self.vault_totp_preview.clear();
                        self.vault_status = "已解锁（系统保护）".into();
                        self.vault_save_error.clear();
                    }
                    Err(err) => {
                        self.vault_save_error = format!("保存失败: {err}");
                        return Err(self.vault_save_error.clone());
                    }
                }
            } else {
                if pw.is_empty() {
                    let msg = "请输入主密码以解锁并保存".to_string();
                    self.vault_save_error = msg.clone();
                    return Err(msg);
                }
                if let Err(err) = self.vault_unlock(pw) {
                    self.vault_save_error = format!("解锁失败: {err}");
                    return Err(self.vault_save_error.clone());
                }
            }
        }
        let Some(pending) = self.pending_credential_save.take() else {
            return Err("no pending credential to save".into());
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let existing = self
            .vault
            .find_by_origin_and_username(&pending.origin, &pending.username)
            .cloned();
        let entry_id = existing
            .as_ref()
            .map(|e| e.id.clone())
            .unwrap_or_else(|| format!("cred-{now_ms}-{}", self.autofill_audit.len() + 1));
        let entry = crate::credential_vault::CredentialEntry {
            id: entry_id.clone(),
            origin: pending.origin.clone(),
            username: pending.username.clone(),
            password: pending.password.clone(),
            totp_secret: existing.as_ref().and_then(|e| e.totp_secret.clone()),
            passkey_rp_id: existing.as_ref().and_then(|e| e.passkey_rp_id.clone()),
            notes: existing.map(|e| e.notes).unwrap_or_default(),
            updated_at_ms: now_ms,
        };
        if let Err(err) = self.vault.add_or_update(entry) {
            self.vault_save_error = format!("保存失败: {err}");
            self.pending_credential_save = Some(pending);
            return Err(self.vault_save_error.clone());
        }
        self.touch_vault_activity();
        self.vault_save_error.clear();
        self.vault_status = format!("已保存至 {}", pending.origin);
        self.refresh_login_prompt_matches();
        self.push_vault_picker_state_to_tab(pending.tab_id, &pending.origin);
        self.push_vault_picker_state_to_active_tab();
        Ok(entry_id)
    }

    pub fn vault_reset_to_dpapi_and_save(&mut self) -> Result<String, String> {
        if self.in_private {
            return Err("无痕模式下不可切换自动保存".into());
        }
        let path = self.vault.path().to_path_buf();
        match crate::credential_vault::CredentialVault::archive_legacy_and_create_dpapi(path) {
            Ok((new_vault, _backup_path)) => {
                self.vault = new_vault;
                self.vault_totp_preview.clear();
                self.vault_save_error.clear();
                self.vault_status = "已启用系统保护自动保存".into();
                if self.pending_credential_save.is_some() {
                    return self.vault_confirm_pending_save(None);
                }
                self.refresh_login_prompt_matches();
                self.push_vault_picker_state_to_active_tab();
                Ok("dpapi-reset".into())
            }
            Err(err) => {
                self.vault_save_error = format!("切换失败: {err}");
                Err(self.vault_save_error.clone())
            }
        }
    }

    pub fn vault_dismiss_pending_save(&mut self) {
        self.pending_credential_save = None;
        self.vault_save_error.clear();
    }

    pub fn push_vault_picker_state_to_tab(&mut self, tab_id: usize, origin: &str) {
        let Ok(norm) = crate::credential_vault::normalize_exact_origin(origin) else {
            return;
        };
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            let locked = !self.vault.is_unlocked();
            let has_vault_file = self.vault.has_vault_file();
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let items = if locked {
                Vec::new()
            } else {
                self.vault.matched_summaries_for_url(&norm, now_secs)
            };
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SyncVaultPicker {
                    tab_id,
                    origin: norm,
                    locked,
                    has_vault_file,
                    items,
                });
        }
        #[cfg(not(windows))]
        let _ = (tab_id, norm);
    }

    pub fn push_vault_picker_state_to_active_tab(&mut self) {
        let tab_id = self.active_tab().id;
        let url = self.active_tab_url_string();
        if let Ok(origin) = crate::credential_vault::normalize_exact_origin(&url) {
            self.push_vault_picker_state_to_tab(tab_id, &origin);
        }
    }

    pub fn vault_pick_credential_for_tab(
        &mut self,
        tab_id: usize,
        origin: &str,
        entry_id: &str,
    ) -> Result<crate::credential_vault::AutofillAuditRecord, String> {
        self.check_vault_auto_lock();
        if self.active_tab().id != tab_id {
            return Err("inactive tab".into());
        }
        if !self.vault.is_unlocked() {
            return Err("vault is locked".into());
        }
        let norm_req = crate::credential_vault::normalize_exact_origin(origin)?;
        let active_origin =
            crate::credential_vault::normalize_exact_origin(&self.active_tab_url_string())?;
        if norm_req != active_origin {
            return Err("picker origin mismatch".into());
        }
        let rec = self.vault_autofill_active_tab(entry_id)?;
        self.login_prompt_visible = false;
        Ok(rec)
    }

    pub fn on_vault_unlock_requested(&mut self, origin: &str) {
        if let Ok(norm) = crate::credential_vault::normalize_exact_origin(origin) {
            self.login_prompt_origin = norm;
            self.login_prompt_visible = true;
        }
        self.vault_panel_open = true;
    }

    pub fn dismiss_login_prompt(&mut self) {
        self.login_prompt_visible = false;
    }

    pub fn login_prompt_fill_or_open_vault(&mut self) -> Result<String, String> {
        self.check_vault_auto_lock();
        if self.vault.is_unlocked() && !self.login_prompt_origin.is_empty() {
            let active_origin =
                crate::credential_vault::normalize_exact_origin(&self.active_tab_url_string()).ok();
            if active_origin.as_deref() == Some(self.login_prompt_origin.as_str()) {
                let first_id = self
                    .vault
                    .autofill_for_origin(&self.login_prompt_origin)
                    .ok()
                    .and_then(|v| v.first().map(|e| e.id.clone()));
                if let Some(id) = first_id {
                    self.vault_autofill_active_tab(&id)?;
                    self.login_prompt_visible = false;
                    return Ok("autofilled".into());
                }
            }
        }
        self.vault_panel_open = true;
        self.login_prompt_visible = false;
        Ok("opened_vault_panel".into())
    }

    // ── PLAN-039: Built-in Task Manager (`Shift+Esc`) ──

    pub fn task_manager_open(&self) -> bool {
        self.task_manager_open
    }

    pub fn task_manager_snapshot(&self) -> &crate::task_manager::TaskManagerSnapshot {
        &self.task_manager_snapshot
    }

    pub fn open_task_manager(&mut self) {
        self.task_manager_open = true;
        self.refresh_task_manager();
    }

    pub fn close_task_manager(&mut self) {
        self.task_manager_open = false;
    }

    pub fn refresh_task_manager(&mut self) {
        self.task_manager_snapshot = crate::task_manager::capture_task_manager_snapshot(self, &[]);
    }

    pub fn task_manager_hibernate(&mut self, row_index: usize) -> Result<(), String> {
        let Some(row) = self.task_manager_snapshot.rows.get(row_index).cloned() else {
            return Err("task manager row index out of range".into());
        };
        crate::task_manager::task_manager_hibernate_row(self, &row.row_id)?;
        self.refresh_task_manager();
        Ok(())
    }

    pub fn task_manager_terminate(&mut self, row_index: usize) -> Result<(), String> {
        let Some(row) = self.task_manager_snapshot.rows.get(row_index).cloned() else {
            return Err("task manager row index out of range".into());
        };
        crate::task_manager::task_manager_terminate_row(self, &row.row_id)?;
        self.refresh_task_manager();
        Ok(())
    }

    // ── PLAN-041: Credential Autofill UI & Origin-Bound Injection ──

    pub fn vault(&self) -> &crate::credential_vault::CredentialVault {
        &self.vault
    }

    pub fn vault_mut(&mut self) -> &mut crate::credential_vault::CredentialVault {
        &mut self.vault
    }

    pub fn vault_panel_open(&self) -> bool {
        self.vault_panel_open
    }

    pub fn vault_status(&self) -> &str {
        &self.vault_status
    }

    pub fn vault_totp_preview(&self) -> &str {
        &self.vault_totp_preview
    }

    pub fn autofill_audit(&self) -> &[crate::credential_vault::AutofillAuditRecord] {
        &self.autofill_audit
    }

    pub fn toggle_vault_panel(&mut self) -> bool {
        self.check_vault_auto_lock();
        self.vault_panel_open = !self.vault_panel_open;
        if self.vault_panel_open {
            self.omega_popup_open = false;
            self.clipper_panel_open = false;
        }
        self.vault_panel_open
    }

    pub fn open_vault_panel(&mut self) {
        self.check_vault_auto_lock();
        self.omega_popup_open = false;
        self.clipper_panel_open = false;
        self.vault_panel_open = true;
    }

    pub fn close_vault_panel(&mut self) {
        self.vault_panel_open = false;
        self.vault_totp_preview.clear();
    }

    pub fn check_vault_auto_lock(&mut self) -> bool {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if self.vault.check_auto_lock(now_ms) {
            self.vault_totp_preview.clear();
            self.vault_status = "空闲超时已自动锁定".into();
            true
        } else {
            false
        }
    }

    fn touch_vault_activity(&mut self) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.vault.touch_activity(now_ms);
    }

    pub fn active_tab_url_string(&self) -> String {
        self.active_tab()
            .committed
            .as_ref()
            .map(|p| p.target.canonical.clone())
            .unwrap_or_default()
    }

    pub fn vault_badge_text(&self) -> String {
        if !self.vault.is_unlocked() {
            return "🔑 锁".into();
        }
        let url = self.active_tab_url_string();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let count = self.vault.matched_summaries_for_url(&url, now_secs).len();
        if count > 0 {
            format!("🔑 {count}")
        } else {
            "🔑".into()
        }
    }

    pub fn vault_matched_entries(&self) -> Vec<crate::credential_vault::AutofillMatchSummary> {
        let url = self.active_tab_url_string();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.vault.matched_summaries_for_url(&url, now_secs)
    }

    pub fn vault_unlock(&mut self, master_password: &str) -> Result<(), String> {
        let path = self.vault.path().to_path_buf();
        let timeout = self.vault.auto_lock_timeout_secs();
        match crate::credential_vault::CredentialVault::create_or_unlock(path, master_password) {
            Ok(mut v) => {
                v.set_auto_lock_timeout(timeout);
                self.vault = v;
                self.vault_totp_preview.clear();
                self.vault_status = "已解锁".into();
                if !self.in_private
                    && crate::credential_vault::dpapi_supported()
                    && !self.vault.has_dpapi_key()
                    && self.vault.seal_current_passphrase_to_dpapi().is_ok()
                {
                    self.vault_status = "已解锁（系统保护）".into();
                }
                self.vault_save_error.clear();
                if let Some(pending) = self.pending_credential_save.as_mut() {
                    if let Some(existing) = self
                        .vault
                        .find_by_origin_and_username(&pending.origin, &pending.username)
                    {
                        pending.is_update = true;
                        pending.existing_id = Some(existing.id.clone());
                    } else {
                        pending.is_update = false;
                        pending.existing_id = None;
                    }
                }
                self.refresh_login_prompt_matches();
                self.push_vault_picker_state_to_active_tab();
                Ok(())
            }
            Err(err) => {
                self.vault_status = format!("解锁失败: {err}");
                Err(err)
            }
        }
    }

    pub fn vault_lock(&mut self) {
        self.vault.lock();
        self.vault_totp_preview.clear();
        self.vault_status = "已锁定".into();
        self.refresh_login_prompt_matches();
        self.push_vault_picker_state_to_active_tab();
    }

    pub fn vault_add_for_active_origin(
        &mut self,
        origin_override: Option<&str>,
        username: &str,
        password: &str,
        totp_secret: Option<&str>,
    ) -> Result<String, String> {
        self.check_vault_auto_lock();
        if !self.vault.is_unlocked() {
            return Err("vault is locked".into());
        }
        if username.trim().is_empty() {
            return Err("username must not be empty".into());
        }
        if password.is_empty() {
            return Err("password must not be empty".into());
        }
        let raw_origin = origin_override
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.active_tab_url_string());
        let origin = crate::credential_vault::normalize_exact_origin(&raw_origin)?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let id = format!("cred-{now_ms}-{}", self.autofill_audit.len() + 1);
        let totp = totp_secret
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self.vault
            .add_or_update(crate::credential_vault::CredentialEntry {
                id: id.clone(),
                origin: origin.clone(),
                username: username.trim().to_string(),
                password: password.to_string(),
                totp_secret: totp,
                passkey_rp_id: None,
                notes: String::new(),
                updated_at_ms: now_ms,
            })?;
        self.touch_vault_activity();
        self.vault_status = format!("已保存至 {origin}");
        Ok(id)
    }

    pub fn vault_delete(&mut self, entry_id: &str) -> Result<bool, String> {
        self.check_vault_auto_lock();
        let removed = self.vault.remove(entry_id)?;
        self.touch_vault_activity();
        self.vault_totp_preview.clear();
        self.vault_status = if removed {
            "已删除凭据".into()
        } else {
            "未找到凭据".into()
        };
        Ok(removed)
    }

    pub fn vault_generate_totp_preview(&mut self, entry_id: &str) -> Result<String, String> {
        self.check_vault_auto_lock();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let code = self.vault.generate_totp(entry_id, now_secs)?;
        self.touch_vault_activity();
        let rem = 30u64.saturating_sub(now_secs % 30);
        self.vault_totp_preview = format!("{code} ({rem}s)");
        self.vault_status = format!("已生成 TOTP（剩余 {rem}s）");
        Ok(code)
    }

    /// Strict exact-origin autofill for the active tab.
    /// NEVER logs or stores plaintext passwords/TOTP secrets in audit logs or status strings.
    pub fn vault_autofill_active_tab(
        &mut self,
        entry_id: &str,
    ) -> Result<crate::credential_vault::AutofillAuditRecord, String> {
        self.check_vault_auto_lock();
        if !self.vault.is_unlocked() {
            return Err("vault is locked".into());
        }
        let active_url = self.active_tab_url_string();
        let active_origin = crate::credential_vault::normalize_exact_origin(&active_url)?;
        let Some(entry) = self.vault.entry_by_id(entry_id).cloned() else {
            return Err(format!("credential `{entry_id}` not found"));
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if entry.origin != active_origin {
            let rec = crate::credential_vault::AutofillAuditRecord {
                timestamp_ms: now_ms,
                origin: active_origin,
                entry_id: entry_id.to_string(),
                outcome: "rejected_origin_mismatch".into(),
            };
            self.autofill_audit.push(rec);
            self.vault_status = "已拒绝：来源不匹配".into();
            return Err("autofill rejected: origin mismatch".into());
        }
        let now_secs = now_ms / 1000;
        let totp_code = if entry.totp_secret.is_some() {
            self.vault.generate_totp(&entry.id, now_secs).ok()
        } else {
            None
        };
        let script = crate::credential_vault::build_webview_autofill_script(
            &active_origin,
            &entry.username,
            &entry.password,
            totp_code.as_deref(),
        )?;
        let is_wv = matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        #[cfg(windows)]
        if is_wv && self.webview_probe_enabled() {
            let tab_id = self.active_tab().id;
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::ExecuteVaultScript { tab_id, script });
        }
        #[cfg(not(windows))]
        let _ = script;
        let outcome = if is_wv {
            "dispatched_webview"
        } else {
            "verified_origin_ready"
        };
        let rec = crate::credential_vault::AutofillAuditRecord {
            timestamp_ms: now_ms,
            origin: active_origin.clone(),
            entry_id: entry.id,
            outcome: outcome.into(),
        };
        self.autofill_audit.push(rec.clone());
        self.touch_vault_activity();
        self.vault_status = format!("已安全填充至 {active_origin}");
        Ok(rec)
    }

    // ── PLAN-043: Offline Web Clipper & AutoNotes FeaturePack (`notes.fpack/1`) ──

    pub fn clipper(&self) -> &crate::web_clipper::WebClipperStore {
        &self.clipper
    }

    pub fn clipper_mut(&mut self) -> &mut crate::web_clipper::WebClipperStore {
        &mut self.clipper
    }

    pub fn clipper_panel_open(&self) -> bool {
        self.clipper_panel_open
    }

    pub fn clipper_status(&self) -> &str {
        &self.clipper_status
    }

    pub fn set_notes_fp_url(&mut self, url: impl Into<String>) {
        self.notes_fp_url = url.into();
    }

    pub fn notes_fp_url(&self) -> &str {
        &self.notes_fp_url
    }

    pub fn clip_mode(&self) -> crate::web_clipper::ClipMode {
        self.clip_mode
    }

    pub fn set_clip_mode(&mut self, mode: crate::web_clipper::ClipMode) {
        self.clip_mode = mode;
    }

    pub fn clip_tags_input(&self) -> &str {
        &self.clip_tags_input
    }

    pub fn set_clip_tags_input(&mut self, tags: impl Into<String>) {
        self.clip_tags_input = tags.into();
    }

    pub fn clip_note_input(&self) -> &str {
        &self.clip_note_input
    }

    pub fn set_clip_note_input(&mut self, note: impl Into<String>) {
        self.clip_note_input = note.into();
    }

    pub fn clip_download_media(&self) -> bool {
        self.clip_download_media
    }

    pub fn set_clip_download_media(&mut self, enabled: bool) {
        self.clip_download_media = enabled;
    }

    pub fn clip_auto_sync_notes(&self) -> bool {
        self.clip_auto_sync_notes
    }

    pub fn set_clip_auto_sync_notes(&mut self, enabled: bool) {
        self.clip_auto_sync_notes = enabled;
    }

    pub fn notes_fp_online(&self) -> bool {
        self.notes_fp_online
    }

    pub fn notes_fp_status_label(&self) -> &str {
        &self.notes_fp_status_label
    }

    pub fn parse_clip_tags(&self) -> Vec<String> {
        self.clip_tags_input
            .split([',', '，', ';', '；'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn notes_capability_config(&self) -> crate::web_clipper::NotesCapabilityConfig {
        crate::web_clipper::NotesCapabilityConfig::discover(&self.notes_fp_url, self.config_root())
    }

    pub fn probe_notes_capability(
        &mut self,
    ) -> Result<crate::web_clipper::NotesHealthReport, String> {
        let cfg = self.notes_capability_config();
        let client = crate::web_clipper::NotesFeaturePackClient::new(cfg.base_url)
            .with_timeout(std::time::Duration::from_millis(350));
        match client.probe_health() {
            Ok(report) => {
                self.notes_fp_online = report.compatible;
                self.notes_fp_status_label = if report.compatible {
                    "AutoNotes 在线".to_string()
                } else {
                    format!("AutoNotes 协议不匹配 ({})", report.interface)
                };
                Ok(report)
            }
            Err(err) => {
                self.notes_fp_online = false;
                self.notes_fp_status_label = "AutoNotes 离线".to_string();
                Err(err)
            }
        }
    }

    pub fn open_autonotes_app(&mut self) -> Result<(), String> {
        match crate::app_link::open_app("auto-notes") {
            Ok(()) => {
                self.clipper_status = "已请求打开 AutoNotes".to_string();
                Ok(())
            }
            Err(err) => {
                self.clipper_status = format!("无法打开 AutoNotes：{err}");
                Err(err)
            }
        }
    }

    pub fn toggle_clipper_panel(&mut self) -> bool {
        self.clipper_panel_open = !self.clipper_panel_open;
        if self.clipper_panel_open {
            self.omega_popup_open = false;
            self.vault_panel_open = false;
            let _ = self.probe_notes_capability();
        }
        self.clipper_panel_open
    }

    pub fn close_clipper_panel(&mut self) {
        self.clipper_panel_open = false;
    }

    pub fn clip_from_html(
        &mut self,
        source_url: &str,
        raw_html: &str,
        mode: crate::web_clipper::ClipMode,
        author_hint: &str,
        site_hint: &str,
        published_hint: &str,
        personal_note: &str,
        tags: Vec<String>,
        download_media: bool,
        extra_stripped_count: usize,
    ) -> Result<crate::web_clipper::ClipRecord, String> {
        let extracted = crate::web_clipper::extract_clip_autodown(
            source_url,
            raw_html,
            mode,
            author_hint,
            site_hint,
            published_hint,
            personal_note,
            &tags,
            extra_stripped_count,
        );
        let proxy_url = self.proxy_manager.reqwest_proxy_url();
        let rec = self.clipper.clip_autodown_article(
            &extracted,
            personal_note,
            tags,
            download_media,
            proxy_url.as_deref(),
        )?;
        let _ = self.page_memory.index_typed_document(
            &rec.url,
            &rec.title,
            "clip-autodown",
            &extracted.plain_text,
            self.in_private,
            crate::hybrid_memory::MemorySourceKind::Clip,
        );
        self.clipper_status = format!(
            "已剪藏 {}（净化 {} 处，媒体 {} 项）",
            rec.clip_id,
            rec.stripped_noise_count,
            rec.media.len()
        );
        if self.clip_auto_sync_notes {
            let _ = self.sync_clip_with_offline_fallback(&rec.clip_id, "");
        }
        Ok(self
            .clipper
            .get_clip(&rec.clip_id)
            .cloned()
            .unwrap_or(rec))
    }

    pub fn start_live_clip_active_page(&mut self) -> Result<(), String> {
        let is_webview = matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        if is_webview {
            #[cfg(windows)]
            if self.webview_probe_enabled() {
                let tab_id = self.active_tab().id;
                let mode = self.clip_mode;
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::ExtractClip { tab_id, mode });
                self.clipper_status = format!("正在以「{}」模式净化提取…", mode.label_zh());
                return Ok(());
            }
        }
        let tags = self.parse_clip_tags();
        let _ = self.clip_active_page(tags)?;
        if self.clip_auto_sync_notes {
            if let Some(latest) = self.clipper.list_clips(None).first().cloned() {
                let _ = self.sync_clip_with_offline_fallback(&latest.clip_id, "");
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_extracted_clip(
        &mut self,
        _tab_id: usize,
        source_url: &str,
        title_fallback: &str,
        author_hint: &str,
        site_hint: &str,
        published_hint: &str,
        html: &str,
        selection_html: &str,
        stripped_noise_count: usize,
        mode: crate::web_clipper::ClipMode,
    ) -> Result<crate::web_clipper::ClipRecord, String> {
        let chosen_html = if mode == crate::web_clipper::ClipMode::Selection
            && !selection_html.trim().is_empty()
        {
            selection_html
        } else {
            html
        };
        let wrapped_html = if !title_fallback.trim().is_empty()
            && !chosen_html.to_ascii_lowercase().contains("<title")
            && !chosen_html.to_ascii_lowercase().contains("og:title")
        {
            format!(
                "<html><head><title>{}</title></head><body>{chosen_html}</body></html>",
                crate::page_tools::html_escape(title_fallback)
            )
        } else {
            chosen_html.to_string()
        };
        let tags = self.parse_clip_tags();
        let note = self.clip_note_input.clone();
        let download_media = self.clip_download_media;
        let rec = self.clip_from_html(
            source_url,
            &wrapped_html,
            mode,
            author_hint,
            site_hint,
            published_hint,
            &note,
            tags,
            download_media,
            stripped_noise_count,
        )?;
        self.clip_note_input.clear();
        Ok(rec)
    }

    pub fn open_clip_in_tab(&mut self, clip_id: &str) -> Result<usize, String> {
        let clip = self
            .clipper
            .get_clip(clip_id)
            .cloned()
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let body = if !clip.autodown_body.trim().is_empty() {
            clip.autodown_body.clone()
        } else if !clip.autodown_path.is_empty() {
            std::fs::read_to_string(&clip.autodown_path).unwrap_or_else(|_| clip.markdown_body.clone())
        } else {
            clip.markdown_body.clone()
        };
        let canonical = format!("clip://{}/clip.ad", clip.clip_id);
        let base_dir = Path::new(&clip.autodown_path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| Some(self.clipper.clip_dir(&clip.clip_id)));
        let page = WebDocPage {
            address: canonical.clone(),
            canonical: canonical.clone(),
            title: format!("剪藏 · {}", clip.title),
            release: "web-clip".to_string(),
            app_id: "autoscape.clipper".to_string(),
            body,
            sha256_hex: clip.source_hash.clone(),
            base_dir,
            media_assets: clip.media.clone(),
        };
        let mut tab = ShellTab::new_gallery(self.next_tab_id);
        self.next_tab_id += 1;
        tab.committed = Some(CommittedPage {
            target: ResolvedTarget {
                identity: format!("clip.{}", clip.clip_id),
                display: page.title.clone(),
                canonical: canonical.clone(),
                kind: ShellAppKind::WebDoc,
                web: None,
                add: None,
            },
            session: None,
            web: Some(page.clone()),
        });
        tab.history.push(HistoryEntry {
            address: canonical,
            title: page.title,
            route: HistoryRoute::App,
        });
        tab.cursor = 0;
        self.tabs.push(tab);
        let idx = self.tabs.len() - 1;
        self.clipper_panel_open = false;
        self.activate_tab_index(idx);
        Ok(idx)
    }

    pub fn delete_clip(&mut self, clip_id: &str) -> Result<bool, String> {
        let removed = self.clipper.delete_clip(clip_id)?;
        if removed {
            self.clipper_status = format!("已删除剪藏 {clip_id}");
        }
        Ok(removed)
    }

    pub fn export_clip_to_jade_default(&mut self, clip_id: &str) -> Result<PathBuf, String> {
        let cfg = self.notes_capability_config();
        let export_id = format!("exp-{clip_id}");
        let pkg = self.export_clip_to_jade(clip_id, &cfg.export_dir, &export_id)?;
        self.clipper_status = format!("已导出 Jade 快照 {}", pkg.display());
        Ok(pkg)
    }

    pub fn clip_active_page(
        &mut self,
        tags: Vec<String>,
    ) -> Result<crate::web_clipper::ClipRecord, String> {
        let snap = crate::ai_snapshot::capture_host_snapshot(self, 0);
        let url = if snap.url.trim().is_empty() {
            "app://auto.gallery/".to_string()
        } else {
            snap.url
        };
        let title = if snap.title.trim().is_empty() {
            url.clone()
        } else {
            snap.title
        };
        let body = if snap.compact_text.trim().is_empty() {
            title.clone()
        } else {
            snap.compact_text
        };
        let rec = self.clipper.clip_page(&url, &title, "", &body, tags)?;
        let _ = self.page_memory.index_typed_document(
            &url,
            &title,
            &snap.kernel,
            &body,
            self.in_private,
            crate::hybrid_memory::MemorySourceKind::Clip,
        );
        self.clipper_status = format!("已离线剪藏 {}", rec.clip_id);
        Ok(rec)
    }

    pub fn add_highlight_to_clip(
        &mut self,
        clip_id: &str,
        quote: &str,
        note: &str,
        color: &str,
    ) -> Result<crate::web_clipper::ClipHighlight, String> {
        let hl = self.clipper.add_highlight(clip_id, quote, note, color, None)?;
        self.clipper_status = format!("已添加批注 {}", hl.highlight_id);
        Ok(hl)
    }

    pub fn sync_clip_to_notes_fp(
        &mut self,
        clip_id: &str,
        cred: &str,
    ) -> Result<crate::web_clipper::NotesSyncReceipt, String> {
        self.sync_clip_to_notes_fp_with_options(clip_id, cred, true)
    }

    pub fn sync_clip_to_notes_fp_with_options(
        &mut self,
        clip_id: &str,
        cred_override: &str,
        sync_assets_and_tags: bool,
    ) -> Result<crate::web_clipper::NotesSyncReceipt, String> {
        let clip = self
            .clipper
            .get_clip(clip_id)
            .cloned()
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let full_text = self.clipper.render_annotated_markdown(clip_id)?;
        let (body_text, was_truncated) =
            crate::web_clipper::prepare_notes_sync_body(&full_text);
        let source = crate::web_clipper::build_scape_source_snapshot(
            &clip.url,
            &clip.title,
            &clip.author,
            &clip.excerpt,
            &clip.markdown_body,
            "url",
            &clip.url,
        )?;
        let op_id = format!("scape-{}-{}", clip.clip_id, &clip.source_hash[..12]);
        let cfg = self.notes_capability_config();
        let cred = if !cred_override.trim().is_empty() {
            cred_override.trim().to_string()
        } else {
            cfg.cred
        };
        let client = crate::web_clipper::NotesFeaturePackClient::new(cfg.base_url);
        let mut receipt =
            client.capture_source_adapter(&cred, "scape", &op_id, &source, &body_text, "", "")?;

        if sync_assets_and_tags {
            if let Some(note_id_num) = receipt.note_id {
                let mut asset_count = 0usize;
                for (idx, media) in clip.media.iter().enumerate() {
                    let p = Path::new(&media.local_path);
                    if !p.exists() {
                        continue;
                    }
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("asset");
                    let asset_op = format!("{op_id}-a{}", idx + 1);
                    if client
                        .import_asset(
                            &asset_op,
                            note_id_num,
                            p,
                            name,
                            media.kind.as_str(),
                            &media.mime,
                            "scape",
                        )
                        .is_ok()
                    {
                        asset_count += 1;
                    }
                }
                if was_truncated && !clip.autodown_path.is_empty() {
                    let ad_path = Path::new(&clip.autodown_path);
                    if ad_path.exists() {
                        let ad_op = format!("{op_id}-ad");
                        if client
                            .import_asset(
                                &ad_op,
                                note_id_num,
                                ad_path,
                                "clip.ad",
                                "file",
                                "text/markdown",
                                "scape",
                            )
                            .is_ok()
                        {
                            asset_count += 1;
                        }
                    }
                }
                receipt.synced_assets = asset_count;
            }

            if !clip.tags.is_empty() {
                if let (Some(note_id_str), Some(rev)) =
                    (receipt.note_id_str.as_deref(), receipt.revision)
                {
                    let tag_op = format!("{op_id}-tags");
                    let tag_attempt = format!("{op_id}-ta1");
                    if let Ok(applied) = client.set_tags(
                        &cred,
                        &tag_attempt,
                        note_id_str,
                        rev,
                        &clip.tags,
                        &tag_op,
                    ) {
                        receipt.synced_tags = applied;
                    }
                }
            }
        }

        self.notes_fp_online = true;
        self.notes_fp_status_label = "AutoNotes 在线".to_string();
        self.clipper.set_notes_receipt(clip_id, receipt.clone())?;
        self.clipper_status = if receipt.replayed {
            format!("已同步（幂等重放）{clip_id}")
        } else if receipt.synced_assets > 0 || !receipt.synced_tags.is_empty() {
            format!(
                "已同步至 AutoNotes {clip_id}（附件 {}，标签 {}）",
                receipt.synced_assets,
                receipt.synced_tags.len()
            )
        } else {
            format!("已同步至 AutoNotes {clip_id}")
        };
        Ok(receipt)
    }

    pub fn sync_clip_with_offline_fallback(
        &mut self,
        clip_id: &str,
        cred_override: &str,
    ) -> Result<crate::web_clipper::NotesSyncReceipt, String> {
        match self.sync_clip_to_notes_fp_with_options(clip_id, cred_override, true) {
            Ok(r) => Ok(r),
            Err(err) if crate::web_clipper::is_offline_notes_error(&err) => {
                self.notes_fp_online = false;
                self.notes_fp_status_label = "AutoNotes 离线".to_string();
                let cfg = self.notes_capability_config();
                let handoff_path = self.export_clip_to_handoff(clip_id, &cfg.handoff_dir)?;
                let op_id = self
                    .clipper
                    .get_clip(clip_id)
                    .map(|c| format!("scape-{}-{}", c.clip_id, &c.source_hash[..12]))
                    .unwrap_or_else(|| format!("scape-{clip_id}"));
                let receipt = crate::web_clipper::NotesSyncReceipt {
                    ok: true,
                    operation_id: op_id,
                    note_id: None,
                    revision: None,
                    replayed: false,
                    endpoint: "handoff://incoming".to_string(),
                    raw_json: serde_json::json!({
                        "ok": true,
                        "handoff": true,
                        "path": handoff_path.to_string_lossy(),
                    })
                    .to_string(),
                    synced_at_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64,
                    note_id_str: None,
                    synced_assets: 0,
                    synced_tags: Vec::new(),
                    handoff_path: Some(handoff_path.to_string_lossy().to_string()),
                };
                self.clipper.set_notes_receipt(clip_id, receipt.clone())?;
                self.clipper_status = format!("AutoNotes 离线，已写入交接包 {clip_id}");
                Ok(receipt)
            }
            Err(err) => {
                self.clipper_status = format!("同步失败：{err}");
                Err(err)
            }
        }
    }

    pub fn export_clip_to_handoff(
        &self,
        clip_id: &str,
        handoff_dir: &Path,
    ) -> Result<PathBuf, String> {
        let clip = self
            .clipper
            .get_clip(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        let text = self.clipper.render_annotated_markdown(clip_id)?;
        let source = crate::web_clipper::build_scape_source_snapshot(
            &clip.url,
            &clip.title,
            &clip.author,
            &clip.excerpt,
            &clip.markdown_body,
            "url",
            &clip.url,
        )?;
        let op_id = format!("scape-{}-{}", clip.clip_id, &clip.source_hash[..12]);
        crate::web_clipper::write_launcher_handoff(handoff_dir, &op_id, "scape", &source, &text)
    }

    pub fn export_clip_to_jade(
        &self,
        clip_id: &str,
        export_dir: &Path,
        export_id: &str,
    ) -> Result<PathBuf, String> {
        let clip = self
            .clipper
            .get_clip(clip_id)
            .ok_or_else(|| format!("clip `{clip_id}` not found"))?;
        crate::web_clipper::export_jade_snapshot(export_dir, export_id, clip)
    }

    // ── PLAN-044: AutoLens & Hybrid BM25 + Vector RRF Memory ──

    pub fn lens_extract_active_context(&self) -> crate::autolens::LensContextSnapshot {
        let snap = crate::ai_snapshot::capture_host_snapshot(self, 0);
        let url = if snap.url.trim().is_empty() {
            "app://auto.gallery/".to_string()
        } else {
            snap.url
        };
        if crate::autolens::check_lens_privacy(&url, self.in_private).is_err() {
            return crate::autolens::extract_lens_context("about:start", "Redacted", "");
        }
        let title = if snap.title.trim().is_empty() {
            url.clone()
        } else {
            snap.title
        };
        crate::autolens::extract_lens_context(&url, &title, &snap.compact_text)
    }

    pub fn lens_capture_active_region(
        &mut self,
        region: crate::autolens::LensRegion,
        note: &str,
        sync_cred: Option<&str>,
    ) -> Result<crate::autolens::LensContextSnapshot, String> {
        let page = crate::ai_snapshot::capture_host_snapshot(self, 0);
        let url = if page.url.trim().is_empty() {
            "app://auto.gallery/".to_string()
        } else {
            page.url
        };
        let title = if page.title.trim().is_empty() {
            url.clone()
        } else {
            page.title
        };
        let storage_root = self.store.root().to_path_buf();
        let snap = crate::autolens::capture_lens_region_checked(
            &storage_root,
            &url,
            &title,
            &page.compact_text,
            region,
            note,
            self.in_private,
        )?;
        let idx_url = format!("{url}#{}", snap.capture_id);
        let _ = self.page_memory.index_typed_document(
            &idx_url,
            &format!("AutoLens: {}", snap.title),
            "autolens",
            &format!("{} {}", snap.summary, note),
            self.in_private,
            crate::hybrid_memory::MemorySourceKind::LensRegion,
        );
        if let Some(cred) = sync_cred {
            let (src, attach_path, attach_name) =
                crate::autolens::build_lens_notes_payload(&snap, note)?;
            let client = crate::web_clipper::NotesFeaturePackClient::new(self.notes_fp_url.clone());
            let _ = client.capture_source_adapter(
                cred,
                "lens",
                &snap.capture_id,
                &src,
                note,
                &attach_path,
                &attach_name,
            )?;
        }
        Ok(snap)
    }

    pub fn search_hybrid_memory(
        &self,
        query: &str,
        domain: Option<&str>,
        limit: usize,
        mode: crate::hybrid_memory::HybridSearchMode,
    ) -> Vec<crate::hybrid_memory::HybridSearchHit> {
        self.page_memory
            .search_hybrid(query, domain, limit, false, mode)
    }

    pub fn related_memory_for_active_page(
        &self,
        limit: usize,
    ) -> Vec<crate::hybrid_memory::RelatedDocHit> {
        let active_url = self.active_tab_url_string();
        let Some(anchor) = self
            .page_memory
            .docs()
            .iter()
            .find(|d| d.url == active_url)
        else {
            return Vec::new();
        };
        self.page_memory.find_related(anchor.doc_id, limit)
    }

    // ── PLAN-040: Full-Page Long Screenshot & Vector Annotations ──

    pub fn last_capture_path(&self) -> &str {
        &self.last_capture_path
    }

    pub fn capture_full_page_to_path(
        &mut self,
        out_path: &Path,
        annotations: &[crate::page_capture::CaptureAnnotation],
    ) -> Result<crate::page_capture::CaptureReceipt, String> {
        let is_wv = matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        if is_wv {
            let params = crate::page_capture::build_cdp_full_page_screenshot_params(
                None,
                &crate::page_capture::CaptureMode::FullPage,
            );
            let req_id = self.cdp_send_async(None, "Page.captureScreenshot", params)?;
            self.last_capture_path = out_path.to_string_lossy().to_string();
            return Ok(crate::page_capture::CaptureReceipt {
                kernel: "webview2_cdp".into(),
                path: self.last_capture_path.clone(),
                bytes: 0,
                cdp_request_id: Some(req_id),
                annotation_count: annotations.len(),
            });
        }
        let snap = crate::ai_snapshot::capture_host_snapshot(self, 0);
        let lines: Vec<String> = snap.compact_text.lines().map(str::to_string).collect();
        let svg = crate::page_capture::render_annotated_svg(
            &snap.title,
            &snap.url,
            &lines,
            annotations,
            1024,
            240,
        );
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create capture dir: {e}"))?;
        }
        std::fs::write(out_path, svg.as_bytes()).map_err(|e| format!("write capture svg: {e}"))?;
        self.last_capture_path = out_path.to_string_lossy().to_string();
        Ok(crate::page_capture::CaptureReceipt {
            kernel: snap.kernel,
            path: self.last_capture_path.clone(),
            bytes: svg.len(),
            cdp_request_id: None,
            annotation_count: annotations.len(),
        })
    }

    pub fn capture_full_page_default(&mut self) -> Result<crate::page_capture::CaptureReceipt, String> {
        let out = self
            .store
            .root()
            .join("captures")
            .join(format!("page-tab-{}.svg", self.active_tab().id));
        self.capture_full_page_to_path(&out, &[])
    }

    // ── PLAN-032: Workspaces, Split View, Command Palette & Tab Hibernation ──

    pub fn workspaces(&self) -> &crate::workspace_ux::WorkspaceManager {
        &self.workspaces
    }

    pub fn create_workspace(&mut self, id: &str, name: &str, icon: &str, color: &str) -> Result<crate::workspace_ux::Workspace, String> {
        let ws = self.workspaces.create_workspace(id, name, icon, color)?;
        self.refresh_palette_results();
        Ok(ws)
    }

    pub fn switch_workspace(&mut self, id: &str) -> Result<crate::workspace_ux::Workspace, String> {
        let ws = self.workspaces.switch_workspace(id)?;
        self.refresh_palette_results();
        Ok(ws)
    }

    pub fn assign_active_tab_to_workspace(&mut self, workspace_id: &str) -> Result<(), String> {
        let tid = self.active_tab().id;
        self.workspaces.assign_tab(tid, workspace_id)
    }

    pub fn split_view(&self) -> &crate::workspace_ux::SplitViewState {
        &self.split_view
    }

    pub fn toggle_split_view(&mut self) -> Result<bool, String> {
        if self.split_view.active {
            self.split_view.close();
            return Ok(false);
        }
        if self.tabs.len() < 2 {
            return Err("分屏视图至少需要两个打开的页签".into());
        }
        let primary = self.tabs[self.active].id;
        let secondary_idx = if self.active + 1 < self.tabs.len() {
            self.active + 1
        } else {
            self.active - 1
        };
        let secondary = self.tabs[secondary_idx].id;
        self.split_view.open(primary, secondary)?;
        Ok(true)
    }

    pub fn swap_split_panes(&mut self) {
        self.split_view.swap();
    }

    pub fn set_split_ratio(&mut self, ratio: f32) {
        self.split_view.set_ratio(ratio);
    }

    pub fn split_adjust_ratio(&mut self, delta: f32) {
        self.split_view.adjust_ratio(delta);
    }

    pub fn split_close(&mut self) {
        self.split_view.close();
    }

    pub fn split_open_tabs(
        &mut self,
        primary_tab_id: usize,
        secondary_tab_id: usize,
    ) -> Result<(), String> {
        if !self.tabs.iter().any(|t| t.id == primary_tab_id) {
            return Err(format!("primary tab `{primary_tab_id}` not found"));
        }
        if !self.tabs.iter().any(|t| t.id == secondary_tab_id) {
            return Err(format!("secondary tab `{secondary_tab_id}` not found"));
        }
        self.split_view.open(primary_tab_id, secondary_tab_id)
    }

    pub fn split_focus_pane(&mut self, secondary: bool) -> Result<(), String> {
        if !self.split_view.active {
            return Err("split view is not active".into());
        }
        let target_id = if secondary {
            self.split_view.secondary_tab_id
        } else {
            self.split_view.primary_tab_id
        }
        .ok_or_else(|| "split pane tab id missing".to_string())?;
        let Some(idx) = self.tabs.iter().position(|t| t.id == target_id) else {
            self.split_view.close();
            return Err("split pane tab is no longer open".into());
        };
        self.activate_tab_index(idx);
        Ok(())
    }

    pub fn split_pane_tabs(&self) -> Option<(&ShellTab, &ShellTab)> {
        if !self.split_view.active {
            return None;
        }
        let p_id = self.split_view.primary_tab_id?;
        let s_id = self.split_view.secondary_tab_id?;
        if p_id == s_id {
            return None;
        }
        let primary = self.tabs.iter().find(|t| t.id == p_id)?;
        let secondary = self.tabs.iter().find(|t| t.id == s_id)?;
        Some((primary, secondary))
    }

    pub fn hibernation(&self) -> &crate::workspace_ux::TabHibernationManager {
        &self.hibernation
    }

    pub fn hibernate_tab(&mut self, index: usize, estimated_kb: u64) -> Result<(), String> {
        let tab = self.tabs.get(index).ok_or_else(|| "tab index out of range".to_string())?;
        if index == self.active {
            return Err("cannot hibernate the active tab".into());
        }
        if tab.pinned {
            return Err("cannot hibernate a pinned tab".into());
        }
        if tab.playing_audio && !tab.muted {
            return Err("cannot hibernate an audible tab".into());
        }
        let url = tab.committed_address().unwrap_or("about:blank").to_string();
        let title = tab.title().to_string();
        let id = tab.id;
        self.hibernation.hibernate_tab(id, &url, &title, 0.0, estimated_kb);
        Ok(())
    }

    pub fn hibernate_idle_tabs(&mut self, idle_secs: u64, estimated_kb_each: u64) -> usize {
        let cands: Vec<crate::workspace_ux::HibernationCandidate> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| crate::workspace_ux::HibernationCandidate {
                tab_id: t.id,
                url: t.committed_address().unwrap_or("about:blank").to_string(),
                title: t.title().to_string(),
                active: i == self.active,
                pinned: t.pinned,
                audible: t.playing_audio && !t.muted,
                idle_secs,
                estimated_kb: estimated_kb_each,
            })
            .collect();
        self.hibernation.hibernate_idle_candidates(&cands).len()
    }

    pub fn wake_tab(&mut self, tab_id: usize) -> Option<crate::workspace_ux::HibernatedTabSnapshot> {
        self.hibernation.wake_tab(tab_id)
    }

    // ── PLAN-059: Chrome-style Top-Left Tab Search Popover (`Ctrl+Shift+A`) ──

    pub fn tab_search_open(&self) -> bool {
        self.tab_search_open
    }

    pub fn tab_search_query(&self) -> &str {
        &self.tab_search_query
    }

    pub fn open_tab_search(&mut self) {
        self.close_menu();
        self.palette_open = false;
        self.tab_search_open = true;
    }

    pub fn close_tab_search(&mut self) {
        self.tab_search_open = false;
        self.tab_search_query.clear();
    }

    pub fn toggle_tab_search(&mut self) {
        if self.tab_search_open {
            self.close_tab_search();
        } else {
            self.open_tab_search();
        }
    }

    pub fn set_tab_search_query(&mut self, query: String) {
        self.tab_search_query = query;
    }

    pub fn tab_search_open_tabs(&self) -> Vec<(usize, String, String, bool)> {
        let q = self.tab_search_query.trim().to_ascii_lowercase();
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let raw_title = t.title().to_string();
                let gname = t
                    .group_id
                    .as_deref()
                    .and_then(|gid| self.tab_group_name(gid));
                let title = if let Some(gn) = gname {
                    format!("[{gn}] {raw_title}")
                } else {
                    raw_title
                };
                let addr = t
                    .display_address()
                    .or_else(|| t.committed_address())
                    .unwrap_or("")
                    .to_string();
                if !q.is_empty()
                    && !title.to_ascii_lowercase().contains(&q)
                    && !addr.to_ascii_lowercase().contains(&q)
                    && !gname.is_some_and(|gn| gn.to_ascii_lowercase().contains(&q))
                {
                    return None;
                }
                Some((i, title, addr, i == self.active))
            })
            .collect()
    }

    pub fn tab_search_closed_tabs(&self, limit: usize) -> Vec<(usize, String, String)> {
        let q = self.tab_search_query.trim().to_ascii_lowercase();
        self.closed_tabs
            .recent(limit)
            .into_iter()
            .enumerate()
            .filter_map(|(recent_idx, rec)| {
                if !q.is_empty()
                    && !rec.title.to_ascii_lowercase().contains(&q)
                    && !rec.canonical.to_ascii_lowercase().contains(&q)
                {
                    return None;
                }
                Some((recent_idx, rec.title, rec.canonical))
            })
            .collect()
    }

    pub fn tab_search_select_tab(&mut self, index: usize) -> Result<(), String> {
        self.select_tab(index)?;
        self.close_tab_search();
        Ok(())
    }

    pub fn tab_search_select_first(&mut self) -> Result<(), String> {
        if let Some((idx, _, _, _)) = self.tab_search_open_tabs().into_iter().next() {
            return self.tab_search_select_tab(idx);
        }
        if let Some((recent_idx, _, _)) = self.tab_search_closed_tabs(8).into_iter().next() {
            return self.tab_search_reopen_closed(recent_idx).map(|_| ());
        }
        self.close_tab_search();
        Ok(())
    }

    pub fn tab_search_reopen_closed(&mut self, recent_index: usize) -> Result<usize, String> {
        let Some(record) = self.closed_tabs.take_recent(recent_index) else {
            return Err("closed tab index out of range".to_string());
        };
        self.close_tab_search();
        let tab_id = self.new_tab();
        let res = self.navigate_with_mode_and_webview(
            &record.canonical,
            NavMode::New,
            None,
            if record.is_webview { Some(true) } else { None },
        );
        if let Err(err) = res {
            self.errors.push(format!("reopen closed tab: {err}"));
            return Err(err);
        }
        Ok(tab_id)
    }

    pub fn palette_open(&self) -> bool {
        self.palette_open
    }

    pub fn palette_query(&self) -> &str {
        &self.palette_query
    }

    pub fn palette_results(&self) -> &[crate::workspace_ux::PaletteEntry] {
        &self.palette_results
    }

    pub fn open_command_palette(&mut self) {
        self.palette_open = true;
        self.refresh_palette_results();
    }

    pub fn close_command_palette(&mut self) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_results.clear();
    }

    pub fn update_palette_query(&mut self, query: String) {
        self.palette_query = query;
        self.refresh_palette_results();
    }

    fn refresh_palette_results(&mut self) {
        let tab_rows: Vec<crate::workspace_ux::PaletteSourceRow> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| crate::workspace_ux::PaletteSourceRow {
                title: t.title().to_string(),
                subtitle: t.committed_address().unwrap_or("").to_string(),
                action_id: format!("tab:{i}"),
            })
            .collect();
        let bookmark_rows: Vec<crate::workspace_ux::PaletteSourceRow> = self
            .bookmarks
            .iter()
            .enumerate()
            .map(|(i, b)| crate::workspace_ux::PaletteSourceRow {
                title: b.title.clone(),
                subtitle: b.address.clone(),
                action_id: format!("bookmark:{i}"),
            })
            .collect();
        let knowledge_rows: Vec<crate::workspace_ux::PaletteSourceRow> = self
            .page_memory
            .search_hybrid(
                &self.palette_query,
                None,
                3,
                false,
                crate::hybrid_memory::HybridSearchMode::Hybrid,
            )
            .into_iter()
            .map(|h| crate::workspace_ux::PaletteSourceRow {
                title: h.title,
                subtitle: h.url,
                action_id: format!("open:{}", h.doc_id),
            })
            .collect();
        self.palette_results = crate::workspace_ux::build_command_palette(
            &self.palette_query,
            &tab_rows,
            self.workspaces.list(),
            &bookmark_rows,
            &[],
            &knowledge_rows,
            12,
        );
    }

    pub fn execute_palette_item(&mut self, index: usize) -> Result<(), String> {
        let Some(entry) = self.palette_results.get(index).cloned() else {
            return Err("palette item index out of range".into());
        };
        self.close_command_palette();
        let aid = entry.action_id.as_str();
        if let Some(tab_i) = aid.strip_prefix("tab:").and_then(|s| s.parse::<usize>().ok()) {
            return self.select_tab(tab_i);
        }
        if let Some(bm_i) = aid.strip_prefix("bookmark:").and_then(|s| s.parse::<usize>().ok()) {
            return self.open_favorite(bm_i);
        }
        if let Some(ws_id) = aid.strip_prefix("workspace:") {
            return self.switch_workspace(ws_id).map(|_| ());
        }
        if let Some(entry_url) = aid.starts_with("open:").then_some(entry.subtitle.as_str()) {
            return self.navigate(entry_url);
        }
        match aid {
            "cmd:new_tab" => {
                self.new_tab();
                Ok(())
            }
            "cmd:new_window" => self.spawn_new_window(false, None).map(|_| ()),
            "cmd:new_inprivate_window" => self.spawn_new_window(true, None).map(|_| ()),
            "cmd:toggle_fullscreen" => {
                let _ = self.toggle_fullscreen();
                Ok(())
            }
            "cmd:duplicate_tab" => self.duplicate_active_tab().map(|_| ()),
            "cmd:toggle_split" => self.toggle_split_view().map(|_| ()),
            "cmd:swap_split" => {
                self.swap_split_panes();
                Ok(())
            }
            "cmd:hibernate_idle" => {
                let _ = self.hibernate_idle_tabs(self.hibernation.idle_threshold_secs, 64_000);
                Ok(())
            }
            "cmd:toggle_shield" => {
                let _ = self.toggle_privacy_shield();
                Ok(())
            }
            "cmd:toggle_copilot" => {
                let _ = self.toggle_copilot_sidebar();
                Ok(())
            }
            "cmd:bilingual_translate" => {
                let _ = self.toggle_bilingual_translate();
                Ok(())
            }
            "cmd:open_vault" => {
                self.open_vault_panel();
                Ok(())
            }
            "cmd:clip_page" => self.clip_active_page(Vec::new()).map(|_| ()),
            "cmd:clipper_panel" => {
                self.clipper_panel_open = true;
                Ok(())
            }
            "cmd:lens_extract" => {
                let _ = self.lens_extract_active_context();
                Ok(())
            }
            "cmd:open_task_manager" => {
                self.open_task_manager();
                Ok(())
            }
            "cmd:capture_full_page" => self.capture_full_page_default().map(|_| ()),
            "cmd:open_devtools" => {
                let _ = self.open_devtools_entry();
                Ok(())
            }
            "cmd:open_settings" => {
                self.open_settings();
                Ok(())
            }
            "cmd:reader_mode" => self.enter_reader_mode(),
            "cmd:export_page" => self.export_active_page_default().map(|_| ()),
            "cmd:open_proxy" => {
                self.open_proxy_panel();
                Ok(())
            }
            "cmd:open_extensions" => {
                self.open_extensions_panel();
                Ok(())
            }
            "cmd:reopen_closed" => self.reopen_closed_tab().map(|_| ()),
            _ => Ok(()),
        }
    }

    fn sync_proxy_to_host_and_webview(&mut self) {
        self.ape_host
            .set_host_context("__browser_proxy", self.proxy_manager.status_json());
        self.ape_host
            .set_host_context("__zero_omega", self.zero_omega.summary_json());
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::ApplyProxyArgs {
                    proxy_args: self.proxy_manager.webview2_proxy_args(),
                });
        }
    }

    // ── PLAN-051: Official ZeroOmega APE Plugin Integration ──

    pub fn zero_omega(&self) -> &crate::zero_omega::OmegaStore {
        &self.zero_omega
    }

    pub fn zero_omega_mut(&mut self) -> &mut crate::zero_omega::OmegaStore {
        &mut self.zero_omega
    }

    pub fn zero_omega_plugin_installed(&self) -> bool {
        self.ape_host.has_capability(
            crate::zero_omega::ZERO_OMEGA_PLUGIN_ID,
            crate::ape_host::CAP_BROWSER_PROXY,
        )
    }

    /// Compiles, packs, installs, and authorizes the built-in ZeroOmega APE plugin
    /// (`plugins/zero-omega/`, `ape.plugin/v2`, permission `browser.proxy`).
    pub fn install_builtin_zero_omega_plugin(&mut self) -> Result<String, String> {
        let plugin_id = crate::zero_omega::ZERO_OMEGA_PLUGIN_ID;
        if self.zero_omega_plugin_installed() {
            self.ape_host
                .set_host_context("__zero_omega", self.zero_omega.summary_json());
            return Ok(plugin_id.to_string());
        }
        let cfg_root = self
            .settings_store
            .path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let stage_dir = cfg_root.join("ape").join("zero-omega-build");
        let payload_dir = stage_dir.join("payload");
        let bundles_dir = cfg_root.join("ape").join("bundles");
        std::fs::create_dir_all(&payload_dir)
            .map_err(|e| format!("create zero-omega payload dir: {e}"))?;
        std::fs::create_dir_all(&bundles_dir)
            .map_err(|e| format!("create zero-omega bundles dir: {e}"))?;

        let pac_src = include_str!("../plugins/zero-omega/pac.at");
        let code_src = include_str!("../plugins/zero-omega/src/zero_omega.at");
        let abc = auto_ape::av::compile_text_str_abc(code_src.as_bytes())
            .map_err(|e| format!("compile zero_omega.at: {e}"))?;
        let pac_path = stage_dir.join("pac.at");
        std::fs::write(&pac_path, pac_src).map_err(|e| format!("write zero-omega pac.at: {e}"))?;
        std::fs::write(payload_dir.join("zero_omega.abc"), &abc)
            .map_err(|e| format!("write zero_omega.abc: {e}"))?;

        let pkg_path = bundles_dir.join(format!("{plugin_id}.apepkg"));
        auto_ape::store::pack_apepkg(&pac_path, &payload_dir, &pkg_path)
            .map_err(|e| format!("pack zero-omega.apepkg: {e}"))?;

        if self.ape_host.authorize(plugin_id).is_err() {
            self.ape_host
                .install_package(&pkg_path)
                .map_err(|e| format!("install zero-omega.apepkg: {e}"))?;
        }
        self.ape_host
            .set_host_context("__zero_omega", self.zero_omega.summary_json());
        Ok(plugin_id.to_string())
    }

    pub fn zero_omega_activate_profile(&mut self, profile_name: &str) -> Result<u64, String> {
        let cfg = self.zero_omega.compile_profile_to_proxy_config(profile_name)?;
        if profile_name != "direct" && !self.proxy_manager.is_enabled() {
            let _ = self.proxy_manager.set_enabled(true);
        }
        let rev = if self.zero_omega_plugin_installed() {
            self.proxy_manager
                .apply_from_plugin(crate::zero_omega::ZERO_OMEGA_PLUGIN_ID, cfg)?
        } else {
            self.proxy_manager.apply_builtin(cfg)?
        };
        self.zero_omega.set_active_profile(profile_name)?;
        self.sync_proxy_to_host_and_webview();
        self.proxy_panel_error.clear();
        self.proxy_panel_status = self.proxy_manager.status_json().to_string();
        self.omega_feedback = format!("已切换情景模式: {profile_name}");
        Ok(rev)
    }

    // ── PLAN-063: ZeroOmega Web URL Tracking, Quick Popup, Rules, GFWList & .bak ──

    fn is_http_web_url(url: &str) -> bool {
        url.starts_with("http://") || url.starts_with("https://")
    }

    fn record_last_web_url(&mut self, url: &str) {
        if Self::is_http_web_url(url) {
            self.last_web_url = Some(url.to_string());
        }
    }

    pub fn tab_web_url(tab: &ShellTab) -> Option<String> {
        if let Some(p) = tab.pending.as_ref() {
            if Self::is_http_web_url(&p.target.canonical) {
                return Some(p.target.canonical.clone());
            }
        }
        if let Some(f) = tab.failure.as_ref() {
            if Self::is_http_web_url(&f.address) {
                return Some(f.address.clone());
            }
        }
        if let Some(u) = tab.webview_url.as_deref() {
            if Self::is_http_web_url(u) {
                return Some(u.to_string());
            }
        }
        if let Some(c) = tab.committed.as_ref() {
            if Self::is_http_web_url(&c.target.canonical) {
                return Some(c.target.canonical.clone());
            }
        }
        None
    }

    pub fn active_or_last_web_url(&self) -> Option<String> {
        Self::tab_web_url(self.active_tab())
            .or_else(|| self.last_web_url.clone())
            .or_else(|| self.tabs.iter().rev().find_map(Self::tab_web_url))
    }

    pub fn active_tab_failed_web_host(&self) -> Option<String> {
        let f = self.active_tab().failure.as_ref()?;
        if !Self::is_http_web_url(&f.address) {
            return None;
        }
        let host = crate::zero_omega::extract_url_host(&f.address);
        let pat = crate::zero_omega::suggest_domain_pattern(&host);
        (!pat.is_empty()).then_some(pat)
    }

    pub fn omega_current_host_and_route(&self) -> (String, String) {
        let Some(url) = self.active_or_last_web_url() else {
            return (String::new(), String::new());
        };
        let host = crate::zero_omega::extract_url_host(&url);
        let pat = crate::zero_omega::suggest_domain_pattern(&host);
        if pat.is_empty() {
            return (String::new(), String::new());
        }
        let route = match self
            .zero_omega
            .resolve_url(self.zero_omega.active_profile(), &url)
        {
            Ok(m) => format!("{} ({})", m.resolved_profile, m.proxy_directive),
            Err(e) => format!("错误: {e}"),
        };
        (pat, route)
    }

    pub fn omega_popup_open(&self) -> bool {
        self.omega_popup_open
    }

    pub fn toggle_omega_popup(&mut self) -> bool {
        self.omega_popup_open = !self.omega_popup_open;
        if self.omega_popup_open {
            self.vault_panel_open = false;
            self.clipper_panel_open = false;
        }
        self.omega_popup_open
    }

    pub fn close_omega_popup(&mut self) {
        self.omega_popup_open = false;
        self.omega_popup_failed_view = false;
    }

    pub fn omega_popup_failed_view(&self) -> bool {
        self.omega_popup_failed_view
    }

    pub fn open_omega_failed_view(&mut self) {
        self.vault_panel_open = false;
        self.clipper_panel_open = false;
        self.omega_popup_open = true;
        self.omega_popup_failed_view = true;
    }

    pub fn close_omega_failed_view(&mut self) {
        self.omega_popup_failed_view = false;
    }

    pub fn active_tab_failed_resources(&self) -> Vec<FailedResourceDomain> {
        let mut items: Vec<FailedResourceDomain> = self
            .active_tab()
            .failed_resources
            .values()
            .cloned()
            .collect();
        items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.pattern.cmp(&b.pattern)));
        items
    }

    pub fn active_tab_failed_resource_total(&self) -> usize {
        self.active_tab()
            .failed_resources
            .values()
            .map(|i| i.count)
            .sum()
    }

    pub fn active_tab_failed_domain_count(&self) -> usize {
        self.active_tab().failed_resources.len()
    }

    pub fn toggle_failed_resource_selected(&mut self, pattern: &str) {
        if let Some(entry) = self.tabs[self.active].failed_resources.get_mut(pattern) {
            entry.selected = !entry.selected;
        }
    }

    pub fn clear_active_tab_failed_resources(&mut self) {
        self.tabs[self.active].failed_resources.clear();
        self.omega_popup_failed_view = false;
    }

    fn record_tab_failed_resource(
        &mut self,
        tab_id: usize,
        generation: u64,
        host: &str,
        error_text: &str,
    ) {
        let clean_host = host.trim().to_ascii_lowercase();
        if clean_host.is_empty()
            || matches!(
                clean_host.as_str(),
                "localhost" | "127.0.0.1" | "::1" | "[::1]"
            )
        {
            return;
        }
        let pattern = crate::zero_omega::suggest_registrable_pattern(&clean_host);
        if pattern.is_empty() {
            return;
        }
        let default_selected = self
            .zero_omega
            .resolve_url(
                self.zero_omega.active_profile(),
                &format!("https://{clean_host}/"),
            )
            .map(|m| m.proxy_directive == "DIRECT" || m.proxy_directive == "SYSTEM")
            .unwrap_or(true);
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };
        if tab.nav_generation != generation {
            return;
        }
        if let Some(entry) = tab.failed_resources.get_mut(&pattern) {
            entry.count = entry.count.saturating_add(1);
            if !error_text.trim().is_empty() {
                entry.last_error = error_text.trim().to_string();
            }
        } else if tab.failed_resources.len() < 64 {
            tab.failed_resources.insert(
                pattern.clone(),
                FailedResourceDomain {
                    pattern,
                    sample_host: clean_host,
                    count: 1,
                    last_error: error_text.trim().to_string(),
                    selected: default_selected,
                },
            );
        }
    }

    pub fn zero_omega_add_selected_failed_resources(
        &mut self,
        target_profile: &str,
    ) -> Result<usize, String> {
        let selected: Vec<String> = self
            .active_tab()
            .failed_resources
            .values()
            .filter(|i| i.selected)
            .map(|i| i.pattern.clone())
            .collect();
        if selected.is_empty() {
            let msg = "请先勾选至少一个失败域名".to_string();
            self.omega_feedback = msg.clone();
            return Err(msg);
        }
        for pat in &selected {
            self.zero_omega.add_switch_rule(
                "auto_switch",
                crate::zero_omega::OmegaCondition::HostWildcardCondition {
                    pattern: pat.clone(),
                },
                target_profile,
            )?;
        }
        let added = selected.len();
        let _ = self.zero_omega_activate_profile("auto_switch")?;
        self.tabs[self.active].failed_resources.clear();
        self.omega_popup_failed_view = false;
        self.omega_popup_open = false;
        if self.active_tab().failure.is_some() {
            let _ = self.retry_failed();
        } else if Self::tab_web_url(self.active_tab()).is_some() {
            let _ = self.refresh();
        }
        self.omega_feedback =
            format!("已将 {added} 个失败域名加入 AutoSwitch → {target_profile} 并刷新");
        Ok(added)
    }

    pub fn omega_feedback(&self) -> &str {
        &self.omega_feedback
    }

    pub fn omega_test_result(&self) -> &str {
        &self.omega_test_result
    }

    fn reapply_zero_omega_if_active(&mut self) {
        if !self.proxy_manager.is_enabled() {
            return;
        }
        let active = self.zero_omega.active_profile().to_string();
        if crate::zero_omega::controls_policy(&self.proxy_manager) {
            let _ = self.zero_omega_activate_profile(&active);
        }
    }

    pub fn zero_omega_quick_add_active_host(
        &mut self,
        target_profile: &str,
    ) -> Result<String, String> {
        let url = self
            .active_or_last_web_url()
            .ok_or_else(|| "当前没有可用的 HTTP/HTTPS 网页域名".to_string())?;
        let host = crate::zero_omega::extract_url_host(&url);
        if host.is_empty() {
            return Err("无法解析当前页签域名".into());
        }
        let pat = self
            .zero_omega
            .quick_add_host_rule("auto_switch", &host, target_profile)?;
        let _ = self.zero_omega_activate_profile("auto_switch")?;
        self.omega_feedback = format!("已将 {pat} 加入 AutoSwitch → {target_profile}");
        Ok(pat)
    }

    pub fn zero_omega_quick_add_and_retry(
        &mut self,
        target_profile: &str,
    ) -> Result<String, String> {
        let pat = self.zero_omega_quick_add_active_host(target_profile)?;
        self.omega_popup_open = false;
        if self.active_tab().failure.is_some() {
            let _ = self.retry_failed();
        } else if Self::tab_web_url(self.active_tab()).is_some() {
            let _ = self.refresh();
        }
        Ok(pat)
    }

    pub fn zero_omega_add_switch_rule(
        &mut self,
        cond_type: &str,
        raw_pattern: &str,
        target_profile: &str,
    ) -> Result<usize, String> {
        let cond = crate::zero_omega::build_condition(cond_type, raw_pattern)?;
        let desc = cond.describe();
        let count = self
            .zero_omega
            .add_switch_rule("auto_switch", cond, target_profile)?;
        self.reapply_zero_omega_if_active();
        self.omega_feedback = format!("已添加规则 {desc} → {target_profile}（共 {count} 条）");
        Ok(count)
    }

    pub fn zero_omega_remove_switch_rule(&mut self, index: usize) -> Result<bool, String> {
        let removed = self.zero_omega.remove_switch_rule("auto_switch", index)?;
        if removed {
            self.reapply_zero_omega_if_active();
            self.omega_feedback = format!(
                "已删除规则 #{}（剩余 {} 条）",
                index + 1,
                self.zero_omega.switch_rules("auto_switch").len()
            );
        }
        Ok(removed)
    }

    pub fn zero_omega_toggle_switch_rule_target(
        &mut self,
        index: usize,
    ) -> Result<String, String> {
        let rules = self.zero_omega.switch_rules("auto_switch");
        let Some(rule) = rules.get(index) else {
            return Err(format!("规则索引 {index} 超出范围"));
        };
        let next = if rule.profile_name == "proxy" {
            "direct"
        } else {
            "proxy"
        };
        self.zero_omega
            .update_switch_rule_target("auto_switch", index, next)?;
        self.reapply_zero_omega_if_active();
        self.omega_feedback = format!(
            "已将 {} 切换为 → {next}",
            rule.condition.condition_pattern()
        );
        Ok(next.to_string())
    }

    pub fn zero_omega_set_switch_default(&mut self, default_profile: &str) -> Result<(), String> {
        self.zero_omega
            .set_switch_default_profile("auto_switch", default_profile)?;
        self.reapply_zero_omega_if_active();
        self.omega_feedback = format!("AutoSwitch 默认回退已设为: {default_profile}");
        Ok(())
    }

    pub fn zero_omega_test_url(&mut self, raw_url: &str) -> Result<String, String> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            let msg = "请输入要测试的域名或 URL".to_string();
            self.omega_test_result = msg.clone();
            return Err(msg);
        }
        let url = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let active = self.zero_omega.active_profile().to_string();
        match self.zero_omega.resolve_url(&active, &url) {
            Ok(m) => {
                let detail = match (m.matched_rule_index, m.matched_condition.as_deref()) {
                    (Some(i), Some(c)) => format!("命中 #{}: {c}", i + 1),
                    _ => "默认回退".to_string(),
                };
                let formatted = format!(
                    "{} → {} ({}) · {}",
                    m.host, m.resolved_profile, m.proxy_directive, detail
                );
                self.omega_test_result = formatted.clone();
                Ok(formatted)
            }
            Err(e) => {
                self.omega_test_result = format!("测试失败: {e}");
                Err(e)
            }
        }
    }

    pub fn zero_omega_import_rule_list(
        &mut self,
        input_or_path: &str,
        source_url: Option<String>,
        target_profile: &str,
    ) -> Result<(usize, usize), String> {
        const MAX_RULELIST_BYTES: usize = 4 * 1024 * 1024;
        let trimmed = input_or_path.trim();
        if trimmed.is_empty() {
            let msg = "请输入规则集文件路径或粘贴 AutoProxy / Base64 内容".to_string();
            self.omega_feedback = msg.clone();
            return Err(msg);
        }
        let content = if !trimmed.contains('\n') && Path::new(trimmed).is_file() {
            let meta = std::fs::metadata(trimmed)
                .map_err(|e| format!("读取规则集文件信息失败: {e}"))?;
            if meta.len() as usize > MAX_RULELIST_BYTES {
                return Err("规则集文件超过 4 MiB 上限".into());
            }
            std::fs::read_to_string(trimmed).map_err(|e| format!("读取规则集文件失败: {e}"))?
        } else {
            if trimmed.len() > MAX_RULELIST_BYTES {
                return Err("规则集内容超过 4 MiB 上限".into());
            }
            trimmed.to_string()
        };
        let (total, whitelist) = self.zero_omega.upsert_rule_list_profile(
            "gfwlist",
            source_url.unwrap_or_default(),
            content,
            target_profile,
            "direct",
        )?;
        self.reapply_zero_omega_if_active();
        self.omega_feedback = format!("已导入规则集 gfwlist：{total} 条（含白名单 {whitelist} 条）");
        Ok((total, whitelist))
    }

    pub fn zero_omega_fetch_rule_list_url(
        &mut self,
        url: &str,
        target_profile: &str,
    ) -> Result<(usize, usize), String> {
        const MAX_RULELIST_BYTES: usize = 4 * 1024 * 1024;
        let trimmed = url.trim();
        if !Self::is_http_web_url(trimmed) {
            let msg = "规则集订阅 URL 必须以 http:// 或 https:// 开头".to_string();
            self.omega_feedback = msg.clone();
            return Err(msg);
        }
        let mut builder = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(5));
        if let Some(p) = self.proxy_manager.reqwest_proxy_url() {
            if p.starts_with("http://") || p.starts_with("https://") {
                if let Ok(proxy) = reqwest::Proxy::all(&p) {
                    builder = builder.proxy(proxy);
                }
            }
        }
        let client = builder
            .build()
            .map_err(|e| format!("构建 HTTP 客户端失败: {e}"))?;
        let resp = client.get(trimmed).send().map_err(|e| {
            let msg = format!(
                "拉取规则集失败 ({e})；若当前仅启用 SOCKS5 代理，请先下载到本地文件或直接粘贴内容导入"
            );
            self.omega_feedback = msg.clone();
            msg
        })?;
        if !resp.status().is_success() {
            let msg = format!(
                "拉取规则集返回 HTTP {}；请检查订阅地址或改用本地文件导入",
                resp.status()
            );
            self.omega_feedback = msg.clone();
            return Err(msg);
        }
        let body = resp
            .bytes()
            .map_err(|e| format!("读取规则集响应失败: {e}"))?;
        if body.len() > MAX_RULELIST_BYTES {
            return Err("远程规则集超过 4 MiB 上限".into());
        }
        let text =
            String::from_utf8(body.to_vec()).map_err(|e| format!("规则集不是有效 UTF-8: {e}"))?;
        self.zero_omega_import_rule_list(&text, Some(trimmed.to_string()), target_profile)
    }

    pub fn zero_omega_clear_rule_list(&mut self) -> Result<bool, String> {
        if self.zero_omega.switch_default_profile("auto_switch") == "gfwlist" {
            let _ = self
                .zero_omega
                .set_switch_default_profile("auto_switch", "direct");
        }
        if self.zero_omega.active_profile() == "gfwlist" {
            let _ = self.zero_omega.set_active_profile("auto_switch");
        }
        let removed = self.zero_omega.delete_profile("gfwlist")?;
        self.reapply_zero_omega_if_active();
        self.omega_feedback = if removed {
            "已清空规则集 gfwlist（AutoSwitch 回退已重置为 direct）".into()
        } else {
            "当前未导入规则集 gfwlist".into()
        };
        Ok(removed)
    }

    pub fn zero_omega_export_bak(&mut self, custom_path: Option<&str>) -> Result<PathBuf, String> {
        let path = match custom_path.map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => self.store.root().join("exports").join("OmegaOptions.bak"),
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建导出目录失败: {e}"))?;
        }
        let bak = self.zero_omega.export_zero_omega_bak()?;
        auto_host_runtime::state_file::atomic_write(&path, bak.as_bytes())
            .map_err(|e| format!("写入 .bak 文件失败: {e}"))?;
        self.omega_feedback = format!("已导出 .bak 至 {}", path.display());
        Ok(path)
    }

    pub fn zero_omega_import_bak(&mut self, input_or_path: &str) -> Result<usize, String> {
        let trimmed = input_or_path.trim();
        let raw = if trimmed.starts_with('{') {
            trimmed.to_string()
        } else {
            let path = if trimmed.is_empty() {
                self.store.root().join("exports").join("OmegaOptions.bak")
            } else {
                PathBuf::from(trimmed)
            };
            std::fs::read_to_string(&path)
                .map_err(|e| format!("读取 .bak 文件失败 ({}): {e}", path.display()))?
        };
        let count = self.zero_omega.import_zero_omega_bak(&raw)?;
        let active = self.zero_omega.active_profile().to_string();
        let _ = self.zero_omega_activate_profile(&active);
        self.omega_feedback = format!("已导入 {count} 个情景模式并立即生效（当前: {active}）");
        Ok(count)
    }

    /// PLAN-022：应用内建代理策略（Direct / System / Fixed / AutoSwitch）。
    pub fn set_builtin_proxy(
        &mut self,
        config: crate::proxy_manager::ProxyConfig,
    ) -> Result<u64, String> {
        let rev = self.proxy_manager.apply_builtin(config)?;
        self.sync_proxy_to_host_and_webview();
        Ok(rev)
    }

    /// PLAN-022：撤权 APE 插件，若当前代理策略由其持有则自动回退内建策略。
    pub fn revoke_ape_plugin(&mut self, plugin_id: &str) -> Result<(), String> {
        self.ape_host
            .revoke(plugin_id)
            .map_err(|e| e.to_string())?;
        self.revert_plugin_proxy(plugin_id)
    }

    /// PLAN-022：卸载 APE 插件，若当前代理策略由其持有则自动回退内建策略。
    pub fn uninstall_ape_plugin(&mut self, plugin_id: &str) -> Result<(), String> {
        self.ape_host
            .uninstall(plugin_id)
            .map_err(|e| e.to_string())?;
        self.revert_plugin_proxy(plugin_id)
    }

    fn revert_plugin_proxy(&mut self, plugin_id: &str) -> Result<(), String> {
        if self.proxy_manager.revert_if_owned_by(plugin_id) {
            self.sync_proxy_to_host_and_webview();
            if plugin_id == crate::zero_omega::ZERO_OMEGA_PLUGIN_ID {
                // Revocation must not leave a plugin-selected proxy active for downloads.
                let fallback = match self.proxy_manager.active_policy() {
                    crate::proxy_manager::ProxyConfig::Direct => "direct",
                    _ => "system",
                };
                self.zero_omega.set_active_profile(fallback)?;
            }
        }
        Ok(())
    }

    fn process_ape_host_action(&mut self, plugin_id: &str, host_action: &serde_json::Value) {
        let Some(kind) = host_action.get("type").and_then(|v| v.as_str()) else {
            return;
        };
        if kind == "browser.proxy.apply" {
            if !self
                .ape_host
                .has_capability(plugin_id, crate::ape_host::CAP_BROWSER_PROXY)
            {
                self.proxy_manager
                    .record_refusal(plugin_id, "missing capability browser.proxy");
                return;
            }
            let Some(cfg_val) = host_action.get("config") else {
                self.proxy_manager
                    .record_refusal(plugin_id, "missing config in browser.proxy.apply");
                return;
            };
            match serde_json::from_value::<crate::proxy_manager::ProxyConfig>(cfg_val.clone()) {
                Ok(cfg) => {
                    if self.proxy_manager.apply_from_plugin(plugin_id, cfg).is_ok() {
                        self.sync_proxy_to_host_and_webview();
                    }
                }
                Err(err) => {
                    self.proxy_manager.record_refusal(
                        plugin_id,
                        format!("invalid ProxyConfig payload: {err}"),
                    );
                }
            }
        } else if kind == "browser.proxy.omega" {
            if !self
                .ape_host
                .has_capability(plugin_id, crate::ape_host::CAP_BROWSER_PROXY)
            {
                self.proxy_manager
                    .record_refusal(plugin_id, "missing capability browser.proxy");
                return;
            }
            let action = host_action
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match action {
                "activate" => {
                    let profile = host_action
                        .get("profile")
                        .and_then(|v| v.as_str())
                        .unwrap_or("system");
                    match self.zero_omega.compile_profile_to_proxy_config(profile) {
                        Ok(cfg) => {
                            if self.proxy_manager.apply_from_plugin(plugin_id, cfg).is_ok() {
                                let _ = self.zero_omega.set_active_profile(profile);
                                self.sync_proxy_to_host_and_webview();
                            }
                        }
                        Err(err) => {
                            self.proxy_manager
                                .record_refusal(plugin_id, format!("omega activate failed: {err}"));
                        }
                    }
                }
                "quick_add_current_host" => {
                    let target = host_action
                        .get("target")
                        .and_then(|v| v.as_str())
                        .unwrap_or("proxy");
                    let _ = self.zero_omega_quick_add_active_host(target);
                }
                other => {
                    self.proxy_manager
                        .record_refusal(plugin_id, format!("unknown omega action `{other}`"));
                }
            }
        } else if kind == "adp.request" {
            let method = host_action
                .get("request")
                .and_then(|r| r.get("method"))
                .and_then(|m| m.as_str())
                .unwrap_or("<missing>")
                .to_string();
            if !self
                .ape_host
                .has_capability(plugin_id, crate::ape_host::CAP_BROWSER_DEVTOOLS)
            {
                self.record_adp_audit(
                    plugin_id,
                    &method,
                    false,
                    "missing capability browser.devtools",
                );
                return;
            }
            let Some(req_val) = host_action.get("request") else {
                self.record_adp_audit(plugin_id, &method, false, "missing request in adp.request");
                return;
            };
            match serde_json::from_value::<crate::adp::AdpRequest>(req_val.clone()) {
                Ok(req) => {
                    let resp = crate::adp::execute_adp_request(self, &req);
                    let accepted = resp.ok;
                    let reason = if accepted {
                        "ok".to_string()
                    } else {
                        resp.err.clone()
                    };
                    if let Ok(val) = serde_json::to_value(&resp) {
                        self.adp_last_response = val.clone();
                        self.ape_host.set_host_context("__adp_last", val);
                    }
                    self.record_adp_audit(plugin_id, &req.method, accepted, reason);
                }
                Err(err) => {
                    self.record_adp_audit(
                        plugin_id,
                        &method,
                        false,
                        format!("invalid AdpRequest payload: {err}"),
                    );
                }
            }
        }
    }

    fn record_adp_audit(
        &mut self,
        actor: &str,
        method: &str,
        accepted: bool,
        reason: impl Into<String>,
    ) {
        self.adp_next_seq = self.adp_next_seq.saturating_add(1);
        self.adp_audit.push(crate::adp::AdpAuditEntry {
            seq: self.adp_next_seq,
            actor: actor.to_string(),
            method: method.to_string(),
            accepted,
            reason: reason.into(),
        });
    }

    pub fn adp_audit(&self) -> &[crate::adp::AdpAuditEntry] {
        &self.adp_audit
    }

    pub fn adp_last_response(&self) -> &serde_json::Value {
        &self.adp_last_response
    }

    pub fn adp_execute_builtin(&mut self, req: crate::adp::AdpRequest) -> crate::adp::AdpResponse {
        let resp = crate::adp::execute_adp_request(self, &req);
        if let Ok(val) = serde_json::to_value(&resp) {
            self.adp_last_response = val.clone();
            self.ape_host.set_host_context("__adp_last", val);
        }
        let reason = if resp.ok { "ok".to_string() } else { resp.err.clone() };
        self.record_adp_audit("builtin", &req.method, resp.ok, reason);
        resp
    }

    pub(crate) fn adp_open_webview_devtools(&mut self, tab_id: usize) {
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::OpenDevTools { tab_id });
        }
        #[cfg(not(windows))]
        let _ = tab_id;
    }

    /// PLAN-023：双内核 DevTools 入口：
    /// - 传统 WebView2 网页页签 → 呼出 WebView2 原生 Chromium DevTools（补充跨引擎 Proxy/下载上下文）；
    /// - `app://`/`add://`/内部原生页签 → 收集 ADP 实时快照并可选打开官方 ASE DevTools 原生页签。
    pub fn open_dual_kernel_devtools(
        &mut self,
        devtools_plugin_id: Option<&str>,
    ) -> Result<crate::adp::DualKernelDevToolsOutcome, String> {
        let active_is_wv = matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        if active_is_wv {
            let tab_id = self.active_tab().id;
            let url = self
                .active_tab()
                .webview_url
                .clone()
                .unwrap_or_else(|| self.active_tab().committed_address().unwrap_or("").to_string());
            self.adp_open_webview_devtools(tab_id);
            let proxy_status = self.proxy_manager.status_json();
            let downloads_count = self.downloads_panel().tasks.len();
            self.record_adp_audit("dual_kernel", "adp.webview.open_devtools", true, "webview2");
            return Ok(crate::adp::DualKernelDevToolsOutcome::ChromiumDevTools {
                tab_id,
                url,
                proxy_status,
                downloads_count,
            });
        }

        let elem = self.adp_execute_builtin(crate::adp::AdpRequest {
            method: "adp.elements.snapshot".into(),
            tab_id: None,
            params: serde_json::Value::Null,
        });
        let (tab_index, ape_tab_id) = if let Some(pid) = devtools_plugin_id {
            if !self
                .ape_host
                .has_capability(pid, crate::ape_host::CAP_BROWSER_DEVTOOLS)
            {
                return Err(format!("plugin `{pid}` lacks capability browser.devtools"));
            }
            let init = serde_json::to_value(&elem).unwrap_or(serde_json::Value::Null);
            let (idx, tid) = self.open_ape_tool_tab(pid, "devtools", init)?;
            (Some(idx), Some(tid))
        } else {
            (None, None)
        };
        Ok(crate::adp::DualKernelDevToolsOutcome::NativeAdp {
            tab_index,
            ape_tab_id,
            snapshot: elem,
        })
    }

    /// PLAN-021：打开一个原生 APE 工具页签（同一插件可多次打开，彼此视图与状态独立）。
    pub fn open_ape_tool_tab(
        &mut self,
        plugin_id: &str,
        tab_type: &str,
        initial_state: serde_json::Value,
    ) -> Result<(usize, String), String> {
        let snap = self
            .ape_host
            .open_tool_tab(plugin_id, tab_type, initial_state)
            .map_err(|e| e.to_string())?;
        if let Some(action) = snap.host_action.as_ref() {
            self.process_ape_host_action(plugin_id, action);
        }
        let ape_tab_id = snap.tab_id.clone();
        let canonical = format!("ape://{plugin_id}/{tab_type}#{ape_tab_id}");
        let mut tab = ShellTab::new_gallery(self.next_tab_id);
        self.next_tab_id += 1;
        tab.committed = Some(CommittedPage {
            target: ResolvedTarget {
                identity: format!("{plugin_id}.{tab_type}"),
                display: snap.title.clone(),
                canonical: canonical.clone(),
                kind: ShellAppKind::ApeToolTab {
                    plugin_id: plugin_id.to_string(),
                    tab_type: tab_type.to_string(),
                    ape_tab_id: ape_tab_id.clone(),
                },
                web: None,
                add: None,
            },
            session: None,
            web: None,
        });
        tab.history.push(HistoryEntry {
            address: canonical,
            title: snap.title,
            route: HistoryRoute::App,
        });
        tab.cursor = 0;
        self.tabs.push(tab);
        let idx = self.tabs.len() - 1;
        self.activate_tab_index(idx);
        Ok((idx, ape_tab_id))
    }

    /// PLAN-021：向指定 APE 工具页签异步派发事件，立即返回新 `request_gen`。
    pub fn dispatch_ape_tab_event(
        &mut self,
        ape_tab_id: &str,
        action: &str,
        payload: serde_json::Value,
    ) -> Result<u64, String> {
        self.ape_host
            .dispatch_tab_event(ape_tab_id, action, payload)
            .map_err(|e| e.to_string())
    }

    /// PLAN-021 / PLAN-022：排空后台 APE 工作线程完成的更新、处理受控 `host_action` 并同步页签标题。
    pub fn poll_ape_updates(&mut self) -> usize {
        let updates = self.ape_host.poll_completed_updates();
        let count = updates.len();
        for upd in updates {
            if let Some(action) = upd.host_action.as_ref() {
                self.process_ape_host_action(&upd.plugin_id, action);
            }
            for tab in &mut self.tabs {
                let matches = matches!(
                    tab.committed.as_ref().map(|p| &p.target.kind),
                    Some(ShellAppKind::ApeToolTab { ape_tab_id, .. }) if ape_tab_id == &upd.tab_id
                );
                if matches {
                    if let Some(snap) = self.ape_host.tab_snapshot(&upd.tab_id) {
                        if let Some(page) = tab.committed.as_mut() {
                            page.target.display = snap.title.clone();
                        }
                        if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.title = snap.title;
                        }
                    }
                }
            }
        }
        count
    }

    /// 启动首签：打开默认启动页 `about:start`，但不触发 `mark_user_browsed_and_checkpoint()`，
    /// 避免启动时覆盖尚未处理的会话恢复候选（PLAN-013 / PLAN-058）。
    fn open_initial_start_tab(&mut self) -> usize {
        let mut tab = ShellTab::new_gallery(self.next_tab_id);
        self.next_tab_id += 1;
        tab.committed = Some(CommittedPage {
            target: ResolvedTarget {
                identity: "about.start".to_string(),
                display: "新标签页".to_string(),
                canonical: SHELL_ADDRESS_START.to_string(),
                kind: ShellAppKind::Start,
                web: None,
                add: None,
            },
            session: None,
            web: None,
        });
        tab.history.push(HistoryEntry {
            address: SHELL_ADDRESS_START.to_string(),
            title: "新标签页".to_string(),
            route: HistoryRoute::App,
        });
        tab.cursor = 0;
        let id = tab.id;
        self.tabs.push(tab);
        self.activate_tab_index(self.tabs.len() - 1);
        id
    }

    /// 新建页签（PLAN-058：默认打开 `about:start` 启动页；零 guest / 零 WebView2）。
    pub fn new_tab(&mut self) -> usize {
        let id = self.open_initial_start_tab();
        self.mark_user_browsed_and_checkpoint();
        id
    }

    /// PLAN-058：导航当前页签回到默认启动页 `about:start`（`Alt+Home`）。
    pub fn go_home(&mut self) -> Result<(), String> {
        self.navigate(SHELL_ADDRESS_START)
    }

    /// PLAN-058：Chrome 风格页签序号切换（1..=8 切第 N 个页签，9 切到最后一个页签）。
    pub fn select_tab_slot(&mut self, slot: usize) {
        if self.tabs.is_empty() {
            return;
        }
        let target = if slot >= 9 {
            self.tabs.len() - 1
        } else if slot >= 1 {
            let idx = slot - 1;
            if idx < self.tabs.len() {
                idx
            } else {
                return;
            }
        } else {
            return;
        };
        let _ = self.select_tab(target);
    }

    /// PLAN-058：强制刷新当前页签（`Ctrl+Shift+R` / `Ctrl+F5`）。
    pub fn hard_refresh(&mut self) -> Result<(), String> {
        self.refresh()
    }

    /// 切换活动页签；其 guest 会话经会话层 `select` 恢复显示车道（引擎
    /// 常驻、切回零装载零派发；Clock 恢复只发一条新校时——980/1109 语义）。
    pub fn select_tab(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!(
                "select tab refused: index {index} out of range ({} tabs)",
                self.tabs.len()
            ));
        }
        if index != self.active {
            self.activate_tab_index(index);
            self.mark_user_browsed_and_checkpoint();
        }
        Ok(())
    }

    fn activate_tab_index(&mut self, index: usize) {
        if index != self.active {
            #[cfg(windows)]
            if let Some(tab) = self.tabs.get(self.active) {
                self.webview_commands.push(crate::webview_probe::WebViewCommand::CancelSitePermissions {
                    tab_id: tab.id,
                });
            }
            self.login_prompt_visible = false;
        }
        self.active = index;
        if let Some(gid) = self.tabs[index].group_id.clone() {
            if let Some(group) = self.tab_groups.iter_mut().find(|g| g.id == gid) {
                if group.collapsed {
                    group.collapsed = false;
                }
            }
        }
        self.open_menu = None;
        self.tab_menu_open = false;
        self.hover_hint = None;
        self.address_editing = None;
        if let Some(u) = Self::tab_web_url(&self.tabs[index]) {
            self.record_last_web_url(&u);
        }
        if let Some(saved) = self.tabs[index].deferred_restore.take() {
            let _ = self.sessions.deselect();
            let webview_override = match saved.route {
                HistoryRoute::WebView => Some(true),
                HistoryRoute::AutowebLegacy => Some(false),
                HistoryRoute::App | HistoryRoute::AddDoc => None,
            };
            let _ = self.navigate_with_mode_and_webview(
                &saved.address,
                NavMode::New,
                None,
                webview_override,
            );
            // PLAN-014：会话恢复重开不计入全局浏览历史。
            if let Some(pending) = self.tabs[index].pending.as_mut() {
                pending.visit = false;
            }
            return;
        }
        let session = self.tabs[index].committed.as_ref().and_then(|p| p.session);
        match session {
            Some(session) => {
                if let Err(error) = self.sessions.select(session) {
                    self.errors.push(format!("select tab: {error}"));
                }
            }
            // 无 guest 的页签（Gallery/新页签）：撤出向车道、停时钟资格——
            // 隐藏页签零业务/零呈现；引擎按会话常驻不释放。
            None => {
                if let Err(error) = self.sessions.deselect() {
                    self.errors.push(format!("select tab: {error}"));
                }
            }
        }
        self.sync_active_webview_zoom();
        if self.find_state.open && !self.find_state.query.is_empty() {
            let q = self.find_state.query.clone();
            self.set_find_query(&q);
        }
        if self.devtools_panel_open {
            self.refresh_devtools_snapshot();
        }
        if Self::tab_is_history(&self.tabs[index]) {
            self.reload_history_view();
        }
    }

    /// 关闭页签：释放其 guest 会话（引擎 owner 释放）；活动权交给相邻
    /// 页签，最后一个页签关闭后新建 Gallery 页签。焦点回落到地址栏。
    pub fn close_tab(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!(
                "close tab refused: index {index} out of range ({} tabs)",
                self.tabs.len()
            ));
        }
        // 进行中导航整票失效（票据 drop → 引擎释放；网络旗标置位 →
        // worker 中止并释放连接）。
        let tab = self.tabs.remove(index);
        if let Some(pending) = tab.pending {
            if let Some(cancel) = &pending.web {
                cancel.store(true, Ordering::Relaxed);
            }
            drop(pending.ticket);
            self.nav_log.push(NavEvent {
                tick: self.tick_no,
                tab: tab.id,
                generation: pending.generation,
                action: "close-tab",
                address: pending.target.canonical.clone(),
                outcome: "pending navigation invalidated by tab close".to_string(),
            });
        }
        if let Some(committed) = tab.committed {
            let should_record_closed = !matches!(
                committed.target.kind,
                ShellAppKind::Start
                    | ShellAppKind::Blank
                    | ShellAppKind::History
                    | ShellAppKind::Settings
                    | ShellAppKind::ApeToolTab { .. }
            );
            if should_record_closed {
                self.closed_tabs.push(crate::daily_browsing::ClosedTabRecord {
                    canonical: committed.target.canonical.clone(),
                    title: committed.target.display.clone(),
                    is_webview: matches!(committed.target.kind, ShellAppKind::WebView),
                    closed_at_tick: self.tick_no,
                });
            }
            if let Some(session) = committed.session {
                if let Err(error) = self.sessions.close_session(session) {
                    self.errors.push(format!("close tab: {error}"));
                }
            }
            if let ShellAppKind::ApeToolTab { ape_tab_id, .. } = committed.target.kind {
                self.ape_host.close_tool_tab(&ape_tab_id);
            }
        }
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::CloseTab { tab_id: tab.id });
        }
        if self.tabs.is_empty() {
            self.split_view.on_tab_closed(tab.id);
            self.new_tab();
        } else if self.active >= self.tabs.len() {
            self.split_view.on_tab_closed(tab.id);
            self.activate_tab_index(self.tabs.len() - 1);
        } else if index <= self.active {
            self.split_view.on_tab_closed(tab.id);
            // 活动页签自身或其前者被关 → 相邻页签接管活动权。
            let target = self.active.min(self.tabs.len() - 1);
            self.activate_tab_index(target);
        } else {
            self.split_view.on_tab_closed(tab.id);
        }
        self.request_address_focus();
        self.prune_empty_tab_groups();
        self.mark_user_browsed_and_checkpoint();
        Ok(())
    }

    // ----- 导航核心 -----

    /// 受理导航（地址栏/目录卡片/收藏/菜单共用入口）：归一化解析 →
    /// 代次推进 → 分段装载（guest）成票据；提交在下一 step（新目标可
    /// 呈现时一次提交）。解析/装载失败 → 记入该页签 failure（重试入口），
    /// 已提交页面不动。
    pub fn navigate(&mut self, input: &str) -> Result<(), String> {
        let cleaned = self.privacy_shield.evaluate_navigation(input).url;
        self.navigate_with_mode(&cleaned, NavMode::New)
    }

    /// PLAN-025: Interactive omnibox navigation using the configured search engine
    /// for plain non-URL queries while keeping explicit/malformed schemes strictly refused.
    pub fn navigate_omnibox(&mut self, input: &str) -> Result<(), String> {
        self.omnibox_query.clear();
        self.omnibox_suggestions.clear();
        let webview_enabled = self.webview_probe_enabled();
        let resolved = resolve_address_with_search(
            input,
            &self.apps,
            webview_enabled,
            webview_enabled.then_some(&self.search_engine),
        );
        match resolved {
            Ok(target) => self.navigate_with_mode_and_webview(
                &target.canonical,
                NavMode::New,
                None,
                Some(webview_enabled),
            ),
            Err(refusal) => {
                let message = refusal.0.clone();
                self.tabs[self.active].failure = Some(NavFailure {
                    address: input.trim().to_string(),
                    message: message.clone(),
                    generation: self.tabs[self.active].nav_generation,
                    is_crash: false,
                });
                self.log("navigate-omnibox", input, format!("refused: {message}"));
                Err(message)
            }
        }
    }

    // ----- PLAN-025: 日用浏览（撤销关页/轮换/搜索/联想/缩放/查找/面板） -----

    pub fn closed_tabs_len(&self) -> usize {
        self.closed_tabs.len()
    }

    pub fn reopen_closed_tab(&mut self) -> Result<usize, String> {
        let Some(record) = self.closed_tabs.pop() else {
            return Err("no closed tab to reopen".to_string());
        };
        let tab_id = self.new_tab();
        let res = self.navigate_with_mode_and_webview(
            &record.canonical,
            NavMode::New,
            None,
            if record.is_webview { Some(true) } else { None },
        );
        if let Err(err) = res {
            self.errors.push(format!("reopen closed tab: {err}"));
            return Err(err);
        }
        Ok(tab_id)
    }

    pub fn select_next_tab(&mut self) {
        if self.tabs.len() <= 1 {
            return;
        }
        let next = (self.active + 1) % self.tabs.len();
        let _ = self.select_tab(next);
    }

    pub fn select_prev_tab(&mut self) {
        if self.tabs.len() <= 1 {
            return;
        }
        let prev = if self.active == 0 {
            self.tabs.len() - 1
        } else {
            self.active - 1
        };
        let _ = self.select_tab(prev);
    }

    pub fn search_engine(&self) -> &crate::daily_browsing::SearchEngine {
        &self.search_engine
    }

    pub fn set_search_engine(&mut self, engine: crate::daily_browsing::SearchEngine) {
        self.search_engine = engine.clone();
        self.settings.default_search_engine = engine.key().to_string();
        if let Err(err) = self.search_store.save(&self.search_engine) {
            self.errors.push(format!("search engine save: {err}"));
        }
        if !self.omnibox_query.is_empty() {
            let q = self.omnibox_query.clone();
            self.update_omnibox_query(&q);
        }
    }

    pub fn omnibox_suggestions(&self) -> &[crate::daily_browsing::OmniboxSuggestion] {
        &self.omnibox_suggestions
    }

    pub fn clear_omnibox_suggestions(&mut self) {
        self.omnibox_query.clear();
        self.omnibox_suggestions.clear();
    }

    pub fn update_omnibox_query(&mut self, query: &str) {
        self.omnibox_query = query.to_string();
        if query.trim().is_empty() {
            self.omnibox_suggestions.clear();
            return;
        }
        let tab_rows: Vec<(String, String)> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let addr = t.committed_address()?.to_string();
                if addr.eq_ignore_ascii_case(SHELL_ADDRESS_BLANK) {
                    return None;
                }
                Some((t.title().to_string(), addr))
            })
            .collect();
        let tabs: Vec<crate::daily_browsing::SuggestionSourceItem<'_>> = tab_rows
            .iter()
            .map(|(title, target)| crate::daily_browsing::SuggestionSourceItem {
                title,
                target,
                subtitle: "已打开页签",
            })
            .collect();
        let cat_rows: Vec<(String, String, String)> = self
            .catalog
            .iter()
            .map(|c| (c.title.clone(), c.canonical(), c.identity.clone()))
            .collect();
        let catalog: Vec<crate::daily_browsing::SuggestionSourceItem<'_>> = cat_rows
            .iter()
            .map(|(title, target, subtitle)| crate::daily_browsing::SuggestionSourceItem {
                title,
                target,
                subtitle,
            })
            .collect();
        let bookmarks: Vec<crate::daily_browsing::SuggestionSourceItem<'_>> = self
            .bookmarks
            .iter()
            .map(|b| crate::daily_browsing::SuggestionSourceItem {
                title: &b.title,
                target: &b.address,
                subtitle: "收藏",
            })
            .collect();
        let history: Vec<crate::daily_browsing::SuggestionSourceItem<'_>> = self
            .history
            .entries
            .iter()
            .rev()
            .map(|h| crate::daily_browsing::SuggestionSourceItem {
                title: &h.title,
                target: &h.address,
                subtitle: &h.display,
            })
            .collect();
        self.omnibox_suggestions = crate::daily_browsing::build_omnibox_suggestions(
            query,
            &tabs,
            &catalog,
            &bookmarks,
            &history,
            self.webview_probe_enabled(),
            &self.search_engine,
            crate::daily_browsing::DEFAULT_OMNIBOX_SUGGESTIONS,
        );
    }

    pub fn pick_omnibox_suggestion(&mut self, index: usize) -> Result<(), String> {
        let Some(item) = self.omnibox_suggestions.get(index).cloned() else {
            return Err(format!("omnibox suggestion {index} out of range"));
        };
        self.omnibox_query.clear();
        self.omnibox_suggestions.clear();
        self.navigate(&item.target)
    }

    fn active_zoom_origin(&self) -> String {
        let addr = self
            .active_tab()
            .committed_address()
            .unwrap_or("app://auto.gallery/");
        crate::daily_browsing::origin_key_for_address(addr)
    }

    pub fn current_zoom_percent(&self) -> i32 {
        let origin = self.active_zoom_origin();
        self.zoom.percent_for(&origin)
    }

    pub fn sync_active_webview_zoom(&mut self) {
        #[cfg(windows)]
        if self.webview_probe_enabled()
            && matches!(
                self.active_tab().committed.as_ref().map(|p| &p.target.kind),
                Some(ShellAppKind::WebView)
            )
        {
            let tab_id = self.active_tab().id;
            let origin = self.active_zoom_origin();
            let factor = self.zoom.factor_for(&origin);
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SetZoomFactor { tab_id, factor });
        }
    }

    pub fn zoom_in(&mut self) -> i32 {
        let origin = self.active_zoom_origin();
        let factor = self.zoom.step_in(&origin);
        self.sync_active_webview_zoom();
        (factor * 100.0).round() as i32
    }

    pub fn zoom_out(&mut self) -> i32 {
        let origin = self.active_zoom_origin();
        let factor = self.zoom.step_out(&origin);
        self.sync_active_webview_zoom();
        (factor * 100.0).round() as i32
    }

    pub fn zoom_reset(&mut self) -> i32 {
        let origin = self.active_zoom_origin();
        let _ = self.zoom.reset(&origin);
        self.sync_active_webview_zoom();
        100
    }

    pub fn find_state(&self) -> &crate::daily_browsing::FindInPageState {
        &self.find_state
    }

    pub fn open_find(&mut self) {
        self.find_state.open = true;
    }

    pub fn close_find(&mut self) {
        self.find_state.open = false;
        self.find_state.active_match = 0;
        self.find_state.total_matches = 0;
        #[cfg(windows)]
        if self.webview_probe_enabled()
            && matches!(
                self.active_tab().committed.as_ref().map(|p| &p.target.kind),
                Some(ShellAppKind::WebView)
            )
        {
            let tab_id = self.active_tab().id;
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::FindInPage {
                    tab_id,
                    query: String::new(),
                    forward: true,
                    clear: true,
                });
        }
    }

    fn compute_local_find_total(&self, query: &str) -> Option<usize> {
        let tab = self.active_tab();
        if let Some(preview) = &tab.preview {
            return Some(crate::daily_browsing::count_text_matches(
                &preview.body,
                query,
                self.find_state.case_sensitive,
            ));
        }
        match tab.committed.as_ref().map(|p| &p.target.kind) {
            Some(ShellAppKind::WebDoc) => {
                let body = tab
                    .committed
                    .as_ref()
                    .and_then(|p| p.web.as_ref())
                    .map(|w| w.body.as_str())
                    .unwrap_or("");
                Some(crate::daily_browsing::count_text_matches(
                    body,
                    query,
                    self.find_state.case_sensitive,
                ))
            }
            Some(ShellAppKind::Node { .. }) => {
                let combined = auto_ui_runtime::ui::ace_node_desktop::current_session(|s| {
                    s.texts
                        .iter()
                        .flat_map(|row| row.iter())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
                Some(crate::daily_browsing::count_text_matches(
                    &combined,
                    query,
                    self.find_state.case_sensitive,
                ))
            }
            Some(ShellAppKind::Gallery) => {
                let combined = self
                    .catalog
                    .iter()
                    .map(|c| format!("{} {} {}", c.title, c.identity, c.summary))
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(crate::daily_browsing::count_text_matches(
                    &combined,
                    query,
                    self.find_state.case_sensitive,
                ))
            }
            _ => None,
        }
    }

    fn dispatch_find_step(&mut self, forward: bool) {
        let query = self.find_state.query.clone();
        if query.is_empty() {
            self.find_state.total_matches = 0;
            self.find_state.active_match = 0;
            return;
        }
        if matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        ) {
            #[cfg(windows)]
            if self.webview_probe_enabled() {
                let tab_id = self.active_tab().id;
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::FindInPage {
                        tab_id,
                        query,
                        forward,
                        clear: false,
                    });
            }
            return;
        }
        if let Some(total) = self.compute_local_find_total(&query) {
            self.find_state.total_matches = total;
            self.find_state.active_match = crate::daily_browsing::advance_match(
                self.find_state.active_match,
                total,
                forward,
            );
        } else {
            self.find_state.total_matches = 0;
            self.find_state.active_match = 0;
        }
    }

    pub fn set_find_query(&mut self, query: &str) {
        self.find_state.open = true;
        self.find_state.query = query.to_string();
        self.find_state.active_match = 0;
        self.dispatch_find_step(true);
    }

    pub fn find_next(&mut self) {
        self.find_state.open = true;
        self.dispatch_find_step(true);
    }

    pub fn find_prev(&mut self) {
        self.find_state.open = true;
        self.dispatch_find_step(false);
    }

    #[cfg(windows)]
    pub fn apply_find_result_for_test(&mut self, tab_id: usize, query: String, total_matches: usize, found: bool) {
        self.handle_webview_outcome(crate::webview_probe::WebViewOutcome::FindResult {
            tab_id,
            query,
            total_matches,
            found,
        });
    }

    pub fn proxy_panel_open(&self) -> bool {
        let tab = self.active_tab();
        Self::tab_is_settings(tab)
            && self.settings_section == "proxy"
            && tab
                .pending
                .as_ref()
                .is_none_or(|p| matches!(p.target.kind, ShellAppKind::Settings))
    }

    pub fn proxy_panel_error(&self) -> &str {
        &self.proxy_panel_error
    }

    pub fn proxy_panel_status(&self) -> &str {
        &self.proxy_panel_status
    }

    pub fn open_proxy_panel(&mut self) {
        self.open_settings_section("proxy");
    }

    pub fn close_proxy_panel(&mut self) {
        if self.proxy_panel_open() {
            self.close_settings_tab_if_active();
        }
    }

    pub fn proxy_enabled(&self) -> bool {
        self.proxy_manager.is_enabled()
    }

    pub fn proxy_badge(&self) -> String {
        self.proxy_manager.summary_badge()
    }

    pub fn proxy_configured_host_port(&self) -> String {
        self.proxy_manager.configured_host_port()
    }

    pub fn set_proxy_enabled(&mut self, enabled: bool) -> Result<u64, String> {
        let previous = self.proxy_manager.is_enabled();
        self.proxy_manager.set_enabled(enabled)?;
        if let Err(err) = self.zero_omega.set_enabled(enabled) {
            let _ = self.proxy_manager.set_enabled(previous);
            return Err(err);
        }
        if enabled {
            self.reapply_zero_omega_if_active();
        }
        self.sync_proxy_to_host_and_webview();
        self.proxy_panel_error.clear();
        self.proxy_panel_status = self.proxy_manager.status_json().to_string();
        Ok(self.proxy_manager.revision())
    }

    pub fn toggle_proxy_enabled(&mut self) -> Result<bool, String> {
        let enabled = !self.proxy_manager.is_enabled();
        self.set_proxy_enabled(enabled)?;
        Ok(enabled)
    }

    pub fn apply_builtin_proxy_mode(&mut self, mode: &str, host_port: &str) -> Result<u64, String> {
        let parse_hp = |raw: &str, err_slot: &mut String| -> Result<(String, u16), String> {
            let trimmed = raw.trim().trim_end_matches('/');
            let stripped = trimmed
                .split_once("://")
                .and_then(|(scheme, rest)| {
                    let s = scheme.to_ascii_lowercase();
                    matches!(s.as_str(), "http" | "https" | "socks5" | "socks4" | "socks")
                        .then_some(rest)
                })
                .unwrap_or(trimmed)
                .trim_end_matches('/');
            let Some((host, port_s)) = stripped.rsplit_once(':') else {
                let msg = "代理地址格式应为 host:port".to_string();
                *err_slot = msg.clone();
                return Err(msg);
            };
            let port: u16 = port_s.trim().parse().map_err(|_| {
                let msg = format!("无效端口号: {port_s}");
                *err_slot = msg.clone();
                msg
            })?;
            Ok((host.trim().to_string(), port))
        };
        let mut sync_omega_proxy: Option<(bool, crate::proxy_manager::ProxyScheme, String, u16)> =
            None;
        let mut auto_detected_notice: Option<String> = None;
        let cfg = match mode.trim().to_ascii_lowercase().as_str() {
            "default" => {
                sync_omega_proxy = Some((
                    false,
                    crate::proxy_manager::ProxyScheme::Socks5,
                    crate::proxy_manager::DEFAULT_PROXY_HOST.to_string(),
                    crate::proxy_manager::DEFAULT_PROXY_PORT,
                ));
                crate::proxy_manager::default_proxy_config()
            }
            "direct" => crate::proxy_manager::ProxyConfig::Direct,
            "system" => crate::proxy_manager::ProxyConfig::System,
            "https_socks5" => {
                let (host, port) = parse_hp(host_port, &mut self.proxy_panel_error)?;
                sync_omega_proxy = Some((
                    true,
                    crate::proxy_manager::ProxyScheme::Socks5,
                    host.clone(),
                    port,
                ));
                crate::proxy_manager::ProxyConfig::ProtocolMap {
                    http: None,
                    https: Some(crate::proxy_manager::ProxyEndpoint {
                        scheme: crate::proxy_manager::ProxyScheme::Socks5,
                        host,
                        port,
                    }),
                    fallback: None,
                    bypass_list: vec!["localhost".to_string(), "127.0.0.1".to_string()],
                }
            }
            "https_http" => {
                let (host, port) = parse_hp(host_port, &mut self.proxy_panel_error)?;
                let proxy_scheme = if crate::proxy_manager::probe_local_proxy_protocol(&host, port)
                    == Some(crate::proxy_manager::ProxyScheme::Socks5)
                {
                    auto_detected_notice = Some(format!(
                        "检测到 {host}:{port} 为 SOCKS5 端口，已自动应用 HTTPS→SOCKS5 代理"
                    ));
                    crate::proxy_manager::ProxyScheme::Socks5
                } else {
                    crate::proxy_manager::ProxyScheme::Http
                };
                sync_omega_proxy = Some((true, proxy_scheme, host.clone(), port));
                crate::proxy_manager::ProxyConfig::ProtocolMap {
                    http: None,
                    https: Some(crate::proxy_manager::ProxyEndpoint {
                        scheme: proxy_scheme,
                        host,
                        port,
                    }),
                    fallback: None,
                    bypass_list: vec!["localhost".to_string(), "127.0.0.1".to_string()],
                }
            }
            scheme @ ("http" | "socks5") => {
                let (host, port) = parse_hp(host_port, &mut self.proxy_panel_error)?;
                let proxy_scheme = if scheme == "socks5" {
                    crate::proxy_manager::ProxyScheme::Socks5
                } else if crate::proxy_manager::probe_local_proxy_protocol(&host, port)
                    == Some(crate::proxy_manager::ProxyScheme::Socks5)
                {
                    auto_detected_notice = Some(format!(
                        "检测到 {host}:{port} 为 SOCKS5 端口，已自动应用 SOCKS5 代理"
                    ));
                    crate::proxy_manager::ProxyScheme::Socks5
                } else {
                    crate::proxy_manager::ProxyScheme::Http
                };
                sync_omega_proxy = Some((false, proxy_scheme, host.clone(), port));
                crate::proxy_manager::ProxyConfig::Fixed {
                    endpoint: crate::proxy_manager::ProxyEndpoint {
                        scheme: proxy_scheme,
                        host,
                        port,
                    },
                    bypass_list: vec!["localhost".to_string(), "127.0.0.1".to_string()],
                }
            }
            other => {
                let msg = format!("不支持的代理模式: {other}");
                self.proxy_panel_error = msg.clone();
                return Err(msg);
            }
        };
        match self.set_builtin_proxy(cfg) {
            Ok(rev) => {
                if let Some((https_only, scheme, host, port)) = sync_omega_proxy {
                    let srv = crate::zero_omega::OmegaProxyServer { scheme, host, port };
                    self.zero_omega.upsert_profile(
                        crate::zero_omega::OmegaProfile::FixedProfile {
                            name: "proxy".into(),
                            color: "#3b82f6".into(),
                            fallback_proxy: (!https_only).then(|| srv.clone()),
                            proxy_for_http: None,
                            proxy_for_https: https_only.then_some(srv),
                            proxy_for_ftp: None,
                            bypass_list: vec![
                                "localhost".into(),
                                "127.0.0.1".into(),
                                "<local>".into(),
                            ],
                        },
                    )?;
                    self.zero_omega.set_active_profile("proxy")?;
                } else {
                    self.zero_omega.set_active_profile(&mode.trim().to_ascii_lowercase())?;
                }
                self.proxy_panel_error.clear();
                self.proxy_panel_status = if let Some(notice) = auto_detected_notice {
                    format!("{notice} | {}", self.proxy_manager.status_json())
                } else {
                    self.proxy_manager.status_json().to_string()
                };
                Ok(rev)
            }
            Err(err) => {
                self.proxy_panel_error = err.clone();
                Err(err)
            }
        }
    }

    pub fn extensions_panel_open(&self) -> bool {
        Self::tab_is_settings(self.active_tab()) && self.settings_section == "extensions"
    }

    pub fn extensions_panel_error(&self) -> &str {
        &self.extensions_panel_error
    }

    pub fn open_extensions_panel(&mut self) {
        self.open_settings_section("extensions");
    }

    pub fn close_extensions_panel(&mut self) {
        if self.extensions_panel_open() {
            self.close_settings_tab_if_active();
        }
    }

    pub fn open_extension_tool_tab(&mut self, plugin_id: &str) -> Result<(usize, String), String> {
        match self.open_ape_tool_tab(plugin_id, "main", serde_json::Value::Null) {
            Ok(res) => {
                self.extensions_panel_error.clear();
                Ok(res)
            }
            Err(err) => {
                self.extensions_panel_error = err.clone();
                Err(err)
            }
        }
    }

    pub fn toggle_extension_auth(&mut self, plugin_id: &str, authorize: bool) -> Result<(), String> {
        let res = if authorize {
            self.ape_host
                .authorize(plugin_id)
                .map(|_| ())
                .map_err(|e| e.to_string())
        } else {
            self.revoke_ape_plugin(plugin_id)
        };
        if let Err(err) = &res {
            self.extensions_panel_error = err.clone();
        } else {
            self.extensions_panel_error.clear();
        }
        res
    }

    pub fn devtools_panel_open(&self) -> bool {
        self.devtools_panel_open
    }

    pub fn devtools_domain(&self) -> &str {
        &self.devtools_domain
    }

    pub fn devtools_snapshot_json(&self) -> &str {
        &self.devtools_snapshot_json
    }

    pub fn devtools_console_lang(&self) -> crate::devtools_console::ConsoleLang {
        self.devtools_console_lang
    }

    pub fn devtools_console_input(&self) -> &str {
        &self.devtools_console_input
    }

    pub fn devtools_console_entries(&self) -> &[crate::devtools_console::ConsoleEntry] {
        &self.devtools_console_entries
    }

    pub fn devtools_snippets(&self) -> &crate::devtools_console::ConsoleSnippetStore {
        &self.devtools_snippets
    }

    pub fn devtools_active_is_webview(&self) -> bool {
        matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        )
    }

    pub fn open_devtools_console(&mut self) {
        self.close_menu();
        self.clipper_panel_open = false;
        self.vault_panel_open = false;
        self.omega_popup_open = false;
        self.devtools_panel_open = true;
        self.devtools_domain = "console".to_string();
        self.devtools_console_lang = if self.devtools_active_is_webview() {
            crate::devtools_console::ConsoleLang::TypeScript
        } else {
            crate::devtools_console::ConsoleLang::Auto
        };
        self.refresh_devtools_snapshot();
    }

    pub fn open_chromium_devtools_for_active(&mut self) -> Result<(), String> {
        if !self.devtools_active_is_webview() {
            return Err("当前页签不是 WebView2 网页，请使用内置 ADP 控制台".into());
        }
        let tab_id = self.active_tab().id;
        self.adp_open_webview_devtools(tab_id);
        Ok(())
    }

    pub fn devtools_set_console_lang(&mut self, lang: crate::devtools_console::ConsoleLang) {
        self.devtools_console_lang = lang;
    }

    pub fn devtools_set_console_input(&mut self, input: impl Into<String>) {
        self.devtools_console_input = input.into();
    }

    pub fn devtools_clear_console(&mut self) {
        self.devtools_console_entries.clear();
        self.devtools_pending_cdp.clear();
        if self.devtools_panel_open {
            self.refresh_devtools_snapshot();
        }
    }

    fn build_auto_eval_context(&self, tab_idx: usize) -> crate::devtools_console::AutoPageEvalContext {
        let tab = &self.tabs[tab_idx];
        let canonical = tab.committed_address().unwrap_or("").to_string();
        let title = tab.title().to_string();
        let kind = tab.committed.as_ref().map(|p| &p.target.kind);
        let kernel = match kind {
            Some(ShellAppKind::Node { .. }) => "native_app",
            Some(ShellAppKind::WebDoc) => "autodown",
            Some(ShellAppKind::WebView) => "webview2",
            Some(ShellAppKind::ApeToolTab { .. }) => "ape_tool",
            _ => "native_shell",
        }
        .to_string();
        let autodown_body = tab
            .committed
            .as_ref()
            .and_then(|p| p.web.as_ref())
            .map(|w| w.body.clone());
        let (states, texts, buttons) = if matches!(kind, Some(ShellAppKind::Node { .. })) {
            auto_ui_runtime::ui::ace_node_desktop::current_session(|s| {
                let st = s
                    .states
                    .iter()
                    .flat_map(|row| row.iter())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>();
                let tx = s
                    .texts
                    .iter()
                    .flat_map(|row| row.iter())
                    .cloned()
                    .collect::<Vec<_>>();
                let bt = s
                    .buttons
                    .iter()
                    .enumerate()
                    .map(|(idx, (l, m))| (idx, l.clone(), m.clone()))
                    .collect::<Vec<_>>();
                (st, tx, bt)
            })
            .unwrap_or_default()
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        crate::devtools_console::AutoPageEvalContext {
            tab_id: tab.id,
            canonical,
            title,
            kernel,
            states,
            texts,
            buttons,
            autodown_body,
        }
    }

    pub fn devtools_eval_script(
        &mut self,
        tab_id: Option<usize>,
        code: &str,
        lang_override: Option<crate::devtools_console::ConsoleLang>,
    ) -> Result<crate::devtools_console::ConsoleEntry, String> {
        let target_idx = match tab_id {
            Some(id) => self
                .tabs
                .iter()
                .position(|t| t.id == id)
                .ok_or_else(|| format!("tab_id {id} not found"))?,
            None => {
                if self.tabs.is_empty() {
                    return Err("no open tabs".into());
                }
                self.active
            }
        };
        let tid = self.tabs[target_idx].id;
        let is_wv = matches!(
            self.tabs[target_idx]
                .committed
                .as_ref()
                .map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        let lang = lang_override.unwrap_or(if is_wv {
            crate::devtools_console::ConsoleLang::TypeScript
        } else {
            crate::devtools_console::ConsoleLang::Auto
        });
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let entry_id = self.devtools_console_next_id;
        self.devtools_console_next_id += 1;

        let entry = match lang {
            crate::devtools_console::ConsoleLang::TypeScript
            | crate::devtools_console::ConsoleLang::JavaScript => {
                if !is_wv {
                    crate::devtools_console::ConsoleEntry {
                        id: entry_id,
                        lang,
                        kernel: "native_shell".into(),
                        input: code.to_string(),
                        ok: false,
                        output: "TS/JS 仅支持普通 WebView2 网页（http(s)://）；Auto 页面请切换到 Auto 模式".into(),
                        stdout: String::new(),
                        stderr: "unsupported target kernel for TS/JS".into(),
                        transpiled_js: None,
                        pending_cdp_req: None,
                        elapsed_ms: 0,
                        timestamp_ms: now_ms,
                    }
                } else {
                    let transpiled = if lang == crate::devtools_console::ConsoleLang::TypeScript {
                        crate::devtools_console::strip_typescript_to_js(code)
                    } else if code.trim().is_empty() {
                        Err("script must not be empty".into())
                    } else {
                        Ok(code.to_string())
                    };
                    match transpiled {
                        Err(err) => crate::devtools_console::ConsoleEntry {
                            id: entry_id,
                            lang,
                            kernel: "webview2".into(),
                            input: code.to_string(),
                            ok: false,
                            output: format!("转译失败: {err}"),
                            stdout: String::new(),
                            stderr: err,
                            transpiled_js: None,
                            pending_cdp_req: None,
                            elapsed_ms: 0,
                            timestamp_ms: now_ms,
                        },
                        Ok(js) => {
                            let params = serde_json::json!({
                                "expression": js,
                                "awaitPromise": true,
                                "returnByValue": true,
                                "includeCommandLineAPI": true,
                            });
                            match self.cdp_send_async(Some(tid), "Runtime.evaluate", params) {
                                Ok(req_id) => {
                                    self.devtools_pending_cdp.insert(req_id, entry_id);
                                    crate::devtools_console::ConsoleEntry {
                                        id: entry_id,
                                        lang,
                                        kernel: "webview2".into(),
                                        input: code.to_string(),
                                        ok: true,
                                        output: "等待 WebView2 执行结果…".into(),
                                        stdout: String::new(),
                                        stderr: String::new(),
                                        transpiled_js: Some(js),
                                        pending_cdp_req: Some(req_id),
                                        elapsed_ms: 0,
                                        timestamp_ms: now_ms,
                                    }
                                }
                                Err(err) => crate::devtools_console::ConsoleEntry {
                                    id: entry_id,
                                    lang,
                                    kernel: "webview2".into(),
                                    input: code.to_string(),
                                    ok: false,
                                    output: format!("CDP 发送失败: {err}"),
                                    stdout: String::new(),
                                    stderr: err,
                                    transpiled_js: Some(js),
                                    pending_cdp_req: None,
                                    elapsed_ms: 0,
                                    timestamp_ms: now_ms,
                                },
                            }
                        }
                    }
                }
            }
            crate::devtools_console::ConsoleLang::Auto => {
                let ctx = self.build_auto_eval_context(target_idx);
                let mut outcome = crate::devtools_console::eval_auto_script(code, &ctx);
                match outcome.action {
                    crate::devtools_console::AutoEvalAction::None => {}
                    crate::devtools_console::AutoEvalAction::ClickButton(idx) => {
                        if self.active != target_idx {
                            let _ = self.select_tab(target_idx);
                        }
                        match self.click(idx) {
                            Ok(()) => {
                                let _ = self.step();
                                outcome.ok = true;
                                outcome.output = format!("已点击按钮 #{idx}");
                            }
                            Err(err) => {
                                outcome.ok = false;
                                outcome.output = format!("点击按钮 #{idx} 失败: {err}");
                                outcome.stderr = err;
                            }
                        }
                    }
                    crate::devtools_console::AutoEvalAction::DispatchMessage(ref msg) => {
                        let matched = ctx
                            .buttons
                            .iter()
                            .find(|(_, _, m)| m == msg || m.trim_start_matches('.') == msg.as_str())
                            .map(|(idx, _, _)| *idx);
                        if let Some(idx) = matched {
                            if self.active != target_idx {
                                let _ = self.select_tab(target_idx);
                            }
                            match self.click(idx) {
                                Ok(()) => {
                                    let _ = self.step();
                                    outcome.ok = true;
                                    outcome.output = format!("已派发 .{msg} (button #{idx})");
                                }
                                Err(err) => {
                                    outcome.ok = false;
                                    outcome.output = format!("派发 .{msg} 失败: {err}");
                                    outcome.stderr = err;
                                }
                            }
                        } else {
                            outcome.ok = false;
                            outcome.output = format!("未找到匹配消息 `.{msg}` 的按钮");
                        }
                    }
                }
                crate::devtools_console::ConsoleEntry {
                    id: entry_id,
                    lang,
                    kernel: ctx.kernel,
                    input: code.to_string(),
                    ok: outcome.ok,
                    output: outcome.output,
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                    transpiled_js: None,
                    pending_cdp_req: None,
                    elapsed_ms: outcome.elapsed_ms,
                    timestamp_ms: now_ms,
                }
            }
        };

        self.devtools_console_entries.push(entry.clone());
        if self.devtools_console_entries.len() > 200 {
            let overflow = self.devtools_console_entries.len() - 200;
            self.devtools_console_entries.drain(0..overflow);
        }
        if self.devtools_panel_open {
            self.refresh_devtools_snapshot();
        }
        Ok(entry)
    }

    pub fn devtools_save_snippet(
        &mut self,
        name: &str,
    ) -> Result<crate::devtools_console::ConsoleSnippet, String> {
        let code = self.devtools_console_input.clone();
        let pat = self.devtools_snippet_match_input.clone();
        let auto_run = !pat.trim().is_empty()
            && matches!(
                self.devtools_console_lang,
                crate::devtools_console::ConsoleLang::TypeScript
                    | crate::devtools_console::ConsoleLang::JavaScript
            );
        let snip = self.devtools_snippets.save_snippet_with_rule(
            name,
            self.devtools_console_lang,
            &code,
            &pat,
            auto_run,
        )?;
        self.devtools_snippet_match_input.clear();
        Ok(snip)
    }

    pub fn devtools_snippet_match_input(&self) -> &str {
        &self.devtools_snippet_match_input
    }

    pub fn devtools_set_snippet_match_input(&mut self, pat: impl Into<String>) {
        self.devtools_snippet_match_input = pat.into();
    }

    pub fn last_injected_userscripts(&self) -> &[String] {
        &self.last_injected_userscripts
    }

    pub fn devtools_save_recorded_snippet(
        &mut self,
        name: &str,
        lang: crate::devtools_console::ConsoleLang,
        code: &str,
        match_pattern: &str,
    ) -> Result<crate::devtools_console::ConsoleSnippet, String> {
        let auto_run = !match_pattern.trim().is_empty()
            && matches!(
                lang,
                crate::devtools_console::ConsoleLang::TypeScript
                    | crate::devtools_console::ConsoleLang::JavaScript
            );
        self.devtools_snippets
            .save_snippet_with_rule(name, lang, code, match_pattern, auto_run)
    }

    pub fn devtools_set_snippet_userscript(
        &mut self,
        id: &str,
        match_pattern: &str,
        auto_run: bool,
    ) -> Result<crate::devtools_console::ConsoleSnippet, String> {
        self.devtools_snippets
            .set_userscript_rule(id, match_pattern, auto_run)
    }

    pub fn devtools_toggle_snippet_auto_run(
        &mut self,
        id: &str,
    ) -> Result<crate::devtools_console::ConsoleSnippet, String> {
        self.devtools_snippets.toggle_auto_run(id)
    }

    /// Finds auto-run TS/JS snippets matching `url`, transpiles TS -> JS, wraps
    /// in an idempotent per-document guard, and queues execution on WebView2.
    pub fn inject_matching_userscripts_for_tab(&mut self, tab_id: usize, url: &str) -> Vec<String> {
        let matches: Vec<(String, crate::devtools_console::ConsoleLang, String)> = self
            .devtools_snippets
            .matching_userscripts(url)
            .into_iter()
            .map(|s| (s.id.clone(), s.lang, s.code.clone()))
            .collect();
        let mut injected = Vec::new();
        for (script_id, lang, code) in matches {
            let js_body = match lang {
                crate::devtools_console::ConsoleLang::TypeScript => {
                    match crate::devtools_console::strip_typescript_to_js(&code) {
                        Ok(js) => js,
                        Err(_) => continue,
                    }
                }
                crate::devtools_console::ConsoleLang::JavaScript => code,
                crate::devtools_console::ConsoleLang::Auto => continue,
            };
            let wrapped = crate::devtools_console::build_userscript_wrapper_js(&script_id, &js_body);
            #[cfg(windows)]
            if self.webview_probe_enabled() {
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::ExecuteUserscript {
                        tab_id,
                        script_id: script_id.clone(),
                        js: wrapped,
                    });
            }
            #[cfg(not(windows))]
            let _ = (tab_id, wrapped);
            injected.push(script_id);
        }
        self.last_injected_userscripts = injected.clone();
        injected
    }

    pub fn devtools_load_snippet(&mut self, id: &str) -> Result<(), String> {
        let snip = self
            .devtools_snippets
            .get(id)
            .cloned()
            .ok_or_else(|| format!("snippet `{id}` not found"))?;
        self.devtools_console_lang = snip.lang;
        self.devtools_console_input = snip.code;
        Ok(())
    }

    pub fn devtools_delete_snippet(&mut self, id: &str) -> Result<bool, String> {
        self.devtools_snippets.delete(id)
    }

    // ── PLAN-075: Live DevTools Network Log & AutoUI State Time-Travel Diff ──

    pub fn devtools_network_filter(&self) -> &str {
        &self.devtools_network_filter
    }

    pub fn devtools_set_network_filter(&mut self, q: impl Into<String>) {
        self.devtools_network_filter = q.into();
    }

    pub fn devtools_network_failed_only(&self) -> bool {
        self.devtools_network_failed_only
    }

    pub fn devtools_toggle_network_failed_only(&mut self) {
        self.devtools_network_failed_only = !self.devtools_network_failed_only;
    }

    pub fn devtools_network_log_len(&self) -> usize {
        self.devtools_network_log.len()
    }

    pub fn devtools_network_entries(&self) -> Vec<crate::devtools_console::DevToolsNetworkEntry> {
        if self.tabs.is_empty() {
            return Vec::new();
        }
        let tid = self.active_tab().id;
        self.devtools_network_log.entries_for_tab(
            tid,
            &self.devtools_network_filter,
            self.devtools_network_failed_only,
        )
    }

    pub fn devtools_record_network_entry(
        &mut self,
        entry: crate::devtools_console::DevToolsNetworkEntry,
    ) {
        self.devtools_network_log.record_or_update(entry);
        if self.devtools_panel_open && self.devtools_domain == "network" {
            self.refresh_devtools_snapshot();
        }
    }

    pub fn devtools_clear_network_log(&mut self) {
        if self.tabs.is_empty() {
            self.devtools_network_log.clear_all();
        } else {
            let tid = self.active_tab().id;
            self.devtools_network_log.clear_tab(tid);
        }
        if self.devtools_panel_open && self.devtools_domain == "network" {
            self.refresh_devtools_snapshot();
        }
    }

    pub fn devtools_proxy_domain_via_zero_omega(&mut self, host: &str) -> Result<usize, String> {
        let h = host.trim().to_ascii_lowercase();
        if h.is_empty() {
            return Err("域名不能为空".into());
        }
        if matches!(h.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]") {
            return Err("不能将本地回环地址加入代理规则".into());
        }
        let pat = if h.starts_with("*.") {
            h
        } else {
            format!("*.{h}")
        };
        let count = self.zero_omega_add_switch_rule("host_wildcard", &pat, "proxy")?;
        if self.devtools_panel_open {
            self.refresh_devtools_snapshot();
        }
        Ok(count)
    }

    pub fn devtools_capture_state_snapshot(
        &mut self,
        trigger: &str,
    ) -> crate::devtools_console::StateTimelineEntry {
        let tid = self.active_tab().id;
        let ctx = self.build_auto_eval_context(self.active);
        let mut fields = std::collections::BTreeMap::new();
        for (k, v) in ctx.states {
            fields.insert(k, v);
        }
        let entry = self.devtools_state_timeline.record(tid, trigger, fields);
        if self.devtools_panel_open && self.devtools_domain == "state" {
            self.refresh_devtools_snapshot();
        }
        entry
    }

    pub fn devtools_state_timeline_entries(
        &self,
    ) -> Vec<crate::devtools_console::StateTimelineEntry> {
        if self.tabs.is_empty() {
            return Vec::new();
        }
        let tid = self.active_tab().id;
        self.devtools_state_timeline.entries_for_tab(tid)
    }

    pub fn devtools_clear_state_timeline(&mut self) {
        if self.tabs.is_empty() {
            self.devtools_state_timeline.clear_all();
        } else {
            let tid = self.active_tab().id;
            self.devtools_state_timeline.clear_tab(tid);
        }
        if self.devtools_panel_open && self.devtools_domain == "state" {
            self.refresh_devtools_snapshot();
        }
    }

    pub fn open_devtools_entry(&mut self) -> Result<crate::adp::DualKernelDevToolsOutcome, String> {
        self.close_menu();
        let devtools_pid = self
            .ape_host
            .sdk()
            .active_summaries()
            .ok()
            .and_then(|list| {
                list.into_iter().find_map(|p| {
                    (p.authorized
                        && self
                            .ape_host
                            .has_capability(&p.id, crate::ape_host::CAP_BROWSER_DEVTOOLS))
                    .then_some(p.id)
                })
            });
        let outcome = self.open_dual_kernel_devtools(devtools_pid.as_deref())?;
        if matches!(
            outcome,
            crate::adp::DualKernelDevToolsOutcome::NativeAdp {
                ape_tab_id: None,
                ..
            }
        ) {
            self.devtools_panel_open = true;
            self.refresh_devtools_snapshot();
        }
        Ok(outcome)
    }

    pub fn select_devtools_domain(&mut self, domain: &str) {
        self.devtools_domain = match domain.trim().to_ascii_lowercase().as_str() {
            "console" => "console",
            "state" => "state",
            "network" => "network",
            "profiler" => "profiler",
            "application" => "application",
            _ => "elements",
        }
        .to_string();
        if self.devtools_domain == "state" && self.devtools_state_timeline_entries().is_empty() {
            let _ = self.devtools_capture_state_snapshot("devtools_open");
        } else {
            self.refresh_devtools_snapshot();
        }
    }

    pub fn refresh_devtools_snapshot(&mut self) {
        let method = format!("adp.{}.snapshot", self.devtools_domain);
        let resp = self.adp_execute_builtin(crate::adp::AdpRequest {
            method,
            tab_id: None,
            params: serde_json::Value::Null,
        });
        self.devtools_snapshot_json =
            serde_json::to_string_pretty(&resp.data).unwrap_or_else(|_| resp.err);
    }

    pub fn close_devtools_panel(&mut self) {
        self.devtools_panel_open = false;
    }

    pub fn escape_overlay(&mut self) -> bool {
        if self.cancel_tab_drag() {
            return true;
        }
        if self.group_editor_open {
            self.close_tab_group_editor();
            return true;
        }
        if self.tab_menu_open {
            self.close_tab_menu();
            return true;
        }
        if self.omega_popup_open {
            self.close_omega_popup();
            return true;
        }
        if self.clipper_panel_open {
            self.close_clipper_panel();
            return true;
        }
        if self.vault_panel_open {
            self.close_vault_panel();
            return true;
        }
        if self.task_manager_open {
            self.close_task_manager();
            return true;
        }
        if self.tab_search_open {
            self.close_tab_search();
            return true;
        }
        if self.palette_open {
            self.close_command_palette();
            return true;
        }
        if self.open_menu.is_some() {
            self.close_menu();
            return true;
        }
        if !self.omnibox_suggestions.is_empty() {
            self.clear_omnibox_suggestions();
            return true;
        }
        if self.find_state.open {
            self.close_find();
            return true;
        }
        if self.browsing_panel() {
            self.close_browsing_data();
            return true;
        }
        if self.site_permission_panel() {
            self.close_site_permissions();
            return true;
        }
        if self.pending_credential_save_for_active_tab().is_some() {
            self.vault_dismiss_pending_save();
            return true;
        }
        if self.login_prompt_visible {
            self.dismiss_login_prompt();
            return true;
        }
        if self.proxy_panel_open() {
            self.close_proxy_panel();
            return true;
        }
        if self.extensions_panel_open() {
            self.close_extensions_panel();
            return true;
        }
        if self.devtools_panel_open {
            self.close_devtools_panel();
            return true;
        }
        if self.fullscreen_active {
            self.set_fullscreen(false);
            return true;
        }
        false
    }

    // ----- PLAN-026: 书签文件夹/HTML 导入导出、阅读模式、导出与页签进阶 -----

    pub fn bookmark_folder(&self, address: &str) -> String {
        self.bookmark_meta_map
            .get(address)
            .map(|m| m.folder.clone())
            .unwrap_or_default()
    }

    pub fn set_bookmark_folder(&mut self, index: usize, folder: &str) -> Result<(), String> {
        let Some(bm) = self.bookmarks.get(index) else {
            return Err(format!("bookmark index {index} out of range"));
        };
        let norm = crate::page_tools::normalize_folder_path(folder);
        let entry = self
            .bookmark_meta_map
            .entry(bm.address.clone())
            .or_default();
        entry.folder = norm;
        self.bookmark_meta
            .save(&self.bookmark_meta_map)
            .map_err(|e| e.to_string())
    }

    pub fn list_bookmark_folders(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for bm in &self.bookmarks {
            let folder = self.bookmark_folder(&bm.address);
            if !folder.is_empty() {
                set.insert(folder);
            }
        }
        set.into_iter().collect()
    }

    pub fn export_bookmarks_html(&self, path: &Path) -> Result<usize, String> {
        let rows: Vec<crate::page_tools::ExportBookmarkRow> = self
            .bookmarks
            .iter()
            .map(|bm| crate::page_tools::ExportBookmarkRow {
                title: bm.title.clone(),
                address: bm.address.clone(),
                folder: self.bookmark_folder(&bm.address),
            })
            .collect();
        let html = crate::page_tools::export_bookmarks_netscape_html(&rows);
        crate::page_tools::write_export_file(path, html.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn import_bookmarks_html(&mut self, path: &Path) -> Result<usize, String> {
        let html = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let imported = crate::page_tools::import_bookmarks_netscape_html(&html);
        let mut added = 0usize;
        for item in imported {
            let exists = self
                .bookmarks
                .iter()
                .any(|b| b.address.eq_ignore_ascii_case(&item.address));
            if !exists {
                let route = if item.address.starts_with("add://") {
                    Some(BookmarkRoute::AddDoc)
                } else if item.address.starts_with("app://") {
                    Some(BookmarkRoute::App)
                } else {
                    Some(BookmarkRoute::WebView)
                };
                self.bookmarks.push(Bookmark {
                    title: item.title,
                    address: item.address.clone(),
                    open_as: default_open_as(),
                    route,
                });
                added += 1;
            }
            if !item.folder.is_empty() {
                self.bookmark_meta_map
                    .entry(item.address)
                    .or_default()
                    .folder = item.folder;
            }
        }
        let _ = self.store.save(&self.bookmarks);
        let _ = self.bookmark_meta.save(&self.bookmark_meta_map);
        Ok(added)
    }

    /// PLAN-037: Detect installed Chrome / Edge / Brave / Firefox profiles.
    pub fn detect_migration_sources(&self) -> Vec<crate::browser_migration::DetectedBrowserProfile> {
        crate::browser_migration::detect_installed_browsers()
    }

    /// PLAN-037: Import nested Chromium `Bookmarks` JSON into host bookmarks & folder metadata.
    pub fn import_chromium_bookmarks_json(
        &mut self,
        path: &Path,
    ) -> Result<crate::browser_migration::BookmarkMigrationReport, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut rep = crate::browser_migration::parse_chromium_bookmarks_json(&raw)?;
        let mut added = 0usize;
        for item in &rep.bookmarks {
            let exists = self
                .bookmarks
                .iter()
                .any(|b| b.address.eq_ignore_ascii_case(&item.url));
            if !exists {
                let route = if item.url.starts_with("add://") {
                    Some(BookmarkRoute::AddDoc)
                } else if item.url.starts_with("app://") {
                    Some(BookmarkRoute::App)
                } else {
                    Some(BookmarkRoute::WebView)
                };
                self.bookmarks.push(Bookmark {
                    title: item.title.clone(),
                    address: item.url.clone(),
                    open_as: default_open_as(),
                    route,
                });
                added += 1;
            } else {
                rep.skipped_duplicate += 1;
            }
            if !item.folder.is_empty() {
                self.bookmark_meta_map
                    .entry(item.url.clone())
                    .or_default()
                    .folder = item.folder.clone();
            }
        }
        rep.imported = added;
        let _ = self.store.save(&self.bookmarks);
        let _ = self.bookmark_meta.save(&self.bookmark_meta_map);
        Ok(rep)
    }

    pub fn toggle_pin_tab(&mut self, index: usize) -> Result<bool, String> {
        if index >= self.tabs.len() {
            return Err(format!("pin tab refused: index {index} out of range"));
        }
        let active_id = self.tabs[self.active].id;
        let new_pinned = !self.tabs[index].pinned;
        self.tabs[index].pinned = new_pinned;
        if new_pinned {
            self.tabs[index].group_id = None;
        }
        let tab = self.tabs.remove(index);
        let pinned_count = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(pinned_count, tab);
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active = pos;
        }
        self.prune_empty_tab_groups();
        self.publish_session_checkpoint(false);
        Ok(new_pinned)
    }

    pub fn move_tab(&mut self, from: usize, to: usize) -> Result<(), String> {
        if from >= self.tabs.len() || to >= self.tabs.len() {
            return Err(format!("move tab refused: {from} -> {to} out of range"));
        }
        let from_pinned = self.tabs[from].pinned;
        let pinned_count = self.tabs.iter().take_while(|t| t.pinned).count();
        let target_clamped = if from_pinned {
            to.min(pinned_count.saturating_sub(1))
        } else {
            to.max(pinned_count)
        };
        let active_id = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(target_clamped, tab);
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active = pos;
        }
        Ok(())
    }

    pub fn move_tab_by(&mut self, index: usize, delta: isize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!("move tab refused: index {index} out of range"));
        }
        let max_idx = self.tabs.len().saturating_sub(1) as isize;
        let target = (index as isize + delta).clamp(0, max_idx) as usize;
        self.move_tab(index, target)?;
        self.publish_session_checkpoint(false);
        Ok(())
    }

    pub fn create_tab_group(&mut self, name: &str, color: &str) -> String {
        let id = format!("grp-{}", self.next_group_id);
        self.next_group_id += 1;
        let norm_color = crate::page_tools::normalize_tab_group_color(color).to_string();
        self.tab_groups.push(crate::page_tools::TabGroup {
            id: id.clone(),
            name: if name.trim().is_empty() {
                "Group".to_string()
            } else {
                name.trim().to_string()
            },
            color: norm_color,
            collapsed: false,
        });
        id
    }

    pub fn prune_empty_tab_groups(&mut self) {
        let mut active_gids = std::collections::HashSet::new();
        for t in &self.tabs {
            if let Some(gid) = t.group_id.as_deref() {
                active_gids.insert(gid.to_string());
            }
        }
        self.tab_groups.retain(|g| active_gids.contains(&g.id));
        if self.group_editor_open && !self.tab_groups.iter().any(|g| g.id == self.group_editor_id) {
            self.close_tab_group_editor();
        }
    }

    pub fn tab_groups(&self) -> &[crate::page_tools::TabGroup] {
        &self.tab_groups
    }

    pub fn tab_group_name(&self, group_id: &str) -> Option<&str> {
        self.tab_groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| g.name.as_str())
    }

    pub fn assign_tab_group(
        &mut self,
        tab_index: usize,
        group_id: Option<String>,
    ) -> Result<(), String> {
        if tab_index >= self.tabs.len() {
            return Err(format!("tab index {tab_index} out of range"));
        }
        if let Some(gid) = group_id.as_deref() {
            if !self.tab_groups.iter().any(|g| g.id == gid) {
                return Err(format!("tab group {gid} not found"));
            }
        }
        let active_id = self.tabs[self.active].id;
        let tab_id = self.tabs[tab_index].id;
        if group_id.is_some() && self.tabs[tab_index].pinned {
            self.tabs[tab_index].pinned = false;
            let tab = self.tabs.remove(tab_index);
            let pinned_count = self.tabs.iter().take_while(|t| t.pinned).count();
            self.tabs.insert(pinned_count, tab);
        }
        let cur_idx = self
            .tabs
            .iter()
            .position(|t| t.id == tab_id)
            .expect("tab just found");
        self.tabs[cur_idx].group_id = group_id.clone();
        if let Some(gid) = group_id.as_deref() {
            let last_member = self
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, t)| *i != cur_idx && t.group_id.as_deref() == Some(gid))
                .map(|(i, _)| i)
                .next_back();
            if let Some(other_right) = last_member {
                let tab = self.tabs.remove(cur_idx);
                let insert_at = if cur_idx < other_right {
                    other_right
                } else {
                    other_right + 1
                };
                let pinned_count = self.tabs.iter().take_while(|t| t.pinned).count();
                self.tabs.insert(insert_at.max(pinned_count), tab);
            }
        }
        if let Some(pos) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active = pos;
        }
        self.prune_empty_tab_groups();
        self.publish_session_checkpoint(false);
        Ok(())
    }

    pub fn create_group_with_tab(
        &mut self,
        tab_index: usize,
        name: &str,
        color: &str,
    ) -> Result<String, String> {
        if tab_index >= self.tabs.len() {
            return Err(format!("tab index {tab_index} out of range"));
        }
        let auto_name = if name.trim().is_empty() {
            format!("分组 {}", self.next_group_id)
        } else {
            name.trim().to_string()
        };
        let auto_color = if color.trim().is_empty() {
            crate::page_tools::next_tab_group_color(self.tab_groups.len()).to_string()
        } else {
            crate::page_tools::normalize_tab_group_color(color).to_string()
        };
        let gid = self.create_tab_group(&auto_name, &auto_color);
        self.assign_tab_group(tab_index, Some(gid.clone()))?;
        self.close_tab_menu();
        let _ = self.open_tab_group_editor(&gid);
        Ok(gid)
    }

    pub fn rename_tab_group(&mut self, group_id: &str, name: &str) -> Result<(), String> {
        let Some(group) = self.tab_groups.iter_mut().find(|g| g.id == group_id) else {
            return Err(format!("tab group {group_id} not found"));
        };
        let clean = if name.trim().is_empty() {
            "分组".to_string()
        } else {
            name.trim().to_string()
        };
        group.name = clean.clone();
        if self.group_editor_open && self.group_editor_id == group_id {
            self.group_editor_name_draft = clean;
        }
        self.publish_session_checkpoint(false);
        Ok(())
    }

    pub fn set_tab_group_color(&mut self, group_id: &str, color: &str) -> Result<(), String> {
        let Some(group) = self.tab_groups.iter_mut().find(|g| g.id == group_id) else {
            return Err(format!("tab group {group_id} not found"));
        };
        group.color = crate::page_tools::normalize_tab_group_color(color).to_string();
        self.publish_session_checkpoint(false);
        Ok(())
    }

    pub fn ungroup_tab_group(&mut self, group_id: &str) -> Result<usize, String> {
        if !self.tab_groups.iter().any(|g| g.id == group_id) {
            return Err(format!("tab group {group_id} not found"));
        }
        let mut count = 0usize;
        for tab in &mut self.tabs {
            if tab.group_id.as_deref() == Some(group_id) {
                tab.group_id = None;
                count += 1;
            }
        }
        self.tab_groups.retain(|g| g.id != group_id);
        if self.group_editor_open && self.group_editor_id == group_id {
            self.close_tab_group_editor();
        }
        self.publish_session_checkpoint(false);
        Ok(count)
    }

    pub fn close_tab_group(&mut self, group_id: &str) -> Result<usize, String> {
        if !self.tab_groups.iter().any(|g| g.id == group_id) {
            return Err(format!("tab group {group_id} not found"));
        }
        let member_ids: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| t.group_id.as_deref() == Some(group_id))
            .map(|t| t.id)
            .collect();
        let mut closed = 0usize;
        for id in member_ids {
            if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
                self.close_tab(idx)?;
                closed += 1;
            }
        }
        self.tab_groups.retain(|g| g.id != group_id);
        if self.group_editor_open && self.group_editor_id == group_id {
            self.close_tab_group_editor();
        }
        Ok(closed)
    }

    pub fn new_tab_in_group(&mut self, group_id: &str) -> Result<usize, String> {
        let Some(group) = self.tab_groups.iter_mut().find(|g| g.id == group_id) else {
            return Err(format!("tab group {group_id} not found"));
        };
        group.collapsed = false;
        let new_id = self.new_tab();
        let idx = self
            .tabs
            .iter()
            .position(|t| t.id == new_id)
            .unwrap_or(self.active);
        self.assign_tab_group(idx, Some(group_id.to_string()))?;
        Ok(self.tabs.iter().position(|t| t.id == new_id).unwrap_or(self.active))
    }

    pub fn toggle_tab_group_collapsed(&mut self, group_id: &str) -> Result<bool, String> {
        let Some(group) = self.tab_groups.iter_mut().find(|g| g.id == group_id) else {
            return Err(format!("tab group {group_id} not found"));
        };
        group.collapsed = !group.collapsed;
        let collapsed = group.collapsed;
        self.publish_session_checkpoint(false);
        Ok(collapsed)
    }

    // ── PLAN-078: Tab drag-to-reorder state machine ──

    pub fn dragging_tab_id(&self) -> Option<usize> {
        self.dragging_tab_id
    }

    pub fn start_tab_drag(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!("start tab drag refused: index {index} out of range"));
        }
        self.close_tab_menu();
        self.close_tab_group_editor();
        self.dragging_tab_id = Some(self.tabs[index].id);
        self.drag_origin_index = Some(index);
        self.drag_origin_group_id = Some(self.tabs[index].group_id.clone());
        Ok(())
    }

    pub fn hover_tab_drag(&mut self, target_index: usize) -> Result<bool, String> {
        let Some(drag_id) = self.dragging_tab_id else {
            return Ok(false);
        };
        let Some(from) = self.tabs.iter().position(|t| t.id == drag_id) else {
            self.dragging_tab_id = None;
            self.drag_origin_index = None;
            self.drag_origin_group_id = None;
            return Ok(false);
        };
        if target_index >= self.tabs.len() || from == target_index {
            return Ok(false);
        }
        let target_group = self.tabs[target_index].group_id.clone();
        let target_pinned = self.tabs[target_index].pinned;
        let old_group = self.tabs[from].group_id.clone();
        self.move_tab(from, target_index)?;
        let Some(new_pos) = self.tabs.iter().position(|t| t.id == drag_id) else {
            return Ok(false);
        };
        if !self.tabs[new_pos].pinned && !target_pinned {
            if let Some(tg) = target_group {
                self.tabs[new_pos].group_id = Some(tg);
            } else if let Some(og) = old_group.as_deref() {
                let others_in_old = self
                    .tabs
                    .iter()
                    .enumerate()
                    .any(|(i, t)| i != new_pos && t.group_id.as_deref() == Some(og));
                if others_in_old {
                    self.tabs[new_pos].group_id = None;
                }
            }
            self.prune_empty_tab_groups();
        }
        Ok(true)
    }

    pub fn finish_tab_drag(&mut self) -> bool {
        let was_dragging = self.dragging_tab_id.take().is_some();
        self.drag_origin_index = None;
        self.drag_origin_group_id = None;
        if was_dragging {
            self.publish_session_checkpoint(false);
        }
        was_dragging
    }

    pub fn cancel_tab_drag(&mut self) -> bool {
        let Some(drag_id) = self.dragging_tab_id.take() else {
            return false;
        };
        let origin_index = self.drag_origin_index.take();
        let origin_group = self.drag_origin_group_id.take();
        if let Some(cur) = self.tabs.iter().position(|t| t.id == drag_id) {
            if let Some(orig_gid) = origin_group {
                self.tabs[cur].group_id = orig_gid;
            }
            if let Some(orig_idx) = origin_index {
                let clamped = orig_idx.min(self.tabs.len().saturating_sub(1));
                let _ = self.move_tab(cur, clamped);
            }
        }
        true
    }

    // ── PLAN-078: Tab context menu & group editor popovers ──

    pub fn tab_menu_open(&self) -> bool {
        self.tab_menu_open
    }

    pub fn tab_menu_tab_index(&self) -> usize {
        self.tab_menu_tab_index.min(self.tabs.len().saturating_sub(1))
    }

    pub fn open_tab_menu(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!("open tab menu refused: index {index} out of range"));
        }
        self.close_menu();
        self.close_tab_search();
        self.close_tab_group_editor();
        self.tab_menu_tab_index = index;
        self.tab_menu_open = true;
        Ok(())
    }

    pub fn close_tab_menu(&mut self) {
        self.tab_menu_open = false;
    }

    pub fn group_editor_open(&self) -> bool {
        self.group_editor_open
    }

    pub fn group_editor_id(&self) -> &str {
        &self.group_editor_id
    }

    pub fn group_editor_name_draft(&self) -> &str {
        &self.group_editor_name_draft
    }

    pub fn open_tab_group_editor(&mut self, group_id: &str) -> Result<(), String> {
        let Some((gid, gname)) = self
            .tab_groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| (g.id.clone(), g.name.clone()))
        else {
            return Err(format!("tab group {group_id} not found"));
        };
        self.close_menu();
        self.close_tab_search();
        self.close_tab_menu();
        self.group_editor_id = gid;
        self.group_editor_name_draft = gname;
        self.group_editor_open = true;
        Ok(())
    }

    pub fn set_group_editor_name_draft(&mut self, draft: String) {
        self.group_editor_name_draft = draft;
    }

    pub fn save_tab_group_editor_name(&mut self) -> Result<(), String> {
        if !self.group_editor_open || self.group_editor_id.is_empty() {
            return Ok(());
        }
        let gid = self.group_editor_id.clone();
        let draft = self.group_editor_name_draft.clone();
        self.rename_tab_group(&gid, &draft)
    }

    pub fn close_tab_group_editor(&mut self) {
        self.group_editor_open = false;
        self.group_editor_id.clear();
        self.group_editor_name_draft.clear();
    }

    pub fn toggle_mute_tab(&mut self, index: usize) -> Result<bool, String> {
        if index >= self.tabs.len() {
            return Err(format!("mute tab refused: index {index} out of range"));
        }
        let muted = !self.tabs[index].muted;
        let tab_id = self.tabs[index].id;
        let is_wv = matches!(
            self.tabs[index].committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        self.tabs[index].muted = muted;
        #[cfg(windows)]
        if is_wv && self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SetMuted { tab_id, muted });
        }
        #[cfg(not(windows))]
        let _ = (tab_id, is_wv);
        Ok(muted)
    }

    pub fn in_reader_mode(&self) -> bool {
        self.active_tab().reader_source_url.is_some()
    }

    pub fn last_export_status(&self) -> &str {
        &self.last_export_status
    }

    pub fn enter_reader_mode(&mut self) -> Result<(), String> {
        match self.active_tab().committed.as_ref().map(|p| &p.target.kind) {
            Some(ShellAppKind::WebView) => {
                #[cfg(windows)]
                if self.webview_probe_enabled() {
                    let tab_id = self.active_tab().id;
                    self.webview_commands
                        .push(crate::webview_probe::WebViewCommand::ExtractReader { tab_id });
                    self.last_export_status = "正在提取阅读模式正文…".to_string();
                    return Ok(());
                }
                Err("WebView2 unavailable for reader extraction".to_string())
            }
            Some(ShellAppKind::WebDoc) => {
                self.last_export_status = "当前已是原生 AutoDown 视图".to_string();
                Ok(())
            }
            _ => Err("阅读模式仅支持网页页签".to_string()),
        }
    }

    pub fn apply_reader_html(
        &mut self,
        tab_id: usize,
        source_url: &str,
        raw_html: &str,
    ) -> Result<(), String> {
        let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return Err(format!("reader target tab {tab_id} not found"));
        };
        let article = crate::page_tools::extract_reader_autodown(source_url, raw_html);
        let page = WebDocPage {
            address: source_url.to_string(),
            canonical: source_url.to_string(),
            title: article.title.clone(),
            release: "reader-mode".to_string(),
            app_id: "autodown.reader".to_string(),
            body: article.autodown_body,
            sha256_hex: String::new(),
            base_dir: None,
            media_assets: Vec::new(),
        };
        let tab = &mut self.tabs[index];
        if let Some(committed) = tab.committed.as_mut() {
            committed.target.kind = ShellAppKind::WebDoc;
            committed.target.display = article.title;
            committed.target.canonical = source_url.to_string();
            committed.web = Some(page);
        } else {
            tab.committed = Some(CommittedPage {
                target: ResolvedTarget {
                    identity: "reader".to_string(),
                    display: article.title,
                    canonical: source_url.to_string(),
                    kind: ShellAppKind::WebDoc,
                    web: None,
                    add: None,
                },
                session: None,
                web: Some(page),
            });
        }
        tab.reader_source_url = Some(source_url.to_string());
        self.last_export_status = format!("已进入阅读模式（约 {} 词）", article.word_count);
        Ok(())
    }

    pub fn exit_reader_mode(&mut self) -> Result<(), String> {
        let Some(source_url) = self.tabs[self.active].reader_source_url.take() else {
            return Err("当前不在阅读模式".to_string());
        };
        let use_wv = source_url.starts_with("http://") || source_url.starts_with("https://");
        self.navigate_with_mode_and_webview(
            &source_url,
            NavMode::Refresh,
            None,
            use_wv.then_some(true),
        )
    }

    pub fn export_active_page(&mut self, output_path: &Path) -> Result<String, String> {
        let ext = output_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("md")
            .to_ascii_lowercase();
        let tab = self.active_tab();
        let title = tab.title().to_string();
        let source = tab.committed_address().unwrap_or("about:blank").to_string();

        if ext == "pdf"
            && matches!(
                tab.committed.as_ref().map(|p| &p.target.kind),
                Some(ShellAppKind::WebView)
            )
        {
            #[cfg(windows)]
            if self.webview_probe_enabled() {
                let tab_id = tab.id;
                let path_str = output_path.to_string_lossy().into_owned();
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::PrintToPdf {
                        tab_id,
                        output_path: path_str.clone(),
                    });
                self.last_export_status = format!("正在导出 PDF: {path_str}");
                return Ok(path_str);
            }
            return Err("PDF export requires active WebView2".to_string());
        }

        let body = if let Some(web) = tab.committed.as_ref().and_then(|p| p.web.as_ref()) {
            web.body.clone()
        } else if let Some(preview) = &tab.preview {
            preview.body.clone()
        } else if matches!(
            tab.committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::Node { .. })
        ) {
            auto_ui_runtime::ui::ace_node_desktop::current_session(|s| {
                s.texts
                    .iter()
                    .flat_map(|row| row.iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
        } else {
            return Err("当前页签无可导出文档内容".to_string());
        };

        let content = if ext == "html" || ext == "htm" {
            crate::page_tools::export_autodown_to_html(&title, &source, &body)
        } else {
            crate::page_tools::export_autodown_to_markdown(&title, &source, &body)
        };
        let bytes = crate::page_tools::write_export_file(output_path, content.as_bytes())
            .map_err(|e| e.to_string())?;
        let msg = format!("已导出 ({bytes} 字节): {}", output_path.display());
        self.last_export_status = msg.clone();
        Ok(msg)
    }

    pub fn export_active_page_default(&mut self) -> Result<PathBuf, String> {
        let is_wv = matches!(
            self.active_tab().committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        let ext = if is_wv { "pdf" } else { "md" };
        let fname = crate::page_tools::sanitize_export_filename(self.active_tab().title(), ext);
        let path = self.store.root().join("exports").join(fname);
        self.export_active_page(&path)?;
        Ok(path)
    }

    // ----- PLAN-027: Headless 视口、资源阻断与通用 CDP 桥接 -----

    pub fn with_headless(mut self, headless: bool) -> Self {
        self.headless = headless;
        self
    }

    pub fn is_headless(&self) -> bool {
        self.headless
    }

    pub fn viewport(&self) -> &crate::headless::HeadlessViewport {
        &self.viewport
    }

    pub fn set_viewport(&mut self, viewport: crate::headless::HeadlessViewport) {
        self.viewport = viewport;
    }

    pub fn resource_block(&self) -> &crate::headless::ResourceBlockPolicy {
        &self.resource_block
    }

    pub fn resource_stats(&self) -> &crate::headless::ResourceBlockStats {
        &self.resource_stats
    }

    pub fn set_resource_block(&mut self, policy: crate::headless::ResourceBlockPolicy) {
        self.resource_block = policy.clone();
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SetResourceBlockPolicy { policy });
        }
    }

    pub fn evaluate_resource_request(&mut self, url: &str, resource_type: &str) -> Option<&'static str> {
        self.resource_stats
            .evaluate(&self.resource_block, url, resource_type)
    }

    pub fn cdp_send_async(
        &mut self,
        tab_id: Option<usize>,
        method: &str,
        params: serde_json::Value,
    ) -> Result<u64, String> {
        if method.trim().is_empty() {
            return Err("cdp.send requires non-empty method".to_string());
        }
        let target_idx = match tab_id {
            Some(id) => self
                .tabs
                .iter()
                .position(|t| t.id == id)
                .ok_or_else(|| format!("tab_id {id} not found"))?,
            None => self.active,
        };
        let tab = &self.tabs[target_idx];
        let is_wv = matches!(
            tab.committed.as_ref().map(|p| &p.target.kind),
            Some(ShellAppKind::WebView)
        );
        if !is_wv {
            return Err(
                "cdp.send requires a WebView2 http(s):// tab; use native ADP domains for app:// and add://"
                    .to_string(),
            );
        }
        let req_id = self.cdp_next_req_id;
        self.cdp_next_req_id += 1;
        let tid = tab.id;
        let params_json = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::CdpSend {
                    request_id: req_id,
                    tab_id: tid,
                    method: method.to_string(),
                    params_json,
                });
        }
        #[cfg(not(windows))]
        let _ = (tid, params_json);
        Ok(req_id)
    }

    pub fn take_cdp_response(&mut self, request_id: u64) -> Option<crate::adp::CdpCallResult> {
        self.cdp_responses.remove(&request_id)
    }

    #[cfg(windows)]
    pub fn inject_cdp_response_for_test(
        &mut self,
        request_id: u64,
        tab_id: usize,
        ok: bool,
        result_json: String,
        error: String,
    ) {
        self.handle_webview_outcome(crate::webview_probe::WebViewOutcome::CdpResponse {
            request_id,
            tab_id,
            ok,
            result_json,
            error,
        });
    }

    pub fn navigate_to_webview_for_test(&mut self, url: &str) -> Result<(), String> {
        self.navigate_with_mode_and_webview(url, NavMode::New, None, Some(true))
    }

    pub fn commit_webview_for_test(&mut self, url: &str, title: &str) {
        let tab = &mut self.tabs[self.active];
        tab.pending = None;
        tab.webview_url = Some(url.to_string());
        tab.webview_title = Some(title.to_string());
        tab.committed = Some(CommittedPage {
            target: ResolvedTarget {
                identity: "webview".into(),
                display: title.to_string(),
                canonical: url.to_string(),
                kind: ShellAppKind::WebView,
                web: None,
                add: None,
            },
            session: None,
            web: None,
        });
    }

    fn navigate_with_mode(&mut self, input: &str, mode: NavMode) -> Result<(), String> {
        self.navigate_with_mode_and_webview(input, mode, None, None)
    }

    fn navigate_with_mode_and_webview(
        &mut self,
        input: &str,
        mode: NavMode,
        target_cursor: Option<usize>,
        webview_override: Option<bool>,
    ) -> Result<(), String> {
        let target = match resolve_address_with_webview(
            input,
            &self.apps,
            webview_override.unwrap_or_else(|| self.webview_probe_enabled()),
        ) {
            Ok(target) => target,
            Err(refusal) => {
                let message = refusal.0.clone();
                self.tabs[self.active].failure = Some(NavFailure {
                    address: input.trim().to_string(),
                    message: message.clone(),
                    generation: self.tabs[self.active].nav_generation,
                    is_crash: false,
                });
                self.log("navigate", input, format!("refused: {message}"));
                return Err(message);
            }
        };
        self.close_site_permissions();
        // 同页刷新语义：地址栏重复提交当前已提交地址 = 刷新（不加历史）。
        let same_as_committed = self.tabs[self.active]
            .committed
            .as_ref()
            .is_some_and(|page| page.target.canonical == target.canonical);
        let mode = if same_as_committed && mode == NavMode::New {
            NavMode::Refresh
        } else {
            mode
        };
        // 旧进行中请求整票失效（同页新请求使旧完成失效）；网络目标同时
        // 置位取消旗标（worker 在下一 chunk/跳中止并释放连接）。
        self.tabs[self.active].nav_generation += 1;
        let generation = self.tabs[self.active].nav_generation;
        if let Some(stale) = self.tabs[self.active].pending.take() {
            if let Some(cancel) = &stale.web {
                cancel.store(true, Ordering::Relaxed);
            }
            #[cfg(windows)]
            if stale.is_webview {
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::Stop {
                        tab_id: self.tabs[self.active].id,
                    });
            }
            drop(stale.ticket);
            self.nav_log.push(NavEvent {
                tick: self.tick_no,
                tab: self.tabs[self.active].id,
                generation,
                action: "navigate",
                address: stale.target.canonical.clone(),
                outcome: format!(
                    "superseded by new request (generation {} → {generation})",
                    stale.generation
                ),
            });
        }
        self.tabs[self.active].failure = None;
        self.tabs[self.active].failed_resources.clear();
        self.tabs[self.active].deferred_restore = None;
        self.tabs[self.active].webview_crashed = false;
        // 目录预览与导航互斥：任何新导航离开目录索引（含重开同页）。
        self.tabs[self.active].preview = None;
        self.tabs[self.active].preview_error = None;
        // 分段装载：guest 真实编译成票据；Gallery 仅元数据；网络目标交
        // worker（事件驱动完成——可更新所属后台页签）。
        let (ticket, web_cancel, is_webview) = match &target.kind {
            ShellAppKind::Node { .. } => match self
                .sessions
                .begin_open(session_key_of(&target.identity))
            {
                Ok(ticket) => {
                    // PLAN-1128：Todo 的首次导航才准备闭包；准备出的来源修订
                    // 必须与目录登记一致，否则拒载（不把新闭包装成旧版本）。
                    if target.identity == TODO_IDENTITY {
                        let expected = self
                            .catalog
                            .iter()
                            .find(|entry| entry.identity == TODO_IDENTITY)
                            .map(|entry| entry.revision.clone());
                        let found = self.sessions.todo_source_digest().map(str::to_string);
                        if expected.is_none() || found != expected {
                            drop(ticket);
                            let error = format!(
                                "source revision mismatch: catalog declares {} / prepared {}; \
                                 refusing to open {} as the registered revision",
                                expected.unwrap_or_else(|| "<unregistered>".into()),
                                found.unwrap_or_else(|| "<none>".into()),
                                target.canonical
                            );
                            self.tabs[self.active].failure = Some(NavFailure {
                                address: target.canonical.clone(),
                                message: error.clone(),
                                generation,
                                is_crash: false,
                            });
                            self.log("navigate", &target.canonical, format!("refused: {error}"));
                            self.errors
                                .push(format!("navigate {}: {error}", target.canonical));
                            return Err(error);
                        }
                    }
                    (Some(ticket), None, false)
                }
                Err(error) => {
                    self.tabs[self.active].failure = Some(NavFailure {
                        address: target.canonical.clone(),
                        message: error.clone(),
                        generation,
                        is_crash: false,
                    });
                    self.log("navigate", &target.canonical, format!("refused: {error}"));
                    self.errors
                        .push(format!("navigate {}: {error}", target.canonical));
                    return Err(error);
                }
            },
            ShellAppKind::Settings => {
                self.settings_section = Self::settings_section_from_address(&target.canonical)
                    .to_string();
                if self.settings_section == "proxy" {
                    self.proxy_panel_error.clear();
                    self.proxy_panel_status = self.proxy_manager.status_json().to_string();
                } else if self.settings_section == "extensions" {
                    self.extensions_panel_error.clear();
                }
                (None, None, false)
            }
            ShellAppKind::Gallery
            | ShellAppKind::Start
            | ShellAppKind::Blank
            | ShellAppKind::History
            | ShellAppKind::ApeToolTab { .. } => (None, None, false),
            ShellAppKind::WebDoc => {
                if let Some(add_addr) = target.add.clone() {
                    let worker = self
                        .add_worker
                        .get_or_insert_with(|| crate::add_doc::AddDocWorker::spawn(self.web_options.clone()));
                    let cancel = worker.start(self.tabs[self.active].id, generation, add_addr);
                    (None, Some(cancel), false)
                } else {
                    let address = target
                        .web
                        .clone()
                        .expect("web target carries a parsed address");
                    let worker = self
                        .web_worker
                        .get_or_insert_with(|| WebNavWorker::spawn(self.web_options.clone()));
                    let cancel = worker.start(self.tabs[self.active].id, generation, address);
                    (None, Some(cancel), false)
                }
            }
            ShellAppKind::WebView => {
                #[cfg(windows)]
                {
                    self.webview_commands.push(
                        crate::webview_probe::WebViewCommand::Navigate {
                            tab_id: self.tabs[self.active].id,
                            generation,
                            url: target.canonical.clone(),
                        },
                    );
                }
                (None, None, true)
            }
        };
        self.log(
            "navigate",
            &target.canonical,
            format!("staged (generation {generation}, mode {mode:?})"),
        );
        self.record_last_web_url(&target.canonical);
        self.tabs[self.active].pending = Some(PendingNav {
            generation,
            target,
            mode,
            target_cursor,
            ticket,
            web: web_cancel,
            is_webview,
            webview_streaming: false,
            visit: true,
        });
        self.address_editing = None;
        Ok(())
    }

    /// 挂载点提交（step 内调用；仅活动页签的进行中**本地**请求提交）。
    /// 网络请求不经此路径：由事件驱动完成（[`Self::drain_web_events`]，
    /// 可更新所属后台页签——PLAN-1119 §5）。
    fn commit_active_pending(&mut self) {
        if self.tabs[self.active]
            .pending
            .as_ref()
            .is_some_and(|p| p.web.is_some() || p.is_webview)
        {
            return;
        }
        let tab = &mut self.tabs[self.active];
        let Some(pending) = tab.pending.take() else {
            return;
        };
        let tab_id = tab.id;
        let generation = pending.generation;
        let mode = pending.mode;
        let visit = pending.visit;
        let target = pending.target.clone();
        if generation != tab.nav_generation {
            drop(pending.ticket);
            self.nav_log.push(NavEvent {
                tick: self.tick_no,
                tab: tab_id,
                generation,
                action: "commit",
                address: target.canonical.clone(),
                outcome: format!(
                    "stale completion dropped (ticket generation {generation} != current {}); \
                     committed page unchanged",
                    tab.nav_generation
                ),
            });
            return;
        }
        // 挂载：guest 先落位（权威容量复检），成功后才释放旧会话——失败
        // 保留已提交页面与原记录。
        let mounted_session = match pending.ticket {
            Some(ticket) => match self.sessions.mount_open(ticket) {
                Ok(session) => Some(session),
                Err(error) => {
                    self.tabs[self.active].failure = Some(NavFailure {
                        address: target.canonical.clone(),
                        message: error.clone(),
                        generation,
                        is_crash: false,
                    });
                    self.log("commit", &target.canonical, format!("refused: {error}"));
                    self.errors
                        .push(format!("commit {}: {error}", target.canonical));
                    return;
                }
            },
            None => None,
        };
        let old_session = self.tabs[self.active]
            .committed
            .take()
            .and_then(|page| page.session);
        if let Some(old) = old_session {
            if Some(old) != mounted_session {
                if let Err(error) = self.sessions.close_session(old) {
                    self.errors.push(format!("commit rotate: {error}"));
                }
            }
        }
        self.tabs[self.active].committed = Some(CommittedPage {
            target: target.clone(),
            session: mounted_session,
            web: None,
        });
        // 历史语义：New 且地址与游标记录不同 → 截断前进并追加；
        // Reopen → 提交时落位 target_cursor；Refresh 不动历史。
        let mut visit_record: Option<(&'static str, String, String)> = None;
        let tab = &mut self.tabs[self.active];
        tab.webview_segment_synced = false;
        if mode == NavMode::New {
            let current = tab.history.get(tab.cursor);
            if current.map(|e| e.address.as_str()) != Some(target.canonical.as_str()) {
                tab.history.truncate(tab.cursor + 1);
                tab.history.push(HistoryEntry {
                    address: target.canonical.clone(),
                    title: target.display.clone(),
                    route: HistoryRoute::App,
                });
                tab.cursor = tab.history.len() - 1;
                // PLAN-014：本地应用/Gallery 成功访问计入全局历史；
                // about:blank 与历史页本身不生成记录。
                if visit
                    && !matches!(
                        target.kind,
                        ShellAppKind::Start
                            | ShellAppKind::Blank
                            | ShellAppKind::History
                            | ShellAppKind::Settings
                            | ShellAppKind::ApeToolTab { .. }
                    )
                {
                    let display = if matches!(target.kind, ShellAppKind::Gallery) {
                        "gallery"
                    } else {
                        "app"
                    };
                    visit_record =
                        Some((display, target.display.clone(), target.canonical.clone()));
                }
            }
        } else if mode == NavMode::Reopen {
            if let Some(tc) = pending.target_cursor.filter(|&i| i < tab.history.len()) {
                tab.cursor = tc;
            }
            if let Some(entry) = tab.history.get_mut(tab.cursor) {
                entry.address = target.canonical.clone();
                entry.title = target.display.clone();
                entry.route = HistoryRoute::App;
            }
        }
        tab.failure = None;
        if matches!(target.kind, ShellAppKind::History) {
            self.history_clear_confirm = false;
            self.reload_history_view();
        }
        if let Some((display, record_title, record_address)) = visit_record {
            self.record_visit(HistoryRoute::App, display, &record_title, &record_address);
        }
        self.nav_log.push(NavEvent {
            tick: self.tick_no,
            tab: tab_id,
            generation,
            action: "commit",
            address: target.canonical.clone(),
            outcome: format!("committed (session {:?})", mounted_session),
        });
        self.mark_user_browsed_and_checkpoint();
    }

    /// 后退：游标前移；目标历史页未驻留（会话已释放/未持有）→ 按原地址
    /// 显式重开（不加历史）。失败保留游标与已提交页面。
    pub fn back(&mut self) -> Result<(), String> {
        self.step_cursor(-1)
    }

    /// 前进：游标后移（同 [`Self::back`] 语义）。
    pub fn forward(&mut self) -> Result<(), String> {
        self.step_cursor(1)
    }

    fn step_cursor(&mut self, delta: i32) -> Result<(), String> {
        let (history_len, cursor, committed_address, tab_id) = {
            let tab = &self.tabs[self.active];
            (
                tab.history.len(),
                tab.cursor,
                tab.committed_address().map(|s| s.to_string()),
                tab.id,
            )
        };
        let next = cursor as i64 + delta as i64;
        let action = if delta < 0 { "back" } else { "forward" };
        if next < 0 || next >= history_len as i64 {
            self.log(
                action,
                committed_address.as_deref().unwrap_or(""),
                "noop at history edge".into(),
            );
            return Ok(());
        }
        let next = next as usize;
        let entry = self.tabs[self.active].history[next].clone();
        #[cfg(windows)]
        if self.webview_probe_enabled()
            && entry.route == HistoryRoute::WebView
            && self.tabs[self.active]
                .committed
                .as_ref()
                .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView))
            && self.tabs[self.active].webview_segment_synced
            && ((delta < 0 && self.tabs[self.active].webview_can_go_back)
                || (delta > 0 && self.tabs[self.active].webview_can_go_forward))
        {
            if let Some(stale) = self.tabs[self.active].pending.take() {
                if let Some(cancel) = &stale.web {
                    cancel.store(true, Ordering::Relaxed);
                }
                drop(stale.ticket);
            }
            self.tabs[self.active].nav_generation += 1;
            let generation = self.tabs[self.active].nav_generation;
            let target = self.tabs[self.active]
                .committed
                .as_ref()
                .expect("committed WebView page")
                .target
                .clone();
            self.tabs[self.active].pending = Some(PendingNav {
                generation,
                target,
                mode: NavMode::Reopen,
                target_cursor: Some(next),
                ticket: None,
                web: None,
                is_webview: true,
                webview_streaming: false,
                visit: false,
            });
            self.tabs[self.active].failure = None;
            let cmd = if delta < 0 {
                crate::webview_probe::WebViewCommand::GoBack { tab_id, generation }
            } else {
                crate::webview_probe::WebViewCommand::GoForward { tab_id, generation }
            };
            self.webview_commands.push(cmd);
            self.log(action, &entry.address, format!("webview {action} (cursor {cursor} → {next})"));
            return Ok(());
        }
        if committed_address.as_deref() == Some(entry.address.as_str()) {
            self.tabs[self.active].cursor = next;
            self.log(
                action,
                &entry.address,
                "cursor moved (page retained)".into(),
            );
            Ok(())
        } else {
            let webview_override = match entry.route {
                HistoryRoute::WebView => Some(true),
                HistoryRoute::AutowebLegacy => Some(false),
                HistoryRoute::App | HistoryRoute::AddDoc => None,
            };
            let result = self.navigate_with_mode_and_webview(
                &entry.address,
                NavMode::Reopen,
                Some(next),
                webview_override,
            );
            if result.is_err() {
                self.log(
                    action,
                    &entry.address,
                    "reopen refused; cursor retained".into(),
                );
            }
            result
        }
    }

    /// 刷新当前目标：同地址重新装载（guest 新会话新代次、种子 0），不加
    /// 历史。空提交（无历史）具名拒。
    pub fn refresh(&mut self) -> Result<(), String> {
        let (address, webview_override) = {
            let tab = &self.tabs[self.active];
            let Some(page) = tab.committed.as_ref() else {
                let message = "refresh refused: no committed page".to_string();
                self.log("refresh", "", message.clone());
                return Err(message);
            };
            let ov = match page.target.kind {
                ShellAppKind::WebView => Some(true),
                ShellAppKind::WebDoc
                    if page.target.add.is_none()
                        && page
                            .web
                            .as_ref()
                            .is_some_and(|w| w.release == "https-handoff") =>
                {
                    Some(true)
                }
                ShellAppKind::WebDoc if page.target.add.is_none() => Some(false),
                _ => None,
            };
            (page.target.canonical.clone(), ov)
        };
        self.navigate_with_mode_and_webview(&address, NavMode::Refresh, None, webview_override)
    }

    /// 停止：使活动页签的进行中请求失效（票据 drop → 引擎释放；网络旗
    /// 标置位 → worker 中止），保留已提交页面与原历史记录。
    pub fn stop(&mut self) -> Result<(), String> {
        let committed_address = self.tabs[self.active]
            .committed_address()
            .map(|s| s.to_string());
        let pending = self.tabs[self.active].pending.take();
        let Some(pending) = pending else {
            self.log(
                "stop",
                committed_address.as_deref().unwrap_or(""),
                "noop without pending".into(),
            );
            return Ok(());
        };
        let address = pending.target.canonical.clone();
        let generation = pending.generation;
        if let Some(cancel) = &pending.web {
            cancel.store(true, Ordering::Relaxed);
        }
        #[cfg(windows)]
        if pending.is_webview {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::Stop {
                    tab_id: self.tabs[self.active].id,
                });
        }
        drop(pending.ticket);
        let tab = &mut self.tabs[self.active];
        tab.nav_generation += 1;
        let new_generation = tab.nav_generation;
        self.log(
            "stop",
            &address,
            format!("stopped (generation {generation} invalidated → {new_generation})"),
        );
        Ok(())
    }

    /// 重试最近一次失败请求（同一地址新代次；进程故障重试保持原历史游标）。
    pub fn retry_failed(&mut self) -> Result<(), String> {
        let failure = self.tabs[self.active]
            .failure
            .as_ref()
            .map(|f| (f.address.clone(), f.is_crash));
        match failure {
            Some((address, true)) => {
                self.tabs[self.active].webview_crashed = false;
                self.navigate_with_mode(&address, NavMode::Refresh)
            }
            Some((address, false)) => self.navigate(&address),
            None => {
                let message = "retry refused: no failed request".to_string();
                self.log("retry", "", message.clone());
                Err(message)
            }
        }
    }

    // ----- 地址栏 / 状态栏 -----

    /// 地址栏编辑（on_text）：编辑态只影响输入框显示，不触碰已提交来源。
    pub fn address_edited(&mut self, text: String) {
        self.address_editing = Some(text);
    }

    /// 地址栏提交（回车）：编辑文本走统一导航入口。
    pub fn submit_address(&mut self) -> Result<(), String> {
        match self.address_editing.clone() {
            Some(text) if !text.trim().is_empty() => self.navigate(&text),
            _ => {
                self.address_editing = None;
                Ok(())
            }
        }
    }

    /// 悬停合法目录链接 → 状态栏显示目标；退出恢复当前页状态。
    pub fn hover_in(&mut self, address: String) {
        self.hover_hint = Some(address);
    }

    pub fn hover_out(&mut self) {
        self.hover_hint = None;
    }

    pub fn request_address_focus(&mut self) {
        self.focus_epoch.fetch_add(1, Ordering::AcqRel);
        self.focus_address = true;
    }

    pub fn take_focus_request(&mut self) -> Option<FocusRequest> {
        if !self.focus_address {
            return None;
        }
        self.focus_address = false;
        let expected = self.focus_epoch.load(Ordering::Acquire);
        Some(
            FocusRequest::new(
                address_input_id(),
                Arc::clone(&self.focus_epoch),
                expected,
            )
            .with_select_all(),
        )
    }

    // ----- 菜单/工具/收藏栏 -----

    pub fn toggle_menu(&mut self, menu: ShellMenu) {
        self.open_menu = if self.open_menu == Some(menu) {
            None
        } else {
            crate::downloads::platform::set_panel_open(false);
            if let Some(panel) = self.downloads_override.as_mut() {
                panel.open = false;
            }
            Some(menu)
        };
    }

    pub fn close_menu(&mut self) {
        self.open_menu = None;
    }

    pub(crate) fn site_permissions_available(&self) -> bool {
        #[cfg(windows)]
        return self.webview_options.as_ref().is_some_and(|options| !options.desktop_mode);
        #[cfg(not(windows))]
        false
    }

    pub(crate) fn site_permission_panel(&self) -> bool {
        Self::tab_is_settings(self.active_tab()) && self.settings_section == "permissions"
    }

    pub(crate) fn site_permission_prompt(&self) -> Option<&crate::site_permissions::PermissionPrompt> {
        self.site_permission_prompt.as_ref().filter(|prompt| {
            !self.site_permission_panel() && prompt.tab_id == self.tabs[self.active].id
        })
    }

    pub(crate) fn site_permission_rules(&self) -> &[crate::site_permissions::SiteRule] {
        &self.site_permission_rules
    }

    pub(crate) fn site_permission_error(&self) -> &str {
        &self.site_permission_error
    }

    /// PLAN-017：工具栏下载按钮与快速面板的现状。
    pub fn downloads_panel(&self) -> crate::downloads::Panel {
        let panel = self
            .downloads_override
            .clone()
            .unwrap_or_else(crate::downloads::platform::snapshot);
        // The evidence is gathered on another thread, which cannot see the
        // UI thread's state: keep the last panel seen here.
        *self.downloads_seen.write().unwrap_or_else(|p| p.into_inner()) = panel.clone();
        panel
    }

    /// Test hook: drive `.at` toolbar button states and quick panel without a service.
    pub fn set_downloads_panel_for_test(&mut self, panel: Option<crate::downloads::Panel>) {
        self.downloads_override = panel;
    }

    /// PLAN-017：打开面板时立即读取任务列表，并把未读标记清掉。
    pub(crate) fn set_downloads_panel(&mut self, open: bool) {
        if open {
            self.close_menu();
        }
        if let Some(panel) = self.downloads_override.as_mut() {
            panel.open = open;
            if open {
                panel.unread = false;
            }
        }
        crate::downloads::platform::set_panel_open(open);
        if open {
            crate::downloads::platform::refresh();
        }
    }

    /// PLAN-017：对外壳上第 `index` 行的任务执行暂停、继续或取消。
    pub(crate) fn control_download(&mut self, index: usize, action: &str) {
        if let Some(task) = crate::downloads::platform::snapshot().tasks.get(index) {
            crate::downloads::platform::control(&task.task_id, action);
        }
    }

    /// PLAN-017：「在 AutoGet 中查看」：请桌面宿主启动或激发 AutoGet。
    pub(crate) fn open_download_center(&mut self) {
        if let Err(reason) = crate::downloads::platform::open_app("auto-get") {
            self.log("download-center", "auto-get", reason.to_owned());
        } else {
            self.log("download-center", "auto-get", "requested".to_owned());
        }
    }

    // ----- PLAN-019：浏览数据与隐私 -----

    pub(crate) fn browsing_data_available(&self) -> bool {
        self.site_permissions_available()
    }

    pub(crate) fn browsing_panel(&self) -> bool {
        Self::tab_is_settings(self.active_tab()) && self.settings_section == "privacy"
    }

    pub fn browsing_pending(&self) -> Option<&crate::browsing_data::ClearRequest> {
        self.browsing_pending.as_ref()
    }

    pub(crate) fn browsing_report(&self) -> Option<&crate::browsing_data::ClearReport> {
        self.browsing_report.as_ref()
    }

    pub(crate) fn browsing_error(&self) -> &str {
        &self.browsing_error
    }

    /// Test and diagnostic hook: names the site the panel acts on without a
    /// live page, so the scope rules can be checked on their own.
    pub fn set_browsing_site_for_test(&mut self, address: &str) {
        self.browsing_site = crate::browsing_data::SiteScope::parse(address);
        if self.browsing_site.is_none() {
            self.browsing_error = format!("{address} 不是网页站点");
        }
    }

    /// The commands queued for the engine, without consuming them.
    #[cfg(windows)]
    pub fn pending_webview_commands_for_test(&self) -> &[crate::webview_probe::WebViewCommand] {
        &self.webview_commands
    }

    /// The site the panel acts on: the active page's committed site.
    pub(crate) fn browsing_site(&self) -> Option<crate::browsing_data::SiteScope> {
        self.browsing_site.clone()
    }

    /// Opens the panel for the active page. A page that is no ordinary web
    /// site has no site data, which the panel says instead of guessing.
    ///
    /// These four entry points are what the shell's buttons and the tests
    /// drive; the engine path is the same for both.
    pub fn open_browsing_data(&mut self) {
        self.close_menu();
        #[cfg(windows)]
        if self.browsing_data_available() {
            let site = if Self::tab_is_settings(self.active_tab()) {
                self.browsing_site.clone()
            } else {
                self.active_tab()
                    .committed_address()
                    .and_then(crate::browsing_data::SiteScope::parse)
            };
            self.browsing_pending = None;
            self.browsing_report = None;
            self.browsing_error.clear();
            self.browsing_site = site;
            if self.browsing_site.is_none() {
                self.browsing_error = "当前页签不是网页，没有可管理的站点数据".to_owned();
            }
            self.open_settings_section("privacy");
        }
    }

    pub fn close_browsing_data(&mut self) {
        // A request that was never confirmed never reached the engine.
        self.browsing_pending = None;
        if self.browsing_panel() {
            self.close_settings_tab_if_active();
        }
    }

    /// Asks the user to confirm one category for the panel's site, or the
    /// profile cache. Nothing reaches the engine before the confirmation.
    pub fn request_browsing_clear(&mut self, kind: crate::browsing_data::DataKind) {
        // Without an open panel there is no site to hold the request to.
        if !self.browsing_panel() {
            self.browsing_error = "浏览数据面板未打开".to_owned();
            return;
        }
        self.browsing_error.clear();
        let scope = match (kind, self.browsing_site.clone()) {
            // The cache belongs to the whole profile; no site is implied.
            (crate::browsing_data::DataKind::DiskCache, _) => crate::browsing_data::ClearScope::Profile,
            (_, Some(site)) => crate::browsing_data::ClearScope::Site(site),
            (_, None) => {
                self.browsing_error = "没有可清除的站点".to_owned();
                return;
            }
        };
        self.browsing_next_id = self.browsing_next_id.wrapping_add(1).max(1);
        self.browsing_pending = Some(crate::browsing_data::ClearRequest {
            id: self.browsing_next_id,
            scope,
            kinds: vec![kind],
        });
    }

    pub fn cancel_browsing_clear(&mut self) {
        self.browsing_pending = None;
    }

    /// Confirms the pending operation: exactly one request per confirmation,
    /// bound to the site and category shown in the panel.
    pub fn confirm_browsing_clear(&mut self, id: i32) {
        #[cfg(not(windows))]
        let _ = id;
        #[cfg(windows)]
        {
            let Some(pending) = self.browsing_pending.as_ref().filter(|p| p.id == id).cloned() else {
                return;
            };
            // The page may have changed while the dialog was open.
            let still_same = match pending.scope.site() {
                None => true,
                Some(site) => self.browsing_site.as_ref() == Some(site),
            };
            if !still_same {
                self.browsing_pending = None;
                self.browsing_error = "页面已变化，操作已取消".to_owned();
                return;
            }
            self.browsing_pending = None;
            self.webview_commands.push(crate::webview_probe::WebViewCommand::ClearBrowsingData { request: pending });
        }
    }

    /// Records the engine's answer. A report for another request is ignored, so
    /// a late answer never lands on a newer operation.
    #[cfg(windows)]
    pub(crate) fn apply_browsing_report(&mut self, report: crate::browsing_data::ClearReport) {
        let known = self.browsing_report.as_ref().is_none_or(|current| report.id >= current.id);
        if known {
            self.browsing_report = Some(report);
        }
    }

    pub(crate) fn open_site_permissions(&mut self) {
        self.close_menu();
        #[cfg(windows)]
        if self.site_permissions_available() {
            self.read_site_permission_rules();
            self.open_settings_section("permissions");
        }
    }

    pub(crate) fn close_site_permissions(&mut self) {
        if self.site_permission_panel() {
            self.close_settings_tab_if_active();
        }
    }

    #[cfg(windows)]
    fn read_site_permission_rules(&mut self) {
        let Some(options) = &self.webview_options else { return };
        match crate::site_permissions::load(&options.profile_dir) {
            Ok(rules) => {
                self.site_permission_error.clear();
                self.site_permission_rules = rules;
            }
            Err(error) => {
                self.site_permission_rules.clear();
                self.site_permission_error = format!("无法读取站点权限：{error}");
            }
        }
    }

    pub(crate) fn revoke_site_permission(&mut self, origin: &str, kind: i32) {
        #[cfg(not(windows))]
        let _ = (origin, kind);
        #[cfg(windows)]
        if self.site_permission_panel() {
            let (Some(options), Some(rule)) = (
                self.webview_options.as_ref(),
                self.site_permission_rules.iter().find(|rule| {
                    rule.key.origin == origin && rule.key.kind.number() == kind
                }),
            ) else {
                return;
            };
            match crate::site_permissions::save(&options.profile_dir, &rule.key, None) {
                Ok(()) => self.read_site_permission_rules(),
                Err(error) => self.site_permission_error = format!("无法撤销站点权限：{error}"),
            }
        }
    }

    pub(crate) fn answer_site_permission(&mut self, id: i32, answer: crate::site_permissions::PermissionAnswer) {
        #[cfg(not(windows))]
        let _ = (id, answer);
        #[cfg(windows)]
        if self.site_permission_prompt().is_some_and(|prompt| prompt.id == id) {
            self.webview_commands.push(crate::webview_probe::WebViewCommand::AnswerSitePermission {
                id, answer,
            });
        }
    }

    pub fn toggle_favorites_bar(&mut self) {
        self.show_favorites_bar = !self.show_favorites_bar;
    }

    pub fn toggle_favorites_panel(&mut self) {
        self.favorites_panel_open = !self.favorites_panel_open;
    }

    /// 收藏当前页（`Ctrl+D`/菜单）：标题=显示名、规范地址、open_as="tab"
    /// （M0 冻结）；同地址去重（更新标题）。保存失败具名报告，盘上旧
    /// 有效写入保留。
    pub fn add_favorite(&mut self) -> Result<(), String> {
        let Some(page) = self.tabs[self.active].committed.clone() else {
            let message = "favorite refused: no committed page".to_string();
            self.log("favorite", "", message.clone());
            return Err(message);
        };
        let (route, title) = match page.target.kind {
            ShellAppKind::WebView => (
                Some(BookmarkRoute::WebView),
                self.tabs[self.active].title().to_string(),
            ),
            ShellAppKind::WebDoc
                if page
                    .web
                    .as_ref()
                    .is_some_and(|w| w.release == "https-handoff") =>
            {
                (Some(BookmarkRoute::WebView), page.target.display.clone())
            }
            ShellAppKind::WebDoc if page.target.add.is_some() => {
                (Some(BookmarkRoute::AddDoc), page.target.display.clone())
            }
            ShellAppKind::WebDoc => (
                Some(BookmarkRoute::AutowebLegacy),
                page.target.display.clone(),
            ),
            ShellAppKind::Node { .. } | ShellAppKind::Gallery => (None, page.target.display.clone()),
            ShellAppKind::Start => {
                let message = "favorite refused: cannot bookmark about:start".to_string();
                self.log("favorite", SHELL_ADDRESS_START, message.clone());
                return Err(message);
            }
            ShellAppKind::Blank => {
                let message = "favorite refused: cannot bookmark about:blank".to_string();
                self.log("favorite", SHELL_ADDRESS_BLANK, message.clone());
                return Err(message);
            }
            ShellAppKind::History => {
                let message = "favorite refused: cannot bookmark the history page".to_string();
                self.log("favorite", SHELL_ADDRESS_HISTORY, message.clone());
                return Err(message);
            }
            ShellAppKind::Settings => {
                let message = "favorite refused: cannot bookmark the settings page".to_string();
                self.log("favorite", SHELL_ADDRESS_SETTINGS, message.clone());
                return Err(message);
            }
            ShellAppKind::ApeToolTab { .. } => {
                let message = "favorite refused: cannot bookmark an APE tool tab".to_string();
                self.log("favorite", &page.target.canonical, message.clone());
                return Err(message);
            }
        };
        let bookmark = Bookmark {
            title,
            address: page.target.canonical.clone(),
            open_as: "tab".to_string(),
            route,
        };
        match self
            .bookmarks
            .iter()
            .position(|b| b.address == bookmark.address)
        {
            Some(index) => self.bookmarks[index] = bookmark,
            None => self.bookmarks.push(bookmark),
        }
        if let Err(error) = self.store.save(&self.bookmarks) {
            let message = format!("favorite save failed (disk keeps last valid write): {error}");
            self.errors.push(message.clone());
            self.log("favorite", "", message.clone());
            return Err(message);
        }
        let address = self.tabs[self.active]
            .committed_address()
            .map(|s| s.to_string());
        self.log(
            "favorite",
            address.as_deref().unwrap_or(""),
            format!("saved ({} bookmarks)", self.bookmarks.len()),
        );
        Ok(())
    }

    /// 删除收藏（索引序）；保存失败具名报告。
    pub fn remove_favorite(&mut self, index: usize) -> Result<(), String> {
        if index >= self.bookmarks.len() {
            let message = format!(
                "unfavorite refused: index {index} out of range ({} bookmarks)",
                self.bookmarks.len()
            );
            return Err(message);
        }
        self.bookmarks.remove(index);
        if let Err(error) = self.store.save(&self.bookmarks) {
            let message = format!("unfavorite save failed (disk keeps last valid write): {error}");
            self.errors.push(message.clone());
            return Err(message);
        }
        Ok(())
    }

    /// frame 业务按钮（活动页签 guest；真实 980 typed 队列注入）。
    pub fn click(&mut self, button: usize) -> Result<(), String> {
        let res = self.sessions.click(button);
        if res.is_ok() && !self.tabs.is_empty() {
            let _ = self.devtools_capture_state_snapshot(&format!("click#{button}"));
        }
        res
    }

    // ----- 受控步进（窗口 tick / CPU 测试同一边界） -----

    pub fn install_script(&mut self, script: Vec<(usize, ShellAction)>) {
        self.script = script;
        self.script_cursor_tick = 0;
        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
    }

    fn wait_action_satisfied(&self, action: &ShellAction) -> bool {
        match action {
            ShellAction::WebViewWait(substr) => {
                let tab = self.active_tab();
                if tab.pending.is_some() || tab.webview_crashed || tab.failure.is_some() {
                    return false;
                }
                if substr == "*" {
                    return tab.committed.is_some();
                }
                let addr = tab.committed_address().unwrap_or_default();
                let title = tab.title();
                addr.contains(substr.as_str()) || title.contains(substr.as_str())
            }
            ShellAction::WebViewWaitErr(substr) => {
                let tab = self.active_tab();
                if tab.pending.is_some() {
                    return false;
                }
                tab.failure
                    .as_ref()
                    .is_some_and(|f| substr == "*" || f.message.contains(substr.as_str()))
            }
            ShellAction::BrowsingWaitReport => self.browsing_report.is_some(),
            ShellAction::DownloadState(wanted) => {
                let state = crate::downloads::platform::last_task()
                    .and_then(|(_, known)| known)
                    .or_else(|| crate::downloads::platform::snapshot().tasks.first().map(|task| task.state.clone()));
                state.as_deref() == Some(wanted.as_str())
            }
            ShellAction::DownloadPopupWait(what) => {
                #[cfg(windows)]
                {
                    crate::webview_probe::downloads_popup_has(what)
                }
                #[cfg(not(windows))]
                {
                    let _ = what;
                    true
                }
            }
            ShellAction::DownloadWait { step, size } => {
                #[cfg(windows)]
                {
                    crate::downloads::journal_wait(
                        &crate::browser_shell::autoscape_config_root().unwrap_or_default(),
                        step,
                        *size,
                    )
                }
                #[cfg(not(windows))]
                {
                    let _ = (step, size);
                    true
                }
            }
            ShellAction::WebViewWaitEval(key) => {
                #[cfg(windows)]
                {
                    crate::webview_probe::script_result_exists(key)
                }
                #[cfg(not(windows))]
                {
                    let _ = key;
                    true
                }
            }
            _ => true,
        }
    }

    pub fn script_done(&self) -> bool {
        let waiting = self
            .script
            .iter()
            .any(|(t, a)| *t == self.script_cursor_tick && !self.wait_action_satisfied(a));
        !waiting && self.script.iter().all(|(t, _)| *t <= self.script_cursor_tick)
    }

    pub fn execute_script_action(&mut self, action: &ShellAction) -> Result<(), String> {
        match action {
            ShellAction::Navigate(input) => self.navigate(input),
            ShellAction::Back => self.back(),
            ShellAction::Forward => self.forward(),
            ShellAction::Refresh => self.refresh(),
            ShellAction::Stop => self.stop(),
            ShellAction::NewTab => {
                self.new_tab();
                Ok(())
            }
            ShellAction::SelectTab(index) => self.select_tab(*index),
            ShellAction::CloseTab(index) => self.close_tab(*index),
            ShellAction::Click(target) => self.click(*target),
            ShellAction::FavoriteAdd => self.add_favorite(),
            ShellAction::FavoriteDelete(index) => self.remove_favorite(*index),
            ShellAction::FavoriteOpen(index) => self.open_favorite(*index),
            ShellAction::BarOpen(text) => {
                self.address_edited(text.clone());
                self.submit_address()
            }
            ShellAction::ToggleBar => {
                self.toggle_favorites_bar();
                Ok(())
            }
            ShellAction::TogglePanel => {
                self.toggle_favorites_panel();
                Ok(())
            }
            ShellAction::HoverIn(address) => {
                self.hover_in(address.clone());
                Ok(())
            }
            ShellAction::HoverOut => {
                self.hover_out();
                Ok(())
            }
            ShellAction::CatalogFilter(text) => {
                self.set_catalog_filter(text.clone());
                Ok(())
            }
            ShellAction::PreviewTutorial(identity) => {
                self.open_preview(identity, PreviewKind::Tutorial)
            }
            ShellAction::PreviewSource(identity, index) => {
                self.open_preview(identity, PreviewKind::Source(*index))
            }
            ShellAction::ClosePreview => {
                self.close_preview();
                Ok(())
            }
            ShellAction::PackageInput {
                message,
                occurrence,
                text,
            } => self.package_input(message, *occurrence, text.clone()),
            ShellAction::WebViewWait(_)
            | ShellAction::WebViewWaitErr(_)
            | ShellAction::WebViewWaitEval(_) => Ok(()),
            ShellAction::WebViewEval { key, script } => {
                #[cfg(windows)]
                {
                    if self.webview_options.as_ref().is_some_and(|o| o.probe_mode) {
                        let tab_id = self.tabs[self.active].id;
                        let resolved = crate::webview_probe::preset_probe_script(script);
                        self.webview_commands.push(
                            crate::webview_probe::WebViewCommand::Eval {
                                tab_id,
                                key: key.clone(),
                                script: resolved,
                            },
                        );
                        return Ok(());
                    }
                }
                let msg = "webview probe eval refused outside --webview-probe".to_string();
                self.log("webview-eval", key, msg.clone());
                Err(msg)
            }
            ShellAction::WebViewClick(selector) => {
                #[cfg(windows)]
                {
                    if self.webview_options.as_ref().is_some_and(|o| o.probe_mode) {
                        let clicked = crate::downloads::platform::real_click(selector);
                        self.log("webview-click", selector, clicked.to_string());
                        return Ok(());
                    }
                }
                Err("webview click refused outside --webview-probe".to_string())
            }
            ShellAction::BrowsingOpen => {
                self.open_browsing_data();
                Ok(())
            }
            ShellAction::BrowsingClear(kind) => {
                // The panel is opened by `browsing:open`; a clear on a closed
                // panel is a named refusal, not an implicit open.
                if !self.browsing_panel() {
                    return Err("browsing data panel is not open".to_owned());
                }
                match crate::browsing_data::DataKind::from_command(kind) {
                    Some(kind) => {
                        self.request_browsing_clear(kind);
                        if let Some(id) = self.browsing_pending.as_ref().map(|p| p.id) {
                            self.confirm_browsing_clear(id);
                        }
                        Ok(())
                    }
                    None => Err(format!("browsing needs cookies|storage|cache: {kind}")),
                }
            }
            ShellAction::BrowsingCancel => {
                self.cancel_browsing_clear();
                Ok(())
            }
            ShellAction::BrowsingWaitReport => Ok(()),
            ShellAction::DownloadWait { .. } => Ok(()),
            ShellAction::DownloadState(_) => Ok(()),
            ShellAction::DownloadsPanel(open) => {
                self.set_downloads_panel(*open);
                Ok(())
            }
            ShellAction::DownloadControl { index, action } => {
                self.control_download(*index, action);
                Ok(())
            }
            ShellAction::DownloadControlLast(action) => {
                crate::downloads::platform::control_last(action);
                Ok(())
            }
            ShellAction::DownloadPopupWait(_) => Ok(()),
            ShellAction::DownloadPopupClick(what) => {
                #[cfg(windows)]
                if !crate::webview_probe::click_downloads_popup(what) {
                    return Err(format!("downloads popup target not available: {what}"));
                }
                #[cfg(not(windows))]
                let _ = what;
                Ok(())
            }
            ShellAction::DownloadCenter => {
                self.open_download_center();
                Ok(())
            }
            ShellAction::FocusAddressBar => {
                #[cfg(windows)]
                if self.webview_probe_enabled() {
                    self.webview_commands
                        .push(crate::webview_probe::WebViewCommand::FocusAddressBar);
                }
                self.request_address_focus();
                Ok(())
            }
            ShellAction::FocusWebView => {
                #[cfg(windows)]
                if self.webview_probe_enabled() {
                    let tab_id = self.tabs[self.active].id;
                    self.webview_commands
                        .push(crate::webview_probe::WebViewCommand::FocusWebView { tab_id });
                }
                Ok(())
            }
            ShellAction::ToggleWindowMenu => {
                self.toggle_menu(ShellMenu::Window);
                Ok(())
            }
            ShellAction::ResizeWindow { width, height } => {
                #[cfg(windows)]
                if self.webview_probe_enabled() {
                    self.webview_commands.push(
                        crate::webview_probe::WebViewCommand::ResizeWindow {
                            width: *width,
                            height: *height,
                        },
                    );
                }
                Ok(())
            }
            ShellAction::RestoreSession => self.restore_session(),
            ShellAction::DismissSessionRecovery => self.dismiss_session_recovery(),
            ShellAction::RetryFailed => self.retry_failed(),
            ShellAction::WebViewCrashRenderer => {
                #[cfg(windows)]
                if self.webview_options.as_ref().is_some_and(|o| o.probe_mode) {
                    let tab_id = self.tabs[self.active].id;
                    self.webview_commands.push(
                        crate::webview_probe::WebViewCommand::CrashRenderer { tab_id },
                    );
                    return Ok(());
                }
                Err("webview crash simulation refused outside --webview-probe".to_string())
            }
            ShellAction::WebViewCrashGpu => {
                #[cfg(windows)]
                if self.webview_options.as_ref().is_some_and(|o| o.probe_mode) {
                    self.webview_commands
                        .push(crate::webview_probe::WebViewCommand::CrashGpu);
                    return Ok(());
                }
                Err("webview crash simulation refused outside --webview-probe".to_string())
            }
            ShellAction::WebViewCrashBrowser => {
                #[cfg(windows)]
                if self.webview_options.as_ref().is_some_and(|o| o.probe_mode) {
                    self.webview_commands
                        .push(crate::webview_probe::WebViewCommand::CrashBrowser);
                    return Ok(());
                }
                Err("webview crash simulation refused outside --webview-probe".to_string())
            }
            ShellAction::ReopenClosedTab => self.reopen_closed_tab().map(|_| ()),
            ShellAction::FindOpen(q) => {
                self.set_find_query(q);
                Ok(())
            }
            ShellAction::FindNext => {
                self.find_next();
                Ok(())
            }
            ShellAction::FindPrev => {
                self.find_prev();
                Ok(())
            }
            ShellAction::FindClose => {
                self.close_find();
                Ok(())
            }
            ShellAction::ZoomIn => {
                let _ = self.zoom_in();
                Ok(())
            }
            ShellAction::ZoomOut => {
                let _ = self.zoom_out();
                Ok(())
            }
            ShellAction::ZoomReset => {
                let _ = self.zoom_reset();
                Ok(())
            }
            ShellAction::OpenDevTools => self.open_devtools_entry().map(|_| ()),
            ShellAction::OpenProxyPanel => {
                self.open_proxy_panel();
                Ok(())
            }
            ShellAction::OpenExtensionsPanel => {
                self.open_extensions_panel();
                Ok(())
            }
            ShellAction::PinActiveTab => self.toggle_pin_tab(self.active).map(|_| ()),
            ShellAction::MuteActiveTab => self.toggle_mute_tab(self.active).map(|_| ()),
            ShellAction::EnterReaderMode => self.enter_reader_mode(),
            ShellAction::ExportPage(path) => self.export_active_page(Path::new(path)).map(|_| ()),
            ShellAction::ExportBookmarksHtml(path) => {
                self.export_bookmarks_html(Path::new(path)).map(|_| ())
            }
        }
    }

    /// 网络完成事件裁决（step 内 drain）：按 `tab_id` 找页签、按代次判
    /// 新鲜度；成功在内容可呈现时一次提交（地址/标题/历史/视口/状态），
    /// 失败具名记录且已提交页面不动。切页签后有效结果仅更新所属页签。
    fn drain_web_events(&mut self) {
        while let Some(auto_ui_runtime::ui::autoweb_nav::WebNavEvent::Outcome {
            tab_id,
            generation,
            address,
            result,
        }) = self.web_worker.as_mut().and_then(|w| w.try_recv_event())
        {
            let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) else {
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: tab_id,
                    generation,
                    action: "web-commit",
                    address,
                    outcome: "late completion dropped (tab already closed)".to_string(),
                });
                continue;
            };
            let (current_generation, has_web) = {
                let tab = &self.tabs[index];
                (
                    tab.nav_generation,
                    tab.pending.as_ref().is_some_and(|p| p.web.is_some()),
                )
            };
            // pending 缺席（停止/关页后）或代次不匹配（已被更新请求抢占，
            // pending 属于新请求须保留）→ 迟到完成整票丢弃。
            let fresh = has_web
                && self.tabs[index]
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.generation == generation);
            if !fresh {
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: tab_id,
                    generation,
                    action: "web-commit",
                    address: address.clone(),
                    outcome: format!(
                        "stale completion dropped (generation {generation} vs current \
                         {current_generation}); committed page unchanged"
                    ),
                });
                continue;
            }
            let pending = self.tabs[index]
                .pending
                .take()
                .expect("fresh implies pending");
            let mode = pending.mode;
            let visit = pending.visit;
            let target = pending.target.clone();
            match result {
                Ok(outcome) => {
                    // 网络文档替换任何旧 guest（先释放旧会话再落位）。
                    let old_session = self.tabs[index]
                        .committed
                        .take()
                        .and_then(|page| page.session);
                    if let Some(old) = old_session {
                        if let Err(error) = self.sessions.close_session(old) {
                            self.errors.push(format!("web-commit rotate: {error}"));
                        }
                    }
                    let title = outcome.title.clone();
                    let page = WebDocPage {
                        address: pending.target.canonical.clone(),
                        canonical: outcome.canonical_url.clone(),
                        title: outcome.title,
                        release: outcome.release,
                        app_id: outcome.app_id,
                        body: outcome.document,
                        sha256_hex: outcome.document_sha256_hex,
                        base_dir: None,
                        media_assets: Vec::new(),
                    };
                    self.tabs[index].committed = Some(CommittedPage {
                        target: target.clone(),
                        session: None,
                        web: Some(page),
                    });
                    let mut visit_record: Option<(&'static str, String, String, HistoryRoute)> =
                        None;
                    let tab = &mut self.tabs[index];
                    tab.webview_segment_synced = false;
                    let route = if target.add.is_some() {
                        HistoryRoute::AddDoc
                    } else {
                        HistoryRoute::AutowebLegacy
                    };
                    if mode == NavMode::New {
                        let current = tab.history.get(tab.cursor);
                        if current.map(|e| e.address.as_str()) != Some(target.canonical.as_str()) {
                            tab.history.truncate(tab.cursor + 1);
                            // PLAN-014：`add://`/AutoWeb 文档成功访问计入全局历史。
                            if visit {
                                visit_record = Some((
                                    if target.add.is_some() { "adddoc" } else { "webdoc" },
                                    title.clone(),
                                    target.canonical.clone(),
                                    route,
                                ));
                            }
                            tab.history.push(HistoryEntry {
                                address: target.canonical.clone(),
                                title,
                                route,
                            });
                            tab.cursor = tab.history.len() - 1;
                        }
                    } else if mode == NavMode::Reopen {
                        if let Some(tc) = pending.target_cursor.filter(|&i| i < tab.history.len()) {
                            tab.cursor = tc;
                        }
                        if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.address = target.canonical.clone();
                            entry.title = title;
                            entry.route = route;
                        }
                    } else if let Some(entry) = tab.history.get_mut(tab.cursor) {
                        entry.address = target.canonical.clone();
                        entry.title = title;
                        entry.route = route;
                    }
                    tab.failure = None;
                    if let Some((display, record_title, record_address, record_route)) =
                        visit_record
                    {
                        self.record_visit(record_route, display, &record_title, &record_address);
                    }
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "web-commit",
                        address: address.clone(),
                        outcome: format!(
                            "committed (web document, {} request(s), cache_reused={})",
                            outcome.request_count, outcome.cache_reused
                        ),
                    });
                    self.mark_user_browsed_and_checkpoint();
                }
                Err(message) => {
                    self.tabs[index].failure = Some(NavFailure {
                        address: address.clone(),
                        message: message.clone(),
                        generation,
                        is_crash: false,
                    });
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "web-commit",
                        address: address.clone(),
                        outcome: format!("refused: {message}"),
                    });
                }
            }
        }
    }

    /// PLAN-006：`add://` 直读 AutoDown 完成事件裁决。
    fn drain_add_events(&mut self) {
        while let Some(crate::add_doc::AddDocEvent::Outcome {
            tab_id,
            generation,
            address,
            result,
        }) = self.add_worker.as_mut().and_then(|w| w.try_recv_event())
        {
            let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) else {
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: tab_id,
                    generation,
                    action: "add-commit",
                    address,
                    outcome: "late completion dropped (tab already closed)".to_string(),
                });
                continue;
            };
            let (current_generation, has_web) = {
                let tab = &self.tabs[index];
                (
                    tab.nav_generation,
                    tab.pending.as_ref().is_some_and(|p| p.web.is_some()),
                )
            };
            let fresh = has_web
                && self.tabs[index]
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.generation == generation);
            if !fresh {
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: tab_id,
                    generation,
                    action: "add-commit",
                    address: address.clone(),
                    outcome: format!(
                        "stale completion dropped (generation {generation} vs current \
                         {current_generation}); committed page unchanged"
                    ),
                });
                continue;
            }
            let pending = self.tabs[index]
                .pending
                .take()
                .expect("fresh implies pending");
            let mode = pending.mode;
            let visit = pending.visit;
            let mut target = pending.target.clone();
            match result {
                Ok(outcome) => {
                    let old_session = self.tabs[index]
                        .committed
                        .take()
                        .and_then(|page| page.session);
                    if let Some(old) = old_session {
                        if let Err(error) = self.sessions.close_session(old) {
                            self.errors.push(format!("add-commit rotate: {error}"));
                        }
                    }
                    let title = outcome.title.clone();
                    target.display = title.clone();
                    let page = WebDocPage {
                        address: target.canonical.clone(),
                        canonical: outcome.canonical_url.clone(),
                        title: outcome.title,
                        release: "direct-add".to_string(),
                        app_id: "autodown.document".to_string(),
                        body: outcome.document,
                        sha256_hex: outcome.document_sha256_hex,
                        base_dir: None,
                        media_assets: Vec::new(),
                    };
                    self.tabs[index].committed = Some(CommittedPage {
                        target: target.clone(),
                        session: None,
                        web: Some(page),
                    });
                    let mut visit_record: Option<(&'static str, String, String, HistoryRoute)> =
                        None;
                    let tab = &mut self.tabs[index];
                    tab.webview_segment_synced = false;
                    let route = if target.add.is_some() {
                        HistoryRoute::AddDoc
                    } else {
                        HistoryRoute::AutowebLegacy
                    };
                    if mode == NavMode::New {
                        let current = tab.history.get(tab.cursor);
                        if current.map(|e| e.address.as_str()) != Some(target.canonical.as_str()) {
                            tab.history.truncate(tab.cursor + 1);
                            // PLAN-014：`add://`/AutoWeb 文档成功访问计入全局历史。
                            if visit {
                                visit_record = Some((
                                    if target.add.is_some() { "adddoc" } else { "webdoc" },
                                    title.clone(),
                                    target.canonical.clone(),
                                    route,
                                ));
                            }
                            tab.history.push(HistoryEntry {
                                address: target.canonical.clone(),
                                title,
                                route,
                            });
                            tab.cursor = tab.history.len() - 1;
                        }
                    } else if mode == NavMode::Reopen {
                        if let Some(tc) = pending.target_cursor.filter(|&i| i < tab.history.len()) {
                            tab.cursor = tc;
                        }
                        if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.address = target.canonical.clone();
                            entry.title = title;
                            entry.route = route;
                        }
                    } else if let Some(entry) = tab.history.get_mut(tab.cursor) {
                        entry.address = target.canonical.clone();
                        entry.title = title;
                        entry.route = route;
                    }
                    tab.failure = None;
                    if let Some((display, record_title, record_address, record_route)) =
                        visit_record
                    {
                        self.record_visit(record_route, display, &record_title, &record_address);
                    }
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "add-commit",
                        address: address.clone(),
                        outcome: format!(
                            "committed (add autodown, {} request(s), cache_reused={}, vary_accept={})",
                            outcome.request_count, outcome.cache_reused, outcome.vary_accept
                        ),
                    });
                    self.mark_user_browsed_and_checkpoint();
                }
                Err(message) => {
                    self.tabs[index].failure = Some(NavFailure {
                        address: address.clone(),
                        message: message.clone(),
                        generation,
                        is_crash: false,
                    });
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "add-commit",
                        address: address.clone(),
                        outcome: format!("refused: {message}"),
                    });
                }
            }
        }
    }

    /// 受控步进：到期脚本 → 网络完成事件裁决 → 活动页签进行中本地导航的
    /// 挂载提交 → 会话层步进（AV poll → 真实 handler → 差量 apply；
    /// Clock 到期校时）。
    pub fn step(&mut self) -> StepOutcome {
        self.step_with_script(|h, action| h.execute_script_action(action))
    }

    pub fn step_with_script(
        &mut self,
        mut on_action: impl FnMut(&mut Self, &ShellAction) -> Result<(), String>,
    ) -> StepOutcome {
        self.tick_no += 1;
        let waiting_at_current = self
            .script
            .iter()
            .any(|(t, a)| *t == self.script_cursor_tick && !self.wait_action_satisfied(a));
        if !waiting_at_current {
            self.script_cursor_tick += 1;
            let due: Vec<ShellAction> = self
                .script
                .iter()
                .filter(|(t, _)| *t == self.script_cursor_tick)
                .map(|(_, a)| a.clone())
                .collect();
            for action in due {
                if let Err(error) = on_action(self, &action) {
                    self.errors.push(format!("script {action:?}: {error}"));
                }
            }
        }
        self.drain_web_events();
        self.drain_add_events();
        self.poll_ape_updates();
        #[cfg(windows)]
        {
            let narrow =
                auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
            self.sync_webview_probe(narrow);
        }
        self.commit_active_pending();
        self.flush_history(false);
        let outcome = self.sessions.step_selected();
        // 脚本收口（PLAN-1128）：要求关窗时在主线程执行一次真实 close_all，
        // 记录资源终态；重复 tick 不再执行。
        if self.shutdown_requested && self.shutdown_result.is_none() {
            self.shutdown_result = Some(self.close_all());
        }
        outcome
    }

    /// PLAN-056: Returns whether `tab` should currently display the WebView2 viewport
    /// (either already committed as `WebView`, or actively streaming after `ContentLoading`).
    pub fn tab_is_webview_visible(&self, tab: &ShellTab) -> bool {
        let committed_wv = tab
            .committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView));
        let streaming_wv = tab
            .pending
            .as_ref()
            .is_some_and(|p| p.is_webview && p.webview_streaming);
        (committed_wv || streaming_wv)
            && tab.preview.is_none()
            && !tab.webview_crashed
            && !self.site_permission_panel()
    }

    /// PLAN-062: True when running inside the AutoOS virtual desktop compositor.
    pub fn is_desktop_mode(&self) -> bool {
        #[cfg(windows)]
        {
            self.webview_options
                .as_ref()
                .is_some_and(|o| o.enabled && o.desktop_mode)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// PLAN-062: True when `tab` should render via `live-surface://` in desktop mode.
    pub fn is_desktop_webview_tab(&self, tab: &ShellTab) -> bool {
        self.is_desktop_mode() && self.tab_is_webview_visible(tab)
    }

    fn has_desktop_blocking_overlay(&self) -> bool {
        self.open_menu.is_some()
            || self.tab_search_open
            || self.tab_menu_open
            || self.group_editor_open
            || self.palette_open
            || self.task_manager_open
            || self.devtools_panel_open
            || self.downloads_panel().open
            || self.site_permission_panel()
            || self.favorites_panel_open
            || self.find_state.open
            || self.login_prompt_visible
            || self.pending_credential_save_for_active_tab().is_some()
            || self.clipper_panel_open
            || self.vault_panel_open
            || self.omega_popup_open
            || self.copilot_open
            || Self::tab_is_history(self.active_tab())
            || Self::tab_is_settings(self.active_tab())
    }

    /// PLAN-062: Logical DIP bounds `[left, top, right, bottom]` of the desktop WebView area.
    pub fn desktop_webview_content_rect(&self, narrow: bool) -> [f32; 4] {
        #[cfg(windows)]
        {
            let active_tab = self.active_tab();
            let active_is_webview = self.tab_is_webview_visible(active_tab);
            let right_sidebar_dip: f32 = if self.clipper_panel_open {
                388.0
            } else if self.vault_panel_open || self.omega_popup_open {
                368.0
            } else if self.copilot_open {
                328.0
            } else if self.favorites_panel_open {
                224.0
            } else {
                0.0
            };
            let layout = crate::webview_probe::WebViewLayout {
                active_tab_id: active_tab.id,
                active_is_webview,
                permission_tab: None,
                narrow,
                show_favorites_bar: self.effective_favorites_bar_visible()
                    && !self.fullscreen_active,
                favorites_panel_open: self.favorites_panel_open && !self.fullscreen_active,
                open_menu: self.open_menu.is_some(),
                find_open: self.find_state.open,
                has_failure_banner: active_tab.failure.is_some() && !self.fullscreen_active,
                has_pending_banner: active_tab.pending.is_some()
                    && !active_is_webview
                    && !self.fullscreen_active,
                has_vault_banner: self.pending_credential_save_for_active_tab().is_some()
                    && !self.fullscreen_active,
                tab_strip_drag_left_dip: self.estimate_tab_strip_drag_left_dip(narrow),
                split_active: false,
                split_primary_tab_id: None,
                split_secondary_tab_id: None,
                split_primary_is_webview: false,
                split_secondary_is_webview: false,
                split_ratio: self.split_view.ratio,
                fullscreen_active: self.fullscreen_active,
                right_sidebar_dip,
                modal_overlay_open: self.tab_search_open
                    || self.tab_menu_open
                    || self.group_editor_open
                    || self.palette_open
                    || self.task_manager_open
                    || self.devtools_panel_open,
            };
            let r = crate::webview_probe::compute_bounds_from_client(
                self.desktop_viewport.0.round().max(64.0) as i32,
                self.desktop_viewport.1.round().max(64.0) as i32,
                1.0,
                &layout,
            );
            [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32]
        }
        #[cfg(not(windows))]
        {
            let _ = narrow;
            [0.0, 0.0, self.desktop_viewport.0, self.desktop_viewport.1]
        }
    }

    pub fn on_desktop_visibility(&mut self, visible: bool) -> bool {
        if self.desktop_visible == visible {
            return false;
        }
        self.desktop_visible = visible;
        if !visible {
            self.desktop_webview_focused = false;
            self.desktop_webview_ime_rect = None;
        }
        #[cfg(windows)]
        if self.is_desktop_mode() {
            self.webview_commands
                .push(crate::webview_probe::WebViewCommand::SetDesktopVisible { visible });
        }
        true
    }

    pub fn on_desktop_scale(&mut self, scale: f32) -> bool {
        if !scale.is_finite() || scale <= 0.0 || (self.desktop_scale - scale).abs() < 0.001 {
            return false;
        }
        self.desktop_scale = scale;
        #[cfg(windows)]
        if self.is_desktop_mode() {
            self.webview_commands.push(
                crate::webview_probe::WebViewCommand::SetDesktopViewport {
                    width: self.desktop_viewport.0,
                    height: self.desktop_viewport.1,
                    scale,
                },
            );
        }
        true
    }

    pub fn on_desktop_viewport_size(&mut self, width: f32, height: f32) -> bool {
        if !width.is_finite() || !height.is_finite() || width < 64.0 || height < 64.0 {
            return false;
        }
        let changed = (self.desktop_viewport.0 - width).abs() > 0.5
            || (self.desktop_viewport.1 - height).abs() > 0.5;
        if !changed {
            return false;
        }
        self.desktop_viewport = (width, height);
        #[cfg(windows)]
        if self.is_desktop_mode() {
            self.webview_commands.push(
                crate::webview_probe::WebViewCommand::SetDesktopViewport {
                    width,
                    height,
                    scale: self.desktop_scale,
                },
            );
        }
        true
    }

    pub fn desktop_ime_request(
        &self,
        narrow: bool,
    ) -> Option<auto_ui_runtime::ui::desktop_protocol::message::ImeReq> {
        if !self.is_desktop_mode()
            || !self.desktop_webview_focused
            || !self.desktop_visible
            || self.has_desktop_blocking_overlay()
            || !self.tab_is_webview_visible(self.active_tab())
        {
            return None;
        }
        let r = self.desktop_webview_ime_rect?;
        let cr = self.desktop_webview_content_rect(narrow);
        Some(auto_ui_runtime::ui::desktop_protocol::message::ImeReq {
            cursor: auto_ui_runtime::ui::desktop_protocol::message::WRect::new(
                cr[0] + r[0],
                cr[1] + r[1],
                r[2],
                r[3],
            ),
            purpose: 0,
        })
    }

    fn is_desktop_chrome_shortcut(vk: u32, modifiers: u8) -> bool {
        let ctrl = modifiers & 2 != 0;
        let alt = modifiers & 4 != 0;
        let shift = modifiers & 1 != 0;
        if ctrl && !alt {
            // Keep Ctrl+A/C/V/X/Z/Y inside the webpage.
            if matches!(
                vk,
                0x4C // L
                    | 0x54 // T
                    | 0x57 // W
                    | 0x48 // H
                    | 0x4A // J
                    | 0x46 // F
                    | 0x52 // R
                    | 0x4E // N
                    | 0x09 // Tab
                    | 0x73 // F4
                    | 0x74 // F5
                    | 0x31..=0x39 // 1..9
            ) {
                return true;
            }
            if shift && matches!(vk, 0x41 | 0x42 | 0x49 | 0x52) {
                return true;
            }
        }
        if alt && !ctrl && matches!(vk, 0x25 | 0x27 | 0x24 | 0x44) {
            return true;
        }
        matches!(vk, 0x74 | 0x75 | 0x7A | 0x7B) // F5, F6, F11, F12
    }

    pub fn handle_desktop_raw_input(
        &mut self,
        input: &auto_ui_runtime::ui::desktop_protocol::message::InputMsg,
        narrow: bool,
    ) -> bool {
        #[cfg(not(windows))]
        {
            let _ = (input, narrow);
            return false;
        }
        #[cfg(windows)]
        {
            use auto_ui_runtime::ui::desktop_protocol::message::{InputMsg, MouseButton};
            use crate::webview_probe::{DesktopWebInput, WebViewCommand};
            if !self.is_desktop_mode() || !self.desktop_visible {
                return false;
            }
            let active_tab_id = self.active_tab().id;
            let active_is_wv = self.tab_is_webview_visible(self.active_tab());
            if !active_is_wv || self.has_desktop_blocking_overlay() {
                if matches!(input, InputMsg::PointerPressed { .. }) {
                    self.desktop_webview_focused = false;
                    self.desktop_webview_ime_rect = None;
                }
                return false;
            }
            let rect = self.desktop_webview_content_rect(narrow);
            let inside = |x: f32, y: f32| {
                x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
            };
            let btn_name = |b: &MouseButton| match b {
                MouseButton::Right => "right",
                MouseButton::Middle => "middle",
                _ => "left",
            };
            match input {
                InputMsg::PointerMoved { x, y, .. } => {
                    self.desktop_cursor_xy = (*x, *y);
                    if inside(*x, *y) {
                        self.webview_commands.push(WebViewCommand::DesktopInput {
                            tab_id: active_tab_id,
                            event: DesktopWebInput::MouseMove {
                                x: (*x - rect[0]) as f64,
                                y: (*y - rect[1]) as f64,
                                modifiers: 0,
                            },
                        });
                        return true;
                    }
                    false
                }
                InputMsg::PointerPressed {
                    x,
                    y,
                    button,
                    modifiers,
                    ..
                } => {
                    self.desktop_cursor_xy = (*x, *y);
                    if inside(*x, *y) {
                        self.desktop_webview_focused = true;
                        self.focus_address = false;
                        self.webview_commands.push(WebViewCommand::DesktopInput {
                            tab_id: active_tab_id,
                            event: DesktopWebInput::MouseDown {
                                x: (*x - rect[0]) as f64,
                                y: (*y - rect[1]) as f64,
                                button: btn_name(button),
                                click_count: 1,
                                modifiers: *modifiers,
                            },
                        });
                        return true;
                    }
                    self.desktop_webview_focused = false;
                    self.desktop_webview_ime_rect = None;
                    false
                }
                InputMsg::PointerReleased {
                    x,
                    y,
                    button,
                    modifiers,
                    ..
                } => {
                    self.desktop_cursor_xy = (*x, *y);
                    if inside(*x, *y) || self.desktop_webview_focused {
                        self.webview_commands.push(WebViewCommand::DesktopInput {
                            tab_id: active_tab_id,
                            event: DesktopWebInput::MouseUp {
                                x: (*x - rect[0]) as f64,
                                y: (*y - rect[1]) as f64,
                                button: btn_name(button),
                                click_count: 1,
                                modifiers: *modifiers,
                            },
                        });
                        return inside(*x, *y);
                    }
                    false
                }
                InputMsg::Scroll { dx, dy, .. } => {
                    let (cx, cy) = self.desktop_cursor_xy;
                    if inside(cx, cy) {
                        self.webview_commands.push(WebViewCommand::DesktopInput {
                            tab_id: active_tab_id,
                            event: DesktopWebInput::Wheel {
                                x: (cx - rect[0]) as f64,
                                y: (cy - rect[1]) as f64,
                                dx: -(*dx as f64),
                                dy: -(*dy as f64),
                                modifiers: 0,
                            },
                        });
                        return true;
                    }
                    false
                }
                InputMsg::KeyPressed { key, modifiers, .. } => {
                    if !self.desktop_webview_focused
                        || Self::is_desktop_chrome_shortcut(*key, *modifiers)
                    {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::KeyDown {
                            vk: *key,
                            modifiers: *modifiers,
                        },
                    });
                    true
                }
                InputMsg::KeyReleased { key, modifiers, .. } => {
                    if !self.desktop_webview_focused
                        || Self::is_desktop_chrome_shortcut(*key, *modifiers)
                    {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::KeyUp {
                            vk: *key,
                            modifiers: *modifiers,
                        },
                    });
                    true
                }
                InputMsg::CharTyped { ch, .. } => {
                    if !self.desktop_webview_focused {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::InsertText {
                            text: ch.to_string(),
                        },
                    });
                    true
                }
                InputMsg::ImeCommit { text, .. } => {
                    if !self.desktop_webview_focused {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::InsertText { text: text.clone() },
                    });
                    true
                }
                InputMsg::ImePreedit { text, .. } => {
                    if !self.desktop_webview_focused {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::ImePreedit { text: text.clone() },
                    });
                    true
                }
                InputMsg::ImeCancelled { .. } => {
                    if !self.desktop_webview_focused {
                        return false;
                    }
                    self.webview_commands.push(WebViewCommand::DesktopInput {
                        tab_id: active_tab_id,
                        event: DesktopWebInput::ImeCancel,
                    });
                    true
                }
                _ => false,
            }
        }
    }

    #[cfg(windows)]
    fn sync_webview_probe(&mut self, narrow: bool) {
        let Some(opts) = self.webview_options.clone() else {
            return;
        };
        let drag_left_dip = self.estimate_tab_strip_drag_left_dip(narrow);
        crate::webview_probe::sync_frameless_titlebar_on_ui_thread(opts.desktop_mode, drag_left_dip);
        let active_tab = &self.tabs[self.active];
        let active_is_webview = self.tab_is_webview_visible(active_tab);
        let (split_active, split_primary_tab_id, split_secondary_tab_id, split_primary_is_webview, split_secondary_is_webview) =
            if let Some((p, s)) = self.split_pane_tabs() {
                (
                    true,
                    Some(p.id),
                    Some(s.id),
                    self.tab_is_webview_visible(p),
                    self.tab_is_webview_visible(s),
                )
            } else {
                (false, None, None, false, false)
            };
        let any_wv_visible = active_is_webview
            || (split_active && (split_primary_is_webview || split_secondary_is_webview));
        let permission_tab = (!self.site_permission_panel()
            && active_tab.pending.as_ref().map_or(active_is_webview, |pending| pending.is_webview))
            .then_some(active_tab.id);
        if self.webview_commands.is_empty() && !any_wv_visible && !self.webview_sync_started
        {
            return;
        }
        self.webview_sync_started = true;
        let had_commands = !self.webview_commands.is_empty();
        let commands = std::mem::take(&mut self.webview_commands);
        let right_sidebar_dip: f32 = if self.clipper_panel_open {
            388.0
        } else if self.vault_panel_open || self.omega_popup_open {
            368.0
        } else if self.copilot_open {
            328.0
        } else if self.favorites_panel_open {
            224.0
        } else {
            0.0
        };
        let modal_overlay_open = self.tab_search_open
            || self.tab_menu_open
            || self.group_editor_open
            || self.palette_open
            || self.task_manager_open
            || self.devtools_panel_open;
        let mut layout = crate::webview_probe::WebViewLayout {
            active_tab_id: active_tab.id,
            active_is_webview,
            permission_tab,
            narrow,
            show_favorites_bar: self.effective_favorites_bar_visible() && !self.fullscreen_active,
            favorites_panel_open: self.favorites_panel_open && !self.fullscreen_active,
            open_menu: self.open_menu.is_some(),
            find_open: self.find_state.open,
            has_failure_banner: active_tab.failure.is_some() && !self.fullscreen_active,
            has_pending_banner: active_tab.pending.is_some()
                && !active_is_webview
                && !self.fullscreen_active,
            has_vault_banner: self.pending_credential_save_for_active_tab().is_some()
                && !self.fullscreen_active,
            tab_strip_drag_left_dip: drag_left_dip,
            split_active,
            split_primary_tab_id,
            split_secondary_tab_id,
            split_primary_is_webview,
            split_secondary_is_webview,
            split_ratio: self.split_view.ratio,
            fullscreen_active: self.fullscreen_active,
            right_sidebar_dip,
            modal_overlay_open,
        };
        let prev_vault_banner = layout.has_vault_banner;
        let prev_failure_banner = layout.has_failure_banner;
        let prev_active_tab_id = layout.active_tab_id;
        let prev_active_is_webview = layout.active_is_webview;
        let prev_open_menu = layout.open_menu;
        let outcomes = crate::webview_probe::sync_on_ui_thread(&opts, commands, layout);
        let had_outcomes = !outcomes.is_empty();
        for outcome in outcomes {
            self.handle_webview_outcome(outcome);
        }
        let now_vault_banner =
            self.pending_credential_save_for_active_tab().is_some() && !self.fullscreen_active;
        let now_failure_banner =
            self.active_tab().failure.is_some() && !self.fullscreen_active;
        let now_active_tab = self.active_tab();
        let now_active_tab_id = now_active_tab.id;
        let now_active_is_webview = self.tab_is_webview_visible(now_active_tab);
        let now_open_menu = self.open_menu.is_some();
        if now_vault_banner != prev_vault_banner
            || now_failure_banner != prev_failure_banner
            || now_active_tab_id != prev_active_tab_id
            || now_active_is_webview != prev_active_is_webview
            || now_open_menu != prev_open_menu
        {
            layout.has_vault_banner = now_vault_banner;
            layout.has_failure_banner = now_failure_banner;
            layout.active_tab_id = now_active_tab_id;
            layout.active_is_webview = now_active_is_webview;
            layout.open_menu = now_open_menu;
            layout.permission_tab = (!self.site_permission_panel()
                && now_active_tab
                    .pending
                    .as_ref()
                    .map_or(now_active_is_webview, |pending| pending.is_webview))
            .then_some(now_active_tab_id);
            layout.has_pending_banner = now_active_tab.pending.is_some()
                && !now_active_is_webview
                && !self.fullscreen_active;
            let extra_outcomes =
                crate::webview_probe::sync_on_ui_thread(&opts, Vec::new(), layout);
            for outcome in extra_outcomes {
                self.handle_webview_outcome(outcome);
            }
        }
        let script_done_now = self.script_done();
        if had_commands || had_outcomes || !script_done_now || !self.webview_evidence_idle_synced {
            self.webview_evidence = crate::webview_probe::probe_evidence_snapshot();
            self.webview_evidence_idle_synced = script_done_now;
        }
    }

    /// 单个 WebView2 事件裁决（UI 线程 sync 与 CPU 测试注入同一边界；PLAN-014）。
    #[cfg(windows)]
    fn handle_webview_outcome(&mut self, outcome: crate::webview_probe::WebViewOutcome) {
        {
            match outcome {
                crate::webview_probe::WebViewOutcome::Started {
                    tab_id,
                    generation,
                    url,
                } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        let is_http = url.starts_with("http://") || url.starts_with("https://");
                        if is_http {
                            if let Some(pending) = tab.pending.as_mut() {
                                if pending.is_webview && pending.generation == generation {
                                    pending.target.canonical = url.clone();
                                    if pending.target.display.trim().is_empty()
                                        || pending.target.display.starts_with("http://")
                                        || pending.target.display.starts_with("https://")
                                    {
                                        pending.target.display = url.clone();
                                    }
                                }
                            } else if tab.nav_generation == generation {
                                tab.webview_url = Some(url.clone());
                                if let Some(committed) = tab.committed.as_mut() {
                                    if matches!(committed.target.kind, ShellAppKind::WebView) {
                                        committed.target.canonical = url.clone();
                                    }
                                }
                            }
                        }
                    }
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "webview-start",
                        address: url,
                        outcome: "started".to_string(),
                    });
                }
                crate::webview_probe::WebViewOutcome::ContentLoading {
                    tab_id,
                    generation,
                    url,
                } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        if let Some(pending) = tab.pending.as_mut() {
                            if pending.is_webview && pending.generation == generation {
                                pending.webview_streaming = true;
                                if url.starts_with("http://") || url.starts_with("https://") {
                                    pending.target.canonical = url.clone();
                                    if pending.target.display.trim().is_empty()
                                        || pending.target.display.starts_with("http://")
                                        || pending.target.display.starts_with("https://")
                                    {
                                        pending.target.display = url.clone();
                                    }
                                }
                                tab.failure = None;
                            }
                        }
                    }
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "webview-content-loading",
                        address: url,
                        outcome: "streaming".to_string(),
                    });
                }
                crate::webview_probe::WebViewOutcome::Committed {
                    tab_id,
                    generation,
                    url,
                    title,
                    can_go_back,
                    can_go_forward,
                    nav_kind,
                } => {
                    let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-commit",
                            address: url,
                            outcome: "late completion dropped (tab already closed)".to_string(),
                        });
                        return;
                    };
                    let pending_matches = self.tabs[index]
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.is_webview && p.generation == generation);
                    let in_page_matches = self.tabs[index].pending.is_none()
                        && self.tabs[index].nav_generation == generation
                        && self.tabs[index]
                            .committed
                            .as_ref()
                            .is_some_and(|c| matches!(c.target.kind, ShellAppKind::WebView));
                    if pending_matches {
                        let pending = self.tabs[index].pending.take().unwrap();
                        let visit = pending.visit;
                        let old_session = self.tabs[index]
                            .committed
                            .take()
                            .and_then(|page| page.session);
                        if let Some(old) = old_session {
                            if let Err(error) = self.sessions.close_session(old) {
                                self.errors.push(format!("webview-commit rotate: {error}"));
                            }
                        }
                        let mut target = pending.target;
                        target.canonical = url.clone();
                        target.display = title.clone();
                        self.tabs[index].committed = Some(CommittedPage {
                            target,
                            session: None,
                            web: None,
                        });
                        let mut visit_record: Option<(String, String)> = None;
                        let tab = &mut self.tabs[index];
                        if pending.mode == NavMode::New {
                            let current = tab.history.get(tab.cursor);
                            if current.map(|e| e.address.as_str()) != Some(url.as_str()) {
                                tab.history.truncate(tab.cursor + 1);
                                tab.history.push(HistoryEntry {
                                    address: url.clone(),
                                    title: title.clone(),
                                    route: HistoryRoute::WebView,
                                });
                                tab.cursor = tab.history.len() - 1;
                                if visit {
                                    visit_record = Some((title.clone(), url.clone()));
                                }
                            }
                        } else if pending.mode == NavMode::Reopen {
                            if let Some(tc) = pending.target_cursor.filter(|&i| i < tab.history.len())
                            {
                                tab.cursor = tc;
                            }
                            if let Some(entry) = tab.history.get_mut(tab.cursor) {
                                entry.address = url.clone();
                                entry.title = title.clone();
                                entry.route = HistoryRoute::WebView;
                            }
                        } else if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.address = url.clone();
                            entry.title = title.clone();
                            entry.route = HistoryRoute::WebView;
                        }
                        tab.failure = None;
                        tab.webview_crashed = false;
                        tab.webview_can_go_back = can_go_back;
                        tab.webview_can_go_forward = can_go_forward;
                        tab.webview_segment_synced = true;
                        tab.webview_title = Some(title);
                        tab.webview_url = Some(url.clone());
                        self.record_last_web_url(&url);
                        if let Some((record_title, record_address)) = visit_record {
                            self.record_visit(
                                HistoryRoute::WebView,
                                "webview",
                                &record_title,
                                &record_address,
                            );
                        }
                        if !self.in_private
                            && !self.webview_options.as_ref().is_some_and(|o| o.probe_mode)
                            && (url.starts_with("http://") || url.starts_with("https://"))
                            && !crate::top_site_visuals::has_cached_favicon(
                                self.store.root(),
                                &url,
                            )
                        {
                            let dom = crate::top_site_visuals::extract_domain(&url);
                            if !dom.is_empty() && self.favicon_fetch_attempted.insert(dom) {
                                crate::top_site_visuals::spawn_favicon_fetch(
                                    self.store.root().to_path_buf(),
                                    url.clone(),
                                    self.proxy_manager.reqwest_proxy_url(),
                                    Arc::clone(&self.top_sites_visual_epoch),
                                );
                            }
                        }
                        let committed_origin =
                            crate::credential_vault::normalize_exact_origin(&url).ok();
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-commit",
                            address: url.clone(),
                            outcome: "committed".to_string(),
                        });
                        let _ = self.replay_highlights_for_tab(tab_id, &url);
                        let _ = self.inject_matching_userscripts_for_tab(tab_id, &url);
                        self.mark_user_browsed_and_checkpoint();
                        if index == self.active {
                            if self.login_prompt_visible
                                && committed_origin.as_deref()
                                    != Some(self.login_prompt_origin.as_str())
                            {
                                self.login_prompt_visible = false;
                            }
                            self.sync_active_webview_zoom();
                        }
                    } else if in_page_matches {
                        // PLAN-014：页内发起的新文档导航（真实链接点击、重定向
                        // 终点）计入全局历史；WebView2 段内遍历/刷新不生成记录。
                        let recordable = !matches!(
                            nav_kind,
                            crate::webview_probe::NAV_KIND_BACK_OR_FORWARD
                                | crate::webview_probe::NAV_KIND_RELOAD
                        );
                        let mut visit_record: Option<(String, String)> = None;
                        let tab = &mut self.tabs[index];
                        if let Some(committed) = tab.committed.as_mut() {
                            committed.target.canonical = url.clone();
                            committed.target.display = title.clone();
                        }
                        if tab.history.get(tab.cursor).map(|e| e.address.as_str())
                            != Some(url.as_str())
                        {
                            tab.history.truncate(tab.cursor + 1);
                            tab.history.push(HistoryEntry {
                                address: url.clone(),
                                title: title.clone(),
                                route: HistoryRoute::WebView,
                            });
                            tab.cursor = tab.history.len() - 1;
                            if recordable {
                                visit_record = Some((title.clone(), url.clone()));
                            }
                        } else if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.title = title.clone();
                            entry.route = HistoryRoute::WebView;
                        }
                        tab.webview_can_go_back = can_go_back;
                        tab.webview_can_go_forward = can_go_forward;
                        tab.webview_segment_synced = true;
                        tab.webview_title = Some(title);
                        tab.webview_url = Some(url.clone());
                        self.record_last_web_url(&url);
                        if let Some((record_title, record_address)) = visit_record {
                            self.record_visit(
                                HistoryRoute::WebView,
                                "webview",
                                &record_title,
                                &record_address,
                            );
                        }
                        if !self.in_private
                            && !self.webview_options.as_ref().is_some_and(|o| o.probe_mode)
                            && (url.starts_with("http://") || url.starts_with("https://"))
                            && !crate::top_site_visuals::has_cached_favicon(
                                self.store.root(),
                                &url,
                            )
                        {
                            let dom = crate::top_site_visuals::extract_domain(&url);
                            if !dom.is_empty() && self.favicon_fetch_attempted.insert(dom) {
                                crate::top_site_visuals::spawn_favicon_fetch(
                                    self.store.root().to_path_buf(),
                                    url.clone(),
                                    self.proxy_manager.reqwest_proxy_url(),
                                    Arc::clone(&self.top_sites_visual_epoch),
                                );
                            }
                        }
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-inpage",
                            address: url.clone(),
                            outcome: "committed".to_string(),
                        });
                        let _ = self.replay_highlights_for_tab(tab_id, &url);
                        let _ = self.inject_matching_userscripts_for_tab(tab_id, &url);
                    } else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-commit",
                            address: url,
                            outcome: "stale completion dropped".to_string(),
                        });
                    }
                }
                crate::webview_probe::WebViewOutcome::StateUpdated {
                    tab_id,
                    url,
                    title,
                    can_go_back,
                    can_go_forward,
                } => {
                    let mut updated_web_url: Option<String> = None;
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        let committed_wv = tab
                            .committed
                            .as_ref()
                            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView))
                            && tab.pending.is_none()
                            && tab.failure.is_none();
                        let streaming_wv = tab
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.is_webview && p.webview_streaming)
                            && tab.failure.is_none();
                        if committed_wv {
                            if let Some(u) = url {
                                if let Some(committed) = tab.committed.as_mut() {
                                    committed.target.canonical = u.clone();
                                }
                                if let Some(entry) = tab.history.get_mut(tab.cursor) {
                                    entry.address = u.clone();
                                }
                                updated_web_url = Some(u.clone());
                                tab.webview_url = Some(u);
                            }
                            if let Some(t) = title {
                                if let Some(committed) = tab.committed.as_mut() {
                                    committed.target.display = t.clone();
                                }
                                if let Some(entry) = tab.history.get_mut(tab.cursor) {
                                    entry.title = t.clone();
                                }
                                tab.webview_title = Some(t);
                            }
                            if let Some(b) = can_go_back {
                                tab.webview_can_go_back = b;
                            }
                            if let Some(f) = can_go_forward {
                                tab.webview_can_go_forward = f;
                            }
                        } else if streaming_wv {
                            if let Some(u) = url {
                                if let Some(pending) = tab.pending.as_mut() {
                                    pending.target.canonical = u.clone();
                                }
                                updated_web_url = Some(u.clone());
                                tab.webview_url = Some(u);
                            }
                            if let Some(t) = title {
                                if let Some(pending) = tab.pending.as_mut() {
                                    pending.target.display = t.clone();
                                }
                                tab.webview_title = Some(t);
                            }
                            if let Some(b) = can_go_back {
                                tab.webview_can_go_back = b;
                            }
                            if let Some(f) = can_go_forward {
                                tab.webview_can_go_forward = f;
                            }
                        }
                    }
                    if let Some(u) = updated_web_url {
                        self.record_last_web_url(&u);
                    }
                }
                crate::webview_probe::WebViewOutcome::Failed {
                    tab_id,
                    generation,
                    url,
                    message,
                    web_error_status,
                } => {
                    let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-fail",
                            address: url,
                            outcome: "late failure dropped (tab already closed)".to_string(),
                        });
                        return;
                    };
                    let fresh = self.tabs[index]
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.is_webview && p.generation == generation);
                    if fresh {
                        self.tabs[index].pending.take();
                        self.record_last_web_url(&url);
                        if Self::is_http_web_url(&url) {
                            let failed_host = crate::zero_omega::extract_url_host(&url);
                            self.record_tab_failed_resource(tab_id, generation, &failed_host, &message);
                        }
                        self.tabs[index].failure = Some(NavFailure {
                            address: url.clone(),
                            message: message.clone(),
                            generation,
                            is_crash: false,
                        });
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-fail",
                            address: url,
                            outcome: format!("refused (status {web_error_status}): {message}"),
                        });
                    } else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-fail",
                            address: url,
                            outcome: "stale failure dropped".to_string(),
                        });
                    }
                }
                crate::webview_probe::WebViewOutcome::SchemeBlocked {
                    tab_id,
                    generation,
                    uri,
                    scheme,
                } => {
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "webview-scheme-blocked",
                        address: uri,
                        outcome: format!("refused custom scheme `{scheme}` in WebView2"),
                    });
                }
                crate::webview_probe::WebViewOutcome::AutoDownHandoff {
                    tab_id,
                    generation,
                    url,
                    title,
                    body,
                    sha256_hex,
                    redirect_urls,
                    status_code,
                    content_type,
                    vary,
                } => {
                    let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-handoff-autodown",
                            address: url,
                            outcome: "late handoff dropped (tab already closed)".to_string(),
                        });
                        return;
                    };
                    let pending_matches = self.tabs[index]
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.is_webview && p.generation == generation);
                    if !pending_matches {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: tab_id,
                            generation,
                            action: "webview-handoff-autodown",
                            address: url,
                            outcome: "stale handoff dropped".to_string(),
                        });
                        return;
                    }
                    let pending = self.tabs[index].pending.take().unwrap();
                    let visit = pending.visit;
                    let old_session = self.tabs[index]
                        .committed
                        .take()
                        .and_then(|page| page.session);
                    if let Some(old) = old_session {
                        if let Err(error) = self.sessions.close_session(old) {
                            self.errors.push(format!("webview-handoff rotate: {error}"));
                        }
                    }
                    let mut target = pending.target;
                    target.kind = ShellAppKind::WebDoc;
                    target.canonical = url.clone();
                    target.display = title.clone();
                    target.web = None;
                    target.add = None;
                    let page = WebDocPage {
                        address: url.clone(),
                        canonical: url.clone(),
                        title: title.clone(),
                        release: "https-handoff".to_string(),
                        app_id: "autodown.document".to_string(),
                        body,
                        sha256_hex,
                        base_dir: None,
                        media_assets: Vec::new(),
                    };
                    self.tabs[index].committed = Some(CommittedPage {
                        target,
                        session: None,
                        web: Some(page),
                    });
                    let mut visit_record: Option<(String, String)> = None;
                    let tab = &mut self.tabs[index];
                    tab.webview_segment_synced = false;
                    if pending.mode == NavMode::New {
                        let current = tab.history.get(tab.cursor);
                        if current.map(|e| e.address.as_str()) != Some(url.as_str()) {
                            tab.history.truncate(tab.cursor + 1);
                            if visit {
                                visit_record = Some((title.clone(), url.clone()));
                            }
                            tab.history.push(HistoryEntry {
                                address: url.clone(),
                                title,
                                route: HistoryRoute::WebView,
                            });
                            tab.cursor = tab.history.len() - 1;
                        }
                    } else if pending.mode == NavMode::Reopen {
                        if let Some(tc) = pending.target_cursor.filter(|&i| i < tab.history.len()) {
                            tab.cursor = tc;
                        }
                        if let Some(entry) = tab.history.get_mut(tab.cursor) {
                            entry.address = url.clone();
                            entry.title = title;
                            entry.route = HistoryRoute::WebView;
                        }
                    } else if let Some(entry) = tab.history.get_mut(tab.cursor) {
                        entry.address = url.clone();
                        entry.title = title;
                        entry.route = HistoryRoute::WebView;
                    }
                    tab.failure = None;
                    tab.webview_can_go_back = false;
                    tab.webview_can_go_forward = false;
                    tab.webview_title = None;
                    tab.webview_url = None;
                    if let Some((record_title, record_address)) = visit_record {
                        self.record_visit(
                            HistoryRoute::WebView,
                            "webdoc",
                            &record_title,
                            &record_address,
                        );
                    }
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation,
                        action: "webview-handoff-autodown",
                        address: url,
                        outcome: format!(
                            "committed native autodown (status={status_code}, ct={content_type}, vary={vary:?}, hops={})",
                            redirect_urls.len()
                        ),
                    });
                }
                crate::webview_probe::WebViewOutcome::FocusAddressBarRequested => {
                    self.request_address_focus();
                }
                crate::webview_probe::WebViewOutcome::ResourceLoadFailed {
                    tab_id,
                    generation,
                    url: _,
                    host,
                    error_text,
                } => {
                    self.record_tab_failed_resource(tab_id, generation, &host, &error_text);
                }
                crate::webview_probe::WebViewOutcome::NetworkEntryObserved {
                    tab_id,
                    request_id,
                    method,
                    url,
                    host,
                    resource_type,
                    status,
                    failed,
                    error_text,
                    mime_type,
                    bytes,
                    duration_ms,
                } => {
                    let timestamp_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    self.devtools_record_network_entry(
                        crate::devtools_console::DevToolsNetworkEntry {
                            request_id,
                            tab_id,
                            method,
                            url,
                            host,
                            resource_type,
                            status,
                            failed,
                            error_text,
                            mime_type,
                            bytes,
                            duration_ms,
                            timestamp_ms,
                        },
                    );
                }
                crate::webview_probe::WebViewOutcome::OpenNewTab { opener_tab_id, url } => {
                    if self.tabs.iter().any(|t| t.id == opener_tab_id) {
                        let new_id = self.new_tab();
                        let res = self.navigate(&url);
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: new_id,
                            generation: self.tabs[self.active].nav_generation,
                            action: "webview-new-tab",
                            address: url,
                            outcome: match res {
                                Ok(()) => format!("opened from tab {opener_tab_id}"),
                                Err(e) => format!("refused from tab {opener_tab_id}: {e}"),
                            },
                        });
                    } else {
                        self.nav_log.push(NavEvent {
                            tick: self.tick_no,
                            tab: opener_tab_id,
                            generation: 0,
                            action: "webview-new-tab",
                            address: url,
                            outcome: "dropped (opener tab already closed)".to_string(),
                        });
                    }
                }
                crate::webview_probe::WebViewOutcome::MenuCommand(cmd) => {
                    self.close_menu();
                    match cmd.as_str() {
                        "new_tab" => {
                            self.new_tab();
                        }
                        "close_active_tab" => {
                            let _ = self.close_tab(self.active);
                        }
                        "back" => {
                            let _ = self.back();
                        }
                        "forward" => {
                            let _ = self.forward();
                        }
                        "refresh" => {
                            let _ = self.refresh();
                        }
                        "stop" => {
                            let _ = self.stop();
                        }
                        "toggle_bar" => {
                            self.toggle_favorites_bar();
                        }
                        "fav_add" => {
                            let _ = self.add_favorite();
                        }
                        "toggle_panel" => {
                            self.toggle_favorites_panel();
                        }
                        "open_history" => {
                            self.open_history();
                        }
                        "open_site_permissions" => self.open_site_permissions(),
                        "open_browsing_data" => self.open_browsing_data(),
                        "reopen_closed_tab" => {
                            let _ = self.reopen_closed_tab();
                        }
                        "next_tab" => self.select_next_tab(),
                        "prev_tab" => self.select_prev_tab(),
                        "select_tab_1" => self.select_tab_slot(1),
                        "select_tab_2" => self.select_tab_slot(2),
                        "select_tab_3" => self.select_tab_slot(3),
                        "select_tab_4" => self.select_tab_slot(4),
                        "select_tab_5" => self.select_tab_slot(5),
                        "select_tab_6" => self.select_tab_slot(6),
                        "select_tab_7" => self.select_tab_slot(7),
                        "select_tab_8" => self.select_tab_slot(8),
                        "select_last_tab" => self.select_tab_slot(9),
                        "move_tab_left" => {
                            let _ = self.move_active_tab_by(-1);
                        }
                        "move_tab_right" => {
                            let _ = self.move_active_tab_by(1);
                        }
                        "new_window" => {
                            let _ = self.spawn_new_window(false, None);
                        }
                        "new_inprivate_window" => {
                            let _ = self.spawn_new_window(true, None);
                        }
                        "toggle_downloads" => {
                            self.set_downloads_panel(!self.downloads_panel().open);
                        }
                        "hard_refresh" => {
                            let _ = self.hard_refresh();
                        }
                        "open_settings" => {
                            self.open_settings();
                        }
                        "go_home" => {
                            let _ = self.go_home();
                        }
                        "open_gallery" => {
                            let _ = self.navigate("app://auto.gallery/");
                        }
                        "open_settings_shortcuts" => {
                            self.open_settings_section("shortcuts");
                        }
                        "toggle_fullscreen" => {
                            let _ = self.toggle_fullscreen();
                        }
                        "find_open" => self.open_find(),
                        "zoom_in" => {
                            let _ = self.zoom_in();
                        }
                        "zoom_out" => {
                            let _ = self.zoom_out();
                        }
                        "zoom_reset" => {
                            let _ = self.zoom_reset();
                        }
                        "open_proxy" => self.open_proxy_panel(),
                        "open_extensions" => self.open_extensions_panel(),
                        "open_devtools" => {
                            let _ = self.open_devtools_entry();
                        }
                        "toggle_tab_search" => {
                            self.toggle_tab_search();
                        }
                        "open_command_palette" => {
                            self.open_command_palette();
                        }
                        "toggle_split_view" => {
                            let _ = self.toggle_split_view();
                        }
                        "open_task_manager" => {
                            self.open_task_manager();
                        }
                        "escape_overlay" => {
                            self.escape_overlay();
                        }
                        "toggle_pin_tab" => {
                            let _ = self.toggle_pin_tab(self.active);
                        }
                        "toggle_mute_tab" => {
                            let _ = self.toggle_mute_tab(self.active);
                        }
                        "enter_reader_mode" => {
                            let _ = self.enter_reader_mode();
                        }
                        "export_pdf" => {
                            let _ = self.export_active_page_default();
                        }
                        "export_bookmarks_html" => {
                            let path = self.store.root().join("exports").join("bookmarks.html");
                            if let Ok(bytes) = self.export_bookmarks_html(&path) {
                                self.last_export_status =
                                    format!("已导出书签 ({bytes} 字节): {}", path.display());
                            }
                        }
                        _ => {}
                    }
                }
                crate::webview_probe::WebViewOutcome::MenuDismissed => {
                    self.close_menu();
                }
                crate::webview_probe::WebViewOutcome::SitePermissionPrompt(prompt) => {
                    self.site_permission_prompt = prompt;
                }
                crate::webview_probe::WebViewOutcome::SitePermissionClicked { id, answer } => {
                    self.answer_site_permission(id, answer);
                }
                crate::webview_probe::WebViewOutcome::BrowsingDataReport(report) => {
                    self.apply_browsing_report(report);
                }
                crate::webview_probe::WebViewOutcome::FindResult {
                    tab_id,
                    query,
                    total_matches,
                    found,
                } => {
                    if self.active_tab().id == tab_id && self.find_state.query == query {
                        self.find_state.total_matches = total_matches;
                        self.find_state.active_match = if found && total_matches > 0 {
                            crate::daily_browsing::advance_match(
                                self.find_state.active_match,
                                total_matches,
                                true,
                            )
                        } else {
                            0
                        };
                    }
                }
                crate::webview_probe::WebViewOutcome::PdfExported {
                    tab_id: _,
                    path,
                    ok,
                    error,
                } => {
                    self.last_export_status = if ok {
                        format!("PDF 已导出: {path}")
                    } else {
                        format!("PDF 导出失败: {error}")
                    };
                }
                crate::webview_probe::WebViewOutcome::AudioStateChanged {
                    tab_id,
                    playing_audio,
                    muted,
                } => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                        tab.playing_audio = playing_audio;
                        tab.muted = muted;
                    }
                }
                crate::webview_probe::WebViewOutcome::ReaderExtracted {
                    tab_id,
                    title: _,
                    url,
                    html,
                } => {
                    if let Err(err) = self.apply_reader_html(tab_id, &url, &html) {
                        self.last_export_status = format!("阅读模式提取失败: {err}");
                    }
                }
                crate::webview_probe::WebViewOutcome::ClipExtracted {
                    tab_id,
                    title,
                    url,
                    author,
                    site_name,
                    published_at,
                    html,
                    selection_html,
                    stripped_noise_count,
                    mode,
                } => {
                    if let Err(err) = self.apply_extracted_clip(
                        tab_id,
                        &url,
                        &title,
                        &author,
                        &site_name,
                        &published_at,
                        &html,
                        &selection_html,
                        stripped_noise_count,
                        mode,
                    ) {
                        self.clipper_status = format!("剪藏失败：{err}");
                    }
                }
                crate::webview_probe::WebViewOutcome::ThumbnailCaptured {
                    url,
                    image_bytes,
                    ext,
                } => {
                    if crate::top_site_visuals::save_thumbnail_bytes(
                        self.store.root(),
                        &url,
                        &image_bytes,
                        &ext,
                    )
                    .is_ok()
                    {
                        self.top_sites_visual_epoch.fetch_add(1, Ordering::Relaxed);
                    }
                }
                crate::webview_probe::WebViewOutcome::CdpResponse {
                    request_id,
                    tab_id,
                    ok,
                    result_json,
                    error,
                } => {
                    let result = serde_json::from_str::<serde_json::Value>(&result_json)
                        .unwrap_or_else(|_| serde_json::json!({}));
                    if let Some(entry_id) = self.devtools_pending_cdp.remove(&request_id) {
                        if let Some(entry) = self
                            .devtools_console_entries
                            .iter_mut()
                            .find(|e| e.id == entry_id)
                        {
                            entry.pending_cdp_req = None;
                            if !ok {
                                entry.ok = false;
                                entry.output = if error.is_empty() {
                                    "CDP 执行失败".into()
                                } else {
                                    error.clone()
                                };
                                entry.stderr = error.clone();
                            } else if let Some(exc) = result.get("exceptionDetails") {
                                let msg = exc
                                    .get("exception")
                                    .and_then(|e| e.get("description"))
                                    .and_then(|v| v.as_str())
                                    .or_else(|| exc.get("text").and_then(|v| v.as_str()))
                                    .unwrap_or("Uncaught exception");
                                entry.ok = false;
                                entry.output = msg.to_string();
                                entry.stderr = msg.to_string();
                            } else {
                                let r = result.get("result").unwrap_or(&result);
                                let formatted = if let Some(val) = r.get("value") {
                                    match val {
                                        serde_json::Value::String(s) => s.clone(),
                                        other => serde_json::to_string_pretty(other)
                                            .unwrap_or_else(|_| other.to_string()),
                                    }
                                } else if let Some(desc) = r.get("description").and_then(|v| v.as_str()) {
                                    desc.to_string()
                                } else if let Some(ty) = r.get("type").and_then(|v| v.as_str()) {
                                    ty.to_string()
                                } else {
                                    serde_json::to_string_pretty(r)
                                        .unwrap_or_else(|_| r.to_string())
                                };
                                entry.ok = true;
                                entry.output = formatted;
                            }
                        }
                        if self.devtools_panel_open {
                            self.refresh_devtools_snapshot();
                        }
                    }
                    self.cdp_responses.insert(
                        request_id,
                        crate::adp::CdpCallResult {
                            request_id,
                            tab_id,
                            ok,
                            result,
                            error,
                        },
                    );
                }
                crate::webview_probe::WebViewOutcome::FullScreenChanged {
                    tab_id,
                    fullscreen,
                } => {
                    if self.active_tab().id == tab_id || (!fullscreen && self.fullscreen_tab_id == Some(tab_id)) {
                        self.fullscreen_active = fullscreen;
                        self.fullscreen_tab_id = fullscreen.then_some(tab_id);
                    }
                }
                crate::webview_probe::WebViewOutcome::ContextSelectionAction {
                    tab_id: _,
                    action,
                    selection_text,
                    page_url,
                    page_title,
                } => {
                    if let Err(err) = self.handle_context_selection_action(
                        &action,
                        &selection_text,
                        &page_url,
                        &page_title,
                    ) {
                        self.errors.push(format!("selection-action `{action}`: {err}"));
                    }
                }
                crate::webview_probe::WebViewOutcome::SelectionPopoverAction {
                    tab_id,
                    action,
                    quote,
                    selection_html,
                    color,
                    note,
                    prefix,
                    suffix,
                    page_url,
                    page_title,
                    clip_id,
                    highlight_id,
                } => {
                    if let Err(err) = self.handle_selection_popover_action(
                        tab_id,
                        &action,
                        &quote,
                        &selection_html,
                        &color,
                        &note,
                        &prefix,
                        &suffix,
                        &page_url,
                        &page_title,
                        &clip_id,
                        &highlight_id,
                    ) {
                        self.errors
                            .push(format!("selection-popover `{action}`: {err}"));
                    }
                }
                crate::webview_probe::WebViewOutcome::LoginFormDetected {
                    tab_id,
                    origin,
                    password_inputs,
                    otp_inputs,
                } => {
                    if self.active_tab().id == tab_id {
                        self.on_login_form_detected(&origin, password_inputs, otp_inputs);
                    }
                }
                crate::webview_probe::WebViewOutcome::CredentialSubmitCaptured {
                    tab_id,
                    origin,
                    username,
                    password,
                } => {
                    self.on_credential_submit_captured(tab_id, &origin, &username, &password);
                }
                crate::webview_probe::WebViewOutcome::VaultPickCredential {
                    tab_id,
                    origin,
                    entry_id,
                } => {
                    let _ = self.vault_pick_credential_for_tab(tab_id, &origin, &entry_id);
                }
                crate::webview_probe::WebViewOutcome::VaultUnlockRequested { tab_id, origin } => {
                    if self.active_tab().id == tab_id {
                        self.on_vault_unlock_requested(&origin);
                    }
                }
                crate::webview_probe::WebViewOutcome::SitePermissionError(error) => {
                    self.site_permission_error = format!("站点权限错误：{error}");
                }
                crate::webview_probe::WebViewOutcome::DownloadControl { task_id, action } => {
                    crate::downloads::platform::control(&task_id, &action);
                }
                crate::webview_probe::WebViewOutcome::DownloadOpenCenter => {
                    self.set_downloads_panel(false);
                    self.open_download_center();
                }
                crate::webview_probe::WebViewOutcome::DesktopFrameReady { tab_id, .. } => {
                    let count = self.desktop_surface_frames.entry(tab_id).or_insert(0);
                    *count += 1;
                }
                crate::webview_probe::WebViewOutcome::DesktopImeState { tab_id, rect } => {
                    if self.active_tab().id == tab_id {
                        self.desktop_webview_ime_rect = rect;
                    }
                }
                other @ (crate::webview_probe::WebViewOutcome::ProcessFailed { .. }
                | crate::webview_probe::WebViewOutcome::BrowserProcessExited { .. }) => {
                    self.apply_webview_outcome(other);
                }
            }
        }
    }

    #[cfg(windows)]
    pub fn apply_webview_outcome(&mut self, outcome: crate::webview_probe::WebViewOutcome) {
        match outcome {
            crate::webview_probe::WebViewOutcome::ProcessFailed {
                tab_id,
                env_generation,
                controller_generation: _,
                kind,
                reason,
            } => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation: 0,
                        action: "webview-process-failed",
                        address: String::new(),
                        outcome: "late process failure dropped (tab already closed)".to_string(),
                    });
                    return;
                };
                if env_generation < self.last_crashed_env_gen || env_generation < tab.webview_env_gen
                {
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: tab_id,
                        generation: tab.nav_generation,
                        action: "webview-process-failed",
                        address: tab.committed_address().unwrap_or_default().to_string(),
                        outcome: "stale process failure dropped".to_string(),
                    });
                    return;
                }
                tab.pending.take();
                tab.webview_crashed = true;
                tab.webview_env_gen = env_generation;
                let addr = tab.committed_address().unwrap_or_default().to_string();
                let gen = tab.nav_generation;
                tab.failure = Some(NavFailure {
                    address: addr.clone(),
                    message: format!("网页进程异常退出 (kind={kind}): {reason}"),
                    generation: gen,
                    is_crash: true,
                });
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: tab_id,
                    generation: gen,
                    action: "webview-process-failed",
                    address: addr,
                    outcome: format!("isolated tab failure (env_gen={env_generation}, kind={kind})"),
                });
            }
            crate::webview_probe::WebViewOutcome::BrowserProcessExited {
                env_generation,
                affected_tab_ids,
                process_id,
                kind,
                reason,
            } => {
                if env_generation <= self.last_crashed_env_gen {
                    self.nav_log.push(NavEvent {
                        tick: self.tick_no,
                        tab: 0,
                        generation: env_generation,
                        action: "webview-browser-exited",
                        address: String::new(),
                        outcome: "duplicate or stale browser exit dropped".to_string(),
                    });
                    return;
                }
                self.last_crashed_env_gen = env_generation;
                let mut marked = 0usize;
                for tab in &mut self.tabs {
                    let is_wv = affected_tab_ids.contains(&tab.id)
                        || tab
                            .committed
                            .as_ref()
                            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::WebView))
                        || tab.pending.as_ref().is_some_and(|p| p.is_webview);
                    if is_wv {
                        tab.pending.take();
                        tab.webview_crashed = true;
                        tab.webview_env_gen = env_generation;
                        let addr = tab.committed_address().unwrap_or_default().to_string();
                        tab.failure = Some(NavFailure {
                            address: addr,
                            message: format!(
                                "共享浏览器进程异常退出 (pid={process_id}, kind={kind}): {reason}"
                            ),
                            generation: tab.nav_generation,
                            is_crash: true,
                        });
                        marked += 1;
                    }
                }
                self.nav_log.push(NavEvent {
                    tick: self.tick_no,
                    tab: 0,
                    generation: env_generation,
                    action: "webview-browser-exited",
                    address: String::new(),
                    outcome: format!(
                        "marked {marked} webview tab(s) (pid={process_id}, env_gen={env_generation})"
                    ),
                });
            }
            other @ (crate::webview_probe::WebViewOutcome::ContentLoading { .. }
            | crate::webview_probe::WebViewOutcome::Committed { .. }
            | crate::webview_probe::WebViewOutcome::StateUpdated { .. }
            | crate::webview_probe::WebViewOutcome::Failed { .. }
            | crate::webview_probe::WebViewOutcome::ResourceLoadFailed { .. }
            | crate::webview_probe::WebViewOutcome::AutoDownHandoff { .. }) => {
                self.handle_webview_outcome(other);
            }
            _ => {}
        }
    }

    /// 请求脚本收口关窗（观察线程只置位；真实清理只在窗口 tick 主线程）。
    pub fn request_shutdown(&mut self) {
        self.shutdown_requested = true;
        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
    }

    /// 收口清理是否已完成（观察线程据此写终态证据并退出）。
    pub fn shutdown_done(&self) -> bool {
        self.shutdown_result.is_some()
    }

    pub fn shutdown_result(&self) -> Option<&Result<(), String>> {
        self.shutdown_result.as_ref()
    }

    /// 关窗收口：释放全部 guest 会话（引擎 owner + 状态根）；网络请求
    /// 全部置位取消（worker 在通道关闭后随宿主退出）。
    pub fn close_all(&mut self) -> Result<(), String> {
        if self.is_session_writer && self.has_user_browsed && self.recovery_candidate.is_none() {
            self.publish_session_checkpoint(true);
        }
        self.flush_history(true);
        for tab in &mut self.tabs {
            if let Some(pending) = tab.pending.take() {
                if let Some(cancel) = &pending.web {
                    cancel.store(true, Ordering::Relaxed);
                }
                drop(pending.ticket);
            }
        }
        #[cfg(windows)]
        if self.webview_probe_enabled() {
            crate::webview_probe::close_all_on_ui_thread();
            self.webview_evidence = crate::webview_probe::probe_evidence_snapshot();
        }
        let res = self.sessions.close_all();
        self.session_lock.take();
        res
    }

    // ----- PLAN-013 会话恢复与持久化 -----

    pub fn is_session_writer(&self) -> bool {
        self.is_session_writer
    }

    pub fn recovery_candidate(&self) -> Option<&crate::session_store::SessionRecoveryCandidate> {
        self.recovery_candidate.as_ref()
    }

    pub fn session_recovery_summary(&self) -> String {
        let Some(cand) = self.recovery_candidate.as_ref() else {
            return String::new();
        };
        let kind = if cand.crashed { "上次异常退出" } else { "上次正常关闭" };
        format!("{} · {} 个页签可恢复", kind, cand.snapshot.tabs.len())
    }

    pub fn set_session_write_error_override(&mut self, msg: Option<String>) {
        self.session_write_error_override = msg;
    }

    fn saved_tab_for(tab: &ShellTab) -> Option<crate::session_store::SavedTab> {
        if let Some(saved) = tab.deferred_restore.as_ref() {
            return Some(saved.clone());
        }
        let page = tab.committed.as_ref()?;
        let route = tab
            .history
            .get(tab.cursor)
            .map(|e| e.route)
            .unwrap_or_else(|| match page.target.kind {
                ShellAppKind::WebView => HistoryRoute::WebView,
                ShellAppKind::WebDoc if page.target.add.is_some() => HistoryRoute::AddDoc,
                ShellAppKind::WebDoc => HistoryRoute::AutowebLegacy,
                ShellAppKind::Gallery
                | ShellAppKind::Start
                | ShellAppKind::Blank
                | ShellAppKind::History
                | ShellAppKind::Settings
                | ShellAppKind::ApeToolTab { .. }
                | ShellAppKind::Node { .. } => HistoryRoute::App,
            });
        if matches!(page.target.kind, ShellAppKind::ApeToolTab { .. }) {
            return None;
        }
        Some(crate::session_store::SavedTab {
            address: page.target.canonical.clone(),
            title: tab.title().to_string(),
            route,
            pinned: tab.pinned,
            group_id: tab.group_id.clone(),
        })
    }

    fn publish_session_checkpoint(&mut self, clean_shutdown: bool) {
        if !self.is_session_writer {
            return;
        }
        if let Some(err) = self.session_write_error_override.clone() {
            let msg = format!("session save failed (disk keeps last valid write): {err}");
            self.session_last_save_error = Some(msg.clone());
            self.errors.push(msg);
            return;
        }
        let tabs: Vec<crate::session_store::SavedTab> =
            self.tabs.iter().filter_map(Self::saved_tab_for).collect();
        let snap = crate::session_store::SessionSnapshot {
            version: crate::session_store::SESSION_SCHEMA_VERSION,
            clean_shutdown,
            active_index: self.active.min(tabs.len().saturating_sub(1)),
            tabs,
            tab_groups: self.tab_groups.clone(),
        };
        match self.session_store.save(&snap) {
            Ok(()) => {
                self.session_writes_count += 1;
                self.session_last_save_error = None;
            }
            Err(error) => {
                let msg = format!("session save failed (disk keeps last valid write): {error}");
                self.session_last_save_error = Some(msg.clone());
                self.errors.push(msg);
            }
        }
    }

    fn mark_user_browsed_and_checkpoint(&mut self) {
        if self.in_private {
            return;
        }
        self.has_user_browsed = true;
        self.recovery_candidate = None;
        self.publish_session_checkpoint(false);
    }

    // ----- PLAN-014 浏览历史 -----

    pub fn history_records(&self) -> &[crate::history_store::HistoryRecord] {
        &self.history.entries
    }

    pub fn history_load_state(&self) -> &str {
        &self.history_load_state
    }

    pub fn history_writes_count(&self) -> u64 {
        self.history_writes_count
    }

    pub fn history_last_save_error(&self) -> Option<&str> {
        self.history_last_save_error.as_deref()
    }

    pub fn set_history_save_error_override(&mut self, msg: Option<String>) {
        self.history_save_error_override = msg;
    }

    /// 历史页查询：`(visited_ms, id)` 倒序 + 标题/地址过滤 + 游标分页。
    pub fn history_page(
        &self,
        filter: &str,
        before: Option<(u64, u64)>,
        limit: usize,
    ) -> (Vec<crate::history_store::HistoryRecord>, bool) {
        self.history.page(filter, before, limit)
    }

    /// 记录一次成功提交的顶层访问（调用点负责区分访问与非访问事件）。
    /// 追加只落内存并置 dirty；落盘由 `flush_history` 节流合并。
    pub fn record_visit(
        &mut self,
        route: HistoryRoute,
        display: &str,
        title: &str,
        address: &str,
    ) {
        if self.in_private {
            return;
        }
        let visited_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let id = self.history.next_id;
        self.history.next_id += 1;
        self.history.push(crate::history_store::HistoryRecord {
            id,
            visited_ms,
            title: title.to_string(),
            address: address.to_string(),
            route,
            display: display.to_string(),
        });
        self.history_dirty = true;
        if self.history_dirty_since.is_none() {
            self.history_dirty_since = Some(std::time::Instant::now());
        }
    }

    /// 删除单条（稳定行 id）；与追加按同一内存提交顺序生效。
    pub fn history_delete(&mut self, id: u64) -> bool {
        let before = self.history.entries.len();
        self.history.entries.retain(|e| e.id != id);
        let removed = self.history.entries.len() != before;
        if removed {
            self.history_dirty = true;
            if self.history_dirty_since.is_none() {
                self.history_dirty_since = Some(std::time::Instant::now());
            }
        }
        removed
    }

    /// 清空全部（当前配置的全局访问记录）；收藏/页签导航栈/会话快照不动。
    pub fn history_clear(&mut self) {
        if self.history.entries.is_empty() {
            return;
        }
        self.history.entries.clear();
        self.history_dirty = true;
        if self.history_dirty_since.is_none() {
            self.history_dirty_since = Some(std::time::Instant::now());
        }
    }

    // ── PLAN-045: Top Sites (frecency) & History Grouping / Range Clear ──

    pub fn config_root(&self) -> &Path {
        self.store.root()
    }

    pub fn top_sites_visual_epoch(&self) -> u64 {
        self.top_sites_visual_epoch.load(Ordering::Relaxed)
    }

    /// PLAN-061: Adds a new shortcut or edits an existing shortcut's title/URL in-place.
    pub fn save_top_site_shortcut(
        &mut self,
        old_address: Option<&str>,
        title: &str,
        address: &str,
    ) -> Result<(), String> {
        let mut clean_addr = address.trim().to_string();
        if clean_addr.is_empty() {
            return Err("shortcut address must not be empty".into());
        }
        if !clean_addr.contains("://")
            && !clean_addr.starts_with("about:")
            && !clean_addr.starts_with("app:")
        {
            clean_addr = format!("https://{clean_addr}");
        }
        let lower_new = clean_addr.to_ascii_lowercase();
        let clean_title = if title.trim().is_empty() {
            let dom = crate::top_site_visuals::extract_domain(&clean_addr);
            if dom.is_empty() {
                clean_addr.clone()
            } else {
                dom
            }
        } else {
            title.trim().to_string()
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        self.top_sites_prefs
            .dismissed_addresses
            .retain(|d| d.trim().to_ascii_lowercase() != lower_new);

        let target_lower = old_address
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        if let Some(old_lower) = target_lower {
            if let Some(existing) = self
                .top_sites_prefs
                .pinned
                .iter_mut()
                .find(|p| p.address.trim().to_ascii_lowercase() == old_lower)
            {
                existing.title = clean_title;
                existing.address = clean_addr;
            } else {
                // Materialize current visible order up to the edited entry so its slot stays stable.
                let current = self.top_sites(8);
                if let Some(pos) = current
                    .iter()
                    .position(|s| s.address.trim().to_ascii_lowercase() == old_lower)
                {
                    let mut seen: std::collections::HashSet<String> = self
                        .top_sites_prefs
                        .pinned
                        .iter()
                        .map(|p| p.address.trim().to_ascii_lowercase())
                        .collect();
                    for (i, s) in current.into_iter().take(pos + 1).enumerate() {
                        let k = s.address.trim().to_ascii_lowercase();
                        if seen.insert(k) {
                            self.top_sites_prefs.pinned.push(
                                crate::history_store::PinnedShortcut {
                                    title: if i == pos {
                                        clean_title.clone()
                                    } else {
                                        s.title
                                    },
                                    address: if i == pos {
                                        clean_addr.clone()
                                    } else {
                                        s.address
                                    },
                                    pinned_at_ms: now_ms,
                                },
                            );
                        }
                    }
                } else {
                    self.top_sites_prefs
                        .pinned
                        .push(crate::history_store::PinnedShortcut {
                            title: clean_title,
                            address: clean_addr,
                            pinned_at_ms: now_ms,
                        });
                }
            }
        } else if let Some(existing) = self
            .top_sites_prefs
            .pinned
            .iter_mut()
            .find(|p| p.address.trim().to_ascii_lowercase() == lower_new)
        {
            existing.title = clean_title;
            existing.address = clean_addr;
        } else {
            self.top_sites_prefs
                .pinned
                .push(crate::history_store::PinnedShortcut {
                    title: clean_title,
                    address: clean_addr,
                    pinned_at_ms: now_ms,
                });
        }
        let _ = self.top_sites_store.save(&self.top_sites_prefs);
        self.top_sites_visual_epoch.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// PLAN-061: Reorders a Top Site card left (`delta < 0`) or right (`delta > 0`),
    /// pinning the visible prefix when needed so the new order persists across restarts.
    pub fn move_top_site(&mut self, address: &str, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let lower = address.trim().to_ascii_lowercase();
        let current = self.top_sites(8);
        let Some(pos) = current
            .iter()
            .position(|s| s.address.trim().to_ascii_lowercase() == lower)
        else {
            return false;
        };
        let target = pos as isize + delta;
        if target < 0 || target >= current.len() as isize {
            return false;
        }
        let target_idx = target as usize;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut seen: std::collections::HashSet<String> = self
            .top_sites_prefs
            .pinned
            .iter()
            .map(|p| p.address.trim().to_ascii_lowercase())
            .collect();
        let needed = pos.max(target_idx) + 1;
        for s in current.into_iter().take(needed) {
            let k = s.address.trim().to_ascii_lowercase();
            if seen.insert(k) {
                self.top_sites_prefs
                    .pinned
                    .push(crate::history_store::PinnedShortcut {
                        title: s.title,
                        address: s.address,
                        pinned_at_ms: now_ms,
                    });
            }
        }
        let Some(p_pos) = self
            .top_sites_prefs
            .pinned
            .iter()
            .position(|p| p.address.trim().to_ascii_lowercase() == lower)
        else {
            return false;
        };
        let new_p_pos = (p_pos as isize + delta).clamp(0, self.top_sites_prefs.pinned.len() as isize - 1) as usize;
        if new_p_pos == p_pos {
            return false;
        }
        self.top_sites_prefs.pinned.swap(p_pos, new_p_pos);
        let _ = self.top_sites_store.save(&self.top_sites_prefs);
        self.top_sites_visual_epoch.fetch_add(1, Ordering::Relaxed);
        true
    }

    pub fn top_sites(&self, limit: usize) -> Vec<crate::history_store::TopSiteEntry> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.top_sites_at(now_ms, limit)
    }

    pub fn top_sites_at(
        &self,
        now_ms: u64,
        limit: usize,
    ) -> Vec<crate::history_store::TopSiteEntry> {
        self.history
            .compute_top_sites(&self.top_sites_prefs, now_ms, limit)
    }

    pub fn pin_top_site(&mut self, title: &str, address: &str) -> Result<(), String> {
        let clean_addr = address.trim();
        if clean_addr.is_empty() {
            return Err("shortcut address must not be empty".into());
        }
        let lower = clean_addr.to_ascii_lowercase();
        self.top_sites_prefs
            .dismissed_addresses
            .retain(|d| d.trim().to_ascii_lowercase() != lower);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let clean_title = if title.trim().is_empty() {
            clean_addr.to_string()
        } else {
            title.trim().to_string()
        };
        if let Some(existing) = self
            .top_sites_prefs
            .pinned
            .iter_mut()
            .find(|p| p.address.trim().to_ascii_lowercase() == lower)
        {
            existing.title = clean_title;
            existing.address = clean_addr.to_string();
        } else {
            self.top_sites_prefs
                .pinned
                .push(crate::history_store::PinnedShortcut {
                    title: clean_title,
                    address: clean_addr.to_string(),
                    pinned_at_ms: now_ms,
                });
        }
        let _ = self.top_sites_store.save(&self.top_sites_prefs);
        Ok(())
    }

    pub fn unpin_top_site(&mut self, address: &str) -> bool {
        let lower = address.trim().to_ascii_lowercase();
        let before = self.top_sites_prefs.pinned.len();
        self.top_sites_prefs
            .pinned
            .retain(|p| p.address.trim().to_ascii_lowercase() != lower);
        let changed = self.top_sites_prefs.pinned.len() != before;
        if changed {
            let _ = self.top_sites_store.save(&self.top_sites_prefs);
        }
        changed
    }

    pub fn dismiss_top_site(&mut self, address: &str) -> bool {
        let clean = address.trim();
        if clean.is_empty() {
            return false;
        }
        let lower = clean.to_ascii_lowercase();
        self.top_sites_prefs
            .pinned
            .retain(|p| p.address.trim().to_ascii_lowercase() != lower);
        if self
            .top_sites_prefs
            .dismissed_addresses
            .iter()
            .any(|d| d.trim().to_ascii_lowercase() == lower)
        {
            return false;
        }
        self.top_sites_prefs
            .dismissed_addresses
            .push(clean.to_string());
        let _ = self.top_sites_store.save(&self.top_sites_prefs);
        true
    }

    pub fn restore_dismissed_top_sites(&mut self) -> usize {
        let count = self.top_sites_prefs.dismissed_addresses.len();
        if count > 0 {
            self.top_sites_prefs.dismissed_addresses.clear();
            let _ = self.top_sites_store.save(&self.top_sites_prefs);
        }
        count
    }

    pub fn dismissed_top_sites_count(&self) -> usize {
        self.top_sites_prefs.dismissed_addresses.len()
    }

    pub fn history_clear_range(&mut self, range: crate::history_store::HistoryClearRange) -> usize {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.history_clear_range_at(range, now_ms)
    }

    pub fn history_clear_range_at(
        &mut self,
        range: crate::history_store::HistoryClearRange,
        now_ms: u64,
    ) -> usize {
        let removed = self.history.clear_range(range, now_ms);
        if removed > 0 {
            self.history_dirty = true;
            if self.history_dirty_since.is_none() {
                self.history_dirty_since = Some(std::time::Instant::now());
            }
            self.history_clear_confirm = false;
            let (rows, more) = self.history.page(
                &self.history_filter,
                None,
                crate::history_store::HISTORY_PAGE_SIZE,
            );
            self.history_view_records = rows;
            self.history_view_has_more = more;
        }
        removed
    }

    pub fn history_grouped_buckets(
        &self,
        filter: &str,
        limit: usize,
        now_ms: u64,
    ) -> Vec<(String, Vec<crate::history_store::HistoryRecord>)> {
        let (rows, _) = self.history.page(filter, None, limit.max(1));
        let mut ordered: Vec<(String, Vec<crate::history_store::HistoryRecord>)> = Vec::new();
        for rec in rows {
            let label = crate::history_store::classify_date_bucket(rec.visited_ms, now_ms)
                .label()
                .to_string();
            if let Some((_, bucket_rows)) = ordered.iter_mut().find(|(l, _)| *l == label) {
                bucket_rows.push(rec);
            } else {
                ordered.push((label, vec![rec]));
            }
        }
        ordered
    }

    pub fn history_push_record_for_test(
        &mut self,
        title: &str,
        address: &str,
        visited_ms: u64,
    ) -> u64 {
        let id = self.history.next_id;
        self.history.next_id += 1;
        let route = if address.starts_with("http://") || address.starts_with("https://") {
            HistoryRoute::WebView
        } else {
            HistoryRoute::App
        };
        let display = if matches!(route, HistoryRoute::WebView) {
            "webview"
        } else {
            "app"
        };
        self.history.push(crate::history_store::HistoryRecord {
            id,
            visited_ms,
            title: title.to_string(),
            address: address.to_string(),
            route,
            display: display.to_string(),
        });
        self.history_dirty = true;
        id
    }

    /// 节流合并落盘：`force`（正常关停）立即写；否则 dirty 满 2s 才写，
    /// 磁盘写入不阻塞网页交互。第二实例（非 SessionLock 持有者）不写。
    /// 写失败保留 dirty 与盘上最后有效内容，具名错误可诊断。
    fn flush_history(&mut self, force: bool) {        if !self.history_dirty || !self.is_session_writer {
            return;
        }
        if !force {
            let due = self
                .history_dirty_since
                .is_some_and(|since| since.elapsed() >= std::time::Duration::from_secs(2));
            if !due {
                return;
            }
        }
        if let Some(err) = self.history_save_error_override.clone() {
            let msg = format!("history save failed (disk keeps last valid write): {err}");
            self.history_last_save_error = Some(msg.clone());
            self.errors.push(msg);
            return;
        }
        match self.history_store.save(&self.history) {
            Ok(()) => {
                self.history_dirty = false;
                self.history_dirty_since = None;
                self.history_writes_count += 1;
                self.history_last_save_error = None;
            }
            Err(error) => {
                let msg = format!("history save failed (disk keeps last valid write): {error}");
                self.history_last_save_error = Some(msg.clone());
                self.errors.push(msg);
            }
        }
    }

    // ----- PLAN-014 历史页（Auto 原生内部视图） -----

    pub fn history_filter(&self) -> &str {
        &self.history_filter
    }

    pub fn history_view_records(&self) -> &[crate::history_store::HistoryRecord] {
        &self.history_view_records
    }

    pub fn history_view_has_more(&self) -> bool {
        self.history_view_has_more
    }

    pub fn history_clear_confirm(&self) -> bool {
        self.history_clear_confirm
    }

    pub fn tab_is_start(tab: &ShellTab) -> bool {
        tab.committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::Start))
    }

    pub fn tab_is_history(tab: &ShellTab) -> bool {
        tab.committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::History))
    }

    pub fn tab_is_settings(tab: &ShellTab) -> bool {
        tab.committed
            .as_ref()
            .is_some_and(|p| matches!(p.target.kind, ShellAppKind::Settings))
    }

    fn apply_settings_runtime(
        &mut self,
        next: &crate::settings_store::BrowserSettings,
        apply_search_engine: bool,
    ) {
        self.privacy_shield.enabled = next.privacy_shield_enabled;
        self.favorites_bar_new_tab_only = next.favorites_bar_new_tab_only;
        self.privacy_shield.https_only = if next.https_only {
            crate::privacy_shield::HttpsOnlyMode::UpgradeWithFallback
        } else {
            crate::privacy_shield::HttpsOnlyMode::Off
        };
        self.vault.set_auto_lock_timeout(next.vault_auto_lock_secs);
        self.bilingual_target =
            crate::bilingual_translate::LangCode::parse(&next.bilingual_target_lang);
        if self.bilingual_active {
            self.bilingual_status = format!("双语: {}", self.bilingual_target.as_str());
        }
        if std::env::var("AUTOSCAPE_NOTES_FP_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .is_none()
            && !next.notes_fp_url.trim().is_empty()
        {
            self.notes_fp_url = next.notes_fp_url.trim().to_string();
        }
        if apply_search_engine && !next.default_search_engine.trim().is_empty() {
            if let Some(engine) =
                crate::daily_browsing::SearchEngine::from_preset(&next.default_search_engine)
            {
                self.search_engine = engine;
            }
        }
        let emb_url = next.ai.embedding_url.trim();
        let emb_cfg = if emb_url.is_empty() {
            None
        } else {
            let model = if next.ai.embedding_model.trim().is_empty() {
                "text-embedding-3-small".to_string()
            } else {
                next.ai.embedding_model.trim().to_string()
            };
            let api_key = (!next.ai.api_key.trim().is_empty()).then(|| next.ai.api_key.clone());
            Some(crate::hybrid_memory::EmbeddingProviderConfig {
                endpoint_url: emb_url.to_string(),
                model,
                api_key,
                timeout_ms: next.ai.timeout_ms,
            })
        };
        self.page_memory.set_embedding_config(emb_cfg);
    }

    pub fn settings(&self) -> &crate::settings_store::BrowserSettings {
        &self.settings
    }

    pub fn redacted_settings(&self) -> crate::settings_store::RedactedBrowserSettings {
        self.settings.redacted()
    }

    pub fn settings_status(&self) -> &str {
        &self.settings_status
    }

    pub fn apply_and_save_settings(
        &mut self,
        next: crate::settings_store::BrowserSettings,
    ) -> Result<(), String> {
        self.settings_store
            .save(&next)
            .map_err(|e| format!("save settings: {e}"))?;
        self.settings = next.clone();
        self.apply_settings_runtime(&next, true);
        let _ = self.search_store.save(&self.search_engine);
        self.settings_status = "已保存并生效".into();
        Ok(())
    }

    pub fn reset_settings_to_defaults(&mut self) -> Result<(), String> {
        let def = crate::settings_store::BrowserSettings::default();
        self.apply_and_save_settings(def)?;
        self.settings_status = "已恢复默认设置".into();
        Ok(())
    }

    fn normalize_settings_section(section: &str) -> &'static str {
        match section.trim().to_ascii_lowercase().as_str() {
            "proxy" => "proxy",
            "extensions" => "extensions",
            "privacy" => "privacy",
            "permissions" => "permissions",
            "shortcuts" => "shortcuts",
            _ => "general",
        }
    }

    fn settings_section_from_address(canonical: &str) -> &'static str {
        let trimmed = canonical.trim_end_matches('/');
        if trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PROXY) {
            "proxy"
        } else if trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_EXTENSIONS)
            || trimmed.eq_ignore_ascii_case("app://auto.extensions")
        {
            "extensions"
        } else if trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PRIVACY) {
            "privacy"
        } else if trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_PERMISSIONS) {
            "permissions"
        } else if trimmed.eq_ignore_ascii_case(SHELL_ADDRESS_SETTINGS_SHORTCUTS) {
            "shortcuts"
        } else {
            "general"
        }
    }

    pub fn settings_section(&self) -> &str {
        &self.settings_section
    }

    pub fn open_settings_section(&mut self, section: &str) {
        if let Some(u) = Self::tab_web_url(self.active_tab()) {
            self.record_last_web_url(&u);
        }
        let normalized = Self::normalize_settings_section(section);
        self.settings_section = normalized.to_string();
        self.close_menu();
        self.omega_popup_open = false;
        self.omega_popup_failed_view = false;
        self.devtools_panel_open = false;
        match normalized {
            "proxy" => {
                self.proxy_panel_error.clear();
                self.proxy_panel_status = self.proxy_manager.status_json().to_string();
            }
            "extensions" => {
                self.extensions_panel_error.clear();
            }
            _ => {}
        }
        if let Some(index) = self.tabs.iter().position(Self::tab_is_settings) {
            let _ = self.select_tab(index);
            return;
        }
        let mut tab = ShellTab::new_gallery(self.next_tab_id);
        self.next_tab_id += 1;
        tab.committed = Some(CommittedPage {
            target: ResolvedTarget {
                identity: "auto.settings".to_string(),
                display: "浏览器设置".to_string(),
                canonical: SHELL_ADDRESS_SETTINGS.to_string(),
                kind: ShellAppKind::Settings,
                web: None,
                add: None,
            },
            session: None,
            web: None,
        });
        tab.history.push(HistoryEntry {
            address: SHELL_ADDRESS_SETTINGS.to_string(),
            title: "浏览器设置".to_string(),
            route: HistoryRoute::App,
        });
        tab.cursor = 0;
        self.tabs.push(tab);
        self.activate_tab_index(self.tabs.len() - 1);
        self.mark_user_browsed_and_checkpoint();
    }

    pub fn select_settings_section(&mut self, section: &str) {
        match Self::normalize_settings_section(section) {
            "privacy" => {
                if Self::tab_is_settings(self.active_tab()) {
                    self.open_settings_section("privacy");
                } else {
                    self.open_browsing_data();
                }
            }
            "permissions" => {
                #[cfg(windows)]
                if self.site_permissions_available() {
                    self.read_site_permission_rules();
                }
                self.open_settings_section("permissions");
            }
            other => self.open_settings_section(other),
        }
    }

    fn close_settings_tab_if_active(&mut self) {
        if !Self::tab_is_settings(self.active_tab()) {
            return;
        }
        if self.tabs.len() > 1 {
            let _ = self.close_tab(self.active);
        } else {
            self.settings_section = "general".to_string();
            let _ = self.navigate("app://auto.gallery/");
        }
    }

    pub fn open_settings(&mut self) {
        self.open_settings_section("general");
    }

    /// 打开历史页：已有历史页签时聚焦该页签，否则新页签打开；
    /// 重复打开保留查询状态（可继续查询）。
    pub fn open_history(&mut self) {
        if let Some(index) = self.tabs.iter().position(Self::tab_is_history) {
            let _ = self.select_tab(index);
        } else {
            let mut tab = ShellTab::new_gallery(self.next_tab_id);
            self.next_tab_id += 1;
            tab.committed = Some(CommittedPage {
                target: ResolvedTarget {
                    identity: "auto.history".to_string(),
                    display: "浏览历史".to_string(),
                    canonical: SHELL_ADDRESS_HISTORY.to_string(),
                    kind: ShellAppKind::History,
                    web: None,
                    add: None,
                },
                session: None,
                web: None,
            });
            tab.history.push(HistoryEntry {
                address: SHELL_ADDRESS_HISTORY.to_string(),
                title: "浏览历史".to_string(),
                route: HistoryRoute::App,
            });
            tab.cursor = 0;
            self.tabs.push(tab);
            self.activate_tab_index(self.tabs.len() - 1);
            self.mark_user_browsed_and_checkpoint();
        }
        self.history_clear_confirm = false;
        self.reload_history_view();
    }

    fn reload_history_view(&mut self) {
        let (page, has_more) = self.history.page(
            &self.history_filter,
            None,
            crate::history_store::HISTORY_PAGE_SIZE,
        );
        self.history_view_records = page;
        self.history_view_has_more = has_more;
    }

    /// 标题/地址搜索（小写包含）；重置到最近一页。
    pub fn history_search(&mut self, filter: String) {
        self.history_filter = filter;
        self.reload_history_view();
    }

    /// 继续查看较早记录（游标分页）。
    pub fn history_load_more(&mut self) {
        let Some(last) = self.history_view_records.last() else {
            return;
        };
        let cursor = (last.visited_ms, last.id);
        let (mut page, has_more) = self.history.page(
            &self.history_filter,
            Some(cursor),
            crate::history_store::HISTORY_PAGE_SIZE,
        );
        self.history_view_records.append(&mut page);
        self.history_view_has_more = has_more;
    }

    /// 打开记录：新页签按原路由重开（计为新访问）；历史页保持可继续查询。
    pub fn history_open_record(&mut self, id: u64) -> Result<(), String> {
        let Some(record) = self.history.entries.iter().find(|e| e.id == id).cloned() else {
            return Err(format!("history open refused: no record {id}"));
        };
        self.new_tab();
        let webview_override = match record.route {
            HistoryRoute::WebView => Some(true),
            HistoryRoute::AutowebLegacy => Some(false),
            HistoryRoute::App | HistoryRoute::AddDoc => None,
        };
        self.navigate_with_mode_and_webview(&record.address, NavMode::New, None, webview_override)
    }

    /// 删除单条（稳定行 id）并刷新历史页。
    pub fn history_delete_record(&mut self, id: u64) -> bool {
        let removed = self.history_delete(id);
        if removed {
            self.reload_history_view();
        }
        removed
    }

    /// 清空全部须确认：第一次请求只置确认态。
    pub fn history_clear_request(&mut self) {
        self.history_clear_confirm = true;
    }

    pub fn history_clear_cancel(&mut self) {
        self.history_clear_confirm = false;
    }

    pub fn history_clear_confirmed(&mut self) {
        self.history_clear();
        self.history_clear_confirm = false;
        self.reload_history_view();
    }

    pub fn restore_session(&mut self) -> Result<(), String> {
        let Some(candidate) = self.recovery_candidate.take() else {
            return Err("restore refused: no session recovery candidate".to_string());
        };
        self.has_user_browsed = true;
        self.session_restored_count += 1;
        for tab in std::mem::take(&mut self.tabs) {
            if let Some(pending) = tab.pending {
                if let Some(cancel) = &pending.web {
                    cancel.store(true, Ordering::Relaxed);
                }
                drop(pending.ticket);
            }
            if let Some(session) = tab.committed.and_then(|page| page.session) {
                if let Err(error) = self.sessions.close_session(session) {
                    self.errors.push(format!("restore close old session: {error}"));
                }
            }
            #[cfg(windows)]
            if self.webview_probe_enabled() {
                self.webview_commands
                    .push(crate::webview_probe::WebViewCommand::CloseTab { tab_id: tab.id });
            }
        }
        self.tab_groups = candidate
            .snapshot
            .tab_groups
            .into_iter()
            .map(|mut g| {
                g.color = crate::page_tools::normalize_tab_group_color(&g.color).to_string();
                g
            })
            .collect();
        let max_grp = self
            .tab_groups
            .iter()
            .filter_map(|g| g.id.strip_prefix("grp-").and_then(|s| s.parse::<usize>().ok()))
            .max()
            .unwrap_or(0);
        self.next_group_id = self.next_group_id.max(max_grp + 1);
        for saved in candidate.snapshot.tabs {
            let mut tab = ShellTab::new_gallery(self.next_tab_id);
            self.next_tab_id += 1;
            tab.pinned = saved.pinned;
            tab.group_id = if saved.pinned {
                None
            } else {
                saved
                    .group_id
                    .clone()
                    .filter(|gid| self.tab_groups.iter().any(|g| &g.id == gid))
            };
            tab.deferred_restore = Some(saved);
            self.tabs.push(tab);
        }
        self.prune_empty_tab_groups();
        if self.tabs.is_empty() {
            self.new_gallery_tab();
        } else {
            let target_active = candidate
                .snapshot
                .active_index
                .min(self.tabs.len().saturating_sub(1));
            self.activate_tab_index(target_active);
        }
        self.publish_session_checkpoint(false);
        self.log(
            "session",
            "",
            format!("restored {} tab(s) (active {})", self.tabs.len(), self.active),
        );
        Ok(())
    }

    pub fn dismiss_session_recovery(&mut self) -> Result<(), String> {
        if self.recovery_candidate.take().is_none() {
            return Err("dismiss refused: no session recovery candidate".to_string());
        }
        self.has_user_browsed = true;
        self.session_dismissed = true;
        self.publish_session_checkpoint(false);
        self.log("session", "", "dismissed recovery candidate".to_string());
        Ok(())
    }

    // ----- 证据 -----

    pub fn session_host(&self) -> &AseSessionHost {
        &self.sessions
    }

    /// 证据 JSON（CPU 测试/窗口 exe 消费）。
    pub fn evidence(&self) -> serde_json::Value {
        let tabs: Vec<serde_json::Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                serde_json::json!({
                    "index": index,
                    "id": tab.id,
                    "title": tab.title(),
                    "committed_address": tab.committed_address(),
                    "deferred_restore": tab.deferred_restore.as_ref().map(|d| serde_json::json!({
                        "address": d.address, "title": d.title, "route": d.route,
                    })),
                    "webview_crashed": tab.webview_crashed,
                    "committed_session": tab.committed.as_ref().and_then(|p| p.session),
                    "pending": tab.pending.as_ref().map(|p| serde_json::json!({
                        "generation": p.generation,
                        "address": p.target.canonical,
                        "mode": format!("{:?}", p.mode),
                        "web": p.web.is_some(),
                    })),
                    "failure": tab.failure.as_ref().map(|f| serde_json::json!({
                        "address": f.address, "message": f.message,
                    })),
                    "committed_web": tab.committed.as_ref().and_then(|page| page.web.as_ref())
                        .map(|web| serde_json::json!({
                            "address": web.address, "canonical": web.canonical,
                            "title": web.title, "release": web.release,
                            "app_id": web.app_id, "sha256": web.sha256_hex,
                            "body_bytes": web.body.len(),
                        })),
                    "nav_generation": tab.nav_generation,
                    "preview": tab.preview.as_ref().map(|preview| serde_json::json!({
                        "identity": preview.identity,
                        "kind": preview.kind_label,
                        "path": preview.path,
                        "version": preview.version,
                        "revision": preview.revision,
                        "declared_sha256": preview.declared_sha256,
                        "sha256": preview.sha256,
                        "bytes": preview.bytes,
                        "body_bytes": preview.body.len(),
                    })),
                    "preview_error": tab.preview_error,
                    "history": tab.history.iter().map(|e| serde_json::json!({
                        "address": e.address, "title": e.title, "route": e.route,
                    })).collect::<Vec<_>>(),
                    "cursor": tab.cursor,
                })
            })
            .collect();
        serde_json::json!({
            "apps": self.apps.iter().map(|a| serde_json::json!({
                "identity": a.identity, "display": a.display,
                "kind": match &a.kind {
                    ShellAppKind::Node { path } => serde_json::json!({"node": path}),
                    ShellAppKind::Gallery => serde_json::json!("gallery"),
                    ShellAppKind::Start => serde_json::json!("start"),
                    ShellAppKind::WebDoc => serde_json::json!("webdoc"),
                    ShellAppKind::WebView => serde_json::json!("webview"),
                    ShellAppKind::Blank => serde_json::json!("blank"),
                    ShellAppKind::History => serde_json::json!("history"),
                    ShellAppKind::Settings => serde_json::json!("settings"),
                    ShellAppKind::ApeToolTab { .. } => serde_json::json!("ape_tool"),
                },
            })).collect::<Vec<_>>(),
            "web_in_flight": self.web_in_flight(),
            "fixture_root": self.fixture_root.to_string_lossy(),
            "config_root": self.store.root().to_string_lossy(),
            "history": {
                "load_state": self.history_load_state,
                "is_writer": self.is_session_writer,
                "writes_count": self.history_writes_count,
                "last_save_error": self.history_last_save_error,
                "dirty": self.history_dirty,
                "records": self.history.entries.iter().map(|e| serde_json::json!({
                    "id": e.id,
                    "visited_ms": e.visited_ms,
                    "title": e.title,
                    "address": e.address,
                    "route": e.route,
                    "display": e.display,
                })).collect::<Vec<_>>(),
            },
            "catalog": self.catalog.iter().map(|entry| serde_json::json!({
                "identity": entry.identity,
                "title": entry.title,
                "category": entry.category,
                "keywords": entry.keywords,
                "summary": entry.summary,
                "version": entry.version,
                "revision": entry.revision,
                "tutorial": entry.tutorial.as_ref().map(|doc| serde_json::json!({
                    "label": doc.label, "path": doc.path, "sha256": doc.sha256,
                })),
                "sources": entry.sources.iter().map(|doc| serde_json::json!({
                    "label": doc.label, "path": doc.path, "sha256": doc.sha256,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "catalog_filter": self.catalog_filter,
            "catalog_reads": self.catalog_reads,
            "catalog_bytes": self.catalog_bytes,
            "preview_log": self.preview_log.iter().map(|event| serde_json::json!({
                "tick": event.tick, "identity": event.identity, "kind": event.kind,
                "path": event.path, "sha256": event.sha256,
                "verified": event.verified, "message": event.message,
            })).collect::<Vec<_>>(),
            "todo_project": self.todo_project.as_ref().map(|root| root.to_string_lossy().into_owned()),
            "package_view": selected_package_view().is_some(),
            "tabs": tabs,
            "active_tab": self.active,
            "bookmarks": self.bookmarks,
            "favorites_bar": self.show_favorites_bar,
            "favorites_panel": self.favorites_panel_open,
            "open_menu": self.open_menu.map(|m| format!("{m:?}")),
            "hover_hint": self.hover_hint,
            "status_line": self.status_line(),
            "session_host": self.sessions.evidence(),
            "nav_log": self.nav_log.iter().map(|e| serde_json::json!({
                "tick": e.tick, "tab": e.tab, "generation": e.generation,
                "action": e.action, "address": e.address, "outcome": e.outcome,
            })).collect::<Vec<_>>(),
            "webview_probe": self.webview_evidence_json(),
            "downloads": crate::downloads::panel_evidence(&self.downloads_seen.read().unwrap_or_else(|p| p.into_inner())),
            "session_recovery": {
                "is_writer": self.is_session_writer,
                "load_state": self.session_load_state,
                "has_candidate": self.recovery_candidate.is_some(),
                "crashed": self.recovery_candidate.as_ref().is_some_and(|c| c.crashed),
                "candidate_tabs": self.recovery_candidate.as_ref().map_or(0, |c| c.snapshot.tabs.len()),
                "has_user_browsed": self.has_user_browsed,
                "writes_count": self.session_writes_count,
                "restored_count": self.session_restored_count,
                "dismissed": self.session_dismissed,
                "last_save_error": self.session_last_save_error,
            },
            "errors": self.errors,
        })
    }

    fn webview_evidence_json(&self) -> serde_json::Value {
        #[cfg(windows)]
        {
            if self.webview_probe_enabled() {
                crate::webview_probe::probe_evidence_snapshot()
                    .or_else(|| self.webview_evidence.clone())
                    .unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        }
        #[cfg(not(windows))]
        {
            serde_json::Value::Null
        }
    }
}

// ---------------------------------------------------------------------------
// 窗口组件：七区渲染 + 消息面（与脚本/测试同一 on 边界）
// ---------------------------------------------------------------------------

static SHELL_HOST: OnceLock<RwLock<Option<AutoscapeHost>>> = OnceLock::new();
/// 外壳渲染帧计数（真实渲染观察面）。
pub static AUTOSCAPE_FRAMES: AtomicUsize = AtomicUsize::new(0);

/// 地址栏输入框的确定性 focus id（与 iced 侧 `derive_input_id` 的
/// `auto_input_{placeholder}_{width}_{password}` 格式一致；placeholder 冻结
/// "地址"，无显式 width（经 style w-full 填充）→ 0，非密码 → false）。
pub fn address_input_id() -> String {
    format!("auto_input_{}_{}_{}", ADDRESS_PLACEHOLDER, 0, false)
}

const ADDRESS_PLACEHOLDER: &str = "地址";
/// 目录筛选输入框的确定性占位（与地址栏同族 id 规则；真窗脚本用消息面）。
const CATALOG_FILTER_PLACEHOLDER: &str = "筛选目录";

/// 安装外壳宿主（窗口进程一次）。
pub fn install_shell_host(host: AutoscapeHost) {
    let cell = SHELL_HOST.get_or_init(|| RwLock::new(None));
    *cell.write().unwrap() = Some(host);
}

/// 访问外壳宿主（窗口 tick/按钮与收口线程共用）。
pub fn with_shell_host<R>(f: impl FnOnce(&mut AutoscapeHost) -> R) -> Option<R> {
    let cell = SHELL_HOST.get()?;
    let mut guard = cell.write().ok()?;
    guard.as_mut().map(f)
}

#[derive(Clone, Debug)]
pub enum ShellMsg {
    MenuToggle(ShellMenu),
    MenuFileNewTab,
    MenuFileCloseTab,
    MenuViewFavoritesBar,
    MenuNavBack,
    MenuNavForward,
    MenuNavRefresh,
    MenuNavStop,
    MenuFavoritesAdd,
    MenuFavoritesPanel,
    AddressFocus,
    AddressEdited(String),
    AddressSubmit,
    AddressBack,
    AddressForward,
    AddressRefreshStop,
    ToolbarFavorite,
    ToolbarPanel,
    ToolbarWindowMenu,
    TabNew,
    TabSelect(usize),
    TabClose(usize),
    OpenAddress(String),
    HoverIn(String),
    HoverOut,
    FavoriteOpen(usize),
    FavoriteDelete(usize),
    RetryFailed,
    FrameClick(usize),
    CatalogFilter(String),
    PreviewTutorial(String),
    PreviewSource(String, usize),
    ClosePreview,
    Package(NodeDesktopMsg),
    ApeTabAction { ape_tab_id: String, action: String },
    ShellTick,
}

/// AutoScape 浏览器窗口：单真实宿主七区 + guest AutoFrame。菜单/地址/
/// 页签/收藏只发导航与外壳消息；业务事件入真实 980 typed 队列（与脚本
/// 注入同一边界）；受控步进只在窗口 tick 主线程。退出经系统窗口控制
/// （run_app 返回后由入口收口证据与全部会话）。
#[derive(Debug, Default)]
pub struct AutoscapeWindow;

impl Component for AutoscapeWindow {
    type Msg = ShellMsg;

    fn on(&mut self, msg: ShellMsg) {
        match msg {
            ShellMsg::MenuToggle(menu) => {
                let _ = with_shell_host(|h| h.toggle_menu(menu));
            }
            ShellMsg::MenuFileNewTab | ShellMsg::TabNew => {
                let _ = with_shell_host(|h| {
                    h.new_tab();
                });
            }
            ShellMsg::MenuFileCloseTab => {
                let _ = with_shell_host(|h| h.close_tab(h.active_index()));
            }
            ShellMsg::MenuViewFavoritesBar => {
                let _ = with_shell_host(|h| h.toggle_favorites_bar());
            }
            ShellMsg::MenuNavBack | ShellMsg::AddressBack => {
                let _ = with_shell_host(|h| h.back());
            }
            ShellMsg::MenuNavForward | ShellMsg::AddressForward => {
                let _ = with_shell_host(|h| h.forward());
            }
            ShellMsg::MenuNavRefresh => {
                let _ = with_shell_host(|h| h.refresh());
            }
            ShellMsg::MenuNavStop => {
                let _ = with_shell_host(|h| h.stop());
            }
            ShellMsg::AddressRefreshStop => {
                // 有进行中请求 → 停止；否则刷新（设计：刷新/停止共用）。
                let stopping = with_shell_host(|h| {
                    h.tabs()
                        .get(h.active_index())
                        .is_some_and(|tab| tab.pending.is_some())
                })
                .unwrap_or(false);
                let _ = with_shell_host(|h| if stopping { h.stop() } else { h.refresh() });
            }
            ShellMsg::MenuFavoritesAdd | ShellMsg::ToolbarFavorite => {
                let _ = with_shell_host(|h| h.add_favorite());
            }
            ShellMsg::MenuFavoritesPanel | ShellMsg::ToolbarPanel => {
                let _ = with_shell_host(|h| h.toggle_favorites_panel());
            }
            ShellMsg::ToolbarWindowMenu => {
                let _ = with_shell_host(|h| h.toggle_menu(ShellMenu::Window));
            }
            ShellMsg::AddressFocus => {
                let _ = with_shell_host(|h| h.request_address_focus());
            }
            ShellMsg::AddressEdited(text) => {
                let _ = with_shell_host(|h| h.address_edited(text));
            }
            ShellMsg::AddressSubmit => {
                let _ = with_shell_host(|h| h.submit_address());
            }
            ShellMsg::TabSelect(index) => {
                let _ = with_shell_host(|h| h.select_tab(index));
            }
            ShellMsg::TabClose(index) => {
                let _ = with_shell_host(|h| h.close_tab(index));
            }
            ShellMsg::OpenAddress(address) => {
                let _ = with_shell_host(|h| h.navigate(&address));
            }
            ShellMsg::HoverIn(address) => {
                let _ = with_shell_host(|h| h.hover_in(address));
            }
            ShellMsg::HoverOut => {
                let _ = with_shell_host(|h| h.hover_out());
            }
            ShellMsg::FavoriteOpen(index) => {
                let _ = with_shell_host(|h| h.open_favorite(index));
            }
            ShellMsg::FavoriteDelete(index) => {
                let _ = with_shell_host(|h| h.remove_favorite(index));
            }
            ShellMsg::RetryFailed => {
                let _ = with_shell_host(|h| h.retry_failed());
            }
            ShellMsg::FrameClick(target) => {
                let _ = with_shell_host(|h| h.click(target));
            }
            ShellMsg::CatalogFilter(text) => {
                let _ = with_shell_host(|h| h.set_catalog_filter(text));
            }
            ShellMsg::PreviewTutorial(identity) => {
                let _ = with_shell_host(|h| h.open_preview(&identity, PreviewKind::Tutorial));
            }
            ShellMsg::PreviewSource(identity, index) => {
                let _ = with_shell_host(|h| h.open_preview(&identity, PreviewKind::Source(index)));
            }
            ShellMsg::ClosePreview => {
                let _ = with_shell_host(|h| h.close_preview());
            }
            ShellMsg::Package(message) => {
                let _ = with_shell_host(|h| h.package_message(message));
            }
            ShellMsg::ApeTabAction { ape_tab_id, action } => {
                let _ = with_shell_host(|h| {
                    h.dispatch_ape_tab_event(&ape_tab_id, &action, serde_json::json!({}))
                });
            }
            ShellMsg::ShellTick => {
                let _ = with_shell_host(|h| h.step());
            }
        }
    }

    fn tick_interval_ms(&self) -> Option<u32> {
        let override_ms = auto_ui_runtime::ui::ace_node_desktop::tick_interval_override_ms();
        Some(
            with_shell_host(|host| host.shell_tick_interval_ms(override_ms))
                .unwrap_or(SHELL_TICK_IDLE_MS),
        )
    }

    fn tick_msg(&self) -> Option<ShellMsg> {
        Some(ShellMsg::ShellTick)
    }

    fn key_bindings(&self) -> std::collections::HashMap<String, String> {
        [
            ("Ctrl+T", "new_tab"),
            ("Ctrl+W", "close_tab"),
            ("Ctrl+D", "favorite_current"),
            ("Ctrl+L", "focus_address"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn key_message(&self, key: &str) -> Option<ShellMsg> {
        match key {
            "Ctrl+T" => Some(ShellMsg::TabNew),
            "Ctrl+W" => Some(ShellMsg::MenuFileCloseTab),
            "Ctrl+D" => Some(ShellMsg::ToolbarFavorite),
            "Ctrl+L" => Some(ShellMsg::AddressFocus),
            _ => None,
        }
    }

    fn take_focus_request(&mut self) -> Option<FocusRequest> {
        with_shell_host(|h| {
            if !h.focus_address {
                return None;
            }
            h.focus_address = false;
            let expected = h.focus_epoch.load(Ordering::Acquire);
            Some(FocusRequest::new(
                address_input_id(),
                Arc::clone(&h.focus_epoch),
                expected,
            ))
        })
        .flatten()
    }

    fn view(&self) -> View<ShellMsg> {
        AUTOSCAPE_FRAMES.fetch_add(1, Ordering::Relaxed);
        let snapshot = with_shell_host(|h| {
            (
                h.tabs()
                    .iter()
                    .map(|tab| {
                        (
                            tab.id,
                            tab.title().to_string(),
                            tab.committed_address().map(|s| s.to_string()),
                            tab.pending.is_some(),
                            tab.failure.as_ref().map(|f| f.message.clone()),
                        )
                    })
                    .collect::<Vec<_>>(),
                h.active_index(),
                h.address_editing().map(|s| s.to_string()),
                h.active_tab().committed_address().map(|s| s.to_string()),
                h.active_tab()
                    .committed
                    .as_ref()
                    .and_then(|page| page.web.clone()),
                h.bookmarks().to_vec(),
                h.favorites_bar_visible(),
                h.favorites_panel_open(),
                h.open_menu(),
                h.hover_hint().map(|s| s.to_string()),
                h.status_line(),
                h.apps().to_vec(),
                h.active_tab().preview.clone(),
                h.active_tab().preview_error.clone(),
                h.catalog().to_vec(),
                h.catalog_filter().to_string(),
                h.active_tab()
                    .committed
                    .as_ref()
                    .and_then(|p| match &p.target.kind {
                        ShellAppKind::ApeToolTab { ape_tab_id, .. } => {
                            h.ape_host().tab_snapshot(ape_tab_id)
                        }
                        _ => None,
                    }),
            )
        });
        let Some((
            tabs,
            active,
            editing,
            committed_address,
            web_doc,
            bookmarks,
            show_bar,
            panel_open,
            open_menu,
            hover_hint,
            status_line,
            apps,
            preview,
            preview_error,
            catalog,
            catalog_filter,
            ape_tab_snapshot,
        )) = snapshot
        else {
            return View::col()
                .padding(16)
                .child(View::text("AutoScape host not installed"))
                .build();
        };
        let narrow = auto_ui_runtime::ui::style::theme::window_width() < NARROW_WINDOW_PX;
        let effective_bar = show_bar && !narrow;

        let mut root = View::col().spacing(6).padding(8);

        // ── 区域 1：标题/菜单栏（窗口标题"AutoScape"由入口设置；菜单行在此）
        //    右端并置区域 3 工具（收藏当前页/收藏面板/窗口菜单 ⋯）。──
        let mut menu_row = View::row().spacing(4);
        menu_row = menu_row.child(View::text_styled("AutoScape", "font-bold"));
        for menu in [
            ShellMenu::File,
            ShellMenu::View,
            ShellMenu::Nav,
            ShellMenu::Favorites,
        ] {
            let style = if open_menu == Some(menu) {
                "px-2 py-1 rounded bg-accent text-accent-foreground"
            } else {
                "px-2 py-1 rounded bg-muted text-foreground"
            };
            menu_row = menu_row.child(View::button_styled(
                menu_label(menu),
                ShellMsg::MenuToggle(menu),
                style,
            ));
        }
        menu_row = menu_row
            .child(View::button_styled(
                "☆",
                ShellMsg::ToolbarFavorite,
                "px-2 py-1 rounded bg-secondary text-secondary-foreground",
            ))
            .child(View::button_styled(
                "收藏",
                ShellMsg::ToolbarPanel,
                "px-2 py-1 rounded bg-secondary text-secondary-foreground",
            ))
            .child(View::button_styled(
                "⋯",
                ShellMsg::ToolbarWindowMenu,
                "px-2 py-1 rounded bg-secondary text-secondary-foreground",
            ));
        root = root.child(menu_row.build());

        // 展开的菜单动作行（再次点击菜单名、切换页签或执行窗口菜单动作收起）。
        if let Some(menu) = open_menu {
            let menu_button = |label: &str, msg: ShellMsg| {
                View::button_styled(label, msg, "px-2 py-1 rounded bg-muted text-foreground")
            };
            let items: Vec<View<ShellMsg>> = match menu {
                ShellMenu::File => vec![
                    menu_button("新建页签", ShellMsg::TabNew),
                    menu_button("关闭页签", ShellMsg::MenuFileCloseTab),
                ],
                ShellMenu::View => vec![menu_button("收藏栏", ShellMsg::MenuViewFavoritesBar)],
                ShellMenu::Nav => vec![
                    menu_button("后退", ShellMsg::AddressBack),
                    menu_button("前进", ShellMsg::AddressForward),
                    menu_button("刷新", ShellMsg::MenuNavRefresh),
                    menu_button("停止", ShellMsg::MenuNavStop),
                ],
                ShellMenu::Favorites => vec![
                    menu_button("添加收藏", ShellMsg::ToolbarFavorite),
                    menu_button("收藏面板", ShellMsg::ToolbarPanel),
                ],
                // 窄窗收纳位：次要工具全部保持可达。
                ShellMenu::Window => vec![
                    menu_button("新建页签", ShellMsg::TabNew),
                    menu_button("关闭页签", ShellMsg::MenuFileCloseTab),
                    menu_button("后退", ShellMsg::AddressBack),
                    menu_button("前进", ShellMsg::AddressForward),
                    menu_button("刷新", ShellMsg::MenuNavRefresh),
                    menu_button("停止", ShellMsg::MenuNavStop),
                    menu_button("收藏栏", ShellMsg::MenuViewFavoritesBar),
                    menu_button("添加收藏", ShellMsg::ToolbarFavorite),
                    menu_button("收藏面板", ShellMsg::ToolbarPanel),
                ],
            };
            let mut row = View::row().spacing(4);
            for item in items {
                row = row.child(item);
            }
            root = root.child(row.build());
        }

        // ── 区域 2：地址栏（后退/前进/刷新-停止 + 输入；Ctrl+L 聚焦）──
        let pending = tabs
            .get(active)
            .map(|(_, _, _, pending, _)| *pending)
            .unwrap_or(false);
        let mut address_row = View::row().spacing(4);
        address_row = address_row
            .child(View::button_styled(
                "‹",
                ShellMsg::AddressBack,
                "px-2 py-1 rounded bg-muted text-foreground",
            ))
            .child(View::button_styled(
                "›",
                ShellMsg::AddressForward,
                "px-2 py-1 rounded bg-muted text-foreground",
            ))
            .child(View::button_styled(
                if pending { "✕" } else { "↻" },
                ShellMsg::AddressRefreshStop,
                "px-2 py-1 rounded bg-muted text-foreground",
            ));
        let shown = editing
            .clone()
            .or_else(|| committed_address.clone())
            .unwrap_or_default();
        address_row = address_row.child(
            View::input(ADDRESS_PLACEHOLDER)
                .value(shown)
                .on_text(ShellMsg::AddressEdited)
                .on_submit(ShellMsg::AddressSubmit)
                .style("w-full")
                .build(),
        );
        root = root.child(address_row.build());

        // ── 区域 4：页签行（窄窗截断标题；次要工具在 ⋯ 菜单）──
        let mut tabs_row = View::row().spacing(4);
        for (index, (id, title, _address, tab_pending, _failure)) in tabs.iter().enumerate() {
            let is_active = index == active;
            let style = if is_active {
                "px-3 py-1 rounded-t-lg bg-accent text-accent-foreground"
            } else {
                "px-3 py-1 rounded-t-lg bg-muted text-foreground"
            };
            let label = if narrow && title.chars().count() > 6 {
                let prefix: String = title.chars().take(6).collect();
                format!("{prefix}…")
            } else {
                title.clone()
            };
            let indicator = if *tab_pending { "…" } else { "" };
            tabs_row = tabs_row.child(View::button_styled(
                format!("{label}{indicator}"),
                ShellMsg::TabSelect(index),
                style,
            ));
            tabs_row = tabs_row.child(View::button_styled(
                format!("×{id}"),
                ShellMsg::TabClose(index),
                "px-1 py-1 rounded bg-destructive text-destructive-foreground",
            ));
        }
        tabs_row = tabs_row.child(View::button_styled(
            "＋",
            ShellMsg::TabNew,
            "px-2 py-1 rounded bg-primary text-primary-foreground",
        ));
        root = root.child(tabs_row.build());

        // ── 区域 5：收藏栏（窄窗自动收纳；⋯ 菜单/查看菜单可再开）──
        if effective_bar {
            let mut bar = View::row().spacing(4);
            if bookmarks.is_empty() {
                bar = bar.child(View::text_styled("收藏栏（空）", "text-sm"));
            }
            for (index, bookmark) in bookmarks.iter().enumerate() {
                bar = bar
                    .child(View::button_styled(
                        bookmark.title.clone(),
                        ShellMsg::FavoriteOpen(index),
                        "px-2 py-1 rounded bg-muted text-foreground",
                    ))
                    .child(View::button_styled(
                        "×",
                        ShellMsg::FavoriteDelete(index),
                        "px-1 py-1 rounded bg-destructive text-destructive-foreground",
                    ));
            }
            root = root.child(bar.build());
        }

        // ── 区域 6：中央内容区（+ 可收起的右侧收藏面板）──
        let mut body = View::row().spacing(6);
        let mut content = View::col().spacing(6);

        // 失败行（独立展示 + 重试入口；已提交内容保留在下方）。
        if let Some((_, _, _, _, Some(failure))) = tabs.get(active) {
            let mut failure_row = View::row().spacing(6);
            failure_row = failure_row
                .child(View::text_styled(
                    format!("导航失败: {failure}"),
                    "text-destructive",
                ))
                .child(View::button_styled(
                    "重试",
                    ShellMsg::RetryFailed,
                    "px-2 py-1 rounded bg-primary text-primary-foreground",
                ));
            content = content.child(failure_row.build());
        }
        if pending {
            content = content.child(View::text_styled("加载中…", "text-sm"));
        }
        // 内容视口：guest AutoFrame（全局 HOST 当前 session 的 AV 真值）或
        // 内建 Gallery 目录（非 guest 原生内容进入同一视口）。
        let committed_is_guest = committed_address.as_deref().is_some_and(|address| {
            apps.iter().any(|app| {
                app.canonical() == address && matches!(app.kind, ShellAppKind::Node { .. })
            })
        });
        // PLAN-1128：guest 用真实包视图（文本/载荷输入的受检投影；on 消息
        // 直接入 980 typed 队列），文字投影只作无包视图时的回退。
        let package_view = if committed_is_guest && preview.is_none() {
            selected_package_view()
        } else {
            None
        };
        if let Some(web) = web_doc {
            // 网络只读文档（PLAN-1119）：来源行 + 已验证 AutoDown 只读视图
            // （渲染前准入已拒图片/HTML/组件指令/越域链接——零隐式资源）。
            let mut doc = View::col().spacing(6).padding(12);
            doc = doc
                .child(View::text_styled(
                    format!("{} — {}（release {}）", web.title, web.address, web.release),
                    "text-sm",
                ))
                .child(View::text_styled(
                    format!("sha256 {}", web.sha256_hex),
                    "text-xs",
                ));
            doc = doc.child(auto_ui_runtime::ui::autodown_render::render_document::<
                ShellMsg,
            >(&web.body, true));
            content = content.child(doc.build());
        } else if let Some(preview) = preview {
            // PLAN-1128：教程/只读源码预览（已核登记摘要；零 guest）。
            let mut doc = View::col().spacing(6).padding(12);
            let mut head = View::row().spacing(6);
            head = head
                .child(View::button_styled(
                    "返回目录",
                    ShellMsg::ClosePreview,
                    "px-2 py-1 rounded bg-muted text-foreground",
                ))
                .child(View::text_styled(
                    format!(
                        "{} · {} · v{}",
                        preview.title, preview.kind_label, preview.version
                    ),
                    "font-bold",
                ));
            doc = doc.child(head.build());
            doc = doc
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
            doc = if preview.kind == PreviewKind::Tutorial {
                doc.child(auto_ui_runtime::ui::autodown_render::render_document::<
                    ShellMsg,
                >(&preview.body, true))
            } else {
                doc.child(View::text_styled(preview.body.clone(), "font-mono"))
            };
            content = content.child(doc.build());
        } else if committed_is_guest {
            if let Some(view) = package_view {
                content = content.child(view.map_msg(ShellMsg::Package));
            } else if let Some((texts, states, buttons, generation)) = current_session(|s| {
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
                        ShellMsg::FrameClick(target),
                        "px-2 py-1 rounded bg-secondary text-secondary-foreground",
                    ));
                }
                frame = frame.child(row.build());
                content = content.child(frame.build());
            }
        } else if let Some(error) = preview_error {
            // 预览不可用（摘要不符/缺失）：具名提示，不展示旧内容冒充当前版本。
            let mut row = View::row().spacing(6);
            row = row
                .child(View::text_styled(
                    format!("预览不可用: {error}"),
                    "text-destructive",
                ))
                .child(View::button_styled(
                    "返回目录",
                    ShellMsg::ClosePreview,
                    "px-2 py-1 rounded bg-muted text-foreground",
                ));
            content = content.child(row.build());
            content = content.child(gallery_index(&catalog, &catalog_filter));
        } else if let Some(ape_snap) = ape_tab_snapshot {
            let mut panel = View::col().spacing(6).padding(12);
            if !ape_snap.ok && !ape_snap.err.is_empty() {
                panel = panel.child(View::text_styled(
                    format!("APE 工具插件异常（已保留上一正常帧）: {}", ape_snap.err),
                    "text-destructive",
                ));
            }
            if let Some(node) = ape_snap.view.as_ref() {
                let tid = ape_snap.tab_id.clone();
                panel = panel.child(crate::ape_host::project_ui_node_to_view(node, &|act| {
                    ShellMsg::ApeTabAction {
                        ape_tab_id: tid.clone(),
                        action: act.to_string(),
                    }
                }));
            }
            content = content.child(panel.build());
        } else if committed_address.is_some() {
            content = content.child(gallery_index(&catalog, &catalog_filter));
        } else {
            content = content.child(View::text("新页签"));
        }

        body = body.child(content.build());
        // 可收起的右侧收藏面板。
        if panel_open {
            let mut panel = View::col().spacing(4).padding(8);
            panel = panel.child(View::text_styled("收藏", "font-bold"));
            if bookmarks.is_empty() {
                panel = panel.child(View::text_styled("（空）", "text-sm"));
            }
            for (index, bookmark) in bookmarks.iter().enumerate() {
                panel = panel.child(View::text_styled(
                    format!("{} — {}", bookmark.title, bookmark.address),
                    "text-sm",
                ));
                let mut row = View::row().spacing(4);
                row = row
                    .child(View::button_styled(
                        "打开",
                        ShellMsg::FavoriteOpen(index),
                        "px-2 py-1 rounded bg-primary text-primary-foreground",
                    ))
                    .child(View::button_styled(
                        "删除",
                        ShellMsg::FavoriteDelete(index),
                        "px-2 py-1 rounded bg-destructive text-destructive-foreground",
                    ));
                panel = panel.child(row.build());
            }
            body = body.child(panel.build());
        }
        root = root.child(body.build());

        // ── 区域 7：底部状态栏（悬停目标 > 错误/加载/已提交来源；右端就绪）──
        let mut status = View::row().spacing(8);
        status = status
            .child(View::text_styled(status_line, "text-sm"))
            .child(View::text_styled(
                if hover_hint.is_some() { "" } else { "就绪" },
                "text-sm",
            ));
        root = root.child(status.build());

        root.build()
    }
}

/// PLAN-1128：内建 Gallery 目录索引（轻量登记卡片 + 关键词筛选 + 教程/源码
/// 预览入口）。本函数不读任何文件、不建会话——预览由显式消息触发。
fn gallery_index(catalog: &[CatalogEntry], filter: &str) -> View<ShellMsg> {
    let mut gallery = View::col().spacing(8).padding(12);
    gallery = gallery
        .child(View::text_styled("Gallery", "text-lg font-bold"))
        .child(View::text_styled(
            "本地应用目录（筛选不装载；预览只读所选资料；打开才准备应用）",
            "text-sm",
        ))
        .child(
            View::input(CATALOG_FILTER_PLACEHOLDER)
                .value(filter.to_string())
                .on_text(ShellMsg::CatalogFilter)
                .style("w-full")
                .build(),
        );
    let mut cards = View::row().spacing(8);
    for entry in catalog.iter().filter(|entry| entry.matches(filter)) {
        let canonical = entry.canonical();
        let mut card = View::col().spacing(2);
        card = card
            .child(View::text_styled(entry.title.clone(), "font-bold"))
            .child(View::text_styled(
                format!("{} · v{}", entry.category, entry.version),
                "text-sm",
            ))
            .child(View::text_styled(canonical.clone(), "text-sm"))
            .child(View::text_styled(entry.summary.clone(), "text-xs"));
        let mut actions = View::row().spacing(4);
        actions = actions.child(View::button_styled(
            "打开",
            ShellMsg::OpenAddress(canonical.clone()),
            "px-2 py-1 rounded bg-primary text-primary-foreground",
        ));
        if entry.tutorial.is_some() {
            actions = actions.child(View::button_styled(
                "教程",
                ShellMsg::PreviewTutorial(entry.identity.clone()),
                "px-2 py-1 rounded bg-secondary text-secondary-foreground",
            ));
        }
        for (index, doc) in entry.sources.iter().enumerate() {
            actions = actions.child(View::button_styled(
                format!("源码·{}", doc.label),
                ShellMsg::PreviewSource(entry.identity.clone(), index),
                "px-2 py-1 rounded bg-secondary text-secondary-foreground",
            ));
        }
        let card = card.child(actions.build()).build();
        // 悬停命中区：进入/离开 → 状态栏目标提示（七区语义）。
        let hovered = View::MouseArea {
            content: Box::new(card),
            on_enter: Some(ShellMsg::HoverIn(canonical.clone())),
            on_exit: Some(ShellMsg::HoverOut),
            on_double_click: None,
            on_click: Some(ShellMsg::OpenAddress(canonical.clone())),
            on_context_menu: None,
            on_release: None,
            on_move: None,
            logical_extent: None,
            style: Some(
                auto_ui_runtime::ui::style::Style::parse("p-3 rounded-lg border bg-card")
                    .expect("frozen card style"),
            ),
        };
        cards = cards.child(hovered);
    }
    gallery = gallery.child(cards.build());
    gallery.build()
}

fn menu_label(menu: ShellMenu) -> &'static str {
    match menu {
        ShellMenu::File => "文件",
        ShellMenu::View => "查看",
        ShellMenu::Nav => "导航",
        ShellMenu::Favorites => "收藏",
        ShellMenu::Window => "⋯",
    }
}


#[cfg(all(test, windows))]
mod plan057_tests {
    use super::*;
    use std::time::Instant;

    struct ProbeGuard;
    impl Drop for ProbeGuard {
        fn drop(&mut self) {
            crate::webview_probe::test_reset_probe_for_step();
        }
    }

    fn probe_opts(dir: &std::path::Path) -> crate::webview_probe::WebViewProbeOptions {
        crate::webview_probe::WebViewProbeOptions {
            enabled: true,
            profile_dir: dir.join("wv-profile"),
            ..Default::default()
        }
    }

    #[test]
    fn p057_v01_step_with_50k_logs_builds_zero_snapshots_and_evidence_on_demand() {
        let case_start = Instant::now();
        let _guard = ProbeGuard;
        let tmp = tempfile::tempdir().unwrap();
        let opts = probe_opts(tmp.path());
        crate::webview_probe::test_seed_probe_for_step(&opts, 50_000);
        let fixture = resolve_fixture_root().expect("fixture root");
        let mut host = AutoscapeHost::with_roots(fixture, tmp.path().join("config"))
            .with_webview_probe(opts);
        host.webview_sync_started = true;

        host.step();
        assert_eq!(
            crate::webview_probe::test_probe_snapshot_builds(),
            1,
            "first sync seeds cross-thread cache once"
        );
        let (meta_len, cb_len) = crate::webview_probe::test_probe_log_lengths();
        assert_eq!(meta_len, 4096, "response_metadata must be trimmed by tick");
        assert_eq!(cb_len, 4096, "callbacks must be trimmed by tick");

        let builds_after_seed = crate::webview_probe::test_probe_snapshot_builds();
        let t0 = Instant::now();
        for _ in 0..5 {
            host.step();
        }
        let elapsed = t0.elapsed();
        assert_eq!(
            crate::webview_probe::test_probe_snapshot_builds(),
            builds_after_seed,
            "steady-state step() must not build full evidence snapshots after cache seeded"
        );
        eprintln!(
            "p057_v01 5 steady steps with seeded cache elapsed: {:.3}ms",
            elapsed.as_secs_f64() * 1000.0
        );

        let ev = host.evidence();
        assert!(ev["webview_probe"].is_object());
        assert_eq!(
            crate::webview_probe::test_probe_snapshot_builds(),
            builds_after_seed + 1,
            "explicit UI-thread evidence() builds one fresh snapshot on demand"
        );
        assert_eq!(
            ev["webview_probe"]["response_metadata"].as_array().map(|a| a.len()),
            Some(4096)
        );
        let _ = host.close_all();
        drop(host);
        drop(tmp);
        eprintln!("p057_v01 case total elapsed (incl close_all/drop): {:.3}s", case_start.elapsed().as_secs_f64());
    }

    #[test]
    fn p057_v02_wait_eval_queries_live_script_results_without_snapshot() {
        let case_start = Instant::now();
        let _guard = ProbeGuard;
        let tmp = tempfile::tempdir().unwrap();
        let opts = probe_opts(tmp.path());
        crate::webview_probe::test_seed_probe_for_step(&opts, 0);
        let fixture = resolve_fixture_root().expect("fixture root");
        let host = AutoscapeHost::with_roots(fixture, tmp.path().join("config"))
            .with_webview_probe(opts);
        let key_action = ShellAction::WebViewWaitEval("p057_key".to_string());
        let other_action = ShellAction::WebViewWaitEval("other_key".to_string());
        assert!(!host.wait_action_satisfied(&key_action));
        assert!(!host.wait_action_satisfied(&other_action));
        crate::webview_probe::test_insert_script_result("p057_key");
        assert!(host.wait_action_satisfied(&key_action));
        assert!(!host.wait_action_satisfied(&other_action));
        assert_eq!(crate::webview_probe::test_probe_snapshot_builds(), 0);
        eprintln!("p057_v02 case total elapsed: {:.3}s", case_start.elapsed().as_secs_f64());
    }
}


#[cfg(all(test, windows))]
mod plan057_xthread_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    struct ProbeGuard;
    impl Drop for ProbeGuard {
        fn drop(&mut self) {
            crate::webview_probe::test_reset_probe_for_step();
        }
    }

    #[test]
    fn p057_v06_cross_thread_evidence_ondemand_and_close_clean_state() {
        let started = Instant::now();
        let _guard = ProbeGuard;
        let tmp = tempfile::tempdir().unwrap();
        let opts = crate::webview_probe::WebViewProbeOptions {
            enabled: true,
            profile_dir: tmp.path().join("wv-profile"),
            ..Default::default()
        };
        crate::webview_probe::test_seed_probe_for_step(&opts, 0);
        let fixture = resolve_fixture_root().expect("fixture root");
        let mut host = AutoscapeHost::with_roots(fixture, tmp.path().join("config"))
            .with_webview_probe(opts);
        host.webview_sync_started = true;

        host.install_script(vec![(1, ShellAction::WebViewWaitEval("late_key".to_string()))]);
        host.step();
        assert!(!host.script_done(), "script must be waiting on unsatisfied late_key at tick 1");

        crate::webview_probe::test_insert_script_result("late_key");
        assert!(host.webview_commands.is_empty(), "completion-edge test requires zero queued commands");

        host.step();
        assert!(host.script_done(), "script must reach completion edge after late_key inserted");
        let builds_after_edge = crate::webview_probe::test_probe_snapshot_builds();
        assert!(builds_after_edge >= 2, "completion edge should refresh cache once beyond seed build");

        for _ in 0..3 {
            host.step();
        }
        assert_eq!(
            crate::webview_probe::test_probe_snapshot_builds(),
            builds_after_edge,
            "steady ticks after completion edge must not rebuild evidence snapshots"
        );

        let shared = Arc::new(Mutex::new(host));
        let before_cross = {
            let shared2 = Arc::clone(&shared);
            std::thread::spawn(move || shared2.lock().unwrap().evidence())
                .join()
                .unwrap()
        };
        let wp = &before_cross["webview_probe"];
        assert!(wp.is_object(), "cross-thread evidence must fall back to UI cache: {wp}");
        assert_eq!(wp["script_results"]["late_key"]["ok"], true, "completion-edge key must be in cross-thread cache: {wp}");
        assert_eq!(wp["closed_cleanly"], false);
        assert_eq!(
            crate::webview_probe::test_probe_snapshot_builds(),
            builds_after_edge,
            "cross-thread evidence read must not build snapshots on UI thread"
        );

        crate::webview_probe::test_insert_script_result("s2");
        {
            let h = shared.lock().unwrap();
            let builds_before = crate::webview_probe::test_probe_snapshot_builds();
            let live = h.evidence();
            assert_eq!(live["webview_probe"]["script_results"]["s2"]["ok"], true, "UI evidence must see s2 without another tick");
            assert_eq!(crate::webview_probe::test_probe_snapshot_builds(), builds_before + 1);
        }

        {
            let mut h = shared.lock().unwrap();
            h.close_all().expect("close_all");
        }
        let after_cross = {
            let shared2 = Arc::clone(&shared);
            std::thread::spawn(move || shared2.lock().unwrap().evidence())
                .join()
                .unwrap()
        };
        assert_eq!(after_cross["webview_probe"]["closed_cleanly"], true);
        assert_eq!(after_cross["webview_probe"]["live_controllers"], 0);
        assert_eq!(after_cross["webview_probe"]["script_results"]["s2"]["ok"], true);

        drop(shared);
        drop(tmp);
        let secs = started.elapsed().as_secs_f64();
        eprintln!("p057_v06_cross_thread_evidence_ondemand_and_close_clean_state elapsed: {secs:.3}s");
        assert!(secs <= 10.0);
    }
}


#[cfg(test)]
mod idle_tick_tests {
    use super::*;

    #[test]
    fn p058_idle_tick_adaptive_interval_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let fixture = resolve_fixture_root().expect("fixture root");
        let mut host = AutoscapeHost::with_roots(fixture.clone(), tmp.path().join("cfg"));
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);
        assert_eq!(host.shell_tick_interval_ms(Some(55)), 55);
        assert_eq!(host.shell_tick_interval_ms(Some(0)), SHELL_TICK_IDLE_MS);

        host.install_script(vec![(50, ShellAction::SelectTab(0))]);
        assert!(!host.script_done());
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_FAST_MS);
        host.install_script(Vec::new());
        assert!(host.script_done());
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);

        let target = host.tabs[0].committed.as_ref().unwrap().target.clone();
        host.tabs[0].pending = Some(PendingNav {
            generation: 1,
            target,
            mode: NavMode::New,
            target_cursor: None,
            ticket: None,
            web: None,
            is_webview: true,
            webview_streaming: false,
            visit: false,
        });
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_FAST_MS);
        host.tabs[0].pending = None;
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);

        #[cfg(windows)]
        {
            let mut wv_host = AutoscapeHost::with_roots(fixture.clone(), tmp.path().join("cfg-wv-cmd"))
                .with_webview_probe(crate::webview_probe::WebViewProbeOptions { enabled: true, ..Default::default() });
            wv_host.webview_commands.push(crate::webview_probe::WebViewCommand::CancelSitePermissions { tab_id: wv_host.tabs[0].id });
            assert_eq!(wv_host.shell_tick_interval_ms(None), SHELL_TICK_FAST_MS);
            wv_host.webview_commands.clear();
            assert_eq!(wv_host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);

            // F1: hosts without webview probe options never drain webview_commands; they must not pin fast tick.
            let mut no_wv_host = AutoscapeHost::with_roots(fixture.clone(), tmp.path().join("cfg-no-wv"));
            no_wv_host.webview_commands.push(crate::webview_probe::WebViewCommand::CancelSitePermissions { tab_id: 999 });
            assert_eq!(no_wv_host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);
        }
    }

    #[cfg(windows)]
    #[test]
    fn p058_clock_active_and_hidden_tick_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let fixture = resolve_fixture_root().expect("fixture root");
        let mut host = AutoscapeHost::with_roots(fixture, tmp.path().join("cfg"));
        host.navigate("app://auto.demo.clock/").expect("open clock");
        for _ in 0..30 {
            host.step();
            if host.session_host().clock_wake().is_some() && !host.active_tab().pending.is_some() {
                break;
            }
        }
        assert!(host.session_host().clock_wake().is_some(), "clock should be active after open");
        assert!(!host.tabs.iter().any(|t| t.pending.is_some()), "clock committed before interval check");
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_CLOCK_MS);

        host.sessions.deselect().expect("deselect clock");
        assert!(host.session_host().clock_wake().is_none());
        assert_eq!(host.shell_tick_interval_ms(None), SHELL_TICK_IDLE_MS);
        let _ = host.close_all();
    }
}
