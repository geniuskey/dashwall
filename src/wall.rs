//! 모니터 하나를 덮는 배경화면 창. WorkerW 의 자식으로 만들고 입력은 받지 않는다.

use std::cell::{Cell, RefCell};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::Interface;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, GetStockObject, MonitorFromRect, BLACK_BRUSH, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app, desktop, log, settings, util, web};

const CLASS: PCWSTR = w!("DashWallWallpaper");
const TIMER_RELOAD: usize = 1;
const TIMER_RETRY: usize = 2;
const TIMER_LOGIN_CHECK: usize = 3;
const TIMER_IDLE: usize = 4;

const BADGE_SHOW: &str = r#"(() => {
  let b = document.getElementById('__dashwall_badge');
  if (!b) {
    b = document.createElement('div');
    b.id = '__dashwall_badge';
    b.textContent = '조작 모드 — Esc 또는 Ctrl+Alt+D 로 배경화면으로 돌아가기';
    Object.assign(b.style, {position:'fixed', top:'14px', left:'50%', transform:'translateX(-50%)',
      zIndex:'2147483647', background:'rgba(0,103,192,.94)', color:'#fff', padding:'8px 18px',
      borderRadius:'18px', font:'600 13px "Segoe UI","Malgun Gothic",sans-serif',
      boxShadow:'0 4px 16px rgba(0,0,0,.3)', pointerEvents:'none', transition:'opacity .4s'});
    document.documentElement.appendChild(b);
  }
  b.style.opacity = '1';
  clearTimeout(window.__dashwall_badge_t);
  window.__dashwall_badge_t = setTimeout(() => { b.style.opacity = '0'; }, 4000);
})();"#;

const BADGE_HIDE: &str = "document.getElementById('__dashwall_badge')?.remove();";

const HIDE_SCROLLBARS: &str = r#"(() => {
  const s = document.createElement('style');
  s.textContent = '::-webkit-scrollbar{display:none!important} html,body{scrollbar-width:none!important}';
  (document.head || document.documentElement).appendChild(s);
})();"#;

struct Wall {
    hwnd: HWND,
    /// 부모(WorkerW)
    host: HWND,
    /// 모니터 영역 (화면 좌표)
    rect: RECT,
    /// 이 모니터에 띄우는 주소
    url: String,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// 가려져 있어서 WebView2 를 숨기고 멈춰 둔 상태
    hidden: bool,
    /// 숨겨 둔 사이에 새로고침할 때가 됐다 (다시 보일 때 새로고침)
    stale: bool,
}

thread_local! {
    static WALLS: RefCell<Vec<Wall>> = const { RefCell::new(Vec::new()) };
    static LAST_MONITORS: RefCell<Vec<desktop::Monitor>> = const { RefCell::new(Vec::new()) };
    /// 조작 모드인 배경화면 창
    static INTERACTIVE: Cell<Option<HWND>> = const { Cell::new(None) };
    /// 화면 잠금 / 디스플레이 꺼짐
    static LOCKED: Cell<bool> = const { Cell::new(false) };
    static DISPLAY_OFF: Cell<bool> = const { Cell::new(false) };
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
    leave_interactive_state();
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
    log!("배경화면 만들기: 모니터 {}개", monitors.len());
    for m in &monitors {
        let url = s.url_for(m);
        log!(
            "  {} {}x{}{} → {}",
            m.id,
            m.width(),
            m.height(),
            if m.primary { " (주)" } else { "" },
            url.as_deref().unwrap_or("표시 안 함")
        );
        if let Some(url) = url {
            create(host, m.rect, url, &s);
        }
    }
    if WALLS.with(|w| w.borrow().is_empty()) {
        desktop::restore_wallpaper(); // 모든 모니터를 끈 경우
    }
}

fn create(host: HWND, rect: RECT, url: String, s: &settings::Settings) {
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
    WALLS.with(|w| {
        w.borrow_mut().push(Wall {
            hwnd,
            host,
            rect,
            url: url.clone(),
            controller: None,
            webview: None,
            hidden: false,
            stale: false,
        })
    });

    let s = s.clone();
    web::create_controller(hwnd, move |controller| on_controller(hwnd, controller, url, s));
}

fn on_controller(hwnd: HWND, controller: Option<ICoreWebView2Controller>, url: String, s: settings::Settings) {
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
    // 새 창은 열지 않는다. 조작 모드에서 누른 링크(target=_blank)는 같은 화면에서 연다.
    let wv_for_popup = webview.clone();
    web::on_new_window(&webview, move |uri| {
        if is_interactive(hwnd) && !uri.is_empty() {
            web::navigate(&wv_for_popup, &uri);
        }
    });
    web::on_navigation_completed(&webview, move |ok, status| on_navigation_completed(hwnd, ok, status));
    web::on_process_failed(&webview, |kind| {
        log!("WebView2 ProcessFailed (kind {})", kind.0);
        match kind {
            // 브라우저 프로세스가 죽으면 이 환경의 모든 WebView2 가 쓸모없어진다
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => app::recover(true),
            // 렌더러가 죽거나 멈추면 화면이 하얗게 굳는다
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => app::recover(false),
            // GPU 등 나머지는 WebView2 가 알아서 다시 띄운다
            _ => {}
        }
    });

    WALLS.with(|w| {
        if let Some(wall) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            wall.controller = Some(controller.clone());
            wall.webview = Some(webview.clone());
        }
    });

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
                log!("페이지를 열지 못함 (WebErrorStatus {}), 30초 뒤 재시도", status.0);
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

fn url_of(hwnd: HWND) -> Option<String> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| x.url.clone()))
}

fn on_dashboard(hwnd: HWND) -> bool {
    match (webview_of(hwnd), url_of(hwnd)) {
        (Some(wv), Some(url)) => settings::same_host(&web::source(&wv), &url),
        _ => true,
    }
}

fn go_home(hwnd: HWND) {
    if is_interactive(hwnd) {
        return; // 조작 중에는 새로고침하지 않는다
    }
    // 가려져 있는 동안은 미뤘다가 다시 보일 때 한 번만
    let hidden = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let wall = w.iter_mut().find(|x| x.hwnd == hwnd);
        wall.map(|x| {
            x.stale |= x.hidden;
            x.hidden
        })
    });
    if hidden == Some(true) {
        return;
    }
    if let (Some(wv), Some(url)) = (webview_of(hwnd), url_of(hwnd)) {
        web::navigate(&wv, &url);
    }
}

pub fn go_home_all() {
    let hwnds: Vec<HWND> = WALLS.with(|w| w.borrow().iter().map(|x| x.hwnd).collect());
    for h in hwnds {
        go_home(h);
    }
}

// ---------- 가려졌을 때 멈추기 ----------
//
// 배경화면이 보이지 않는 동안(전체 화면·최대화 창, 화면 잠금, 디스플레이 꺼짐) WebView2 를 숨기고
// 렌더러를 멈춰 CPU·GPU·배터리를 아낀다. 페이지 상태는 그대로 남아 다시 보이면 바로 이어진다.

pub fn set_locked(locked: bool) {
    LOCKED.with(|l| l.set(locked));
    update_visibility();
}

pub fn set_display_off(off: bool) {
    DISPLAY_OFF.with(|d| d.set(off));
    update_visibility();
}

/// 주기적으로, 그리고 상태가 바뀔 때 호출
pub fn update_visibility() {
    let pause = settings::get().pause_when_hidden;
    let all_hidden = pause && (LOCKED.with(|l| l.get()) || DISPLAY_OFF.with(|d| d.get()));
    let cover = if pause && !all_hidden { covering_window() } else { None };
    let changes: Vec<(HWND, bool)> = WALLS.with(|w| {
        w.borrow()
            .iter()
            .filter(|x| x.controller.is_some())
            .filter_map(|x| {
                let hide = !is_interactive(x.hwnd)
                    && (all_hidden || cover.as_ref().is_some_and(|c| contains(c, &work_area(&x.rect))));
                (hide != x.hidden).then_some((x.hwnd, hide))
            })
            .collect()
    });
    for (hwnd, hide) in changes {
        set_hidden(hwnd, hide);
    }
}

fn set_hidden(hwnd: HWND, hide: bool) {
    let stale = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        x.hidden = hide;
        Some(std::mem::take(&mut x.stale))
    });
    let (Some(controller), Some(webview)) = (controller_of(hwnd), webview_of(hwnd)) else { return };
    unsafe {
        let _ = controller.SetIsVisible(!hide);
        if hide {
            // 숨긴 뒤에만 멈출 수 있다. 다시 보이게 하면 저절로 깨어난다.
            if let Ok(wv3) = webview.cast::<ICoreWebView2_3>() {
                let _ = wv3.TrySuspend(&webview2_com::TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }
    if !hide && stale == Some(true) {
        go_home(hwnd);
    }
}

/// 사용자가 쓰고 있는(포그라운드) 창이 덮고 있는 영역. 바탕화면·작업 표시줄·작업 보기·DashWall 창은 제외.
fn covering_window() -> Option<RECT> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || IsIconic(fg).as_bool() || !IsWindowVisible(fg).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return None;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(fg, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        const SHELL: [&str; 7] = [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "MultitaskingViewFrame",        // Alt+Tab, 작업 보기 (Windows 10)
            "XamlExplorerHostIslandWindow", // Alt+Tab, 작업 보기 (Windows 11)
            "ForegroundStaging",
        ];
        if SHELL.contains(&class.as_str()) {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(fg, &mut r).ok()?;
        Some(r)
    }
}

/// 모니터의 작업 영역 (작업 표시줄 제외). 최대화한 창은 이 영역을 덮는다.
fn work_area(monitor: &RECT) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let m = MonitorFromRect(monitor, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(m, &mut info).as_bool() {
            info.rcWork
        } else {
            *monitor
        }
    }
}

fn contains(outer: &RECT, inner: &RECT) -> bool {
    outer.left <= inner.left && outer.top <= inner.top && outer.right >= inner.right && outer.bottom >= inner.bottom
}

// ---------- 조작 모드 (Ctrl+Alt+D) ----------
//
// 배경화면 창을 WorkerW 에서 떼어 일반 최상위 창으로 맨 앞에 띄우고 입력을 받게 한다.
// 같은 페이지 그대로이므로 조작한 상태가 배경화면에도 남는다.

fn is_interactive(hwnd: HWND) -> bool {
    INTERACTIVE.with(|i| i.get()) == Some(hwnd)
}

pub fn toggle_interactive() {
    if INTERACTIVE.with(|i| i.get()).is_some() {
        exit_interactive();
    } else {
        enter_interactive();
    }
}

/// 마우스 커서가 있는 모니터의 배경화면 (없으면 첫 번째)
fn wall_under_cursor() -> Option<(HWND, RECT)> {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    WALLS.with(|w| {
        let w = w.borrow();
        let inside = |r: &RECT| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
        w.iter().find(|x| inside(&x.rect)).or(w.first()).filter(|x| x.controller.is_some()).map(|x| (x.hwnd, x.rect))
    })
}

fn enter_interactive() {
    let Some((hwnd, r)) = wall_under_cursor() else { return };
    let Some(controller) = controller_of(hwnd) else { return };
    INTERACTIVE.with(|i| i.set(Some(hwnd)));
    set_hidden(hwnd, false);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_CHILD.0 as isize)) | WS_POPUP.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, WS_EX_TOOLWINDOW.0 as isize);
        let _ = SetParent(hwnd, None);
        let _ = EnableWindow(hwnd, true);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        let _ = SetForegroundWindow(hwnd);
        let _ = controller.NotifyParentWindowPositionChanged();
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        SetTimer(Some(hwnd), TIMER_IDLE, 1000, None);
    }
    app::set_escape_hotkey(true);
    if let Some(wv) = webview_of(hwnd) {
        web::execute_script(&wv, BADGE_SHOW);
    }
}

/// 조작 모드 표시만 정리 (창은 곧 없어질 때)
fn leave_interactive_state() -> Option<HWND> {
    let hwnd = INTERACTIVE.with(|i| i.take())?;
    app::set_escape_hotkey(false);
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_IDLE);
    }
    Some(hwnd)
}

pub fn exit_interactive() {
    let Some(hwnd) = leave_interactive_state() else { return };
    let wall =
        WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| (x.host, x.rect, x.controller.clone())));
    let Some((host, r, controller)) = wall else { return };

    // 조작 중에 Explorer 가 재시작됐으면 붙일 곳이 없으니 새로 만든다
    if !unsafe { IsWindow(Some(host)).as_bool() } {
        rebuild();
        return;
    }
    if let Some(wv) = webview_of(hwnd) {
        web::execute_script(&wv, BADGE_HIDE);
    }
    let (x, y) = desktop::to_client(host, r.left, r.top);
    unsafe {
        let _ = EnableWindow(hwnd, false);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_POPUP.0 as isize)) | WS_CHILD.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 as isize);
        let _ = SetParent(hwnd, Some(host));
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            x,
            y,
            r.right - r.left,
            r.bottom - r.top,
            SWP_SHOWWINDOW | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
        if let Some(c) = controller {
            let _ = c.NotifyParentWindowPositionChanged();
        }
    }
}

/// 마지막 입력 후 지난 시간(초) — 시스템 전체 기준
fn idle_seconds() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime) / 1000
    }
}

/// WndProc 안에서 창을 옮기지 않도록 메시지로 미룬다
fn exit_interactive_later(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_EXIT_INTERACTIVE, WPARAM(0), LPARAM(0));
    }
}

const WM_EXIT_INTERACTIVE: u32 = WM_APP + 30;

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
                TIMER_IDLE => {
                    if idle_seconds() >= settings::get().interactive_timeout_seconds {
                        exit_interactive_later(hwnd);
                    }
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
        WM_MOUSEACTIVATE if !is_interactive(hwnd) => return LRESULT(MA_NOACTIVATE as isize),
        // 다른 창을 클릭하면 배경화면으로 돌아간다
        WM_ACTIVATE if (wparam.0 as u32 & 0xFFFF) == WA_INACTIVE && is_interactive(hwnd) => {
            exit_interactive_later(hwnd)
        }
        WM_EXIT_INTERACTIVE => {
            if is_interactive(hwnd) {
                exit_interactive();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
