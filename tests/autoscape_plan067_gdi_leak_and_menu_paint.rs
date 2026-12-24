#![cfg(windows)]

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

#[link(name = "user32")]
extern "system" {
    fn GetGuiResources(hprocess: *mut core::ffi::c_void, uiflags: u32) -> u32;
    fn GetUpdateRect(hwnd: *mut core::ffi::c_void, lprect: *mut RECT, berase: i32) -> i32;
    fn GetWindowDC(hwnd: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn ReleaseDC(hwnd: *mut core::ffi::c_void, hdc: *mut core::ffi::c_void) -> i32;
    fn PrintWindow(hwnd: *mut core::ffi::c_void, hdcblt: *mut core::ffi::c_void, nflags: u32)
        -> i32;
}

const GR_GDIOBJECTS: u32 = 0;
const GR_USEROBJECTS: u32 = 1;
const PW_RENDERFULLCONTENT: u32 = 2;

struct LoopbackHttp {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for LoopbackHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn spawn_http() -> LoopbackHttp {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    let handle = thread::spawn(move || {
        for incoming in listener.incoming() {
            if stop_bg.load(Ordering::Acquire) {
                break;
            }
            let Ok(mut stream) = incoming else {
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let body = "<html><title>Plan067</title><body style=\"background:#336699\">ok</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    LoopbackHttp {
        port,
        stop,
        handle: Some(handle),
    }
}

fn find_menu_popup_for_pid(target_pid: u32) -> Option<HWND> {
    struct Search {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp.0 as *mut Search);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != s.pid {
            return BOOL(1);
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "AutoScapeMenu" {
            s.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search = Search {
        pid: target_pid,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

fn count_non_white_pixels_via_print_window(menu_hwnd: HWND) -> usize {
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(menu_hwnd, &mut rc) }.is_err() {
        return 0;
    }
    let w = (rc.right - rc.left).max(0);
    let h = (rc.bottom - rc.top).max(0);
    if w == 0 || h == 0 {
        return 0;
    }
    unsafe {
        let hdc_raw = GetWindowDC(menu_hwnd.0);
        if hdc_raw.is_null() {
            return 0;
        }
        let hdc = windows::Win32::Graphics::Gdi::HDC(hdc_raw);
        let mem_dc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        let ok = PrintWindow(menu_hwnd.0, mem_dc.0, PW_RENDERFULLCONTENT);
        assert_ne!(ok, 0, "PrintWindow(PW_RENDERFULLCONTENT) failed");

        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            h as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(menu_hwnd.0, hdc_raw);
        assert_eq!(lines, h, "GetDIBits did not return all scanlines");

        pixels
            .chunks_exact(4)
            .filter(|px| !(px[0] == 255 && px[1] == 255 && px[2] == 255))
            .count()
    }
}

#[test]
fn plan067_no_gdi_or_user_handle_leak_and_menu_paints_text() {
    let _win_guard = common::real_window_lock();
    let http = spawn_http();
    let url = format!("http://127.0.0.1:{}/", http.port);
    let tmp = tempfile::tempdir().expect("tempdir");
    let ev_path = tmp.path().join("ev.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let script = format!("1:open:{url},3:wvwait:Plan067,20:menu");

    let mut child = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--config-home")
        .arg(tmp.path().join("cfg"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("6000")
        .arg("--min-frames")
        .arg("50")
        .current_dir(tmp.path())
        .spawn()
        .expect("spawn auto-scape");

    let proc_handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, child.id()) }
        .expect("OpenProcess");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut menu_hwnd = None;
    while Instant::now() < deadline {
        if let Some(hwnd) = find_menu_popup_for_pid(child.id()) {
            menu_hwnd = Some(hwnd);
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            unsafe {
                let _ = CloseHandle(proc_handle);
            }
            panic!("auto-scape exited early with {status}");
        }
        thread::sleep(Duration::from_millis(25));
    }

    let result = (|| {
        let menu_hwnd = menu_hwnd.expect("AutoScapeMenu did not appear within 10s");

        let gdi1 = unsafe { GetGuiResources(proc_handle.0, GR_GDIOBJECTS) };
        let user1 = unsafe { GetGuiResources(proc_handle.0, GR_USEROBJECTS) };

        let mut update_rc = RECT::default();
        let has_update = unsafe { GetUpdateRect(menu_hwnd.0, &mut update_rc, 0) };
        assert_eq!(
            has_update, 0,
            "AutoScapeMenu must be painted synchronously by UpdateWindow (got dirty rect {update_rc:?})"
        );

        let non_white = count_non_white_pixels_via_print_window(menu_hwnd);
        assert!(
            non_white > 5000,
            "AutoScapeMenu must render visible text/border pixels (non_white={non_white})"
        );

        thread::sleep(Duration::from_millis(1500));

        let gdi2 = unsafe { GetGuiResources(proc_handle.0, GR_GDIOBJECTS) };
        let user2 = unsafe { GetGuiResources(proc_handle.0, GR_USEROBJECTS) };
        eprintln!(
            "plan067: non_white={non_white} gdi={gdi1}->{gdi2} user={user1}->{user2}"
        );
        assert!(
            gdi2 < 200,
            "GDI handle count unexpectedly high: {gdi1} -> {gdi2}"
        );
        assert!(
            gdi2.saturating_sub(gdi1) <= 16,
            "GDI handle leak detected over 1.5s: {gdi1} -> {gdi2}"
        );
        assert!(
            user2.saturating_sub(user1) <= 10,
            "USER handle leak detected over 1.5s: {user1} -> {user2}"
        );
    })();

    let _ = child.kill();
    let _ = child.wait();
    unsafe {
        let _ = CloseHandle(proc_handle);
    }
    if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| result)) {
        std::panic::resume_unwind(err);
    }
}
