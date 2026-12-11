//! 모니터 하나를 덮는 배경화면 창. WorkerW 의 자식으로 만들고 입력은 받지 않는다.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
    b.textContent = __BADGE_TEXT__;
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

/// 페이지를 몇 분째 열지 못하면 트레이 알림으로 알린다 (부팅 직후 VPN 이 붙기 전 등 잠깐은 조용히 재시도)
const FAIL_NOTICE_AFTER: Duration = Duration::from_secs(3 * 60);
/// 세션 쿠키를 영구 쿠키로 바꾸는 최소 간격
const PERSIST_EVERY: Duration = Duration::from_secs(10 * 60);
/// 보이는 동안 이만큼마다 화면을 캡처해 둔다. 설정 창은 이것부터 바로 보여 준다
/// (가려져서 멈춘 배경화면은 다시 그려질 때까지 캡처가 안 되므로).
const SHOT_EVERY: Duration = Duration::from_secs(60);

/// 이 모니터의 페이지 상태 (트레이 툴팁에 표시)
#[derive(Clone, Copy, PartialEq)]
enum State {
    Loading,
    Ok,
    /// 대시보드가 아닌 페이지(SSO 로그인 등)에 머물러 있다
    Login,
    /// 페이지를 열지 못해 재시도 중
    Failed {
        since: Instant,
        error: COREWEBVIEW2_WEB_ERROR_STATUS,
        http: i32,
        notified: bool,
    },
}

struct Wall {
    hwnd: HWND,
    /// 부모(WorkerW)
    host: HWND,
    /// 모니터 영역 (화면 좌표)
    rect: RECT,
    /// WebView2 에 넣은 모니터 DPI (아직 안 넣었으면 0)
    dpi: u32,
    /// 이 모니터에 띄우는 주소
    url: String,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// 처음 페이지 내용이 준비돼 창을 보여 줬다. 그 전에는 창을 숨겨 둬서, WebView2 를 만들고 페이지를
    /// 받는 동안 검은 화면 대신 원래 Windows 배경화면이 보인다.
    shown: bool,
    /// 가려져 있어서 WebView2 를 숨기고 멈춰 둔 상태
    hidden: bool,
    /// 숨겨 둔 사이에 새로고침할 때가 됐다 (다시 보일 때 새로고침)
    stale: bool,
    state: State,
    /// 마지막으로 캡처한 화면 (JPEG)과 마지막으로 캡처를 시작한 때
    shot: Option<Rc<Vec<u8>>>,
    shot_at: Option<Instant>,
}

thread_local! {
    static WALLS: RefCell<Vec<Wall>> = const { RefCell::new(Vec::new()) };
    static LAST_MONITORS: RefCell<Vec<desktop::Monitor>> = const { RefCell::new(Vec::new()) };
    /// 조작 모드인 배경화면 창
    static INTERACTIVE: Cell<Option<HWND>> = const { Cell::new(None) };
    /// 조작 모드에 들어가기 전에 앞에 있던 창 (나올 때 돌려준다)
    static PREV_FOREGROUND: Cell<Option<HWND>> = const { Cell::new(None) };
    /// 화면 잠금 / 디스플레이 꺼짐
    static LOCKED: Cell<bool> = const { Cell::new(false) };
    static DISPLAY_OFF: Cell<bool> = const { Cell::new(false) };
    static LAST_PERSIST: Cell<Option<Instant>> = const { Cell::new(None) };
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
        // 해상도는 그대로 두고 배율만 바꾼 경우
        apply_scales();
        return;
    }
    rebuild();
}

/// 모니터 배율이 바뀐 배경화면에 새 배율을 넣는다
fn apply_scales() {
    WALLS.with(|w| {
        for wall in w.borrow_mut().iter_mut() {
            let Some(c) = &wall.controller else { continue };
            let dpi = desktop::monitor_dpi(&wall.rect);
            if dpi != wall.dpi {
                log!("배율 변경 {}% → {}%", (wall.dpi * 100 + 48) / 96, (dpi * 100 + 48) / 96);
                web::set_scale(c, dpi as f64 / 96.0);
                wall.dpi = dpi;
            }
        }
    });
}

pub fn rebuild() {
    build();
    app::refresh_status();
}

fn build() {
    leave_interactive_state();
    destroy_all();

    let s = settings::get();
    if app::is_paused() || s.url.is_empty() {
        desktop::restore_wallpaper();
        return;
    }
    let Some(host) = desktop::find_host() else {
        app::report_error(t!("error.no_progman"));
        return;
    };

    let monitors = desktop::monitors();
    LAST_MONITORS.with(|m| *m.borrow_mut() = monitors.clone());
    log!("배경화면 만들기: 모니터 {}개", monitors.len());
    for m in &monitors {
        let url = s.url_for(m);
        log!(
            "  {} {}x{} {}%{} → {}",
            m.id,
            m.width(),
            m.height(),
            desktop::scale_percent(m),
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
            // WS_VISIBLE 은 없다: 페이지 내용이 준비되면 show 에서 보여 준다
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN,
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
        app::report_error(t!("error.wall_window"));
        return;
    };
    WALLS.with(|w| {
        w.borrow_mut().push(Wall {
            hwnd,
            host,
            rect,
            dpi: 0,
            url: url.clone(),
            controller: None,
            webview: None,
            shown: false,
            hidden: false,
            stale: false,
            state: State::Loading,
            shot: None,
            shot_at: None,
        })
    });

    let s = s.clone();
    web::create_controller(hwnd, move |controller| on_controller(hwnd, controller, url, s));
}

fn on_controller(hwnd: HWND, controller: Option<ICoreWebView2Controller>, url: String, s: settings::Settings) {
    let Some(controller) = controller else {
        app::report_error(t!("error.webview_init"));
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
    let rect = WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| x.rect)).unwrap_or_default();
    let dpi = desktop::monitor_dpi(&rect);
    match web::set_scale(&controller, dpi as f64 / 96.0) {
        Some(before) => log!("  렌더링 배율 {:.0}% (WebView2 기본값 {:.0}%)", dpi as f64 / 0.96, before * 100.0),
        None => log!("  렌더링 배율을 정할 수 없음 (WebView2 런타임이 오래됨)"),
    }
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
    web::on_dom_content_loaded(&webview, move || show(hwnd));
    web::on_navigation_completed(&webview, move |ok, error, http| on_navigation_completed(hwnd, ok, error, http));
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
            wall.dpi = dpi;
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

/// 숨겨 두고 만든 배경화면 창을 처음 한 번 보여 준다 (DOMContentLoaded, 없으면 NavigationCompleted)
fn show(hwnd: HWND) {
    let first = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        Some(!std::mem::replace(&mut x.shown, true))
    });
    if first == Some(true) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn on_navigation_completed(hwnd: HWND, ok: bool, error: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32) {
    if !ok {
        // 다른 주소로 이동하느라 취소된 것은 실패가 아니다
        if error == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            return;
        }
        // 오류 페이지라도 보여 준다 (아무것도 안 바뀌면 프로그램이 안 도는 줄 안다)
        show(hwnd);
        // 부팅 직후 네트워크/VPN 이 아직 안 붙은 경우 등: 잠시 후 재시도
        log!("페이지를 열지 못함 ({}), 30초 뒤 재시도", describe(error, http));
        unsafe {
            SetTimer(Some(hwnd), TIMER_RETRY, 30_000, None);
        }
        let notify = update_state(hwnd, |state| failed(state, error, http, Instant::now()));
        if notify == Some(true) {
            app::notify_unreachable(&describe(error, http));
        }
        app::refresh_status();
        return;
    }
    show(hwnd);
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_LOGIN_CHECK);
    }
    if on_dashboard(hwnd) {
        update_state(hwnd, |_| (State::Ok, ()));
        persist_cookies(false);
    } else {
        // SSO 는 여러 번 리다이렉트되므로 잠시 기다렸다가도 여전히 다른 호스트면 로그인 필요로 판단
        update_state(hwnd, |state| (if matches!(state, State::Failed { .. }) { State::Loading } else { state }, ()));
        unsafe {
            SetTimer(Some(hwnd), TIMER_LOGIN_CHECK, 20_000, None);
        }
    }
    app::refresh_status();
}

/// 또 실패했을 때의 다음 상태와, 지금 알려야 하는지 (연속 실패가 FAIL_NOTICE_AFTER 를 넘으면 한 번)
fn failed(state: State, error: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32, now: Instant) -> (State, bool) {
    let (since, notified) = match state {
        State::Failed { since, notified, .. } => (since, notified),
        _ => (now, false),
    };
    let late = !notified && now.duration_since(since) >= FAIL_NOTICE_AFTER;
    (State::Failed { since, error, http, notified: notified || late }, late)
}

/// 상태를 바꾸고 f 가 돌려준 값을 넘긴다 (창이 없으면 None)
fn update_state<T>(hwnd: HWND, f: impl FnOnce(State) -> (State, T)) -> Option<T> {
    WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let wall = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        let (state, out) = f(wall.state);
        wall.state = state;
        Some(out)
    })
}

/// 사람이 읽을 오류 설명
fn describe(error: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32) -> String {
    if http >= 400 {
        return t!("web.http", status = http);
    }
    match error {
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => t!("web.not_resolved").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE
        | COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => t!("web.unreachable").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => t!("web.timeout").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET => {
            t!("web.connection_lost").into()
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID
        | COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => t!("web.certificate").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED => t!("web.auth").into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED => t!("web.proxy_auth").into(),
        _ => t!("web.other", code = error.0),
    }
}

/// 트레이 툴팁에 띄울 지금 상태. 모니터가 여럿이면 가장 나쁜 상태를 보여 준다.
pub fn status() -> String {
    let states: Vec<State> = WALLS.with(|w| w.borrow().iter().map(|x| x.state).collect());
    summarize(&states, !settings::get().url.is_empty())
}

fn summarize(states: &[State], has_url: bool) -> String {
    let rank = |s: &State| match s {
        State::Ok => 0,
        State::Loading => 1,
        State::Login => 2,
        State::Failed { .. } => 3,
    };
    let Some(worst) = states.iter().copied().max_by_key(rank) else {
        return if has_url { t!("status.no_monitor") } else { t!("status.no_url") }.into();
    };
    let n = states.len();
    let count = states.iter().filter(|x| rank(x) == rank(&worst)).count();
    let of = if count < n { t!("status.of", n = n, count = count) } else { String::new() };
    match worst {
        State::Ok if n > 1 => t!("status.showing_n", n = n),
        State::Ok => t!("status.showing").into(),
        State::Loading => t!("status.loading", of = of),
        State::Login => t!("status.login", of = of),
        State::Failed { error, http, .. } => t!("status.failed", of = of, reason = describe(error, http)),
    }
}

/// 세션 쿠키(로그인 창에서 받은 것뿐 아니라 그 뒤 SSO 가 갱신한 것도)에 만료일을 붙여 재부팅 후에도 남긴다.
/// 대시보드를 다 불러올 때마다, 그리고 주기적으로 부른다. `force` 가 아니면 PERSIST_EVERY 에 한 번만.
pub fn persist_cookies(force: bool) {
    let s = settings::get();
    if !s.persist_session_cookies {
        return;
    }
    if !force && LAST_PERSIST.with(|t| t.get().is_some_and(|t| t.elapsed() < PERSIST_EVERY)) {
        return;
    }
    // 쿠키 저장소는 프로필 전체가 하나이므로 대시보드를 보고 있는 아무 창이나 쓴다
    let webview = WALLS.with(|w| w.borrow().iter().find(|x| x.state == State::Ok).and_then(|x| x.webview.clone()));
    let Some(webview) = webview else { return };
    LAST_PERSIST.with(|t| t.set(Some(Instant::now())));
    web::persist_session_cookies(&webview, s.persist_days, || ());
}

/// 이 모니터(영역)의 배경화면을 마지막으로 캡처해 둔 것 (설정 창 미리보기를 바로 띄우는 용)
pub fn cached_shot(rect: &RECT) -> Option<Rc<Vec<u8>>> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.rect == *rect).and_then(|x| x.shot.clone()))
}

/// 이 모니터(영역)에 떠 있는 배경화면을 지금 JPEG 로 캡처한다 (설정 창 미리보기).
/// 배경화면이 없거나, 아직 만드는 중이거나, 가려져서 멈춰 둔 상태면 바로 None.
pub fn capture(rect: &RECT, done: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
    let wall = WALLS.with(|w| {
        w.borrow()
            .iter()
            .find(|x| x.rect == *rect && x.shown && !x.hidden)
            .and_then(|x| Some((x.hwnd, x.webview.clone()?)))
    });
    match wall {
        Some((hwnd, wv)) => shoot(hwnd, &wv, done),
        None => done(None),
    }
}

/// 캡처해서 캐시에 넣고 done 에 넘긴다
fn shoot(hwnd: HWND, webview: &ICoreWebView2, done: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
    WALLS.with(|w| {
        if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            x.shot_at = Some(Instant::now());
        }
    });
    web::capture_jpeg(webview, move |jpeg| {
        let jpeg = jpeg.map(Rc::new);
        if let Some(j) = &jpeg {
            WALLS.with(|w| {
                if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
                    x.shot = Some(j.clone());
                }
            });
        }
        done(jpeg);
    });
}

/// 보이는 배경화면 중 캡처한 지 SHOT_EVERY 가 지난 것을 캡처해 둔다
fn refresh_shots() {
    let due: Vec<(HWND, ICoreWebView2)> = WALLS.with(|w| {
        w.borrow()
            .iter()
            .filter(|x| x.shown && !x.hidden && x.state != State::Loading)
            .filter(|x| x.shot_at.is_none_or(|t| t.elapsed() >= SHOT_EVERY))
            .filter_map(|x| Some((x.hwnd, x.webview.clone()?)))
            .collect()
    });
    for (hwnd, wv) in due {
        shoot(hwnd, &wv, |_| ());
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

/// 새로고침. 대시보드를 보고 있으면 지금 페이지를 그대로 다시 읽어 조작 모드에서 바꾼 주소(필터·경로)를 지키고,
/// 로그인 페이지·오류 페이지에 있으면 설정한 URL 로 돌아간다.
fn reload(hwnd: HWND) {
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
    let state = WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| x.state));
    let (Some(wv), Some(url)) = (webview_of(hwnd), url_of(hwnd)) else { return };
    if state == Some(State::Ok) && on_dashboard(hwnd) {
        web::reload(&wv);
    } else {
        web::navigate(&wv, &url);
    }
}

/// 로그인 페이지·오류 페이지에 머물러 있는 모니터만 설정한 URL 로 다시 연다 (로그인 직후)
pub fn retry_not_ready() {
    // 방금 SSO 로 넘어가 아직 '로그인 필요'로 판정하기 전인 창도 포함
    let walls: Vec<(HWND, State)> = WALLS.with(|w| w.borrow().iter().map(|x| (x.hwnd, x.state)).collect());
    for (h, state) in walls {
        if state != State::Ok || !on_dashboard(h) {
            reload(h);
        }
    }
}

pub fn reload_all() {
    let hwnds: Vec<HWND> = WALLS.with(|w| w.borrow().iter().map(|x| x.hwnd).collect());
    for h in hwnds {
        reload(h);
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
    if !all_hidden {
        refresh_shots();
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
        reload(hwnd);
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
    let prev = unsafe { GetForegroundWindow() };
    PREV_FOREGROUND.with(|p| p.set((!prev.is_invalid()).then_some(prev)));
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
        let text = t!("wall.interact_badge");
        web::execute_script(&wv, &BADGE_SHOW.replace("__BADGE_TEXT__", &serde_json::Value::from(text).to_string()));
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
    // Esc / Ctrl+Alt+D 로 나올 때는 아직 이 창(안의 WebView)이 포커스를 쥐고 있다. 그대로 바탕화면의
    // 자식으로 넣으면 포커스가 배경화면 안에 남아 다음 Ctrl+Alt+D 에서 앞으로 나오지 못하므로,
    // 붙이기 전에 원래 앞에 있던 창(없으면 바탕화면)에 포커스를 돌려준다.
    let prev = PREV_FOREGROUND.with(|p| p.take());
    unsafe {
        if GetForegroundWindow() == hwnd {
            let back = prev
                .filter(|&w| w != hwnd && IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool())
                .unwrap_or_else(|| GetShellWindow());
            let _ = SetForegroundWindow(back);
        }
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
                TIMER_RELOAD => reload(hwnd),
                TIMER_RETRY => {
                    let _ = KillTimer(Some(hwnd), TIMER_RETRY);
                    reload(hwnd);
                }
                TIMER_IDLE => {
                    if idle_seconds() >= settings::get().interactive_timeout_seconds {
                        exit_interactive_later(hwnd);
                    }
                }
                TIMER_LOGIN_CHECK => {
                    let _ = KillTimer(Some(hwnd), TIMER_LOGIN_CHECK);
                    if !on_dashboard(hwnd) {
                        update_state(hwnd, |_| (State::Login, ()));
                        app::refresh_status();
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

#[cfg(test)]
mod tests {
    use super::*;

    const DNS: COREWEBVIEW2_WEB_ERROR_STATUS = COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED;

    fn fail(http: i32) -> State {
        State::Failed { since: Instant::now(), error: DNS, http, notified: false }
    }

    #[test]
    fn failure_notice_once_after_delay() {
        let t0 = Instant::now();
        let (s1, n1) = failed(State::Ok, DNS, 0, t0);
        assert!(!n1);
        // 30초 뒤 재시도도 실패: 아직 조용히
        let (s2, n2) = failed(s1, DNS, 0, t0 + Duration::from_secs(30));
        assert!(!n2);
        // 3분을 넘기면 한 번 알리고
        let (s3, n3) = failed(s2, DNS, 0, t0 + FAIL_NOTICE_AFTER);
        assert!(n3);
        // 그 뒤로는 다시 알리지 않는다
        let (s4, n4) = failed(s3, DNS, 0, t0 + FAIL_NOTICE_AFTER * 2);
        assert!(!n4);
        assert!(matches!(s4, State::Failed { since, .. } if since == t0));
        // 한 번 성공하면 처음부터 다시 센다
        let (_, n5) = failed(State::Ok, DNS, 0, t0 + FAIL_NOTICE_AFTER * 3);
        assert!(!n5);
    }

    #[test]
    fn summary() {
        assert_eq!(summarize(&[], false), "URL 을 설정해 주세요");
        assert_eq!(summarize(&[], true), "표시하는 모니터 없음");
        assert_eq!(summarize(&[State::Ok], true), "표시 중");
        assert_eq!(summarize(&[State::Ok, State::Ok], true), "표시 중 (모니터 2개)");
        assert_eq!(summarize(&[State::Ok, State::Loading], true), "모니터 2개 중 1개 불러오는 중");
        assert!(summarize(&[State::Login, State::Login], true).starts_with("로그인 필요"));
        let s = summarize(&[State::Login, fail(0), State::Ok], true);
        assert!(s.starts_with("모니터 3개 중 1개 연결 안 됨: 주소를 찾을 수 없음"), "{s}");
        assert!(summarize(&[fail(503)], true).starts_with("연결 안 됨: 서버 오류 HTTP 503"));
        // 트레이 툴팁은 127자까지
        assert!(s.encode_utf16().count() + "DashWall — ".len() < 128);
    }
}
