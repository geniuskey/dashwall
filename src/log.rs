//! 진단용 로그: %LOCALAPPDATA%\DashWall\dashwall.log
//!
//! 콘솔이 없는 앱이라 사용자 PC 에서 생긴 문제를 알아보려면 기록이 필요하다.
//! 1MB 를 넘으면 dashwall.log.1 로 돌리고 새로 쓴다 (최대 약 2MB).

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_BYTES: u64 = 1024 * 1024;

/// 업데이트 확인 스레드에서도 쓰므로 한 번에 한 줄씩
static LOCK: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    crate::settings::dir().join("dashwall.log")
}

pub fn write(message: &str) {
    let _guard = LOCK.lock();
    let path = path();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = std::fs::create_dir_all(crate::settings::dir());
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    let t = unsafe { GetLocalTime() };
    let _ = writeln!(
        f,
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, message
    );
}

/// format! 처럼 쓰는 로그
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
