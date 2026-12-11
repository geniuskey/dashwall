use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, LoadCursorW, LoadIconW, LoadImageW, MessageBoxW, RegisterClassExW, HICON, IDC_ARROW,
    IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, SM_CXICON, SM_CXSMICON,
    WNDCLASSEXW, WNDPROC,
};

use std::cell::RefCell;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

thread_local! {
    static ICONS: RefCell<Vec<(i32, HICON)>> = const { RefCell::new(Vec::new()) };
}

/// exe 에 넣은 DashWall 아이콘 (리소스 ID 1) 을 주어진 크기로. 없으면 Windows 기본 아이콘.
pub fn app_icon(size: i32) -> HICON {
    if let Some(icon) = ICONS.with(|c| c.borrow().iter().find(|(s, _)| *s == size).map(|(_, h)| *h)) {
        return icon;
    }
    // PCWSTR(1) 은 MAKEINTRESOURCE(1): 포인터가 아니라 리소스 번호
    #[allow(clippy::manual_dangling_ptr)]
    let icon = unsafe {
        LoadImageW(Some(instance()), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default())
    };
    ICONS.with(|c| c.borrow_mut().push((size, icon)));
    icon
}

/// 트레이·제목 표시줄용 작은 아이콘
pub fn small_icon() -> HICON {
    app_icon(unsafe { GetSystemMetrics(SM_CXSMICON) })
}

pub fn large_icon() -> HICON {
    app_icon(unsafe { GetSystemMetrics(SM_CXICON) })
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(PCWSTR::null()).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

pub fn register_class(name: PCWSTR, proc: WNDPROC, background: HBRUSH) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: instance(),
            hIcon: large_icon(),
            hIconSm: small_icon(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: background,
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

pub fn message_box(owner: Option<HWND>, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = HSTRING::from(text);
    unsafe { MessageBoxW(owner, PCWSTR(text.as_ptr()), w!("DashWall"), style) }
}

/// 96 DPI 기준 배율 (창이 없으면 시스템 DPI)
pub fn scale(hwnd: Option<HWND>) -> f64 {
    let dpi = unsafe {
        match hwnd {
            Some(h) => GetDpiForWindow(h),
            None => GetDpiForSystem(),
        }
    };
    if dpi == 0 {
        1.0
    } else {
        dpi as f64 / 96.0
    }
}

/// 파일·폴더·URL 을 기본 프로그램으로 연다
pub fn open(target: &str) {
    let target = HSTRING::from(target);
    unsafe {
        ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
    }
}

/// CoTaskMemAlloc 으로 할당된 문자열을 String 으로 옮기고 해제
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        webview2_com::take_pwstr(p)
    }
}

/// 고정 길이 UTF-16 버퍼에 문자열 복사 (NUL 종료, 넘치면 자름)
pub fn copy_wide(dst: &mut [u16], src: &str) {
    let mut i = 0;
    for c in src.encode_utf16() {
        if i + 1 >= dst.len() {
            break;
        }
        dst[i] = c;
        i += 1;
    }
    dst[i] = 0;
}

/// 표준 base64 (패딩 포함). data: URL 용.
pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_rfc4648() {
        for (input, want) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), want);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }
}
