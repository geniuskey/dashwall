#![windows_subsystem = "windows"]

mod app;
mod desktop;
mod login;
mod settings;
mod settings_ui;
mod tray;
mod util;
mod wall;
mod web;

use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR;

fn main() {
    // 콘솔이 없으므로 패닉은 메시지 박스로 알린다.
    std::panic::set_hook(Box::new(|info| {
        util::message_box(None, &format!("예기치 못한 오류로 종료합니다.\n\n{info}"), MB_ICONERROR);
    }));

    unsafe {
        // 단일 인스턴스. 핸들은 프로세스가 끝날 때까지 유지.
        let _mutex = CreateMutexW(None, true, w!("Local\\DashWall.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    app::run();
}
