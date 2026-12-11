//! 설정 창 (HTML 폼을 WebView2 로 표시)

use std::cell::RefCell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, GetStockObject, MonitorFromPoint, MonitorFromWindow, HBRUSH, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, WHITE_BRUSH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app, desktop, i18n, settings, util, wall, web};

const CLASS: PCWSTR = w!("DashWallSettings");

/// 설정 페이지. `__DATA__` 에 설정 JSON, `__L10N__` 에 화면 문구(settings.* 키)가 들어간다.
const HTML: &str = include_str!("settings.html");

/// 페이지 기준 창 너비 (CSS 픽셀). 높이는 페이지가 내용에 맞춰 알려 준다.
const WIDTH: f64 = 900.0;
/// 높이를 알려 주기 전 예상값
const HEIGHT: f64 = 660.0;
/// 페이지가 늦어도 창은 보이게
const TIMER_SHOW: usize = 1;

struct SettingsWindow {
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
    saved: bool,
}

thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
}

pub fn register() {
    let white = unsafe { HBRUSH(GetStockObject(WHITE_BRUSH).0) };
    util::register_class(CLASS, Some(wndproc), white);
}

pub fn show() {
    if let Some(hwnd) = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.hwnd)) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    // 커서가 있는 모니터에 만들어야 그 모니터의 DPI 로 시작한다. 크기를 맞춘 뒤 보여 준다.
    let work = unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        monitor_work_area(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY))
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            &HSTRING::from(t!("settings.window_title")),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            work.left,
            work.top,
            100,
            100,
            None,
            None,
            Some(util::instance()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    WINDOW.with(|w| *w.borrow_mut() = Some(SettingsWindow { hwnd, controller: None, saved: false }));
    let scale = util::scale(Some(hwnd));
    set_client_size(hwnd, (WIDTH * scale) as i32, (HEIGHT * scale) as i32, true);
    unsafe {
        SetTimer(Some(hwnd), TIMER_SHOW, 3000, None);
    }
    web::create_controller(hwnd, move |c| on_controller(hwnd, c));
}

pub fn close() {
    if let Some(hwnd) = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.hwnd)) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn on_controller(hwnd: HWND, controller: Option<ICoreWebView2Controller>) {
    let Some(controller) = controller else {
        app::report_error(t!("error.webview_init"));
        return;
    };
    if !WINDOW.with(|w| w.borrow().as_ref().is_some_and(|w| w.hwnd == hwnd)) {
        web::close(&controller);
        return;
    }
    let Ok(webview) = (unsafe { controller.CoreWebView2() }) else { return };
    web::set_background(&controller, 0xfa, 0xfa, 0xfa);
    web::lock_down(&webview);
    web::block_new_windows(&webview);
    let wv = webview.clone();
    web::on_message(&webview, move |m| on_message(hwnd, &wv, &m));
    web::fit(&controller, hwnd);
    unsafe {
        let _ = controller.SetIsVisible(true);
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }

    let mut data = serde_json::to_value(settings::get()).unwrap_or_default();
    data["Autostart"] = settings::autostart_enabled().into();
    data["Version"] = env!("CARGO_PKG_VERSION").into();
    data["Languages"] =
        i18n::languages().iter().map(|(code, name)| serde_json::json!({ "Code": code, "Name": name })).collect();
    let names = desktop::friendly_names();
    let detected: Vec<serde_json::Value> = desktop::monitors()
        .iter()
        .map(|m| {
            let name = names.iter().find(|(id, _)| *id == m.id).map(|(_, n)| n.as_str()).unwrap_or_default();
            serde_json::json!({
                "Id": m.id,
                "Primary": m.primary,
                "Name": name,
                "X": m.rect.left,
                "Y": m.rect.top,
                "Width": m.width(),
                "Height": m.height(),
                "Scale": desktop::scale_percent(m),
            })
        })
        .collect();
    data["Detected"] = detected.into();
    let html = HTML
        .replace("__LANG__", i18n::lang())
        .replace("__L10N__", &web::json_for_script(&i18n::page_strings("settings.")))
        .replace("__DATA__", &web::json_for_script(&data));
    web::navigate_to_string(&webview, &html);

    WINDOW.with(|w| {
        if let Some(w) = w.borrow_mut().as_mut() {
            w.controller = Some(controller);
        }
    });
}

fn on_message(hwnd: HWND, webview: &ICoreWebView2, message: &str) {
    let Ok(m) = serde_json::from_str::<serde_json::Value>(message) else { return };
    match m["cmd"].as_str().unwrap_or_default() {
        "save" => {
            let Ok(mut s) = serde_json::from_value::<settings::Settings>(m["data"].clone()) else { return };
            let Some(url) = settings::normalize_url(&s.url) else {
                let msg = t!("error.invalid_url");
                web::post_json(webview, &serde_json::json!({ "error": msg, "field": "url" }).to_string());
                return;
            };
            s.url = url;
            for mon in &mut s.monitors {
                let u = mon.url.trim();
                if u.is_empty() {
                    continue;
                }
                let Some(u) = settings::normalize_url(u) else {
                    let msg = t!("error.invalid_monitor_url", url = u);
                    web::post_json(webview, &serde_json::json!({ "error": msg, "monitor": mon.id }).to_string());
                    return;
                };
                mon.url = u;
            }
            if let Err(e) = settings::save(s) {
                web::post_json(webview, &serde_json::json!({ "error": t!("error.save_failed", e = e) }).to_string());
                return;
            }
            settings::set_autostart(m["autostart"].as_bool().unwrap_or(false));
            WINDOW.with(|w| {
                if let Some(w) = w.borrow_mut().as_mut() {
                    w.saved = true;
                }
            });
            close_later(hwnd);
        }
        "cancel" => close_later(hwnd),
        "previews" => {
            // 모니터 배치도에 넣을 배경화면 미리보기. 모니터마다 {preview: Id, src: data URL | null} 로 하나씩 보낸다.
            let ids: Vec<&str> = m["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
            // 캡처해 둔 것이 있으면 그것부터 바로 보내고, 지금 화면을 새로 캡처해 되면 한 번 더 보낸다.
            let send = |wv: &ICoreWebView2, id: &str, jpeg: Option<&[u8]>| {
                let src = jpeg.map(|j| format!("data:image/jpeg;base64,{}", util::base64(j)));
                web::post_json(wv, &serde_json::json!({ "preview": id, "src": src }).to_string());
            };
            for mon in desktop::monitors().into_iter().filter(|x| ids.contains(&x.id.as_str())) {
                let cached = wall::cached_shot(&mon.rect);
                if let Some(j) = &cached {
                    send(webview, &mon.id, Some(j));
                }
                let wv = webview.clone();
                wall::capture(&mon.rect, move |jpeg| {
                    // 캡처하는 사이에 설정 창이 닫혔으면 버린다
                    if !WINDOW.with(|w| w.borrow().as_ref().is_some_and(|w| w.hwnd == hwnd)) {
                        return;
                    }
                    match jpeg {
                        Some(j) => send(&wv, &mon.id, Some(&j)),
                        // 캡처해 둔 것을 이미 보냈으면 실패는 알리지 않는다 (페이지가 다시 요청하지 않도록)
                        None if cached.is_none() => send(&wv, &mon.id, None),
                        None => {}
                    }
                });
            }
        }
        "size" => {
            // 페이지 내용 높이 (물리 픽셀). 너비는 그대로, 처음 한 번은 화면 가운데에 놓고 보여 준다.
            let Some(height) = m["height"].as_i64() else { return };
            let mut client = RECT::default();
            let visible = unsafe {
                let _ = GetClientRect(hwnd, &mut client);
                IsWindowVisible(hwnd).as_bool()
            };
            set_client_size(hwnd, client.right, height.clamp(100, 10_000) as i32, !visible);
            if !visible {
                reveal(hwnd);
            }
        }
        _ => {}
    }
}

fn monitor_work_area(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

/// 클라이언트 영역을 w×h (물리 픽셀)로. 창이 있는 모니터의 작업 영역을 넘지 않게 줄이고 안으로 밀어 넣는다.
fn set_client_size(hwnd: HWND, w: i32, h: i32, center: bool) {
    let (mut wr, mut cr) = (RECT::default(), RECT::default());
    unsafe {
        let _ = GetWindowRect(hwnd, &mut wr);
        let _ = GetClientRect(hwnd, &mut cr);
    }
    let work = monitor_work_area(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    let w = (w + (wr.right - wr.left) - cr.right).min(ww);
    let h = (h + (wr.bottom - wr.top) - cr.bottom).min(wh);
    let (x, y) = if center {
        (work.left + (ww - w) / 2, work.top + (wh - h) / 2)
    } else {
        (wr.left.clamp(work.left, work.right - w), wr.top.clamp(work.top, work.bottom - h))
    };
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn reveal(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_SHOW);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// WebView2 이벤트 처리 중에 창(과 WebView2)을 없애지 않도록 메시지로 미룬다
fn close_later(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            if let Some(c) = WINDOW.with(|w| w.borrow().as_ref().and_then(|w| w.controller.clone())) {
                web::fit(&c, hwnd);
            }
        }
        WM_TIMER if wparam.0 == TIMER_SHOW => {
            reveal(hwnd);
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            return LRESULT(0);
        }
        WM_DESTROY => {
            let window = WINDOW.with(|w| w.borrow_mut().take());
            if let Some(window) = window {
                if let Some(c) = &window.controller {
                    web::close(c);
                }
                app::after_settings(window.saved);
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
