//! Keyboard-driven chat text scaling matching Preferences bounds.
use super::*;
use crate::i18n::ResolvedLang;

pub(super) const MIN_FONT_SIZE: u32 = 11;
pub(super) const MAX_FONT_SIZE: u32 = 22;
pub(super) const DEFAULT_FONT_SIZE: u32 = 14;
pub(super) const MIN_CODE_FONT_SIZE: u32 = 10;
pub(super) const MAX_CODE_FONT_SIZE: u32 = 20;
pub(super) const DEFAULT_CODE_FONT_SIZE: u32 = 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Increase,
    Decrease,
    Reset,
}

pub(super) fn apply_step(cfg: &mut crate::config::AppearanceConfig, step: Step) -> bool {
    let (next_font, next_code) = match step {
        Step::Increase => (
            cfg.font_size
                .saturating_add(1)
                .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            cfg.code_font_size
                .saturating_add(1)
                .clamp(MIN_CODE_FONT_SIZE, MAX_CODE_FONT_SIZE),
        ),
        Step::Decrease => (
            cfg.font_size
                .saturating_sub(1)
                .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            cfg.code_font_size
                .saturating_sub(1)
                .clamp(MIN_CODE_FONT_SIZE, MAX_CODE_FONT_SIZE),
        ),
        Step::Reset => (DEFAULT_FONT_SIZE, DEFAULT_CODE_FONT_SIZE),
    };
    if next_font == cfg.font_size && next_code == cfg.code_font_size {
        return false;
    }
    cfg.font_size = next_font;
    cfg.code_font_size = next_code;
    true
}

pub(super) fn toast_label(lang: ResolvedLang, font_size: u32) -> String {
    match lang {
        ResolvedLang::Ru => format!("Размер текста: {font_size} px"),
        ResolvedLang::En => format!("Text size: {font_size} px"),
        ResolvedLang::De => format!("Textgröße: {font_size} px"),
    }
}

pub(super) fn increase_title(l: ResolvedLang) -> &'static str {
    l.t("Увеличить текст", "Increase text size", "Text vergrößern")
}

pub(super) fn decrease_title(l: ResolvedLang) -> &'static str {
    l.t("Уменьшить текст", "Decrease text size", "Text verkleinern")
}

pub(super) fn reset_title(l: ResolvedLang) -> &'static str {
    l.t(
        "Сбросить размер текста",
        "Reset text size",
        "Textgröße zurücksetzen",
    )
}

impl MainWindow {
    pub(super) fn step_text_scale(&self, step: Step) -> bool {
        if self.inner.root_stack.visible_child_name().as_deref() != Some("main")
            || self.window.visible_dialog().is_some()
        {
            return false;
        }
        let (font_size, lang, save_err) = {
            let mut st = self.inner.state.borrow_mut();
            let changed = apply_step(&mut st.config.appearance, step);
            let font_size = st.config.appearance.font_size;
            let lang = resolve_lang(&st.config.language);
            let save_err = if changed {
                crate::apply_appearance_css(&st.config.appearance);
                st.config.save().err()
            } else {
                None
            };
            (font_size, lang, save_err)
        };
        if let Some(err) = save_err {
            self.show_error(&err);
        }
        if let Some(prev) = self.inner.text_scale_feedback.upgrade() {
            prev.dismiss();
        }
        let toast = adw::Toast::builder()
            .title(toast_label(lang, font_size))
            .timeout(2)
            .build();
        self.inner.text_scale_feedback.set(Some(&toast));
        self.inner.notices.add_toast(toast);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppearanceConfig;

    #[test]
    fn apply_step_increases_decreases_resets_and_clamps_bounds() {
        let mut cfg = AppearanceConfig::default();
        assert!(apply_step(&mut cfg, Step::Increase));
        assert_eq!(cfg.font_size, DEFAULT_FONT_SIZE + 1);
        assert_eq!(cfg.code_font_size, DEFAULT_CODE_FONT_SIZE + 1);

        assert!(apply_step(&mut cfg, Step::Decrease));
        assert_eq!(cfg.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(cfg.code_font_size, DEFAULT_CODE_FONT_SIZE);
        assert!(!apply_step(&mut cfg, Step::Reset));

        cfg.font_size = MAX_FONT_SIZE;
        cfg.code_font_size = MAX_CODE_FONT_SIZE;
        assert!(!apply_step(&mut cfg, Step::Increase));
        assert_eq!(cfg.font_size, MAX_FONT_SIZE);
        assert_eq!(cfg.code_font_size, MAX_CODE_FONT_SIZE);

        cfg.font_size = MIN_FONT_SIZE;
        cfg.code_font_size = MIN_CODE_FONT_SIZE;
        assert!(!apply_step(&mut cfg, Step::Decrease));
        assert_eq!(cfg.font_size, MIN_FONT_SIZE);
        assert_eq!(cfg.code_font_size, MIN_CODE_FONT_SIZE);

        assert!(apply_step(&mut cfg, Step::Reset));
        assert_eq!(cfg.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(cfg.code_font_size, DEFAULT_CODE_FONT_SIZE);
    }

    #[test]
    fn toast_label_is_localized_in_all_languages() {
        assert_eq!(toast_label(ResolvedLang::Ru, 16), "Размер текста: 16 px");
        assert_eq!(toast_label(ResolvedLang::En, 16), "Text size: 16 px");
        assert_eq!(toast_label(ResolvedLang::De, 16), "Textgröße: 16 px");
    }
}
