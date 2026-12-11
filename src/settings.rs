use std::cell::RefCell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

/// %LOCALAPPDATA%\DashWall\settings.json (C# 버전 v0.0.1 과 같은 형식)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub url: String,
    /// 대시보드 URL 로 다시 이동하는 주기(분). 0 이면 안 함.
    pub reload_minutes: u32,
    pub zoom_percent: u32,
    pub all_monitors: bool,
    pub hide_scrollbars: bool,
    /// 로그인 완료 시 세션 쿠키에 만료일을 붙여 재부팅 후에도 유지
    pub persist_session_cookies: bool,
    pub persist_days: u32,
    /// WebView2 추가 인자. 재시작 후 적용.
    pub browser_arguments: String,
    /// 조작 모드(Ctrl+Alt+D)에서 입력이 없으면 배경화면으로 돌아가는 시간(초)
    pub interactive_timeout_seconds: u32,
    /// GitHub Release 에 새 버전이 나오면 받아서 설치
    pub auto_update: bool,
    /// 모니터별 설정. 목록에 없는 모니터는 주 모니터이거나 AllMonitors 면 기본 URL 을 표시.
    pub monitors: Vec<MonitorSetting>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MonitorSetting {
    /// Windows 디스플레이 이름 (예: \\.\DISPLAY1)
    pub id: String,
    pub enabled: bool,
    /// 비어 있으면 기본 URL
    pub url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            url: String::new(),
            reload_minutes: 30,
            zoom_percent: 100,
            all_monitors: false,
            hide_scrollbars: true,
            persist_session_cookies: true,
            persist_days: 30,
            browser_arguments: String::new(),
            interactive_timeout_seconds: 60,
            auto_update: true,
            monitors: Vec::new(),
        }
    }
}

impl Settings {
    /// 이 모니터에 띄울 URL. None 이면 표시하지 않음.
    pub fn url_for(&self, m: &crate::desktop::Monitor) -> Option<String> {
        match self.monitors.iter().find(|x| x.id == m.id) {
            Some(x) if !x.enabled => None,
            Some(x) if !x.url.trim().is_empty() => Some(x.url.trim().to_string()),
            Some(_) => Some(self.url.clone()),
            None => (m.primary || self.all_monitors).then(|| self.url.clone()),
        }
    }

    /// 기본 URL + 모니터별 URL (중복 제거)
    pub fn all_urls(&self) -> Vec<String> {
        let mut urls = vec![self.url.clone()];
        for m in &self.monitors {
            let u = m.url.trim();
            if m.enabled && !u.is_empty() && !urls.iter().any(|x| same_url(x, u)) {
                urls.push(u.to_string());
            }
        }
        urls.retain(|u| !u.is_empty());
        urls
    }

    pub fn sanitize(mut self) -> Self {
        self.reload_minutes = self.reload_minutes.min(1440);
        self.zoom_percent = self.zoom_percent.clamp(25, 400);
        self.persist_days = self.persist_days.clamp(1, 365);
        self.browser_arguments = self.browser_arguments.trim().to_string();
        self.interactive_timeout_seconds = self.interactive_timeout_seconds.clamp(10, 3600);
        self
    }
}

thread_local! {
    static CURRENT: RefCell<Settings> = RefCell::new(load());
}

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("DashWall")
}

fn file() -> PathBuf {
    dir().join("settings.json")
}

fn load() -> Settings {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str::<Settings>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
        .sanitize()
}

pub fn get() -> Settings {
    CURRENT.with(|c| c.borrow().clone())
}

pub fn save(s: Settings) -> std::io::Result<()> {
    let s = s.sanitize();
    std::fs::create_dir_all(dir())?;
    std::fs::write(file(), serde_json::to_string_pretty(&s).unwrap_or_default())?;
    CURRENT.with(|c| *c.borrow_mut() = s);
    Ok(())
}

// ---------- URL ----------

/// "dash.corp.com/x" 처럼 스킴이 없으면 https:// 를 붙이고, http(s) 절대 URL 만 허용
pub fn normalize_url(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let lower = s.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    host_of(&s).filter(|h| !h.is_empty())?;
    Some(s)
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if host_port.starts_with('[') {
        host_port.split(']').next()?.to_string() + "]"
    } else {
        host_port.split(':').next()?.to_string()
    };
    Some(host.to_ascii_lowercase())
}

pub fn same_host(a: &str, b: &str) -> bool {
    matches!((host_of(a), host_of(b)), (Some(x), Some(y)) if x == y)
}

/// 끝의 '/' 차이는 같은 주소로 본다
pub fn same_url(a: &str, b: &str) -> bool {
    a.trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/'))
}

// ---------- 자동 실행 (HKCU\...\Run) ----------

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("DashWall");

pub fn autostart_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

pub fn set_autostart(enable: bool) {
    unsafe {
        if enable {
            let Ok(exe) = std::env::current_exe() else { return };
            let value: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(Some(0)).collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_NAME,
                REG_SZ.0,
                Some(value.as_ptr() as *const _),
                (value.len() * 2) as u32,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
        }
    }
}
