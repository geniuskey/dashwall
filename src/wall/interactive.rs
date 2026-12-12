//! 조작 모드 (Ctrl+Alt+D)

use super::*;

pub(super) const BADGE_SHOW: &str = r#"(() => {
  let b = document.getElementById('__dashwall_badge');
  if (!b) {
    b = document.createElement('div');
    b.id = '__dashwall_badge';
    b.textContent = __BADGE_TEXT__;
    Object.assign(b.style, {position:'fixed', top:'14px', left:'50%', transform:'translateX(-50%)',
      zIndex:'2147483647', background:'rgba(0,103,192,.94)', color:'#fff', padding:'8px 18px',
      borderRadius:'18px', font:'600 13px "Segoe UI","Malgun Gothic",sans-serif',
      boxShadow:'0 4px 16px rgba(0,0,0,.3)', pointerEvents:'none', transition:'opacity .4s'});
    document.documentElement.appendChild(b);
  }
  b.style.opacity = '1';
  clearTimeout(window.__dashwall_badge_t);
  window.__dashwall_badge_t = setTimeout(() => { b.style.opacity = '0'; }, 4000);
})();"#;

pub(super) const BADGE_HIDE: &str = "document.getElementById('__dashwall_badge')?.remove();";

thread_local! {
    /// 조작 모드인 배경화면 창
    static INTERACTIVE: Cell<Option<HWND>> = const { Cell::new(None) };
    /// 조작 모드에 들어가기 전에 앞에 있던 창 (나올 때 돌려준다)
    static PREV_FOREGROUND: Cell<Option<HWND>> = const { Cell::new(None) };
}

//
// 배경화면 창을 WorkerW 에서 떼어 일반 최상위 창으로 맨 앞에 띄우고 입력을 받게 한다.
// 같은 페이지 그대로이므로 조작한 상태가 배경화면에도 남는다.

pub(super) fn is_interactive(hwnd: HWND) -> bool {
    INTERACTIVE.with(|i| i.get()) == Some(hwnd)
}

pub fn toggle_interactive() {
    if INTERACTIVE.with(|i| i.get()).is_some() {
        exit_interactive();
    } else {
        enter_interactive();
    }
}

/// 마우스 커서가 있는 모니터의 배경화면 (없으면 첫 번째)
pub(super) fn wall_under_cursor() -> Option<(HWND, RECT)> {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    WALLS.with(|w| {
        let w = w.borrow();
        let inside = |r: &RECT| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
        w.iter().find(|x| inside(&x.rect)).or(w.first()).filter(|x| x.controller.is_some()).map(|x| (x.hwnd, x.rect))
    })
}

pub(super) fn enter_interactive() {
    let Some((hwnd, r)) = wall_under_cursor() else { return };
    let Some(controller) = controller_of(hwnd) else { return };
    let prev = unsafe { GetForegroundWindow() };
    PREV_FOREGROUND.with(|p| p.set((!prev.is_invalid()).then_some(prev)));
    INTERACTIVE.with(|i| i.set(Some(hwnd)));
    set_hidden(hwnd, false);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_CHILD.0 as isize)) | WS_POPUP.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, WS_EX_TOOLWINDOW.0 as isize);
        let _ = SetParent(hwnd, None);
        let _ = EnableWindow(hwnd, true);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        let _ = SetForegroundWindow(hwnd);
        let _ = controller.NotifyParentWindowPositionChanged();
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        SetTimer(Some(hwnd), TIMER_IDLE, 1000, None);
    }
    app::set_escape_hotkey(true);
    if let Some(wv) = webview_of(hwnd) {
        let text = t!("wall.interact_badge");
        web::execute_script(&wv, &BADGE_SHOW.replace("__BADGE_TEXT__", &serde_json::Value::from(text).to_string()));
    }
}

/// 조작 모드 표시만 정리 (창은 곧 없어질 때)
pub(super) fn leave_interactive_state() -> Option<HWND> {
    let hwnd = INTERACTIVE.with(|i| i.take())?;
    app::set_escape_hotkey(false);
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_IDLE);
    }
    Some(hwnd)
}

pub fn exit_interactive() {
    let Some(hwnd) = leave_interactive_state() else { return };
    let wall =
        WALLS.with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd).map(|x| (x.host, x.rect, x.controller.clone())));
    let Some((host, r, controller)) = wall else { return };

    // 조작 중에 Explorer 가 재시작됐으면 붙일 곳이 없으니 새로 만든다
    if !unsafe { IsWindow(Some(host)).as_bool() } {
        rebuild();
        return;
    }
    if let Some(wv) = webview_of(hwnd) {
        web::execute_script(&wv, BADGE_HIDE);
    }
    // Esc / Ctrl+Alt+D 로 나올 때는 아직 이 창(안의 WebView)이 포커스를 쥐고 있다. 그대로 바탕화면의
    // 자식으로 넣으면 포커스가 배경화면 안에 남아 다음 Ctrl+Alt+D 에서 앞으로 나오지 못하므로,
    // 붙이기 전에 원래 앞에 있던 창(없으면 바탕화면)에 포커스를 돌려준다.
    let prev = PREV_FOREGROUND.with(|p| p.take());
    unsafe {
        if GetForegroundWindow() == hwnd {
            let back = prev
                .filter(|&w| w != hwnd && IsWindow(Some(w)).as_bool() && IsWindowVisible(w).as_bool())
                .unwrap_or_else(|| GetShellWindow());
            let _ = SetForegroundWindow(back);
        }
    }
    let (x, y) = desktop::to_client(host, r.left, r.top);
    unsafe {
        let _ = EnableWindow(hwnd, false);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !(WS_POPUP.0 as isize)) | WS_CHILD.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 as isize);
        let _ = SetParent(hwnd, Some(host));
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            x,
            y,
            r.right - r.left,
            r.bottom - r.top,
            SWP_SHOWWINDOW | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
        if let Some(c) = controller {
            let _ = c.NotifyParentWindowPositionChanged();
        }
    }
}

/// 마지막 입력 후 지난 시간(초) — 시스템 전체 기준
pub(super) fn idle_seconds() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime) / 1000
    }
}

/// WndProc 안에서 창을 옮기지 않도록 메시지로 미룬다
pub(super) fn exit_interactive_later(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_EXIT_INTERACTIVE, WPARAM(0), LPARAM(0));
    }
}

pub(super) const WM_EXIT_INTERACTIVE: u32 = WM_APP + 30;
