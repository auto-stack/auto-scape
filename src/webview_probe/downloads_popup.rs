//! PLAN-017 r2：网页页签上的下载快速面板原生浮层。
//!
//! WebView2 子窗口空域会遮挡 Auto 壳在同一位置绘制的下拉面板；此处沿用窗口菜单与
//! 站点权限提示的同一 owned popup 接缝，在网页之上呈现完全相同的数据与操作，并把
//! 暂停、继续、取消及「在 AutoGet 中查看」回传给宿主。

use super::*;
use crate::downloads::{progress_label, Panel, Task};
use windows::Win32::Graphics::Gdi::{DT_END_ELLIPSIS, DT_NOPREFIX, FW_SEMIBOLD};
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

const PANEL_WIDTH_DIP: f64 = 320.0;
const PANEL_TOP_DIP: f64 = 89.0;
const PANEL_RIGHT_OFFSET_DIP: f64 = 52.0;
const PANEL_EDGE_PAD_DIP: f64 = 8.0;
const INNER_PAD_DIP: f64 = 10.0;
const HEADER_HEIGHT_DIP: f64 = 26.0;
const EMPTY_HEIGHT_DIP: f64 = 28.0;
const NAME_HEIGHT_DIP: f64 = 20.0;
const DETAIL_HEIGHT_DIP: f64 = 17.0;
const BAR_HEIGHT_DIP: f64 = 4.0;
const BAR_GAP_DIP: f64 = 6.0;
const ACTION_ROW_HEIGHT_DIP: f64 = 24.0;
const ROW_GAP_DIP: f64 = 8.0;
const SEP_HEIGHT_DIP: f64 = 9.0;
const FOOTER_HEIGHT_DIP: f64 = 30.0;
const MAX_VISIBLE_TASKS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
enum HitTarget {
    Control { task_id: String, action: &'static str },
    OpenCenter,
}

#[derive(Clone, Debug)]
struct HitBox {
    rect: RECT,
    target: HitTarget,
    label: &'static str,
}

#[derive(Clone, Debug)]
struct RowLayout {
    task_id: String,
    name: String,
    detail: String,
    name_rect: RECT,
    detail_rect: RECT,
    bar_track: RECT,
    bar_fill: Option<RECT>,
    buttons: Vec<HitBox>,
}

struct Geometry {
    rows: Vec<RowLayout>,
    empty_rect: Option<RECT>,
    empty_text: String,
    sep_y: i32,
    footer: HitBox,
    hits: Vec<HitBox>,
    height: i32,
}

pub(super) struct Popup {
    pub(super) hwnd: HWND,
    panel: Panel,
    scale: f64,
    size: [i32; 2],
    pos: [i32; 2],
    narrow: bool,
    last_dark: bool,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    geom: Geometry,
}

impl Popup {
    fn hit_at(&self, lparam: LPARAM) -> Option<HitTarget> {
        let x = (lparam.0 & 0xffff) as i16 as i32;
        let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
        self.geom
            .hits
            .iter()
            .find(|hit| {
                (hit.rect.left..hit.rect.right).contains(&x)
                    && (hit.rect.top..hit.rect.bottom).contains(&y)
            })
            .map(|hit| hit.target.clone())
    }
}

fn px(dip: f64, scale: f64) -> i32 {
    (dip * scale).round() as i32
}

fn task_progress_ratio(task: &Task) -> Option<f64> {
    if task.state == "completed" {
        return Some(1.0);
    }
    let total = task.total_bytes.filter(|t| *t > 0)?;
    Some((task.bytes_written as f64 / total as f64).clamp(0.0, 1.0))
}

fn build_geometry(panel: &Panel, width: i32, scale: f64) -> Geometry {
    let pad = px(INNER_PAD_DIP, scale);
    let content_left = pad;
    let content_right = (width - pad).max(content_left + 1);
    let content_w = content_right - content_left;

    let mut y = pad + px(HEADER_HEIGHT_DIP, scale);
    let mut rows = Vec::new();
    let mut hits = Vec::new();
    let mut empty_rect = None;
    let mut empty_text = String::new();

    if !panel.error.is_empty() {
        let h = px(EMPTY_HEIGHT_DIP, scale);
        empty_rect = Some(RECT {
            left: content_left,
            top: y,
            right: content_right,
            bottom: y + h,
        });
        empty_text = panel.error.clone();
        y += h;
    } else if panel.tasks.is_empty() {
        let h = px(EMPTY_HEIGHT_DIP, scale);
        empty_rect = Some(RECT {
            left: content_left,
            top: y,
            right: content_right,
            bottom: y + h,
        });
        empty_text = String::from("还没有下载");
        y += h;
    } else {
        for task in panel.tasks.iter().take(MAX_VISIBLE_TASKS) {
            let name_h = px(NAME_HEIGHT_DIP, scale);
            let name_rect = RECT {
                left: content_left,
                top: y,
                right: content_right,
                bottom: y + name_h,
            };
            y += name_h;

            let detail_h = px(DETAIL_HEIGHT_DIP, scale);
            let detail_rect = RECT {
                left: content_left,
                top: y,
                right: content_right,
                bottom: y + detail_h,
            };
            y += detail_h + px(BAR_GAP_DIP * 0.5, scale);

            let bar_h = px(BAR_HEIGHT_DIP, scale).max(3);
            let bar_track = RECT {
                left: content_left,
                top: y,
                right: content_right,
                bottom: y + bar_h,
            };
            let bar_fill = task_progress_ratio(task).and_then(|ratio| {
                let fill_w = (content_w as f64 * ratio).round() as i32;
                (fill_w > 0).then_some(RECT {
                    left: content_left,
                    top: y,
                    right: (content_left + fill_w).min(content_right),
                    bottom: y + bar_h,
                })
            });
            y += bar_h + px(BAR_GAP_DIP, scale);

            let mut buttons = Vec::new();
            let mut specs: Vec<(&'static str, &'static str)> = Vec::new();
            if task.in_progress() {
                specs.push(("pause", "暂停"));
            }
            if task.can_resume() {
                specs.push(("resume", "继续"));
            }
            if !task.is_final() {
                specs.push(("cancel", "取消"));
            }
            if !specs.is_empty() {
                let btn_h = px(ACTION_ROW_HEIGHT_DIP - 4.0, scale).max(18);
                let btn_w = px(48.0, scale);
                let btn_gap = px(6.0, scale);
                let mut bx = content_left;
                for (action, label) in specs {
                    let rect = RECT {
                        left: bx,
                        top: y,
                        right: (bx + btn_w).min(content_right),
                        bottom: y + btn_h,
                    };
                    let hit = HitBox {
                        rect,
                        target: HitTarget::Control {
                            task_id: task.task_id.clone(),
                            action,
                        },
                        label,
                    };
                    buttons.push(hit.clone());
                    hits.push(hit);
                    bx += btn_w + btn_gap;
                }
                y += px(ACTION_ROW_HEIGHT_DIP, scale);
            }
            y += px(ROW_GAP_DIP, scale);
            rows.push(RowLayout {
                task_id: task.task_id.clone(),
                name: task.file_name(),
                detail: format!("{} · {}", task.label(), progress_label(task)),
                name_rect,
                detail_rect,
                bar_track,
                bar_fill,
                buttons,
            });
        }
    }

    let sep_h = px(SEP_HEIGHT_DIP, scale);
    let sep_y = y + sep_h / 2;
    y += sep_h;

    let footer_h = px(FOOTER_HEIGHT_DIP, scale);
    let footer = HitBox {
        rect: RECT {
            left: content_left,
            top: y,
            right: content_right,
            bottom: y + footer_h,
        },
        target: HitTarget::OpenCenter,
        label: "在 AutoGet 中查看",
    };
    hits.push(footer.clone());
    y += footer_h + pad;

    Geometry {
        rows,
        empty_rect,
        empty_text,
        sep_y,
        footer,
        hits,
        height: y,
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            let changed = with_probe(|state| {
                let popup = state
                    .downloads_popup
                    .as_mut()
                    .filter(|popup| popup.hwnd == hwnd)?;
                let next = popup.hit_at(lp);
                if popup.hovered != next {
                    popup.hovered = next;
                    return Some(true);
                }
                Some(false)
            })
            .flatten()
            .unwrap_or(false);
            if changed {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = with_probe(|state| {
                let popup = state
                    .downloads_popup
                    .as_mut()
                    .filter(|popup| popup.hwnd == hwnd)?;
                if popup.hovered.is_some() || popup.pressed.is_some() {
                    popup.hovered = None;
                    popup.pressed = None;
                    return Some(true);
                }
                Some(false)
            })
            .flatten()
            .unwrap_or(false);
            if changed {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let hide = with_probe(|state| {
                let popup = state
                    .downloads_popup
                    .as_mut()
                    .filter(|popup| popup.hwnd == hwnd)?;
                let hit = popup.hit_at(lp);
                if msg == WM_LBUTTONDOWN {
                    popup.pressed = hit;
                    return Some(false);
                }
                let pressed = popup.pressed.take();
                let target = hit.filter(|h| Some(h) == pressed.as_ref())?;
                match target {
                    HitTarget::Control { task_id, action } => {
                        state.outcomes.push_back(WebViewOutcome::DownloadControl {
                            task_id,
                            action: action.to_owned(),
                        });
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                        Some(false)
                    }
                    HitTarget::OpenCenter => {
                        state.outcomes.push_back(WebViewOutcome::DownloadOpenCenter);
                        auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                        Some(true)
                    }
                }
            })
            .flatten()
            .unwrap_or(false);
            if hide {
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
                let Some(popup) = state.downloads_popup.as_ref().filter(|p| p.hwnd == hwnd) else {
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
                paint_popup(target_dc, popup);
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

unsafe fn make_font(size_dip: f64, scale: f64, bold: bool) -> HFONT {
    let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32;
    CreateFontW(
        -((size_dip * scale).round() as i32).max(10),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        FONT_CHARSET(1), // DEFAULT_CHARSET
        FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0),
        FONT_QUALITY(5), // CLEARTYPE_QUALITY
        0,
        windows::core::w!("Microsoft YaHei UI"),
    )
}

unsafe fn draw_line(hdc: windows::Win32::Graphics::Gdi::HDC, text: &str, mut rect: RECT, ellipsis: bool) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    if ellipsis {
        flags |= DT_END_ELLIPSIS;
    }
    let _ = DrawTextW(hdc, &mut wide, &mut rect, flags);
}

unsafe fn paint_popup(hdc: windows::Win32::Graphics::Gdi::HDC, popup: &Popup) {
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    // COLORREF is 0x00BBGGRR.
    let (bg_rgb, fg_rgb, muted_rgb, hover_rgb, btn_rgb, sep_rgb, border_rgb, track_rgb, primary_rgb) =
        if dark {
            (
                0x00251f1c_u32,
                0x00f4f1ee_u32,
                0x00a89f99_u32,
                0x00453b36_u32,
                0x00362e2a_u32,
                0x00423834_u32,
                0x004a403b_u32,
                0x003a312d_u32,
                0x00f88c81_u32,
            )
        } else {
            (
                0x00ffffff_u32,
                0x00241e1b_u32,
                0x00716862_u32,
                0x00ebe3dc_u32,
                0x00f5efe9_u32,
                0x00e8e1da_u32,
                0x00d9d0c7_u32,
                0x00ece6e0_u32,
                0x00e5464f_u32,
            )
        };

    let bg = CreateSolidBrush(COLORREF(bg_rgb));
    let hover = CreateSolidBrush(COLORREF(hover_rgb));
    let btn_bg = CreateSolidBrush(COLORREF(btn_rgb));
    let sep = CreateSolidBrush(COLORREF(sep_rgb));
    let border = CreateSolidBrush(COLORREF(border_rgb));
    let track = CreateSolidBrush(COLORREF(track_rgb));
    let primary = CreateSolidBrush(COLORREF(primary_rgb));

    let full = RECT {
        left: 0,
        top: 0,
        right: popup.size[0],
        bottom: popup.size[1],
    };
    FillRect(hdc, &full, bg);
    FrameRect(hdc, &full, border);

    let title_font = make_font(14.0, popup.scale, true);
    let body_font = make_font(13.0, popup.scale, false);
    let small_font = make_font(11.5, popup.scale, false);

    let _ = SetBkMode(hdc, TRANSPARENT);
    let pad = px(INNER_PAD_DIP, popup.scale);

    // Header
    let old_font = SelectObject(hdc, HGDIOBJ(title_font.0));
    let _ = SetTextColor(hdc, COLORREF(fg_rgb));
    draw_line(
        hdc,
        "下载",
        RECT {
            left: pad,
            top: pad,
            right: popup.size[0] - pad,
            bottom: pad + px(HEADER_HEIGHT_DIP, popup.scale),
        },
        false,
    );

    if let Some(empty_rect) = popup.geom.empty_rect {
        let _ = SelectObject(hdc, HGDIOBJ(body_font.0));
        let _ = SetTextColor(hdc, COLORREF(muted_rgb));
        draw_line(hdc, &popup.geom.empty_text, empty_rect, true);
    } else {
        for row in &popup.geom.rows {
            let _ = SelectObject(hdc, HGDIOBJ(body_font.0));
            let _ = SetTextColor(hdc, COLORREF(fg_rgb));
            draw_line(hdc, &row.name, row.name_rect, true);

            let _ = SelectObject(hdc, HGDIOBJ(small_font.0));
            let _ = SetTextColor(hdc, COLORREF(muted_rgb));
            draw_line(hdc, &row.detail, row.detail_rect, true);

            FillRect(hdc, &row.bar_track, track);
            if let Some(fill) = row.bar_fill {
                FillRect(hdc, &fill, primary);
            }

            let _ = SetTextColor(hdc, COLORREF(fg_rgb));
            for btn in &row.buttons {
                let is_hot = popup.hovered.as_ref() == Some(&btn.target)
                    || popup.pressed.as_ref() == Some(&btn.target);
                FillRect(hdc, &btn.rect, if is_hot { hover } else { btn_bg });
                let mut text_rect = btn.rect;
                text_rect.left += px(8.0, popup.scale);
                draw_line(hdc, btn.label, text_rect, false);
            }
        }
    }

    // Separator
    let sep_rc = RECT {
        left: pad,
        top: popup.geom.sep_y,
        right: (popup.size[0] - pad).max(pad + 1),
        bottom: popup.geom.sep_y + 1,
    };
    FillRect(hdc, &sep_rc, sep);

    // Footer link
    let footer = &popup.geom.footer;
    let footer_hot = popup.hovered.as_ref() == Some(&footer.target)
        || popup.pressed.as_ref() == Some(&footer.target);
    if footer_hot {
        FillRect(hdc, &footer.rect, hover);
    }
    let _ = SelectObject(hdc, HGDIOBJ(body_font.0));
    let _ = SetTextColor(hdc, COLORREF(primary_rgb));
    let mut footer_text = footer.rect;
    footer_text.left += px(6.0, popup.scale);
    draw_line(hdc, footer.label, footer_text, false);

    let _ = SelectObject(hdc, old_font);
    for font in [title_font, body_font, small_font] {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
    for brush in [bg, hover, btn_bg, sep, border, track, primary] {
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

pub(super) fn sync_popup(
    hwnd: HWND,
    layout: &WebViewLayout,
    scale: f64,
    client_w: i32,
    client_h: i32,
    wv_rect: &RECT,
) {
    static CLASS: std::sync::Once = std::sync::Once::new();
    let panel = crate::downloads::platform::snapshot();
    let show = layout.active_is_webview
        && !layout.open_menu
        && panel.open
        && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };

    if !show {
        let popup_hwnd = with_probe(|state| {
            if let Some(obs) = state.report.downloads_overlay_observation.as_mut() {
                obs["popup_hwnd_visible"] = json!(false);
            }
            state.downloads_popup.as_ref().map(|p| p.hwnd)
        })
        .flatten();
        if let Some(p_hwnd) = popup_hwnd {
            if unsafe { IsWindow(Some(p_hwnd)).as_bool() && IsWindowVisible(p_hwnd).as_bool() } {
                let _ = unsafe { ShowWindow(p_hwnd, SW_HIDE) };
            }
        }
        return;
    }

    let edge = px(PANEL_EDGE_PAD_DIP, scale);
    let width = if layout.narrow {
        (client_w - edge * 2).max(1)
    } else {
        px(PANEL_WIDTH_DIP, scale).min((client_w - edge * 2).max(1))
    };
    let left_client = if layout.narrow {
        edge.min((client_w - width).max(0))
    } else {
        let preferred = client_w - width - px(PANEL_RIGHT_OFFSET_DIP, scale);
        let max_left = (client_w - width - edge).max(0);
        preferred.clamp(edge.min(max_left), max_left)
    };
    let top_client = px(PANEL_TOP_DIP, scale);
    let geom = build_geometry(&panel, width, scale);
    let max_h = (client_h - top_client - edge).max(px(80.0, scale));
    let height = geom.height.min(max_h).max(1);

    let mut pos = POINT {
        x: left_client,
        y: top_client,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pos);
    }

    let existing = with_probe(|state| {
        state
            .downloads_popup
            .as_ref()
            .filter(|p| unsafe { IsWindow(Some(p.hwnd)).as_bool() })
            .map(|p| p.hwnd)
    })
    .flatten();

    let Some(popup_hwnd) = existing.or_else(|| {
        create_owned_popup(
            hwnd,
            &CLASS,
            "AutoScapeDownloadsPopupClass",
            "AutoScapeDownloadsPanel",
            popup_proc,
        )
    }) else {
        return;
    };

    let already_visible = unsafe { IsWindowVisible(popup_hwnd).as_bool() };
    let dark = auto_ui_runtime::ui::style::theme::dark_mode();
    let needs_update = with_probe(|state| {
        let unchanged = already_visible
            && state.downloads_popup.as_ref().is_some_and(|p| {
                p.hwnd == popup_hwnd
                    && p.panel == panel
                    && p.size == [width, height]
                    && p.pos == [pos.x, pos.y]
                    && p.narrow == layout.narrow
                    && p.last_dark == dark
                    && (p.scale - scale).abs() < 0.001
            });
        let (hovered, pressed) = state
            .downloads_popup
            .as_ref()
            .filter(|p| p.hwnd == popup_hwnd)
            .map_or((None, None), |p| (p.hovered.clone(), p.pressed.clone()));
        state.downloads_popup = Some(Popup {
            hwnd: popup_hwnd,
            panel: panel.clone(),
            scale,
            size: [width, height],
            pos: [pos.x, pos.y],
            narrow: layout.narrow,
            last_dark: dark,
            hovered,
            pressed,
            geom,
        });
        !unchanged
    })
    .unwrap_or(true);

    if needs_update {
        unsafe {
            let _ = SetWindowPos(
                popup_hwnd,
                Some(HWND_TOP),
                pos.x,
                pos.y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(popup_hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(popup_hwnd), None, false);
        }
    }

    let mut owner_rect = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut owner_rect) };
    let popup_screen = [pos.x, pos.y, pos.x + width, pos.y + height];
    let owner_screen = [
        owner_rect.left,
        owner_rect.top,
        owner_rect.right,
        owner_rect.bottom,
    ];
    let inside_owner = popup_screen[0] >= owner_screen[0]
        && popup_screen[1] >= owner_screen[1]
        && popup_screen[2] <= owner_screen[2]
        && popup_screen[3] <= owner_screen[3];
    let overlaps_webview = left_client + width > wv_rect.left
        && left_client < wv_rect.right
        && top_client + height > wv_rect.top
        && top_client < wv_rect.bottom;

    with_probe(|state| {
        let rows = state
            .downloads_popup
            .as_ref()
            .map(|p| {
                p.geom
                    .rows
                    .iter()
                    .map(|row| {
                        let buttons: Vec<_> = row
                            .buttons
                            .iter()
                            .map(|btn| {
                                let action = match &btn.target {
                                    HitTarget::Control { action, .. } => *action,
                                    HitTarget::OpenCenter => "open_center",
                                };
                                json!({
                                    "action": action,
                                    "label": btn.label,
                                    "screen_rect_px": [
                                        pos.x + btn.rect.left,
                                        pos.y + btn.rect.top,
                                        pos.x + btn.rect.right,
                                        pos.y + btn.rect.bottom,
                                    ],
                                })
                            })
                            .collect();
                        json!({
                            "task_id": row.task_id,
                            "file_name": row.name,
                            "detail": row.detail,
                            "has_progress_bar": row.bar_fill.is_some(),
                            "buttons": buttons,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let footer_rect = state
            .downloads_popup
            .as_ref()
            .map(|p| {
                let r = p.geom.footer.rect;
                [pos.x + r.left, pos.y + r.top, pos.x + r.right, pos.y + r.bottom]
            })
            .unwrap_or([0; 4]);
        state.report.downloads_overlay_observation = Some(json!({
            "mechanism": "win32_owned_popup_hwnd",
            "popup_hwnd_visible": unsafe { IsWindowVisible(popup_hwnd).as_bool() },
            "narrow": layout.narrow,
            "popup_rect_screen_px": popup_screen,
            "owner_rect_screen_px": owner_screen,
            "inside_owner": inside_owner,
            "overlaps_webview": overlaps_webview,
            "row_count": rows.len(),
            "rows": rows,
            "open_center_rect_screen_px": footer_rect,
        }));
    });
}

fn find_button(popup: &Popup, what: &str) -> Option<(HWND, RECT)> {
    if !unsafe { IsWindow(Some(popup.hwnd)).as_bool() && IsWindowVisible(popup.hwnd).as_bool() } {
        return None;
    }
    if what == "visible" {
        return Some((
            popup.hwnd,
            RECT {
                left: 0,
                top: 0,
                right: popup.size[0],
                bottom: popup.size[1],
            },
        ));
    }
    if what == "center" {
        return Some((popup.hwnd, popup.geom.footer.rect));
    }
    let preferred_id = crate::downloads::platform::last_task().map(|(id, _)| id);
    let hit = popup
        .geom
        .hits
        .iter()
        .find(|hit| match &hit.target {
            HitTarget::Control { task_id, action } => {
                *action == what && preferred_id.as_deref() == Some(task_id.as_str())
            }
            HitTarget::OpenCenter => false,
        })
        .or_else(|| {
            popup.geom.hits.iter().find(|hit| {
                matches!(&hit.target, HitTarget::Control { action, .. } if *action == what)
            })
        })?;
    Some((popup.hwnd, hit.rect))
}

pub(super) fn has_target(what: &str) -> bool {
    with_probe(|state| {
        state
            .downloads_popup
            .as_ref()
            .and_then(|popup| find_button(popup, what))
            .is_some()
    })
    .unwrap_or(false)
}

pub(super) fn click_target(what: &str) -> bool {
    let target = with_probe(|state| {
        state
            .downloads_popup
            .as_ref()
            .and_then(|popup| find_button(popup, what))
    })
    .flatten();
    let Some((hwnd, rect)) = target else {
        return false;
    };
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    let lp = LPARAM((((cy as u16) as isize) << 16) | ((cx as u16) as isize));
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(1), lp);
        let _ = PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), lp);
    }
    true
}
