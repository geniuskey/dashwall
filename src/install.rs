//! 설치 프로그램 없이 exe 하나로 설치·제거한다 (관리자 권한 없이, 현재 사용자에게만).
//!
//! - 받은 exe 를 어디서 실행하든 `%LOCALAPPDATA%\Programs\DashWall\DashWall.exe` 로 복사하고 그것을 실행한다.
//!   자동 실행·자동 업데이트가 늘 같은 경로를 쓰므로, 받은 파일(다운로드 폴더 등)은 지워도 된다.
//! - 시작 메뉴 바로가기와 "설치된 앱"(프로그램 추가/제거) 항목을 만든다.
//!   설치된 exe 가 시작할 때마다 항목의 버전을 고쳐 두므로, 자동 업데이트 뒤에도 버전이 맞다.
//! - `DashWall.exe --uninstall` (설치된 앱 목록의 제거): 실행 중인 DashWall 을 끝내고
//!   자동 실행·바로가기·항목·설정·로그인 정보·설치 폴더를 모두 지운다.
//!
//! 설정과 WebView2 데이터는 설치 폴더가 아니라 `%LOCALAPPDATA%\DashWall` 에 있다 (`settings::dir`).

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, PostMessageW, ASFW_ANY, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_ICONWARNING, MB_YESNO,
};

use crate::{app, settings, updater, util};

/// 이 실행 파일을 제거 모드로 실행하는 인자 (설치된 앱 목록의 "제거")
pub const UNINSTALL_ARG: &str = "--uninstall";

const EXE: &str = "DashWall.exe";
const UNINSTALL_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DashWall");
const HOMEPAGE: &str = "https://pages.euiyun.com/dashwall/";

/// `%LOCALAPPDATA%\Programs\DashWall` (사용자별 프로그램 폴더, FOLDERID_UserProgramFiles)
fn install_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("DashWall"))
}

fn shortcut() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft\\Windows\\Start Menu\\Programs")
            .join("DashWall.lnk"),
    )
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        _ => false,
    }
}

/// 지금 실행 중인 exe 가 설치 폴더에 있는지
fn running_installed() -> bool {
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else { return false };
    exe.parent().is_some_and(|p| same_dir(p, &dir))
}

/// 설치 폴더 밖에서 실행됐으면 설치 폴더로 복사하고 그것을 실행한다. 그랬으면 true (이 프로세스는 끝낸다).
/// 복사·실행에 실패하면 false: 지금 자리에서 그대로 실행한다.
pub fn self_install() -> bool {
    // cargo run 으로 띄운 개발 빌드는 설치하지 않는다
    if cfg!(debug_assertions) || running_installed() {
        return false;
    }
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else { return false };
    let target = dir.join(EXE);
    let existing = target.is_file();
    // 이미 더 새 버전이 설치돼 있으면(받아 둔 옛 exe 를 다시 실행한 경우) 덮어쓰지 않고 그것을 실행한다
    let keep = existing && installed_version().is_some_and(|v| updater::is_newer(&v, updater::VERSION));
    if !keep {
        if let Err(e) = copy_exe(&exe, &dir, &target) {
            crate::log!("설치 실패 ({}): {e}", target.display());
            return false;
        }
        updater::carry_over(&target);
        if let Err(e) = create_shortcut(&target) {
            crate::log!("시작 메뉴 바로가기를 만들지 못함: {e}");
        }
        if !existing && settings::is_first_run() {
            settings::set_autostart_path(&target);
        }
        crate::log!("설치: {} → {}", exe.display(), target.display());
    }
    match std::process::Command::new(&target).arg(app::RESTART_ARG).spawn() {
        Ok(_) => true,
        Err(e) => {
            crate::log!("설치한 exe 를 실행하지 못함: {e}");
            false
        }
    }
}

fn copy_exe(exe: &Path, dir: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // 잘린 파일이 남지 않도록 옆에 복사한 뒤 한 번에 바꾼다
    let new = dir.join(format!("{EXE}.new"));
    std::fs::copy(exe, &new)?;
    std::fs::rename(&new, target).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

fn create_shortcut(target: &Path) -> windows::core::Result<()> {
    let Some(path) = shortcut() else { return Ok(()) };
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetDescription(w!("웹페이지를 바탕화면 배경으로 띄우기"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
    }
}

/// 설치된 exe 가 시작할 때마다: 설치된 앱 항목(버전 등)을 고치고, 자동 실행이 이 exe 를 가리키게 한다
pub fn register() {
    if !running_installed() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    if settings::autostart_enabled() {
        // 예전에 다른 폴더에서 실행하며 켠 자동 실행을 이 exe 로 옮긴다
        settings::set_autostart_path(&exe);
    }
    let exe_s = exe.display().to_string();
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    set_str("DisplayName", "DashWall");
    set_str("DisplayVersion", updater::VERSION);
    set_str("Publisher", "geniuskey");
    set_str("DisplayIcon", &exe_s);
    set_str("InstallLocation", &dir);
    set_str("UninstallString", &format!("\"{exe_s}\" {UNINSTALL_ARG}"));
    set_str("URLInfoAbout", HOMEPAGE);
    set_dword("EstimatedSize", size_kb);
    set_dword("NoModify", 1);
    set_dword("NoRepair", 1);
    remove_legacy_copy();
}

/// 예전 안내대로 데이터 폴더(`%LOCALAPPDATA%\DashWall`)에 두고 쓰던 exe 는 설치 폴더로 옮겨 왔으니 지운다.
/// (설치된 exe 가 단일 인스턴스를 잡고 있으므로 그 exe 는 실행 중이 아니다)
fn remove_legacy_copy() {
    let Ok(entries) = std::fs::read_dir(settings::dir()) else { return };
    let prefix = EXE.to_ascii_lowercase();
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        let ours = n == prefix || n.starts_with(&format!("{prefix}."));
        if ours && std::fs::remove_file(e.path()).is_ok() {
            crate::log!("예전 위치의 exe 정리: {}", e.path().display());
        }
    }
}

fn set_str(name: &str, value: &str) {
    let data: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr() as *const _),
            (data.len() * 2) as u32,
        );
    }
}

fn set_dword(name: &str, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            &HSTRING::from(name),
            REG_DWORD.0,
            Some(&value as *const u32 as *const _),
            4,
        );
    }
}

/// 설치된 앱 항목에 적힌 버전 (설치된 exe 가 마지막으로 시작했을 때의 버전)
fn installed_version() -> Option<String> {
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            w!("DisplayVersion"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..(len as usize / 2)]);
    Some(s.trim_end_matches('\0').trim().to_string()).filter(|v| !v.is_empty())
}

/// 이미 실행 중인 DashWall 에 설정 창을 띄우게 한다 (두 번째로 실행했을 때)
pub fn activate_running() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(app::CLASS, PCWSTR::null()) {
            // 설정 창이 다른 창 뒤에 숨지 않도록 앞으로 나올 권한을 넘긴다
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = PostMessageW(Some(hwnd), app::WM_SHOW_SETTINGS, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn uninstall() {
    let answer = util::message_box(
        None,
        "DashWall 을 제거할까요?\n\n자동 실행, 시작 메뉴 바로가기, 설정과 로그인 정보도 함께 지웁니다.",
        MB_YESNO | MB_ICONQUESTION,
    );
    if answer != IDYES {
        return;
    }
    stop_running();

    settings::set_autostart(false);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, UNINSTALL_KEY);
    }
    if let Some(lnk) = shortcut() {
        let _ = std::fs::remove_file(lnk);
    }
    // WebView2 프로세스가 늦게 끝나 파일을 잡고 있을 수 있어 몇 번 다시 시도한다
    let data = settings::dir();
    let data_removed = retry(|| !data.exists() || std::fs::remove_dir_all(&data).is_ok());

    let install = install_dir().filter(|d| d.exists());
    let self_in_install = running_installed();
    if let Some(dir) = install.as_ref().filter(|_| !self_in_install) {
        let _ = retry(|| std::fs::remove_dir_all(dir).is_ok());
    }

    let text = if data_removed {
        "DashWall 을 제거했습니다.".to_string()
    } else {
        format!("DashWall 을 제거했습니다.\n\n일부 파일을 지우지 못했습니다. 직접 지워 주세요:\n{}", data.display())
    };
    util::message_box(None, &text, if data_removed { MB_ICONINFORMATION } else { MB_ICONWARNING });

    // 실행 중인 exe 는 지울 수 없으므로, 이 프로세스가 끝난 뒤 cmd 가 설치 폴더를 지운다
    if let Some(dir) = install.filter(|_| self_in_install) {
        let _ = std::process::Command::new("cmd.exe")
            .arg("/d")
            .arg("/c")
            .raw_arg(format!("\"ping -n 4 127.0.0.1 >nul & rd /s /q \"{}\"\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn();
    }
}

/// 실행 중인 DashWall 을 끝내고(배경화면 복원 포함) 끝날 때까지 기다린다
fn stop_running() {
    unsafe {
        let Ok(hwnd) = FindWindowW(app::CLASS, PCWSTR::null()) else { return };
        let _ = PostMessageW(Some(hwnd), app::WM_EXIT_APP, WPARAM(0), LPARAM(0));
        for _ in 0..75 {
            std::thread::sleep(Duration::from_millis(200));
            if FindWindowW(app::CLASS, PCWSTR::null()).is_err() {
                break;
            }
        }
    }
    // WebView2 프로세스가 끝날 시간
    std::thread::sleep(Duration::from_secs(2));
}

fn retry(mut f: impl FnMut() -> bool) -> bool {
    for i in 0..10 {
        if f() {
            return true;
        }
        if i < 9 {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    false
}
