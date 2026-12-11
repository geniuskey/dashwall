//! 모니터 하나를 덮는 배경화면 창. WorkerW 의 자식으로 만들고 입력은 받지 않는다.

use std::cell::RefCell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app, desktop, settings, util, web};

const CLASS: PCWSTR = w!("DashWallWallpaper");
const TIMER_RELOAD: usize = 1;
const TIMER_RETRY: usize = 2;
const TIMER_LOGIN_CHECK: usize = 3;

const HIDE_SCROLLBARS: &str = r#"(() => {
  const s = document.createElement('style');
  s.textContent = '::-webkit-scrollbar{display:none!important} html,body{scrollbar-width:none!important}';
  (document.head || document.documentElement).appendChild(s);
})();"#;

struct Wall {
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
}

thread_local! {
    static WALLS: RefCell<Vec<Wall>> = const { RefCell::new(Vec::new()) };
    static LAST_MONITORS: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
}

pub fn register() {
    let black = unsafe { HBRUSH(GetStockObject(BLACK_BRUSH).0) };
    util::register_class(CLASS, Some(wndproc), black);
}

/// 모니터 구성이 그대로이고 창들이 살아 있으면 아무것도 안 하고, 아니면 다시 만든다.
pub fn refresh() {
    let monitors = desktop::monitors();
    let unchanged = LAST_MONITORS.with(|m| *m.borrow() == monitors);
    let alive = WALLS.with(|w| {
        let w = w.borrow();
        !w.is_empty() && w.iter().all(|x| unsafe { IsWindow(Some(x.hwnd)).as_bool() })
    });
    if unchanged && alive {
        return;
    }
    rebuild();
}

pub fn rebuild() {
    destroy_all();

    let s = settings::get();
    if app::is_paused() || s.url.is_empty() {
        desktop::restore_wallpaper();
        return;
    }
    let Some(host) = desktop::find_host() else {
        app::report_error("바탕화면(Progman) 창을 찾지 못했습니다. 탐색기가 실행 중인지 확인해 주세요.");
        return;
    };

    let monitors = desktop::monitors();
    LAST_MONITORS.with(|m| *m.borrow_mut() = monitors.clone());
    let count = if s.all_monitors { monitors.len() } else { 1 };
    for rect in monitors.into_iter().take(count) {
        create(host, rect, &s);
    }
}

fn create(host: HWND, rect: RECT, s: &settings::Settings) {
    let (x, y) = desktop::to_client(host, rect.left, rect.top);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            CLASS,
            PCWSTR::null(),
            // WS_DISABLED: 이 창과 자식(WebView2)은 마우스/키보드 입력을 받지 않는다
            WS_CHILD | WS_VISIBLE | WS_DISABLED | WS_CLIPCHILDREN,
            x,
            y,
            rect.right - rect.left,
            rect.bottom - rect.top,
            Some(host),
            None,
            Some(util::instance()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else {
        app::report_error("배경화면 창을 만들지 못했습니다.");
        return;
    };
    WALLS.with(|w| w.borrow_mut().push(Wall { hwnd, controller: None, webview: None }));

    let s = s.clone();
    web::create_controller(hwnd, move |controller| on_controller(hwnd, controller, s));
}

fn on_controller(hwnd: HWND, controller: Option<ICoreWebView2Controller>, s: settings::Settings) {
    let Some(controller) = controller else {
        app::report_error("WebView2 를 초기화하지 못했습니다.");
        return;
    };
    // 만드는 사이에 창이 정리됐으면(모니터 변경 등) 버린다
    if !WALLS.with(|w| w.borrow().iter().any(|x| x.hwnd == hwnd)) {
        web::close(&controller);
        return;
    }
    let Ok(webview) = (unsafe { controller.CoreWebView2() }) else { return };

    web::set_background(&controller, 0, 0, 0);
    web::fit(&controller, hwnd);
    unsafe {
        let _ = controller.SetZoomFactor(s.zoom_percent as f64 / 100.0);
        let _ = controller.SetIsVisible(true);
    }
    web::lock_down(&webview);
    web::block_new_windows(&webview);
    web::on_navigation_completed(&webview, move |ok, status| on_navigation_completed(hwnd, ok, status));

    WALLS.with(|w| {
        if let Some(wall) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            wall.controller = Some(controller.clone());
            wall.webview = Some(webview.clone());
        }
    });

    let url = s.url.clone();
    let wv = webview.clone();
    let go = move || web::navigate(&wv, &url);
    if s.hide_scrollbars {
        web::add_script(&webview, HIDE_SCROLLBARS, go);
    } else {
        go();
    }
    if s.reload_minutes > 0 {
        unsafe { SetTimer(Some(hwnd), TIMER_RELOAD, s.reload_minutes * 60_000, None) };
    }
}

fn on_navigation_completed(hwnd: HWND, ok: bool, status: COREWEBVIEW2_WEB_ERROR_STATUS) {
    unsafe {
        if !ok {
            // 부팅 직후 네트워크/VPN 이 아직 안 붙은 경우 등: 잠시 후 재시도
            if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                SetTimer(Some(hwnd), TIMER_RETRY, 30_000, None);
            }
            return;
        }
        // SSO 는 여러 번 리다이렉트되므로 잠시 기다렸다가도 여전히 다른 호스트면 로그인 필요로 판단
        let _ = KillTimer(Some(hwnd), TIMER_LOGIN_CHECK);
        if !on_dashboard(hwnd) {
            SetTimer(Some(hwnd), TIMER_LOGIN_CHECK, 20_000, None);
        }
    }
}

fn webview_of(hwnd: HWND) -> Option<ICoreWebView2> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).and_then(|x| x.webview.clone()))
}

fn controller_of(hwnd: HWND) -> Option<ICoreWebView2Controller> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).and_then(|x| x.controller.clone()))
}

fn on_dashboard(hwnd: HWND) -> bool {
    match webview_of(hwnd) {
        Some(wv) => settings::same_host(&web::source(&wv), &settings::get().url),
        None => true,
    }
}

fn go_home(hwnd: HWND) {
    if let Some(wv) = webview_of(hwnd) {
        web::navigate(&wv, &settings::get().url);
    }
}

pub fn go_home_all() {
    let hwnds: Vec<HWND> = WALLS.with(|w| w.borrow().iter().map(|x| x.hwnd).collect());
    for h in hwnds {
        go_home(h);
    }
}

pub fn destroy_all() {
    let walls = WALLS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    for wall in walls {
        if let Some(c) = &wall.controller {
            web::close(c);
        }
        unsafe {
            let _ = DestroyWindow(wall.hwnd); // Explorer 재시작으로 이미 사라졌으면 실패해도 무방
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            match wparam.0 {
                TIMER_RELOAD => go_home(hwnd),
                TIMER_RETRY => {
                    let _ = KillTimer(Some(hwnd), TIMER_RETRY);
                    go_home(hwnd);
                }
                TIMER_LOGIN_CHECK => {
                    let _ = KillTimer(Some(hwnd), TIMER_LOGIN_CHECK);
                    if !on_dashboard(hwnd) {
                        app::notify_login_required();
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_SIZE => {
            if let Some(c) = controller_of(hwnd) {
                web::fit(&c, hwnd);
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
