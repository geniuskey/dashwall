//! 로그인 창: 위쪽은 HTML 툴바(WebView2), 아래는 실제 페이지(WebView2).
//! 배경화면과 같은 프로필을 쓰므로 여기서 로그인하면 배경화면도 로그인 상태가 된다.

use std::cell::RefCell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, WHITE_BRUSH};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app, settings, util, wall, web};

const CLASS: PCWSTR = w!("DashWallLogin");
const WM_APPLY: u32 = WM_APP + 20;
const BAR_HEIGHT: f64 = 44.0;

const TOOLBAR_HTML: &str = r##"<!doctype html><html lang="__LANG__"><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;overflow:hidden;background:#f3f3f3;font:13px "Segoe UI","Malgun Gothic",sans-serif}
.bar{display:flex;gap:6px;align-items:center;height:100%;padding:0 8px;box-sizing:border-box;border-bottom:1px solid #ddd}
button{height:30px;padding:0 12px;border:1px solid #c8c8c8;border-radius:6px;background:#fff;font:inherit;cursor:pointer}
button:hover{background:#f0f0f0}
button.primary{background:#0067c0;border-color:#0067c0;color:#fff;font-weight:600}
button.primary:hover{background:#005aa8}
button:disabled{opacity:.5;cursor:default}
select{height:30px;max-width:280px;padding:0 6px;border:1px solid #c8c8c8;border-radius:6px;font:inherit;background:#fff}
input{flex:1;min-width:0;height:28px;padding:0 10px;border:1px solid #c8c8c8;border-radius:6px;font:inherit}
</style></head><body><div class="bar">
<button id="back" data-t-title="login.back">&#8592;</button>
<button id="reload" data-t="login.refresh"></button>
<select id="sites" data-t-title="login.sites" style="display:none"></select>
<input id="addr" spellcheck="false" autocomplete="off">
<button id="apply" class="primary" data-t="login.apply"></button>
</div><script>
const L = __L10N__, T = k => L[k] ?? k;
for (const el of document.querySelectorAll('[data-t]')) el.textContent = T(el.dataset.t);
for (const el of document.querySelectorAll('[data-t-title]')) el.title = T(el.dataset.tTitle);
const post = o => chrome.webview.postMessage(JSON.stringify(o));
back.onclick = () => post({cmd:'back'});
reload.onclick = () => post({cmd:'reload'});
apply.onclick = () => { apply.disabled = true; post({cmd:'apply'}); };
addr.onkeydown = e => { if (e.key === 'Enter') post({cmd:'go', url: addr.value}); };
sites.onchange = () => { if (sites.value) post({cmd:'go', url: sites.value}); sites.selectedIndex = 0; };
chrome.webview.addEventListener('message', e => {
  const m = e.data;
  if (typeof m.url === 'string' && document.activeElement !== addr) addr.value = m.url;
  if (m.enable) apply.disabled = false;
  if (Array.isArray(m.sites) && m.sites.length > 1) {
    sites.innerHTML = '';
    sites.add(new Option(T('login.choose_site'), ''));
    m.sites.forEach(u => sites.add(new Option(u, u)));
    sites.style.display = '';
  }
});
post({cmd:'ready'});
</script></body></html>"##;

struct View {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

struct Login {
    hwnd: HWND,
    bar: Option<View>,
    page: Option<View>,
    applied: bool,
    /// 쿠키를 저장하고 닫는 중
    closing: bool,
    /// [X] 로 닫으며 적용: 설정은 그대로이므로 배경화면을 다 다시 만들지 않고 대시보드에 못 간 모니터만 다시 연다
    quiet: bool,
}

thread_local! {
    static LOGIN: RefCell<Option<Login>> = const { RefCell::new(None) };
}

pub fn register() {
    let white = unsafe { HBRUSH(GetStockObject(WHITE_BRUSH).0) };
    util::register_class(CLASS, Some(wndproc), white);
}

pub fn is_open() -> bool {
    LOGIN.with(|l| l.borrow().is_some())
}

pub fn show() {
    let url = settings::get().url;
    if url.is_empty() {
        crate::settings_ui::show();
        return;
    }
    if let Some(hwnd) = LOGIN.with(|l| l.borrow().as_ref().map(|l| l.hwnd)) {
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
            &HSTRING::from(t!("login.window_title")),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (1280.0 * scale) as i32,
            (860.0 * scale) as i32,
            None,
            None,
            Some(util::instance()),
            None,
        )
    };
    let Ok(hwnd) = hwnd else { return };
    LOGIN.with(|l| {
        *l.borrow_mut() = Some(Login { hwnd, bar: None, page: None, applied: false, closing: false, quiet: false })
    });
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }

    web::create_controller(hwnd, move |c| on_bar(hwnd, c));
    web::create_controller(hwnd, move |c| on_page(hwnd, c, url));
}

pub fn close() {
    if let Some(hwnd) = LOGIN.with(|l| l.borrow().as_ref().map(|l| l.hwnd)) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn alive(hwnd: HWND) -> bool {
    LOGIN.with(|l| l.borrow().as_ref().is_some_and(|l| l.hwnd == hwnd))
}

fn on_bar(hwnd: HWND, controller: Option<ICoreWebView2Controller>) {
    let Some(controller) = controller else { return };
    if !alive(hwnd) {
        web::close(&controller);
        return;
    }
    let Ok(webview) = (unsafe { controller.CoreWebView2() }) else { return };
    web::set_background(&controller, 0xf3, 0xf3, 0xf3);
    web::lock_down(&webview);
    web::block_new_windows(&webview);
    web::on_message(&webview, move |m| on_bar_message(hwnd, &m));
    unsafe {
        let _ = controller.SetIsVisible(true);
    }
    let html = TOOLBAR_HTML
        .replace("__LANG__", crate::i18n::lang())
        .replace("__L10N__", &web::json_for_script(&crate::i18n::page_strings("login.")));
    web::navigate_to_string(&webview, &html);
    LOGIN.with(|l| {
        if let Some(l) = l.borrow_mut().as_mut() {
            l.bar = Some(View { controller, webview });
        }
    });
    layout(hwnd);
}

fn on_page(hwnd: HWND, controller: Option<ICoreWebView2Controller>, url: String) {
    let Some(controller) = controller else {
        app::report_error(t!("error.webview_init"));
        return;
    };
    if !alive(hwnd) {
        web::close(&controller);
        return;
    }
    let Ok(webview) = (unsafe { controller.CoreWebView2() }) else { return };
    // 팝업(SSO 창 등)은 기본 동작대로 허용 — 같은 프로필의 새 창으로 열린다.
    web::on_source_changed(&webview, move |src| send_url(hwnd, &src));
    unsafe {
        let _ = controller.SetIsVisible(true);
        let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
    web::navigate(&webview, &url);
    LOGIN.with(|l| {
        if let Some(l) = l.borrow_mut().as_mut() {
            l.page = Some(View { controller, webview });
        }
    });
    layout(hwnd);
}

fn bar_webview() -> Option<ICoreWebView2> {
    LOGIN.with(|l| l.borrow().as_ref().and_then(|l| l.bar.as_ref().map(|v| v.webview.clone())))
}

fn page_webview() -> Option<ICoreWebView2> {
    LOGIN.with(|l| l.borrow().as_ref().and_then(|l| l.page.as_ref().map(|v| v.webview.clone())))
}

fn send_url(_hwnd: HWND, url: &str) {
    if let Some(bar) = bar_webview() {
        web::post_json(&bar, &serde_json::json!({ "url": url }).to_string());
    }
}

fn on_bar_message(hwnd: HWND, message: &str) {
    let Ok(m) = serde_json::from_str::<serde_json::Value>(message) else { return };
    let page = page_webview();
    match m["cmd"].as_str().unwrap_or_default() {
        "ready" => {
            // 모니터마다 사이트가 다르면 툴바에서 골라 이동해 각각 로그인할 수 있게
            if let Some(bar) = bar_webview() {
                web::post_json(&bar, &serde_json::json!({ "sites": settings::get().all_urls() }).to_string());
            }
            if let Some(p) = &page {
                send_url(hwnd, &web::source(p));
            }
        }
        "back" => {
            if let Some(p) = &page {
                unsafe {
                    let _ = p.GoBack();
                }
            }
        }
        "reload" => {
            if let Some(p) = &page {
                unsafe {
                    let _ = p.Reload();
                }
            }
        }
        "go" => {
            if let (Some(p), Some(url)) = (&page, settings::normalize_url(m["url"].as_str().unwrap_or_default())) {
                web::navigate(p, &url);
            }
        }
        // 메시지 박스를 띄울 수 있으므로 WebView2 이벤트 밖에서 처리
        "apply" => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APPLY, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
}

fn enable_apply() {
    if let Some(bar) = bar_webview() {
        web::post_json(&bar, r#"{"enable":true}"#);
    }
}

fn apply(hwnd: HWND) {
    let Some(page) = page_webview() else {
        enable_apply();
        return;
    };
    let mut s = settings::get();

    // 로그인 후 특정 대시보드 페이지로 이동했다면 그 주소를 배경화면 URL 로 쓸지 묻는다.
    if let Some(current) = settings::normalize_url(&web::source(&page)) {
        let known = s.all_urls().iter().any(|u| settings::same_url(u, &current));
        if !known && settings::same_host(&current, &s.url) {
            let answer = util::message_box(
                Some(hwnd),
                &t!("login.save_as_default", url = current),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            );
            if answer == IDCANCEL {
                enable_apply();
                return;
            }
            if answer == IDYES {
                s.url = current;
            }
        }
    }

    finish(hwnd, &page, Some(s));
}

/// 로그인을 배경화면에 적용하고 닫는다: (설정이 켜져 있으면) 세션 쿠키를 영구 쿠키로 바꾸고,
/// `save` 가 있으면 설정을 저장한 뒤 창을 닫는다. 닫히면 배경화면을 다시 만든다.
fn finish(hwnd: HWND, page: &ICoreWebView2, save: Option<settings::Settings>) {
    LOGIN.with(|l| {
        if let Some(l) = l.borrow_mut().as_mut() {
            l.closing = true;
            l.quiet = save.is_none();
        }
    });
    let current = settings::get();
    let (persist, days, hosts) = {
        let s = save.as_ref().unwrap_or(&current);
        (s.persist_session_cookies, s.persist_days, wall::dashboard_hosts(s))
    };
    let done = move || {
        if let Some(s) = save {
            if let Err(e) = settings::save(s) {
                let text = t!("error.save_settings", e = e);
                util::message_box(Some(hwnd), &text, MB_ICONERROR);
            }
        }
        LOGIN.with(|l| {
            if let Some(l) = l.borrow_mut().as_mut() {
                l.applied = true;
            }
        });
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    };
    if persist {
        web::persist_session_cookies(page, days, hosts, done);
    } else {
        done();
    }
}

/// [X] 로 닫을 때: 대시보드까지 로그인해 둔 상태라면 [완료]를 누른 것처럼 적용한다.
/// 지금 닫아도 되면 true.
fn on_close(hwnd: HWND) -> bool {
    let (applied, closing) = LOGIN.with(|l| l.borrow().as_ref().map_or((true, false), |l| (l.applied, l.closing)));
    if applied {
        return true;
    }
    if closing {
        // 쿠키 저장이 끝나기 전에 한 번 더 닫으면 기다리지 않고 닫되, 배경화면에는 적용한다
        LOGIN.with(|l| {
            if let Some(l) = l.borrow_mut().as_mut() {
                l.applied = true;
            }
        });
        return true;
    }
    let Some(page) = page_webview() else { return true };
    let source = web::source(&page);
    if !settings::get().all_urls().iter().any(|u| settings::same_host(u, &source)) {
        return true; // 로그인을 끝내지 않고 닫음
    }
    crate::log!("로그인 창을 닫음: 대시보드 페이지라 배경화면에 적용");
    finish(hwnd, &page, None);
    false
}

fn layout(hwnd: HWND) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let bar_h = (BAR_HEIGHT * util::scale(Some(hwnd))).round() as i32;
    let (bar, page) = LOGIN.with(|l| {
        let l = l.borrow();
        let l = l.as_ref();
        (
            l.and_then(|l| l.bar.as_ref().map(|v| v.controller.clone())),
            l.and_then(|l| l.page.as_ref().map(|v| v.controller.clone())),
        )
    });
    if let Some(bar) = bar {
        web::set_bounds(&bar, RECT { left: 0, top: 0, right: rc.right, bottom: bar_h });
    }
    if let Some(page) = page {
        web::set_bounds(&page, RECT { left: 0, top: bar_h, right: rc.right, bottom: rc.bottom.max(bar_h) });
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => layout(hwnd),
        WM_APPLY => {
            apply(hwnd);
            return LRESULT(0);
        }
        WM_CLOSE if !on_close(hwnd) => return LRESULT(0),
        WM_SETFOCUS => {
            if let Some(c) =
                LOGIN.with(|l| l.borrow().as_ref().and_then(|l| l.page.as_ref().map(|v| v.controller.clone())))
            {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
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
            let login = LOGIN.with(|l| l.borrow_mut().take());
            if let Some(login) = login {
                for v in [login.bar, login.page].into_iter().flatten() {
                    web::close(&v.controller);
                }
                if login.applied && login.quiet {
                    wall::retry_not_ready();
                } else if login.applied {
                    app::after_login();
                }
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
