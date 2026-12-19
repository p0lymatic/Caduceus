//! Single-file feedback shared by the composer drop target and file chooser.
use super::*;
use crate::i18n::ResolvedLang;
use std::{io, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feedback {
    Attached,
    Unreadable,
    NotAttached,
}

impl Feedback {
    fn text(self, l: ResolvedLang) -> &'static str {
        match self {
            Self::Attached => l.t(
                "Файл добавлен в черновик",
                "File added to draft",
                "Datei zum Entwurf hinzugefügt",
            ),
            Self::Unreadable => l.t(
                "Файл не прикреплён: не удалось прочитать",
                "File not attached: couldn't read it",
                "Datei nicht angehängt: nicht lesbar",
            ),
            Self::NotAttached => l.t(
                "Файл не прикреплён",
                "File not attached",
                "Datei nicht angehängt",
            ),
        }
    }
}

fn read_attachment(
    path: &Path,
    read: impl FnOnce(&Path) -> io::Result<Vec<u8>>,
) -> io::Result<Attachment> {
    let bytes = read(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let (is_image, mime) = match ext.as_str() {
        "png" => (true, "image/png"),
        "jpg" | "jpeg" => (true, "image/jpeg"),
        "webp" => (true, "image/webp"),
        "pdf" => (false, "application/pdf"),
        "txt" | "md" | "rs" | "py" | "json" | "toml" => (false, "text/plain"),
        _ => (false, "application/octet-stream"),
    };
    Ok(Attachment {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        is_image,
        mime: mime.to_string(),
        base64_data: base64::engine::general_purpose::STANDARD.encode(&bytes),
        raw_bytes: bytes,
    })
}

#[derive(PartialEq, Eq)]
struct Scope {
    key: DraftKey,
    live: Option<String>,
    draft_serial: u64,
    opening_serial: u64,
}

fn cancelled(error: &glib::Error) -> bool {
    error.matches(gtk4::DialogError::Dismissed)
        || error.matches(gtk4::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled)
}

impl MainWindow {
    fn attachment_scope(&self) -> Option<Scope> {
        if self.inner.opening.get().is_some()
            || !self.window.is_visible()
            || !self.inner.input_view.is_editable()
            || self.inner.root_stack.visible_child_name().as_deref() != Some("main")
            || self.inner.page_stack.visible_child_name().as_deref() != Some("chat")
        {
            return None;
        }
        let st = self.state().borrow();
        let key = draft_key_for(&st);
        (self.inner.draft_key.borrow().as_ref() == Some(&key)).then(|| Scope {
            key,
            live: st.main_session_id.clone(),
            draft_serial: self.inner.draft_serial.get(),
            opening_serial: self.inner.opening_serial.get(),
        })
    }

    pub(super) fn single_file_drop(&self, value: &glib::Value) -> bool {
        let Some(path) = value.get::<gio::File>().ok().and_then(|file| file.path()) else {
            return false; // Non-file input still goes to GTK's normal editor.
        };
        if self.attachment_scope().is_some() {
            self.attach_path(&path);
        } else if self.inner.input_view.is_mapped() {
            self.attachment_feedback(Feedback::NotAttached);
        }
        // A recognized local file drop is consumed even when rejected by the
        // composer, so GtkTextView cannot fall back to inserting its path.
        // The chip and feedback, not this event result, say what was attached.
        true
    }

    pub(super) fn pick_local_attachment(&self) {
        let Some(scope) = self.attachment_scope() else {
            return;
        };
        let picker = gtk4::FileDialog::builder()
            .title(tr(self.lang(), "attach_file"))
            .build();
        let mw = self.clone();
        picker.open(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| mw.finish_attachment_choice(scope, result),
        );
    }

    fn finish_attachment_choice(&self, old_scope: Scope, result: Result<gio::File, glib::Error>) {
        if self.attachment_scope().as_ref() != Some(&old_scope) {
            return;
        }
        match result {
            Ok(file) => {
                if let Some(path) = file.path() {
                    self.attach_path(&path);
                } else {
                    self.attachment_feedback(Feedback::NotAttached);
                }
            }
            Err(error) if cancelled(&error) => (),
            Err(_) => self.attachment_feedback(Feedback::NotAttached),
        }
    }

    fn attach_path(&self, path: &Path) {
        let status = match read_attachment(path, |path| std::fs::read(path)) {
            Ok(attachment) => {
                self.add_attachment(attachment);
                Feedback::Attached
            }
            Err(_) => Feedback::Unreadable,
        };
        self.attachment_feedback(status);
    }

    fn attachment_feedback(&self, result: Feedback) {
        let message = result.text(self.lang());
        let toast = self.inner.attachment_feedback.upgrade().unwrap_or_else(|| {
            let toast = adw::Toast::builder()
                .title(message)
                .use_markup(false)
                .timeout(4)
                .build();
            let inner = Rc::downgrade(&self.inner);
            toast.connect_dismissed(move |toast| {
                if let Some(inner) = inner.upgrade() {
                    if inner.attachment_feedback.upgrade().as_ref() == Some(toast) {
                        inner.attachment_feedback.set(None);
                    }
                }
            });
            self.inner.attachment_feedback.set(Some(&toast));
            toast
        });
        // Updating the same notification resets its timeout instead of
        // queuing stale success behind a newer read failure (or vice versa).
        toast.set_title(message);
        self.inner.notices.add_toast(toast);
    }

    pub(super) fn dismiss_attachment_feedback(&self) {
        if let Some(toast) = self.inner.attachment_feedback.upgrade() {
            self.inner.attachment_feedback.set(None);
            toast.dismiss();
        }
    }
}

#[cfg(test)]
mod tests;
