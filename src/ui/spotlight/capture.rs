use super::*;
use std::time::Duration;

/// A portal reply can arrive after Escape, the start of another capture,
/// a profile switch or a reconnect. Only the original destination can use it.
pub(super) struct Capture {
    pub id: u64,
    text: String,
    instance: String,
    session: Option<String>,
    api: Option<crate::desktop_api::Api>,
}

impl Capture {
    fn still_current(&self, st: &AppState) -> bool {
        self.instance == st.config.hermes.active_instance_id
            && self.session == st.spotlight_session_id
            && st.connection == ConnectionStatus::Connected
            && match (&self.api, &st.desktop_api) {
                (Some(a), Some(b)) => a.is_active() && a.same_connection(b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl SpotlightWindow {
    pub(super) fn begin_capture(&self, text: String) {
        if self.capturing() {
            return;
        }
        let id = self.inner.capture_sequence.get().wrapping_add(1);
        self.inner.capture_sequence.set(id);
        let (hide, max_width, jpeg_quality) = {
            let st = self.inner.state.borrow();
            self.inner.capture.replace(Some(Capture {
                id,
                text,
                instance: st.config.hermes.active_instance_id.clone(),
                session: st.spotlight_session_id.clone(),
                api: st.desktop_api.clone(),
            }));
            let prefs = &st.config.screenshot;
            (
                prefs.hide_window_during_capture,
                prefs.max_width,
                prefs.jpeg_quality,
            )
        };
        self.inner.entry.set_editable(false);
        self.refresh_status_only();
        // Keep the Wayland surface mapped. Unmapping would lose the activation
        // token and may move the popup or leave it behind the focused window.
        if hide {
            self.inner.card.remove_css_class("spotlight-open");
            self.inner.card.add_css_class("capturing")
        }
        let sp = self.clone();
        let wait = if hide {
            if self.motion() {
                185
            } else {
                70
            }
        } else {
            0
        };
        glib::timeout_add_local_once(Duration::from_millis(wait), move || {
            if sp
                .inner
                .capture
                .borrow()
                .as_ref()
                .is_none_or(|c| c.id != id)
            {
                return;
            }
            let request = UiCommand::CaptureScreenshot {
                target: CaptureTarget::Spotlight(id),
                max_width,
                jpeg_quality,
            };
            if sp.inner.ui_tx.try_send(request).is_err() {
                sp.complete_captured_prompt(id, None)
            }
        });
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        glib::timeout_add_local_once(Duration::from_secs(60), move || {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                SpotlightWindow { inner, window }.complete_captured_prompt(id, None)
            }
        });
    }

    pub(super) fn capturing(&self) -> bool {
        self.inner.capture.borrow().is_some()
    }

    pub(super) fn cancel_capture(&self) {
        self.inner.capture.take();
        self.inner.entry.set_editable(true);
        self.inner.card.remove_css_class("capturing");
        self.refresh_status_only();
    }

    pub fn complete_captured_prompt(&self, id: u64, att: Option<Attachment>) {
        if self
            .inner
            .capture
            .borrow()
            .as_ref()
            .is_none_or(|c| c.id != id)
        {
            return;
        }
        let Some(pending) = self.inner.capture.take() else {
            return;
        };
        self.inner.card.remove_css_class("capturing");
        self.inner.entry.set_editable(true);
        let current = pending.still_current(&self.inner.state.borrow());
        if let Some(att) = att.filter(|_| current) {
            self.dispatch_prompt(pending.text, vec![att]);
        } else {
            // A prompt describing the screen must not leave the application
            // without the context the user explicitly requested.
            let l = resolve_lang(&self.inner.state.borrow().config.language);
            self.notice(l.t(
                "Снимок не отправлен. Повторите попытку или отключите экран.",
                "Screenshot not sent. Retry or turn off screen capture.",
                "Bildschirmfoto nicht gesendet. Erneut versuchen oder Aufnahme ausschalten.",
            ));
        }
        if self.window.is_active() {
            self.inner.entry.grab_focus_without_selecting();
        }
    }

    pub(in crate::ui) fn failed_to_start(&self, message: &str) {
        let msg = self
            .inner
            .state
            .borrow_mut()
            .pending_spotlight_user_msg
            .take();
        if let Some(msg) = msg {
            if self.inner.entry.text().is_empty() {
                self.inner.entry.set_text(&msg.text)
            }
        }
        self.refresh_response();
        self.notice(message);
    }

    pub(in crate::ui) fn notice(&self, text: &str) {
        self.inner.notice.replace(Some(text.replace('\0', "�")));
        self.refresh_status_only();
    }
}
