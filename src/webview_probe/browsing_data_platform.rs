//! Windows side of the browsing-data panel (PLAN-019).
//!
//! The engine is asked for facts and the host applies the scope rules from
//! `browsing_data`: cookies are enumerated per host and only host-only ones are
//! deleted, storage is cleared for one exact origin, and the disk cache is a
//! profile-wide operation of its own. Every call is asynchronous; the panel
//! only reads outcomes, never cookie values or storage contents.

use crate::browsing_data::{
    CategoryResult, ClearReport, ClearRequest, DataKind, Outcome, SiteScope,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler,
    GetCookiesCompletedHandler,
};
use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};

/// One job at a time: a second confirmation waits for the first to report.
#[derive(Default)]
pub(crate) struct BrowsingData {
    queue: VecDeque<ClearRequest>,
    active: Option<ClearRequest>,
    generation: u64,
    /// The newest report the shell shows.
    report: Option<ClearReport>,
    /// The report id already handed to the shell.
    delivered: Option<i32>,
    events: VecDeque<serde_json::Value>,
}

impl BrowsingData {
    pub(crate) fn evidence(&self) -> &VecDeque<serde_json::Value> {
        &self.events
    }

    pub(crate) fn report(&self) -> Option<&ClearReport> {
        self.report.as_ref()
    }

    /// The newest report, once: asking again for the same id returns nothing.
    pub(crate) fn take_new_report(&mut self) -> Option<ClearReport> {
        let report = self.report.as_ref()?;
        if self.delivered == Some(report.id) {
            return None;
        }
        self.delivered = Some(report.id);
        Some(report.clone())
    }

    fn record(&mut self, entry: serde_json::Value) {
        if self.events.len() == 64 {
            self.events.pop_front();
        }
        self.events.push_back(entry);
    }

    pub(crate) fn forget_all(&mut self) {
        self.queue.clear();
        self.active = None;
        self.generation += 1;
    }
}

pub(super) fn request(request: ClearRequest, webview: &ICoreWebView2) -> bool {
    let accepted = with_probe(|state| {
        // A site request must name a site and at least one site-scoped kind; the
        // profile cache is a separate operation with no site.
        let site_ok = !request.kinds.is_empty()
            && request.kinds.iter().all(|kind| crate::browsing_data::site_kinds().contains(kind));
        let cache_ok = request.kinds == [DataKind::DiskCache];
        if !(site_ok || cache_ok) {
            return false;
        }
        state.browsing_data.queue.push_back(request);
        true
    })
    .unwrap_or(false);
    if accepted {
        drive(webview);
    }
    accepted
}

/// Runs the next queued job, if any. Called on the UI thread.
pub(super) fn drive(webview: &ICoreWebView2) {
    let next = with_probe(|state| {
        if state.browsing_data.active.is_some() {
            return None;
        }
        let request = state.browsing_data.queue.pop_front()?;
        state.browsing_data.active = Some(request.clone());
        state.browsing_data.generation += 1;
        Some((request, state.browsing_data.generation))
    })
    .flatten();
    let Some((request, generation)) = next else { return };

    // Only one kind is carried per request, so the report is per category.
    let kind = request.kinds[0];
    if kind == DataKind::DiskCache {
        clear_disk_cache(webview, generation, request);
    } else if kind == DataKind::Cookies {
        clear_own_cookies(webview, generation, request);
    } else {
        clear_site_storage(webview, generation, request);
    }
}

fn finish(generation: u64, request: ClearRequest, result: CategoryResult) {
    with_probe(|state| {
        if state.browsing_data.generation != generation {
            // The panel was closed or the environment retired: the answer no
            // longer belongs to what is shown.
            return;
        }
        state.browsing_data.record(serde_json::json!({
            "event": "cleared",
            "request_id": request.id,
            "kind": request.kinds[0],
            "scope": request.scope,
            "outcome": result.outcome,
            "removed": result.removed,
            "kept": result.kept,
        }));
        let report = ClearReport { id: request.id, scope: request.scope.clone(), results: vec![result] };
        state.browsing_data.report = Some(report);
        state.browsing_data.active = None;
    });
}

fn failed(generation: u64, request: ClearRequest, reason: impl Into<String>) {
    let kind = request.kinds[0];
    finish(
        generation,
        request,
        CategoryResult { kind, outcome: Outcome::Failed, removed: 0, kept: 0, reason: reason.into() },
    );
}

/// Host and scheme of the site, as the cookie manager needs a URI.
fn site_uri(site: &SiteScope) -> String {
    format!("{}://{}/", site.scheme, site.host)
}

unsafe fn cookie_text(_cookie: &ICoreWebView2Cookie, get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut value = PWSTR::null();
    if get(&mut value).is_err() {
        return String::new();
    }
    take_pwstr(value)
}

/// Deletes only the cookies this host has to itself; a cookie on a shared
/// parent domain is counted and reported, never removed.
fn clear_own_cookies(webview: &ICoreWebView2, generation: u64, request: ClearRequest) {
    let Ok(manager) = (unsafe { webview.cast::<ICoreWebView2_2>().and_then(|wv| wv.CookieManager()) }) else {
        return failed(generation, request, "WebView2 版本不支持 Cookie 管理");
    };
    let Some(site) = request.scope.site().cloned() else {
        return failed(generation, request, "Cookie 清除需要站点范围");
    };
    let uri = HSTRING::from(site_uri(&site));
    let done = Rc::new(RefCell::new(Some((generation, request.clone(), manager.clone()))));
    let sink = done.clone();
    let handler = GetCookiesCompletedHandler::create(Box::new(move |status, list| {
        let Some((generation, request, manager)) = sink.borrow_mut().take() else { return Ok(()) };
        if let Err(error) = status {
            failed(generation, request, format!("读取 Cookie 失败：{error}"));
            return Ok(());
        }
        let Some(list) = list else {
            failed(generation, request, "没有返回 Cookie 列表");
            return Ok(());
        };
        let mut count = 0u32;
        if unsafe { list.Count(&mut count) }.is_err() {
            failed(generation, request, "无法统计 Cookie");
            return Ok(());
        }
        let (mut removed, mut kept) = (0u32, 0u32);
        for index in 0..count {
            let Ok(cookie) = (unsafe { list.GetValueAtIndex(index) }) else { continue };
            let domain = unsafe { cookie_text(&cookie, |p| cookie.Domain(p)) };
            if !crate::browsing_data::cookie_is_host_only(&site.host, &domain) {
                kept += 1;
                continue;
            }
            if unsafe { manager.DeleteCookie(&cookie) }.is_ok() {
                removed += 1;
            }
        }
        let outcome = match (removed, kept) {
            (0, 0) => Outcome::Cleared,
            (0, _) => Outcome::PartiallyCleared,
            (_, 0) => Outcome::Cleared,
            (_, _) => Outcome::PartiallyCleared,
        };
        let reason = if kept > 0 {
            format!("{kept} 条共享域 Cookie 已保留，可能未彻底退出该站点")
        } else {
            String::new()
        };
        finish(
            generation,
            request,
            CategoryResult { kind: DataKind::Cookies, outcome, removed, kept, reason },
        );
        Ok(())
    }));
    if let Err(error) = unsafe { manager.GetCookies(PCWSTR::from_raw(uri.as_ptr()), &handler) } {
        failed(generation, request, format!("Cookie 管理不可用：{error}"));
    }
}

/// Clears Local Storage and IndexedDB for exactly this origin through the
/// engine's Storage domain. The method and its parameters are fixed here: no
/// page or script can choose them.
fn clear_site_storage(webview: &ICoreWebView2, generation: u64, request: ClearRequest) {
    let params = HSTRING::from(
        serde_json::json!({
            "origin": request.scope.site().map(SiteScope::origin).unwrap_or_default(),
            "storageTypes": "local_storage,indexeddb",
        })
        .to_string(),
    );
    let method = HSTRING::from("Storage.clearDataForOrigin");
    let sink = Rc::new(RefCell::new(Some((generation, request.clone()))));
    let done = sink.clone();
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, json| {
        let Some((generation, request)) = done.borrow_mut().take() else { return Ok(()) };
        match status {
            Ok(()) => {
                let text = json;
                // The engine answers `{}` on success; anything else is reported
                // as the category not being confirmed rather than assumed done.
                let (outcome, reason) = if text.trim() == "{}" || text.trim().is_empty() {
                    (Outcome::Cleared, String::new())
                } else {
                    (Outcome::NotAvailable, format!("引擎未确认清除：{text}"))
                };
                finish(
                    generation,
                    request,
                    CategoryResult { kind: DataKind::SiteStorage, outcome, removed: 0, kept: 0, reason },
                );
            }
            Err(error) => failed(generation, request, format!("清除站点存储失败：{error}")),
        }
        Ok(())
    }));
    if let Err(error) = unsafe { webview.CallDevToolsProtocolMethod(PCWSTR::from_raw(method.as_ptr()), PCWSTR::from_raw(params.as_ptr()), &handler) } {
        failed(generation, request, format!("Storage 接口不可用：{error}"));
    }
}

/// Disk cache is profile-wide: `ClearBrowsingData(DISK_CACHE)` on the profile,
/// never on a site.
fn clear_disk_cache(webview: &ICoreWebView2, generation: u64, request: ClearRequest) {
    let Ok(profile) = (unsafe {
        webview
            .cast::<ICoreWebView2_13>()
            .and_then(|wv| wv.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
    }) else {
        return failed(generation, request, "WebView2 版本不支持按配置清除缓存");
    };
    let sink = Rc::new(RefCell::new(Some((generation, request.clone()))));
    let done = sink.clone();
    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |status| {
        let Some((generation, request)) = done.borrow_mut().take() else { return Ok(()) };
        match status {
            Ok(()) => finish(
                generation,
                request,
                CategoryResult {
                    kind: DataKind::DiskCache,
                    outcome: Outcome::Cleared,
                    removed: 0,
                    kept: 0,
                    reason: String::new(),
                },
            ),
            Err(error) => failed(generation, request, format!("清除网页缓存失败：{error}")),
        }
        Ok(())
    }));
    if let Err(error) = unsafe {
        profile.ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, &handler)
    } {
        failed(generation, request, format!("网页缓存清理不可用：{error}"));
    }
}

use super::with_probe;
