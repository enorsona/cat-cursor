//! A preference can follow the system. Only the effective locale is shared
//! with the renderer and background input threads.
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Language {
    #[default]
    Auto,
    Zh,
    Ja,
    En,
}

impl Language {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Zh, Self::Ja, Self::En];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Zh => "zh-CN",
            Self::Ja => "ja",
            Self::En => "en",
        }
    }

    /// Keep each language recognizable even if the rest of the menu is unfamiliar.
    pub const fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::Auto => locale.text("跟随系统", "システム設定に従う", "Use System Language"),
            Self::Zh => "简体中文",
            Self::Ja => "日本語",
            Self::En => "English",
        }
    }

    fn from_tag(tag: &str) -> Self {
        // Accept BCP 47 language tags and POSIX locales such as ja_JP.UTF-8.
        let primary = tag
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default();
        match primary.to_ascii_lowercase().as_str() {
            "zh" => Self::Zh,
            "ja" => Self::Ja,
            "en" => Self::En,
            _ => Self::Auto,
        }
    }

    fn explicit_locale(self) -> Option<Locale> {
        match self {
            Self::Auto => None,
            Self::Zh => Some(Locale::Zh),
            Self::Ja => Some(Locale::Ja),
            Self::En => Some(Locale::En),
        }
    }

    pub fn resolve(self) -> Locale {
        self.explicit_locale()
            .unwrap_or_else(|| preferred(sys_locale::get_locales()))
    }
}

fn preferred(tags: impl IntoIterator<Item = impl AsRef<str>>) -> Locale {
    tags.into_iter()
        .find_map(|tag| Language::from_tag(tag.as_ref()).explicit_locale())
        .unwrap_or(Locale::En)
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_tag(&String::deserialize(deserializer)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Locale {
    Zh,
    Ja,
    En,
}

impl Locale {
    pub const fn text(self, zh: &'static str, ja: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::Zh => zh,
            Self::Ja => ja,
            Self::En => en,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Locale::En as u8);

pub fn set_locale(locale: Locale) {
    CURRENT.store(locale as u8, Ordering::Relaxed);
}

pub fn current_locale() -> Locale {
    match CURRENT.load(Ordering::Relaxed) {
        x if x == Locale::Zh as u8 => Locale::Zh,
        x if x == Locale::Ja as u8 => Locale::Ja,
        _ => Locale::En,
    }
}

/// Choose a message for the current language, in Chinese, Japanese, English order.
#[macro_export]
macro_rules! tr {
    ($zh:literal, $ja:literal, $en:literal $(,)?) => {
        $crate::i18n::current_locale().text($zh, $ja, $en)
    };
}

/// Keep Rust's compile-time format checks for all three translations.
#[macro_export]
macro_rules! tr_format {
    ($zh:literal, $ja:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::current_locale() {
            $crate::i18n::Locale::Zh => format!($zh $(, $arg)*),
            $crate::i18n::Locale::Ja => format!($ja $(, $arg)*),
            $crate::i18n::Locale::En => format!($en $(, $arg)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CatCoat, DotMode};

    #[test]
    fn system_preferences_skip_unsupported_tags_in_priority_order() {
        assert_eq!(preferred(["fr-CA", "ja_JP.UTF-8", "en"]), Locale::Ja);
        assert_eq!(preferred(["ZH-Hans-CN", "en-US"]), Locale::Zh);
        assert_eq!(preferred(["en_GB", "zh"]), Locale::En);
        assert_eq!(preferred(["C", "POSIX", "jargon", "auto"]), Locale::En);
        assert_eq!(preferred(std::iter::empty::<&str>()), Locale::En);
    }

    #[test]
    fn config_language_round_trips_and_accepts_region_variants() {
        for language in Language::ALL {
            let encoded = serde_json::to_string(&language).unwrap();
            assert_eq!(encoded, format!("\"{}\"", language.code()));
            assert_eq!(
                serde_json::from_str::<Language>(&encoded).unwrap(),
                language
            );
        }
        for (tag, expected) in [
            ("zh", Language::Zh),
            ("JA-jp", Language::Ja),
            (" en-US ", Language::En),
            ("fr", Language::Auto),
            ("", Language::Auto),
        ] {
            let encoded = serde_json::to_string(tag).unwrap();
            assert_eq!(
                serde_json::from_str::<Language>(&encoded).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn every_coat_and_marker_has_distinct_translations() {
        for names in
            CatCoat::ALL
                .map(|coat| [Locale::Zh, Locale::Ja, Locale::En].map(|l| coat.localized_name(l)))
                .into_iter()
                .chain([DotMode::Off, DotMode::Smart, DotMode::Always].map(|mode| {
                    [Locale::Zh, Locale::Ja, Locale::En].map(|l| mode.localized_name(l))
                }))
        {
            assert!(names.iter().all(|name| !name.is_empty()));
            assert!(names[2].is_ascii());
            assert_ne!(names[0], names[1]);
            assert_ne!(names[1], names[2]);
        }
    }
}
