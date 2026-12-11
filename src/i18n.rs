//! 화면 문구 번역. 언어마다 `src/locales/<코드>.json` 하나 (키 → 문구, 자리 표시자는 `{이름}`).
//!
//! 언어를 더하려면 JSON 파일을 만들고 아래 `LOCALES` 에 한 줄 넣는다. 빠진 키는 영어로 보인다.
//! 언어는 설정(Language)에서 고르고, 비어 있으면 Windows 표시 언어를 따른다.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};

struct Locale {
    /// BCP 47 (en, ko, ja, zh-CN ...)
    code: &'static str,
    /// 그 언어로 쓴 이름 (언어 선택 목록에 표시)
    name: &'static str,
    json: &'static str,
}

/// 첫 번째가 기본 언어 (다른 언어에 빠진 키를 채운다)
const LOCALES: &[Locale] = &[
    Locale { code: "en", name: "English", json: include_str!("locales/en.json") },
    Locale { code: "ko", name: "한국어", json: include_str!("locales/ko.json") },
];

const UNSET: usize = usize::MAX;
static CURRENT: AtomicUsize = AtomicUsize::new(UNSET);

fn catalogs() -> &'static [HashMap<String, String>] {
    static CATALOGS: OnceLock<Vec<HashMap<String, String>>> = OnceLock::new();
    CATALOGS.get_or_init(|| LOCALES.iter().map(|l| serde_json::from_str(l.json).unwrap_or_default()).collect())
}

fn current() -> usize {
    match CURRENT.load(Ordering::Relaxed) {
        UNSET => {
            let i = detect();
            CURRENT.store(i, Ordering::Relaxed);
            i
        }
        i => i,
    }
}

/// 설정의 언어 코드를 적용한다. 비었거나 모르는 코드면 Windows 표시 언어.
pub fn set_language(code: &str) {
    let i = find(code).unwrap_or_else(detect);
    CURRENT.store(i, Ordering::Relaxed);
}

/// 설정에 저장할 수 있는 코드인지 (빈 값 = 자동)
pub fn is_supported(code: &str) -> bool {
    code.is_empty() || find(code).is_some()
}

/// 코드가 정확히 같거나, 언어 부분이 같으면 (ko-KR → ko)
fn find(code: &str) -> Option<usize> {
    if code.is_empty() {
        return None;
    }
    let code = code.to_ascii_lowercase();
    let lang = code.split('-').next().unwrap_or_default();
    (LOCALES.iter().position(|l| l.code.eq_ignore_ascii_case(&code)))
        .or_else(|| LOCALES.iter().position(|l| l.code.eq_ignore_ascii_case(lang)))
}

fn detect() -> usize {
    // 테스트는 한국어 문구로 확인한다
    if cfg!(test) {
        return find("ko").unwrap_or(0);
    }
    if let Some(i) = std::env::var("DASHWALL_LANG").ok().and_then(|c| find(&c)) {
        return i;
    }
    let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut buf), 0) };
    let name = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
    find(&name).unwrap_or(0)
}

/// 지금 언어 코드 (HTML lang)
pub fn lang() -> &'static str {
    LOCALES[current()].code
}

/// 언어 선택 목록: (코드, 이름)
pub fn languages() -> Vec<(&'static str, &'static str)> {
    LOCALES.iter().map(|l| (l.code, l.name)).collect()
}

/// 키의 문구. 지금 언어에 없으면 영어, 그래도 없으면 키 그대로.
pub fn text(key: &'static str) -> &'static str {
    let all = catalogs();
    all[current()].get(key).or_else(|| all[0].get(key)).map(String::as_str).unwrap_or(key)
}

/// 키의 문구에서 `{이름}` 을 값으로 바꾼다
pub fn format(key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    fill(text(key), args)
}

fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let value = after.find('}').and_then(|end| {
            let name = &after[..end];
            args.iter().find(|(n, _)| *n == name).map(|(_, v)| (v.to_string(), end))
        });
        match value {
            Some((v, end)) => {
                out.push_str(&v);
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 페이지(설정 창·로그인 툴바)에 넘길 문구: `prefix` 로 시작하는 키 전부, 지금 언어 + 영어로 채움
pub fn page_strings(prefix: &str) -> serde_json::Value {
    let all = catalogs();
    let mut map = serde_json::Map::new();
    for catalog in [&all[0], &all[current()]] {
        for (k, v) in catalog.iter().filter(|(k, _)| k.starts_with(prefix)) {
            map.insert(k.clone(), v.clone().into());
        }
    }
    map.into()
}

/// `t!("키")` → &'static str, `t!("키", 이름 = 값, ...)` → String
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::text($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::format($key, &[$((stringify!($name), &$value as &dyn std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(s: &str) -> Vec<&str> {
        let mut v: Vec<&str> =
            s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n)).filter(|n| !n.is_empty()).collect();
        v.sort();
        v
    }

    #[test]
    fn every_locale_matches_english() {
        let all = catalogs();
        let en = &all[0];
        assert!(!en.is_empty(), "en.json 을 읽지 못함");
        for (l, catalog) in LOCALES.iter().zip(all) {
            assert!(!catalog.is_empty(), "{}.json 을 읽지 못함", l.code);
            for (k, v) in catalog {
                let base = en.get(k).unwrap_or_else(|| panic!("{}: 영어에 없는 키 {k}", l.code));
                assert_eq!(placeholders(v), placeholders(base), "{}: {k} 의 자리 표시자", l.code);
            }
            if l.code == "ko" {
                for k in en.keys() {
                    assert!(catalog.contains_key(k), "ko: 빠진 키 {k}");
                }
            }
        }
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill("v{v} ({e})", &[("v", &"1.2"), ("e", &42)]), "v1.2 (42)");
        assert_eq!(fill("{unknown} {", &[]), "{unknown} {");
    }

    #[test]
    fn finds_locale_by_language() {
        assert_eq!(find("ko-KR").map(|i| LOCALES[i].code), Some("ko"));
        assert_eq!(find("EN-us").map(|i| LOCALES[i].code), Some("en"));
        assert_eq!(find("xx"), None);
    }
}
