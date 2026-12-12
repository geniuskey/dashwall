//! WebView2 헬퍼. 모든 창이 하나의 환경(= 같은 프로필, 같은 브라우저 프로세스)을 공유하므로
//! 로그인 창에서 받은 쿠키/세션이 배경화면에 그대로 적용된다.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::{settings, util};

thread_local! {
    static ENV: RefCell<Option<ICoreWebView2Environment>> = const { RefCell::new(None) };
}

/// 시작 시 한 번 (메시지 루프 시작 전, 동기)
pub fn init_environment(browser_arguments: &str) -> std::result::Result<(), String> {
    let udf = HSTRING::from(settings::dir().join("WebView2").to_string_lossy().as_ref());
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(browser_arguments.to_string());
        // Entra ID(Azure AD) 계정으로 로그인된 PC 라면 SSO 가 자동으로 되도록
        options.set_allow_single_sign_on_using_os_primary_account(true);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();

    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), PCWSTR(udf.as_ptr()), &options, &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, env| {
            result?;
            let _ = tx.send(env);
            Ok(())
        }),
    )
    .map_err(|e| format!("{e:?}"))?;

    let env = rx.recv().ok().flatten().ok_or_else(|| t!("error.webview_env").to_string())?;
    ENV.with(|e| *e.borrow_mut() = Some(env));
    Ok(())
}

/// hwnd 안에 WebView2 를 비동기로 만든다. 실패하면 None.
pub fn create_controller(hwnd: HWND, done: impl FnOnce(Option<ICoreWebView2Controller>) + 'static) {
    let Some(env) = ENV.with(|e| e.borrow().clone()) else {
        done(None);
        return;
    };
    let done = once(done);
    let done2 = done.clone();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
        call_once(&done2, if result.is_ok() { controller } else { None });
        Ok(())
    }));
    if unsafe { env.CreateCoreWebView2Controller(hwnd, &handler) }.is_err() {
        call_once(&done, None);
    }
}

type Once<T> = Rc<Cell<Option<Box<dyn FnOnce(T)>>>>;

fn once<T>(f: impl FnOnce(T) + 'static) -> Once<T> {
    Rc::new(Cell::new(Some(Box::new(f))))
}

fn call_once<T>(f: &Once<T>, arg: T) {
    if let Some(f) = f.take() {
        f(arg);
    }
}

pub fn set_bounds(controller: &ICoreWebView2Controller, rect: RECT) {
    unsafe {
        let _ = controller.SetBounds(rect);
    }
}

/// 컨트롤러를 창의 클라이언트 영역 전체로
pub fn fit(controller: &ICoreWebView2Controller, hwnd: HWND) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    set_bounds(controller, rect);
}

/// 렌더링 배율(1.0 = 100%)을 직접 정한다. 바꾸기 전 WebView2 가 스스로 잡았던 값을 돌려준다.
///
/// 배경화면 창은 Explorer 창(WorkerW)의 자식이라 WebView2 가 스스로 고르는 배율은 그 최상위 창이
/// 놓인 모니터(보통 주 모니터)를 따른다. 배율이 다른 모니터에서는 글자·화면이 엉뚱한 크기로 그려지므로
/// 모니터 변경 감지를 끄고 그 모니터의 배율을 넣는다.
pub fn set_scale(controller: &ICoreWebView2Controller, scale: f64) -> Option<f64> {
    let c3 = controller.cast::<ICoreWebView2Controller3>().ok()?;
    let mut before = 0.0;
    unsafe {
        let _ = c3.RasterizationScale(&mut before);
        let _ = c3.SetShouldDetectMonitorScaleChanges(false);
        let _ = c3.SetRasterizationScale(scale);
    }
    Some(before)
}

pub fn set_background(controller: &ICoreWebView2Controller, r: u8, g: u8, b: u8) {
    if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
        unsafe {
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: r, G: g, B: b });
        }
    }
}

/// 배경화면/툴바용: 우클릭 메뉴, 단축키, 개발자 도구, alert() 등 전부 끔
pub fn lock_down(webview: &ICoreWebView2) {
    unsafe {
        if let Ok(s) = webview.Settings() {
            let _ = s.SetAreDefaultContextMenusEnabled(false);
            let _ = s.SetAreDefaultScriptDialogsEnabled(false);
            let _ = s.SetAreDevToolsEnabled(false);
            let _ = s.SetIsStatusBarEnabled(false);
            let _ = s.SetIsZoomControlEnabled(false);
            if let Ok(s3) = s.cast::<ICoreWebView2Settings3>() {
                let _ = s3.SetAreBrowserAcceleratorKeysEnabled(false);
            }
        }
    }
}

/// 페이지를 열지 못했을 때 Edge 오류 화면("이 페이지에 연결할 수 없음")을 그리지 않는다 (빈 화면이 된다)
pub fn disable_error_page(webview: &ICoreWebView2) {
    unsafe {
        if let Ok(s) = webview.Settings() {
            let _ = s.SetIsBuiltInErrorPageEnabled(false);
        }
    }
}

/// `https://<host>/...` 를 이 폴더의 파일로 보여 준다. 다른 사이트의 페이지는 이 파일을 가져다 쓸 수 없다.
pub fn map_folder(webview: &ICoreWebView2, host: &str, folder: &std::path::Path) -> bool {
    let Ok(wv3) = webview.cast::<ICoreWebView2_3>() else { return false };
    let host = HSTRING::from(host);
    let folder = HSTRING::from(folder.to_string_lossy().as_ref());
    unsafe {
        wv3.SetVirtualHostNameToFolderMapping(
            PCWSTR(host.as_ptr()),
            PCWSTR(folder.as_ptr()),
            COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
        )
    }
    .is_ok()
}

pub fn navigate(webview: &ICoreWebView2, url: &str) {
    let url = HSTRING::from(url);
    unsafe {
        let _ = webview.Navigate(PCWSTR(url.as_ptr()));
    }
}

/// 지금 페이지를 다시 읽는다 (주소창의 경로·쿼리 그대로)
pub fn reload(webview: &ICoreWebView2) {
    unsafe {
        let _ = webview.Reload();
    }
}

pub fn navigate_to_string(webview: &ICoreWebView2, html: &str) {
    let html = HSTRING::from(html);
    unsafe {
        let _ = webview.NavigateToString(PCWSTR(html.as_ptr()));
    }
}

pub fn source(webview: &ICoreWebView2) -> String {
    let mut p = PWSTR::null();
    unsafe {
        if webview.Source(&mut p).is_err() {
            return String::new();
        }
    }
    util::take_pwstr(p)
}

pub fn post_json(webview: &ICoreWebView2, json: &str) {
    let json = HSTRING::from(json);
    unsafe {
        let _ = webview.PostWebMessageAsJson(PCWSTR(json.as_ptr()));
    }
}

/// 문서가 만들어질 때마다 실행할 스크립트를 등록하고, 등록이 끝나면 then 을 호출
pub fn add_script(webview: &ICoreWebView2, js: &str, then: impl FnOnce() + 'static) {
    let js = HSTRING::from(js);
    let then = once(move |_: ()| then());
    let then2 = then.clone();
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
        call_once(&then2, ());
        Ok(())
    }));
    if unsafe { webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(js.as_ptr()), &handler) }.is_err() {
        call_once(&then, ());
    }
}

/// 페이지 로드 완료: (성공 여부, 오류 상태, HTTP 상태 코드 — 모르면 0)
pub fn on_navigation_completed(
    webview: &ICoreWebView2,
    mut f: impl FnMut(bool, COREWEBVIEW2_WEB_ERROR_STATUS, i32) + 'static,
) {
    let handler = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut ok = BOOL(0);
            let mut status = COREWEBVIEW2_WEB_ERROR_STATUS(0);
            let mut http = 0i32;
            unsafe {
                let _ = args.IsSuccess(&mut ok);
                let _ = args.WebErrorStatus(&mut status);
                if let Ok(args2) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                    let _ = args2.HttpStatusCode(&mut http);
                }
            }
            f(ok.as_bool(), status, http);
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_NavigationCompleted(&handler, &mut token);
    }
}

/// 이동 시작: (주소, 사용자가 시작했는지, 리다이렉트인지).
/// WebView2 API(Navigate·Reload)로 시작한 이동도 사용자가 시작한 것으로 친다.
pub fn on_navigation_starting(webview: &ICoreWebView2, mut f: impl FnMut(String, bool, bool) + 'static) {
    let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut p = PWSTR::null();
            let (mut user, mut redirected) = (BOOL(0), BOOL(0));
            unsafe {
                let _ = args.Uri(&mut p);
                let _ = args.IsUserInitiated(&mut user);
                let _ = args.IsRedirected(&mut redirected);
            }
            f(util::take_pwstr(p), user.as_bool(), redirected.as_bool());
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_NavigationStarting(&handler, &mut token);
    }
}

/// 문서의 DOM 이 다 만들어지면 (이미지 등 하위 리소스를 기다리지 않는다). 런타임이 오래돼 못 붙이면 false.
pub fn on_dom_content_loaded(webview: &ICoreWebView2, mut f: impl FnMut() + 'static) -> bool {
    let Ok(wv2) = webview.cast::<ICoreWebView2_2>() else { return false };
    let handler = DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
        f();
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { wv2.add_DOMContentLoaded(&handler, &mut token) }.is_ok()
}

/// WebView2 프로세스(브라우저·렌더러 등)가 죽거나 응답하지 않을 때
pub fn on_process_failed(webview: &ICoreWebView2, mut f: impl FnMut(COREWEBVIEW2_PROCESS_FAILED_KIND) + 'static) {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if unsafe { args.ProcessFailedKind(&mut kind) }.is_ok() {
                f(kind);
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_ProcessFailed(&handler, &mut token);
    }
}

pub fn on_source_changed(webview: &ICoreWebView2, mut f: impl FnMut(String) + 'static) {
    let handler = SourceChangedEventHandler::create(Box::new(move |sender, _| {
        if let Some(sender) = sender {
            f(source(&sender));
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_SourceChanged(&handler, &mut token);
    }
}

/// 페이지에서 chrome.webview.postMessage(문자열) 로 보낸 메시지
pub fn on_message(webview: &ICoreWebView2, mut f: impl FnMut(String) + 'static) {
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut p = PWSTR::null();
            if unsafe { args.TryGetWebMessageAsString(&mut p) }.is_ok() {
                f(util::take_pwstr(p));
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_WebMessageReceived(&handler, &mut token);
    }
}

pub fn execute_script(webview: &ICoreWebView2, js: &str) {
    let js = HSTRING::from(js);
    let handler = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    unsafe {
        let _ = webview.ExecuteScript(PCWSTR(js.as_ptr()), &handler);
    }
}

/// 새 창(팝업, target=_blank)은 항상 막고, 요청된 주소를 f 로 넘긴다
pub fn on_new_window(webview: &ICoreWebView2, mut f: impl FnMut(String) + 'static) {
    let handler = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut p = PWSTR::null();
            unsafe {
                let _ = args.SetHandled(true);
                if args.Uri(&mut p).is_ok() {
                    f(util::take_pwstr(p));
                }
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_NewWindowRequested(&handler, &mut token);
    }
}

pub fn block_new_windows(webview: &ICoreWebView2) {
    let handler = NewWindowRequestedEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args {
            unsafe {
                let _ = args.SetHandled(true);
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    unsafe {
        let _ = webview.add_NewWindowRequested(&handler, &mut token);
    }
}

/// 세션 쿠키(만료일 없음)는 브라우저 프로세스가 끝나면 사라진다.
/// 배경화면은 재부팅 후에도 로그인 상태여야 하므로 만료일을 붙여 영구 쿠키로 바꾼다.
/// `hosts` 에 보내지는 쿠키만 바꾼다: SSO(IdP) 등 다른 사이트의 세션은 원래대로 브라우저와 함께 끝나게 둔다.
pub fn persist_session_cookies(webview: &ICoreWebView2, days: u32, hosts: Vec<String>, done: impl FnOnce() + 'static) {
    let done = once(move |_: ()| done());
    let manager = webview.cast::<ICoreWebView2_2>().and_then(|w| unsafe { w.CookieManager() });
    let Ok(manager) = manager else {
        call_once(&done, ());
        return;
    };
    let expires = (SystemTime::now() + Duration::from_secs(days as u64 * 86_400))
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    let done2 = done.clone();
    let manager2 = manager.clone();
    let handler = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
        if let (Ok(()), Some(list)) = (result, list) {
            unsafe {
                let mut count = 0u32;
                let _ = list.Count(&mut count);
                for i in 0..count {
                    let Ok(cookie) = list.GetValueAtIndex(i) else { continue };
                    let mut session = BOOL(0);
                    let _ = cookie.IsSession(&mut session);
                    if !session.as_bool() {
                        continue;
                    }
                    let mut domain = PWSTR::null();
                    let _ = cookie.Domain(&mut domain);
                    if cookie_sent_to(&util::take_pwstr(domain), &hosts) {
                        let _ = cookie.SetExpires(expires);
                        let _ = manager2.AddOrUpdateCookie(&cookie);
                    }
                }
            }
        }
        call_once(&done2, ());
        Ok(())
    }));
    if unsafe { manager.GetCookies(PCWSTR::null(), &handler) }.is_err() {
        call_once(&done, ());
    }
}

/// 지금 그려진 화면을 JPEG 로 받는다. 실패하면 None.
pub fn capture_jpeg(webview: &ICoreWebView2, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
    let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
        done(None);
        return;
    };
    let done = once(done);
    let done2 = done.clone();
    let s = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        call_once(&done2, result.ok().and_then(|_| read_stream(&s)));
        Ok(())
    }));
    if unsafe { webview.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, &stream, &handler) }.is_err() {
        call_once(&done, None);
    }
}

fn read_stream(stream: &IStream) -> Option<Vec<u8>> {
    let mut len = 0u64;
    unsafe {
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len)).ok()?;
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
    }
    let mut buf = vec![0u8; u32::try_from(len).ok()? as usize];
    let mut read = 0u32;
    unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) }.ok().ok()?;
    buf.truncate(read as usize);
    (!buf.is_empty()).then_some(buf)
}

pub fn close(controller: &ICoreWebView2Controller) {
    unsafe {
        let _ = controller.Close();
    }
}

/// JSON 을 HTML <script> 안에 안전하게 넣기 위한 이스케이프
pub fn json_for_script(value: &serde_json::Value) -> String {
    value.to_string().replace("</", "<\\/")
}

/// 이 Domain 의 쿠키가 hosts 중 하나에 보내지는지 (RFC 6265 도메인 일치: 같거나, 그 하위 도메인)
fn cookie_sent_to(domain: &str, hosts: &[String]) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    !domain.is_empty() && hosts.iter().any(|h| *h == domain || h.ends_with(&format!(".{domain}")))
}

#[cfg(test)]
mod tests {
    use super::cookie_sent_to;

    #[test]
    fn cookie_domain_match() {
        let hosts = vec!["dash.corp.com".to_string()];
        assert!(cookie_sent_to("dash.corp.com", &hosts));
        assert!(cookie_sent_to(".corp.com", &hosts));
        assert!(cookie_sent_to("DASH.corp.com", &hosts));
        // SSO 등 다른 사이트의 세션은 남기지 않는다
        assert!(!cookie_sent_to("login.microsoftonline.com", &hosts));
        assert!(!cookie_sent_to("sso.corp.com", &hosts));
        // 접미사만 같은 다른 도메인
        assert!(!cookie_sent_to("p.com", &hosts));
        assert!(!cookie_sent_to("", &hosts));
        assert!(!cookie_sent_to(".", &hosts));
    }
}
