use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    LoadCursorW, LoadIconW, MessageBoxW, RegisterClassExW, IDC_ARROW, IDI_APPLICATION, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, WNDCLASSEXW, WNDPROC,
};

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(PCWSTR::null()).map(|m| HINSTANCE(m.0)).unwrap_or_default() }
}

pub fn register_class(name: PCWSTR, proc: WNDPROC, background: HBRUSH) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: instance(),
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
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
    if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
}

/// CoTaskMemAlloc 으로 할당된 문자열을 String 으로 옮기고 해제
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() { String::new() } else { webview2_com::take_pwstr(p) }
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
