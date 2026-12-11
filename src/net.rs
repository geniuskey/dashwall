//! WinINet 공용 부분과, 페이지를 다시 읽기 전에 서버에 닿는지 미리 확인하는 연결 확인.
//!
//! WinINet 은 Windows 의 프록시 설정(PAC 포함)과 사내 프록시 인증을 그대로 따른다.

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::HSTRING;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinInet::*;

pub struct Handle(pub *mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = InternetCloseHandle(self.0);
            }
        }
    }
}

/// 이 주소의 서버에 지금 닿는지 본다 (블로킹, 백그라운드 스레드에서 부른다).
///
/// 네트워크 자체가 안 되는 경우(주소를 못 찾음, 연결 불가, 시간 초과, 끊김)만 그 이유를 돌려준다.
/// 서버가 무엇이든 답하면(로그인 리다이렉트, 401, 503, 인증서 오류 등) None: 그때는 WebView2 가 직접 열어 보게 한다.
/// 연결 확인이 잘못 판단해도 배경화면이 멈춰 있지 않도록 확인 결과를 넓게 '닿음'으로 본다.
pub fn probe(url: &str) -> Option<COREWEBVIEW2_WEB_ERROR_STATUS> {
    unsafe {
        let agent = HSTRING::from(format!("DashWall/{}", env!("CARGO_PKG_VERSION")));
        let session = Handle(InternetOpenW(&agent, INTERNET_OPEN_TYPE_PRECONFIG.0, None, None, 0));
        if session.0.is_null() {
            return None;
        }
        let timeout: u32 = 15_000;
        for option in [INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_SEND_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT] {
            let _ = InternetSetOptionW(Some(session.0), option, Some(&timeout as *const u32 as *const _), 4);
        }
        // 응답 헤더까지만 받고 닫는다. 쿠키·인증은 보내지 않는다 (401 도 '닿음').
        let flags = INTERNET_FLAG_RELOAD
            | INTERNET_FLAG_NO_CACHE_WRITE
            | INTERNET_FLAG_NO_COOKIES
            | INTERNET_FLAG_NO_UI
            | INTERNET_FLAG_NO_AUTH
            | INTERNET_FLAG_NO_AUTO_REDIRECT;
        let req = Handle(InternetOpenUrlW(session.0, &HSTRING::from(url), None, flags, None));
        if !req.0.is_null() {
            return None;
        }
        unreachable_reason(GetLastError().0)
    }
}

/// 네트워크가 안 되는 WinINet 오류를 WebView2 오류 상태로 (같은 설명을 쓰려고). 그 밖의 오류는 None.
fn unreachable_reason(code: u32) -> Option<COREWEBVIEW2_WEB_ERROR_STATUS> {
    Some(match code {
        ERROR_INTERNET_NAME_NOT_RESOLVED => COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
        ERROR_INTERNET_CANNOT_CONNECT => COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT,
        ERROR_INTERNET_TIMEOUT => COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
        ERROR_INTERNET_CONNECTION_ABORTED => COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
        ERROR_INTERNET_CONNECTION_RESET => COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET,
        ERROR_INTERNET_DISCONNECTED => COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_network_errors_are_unreachable() {
        assert_eq!(
            unreachable_reason(ERROR_INTERNET_NAME_NOT_RESOLVED),
            Some(COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED)
        );
        assert_eq!(unreachable_reason(ERROR_INTERNET_TIMEOUT), Some(COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT));
        // 인증서 오류는 서버에 닿은 것: WebView2 가 열어 보고 직접 알린다
        assert_eq!(unreachable_reason(ERROR_INTERNET_INVALID_CA), None);
    }
}
