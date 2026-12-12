//! 가려졌을 때 멈추기

use super::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};

thread_local! {
    /// 화면 잠금 / 디스플레이 꺼짐
    static LOCKED: Cell<bool> = const { Cell::new(false) };
    static DISPLAY_OFF: Cell<bool> = const { Cell::new(false) };
}

//
// 배경화면이 보이지 않는 동안(전체 화면·최대화 창, 화면 잠금, 디스플레이 꺼짐) WebView2 를 숨기고
// 렌더러를 멈춰 CPU·GPU·배터리를 아낀다. 페이지 상태는 그대로 남아 다시 보이면 바로 이어진다.

pub fn set_locked(locked: bool) {
    LOCKED.with(|l| l.set(locked));
    update_visibility();
}

pub fn set_display_off(off: bool) {
    DISPLAY_OFF.with(|d| d.set(off));
    update_visibility();
}

/// 주기적으로, 그리고 상태가 바뀔 때 호출
pub fn update_visibility() {
    let pause = settings::get().pause_when_hidden;
    let all_hidden = pause && (LOCKED.with(|l| l.get()) || DISPLAY_OFF.with(|d| d.get()));
    let covers = if pause && !all_hidden { covering_windows() } else { Vec::new() };
    let changes: Vec<(HWND, bool)> = WALLS.with(|w| {
        w.borrow()
            .iter()
            .filter(|x| x.controller.is_some())
            .filter_map(|x| {
                let hide = !is_interactive(x.hwnd) && (all_hidden || covered(&covers, &work_area(&x.rect)));
                (hide != x.hidden).then_some((x.hwnd, hide))
            })
            .collect()
    });
    for (hwnd, hide) in changes {
        set_hidden(hwnd, hide);
    }
    if !all_hidden {
        refresh_shots();
    }
}

pub(super) fn set_hidden(hwnd: HWND, hide: bool) {
    let stale = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        x.hidden = hide;
        Some(std::mem::take(&mut x.stale))
    });
    let (Some(controller), Some(webview)) = (controller_of(hwnd), webview_of(hwnd)) else { return };
    unsafe {
        let _ = controller.SetIsVisible(!hide);
        if hide {
            // 숨긴 뒤에만 멈출 수 있다. 다시 보이게 하면 저절로 깨어난다.
            if let Ok(wv3) = webview.cast::<ICoreWebView2_3>() {
                let _ = wv3.TrySuspend(&webview2_com::TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }
    if !hide && stale == Some(true) {
        reload(hwnd);
    }
}

/// 바탕화면을 덮고 있을 수 있는 창들의 영역: 보이고, 최소화되지 않았고, 다른 가상 데스크톱에 있지 않은 창.
/// 앞에 있는 창만 보면 포커스가 다른 모니터에 있을 때 최대화한 창을 놓치므로 모든 최상위 창을 본다.
/// 바탕화면·작업 표시줄·작업 보기, DashWall 창, 클릭이 통과하는 오버레이(게임 오버레이 등)와 도구 창은 뺀다.
pub(super) fn covering_windows() -> Vec<RECT> {
    let mut out: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect_cover), LPARAM(&mut out as *mut Vec<RECT> as isize));
    }
    out
}

unsafe extern "system" fn collect_cover(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    if let Some(r) = cover_rect(hwnd) {
        (*(lparam.0 as *mut Vec<RECT>)).push(r);
    }
    windows::core::BOOL(1)
}

unsafe fn cover_rect(hwnd: HWND) -> Option<RECT> {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return None;
    }
    let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
    if ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_TRANSPARENT) {
        return None;
    }
    // 다른 가상 데스크톱의 창, 일시 중단된 스토어 앱 창 등은 보이는 것으로 나오지만 실제로는 그려지지 않는다
    let mut cloaked = 0u32;
    let got = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, size_of::<u32>() as u32);
    if got.is_ok() && cloaked != 0 {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == GetCurrentProcessId() {
        return None;
    }
    let mut class = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..len]);
    const SHELL: [&str; 7] = [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "MultitaskingViewFrame",        // Alt+Tab, 작업 보기 (Windows 10)
        "XamlExplorerHostIslandWindow", // Alt+Tab, 작업 보기 (Windows 11)
        "ForegroundStaging",
    ];
    if SHELL.contains(&class.as_str()) {
        return None;
    }
    let mut r = RECT::default();
    GetWindowRect(hwnd, &mut r).ok()?;
    Some(r)
}

/// 모니터의 작업 영역 (작업 표시줄 제외). 최대화한 창은 이 영역을 덮는다.
pub(super) fn work_area(monitor: &RECT) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let m = MonitorFromRect(monitor, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(m, &mut info).as_bool() {
            info.rcWork
        } else {
            *monitor
        }
    }
}

/// 작업 영역을 통째로 덮는 창이 하나라도 있으면 바탕화면이 보이지 않는다
pub(super) fn covered(covers: &[RECT], work: &RECT) -> bool {
    covers.iter().any(|c| contains(c, work))
}

pub(super) fn contains(outer: &RECT, inner: &RECT) -> bool {
    outer.left <= inner.left && outer.top <= inner.top && outer.right >= inner.right && outer.bottom >= inner.bottom
}
