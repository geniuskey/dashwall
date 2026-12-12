//! 새로고침: 서버에 닿는지 먼저 확인하고 다시 읽는다

use super::*;

/// 서버에 닿지 않을 때 다시 확인하는 간격. 확인은 화면을 바꾸지 않으므로 자주 해도 된다.
pub(super) const PROBE_RETRY: Duration = Duration::from_secs(30);
/// 연결 확인이 이만큼 연달아 '안 닿음'이면 한 번은 확인 없이 직접 열어 본다
/// (WebView2 에만 따로 준 프록시 인자 등으로 확인이 잘못 판단해도 영영 멈춰 있지 않도록)
pub(super) const PROBE_BYPASS_EVERY: u32 = 10;

/// 새로고침. 대시보드를 보고 있으면 지금 페이지를 그대로 다시 읽어 조작 모드에서 바꾼 주소(필터·경로)를 지키고,
/// 로그인 페이지에 있으면 설정한 URL(조작 모드에서 옮긴 사이트면 그 페이지)로, 페이지를 열지 못해 마지막 화면을 띄워 둔 상태면 마지막으로 보던 주소로 돌아간다.
/// 먼저 서버에 닿는지 확인해서, 닿지 않으면 지금 화면을 그대로 둔다.
pub(super) fn reload(hwnd: HWND) {
    if is_interactive(hwnd) {
        return; // 조작 중에는 새로고침하지 않는다
    }
    // 가려져 있는 동안은 미뤘다가 다시 보일 때 한 번만
    let wall = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        x.stale |= x.hidden;
        Some((x.hidden, x.probing, x.unreachable))
    });
    let Some((hidden, probing, unreachable)) = wall else { return };
    if hidden || probing {
        return;
    }
    let Some((_, url)) = reload_target(hwnd) else { return };
    if unreachable % PROBE_BYPASS_EVERY == PROBE_BYPASS_EVERY - 1 {
        // 연결 확인이 계속 '안 닿음'이라고 하면 가끔은 직접 열어 본다
        log!("연결 확인 {unreachable}번 실패, 직접 열어 봄");
        update_wall(hwnd, |x| x.unreachable += 1);
        go(hwnd);
        return;
    }
    update_wall(hwnd, |x| x.probing = true);
    let h = hwnd.0 as isize; // HWND 는 Send 가 아니다
    let probe = move || {
        std::thread::spawn(move || {
            let (wparam, lparam) = match net::probe(&url) {
                None => (0, 0),
                Some(error) => (error.0 as usize, 1),
            };
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut _)), WM_PROBE_DONE, WPARAM(wparam), LPARAM(lparam));
            }
        });
    };
    // 다시 읽기 전에 지금 화면을 캡처해 둔다: 이번에 열지 못하면 이것을 대신 보여 준다
    let ok = WALLS.with(|w| w.borrow().iter().any(|x| x.hwnd == hwnd && x.state == State::Ok));
    if ok {
        shoot_if_visible(hwnd, move |_| probe());
    } else {
        probe();
    }
}

/// 새로고침할 때 (지금 페이지를 다시 읽는지, 열 주소)
pub(super) fn reload_target(hwnd: HWND) -> Option<(bool, String)> {
    let (state, url, resume) = WALLS.with(|w| {
        let w = w.borrow();
        let x = w.iter().find(|x| x.hwnd == hwnd)?;
        Some((x.state, x.home.clone(), x.resume.clone()))
    })?;
    let wv = webview_of(hwnd)?;
    Some(reload_plan(state, on_dashboard(hwnd), web::source(&wv), url, resume.as_deref()))
}

/// 대시보드를 보고 있으면 지금 페이지 그대로, 열지 못해 마지막 화면을 띄워 둔 상태면 마지막으로 보던 주소,
/// 로그인 페이지 등에 있으면 기준 주소(home)
pub(super) fn reload_plan(
    state: State,
    on_dashboard: bool,
    source: String,
    home: String,
    resume: Option<&str>,
) -> (bool, String) {
    match state {
        State::Ok | State::Failed { .. } if on_dashboard => (true, source),
        State::Failed { .. } => (false, start_url(&home, resume)),
        _ => (false, home),
    }
}

/// 연결 확인 결과. `error` 가 있으면 서버에 닿지 않았다.
pub(super) fn on_probe_done(hwnd: HWND, error: Option<COREWEBVIEW2_WEB_ERROR_STATUS>) {
    update_wall(hwnd, |x| x.probing = false);
    let Some(error) = error else {
        update_wall(hwnd, |x| x.unreachable = 0);
        go(hwnd);
        return;
    };
    let out = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        let (state, notify) = failed(x.state, error, 0, Instant::now());
        x.state = state;
        x.unreachable += 1;
        Some((notify, x.unreachable))
    });
    let Some((notify, count)) = out else { return };
    if count == 1 {
        log!("서버에 닿지 않아 지금 화면을 그대로 둠 ({}), {}초마다 확인", describe(error, 0), PROBE_RETRY.as_secs());
    }
    unsafe {
        SetTimer(Some(hwnd), TIMER_RETRY, PROBE_RETRY.as_millis() as u32, None);
    }
    if notify {
        app::notify_unreachable(&describe(error, 0));
    }
    update_stamp(hwnd);
    app::refresh_status();
}

/// 실제로 다시 읽는다 (연결 확인을 마친 뒤)
pub(super) fn go(hwnd: HWND) {
    if is_interactive(hwnd) {
        // 확인하는 사이 조작 모드에 들어갔다. 페이지를 열지 못하고 있던 중이면 나중에 다시 시도한다.
        let failed =
            WALLS.with(|w| w.borrow().iter().any(|x| x.hwnd == hwnd && matches!(x.state, State::Failed { .. })));
        if failed {
            unsafe {
                SetTimer(Some(hwnd), TIMER_RETRY, PROBE_RETRY.as_millis() as u32, None);
            }
        }
        return;
    }
    let hidden = WALLS.with(|w| {
        let mut w = w.borrow_mut();
        let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
        x.stale |= x.hidden;
        Some(x.hidden)
    });
    if hidden != Some(false) {
        return;
    }
    let (Some(wv), Some((same_page, url))) = (webview_of(hwnd), reload_target(hwnd)) else { return };
    if same_page {
        web::reload(&wv);
    } else {
        web::navigate(&wv, &url);
    }
}
/// 로그인 페이지·오류 페이지에 머물러 있는 모니터만 설정한 URL 로 다시 연다 (로그인 직후)
pub fn retry_not_ready() {
    // 방금 SSO 로 넘어가 아직 '로그인 필요'로 판정하기 전인 창도 포함
    let walls: Vec<(HWND, State)> = WALLS.with(|w| w.borrow().iter().map(|x| (x.hwnd, x.state)).collect());
    for (h, state) in walls {
        if state != State::Ok || !on_dashboard(h) {
            reload(h);
        }
    }
}

pub fn reload_all() {
    let hwnds: Vec<HWND> = WALLS.with(|w| w.borrow().iter().map(|x| x.hwnd).collect());
    for h in hwnds {
        reload(h);
    }
}
