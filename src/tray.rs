use std::cell::RefCell;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{updater, util};

pub const WM_TRAY: u32 = WM_APP + 1;

pub const ID_LOGIN: usize = 100;
pub const ID_REFRESH: usize = 101;
pub const ID_PAUSE: usize = 102;
pub const ID_SETTINGS: usize = 103;
pub const ID_EXIT: usize = 104;
pub const ID_INTERACT: usize = 105;
pub const ID_UPDATE: usize = 106;
pub const ID_LOGS: usize = 107;

thread_local! {
    /// 툴팁 (지금 상태). Explorer 가 다시 시작해 아이콘을 새로 추가할 때도 그대로 쓴다.
    static TIP: RefCell<String> = RefCell::new("DashWall".into());
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

pub fn add(hwnd: HWND) {
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = util::small_icon();
    TIP.with(|t| util::copy_wide(&mut d.szTip, &t.borrow()));
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

/// 트레이 아이콘에 마우스를 올리면 보이는 글 (최대 127자, 줄바꿈 가능)
pub fn set_tip(hwnd: HWND, text: &str) {
    if TIP.with(|t| *t.borrow() == text) {
        return;
    }
    TIP.with(|t| *t.borrow_mut() = text.to_string());
    let mut d = data(hwnd);
    d.uFlags = NIF_TIP;
    util::copy_wide(&mut d.szTip, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

pub fn balloon(hwnd: HWND, title: &str, text: &str, warning: bool) {
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
    util::copy_wide(&mut d.szInfoTitle, title);
    util::copy_wide(&mut d.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// 트레이 메뉴를 띄우고 선택한 항목 id 를 돌려준다 (취소 시 0).
/// `update_ready`: 설치해 두고 다시 시작을 기다리는 버전
pub fn show_menu(hwnd: HWND, paused: bool, update_ready: Option<&str>) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("설정..."));
        let _ = AppendMenuW(menu, MF_STRING, ID_INTERACT, w!("배경화면 조작 모드\tCtrl+Alt+D"));
        let _ = AppendMenuW(menu, MF_STRING, ID_REFRESH, w!("새로고침"));
        let _ =
            AppendMenuW(menu, MF_STRING | (if paused { MF_CHECKED } else { MF_UNCHECKED }), ID_PAUSE, w!("일시 정지"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_LOGIN, w!("로그인 창 열기"));
        let update = HSTRING::from(match update_ready {
            Some(v) => format!("다시 시작하여 v{v} 적용"),
            None => format!("업데이트 확인 (현재 v{})", updater::VERSION),
        });
        let _ = AppendMenuW(menu, MF_STRING, ID_UPDATE, PCWSTR(update.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_LOGS, w!("로그 폴더 열기"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("종료"));
        // 더블클릭 동작(설정)을 굵게 표시
        let _ = SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // 메뉴 밖을 클릭하면 닫히도록 필요한 처리
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as usize
    }
}
