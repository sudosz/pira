use gpui::{App, Font, FontFallbacks, FontFeatures, font};
use std::{
    borrow::Cow,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

static LOADED: AtomicBool = AtomicBool::new(false);

static FALLBACKS: LazyLock<FontFallbacks> =
    LazyLock::new(|| FontFallbacks::from_fonts(vec!["Vazirmatn".into()]));
static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

pub fn load(cx: &App) -> bool {
    // Register discrete faces so GPUI backends that match faces without
    // variable axes can render actual weight differences.
    let result = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/GeistMono-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/GeistMono-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/GeistMono-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Bold.ttf")),
    ]);
    if let Err(error) = result {
        eprintln!("Pira: could not load bundled fonts: {error}");
        return false;
    }
    LOADED.store(true, Ordering::Relaxed);
    true
}

pub fn ui(loaded: bool) -> Font {
    if !loaded {
        return font(".SystemUIFont");
    }
    let mut font = font("IBM Plex Sans");
    font.fallbacks = Some(FALLBACKS.clone());
    font
}

pub fn mono() -> Font {
    if !LOADED.load(Ordering::Relaxed) {
        return font(".SystemUIFont");
    }
    let mut font = font("Geist Mono");
    font.fallbacks = Some(FALLBACKS.clone());
    font
}

pub fn tabular() -> FontFeatures {
    TABULAR.clone()
}

pub fn path_label(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    let mut label = String::with_capacity(path.len() + 6);
    label.push('\u{2066}');
    for ch in path.chars() {
        if ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            use std::fmt::Write as _;
            let _ = write!(label, "<U+{:04X}>", ch as u32);
        } else {
            label.push(ch);
        }
    }
    label.push('\u{2069}');
    label
}

/// Preserve short, conventional extensions when a long or mixed-script
/// path is clipped. This is display-only; callers keep the original Path.
pub fn split_extension(path: &std::path::Path) -> Option<(String, String)> {
    let name = path.file_name()?.to_str()?;
    let extension = path.extension()?.to_str()?;
    if (path.to_str()?.is_ascii() && name.chars().count() < 40)
        || extension.is_empty()
        || extension.len() > 12
        || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    let prefix = path.with_extension("");
    Some((
        path_label(&prefix),
        path_label(std::path::Path::new(&format!(".{extension}"))),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn long_and_mixed_paths_keep_a_display_only_extension() {
        let mixed = Path::new("گزارش‌ها/Backup-۱۴۰۵ (v2).zip");
        assert_eq!(
            split_extension(mixed),
            Some((
                "\u{2066}گزارش‌ها/Backup-۱۴۰۵ (v2)\u{2069}".into(),
                "\u{2066}.zip\u{2069}".into()
            ))
        );
        let mixed = Path::new("چک‌لیست ۱۲۳.txt");
        assert_eq!(split_extension(mixed).unwrap().1, "\u{2066}.txt\u{2069}");
        let long = Path::new("a-very-long-filename-with-repeated-report-sections-and-data.sqlite");
        assert_eq!(split_extension(long).unwrap().1, "\u{2066}.sqlite\u{2069}");
        assert_eq!(split_extension(Path::new("ordinary.txt")), None);
        assert_eq!(split_extension(Path::new(".bashrc")), None);
        assert_eq!(path_label(mixed), "\u{2066}چک‌لیست ۱۲۳.txt\u{2069}");
    }

    #[test]
    fn display_preserves_mixed_name_but_makes_bidi_controls_visible() {
        assert_eq!(
            path_label(Path::new("گزارش-2026 (final).zip")),
            "\u{2066}گزارش-2026 (final).zip\u{2069}"
        );
        assert_eq!(
            path_label(Path::new("گزارش‌ها/Backup-۱۴۰۵ (v2).zip")),
            "\u{2066}گزارش‌ها/Backup-۱۴۰۵ (v2).zip\u{2069}"
        );
        assert_eq!(
            path_label(Path::new("چک‌لیست ۱۲۳.txt")),
            "\u{2066}چک‌لیست ۱۲۳.txt\u{2069}"
        );
        assert_eq!(
            path_label(Path::new("test\u{202e}.zip")),
            "\u{2066}test<U+202E>.zip\u{2069}"
        );
    }
}
