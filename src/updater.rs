//! 자동 업데이트: GitHub 최신 Release 의 DashWall.exe 를 받아 실행 파일을 바꿔 둔다.
//!
//! 실행 중인 exe 는 지울 수 없지만 이름은 바꿀 수 있다. 그래서 지금 exe 를 `DashWall.exe.old-…` 로
//! 옮기고 받은 파일을 `DashWall.exe` 로 둔다. 바로 다시 시작하거나, 다음 실행(재부팅 등) 때 새 버전이 뜬다.
//!
//! 새 버전이 처음 뜨면 시험 기간(PROBATION) 동안 `DashWall.exe.update` 표식에 이전 exe 를 기억해 둔다.
//! 그 사이 패닉이 나거나, 시험 기간을 넘기지 못한 채 여러 번 다시 시작되면(시작하자마자 죽는 경우)
//! 이전 exe 로 되돌리고 그 버전은 `DashWall.exe.skip` 에 적어 다시 받지 않는다.
//! 시험 기간을 넘기면 표식과 남은 .old 파일을 지운다.
//!
//! 받은 exe 는 같은 Release 에 올린 `DashWall.exe.sha256` 과 비교해, 잘리거나 바뀐 파일로 덮어쓰지 않는다.
//!
//! 네트워크는 WinINet 을 쓴다: Windows 의 프록시 설정(PAC 포함)과 사내 프록시 인증을 그대로 따른다.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::HSTRING;
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinInet::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST_URL: &str = "https://github.com/geniuskey/dashwall/releases/latest";
const DOWNLOAD_URL: &str = "https://github.com/geniuskey/dashwall/releases/download";
const ASSET: &str = "DashWall.exe";
/// `sha256sum` 형식 ("<64자리 16진수>  DashWall.exe")
const CHECKSUM: &str = "DashWall.exe.sha256";

pub enum Outcome {
    UpToDate,
    /// 새 버전으로 exe 를 바꿔 두었다 (다시 시작하면 적용)
    Installed(String),
    Failed(String),
}

static BUSY: AtomicBool = AtomicBool::new(false);
/// 이번 실행 중에 설치해 둔 버전 (다시 시작 대기)
static INSTALLED: Mutex<Option<String>> = Mutex::new(None);
static RESULT: Mutex<Option<Outcome>> = Mutex::new(None);

/// 새 버전이 이 시간 동안 문제없이 돌면 업데이트를 확정한다
pub const PROBATION: Duration = Duration::from_secs(2 * 60);
/// 시험 기간을 넘기지 못한 시작이 이만큼 넘으면 되돌린다
const MAX_FAILED_STARTS: u32 = 3;
const MARKER: &str = ".update";
const SKIP: &str = ".skip";

/// 이번 실행이 업데이트 직후의 시험 기간인지
static PROBATION_ACTIVE: AtomicBool = AtomicBool::new(false);

/// `DashWall.exe.update`: 설치한 버전, 되돌아갈 이전 exe 파일 이름, 시험 기간 중 시작한 횟수
#[derive(Debug, PartialEq)]
struct Pending {
    version: String,
    old: String,
    starts: u32,
}

impl Pending {
    fn parse(text: &str) -> Option<Pending> {
        let mut lines = text.lines().map(str::trim);
        let version = lines.next().filter(|v| !v.is_empty())?.to_string();
        let old = lines.next().filter(|o| !o.is_empty() && !o.contains(['/', '\\']))?.to_string();
        let starts = lines.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        Some(Pending { version, old, starts })
    }

    fn to_text(&self) -> String {
        format!("{}\n{}\n{}\n", self.version, self.old, self.starts)
    }
}

fn read_marker(exe: &Path) -> Option<Pending> {
    Pending::parse(&std::fs::read_to_string(sibling(exe, MARKER)).ok()?)
}

pub enum Startup {
    Normal,
    /// 업데이트 직후: PROBATION 뒤에 `confirm` 을 부른다
    Probation,
    /// 이전 버전으로 되돌리고 그것을 실행했다: 바로 끝낸다
    RolledBack,
}

/// 시작할 때 한 번 (단일 인스턴스를 확보한 뒤)
pub fn startup() -> Startup {
    let Ok(exe) = std::env::current_exe() else { return Startup::Normal };
    let Some(mut p) = read_marker(&exe) else {
        cleanup(None);
        return Startup::Normal;
    };
    if p.version != VERSION {
        // 직접 exe 를 바꿨거나 이미 되돌린 경우: 남은 표식
        let _ = std::fs::remove_file(sibling(&exe, MARKER));
        cleanup(None);
        return Startup::Normal;
    }
    p.starts += 1;
    crate::log!("업데이트 시험 기간: v{VERSION} {}번째 시작", p.starts);
    if p.starts > MAX_FAILED_STARTS {
        if rollback(&exe, &p, "시작에 거듭 실패") {
            return Startup::RolledBack;
        }
        let _ = std::fs::remove_file(sibling(&exe, MARKER));
        return Startup::Normal;
    }
    let _ = std::fs::write(sibling(&exe, MARKER), p.to_text());
    cleanup(Some(&p.old));
    PROBATION_ACTIVE.store(true, Ordering::SeqCst);
    Startup::Probation
}

/// 설치 폴더로 옮겨 실행할 때(`install::self_install`): 시험 기간 표식, 되돌릴 이전 exe, 건너뛸 버전을 함께 옮긴다.
/// 그래야 업데이트 직후 옮겨 간 새 버전이 시작에 실패해도 되돌릴 수 있다.
pub fn carry_over(target: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    let (Some(from), Some(to), Some(name)) = (exe.parent(), target.parent(), target.file_name()) else { return };
    move_file(&sibling(&exe, SKIP), &sibling(target, SKIP));
    // 표식은 설치 폴더의 파일 이름을 따르도록 새로 쓴다 (받은 파일 이름이 DashWall (1).exe 일 수도 있다)
    let _ = std::fs::remove_file(sibling(target, MARKER));
    if let Some(p) = read_marker(&exe).filter(|p| p.version == VERSION) {
        let old = format!("{}.old-carried", name.to_string_lossy());
        if move_file(&from.join(&p.old), &to.join(&old)) {
            let _ = std::fs::write(sibling(target, MARKER), Pending { old, ..p }.to_text());
        }
        let _ = std::fs::remove_file(sibling(&exe, MARKER));
    }
}

fn move_file(src: &Path, dst: &Path) -> bool {
    if !src.is_file() {
        return false;
    }
    std::fs::rename(src, dst).is_ok()
        || std::fs::copy(src, dst).is_ok_and(|_| {
            let _ = std::fs::remove_file(src);
            true
        })
}

/// 시험 기간을 무사히 넘겼다: 업데이트 확정
pub fn confirm() {
    if !PROBATION_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    match read_marker(&exe) {
        Some(p) if p.version == VERSION => {
            let _ = std::fs::remove_file(sibling(&exe, MARKER));
            crate::log!("업데이트 확정: v{VERSION}");
            cleanup(None);
        }
        // 이번 실행 중에 또 새 버전을 설치했다: 그 버전이 되돌아갈 exe(지금 실행 중인 것)는 남긴다
        Some(p) => cleanup(Some(&p.old)),
        None => cleanup(None),
    }
}

/// 시험 기간이고 되돌아갈 이전 exe 가 있으면 그 표식
fn rollback_target() -> Option<(PathBuf, Pending)> {
    if !PROBATION_ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let p = read_marker(&exe).filter(|p| p.version == VERSION)?;
    exe.parent()?.join(&p.old).is_file().then_some((exe, p))
}

/// 패닉 훅에서: 이전 버전으로 되돌릴 수 있는지
pub fn can_rollback() -> bool {
    rollback_target().is_some()
}

/// 패닉 훅에서: 이전 버전으로 되돌리고 실행한다. 되돌렸으면 true.
pub fn rollback_on_panic() -> bool {
    rollback_target().is_some_and(|(exe, p)| rollback(&exe, &p, "패닉"))
}

/// 지금 exe 를 치우고 이전 exe 를 제자리에 둔 뒤 실행한다
fn rollback(exe: &Path, p: &Pending, why: &str) -> bool {
    let Some(dir) = exe.parent() else { return false };
    let old = dir.join(&p.old);
    if !old.is_file() {
        crate::log!("되돌릴 이전 버전이 없음: {}", old.display());
        return false;
    }
    // 실행 중인 exe 는 지울 수 없으니 .old-… 로 옮겨 두면 다음 정리 때 지워진다
    let bad = sibling(exe, &format!(".old-bad-{VERSION}"));
    let _ = std::fs::remove_file(&bad);
    if std::fs::rename(exe, &bad).is_err() {
        return false;
    }
    if std::fs::rename(&old, exe).is_err() {
        let _ = std::fs::rename(&bad, exe);
        return false;
    }
    let _ = std::fs::remove_file(sibling(exe, MARKER));
    let _ = std::fs::write(sibling(exe, SKIP), VERSION);
    PROBATION_ACTIVE.store(false, Ordering::SeqCst);
    crate::log!("v{VERSION} 에서 {why}: 이전 버전({})으로 되돌림", p.old);
    let _ = std::process::Command::new(exe).arg(crate::app::RESTART_ARG).spawn();
    true
}

/// 되돌린 적 있는 버전 (다시 받지 않는다)
fn skipped_version() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let v = std::fs::read_to_string(sibling(&exe, SKIP)).ok()?;
    Some(v.trim().to_string()).filter(|v| !v.is_empty())
}

pub fn installed_version() -> Option<String> {
    INSTALLED.lock().ok()?.clone()
}

/// 백그라운드에서 확인·설치하고, 끝나면 `hwnd` 에 `msg(wparam, 0)` 을 보낸다. 결과는 `take_result` 로.
/// 이미 확인 중이면 false.
pub fn check_async(hwnd: HWND, msg: u32, wparam: usize) -> bool {
    if BUSY.swap(true, Ordering::SeqCst) {
        return false;
    }
    let hwnd = hwnd.0 as isize; // HWND 는 Send 가 아니다
    std::thread::spawn(move || {
        let outcome = check().unwrap_or_else(Outcome::Failed);
        if let Outcome::Installed(v) = &outcome {
            if let Ok(mut i) = INSTALLED.lock() {
                *i = Some(v.clone());
            }
        }
        if let Ok(mut r) = RESULT.lock() {
            *r = Some(outcome);
        }
        BUSY.store(false, Ordering::SeqCst);
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(wparam), LPARAM(0));
        }
    });
    true
}

pub fn take_result() -> Option<Outcome> {
    RESULT.lock().ok()?.take()
}

fn check() -> Result<Outcome, String> {
    let latest = latest_version()?;
    let current = installed_version().unwrap_or_else(|| VERSION.to_string());
    if !is_newer(&latest, &current) || skipped_version().as_deref() == Some(latest.as_str()) {
        return Ok(Outcome::UpToDate);
    }
    let base = format!("{DOWNLOAD_URL}/v{latest}");
    let expected = expected_sha256(&format!("{base}/{CHECKSUM}"))?;
    let exe = download(&format!("{base}/{ASSET}"))?;
    if sha256_hex(&exe)? != expected {
        return Err(t!("update.err.checksum_mismatch").into());
    }
    install(&exe, &latest).map_err(|e| t!("update.err.replace", e = e))?;
    Ok(Outcome::Installed(latest))
}

/// releases/latest 가 돌려주는 .../releases/tag/vX.Y.Z 주소에서 버전을 얻는다 (API 호출 횟수 제한을 피함)
fn latest_version() -> Result<String, String> {
    let (status, location, _) = request(LATEST_URL, false)?;
    let tag = location
        .filter(|_| (300..400).contains(&status))
        .and_then(|l| l.rsplit_once("/tag/").map(|(_, t)| t.to_string()))
        .ok_or_else(|| t!("update.err.latest", status = status))?;
    let v = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if parse(&v).is_empty() {
        return Err(t!("update.err.tag", tag = tag));
    }
    Ok(v)
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let (status, _, body) = request(url, true)?;
    if status != 200 {
        return Err(t!("update.err.download", status = status));
    }
    // 잘린 파일이나 오류 페이지로 exe 를 덮어쓰지 않도록
    if body.len() < 64 * 1024 || !body.starts_with(b"MZ") {
        return Err(t!("update.err.not_exe").into());
    }
    Ok(body)
}

fn expected_sha256(url: &str) -> Result<String, String> {
    let (status, _, body) = request(url, true)?;
    if status != 200 {
        return Err(t!("update.err.checksum_download", status = status));
    }
    parse_checksum(&String::from_utf8_lossy(&body)).ok_or_else(|| t!("update.err.checksum_format").into())
}

/// "<hex>  파일이름" 또는 "<hex>" 에서 소문자 16진수 64자리
fn parse_checksum(text: &str) -> Option<String> {
    let hex = text.trim_start_matches('\u{feff}').split_whitespace().next()?.to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

fn sha256_hex(bytes: &[u8]) -> Result<String, String> {
    let mut digest = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    if status.is_err() {
        return Err(t!("update.err.sha256", code = format!("0x{:08X}", status.0)));
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn install(bytes: &[u8], version: &str) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    // 이번 실행 중에 이미 한 번 설치했다면(아직 다시 시작 전) 되돌아갈 곳은 지금 실행 중인 그 exe 그대로
    let earlier = read_marker(&exe).filter(|p| installed_version().as_deref() == Some(p.version.as_str()));
    let new = sibling(&exe, ".new");
    std::fs::write(&new, bytes)?;
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let old = sibling(&exe, &format!(".old-{millis}"));
    if let Err(e) = std::fs::rename(&exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    let old_name = match earlier {
        Some(p) => p.old,
        None => old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    };
    let marker = Pending { version: version.to_string(), old: old_name, starts: 0 };
    std::fs::write(sibling(&exe, MARKER), marker.to_text())?;
    Ok(())
}

/// 이전 업데이트에서 남은 DashWall.exe.old-… / .new 파일 정리. `keep`: 되돌릴 때 쓸 파일 이름
fn cleanup(keep: Option<&str>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let old_prefix = format!("{name}.old").to_ascii_lowercase();
    let new_name = format!("{name}.new").to_ascii_lowercase();
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if keep.is_some_and(|k| k.eq_ignore_ascii_case(&n)) {
            continue;
        }
        if n.starts_with(&old_prefix) || n == new_name {
            let _ = std::fs::remove_file(e.path()); // 다른 세션에서 실행 중이면 실패: 다음에 다시
        }
    }
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut s = exe.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn parse(v: &str) -> Vec<u64> {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.unwrap_or_default()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (a, b) = (parse(candidate), parse(current));
    !a.is_empty() && a > b
}

// ---------- WinINet ----------

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = InternetCloseHandle(self.0);
            }
        }
    }
}

/// GET 요청. (상태 코드, Location 헤더, 본문). follow_redirects 가 false 면 본문은 읽지 않는다.
fn request(url: &str, follow_redirects: bool) -> Result<(u32, Option<String>, Vec<u8>), String> {
    // WinINet 오류(12xxx)는 시스템 메시지에 없으므로 코드로 알린다
    let fail = |what: &str| t!("update.err.step", what = what, code = unsafe { GetLastError().0 });
    unsafe {
        let agent = HSTRING::from(format!("DashWall/{VERSION}"));
        let session = Handle(InternetOpenW(&agent, INTERNET_OPEN_TYPE_PRECONFIG.0, None, None, 0));
        if session.0.is_null() {
            return Err(fail(t!("update.err.step.internet")));
        }
        let timeout: u32 = 30_000;
        for option in [INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT] {
            let _ = InternetSetOptionW(Some(session.0), option, Some(&timeout as *const u32 as *const _), 4);
        }
        let mut flags =
            INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_NO_COOKIES | INTERNET_FLAG_NO_UI;
        if !follow_redirects {
            flags |= INTERNET_FLAG_NO_AUTO_REDIRECT;
        }
        let req = Handle(InternetOpenUrlW(session.0, &HSTRING::from(url), None, flags, None));
        if req.0.is_null() {
            return Err(fail(t!("update.err.step.server")));
        }

        let mut status: u32 = 0;
        let mut len = 4u32;
        HttpQueryInfoW(
            req.0,
            HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER,
            Some(&mut status as *mut u32 as *mut _),
            &mut len,
            None,
        )
        .map_err(|e| t!("update.err.read_response", e = e.message()))?;

        let mut buf = [0u16; 2048];
        let mut len = (buf.len() * 2) as u32;
        let location = HttpQueryInfoW(req.0, HTTP_QUERY_LOCATION, Some(buf.as_mut_ptr() as *mut _), &mut len, None)
            .ok()
            .map(|_| String::from_utf16_lossy(&buf[..(len as usize / 2)]));

        let mut body = Vec::new();
        if follow_redirects {
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                let mut read = 0u32;
                InternetReadFile(req.0, chunk.as_mut_ptr() as *mut _, chunk.len() as u32, &mut read)
                    .map_err(|e| t!("update.err.downloading", e = e.message()))?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read as usize]);
                if body.len() > 64 * 1024 * 1024 {
                    return Err(t!("update.err.too_large").into());
                }
            }
            let mut expected: u32 = 0;
            let mut len = 4u32;
            let has_length = HttpQueryInfoW(
                req.0,
                HTTP_QUERY_CONTENT_LENGTH | HTTP_QUERY_FLAG_NUMBER,
                Some(&mut expected as *mut u32 as *mut _),
                &mut len,
                None,
            )
            .is_ok();
            if has_length && expected as usize != body.len() {
                return Err(t!("update.err.dropped").into());
            }
        }
        Ok((status, location, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("0.0.6", "0.0.5"));
        assert!(is_newer("0.1.0", "0.0.9"));
        assert!(is_newer("0.0.10", "0.0.9"));
        assert!(!is_newer("0.0.5", "0.0.5"));
        assert!(!is_newer("0.0.4", "0.0.5"));
        assert!(!is_newer("garbage", "0.0.5"));
        assert!(is_newer("1.0.0-beta", "0.9.0"));
    }

    #[test]
    fn marker() {
        let p = Pending { version: "0.0.8".into(), old: "DashWall.exe.old-123".into(), starts: 2 };
        assert_eq!(Pending::parse(&p.to_text()), Some(p));
        assert_eq!(
            Pending::parse("0.0.8\r\nDashWall.exe.old-1\r\n"),
            Some(Pending { version: "0.0.8".into(), old: "DashWall.exe.old-1".into(), starts: 0 })
        );
        assert_eq!(Pending::parse("0.0.8\n..\\evil.exe\n0"), None);
        assert_eq!(Pending::parse("0.0.8"), None);
        assert_eq!(Pending::parse(""), None);
    }

    #[test]
    fn checksum_file() {
        let h = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let lower = h.to_ascii_lowercase();
        assert_eq!(parse_checksum(&format!("{h}  DashWall.exe\r\n")), Some(lower.clone()));
        assert_eq!(parse_checksum(&format!("\u{feff}{h}")), Some(lower.clone()));
        assert_eq!(parse_checksum(&format!("{h} *DashWall.exe")), Some(lower));
        assert_eq!(parse_checksum(""), None);
        assert_eq!(parse_checksum("abc  DashWall.exe"), None);
        assert_eq!(parse_checksum(&format!("{}  DashWall.exe", "z".repeat(64))), None);
    }

    #[test]
    fn sha256() {
        assert_eq!(sha256_hex(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(b"").unwrap(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }
}
