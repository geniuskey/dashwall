//! 앱 본체: 숨겨진 메인 창(트레이, 디스플레이 변경, Explorer 재시작 감지)과 메시지 루프

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{desktop, login, settings, settings_ui, tray, util, wall, web};

const CLASS: PCWSTR = w!("DashWallMain");
const WM_COMMAND_LATER: u32 = WM_APP + 2;
const TIMER_REFRESH: usize = 1;

const CMD_REBUILD: usize = 1;
const CMD_SHOW_ERROR: usize = 3;

const HOTKEY_TOGGLE: i32 = 1; // Ctrl+Alt+D
const HOTKEY_ESCAPE: i32 = 2; // 조작 모드 중에만 등록

thread_local! {
    static MAIN: Cell<HWND> = Cell::new(HWND::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static LAST_LOGIN_NOTICE: Cell<Option<Instant>> = const { Cell::new(None) };
    static ERROR_SHOWN: Cell<bool> = const { Cell::new(false) };
    static PENDING_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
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
    let hotkey_ok = unsafe { RegisterHotKey(Some(hwnd), HOTKEY_TOGGLE, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'D' as u32) }.is_ok();

    if let Err(e) = web::init_environment(&settings::get().browser_arguments) {
        util::message_box(
            None,
            &format!(
                "WebView2 를 시작하지 못했습니다.\n\
                 WebView2 런타임이 없다면 https://go.microsoft.com/fwlink/p/?LinkId=2124703 에서 설치해 주세요.\n\n{e}"
            ),
            MB_ICONERROR,
        );
        tray::remove(hwnd);
        return;
    }

    if settings::get().url.is_empty() {
        settings_ui::show();
    } else {
        wall::rebuild();
    }
    if !hotkey_ok {
        tray::balloon(hwnd, "DashWall", "Ctrl+Alt+D 를 다른 프로그램이 쓰고 있어 조작 모드 단축키를 등록하지 못했습니다. 트레이 메뉴를 이용하세요.");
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
    tray::balloon(main_hwnd(), "DashWall", "대시보드 로그인이 필요합니다. 여기를 클릭해 로그인하세요.");
}

/// 오류는 한 번만, WebView2 이벤트 밖에서 메시지 박스로 알린다.
pub fn report_error(message: &str) {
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
    later(CMD_REBUILD);
}

fn schedule_refresh(ms: u32) {
    unsafe {
        SetTimer(Some(main_hwnd()), TIMER_REFRESH, ms, None);
    }
}

fn on_menu(hwnd: HWND) {
    match tray::show_menu(hwnd, is_paused()) {
        tray::ID_LOGIN => login::show(),
        tray::ID_INTERACT => wall::toggle_interactive(),
        tray::ID_REFRESH => wall::go_home_all(),
        tray::ID_PAUSE => {
            PAUSED.with(|p| p.set(!p.get()));
            wall::rebuild();
        }
        tray::ID_SETTINGS => settings_ui::show(),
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
                // "로그인이 필요합니다" 알림을 클릭한 경우
                NIN_BALLOONUSERCLICK => login::show(),
                WM_RBUTTONUP | WM_CONTEXTMENU => on_menu(hwnd),
                _ => {}
            }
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
                CMD_SHOW_ERROR => {
                    if let Some(e) = PENDING_ERROR.with(|p| p.borrow_mut().take()) {
                        util::message_box(None, &e, MB_ICONERROR);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        // 모니터 추가/해상도/배율 변경: 연달아 오므로 잠시 기다렸다 한 번만
        WM_DISPLAYCHANGE => schedule_refresh(1500),
        WM_TIMER if wparam.0 == TIMER_REFRESH => {
            let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
            wall::refresh();
            return LRESULT(0);
        }
        _ => {}
    }
    // Explorer 가 재시작되면 WorkerW 와 함께 배경화면 창도 사라지므로 트레이 아이콘과 배경화면을 다시 만든다
    let taskbar_created = TASKBAR_CREATED.with(|t| t.get());
    if taskbar_created != 0 && msg == taskbar_created {
        tray::add(hwnd);
        schedule_refresh(2000);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
