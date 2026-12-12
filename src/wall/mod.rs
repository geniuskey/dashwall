//! 모니터 하나를 덮는 배경화면 창. WorkerW 의 자식으로 만들고 입력은 받지 않는다.

mod interactive;
mod offline;
mod reload;
mod visibility;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

use crate::{app, desktop, i18n, log, net, settings, util, web};

const CLASS: PCWSTR = w!("DashWallWallpaper");
const TIMER_RELOAD: usize = 1;
const TIMER_RETRY: usize = 2;
const TIMER_LOGIN_CHECK: usize = 3;
const TIMER_IDLE: usize = 4;
const TIMER_SHOT: usize = 5;

const HIDE_SCROLLBARS: &str = r#"(() => {
  const s = document.createElement('style');
  s.textContent = '::-webkit-scrollbar{display:none!important} html,body{scrollbar-width:none!important}';
  (document.head || document.documentElement).appendChild(s);
})();"#;

/// 페이지를 몇 분째 열지 못하면 트레이 알림으로 알린다 (부팅 직후 VPN 이 붙기 전 등 잠깐은 조용히 재시도)
const FAIL_NOTICE_AFTER: Duration = Duration::from_secs(3 * 60);
/// 서버에는 닿는데 페이지를 열지 못할 때(HTTP 오류 등) 다시 열어 보는 간격: 30초부터 두 배씩, 최대 5분.
/// 열어 볼 때마다 화면이 잠깐 바뀌므로 점점 드물게.
const RETRY_FIRST: Duration = Duration::from_secs(30);
const RETRY_MAX: Duration = Duration::from_secs(5 * 60);
/// 세션 쿠키를 영구 쿠키로 바꾸는 최소 간격
const PERSIST_EVERY: Duration = Duration::from_secs(10 * 60);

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
    /// 이 모니터에 띄우는 주소 (설정한 URL)
    url: String,
    /// 새로고침 기준 주소. 처음엔 `url`, 조작 모드에서 사용자가 직접 다른 사이트로 옮기면 그 페이지.
    /// 이 주소와 같은 호스트면 대시보드로 보고 지금 페이지를 그대로 다시 읽는다.
    home: String,
    /// 지금 진행 중인 이동이 처음 요청한 주소와, 사용자가 직접 시작한 이동인지 (리다이렉트로 바뀌기 전)
    nav_start: Option<(String, bool)>,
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
    /// Windows 디스플레이 이름 (\\.\DISPLAY1). 정상 화면 캡처 파일 이름에 쓴다.
    id: String,
    /// 마지막으로 대시보드를 제대로 불러온 때 (갱신 시각 표시)
    loaded_at: Option<SystemTime>,
    /// 마지막으로 제대로 불러온 대시보드 주소 (조작 모드에서 바꾼 경로·필터 포함). 연결이 돌아오면 여기로.
    resume: Option<String>,
    /// 대시보드가 정상일 때 캡처한 마지막 화면과 그 시각. 페이지를 열지 못하면 이것을 보여 준다.
    good: Option<(Rc<Vec<u8>>, SystemTime)>,
    /// 디스크에 남긴 정상 화면의 캡처 시각 (이 모니터의 지금 URL 것만), 마지막으로 남긴 때
    saved: Option<SystemTime>,
    saved_at: Option<Instant>,
    /// 연결 확인 중
    probing: bool,
    /// 마지막 화면(오프라인 화면)으로 이동하는 중. 그 이동의 완료는 대시보드 상태를 바꾸지 않는다.
    offline_nav: bool,
    /// 연달아 서버에 닿지 않은 횟수 / 페이지를 열지 못한 횟수
    unreachable: u32,
    nav_failures: u32,
}

thread_local! {
    static WALLS: RefCell<Vec<Wall>> = const { RefCell::new(Vec::new()) };
    static LAST_MONITORS: RefCell<Vec<desktop::Monitor>> = const { RefCell::new(Vec::new()) };
    static LAST_PERSIST: Cell<Option<Instant>> = const { Cell::new(None) };
    /// 배경화면을 다시 만들 때(모니터 변경, Explorer·WebView2 재시작, 일시 정지 등) 이어 갈 모니터별 위치.
    /// 설정을 저장하면 버린다.
    static CARRY: RefCell<Vec<Carry>> = const { RefCell::new(Vec::new()) };
}

/// 다시 만든 배경화면이 이어 가는 것: 같은 모니터에 같은 URL 을 띄울 때만
struct Carry {
    id: String,
    url: String,
    home: String,
    resume: Option<String>,
}

pub use interactive::*;
pub use offline::*;
pub use reload::*;
pub use visibility::*;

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

/// 설정을 저장한 뒤: 조작 모드에서 옮긴 페이지·필터는 버리고 설정한 URL 부터 다시 연다
pub fn rebuild_fresh() {
    leave_interactive_state();
    destroy_all();
    CARRY.with(|c| c.borrow_mut().clear());
    rebuild();
}

fn build() {
    leave_interactive_state();
    destroy_all();
    prepare_offline_dir();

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
            create(host, m, url, &s);
        }
    }
    if WALLS.with(|w| w.borrow().is_empty()) {
        desktop::restore_wallpaper(); // 모든 모니터를 끈 경우
    }
}

fn create(host: HWND, m: &desktop::Monitor, url: String, s: &settings::Settings) {
    let rect = m.rect;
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
    let carry = CARRY.with(|c| {
        let mut c = c.borrow_mut();
        let i = c.iter().position(|x| x.id == m.id && x.url == url)?;
        Some(c.remove(i))
    });
    let (home, resume) = match carry {
        Some(c) => (c.home, c.resume),
        None => (url.clone(), None),
    };
    // 이어 가는 위치가 있으면 그 페이지부터 (조작 모드에서 바꾼 경로·필터)
    let start = start_url(&home, resume.as_deref());
    WALLS.with(|w| {
        w.borrow_mut().push(Wall {
            hwnd,
            host,
            rect,
            dpi: 0,
            url: url.clone(),
            home,
            nav_start: None,
            controller: None,
            webview: None,
            shown: false,
            hidden: false,
            stale: false,
            state: State::Loading,
            shot: None,
            shot_at: None,
            id: m.id.clone(),
            loaded_at: None,
            resume,
            good: None,
            saved: read_saved(&m.id, &url),
            saved_at: None,
            probing: false,
            offline_nav: false,
            unreachable: 0,
            nav_failures: 0,
        })
    });

    let s = s.clone();
    web::create_controller(hwnd, move |controller| on_controller(hwnd, controller, start, s));
}

/// 배경화면을 만들 때 처음 열 주소: 마지막으로 제대로 불러온 대시보드 주소가 home 과 같은 사이트면 그것
fn start_url(home: &str, resume: Option<&str>) -> String {
    resume.filter(|r| settings::same_host(r, home)).unwrap_or(home).to_string()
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
    web::disable_error_page(&webview);
    web::map_folder(&webview, OFFLINE_HOST, &offline_dir());
    // 새 창은 열지 않는다. 조작 모드에서 누른 링크(target=_blank)는 같은 화면에서 연다.
    let wv_for_popup = webview.clone();
    web::on_new_window(&webview, move |uri| {
        if is_interactive(hwnd) && !uri.is_empty() {
            web::navigate(&wv_for_popup, &uri);
        }
    });
    web::on_navigation_starting(&webview, move |uri, user, redirected| {
        // 리다이렉트는 같은 이동의 연속: 처음 요청한 주소를 그대로 둔다
        if !redirected {
            update_wall(hwnd, |x| x.nav_start = Some((uri, user)));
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
    // 페이지를 열지 못해 띄운 마지막 화면: 상태는 그대로 두고 갱신 시각과 이유만 붙인다.
    // (실패한 이동은 주소가 그대로 남을 수 있어서 주소가 아니라 표시로 구분한다)
    let offline_nav = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        w.iter_mut().find(|x| x.hwnd == hwnd).is_some_and(|x| std::mem::take(&mut x.offline_nav))
    });
    if offline_nav {
        show(hwnd);
        if ok {
            update_stamp(hwnd);
        }
        return;
    }
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_LOGIN_CHECK);
    }
    if !ok {
        // 다른 주소로 이동하느라 취소된 것은 실패가 아니다
        if error == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            return;
        }
        let out = WALLS.with(|w| {
            let mut w = w.borrow_mut();
            let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
            let (state, notify) = failed(x.state, error, http, Instant::now());
            x.state = state;
            x.nav_failures += 1;
            Some((notify, retry_delay(x.nav_failures)))
        });
        let Some((notify, delay)) = out else { return };
        // 부팅 직후 네트워크/VPN 이 아직 안 붙은 경우 등: 잠시 후 재시도
        log!("페이지를 열지 못함 ({}), {}초 뒤 재시도", describe(error, http), delay.as_secs());
        unsafe {
            SetTimer(Some(hwnd), TIMER_RETRY, delay.as_millis() as u32, None);
        }
        if notify {
            app::notify_unreachable(&describe(error, http));
        }
        // 빈 화면이나 서버 오류 화면 대신 마지막으로 정상이던 화면을 깔아 둔다
        show_offline(hwnd);
        app::refresh_status();
        return;
    }
    show(hwnd);
    if is_interactive(hwnd) {
        adopt_page(hwnd);
    }
    if on_dashboard(hwnd) {
        // 그려진 뒤 캡처해 둔다 (페이지를 열지 못할 때 대신 보여 줄 화면, 설정 창 미리보기)
        unsafe {
            SetTimer(Some(hwnd), TIMER_SHOT, SHOT_DELAY.as_millis() as u32, None);
        }
        let source = webview_of(hwnd).map(|wv| web::source(&wv));
        WALLS.with(|w| {
            if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
                x.state = State::Ok;
                x.loaded_at = Some(SystemTime::now());
                x.resume = source;
                x.unreachable = 0;
                x.nav_failures = 0;
            }
        });
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_RETRY);
        }
        update_stamp(hwnd);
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

/// 페이지를 n 번째 연달아 열지 못했을 때 다시 열어 볼 때까지 기다릴 시간
fn retry_delay(n: u32) -> Duration {
    (RETRY_FIRST * 2u32.saturating_pow(n.saturating_sub(1).min(16))).min(RETRY_MAX)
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
    web::persist_session_cookies(&webview, s.persist_days, dashboard_hosts(&s), || ());
}

/// 세션 쿠키를 남길 사이트: 설정한 URL 들과 조작 모드에서 옮긴 사이트.
/// SSO(IdP) 등 다른 사이트의 세션은 남기지 않는다 (브라우저를 닫으면 끝나는 세션이라는 보안 정책을 지키도록).
pub fn dashboard_hosts(s: &settings::Settings) -> Vec<String> {
    let mut hosts: Vec<String> = s.all_urls().iter().filter_map(|u| settings::host_of(u)).collect();
    WALLS.with(|w| hosts.extend(w.borrow().iter().filter_map(|x| settings::host_of(&x.home))));
    hosts.retain(|h| !h.is_empty());
    hosts.sort();
    hosts.dedup();
    hosts
}

fn webview_of(hwnd: HWND) -> Option<ICoreWebView2> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).and_then(|x| x.webview.clone()))
}

fn controller_of(hwnd: HWND) -> Option<ICoreWebView2Controller> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).and_then(|x| x.controller.clone()))
}

fn home_of(hwnd: HWND) -> Option<String> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| x.home.clone()))
}

fn on_dashboard(hwnd: HWND) -> bool {
    match (webview_of(hwnd), home_of(hwnd)) {
        (Some(wv), Some(home)) => settings::same_host(&web::source(&wv), &home),
        _ => true,
    }
}

/// 조작 모드에서 사용자가 직접 다른 사이트로 옮겼으면 그 페이지를 새로고침 기준으로 삼는다
/// (그러지 않으면 로그인 페이지로 보고 다음 새로고침 때 설정한 URL 로 돌아간다)
fn adopt_page(hwnd: HWND) {
    let Some(wv) = webview_of(hwnd) else { return };
    if is_offline_page(hwnd) {
        return;
    }
    let source = web::source(&wv);
    update_wall(hwnd, |x| {
        if adoptable(x.nav_start.as_ref(), &source, &x.home) {
            log!("조작 모드에서 옮긴 페이지를 새로고침 기준으로: {source}");
            x.home = source;
        }
    });
}

/// 이동을 마친 `source` 를 새 기준 주소로 삼을지.
/// 사용자가 직접 시작한 이동(링크 클릭 등)이 리다이렉트 없이 그 사이트에 닿았을 때만이다.
/// 세션이 만료돼 SSO 로 넘어간 경우(서버 리다이렉트, 스크립트 이동)는 로그인 페이지로 남겨 둬야
/// '로그인 필요'를 알릴 수 있다.
fn adoptable(start: Option<&(String, bool)>, source: &str, home: &str) -> bool {
    let web = |u: &str| u.starts_with("https://") || u.starts_with("http://");
    let Some((first, user)) = start else { return false };
    *user && web(source) && settings::same_host(first, source) && !settings::same_host(source, home)
}

fn is_offline_page(hwnd: HWND) -> bool {
    webview_of(hwnd).is_some_and(|wv| settings::same_host(&web::source(&wv), &format!("https://{OFFLINE_HOST}/")))
}

fn update_wall(hwnd: HWND, f: impl FnOnce(&mut Wall)) {
    WALLS.with(|w| {
        if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            f(x);
        }
    });
}

/// 연결 확인 스레드가 끝나면: wparam = 오류 상태, lparam = 서버에 닿지 않았으면 1
const WM_PROBE_DONE: u32 = WM_APP + 31;

pub fn destroy_all() {
    let walls = WALLS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if !walls.is_empty() {
        let carry = walls
            .iter()
            .map(|x| Carry { id: x.id.clone(), url: x.url.clone(), home: x.home.clone(), resume: x.resume.clone() })
            .collect();
        CARRY.with(|c| *c.borrow_mut() = carry);
    }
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
                TIMER_SHOT => {
                    let _ = KillTimer(Some(hwnd), TIMER_SHOT);
                    shoot_if_visible(hwnd, |_| ());
                }
                // 조작 중이면 타이머를 그대로 둬서 나중에 다시 시도한다
                TIMER_RETRY if !is_interactive(hwnd) => {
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
                    if !on_dashboard(hwnd) && !is_offline_page(hwnd) {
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
        WM_PROBE_DONE => {
            let error = (lparam.0 != 0).then_some(COREWEBVIEW2_WEB_ERROR_STATUS(wparam.0 as i32));
            on_probe_done(hwnd, error);
            return LRESULT(0);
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
    fn retry_backs_off_to_five_minutes() {
        let secs: Vec<u64> = (1..=7).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(secs, [30, 60, 120, 240, 300, 300, 300]);
        assert_eq!(retry_delay(u32::MAX), RETRY_MAX);
    }

    #[test]
    fn adopt_only_pages_the_user_went_to() {
        let home = "https://dash.corp.com/board";
        let start = |u: &str, user: bool| Some((u.to_string(), user));
        // 링크를 눌러 다른 사이트로 옮김: 새 기준 주소
        assert!(adoptable(start("https://wiki.corp.com/x", true).as_ref(), "https://wiki.corp.com/x", home));
        // 대시보드를 눌렀는데 세션이 만료돼 SSO 로 리다이렉트됨: 로그인 페이지로 남겨 둔다
        assert!(!adoptable(start("https://dash.corp.com/a", true).as_ref(), "https://sso.corp.com/login", home));
        // 페이지 스크립트가 SSO 로 보냄 (사용자가 시작한 이동이 아님)
        assert!(!adoptable(start("https://sso.corp.com/login", false).as_ref(), "https://sso.corp.com/login", home));
        // 같은 사이트 안의 이동은 기준 주소를 바꿀 필요가 없다
        assert!(!adoptable(start("https://dash.corp.com/b", true).as_ref(), "https://dash.corp.com/b", home));
        // 이동 시작을 못 봤거나 웹 페이지가 아님
        assert!(!adoptable(None, "https://wiki.corp.com/x", home));
        assert!(!adoptable(start("about:blank", true).as_ref(), "about:blank", home));
    }

    #[test]
    fn reload_and_start_targets() {
        let home = "https://dash.corp.com/board".to_string();
        let src = "https://dash.corp.com/board?f=1".to_string();
        let resume = Some("https://dash.corp.com/board?f=2");
        // 대시보드: 지금 페이지 그대로 다시 읽기
        assert_eq!(reload_plan(State::Ok, true, src.clone(), home.clone(), resume), (true, src.clone()));
        assert_eq!(reload_plan(fail(503), true, src.clone(), home.clone(), resume), (true, src.clone()));
        // 마지막 화면을 띄워 둔 상태: 마지막으로 보던 주소로
        let offline = "https://offline.dashwall.example/offline.html".to_string();
        assert_eq!(
            reload_plan(fail(0), false, offline.clone(), home.clone(), resume),
            (false, "https://dash.corp.com/board?f=2".into())
        );
        // 로그인 페이지 등: 기준 주소로
        assert_eq!(reload_plan(State::Login, false, offline, home.clone(), resume), (false, home.clone()));
        // 다른 사이트의 마지막 주소는 쓰지 않는다
        assert_eq!(start_url(&home, Some("https://other.com/")), home);
        assert_eq!(start_url(&home, None), home);
    }

    #[test]
    fn covered_only_when_whole_work_area_is_covered() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let maximized = RECT { left: -8, top: -8, right: 1928, bottom: 1048 };
        let half = RECT { left: 0, top: 0, right: 960, bottom: 1040 };
        let other_monitor = RECT { left: 1912, top: -8, right: 3848, bottom: 1048 };
        assert!(covered(&[half, maximized], &work));
        assert!(!covered(&[half, other_monitor], &work));
        assert!(!covered(&[], &work));
    }

    #[test]
    fn offline_page_arguments() {
        assert_eq!(shot_name(r"\\.\DISPLAY1"), "DISPLAY1");
        assert_eq!(shot_name(r"\\.\"), "monitor");
        assert_eq!(percent_encode(r#"{"a":"b c—"}"#), "%7B%22a%22%3A%22b%20c%E2%80%94%22%7D");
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
