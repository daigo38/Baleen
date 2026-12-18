//! Active locale selection and localized string picking for Baleen.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    En,
    Zh,
    Ja,
}

impl Locale {
    const EN: u8 = 0;
    const ZH: u8 = 1;
    const JA: u8 = 2;

    /// Match a language code such as `ja`, `ja-JP`, `zh-Hans`, `zh_CN` or `en-US`.
    pub fn from_code(code: &str) -> Option<Self> {
        let normalized = code.trim().to_ascii_lowercase();
        let primary = normalized
            .split(['-', '_', '.'])
            .next()
            .unwrap_or_default();
        match primary {
            "en" => Some(Locale::En),
            "zh" => Some(Locale::Zh),
            "ja" => Some(Locale::Ja),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Zh => "zh",
            Locale::Ja => "ja",
        }
    }

    pub fn pick<T>(self, en: T, zh: T, ja: T) -> T {
        match self {
            Locale::En => en,
            Locale::Zh => zh,
            Locale::Ja => ja,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Locale::En => Self::EN,
            Locale::Zh => Self::ZH,
            Locale::Ja => Self::JA,
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            Self::EN => Locale::En,
            Self::ZH => Locale::Zh,
            _ => Locale::Ja,
        }
    }
}

static ACTIVE: AtomicU8 = AtomicU8::new(Locale::JA);

pub fn locale() -> Locale {
    Locale::from_u8(ACTIVE.load(Ordering::Relaxed))
}

pub fn set_locale(loc: Locale) {
    ACTIVE.store(loc.to_u8(), Ordering::Relaxed);
}

pub fn pick<T>(en: T, zh: T, ja: T) -> T {
    locale().pick(en, zh, ja)
}

#[cfg(target_os = "macos")]
fn system_locale_macos() -> Option<Locale> {
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use std::ffi::c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> *const c_void;
    }

    unsafe {
        let ptr = CFLocaleCopyPreferredLanguages();
        if ptr.is_null() {
            return None;
        }
        let array = CFArray::<CFString>::wrap_under_create_rule(ptr as CFArrayRef);
        for item in array.iter() {
            if let Some(locale) = Locale::from_code(&item.to_string()) {
                return Some(locale);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn system_locale_windows() -> Option<Locale> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
    }
    let mut buffer = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 1 {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..(len as usize - 1)]);
    Locale::from_code(&text)
}

pub fn detect_system_locale() -> Locale {
    for name in ["BALEEN_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(name) {
            if let Some(locale) = Locale::from_code(&value) {
                return locale;
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(locale) = system_locale_macos() {
        return locale;
    }
    #[cfg(target_os = "windows")]
    if let Some(locale) = system_locale_windows() {
        return locale;
    }
    Locale::En
}

pub fn resolve_locale(setting: &str) -> Locale {
    let trimmed = setting.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        detect_system_locale()
    } else {
        Locale::from_code(trimmed).unwrap_or(Locale::En)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_code_matches_language_prefixes() {
        assert_eq!(Locale::from_code("ja"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("JA-jp"), Some(Locale::Ja));
        assert_eq!(Locale::from_code("zh"), Some(Locale::Zh));
        assert_eq!(Locale::from_code("zh-CN"), Some(Locale::Zh));
        assert_eq!(Locale::from_code("zh-hans"), Some(Locale::Zh));
        assert_eq!(Locale::from_code("zh_TW"), Some(Locale::Zh));
        assert_eq!(Locale::from_code("zh-sg"), Some(Locale::Zh));
        assert_eq!(Locale::from_code("en"), Some(Locale::En));
        assert_eq!(Locale::from_code("en-US"), Some(Locale::En));
        assert_eq!(Locale::from_code("fr-FR"), None);
        assert_eq!(Locale::from_code("C"), None);
        assert_eq!(Locale::from_code(""), None);
    }

    #[test]
    fn codes_round_trip() {
        for locale in [Locale::En, Locale::Zh, Locale::Ja] {
            assert_eq!(Locale::from_code(locale.code()), Some(locale));
        }
    }

    #[test]
    fn pick_reads_requested_language() {
        let en = Locale::En.pick("a", "b", "c");
        let zh = Locale::Zh.pick("a", "b", "c");
        let ja = Locale::Ja.pick("a", "b", "c");
        assert_eq!((en, zh, ja), ("a", "b", "c"));
    }

    #[test]
    fn active_locale_defaults_to_japanese_and_restores() {
        let previous = locale();
        set_locale(Locale::En);
        assert_eq!(locale(), Locale::En);
        assert_eq!(pick("en", "zh", "ja"), "en");
        set_locale(Locale::Zh);
        assert_eq!(pick("en", "zh", "ja"), "zh");
        set_locale(Locale::Ja);
        assert_eq!(pick("en", "zh", "ja"), "ja");
        assert_eq!(previous, Locale::Ja);
    }

    #[test]
    fn resolve_locale_handles_auto_and_invalid_values() {
        let previous = locale();
        set_locale(Locale::En);
        std::env::set_var("LC_ALL", "zh_CN.UTF-8");
        assert_eq!(resolve_locale("auto"), Locale::Zh);
        assert_eq!(resolve_locale("  "), Locale::Zh);
        assert_eq!(resolve_locale("ja-JP"), Locale::Ja);
        assert_eq!(resolve_locale("en-GB"), Locale::En);
        assert_eq!(resolve_locale("fr"), Locale::En);
        std::env::remove_var("LC_ALL");
        set_locale(previous);
    }
}
