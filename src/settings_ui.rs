//! 설정 창 (HTML 폼을 WebView2 로 표시)

use std::cell::RefCell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, WHITE_BRUSH};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app, desktop, settings, util, web};

const CLASS: PCWSTR = w!("DashWallSettings");

const HTML: &str = r##"<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;background:#fafafa;color:#1b1b1b;font:14px "Segoe UI","Malgun Gothic",sans-serif}
body{padding:20px 24px}
h1{font-size:18px;margin:0 0 12px}
label.row{display:block;margin:14px 0 4px;font-weight:600}
input[type=text],input[type=number]{width:100%;box-sizing:border-box;height:32px;padding:0 10px;border:1px solid #c8c8c8;border-radius:6px;font:inherit;background:#fff}
input[type=number]{width:130px}
.grid{display:flex;gap:20px}
.check{display:flex;gap:8px;align-items:center;margin:10px 0}
.hint{color:#666;font-size:12px;margin-top:4px}
.err{color:#c42b1c;min-height:20px;margin-top:10px}
.mon{display:flex;gap:10px;align-items:center;margin:6px 0}
.layout{position:relative;height:190px;margin:4px 0 8px;background:#f0f0f0;border:1px solid #e0e0e0;border-radius:8px}
.disp{position:absolute;box-sizing:border-box;border:2px solid #9a9a9a;border-radius:4px;background:#fff;color:#555;cursor:pointer;display:flex;flex-direction:column;align-items:center;justify-content:center;overflow:hidden;text-align:center;line-height:1.25;font-size:11px;user-select:none}
.disp b{font-size:26px;font-weight:600;line-height:1.1}
.disp.on{border-color:#0067c0;background:#e5f1fb;color:#003e73}
.disp.sel{box-shadow:0 0 0 3px #f9a825}
.mon .name{flex:none;width:280px;display:flex;gap:8px;align-items:center;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.mon input[type=text]{flex:1}
.mon input[type=text]:disabled{background:#f0f0f0;color:#999}
.mon .sub{display:block;color:#666;font-size:12px;font-weight:400}
.mon .name span{overflow:hidden;text-overflow:ellipsis}
.buttons{display:flex;justify-content:flex-end;gap:8px;margin-top:8px}
button{height:32px;padding:0 20px;border-radius:6px;border:1px solid #c8c8c8;background:#fff;font:inherit;cursor:pointer}
button.primary{background:#0067c0;border-color:#0067c0;color:#fff}
</style></head><body>
<h1>DashWall 설정</h1>
<label class="row" for="url">기본 URL</label>
<input type="text" id="url" placeholder="https://dashboard.example.com" spellcheck="false" autocomplete="off">
<div class="grid">
  <div><label class="row" for="reload">새로고침 주기 (분, 0=안 함)</label><input type="number" id="reload" min="0" max="1440"></div>
  <div><label class="row" for="zoom">확대 비율 (%)</label><input type="number" id="zoom" min="25" max="400" step="5"></div>
  <div><label class="row" for="idle">조작 모드 자동 해제 (초)</label><input type="number" id="idle" min="10" max="3600"></div>
</div>
<div class="hint">Ctrl+Alt+D: 배경화면을 잠깐 조작 (Esc 로 복귀)</div>
<label class="row">모니터별 설정</label>
<div class="layout" id="layout"></div>
<div id="mons"></div>
<label class="check"><input type="checkbox" id="all"> 새로 연결되는 모니터에도 기본 URL 표시</label>
<label class="check"><input type="checkbox" id="scroll"> 스크롤바 숨기기</label>
<label class="check"><input type="checkbox" id="pause"> 가려져 있을 때 멈추기 (전체 화면·최대화 창, 화면 잠금 — 배터리 절약)</label>
<label class="check"><input type="checkbox" id="persist"> 로그인 유지 (재부팅 후에도 다시 로그인하지 않음)</label>
<label class="check"><input type="checkbox" id="auto"> Windows 시작 시 자동 실행</label>
<label class="check"><input type="checkbox" id="update"> 새 버전 자동 업데이트</label>
<label class="row" for="args">추가 브라우저 인자</label>
<input type="text" id="args" placeholder="예: --auth-server-allowlist=*.corp.example.com" spellcheck="false" autocomplete="off">
<div class="hint">바꾸면 DashWall 을 다시 시작해야 적용됩니다.</div>
<div class="err" id="err"></div>
<div class="buttons"><button id="cancel">취소</button><button id="save" class="primary">저장</button></div>
<script>
const S = __DATA__;
url.value = S.Url; reload.value = S.ReloadMinutes; zoom.value = S.ZoomPercent; idle.value = S.InteractiveTimeoutSeconds;
all.checked = S.AllMonitors; scroll.checked = S.HideScrollbars; pause.checked = S.PauseWhenHidden; persist.checked = S.PersistSessionCookies;
auto.checked = S.Autostart; update.checked = S.AutoUpdate; args.value = S.BrowserArguments;
const known = Object.fromEntries((S.Monitors || []).map(m => [m.Id, m]));
// Windows 디스플레이 설정처럼 모니터 배치를 축소해서 그린다 (좌표는 물리 픽셀, 주 모니터 왼쪽 위가 0,0)
const box = (() => {
  const ds = S.Detected;
  if (!ds.length) { layout.style.display = 'none'; return () => ({}); }
  const minX = Math.min(...ds.map(d => d.X)), minY = Math.min(...ds.map(d => d.Y));
  const w = Math.max(...ds.map(d => d.X + d.Width)) - minX, h = Math.max(...ds.map(d => d.Y + d.Height)) - minY;
  const pad = 14, W = layout.clientWidth - pad * 2, H = layout.clientHeight - pad * 2;
  const k = Math.min(W / w, H / h), ox = pad + (W - w * k) / 2, oy = pad + (H - h * k) / 2;
  return d => ({left: ox + (d.X - minX) * k + 'px', top: oy + (d.Y - minY) * k + 'px',
    width: d.Width * k - 2 + 'px', height: d.Height * k - 2 + 'px'});
})();
const rows = S.Detected.map((d, i) => {
  const m = known[d.Id] || {Enabled: d.Primary || S.AllMonitors, Url: ''};
  const row = document.createElement('div');
  row.className = 'mon';
  row.innerHTML = '<label class="name"><input type="checkbox"><span></span></label>' +
    '<input type="text" spellcheck="false" autocomplete="off" placeholder="비우면 기본 URL">';
  const [cb, txt] = row.querySelectorAll('input');
  const name = row.querySelector('span');
  const size = `${d.Width}×${d.Height}`, detail = `${size} · ${d.Scale}% · 위치 (${d.X}, ${d.Y})`;
  name.textContent = `모니터 ${i + 1}${d.Primary ? ' (주 모니터)' : ''}${d.Name ? ' · ' + d.Name : ''}`;
  name.insertAdjacentHTML('beforeend', '<span class="sub"></span>');
  name.lastChild.textContent = detail;
  name.title = `${d.Id}\n${detail}`;
  cb.checked = m.Enabled; txt.value = m.Url || '';

  const disp = document.createElement('div');
  disp.className = 'disp';
  Object.assign(disp.style, box(d));
  disp.innerHTML = '<b></b><span></span><span></span>';
  disp.children[0].textContent = i + 1;
  disp.children[1].textContent = size;
  disp.children[2].textContent = d.Scale + '%' + (d.Primary ? ' · 주' : '');
  disp.title = name.title;
  layout.appendChild(disp);

  const sync = () => { txt.disabled = !cb.checked; disp.classList.toggle('on', cb.checked); };
  const select = on => disp.classList.toggle('sel', on);
  cb.onchange = sync; sync();
  row.onmouseenter = () => select(true); row.onmouseleave = () => select(false);
  disp.onmouseenter = () => select(true); disp.onmouseleave = () => select(false);
  disp.onclick = () => { cb.checked = !cb.checked; sync(); if (cb.checked) txt.focus(); };
  mons.appendChild(row);
  return {d, cb, txt};
});
const monitorSettings = () => [
  // 지금 연결되지 않은 모니터(노트북 도킹 해제 등)의 설정은 그대로 둔다
  ...(S.Monitors || []).filter(m => !S.Detected.some(d => d.Id === m.Id)),
  ...rows.map(r => ({Id: r.d.Id, Enabled: r.cb.checked, Url: r.txt.value.trim()})),
];
const post = o => chrome.webview.postMessage(JSON.stringify(o));
save.onclick = () => post({cmd:'save', autostart: auto.checked, data: {...S, Monitors: monitorSettings(),
  Url: url.value, ReloadMinutes: Math.max(0, parseInt(reload.value) || 0), ZoomPercent: parseInt(zoom.value) || 100,
  InteractiveTimeoutSeconds: parseInt(idle.value) || 60,
  AllMonitors: all.checked, AutoUpdate: update.checked, HideScrollbars: scroll.checked, PauseWhenHidden: pause.checked, PersistSessionCookies: persist.checked,
  BrowserArguments: args.value}});
cancel.onclick = () => post({cmd:'cancel'});
document.addEventListener('keydown', e => { if (e.key === 'Enter') save.click(); if (e.key === 'Escape') cancel.click(); });
chrome.webview.addEventListener('message', e => { err.textContent = e.data.error || ''; });
url.focus();
</script></body></html>"##;

struct SettingsWindow {
    hwnd: HWND,
    controller: Option<ICoreWebView2Controller>,
    saved: bool,
}

thread_local! {
    static WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
}

pub fn register() {
    let white = unsafe { HBRUSH(GetStockObject(WHITE_BRUSH).0) };
    util::register_class(CLASS, Some(wndproc), white);
}

pub fn show() {
    if let Some(hwnd) = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.hwnd)) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let scale = util::scale(None);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("DashWall 설정"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (720.0 * scale) as i32,
            ((900.0 * scale) as i32).min(GetSystemMetrics(SM_CYMAXIMIZED)),
            None,
            None,
            Some(util::instance()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    WINDOW.with(|w| *w.borrow_mut() = Some(SettingsWindow { hwnd, controller: None, saved: false }));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    web::create_controller(hwnd, move |c| on_controller(hwnd, c));
}

pub fn close() {
    if let Some(hwnd) = WINDOW.with(|w| w.borrow().as_ref().map(|w| w.hwnd)) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn on_controller(hwnd: HWND, controller: Option<ICoreWebView2Controller>) {
    let Some(controller) = controller else {
        app::report_error("WebView2 를 초기화하지 못했습니다.");
        return;
    };
    if !WINDOW.with(|w| w.borrow().as_ref().is_some_and(|w| w.hwnd == hwnd)) {
        web::close(&controller);
        return;
    }
    let Ok(webview) = (unsafe { controller.CoreWebView2() }) else { return };
    web::set_background(&controller, 0xfa, 0xfa, 0xfa);
    web::lock_down(&webview);
    web::block_new_windows(&webview);
    let wv = webview.clone();
    web::on_message(&webview, move |m| on_message(hwnd, &wv, &m));
    web::fit(&controller, hwnd);
    unsafe {
        let _ = controller.SetIsVisible(true);
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }

    let mut data = serde_json::to_value(settings::get()).unwrap_or_default();
    data["Autostart"] = settings::autostart_enabled().into();
    let names = desktop::friendly_names();
    let detected: Vec<serde_json::Value> = desktop::monitors()
        .iter()
        .map(|m| {
            let name = names.iter().find(|(id, _)| *id == m.id).map(|(_, n)| n.as_str()).unwrap_or_default();
            serde_json::json!({
                "Id": m.id,
                "Primary": m.primary,
                "Name": name,
                "X": m.rect.left,
                "Y": m.rect.top,
                "Width": m.width(),
                "Height": m.height(),
                "Scale": desktop::scale_percent(m),
            })
        })
        .collect();
    data["Detected"] = detected.into();
    web::navigate_to_string(&webview, &HTML.replace("__DATA__", &web::json_for_script(&data)));

    WINDOW.with(|w| {
        if let Some(w) = w.borrow_mut().as_mut() {
            w.controller = Some(controller);
        }
    });
}

fn on_message(hwnd: HWND, webview: &ICoreWebView2, message: &str) {
    let Ok(m) = serde_json::from_str::<serde_json::Value>(message) else { return };
    match m["cmd"].as_str().unwrap_or_default() {
        "save" => {
            let Ok(mut s) = serde_json::from_value::<settings::Settings>(m["data"].clone()) else { return };
            let Some(url) = settings::normalize_url(&s.url) else {
                web::post_json(
                    webview,
                    r#"{"error":"http:// 또는 https:// 로 시작하는 올바른 URL 을 입력해 주세요."}"#,
                );
                return;
            };
            s.url = url;
            for m in &mut s.monitors {
                let u = m.url.trim();
                if u.is_empty() {
                    continue;
                }
                let Some(u) = settings::normalize_url(u) else {
                    let msg = format!("모니터별 URL 이 올바르지 않습니다: {u}");
                    web::post_json(webview, &serde_json::json!({ "error": msg }).to_string());
                    return;
                };
                m.url = u;
            }
            if let Err(e) = settings::save(s) {
                web::post_json(webview, &serde_json::json!({ "error": format!("저장 실패: {e}") }).to_string());
                return;
            }
            settings::set_autostart(m["autostart"].as_bool().unwrap_or(false));
            WINDOW.with(|w| {
                if let Some(w) = w.borrow_mut().as_mut() {
                    w.saved = true;
                }
            });
            close_later(hwnd);
        }
        "cancel" => close_later(hwnd),
        _ => {}
    }
}

/// WebView2 이벤트 처리 중에 창(과 WebView2)을 없애지 않도록 메시지로 미룬다
fn close_later(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            if let Some(c) = WINDOW.with(|w| w.borrow().as_ref().and_then(|w| w.controller.clone())) {
                web::fit(&c, hwnd);
            }
        }
        WM_DPICHANGED => {
            let r = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            return LRESULT(0);
        }
        WM_DESTROY => {
            let window = WINDOW.with(|w| w.borrow_mut().take());
            if let Some(window) = window {
                if let Some(c) = &window.controller {
                    web::close(c);
                }
                app::after_settings(window.saved);
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
