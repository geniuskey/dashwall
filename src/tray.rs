use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util;

pub const WM_TRAY: u32 = WM_APP + 1;

pub const ID_LOGIN: usize = 100;
pub const ID_REFRESH: usize = 101;
pub const ID_PAUSE: usize = 102;
pub const ID_SETTINGS: usize = 103;
pub const ID_EXIT: usize = 104;
pub const ID_INTERACT: usize = 105;

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

pub fn add(hwnd: HWND) {
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
    util::copy_wide(&mut d.szTip, "DashWall");
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

pub fn balloon(hwnd: HWND, title: &str, text: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING;
    util::copy_wide(&mut d.szInfoTitle, title);
    util::copy_wide(&mut d.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// 트레이 메뉴를 띄우고 선택한 항목 id 를 돌려준다 (취소 시 0)
pub fn show_menu(hwnd: HWND, paused: bool) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("설정..."));
        let _ = AppendMenuW(menu, MF_STRING, ID_INTERACT, w!("배경화면 조작 모드\tCtrl+Alt+D"));
        let _ = AppendMenuW(menu, MF_STRING, ID_REFRESH, w!("새로고침"));
        let _ = AppendMenuW(menu, MF_STRING | (if paused { MF_CHECKED } else { MF_UNCHECKED }), ID_PAUSE, w!("일시 정지"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_LOGIN, w!("로그인 창 열기"));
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
