//! PLAN-004 Windows 系统 WebView2 Evergreen 最小可复用探针适配器。
//!
//! 仅在显式开启 `--webview-probe` 时启用；默认启动路径不初始化 COM/WebView2。
//!
//! 职责：
//! - 在独立 Win32 UI 线程（STA）上惰性创建 `ICoreWebView2Environment` 与每页签
//!   `ICoreWebView2Controller`（纯本地 Gallery/App 页签零创建）。
//! - 导航前关闭 `AreHostObjectsAllowed` 与 `IsWebMessageEnabled`，并在
//!   `NavigationStarting` 拦截非 `http`/`https` scheme（如 `app://`、`add://`）。
//! - 按 `(tab_id, nav_generation)` 采纳 `NavigationCompleted` / `SourceChanged` /
//!   `DocumentTitleChanged` / `HistoryChanged` / `WebResourceResponseReceived`。
//! - 所有 COM/Win32 调用均在释放内部状态借用之后执行，避免 `GotFocus`/`LostFocus`/
//!   `NavigationStarting` 同步回调重入。

mod permissions;
mod browsing_data_platform;
mod downloads_popup;
use crate::site_permissions::{PermissionAnswer, PermissionPrompt};
use serde_json::json;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString,
    ICoreWebView2, ICoreWebView2Controller, ICoreWebView2Controller2,
    ICoreWebView2DevToolsProtocolEventReceiver, ICoreWebView2Environment,
    ICoreWebView2Environment5, ICoreWebView2Environment8, ICoreWebView2Environment9,
    ICoreWebView2EnvironmentOptions, ICoreWebView2_11, ICoreWebView2_2, ICoreWebView2_7,
    ICoreWebView2_8, ICoreWebView2NavigationCompletedEventArgs2,
    ICoreWebView2NavigationStartingEventArgs3,
    COREWEBVIEW2_COLOR,
    COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD, COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT,
    COREWEBVIEW2_NAVIGATION_KIND_RELOAD,
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_KIND_BROWSER, COREWEBVIEW2_PROCESS_KIND_RENDERER,
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
};
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler,
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BrowserProcessExitedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, ContainsFullScreenElementChangedEventHandler,
    ContentLoadingEventHandler, ContextMenuRequestedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    CustomItemSelectedEventHandler, DevToolsProtocolEventReceivedEventHandler,
    DOMContentLoadedEventHandler,
    DocumentTitleChangedEventHandler, ExecuteScriptCompletedHandler, FocusChangedEventHandler,
    HistoryChangedEventHandler, IsDocumentPlayingAudioChangedEventHandler,
    IsMutedChangedEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PrintToPdfCompletedHandler, ProcessFailedEventHandler,
    SourceChangedEventHandler, WebResourceRequestedEventHandler,
    WebResourceResponseReceivedEventHandler, WebResourceResponseViewGetContentCompletedHandler,
    WindowCloseRequestedEventHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, E_POINTER, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, UpdateWindow, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_NORMAL,
    HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::Com::{CoInitializeEx, IStream, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ADD,
    VK_CONTROL, VK_ESCAPE, VK_F11, VK_F12, VK_F4, VK_F5, VK_F6, VK_HOME, VK_LEFT, VK_MENU,
    VK_NEXT, VK_NUMPAD0, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR, VK_RIGHT, VK_SHIFT,
    VK_SUBTRACT, VK_TAB,
};
const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EnumWindows, GetClientRect, GetSystemMetrics, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadCursorW,
    PeekMessageW, PostMessageW, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_WNDPROC, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOP, IDC_ARROW,
    MA_NOACTIVATE, MSG, NCCALCSIZE_PARAMS, PM_REMOVE, SM_CXPADDEDBORDER, SM_CXSIZEFRAME,
    SM_CYSIZEFRAME, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WM_CLOSE,
    WM_DESTROY, WM_ENDSESSION,
    WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_PAINT, WM_QUERYENDSESSION, WM_SIZE, WNDCLASSW, WNDCLASS_STYLES, WNDPROC,
    WINDOW_EX_STYLE, WS_BORDER, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};

#[derive(Clone, Debug)]
pub struct WebViewProbeOptions {
    pub enabled: bool,
    pub desktop_mode: bool,
    pub probe_mode: bool,
    pub profile_dir: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub spki_pin: Option<String>,
    pub proxy_args: Vec<String>,
}

impl Default for WebViewProbeOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            desktop_mode: false,
            probe_mode: false,
            profile_dir: PathBuf::new(),
            runtime_dir: None,
            spki_pin: None,
            proxy_args: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum WebViewCommand {
    Navigate {
        tab_id: usize,
        generation: u64,
        url: String,
    },
    GoBack {
        tab_id: usize,
        generation: u64,
    },
    GoForward {
        tab_id: usize,
        generation: u64,
    },
    Reload {
        tab_id: usize,
        generation: u64,
    },
    Stop {
        tab_id: usize,
    },
    CloseTab {
        tab_id: usize,
    },
    AnswerSitePermission {
        id: i32,
        answer: PermissionAnswer,
    },
    CancelSitePermissions { tab_id: usize },
    /// PLAN-019：关闭待确认的浏览数据操作（未确认的请求从未到引擎）。
    CancelBrowsingData,
    /// PLAN-019：清除某个站点的 Cookies / 站点存储，或本配置的网页缓存。
    ClearBrowsingData { request: crate::browsing_data::ClearRequest },
    Eval {
        tab_id: usize,
        key: String,
        script: String,
    },
    FocusWebView {
        tab_id: usize,
    },
    FocusAddressBar,
    ResizeWindow {
        width: i32,
        height: i32,
    },
    WindowMinimize,
    WindowMaximizeToggle,
    WindowClose,
    CrashRenderer {
        tab_id: usize,
    },
    /// 仅探针：终止 GPU 进程，验证非内容进程故障不隔离页签。
    CrashGpu,
    CrashBrowser,
    /// PLAN-022：应用新的代理启动参数并在需要时受控重建共享环境。
    ApplyProxyArgs {
        proxy_args: Vec<String>,
    },
    /// PLAN-023：呼出 WebView2 原生 Chromium DevTools 窗口。
    OpenDevTools {
        tab_id: usize,
    },
    /// PLAN-025：设置指定页签 WebView2 缩放比例。
    SetZoomFactor {
        tab_id: usize,
        factor: f64,
    },
    /// PLAN-025：在指定页签 WebView2 内执行安全页内查找。
    FindInPage {
        tab_id: usize,
        query: String,
        forward: bool,
        clear: bool,
    },
    /// PLAN-026：导出当前 WebView2 页面为 PDF。
    PrintToPdf {
        tab_id: usize,
        output_path: String,
    },
    /// PLAN-026：静音 / 取消静音当前 WebView2 页签。
    SetMuted {
        tab_id: usize,
        muted: bool,
    },
    /// PLAN-026：从当前 WebView2 页签提取正文 HTML（转 AutoDown 原生阅读模式）。
    ExtractReader {
        tab_id: usize,
    },
    /// PLAN-072：从当前 WebView2 页签离屏净化并提取富 AutoDown 网页剪藏内容。
    ExtractClip {
        tab_id: usize,
        mode: crate::web_clipper::ClipMode,
    },
    /// PLAN-074：向当前 WebView2 页签重放已持久化的划词高亮。
    ReplayHighlights {
        tab_id: usize,
        items_json: String,
    },
    /// PLAN-076：在匹配的 WebView2 网页自动注入已启用的 TS/JS 用户脚本。
    ExecuteUserscript {
        tab_id: usize,
        script_id: String,
        js: String,
    },
    /// PLAN-027：通用 WebView2 CDP 协议透传。
    CdpSend {
        request_id: u64,
        tab_id: usize,
        method: String,
        params_json: String,
    },
    /// PLAN-027：更新 WebView2 资源阻断策略（AI 省流模式）。
    SetResourceBlockPolicy {
        policy: crate::headless::ResourceBlockPolicy,
    },
    SetPrivacyShield {
        enabled: bool,
    },
    /// PLAN-062: Update logical viewport & DPI scale for offscreen desktop WebView2.
    SetDesktopViewport {
        width: f32,
        height: f32,
        scale: f32,
    },
    /// PLAN-062: Notify offscreen desktop WebView2 of virtual window visibility.
    SetDesktopVisible {
        visible: bool,
    },
    /// PLAN-062: Synthesized pointer/wheel/keyboard/IME input forwarded via CDP.
    DesktopInput {
        tab_id: usize,
        event: DesktopWebInput,
    },
    /// PLAN-068: Execute a trusted host-generated credential vault script (autofill / picker sync).
    /// Unlike `Eval`, this is allowed outside `--webview-probe` because script bodies come solely
    /// from `credential_vault::build_*` builders with double origin checks and JSON escaping.
    ExecuteVaultScript {
        tab_id: usize,
        script: String,
    },
    /// PLAN-068: Push redacted `{ id, username, has_totp }` summaries (ZERO passwords) to the
    /// tab's nonce-scoped CDP vault picker closure.
    SyncVaultPicker {
        tab_id: usize,
        origin: String,
        locked: bool,
        has_vault_file: bool,
        items: Vec<crate::credential_vault::AutofillMatchSummary>,
    },
}

/// PLAN-062: Pure desktop surface key for `live-surface://<key>` and `media_poster`.
pub fn desktop_surface_key(tab_id: usize) -> String {
    format!("live:autoscape-wv-{tab_id}")
}

/// PLAN-062: Synthesized input events forwarded to an offscreen WebView2 tab over CDP.
#[derive(Clone, Debug)]
pub enum DesktopWebInput {
    MouseMove {
        x: f64,
        y: f64,
        modifiers: u8,
    },
    MouseDown {
        x: f64,
        y: f64,
        button: &'static str,
        click_count: i32,
        modifiers: u8,
    },
    MouseUp {
        x: f64,
        y: f64,
        button: &'static str,
        click_count: i32,
        modifiers: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        modifiers: u8,
    },
    KeyDown {
        vk: u32,
        modifiers: u8,
    },
    KeyUp {
        vk: u32,
        modifiers: u8,
    },
    InsertText {
        text: String,
    },
    ImePreedit {
        text: String,
    },
    ImeCancel,
}

/// PLAN-062: Convert AutoUI wire modifier bits (Shift=1, Ctrl=2, Alt=4, Meta=8)
/// to CDP modifier bits (Alt=1, Ctrl=2, Meta=4, Shift=8).
pub fn wire_modifiers_to_cdp(wire_mods: u8) -> u8 {
    let mut cdp = 0u8;
    if wire_mods & 1 != 0 {
        cdp |= 8; // Shift
    }
    if wire_mods & 2 != 0 {
        cdp |= 2; // Ctrl
    }
    if wire_mods & 4 != 0 {
        cdp |= 1; // Alt
    }
    if wire_mods & 8 != 0 {
        cdp |= 4; // Meta
    }
    cdp
}

/// PLAN-062: Map Windows virtual-key code to CDP `(key, code)` strings.
pub fn vk_to_cdp_key(vk: u32) -> (&'static str, &'static str) {
    match vk {
        0x08 => ("Backspace", "Backspace"),
        0x09 => ("Tab", "Tab"),
        0x0D => ("Enter", "Enter"),
        0x1B => ("Escape", "Escape"),
        0x20 => (" ", "Space"),
        0x21 => ("PageUp", "PageUp"),
        0x22 => ("PageDown", "PageDown"),
        0x23 => ("End", "End"),
        0x24 => ("Home", "Home"),
        0x25 => ("ArrowLeft", "ArrowLeft"),
        0x26 => ("ArrowUp", "ArrowUp"),
        0x27 => ("ArrowRight", "ArrowRight"),
        0x28 => ("ArrowDown", "ArrowDown"),
        0x2D => ("Insert", "Insert"),
        0x2E => ("Delete", "Delete"),
        0x30 => ("0", "Digit0"),
        0x31 => ("1", "Digit1"),
        0x32 => ("2", "Digit2"),
        0x33 => ("3", "Digit3"),
        0x34 => ("4", "Digit4"),
        0x35 => ("5", "Digit5"),
        0x36 => ("6", "Digit6"),
        0x37 => ("7", "Digit7"),
        0x38 => ("8", "Digit8"),
        0x39 => ("9", "Digit9"),
        0x41 => ("a", "KeyA"),
        0x42 => ("b", "KeyB"),
        0x43 => ("c", "KeyC"),
        0x44 => ("d", "KeyD"),
        0x45 => ("e", "KeyE"),
        0x46 => ("f", "KeyF"),
        0x47 => ("g", "KeyG"),
        0x48 => ("h", "KeyH"),
        0x49 => ("i", "KeyI"),
        0x4A => ("j", "KeyJ"),
        0x4B => ("k", "KeyK"),
        0x4C => ("l", "KeyL"),
        0x4D => ("m", "KeyM"),
        0x4E => ("n", "KeyN"),
        0x4F => ("o", "KeyO"),
        0x50 => ("p", "KeyP"),
        0x51 => ("q", "KeyQ"),
        0x52 => ("r", "KeyR"),
        0x53 => ("s", "KeyS"),
        0x54 => ("t", "KeyT"),
        0x55 => ("u", "KeyU"),
        0x56 => ("v", "KeyV"),
        0x57 => ("w", "KeyW"),
        0x58 => ("x", "KeyX"),
        0x59 => ("y", "KeyY"),
        0x5A => ("z", "KeyZ"),
        0x70 => ("F1", "F1"),
        0x71 => ("F2", "F2"),
        0x72 => ("F3", "F3"),
        0x73 => ("F4", "F4"),
        0x74 => ("F5", "F5"),
        0x75 => ("F6", "F6"),
        0x76 => ("F7", "F7"),
        0x77 => ("F8", "F8"),
        0x78 => ("F9", "F9"),
        0x79 => ("F10", "F10"),
        0x7A => ("F11", "F11"),
        0x7B => ("F12", "F12"),
        _ => ("Unidentified", ""),
    }
}

#[derive(Clone, Debug)]
pub enum WebViewOutcome {
    Started {
        tab_id: usize,
        generation: u64,
        url: String,
    },
    /// PLAN-056: Document committed and streaming parse/paint has started (before `window.onload`).
    ContentLoading {
        tab_id: usize,
        generation: u64,
        url: String,
    },
    Committed {
        tab_id: usize,
        generation: u64,
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
        /// PLAN-014：本次顶层导航的 `COREWEBVIEW2_NAVIGATION_KIND`（正向区分
        /// 新文档导航与遍历/刷新）。
        nav_kind: i32,
    },
    StateUpdated {
        tab_id: usize,
        url: Option<String>,
        title: Option<String>,
        can_go_back: Option<bool>,
        can_go_forward: Option<bool>,
    },
    Failed {
        tab_id: usize,
        generation: u64,
        url: String,
        message: String,
        web_error_status: i32,
    },
    SchemeBlocked {
        tab_id: usize,
        generation: u64,
        uri: String,
        scheme: String,
    },
    AutoDownHandoff {
        tab_id: usize,
        generation: u64,
        url: String,
        title: String,
        body: String,
        sha256_hex: String,
        redirect_urls: Vec<String>,
        status_code: i32,
        content_type: String,
        vary: Option<String>,
    },
    FocusAddressBarRequested,
    OpenNewTab {
        opener_tab_id: usize,
        url: String,
    },
    MenuCommand(String),
    MenuDismissed,
    SitePermissionPrompt(Option<PermissionPrompt>),
    SitePermissionClicked { id: i32, answer: PermissionAnswer },
    SitePermissionError(String),
    DownloadControl { task_id: String, action: String },
    DownloadOpenCenter,
    BrowsingDataReport(crate::browsing_data::ClearReport),
    FindResult {
        tab_id: usize,
        query: String,
        total_matches: usize,
        found: bool,
    },
    PdfExported {
        tab_id: usize,
        path: String,
        ok: bool,
        error: String,
    },
    AudioStateChanged {
        tab_id: usize,
        playing_audio: bool,
        muted: bool,
    },
    ReaderExtracted {
        tab_id: usize,
        title: String,
        url: String,
        html: String,
    },
    ClipExtracted {
        tab_id: usize,
        title: String,
        url: String,
        author: String,
        site_name: String,
        published_at: String,
        html: String,
        selection_html: String,
        stripped_noise_count: usize,
        mode: crate::web_clipper::ClipMode,
    },
    ThumbnailCaptured {
        url: String,
        image_bytes: Vec<u8>,
        ext: String,
    },
    CdpResponse {
        request_id: u64,
        tab_id: usize,
        ok: bool,
        result_json: String,
        error: String,
    },
    /// PLAN-047: HTML5 video/element fullscreen state changed on a WebView2 tab.
    FullScreenChanged {
        tab_id: usize,
        fullscreen: bool,
    },
    /// PLAN-048: User triggered a custom AutoScape selection context-menu item.
    ContextSelectionAction {
        tab_id: usize,
        action: String,
        selection_text: String,
        page_url: String,
        page_title: String,
    },
    /// PLAN-074: User triggered an action from the in-page Shadow-DOM selection popover.
    SelectionPopoverAction {
        tab_id: usize,
        action: String,
        quote: String,
        selection_html: String,
        color: String,
        note: String,
        prefix: String,
        suffix: String,
        page_url: String,
        page_title: String,
        clip_id: String,
        highlight_id: String,
    },
    /// PLAN-048: Post-navigation login/OTP form probe detected visible fields (values never read).
    LoginFormDetected {
        tab_id: usize,
        origin: String,
        password_inputs: usize,
        otp_inputs: usize,
    },
    ProcessFailed {
        tab_id: usize,
        env_generation: u64,
        controller_generation: u64,
        kind: i32,
        reason: String,
    },
    BrowserProcessExited {
        env_generation: u64,
        affected_tab_ids: Vec<usize>,
        process_id: u32,
        kind: i32,
        reason: String,
    },
    /// PLAN-062: A fresh offscreen WebView2 frame was published to `media_poster`.
    DesktopFrameReady {
        tab_id: usize,
        width: u32,
        height: u32,
    },
    /// PLAN-062: Active editable element caret/rect inside the offscreen WebView2 tab.
    DesktopImeState {
        tab_id: usize,
        rect: Option<[f32; 4]>,
    },
    /// PLAN-066: A subresource failed to load due to network/proxy/DNS/TLS error.
    ResourceLoadFailed {
        tab_id: usize,
        generation: u64,
        url: String,
        host: String,
        error_text: String,
    },
    /// PLAN-075: Live HTTP/HTTPS request/response/completion/failure event for DevTools Network tab.
    NetworkEntryObserved {
        tab_id: usize,
        request_id: String,
        method: String,
        url: String,
        host: String,
        resource_type: String,
        status: u16,
        failed: bool,
        error_text: String,
        mime_type: String,
        bytes: u64,
        duration_ms: u64,
    },
    /// PLAN-068: Login form submission captured via the private nonce-scoped CDP bridge.
    /// NEVER written to `state.report`.
    CredentialSubmitCaptured {
        tab_id: usize,
        origin: String,
        username: String,
        password: String,
    },
    /// PLAN-068: User selected a saved username from the in-page Shadow DOM picker dropdown.
    VaultPickCredential {
        tab_id: usize,
        origin: String,
        entry_id: String,
    },
    /// PLAN-068: User clicked the locked-vault row inside the in-page picker dropdown.
    VaultUnlockRequested {
        tab_id: usize,
        origin: String,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct WebViewLayout {
    pub active_tab_id: usize,
    pub active_is_webview: bool,
    pub permission_tab: Option<usize>,
    pub narrow: bool,
    pub show_favorites_bar: bool,
    pub favorites_panel_open: bool,
    pub open_menu: bool,
    pub find_open: bool,
    pub has_failure_banner: bool,
    pub has_pending_banner: bool,
    pub has_vault_banner: bool,
    pub tab_strip_drag_left_dip: f32,
    pub split_active: bool,
    pub split_primary_tab_id: Option<usize>,
    pub split_secondary_tab_id: Option<usize>,
    pub split_primary_is_webview: bool,
    pub split_secondary_is_webview: bool,
    pub split_ratio: f32,
    pub fullscreen_active: bool,
    pub right_sidebar_dip: f32,
    pub modal_overlay_open: bool,
}

/// Pure testable bounds calculator for WebView2 content rect in client pixels.
/// Handles HTML5 fullscreen `[0, 0, W, H]` and right-sidebar avoidance (Copilot/Vault/Clipper/Favorites).
pub fn compute_bounds_from_client(
    client_w: i32,
    client_h: i32,
    scale: f64,
    layout: &WebViewLayout,
) -> [i32; 4] {
    if layout.fullscreen_active {
        return [0, 0, client_w.max(1), client_h.max(1)];
    }
    let mut top_dip = 40.0 + 48.0; // tab strip + toolbar
    if layout.show_favorites_bar && !layout.narrow {
        top_dip += 29.0;
    }
    if layout.has_failure_banner {
        top_dip += 36.0;
    }
    if layout.has_pending_banner {
        top_dip += 32.0;
    }
    if layout.has_vault_banner {
        top_dip += 38.0;
    }
    let bottom_dip = 26.0; // status bar
    let base_right = if layout.favorites_panel_open {
        224.0
    } else {
        0.0
    };
    let right_dip = layout.right_sidebar_dip.max(base_right) as f64;

    let top = (top_dip * scale).round() as i32;
    let bottom = (client_h - (bottom_dip * scale).round() as i32).max(top + 1);
    let right = (client_w - (right_dip * scale).round() as i32).max(1);
    [0, top, right, bottom]
}

/// Pure geometry solver for single-pane, dual-WebView2, and hybrid split view.
/// Returns `(host_popup_rect_in_client_px, Vec<(tab_id, local_rect_in_host_popup)>)`.
pub fn compute_webview_pane_rects(
    content_rect: [i32; 4],
    layout: &WebViewLayout,
    divider_px: i32,
) -> (Option<[i32; 4]>, Vec<(usize, [i32; 4])>) {
    // Hide WebView2 host HWND while a centered modal overlay is open to prevent Z-order occlusion.
    if layout.modal_overlay_open && !layout.fullscreen_active {
        return (None, Vec::new());
    }
    let w = (content_rect[2] - content_rect[0]).max(1);
    let h = (content_rect[3] - content_rect[1]).max(1);
    if !layout.split_active {
        if layout.active_is_webview {
            return (Some(content_rect), vec![(layout.active_tab_id, [0, 0, w, h])]);
        }
        return (None, Vec::new());
    }
    let container = crate::workspace_ux::PaneRect {
        left: content_rect[0],
        top: content_rect[1],
        right: content_rect[2],
        bottom: content_rect[3],
    };
    let mut sv = crate::workspace_ux::SplitViewState::default();
    sv.active = true;
    sv.primary_tab_id = layout.split_primary_tab_id;
    sv.secondary_tab_id = layout.split_secondary_tab_id;
    sv.set_ratio(layout.split_ratio);
    let Some(geom) = sv.compute_geometry(container, divider_px) else {
        if layout.active_is_webview {
            return (Some(content_rect), vec![(layout.active_tab_id, [0, 0, w, h])]);
        }
        return (None, Vec::new());
    };
    match (
        layout.split_primary_is_webview,
        layout.split_secondary_is_webview,
        layout.split_primary_tab_id,
        layout.split_secondary_tab_id,
    ) {
        (true, true, Some(pid), Some(sid)) => {
            let p_local = [
                geom.primary.left - content_rect[0],
                0,
                (geom.primary.right - content_rect[0]).max(1),
                h,
            ];
            let s_local = [
                geom.secondary.left - content_rect[0],
                0,
                (geom.secondary.right - content_rect[0]).max(1),
                h,
            ];
            (Some(content_rect), vec![(pid, p_local), (sid, s_local)])
        }
        (true, false, Some(pid), _) => {
            let host = [
                geom.primary.left,
                geom.primary.top,
                geom.primary.right,
                geom.primary.bottom,
            ];
            (
                Some(host),
                vec![(pid, [0, 0, geom.primary.width().max(1), h])],
            )
        }
        (false, true, _, Some(sid)) => {
            let host = [
                geom.secondary.left,
                geom.secondary.top,
                geom.secondary.right,
                geom.secondary.bottom,
            ];
            (
                Some(host),
                vec![(sid, [0, 0, geom.secondary.width().max(1), h])],
            )
        }
        _ => (None, Vec::new()),
    }
}

#[derive(Clone, Debug)]
struct TabNavState {
    generation: u64,
    pending_url: Option<String>,
    current_url: String,
    title: String,
    can_go_back: bool,
    can_go_forward: bool,
    closed: bool,
    controller_pending: bool,
    controller_generation: u64,
    in_flight_nav: bool,
    blocked_schemes_count: usize,
    top_nav_urls: Vec<String>,
    handoff_pending_gen: Option<u64>,
    /// PLAN-014：最近一次 `NavigationStarting` 的 `COREWEBVIEW2_NAVIGATION_KIND`。
    last_nav_kind: i32,
}

/// `COREWEBVIEW2_NAVIGATION_KIND` 值（PLAN-014 记录门控用；直接取 SDK 常量——
/// 注意实际取值为 RELOAD=0 / BACK_OR_FORWARD=1 / NEW_DOCUMENT=2）。
pub const NAV_KIND_NEW_DOCUMENT: i32 = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT.0;
pub const NAV_KIND_BACK_OR_FORWARD: i32 = COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD.0;
pub const NAV_KIND_RELOAD: i32 = COREWEBVIEW2_NAVIGATION_KIND_RELOAD.0;

impl TabNavState {
    fn new(generation: u64, url: String) -> Self {
        Self {
            generation,
            pending_url: Some(url.clone()),
            current_url: String::new(),
            title: String::new(),
            can_go_back: false,
            can_go_forward: false,
            closed: false,
            controller_pending: false,
            controller_generation: 0,
            in_flight_nav: false,
            blocked_schemes_count: 0,
            top_nav_urls: vec![url],
            handoff_pending_gen: None,
            last_nav_kind: NAV_KIND_NEW_DOCUMENT,
        }
    }
}

#[derive(Clone)]
struct NetworkFailureReceivers {
    req_sent: ICoreWebView2DevToolsProtocolEventReceiver,
    req_sent_token: i64,
    resp_recv: ICoreWebView2DevToolsProtocolEventReceiver,
    resp_token: i64,
    finished: ICoreWebView2DevToolsProtocolEventReceiver,
    finished_token: i64,
    failed: ICoreWebView2DevToolsProtocolEventReceiver,
    failed_token: i64,
}

impl NetworkFailureReceivers {
    fn detach(&self) {
        let _ = unsafe { self.req_sent.remove_DevToolsProtocolEventReceived(self.req_sent_token) };
        let _ = unsafe { self.resp_recv.remove_DevToolsProtocolEventReceived(self.resp_token) };
        let _ = unsafe { self.finished.remove_DevToolsProtocolEventReceived(self.finished_token) };
        let _ = unsafe { self.failed.remove_DevToolsProtocolEventReceived(self.failed_token) };
    }
}

#[derive(Clone)]
struct InflightNetReq {
    url: String,
    method: String,
    resource_type: String,
    started_at: std::time::Instant,
    status: u16,
    mime_type: String,
}

/// PLAN-066: Filters CDP `Network.loadingFailed` events to keep only real
/// network/proxy/DNS/TLS failures worth surfacing for ZeroOmega AutoSwitch rules.
pub fn should_track_failed_network_error(
    canceled: bool,
    blocked_reason: Option<&str>,
    error_text: &str,
) -> bool {
    if canceled {
        return false;
    }
    if blocked_reason.is_some_and(|r| !r.trim().is_empty()) {
        return false;
    }
    let err = error_text.trim();
    if err.is_empty() {
        return false;
    }
    !matches!(
        err,
        "net::ERR_ABORTED"
            | "net::ERR_BLOCKED_BY_CLIENT"
            | "net::ERR_BLOCKED_BY_RESPONSE"
            | "net::ERR_BLOCKED_BY_ORB"
            | "net::ERR_BLOCKED_BY_CSP"
            | "net::ERR_CACHE_MISS"
            | "net::ERR_FILE_NOT_FOUND"
    )
}

fn install_network_failure_tracker(
    tab_id: usize,
    webview: &ICoreWebView2,
) -> Option<NetworkFailureReceivers> {
    let ev_req = HSTRING::from("Network.requestWillBeSent");
    let ev_resp = HSTRING::from("Network.responseReceived");
    let ev_fin = HSTRING::from("Network.loadingFinished");
    let ev_fail = HSTRING::from("Network.loadingFailed");

    let req_sent = unsafe {
        webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_req.as_ptr()))
    }
    .ok()?;
    let resp_recv = unsafe {
        webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_resp.as_ptr()))
    }
    .ok()?;
    let finished = unsafe {
        webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_fin.as_ptr()))
    }
    .ok()?;
    let failed = unsafe {
        webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_fail.as_ptr()))
    }
    .ok()?;

    let inflight: std::rc::Rc<RefCell<HashMap<String, InflightNetReq>>> =
        std::rc::Rc::new(RefCell::new(HashMap::new()));

    let inflight_req = inflight.clone();
    let req_handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut raw = PWSTR::null();
        if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
            return Ok(());
        }
        let json_str = take_pwstr(raw);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) {
            if let (Some(id), Some(url)) = (
                v.get("requestId").and_then(|x| x.as_str()),
                v.get("request")
                    .and_then(|r| r.get("url"))
                    .and_then(|x| x.as_str()),
            ) {
                if url.starts_with("http://") || url.starts_with("https://") {
                    let method = v
                        .get("request")
                        .and_then(|r| r.get("method"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("GET")
                        .to_string();
                    let resource_type = v
                        .get("type")
                        .and_then(|x| x.as_str())
                        .unwrap_or("Other")
                        .to_string();
                    let mut map = inflight_req.borrow_mut();
                    if map.len() >= 512 {
                        map.clear();
                    }
                    map.insert(
                        id.to_string(),
                        InflightNetReq {
                            url: url.to_string(),
                            method,
                            resource_type,
                            started_at: std::time::Instant::now(),
                            status: 0,
                            mime_type: String::new(),
                        },
                    );
                }
            }
        }
        Ok(())
    }));
    let mut req_sent_token = 0i64;
    if unsafe { req_sent.add_DevToolsProtocolEventReceived(&req_handler, &mut req_sent_token) }
        .is_err()
    {
        return None;
    }

    let inflight_resp = inflight.clone();
    let resp_handler =
        DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut raw = PWSTR::null();
            if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
                return Ok(());
            }
            let json_str = take_pwstr(raw);
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) else {
                return Ok(());
            };
            let Some(id) = v.get("requestId").and_then(|x| x.as_str()) else {
                return Ok(());
            };
            let status = v
                .get("response")
                .and_then(|r| r.get("status"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u16;
            let mime_type = v
                .get("response")
                .and_then(|r| r.get("mimeType"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let entry_opt = {
                let mut map = inflight_resp.borrow_mut();
                map.get_mut(id).map(|req| {
                    req.status = status;
                    req.mime_type = mime_type.clone();
                    req.clone()
                })
            };
            if let Some(req) = entry_opt {
                let host = crate::zero_omega::extract_url_host(&req.url);
                let dur = req.started_at.elapsed().as_millis() as u64;
                with_probe(|state| {
                    if state.tabs.get(&tab_id).is_some_and(|t| !t.closed) {
                        state.outcomes.push_back(WebViewOutcome::NetworkEntryObserved {
                            tab_id,
                            request_id: id.to_string(),
                            method: req.method,
                            url: req.url,
                            host,
                            resource_type: req.resource_type,
                            status,
                            failed: status >= 400,
                            error_text: String::new(),
                            mime_type,
                            bytes: 0,
                            duration_ms: dur,
                        });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                    }
                });
            }
            Ok(())
        }));
    let mut resp_token = 0i64;
    if unsafe { resp_recv.add_DevToolsProtocolEventReceived(&resp_handler, &mut resp_token) }
        .is_err()
    {
        let _ = unsafe { req_sent.remove_DevToolsProtocolEventReceived(req_sent_token) };
        return None;
    }

    let inflight_fin = inflight.clone();
    let fin_handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut raw = PWSTR::null();
        if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
            return Ok(());
        }
        let json_str = take_pwstr(raw);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) {
            if let Some(id) = v.get("requestId").and_then(|x| x.as_str()) {
                if let Some(req) = inflight_fin.borrow_mut().remove(id) {
                    let bytes = v
                        .get("encodedDataLength")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0)
                        .max(0.0) as u64;
                    let dur = req.started_at.elapsed().as_millis() as u64;
                    let host = crate::zero_omega::extract_url_host(&req.url);
                    with_probe(|state| {
                        if state.tabs.get(&tab_id).is_some_and(|t| !t.closed) {
                            state.outcomes.push_back(WebViewOutcome::NetworkEntryObserved {
                                tab_id,
                                request_id: id.to_string(),
                                method: req.method,
                                url: req.url,
                                host,
                                resource_type: req.resource_type,
                                status: req.status,
                                failed: req.status >= 400,
                                error_text: String::new(),
                                mime_type: req.mime_type,
                                bytes,
                                duration_ms: dur,
                            });
                            auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                        }
                    });
                }
            }
        }
        Ok(())
    }));
    let mut finished_token = 0i64;
    if unsafe { finished.add_DevToolsProtocolEventReceived(&fin_handler, &mut finished_token) }
        .is_err()
    {
        let _ = unsafe { req_sent.remove_DevToolsProtocolEventReceived(req_sent_token) };
        let _ = unsafe { resp_recv.remove_DevToolsProtocolEventReceived(resp_token) };
        return None;
    }

    let inflight_fail = inflight;
    let fail_handler =
        DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut raw = PWSTR::null();
            if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
                return Ok(());
            }
            let json_str = take_pwstr(raw);
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) else {
                return Ok(());
            };
            let Some(id) = v.get("requestId").and_then(|x| x.as_str()) else {
                return Ok(());
            };
            let Some(req) = inflight_fail.borrow_mut().remove(id) else {
                return Ok(());
            };
            let url = req.url;
            let canceled = v.get("canceled").and_then(|x| x.as_bool()).unwrap_or(false);
            let blocked_reason = v.get("blockedReason").and_then(|x| x.as_str());
            let error_text = v
                .get("errorText")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let host = crate::zero_omega::extract_url_host(&url);
            let dur = req.started_at.elapsed().as_millis() as u64;
            let track_failure =
                should_track_failed_network_error(canceled, blocked_reason, &error_text)
                    && !host.is_empty()
                    && !matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]");
            with_probe(|state| {
                let Some(tab) = state.tabs.get(&tab_id) else {
                    return;
                };
                if tab.closed {
                    return;
                }
                let generation = tab.generation;
                state.outcomes.push_back(WebViewOutcome::NetworkEntryObserved {
                    tab_id,
                    request_id: id.to_string(),
                    method: req.method,
                    url: url.clone(),
                    host: host.clone(),
                    resource_type: req.resource_type,
                    status: req.status,
                    failed: true,
                    error_text: error_text.clone(),
                    mime_type: req.mime_type,
                    bytes: 0,
                    duration_ms: dur,
                });
                if track_failure {
                    state.report.callbacks.push(json!({
                        "event": "ResourceLoadFailed",
                        "tab_id": tab_id,
                        "generation": generation,
                        "url": url,
                        "host": host,
                        "error_text": error_text,
                    }));
                    state.outcomes.push_back(WebViewOutcome::ResourceLoadFailed {
                        tab_id,
                        generation,
                        url,
                        host,
                        error_text,
                    });
                }
                auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
            });
            Ok(())
        }));
    let mut failed_token = 0i64;
    if unsafe { failed.add_DevToolsProtocolEventReceived(&fail_handler, &mut failed_token) }
        .is_err()
    {
        let _ = unsafe { req_sent.remove_DevToolsProtocolEventReceived(req_sent_token) };
        let _ = unsafe { resp_recv.remove_DevToolsProtocolEventReceived(resp_token) };
        let _ = unsafe { finished.remove_DevToolsProtocolEventReceived(finished_token) };
        return None;
    }

    send_cdp_fire_and_forget(
        webview,
        "Network.enable",
        r#"{"maxTotalBufferSize":0,"maxResourceBufferSize":0}"#,
    );
    Some(NetworkFailureReceivers {
        req_sent,
        req_sent_token,
        resp_recv,
        resp_token,
        finished,
        finished_token,
        failed,
        failed_token,
    })
}

#[derive(Clone)]
struct VaultBridgeReceiver {
    receiver: ICoreWebView2DevToolsProtocolEventReceiver,
    token: i64,
    nonce: String,
}

impl VaultBridgeReceiver {
    fn detach(&self) {
        let _ = unsafe { self.receiver.remove_DevToolsProtocolEventReceived(self.token) };
    }
}

fn generate_vault_bridge_nonce(tab_id: usize, env_gen: u64, ctrl_gen: u64) -> String {
    use sha2::{Digest, Sha256};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut h = Sha256::new();
    h.update(b"autoscape-vault-bridge-v1");
    h.update(std::process::id().to_le_bytes());
    h.update(tab_id.to_le_bytes());
    h.update(env_gen.to_le_bytes());
    h.update(ctrl_gen.to_le_bytes());
    h.update(nanos.to_le_bytes());
    let d = h.finalize();
    let mut hex = String::with_capacity(32);
    for b in &d[..16] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn ensure_vault_bridge_for_current_document(webview: &ICoreWebView2, nonce: &str) {
    send_cdp_fire_and_forget(webview, "Runtime.enable", "{}");
    send_cdp_fire_and_forget(
        webview,
        "Runtime.addBinding",
        r#"{"name":"__autoscapeVault"}"#,
    );
    send_cdp_fire_and_forget(
        webview,
        "Runtime.addBinding",
        r#"{"name":"__autoscapeSelection"}"#,
    );
    let bridge_js = HSTRING::from(crate::credential_vault::build_vault_document_bridge_script(
        nonce,
    ));
    let noop = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe { webview.ExecuteScript(PCWSTR::from_raw(bridge_js.as_ptr()), &noop) };
    let sel_js = HSTRING::from(crate::web_clipper::build_selection_popover_bridge_script(
        nonce,
    ));
    let sel_noop = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe { webview.ExecuteScript(PCWSTR::from_raw(sel_js.as_ptr()), &sel_noop) };
}

fn install_vault_bridge(
    tab_id: usize,
    env_gen: u64,
    ctrl_gen: u64,
    webview: &ICoreWebView2,
) -> Option<VaultBridgeReceiver> {
    let ev_name = HSTRING::from("Runtime.bindingCalled");
    let receiver = unsafe {
        webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_name.as_ptr()))
    }
    .ok()?;
    let nonce = generate_vault_bridge_nonce(tab_id, env_gen, ctrl_gen);
    let expected_nonce = nonce.clone();
    let mut token = 0i64;
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut raw = PWSTR::null();
        if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
            return Ok(());
        }
        let outer_str = take_pwstr(raw);
        let Ok(outer) = serde_json::from_str::<serde_json::Value>(&outer_str) else {
            return Ok(());
        };
        let binding_name = outer.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if binding_name != "__autoscapeVault" && binding_name != "__autoscapeSelection" {
            return Ok(());
        }
        let Some(payload_str) = outer.get("payload").and_then(|v| v.as_str()) else {
            return Ok(());
        };
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_str) else {
            return Ok(());
        };
        if payload.get("nonce").and_then(|v| v.as_str()) != Some(expected_nonce.as_str()) {
            return Ok(());
        }
        if binding_name == "__autoscapeSelection" {
            let action = payload
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !action.is_empty() {
                let s = |k: &str| {
                    payload
                        .get(k)
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                };
                with_probe(|state| {
                    state.outcomes.push_back(WebViewOutcome::SelectionPopoverAction {
                        tab_id,
                        action,
                        quote: s("quote"),
                        selection_html: s("selection_html"),
                        color: s("color"),
                        note: s("note"),
                        prefix: s("prefix"),
                        suffix: s("suffix"),
                        page_url: s("url"),
                        page_title: s("title"),
                        clip_id: s("clip_id"),
                        highlight_id: s("highlight_id"),
                    });
                    auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                });
            }
            return Ok(());
        }
        let msg_type = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match msg_type {
            "login_submit" => {
                let origin = payload
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let username = payload
                    .get("username")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let password = payload
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !origin.is_empty() && !username.trim().is_empty() && !password.is_empty() {
                    with_probe(|state| {
                        // Security invariant: NEVER write credential payloads into `state.report`.
                        state.outcomes.push_back(WebViewOutcome::CredentialSubmitCaptured {
                            tab_id,
                            origin,
                            username,
                            password,
                        });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                    });
                }
            }
            "pick_credential" => {
                let origin = payload
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let entry_id = payload
                    .get("entry_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !origin.is_empty() && !entry_id.is_empty() {
                    with_probe(|state| {
                        state.outcomes.push_back(WebViewOutcome::VaultPickCredential {
                            tab_id,
                            origin,
                            entry_id,
                        });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                    });
                }
            }
            "request_unlock" => {
                let origin = payload
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !origin.is_empty() {
                    with_probe(|state| {
                        state
                            .outcomes
                            .push_back(WebViewOutcome::VaultUnlockRequested { tab_id, origin });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }));
    if unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut token) }.is_err() {
        return None;
    }

    send_cdp_fire_and_forget(webview, "Runtime.enable", "{}");
    send_cdp_fire_and_forget(
        webview,
        "Runtime.addBinding",
        r#"{"name":"__autoscapeVault"}"#,
    );
    send_cdp_fire_and_forget(
        webview,
        "Runtime.addBinding",
        r#"{"name":"__autoscapeSelection"}"#,
    );
    send_cdp_fire_and_forget(webview, "Page.enable", "{}");
    let bridge_src = crate::credential_vault::build_vault_document_bridge_script(&nonce);
    let add_script_params = json!({ "source": bridge_src }).to_string();
    send_cdp_fire_and_forget(
        webview,
        "Page.addScriptToEvaluateOnNewDocument",
        &add_script_params,
    );
    let doc_script = HSTRING::from(bridge_src);
    let doc_handler =
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe {
        webview.AddScriptToExecuteOnDocumentCreated(
            PCWSTR::from_raw(doc_script.as_ptr()),
            &doc_handler,
        )
    };
    let sel_src = crate::web_clipper::build_selection_popover_bridge_script(&nonce);
    let sel_params = json!({ "source": sel_src }).to_string();
    send_cdp_fire_and_forget(
        webview,
        "Page.addScriptToEvaluateOnNewDocument",
        &sel_params,
    );
    let sel_doc_script = HSTRING::from(sel_src);
    let sel_doc_handler =
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe {
        webview.AddScriptToExecuteOnDocumentCreated(
            PCWSTR::from_raw(sel_doc_script.as_ptr()),
            &sel_doc_handler,
        )
    };

    Some(VaultBridgeReceiver {
        receiver,
        token,
        nonce,
    })
}

#[derive(Clone)]
struct TabComHandle {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    permissions_ready: bool,
    applied_filters: Vec<(String, i32)>,
    screencast_receiver: Option<ICoreWebView2DevToolsProtocolEventReceiver>,
    screencast_token: i64,
    net_receivers: Option<NetworkFailureReceivers>,
    vault_bridge: Option<VaultBridgeReceiver>,
}

#[derive(Clone)]
struct SpareControllerHandle {
    env_gen: u64,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

/// PLAN-056: Pure helper computing the exact WebView2 `WebResourceRequested` filter set
/// needed for the active `ResourceBlockPolicy` and `PrivacyShield` rules.
/// Avoids intercepting `("*", ALL)` across the UI-thread COM boundary when only specific
/// hosts or resource contexts need blocking.
pub fn compute_web_resource_filters(
    policy: &crate::headless::ResourceBlockPolicy,
    privacy_shield_enabled: bool,
    adblock_patterns: &[String],
) -> Vec<(String, i32)> {
    let all_ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL.0;
    if !policy.blocked_patterns.is_empty() {
        return vec![("*".to_string(), all_ctx)];
    }

    let mut out: Vec<(String, i32)> = Vec::new();
    let mut push_unique = |uri: String, ctx: i32| {
        if !out.iter().any(|(u, c)| *c == ctx && u == &uri) {
            out.push((uri, ctx));
        }
    };

    if policy.block_images {
        push_unique("*".to_string(), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE.0);
    }
    if policy.block_media {
        push_unique("*".to_string(), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA.0);
    }
    if policy.block_fonts {
        push_unique("*".to_string(), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT.0);
    }

    let mut host_patterns: Vec<&str> = Vec::new();
    if privacy_shield_enabled {
        for pat in adblock_patterns {
            host_patterns.push(pat.as_str());
        }
    }
    if policy.block_trackers {
        for host in crate::headless::tracker_hosts() {
            host_patterns.push(*host);
        }
    }

    for raw in host_patterns {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let host = trimmed.strip_prefix("*.").unwrap_or(trimmed);
        if host.is_empty()
            || host.contains('/')
            || host.contains('*')
            || host.chars().any(char::is_whitespace)
        {
            return vec![("*".to_string(), all_ctx)];
        }
        let host_lower = host.to_ascii_lowercase();
        push_unique(format!("*://{host_lower}/*"), all_ctx);
        push_unique(format!("*://*.{host_lower}/*"), all_ctx);
    }

    out
}

/// PLAN-056: Matches WebView2 default background color to AutoScape dark/light surface theme
/// to eliminate white/dark flashes before first paint.
pub fn theme_default_bg_color(dark: bool) -> COREWEBVIEW2_COLOR {
    if dark {
        COREWEBVIEW2_COLOR {
            A: 255,
            R: 0x1c,
            G: 0x1f,
            B: 0x25,
        }
    } else {
        COREWEBVIEW2_COLOR {
            A: 255,
            R: 0xff,
            G: 0xff,
            B: 0xff,
        }
    }
}

unsafe fn apply_controller_background(controller: &ICoreWebView2Controller, dark: bool) {
    if let Ok(ctrl2) = controller.cast::<ICoreWebView2Controller2>() {
        let _ = ctrl2.SetDefaultBackgroundColor(theme_default_bg_color(dark));
    }
}

unsafe fn sync_webview_resource_filters(
    webview: &ICoreWebView2,
    old: &[(String, i32)],
    new: &[(String, i32)],
) {
    for (uri, ctx) in old {
        if !new.iter().any(|(nu, nc)| nc == ctx && nu == uri) {
            let huri = HSTRING::from(uri.as_str());
            let _ = webview.RemoveWebResourceRequestedFilter(
                PCWSTR::from_raw(huri.as_ptr()),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT(*ctx),
            );
        }
    }
    for (uri, ctx) in new {
        if !old.iter().any(|(ou, oc)| oc == ctx && ou == uri) {
            let huri = HSTRING::from(uri.as_str());
            let _ = webview.AddWebResourceRequestedFilter(
                PCWSTR::from_raw(huri.as_ptr()),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT(*ctx),
            );
        }
    }
}

#[derive(Default)]
struct ProbeReport {
    desktop_mode: bool,
    webview_created: bool,
    init_phase: String,
    runtime_version: Option<String>,
    runtime_error: Option<String>,
    composition_gap: Option<serde_json::Value>,
    profile_dir: String,
    init_ms: Option<u64>,
    browser_process_id: Option<u32>,
    process_snapshots: Vec<serde_json::Value>,
    callbacks: Vec<serde_json::Value>,
    dropped_late_callbacks: usize,
    blocked_schemes: Vec<serde_json::Value>,
    failures: Vec<serde_json::Value>,
    response_metadata: Vec<serde_json::Value>,
    handoff_events: Vec<serde_json::Value>,
    bounds_history: Vec<serde_json::Value>,
    menu_overlay_observation: Option<serde_json::Value>,
    downloads_overlay_observation: Option<serde_json::Value>,
    focus_transitions: Vec<serde_json::Value>,
    script_results: BTreeMap<String, serde_json::Value>,
    closed_cleanly: bool,
    close_process_count: Option<usize>,
    host_objects_allowed: Option<bool>,
    web_message_enabled: Option<bool>,
    last_menu_command: Option<String>,
    fault_events: Vec<serde_json::Value>,
}

const REPORT_CAP_CALLBACKS: usize = 4096;
const REPORT_CAP_RESPONSE_METADATA: usize = 4096;
const REPORT_CAP_FOCUS_TRANSITIONS: usize = 1024;
const REPORT_CAP_BOUNDS_HISTORY: usize = 512;
const REPORT_CAP_FAILURES: usize = 1024;
const REPORT_CAP_HANDOFF_EVENTS: usize = 1024;
const REPORT_CAP_BLOCKED_SCHEMES: usize = 1024;
const REPORT_CAP_FAULT_EVENTS: usize = 1024;
const REPORT_CAP_PROCESS_SNAPSHOTS: usize = 256;

fn cap_json_vec(v: &mut Vec<serde_json::Value>, max: usize) {
    if v.len() > max {
        let excess = v.len() - max;
        v.drain(..excess);
    }
}

fn trim_report_logs(report: &mut ProbeReport) {
    cap_json_vec(&mut report.callbacks, REPORT_CAP_CALLBACKS);
    cap_json_vec(&mut report.response_metadata, REPORT_CAP_RESPONSE_METADATA);
    cap_json_vec(&mut report.focus_transitions, REPORT_CAP_FOCUS_TRANSITIONS);
    cap_json_vec(&mut report.bounds_history, REPORT_CAP_BOUNDS_HISTORY);
    cap_json_vec(&mut report.failures, REPORT_CAP_FAILURES);
    cap_json_vec(&mut report.handoff_events, REPORT_CAP_HANDOFF_EVENTS);
    cap_json_vec(&mut report.blocked_schemes, REPORT_CAP_BLOCKED_SCHEMES);
    cap_json_vec(&mut report.fault_events, REPORT_CAP_FAULT_EVENTS);
    cap_json_vec(&mut report.process_snapshots, REPORT_CAP_PROCESS_SNAPSHOTS);
}

#[derive(Default)]
pub struct WebViewApplyCache {
    bounds: BTreeMap<usize, (u64, [i32; 4])>,
    visible: BTreeMap<usize, (u64, bool)>,
    zoom: BTreeMap<usize, (u64, u64)>,
}

impl WebViewApplyCache {
    pub fn should_apply_bounds(&mut self, tab_id: usize, controller_generation: u64, rect: [i32; 4]) -> bool {
        if self.bounds.get(&tab_id) == Some(&(controller_generation, rect)) {
            return false;
        }
        self.bounds.insert(tab_id, (controller_generation, rect));
        true
    }

    pub fn should_apply_visible(&mut self, tab_id: usize, controller_generation: u64, visible: bool) -> bool {
        if self.visible.get(&tab_id) == Some(&(controller_generation, visible)) {
            return false;
        }
        self.visible.insert(tab_id, (controller_generation, visible));
        true
    }

    pub fn should_apply_zoom(&mut self, tab_id: usize, controller_generation: u64, factor_bits: u64) -> bool {
        if self.zoom.get(&tab_id) == Some(&(controller_generation, factor_bits)) {
            return false;
        }
        self.zoom.insert(tab_id, (controller_generation, factor_bits));
        true
    }

    pub fn remove(&mut self, tab_id: usize) {
        self.bounds.remove(&tab_id);
        self.visible.remove(&tab_id);
        self.zoom.remove(&tab_id);
    }

    pub fn clear(&mut self) {
        self.bounds.clear();
        self.visible.clear();
        self.zoom.clear();
    }
}

#[derive(Clone, Copy, Debug)]
struct MenuPopupState {
    hwnd: HWND,
    scale: f64,
    hovered_row: Option<usize>,
    visible: bool,
    last_screen_rect: (i32, i32, i32, i32),
    last_dark: bool,
}

fn menu_popup_needs_update(
    prev: Option<(bool, (i32, i32, i32, i32), bool)>,
    next_rect: (i32, i32, i32, i32),
    dark: bool,
    host_raised: bool,
) -> (bool, bool) {
    let Some((prev_visible, prev_rect, prev_dark)) = prev else {
        return (true, true);
    };
    let needs_pos = !prev_visible || prev_rect != next_rect || host_raised;
    let needs_repaint = !prev_visible || prev_rect != next_rect || prev_dark != dark;
    (needs_pos, needs_repaint)
}

struct PopupWindowHandle {
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    net_receivers: Option<NetworkFailureReceivers>,
}

/// PLAN-065: Classification of `ICoreWebView2::NewWindowRequested`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewWindowDisposition {
    NewTab,
    PopupWindow,
    BlockScheme,
}

fn is_known_oauth_popup_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("accounts.google.com/gsi/")
        || lower.contains("accounts.google.com/o/oauth2")
        || lower.contains("accounts.google.com/v3/signin")
        || lower.contains("appleid.apple.com/auth/")
        || lower.contains("github.com/login/oauth/")
        || lower.contains("login.microsoftonline.com/")
}

/// Classifies a `NewWindowRequested` event into a connected OAuth/scripted popup window
/// (preserving `window.opener` via `SetNewWindow`), a normal disconnected new tab, or a
/// blocked non-HTTP(S) scheme.
pub fn classify_new_window_request(
    uri: &str,
    has_size: bool,
    has_position: bool,
) -> NewWindowDisposition {
    let trimmed = uri.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("about:blank") {
        return NewWindowDisposition::PopupWindow;
    }
    let scheme = trimmed
        .split_once(':')
        .map(|(s, _)| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(scheme.as_str(), "http" | "https") {
        return NewWindowDisposition::BlockScheme;
    }
    if has_size || has_position || is_known_oauth_popup_url(trimmed) {
        NewWindowDisposition::PopupWindow
    } else {
        NewWindowDisposition::NewTab
    }
}

struct ProbeState {
    options: WebViewProbeOptions,
    host_hwnd: Option<HWND>,
    webview_host_hwnd: Option<HWND>,
    last_host_screen_rect: Option<[i32; 4]>,
    last_host_visible: bool,
    menu_popup: Option<MenuPopupState>,
    permission_popup: Option<permissions::Popup>,
    downloads_popup: Option<downloads_popup::Popup>,
    menu_clicked_dismissed: bool,
    com_initialized: bool,
    env: Option<ICoreWebView2Environment>,
    env_creating: bool,
    env_generation: u64,
    crashed_env_gens: Vec<u64>,
    /// 渲染进程故障后已无存活页签而退役的环境代次：其浏览器进程随后的退出是拆除，不是新故障。
    retired_env_gens: Vec<u64>,
    last_controller_closed_at: Option<Instant>,
    closing_all: bool,
    pending_crash_renderer: bool,
    env_failed: Option<String>,
    env_started_at: Option<Instant>,
    /// PLAN-052: waiting for a retired environment (e.g. proxy hot-switch) to exit before recreating.
    env_waiting_exit_gen: Option<u64>,
    env_retry_after: Option<Instant>,
    env_retry_attempts: u32,
    tabs: BTreeMap<usize, TabNavState>,
    com_tabs: BTreeMap<usize, TabComHandle>,
    /// PLAN-065: Connected OAuth / scripted popup windows preserving `window.opener`.
    popup_windows: BTreeMap<isize, PopupWindowHandle>,
    pending_evals: VecDeque<(usize, String, String)>,
    permissions: permissions::Permissions,
    browsing_data: browsing_data_platform::BrowsingData,
    resource_block_policy: crate::headless::ResourceBlockPolicy,
    privacy_shield_enabled: bool,
    shield_net_engine: crate::net_request::NetRequestEngine,
    outcomes: VecDeque<WebViewOutcome>,
    last_layout: Option<WebViewLayout>,
    last_bounds: Option<(i32, i32, i32, i32)>,
    last_dark_mode: Option<bool>,
    /// PLAN-056: Environment generation for which `permissions::audit_profile` succeeded.
    profile_audited_env_gen: u64,
    /// PLAN-056: Single pre-warmed spare controller (only created after the first real web tab).
    spare_controller: Option<SpareControllerHandle>,
    spare_creating: bool,
    apply_cache: WebViewApplyCache,
    /// PLAN-058: throttle thumbnail capture per URL (at most once every 120s).
    thumbnail_captured_at: HashMap<String, Instant>,
    /// PLAN-062: offscreen virtual desktop WebView2 state.
    desktop_viewport: (f32, f32),
    desktop_scale: f32,
    desktop_visible: bool,
    desktop_screencast_active: HashSet<usize>,
    desktop_last_frame_at: HashMap<usize, Instant>,
    desktop_screenshot_inflight: HashSet<usize>,
    report: ProbeReport,
}

impl ProbeState {
    fn new(options: WebViewProbeOptions) -> Self {
        let profile_dir = options.profile_dir.to_string_lossy().into_owned();
        let desktop_mode = options.desktop_mode;
        Self {
            options,
            host_hwnd: None,
            webview_host_hwnd: None,
            last_host_screen_rect: None,
            last_host_visible: false,
            menu_popup: None,
            permission_popup: None,
            downloads_popup: None,
            menu_clicked_dismissed: false,
            com_initialized: false,
            env: None,
            env_creating: false,
            env_generation: 0,
            crashed_env_gens: Vec::new(),
            retired_env_gens: Vec::new(),
            last_controller_closed_at: None,
            closing_all: false,
            pending_crash_renderer: false,
            env_failed: None,
            env_started_at: None,
            env_waiting_exit_gen: None,
            env_retry_after: None,
            env_retry_attempts: 0,
            tabs: BTreeMap::new(),
            com_tabs: BTreeMap::new(),
            popup_windows: BTreeMap::new(),
            pending_evals: VecDeque::new(),
            permissions: permissions::Permissions::default(),
            browsing_data: browsing_data_platform::BrowsingData::default(),
            resource_block_policy: crate::headless::ResourceBlockPolicy::default(),
            privacy_shield_enabled: true,
            shield_net_engine: {
                let mut eng = crate::net_request::NetRequestEngine::new();
                let mut perms = std::collections::BTreeSet::new();
                perms.insert(crate::net_request::CAP_BROWSER_NET_REQUEST.to_string());
                let _ = eng.install_plugin_rules(
                    crate::net_request::ADBLOCK_PLUGIN_ID,
                    &perms,
                    crate::net_request::default_ad_blocker_rules(),
                );
                eng
            },
            outcomes: VecDeque::new(),
            last_layout: None,
            last_bounds: None,
            last_dark_mode: None,
            profile_audited_env_gen: 0,
            spare_controller: None,
            spare_creating: false,
            apply_cache: WebViewApplyCache::default(),
            thumbnail_captured_at: HashMap::new(),
            desktop_viewport: (1180.0, 760.0),
            desktop_scale: 1.0,
            desktop_visible: true,
            desktop_screencast_active: HashSet::new(),
            desktop_last_frame_at: HashMap::new(),
            desktop_screenshot_inflight: HashSet::new(),
            report: ProbeReport {
                desktop_mode,
                init_phase: "idle_before_first_web_tab".to_string(),
                profile_dir,
                ..Default::default()
            },
        }
    }
}

thread_local! {
    static PROBE: RefCell<Option<ProbeState>> = const { RefCell::new(None) };
}

macro_rules! push_probe_outcome {
    ($state:ident, $outcome:expr $(,)?) => {{
        $state.outcomes.push_back($outcome);
        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
    }};
}

fn with_probe<R>(f: impl FnOnce(&mut ProbeState) -> R) -> Option<R> {
    PROBE.with(|cell| {
        let mut guard = cell.borrow_mut();
        guard.as_mut().map(f)
    })
}

#[cfg(test)]
thread_local! {
    static PROBE_SNAPSHOT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn test_seed_probe_for_step(options: &WebViewProbeOptions, entries: usize) {
    ensure_probe(options);
    with_probe(|state| {
        state.env_failed = Some("plan057_unit_test_no_env".to_string());
        for i in 0..entries {
            state.report.response_metadata.push(json!({
                "idx": i,
                "url": format!("https://example.test/item/{i}?payload={}", "x".repeat(120)),
                "status_code": 200,
            }));
            state.report.callbacks.push(json!({ "event": "Seed", "idx": i }));
        }
    });
    PROBE_SNAPSHOT_BUILDS.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn test_insert_script_result(key: &str) {
    with_probe(|state| {
        state.report.script_results.insert(key.to_string(), json!({ "ok": true }));
    });
}

#[cfg(test)]
pub(crate) fn test_probe_snapshot_builds() -> usize {
    PROBE_SNAPSHOT_BUILDS.with(|c| c.get())
}

#[cfg(test)]
pub(crate) fn test_probe_log_lengths() -> (usize, usize) {
    with_probe(|s| (s.report.response_metadata.len(), s.report.callbacks.len())).unwrap_or((0, 0))
}

#[cfg(test)]
pub(crate) fn test_reset_probe_for_step() {
    PROBE.with(|cell| *cell.borrow_mut() = None);
    PROBE_SNAPSHOT_BUILDS.with(|c| c.set(0));
}

fn ensure_probe(options: &WebViewProbeOptions) {
    PROBE.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            *guard = Some(ProbeState::new(options.clone()));
        }
    });
}

fn read_istream_bounded(stream: &IStream, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let mut read = 0u32;
        let hr = unsafe {
            stream.Read(
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                Some(&mut read),
            )
        };
        if hr.is_err() {
            return Err(format!("IStream::Read failed: {hr:?}"));
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > max_bytes {
            return Err(format!(
                "document-media: representation exceeds limit: {} > {max_bytes} bytes",
                out.len()
            ));
        }
    }
    Ok(out)
}

fn web_error_name(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> &'static str {
    match status.0 {
        0 => "UNKNOWN",
        1 => "CERTIFICATE_COMMON_NAME_IS_INCORRECT",
        2 => "CERTIFICATE_EXPIRED",
        3 => "CLIENT_CERTIFICATE_CONTAINS_ERRORS",
        4 => "CERTIFICATE_REVOKED",
        5 => "CERTIFICATE_IS_INVALID",
        6 => "SERVER_UNREACHABLE",
        7 => "TIMEOUT",
        8 => "ERROR_HTTP_INVALID_SERVER_RESPONSE",
        9 => "CONNECTION_ABORTED",
        10 => "CONNECTION_RESET",
        11 => "DISCONNECTED",
        12 => "CANNOT_CONNECT",
        13 => "HOST_NAME_NOT_RESOLVED",
        14 => "OPERATION_CANCELED",
        15 => "REDIRECT_FAILED",
        16 => "UNEXPECTED_ERROR",
        _ => "OTHER",
    }
}

static FRAMELESS_HOST_HWND: AtomicIsize = AtomicIsize::new(0);
static FRAMELESS_ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static FRAMELESS_DRAG_LEFT_DIP_BITS: AtomicU32 = AtomicU32::new(0);
static WINDOW_ICON_HOST_HWND: AtomicIsize = AtomicIsize::new(0);
static WINDOW_ICON_BIG: AtomicIsize = AtomicIsize::new(0);
static WINDOW_ICON_SMALL: AtomicIsize = AtomicIsize::new(0);

fn should_apply_window_icon(applied_hwnd: isize, target_hwnd: isize) -> bool {
    target_hwnd != 0 && applied_hwnd != target_hwnd
}
const TAB_STRIP_HEIGHT_DIP: f64 = 40.0;
const WINDOW_CONTROLS_WIDTH_DIP: f64 = 118.0;

pub fn classify_frameless_hit(
    rx: i32,
    ry: i32,
    win_w: i32,
    win_h: i32,
    scale: f64,
    maximized: bool,
    drag_left_dip: f32,
) -> Option<isize> {
    if !maximized {
        let border = (6.0 * scale).round().max(4.0) as i32;
        let on_left = rx >= 0 && rx < border;
        let on_right = rx <= win_w && rx >= win_w - border;
        let on_top = ry >= 0 && ry < border;
        let on_bottom = ry <= win_h && ry >= win_h - border;
        if on_top && on_left {
            return Some(HTTOPLEFT as isize);
        }
        if on_top && on_right {
            return Some(HTTOPRIGHT as isize);
        }
        if on_bottom && on_left {
            return Some(HTBOTTOMLEFT as isize);
        }
        if on_bottom && on_right {
            return Some(HTBOTTOMRIGHT as isize);
        }
        if on_left {
            return Some(HTLEFT as isize);
        }
        if on_right {
            return Some(HTRIGHT as isize);
        }
        if on_top {
            return Some(HTTOP as isize);
        }
        if on_bottom {
            return Some(HTBOTTOM as isize);
        }
    }
    let strip_h = (TAB_STRIP_HEIGHT_DIP * scale).round() as i32;
    if ry >= 0 && ry < strip_h {
        let controls_left = win_w - (WINDOW_CONTROLS_WIDTH_DIP * scale).round() as i32;
        let drag_left = ((drag_left_dip as f64) * scale).round() as i32;
        if rx >= drag_left && rx < controls_left {
            return Some(HTCAPTION as isize);
        }
        return Some(HTCLIENT as isize);
    }
    None
}

unsafe extern "system" fn frameless_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_QUERYENDSESSION {
        return LRESULT(1);
    }
    if msg == WM_ENDSESSION {
        if wparam.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return LRESULT(0);
    }
    if msg == WM_NCCALCSIZE && wparam.0 != 0 {
        let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
        if IsZoomed(hwnd).as_bool() {
            let cx = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            let cy = GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            params.rgrc[0].left += cx;
            params.rgrc[0].top += cy;
            params.rgrc[0].right -= cx;
            params.rgrc[0].bottom -= cy;
        }
        return LRESULT(0);
    }
    if msg == WM_NCHITTEST {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_ok() {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let dpi = GetDpiForWindow(hwnd).max(96);
            let scale = dpi as f64 / 96.0;
            let maximized = IsZoomed(hwnd).as_bool();
            let drag_left_dip = f32::from_bits(FRAMELESS_DRAG_LEFT_DIP_BITS.load(Ordering::Relaxed));
            if let Some(ht) = classify_frameless_hit(
                sx - rect.left,
                sy - rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                scale,
                maximized,
                drag_left_dip,
            ) {
                return LRESULT(ht);
            }
        }
    }
    let orig = FRAMELESS_ORIG_WNDPROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc_fn: WNDPROC = Some(std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(orig));
        CallWindowProcW(proc_fn, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

const AUTOSCAPE_ICO_BYTES: &[u8] = include_bytes!("../assets/autoscape.ico");

fn create_hicon_from_ico(ico: &[u8], desired_px: i32) -> *mut core::ffi::c_void {
    if ico.len() < 6 {
        return core::ptr::null_mut();
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return core::ptr::null_mut();
    }
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        let w = if ico[base] == 0 { 256 } else { ico[base] as i32 };
        let size = u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]]) as usize;
        let off = u32::from_le_bytes([ico[base + 12], ico[base + 13], ico[base + 14], ico[base + 15]]) as usize;
        if off.saturating_add(size) > ico.len() || size == 0 {
            continue;
        }
        let score = (w - desired_px).abs();
        if best.is_none_or(|(bs, _, _)| score < bs) {
            best = Some((score, off, size));
        }
    }
    let Some((_, off, size)) = best else {
        return core::ptr::null_mut();
    };
    extern "system" {
        fn CreateIconFromResourceEx(
            presbits: *const u8,
            dw_res_size: u32,
            f_icon: i32,
            dw_ver: u32,
            cx_desired: i32,
            cy_desired: i32,
            flags: u32,
        ) -> *mut core::ffi::c_void;
    }
    unsafe {
        CreateIconFromResourceEx(
            ico.as_ptr().add(off),
            size as u32,
            1,
            0x0003_0000,
            desired_px,
            desired_px,
            0,
        )
    }
}

fn apply_window_icon(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if !should_apply_window_icon(WINDOW_ICON_HOST_HWND.load(Ordering::Acquire), raw) {
        return;
    }
    extern "system" {
        fn SendMessageW(
            hwnd: *mut core::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize;
        fn DestroyIcon(hicon: *mut core::ffi::c_void) -> i32;
    }
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    let big = create_hicon_from_ico(AUTOSCAPE_ICO_BYTES, 32);
    let small = create_hicon_from_ico(AUTOSCAPE_ICO_BYTES, 16);
    unsafe {
        if !big.is_null() {
            SendMessageW(hwnd.0, WM_SETICON, ICON_BIG, big as isize);
            let prev = WINDOW_ICON_BIG.swap(big as isize, Ordering::AcqRel);
            if prev != 0 {
                DestroyIcon(prev as *mut core::ffi::c_void);
            }
        }
        if !small.is_null() {
            SendMessageW(hwnd.0, WM_SETICON, ICON_SMALL, small as isize);
            let prev = WINDOW_ICON_SMALL.swap(small as isize, Ordering::AcqRel);
            if prev != 0 {
                DestroyIcon(prev as *mut core::ffi::c_void);
            }
        }
    }
    WINDOW_ICON_HOST_HWND.store(raw, Ordering::Release);
}

fn cleanup_window_icons() {
    extern "system" {
        fn DestroyIcon(hicon: *mut core::ffi::c_void) -> i32;
    }
    WINDOW_ICON_HOST_HWND.store(0, Ordering::Release);
    let prev_big = WINDOW_ICON_BIG.swap(0, Ordering::AcqRel);
    if prev_big != 0 {
        unsafe {
            DestroyIcon(prev_big as *mut core::ffi::c_void);
        }
    }
    let prev_small = WINDOW_ICON_SMALL.swap(0, Ordering::AcqRel);
    if prev_small != 0 {
        unsafe {
            DestroyIcon(prev_small as *mut core::ffi::c_void);
        }
    }
}

fn ensure_frameless_titlebar(hwnd: HWND, desktop_mode: bool) {
    apply_window_icon(hwnd);
    if desktop_mode {
        return;
    }
    let raw = hwnd.0 as isize;
    if FRAMELESS_HOST_HWND.load(Ordering::Acquire) == raw {
        return;
    }
    let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, frameless_wndproc as *const () as isize) };
    if prev != 0 {
        FRAMELESS_ORIG_WNDPROC.store(prev, Ordering::Release);
        FRAMELESS_HOST_HWND.store(raw, Ordering::Release);
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        };
    }
}

fn uninstall_frameless_titlebar() {
    cleanup_window_icons();
    let raw = FRAMELESS_HOST_HWND.swap(0, Ordering::AcqRel);
    let orig = FRAMELESS_ORIG_WNDPROC.swap(0, Ordering::AcqRel);
    if raw != 0 && orig != 0 {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig) };
        }
    }
}

pub fn is_host_maximized() -> bool {
    let raw = FRAMELESS_HOST_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return false;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsZoomed(hwnd).as_bool() }
}

pub fn host_frameless_installed() -> bool {
    FRAMELESS_HOST_HWND.load(Ordering::Acquire) != 0
}

/// 在不初始化 WebView2 `PROBE` 状态的前提下，为独立窗口安装无标题栏子类并更新拖拽边界。
pub fn sync_frameless_titlebar_on_ui_thread(desktop_mode: bool, drag_left_dip: f32) {
    FRAMELESS_DRAG_LEFT_DIP_BITS.store(drag_left_dip.to_bits(), Ordering::Relaxed);
    if !desktop_mode && !host_frameless_installed() {
        if let Some(hwnd) = find_autoscape_hwnd() {
            ensure_frameless_titlebar(hwnd, false);
        }
    }
}

fn find_autoscape_hwnd() -> Option<HWND> {
    struct Search {
        pid: u32,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut Search);
        let mut win_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        if win_pid != state.pid || !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 128];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == "AutoScape" {
                state.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        pid: std::process::id(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

fn resolve_host_hwnd(state: &mut ProbeState) -> Option<HWND> {
    if let Some(hwnd) = state.host_hwnd {
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Some(hwnd);
        }
        state.host_hwnd = None;
    }
    let hwnd = find_autoscape_hwnd();
    if hwnd.is_some() {
        state.host_hwnd = hwnd;
    }
    hwnd
}

fn compute_bounds(hwnd: HWND, layout: &WebViewLayout) -> (RECT, f64, i32, i32) {
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scale = dpi as f64 / 96.0;
    let b = compute_bounds_from_client(client.right, client.bottom, scale, layout);
    let rect = RECT {
        left: b[0],
        top: b[1],
        right: b[2],
        bottom: b[3],
    };
    (rect, scale, client.right, client.bottom)
}

fn terminate_webview_process_by_kind(
    env: &ICoreWebView2Environment,
    target_kind: webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_KIND,
    kill_all: bool,
) -> bool {
    let Ok(env8) = env.cast::<ICoreWebView2Environment8>() else {
        return false;
    };
    let Ok(infos) = (unsafe { env8.GetProcessInfos() }) else {
        return false;
    };
    let mut len = 0u32;
    if unsafe { infos.Count(&mut len) }.is_err() {
        return false;
    }
    let mut killed = false;
    for i in 0..len {
        let Ok(info) = (unsafe { infos.GetValueAtIndex(i) }) else {
            continue;
        };
        let mut kind = Default::default();
        let mut pid = 0i32;
        if unsafe { info.Kind(&mut kind) }.is_err() || unsafe { info.ProcessId(&mut pid) }.is_err() {
            continue;
        }
        if kind == target_kind && pid > 0 {
            if let Ok(handle) = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid as u32) } {
                let _ = unsafe { TerminateProcess(handle, 1) };
                let _ = unsafe { CloseHandle(handle) };
                killed = true;
                if !kill_all {
                    return true;
                }
            }
        }
    }
    killed
}

fn collect_process_snapshot(env: Option<&ICoreWebView2Environment>, webview_created: bool, phase: &str) -> serde_json::Value {
    let mut count = 0usize;
    let mut kinds = Vec::new();
    if let Some(env) = env {
        if let Ok(env8) = env.cast::<ICoreWebView2Environment8>() {
            if let Ok(infos) = unsafe { env8.GetProcessInfos() } {
                let mut len = 0u32;
                if unsafe { infos.Count(&mut len) }.is_ok() {
                    count = len as usize;
                    for i in 0..len {
                        if let Ok(info) = unsafe { infos.GetValueAtIndex(i) } {
                            let mut pid = 0i32;
                            let mut kind = Default::default();
                            let _ = unsafe { info.ProcessId(&mut pid) };
                            let _ = unsafe { info.Kind(&mut kind) };
                            kinds.push(json!({"pid": pid, "kind": kind.0}));
                        }
                    }
                }
            }
        }
    }
    json!({
        "phase": phase,
        "webview_created": webview_created,
        "process_count": count,
        "processes": kinds,
    })
}

fn check_runtime_available(runtime_dir: Option<&PathBuf>) -> Result<String, String> {
    let folder = runtime_dir
        .map(|p| HSTRING::from(p.to_string_lossy().as_ref()))
        .unwrap_or_default();
    let folder_pcwstr = if runtime_dir.is_some() {
        PCWSTR::from_raw(folder.as_ptr())
    } else {
        PCWSTR::null()
    };
    let mut ver = PWSTR::null();
    let res = unsafe { GetAvailableCoreWebView2BrowserVersionString(folder_pcwstr, &mut ver) };
    match res {
        Ok(()) => {
            let s = take_pwstr(ver);
            if s.is_empty() {
                Err("WebView2 runtime version string is empty".to_string())
            } else {
                Ok(s)
            }
        }
        // The Evergreen Runtime is the supported installation; name where to get it.
        Err(err) => Err(format!(
            "WebView2 runtime unavailable ({}): {err}. Install the Microsoft Edge WebView2 Runtime from https://developer.microsoft.com/microsoft-edge/webview2/ and open the page again.",
            runtime_dir
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Evergreen".to_string())
        )),
    }
}

fn fail_all_pending_tabs(state: &mut ProbeState, msg: &str, status_code: i32) {
    let entries: Vec<(usize, u64, String)> = state
        .tabs
        .iter_mut()
        .filter_map(|(&tab_id, tab)| {
            if tab.closed {
                return None;
            }
            let url = tab.pending_url.take()?;
            Some((tab_id, tab.generation, url))
        })
        .collect();
    for (tab_id, generation, url) in entries {
        state.report.failures.push(json!({
            "tab_id": tab_id,
            "generation": generation,
            "url": url,
            "web_error_status": status_code,
            "message": msg,
        }));
        push_probe_outcome!(state, WebViewOutcome::Failed {
            tab_id,
            generation,
            url,
            message: msg.to_string(),
            web_error_status: status_code,
        });
    }
}

/// Returns true when WebView2 received a real HTTP response (including 4xx/5xx error
/// pages such as Reddit 403 login gates or 404 pages) or succeeded normally.
/// Only transport/DNS/TLS/connection errors (`!is_success && http_status_code == 0`) fail.
pub fn should_commit_navigation(is_success: bool, http_status_code: i32) -> bool {
    is_success || http_status_code >= 100
}

/// PLAN-052: assembles WebView2 `additional_browser_arguments` with proper quoting
/// for semicolon-containing flags, `--disable-quic` for SOCKS5/PAC proxies (preventing
/// HTTP/3 UDP bypass), and remote DNS `--host-resolver-rules` for global SOCKS5.
pub fn build_webview2_browser_args(base_args: &str, proxy_args: &[String]) -> String {
    let mut out = base_args.trim().to_string();
    let mut has_socks5 = false;
    let mut global_socks5_host: Option<String> = None;

    for raw in proxy_args {
        let arg = raw.trim();
        if arg.is_empty() {
            continue;
        }
        if arg.starts_with("--proxy-pac-url=") {
            has_socks5 = true;
        }
        if let Some(val) = arg.strip_prefix("--proxy-server=") {
            if val.to_ascii_lowercase().contains("socks5://") {
                has_socks5 = true;
            }
            if let Some(rest) = val.strip_prefix("socks5://") {
                if !rest.contains(';') {
                    let host = rest
                        .split('/')
                        .next()
                        .unwrap_or("")
                        .rsplit_once(':')
                        .map(|(h, _)| h)
                        .unwrap_or(rest)
                        .trim();
                    if !host.is_empty() {
                        global_socks5_host = Some(host.to_string());
                    }
                }
            }
        }
        out.push(' ');
        if let Some((flag, val)) = arg.split_once('=') {
            if (val.contains(';') || val.contains(' ')) && !(val.starts_with('"') && val.ends_with('"')) {
                out.push_str(flag);
                out.push_str("=\"");
                out.push_str(val);
                out.push('"');
            } else {
                out.push_str(arg);
            }
        } else {
            out.push_str(arg);
        }
    }

    if has_socks5 {
        out.push_str(" --disable-quic");
    }
    if let Some(host) = global_socks5_host {
        let mut excludes = vec![host];
        for d in ["localhost", "127.0.0.1"] {
            if !excludes.iter().any(|e| e.eq_ignore_ascii_case(d)) {
                excludes.push(d.to_string());
            }
        }
        let ex_clause = excludes
            .into_iter()
            .map(|h| format!("EXCLUDE {h}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            " --host-resolver-rules=\"MAP * ~NOTFOUND , {ex_clause}\""
        ));
    }
    out
}

fn maybe_start_environment() {
    let prep = with_probe(|state| {
        if state.env.is_some()
            || state.env_creating
            || state.env_failed.is_some()
            || state.closing_all
            || !state.tabs.values().any(|tab| !tab.closed && tab.pending_url.is_some())
        {
            return None;
        }
        if state.env_retry_after.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        state.env_retry_after = None;
        if !state.com_initialized {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr.is_ok() || hr.0 == windows::Win32::Foundation::RPC_E_CHANGED_MODE.0 {
                state.com_initialized = true;
            }
        }
        state.env_started_at = Some(Instant::now());
        state.report.init_phase = "probing_runtime".to_string();

        if let Some(dir) = &state.options.runtime_dir {
            if !dir.exists() {
                let msg = format!(
                    "WebView2 runtime missing at configured path: {}",
                    dir.display()
                );
                state.env_failed = Some(msg.clone());
                state.report.runtime_error = Some(msg.clone());
                state.report.init_phase = "runtime_missing".to_string();
                fail_all_pending_tabs(state, &msg, 0);
                return None;
            }
        }

        match check_runtime_available(state.options.runtime_dir.as_ref()) {
            Ok(ver) => {
                state.report.runtime_version = Some(ver);
            }
            Err(msg) => {
                state.env_failed = Some(msg.clone());
                state.report.runtime_error = Some(msg.clone());
                state.report.init_phase = "runtime_missing".to_string();
                fail_all_pending_tabs(state, &msg, 0);
                return None;
            }
        }

        let _ = std::fs::create_dir_all(&state.options.profile_dir);
        state.env_creating = true;
        state.env_generation += 1;
        state.report.init_phase = "environment_creating".to_string();
        Some((state.options.clone(), state.env_generation))
    })
    .flatten();

    let Some((options, env_gen)) = prep else {
        return;
    };

    let browser_folder = options
        .runtime_dir
        .as_ref()
        .map(|p| HSTRING::from(p.to_string_lossy().as_ref()))
        .unwrap_or_default();
    let browser_pcwstr = if options.runtime_dir.is_some() {
        PCWSTR::from_raw(browser_folder.as_ptr())
    } else {
        PCWSTR::null()
    };
    let user_data = HSTRING::from(options.profile_dir.to_string_lossy().as_ref());

    let opts = CoreWebView2EnvironmentOptions::default();
    let base_args = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
    let mut base_buf = base_args.to_string();
    if options.probe_mode {
        if let Some(pin) = &options.spki_pin {
            if !pin.is_empty() {
                base_buf.push_str(" --ignore-certificate-errors-spki-list=");
                base_buf.push_str(pin);
            }
        }
    }
    let browser_args = build_webview2_browser_args(&base_buf, &options.proxy_args);
    unsafe {
        opts.set_additional_browser_arguments(browser_args);
    }
    let com_opts: ICoreWebView2EnvironmentOptions = opts.into();

    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |error_code, environment| {
            on_environment_created(env_gen, error_code, environment);
            Ok(())
        },
    ));

    let res = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            browser_pcwstr,
            PCWSTR::from_raw(user_data.as_ptr()),
            &com_opts,
            &handler,
        )
    };
    if let Err(err) = res {
        with_probe(|state| {
            let msg = format!("CreateCoreWebView2EnvironmentWithOptions failed: {err}");
            state.env_creating = false;
            state.env_failed = Some(msg.clone());
            state.report.runtime_error = Some(msg.clone());
            state.report.init_phase = "environment_failed".to_string();
            fail_all_pending_tabs(state, &msg, 0);
        });
    }
}

fn handle_browser_process_exited(env_gen: u64, pid: u32, kind: i32, source: &str) {
    let result = with_probe(|state| {
        if state.closing_all || env_gen != state.env_generation {
            state.report.dropped_late_callbacks += 1;
            return None;
        }
        if state.retired_env_gens.contains(&env_gen) {
            if state.env_waiting_exit_gen == Some(env_gen) {
                state.env_waiting_exit_gen = None;
                state.env_retry_after = None;
            }
            state.report.dropped_late_callbacks += 1;
            state.report.fault_events.push(json!({
                "event": "BrowserProcessExited",
                "env_generation": env_gen,
                "pid": pid,
                "kind": kind,
                "outcome": "expected teardown of retired environment dropped",
            }));
            return None;
        }
        if state.last_controller_closed_at.take().is_some() && state.com_tabs.is_empty() {
            // A fresh page may already be queued while the last controller's
            // browser process winds down. It belongs to the next environment.
            let spare = state.spare_controller.take();
            state.spare_creating = false;
            state.profile_audited_env_gen = 0;
            state.env = None;
            state.env_creating = false;
            for tab in state.tabs.values_mut() {
                tab.controller_pending = false;
            }
            state.report.fault_events.push(json!({
                "event": "BrowserProcessExited",
                "env_generation": env_gen,
                "pid": pid,
                "kind": kind,
                "outcome": "expected teardown after last controller closed",
            }));
            if let Some(sp) = spare {
                return Some((BTreeMap::new(), Some(sp), None, Vec::new()));
            }
            return None;
        }
        if state.crashed_env_gens.contains(&env_gen) {
            state.report.dropped_late_callbacks += 1;
            return None;
        }
        state.crashed_env_gens.push(env_gen);
        let spare = state.spare_controller.take();
        state.spare_creating = false;
        state.profile_audited_env_gen = 0;
        state.env = None;
        state.env_creating = false;
        state.env_failed = None;
        let coms = std::mem::take(&mut state.com_tabs);
        let mut affected_tab_ids = Vec::new();
        for (&id, tab) in &mut state.tabs {
            if !tab.closed
                && (coms.contains_key(&id)
                    || tab.pending_url.is_some()
                    || !tab.current_url.is_empty())
            {
                tab.pending_url = None;
                tab.controller_pending = false;
                tab.in_flight_nav = false;
                affected_tab_ids.push(id);
            }
        }
        let reason = format!("{source} (pid={pid}, kind={kind})");
        state.report.fault_events.push(json!({
            "event": source,
            "env_generation": env_gen,
            "pid": pid,
            "kind": kind,
            "affected_tab_ids": affected_tab_ids,
        }));
        push_probe_outcome!(state, WebViewOutcome::BrowserProcessExited {
            env_generation: env_gen,
            affected_tab_ids,
            process_id: pid,
            kind,
            reason,
        });
        Some((coms, spare, state.webview_host_hwnd, state.permissions.forget_all()))
    })
    .flatten();

    if let Some((coms, spare, wv_host, permissions)) = result {
        permissions::deny_all(permissions, "browser_process_exit");
        if let Some(hwnd) = wv_host {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        if let Some(sp) = spare {
            let _ = unsafe { sp.controller.Close() };
        }
        for (_, com) in coms {
            let _ = unsafe { com.controller.Close() };
        }
    }
}

fn on_environment_created(
    env_gen: u64,
    error_code: windows::core::Result<()>,
    environment: Option<ICoreWebView2Environment>,
) {
    let err_hr = error_code.as_ref().err().map(|e| e.code().0);
    let env_opt = error_code
        .and_then(|()| environment.ok_or_else(|| windows::core::Error::from(E_POINTER)))
        .ok();
    let snap = env_opt
        .as_ref()
        .map(|env| collect_process_snapshot(Some(env), true, "after_env_ready"));

    const ERROR_INVALID_STATE_HR: i32 = 0x8007_139Fu32 as i32;
    let subscribed_env = with_probe(|state| {
        state.env_creating = false;
        if state.closing_all || env_gen != state.env_generation {
            state.report.dropped_late_callbacks += 1;
            return None;
        }
        let Some(env) = env_opt else {
            if err_hr == Some(ERROR_INVALID_STATE_HR) && state.env_retry_attempts < 24 {
                state.env_retry_attempts += 1;
                state.env_retry_after = Some(Instant::now() + Duration::from_millis(500));
                state.report.callbacks.push(json!({
                    "event": "EnvironmentRetryAfter0x8007139F",
                    "env_generation": env_gen,
                    "attempt": state.env_retry_attempts,
                }));
                return None;
            }
            let msg = format!("WebView2 environment creation failed (hr={err_hr:?})");
            state.env_failed = Some(msg.clone());
            state.report.runtime_error = Some(msg.clone());
            state.report.init_phase = "environment_failed".to_string();
            fail_all_pending_tabs(state, &msg, 0);
            return None;
        };
        state.env_retry_attempts = 0;
        state.env_retry_after = None;
        state.env_waiting_exit_gen = None;
        state.env_failed = None;
        state.report.webview_created = true;
        state.report.init_phase = "environment_ready".to_string();
        if let Some(started) = state.env_started_at {
            state.report.init_ms = Some(started.elapsed().as_millis() as u64);
        }
        state.env = Some(env.clone());
        if let Some(s) = snap {
            state.report.process_snapshots.push(s);
        }
        Some(env)
    })
    .flatten();

    if let Some(env) = subscribed_env {
        if let Ok(env5) = env.cast::<ICoreWebView2Environment5>() {
            let mut token = 0i64;
            let _ = unsafe {
                env5.add_BrowserProcessExited(
                    &BrowserProcessExitedEventHandler::create(Box::new(move |_sender, args| {
                        let mut kind = Default::default();
                        let mut pid = 0u32;
                        if let Some(a) = args.as_ref() {
                            let _ = a.BrowserProcessExitKind(&mut kind);
                            let _ = a.BrowserProcessId(&mut pid);
                        }
                        handle_browser_process_exited(env_gen, pid, kind.0, "BrowserProcessExited");
                        Ok(())
                    })),
                    &mut token,
                )
            };
        }
    }
    drive_pending_controllers();
}

unsafe extern "system" fn webview_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_webview_host_hwnd(owner: HWND) -> Option<HWND> {
    static CLASS_INIT: std::sync::Once = std::sync::Once::new();
    let class_name = HSTRING::from("AutoScapeWebViewHostClass");
    CLASS_INIT.call_once(|| {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(webview_host_wnd_proc),
            hInstance: HINSTANCE::default(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });
    let title = HSTRING::from("AutoScapeWebViewHost");
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            100,
            100,
            Some(owner),
            None,
            None,
            None,
        )
    }
    .ok()
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            let controller = with_probe(|state| {
                state
                    .popup_windows
                    .get(&(hwnd.0 as isize))
                    .and_then(|p| p.controller.clone())
            })
            .flatten();
            if let Some(ctrl) = controller {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let _ = ctrl.SetBounds(rc);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let removed = with_probe(|state| state.popup_windows.remove(&(hwnd.0 as isize)))
                .flatten();
            if let Some(mut handle) = removed {
                if let Some(net) = handle.net_receivers.take() {
                    net.detach();
                }
                if let Some(wv) = handle.webview.take() {
                    let _ = wv.Stop();
                }
                if let Some(ctrl) = handle.controller.take() {
                    let _ = ctrl.Close();
                }
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let host_to_focus = with_probe(|state| {
                state.popup_windows.remove(&(hwnd.0 as isize));
                state.host_hwnd
            })
            .flatten();
            if let Some(owner) = host_to_focus {
                if IsWindow(Some(owner)).as_bool() {
                    let _ = SetForegroundWindow(owner);
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn create_webview_popup_hwnd(
    owner: Option<HWND>,
    width_dip: u32,
    height_dip: u32,
    initial_title: &str,
) -> Option<HWND> {
    static CLASS_INIT: std::sync::Once = std::sync::Once::new();
    let class_name = HSTRING::from("AutoScapeWebViewPopupClass");
    CLASS_INIT.call_once(|| {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wnd_proc),
            hInstance: HINSTANCE::default(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });
    let scale = owner
        .filter(|h| unsafe { IsWindow(Some(*h)).as_bool() })
        .map(|h| unsafe { GetDpiForWindow(h) })
        .filter(|&d| d > 0)
        .map(|d| d as f64 / 96.0)
        .unwrap_or(1.0);
    let w_dip = if width_dip == 0 {
        520
    } else {
        width_dip.clamp(380, 1400)
    };
    let h_dip = if height_dip == 0 {
        680
    } else {
        height_dip.clamp(440, 1000)
    };
    let w_px = (w_dip as f64 * scale).round() as i32;
    let h_px = (h_dip as f64 * scale).round() as i32;
    let (x, y) = if let Some(owner_hwnd) = owner.filter(|h| unsafe { IsWindow(Some(*h)).as_bool() })
    {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(owner_hwnd, &mut rc) }.is_ok() {
            let cx = rc.left + ((rc.right - rc.left) - w_px) / 2;
            let cy = rc.top + ((rc.bottom - rc.top) - h_px) / 2;
            (cx.max(0), cy.max(0))
        } else {
            (160, 100)
        }
    } else {
        (160, 100)
    };
    let title = HSTRING::from(initial_title);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            w_px,
            h_px,
            owner,
            None,
            None,
            None,
        )
    }
    .ok()
}

/// PLAN-062: Hidden offscreen host HWND for virtual-desktop WebView2 tabs.
/// Uses `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` + `WS_POPUP` without `WS_VISIBLE`,
/// and is never passed to `ShowWindow` / `SWP_SHOWWINDOW` (zero visible top-level HWNDs).
fn ensure_desktop_offscreen_host_hwnd(width_px: i32, height_px: i32) -> Option<HWND> {
    static CLASS_INIT: std::sync::Once = std::sync::Once::new();
    let class_name = HSTRING::from("AutoScapeOffscreenWebViewHostClass");
    CLASS_INIT.call_once(|| {
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(webview_host_wnd_proc),
            hInstance: HINSTANCE::default(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });
    let title = HSTRING::from("AutoScapeOffscreenWebViewHost");
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            width_px.max(64),
            height_px.max(64),
            None,
            None,
            None,
            None,
        )
    }
    .ok()
}

/// PLAN-062: Drain queued Win32/COM messages on the RQ client thread (non-blocking).
fn pump_win32_messages_nonblocking() {
    let mut msg = MSG::default();
    for _ in 0..64 {
        let has = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() };
        if !has {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn publish_desktop_encoded_frame(tab_id: usize, b64: &str) {
    use base64::Engine as _;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return;
    };
    if bytes.len() < 32 {
        return;
    }
    let key = desktop_surface_key(tab_id);
    if let Some((w, h)) = auto_ui_runtime::ui::media_poster::publish_encoded(&key, &bytes) {
        with_probe(|state| {
            if state.closing_all || state.tabs.get(&tab_id).is_none_or(|t| t.closed) {
                auto_ui_runtime::ui::media_poster::clear(&key);
                return;
            }
            state.desktop_last_frame_at.insert(tab_id, Instant::now());
            push_probe_outcome!(
                state,
                WebViewOutcome::DesktopFrameReady {
                    tab_id,
                    width: w,
                    height: h,
                }
            );
        });
    }
}

fn request_desktop_screenshot_kick(tab_id: usize, wv: &ICoreWebView2) {
    let allowed = with_probe(|state| {
        if !state.options.desktop_mode || state.closing_all || !state.desktop_visible {
            return false;
        }
        if state.tabs.get(&tab_id).is_none_or(|t| t.closed) {
            return false;
        }
        state.desktop_screenshot_inflight.insert(tab_id)
    })
    .unwrap_or(false);
    if !allowed {
        return;
    }
    let method = HSTRING::from("Page.captureScreenshot");
    let params = HSTRING::from(r#"{"format":"jpeg","quality":82,"optimizeForSpeed":true}"#);
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
        move |err, result_json| {
            with_probe(|state| {
                state.desktop_screenshot_inflight.remove(&tab_id);
            });
            if err.is_ok() {
                if let Some(b64) = serde_json::from_str::<serde_json::Value>(&result_json)
                    .ok()
                    .and_then(|v| v.get("data").and_then(|d| d.as_str()).map(str::to_string))
                {
                    publish_desktop_encoded_frame(tab_id, &b64);
                }
            }
            Ok(())
        },
    ));
    let call = unsafe {
        wv.CallDevToolsProtocolMethod(
            PCWSTR::from_raw(method.as_ptr()),
            PCWSTR::from_raw(params.as_ptr()),
            &handler,
        )
    };
    if call.is_err() {
        with_probe(|state| {
            state.desktop_screenshot_inflight.remove(&tab_id);
        });
    }
}

fn send_cdp_fire_and_forget(wv: &ICoreWebView2, method: &str, params_json: &str) {
    let hmethod = HSTRING::from(method);
    let hparams = HSTRING::from(params_json);
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    let _ = unsafe {
        wv.CallDevToolsProtocolMethod(
            PCWSTR::from_raw(hmethod.as_ptr()),
            PCWSTR::from_raw(hparams.as_ptr()),
            &handler,
        )
    };
}

fn probe_desktop_active_editable_rect(tab_id: usize, wv: &ICoreWebView2) {
    let script = HSTRING::from(
        r#"(() => {
  const el = document.activeElement;
  if (!el) return null;
  const tag = (el.tagName || '').toUpperCase();
  const editable = tag === 'INPUT' || tag === 'TEXTAREA' || el.isContentEditable;
  if (!editable) return null;
  const r = el.getBoundingClientRect();
  return [r.x, r.y, Math.max(1, r.width), Math.max(16, r.height)];
})()"#,
    );
    let handler = ExecuteScriptCompletedHandler::create(Box::new(move |err, result_json| {
        if err.is_err() {
            return Ok(());
        }
        let parsed = serde_json::from_str::<serde_json::Value>(&result_json).ok();
        let rect = parsed.and_then(|v| {
            let arr = v.as_array()?;
            if arr.len() != 4 {
                return None;
            }
            Some([
                arr[0].as_f64()? as f32,
                arr[1].as_f64()? as f32,
                arr[2].as_f64()? as f32,
                arr[3].as_f64()? as f32,
            ])
        });
        with_probe(|state| {
            push_probe_outcome!(state, WebViewOutcome::DesktopImeState { tab_id, rect });
        });
        Ok(())
    }));
    let _ = unsafe { wv.ExecuteScript(PCWSTR::from_raw(script.as_ptr()), &handler) };
}

fn drive_pending_controllers() {
    let work = with_probe(|state| {
        // An external process can share this profile and keep the browser
        // alive. After the grace period it can accept another controller.
        if state.last_controller_closed_at.is_some_and(|closed| {
            closed.elapsed() < Duration::from_millis(1500)
        }) {
            return None;
        }
        let env = state.env.clone()?;
        let desktop_mode = state.options.desktop_mode;
        let desktop_px = (
            (state.desktop_viewport.0 * state.desktop_scale.max(1.0)).round() as i32,
            (state.desktop_viewport.1 * state.desktop_scale.max(1.0)).round() as i32,
        );
        let hwnd = if desktop_mode {
            None
        } else {
            Some(resolve_host_hwnd(state)?)
        };
        let existing_wv_host = state
            .webview_host_hwnd
            .filter(|&h| unsafe { IsWindow(Some(h)).as_bool() });
        let waiting: Vec<usize> = state
            .tabs
            .iter()
            .filter_map(|(&tab_id, tab)| {
                if !tab.closed
                    && tab.pending_url.is_some()
                    && !state.com_tabs.contains_key(&tab_id)
                    && !tab.controller_pending
                {
                    Some(tab_id)
                } else {
                    None
                }
            })
            .collect();
        if waiting.is_empty() {
            return None;
        }
        for &tab_id in &waiting {
            if let Some(tab) = state.tabs.get_mut(&tab_id) {
                tab.controller_pending = true;
            }
        }
        Some((env, hwnd, desktop_mode, desktop_px, existing_wv_host, waiting))
    })
    .flatten();

    let Some((env, hwnd, desktop_mode, desktop_px, existing_wv_host, waiting)) = work else {
        return;
    };

    let wv_host = match existing_wv_host.or_else(|| {
        if desktop_mode {
            ensure_desktop_offscreen_host_hwnd(desktop_px.0, desktop_px.1)
        } else {
            hwnd.and_then(ensure_webview_host_hwnd)
        }
    }) {
        Some(h) => {
            with_probe(|state| {
                state.webview_host_hwnd = Some(h);
            });
            h
        }
        None => {
            with_probe(|state| {
                for tab_id in &waiting {
                    if let Some(tab) = state.tabs.get_mut(tab_id) {
                        tab.controller_pending = false;
                    }
                }
            });
            return;
        }
    };

    let mut reused_spares: Vec<(usize, u64, u64, SpareControllerHandle)> = Vec::new();
    for tab_id in waiting {
        let claim = with_probe(|state| {
            let tab = state.tabs.get_mut(&tab_id)?;
            tab.controller_generation += 1;
            let env_gen = state.env_generation;
            let ctrl_gen = tab.controller_generation;
            let spare = if state
                .spare_controller
                .as_ref()
                .is_some_and(|s| s.env_gen == env_gen)
            {
                state.spare_controller.take()
            } else {
                None
            };
            Some((env_gen, ctrl_gen, spare))
        })
        .flatten();
        let Some((env_gen, ctrl_gen, spare_opt)) = claim else {
            continue;
        };
        if let Some(spare) = spare_opt {
            reused_spares.push((tab_id, env_gen, ctrl_gen, spare));
            continue;
        }
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |error_code, controller| {
                on_controller_created(tab_id, env_gen, ctrl_gen, error_code, controller);
                Ok(())
            },
        ));
        if let Err(err) = unsafe { env.CreateCoreWebView2Controller(wv_host, &handler) } {
            with_probe(|state| {
                if let Some(tab) = state.tabs.get_mut(&tab_id) {
                    tab.controller_pending = false;
                    if let Some(url) = tab.pending_url.take() {
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation: tab.generation,
                            url,
                            message: format!("CreateCoreWebView2Controller failed: {err}"),
                            web_error_status: 0,
                        });
                    }
                }
            });
        }
    }

    for (tab_id, env_gen, ctrl_gen, spare) in reused_spares {
        with_probe(|state| {
            if let Some(tab) = state.tabs.get_mut(&tab_id) {
                tab.controller_pending = false;
            }
            state.report.callbacks.push(json!({
                "event": "spare_controller_reused",
                "tab_id": tab_id,
                "env_generation": env_gen,
            }));
        });
        attach_ready_controller(tab_id, env_gen, ctrl_gen, spare.controller, spare.webview);
    }
}

fn maybe_prewarm_spare_controller() {
    let prep = with_probe(|state| {
        if state.closing_all
            || state.pending_crash_renderer
            || state.spare_controller.is_some()
            || state.spare_creating
            || state.com_tabs.is_empty()
            || state.profile_audited_env_gen != state.env_generation
            || state.tabs.values().any(|t| !t.closed && t.controller_pending)
        {
            return None;
        }
        let env = state.env.clone()?;
        let wv_host = state
            .webview_host_hwnd
            .filter(|&h| unsafe { IsWindow(Some(h)).as_bool() })?;
        state.spare_creating = true;
        Some((env, wv_host, state.env_generation))
    })
    .flatten();

    let Some((env, wv_host, env_gen)) = prep else {
        return;
    };

    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |error_code, controller| {
            on_spare_controller_created(env_gen, error_code, controller);
            Ok(())
        },
    ));
    if unsafe { env.CreateCoreWebView2Controller(wv_host, &handler) }.is_err() {
        with_probe(|state| {
            if state.env_generation == env_gen {
                state.spare_creating = false;
            }
        });
    }
}

fn on_spare_controller_created(
    env_gen: u64,
    error_code: windows::core::Result<()>,
    controller: Option<ICoreWebView2Controller>,
) {
    let ctrl_opt = error_code
        .and_then(|()| controller.ok_or_else(|| windows::core::Error::from(E_POINTER)))
        .ok();
    let keep = with_probe(|state| {
        if state.env_generation == env_gen {
            state.spare_creating = false;
        }
        !state.closing_all
            && state.env.is_some()
            && state.env_generation == env_gen
            && !state.com_tabs.is_empty()
            && state.spare_controller.is_none()
    })
    .unwrap_or(false);
    let Some(ctrl) = ctrl_opt else {
        return;
    };
    if !keep {
        let _ = unsafe { ctrl.Close() };
        return;
    }
    let Ok(webview) = (unsafe { ctrl.CoreWebView2() }) else {
        let _ = unsafe { ctrl.Close() };
        return;
    };
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    unsafe {
        apply_controller_background(&ctrl, dark);
        let _ = ctrl.SetIsVisible(false);
    }
    let rejected = with_probe(|state| {
        if state.closing_all
            || state.env.is_none()
            || state.env_generation != env_gen
            || state.com_tabs.is_empty()
            || state.spare_controller.is_some()
        {
            true
        } else {
            state.spare_controller = Some(SpareControllerHandle {
                env_gen,
                controller: ctrl.clone(),
                webview,
            });
            false
        }
    })
    .unwrap_or(true);
    if rejected {
        let _ = unsafe { ctrl.Close() };
    }
}

fn on_controller_created(
    tab_id: usize,
    env_gen: u64,
    ctrl_gen: u64,
    error_code: windows::core::Result<()>,
    controller: Option<ICoreWebView2Controller>,
) {
    let still_alive = with_probe(|state| {
        !state.closing_all
            && state.env.is_some()
            && state.env_generation == env_gen
            && state.tabs.get(&tab_id)
                .is_some_and(|tab| !tab.closed && tab.controller_generation == ctrl_gen)
    }).unwrap_or(false);
    if !still_alive {
        if let Some(controller) = controller {
            let _ = unsafe { controller.Close() };
        }
        with_probe(|state| {
            state.report.dropped_late_callbacks += 1;
            state.report.callbacks.push(json!({
                "event": "controller_created_dropped",
                "tab_id": tab_id,
                "reason": "controller no longer belongs to a live tab and environment",
            }));
        });
        return;
    }

    let ctrl = match error_code
        .and_then(|()| controller.ok_or_else(|| windows::core::Error::from(E_POINTER)))
    {
        Ok(c) => c,
        Err(err) => {
            with_probe(|state| {
                if let Some(tab) = state.tabs.get_mut(&tab_id) {
                    tab.controller_pending = false;
                    if let Some(url) = tab.pending_url.take() {
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation: tab.generation,
                            url,
                            message: format!("CreateCoreWebView2Controller callback failed: {err}"),
                            web_error_status: 0,
                        });
                    }
                }
            });
            return;
        }
    };

    with_probe(|state| {
        if let Some(tab) = state.tabs.get_mut(&tab_id) {
            tab.controller_pending = false;
        }
    });

    let webview = match unsafe { ctrl.CoreWebView2() } {
        Ok(w) => w,
        Err(err) => {
            let _ = unsafe { ctrl.Close() };
            with_probe(|state| {
                if let Some(tab) = state.tabs.get_mut(&tab_id) {
                    if let Some(url) = tab.pending_url.take() {
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation: tab.generation,
                            url,
                            message: format!("CoreWebView2() failed: {err}"),
                            web_error_status: 0,
                        });
                    }
                }
            });
            return;
        }
    };

    attach_ready_controller(tab_id, env_gen, ctrl_gen, ctrl, webview);
}

fn attach_ready_controller(
    tab_id: usize,
    env_gen: u64,
    ctrl_gen: u64,
    ctrl: ICoreWebView2Controller,
    webview: ICoreWebView2,
) {
    let mut browser_pid = 0u32;
    let got_pid = unsafe { webview.BrowserProcessId(&mut browser_pid) }.is_ok();
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    unsafe {
        apply_controller_background(&ctrl, dark);
    }

    let applied_filters = match unsafe {
        configure_security_and_handlers(tab_id, env_gen, ctrl_gen, &ctrl, &webview)
    } {
        Ok(filters) => filters,
        Err(err) => {
            let _ = unsafe { ctrl.Close() };
            with_probe(|state| {
                if let Some(tab) = state.tabs.get_mut(&tab_id) {
                    if let Some(url) = tab.pending_url.take() {
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation: tab.generation,
                            url,
                            message: format!("configure WebView2 failed: {err}"),
                            web_error_status: 0,
                        });
                    }
                }
            });
            return;
        }
    };

    let desktop_mode = with_probe(|state| state.options.desktop_mode).unwrap_or(false);
    let mut screencast_receiver: Option<ICoreWebView2DevToolsProtocolEventReceiver> = None;
    let mut screencast_token = 0i64;
    if desktop_mode {
        let ev_name = HSTRING::from("Page.screencastFrame");
        if let Ok(receiver) = unsafe {
            webview.GetDevToolsProtocolEventReceiver(PCWSTR::from_raw(ev_name.as_ptr()))
        } {
            let wv_ack = webview.clone();
            let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(
                move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut raw = PWSTR::null();
                    if unsafe { args.ParameterObjectAsJson(&mut raw) }.is_err() {
                        return Ok(());
                    }
                    let json_str = take_pwstr(raw);
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) {
                        if let Some(sid) = v.get("sessionId").and_then(|s| s.as_i64()) {
                            let ack = format!(r#"{{"sessionId":{sid}}}"#);
                            send_cdp_fire_and_forget(&wv_ack, "Page.screencastFrameAck", &ack);
                        }
                        if let Some(b64) = v.get("data").and_then(|d| d.as_str()) {
                            publish_desktop_encoded_frame(tab_id, b64);
                        }
                    }
                    Ok(())
                },
            ));
            if unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut screencast_token) }
                .is_ok()
            {
                screencast_receiver = Some(receiver);
            }
        }
    }

    let net_receivers = install_network_failure_tracker(tab_id, &webview);
    let vault_bridge = install_vault_bridge(tab_id, env_gen, ctrl_gen, &webview);

    let already_audited = with_probe(|state| {
        state.last_controller_closed_at = None;
        state.last_dark_mode = Some(dark);
        if got_pid {
            state.report.browser_process_id = Some(browser_pid);
        }
        let snap = collect_process_snapshot(state.env.as_ref(), true, "after_controller_ready");
        state.report.process_snapshots.push(snap);
        let audited = state.profile_audited_env_gen == env_gen;
        state.com_tabs.insert(
            tab_id,
            TabComHandle {
                controller: ctrl,
                webview: webview.clone(),
                permissions_ready: audited,
                applied_filters,
                screencast_receiver,
                screencast_token,
                net_receivers,
                vault_bridge,
            },
        );
        audited
    })
    .unwrap_or(false);

    if already_audited {
        on_permission_profile_ready(tab_id, env_gen, ctrl_gen, Ok(()));
    } else {
        permissions::audit_profile(&webview, move |result| {
            if result.is_ok() {
                with_probe(|state| {
                    if state.env_generation == env_gen {
                        state.profile_audited_env_gen = env_gen;
                    }
                });
            }
            on_permission_profile_ready(tab_id, env_gen, ctrl_gen, result);
        });
    }
}

fn on_permission_profile_ready(
    tab_id: usize,
    env_gen: u64,
    ctrl_gen: u64,
    result: windows::core::Result<()>,
) {
    let mut failed_controller = None;
    let nav_info = with_probe(|state| {
        let tab = state.tabs.get_mut(&tab_id)?;
        if state.closing_all || tab.closed || state.env_generation != env_gen
            || tab.controller_generation != ctrl_gen
        {
            return None;
        }
        if let Err(err) = result {
            failed_controller = state.com_tabs.remove(&tab_id);
            state.apply_cache.remove(tab_id);
            state.pending_evals.retain(|(id, _, _)| *id != tab_id);
            if let Some(url) = tab.pending_url.take() {
                push_probe_outcome!(state, WebViewOutcome::Failed {
                    tab_id,
                    generation: tab.generation,
                    url,
                    message: format!("configure WebView2 profile permissions failed: {err}"),
                    web_error_status: 0,
                });
            }
            return None;
        }
        let com = state.com_tabs.get_mut(&tab_id)?;
        com.permissions_ready = true;
        state.report.init_phase = "controller_ready".to_string();
        Some((com.webview.clone(), tab.pending_url.clone(), state.last_layout))
    }).flatten();

    if let Some(com) = failed_controller {
        let _ = unsafe { com.controller.Close() };
    }
    if let Some((webview, pending_url, layout_opt)) = nav_info {
        if let Some(layout) = layout_opt {
            apply_layout_outside_borrow(layout);
        }
        if let Some(url) = pending_url {
            let hurl = HSTRING::from(url.as_str());
            if let Err(err) = unsafe { webview.Navigate(PCWSTR::from_raw(hurl.as_ptr())) } {
                with_probe(|state| {
                    if let Some(tab) = state.tabs.get_mut(&tab_id) {
                        let generation = tab.generation;
                        tab.pending_url = None;
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation,
                            url,
                            message: format!("Navigate failed: {err}"),
                            web_error_status: 0,
                        });
                    }
                });
            }
        }
        maybe_prewarm_spare_controller();
    }
}

unsafe fn configure_security_and_handlers(
    tab_id: usize,
    env_gen: u64,
    ctrl_gen: u64,
    controller: &ICoreWebView2Controller,
    webview: &ICoreWebView2,
) -> windows::core::Result<Vec<(String, i32)>> {
    let settings = webview.Settings()?;
    settings.SetAreHostObjectsAllowed(false)?;
    settings.SetIsWebMessageEnabled(false)?;
    settings.SetAreDefaultScriptDialogsEnabled(false)?;
    settings.SetIsBuiltInErrorPageEnabled(false)?;
    // PLAN-017: page downloads become tasks of the download service; inert without managed configuration.
    if let Some((tab_host, webview_host)) = with_probe(|state| {
        state.webview_host_hwnd.map(|webview_host| (state.host_hwnd.unwrap_or(webview_host), webview_host))
    })
    .flatten()
    {
        crate::downloads::platform::install(tab_id, tab_host, webview_host, webview);
    }
    let mut host_allowed = BOOL(1);
    let mut msg_enabled = BOOL(1);
    let _ = settings.AreHostObjectsAllowed(&mut host_allowed);
    let _ = settings.IsWebMessageEnabled(&mut msg_enabled);
    with_probe(|state| {
        state.report.host_objects_allowed = Some(host_allowed.as_bool());
        state.report.web_message_enabled = Some(msg_enabled.as_bool());
    });

    let mut token = 0i64;
    webview.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut uri_pw = PWSTR::null();
            args.Uri(&mut uri_pw)?;
            let uri = take_pwstr(uri_pw);
            let scheme = uri
                .split_once(':')
                .map(|(s, _)| s.to_ascii_lowercase())
                .unwrap_or_default();
            let allowed = matches!(scheme.as_str(), "http" | "https");
            if !allowed {
                args.SetCancel(true)?;
                with_probe(|state| {
                    let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                    if let Some(tab) = state.tabs.get_mut(&tab_id) {
                        tab.blocked_schemes_count += 1;
                    }
                    state.report.blocked_schemes.push(json!({
                        "tab_id": tab_id,
                        "generation": generation,
                        "uri": uri,
                        "scheme": scheme,
                        "cancelled_in": "NavigationStarting",
                        "host_objects_allowed": false,
                        "web_message_enabled": false,
                    }));
                    push_probe_outcome!(state, WebViewOutcome::SchemeBlocked {
                        tab_id,
                        generation,
                        uri,
                        scheme,
                    });
                });
            } else {
                with_probe(|state| {
                    let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                    // PLAN-014：读取导航类别（新文档 / 遍历 / 刷新 / 重定向），
                    // 供宿主正向区分新访问与页签段内遍历。
                    let nav_kind = args
                        .cast::<ICoreWebView2NavigationStartingEventArgs3>()
                        .ok()
                        .and_then(|args3| {
                            let mut kind = Default::default();
                            args3.NavigationKind(&mut kind).ok().map(|()| kind.0)
                        })
                        .unwrap_or(NAV_KIND_NEW_DOCUMENT);
                    if let Some(tab) = state.tabs.get_mut(&tab_id) {
                        tab.in_flight_nav = true;
                        tab.last_nav_kind = nav_kind;
                        if tab.top_nav_urls.last() != Some(&uri) {
                            tab.top_nav_urls.push(uri.clone());
                        }
                    }
                    state.report.callbacks.push(json!({
                        "event": "NavigationStarting",
                        "tab_id": tab_id,
                        "generation": generation,
                        "uri": uri,
                        "nav_kind": nav_kind,
                    }));
                });
            }
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_SourceChanged(
        &SourceChangedEventHandler::create(Box::new(move |sender, args| {
            let Some(wv) = sender else {
                return Ok(());
            };
            if let Some(args) = args {
                let mut is_new = BOOL(0);
                if args.IsNewDocument(&mut is_new).is_ok() && is_new.as_bool() {
                    return Ok(());
                }
            }
            let mut uri_pw = PWSTR::null();
            wv.Source(&mut uri_pw)?;
            let url = take_pwstr(uri_pw);
            with_probe(|state| {
                let Some(tab) = state.tabs.get_mut(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    return;
                };
                if tab.closed || tab.pending_url.is_some() || tab.in_flight_nav {
                    if tab.closed {
                        state.report.dropped_late_callbacks += 1;
                    }
                    return;
                }
                tab.current_url = url.clone();
                state.report.callbacks.push(json!({
                    "event": "SourceChanged",
                    "tab_id": tab_id,
                    "generation": tab.generation,
                    "url": url,
                }));
                push_probe_outcome!(state, WebViewOutcome::StateUpdated {
                    tab_id,
                    url: Some(url),
                    title: None,
                    can_go_back: None,
                    can_go_forward: None,
                });
            });
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_DocumentTitleChanged(
        &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(wv) = sender else {
                return Ok(());
            };
            let mut title_pw = PWSTR::null();
            wv.DocumentTitle(&mut title_pw)?;
            let title = take_pwstr(title_pw);
            with_probe(|state| {
                let Some(tab) = state.tabs.get_mut(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    return;
                };
                if tab.closed {
                    state.report.dropped_late_callbacks += 1;
                    return;
                }
                tab.title = title.clone();
                state.report.callbacks.push(json!({
                    "event": "DocumentTitleChanged",
                    "tab_id": tab_id,
                    "generation": tab.generation,
                    "title": title,
                }));
                push_probe_outcome!(state, WebViewOutcome::StateUpdated {
                    tab_id,
                    url: None,
                    title: Some(title),
                    can_go_back: None,
                    can_go_forward: None,
                });
            });
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_HistoryChanged(
        &HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(wv) = sender else {
                return Ok(());
            };
            let mut back = BOOL(0);
            let mut forward = BOOL(0);
            wv.CanGoBack(&mut back)?;
            wv.CanGoForward(&mut forward)?;
            let can_go_back = back.as_bool();
            let can_go_forward = forward.as_bool();
            with_probe(|state| {
                let Some(tab) = state.tabs.get_mut(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    return;
                };
                if tab.closed {
                    state.report.dropped_late_callbacks += 1;
                    return;
                }
                tab.can_go_back = can_go_back;
                tab.can_go_forward = can_go_forward;
                state.report.callbacks.push(json!({
                    "event": "HistoryChanged",
                    "tab_id": tab_id,
                    "generation": tab.generation,
                    "can_go_back": can_go_back,
                    "can_go_forward": can_go_forward,
                }));
                push_probe_outcome!(state, WebViewOutcome::StateUpdated {
                    tab_id,
                    url: None,
                    title: None,
                    can_go_back: Some(can_go_back),
                    can_go_forward: Some(can_go_forward),
                });
            });
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_ContainsFullScreenElementChanged(
        &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(wv) = sender else {
                return Ok(());
            };
            let mut fs_flag = BOOL(0);
            wv.ContainsFullScreenElement(&mut fs_flag)?;
            let fullscreen = fs_flag.as_bool();
            with_probe(|state| {
                let Some(tab) = state.tabs.get(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    return;
                };
                if tab.closed {
                    state.report.dropped_late_callbacks += 1;
                    return;
                }
                state.report.callbacks.push(json!({
                    "event": "ContainsFullScreenElementChanged",
                    "tab_id": tab_id,
                    "fullscreen": fullscreen,
                }));
                push_probe_outcome!(state, WebViewOutcome::FullScreenChanged {
                    tab_id,
                    fullscreen,
                });
            });
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_ContentLoading(
        &ContentLoadingEventHandler::create(Box::new(move |sender, args| {
            if let Some(args) = args {
                let mut is_err = BOOL(0);
                if args.IsErrorPage(&mut is_err).is_ok() && is_err.as_bool() {
                    return Ok(());
                }
            }
            let Some(wv) = sender else {
                return Ok(());
            };
            let mut uri_pw = PWSTR::null();
            wv.Source(&mut uri_pw)?;
            let url = take_pwstr(uri_pw);
            with_probe(|state| {
                let Some(tab) = state.tabs.get(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    return;
                };
                if tab.closed || tab.handoff_pending_gen == Some(tab.generation) {
                    return;
                }
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return;
                }
                let generation = tab.generation;
                state.report.callbacks.push(json!({
                    "event": "ContentLoading",
                    "tab_id": tab_id,
                    "generation": generation,
                    "url": url,
                }));
                push_probe_outcome!(state, WebViewOutcome::ContentLoading {
                    tab_id,
                    generation,
                    url,
                });
            });
            Ok(())
        })),
        &mut token,
    )?;

    if let Ok(webview2) = webview.cast::<ICoreWebView2_2>() {
        let _ = webview2.add_DOMContentLoaded(
            &DOMContentLoadedEventHandler::create(Box::new(move |sender, _args| {
                let vault_nonce = with_probe(|state| {
                    let tab = state.tabs.get(&tab_id).filter(|t| !t.closed)?;
                    state.report.callbacks.push(json!({
                        "event": "DOMContentLoaded",
                        "tab_id": tab_id,
                        "generation": tab.generation,
                    }));
                    state
                        .com_tabs
                        .get(&tab_id)
                        .and_then(|c| c.vault_bridge.as_ref().map(|b| b.nonce.clone()))
                })
                .flatten();
                if let (Some(wv), Some(nonce)) = (sender, vault_nonce) {
                    ensure_vault_bridge_for_current_document(&wv, &nonce);
                }
                Ok(())
            })),
            &mut token,
        );
        webview2.add_WebResourceResponseReceived(
            &WebResourceResponseReceivedEventHandler::create(Box::new(move |sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let req = args.Request()?;
                let mut uri_pw = PWSTR::null();
                req.Uri(&mut uri_pw)?;
                let url = take_pwstr(uri_pw);
                if url.ends_with("/favicon.ico") {
                    return Ok(());
                }
                // PLAN-056: Short-circuit non-top-level subresources before extra COM IPC & JSON bloat.
                let is_top = with_probe(|state| {
                    state.tabs.get(&tab_id).is_some_and(|tab| {
                        !tab.closed
                            && (tab.top_nav_urls.last() == Some(&url)
                                || tab.pending_url.as_deref() == Some(url.as_str()))
                    })
                })
                .unwrap_or(false);
                if !is_top {
                    return Ok(());
                }
                let mut method_pw = PWSTR::null();
                req.Method(&mut method_pw)?;
                let method = take_pwstr(method_pw);

                let resp = args.Response()?;
                let mut status_code = 0i32;
                resp.StatusCode(&mut status_code)?;
                let headers = resp.Headers()?;
                let ct_key = HSTRING::from("Content-Type");
                let mut ct_pw = PWSTR::null();
                let content_type = headers
                    .GetHeader(PCWSTR::from_raw(ct_key.as_ptr()), &mut ct_pw)
                    .ok()
                    .map(|()| take_pwstr(ct_pw));
                let vary_key = HSTRING::from("Vary");
                let mut vary_pw = PWSTR::null();
                let vary = headers
                    .GetHeader(PCWSTR::from_raw(vary_key.as_ptr()), &mut vary_pw)
                    .ok()
                    .map(|()| take_pwstr(vary_pw));

                let handoff_ctx = with_probe(|state| {
                    let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                    state.report.response_metadata.push(json!({
                        "tab_id": tab_id,
                        "generation": generation,
                        "method": method,
                        "url": url,
                        "status_code": status_code,
                        "content_type": content_type,
                        "vary": vary,
                        "has_get_content_api": true,
                    }));
                    let is_autodown = url.starts_with("https://")
                        && status_code == 200
                        && content_type.as_deref().is_some_and(|ct| {
                            ase_m0::autoweb::admit_media(ct, ase_m0::autoweb::DOCUMENT_MEDIA, true)
                                .is_ok()
                        });
                    if !is_autodown {
                        return None;
                    }
                    let tab = state.tabs.get_mut(&tab_id)?;
                    let matches_top = tab.top_nav_urls.last() == Some(&url)
                        || tab.pending_url.as_deref() == Some(url.as_str());
                    if tab.closed || !matches_top {
                        return None;
                    }
                    tab.handoff_pending_gen = Some(generation);
                    Some((
                        generation,
                        tab.top_nav_urls.clone(),
                        content_type.clone().unwrap_or_default(),
                        vary.clone(),
                    ))
                })
                .flatten();

                if let Some((generation, redirect_urls, ct_str, vary_opt)) = handoff_ctx {
                    let url_clone = url.clone();
                    let wv_opt = sender.clone();
                    let handler = WebResourceResponseViewGetContentCompletedHandler::create(
                        Box::new(move |err, stream| {
                            let mut stop_wv = None;
                            let bytes_res = match err.and_then(|()| {
                                stream.ok_or_else(|| windows::core::Error::from(E_POINTER))
                            }) {
                                Ok(s) => read_istream_bounded(
                                    &s,
                                    ase_m0::autoweb::MAX_DOCUMENT_BYTES,
                                ),
                                Err(e) => Err(format!("GetContent failed: {e}")),
                            };
                            let outcome_to_push = match bytes_res {
                                Ok(bytes) => match String::from_utf8(bytes) {
                                    Ok(body) => match ase_m0::autoweb::admit_readonly_document(&body)
                                    {
                                        Ok(()) => {
                                            let sha256_hex =
                                                ase_m0::autoweb::sha256_hex(body.as_bytes());
                                            let title = crate::add_doc::derive_autodown_title(
                                                &body,
                                                &url_clone,
                                            );
                                            Ok((body, sha256_hex, title))
                                        }
                                        Err(r) => Err(r.message()),
                                    },
                                    Err(e) => Err(format!(
                                        "document-admission: document is not valid UTF-8: {e}"
                                    )),
                                },
                                Err(e) => Err(e),
                            };
                            with_probe(|state| {
                                let Some(tab) = state.tabs.get_mut(&tab_id) else {
                                    state.report.dropped_late_callbacks += 1;
                                    return;
                                };
                                if tab.closed || tab.handoff_pending_gen != Some(generation) {
                                    state.report.dropped_late_callbacks += 1;
                                    return;
                                }
                                tab.handoff_pending_gen = None;
                                tab.pending_url = None;
                                match outcome_to_push {
                                    Ok((body, sha256_hex, title)) => {
                                        let bytes_len = body.len();
                                        state.report.handoff_events.push(json!({
                                            "tab_id": tab_id,
                                            "generation": generation,
                                            "url": url_clone,
                                            "status_code": status_code,
                                            "content_type": ct_str,
                                            "vary": vary_opt,
                                            "redirect_urls": redirect_urls,
                                            "bytes": bytes_len,
                                            "single_response_consumed": true,
                                            "cookie_ownership": "webview2_profile_isolated_from_add_client",
                                            "admitted": true,
                                            "error": serde_json::Value::Null,
                                        }));
                                        stop_wv = wv_opt.clone();
                                        push_probe_outcome!(state, 
                                            WebViewOutcome::AutoDownHandoff {
                                                tab_id,
                                                generation,
                                                url: url_clone,
                                                title,
                                                body,
                                                sha256_hex,
                                                redirect_urls,
                                                status_code,
                                                content_type: ct_str,
                                                vary: vary_opt,
                                            },
                                        );
                                    }
                                    Err(err_msg) => {
                                        state.report.handoff_events.push(json!({
                                            "tab_id": tab_id,
                                            "generation": generation,
                                            "url": url_clone,
                                            "status_code": status_code,
                                            "content_type": ct_str,
                                            "vary": vary_opt,
                                            "redirect_urls": redirect_urls,
                                            "single_response_consumed": true,
                                            "cookie_ownership": "webview2_profile_isolated_from_add_client",
                                            "admitted": false,
                                            "error": err_msg,
                                        }));
                                        state.report.failures.push(json!({
                                            "tab_id": tab_id,
                                            "generation": generation,
                                            "url": url_clone,
                                            "web_error_status": 0,
                                            "message": err_msg,
                                        }));
                                        push_probe_outcome!(state, WebViewOutcome::Failed {
                                            tab_id,
                                            generation,
                                            url: url_clone,
                                            message: err_msg,
                                            web_error_status: 0,
                                        });
                                    }
                                }
                            });
                            if let Some(wv) = stop_wv {
                                let _ = wv.Stop();
                            }
                            Ok(())
                        }),
                    );
                    if resp.GetContent(&handler).is_err() {
                        with_probe(|state| {
                            if let Some(tab) = state.tabs.get_mut(&tab_id) {
                                tab.handoff_pending_gen = None;
                                tab.pending_url = None;
                                tab.in_flight_nav = false;
                            }
                        });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
    }

    webview.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut is_success = BOOL(0);
            args.IsSuccess(&mut is_success)?;
            let mut error_status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
            args.WebErrorStatus(&mut error_status)?;
            let http_status_code = args
                .cast::<ICoreWebView2NavigationCompletedEventArgs2>()
                .ok()
                .and_then(|args2| {
                    let mut code = 0i32;
                    unsafe { args2.HttpStatusCode(&mut code) }.ok().map(|()| code)
                })
                .unwrap_or(0);
            let mut nav_id = 0u64;
            let _ = args.NavigationId(&mut nav_id);

            let (url, title, can_go_back, can_go_forward) = if let Some(ref wv) = sender {
                let mut uri_pw = PWSTR::null();
                let _ = wv.Source(&mut uri_pw);
                let u = take_pwstr(uri_pw);

                let mut title_pw = PWSTR::null();
                let _ = wv.DocumentTitle(&mut title_pw);
                let t = take_pwstr(title_pw);

                let mut back = BOOL(0);
                let mut fwd = BOOL(0);
                let _ = wv.CanGoBack(&mut back);
                let _ = wv.CanGoForward(&mut fwd);
                (u, t, back.as_bool(), fwd.as_bool())
            } else {
                (String::new(), String::new(), false, false)
            };

            let mut committed_probe_url: Option<String> = None;
            with_probe(|state| {
                let Some(tab) = state.tabs.get_mut(&tab_id) else {
                    state.report.dropped_late_callbacks += 1;
                    state.report.callbacks.push(json!({
                        "event": "NavigationCompleted_dropped",
                        "tab_id": tab_id,
                        "navigation_id": nav_id,
                        "reason": "tab closed",
                    }));
                    return;
                };
                if tab.closed {
                    state.report.dropped_late_callbacks += 1;
                    state.report.callbacks.push(json!({
                        "event": "NavigationCompleted_dropped",
                        "tab_id": tab_id,
                        "navigation_id": nav_id,
                        "reason": "tab closed",
                    }));
                    return;
                }

                let generation = tab.generation;
                if tab.handoff_pending_gen == Some(generation) {
                    tab.in_flight_nav = false;
                    tab.pending_url = None;
                    state.report.callbacks.push(json!({
                        "event": "NavigationCompleted",
                        "tab_id": tab_id,
                        "generation": generation,
                        "navigation_id": nav_id,
                        "is_success": is_success.as_bool(),
                        "suppressed_for_autodown_handoff": true,
                        "url": url,
                    }));
                    return;
                }
                tab.in_flight_nav = false;
                if should_commit_navigation(is_success.as_bool(), http_status_code) {
                    let committed_url = if url.is_empty() {
                        tab.pending_url.take().unwrap_or_default()
                    } else {
                        tab.pending_url = None;
                        url
                    };
                    tab.current_url = committed_url.clone();
                    tab.title = if title.is_empty() {
                        committed_url.clone()
                    } else {
                        title.clone()
                    };
                    tab.can_go_back = can_go_back;
                    tab.can_go_forward = can_go_forward;
                    if committed_url.starts_with("http://") || committed_url.starts_with("https://")
                    {
                        committed_probe_url = Some(committed_url.clone());
                    }
                    state.report.callbacks.push(json!({
                        "event": "NavigationCompleted",
                        "tab_id": tab_id,
                        "generation": generation,
                        "navigation_id": nav_id,
                        "is_success": true,
                        "http_status_code": http_status_code,
                        "url": committed_url,
                        "title": tab.title,
                        "can_go_back": can_go_back,
                        "can_go_forward": can_go_forward,
                    }));
                    push_probe_outcome!(state, WebViewOutcome::Committed {
                        tab_id,
                        generation,
                        url: committed_url,
                        title: tab.title.clone(),
                        can_go_back,
                        can_go_forward,
                        nav_kind: tab.last_nav_kind,
                    });
                } else {
                    let failed_url = tab.pending_url.take().unwrap_or_else(|| url.clone());
                    let err_name = web_error_name(error_status);
                    let is_scheme_cancel = error_status
                        == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
                        && tab.blocked_schemes_count > 0;
                    state.report.callbacks.push(json!({
                        "event": "NavigationCompleted",
                        "tab_id": tab_id,
                        "generation": generation,
                        "navigation_id": nav_id,
                        "is_success": false,
                        "http_status_code": http_status_code,
                        "web_error_status": error_status.0,
                        "web_error_name": err_name,
                        "url": failed_url,
                        "scheme_cancel": is_scheme_cancel,
                    }));
                    if !is_scheme_cancel {
                        let msg = format!(
                            "WebView2 navigation failed ({err_name}, status {}): {failed_url}",
                            error_status.0
                        );
                        state.report.failures.push(json!({
                            "tab_id": tab_id,
                            "generation": generation,
                            "url": failed_url,
                            "web_error_status": error_status.0,
                            "web_error_name": err_name,
                            "message": msg,
                        }));
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation,
                            url: failed_url,
                            message: msg,
                            web_error_status: error_status.0,
                        });
                    }
                }
            });
            // PLAN-048: asynchronously probe for visible password/OTP inputs (values never read).
            if let (Some(probe_url), Some(wv)) = (committed_probe_url, sender) {
                // PLAN-062: trigger an immediate first-frame screenshot kick in desktop mode.
                request_desktop_screenshot_kick(tab_id, &wv);
                // PLAN-058: capture a throttled JPEG thumbnail for the `about:start` Top Sites card grid.
                let should_capture_thumb = with_probe(|state| {
                    if state.options.probe_mode || state.options.desktop_mode || state.closing_all {
                        return false;
                    }
                    let is_visible_active = state
                        .last_layout
                        .is_some_and(|l| l.active_is_webview && l.active_tab_id == tab_id);
                    if !is_visible_active {
                        return false;
                    }
                    let key = probe_url.trim().to_ascii_lowercase();
                    let recently = state
                        .thumbnail_captured_at
                        .get(&key)
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(120));
                    if recently {
                        false
                    } else {
                        state.thumbnail_captured_at.insert(key, Instant::now());
                        true
                    }
                })
                .unwrap_or(false);
                if should_capture_thumb {
                    let thumb_url = probe_url.clone();
                    let method = HSTRING::from("Page.captureScreenshot");
                    let params =
                        HSTRING::from(r#"{"format":"jpeg","quality":60,"optimizeForSpeed":true}"#);
                    let thumb_handler = CallDevToolsProtocolMethodCompletedHandler::create(
                        Box::new(move |err, result_json| {
                            if err.is_err() {
                                return Ok(());
                            }
                            let b64 = serde_json::from_str::<serde_json::Value>(&result_json)
                                .ok()
                                .and_then(|v| {
                                    v.get("data").and_then(|d| d.as_str()).map(str::to_string)
                                });
                            if let Some(b64) = b64 {
                                use base64::Engine as _;
                                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64)
                                {
                                    if bytes.len() >= 100 {
                                        with_probe(|state| {
                                            push_probe_outcome!(
                                                state,
                                                WebViewOutcome::ThumbnailCaptured {
                                                    url: thumb_url.clone(),
                                                    image_bytes: bytes,
                                                    ext: "jpg".to_string(),
                                                }
                                            );
                                        });
                                    }
                                }
                            }
                            Ok(())
                        }),
                    );
                    let _ = wv.CallDevToolsProtocolMethod(
                        PCWSTR::from_raw(method.as_ptr()),
                        PCWSTR::from_raw(params.as_ptr()),
                        &thumb_handler,
                    );
                }

                let vault_nonce = with_probe(|state| {
                    state
                        .com_tabs
                        .get(&tab_id)
                        .and_then(|c| c.vault_bridge.as_ref().map(|b| b.nonce.clone()))
                })
                .flatten();
                if let Some(nonce) = vault_nonce {
                    ensure_vault_bridge_for_current_document(&wv, &nonce);
                }

                let probe_script =
                    HSTRING::from(crate::credential_vault::build_login_form_probe_script());
                let fallback_origin = probe_url;
                let handler = ExecuteScriptCompletedHandler::create(Box::new(
                    move |err, result_json| {
                        if err.is_err() {
                            return Ok(());
                        }
                        let parsed = serde_json::from_str::<serde_json::Value>(&result_json)
                            .ok()
                            .and_then(|v| {
                                if let Some(s) = v.as_str() {
                                    serde_json::from_str::<serde_json::Value>(s).ok()
                                } else {
                                    Some(v)
                                }
                            });
                        if let Some(v) = parsed {
                            let pw = v
                                .get("password_inputs")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(0) as usize;
                            let otp = v
                                .get("otp_inputs")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(0) as usize;
                            if pw > 0 || otp > 0 {
                                let origin = v
                                    .get("origin")
                                    .and_then(|x| x.as_str())
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or(&fallback_origin)
                                    .to_string();
                                with_probe(|state| {
                                    push_probe_outcome!(state, WebViewOutcome::LoginFormDetected {
                                        tab_id,
                                        origin,
                                        password_inputs: pw,
                                        otp_inputs: otp,
                                    });
                                });
                            }
                        }
                        Ok(())
                    },
                ));
                let _ = wv.ExecuteScript(PCWSTR::from_raw(probe_script.as_ptr()), &handler);
            }
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut uri_pw = PWSTR::null();
            args.Uri(&mut uri_pw)?;
            let uri = take_pwstr(uri_pw);
            let mut has_size = false;
            let mut has_position = false;
            let mut feat_w = 0u32;
            let mut feat_h = 0u32;
            if let Ok(features) = args.WindowFeatures() {
                let mut hs = BOOL(0);
                if features.HasSize(&mut hs).is_ok() {
                    has_size = hs.as_bool();
                }
                let mut hp = BOOL(0);
                if features.HasPosition(&mut hp).is_ok() {
                    has_position = hp.as_bool();
                }
                if has_size {
                    let _ = features.Width(&mut feat_w);
                    let _ = features.Height(&mut feat_h);
                }
            }
            let scheme = uri
                .split_once(':')
                .map(|(s, _)| s.to_ascii_lowercase())
                .unwrap_or_default();

            match classify_new_window_request(&uri, has_size, has_position) {
                NewWindowDisposition::BlockScheme => {
                    args.SetHandled(true)?;
                    with_probe(|state| {
                        let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                        if let Some(tab) = state.tabs.get_mut(&tab_id) {
                            tab.blocked_schemes_count += 1;
                        }
                        state.report.blocked_schemes.push(json!({
                            "tab_id": tab_id,
                            "generation": generation,
                            "uri": uri,
                            "scheme": scheme,
                            "cancelled_in": "NewWindowRequested",
                            "host_objects_allowed": false,
                            "web_message_enabled": false,
                        }));
                        push_probe_outcome!(state, WebViewOutcome::SchemeBlocked {
                            tab_id,
                            generation,
                            uri,
                            scheme,
                        });
                    });
                    Ok(())
                }
                NewWindowDisposition::NewTab => {
                    args.SetHandled(true)?;
                    with_probe(|state| {
                        let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                        state.report.callbacks.push(json!({
                            "event": "NewWindowRequested",
                            "tab_id": tab_id,
                            "generation": generation,
                            "uri": uri,
                            "handled_as": "new_tab",
                        }));
                        push_probe_outcome!(state, WebViewOutcome::OpenNewTab {
                            opener_tab_id: tab_id,
                            url: uri,
                        });
                    });
                    Ok(())
                }
                NewWindowDisposition::PopupWindow => {
                    let ctx = with_probe(|state| {
                        if state.closing_all {
                            return None;
                        }
                        let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                        Some((
                            state.env.clone(),
                            state.host_hwnd,
                            state.options.desktop_mode,
                            generation,
                        ))
                    })
                    .flatten();
                    let Some((Some(env), owner, desktop_mode, generation)) = ctx else {
                        args.SetHandled(true)?;
                        if matches!(scheme.as_str(), "http" | "https") {
                            with_probe(|state| {
                                push_probe_outcome!(state, WebViewOutcome::OpenNewTab {
                                    opener_tab_id: tab_id,
                                    url: uri,
                                });
                            });
                        }
                        return Ok(());
                    };
                    if desktop_mode {
                        args.SetHandled(true)?;
                        if matches!(scheme.as_str(), "http" | "https") {
                            with_probe(|state| {
                                state.report.callbacks.push(json!({
                                    "event": "NewWindowRequested",
                                    "tab_id": tab_id,
                                    "generation": generation,
                                    "uri": uri,
                                    "handled_as": "new_tab",
                                }));
                                push_probe_outcome!(state, WebViewOutcome::OpenNewTab {
                                    opener_tab_id: tab_id,
                                    url: uri,
                                });
                            });
                        }
                        return Ok(());
                    }

                    let deferral = args.GetDeferral()?;
                    let Some(popup_hwnd) =
                        create_webview_popup_hwnd(owner, feat_w, feat_h, "登录 / 弹窗")
                    else {
                        let _ = args.SetHandled(true);
                        let _ = deferral.Complete();
                        return Ok(());
                    };
                    with_probe(|state| {
                        state.popup_windows.insert(
                            popup_hwnd.0 as isize,
                            PopupWindowHandle {
                                hwnd: popup_hwnd,
                                controller: None,
                                webview: None,
                                net_receivers: None,
                            },
                        );
                        state.report.callbacks.push(json!({
                            "event": "NewWindowRequested",
                            "tab_id": tab_id,
                            "generation": generation,
                            "uri": uri,
                            "handled_as": "popup_window",
                        }));
                    });

                    let args_for_cb = args.clone();
                    let deferral_for_cb = deferral.clone();
                    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |error_code, controller| {
                            let still_alive = with_probe(|state| {
                                !state.closing_all
                                    && state.popup_windows.contains_key(&(popup_hwnd.0 as isize))
                            })
                            .unwrap_or(false);
                            let Some(ctrl) = controller.filter(|_| error_code.is_ok() && still_alive)
                            else {
                                with_probe(|state| {
                                    state.popup_windows.remove(&(popup_hwnd.0 as isize));
                                });
                                if IsWindow(Some(popup_hwnd)).as_bool() {
                                    let _ = DestroyWindow(popup_hwnd);
                                }
                                let _ = args_for_cb.SetHandled(true);
                                let _ = deferral_for_cb.Complete();
                                return Ok(());
                            };
                            let Ok(wv) = ctrl.CoreWebView2() else {
                                let _ = ctrl.Close();
                                with_probe(|state| {
                                    state.popup_windows.remove(&(popup_hwnd.0 as isize));
                                });
                                if IsWindow(Some(popup_hwnd)).as_bool() {
                                    let _ = DestroyWindow(popup_hwnd);
                                }
                                let _ = args_for_cb.SetHandled(true);
                                let _ = deferral_for_cb.Complete();
                                return Ok(());
                            };
                            if let Ok(settings) = wv.Settings() {
                                let _ = settings.SetAreHostObjectsAllowed(false);
                                let _ = settings.SetIsWebMessageEnabled(false);
                            }
                            let mut tok = 0i64;
                            let _ = wv.add_WindowCloseRequested(
                                &WindowCloseRequestedEventHandler::create(Box::new(
                                    move |_s, _a| {
                                        with_probe(|state| {
                                            state.report.callbacks.push(json!({
                                                "event": "PopupWindowCloseRequested",
                                                "opener_tab_id": tab_id,
                                            }));
                                        });
                                        let _ = PostMessageW(
                                            Some(popup_hwnd),
                                            WM_CLOSE,
                                            WPARAM(0),
                                            LPARAM(0),
                                        );
                                        Ok(())
                                    },
                                )),
                                &mut tok,
                            );
                            let _ = wv.add_DocumentTitleChanged(
                                &DocumentTitleChangedEventHandler::create(Box::new(
                                    move |sender, _a| {
                                        if let Some(wv_ref) = sender {
                                            let mut t_pw = PWSTR::null();
                                            if wv_ref.DocumentTitle(&mut t_pw).is_ok() {
                                                let title = take_pwstr(t_pw);
                                                if !title.is_empty()
                                                    && IsWindow(Some(popup_hwnd)).as_bool()
                                                {
                                                    let wide = HSTRING::from(title);
                                                    let _ = SetWindowTextW(
                                                        popup_hwnd,
                                                        PCWSTR::from_raw(wide.as_ptr()),
                                                    );
                                                }
                                            }
                                        }
                                        Ok(())
                                    },
                                )),
                                &mut tok,
                            );
                            let _ = wv.add_NavigationStarting(
                                &NavigationStartingEventHandler::create(Box::new(
                                    move |_s, nav_args| {
                                        let Some(nav_args) = nav_args else {
                                            return Ok(());
                                        };
                                        let mut u_pw = PWSTR::null();
                                        if nav_args.Uri(&mut u_pw).is_ok() {
                                            let u = take_pwstr(u_pw);
                                            let lower = u.trim().to_ascii_lowercase();
                                            let allowed = lower.is_empty()
                                                || lower == "about:blank"
                                                || lower.starts_with("http://")
                                                || lower.starts_with("https://");
                                            if !allowed {
                                                let _ = nav_args.SetCancel(true);
                                            }
                                        }
                                        Ok(())
                                    },
                                )),
                                &mut tok,
                            );
                            let _ = wv.add_NewWindowRequested(
                                &NewWindowRequestedEventHandler::create(Box::new(
                                    move |_s, nw_args| {
                                        let Some(nw_args) = nw_args else {
                                            return Ok(());
                                        };
                                        let mut u_pw = PWSTR::null();
                                        if nw_args.Uri(&mut u_pw).is_ok() {
                                            let u = take_pwstr(u_pw);
                                            let sc = u
                                                .split_once(':')
                                                .map(|(s, _)| s.to_ascii_lowercase())
                                                .unwrap_or_default();
                                            let _ = nw_args.SetHandled(true);
                                            if matches!(sc.as_str(), "http" | "https") {
                                                with_probe(|state| {
                                                    push_probe_outcome!(
                                                        state,
                                                        WebViewOutcome::OpenNewTab {
                                                            opener_tab_id: tab_id,
                                                            url: u,
                                                        }
                                                    );
                                                });
                                            }
                                        }
                                        Ok(())
                                    },
                                )),
                                &mut tok,
                            );

                            let net_receivers = install_network_failure_tracker(tab_id, &wv);
                            let mut rc = RECT::default();
                            if GetClientRect(popup_hwnd, &mut rc).is_ok() {
                                let _ = ctrl.SetBounds(rc);
                            }
                            let _ = ctrl.SetIsVisible(true);
                            with_probe(|state| {
                                if let Some(entry) =
                                    state.popup_windows.get_mut(&(popup_hwnd.0 as isize))
                                {
                                    entry.controller = Some(ctrl.clone());
                                    entry.webview = Some(wv.clone());
                                    entry.net_receivers = net_receivers;
                                }
                            });
                            let _ = ShowWindow(popup_hwnd, SW_SHOW);
                            let _ = SetForegroundWindow(popup_hwnd);
                            let _ = args_for_cb.SetNewWindow(&wv);
                            let _ = args_for_cb.SetHandled(true);
                            let _ = deferral_for_cb.Complete();
                            Ok(())
                        },
                    ));
                    if let Err(_e) = env.CreateCoreWebView2Controller(popup_hwnd, &handler) {
                        with_probe(|state| {
                            state.popup_windows.remove(&(popup_hwnd.0 as isize));
                        });
                        if IsWindow(Some(popup_hwnd)).as_bool() {
                            let _ = DestroyWindow(popup_hwnd);
                        }
                        let _ = args.SetHandled(true);
                        let _ = deferral.Complete();
                    }
                    Ok(())
                }
            }
        })),
        &mut token,
    )?;

    if let Ok(webview11) = webview.cast::<ICoreWebView2_11>() {
        webview11.add_ContextMenuRequested(
            &ContextMenuRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let target = args.ContextMenuTarget()?;
                let mut has_link = BOOL(0);
                target.HasLinkUri(&mut has_link)?;
                let valid_link_uri = if has_link.as_bool() {
                    let mut uri_pw = PWSTR::null();
                    target.LinkUri(&mut uri_pw)?;
                    let link_uri = take_pwstr(uri_pw);
                    let scheme = link_uri
                        .split_once(':')
                        .map(|(s, _)| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    if matches!(scheme.as_str(), "http" | "https") {
                        Some(link_uri)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let mut has_selection = BOOL(0);
                let _ = target.HasSelection(&mut has_selection);
                let selection_text = if has_selection.as_bool() {
                    let mut sel_pw = PWSTR::null();
                    if target.SelectionText(&mut sel_pw).is_ok() {
                        let s = take_pwstr(sel_pw);
                        let trimmed = s.trim().to_string();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                if valid_link_uri.is_none() && selection_text.is_none() {
                    return Ok(());
                }
                let Some(env) = with_probe(|state| state.env.clone()).flatten() else {
                    return Ok(());
                };
                let Ok(env9) = env.cast::<ICoreWebView2Environment9>() else {
                    return Ok(());
                };
                let items = args.MenuItems()?;
                let mut insert_at = 0u32;

                if let Some(link_uri) = valid_link_uri.clone() {
                    let label = HSTRING::from("在新标签页中打开链接");
                    if let Ok(item) = env9.CreateContextMenuItem(
                        PCWSTR::from_raw(label.as_ptr()),
                        None::<&IStream>,
                        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                    ) {
                        let link_for_click = link_uri.clone();
                        let mut item_token = 0i64;
                        item.add_CustomItemSelected(
                            &CustomItemSelectedEventHandler::create(Box::new(move |_s, _a| {
                                let url = link_for_click.clone();
                                with_probe(|state| {
                                    let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                                    state.report.callbacks.push(json!({
                                        "event": "ContextMenuOpenNewTab",
                                        "tab_id": tab_id,
                                        "generation": generation,
                                        "uri": url,
                                    }));
                                    push_probe_outcome!(state, WebViewOutcome::OpenNewTab {
                                        opener_tab_id: tab_id,
                                        url,
                                    });
                                });
                                Ok(())
                            })),
                            &mut item_token,
                        )?;
                        let mut count = 0u32;
                        items.Count(&mut count)?;
                        for idx in (0..count).rev() {
                            if let Ok(existing) = items.GetValueAtIndex(idx) {
                                let mut name_pw = PWSTR::null();
                                if existing.Name(&mut name_pw).is_ok() {
                                    let name = take_pwstr(name_pw);
                                    if name == "openLinkInNewWindow" {
                                        let _ = items.RemoveValueAtIndex(idx);
                                    }
                                }
                            }
                        }
                        items.InsertValueAtIndex(insert_at, &item)?;
                        insert_at += 1;
                    }
                }

                // PLAN-048: inject AutoScape selection actions (translate / clip+highlight / AutoLens).
                let mut injected_selection_items = 0u32;
                if let Some(sel_text) = selection_text.as_ref() {
                    let (page_url, page_title) = with_probe(|state| {
                        state
                            .tabs
                            .get(&tab_id)
                            .map(|t| (t.current_url.clone(), t.title.clone()))
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                    let specs = [
                        ("划词翻译 (AutoScape)", "translate"),
                        ("高亮批注并剪藏 (AutoScape)", "clip_highlight"),
                        ("AutoLens 采集选区 (AutoScape)", "lens_capture"),
                    ];
                    for (label_str, action_str) in specs {
                        let label = HSTRING::from(label_str);
                        if let Ok(item) = env9.CreateContextMenuItem(
                            PCWSTR::from_raw(label.as_ptr()),
                            None::<&IStream>,
                            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
                        ) {
                            let sel_clone = sel_text.clone();
                            let url_clone = page_url.clone();
                            let title_clone = page_title.clone();
                            let action_owned = action_str.to_string();
                            let mut item_token = 0i64;
                            let _ = item.add_CustomItemSelected(
                                &CustomItemSelectedEventHandler::create(Box::new(move |_s, _a| {
                                    let action = action_owned.clone();
                                    let sel = sel_clone.clone();
                                    let p_url = url_clone.clone();
                                    let p_title = title_clone.clone();
                                    with_probe(|state| {
                                        let generation =
                                            state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                                        state.report.callbacks.push(json!({
                                            "event": "ContextMenuSelectionAction",
                                            "tab_id": tab_id,
                                            "generation": generation,
                                            "action": action,
                                            "selection_len": sel.len(),
                                        }));
                                        push_probe_outcome!(state, 
                                            WebViewOutcome::ContextSelectionAction {
                                                tab_id,
                                                action,
                                                selection_text: sel,
                                                page_url: p_url,
                                                page_title: p_title,
                                            },
                                        );
                                    });
                                    Ok(())
                                })),
                                &mut item_token,
                            );
                            if items.InsertValueAtIndex(insert_at, &item).is_ok() {
                                insert_at += 1;
                                injected_selection_items += 1;
                            }
                        }
                    }
                }

                with_probe(|state| {
                    let generation = state.tabs.get(&tab_id).map_or(0, |t| t.generation);
                    state.report.callbacks.push(json!({
                        "event": "ContextMenuRequested",
                        "tab_id": tab_id,
                        "generation": generation,
                        "link_uri": valid_link_uri,
                        "injected_open_new_tab": valid_link_uri.is_some(),
                        "injected_selection_items": injected_selection_items,
                    }));
                });
                Ok(())
            })),
            &mut token,
        )?;
    }

    controller.add_GotFocus(
        &FocusChangedEventHandler::create(Box::new(move |_sender, _args| {
            with_probe(|state| {
                state.report.focus_transitions.push(json!({
                    "event": "webview_got_focus",
                    "tab_id": tab_id,
                }));
                if state.last_layout.is_some_and(|l| l.open_menu) {
                    push_probe_outcome!(state, WebViewOutcome::MenuDismissed);
                }
            });
            Ok(())
        })),
        &mut token,
    )?;

    controller.add_LostFocus(
        &FocusChangedEventHandler::create(Box::new(move |_sender, _args| {
            with_probe(|state| {
                state.report.focus_transitions.push(json!({
                    "event": "webview_lost_focus",
                    "tab_id": tab_id,
                }));
            });
            Ok(())
        })),
        &mut token,
    )?;

    controller.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = Default::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            let mut vk = 0u32;
            args.VirtualKey(&mut vk)?;
            let ctrl_down = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift_down = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let alt_down = GetKeyState(VK_MENU.0 as i32) < 0;

            let emit_menu = |cmd: &str, event: &str| {
                with_probe(|state| {
                    state.report.focus_transitions.push(json!({
                        "event": event,
                        "tab_id": tab_id,
                    }));
                    push_probe_outcome!(
                        state,
                        WebViewOutcome::MenuCommand(cmd.to_string())
                    );
                });
            };

            if ctrl_down && !alt_down {
                if vk == ('L' as u32) {
                    args.SetHandled(true)?;
                    with_probe(|state| {
                        state.report.focus_transitions.push(json!({
                            "event": "ctrl_l_accelerator_intercepted",
                            "tab_id": tab_id,
                        }));
                        state
                            .outcomes
                            .push_back(WebViewOutcome::FocusAddressBarRequested);
                    });
                } else if vk == ('H' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("open_history", "ctrl_h_accelerator_intercepted");
                } else if vk == ('J' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("toggle_downloads", "ctrl_j_accelerator_intercepted");
                } else if vk == ('B' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("toggle_bar", "ctrl_shift_b_accelerator_intercepted");
                } else if vk == ('I' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("open_devtools", "ctrl_shift_i_accelerator_intercepted");
                } else if vk == ('N' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu(
                        "new_inprivate_window",
                        "ctrl_shift_n_accelerator_intercepted",
                    );
                } else if vk == ('N' as u32) {
                    args.SetHandled(true)?;
                    emit_menu("new_window", "ctrl_n_accelerator_intercepted");
                } else if vk == ('T' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("reopen_closed_tab", "ctrl_shift_t_accelerator_intercepted");
                } else if vk == ('T' as u32) {
                    args.SetHandled(true)?;
                    emit_menu("new_tab", "ctrl_t_accelerator_intercepted");
                } else if vk == ('W' as u32) || vk == (VK_F4.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("close_active_tab", "ctrl_w_accelerator_intercepted");
                } else if vk == ('D' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("fav_add", "ctrl_d_accelerator_intercepted");
                } else if vk == ('F' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("find_open", "ctrl_f_accelerator_intercepted");
                } else if vk == ('R' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("hard_refresh", "ctrl_shift_r_accelerator_intercepted");
                } else if vk == (VK_F5.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("hard_refresh", "ctrl_f5_accelerator_intercepted");
                } else if vk == ('R' as u32) {
                    args.SetHandled(true)?;
                    emit_menu("refresh", "ctrl_r_accelerator_intercepted");
                } else if vk == ('P' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("export_pdf", "ctrl_p_accelerator_intercepted");
                } else if vk == ('A' as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("toggle_tab_search", "ctrl_shift_a_accelerator_intercepted");
                } else if vk == ('K' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("open_command_palette", "ctrl_k_accelerator_intercepted");
                } else if vk == (VK_OEM_COMMA.0 as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("open_settings", "ctrl_comma_accelerator_intercepted");
                } else if vk == 0xDC && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("toggle_split_view", "ctrl_backslash_accelerator_intercepted");
                } else if vk == (VK_TAB.0 as u32) {
                    args.SetHandled(true)?;
                    if shift_down {
                        emit_menu("prev_tab", "ctrl_shift_tab_accelerator_intercepted");
                    } else {
                        emit_menu("next_tab", "ctrl_tab_accelerator_intercepted");
                    }
                } else if vk == (VK_NEXT.0 as u32) {
                    args.SetHandled(true)?;
                    if shift_down {
                        emit_menu("move_tab_right", "ctrl_shift_pgdn_accelerator_intercepted");
                    } else {
                        emit_menu("next_tab", "ctrl_pgdn_accelerator_intercepted");
                    }
                } else if vk == (VK_PRIOR.0 as u32) {
                    args.SetHandled(true)?;
                    if shift_down {
                        emit_menu("move_tab_left", "ctrl_shift_pgup_accelerator_intercepted");
                    } else {
                        emit_menu("prev_tab", "ctrl_pgup_accelerator_intercepted");
                    }
                } else if ('1' as u32..='8' as u32).contains(&vk) && !shift_down {
                    let slot = (vk - ('0' as u32)) as usize;
                    args.SetHandled(true)?;
                    emit_menu(
                        &format!("select_tab_{slot}"),
                        "ctrl_digit_accelerator_intercepted",
                    );
                } else if vk == ('9' as u32) && !shift_down {
                    args.SetHandled(true)?;
                    emit_menu("select_last_tab", "ctrl_9_accelerator_intercepted");
                } else if vk == (VK_OEM_PLUS.0 as u32) || vk == (VK_ADD.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("zoom_in", "ctrl_plus_accelerator_intercepted");
                } else if vk == (VK_OEM_MINUS.0 as u32) || vk == (VK_SUBTRACT.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("zoom_out", "ctrl_minus_accelerator_intercepted");
                } else if vk == ('0' as u32) || vk == (VK_NUMPAD0.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("zoom_reset", "ctrl_0_accelerator_intercepted");
                }
            } else if alt_down && !ctrl_down {
                if vk == (VK_LEFT.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("back", "alt_left_accelerator_intercepted");
                } else if vk == (VK_RIGHT.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("forward", "alt_right_accelerator_intercepted");
                } else if vk == (VK_HOME.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("go_home", "alt_home_accelerator_intercepted");
                } else if vk == ('D' as u32) {
                    args.SetHandled(true)?;
                    with_probe(|state| {
                        state.report.focus_transitions.push(json!({
                            "event": "alt_d_accelerator_intercepted",
                            "tab_id": tab_id,
                        }));
                        state
                            .outcomes
                            .push_back(WebViewOutcome::FocusAddressBarRequested);
                    });
                }
            } else if !ctrl_down && !alt_down {
                if vk == (VK_F5.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("refresh", "f5_accelerator_intercepted");
                } else if vk == (VK_F6.0 as u32) {
                    args.SetHandled(true)?;
                    with_probe(|state| {
                        state.report.focus_transitions.push(json!({
                            "event": "f6_accelerator_intercepted",
                            "tab_id": tab_id,
                        }));
                        state
                            .outcomes
                            .push_back(WebViewOutcome::FocusAddressBarRequested);
                    });
                } else if vk == (VK_F11.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("toggle_fullscreen", "f11_accelerator_intercepted");
                } else if vk == (VK_F12.0 as u32) {
                    args.SetHandled(true)?;
                    emit_menu("open_devtools", "f12_accelerator_intercepted");
                } else if vk == (VK_ESCAPE.0 as u32) && shift_down {
                    args.SetHandled(true)?;
                    emit_menu("open_task_manager", "shift_esc_accelerator_intercepted");
                } else if vk == (VK_ESCAPE.0 as u32) {
                    let host_overlay_open = with_probe(|state| {
                        state
                            .last_layout
                            .is_some_and(|l| l.open_menu || l.find_open)
                    })
                    .unwrap_or(false);
                    if host_overlay_open {
                        args.SetHandled(true)?;
                        emit_menu("escape_overlay", "escape_accelerator_intercepted");
                    }
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_ProcessFailed(
        &ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
            let kind = args
                .as_ref()
                .and_then(|a| {
                    let mut k = Default::default();
                    a.ProcessFailedKind(&mut k).ok().map(|()| k)
                })
                .unwrap_or_default();
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                handle_browser_process_exited(env_gen, 0, kind.0, "ProcessFailed_BrowserProcessExited");
                return Ok(());
            }
            // GPU / 工具 / PPAPI 进程退出不使该页签内容失效（WebView2 会自行重启这些
            // 进程），只留证据；只有渲染类与沙箱辅助进程退出才隔离页签。
            if matches!(
                kind,
                COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED
                    | COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED
                    | COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED
                    | COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED
            ) {
                with_probe(|state| {
                    let stale = state.closing_all
                        || env_gen != state.env_generation
                        || state
                            .tabs
                            .get(&tab_id)
                            .is_none_or(|t| t.closed || t.controller_generation != ctrl_gen);
                    if !stale {
                        state.report.fault_events.push(json!({
                            "event": "ProcessFailed",
                            "tab_id": tab_id,
                            "env_generation": env_gen,
                            "controller_generation": ctrl_gen,
                            "kind": kind.0,
                            "outcome": "non-content process; tab kept",
                        }));
                    }
                });
                return Ok(());
            }
            let (stale, hide_hwnd, dropped_com, spare, pending_permissions) = with_probe(|state| {
                let stale = state.closing_all
                    || env_gen != state.env_generation
                    || state
                        .tabs
                        .get(&tab_id)
                        .is_none_or(|t| t.closed || t.controller_generation != ctrl_gen);
                if stale {
                    state.report.dropped_late_callbacks += 1;
                    return (true, None, None, None, Vec::new());
                }
                let dropped_com = state.com_tabs.remove(&tab_id);
                state.apply_cache.remove(tab_id);
                if let Some(tab) = state.tabs.get_mut(&tab_id) {
                    tab.pending_url = None;
                    tab.controller_pending = false;
                    tab.in_flight_nav = false;
                }
                // 最后一个 WebView 的控制器关闭后，WebView2 会自行收掉浏览器进程；此时
                // 在同一环境上重试会落到正在拆除的环境上。无其他存活页签即退役该环境，
                // 让重试新建环境（新代次）；同环境仍有其他网页时保留环境。
                let env_retired = state.com_tabs.keys().all(|&id| id == tab_id);
                let (env_retired, spare) = if env_retired {
                    state.env = None;
                    state.env_creating = false;
                    state.spare_creating = false;
                    state.profile_audited_env_gen = 0;
                    state.retired_env_gens.push(env_gen);
                    (true, state.spare_controller.take())
                } else {
                    (false, None)
                };
                let reason = format!("WebView2 renderer/child process failed (kind={})", kind.0);
                state.report.fault_events.push(json!({
                    "event": "ProcessFailed",
                    "tab_id": tab_id,
                    "env_generation": env_gen,
                    "controller_generation": ctrl_gen,
                    "kind": kind.0,
                    "environment_retired": env_retired,
                }));
                push_probe_outcome!(state, WebViewOutcome::ProcessFailed {
                    tab_id,
                    env_generation: env_gen,
                    controller_generation: ctrl_gen,
                    kind: kind.0,
                    reason,
                });
                let hide = if state
                    .last_layout
                    .is_some_and(|l| l.active_tab_id == tab_id)
                {
                    state.webview_host_hwnd
                } else {
                    None
                };
                (false, hide, dropped_com, spare, state.permissions.forget_tab(tab_id))
            })
            .unwrap_or((true, None, None, None, Vec::new()));
            if !stale {
                permissions::deny_all(pending_permissions, "renderer_process_exit");
                if let Some(hwnd) = hide_hwnd {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                if let Some(sp) = spare {
                    let _ = sp.controller.Close();
                }
                if let Some(com) = dropped_com {
                    let _ = com.controller.Close();
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    if let Ok(wv8) = webview.cast::<ICoreWebView2_8>() {
        let _ = wv8.add_IsDocumentPlayingAudioChanged(
            &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _args| {
                let Some(wv) = sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok()) else {
                    return Ok(());
                };
                let mut playing = BOOL::default();
                let mut muted = BOOL::default();
                let _ = wv.IsDocumentPlayingAudio(&mut playing);
                let _ = wv.IsMuted(&mut muted);
                with_probe(|state| {
                    push_probe_outcome!(state, WebViewOutcome::AudioStateChanged {
                        tab_id,
                        playing_audio: playing.as_bool(),
                        muted: muted.as_bool(),
                    });
                });
                Ok(())
            })),
            &mut token,
        );
        let _ = wv8.add_IsMutedChanged(
            &IsMutedChangedEventHandler::create(Box::new(move |sender, _args| {
                let Some(wv) = sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok()) else {
                    return Ok(());
                };
                let mut playing = BOOL::default();
                let mut muted = BOOL::default();
                let _ = wv.IsDocumentPlayingAudio(&mut playing);
                let _ = wv.IsMuted(&mut muted);
                with_probe(|state| {
                    push_probe_outcome!(state, WebViewOutcome::AudioStateChanged {
                        tab_id,
                        playing_audio: playing.as_bool(),
                        muted: muted.as_bool(),
                    });
                });
                Ok(())
            })),
            &mut token,
        );
    }

    let initial_filters = with_probe(|state| {
        let patterns = state.shield_net_engine.active_block_url_filters();
        compute_web_resource_filters(
            &state.resource_block_policy,
            state.privacy_shield_enabled,
            &patterns,
        )
    })
    .unwrap_or_default();
    sync_webview_resource_filters(webview, &[], &initial_filters);
    let _ = webview.add_WebResourceRequested(
        &WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut ctx = Default::default();
            let _ = args.ResourceContext(&mut ctx);
            let rtype = if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
                "image"
            } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
                "media"
            } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
                "font"
            } else {
                "other"
            };
            let Ok(req) = args.Request() else {
                return Ok(());
            };
            let mut raw = PWSTR::null();
            if req.Uri(&mut raw).is_err() {
                return Ok(());
            }
            let uri = take_pwstr(raw);
            let blocked_env = with_probe(|state| {
                let reason = state.resource_block_policy.should_block(&uri, rtype).or_else(|| {
                    if state.privacy_shield_enabled
                        && state.shield_net_engine.evaluate(&uri, rtype).blocked
                    {
                        Some("Blocked by AutoScape Privacy Shield")
                    } else {
                        None
                    }
                })?;
                state.report.callbacks.push(json!({
                    "event": "WebResourceBlocked",
                    "tab_id": tab_id,
                    "url": uri,
                    "reason": reason,
                }));
                state.env.clone()
            })
            .flatten();
            if let Some(env) = blocked_env {
                let reason_phrase = HSTRING::from("Blocked");
                let headers = HSTRING::from("X-AutoScape-Blocked: 1");
                if let Ok(resp) = env.CreateWebResourceResponse(
                    None,
                    403,
                    PCWSTR::from_raw(reason_phrase.as_ptr()),
                    PCWSTR::from_raw(headers.as_ptr()),
                ) {
                    let _ = args.SetResponse(&resp);
                }
            }
            Ok(())
        })),
        &mut token,
    );

    permissions::install(tab_id, env_gen, ctrl_gen, webview)?;
    Ok(initial_filters)
}

enum MenuRowSpec {
    Item { label: &'static str, cmd: &'static str },
    Separator,
}

const MENU_ROWS: &[MenuRowSpec] = &[
    MenuRowSpec::Item { label: "新建页签", cmd: "new_tab" },
    MenuRowSpec::Item { label: "重新打开关闭的页签", cmd: "reopen_closed_tab" },
    MenuRowSpec::Item { label: "固定/取消固定页签", cmd: "toggle_pin_tab" },
    MenuRowSpec::Item { label: "静音/取消静音", cmd: "toggle_mute_tab" },
    MenuRowSpec::Item { label: "关闭页签", cmd: "close_active_tab" },
    MenuRowSpec::Separator,
    MenuRowSpec::Item { label: "后退", cmd: "back" },
    MenuRowSpec::Item { label: "前进", cmd: "forward" },
    MenuRowSpec::Item { label: "刷新", cmd: "refresh" },
    MenuRowSpec::Item { label: "停止", cmd: "stop" },
    MenuRowSpec::Separator,
    MenuRowSpec::Item { label: "页内查找", cmd: "find_open" },
    MenuRowSpec::Item { label: "阅读模式 (AutoDown)", cmd: "enter_reader_mode" },
    MenuRowSpec::Item { label: "导出 PDF / 文档", cmd: "export_pdf" },
    MenuRowSpec::Item { label: "放大", cmd: "zoom_in" },
    MenuRowSpec::Item { label: "缩小", cmd: "zoom_out" },
    MenuRowSpec::Item { label: "重置缩放", cmd: "zoom_reset" },
    MenuRowSpec::Separator,
    MenuRowSpec::Item { label: "启动页 (about:start)", cmd: "go_home" },
    MenuRowSpec::Item { label: "Gallery 本地应用", cmd: "open_gallery" },
    MenuRowSpec::Item { label: "快捷键速查", cmd: "open_settings_shortcuts" },
    MenuRowSpec::Separator,
    MenuRowSpec::Item { label: "浏览历史", cmd: "open_history" },
    MenuRowSpec::Item { label: "站点权限", cmd: "open_site_permissions" },
    MenuRowSpec::Item { label: "浏览数据与隐私", cmd: "open_browsing_data" },
    MenuRowSpec::Item { label: "网络代理", cmd: "open_proxy" },
    MenuRowSpec::Item { label: "扩展与工具", cmd: "open_extensions" },
    MenuRowSpec::Item { label: "开发者工具", cmd: "open_devtools" },
    MenuRowSpec::Separator,
    MenuRowSpec::Item { label: "收藏栏", cmd: "toggle_bar" },
    MenuRowSpec::Item { label: "添加收藏", cmd: "fav_add" },
    MenuRowSpec::Item { label: "收藏面板", cmd: "toggle_panel" },
    MenuRowSpec::Item { label: "导出书签 HTML", cmd: "export_bookmarks_html" },
];

const MENU_WIDTH_DIP: f64 = 192.0;
const MENU_PAD_DIP: f64 = 4.0;
const MENU_ITEM_H_DIP: f64 = 25.0;
const MENU_SEP_H_DIP: f64 = 7.0;

fn menu_total_height_dip() -> f64 {
    let body: f64 = MENU_ROWS
        .iter()
        .map(|row| match row {
            MenuRowSpec::Item { .. } => MENU_ITEM_H_DIP,
            MenuRowSpec::Separator => MENU_SEP_H_DIP,
        })
        .sum();
    MENU_PAD_DIP * 2.0 + body
}

fn menu_row_bounds_px(row_idx: usize, scale: f64, width_px: i32) -> (i32, i32, i32, i32) {
    let mut top_dip = MENU_PAD_DIP;
    for (idx, row) in MENU_ROWS.iter().enumerate() {
        let h_dip = match row {
            MenuRowSpec::Item { .. } => MENU_ITEM_H_DIP,
            MenuRowSpec::Separator => MENU_SEP_H_DIP,
        };
        if idx == row_idx {
            let pad_x = (MENU_PAD_DIP * scale).round() as i32;
            let top = (top_dip * scale).round() as i32;
            let bottom = ((top_dip + h_dip) * scale).round() as i32;
            return (pad_x, top, (width_px - pad_x).max(pad_x + 1), bottom);
        }
        top_dip += h_dip;
    }
    (0, 0, 0, 0)
}

fn menu_row_at_y(y_px: i32, scale: f64) -> Option<usize> {
    let mut top_dip = MENU_PAD_DIP;
    for (idx, row) in MENU_ROWS.iter().enumerate() {
        let h_dip = match row {
            MenuRowSpec::Item { .. } => MENU_ITEM_H_DIP,
            MenuRowSpec::Separator => MENU_SEP_H_DIP,
        };
        let top = (top_dip * scale).round() as i32;
        let bottom = ((top_dip + h_dip) * scale).round() as i32;
        if y_px >= top && y_px < bottom {
            return matches!(row, MenuRowSpec::Item { .. }).then_some(idx);
        }
        top_dip += h_dip;
    }
    None
}

unsafe extern "system" fn menu_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            let changed = with_probe(|state| {
                if let Some(popup) = state.menu_popup.as_mut() {
                    if popup.hwnd == hwnd {
                        let next = menu_row_at_y(y, popup.scale);
                        if popup.hovered_row != next {
                            popup.hovered_row = next;
                            return true;
                        }
                    }
                }
                false
            })
            .unwrap_or(false);
            if changed {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = with_probe(|state| {
                if let Some(popup) = state.menu_popup.as_mut() {
                    if popup.hwnd == hwnd && popup.hovered_row.is_some() {
                        popup.hovered_row = None;
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false);
            if changed {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let clicked_cmd = with_probe(|state| {
                let scale = state.menu_popup.map_or(1.0, |p| p.scale);
                let row = menu_row_at_y(y, scale)?;
                if let MenuRowSpec::Item { cmd, .. } = MENU_ROWS[row] {
                    state.menu_clicked_dismissed = true;
                    state.report.last_menu_command = Some(cmd.to_string());
                    if let Some(obs) = state.report.menu_overlay_observation.as_mut() {
                        obs["last_clicked_command"] = json!(cmd);
                    }
                    push_probe_outcome!(
                        state,
                        WebViewOutcome::MenuCommand(cmd.to_string())
                    );
                    Some(cmd.to_string())
                } else {
                    None
                }
            })
            .flatten();
            if clicked_cmd.is_some() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;

            let mem_dc = if w > 0 && h > 0 {
                let dc = CreateCompatibleDC(Some(hdc));
                if !dc.is_invalid() { Some(dc) } else { None }
            } else {
                None
            };
            let mem_bmp = mem_dc.and_then(|_| {
                let bmp = CreateCompatibleBitmap(hdc, w, h);
                if !bmp.is_invalid() { Some(bmp) } else { None }
            });
            let (target_dc, old_bmp) = match (mem_dc, mem_bmp) {
                (Some(dc), Some(bmp)) => (dc, Some(SelectObject(dc, HGDIOBJ(bmp.0)))),
                (Some(dc), None) => {
                    let _ = DeleteDC(dc);
                    (hdc, None)
                }
                _ => (hdc, None),
            };
            let double_buffered = old_bmp.is_some();

            let dark = auto_ui_runtime::ui::style::theme::dark_mode();
            let (bg_rgb, fg_rgb, hover_rgb, sep_rgb, border_rgb) = if dark {
                (0x00251f1c_u32, 0x00f4f1ee_u32, 0x003a312d_u32, 0x00423834_u32, 0x004a403b_u32)
            } else {
                (0x00ffffff_u32, 0x00241e1b_u32, 0x00f5efe9_u32, 0x00e8e1da_u32, 0x00d9d0c7_u32)
            };
            let bg_brush = CreateSolidBrush(COLORREF(bg_rgb));
            let hover_brush = CreateSolidBrush(COLORREF(hover_rgb));
            let sep_brush = CreateSolidBrush(COLORREF(sep_rgb));
            let border_brush = CreateSolidBrush(COLORREF(border_rgb));
            FillRect(target_dc, &rc, bg_brush);
            FrameRect(target_dc, &rc, border_brush);

            let (scale, hovered) = with_probe(|state| {
                state
                    .menu_popup
                    .map_or((1.0, None), |p| (p.scale, p.hovered_row))
            })
            .unwrap_or((1.0, None));

            let font_h = -((13.0 * scale).round() as i32).max(11);
            let face = HSTRING::from("Microsoft YaHei UI");
            let font: HFONT = CreateFontW(
                font_h,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(1), // DEFAULT_CHARSET
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5), // CLEARTYPE_QUALITY
                0,
                PCWSTR::from_raw(face.as_ptr()),
            );
            let old_font = SelectObject(target_dc, HGDIOBJ(font.0));
            let _ = SetBkMode(target_dc, TRANSPARENT);
            let _ = SetTextColor(target_dc, COLORREF(fg_rgb));

            let text_pad = (12.0 * scale).round() as i32;
            for (idx, row) in MENU_ROWS.iter().enumerate() {
                let (left, top, right, bottom) = menu_row_bounds_px(idx, scale, rc.right);
                match row {
                    MenuRowSpec::Item { label, .. } => {
                        let item_rc = RECT {
                            left,
                            top,
                            right,
                            bottom,
                        };
                        if hovered == Some(idx) {
                            FillRect(target_dc, &item_rc, hover_brush);
                        }
                        let mut text_rc = RECT {
                            left: left + text_pad,
                            top,
                            right: right - (4.0 * scale).round() as i32,
                            bottom,
                        };
                        let mut wide: Vec<u16> = label.encode_utf16().collect();
                        let _ = DrawTextW(
                            target_dc,
                            &mut wide,
                            &mut text_rc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                    MenuRowSpec::Separator => {
                        let mid = (top + bottom) / 2;
                        let sep_rc = RECT {
                            left: left + (4.0 * scale).round() as i32,
                            top: mid,
                            right: right - (4.0 * scale).round() as i32,
                            bottom: mid + 1,
                        };
                        FillRect(target_dc, &sep_rc, sep_brush);
                    }
                }
            }

            let _ = SelectObject(target_dc, old_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteObject(HGDIOBJ(bg_brush.0));
            let _ = DeleteObject(HGDIOBJ(hover_brush.0));
            let _ = DeleteObject(HGDIOBJ(sep_brush.0));
            let _ = DeleteObject(HGDIOBJ(border_brush.0));

            if double_buffered {
                let _ = BitBlt(hdc, 0, 0, w, h, Some(target_dc), 0, 0, SRCCOPY);
                if let Some(prev_bmp) = old_bmp {
                    let _ = SelectObject(target_dc, prev_bmp);
                }
                if let Some(bmp) = mem_bmp {
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
                let _ = DeleteDC(target_dc);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn ensure_menu_popup_hwnd(owner: HWND) -> Option<HWND> {
    static CLASS_INIT: std::sync::Once = std::sync::Once::new();
    create_owned_popup(owner, &CLASS_INIT, "AutoScapePopupMenuClass", "AutoScapeMenu", menu_popup_wnd_proc)
}

fn create_owned_popup(
    owner: HWND,
    registration: &std::sync::Once,
    class: &str,
    title: &str,
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> Option<HWND> {
    let class_name = HSTRING::from(class);
    registration.call_once(|| {
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(wnd_proc),
            hInstance: HINSTANCE::default(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });
    let title = HSTRING::from(title);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_POPUP | WS_BORDER,
            0,
            0,
            100,
            100,
            Some(owner),
            None,
            None,
            None,
        )
    };
    hwnd.ok()
}

#[cfg(windows)]
pub fn menu_popup_item_screen_rect(popup_hwnd: HWND, cmd: &str) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        if !IsWindow(Some(popup_hwnd)).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        GetWindowRect(popup_hwnd, &mut rc).ok()?;
        let scale = GetDpiForWindow(popup_hwnd) as f64 / 96.0;
        let width_px = (MENU_WIDTH_DIP * scale).round() as i32;
        for (idx, row) in MENU_ROWS.iter().enumerate() {
            if let MenuRowSpec::Item { cmd: item_cmd, .. } = row {
                if *item_cmd == cmd {
                    let (l, t, r, b) = menu_row_bounds_px(idx, scale, width_px);
                    return Some((rc.left + l, rc.top + t, rc.left + r, rc.top + b));
                }
            }
        }
    }
    None
}

fn sync_menu_popup(
    hwnd: HWND,
    layout: &WebViewLayout,
    scale: f64,
    client_w: i32,
    wv_rect: &RECT,
    host_raised: bool,
) {
    let show = layout.active_is_webview && layout.open_menu;
    if !show {
        let popup_hwnd = with_probe(|state| {
            state.menu_clicked_dismissed = false;
            if let Some(p) = state.menu_popup.as_mut() {
                p.visible = false;
                p.hovered_row = None;
                Some(p.hwnd)
            } else {
                None
            }
        })
        .flatten();
        if let Some(p_hwnd) = popup_hwnd {
            if unsafe { IsWindow(Some(p_hwnd)).as_bool() && IsWindowVisible(p_hwnd).as_bool() } {
                let _ = unsafe { ShowWindow(p_hwnd, SW_HIDE) };
            }
        }
        return;
    }
    if with_probe(|state| state.menu_clicked_dismissed).unwrap_or(false) {
        return;
    }

    let win_w_dip = (client_w as f64) / scale;
    let menu_left_dip = (win_w_dip - 12.0 - MENU_WIDTH_DIP).max(0.0);
    let menu_top_dip = 89.0;
    let menu_w_px = (MENU_WIDTH_DIP * scale).round() as i32;
    let menu_h_px = (menu_total_height_dip() * scale).round() as i32;
    let client_x = (menu_left_dip * scale).round() as i32;
    let client_y = (menu_top_dip * scale).round() as i32;
    let mut pt = POINT {
        x: client_x,
        y: client_y,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }

    let (existing, prev_state) = with_probe(|state| {
        let existing = state
            .menu_popup
            .filter(|p| unsafe { IsWindow(Some(p.hwnd)).as_bool() })
            .map(|p| p.hwnd);
        let prev = state
            .menu_popup
            .filter(|p| existing == Some(p.hwnd))
            .map(|p| (p.visible, p.last_screen_rect, p.last_dark));
        (existing, prev)
    })
    .unwrap_or((None, None));

    let popup_hwnd = match existing.or_else(|| ensure_menu_popup_hwnd(hwnd)) {
        Some(h) => h,
        None => return,
    };

    let next_rect = (pt.x, pt.y, menu_w_px, menu_h_px);
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    let (needs_pos, needs_repaint) =
        menu_popup_needs_update(prev_state, next_rect, dark, host_raised);

    // Update MenuPopupState BEFORE SetWindowPos/ShowWindow so the synchronous first
    // WM_PAINT on HiDPI displays already reads the real DPI scale instead of 1.0.
    with_probe(|state| {
        let prev_hover = state.menu_popup.and_then(|p| p.hovered_row);
        state.menu_popup = Some(MenuPopupState {
            hwnd: popup_hwnd,
            scale,
            hovered_row: prev_hover,
            visible: true,
            last_screen_rect: next_rect,
            last_dark: dark,
        });
    });

    unsafe {
        if needs_pos {
            let _ = SetWindowPos(
                popup_hwnd,
                Some(HWND_TOP),
                pt.x,
                pt.y,
                menu_w_px,
                menu_h_px,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(popup_hwnd, SW_SHOWNOACTIVATE);
        }
        if needs_repaint {
            let _ = InvalidateRect(Some(popup_hwnd), None, false);
        }
        if needs_pos || needs_repaint {
            let _ = UpdateWindow(popup_hwnd);
        }
    }

    let screen_rect = [pt.x, pt.y, pt.x + menu_w_px, pt.y + menu_h_px];
    let mut item_rects = serde_json::Map::new();
    for (idx, row) in MENU_ROWS.iter().enumerate() {
        if let MenuRowSpec::Item { label, cmd } = row {
            let (l, t, r, b) = menu_row_bounds_px(idx, scale, menu_w_px);
            item_rects.insert(
                (*cmd).to_string(),
                json!({
                    "label": label,
                    "screen_rect_px": [pt.x + l, pt.y + t, pt.x + r, pt.y + b],
                }),
            );
        }
    }

    let wv_top_dip = (wv_rect.top as f64) / scale;
    let wv_right_dip = (wv_rect.right as f64) / scale;
    let wv_bottom_dip = (wv_rect.bottom as f64) / scale;
    let menu_bottom_dip = menu_top_dip + menu_total_height_dip();
    let menu_right_dip = menu_left_dip + MENU_WIDTH_DIP;
    let overlaps = menu_bottom_dip > wv_top_dip
        && menu_top_dip < wv_bottom_dip
        && menu_right_dip > 0.0
        && menu_left_dip < wv_right_dip;

    with_probe(|state| {
        state.report.menu_overlay_observation = Some(json!({
            "mechanism": "win32_owned_popup_hwnd",
            "popup_hwnd_visible": unsafe { IsWindowVisible(popup_hwnd).as_bool() },
            "popup_rect_screen_px": screen_rect,
            "popup_item_rects_screen_px": item_rects,
            "menu_rect_dip": {
                "left": menu_left_dip,
                "top": menu_top_dip,
                "right": menu_right_dip,
                "bottom": menu_bottom_dip,
            },
            "webview_rect_dip": {
                "left": 0.0,
                "top": wv_top_dip,
                "right": wv_right_dip,
                "bottom": wv_bottom_dip,
            },
            "overlaps": overlaps,
            "webview_bounds_preserved": true,
            "airspace_restriction": "child_hwnd_occludes_parent_swapchain_mitigated_by_owned_popup_hwnd",
            "last_clicked_command": state.report.last_menu_command,
        }));
    });
}

fn apply_layout_outside_borrow(layout: WebViewLayout) {
    let is_desktop = with_probe(|state| state.options.desktop_mode).unwrap_or(false);
    if is_desktop {
        let snap = with_probe(|state| {
            state.last_layout = Some(layout);
            let scale = state.desktop_scale.max(1.0);
            let client_w = (state.desktop_viewport.0 * scale).round().max(64.0) as i32;
            let client_h = (state.desktop_viewport.1 * scale).round().max(64.0) as i32;
            let rect_arr = compute_bounds_from_client(client_w, client_h, scale as f64, &layout);
            let divider_px = (40.0 * scale as f64).round() as i32;
            let (popup_rect_opt, pane_local_rects) =
                compute_webview_pane_rects(rect_arr, &layout, divider_px);
            let eff_rect = popup_rect_opt.unwrap_or(rect_arr);
            let eff_w = (eff_rect[2] - eff_rect[0]).max(64);
            let eff_h = (eff_rect[3] - eff_rect[1]).max(64);
            let wv_host = state
                .webview_host_hwnd
                .filter(|&h| unsafe { IsWindow(Some(h)).as_bool() });
            let dark_now = auto_ui_runtime::ui::style::theme::dark_mode();
            let theme_changed =
                if state.last_dark_mode != Some(dark_now) && !state.com_tabs.is_empty() {
                    state.last_dark_mode = Some(dark_now);
                    Some(dark_now)
                } else {
                    None
                };

            let mut updates = Vec::new();
            let mut screencast_ops = Vec::new();
            let mut kick_targets = Vec::new();
            for (&tab_id, com) in &state.com_tabs {
                let ctrl_gen = state
                    .tabs
                    .get(&tab_id)
                    .map(|t| t.controller_generation)
                    .unwrap_or(0);
                let pane_opt = pane_local_rects.iter().find(|(id, _)| *id == tab_id);
                let tab_visible = pane_opt.is_some() && state.desktop_visible;
                let target_rect = match pane_opt {
                    Some((_, r)) => RECT {
                        left: r[0],
                        top: r[1],
                        right: r[2],
                        bottom: r[3],
                    },
                    None => RECT {
                        left: 0,
                        top: 0,
                        right: eff_w,
                        bottom: eff_h,
                    },
                };
                let rect_arr = [
                    target_rect.left,
                    target_rect.top,
                    target_rect.right,
                    target_rect.bottom,
                ];
                let bounds_dirty = state.apply_cache.should_apply_bounds(tab_id, ctrl_gen, rect_arr);
                let vis_dirty =
                    state.apply_cache.should_apply_visible(tab_id, ctrl_gen, tab_visible);
                if bounds_dirty || vis_dirty || theme_changed.is_some() {
                    updates.push((
                        com.controller.clone(),
                        target_rect,
                        tab_visible,
                        bounds_dirty,
                        vis_dirty,
                        theme_changed,
                    ));
                }
                let active_cast = state.desktop_screencast_active.contains(&tab_id);
                if tab_visible && com.permissions_ready && !active_cast {
                    screencast_ops.push((tab_id, com.webview.clone(), true));
                } else if !tab_visible && active_cast {
                    screencast_ops.push((tab_id, com.webview.clone(), false));
                }
                if tab_visible && com.permissions_ready {
                    let stale = state
                        .desktop_last_frame_at
                        .get(&tab_id)
                        .is_none_or(|t| t.elapsed() > Duration::from_millis(250));
                    if stale {
                        kick_targets.push((tab_id, com.webview.clone()));
                    }
                }
            }
            (wv_host, eff_w, eff_h, updates, screencast_ops, kick_targets)
        });
        let Some((wv_host, eff_w, eff_h, updates, screencast_ops, kick_targets)) = snap else {
            return;
        };
        if let Some(host_hwnd) = wv_host {
            unsafe {
                let _ = SetWindowPos(
                    host_hwnd,
                    None,
                    0,
                    0,
                    eff_w,
                    eff_h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOOWNERZORDER,
                );
            }
        }
        for (controller, target_rect, visible, bounds_dirty, vis_dirty, theme_dark) in updates {
            unsafe {
                if let Some(dark) = theme_dark {
                    apply_controller_background(&controller, dark);
                }
                if bounds_dirty {
                    let _ = controller.SetBounds(target_rect);
                }
                if vis_dirty {
                    let _ = controller.SetIsVisible(visible);
                }
            }
        }
        for (tab_id, wv, start) in screencast_ops {
            if start {
                let params = json!({
                    "format": "jpeg",
                    "quality": 82,
                    "everyNthFrame": 1,
                    "maxWidth": eff_w,
                    "maxHeight": eff_h,
                })
                .to_string();
                send_cdp_fire_and_forget(&wv, "Page.startScreencast", &params);
                with_probe(|state| {
                    state.desktop_screencast_active.insert(tab_id);
                });
            } else {
                send_cdp_fire_and_forget(&wv, "Page.stopScreencast", "{}");
                with_probe(|state| {
                    state.desktop_screencast_active.remove(&tab_id);
                });
            }
        }
        for (tab_id, wv) in kick_targets {
            request_desktop_screenshot_kick(tab_id, &wv);
        }
        return;
    }

    let snapshot = with_probe(|state| {
        state.last_layout = Some(layout);
        let hwnd = resolve_host_hwnd(state)?;
        let (rect, scale, client_w, client_h) = compute_bounds(hwnd, &layout);
        let divider_px = (40.0 * scale).round() as i32;
        let (popup_rect_opt, pane_local_rects) = compute_webview_pane_rects(
            [rect.left, rect.top, rect.right, rect.bottom],
            &layout,
            divider_px,
        );
        let eff_rect = match popup_rect_opt {
            Some(r) => RECT {
                left: r[0],
                top: r[1],
                right: r[2],
                bottom: r[3],
            },
            None => rect,
        };

        let bounds_tuple = (eff_rect.left, eff_rect.top, eff_rect.right, eff_rect.bottom);
        let bounds_changed = state.last_bounds != Some(bounds_tuple);

        let mut pt = POINT {
            x: eff_rect.left,
            y: eff_rect.top,
        };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        let w = (eff_rect.right - eff_rect.left).max(1);
        let h = (eff_rect.bottom - eff_rect.top).max(1);
        let screen_rect = [pt.x, pt.y, pt.x + w, pt.y + h];
        let host_visible = popup_rect_opt.is_some()
            && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };

        let wv_host = state
            .webview_host_hwnd
            .filter(|&h| unsafe { IsWindow(Some(h)).as_bool() });
        let host_needs_update = state.last_host_screen_rect != Some(screen_rect)
            || state.last_host_visible != host_visible;
        if (bounds_changed || state.last_host_visible != host_visible) && !state.com_tabs.is_empty()
        {
            state.last_bounds = Some(bounds_tuple);
            state.report.bounds_history.push(json!({
                "client_px": [client_w, client_h],
                "dpi_scale": scale,
                "webview_rect_px": [eff_rect.left, eff_rect.top, eff_rect.right, eff_rect.bottom],
                "active_tab_id": layout.active_tab_id,
                "active_is_webview": layout.active_is_webview,
                "split_active": layout.split_active,
            }));
        }
        if host_needs_update {
            state.last_host_screen_rect = Some(screen_rect);
            state.last_host_visible = host_visible;
        }
        let dark_now = auto_ui_runtime::ui::style::theme::dark_mode();
        let theme_changed = if state.last_dark_mode != Some(dark_now) && !state.com_tabs.is_empty() {
            state.last_dark_mode = Some(dark_now);
            Some(dark_now)
        } else {
            None
        };

        let controllers: Vec<(usize, ICoreWebView2Controller, u64)> = state
            .com_tabs
            .iter()
            .map(|(&tab_id, com)| {
                let ctrl_gen = state.tabs.get(&tab_id).map(|t| t.controller_generation).unwrap_or(0);
                (tab_id, com.controller.clone(), ctrl_gen)
            })
            .collect();
        let mut updates: Vec<(ICoreWebView2Controller, RECT, bool, bool, bool, Option<bool>)> =
            Vec::new();
        for (tab_id, controller, ctrl_gen) in controllers {
            let pane_opt = pane_local_rects.iter().find(|(id, _)| *id == tab_id);
            let visible = pane_opt.is_some();
            let target_rect = match pane_opt {
                Some((_, r)) => RECT {
                    left: r[0],
                    top: r[1],
                    right: r[2],
                    bottom: r[3],
                },
                None => RECT {
                    left: 0,
                    top: 0,
                    right: (eff_rect.right - eff_rect.left).max(1),
                    bottom: (eff_rect.bottom - eff_rect.top).max(1),
                },
            };
            let rect_arr = [target_rect.left, target_rect.top, target_rect.right, target_rect.bottom];
            let bounds_dirty = state.apply_cache.should_apply_bounds(tab_id, ctrl_gen, rect_arr);
            let visible_dirty = state.apply_cache.should_apply_visible(tab_id, ctrl_gen, visible);
            if bounds_dirty || visible_dirty || theme_changed.is_some() {
                updates.push((controller, target_rect, visible, bounds_dirty, visible_dirty, theme_changed));
            }
        }
        Some((
            hwnd,
            eff_rect,
            scale,
            client_w,
            client_h,
            wv_host,
            screen_rect,
            host_visible,
            host_needs_update,
            updates,
        ))
    })
    .flatten();

    let Some((
        hwnd,
        rect,
        scale,
        client_w,
        client_h,
        wv_host,
        screen_rect,
        host_visible,
        host_needs_update,
        updates,
    )) = snapshot
    else {
        return;
    };

    if let Some(host_popup) = wv_host {
        if host_visible {
            if host_needs_update {
                unsafe {
                    let _ = SetWindowPos(
                        host_popup,
                        Some(HWND_TOP),
                        screen_rect[0],
                        screen_rect[1],
                        (screen_rect[2] - screen_rect[0]).max(1),
                        (screen_rect[3] - screen_rect[1]).max(1),
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = ShowWindow(host_popup, SW_SHOWNOACTIVATE);
                }
            }
        } else if host_needs_update {
            let _ = unsafe { ShowWindow(host_popup, SW_HIDE) };
        }
    }

    // 在释放 PROBE 借用后再调用 SetBounds / SetIsVisible，避免 Win32 焦点或大小回调重入。
    for (controller, target_rect, visible, bounds_dirty, vis_dirty, theme_dark) in updates {
        unsafe {
            if let Some(dark) = theme_dark {
                apply_controller_background(&controller, dark);
            }
            if bounds_dirty {
                let _ = controller.SetBounds(target_rect);
            }
            if vis_dirty {
                let _ = controller.SetIsVisible(visible);
            }
        }
    }
    let host_raised = wv_host.is_some() && host_visible && host_needs_update;
    sync_menu_popup(hwnd, &layout, scale, client_w, &rect, host_raised);
    permissions::sync_popup(hwnd, &layout, scale, client_w, &rect);
    downloads_popup::sync_popup(hwnd, &layout, scale, client_w, client_h, &rect);
}

fn drive_pending_evals() {
    let jobs = with_probe(|state| {
        let mut ready = Vec::new();
        let mut deferred = VecDeque::new();
        while let Some((tab_id, key, script)) = state.pending_evals.pop_front() {
            if state.tabs.get(&tab_id).is_none_or(|t| t.closed) {
                continue;
            }
            if let Some(com) = state.com_tabs.get(&tab_id).filter(|com| com.permissions_ready) {
                ready.push((com.webview.clone(), key, script));
            } else {
                deferred.push_back((tab_id, key, script));
            }
        }
        state.pending_evals = deferred;
        ready
    })
    .unwrap_or_default();

    for (wv, key, script) in jobs {
        let hscript = HSTRING::from(script.as_str());
        let key_clone = key.clone();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |err, result_json| {
            let res_val = match err {
                Ok(()) => serde_json::from_str::<serde_json::Value>(&result_json)
                    .unwrap_or(serde_json::Value::String(result_json)),
                Err(e) => json!({ "error": format!("{e}") }),
            };
            with_probe(|st| {
                st.report.script_results.insert(key_clone.clone(), res_val);
            });
            auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
            Ok(())
        }));
        if let Err(err) = unsafe { wv.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &handler) }
        {
            with_probe(|state| {
                state
                    .report
                    .script_results
                    .insert(key, json!({ "error": format!("{err}") }));
            });
        }
    }
}

enum DeferredComAction {
    Navigate {
        tab_id: usize,
        generation: u64,
        url: String,
        webview: ICoreWebView2,
    },
    GoBack(usize, ICoreWebView2),
    GoForward(usize, ICoreWebView2),
    Reload(usize, ICoreWebView2),
    Stop(ICoreWebView2),
    CloseTab(TabComHandle),
    CloseSpare(SpareControllerHandle),
    ClosePopups(Vec<PopupWindowHandle>),
    SyncResourceFilters {
        webview: ICoreWebView2,
        old: Vec<(String, i32)>,
        new: Vec<(String, i32)>,
    },
    OpenDevTools {
        tab_id: usize,
        webview: ICoreWebView2,
    },
    SetZoomFactor {
        tab_id: usize,
        factor: f64,
        controller: ICoreWebView2Controller,
    },
    FindInPage {
        tab_id: usize,
        query: String,
        forward: bool,
        clear: bool,
        webview: ICoreWebView2,
    },
    PrintToPdf {
        tab_id: usize,
        output_path: String,
        webview: ICoreWebView2,
    },
    SetMuted {
        tab_id: usize,
        muted: bool,
        webview: ICoreWebView2,
    },
    ExtractReader {
        tab_id: usize,
        webview: ICoreWebView2,
    },
    ExtractClip {
        tab_id: usize,
        mode: crate::web_clipper::ClipMode,
        webview: ICoreWebView2,
    },
    ReplayHighlights {
        items_json: String,
        webview: ICoreWebView2,
    },
    ExecuteUserscript {
        js: String,
        webview: ICoreWebView2,
    },
    CdpSend {
        request_id: u64,
        tab_id: usize,
        method: String,
        params_json: String,
        webview: ICoreWebView2,
    },
    FocusWebView {
        tab_id: usize,
        controller: ICoreWebView2Controller,
    },
    FocusAddressBar(HWND),
    ResizeWindow {
        hwnd: HWND,
        width: i32,
        height: i32,
    },
    WindowMinimize(HWND),
    WindowMaximizeToggle(HWND),
    WindowClose(HWND),
    CrashRenderer(Option<ICoreWebView2Environment>),
    CrashGpu(Option<ICoreWebView2Environment>),
    CrashBrowser(Option<ICoreWebView2Environment>),
    DesktopInput {
        tab_id: usize,
        event: DesktopWebInput,
        webview: ICoreWebView2,
    },
    DesktopKickScreenshot {
        tab_id: usize,
        webview: ICoreWebView2,
    },
    ExecuteVaultScript {
        webview: ICoreWebView2,
        script: String,
    },
}

/// UI 线程 tick 驱动：执行宿主发出的 WebView2 命令、同步视口几何与菜单叠加观测，并
/// 返回供 `AutoscapeHost` 消费的回调结果。
pub fn sync_on_ui_thread(
    options: &WebViewProbeOptions,
    commands: Vec<WebViewCommand>,
    layout: WebViewLayout,
) -> Vec<WebViewOutcome> {
    if !options.enabled {
        return Vec::new();
    }
    ensure_probe(options);
    if options.desktop_mode {
        pump_win32_messages_nonblocking();
    }

    let (inactive, expired) = with_probe(|state| {
        let inactive = state.permissions.set_active(layout.permission_tab);
        let expired = state.permissions.take_expired(Instant::now());
        (inactive, expired)
    }).unwrap_or_default();
    permissions::deny_all(inactive, "tab_inactive");
    permissions::deny_all(expired, "timeout");

    // Process invalidation ahead of a choice already queued by the shell. The
    // browser can synchronously deliver navigation events when a command runs.
    let mut permission_answers = Vec::new();
    let mut clear_requests = Vec::new();
    let mut invalidated_permissions = Vec::new();
    let deferred = with_probe(|state| {
        let mut actions = Vec::new();
        for cmd in commands {
            let invalidated = match &cmd {
                WebViewCommand::Navigate { tab_id, .. }
                | WebViewCommand::GoBack { tab_id, .. }
                | WebViewCommand::GoForward { tab_id, .. }
                | WebViewCommand::Reload { tab_id, .. }
                | WebViewCommand::CloseTab { tab_id } => Some(*tab_id),
                _ => None,
            };
            if let Some(tab_id) = invalidated {
                invalidated_permissions.extend(state.permissions.forget_tab(tab_id));
                // A pending browse-data operation belongs to the page it was made on.
                state.browsing_data.forget_all();
            }
            match cmd {
                WebViewCommand::Navigate {
                    tab_id,
                    generation,
                    url,
                } => {
                    let entry = state
                        .tabs
                        .entry(tab_id)
                        .or_insert_with(|| TabNavState::new(generation, url.clone()));
                    entry.generation = generation;
                    entry.pending_url = Some(url.clone());
                    entry.closed = false;
                    entry.top_nav_urls = vec![url.clone()];
                    entry.handoff_pending_gen = None;

                    if state.options.desktop_mode {
                        if state.report.runtime_version.is_none()
                            && state.report.runtime_error.is_none()
                        {
                            match check_runtime_available(state.options.runtime_dir.as_ref()) {
                                Ok(ver) => state.report.runtime_version = Some(ver),
                                Err(err) => state.report.runtime_error = Some(err),
                            }
                        }
                        state.report.desktop_mode = true;
                        state.report.composition_gap = Some(json!({
                            "mode": "desktop-offscreen-bm-shm",
                            "host_hwnd_available": false,
                            "visible_top_level_hwnd": false,
                            "external_surface_protocol": true,
                            "dcomp_target_available": false,
                            "dxgi_shared_texture_import": false,
                            "visibility_notification_protocol": true,
                            "dpi_scale_protocol": true,
                            "ime_request_forwarded_by_desktop_broker": true,
                            "fallback": "independent_window",
                        }));
                    }

                    if let Some(err) = &state.env_failed {
                        let msg = err.clone();
                        entry.pending_url = None;
                        state.report.failures.push(json!({
                            "tab_id": tab_id,
                            "generation": generation,
                            "url": url,
                            "web_error_status": 0,
                            "message": msg,
                        }));
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation,
                            url,
                            message: msg,
                            web_error_status: 0,
                        });
                        continue;
                    }

                    push_probe_outcome!(state, WebViewOutcome::Started {
                        tab_id,
                        generation,
                        url: url.clone(),
                    });

                    match state.com_tabs.get(&tab_id) {
                        Some(com) if com.permissions_ready => {
                            actions.push(DeferredComAction::Navigate {
                                tab_id,
                                generation,
                                url,
                                webview: com.webview.clone(),
                            });
                        }
                        Some(_) => {} // Profile audit will navigate the latest URL.
                        None => {} // The controller driver starts an environment if needed.
                    }
                }
                WebViewCommand::GoBack { tab_id, generation } => {
                    if let Some(t) = state.tabs.get_mut(&tab_id) {
                        t.generation = generation;
                        t.pending_url = Some(t.current_url.clone());
                        t.in_flight_nav = true;
                        t.handoff_pending_gen = None;
                    }
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::GoBack(tab_id, com.webview.clone()));
                    }
                }
                WebViewCommand::GoForward { tab_id, generation } => {
                    if let Some(t) = state.tabs.get_mut(&tab_id) {
                        t.generation = generation;
                        t.pending_url = Some(t.current_url.clone());
                        t.in_flight_nav = true;
                        t.handoff_pending_gen = None;
                    }
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::GoForward(tab_id, com.webview.clone()));
                    }
                }
                WebViewCommand::Reload { tab_id, generation } => {
                    if let Some(t) = state.tabs.get_mut(&tab_id) {
                        t.generation = generation;
                        t.pending_url = Some(t.current_url.clone());
                        t.in_flight_nav = true;
                        t.top_nav_urls = vec![t.current_url.clone()];
                        t.handoff_pending_gen = None;
                    }
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::Reload(tab_id, com.webview.clone()));
                    }
                }
                WebViewCommand::Stop { tab_id } => {
                    invalidated_permissions.extend(state.permissions.cancel_tab(tab_id));
                    if let Some(t) = state.tabs.get_mut(&tab_id) {
                        t.generation += 1;
                        t.pending_url = None;
                        t.in_flight_nav = false;
                        t.handoff_pending_gen = None;
                    }
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::Stop(com.webview.clone()));
                    }
                }
                WebViewCommand::CloseTab { tab_id } => {
                    state.pending_evals.retain(|(id, _, _)| *id != tab_id);
                    if let Some(t) = state.tabs.get_mut(&tab_id) {
                        t.closed = true;
                        t.pending_url = None;
                        t.in_flight_nav = false;
                        t.handoff_pending_gen = None;
                    }
                    if let Some(com) = state.com_tabs.remove(&tab_id) {
                        state.apply_cache.remove(tab_id);
                        state.desktop_screencast_active.remove(&tab_id);
                        state.desktop_last_frame_at.remove(&tab_id);
                        state.desktop_screenshot_inflight.remove(&tab_id);
                        auto_ui_runtime::ui::media_poster::clear(&desktop_surface_key(tab_id));
                        // The tab's undecided downloads end with its WebView.
                        crate::downloads::platform::forget_tab(tab_id);
                        if state.com_tabs.is_empty()
                            && !state.tabs.values().any(|tab| !tab.closed && tab.controller_pending)
                        {
                            state.last_controller_closed_at = Some(Instant::now());
                            state.spare_creating = false;
                            if let Some(spare) = state.spare_controller.take() {
                                actions.push(DeferredComAction::CloseSpare(spare));
                            }
                        }
                        actions.push(DeferredComAction::CloseTab(com));
                    }
                }
                WebViewCommand::AnswerSitePermission { id, answer } => {
                    permission_answers.push((id, answer));
                }
                WebViewCommand::ClearBrowsingData { request } => {
                    clear_requests.push(request);
                }
                WebViewCommand::CancelBrowsingData => {
                    state.browsing_data.forget_all();
                }
                WebViewCommand::CancelSitePermissions { tab_id } => {
                    invalidated_permissions.extend(state.permissions.cancel_tab(tab_id));
                }
                WebViewCommand::Eval {
                    tab_id,
                    key,
                    script,
                } => {
                    if state.options.probe_mode {
                        state.pending_evals.push_back((tab_id, key, script));
                    } else {
                        state.report.failures.push(json!({
                            "tab_id": tab_id,
                            "generation": state.tabs.get(&tab_id).map_or(0, |t| t.generation),
                            "url": "",
                            "web_error_status": 0,
                            "message": format!("webview probe eval refused outside --webview-probe (key={key})"),
                        }));
                    }
                }
                WebViewCommand::FocusWebView { tab_id } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::FocusWebView {
                            tab_id,
                            controller: com.controller.clone(),
                        });
                    }
                }
                WebViewCommand::FocusAddressBar => {
                    if let Some(hwnd) = resolve_host_hwnd(state) {
                        actions.push(DeferredComAction::FocusAddressBar(hwnd));
                    }
                }
                WebViewCommand::ResizeWindow { width, height } => {
                    if let Some(hwnd) = resolve_host_hwnd(state) {
                        actions.push(DeferredComAction::ResizeWindow {
                            hwnd,
                            width,
                            height,
                        });
                    }
                }
                WebViewCommand::WindowMinimize => {
                    if let Some(hwnd) = resolve_host_hwnd(state) {
                        actions.push(DeferredComAction::WindowMinimize(hwnd));
                    }
                }
                WebViewCommand::WindowMaximizeToggle => {
                    if let Some(hwnd) = resolve_host_hwnd(state) {
                        actions.push(DeferredComAction::WindowMaximizeToggle(hwnd));
                    }
                }
                WebViewCommand::WindowClose => {
                    invalidated_permissions.extend(state.permissions.forget_all());
                    if let Some(hwnd) = resolve_host_hwnd(state) {
                        actions.push(DeferredComAction::WindowClose(hwnd));
                    }
                }
                WebViewCommand::CrashRenderer { tab_id: _ } => {
                    if state.options.probe_mode {
                        state.pending_crash_renderer = true;
                        state.spare_creating = false;
                        if let Some(spare) = state.spare_controller.take() {
                            actions.push(DeferredComAction::CloseSpare(spare));
                        }
                    }
                }
                WebViewCommand::CrashGpu => {
                    if state.options.probe_mode {
                        actions.push(DeferredComAction::CrashGpu(state.env.clone()));
                    }
                }
                WebViewCommand::CrashBrowser => {
                    if state.options.probe_mode {
                        actions.push(DeferredComAction::CrashBrowser(state.env.clone()));
                    }
                }
                WebViewCommand::ApplyProxyArgs { proxy_args } => {
                    state.options.proxy_args = proxy_args;
                    state.env_failed = None;
                    state.env_retry_attempts = 0;
                    if state.env.is_some() || state.env_creating {
                        let old_gen = state.env_generation;
                        if !state.retired_env_gens.contains(&old_gen) {
                            state.retired_env_gens.push(old_gen);
                        }
                        let coms = std::mem::take(&mut state.com_tabs);
                        state.apply_cache.clear();
                        for (_, com) in coms {
                            if let Some(net) = &com.net_receivers {
                                net.detach();
                            }
                            if let Some(vb) = &com.vault_bridge {
                                vb.detach();
                            }
                            let _ = unsafe { com.controller.Close() };
                        }
                        if let Some(spare) = state.spare_controller.take() {
                            actions.push(DeferredComAction::CloseSpare(spare));
                        }
                        let popups: Vec<PopupWindowHandle> =
                            std::mem::take(&mut state.popup_windows).into_values().collect();
                        if !popups.is_empty() {
                            actions.push(DeferredComAction::ClosePopups(popups));
                        }
                        state.spare_creating = false;
                        state.profile_audited_env_gen = 0;
                        for tab in state.tabs.values_mut() {
                            tab.controller_pending = false;
                            tab.in_flight_nav = false;
                            if !tab.closed
                                && tab.pending_url.is_none()
                                && !tab.current_url.is_empty()
                            {
                                tab.pending_url = Some(tab.current_url.clone());
                            }
                        }
                        state.env = None;
                        state.env_creating = false;
                        state.env_waiting_exit_gen = Some(old_gen);
                        state.env_retry_after = Some(Instant::now() + Duration::from_millis(350));
                    }
                }
                WebViewCommand::OpenDevTools { tab_id } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::OpenDevTools {
                            tab_id,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::SetZoomFactor { tab_id, factor } => {
                    let ctrl_gen = state.tabs.get(&tab_id).map(|t| t.controller_generation).unwrap_or(0);
                    let should_apply = state.com_tabs.contains_key(&tab_id)
                        && state.apply_cache.should_apply_zoom(tab_id, ctrl_gen, factor.to_bits());
                    if should_apply {
                        if let Some(com) = state.com_tabs.get(&tab_id) {
                            actions.push(DeferredComAction::SetZoomFactor {
                                tab_id,
                                factor,
                                controller: com.controller.clone(),
                            });
                        }
                    }
                }
                WebViewCommand::FindInPage {
                    tab_id,
                    query,
                    forward,
                    clear,
                } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::FindInPage {
                            tab_id,
                            query,
                            forward,
                            clear,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::PrintToPdf {
                    tab_id,
                    output_path,
                } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::PrintToPdf {
                            tab_id,
                            output_path,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::SetMuted { tab_id, muted } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::SetMuted {
                            tab_id,
                            muted,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::ExtractReader { tab_id } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::ExtractReader {
                            tab_id,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::ExtractClip { tab_id, mode } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::ExtractClip {
                            tab_id,
                            mode,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::ReplayHighlights { tab_id, items_json } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::ReplayHighlights {
                            items_json,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::ExecuteUserscript {
                    tab_id,
                    script_id: _,
                    js,
                } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::ExecuteUserscript {
                            js,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::CdpSend {
                    request_id,
                    tab_id,
                    method,
                    params_json,
                } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::CdpSend {
                            request_id,
                            tab_id,
                            method,
                            params_json,
                            webview: com.webview.clone(),
                        });
                    } else {
                        push_probe_outcome!(state, WebViewOutcome::CdpResponse {
                            request_id,
                            tab_id,
                            ok: false,
                            result_json: "{}".to_string(),
                            error: format!("WebView2 controller unavailable for tab {tab_id}"),
                        });
                    }
                }
                WebViewCommand::SetResourceBlockPolicy { policy } => {
                    state.resource_block_policy = policy;
                    let patterns = state.shield_net_engine.active_block_url_filters();
                    let new_filters = compute_web_resource_filters(
                        &state.resource_block_policy,
                        state.privacy_shield_enabled,
                        &patterns,
                    );
                    for com in state.com_tabs.values_mut() {
                        if com.applied_filters != new_filters {
                            let old = std::mem::replace(&mut com.applied_filters, new_filters.clone());
                            actions.push(DeferredComAction::SyncResourceFilters {
                                webview: com.webview.clone(),
                                old,
                                new: new_filters.clone(),
                            });
                        }
                    }
                }
                WebViewCommand::SetPrivacyShield { enabled } => {
                    state.privacy_shield_enabled = enabled;
                    let patterns = state.shield_net_engine.active_block_url_filters();
                    let new_filters = compute_web_resource_filters(
                        &state.resource_block_policy,
                        state.privacy_shield_enabled,
                        &patterns,
                    );
                    for com in state.com_tabs.values_mut() {
                        if com.applied_filters != new_filters {
                            let old = std::mem::replace(&mut com.applied_filters, new_filters.clone());
                            actions.push(DeferredComAction::SyncResourceFilters {
                                webview: com.webview.clone(),
                                old,
                                new: new_filters.clone(),
                            });
                        }
                    }
                }
                WebViewCommand::SetDesktopViewport {
                    width,
                    height,
                    scale,
                } => {
                    if width.is_finite() && height.is_finite() && width >= 64.0 && height >= 64.0 {
                        state.desktop_viewport = (width, height);
                    }
                    if scale.is_finite() && scale > 0.0 {
                        state.desktop_scale = scale;
                    }
                    if state.options.desktop_mode {
                        if let Some(com) = state.com_tabs.get(&layout.active_tab_id) {
                            actions.push(DeferredComAction::DesktopKickScreenshot {
                                tab_id: layout.active_tab_id,
                                webview: com.webview.clone(),
                            });
                        }
                    }
                }
                WebViewCommand::SetDesktopVisible { visible } => {
                    state.desktop_visible = visible;
                    if visible && state.options.desktop_mode {
                        if let Some(com) = state.com_tabs.get(&layout.active_tab_id) {
                            actions.push(DeferredComAction::DesktopKickScreenshot {
                                tab_id: layout.active_tab_id,
                                webview: com.webview.clone(),
                            });
                        }
                    }
                }
                WebViewCommand::DesktopInput { tab_id, event } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::DesktopInput {
                            tab_id,
                            event,
                            webview: com.webview.clone(),
                        });
                    }
                }
                WebViewCommand::ExecuteVaultScript { tab_id, script } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        actions.push(DeferredComAction::ExecuteVaultScript {
                            webview: com.webview.clone(),
                            script,
                        });
                    }
                }
                WebViewCommand::SyncVaultPicker {
                    tab_id,
                    origin,
                    locked,
                    has_vault_file,
                    items,
                } => {
                    if let Some(com) = state.com_tabs.get(&tab_id) {
                        if let Some(vb) = &com.vault_bridge {
                            if let Ok(script) =
                                crate::credential_vault::build_vault_picker_update_script(
                                    &vb.nonce,
                                    &origin,
                                    locked,
                                    has_vault_file,
                                    &items,
                                )
                            {
                                actions.push(DeferredComAction::ExecuteVaultScript {
                                    webview: com.webview.clone(),
                                    script,
                                });
                            }
                        }
                    }
                }
            }
        }
        if state.pending_crash_renderer {
            if let Some(env) = state.env.clone() {
                actions.push(DeferredComAction::CrashRenderer(Some(env)));
            }
        }
        actions
    })
    .unwrap_or_default();

    permissions::deny_all(invalidated_permissions, "host_navigation_or_close");
    for action in deferred {
        match action {
            DeferredComAction::Navigate {
                tab_id,
                generation,
                url,
                webview,
            } => {
                let hurl = HSTRING::from(url.as_str());
                if let Err(err) = unsafe { webview.Navigate(PCWSTR::from_raw(hurl.as_ptr())) } {
                    with_probe(|state| {
                        if let Some(t) = state.tabs.get_mut(&tab_id) {
                            t.pending_url = None;
                        }
                        push_probe_outcome!(state, WebViewOutcome::Failed {
                            tab_id,
                            generation,
                            url,
                            message: format!("Navigate failed: {err}"),
                            web_error_status: 0,
                        });
                    });
                }
            }
            DeferredComAction::GoBack(tab_id, wv) => {
                let __call = unsafe { wv.GoBack() };
                if __call.is_err() {
                    with_probe(|state| {
                        if let Some(tab) = state.tabs.get_mut(&tab_id) {
                            tab.pending_url = None;
                            tab.in_flight_nav = false;
                        }
                    });
                    auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                }
            }
            DeferredComAction::GoForward(tab_id, wv) => {
                let __call = unsafe { wv.GoForward() };
                if __call.is_err() {
                    with_probe(|state| {
                        if let Some(tab) = state.tabs.get_mut(&tab_id) {
                            tab.pending_url = None;
                            tab.in_flight_nav = false;
                        }
                    });
                    auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                }
            }
            DeferredComAction::Reload(tab_id, wv) => {
                let __call = unsafe { wv.Reload() };
                if __call.is_err() {
                    with_probe(|state| {
                        if let Some(tab) = state.tabs.get_mut(&tab_id) {
                            tab.pending_url = None;
                            tab.in_flight_nav = false;
                        }
                    });
                    auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                }
            }
            DeferredComAction::Stop(wv) => {
                let _ = unsafe { wv.Stop() };
            }
            DeferredComAction::CloseTab(com) => {
                if let Some(net) = &com.net_receivers {
                    net.detach();
                }
                if let Some(vb) = &com.vault_bridge {
                    vb.detach();
                }
                if let Some(receiver) = &com.screencast_receiver {
                    let _ = unsafe {
                        receiver.remove_DevToolsProtocolEventReceived(com.screencast_token)
                    };
                }
                let _ = unsafe { com.webview.Stop() };
                let _ = unsafe { com.controller.Close() };
            }
            DeferredComAction::CloseSpare(spare) => {
                let _ = unsafe { spare.controller.Close() };
            }
            DeferredComAction::ClosePopups(popups) => {
                for mut p in popups {
                    if let Some(net) = p.net_receivers.take() {
                        net.detach();
                    }
                    if let Some(wv) = p.webview.take() {
                        let _ = unsafe { wv.Stop() };
                    }
                    if let Some(ctrl) = p.controller.take() {
                        let _ = unsafe { ctrl.Close() };
                    }
                    if unsafe { IsWindow(Some(p.hwnd)).as_bool() } {
                        let _ = unsafe { DestroyWindow(p.hwnd) };
                    }
                }
            }
            DeferredComAction::SyncResourceFilters { webview, old, new } => unsafe {
                sync_webview_resource_filters(&webview, &old, &new);
            },
            DeferredComAction::OpenDevTools { tab_id, webview } => {
                let res = unsafe { webview.OpenDevToolsWindow() };
                with_probe(|state| {
                    state.report.callbacks.push(json!({
                        "event": "OpenDevToolsWindow",
                        "tab_id": tab_id,
                        "ok": res.is_ok(),
                    }));
                });
            }
            DeferredComAction::SetZoomFactor {
                tab_id,
                factor,
                controller,
            } => {
                let res = unsafe { controller.SetZoomFactor(factor) };
                with_probe(|state| {
                    state.report.callbacks.push(json!({
                        "event": "SetZoomFactor",
                        "tab_id": tab_id,
                        "factor": factor,
                        "ok": res.is_ok(),
                    }));
                });
            }
            DeferredComAction::FindInPage {
                tab_id,
                query,
                forward,
                clear,
                webview,
            } => {
                let script =
                    crate::daily_browsing::build_webview_find_script(&query, forward, clear);
                let hscript = HSTRING::from(script.as_str());
                let fallback_query = query.clone();
                let handler = ExecuteScriptCompletedHandler::create(Box::new(
                    move |err, result_json| {
                        let (total_matches, found) = if err.is_ok() {
                            serde_json::from_str::<serde_json::Value>(&result_json)
                                .ok()
                                .map(|v| {
                                    (
                                        v.get("total").and_then(|x| x.as_u64()).unwrap_or(0)
                                            as usize,
                                        v.get("found").and_then(|x| x.as_bool()).unwrap_or(false),
                                    )
                                })
                                .unwrap_or((0, false))
                        } else {
                            (0, false)
                        };
                        with_probe(|state| {
                            push_probe_outcome!(state, WebViewOutcome::FindResult {
                                tab_id,
                                query: fallback_query.clone(),
                                total_matches,
                                found,
                            });
                        });
                        Ok(())
                    },
                ));
                let _ = unsafe {
                    webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &handler)
                };
            }
            DeferredComAction::PrintToPdf {
                tab_id,
                output_path,
                webview,
            } => {
                if let Some(parent) = std::path::Path::new(&output_path).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let Ok(wv7) = webview.cast::<ICoreWebView2_7>() else {
                    with_probe(|state| {
                        push_probe_outcome!(state, WebViewOutcome::PdfExported {
                            tab_id,
                            path: output_path,
                            ok: false,
                            error: "ICoreWebView2_7 unavailable".to_string(),
                        });
                    });
                    continue;
                };
                let hpath = HSTRING::from(output_path.as_str());
                let path_cb = output_path.clone();
                let handler = PrintToPdfCompletedHandler::create(Box::new(move |err, success| {
                    let ok = err.is_ok() && success;
                    let error = if ok {
                        String::new()
                    } else {
                        err.err()
                            .map(|e| e.to_string())
                            .unwrap_or_else(|| "PrintToPdf returned false".to_string())
                    };
                    with_probe(|state| {
                        push_probe_outcome!(state, WebViewOutcome::PdfExported {
                            tab_id,
                            path: path_cb.clone(),
                            ok,
                            error,
                        });
                    });
                    Ok(())
                }));
                if let Err(err) = unsafe {
                    wv7.PrintToPdf(PCWSTR::from_raw(hpath.as_ptr()), None, &handler)
                } {
                    with_probe(|state| {
                        push_probe_outcome!(state, WebViewOutcome::PdfExported {
                            tab_id,
                            path: output_path,
                            ok: false,
                            error: err.to_string(),
                        });
                    });
                }
            }
            DeferredComAction::SetMuted {
                tab_id,
                muted,
                webview,
            } => {
                if let Ok(wv8) = webview.cast::<ICoreWebView2_8>() {
                    let _ = unsafe { wv8.SetIsMuted(muted) };
                    let mut playing = BOOL::default();
                    let _ = unsafe { wv8.IsDocumentPlayingAudio(&mut playing) };
                    with_probe(|state| {
                        push_probe_outcome!(state, WebViewOutcome::AudioStateChanged {
                            tab_id,
                            playing_audio: playing.as_bool(),
                            muted,
                        });
                    });
                }
            }
            DeferredComAction::ExtractReader { tab_id, webview } => {
                let script = crate::page_tools::build_reader_extract_script();
                let hscript = HSTRING::from(script.as_str());
                let handler = ExecuteScriptCompletedHandler::create(Box::new(
                    move |err, result_json| {
                        if err.is_ok() {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&result_json) {
                                let title = v
                                    .get("title")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let url = v
                                    .get("url")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let html = v
                                    .get("html")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                with_probe(|state| {
                                    push_probe_outcome!(state, WebViewOutcome::ReaderExtracted {
                                        tab_id,
                                        title,
                                        url,
                                        html,
                                    });
                                });
                            }
                        }
                        Ok(())
                    },
                ));
                let _ = unsafe {
                    webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &handler)
                };
            }
            DeferredComAction::ExtractClip {
                tab_id,
                mode,
                webview,
            } => {
                let script = crate::web_clipper::build_clip_extract_script(mode);
                let hscript = HSTRING::from(script.as_str());
                let handler = ExecuteScriptCompletedHandler::create(Box::new(
                    move |err, result_json| {
                        if err.is_ok() {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&result_json) {
                                let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let author = v.get("author").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let site_name = v.get("site_name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let published_at = v.get("published_at").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let html = v.get("html").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let selection_html = v.get("selection_html").and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let stripped_noise_count = v.get("stripped_noise_count").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                                with_probe(|state| {
                                    push_probe_outcome!(state, WebViewOutcome::ClipExtracted {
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
                                    });
                                });
                            }
                        }
                        Ok(())
                    },
                ));
                let _ = unsafe {
                    webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &handler)
                };
            }
            DeferredComAction::ReplayHighlights {
                items_json,
                webview,
            } => {
                if serde_json::from_str::<serde_json::Value>(&items_json).is_ok() {
                    let script = format!(
                        "(() => {{ if (typeof window.__autoscapeReplayHighlights === 'function') {{ return window.__autoscapeReplayHighlights({items_json}); }} return 0; }})();"
                    );
                    let hscript = HSTRING::from(script.as_str());
                    let noop = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                    let _ = unsafe {
                        webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &noop)
                    };
                }
            }
            DeferredComAction::ExecuteUserscript { js, webview } => {
                let hscript = HSTRING::from(js.as_str());
                let noop = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = unsafe {
                    webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &noop)
                };
            }
            DeferredComAction::CdpSend {
                request_id,
                tab_id,
                method,
                params_json,
                webview,
            } => {
                let hmethod = HSTRING::from(method.as_str());
                let hparams = HSTRING::from(params_json.as_str());
                let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                    move |err, result_json| {
                        let ok = err.is_ok();
                        let error = err.err().map(|e| e.to_string()).unwrap_or_default();
                        with_probe(|state| {
                            push_probe_outcome!(state, WebViewOutcome::CdpResponse {
                                request_id,
                                tab_id,
                                ok,
                                result_json: if ok { result_json } else { "{}".to_string() },
                                error,
                            });
                        });
                        Ok(())
                    },
                ));
                if let Err(err) = unsafe {
                    webview.CallDevToolsProtocolMethod(
                        PCWSTR::from_raw(hmethod.as_ptr()),
                        PCWSTR::from_raw(hparams.as_ptr()),
                        &handler,
                    )
                } {
                    with_probe(|state| {
                        push_probe_outcome!(state, WebViewOutcome::CdpResponse {
                            request_id,
                            tab_id,
                            ok: false,
                            result_json: "{}".to_string(),
                            error: err.to_string(),
                        });
                    });
                }
            }
            DeferredComAction::FocusWebView { tab_id, controller } => {
                let res = unsafe {
                    controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                };
                with_probe(|state| {
                    state.report.focus_transitions.push(json!({
                        "event": "focus_webview_requested",
                        "tab_id": tab_id,
                        "ok": res.is_ok(),
                    }));
                });
            }
            DeferredComAction::FocusAddressBar(hwnd) => {
                let prev = unsafe { GetFocus() };
                let _ = unsafe { SetFocus(Some(hwnd)) };
                let after = unsafe { GetFocus() };
                with_probe(|state| {
                    state.report.focus_transitions.push(json!({
                        "event": "focus_host_address_bar",
                        "host_hwnd_focused": after == hwnd,
                        "focus_changed_from_child": prev != hwnd && after == hwnd,
                    }));
                });
            }
            DeferredComAction::ResizeWindow {
                hwnd,
                width,
                height,
            } => {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let scale = dpi as f64 / 96.0;
                let phys_w = ((width as f64) * scale).round() as i32;
                let phys_h = ((height as f64) * scale).round() as i32;
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        phys_w,
                        phys_h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            DeferredComAction::WindowMinimize(hwnd) => {
                let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
            }
            DeferredComAction::WindowMaximizeToggle(hwnd) => {
                let cmd = if unsafe { IsZoomed(hwnd).as_bool() } {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = unsafe { ShowWindow(hwnd, cmd) };
            }
            DeferredComAction::WindowClose(hwnd) => {
                let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            DeferredComAction::CrashRenderer(env) => {
                if let Some(env) = env {
                    if terminate_webview_process_by_kind(
                        &env,
                        COREWEBVIEW2_PROCESS_KIND_RENDERER,
                        true,
                    ) {
                        with_probe(|state| {
                            state.pending_crash_renderer = false;
                        });
                    }
                }
            }
            DeferredComAction::CrashGpu(env) => {
                if let Some(env) = env {
                    let _ = terminate_webview_process_by_kind(
                        &env,
                        webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_KIND_GPU,
                        false,
                    );
                }
            }
            DeferredComAction::CrashBrowser(env) => {
                if let Some(env) = env {
                    let _ = terminate_webview_process_by_kind(
                        &env,
                        COREWEBVIEW2_PROCESS_KIND_BROWSER,
                        false,
                    );
                }
            }
            DeferredComAction::DesktopInput {
                tab_id,
                event,
                webview,
            } => {
                let mut kick = false;
                let mut probe_ime = false;
                match event {
                    DesktopWebInput::MouseMove { x, y, modifiers } => {
                        let params = json!({
                            "type": "mouseMoved",
                            "x": x,
                            "y": y,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchMouseEvent", &params);
                    }
                    DesktopWebInput::MouseDown {
                        x,
                        y,
                        button,
                        click_count,
                        modifiers,
                    } => {
                        let params = json!({
                            "type": "mousePressed",
                            "x": x,
                            "y": y,
                            "button": button,
                            "clickCount": click_count,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchMouseEvent", &params);
                    }
                    DesktopWebInput::MouseUp {
                        x,
                        y,
                        button,
                        click_count,
                        modifiers,
                    } => {
                        let params = json!({
                            "type": "mouseReleased",
                            "x": x,
                            "y": y,
                            "button": button,
                            "clickCount": click_count,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchMouseEvent", &params);
                        kick = true;
                        probe_ime = true;
                    }
                    DesktopWebInput::Wheel {
                        x,
                        y,
                        dx,
                        dy,
                        modifiers,
                    } => {
                        let params = json!({
                            "type": "mouseWheel",
                            "x": x,
                            "y": y,
                            "deltaX": dx,
                            "deltaY": dy,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchMouseEvent", &params);
                        kick = true;
                    }
                    DesktopWebInput::KeyDown { vk, modifiers } => {
                        let (key, code) = vk_to_cdp_key(vk);
                        let params = json!({
                            "type": "rawKeyDown",
                            "windowsVirtualKeyCode": vk,
                            "key": key,
                            "code": code,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchKeyEvent", &params);
                        if vk == 0x09 {
                            probe_ime = true;
                        }
                        kick = true;
                    }
                    DesktopWebInput::KeyUp { vk, modifiers } => {
                        let (key, code) = vk_to_cdp_key(vk);
                        let params = json!({
                            "type": "keyUp",
                            "windowsVirtualKeyCode": vk,
                            "key": key,
                            "code": code,
                            "modifiers": wire_modifiers_to_cdp(modifiers),
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.dispatchKeyEvent", &params);
                    }
                    DesktopWebInput::InsertText { text } => {
                        let params = json!({ "text": text }).to_string();
                        send_cdp_fire_and_forget(&webview, "Input.insertText", &params);
                        kick = true;
                    }
                    DesktopWebInput::ImePreedit { text } => {
                        let len = text.encode_utf16().count();
                        let params = json!({
                            "text": text,
                            "selectionStart": len,
                            "selectionEnd": len,
                        })
                        .to_string();
                        send_cdp_fire_and_forget(&webview, "Input.imeSetComposition", &params);
                        kick = true;
                    }
                    DesktopWebInput::ImeCancel => {
                        send_cdp_fire_and_forget(
                            &webview,
                            "Input.imeSetComposition",
                            r#"{"text":"","selectionStart":0,"selectionEnd":0}"#,
                        );
                        kick = true;
                    }
                }
                if probe_ime {
                    probe_desktop_active_editable_rect(tab_id, &webview);
                }
                if kick {
                    let needs_kick = with_probe(|state| {
                        state
                            .desktop_last_frame_at
                            .get(&tab_id)
                            .is_none_or(|t| t.elapsed() > Duration::from_millis(80))
                    })
                    .unwrap_or(false);
                    if needs_kick {
                        request_desktop_screenshot_kick(tab_id, &webview);
                    }
                }
            }
            DeferredComAction::DesktopKickScreenshot { tab_id, webview } => {
                request_desktop_screenshot_kick(tab_id, &webview);
            }
            DeferredComAction::ExecuteVaultScript { webview, script } => {
                let hscript = HSTRING::from(script.as_str());
                let handler = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = unsafe {
                    webview.ExecuteScript(PCWSTR::from_raw(hscript.as_ptr()), &handler)
                };
            }
        }
    }

    FRAMELESS_DRAG_LEFT_DIP_BITS.store(layout.tab_strip_drag_left_dip.to_bits(), Ordering::Relaxed);
    if !options.desktop_mode {
        if let Some(hwnd) = with_probe(resolve_host_hwnd).flatten() {
            ensure_frameless_titlebar(hwnd, options.desktop_mode);
        }
    }

    for (id, answer) in permission_answers {
        permissions::answer(id, answer);
    }
    for request in clear_requests {
        // The active tab's engine owns the profile and cookie jar the panel
        // names; without a live WebView there is nothing to clear.
        let webview = with_probe(|state| {
            state.com_tabs.get(&layout.active_tab_id).map(|com| com.webview.clone())
        })
        .flatten();
        match webview {
            Some(webview) => {
                browsing_data_platform::request(request, &webview);
            }
            None => {
                with_probe(|state| {
                push_probe_outcome!(state, WebViewOutcome::BrowsingDataReport(
                    crate::browsing_data::ClearReport {
                        id: request.id,
                        scope: request.scope.clone(),
                        results: vec![crate::browsing_data::CategoryResult {
                            kind: request.kinds[0],
                            outcome: crate::browsing_data::Outcome::NotAvailable,
                            removed: 0,
                            kept: 0,
                            reason: "当前页签没有网页".to_owned(),
                        }],
                    },
                ));
                });
            }
        }
    }
    maybe_start_environment();
    drive_pending_controllers();
    maybe_prewarm_spare_controller();
    apply_layout_outside_borrow(layout);
    drive_pending_evals();
    crate::downloads::platform::on_tick();
    if options.desktop_mode {
        pump_win32_messages_nonblocking();
    }

    with_probe(|state| {
        trim_report_logs(&mut state.report);
        if let Some(prompt) = state.permissions.project() {
            push_probe_outcome!(state, WebViewOutcome::SitePermissionPrompt(prompt));
        }
        if let Some(report) = state.browsing_data.take_new_report() {
            push_probe_outcome!(state, WebViewOutcome::BrowsingDataReport(report));
        }
        let mut out = Vec::with_capacity(state.outcomes.len());
        while let Some(ev) = state.outcomes.pop_front() {
            out.push(ev);
        }
        out
    })
    .unwrap_or_default()
}

pub fn close_all_on_ui_thread() {
    crate::downloads::platform::on_webviews_closing();
    uninstall_frameless_titlebar();
    let taken = with_probe(|state| {
        state.closing_all = true;
        state.apply_cache.clear();
        state.desktop_screencast_active.clear();
        state.desktop_last_frame_at.clear();
        state.desktop_screenshot_inflight.clear();
        let coms = std::mem::take(&mut state.com_tabs);
        let popups: Vec<PopupWindowHandle> =
            std::mem::take(&mut state.popup_windows).into_values().collect();
        for &tab_id in coms.keys() {
            auto_ui_runtime::ui::media_poster::clear(&desktop_surface_key(tab_id));
        }
        let spare = state.spare_controller.take();
        state.spare_creating = false;
        state.profile_audited_env_gen = 0;
        for tab in state.tabs.values_mut() {
            tab.closed = true;
            tab.pending_url = None;
        }
        let popup = state.menu_popup.take().map(|p| p.hwnd);
        let permission_popup = state.permission_popup.take().map(|p| p.hwnd);
        let downloads_popup = state.downloads_popup.take().map(|p| p.hwnd);
        let wv_host = state.webview_host_hwnd.take();
        state.last_host_screen_rect = None;
        state.last_host_visible = false;
        let env = state.env.take();
        let created = state.report.webview_created;
        let permissions = state.permissions.forget_all();
        state.browsing_data.forget_all();
        (
            coms,
            popups,
            spare,
            popup,
            permission_popup,
            downloads_popup,
            wv_host,
            env,
            created,
            permissions,
        )
    });
    let Some((
        coms,
        popups,
        spare,
        popup,
        permission_popup,
        downloads_popup,
        wv_host,
        env,
        created,
        pending_permissions,
    )) = taken
    else {
        return;
    };
    permissions::deny_all(pending_permissions, "window_close");
    for mut p in popups {
        if let Some(net) = p.net_receivers.take() {
            net.detach();
        }
        if let Some(wv) = p.webview.take() {
            let _ = unsafe { wv.Stop() };
        }
        if let Some(ctrl) = p.controller.take() {
            let _ = unsafe { ctrl.Close() };
        }
        if unsafe { IsWindow(Some(p.hwnd)).as_bool() } {
            let _ = unsafe { DestroyWindow(p.hwnd) };
        }
    }
    for p_hwnd in [popup, permission_popup, downloads_popup]
        .into_iter()
        .flatten()
    {
        if unsafe { IsWindow(Some(p_hwnd)).as_bool() } {
            let _ = unsafe { DestroyWindow(p_hwnd) };
        }
    }
    if let Some(sp) = spare {
        let _ = unsafe { sp.controller.Close() };
    }
    for (_, com) in coms {
        if let Some(net) = &com.net_receivers {
            net.detach();
        }
        if let Some(vb) = &com.vault_bridge {
            vb.detach();
        }
        if let Some(receiver) = &com.screencast_receiver {
            let _ = unsafe { receiver.remove_DevToolsProtocolEventReceived(com.screencast_token) };
        }
        let _ = unsafe { com.webview.Stop() };
        let _ = unsafe { com.controller.Close() };
    }
    pump_win32_messages_nonblocking();
    if let Some(h_hwnd) = wv_host {
        if unsafe { IsWindow(Some(h_hwnd)).as_bool() } {
            let _ = unsafe { DestroyWindow(h_hwnd) };
        }
    }
    let snap = collect_process_snapshot(env.as_ref(), created, "after_close_all");
    drop(env);
    uninstall_frameless_titlebar();
    with_probe(|state| {
        state.report.closed_cleanly = true;
        state.report.process_snapshots.push(snap);
        state.report.close_process_count = Some(state.com_tabs.len());
    });
}

#[cfg(test)]
fn bump_probe_snapshot_builds_for_test() {
    PROBE_SNAPSHOT_BUILDS.with(|c| c.set(c.get() + 1));
}

pub fn webview_probe_has_pending_work() -> bool {
    with_probe(|s| {
        !s.outcomes.is_empty()
            || s.env_creating
            || s.spare_creating
            || !s.pending_evals.is_empty()
            || s.com_tabs.values().any(|c| !c.permissions_ready)
            || s.tabs.values().any(|t| {
                !t.closed && (t.controller_pending || t.pending_url.is_some())
            })
    })
    .unwrap_or(false)
}

pub fn script_result_exists(key: &str) -> bool {
    with_probe(|state| state.report.script_results.contains_key(key)).unwrap_or(false)
}

pub fn probe_evidence_snapshot() -> Option<serde_json::Value> {
    with_probe(|state| {
        #[cfg(test)]
        bump_probe_snapshot_builds_for_test();
        trim_report_logs(&mut state.report);
        let r = &state.report;
        json!({
            "enabled": state.options.enabled,
            "desktop_mode": r.desktop_mode,
            "probe_mode": state.options.probe_mode,
            "binding": "direct-webview2-com-0.39.1",
            "webview_created": r.webview_created,
            "init_phase": r.init_phase,
            "runtime_version": r.runtime_version,
            "runtime_error": r.runtime_error,
            "composition_gap": r.composition_gap,
            "profile_dir": r.profile_dir,
            "init_ms": r.init_ms,
            "browser_process_id": r.browser_process_id,
            "env_generation": state.env_generation,
            "live_controllers": state.com_tabs.len() + usize::from(state.spare_controller.is_some()),
            "fault_events": r.fault_events,
            "site_permissions": state.permissions.evidence(),
            "downloads": crate::downloads::platform::evidence(),
            "browsing_data": state.browsing_data.evidence(),
            "browsing_data_report": state.browsing_data.report(),
            "process_snapshots": r.process_snapshots,
            "callbacks": r.callbacks,
            "dropped_late_callbacks": r.dropped_late_callbacks,
            "blocked_schemes": r.blocked_schemes,
            "failures": r.failures,
            "response_metadata": r.response_metadata,
            "handoff_events": r.handoff_events,
            "bounds_history": r.bounds_history,
            "menu_overlay_observation": r.menu_overlay_observation,
            "downloads_overlay_observation": r.downloads_overlay_observation,
            "focus_transitions": r.focus_transitions,
            "script_results": r.script_results,
            "closed_cleanly": r.closed_cleanly,
            "security": {
                "host_objects_allowed": r.host_objects_allowed,
                "web_message_enabled": r.web_message_enabled,
            },
            "plan_005_interface_handoff": {
                "surface_kind": "win32_child_hwnd_over_parent_hwnd",
                "requires_sta_ui_thread": true,
                "bounds_api": "ICoreWebView2Controller::SetBounds(RECT physical px)",
                "visibility_api": "ICoreWebView2Controller::SetIsVisible(bool)",
                "focus_api": "ICoreWebView2Controller::MoveFocus / SetFocus(host_hwnd) + AcceleratorKeyPressed",
                "close_api": "ICoreWebView2Controller::Close()",
                "menu_overlay_limitation": "Child HWND airspace occludes parent GPU-rendered z-50 overlays",
            },
            "plan_006_interface_handoff": {
                "response_metadata_hook": "ICoreWebView2_2::add_WebResourceResponseReceived (Request.Uri, Response.StatusCode, Response.Headers Content-Type/Vary)",
                "response_body_hook": "ICoreWebView2WebResourceResponseView::GetContent (async IStream)",
                "cancel_and_redirect_hook": "ICoreWebView2::add_NavigationStarting (SetCancel) / WebView2 Stop()",
                "scheme_split": "http/https stay in WebView2; add:// & confirmed text/vnd.autodown can hand off to native AutoDown outlet",
            },
        })
    })
}

/// Whether the native download quick panel popup is currently visible with `what`
/// (`visible`, `center`, `pause`, `resume` or `cancel`).
pub fn downloads_popup_has(what: &str) -> bool {
    downloads_popup::has_target(what)
}

/// Posts a Win32 click on the native download quick panel popup target.
pub fn click_downloads_popup(what: &str) -> bool {
    downloads_popup::click_target(what)
}

/// 生成测试脚本使用的安全 DOM 探针 JS（禁止在产品默认路径执行）。
pub fn preset_probe_script(preset: &str) -> String {
    match preset {
        "scroll_and_cjk_form" => r#"(function(){
            window.scrollTo(0, 420);
            var y = Math.round(window.scrollY || document.documentElement.scrollTop || 0);
            var inp = document.getElementById('cjk-input');
            var out = document.getElementById('form-output');
            if (inp) {
                inp.focus();
                inp.value = '中文测试';
                inp.dispatchEvent(new Event('input', {bubbles:true}));
                var btn = document.getElementById('submit-btn');
                if (btn) btn.click();
            }
            var hostKeys = 0;
            try {
                if (window.chrome && window.chrome.webview && window.chrome.webview.hostObjects) {
                    hostKeys = Object.keys(window.chrome.webview.hostObjects).length;
                }
            } catch (e) { hostKeys = 0; }
            return {
                scrollY: y,
                inputValue: inp ? inp.value : null,
                formOutput: out ? out.textContent : null,
                hostObjectKeysCount: hostKeys
            };
        })()"#
            .to_string(),
        "click_next_link" => r#"(function(){
            var a = document.getElementById('next-link');
            if (a) a.click();
            return { clicked: !!a, href: a ? a.getAttribute('href') : null };
        })()"#
            .to_string(),
        "click_blank_link" => r#"(function(){
            var a = document.getElementById('blank-link');
            if (a) a.click();
            return { clicked: !!a, href: a ? a.getAttribute('href') : null };
        })()"#
            .to_string(),
        "click_window_open" => r#"(function(){
            var b = document.getElementById('open-btn');
            if (b) b.click();
            return { clicked: !!b };
        })()"#
            .to_string(),
        "trigger_new_window_app_scheme" => r#"(function(){
            try { window.open('app://auto.demo.counter/', '_blank'); } catch (e) {}
            return { triggered: 'app://auto.demo.counter/' };
        })()"#
            .to_string(),
        "trigger_app_scheme" => r#"(function(){
            try {
                var a = document.createElement('a');
                a.href = 'app://auto.demo.counter/';
                document.body.appendChild(a);
                a.click();
            } catch (e) {}
            return {
                triggered: 'app://auto.demo.counter/'
            };
        })()"#
            .to_string(),
        "trigger_add_scheme" => r#"(function(){
            try {
                var a = document.createElement('a');
                a.href = 'add://127.0.0.1/doc';
                document.body.appendChild(a);
                a.click();
            } catch (e) {}
            return {
                triggered: 'add://127.0.0.1/doc'
            };
        })()"#
            .to_string(),
        "check_focus" => r#"(function(){
            var hostKeys = 0;
            try {
                if (window.chrome && window.chrome.webview && window.chrome.webview.hostObjects) {
                    hostKeys = Object.keys(window.chrome.webview.hostObjects).length;
                }
            } catch (e) { hostKeys = 0; }
            return {
                hasFocus: document.hasFocus(),
                activeTag: document.activeElement ? document.activeElement.tagName : null,
                url: location.href,
                title: document.title,
                hostObjectKeysCount: hostKeys
            };
        })()"#
            .to_string(),
        other => other.to_string(),
    }
}


#[cfg(all(test, windows))]
mod plan057_unit_tests {
    use super::*;

    fn seq_values(n: usize) -> Vec<serde_json::Value> {
        (0..n).map(|i| json!({ "idx": i })).collect()
    }

    fn assert_newest_kept(v: &[serde_json::Value], total: usize, cap: usize) {
        let expected_len = total.min(cap);
        assert_eq!(v.len(), expected_len, "cap length mismatch");
        if expected_len == 0 {
            return;
        }
        assert_eq!(v[0]["idx"].as_u64(), Some((total - expected_len) as u64), "oldest kept idx");
        assert_eq!(v[v.len() - 1]["idx"].as_u64(), Some((total - 1) as u64), "newest idx");
    }

    #[test]
    fn p058_webview_outcome_push_emits_backend_wake_and_pending_flag() {
        ensure_probe(&WebViewProbeOptions::default());
        with_probe(|s| s.outcomes.clear());
        assert!(!webview_probe_has_pending_work(), "no outcomes/tabs/env pending initially in this unit state");
        let before_wakes = auto_ui_runtime::ui::ace_node_desktop::backend_wake_count();
        with_probe(|state| {
            push_probe_outcome!(state, WebViewOutcome::FullScreenChanged { tab_id: 99, fullscreen: false });
        });
        let after_wakes = auto_ui_runtime::ui::ace_node_desktop::backend_wake_count();
        assert_eq!(after_wakes, before_wakes + 1, "every outcome push must emit one backend completion wake");
        assert!(webview_probe_has_pending_work(), "non-empty outcomes queue means pending work");
        with_probe(|s| s.outcomes.clear());
        assert!(!webview_probe_has_pending_work(), "drained queue clears pending flag");
        PROBE.with(|cell| *cell.borrow_mut() = None);
    }

    #[test]
    fn p057_v03_report_trim_keeps_newest_fifo_and_preserves_script_results() {
        let t0 = std::time::Instant::now();
        for total in [4095usize, 4096, 4097, 45_000] {
            let mut report = ProbeReport::default();
            report.callbacks = seq_values(total);
            report.response_metadata = seq_values(total);
            report.focus_transitions = seq_values(total);
            report.bounds_history = seq_values(total);
            report.failures = seq_values(total);
            report.handoff_events = seq_values(total);
            report.blocked_schemes = seq_values(total);
            report.fault_events = seq_values(total);
            report.process_snapshots = seq_values(total);
            for k in 0..500 {
                report.script_results.insert(format!("k{k}"), json!(k));
            }
            trim_report_logs(&mut report);
            assert_newest_kept(&report.callbacks, total, REPORT_CAP_CALLBACKS);
            assert_newest_kept(&report.response_metadata, total, REPORT_CAP_RESPONSE_METADATA);
            assert_newest_kept(&report.focus_transitions, total, REPORT_CAP_FOCUS_TRANSITIONS);
            assert_newest_kept(&report.bounds_history, total, REPORT_CAP_BOUNDS_HISTORY);
            assert_newest_kept(&report.failures, total, REPORT_CAP_FAILURES);
            assert_newest_kept(&report.handoff_events, total, REPORT_CAP_HANDOFF_EVENTS);
            assert_newest_kept(&report.blocked_schemes, total, REPORT_CAP_BLOCKED_SCHEMES);
            assert_newest_kept(&report.fault_events, total, REPORT_CAP_FAULT_EVENTS);
            assert_newest_kept(&report.process_snapshots, total, REPORT_CAP_PROCESS_SNAPSHOTS);
            assert_eq!(report.script_results.len(), 500, "script_results must not be FIFO trimmed");
        }

        let mut exact = ProbeReport::default();
        exact.bounds_history = seq_values(REPORT_CAP_BOUNDS_HISTORY);
        trim_report_logs(&mut exact);
        assert_newest_kept(&exact.bounds_history, REPORT_CAP_BOUNDS_HISTORY, REPORT_CAP_BOUNDS_HISTORY);
        assert_eq!(exact.bounds_history[0]["idx"].as_u64(), Some(0));
        eprintln!("p057_v03 case total elapsed: {:.3}s", t0.elapsed().as_secs_f64());
    }

    #[test]
    fn p060_menu_popup_dirty_check_and_synced_rows() {
        let r1 = (100, 89, 192, 700);
        let r2 = (120, 89, 192, 700);
        assert_eq!(menu_popup_needs_update(None, r1, false, false), (true, true));
        assert_eq!(menu_popup_needs_update(Some((false, r1, false)), r1, false, false), (true, true));
        assert_eq!(menu_popup_needs_update(Some((true, r1, false)), r1, false, false), (false, false));
        assert_eq!(menu_popup_needs_update(Some((true, r1, false)), r2, false, false), (true, true));
        assert_eq!(menu_popup_needs_update(Some((true, r1, false)), r1, true, false), (false, true));
        assert_eq!(menu_popup_needs_update(Some((true, r1, false)), r1, false, true), (true, false));

        assert!(should_apply_window_icon(0, 1234));
        assert!(!should_apply_window_icon(1234, 1234));
        assert!(should_apply_window_icon(1234, 5678));
        assert!(!should_apply_window_icon(0, 0));

        let cmds: Vec<&str> = MENU_ROWS
            .iter()
            .filter_map(|r| match r {
                MenuRowSpec::Item { cmd, .. } => Some(*cmd),
                MenuRowSpec::Separator => None,
            })
            .collect();
        for expected in [
            "go_home",
            "open_gallery",
            "open_settings_shortcuts",
            "open_history",
            "new_tab",
        ] {
            assert!(cmds.contains(&expected), "MENU_ROWS missing {expected}");
        }
        let h = menu_total_height_dip();
        assert!(h < 760.0, "expected compact menu height < 760 DIP, got {h}");
    }

    #[test]
    fn p062_desktop_helpers_map_modifiers_keys_and_surface_key() {
        assert_eq!(desktop_surface_key(7), "live:autoscape-wv-7");
        assert_eq!(wire_modifiers_to_cdp(0), 0);
        assert_eq!(wire_modifiers_to_cdp(1), 8); // Shift
        assert_eq!(wire_modifiers_to_cdp(2), 2); // Ctrl
        assert_eq!(wire_modifiers_to_cdp(4), 1); // Alt
        assert_eq!(wire_modifiers_to_cdp(8), 4); // Meta
        assert_eq!(wire_modifiers_to_cdp(1 | 2), 10);
        assert_eq!(vk_to_cdp_key(0x0D), ("Enter", "Enter"));
        assert_eq!(vk_to_cdp_key(0x09), ("Tab", "Tab"));
        assert_eq!(vk_to_cdp_key(0x41), ("a", "KeyA"));
        assert_eq!(vk_to_cdp_key(0x35), ("5", "Digit5"));
        assert_eq!(vk_to_cdp_key(0x74), ("F5", "F5"));
    }
}
