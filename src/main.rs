#![windows_subsystem = "windows"]

#[macro_use]
mod i18n;
mod app;
mod desktop;
mod install;
mod log;
mod login;
mod net;
mod settings;
mod settings_ui;
mod tray;
mod updater;
mod util;
mod wall;
mod web;

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR;

fn main() {
    // 콘솔이 없으므로 패닉은 메시지 박스로 알린다.
    std::panic::set_hook(Box::new(|info| {
        log!("패닉: {info}");
        // 되돌린 이전 버전은 이 프로세스가 끝나길 10초까지만 기다리므로, 메시지를 닫은 뒤에 실행한다
        let rollback = updater::can_rollback();
        let text = if rollback {
            t!("error.panic_rollback", version = updater::VERSION, info = info)
        } else {
            t!("error.panic", info = info)
        };
        util::message_box(None, &text, MB_ICONERROR);
        if rollback {
            updater::rollback_on_panic();
        }
    }));

    // 화면 언어: 설정에서 고른 언어, 없으면 Windows 표시 언어
    i18n::set_language(&settings::get().language);

    if std::env::args().any(|a| a == install::UNINSTALL_ARG) {
        install::uninstall();
        return;
    }

    // 업데이트 후 다시 시작: 이전 프로세스(와 WebView2 프로세스)가 끝날 때까지 기다린다
    let restarted = std::env::args().any(|a| a == app::RESTART_ARG);
    let mutex = unsafe {
        let mut tries = 0;
        loop {
            // 단일 인스턴스. 핸들은 프로세스가 끝날 때까지 유지.
            let mutex = CreateMutexW(None, true, w!("Local\\DashWall.SingleInstance"));
            if GetLastError() != ERROR_ALREADY_EXISTS {
                break mutex;
            }
            if let Ok(h) = mutex {
                let _ = CloseHandle(h);
            }
            tries += 1;
            if !restarted {
                install::activate_running();
                return;
            }
            if tries > 50 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };
    if restarted {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    log!(
        "시작 v{} {}{}",
        updater::VERSION,
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        if restarted { " (업데이트 후 다시 시작)" } else { "" }
    );
    // 설치 폴더로 복사한 exe 가 (이 프로세스가 끝나길 기다렸다가) 이어서 뜬다
    if install::self_install() {
        return;
    }
    install::register();
    if let updater::Startup::RolledBack = updater::startup() {
        return; // 되돌린 이전 버전이 (이 프로세스가 끝나길 기다렸다가) 이어서 뜬다
    }

    app::run();

    log!("종료{}", if app::restart_requested() { " (다시 시작)" } else { "" });
    if app::restart_requested() {
        unsafe {
            if let Ok(h) = mutex {
                let _ = CloseHandle(h);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg(app::RESTART_ARG).spawn();
        }
    }
}
