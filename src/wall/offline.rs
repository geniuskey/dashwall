//! 화면 캡처, 페이지를 열지 못할 때 띄우는 마지막 화면, 갱신 시각 표시

use super::*;

/// 오른쪽 아래의 갱신 시각 표시. 인자: {text, at, warn, right, bottom, lang} — text 가 null 이면 지운다.
/// 페이지 스타일과 섞이지 않도록 shadow DOM 안에 그린다.
pub(super) const STAMP: &str = r#"((o) => {
  let h = document.getElementById('__dashwall_stamp');
  if (!o.text) { if (h) h.remove(); return; }
  if (!h) {
    h = document.createElement('div');
    h.id = '__dashwall_stamp';
    h.attachShadow({mode: 'open'});
    document.documentElement.appendChild(h);
  }
  const d = new Date(o.at), now = new Date();
  const time = d.toLocaleTimeString(o.lang, {hour: 'numeric', minute: '2-digit'});
  const when = d.toDateString() === now.toDateString() ? time
    : d.toLocaleDateString(o.lang, {month: 'short', day: 'numeric'}) + ' ' + time;
  h.style.cssText = `all:initial;position:fixed;right:${o.right}px;bottom:${o.bottom}px;z-index:2147483647;pointer-events:none`;
  h.shadowRoot.innerHTML = '<style>div{font:600 12px/1 "Segoe UI","Malgun Gothic",sans-serif;padding:6px 10px;'
    + 'border-radius:12px;color:rgba(255,255,255,.9);background:rgba(14,26,43,.55);white-space:nowrap}'
    + 'div.warn{font-size:13px;padding:8px 14px;border-radius:16px;color:#fff;background:rgba(176,58,46,.94);'
    + 'box-shadow:0 4px 16px rgba(0,0,0,.35)}</style><div></div>';
  const b = h.shadowRoot.lastChild;
  b.className = o.warn ? 'warn' : '';
  b.textContent = (o.warn ? '⚠ ' : '') + o.text.replace('{time}', when);
})(__ARG__);"#;

/// 페이지를 열지 못할 때 대시보드 대신 띄우는 화면 (마지막 정상 화면 캡처를 깔아 둔다).
/// OFFLINE_HOST 를 %LOCALAPPDATA%\DashWall\offline 폴더에 연결해 그 안의 이 파일과 캡처를 보여 준다.
pub(super) const OFFLINE_PAGE: &str = include_str!("../offline.html");
pub(super) const OFFLINE_HOST: &str = "offline.dashwall.example";

/// 정상 화면 캡처를 디스크에 남기는 최소 간격 (다시 시작한 뒤 바로 연결이 안 될 때 보여 줄 것)
pub(super) const SAVE_SHOT_EVERY: Duration = Duration::from_secs(10 * 60);
/// 화면 캡처 시점: 대시보드를 불러오고 SHOT_DELAY 뒤, 새로고침 직전, 그리고 보이는 동안 SHOT_EVERY 마다.
/// 설정 창은 캡처해 둔 것부터 바로 보여 준다 (가려져서 멈춘 배경화면은 다시 그려질 때까지 캡처가 안 되므로).
/// 캡처는 모니터 해상도 그대로 JPEG 로 인코딩하므로 자주 하지 않는다.
pub(super) const SHOT_DELAY: Duration = Duration::from_secs(5);
pub(super) const SHOT_EVERY: Duration = Duration::from_secs(10 * 60);

/// 이 모니터(영역)의 배경화면을 마지막으로 캡처해 둔 것 (설정 창 미리보기를 바로 띄우는 용)
pub fn cached_shot(rect: &RECT) -> Option<Rc<Vec<u8>>> {
    WALLS.with(|w| w.borrow().iter().find(|x| x.rect == *rect).and_then(|x| x.shot.clone()))
}

/// 이 모니터(영역)에 떠 있는 배경화면을 지금 JPEG 로 캡처한다 (설정 창 미리보기).
/// 배경화면이 없거나, 아직 만드는 중이거나, 가려져서 멈춰 둔 상태면 바로 None.
pub fn capture(rect: &RECT, done: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
    let wall = WALLS.with(|w| {
        w.borrow()
            .iter()
            .find(|x| x.rect == *rect && x.shown && !x.hidden)
            .and_then(|x| Some((x.hwnd, x.webview.clone()?)))
    });
    match wall {
        Some((hwnd, wv)) => shoot(hwnd, &wv, done),
        None => done(None),
    }
}

/// 캡처해서 캐시에 넣고 done 에 넘긴다
pub(super) fn shoot(hwnd: HWND, webview: &ICoreWebView2, done: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
    WALLS.with(|w| {
        if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
            x.shot_at = Some(Instant::now());
        }
    });
    web::capture_jpeg(webview, move |jpeg| {
        let jpeg = jpeg.map(Rc::new);
        if let Some(j) = &jpeg {
            // 대시보드가 정상일 때의 화면은 페이지를 열지 못할 때 대신 보여 주려고 따로 둔다
            let good = !is_interactive(hwnd) && !is_offline_page(hwnd);
            let good = WALLS.with(|w| {
                let mut w = w.borrow_mut();
                let x = w.iter_mut().find(|x| x.hwnd == hwnd)?;
                x.shot = Some(j.clone());
                let good = good && x.state == State::Ok;
                if good {
                    x.good = Some((j.clone(), SystemTime::now()));
                }
                Some(good)
            });
            if good == Some(true) {
                save_good(hwnd, false);
            }
        }
        done(jpeg);
    });
}

/// 보이는 동안이면 캡처해 둔다. 아니면 바로 done(None).
pub(super) fn shoot_if_visible(hwnd: HWND, done: impl FnOnce(Option<Rc<Vec<u8>>>) + 'static) {
    let wv = WALLS
        .with(|w| w.borrow().iter().find(|x| x.hwnd == hwnd && x.shown && !x.hidden).and_then(|x| x.webview.clone()));
    match wv {
        Some(wv) => shoot(hwnd, &wv, done),
        None => done(None),
    }
}

/// 보이는 배경화면 중 캡처한 지 SHOT_EVERY 가 지난 것을 캡처해 둔다.
/// 아직 한 번도 안 한 것은 불러온 뒤 SHOT_DELAY 가 지났을 때만 (그때 가려져 있어서 못 한 경우)
pub(super) fn refresh_shots() {
    let due: Vec<(HWND, ICoreWebView2)> = WALLS.with(|w| {
        w.borrow()
            .iter()
            .filter(|x| x.shown && !x.hidden && x.state != State::Loading)
            .filter(|x| match x.shot_at {
                Some(t) => t.elapsed() >= SHOT_EVERY,
                None => x.state == State::Ok && x.loaded_at.is_some_and(|t| t.elapsed().is_ok_and(|d| d >= SHOT_DELAY)),
            })
            .filter_map(|x| Some((x.hwnd, x.webview.clone()?)))
            .collect()
    });
    for (hwnd, wv) in due {
        shoot(hwnd, &wv, |_| ());
    }
}

// ---------- 페이지를 열지 못할 때 ----------
//
// 새로고침 전에 서버에 닿는지 먼저 확인해서, 닿지 않으면 지금 페이지를 그대로 둔다 (VPN 이 끊긴 동안 등).
// 그래도 열지 못하면(처음 띄울 때, 서버 오류 등) 오류 화면 대신 마지막으로 정상이던 화면 캡처를 깔아 둔다.
// 어느 쪽이든 오른쪽 아래에 언제 화면인지와 이유를 붙인다.

pub(super) fn offline_dir() -> PathBuf {
    settings::dir().join("offline")
}

pub(super) fn prepare_offline_dir() {
    let dir = offline_dir();
    let page = dir.join("offline.html");
    if std::fs::read_to_string(&page).ok().as_deref() != Some(OFFLINE_PAGE) {
        let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&page, OFFLINE_PAGE));
        if let Err(e) = written {
            log!("오프라인 화면을 만들지 못함: {e}");
        }
    }
}

/// 모니터 이름(\\.\DISPLAY1)으로 만든 캡처 파일 이름 (확장자 없이)
pub(super) fn shot_name(id: &str) -> String {
    let name: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    if name.is_empty() {
        "monitor".into()
    } else {
        name
    }
}

pub(super) fn to_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// 디스크에 남은 이 모니터의 정상 화면 캡처 시각. 지금과 다른 URL 을 띄울 때 남긴 것이면 None.
pub(super) fn read_saved(id: &str, url: &str) -> Option<SystemTime> {
    let text = std::fs::read_to_string(offline_dir().join(format!("{}.json", shot_name(id)))).ok()?;
    let meta: serde_json::Value = serde_json::from_str(&text).ok()?;
    if meta["Url"].as_str() != Some(url) || !offline_dir().join(format!("{}.jpg", shot_name(id))).exists() {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_millis(meta["At"].as_u64()?))
}

/// 정상 화면 캡처를 디스크에 남긴다. `force` 가 아니면 SAVE_SHOT_EVERY 에 한 번만.
pub(super) fn save_good(hwnd: HWND, force: bool) {
    let todo = WALLS.with(|w| {
        let w = w.borrow();
        let x = w.iter().find(|x| x.hwnd == hwnd)?;
        let (jpeg, at) = x.good.clone()?;
        let due = force || x.saved_at.is_none_or(|t| t.elapsed() >= SAVE_SHOT_EVERY);
        (due && x.saved != Some(at)).then(|| (shot_name(&x.id), x.url.clone(), jpeg, at))
    });
    let Some((name, url, jpeg, at)) = todo else { return };
    let dir = offline_dir();
    let meta = serde_json::json!({ "Url": url, "At": to_ms(at) }).to_string();
    let written = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(dir.join(format!("{name}.jpg")), &*jpeg))
        .and_then(|_| std::fs::write(dir.join(format!("{name}.json")), meta));
    match written {
        Ok(()) => WALLS.with(|w| {
            if let Some(x) = w.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd) {
                x.saved = Some(at);
                x.saved_at = Some(Instant::now());
            }
        }),
        Err(e) => log!("정상 화면 캡처를 저장하지 못함: {e}"),
    }
}

/// 마지막 정상 화면(없으면 '연결하는 중' 문구)을 띄운다
pub(super) fn show_offline(hwnd: HWND) {
    save_good(hwnd, true);
    let info = WALLS.with(|w| {
        let w = w.borrow();
        let x = w.iter().find(|x| x.hwnd == hwnd)?;
        Some((x.webview.clone()?, shot_name(&x.id), x.saved))
    });
    let Some((wv, name, saved)) = info else { return };
    update_wall(hwnd, |x| x.offline_nav = true);
    let img = saved.map(|at| format!("{name}.jpg?v={}", to_ms(at)));
    let arg = serde_json::json!({ "img": img, "msg": t!("wall.connecting") }).to_string();
    web::navigate(&wv, &format!("https://{OFFLINE_HOST}/offline.html#{}", percent_encode(&arg)));
}

pub(super) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 오른쪽 아래의 갱신 시각 표시를 지금 상태에 맞춘다.
/// 정상: 마지막으로 불러온 시각 (설정에서 끌 수 있고, 주기 새로고침을 안 하면 의미가 없어 숨긴다).
/// 열지 못하고 있음: 언제 화면인지와 이유를 눈에 띄게 (설정과 관계없이).
pub(super) fn update_stamp(hwnd: HWND) {
    let s = settings::get();
    let info = WALLS.with(|w| {
        let w = w.borrow();
        let x = w.iter().find(|x| x.hwnd == hwnd)?;
        Some((x.webview.clone()?, x.state, x.loaded_at, x.saved, x.rect, x.dpi))
    });
    let Some((wv, state, loaded_at, saved, rect, dpi)) = info else { return };
    // 마지막 화면 캡처를 띄워 둔 상태면 그 캡처의 시각, 대시보드가 떠 있으면 그것을 불러온 시각
    let at = if is_offline_page(hwnd) { saved } else { loaded_at.or(saved) };
    let (text, warn) = match state {
        State::Ok if s.show_updated_time && s.reload_minutes > 0 => (Some(t!("wall.updated").to_string()), false),
        State::Failed { error, http, .. } => {
            let reason = describe(error, http);
            let text =
                if at.is_some() { t!("wall.stale", reason = reason) } else { t!("wall.stale_never", reason = reason) };
            (Some(text), true)
        }
        _ => (None, false),
    };
    // 작업 표시줄에 가리지 않도록 작업 영역 안쪽에 붙인다 (CSS px = 물리 px ÷ 배율 ÷ 확대 비율)
    let work = work_area(&rect);
    let k = (if dpi == 0 { 96 } else { dpi }) as f64 / 96.0 * s.zoom_percent as f64 / 100.0;
    let arg = serde_json::json!({
        "text": text,
        "at": at.map(to_ms),
        "warn": warn,
        "right": ((rect.right - work.right).max(0) as f64 / k).round() + 12.0,
        "bottom": ((rect.bottom - work.bottom).max(0) as f64 / k).round() + 12.0,
        "lang": i18n::lang(),
    });
    web::execute_script(&wv, &STAMP.replace("__ARG__", &arg.to_string()));
}
