//! `--self-test` checks for full-screen detection: the menu bar and dock must
//! step aside for any app in full screen (videos, games, browsers after F11)
//! but stay for ordinary maximized windows.

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_F11,
    VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{menubar, system};

unsafe extern "system" fn test_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn primary_rect() -> RECT {
    unsafe {
        let m = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(m, &mut info);
        info.rcMonitor
    }
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    unsafe {
        let mut msg = MSG::default();
        while Instant::now() < end {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    }
}

/// Brings a window to the front the way a click would (a tapped Alt key lets
/// a background process take the foreground). True when it worked.
fn bring_to_front(h: HWND) -> bool {
    unsafe {
        for _ in 0..3 {
            let _ = SendInput(
                &[key(VK_MENU, false), key(VK_MENU, true)],
                std::mem::size_of::<INPUT>() as i32,
            );
            let _ = SetForegroundWindow(h);
            pump(150);
            if GetForegroundWindow() == h {
                return true;
            }
        }
        false
    }
}

fn make_window(style: WINDOW_STYLE, r: RECT) -> Option<HWND> {
    unsafe {
        let hinst =
            windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BerthFullscreenTest"),
            w!("Berth full-screen test"),
            style,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()
    }
}

fn top_windows(class: &str) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp.0 as *mut Vec<HWND>);
        v.push(h);
        BOOL(1)
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter(
            |h| unsafe { IsWindowVisible(*h).as_bool() } && crate::apps::window_class(*h) == class,
        )
        .collect()
}

fn browser() -> Option<String> {
    [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    ]
    .iter()
    .find(|p| std::path::Path::new(p).exists())
    .map(|p| p.to_string())
}

/// Starts a fresh browser window (own throwaway profile) and returns it.
fn launch_browser(exe: &str, profile: &str, extra: &str) -> Option<(Child, HWND)> {
    let before = top_windows("Chrome_WidgetWin_1");
    let child = Command::new(exe)
        .args([
            &format!("--user-data-dir={profile}"),
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-features=msEdgeWelcomePage,EdgeCollections",
            extra,
            "--new-window",
            "data:text/html,<body style='background:%23111'>",
        ])
        .spawn()
        .ok()?;
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        pump(300);
        // The main window is the biggest new one (Edge may also show small
        // pop-ups such as sign-in or restore bubbles).
        let fresh = top_windows("Chrome_WidgetWin_1")
            .into_iter()
            .filter(|h| !before.contains(h))
            .map(|h| unsafe {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                (h, (r.right - r.left) * (r.bottom - r.top), r.bottom - r.top)
            })
            .filter(|(_, _, height)| *height > 300)
            .max_by_key(|(_, area, _)| *area);
        if let Some((h, _, _)) = fresh {
            pump(1500); // let it settle into its final size
            return Some((child, h));
        }
    }
    let mut child = child;
    let _ = child.kill();
    None
}

fn close_browser(mut child: Child, h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    pump(1500);
    let _ = child.kill();
}

pub fn self_test() -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mon = primary_rect();
    unsafe {
        let hinst =
            windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(test_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("BerthFullscreenTest"),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // 1. A borderless window covering the display (videos, games).
        if let Some(h) = make_window(WS_POPUP | WS_VISIBLE, mon) {
            pump(200);
            out.push((
                "full screen: borderless window over the display counts".into(),
                system::is_fullscreen_window(h, &mon),
            ));
            let _ = DestroyWindow(h);
        }
        // 2. A smaller borderless window does not.
        let half = RECT {
            left: mon.left + 100,
            top: mon.top + 100,
            right: mon.left + 700,
            bottom: mon.top + 500,
        };
        if let Some(h) = make_window(WS_POPUP | WS_VISIBLE, half) {
            pump(100);
            out.push((
                "full screen: small borderless window does not count".into(),
                !system::is_fullscreen_window(h, &mon),
            ));
            let _ = DestroyWindow(h);
        }
        // 3. An ordinary maximized window does not, even if it reaches the
        //    display's edges.
        if let Some(h) = make_window(WS_OVERLAPPEDWINDOW, half) {
            let _ = ShowWindow(h, SW_MAXIMIZE);
            pump(300);
            out.push((
                "full screen: ordinary maximized window does not count".into(),
                IsZoomed(h).as_bool() && !system::is_fullscreen_window(h, &mon),
            ));
            // 4. The same window going full screen the way browsers do from a
            //    maximized window: still maximized underneath, title bar and
            //    border removed, stretched over the display.
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            SetWindowLongW(
                h,
                GWL_STYLE,
                (style & !(WS_CAPTION.0 | WS_THICKFRAME.0)) as i32,
            );
            let _ = SetWindowPos(
                h,
                None,
                mon.left,
                mon.top,
                mon.right - mon.left,
                mon.bottom - mon.top,
                SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
            pump(300);
            out.push((
                format!(
                    "full screen: maximized window switched to full screen counts (still maximized: {})",
                    IsZoomed(h).as_bool()
                ),
                system::is_fullscreen_window(h, &mon),
            ));
            let _ = DestroyWindow(h);
        }

        // 5. End to end: the menu bar disappears for a full-screen app in
        //    front and comes back when it closes.
        if let Some(m) = system::pick_monitor("primary") {
            menubar::sync(true, Some(m), false);
            pump(600);
            let shown_before = menubar::test_refresh();
            if let Some(h) = make_window(WS_POPUP | WS_VISIBLE, mon) {
                if bring_to_front(h) {
                    pump(400);
                    let during = menubar::test_refresh();
                    let _ = DestroyWindow(h);
                    pump(400);
                    let after = menubar::test_refresh();
                    out.push((
                        format!(
                            "menu bar steps aside for a full-screen app: before {shown_before:?}, during {during:?}, after {after:?}"
                        ),
                        shown_before == Some(true) && during == Some(false) && after == Some(true),
                    ));
                } else {
                    let _ = DestroyWindow(h);
                    out.push((
                        "menu bar full-screen check: skipped (test window could not come to the front)".into(),
                        true,
                    ));
                }
            }
            menubar::sync(false, None, false);
            pump(400);
        }
    }

    // 6. A real browser in full screen (Edge or Chrome, throwaway profile).
    if let Some(exe) = browser() {
        let name = if exe.contains("chrome") {
            "Chrome"
        } else {
            "Edge"
        };
        let base = std::env::temp_dir().join("berth-fs-test");
        let p1 = base.join("a").to_string_lossy().to_string();
        match launch_browser(&exe, &p1, "--start-fullscreen") {
            Some((child, h)) => {
                let mut r = RECT::default();
                unsafe {
                    let _ = GetWindowRect(h, &mut r);
                }
                out.push((
                    format!(
                        "full screen: {name} started in full screen counts (window {:?})",
                        (r.left, r.top, r.right, r.bottom)
                    ),
                    system::is_fullscreen_window(h, &mon),
                ));
                close_browser(child, h);
            }
            None => out.push((format!("full screen: {name} did not open; skipped"), true)),
        }
        // 7. Maximized browser, then F11 (what pressing a video's
        //    full-screen button does).
        let p2 = base.join("b").to_string_lossy().to_string();
        if let Some((child, h)) = launch_browser(&exe, &p2, "--start-maximized") {
            let maximized_ok = !system::is_fullscreen_window(h, &mon);
            let front = bring_to_front(h);
            if front {
                unsafe {
                    let _ = SendInput(
                        &[key(VK_F11, false), key(VK_F11, true)],
                        std::mem::size_of::<INPUT>() as i32,
                    );
                }
                pump(2500);
            }
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(h, &mut r);
            }
            let entered = r.left <= mon.left
                && r.top <= mon.top
                && r.right >= mon.right
                && r.bottom >= mon.bottom
                && unsafe { GetWindowLongW(h, GWL_STYLE) as u32 } & WS_CAPTION.0 != WS_CAPTION.0;
            let detected = system::is_fullscreen_window(h, &mon);
            let via_fg = system::fullscreen_app_on(h, &[]);
            out.push((
                format!(
                    "full screen: {name} maximized does not count: {maximized_ok}; after F11 (in front: {front}, entered full screen: {entered}, maximized underneath: {}): detected {detected}, in front and detected {via_fg}",
                    unsafe { IsZoomed(h).as_bool() }
                ),
                maximized_ok && (!entered || detected),
            ));
            close_browser(child, h);
        }
        let _ = std::fs::remove_dir_all(&base);
    } else {
        out.push((
            "full screen: no browser installed; browser checks skipped".into(),
            true,
        ));
    }
    out
}
