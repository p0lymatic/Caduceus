//! Explicit local focus handoff from the existing command palette.
use super::{attachment_ingress::Scope, *};
use crate::i18n::ResolvedLang as Lang;

pub(super) fn title(l: Lang) -> &'static str {
    l.t(
        "Перейти к полю сообщения",
        "Focus message box",
        "Zum Nachrichtenfeld wechseln",
    )
}

pub(super) fn label(l: Lang) -> &'static str {
    l.t("Поле сообщения", "Message box", "Nachrichtenfeld")
}

impl MainWindow {
    pub(super) fn composer_focus_scope(&self, palette: Option<&gtk4::Window>) -> Option<Scope> {
        let input = &self.inner.input_view;
        if !self.window.is_mapped()
            || !input.is_mapped()
            || !input.is_sensitive()
            || !input.can_focus()
            || !input.is_focusable()
            || input.root().as_ref() != Some(self.window.upcast_ref())
            || self.chat_obscured_by_drawer()
            || self.window.visible_dialog().is_some()
            || self.inner.close_drafts.pending()
            || self.first_submit_pending()
            || self.model_pick_pending()
            || self.inner.saved_history.preview_visible()
            || self.inner.attachment_clear.slot.is_visible()
            || self.inner.chat_outline.root.is_visible()
            || self.slash_popover_visible()
            || gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some())
        {
            return None;
        }
        if self.has_main_transient_modal(palette) {
            return None;
        }
        // The file chooser already captures exactly the local editor visit,
        // including unsaved/offline drafts and a monotonic selection fence.
        self.attachment_scope()
    }

    pub(super) fn has_main_transient_modal(&self, except: Option<&gtk4::Window>) -> bool {
        // Preferences and a few older dialogs are GtkWindows rather than
        // AdwDialogs. Ignore only the exact palette making a focus handoff.
        gtk4::Window::list_toplevels().iter().any(|w| {
            w.downcast_ref::<gtk4::Window>().is_some_and(|window| {
                Some(window) != except
                    && window.is_mapped()
                    && window.is_modal()
                    && window.transient_for().as_ref() == Some(self.window.upcast_ref())
            })
        })
    }

    pub(super) fn focus_composer_from_palette(
        &self,
        palette: &gtk4::Window,
        scope: &Scope,
    ) -> bool {
        if !palette.is_mapped()
            || palette.transient_for().as_ref() != Some(self.window.upcast_ref())
            || self.composer_focus_scope(Some(palette)).as_ref() != Some(scope)
        {
            return false;
        }
        palette.close();
        if !palette.is_mapped() && self.composer_focus_scope(None).as_ref() == Some(scope) {
            // Do not touch the text buffer, selection, page, or scrollers.
            gtk4::prelude::RootExt::set_focus(&self.window, Some(&self.inner.input_view));
        }
        true
    }
}

#[cfg(test)]
mod tests;
