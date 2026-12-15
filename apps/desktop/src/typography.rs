use gpui::{App, Font, FontFallbacks, FontFeatures, font};
use std::{
    borrow::Cow,
    sync::{Arc, LazyLock},
};

static FALLBACKS: LazyLock<FontFallbacks> =
    LazyLock::new(|| FontFallbacks::from_fonts(vec!["Vazirmatn".into()]));
static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

pub fn load(cx: &App) -> bool {
    // Register discrete faces so GPUI backends that match faces without
    // variable axes can render actual weight differences.
    let result = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Inter-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/Vazirmatn-Bold.ttf")),
    ]);
    if let Err(error) = result {
        eprintln!("Pira: could not load bundled fonts: {error}");
        return false;
    }
    true
}

pub fn ui(loaded: bool) -> Font {
    if !loaded {
        return font(".SystemUIFont");
    }
    let mut font = font("Inter");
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn display_preserves_mixed_name_but_makes_bidi_controls_visible() {
        assert_eq!(
            path_label(Path::new("گزارش-2026 (final).zip")),
            "\u{2066}گزارش-2026 (final).zip\u{2069}"
        );
        assert_eq!(
            path_label(Path::new("test\u{202e}.zip")),
            "\u{2066}test<U+202E>.zip\u{2069}"
        );
    }
}
