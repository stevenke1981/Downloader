//! Interface language: the bundled translations and the OS default.
use crate::{AppWindow, Tr};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// (gettext folder, native name). "en" is the source language.
pub(super) const LANGS: [(&str, &str); 8] = [
    ("zh_TW", "繁體中文"),
    ("zh_CN", "简体中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("es", "Español"),
    ("de", "Deutsch"),
    ("fr", "Français"),
];

/// Map the OS locale to one of our languages. Any Chinese locale other than
/// Simplified (CN/SG/Hans) uses Traditional Chinese.
pub(super) fn system_lang() -> &'static str {
    let loc = sys_locale::get_locale()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .replace('_', "-");
    if loc.starts_with("zh") {
        return if loc.contains("hans") || loc.ends_with("-cn") || loc.ends_with("-sg") {
            "zh_CN"
        } else {
            "zh_TW"
        };
    }
    let p = loc.split('-').next().unwrap_or("");
    LANGS.iter().map(|l| l.0).find(|c| *c == p).unwrap_or("en")
}

pub(super) fn apply_lang(code: &str) {
    let c = if code.is_empty() { system_lang() } else { code };
    let _ = slint::select_bundled_translation(if c == "en" { "" } else { c });
}

pub(super) fn set_languages_model(ui: &AppWindow) {
    let mut v: Vec<SharedString> = vec![ui.global::<Tr>().invoke_system_default()];
    v.extend(LANGS.iter().map(|l| SharedString::from(l.1)));
    ui.set_languages(ModelRc::new(VecModel::from(v)));
}
