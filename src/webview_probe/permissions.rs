use super::*;
use crate::site_permissions::{
    self, secure_origin, PermissionAnswer, PermissionKey, PermissionKind, PermissionPrompt,
    SavedDecision,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    ContentLoadingEventHandler, FrameCreatedEventHandler, FramePermissionRequestedEventHandler,
    GetNonDefaultPermissionSettingsCompletedHandler, PermissionRequestedEventHandler,
    SetPermissionStateCompletedHandler,
};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const QUEUE_LIMIT: usize = 8;

#[derive(Default)]
pub(super) struct Permissions {
    documents: BTreeMap<usize, Document>,
    pending: VecDeque<Pending>,
    shown: Option<PermissionPrompt>,
    active_tab: Option<usize>,
    next_id: i32,
    events: VecDeque<serde_json::Value>,
}

struct Document {
    nav_id: u64,
    url: Option<String>,
}

#[derive(Clone, Copy)]
struct Controller {
    tab: usize,
    environment: u64,
    generation: u64,
}

impl Controller {
    fn is_current(self, state: &ProbeState) -> bool {
        !state.closing_all
            && state.env_generation == self.environment
            && state.com_tabs.contains_key(&self.tab)
            && state
                .tabs
                .get(&self.tab)
                .is_some_and(|tab| !tab.closed && tab.controller_generation == self.generation)
    }
}

pub(super) struct Pending {
    prompt: PermissionPrompt,
    controller: Controller,
    nav_id: u64,
    expires: Instant,
    args: ICoreWebView2PermissionRequestedEventArgs3,
    deferral: ICoreWebView2Deferral,
}

impl Permissions {
    pub(super) fn evidence(&self) -> &VecDeque<serde_json::Value> {
        &self.events
    }

    fn record(&mut self, entry: serde_json::Value) {
        if self.events.len() == 128 {
            self.events.pop_front();
        }
        self.events.push_back(entry);
    }

    pub(super) fn prompt(&self) -> Option<&PermissionPrompt> {
        self.pending.front().map(|pending| &pending.prompt)
    }

    pub(super) fn project(&mut self) -> Option<Option<PermissionPrompt>> {
        let next = self.prompt().cloned();
        if self.shown == next {
            return None;
        }
        self.shown.clone_from(&next);
        Some(next)
    }

    fn take_where(&mut self, matches: impl Fn(&Pending) -> bool) -> Vec<Pending> {
        let mut removed = Vec::new();
        let mut remaining = VecDeque::new();
        for request in self.pending.drain(..) {
            if matches(&request) {
                removed.push(request);
            } else {
                remaining.push_back(request);
            }
        }
        self.pending = remaining;
        removed
    }

    pub(super) fn set_active(&mut self, active: Option<usize>) -> Vec<Pending> {
        self.active_tab = active;
        self.take_where(|p| Some(p.prompt.tab_id) != active)
    }

    pub(super) fn take_expired(&mut self, now: Instant) -> Vec<Pending> {
        self.take_where(|p| now >= p.expires)
    }

    pub(super) fn forget_tab(&mut self, id: usize) -> Vec<Pending> {
        self.documents.remove(&id);
        self.cancel_tab(id)
    }

    pub(super) fn cancel_tab(&mut self, id: usize) -> Vec<Pending> {
        self.take_where(|p| p.prompt.tab_id == id)
    }

    pub(super) fn forget_all(&mut self) -> Vec<Pending> {
        self.documents.clear();
        self.pending.drain(..).collect()
    }
}

fn kind(native: COREWEBVIEW2_PERMISSION_KIND) -> Option<PermissionKind> {
    match native {
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => Some(PermissionKind::Camera),
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Some(PermissionKind::Microphone),
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Some(PermissionKind::Location),
        _ => None,
    }
}

pub(super) fn deny_all(pending: Vec<Pending>, reason: &'static str) {
    for request in pending {
        complete(request, false, reason);
    }
}

fn complete(request: Pending, allow: bool, reason: &'static str) {
    // Default the event to deny before taking the deferral. Complete exactly once
    // even if WebView2 no longer accepts a state update after losing its renderer.
    let state = if allow {
        unsafe { request.args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW) }
    } else {
        Ok(())
    };
    let completion = unsafe { request.deferral.Complete() };
    with_probe(|probe| {
        probe.permissions.record(json!({
            "event": "completed",
            "request_id": request.prompt.id,
            "decision": if allow && state.is_ok() { "allow" } else { "deny" },
            "reason": reason,
            "ok": state.is_ok() && completion.is_ok(),
        }));
    });
}

pub(super) fn answer(id: i32, answer: PermissionAnswer) {
    let accepted = with_probe(|state| {
        let permissions = &state.permissions;
        let pending = permissions.pending.front()?;
        let document = permissions.documents.get(&pending.prompt.tab_id)?;
        if pending.prompt.id != id
            || Some(pending.prompt.tab_id) != permissions.active_tab
            || !pending.controller.is_current(state)
            || document.nav_id != pending.nav_id
            || Instant::now() >= pending.expires
        {
            return None;
        }
        let profile = state.options.profile_dir.clone();
        Some((state.permissions.pending.pop_front()?, profile))
    })
    .flatten();
    let Some((pending, profile)) = accepted else {
        return;
    };
    let (allow, reason) = match answer {
        PermissionAnswer::Once => (true, "once"),
        PermissionAnswer::AllowSite | PermissionAnswer::DenySite => {
            let allow = answer == PermissionAnswer::AllowSite;
            let decision = if allow {
                SavedDecision::Allow
            } else {
                SavedDecision::Deny
            };
            match site_permissions::save(&profile, &pending.prompt.key, Some(decision)) {
                Ok(()) => (allow, if allow { "site_allow" } else { "site_deny" }),
                Err(err) => {
                    with_probe(|state| {
                        state
                            .outcomes
                            .push_back(WebViewOutcome::SitePermissionError(err.to_string()));
                    });
                    (false, "store_error")
                }
            }
        }
    };
    complete(pending, allow, reason);
}

unsafe fn source(sender: &ICoreWebView2) -> windows::core::Result<String> {
    let mut uri = PWSTR::null();
    sender.Source(&mut uri)?;
    Ok(take_pwstr(uri))
}

unsafe fn set_default_deny(
    args: &ICoreWebView2PermissionRequestedEventArgs,
) -> windows::core::Result<ICoreWebView2PermissionRequestedEventArgs3> {
    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
    let args = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?;
    args.SetSavesInProfile(false)?;
    Ok(args)
}

fn record_deny(tab_id: usize, key: Option<&PermissionKey>, reason: &'static str) {
    with_probe(|state| {
        state.permissions.record(json!({
            "event": "denied",
            "tab_id": tab_id,
            "key": key,
            "reason": reason,
        }))
    });
}

unsafe fn on_request(
    controller: Controller,
    guarded: bool,
    sender: ICoreWebView2,
    event: ICoreWebView2PermissionRequestedEventArgs,
) -> windows::core::Result<()> {
    let args = set_default_deny(&event)?;
    let mut raw_kind = Default::default();
    let mut uri = PWSTR::null();
    args.PermissionKind(&mut raw_kind)?;
    args.Uri(&mut uri)?;
    let origin = secure_origin(&take_pwstr(uri));
    let Some((kind, origin)) = kind(raw_kind).zip(origin) else {
        record_deny(controller.tab, None, "unsupported_kind_or_origin");
        return Ok(());
    };
    let key = PermissionKey { origin, kind };
    let sender_url = source(&sender)?;
    let eligible = with_probe(|state| {
        let permissions = &state.permissions;
        let document = permissions.documents.get(&controller.tab)?;
        if !guarded
            || !controller.is_current(state)
            || permissions.active_tab != Some(controller.tab)
            || document.url.as_deref() != Some(sender_url.as_str())
            || secure_origin(&sender_url).as_deref() != Some(&key.origin)
        {
            return None;
        }
        Some((document.nav_id, state.options.profile_dir.clone()))
    })
    .flatten();
    let Some((nav_id, profile)) = eligible else {
        record_deny(controller.tab, Some(&key), "inactive_or_unmatched_document");
        return Ok(());
    };
    match site_permissions::load(&profile) {
        Ok(rules) => {
            if let Some(rule) = rules.iter().find(|rule| rule.key == key) {
                if rule.decision == SavedDecision::Allow {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                with_probe(|state| {
                    state.permissions.record(json!({
                    "event": "saved_rule", "tab_id": controller.tab, "key": key, "decision": rule.decision,
                }))
                });
                return Ok(());
            }
        }
        Err(err) => {
            // A corrupt/unreadable policy cannot supply an allow rule. The
            // isolated one-time path is still usable.
            with_probe(|state| {
                state
                    .outcomes
                    .push_back(WebViewOutcome::SitePermissionError(err.to_string()));
            });
        }
    }
    let prompt_id = with_probe(|state| {
        let permissions = &mut state.permissions;
        if permissions.pending.len() >= QUEUE_LIMIT {
            return None;
        }
        permissions.next_id = permissions.next_id.checked_add(1)?;
        Some(permissions.next_id)
    })
    .flatten();
    let Some(id) = prompt_id else {
        record_deny(controller.tab, Some(&key), "queue_full");
        return Ok(());
    };
    let request = Pending {
        prompt: PermissionPrompt {
            id,
            tab_id: controller.tab,
            key,
        },
        controller,
        nav_id,
        expires: Instant::now() + REQUEST_TIMEOUT,
        deferral: args.GetDeferral()?,
        args,
    };
    let mut request = Some(request);
    with_probe(|state| {
        if !controller.is_current(state)
            || state.permissions.active_tab != Some(controller.tab)
            || state
                .permissions
                .documents
                .get(&controller.tab)
                .is_none_or(|document| {
                    document.nav_id != nav_id
                        || document.url.as_deref() != Some(sender_url.as_str())
                })
        {
            return;
        }
        let request = request
            .take()
            .expect("permission request held through deferral");
        state.permissions.record(json!({
            "event": "queued",
            "tab_id": controller.tab,
            "request_id": id,
            "key": request.prompt.key,
        }));
        state.permissions.pending.push_back(request);
    });
    if let Some(request) = request {
        complete(request, false, "document_changed_during_deferral");
    }
    Ok(())
}

pub(super) unsafe fn install(
    tab: usize,
    environment: u64,
    generation: u64,
    webview: &ICoreWebView2,
) -> windows::core::Result<()> {
    let controller = Controller {
        tab,
        environment,
        generation,
    };
    let guarded = Rc::new(Cell::new(true));
    let frame_guard = guarded.clone();
    let mut token = 0;
    webview.cast::<ICoreWebView2_4>()?.add_FrameCreated(
        &FrameCreatedEventHandler::create(Box::new(move |_, args| {
            let request_guard = frame_guard.clone();
            let result = args
                .ok_or_else(|| windows::core::Error::from(E_POINTER))
                .and_then(|args| args.Frame())
                .and_then(|frame| frame.cast::<ICoreWebView2Frame3>())
                .and_then(|frame| {
                    frame.add_PermissionRequested(
                        &FramePermissionRequestedEventHandler::create(Box::new(move |_, event| {
                            let result = (|| {
                                let event =
                                    event.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                                // A subframe's Uri can equal the top document's Uri.
                                // Only the engine's earlier frame event identifies it.
                                event.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                                event.SetHandled(true)?;
                                event
                                    .cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                                    .SetSavesInProfile(false)?;
                                record_deny(tab, None, "subframe");
                                Ok(())
                            })();
                            if result.is_err() {
                                disable_frame_guard(controller, &request_guard);
                            }
                            result
                        })),
                        &mut 0,
                    )
                });
            if result.is_err() {
                disable_frame_guard(controller, &frame_guard);
            }
            result
        })),
        &mut token,
    )?;

    webview.add_PermissionRequested(
        &PermissionRequestedEventHandler::create(Box::new(move |sender, event| {
            let event = event.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
            if let Some(sender) = sender {
                on_request(controller, guarded.get(), sender, event)
            } else {
                set_default_deny(&event).map(|_| ())
            }
        })),
        &mut token,
    )?;

    webview.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_, event| {
            let Some(event) = event else { return Ok(()) };
            let mut nav_id = 0;
            let mut cancelled = BOOL(0);
            event.NavigationId(&mut nav_id)?;
            event.Cancel(&mut cancelled)?;
            let pending = with_probe(|state| {
                if !controller.is_current(state) {
                    return Vec::new();
                }
                if cancelled.as_bool() {
                    return state.permissions.cancel_tab(tab);
                }
                let pending = state.permissions.forget_tab(tab);
                state
                    .permissions
                    .documents
                    .insert(tab, Document { nav_id, url: None });
                pending
            })
            .unwrap_or_default();
            deny_all(pending, "navigation");
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_ContentLoading(
        &ContentLoadingEventHandler::create(Box::new(move |sender, event| {
            let Some((sender, event)) = sender.zip(event) else {
                return Ok(());
            };
            let mut nav_id = 0;
            let mut error = BOOL(0);
            event.NavigationId(&mut nav_id)?;
            event.IsErrorPage(&mut error)?;
            let url = source(&sender)?;
            with_probe(|state| {
                if controller.is_current(state) && !error.as_bool() {
                    if let Some(document) = state.permissions.documents.get_mut(&tab) {
                        if document.nav_id == nav_id {
                            document.url = Some(url);
                        }
                    }
                }
            });
            Ok(())
        })),
        &mut token,
    )?;

    webview.add_SourceChanged(
        &SourceChangedEventHandler::create(Box::new(move |sender, event| {
            let Some((sender, event)) = sender.zip(event) else {
                return Ok(());
            };
            let mut is_new = BOOL(0);
            event.IsNewDocument(&mut is_new)?;
            if is_new.as_bool() {
                return Ok(());
            }
            let url = source(&sender)?;
            let pending = with_probe(|state| {
                if controller.is_current(state) {
                    if let Some(document) = state.permissions.documents.get_mut(&tab) {
                        if document.url.as_ref().is_some_and(|old| old != &url) {
                            document.url = Some(url);
                            return state.permissions.take_where(|p| p.prompt.tab_id == tab);
                        }
                    }
                }
                Vec::new()
            })
            .unwrap_or_default();
            deny_all(pending, "address_changed");
            Ok(())
        })),
        &mut token,
    )
}

fn disable_frame_guard(controller: Controller, guarded: &Cell<bool>) {
    guarded.set(false);
    let pending = with_probe(|state| {
        if controller.is_current(state) {
            state.permissions.forget_tab(controller.tab)
        } else {
            Vec::new()
        }
    })
    .unwrap_or_default();
    deny_all(pending, "frame_hook_failed");
}

pub(super) fn audit_profile(
    webview: &ICoreWebView2,
    done: impl FnOnce(windows::core::Result<()>) + 'static,
) {
    type Done = Box<dyn FnOnce(windows::core::Result<()>)>;
    type Finish = Rc<RefCell<Option<Done>>>;

    fn finish(done: &Finish, status: windows::core::Result<()>) {
        let callback = done.borrow_mut().take();
        if let Some(done) = callback {
            done(status);
        }
    }

    unsafe fn list(profile: &ICoreWebView2Profile4, done: &Finish, verify: bool) {
        let profile_for_callback = profile.clone();
        let callback = done.clone();
        if let Err(err) = profile.GetNonDefaultPermissionSettings(
            &GetNonDefaultPermissionSettingsCompletedHandler::create(Box::new(
                move |status, values| {
                    let rules = status.and_then(|()| {
                        let values = values.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                        let mut count = 0;
                        values.Count(&mut count)?;
                        (0..count)
                            .map(|index| {
                                let rule = values.GetValueAtIndex(index)?;
                                let mut kind = Default::default();
                                let mut origin = PWSTR::null();
                                rule.PermissionKind(&mut kind)?;
                                rule.PermissionOrigin(&mut origin)?;
                                Ok((kind, HSTRING::from(take_pwstr(origin))))
                            })
                            .collect::<windows::core::Result<Vec<_>>>()
                    });
                    match rules {
                        Ok(rules) if rules.is_empty() => finish(&callback, Ok(())),
                        Ok(_) if verify => {
                            finish(&callback, Err(windows::core::Error::from(E_FAIL)))
                        }
                        Ok(rules) => {
                            with_probe(|state| {
                                state.permissions.record(json!({
                                    "event": "old_engine_rules", "count": rules.len(),
                                }))
                            });
                            clear(
                                profile_for_callback.clone(),
                                rules.into_iter(),
                                callback.clone(),
                            );
                        }
                        Err(err) => finish(&callback, Err(err)),
                    }
                    Ok(())
                },
            )),
        ) {
            finish(done, Err(err));
        }
    }

    unsafe fn clear(
        profile: ICoreWebView2Profile4,
        mut rules: std::vec::IntoIter<(COREWEBVIEW2_PERMISSION_KIND, HSTRING)>,
        done: Finish,
    ) {
        let Some((kind, origin)) = rules.next() else {
            list(&profile, &done, true);
            return;
        };
        let continuation = profile.clone();
        let callback = done.clone();
        let mut rules = Some(rules);
        if let Err(err) = profile.SetPermissionState(
            kind,
            &origin,
            COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
            &SetPermissionStateCompletedHandler::create(Box::new(move |status| {
                match status {
                    Ok(()) => {
                        if let Some(rules) = rules.take() {
                            clear(continuation.clone(), rules, callback.clone());
                        }
                    }
                    Err(err) => finish(&callback, Err(err)),
                }
                Ok(())
            })),
        ) {
            finish(&done, Err(err));
        }
    }

    let done: Finish = Rc::new(RefCell::new(Some(Box::new(done))));
    unsafe {
        match webview
            .cast::<ICoreWebView2_13>()
            .and_then(|wv| wv.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile4>())
        {
            Ok(profile) => list(&profile, &done, false),
            Err(err) => finish(&done, Err(err)),
        }
    }
}

const ACTIONS: [(PermissionAnswer, &str); 3] = [
    (PermissionAnswer::Once, "允许本次"),
    (PermissionAnswer::AllowSite, "允许该站点"),
    (PermissionAnswer::DenySite, "拒绝"),
];
const LINE_HEIGHT: f64 = 23.0;
const ACTION_HEIGHT: f64 = 30.0;
const POPUP_PAD: f64 = 8.0;

pub(super) struct Popup {
    pub(super) hwnd: HWND,
    prompt_id: i32,
    lines: Vec<String>,
    scale: f64,
    size: [i32; 2],
    pos: [i32; 2],
    last_dark: bool,
    pressed: Option<usize>,
}

impl Popup {
    fn action_rect(&self, row: usize) -> RECT {
        let top = POPUP_PAD + self.lines.len() as f64 * LINE_HEIGHT + row as f64 * ACTION_HEIGHT;
        RECT {
            left: (POPUP_PAD * self.scale).round() as i32,
            top: (top * self.scale).round() as i32,
            right: self.size[0] - (POPUP_PAD * self.scale).round() as i32,
            bottom: ((top + ACTION_HEIGHT) * self.scale).round() as i32,
        }
    }

    fn action_at(&self, point: LPARAM) -> Option<usize> {
        let x = point.0 as i16 as i32;
        let y = (point.0 >> 16) as i16 as i32;
        (0..ACTIONS.len()).find(|&row| {
            let rect = self.action_rect(row);
            (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
        })
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let accepted = with_probe(|state| {
                let popup = state
                    .permission_popup
                    .as_mut()
                    .filter(|popup| popup.hwnd == hwnd)?;
                let row = popup.action_at(lp);
                if msg == WM_LBUTTONDOWN {
                    popup.pressed = row;
                    return None;
                }
                let pressed = popup.pressed.take();
                let row = row.filter(|row| Some(*row) == pressed)?;
                state
                    .outcomes
                    .push_back(WebViewOutcome::SitePermissionClicked {
                        id: popup.prompt_id,
                        answer: ACTIONS[row].0,
                    });
                auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                Some(())
            })
            .flatten()
            .is_some();
            if accepted {
                let _ = ShowWindow(hwnd, SW_HIDE);
            } else {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            with_probe(|state| {
                let Some(popup) = state.permission_popup.as_ref().filter(|p| p.hwnd == hwnd) else {
                    return;
                };
                let w = popup.size[0];
                let h = popup.size[1];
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

                let dark = auto_ui_runtime::ui::style::theme::dark_mode();
                let (bg, fg, action_bg) = if dark {
                    (0x00251f1c, 0x00f4f1ee, 0x003a312d)
                } else {
                    (0x00ffffff, 0x00241e1b, 0x00f5efe9)
                };
                let bg = CreateSolidBrush(COLORREF(bg));
                let action_bg = CreateSolidBrush(COLORREF(action_bg));
                let rect = RECT {
                    left: 0,
                    top: 0,
                    right: popup.size[0],
                    bottom: popup.size[1],
                };
                FillRect(target_dc, &rect, bg);
                let font = CreateFontW(
                    -((13.0 * popup.scale).round() as i32).max(11),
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
                    windows::core::w!("Microsoft YaHei UI"),
                );
                let old_font = SelectObject(target_dc, HGDIOBJ(font.0));
                let _ = SetBkMode(target_dc, TRANSPARENT);
                let _ = SetTextColor(target_dc, COLORREF(fg));
                let draw = |label: &str, mut rect: RECT| {
                    let mut label: Vec<u16> = label.encode_utf16().collect();
                    use windows::Win32::Graphics::Gdi::DT_NOPREFIX;
                    let _ = DrawTextW(
                        target_dc,
                        &mut label,
                        &mut rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                };
                let side_pad = (16.0 * popup.scale).round() as i32;
                for (row, line) in popup.lines.iter().enumerate() {
                    draw(
                        line,
                        RECT {
                            left: side_pad,
                            top: ((POPUP_PAD + row as f64 * LINE_HEIGHT) * popup.scale).round()
                                as i32,
                            right: rect.right - side_pad,
                            bottom: ((POPUP_PAD + (row + 1) as f64 * LINE_HEIGHT) * popup.scale)
                                .round() as i32,
                        },
                    );
                }
                for (row, (_, label)) in ACTIONS.iter().enumerate() {
                    let mut row_rect = popup.action_rect(row);
                    row_rect.bottom -= 2;
                    FillRect(target_dc, &row_rect, action_bg);
                    row_rect.left = side_pad;
                    draw(label, row_rect);
                }
                let _ = SelectObject(target_dc, old_font);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteObject(HGDIOBJ(bg.0));
                let _ = DeleteObject(HGDIOBJ(action_bg.0));

                if let Some(prev_bmp) = old_bmp {
                    let _ = BitBlt(hdc, 0, 0, w, h, Some(target_dc), 0, 0, SRCCOPY);
                    let _ = SelectObject(target_dc, prev_bmp);
                    if let Some(bmp) = mem_bmp {
                        let _ = DeleteObject(HGDIOBJ(bmp.0));
                    }
                    let _ = DeleteDC(target_dc);
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) fn sync_popup(
    hwnd: HWND,
    layout: &WebViewLayout,
    scale: f64,
    client_w: i32,
    web: &RECT,
) {
    static CLASS: std::sync::Once = std::sync::Once::new();
    let prompt = with_probe(|state| state.permissions.prompt().cloned()).flatten();
    let visible = layout.active_is_webview
        && !layout.open_menu
        && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
    let existing = with_probe(|state| state.permission_popup.as_ref().map(|p| p.hwnd)).flatten();
    let Some(prompt) = prompt.filter(|prompt| visible && prompt.tab_id == layout.active_tab_id)
    else {
        if let Some(popup) = with_probe(|state| state.permission_popup.take()).flatten() {
            let _ = unsafe { DestroyWindow(popup.hwnd) };
        }
        return;
    };
    let Some(popup) = existing.or_else(|| {
        create_owned_popup(
            hwnd,
            &CLASS,
            "AutoScapeSitePermissionPopup",
            "AutoScapeSitePermission",
            popup_proc,
        )
    }) else {
        return;
    };
    let width = ((368.0 * scale).round() as i32).min((client_w - 16).max(1));
    let columns = ((width as f64 / scale - 34.0) / 12.0).floor().max(1.0) as usize;
    let mut lines = vec![format!("请求使用{}", prompt.key.kind.label())];
    // Origin serialization is ASCII (IDNA for DNS names). Wrap it without
    // ellipses so the host, scheme and effective port remain inspectable.
    lines.extend(
        prompt
            .key
            .origin
            .as_bytes()
            .chunks(columns)
            .map(|part| String::from_utf8_lossy(part).into_owned()),
    );
    let height = ((POPUP_PAD * 2.0
        + lines.len() as f64 * LINE_HEIGHT
        + ACTIONS.len() as f64 * ACTION_HEIGHT)
        * scale)
        .round() as i32;
    let mut pos = POINT {
        x: (client_w - width - 12).max(0),
        y: web.top + (8.0 * scale).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pos);
    }
    let already_visible = unsafe { IsWindowVisible(popup).as_bool() };
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    let needs_update = with_probe(|state| {
        let unchanged = already_visible
            && state.permission_popup.as_ref().is_some_and(|p| {
                p.hwnd == popup
                    && p.prompt_id == prompt.id
                    && p.lines == lines
                    && p.size == [width, height]
                    && p.pos == [pos.x, pos.y]
                    && p.last_dark == dark
                    && (p.scale - scale).abs() < 0.001
            });
        let pressed = state
            .permission_popup
            .as_ref()
            .filter(|p| p.prompt_id == prompt.id)
            .and_then(|p| p.pressed);
        state.permission_popup = Some(Popup {
            hwnd: popup,
            prompt_id: prompt.id,
            lines,
            scale,
            size: [width, height],
            pos: [pos.x, pos.y],
            last_dark: dark,
            pressed,
        });
        !unchanged
    })
    .unwrap_or(true);
    if needs_update {
        unsafe {
            let _ = SetWindowPos(
                popup,
                Some(HWND_TOP),
                pos.x,
                pos.y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(popup), None, false);
        }
    }
}
