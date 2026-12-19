//! Presentation only: existing explicit copy actions still write the same bytes.
use super::*;
use crate::i18n::ResolvedLang as Lang;

pub(super) fn code_copy_name(l: Lang) -> &'static str {
    l.t("Копировать код", "Copy code", "Code kopieren")
}

impl MainWindow {
    pub(in crate::ui) fn write_main_copy(&self, text: &str) {
        #[cfg(test)]
        if crate::ui::copy_test::record(text) {
            return;
        }
        self.window.clipboard().set_text(text);
    }

    pub(super) fn show_copy_feedback(&self) {
        let title = tr(self.lang(), "copied");
        let toast = self.inner.copy_feedback.upgrade().unwrap_or_else(|| {
            let toast = adw::Toast::builder()
                .title(title)
                .use_markup(false)
                .timeout(2)
                .build();
            let inner = Rc::downgrade(&self.inner);
            toast.connect_dismissed(move |toast| {
                if let Some(inner) = inner.upgrade() {
                    if inner.copy_feedback.upgrade().as_ref() == Some(toast) {
                        inner.copy_feedback.set(None);
                    }
                }
            });
            self.inner.copy_feedback.set(Some(&toast));
            toast
        });
        toast.set_title(title);
        self.inner.notices.add_toast(toast);
    }

    pub(super) fn observe_completed_code_copy(&self, copy: &gtk4::Button, l: Lang) {
        copy.update_property(&[gtk4::accessible::Property::Label(code_copy_name(l))]);
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        // Connected after the existing Markdown setter. There is no second
        // write, and the shared hot/Spotlight/import renderer needs no hook.
        copy.connect_closure(
            "clicked",
            true,
            glib::closure_local!(move |button: gtk4::Button| {
                if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                    if button.is_mapped() && button.is_ancestor(&inner.messages_box) {
                        MainWindow { inner, window }.show_copy_feedback();
                    }
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests;
