//! 앱 본체: 숨겨진 메인 창(트레이, 디스플레이 변경, Explorer 재시작 감지)과 메시지 루프

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{desktop, log, login, settings, settings_ui, tray, updater, util, wall, web};

/// 메인 창 클래스. 다른 DashWall 프로세스가 이 창을 찾아 아래 메시지를 보낸다.
pub const CLASS: PCWSTR = w!("DashWallMain");
const WM_COMMAND_LATER: u32 = WM_APP + 2;
/// 이미 실행 중일 때 또 실행하면: 설정 창을 띄운다
pub const WM_SHOW_SETTINGS: u32 = WM_APP + 3;
/// 제거할 때: 배경화면을 되돌리고 끝낸다
pub const WM_EXIT_APP: u32 = WM_APP + 4;
const TIMER_REFRESH: usize = 1;
const TIMER_UPDATE: usize = 2;
const TIMER_RECOVER: usize = 3;
const TIMER_VISIBILITY: usize = 4;
const TIMER_RESUMED: usize = 5;
const TIMER_PROBATION: usize = 6;
const TIMER_PERSIST: usize = 7;

/// 로그인을 재부팅 후에도 유지하도록 세션 쿠키를 영구 쿠키로 바꾸는 주기
/// (SSO 가 페이지 이동 없이 백그라운드에서 세션을 갱신하는 경우를 위해)
const PERSIST_EVERY_MS: u32 = 60 * 60 * 1000;

/// 배경화면이 가려졌는지 확인하는 주기
const VISIBILITY_MS: u32 = 1000;
/// 절전에서 깨어난 뒤 새로고침까지 (네트워크·VPN 이 다시 붙을 시간)
const RESUMED_DELAY_MS: u32 = 10_000;
/// 디스플레이 켜짐/꺼짐 알림 (GUID_CONSOLE_DISPLAY_STATE)
const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

/// WebView2 프로세스가 죽은 뒤 다시 만들기까지 (같은 사고로 이벤트가 여러 번 오므로 모아서 한 번)
const RECOVER_DELAY_MS: u32 = 3000;
/// 이 시간 안에 이만큼 넘게 죽으면 한동안 쉬었다가 다시 시도
const RECOVER_WINDOW: Duration = Duration::from_secs(10 * 60);
const RECOVER_MAX: usize = 5;
const RECOVER_BACKOFF_MS: u32 = 10 * 60 * 1000;

/// 시작 후 첫 업데이트 확인까지, 그 뒤 확인 주기
const UPDATE_FIRST_MS: u32 = 60 * 1000;
const UPDATE_EVERY_MS: u32 = 6 * 60 * 60 * 1000;

/// 업데이트 후 다시 시작한 프로세스에 붙이는 인자
pub const RESTART_ARG: &str = "--restarted";

const CMD_REBUILD: usize = 1;
/// 설정 저장 후: 조작 모드에서 옮긴 페이지는 버리고 설정한 URL 부터
const CMD_REBUILD_FRESH: usize = 2;
const CMD_SHOW_ERROR: usize = 3;
const CMD_UPDATE_AUTO: usize = 4;
const CMD_UPDATE_MANUAL: usize = 5;

/// 트레이 알림을 클릭했을 때 할 일
#[derive(Clone, Copy)]
enum Balloon {
    None,
    Login,
    Restart,
}

const HOTKEY_TOGGLE: i32 = 1; // Ctrl+Alt+D
const HOTKEY_ESCAPE: i32 = 2; // 조작 모드 중에만 등록

thread_local! {
    static MAIN: Cell<HWND> = Cell::new(HWND::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static LAST_LOGIN_NOTICE: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_UNREACHABLE_NOTICE: Cell<Option<Instant>> = const { Cell::new(None) };
    static ERROR_SHOWN: Cell<bool> = const { Cell::new(false) };
    static PENDING_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    static BALLOON: Cell<Balloon> = const { Cell::new(Balloon::None) };
    static RESTART: Cell<bool> = const { Cell::new(false) };
    /// 다시 만들 때 WebView2 환경(브라우저 프로세스)부터 새로 만들어야 하는지
    static RECOVER_BROWSER: Cell<bool> = const { Cell::new(false) };
    static RECOVERIES: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
    /// 너무 자주 죽어서 쉬는 중 (그동안 오는 이벤트로 타이머를 앞당기지 않는다)
    static RECOVER_BACKOFF: Cell<bool> = const { Cell::new(false) };
}

pub fn run() {
    util::register_class(CLASS, Some(wndproc), HBRUSH::default());
    wall::register();
    login::register();
    settings_ui::register();

    let hwnd = unsafe {
        // 브로드캐스트(TaskbarCreated, WM_DISPLAYCHANGE)를 받아야 하므로 message-only 가 아닌 숨김 최상위 창
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("DashWall"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(util::instance()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    MAIN.with(|m| m.set(hwnd));
    TASKBAR_CREATED.with(|t| t.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }));
    tray::add(hwnd);
    let hotkey_ok =
        unsafe { RegisterHotKey(Some(hwnd), HOTKEY_TOGGLE, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'D' as u32) }.is_ok();

    if let Err(e) = web::init_environment(&settings::get().browser_arguments) {
        log!("WebView2 시작 실패: {e}");
        util::message_box(None, &t!("error.webview_start", e = e), MB_ICONERROR);
        tray::remove(hwnd);
        return;
    }

    if settings::get().url.is_empty() {
        settings_ui::show();
        refresh_status();
    } else {
        wall::rebuild();
        // 처음 실행: 샘플 대시보드를 배경화면에 띄운 채로 내 대시보드 주소를 넣을 설정 창을 연다
        if settings::is_first_run() {
            settings_ui::show();
        }
    }
    if let Some(e) = settings::take_load_error() {
        log!("{e}");
        balloon(Balloon::None, &e, true);
    }
    if !hotkey_ok {
        balloon(Balloon::None, t!("notice.hotkey_busy"), true);
    }
    unsafe {
        SetTimer(Some(hwnd), TIMER_UPDATE, UPDATE_FIRST_MS, None);
        SetTimer(Some(hwnd), TIMER_VISIBILITY, VISIBILITY_MS, None);
        SetTimer(Some(hwnd), TIMER_PROBATION, updater::PROBATION.as_millis() as u32, None);
        SetTimer(Some(hwnd), TIMER_PERSIST, PERSIST_EVERY_MS, None);
        // 화면 잠금(WM_WTSSESSION_CHANGE), 디스플레이 꺼짐(WM_POWERBROADCAST) 알림 받기
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let _ =
            RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn main_hwnd() -> HWND {
    MAIN.with(|m| m.get())
}

fn later(cmd: usize) {
    unsafe {
        let _ = PostMessageW(Some(main_hwnd()), WM_COMMAND_LATER, WPARAM(cmd), LPARAM(0));
    }
}

/// 조작 모드에서만 Esc 를 가로챈다 (평소에는 다른 프로그램의 Esc 를 방해하지 않도록)
pub fn set_escape_hotkey(on: bool) {
    unsafe {
        if on {
            let _ = RegisterHotKey(Some(main_hwnd()), HOTKEY_ESCAPE, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
        } else {
            let _ = UnregisterHotKey(Some(main_hwnd()), HOTKEY_ESCAPE);
        }
    }
}

pub fn is_paused() -> bool {
    PAUSED.with(|p| p.get())
}

/// 대시보드가 아닌 페이지(SSO 로그인 등)에 머물러 있을 때. 30분에 한 번만 알린다.
pub fn notify_login_required() {
    if login::is_open() {
        return;
    }
    let recent = LAST_LOGIN_NOTICE.with(|t| t.get().is_some_and(|t| t.elapsed() < Duration::from_secs(30 * 60)));
    if recent {
        return;
    }
    LAST_LOGIN_NOTICE.with(|t| t.set(Some(Instant::now())));
    log!("로그인 필요 알림");
    balloon(Balloon::Login, t!("notice.login_needed"), true);
}

/// 페이지를 몇 분째 열지 못할 때. 30분에 한 번만 알린다.
pub fn notify_unreachable(reason: &str) {
    let recent = LAST_UNREACHABLE_NOTICE.with(|t| t.get().is_some_and(|t| t.elapsed() < Duration::from_secs(30 * 60)));
    if recent {
        return;
    }
    LAST_UNREACHABLE_NOTICE.with(|t| t.set(Some(Instant::now())));
    log!("연결 실패 알림: {reason}");
    balloon(Balloon::None, &t!("notice.unreachable", reason = reason), true);
}

/// 트레이 툴팁을 지금 상태로
pub fn refresh_status() {
    let status = if is_paused() { t!("status.paused").to_string() } else { wall::status() };
    tray::set_tip(main_hwnd(), &format!("DashWall — {status}"));
}

fn balloon(kind: Balloon, text: &str, warning: bool) {
    BALLOON.with(|b| b.set(kind));
    tray::balloon(main_hwnd(), "DashWall", text, warning);
}

pub fn restart_requested() -> bool {
    RESTART.with(|r| r.get())
}

fn check_update(manual: bool) {
    let cmd = if manual { CMD_UPDATE_MANUAL } else { CMD_UPDATE_AUTO };
    if !updater::check_async(main_hwnd(), WM_COMMAND_LATER, cmd) && manual {
        util::message_box(None, t!("update.busy"), MB_ICONINFORMATION);
    }
}

fn on_update_result(manual: bool) {
    let result = updater::take_result();
    match &result {
        Some(updater::Outcome::Installed(v)) => log!("업데이트 설치: v{v}"),
        Some(updater::Outcome::UpToDate) => log!("업데이트 확인: 최신 (v{})", updater::VERSION),
        Some(updater::Outcome::Failed(e)) => log!("업데이트 실패: {e}"),
        None => {}
    }
    match result {
        Some(updater::Outcome::Installed(v)) => balloon(Balloon::Restart, &t!("update.ready", v = v), false),
        Some(updater::Outcome::UpToDate) if manual => {
            let text = t!("update.latest", version = updater::VERSION);
            util::message_box(None, &text, MB_ICONINFORMATION);
        }
        Some(updater::Outcome::Failed(e)) if manual => {
            let text = t!("update.failed", e = e);
            util::message_box(None, &text, MB_ICONWARNING);
        }
        _ => {}
    }
}

fn restart(hwnd: HWND) {
    RESTART.with(|r| r.set(true));
    quit(hwnd);
}

/// 오류는 한 번만, WebView2 이벤트 밖에서 메시지 박스로 알린다.
pub fn report_error(message: &str) {
    log!("오류: {message}");
    if ERROR_SHOWN.with(|e| e.replace(true)) {
        return;
    }
    PENDING_ERROR.with(|p| *p.borrow_mut() = Some(message.to_string()));
    later(CMD_SHOW_ERROR);
}

pub fn after_login() {
    ERROR_SHOWN.with(|e| e.set(false));
    later(CMD_REBUILD);
}

/// 저장하면 바로 배경화면에 적용. 로그인 창은 띄우지 않는다:
/// SSO 로 자동 로그인되는 경우가 많고, 로그인이 필요하면 트레이 알림으로 안내한다.
pub fn after_settings(saved: bool) {
    if !saved {
        return;
    }
    ERROR_SHOWN.with(|e| e.set(false));
    LAST_LOGIN_NOTICE.with(|t| t.set(None)); // 새 URL 이 로그인 필요하면 바로 알리도록
    later(CMD_REBUILD_FRESH);
}

/// WebView2 프로세스가 죽거나 멈췄을 때: 잠시 뒤 배경화면을 다시 만든다.
/// `browser`: 브라우저 프로세스까지 죽어서 환경부터 새로 만들어야 함
pub fn recover(browser: bool) {
    log!("배경화면 복구 예약{}", if browser { " (WebView2 환경부터)" } else { "" });
    if browser {
        RECOVER_BROWSER.with(|b| b.set(true));
    }
    if RECOVER_BACKOFF.with(|b| b.get()) {
        return;
    }
    unsafe {
        SetTimer(Some(main_hwnd()), TIMER_RECOVER, RECOVER_DELAY_MS, None);
    }
}

fn on_recover_timer(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_RECOVER);
    }
    RECOVER_BACKOFF.with(|b| b.set(false));
    // 페이지 자체가 렌더러를 죽이는 경우 무한히 반복하지 않도록
    let too_many = RECOVERIES.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|t| t.elapsed() < RECOVER_WINDOW);
        r.push(Instant::now());
        r.len() > RECOVER_MAX
    });
    if too_many {
        RECOVERIES.with(|r| r.borrow_mut().clear());
        RECOVER_BACKOFF.with(|b| b.set(true));
        log!("복구가 너무 잦아 10분 쉼");
        balloon(Balloon::None, t!("notice.crash_loop"), true);
        unsafe {
            SetTimer(Some(hwnd), TIMER_RECOVER, RECOVER_BACKOFF_MS, None);
        }
        return;
    }
    if RECOVER_BROWSER.with(|b| b.replace(false)) {
        // 죽은 환경에 묶인 창들을 모두 정리하고 환경을 새로 만든다
        wall::exit_interactive();
        login::close();
        settings_ui::close();
        wall::destroy_all();
        if let Err(e) = web::init_environment(&settings::get().browser_arguments) {
            report_error(&t!("error.webview_restart", e = e));
            return;
        }
    }
    wall::rebuild();
}

fn schedule_refresh(ms: u32) {
    unsafe {
        SetTimer(Some(main_hwnd()), TIMER_REFRESH, ms, None);
    }
}

fn on_menu(hwnd: HWND) {
    let ready = updater::installed_version();
    match tray::show_menu(hwnd, is_paused(), ready.as_deref()) {
        tray::ID_LOGIN => login::show(),
        tray::ID_INTERACT => wall::toggle_interactive(),
        tray::ID_REFRESH => wall::reload_all(),
        tray::ID_PAUSE => {
            PAUSED.with(|p| p.set(!p.get()));
            wall::rebuild();
        }
        tray::ID_SETTINGS => settings_ui::show(),
        tray::ID_UPDATE if ready.is_some() => restart(hwnd),
        tray::ID_UPDATE => check_update(true),
        tray::ID_LOGS => {
            let _ = std::fs::create_dir_all(settings::dir());
            util::open(&settings::dir().to_string_lossy());
        }
        tray::ID_EXIT => quit(hwnd),
        _ => {}
    }
}

fn quit(hwnd: HWND) {
    wall::exit_interactive();
    login::close();
    settings_ui::close();
    wall::destroy_all();
    desktop::restore_wallpaper();
    tray::remove(hwnd);
    unsafe { PostQuitMessage(0) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        tray::WM_TRAY => {
            match (lparam.0 as u32) & 0xFFFF {
                WM_LBUTTONDBLCLK => settings_ui::show(),
                NIN_BALLOONUSERCLICK => match BALLOON.with(|b| b.replace(Balloon::None)) {
                    Balloon::Login => login::show(),
                    Balloon::Restart => restart(hwnd),
                    Balloon::None => {}
                },
                WM_RBUTTONUP | WM_CONTEXTMENU => on_menu(hwnd),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_SHOW_SETTINGS => {
            settings_ui::show();
            return LRESULT(0);
        }
        WM_EXIT_APP => {
            log!("제거를 위해 종료");
            quit(hwnd);
            return LRESULT(0);
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_TOGGLE => wall::toggle_interactive(),
                HOTKEY_ESCAPE => wall::exit_interactive(),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_COMMAND_LATER => {
            match wparam.0 {
                CMD_REBUILD => wall::rebuild(),
                CMD_REBUILD_FRESH => wall::rebuild_fresh(),
                CMD_SHOW_ERROR => {
                    if let Some(e) = PENDING_ERROR.with(|p| p.borrow_mut().take()) {
                        util::message_box(None, &e, MB_ICONERROR);
                    }
                }
                CMD_UPDATE_AUTO => on_update_result(false),
                CMD_UPDATE_MANUAL => on_update_result(true),
                _ => {}
            }
            return LRESULT(0);
        }
        // 모니터 추가/해상도/배율 변경: 연달아 오므로 잠시 기다렸다 한 번만
        WM_DISPLAYCHANGE => {
            log!("디스플레이 구성 변경");
            schedule_refresh(1500)
        }
        // 디스플레이 설정에서 배율만 바꾸면 WM_DISPLAYCHANGE 없이 이것만 온다
        WM_SETTINGCHANGE if wparam.0 as u32 == SPI_SETLOGICALDPIOVERRIDE.0 => {
            log!("디스플레이 배율 변경");
            schedule_refresh(1500)
        }
        WM_TIMER if wparam.0 == TIMER_REFRESH => {
            let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
            wall::refresh();
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_VISIBILITY => {
            wall::update_visibility();
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_PERSIST => {
            wall::persist_cookies(true);
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_PROBATION => {
            let _ = KillTimer(Some(hwnd), TIMER_PROBATION);
            updater::confirm();
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_RESUMED => {
            let _ = KillTimer(Some(hwnd), TIMER_RESUMED);
            log!("절전 복귀 후 새로고침");
            wall::reload_all();
            return LRESULT(0);
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK => {
                    log!("화면 잠금");
                    wall::set_locked(true)
                }
                WTS_SESSION_UNLOCK => {
                    log!("화면 잠금 해제");
                    wall::set_locked(false)
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_POWERSETTINGCHANGE if lparam.0 != 0 => {
                    let p = &*(lparam.0 as *const POWERBROADCAST_SETTING);
                    if p.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && p.DataLength >= 1 {
                        // 0 = 꺼짐, 1 = 켜짐, 2 = 어둡게
                        log!("디스플레이 상태 {}", p.Data[0]);
                        wall::set_display_off(p.Data[0] == 0);
                    }
                }
                // 잠든 사이 끊긴 연결(웹소켓 등)을 되살리도록 깨어나면 한 번 새로고침
                PBT_APMRESUMEAUTOMATIC => {
                    SetTimer(Some(hwnd), TIMER_RESUMED, RESUMED_DELAY_MS, None);
                }
                _ => {}
            }
            return LRESULT(1);
        }
        WM_TIMER if wparam.0 == TIMER_RECOVER => {
            on_recover_timer(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_UPDATE => {
            // 첫 확인 뒤로는 주기적으로 (같은 id 로 다시 설정하면 주기만 바뀐다)
            SetTimer(Some(hwnd), TIMER_UPDATE, UPDATE_EVERY_MS, None);
            if settings::get().auto_update && updater::installed_version().is_none() {
                check_update(false);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // Explorer 가 재시작되면 WorkerW 와 함께 배경화면 창도 사라지므로 트레이 아이콘과 배경화면을 다시 만든다
    let taskbar_created = TASKBAR_CREATED.with(|t| t.get());
    if taskbar_created != 0 && msg == taskbar_created {
        log!("탐색기 다시 시작 감지");
        tray::add(hwnd);
        schedule_refresh(2000);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
