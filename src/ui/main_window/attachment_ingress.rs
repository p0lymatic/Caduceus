//! Local draft attachment acquisition and feedback, without uploading.
use super::*;
use crate::i18n::ResolvedLang;
use std::{
    borrow::Cow,
    io::{self, Read},
    path::{Path, PathBuf},
};

const CHOOSER_FILES: u32 = 8;
const CHOOSER_BYTES: usize = 32 * 1024 * 1024;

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

fn read_attachment<E>(
    path: &Path,
    read: impl FnOnce(&Path) -> Result<Vec<u8>, E>,
) -> Result<Attachment, E> {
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

#[derive(Default)]
struct Selection {
    files: Vec<Attachment>,
    skipped: u32,
    unreadable: bool,
    size_limited: bool,
}

impl Selection {
    fn message(&self, l: ResolvedLang) -> Cow<'static, str> {
        let added = self.files.len();
        let skipped = self.skipped;
        match (added, skipped) {
            (1, 0) => Feedback::Attached.text(l).into(),
            (0, 0) => Feedback::NotAttached.text(l).into(),
            (0, 1) if self.unreadable => Feedback::Unreadable.text(l).into(),
            (0, 1) if !self.size_limited => Feedback::NotAttached.text(l).into(),
            (_, 0) => format!(
                "{}: {added}",
                l.t(
                    "В черновик добавлено файлов",
                    "Files added to draft",
                    "Dateien zum Entwurf hinzugefügt"
                )
            )
            .into(),
            (_, _) => {
                let mut message = format!(
                    "{}: {added} · {}: {skipped}",
                    l.t("Добавлено", "Added", "Hinzugefügt"),
                    l.t("Не прикреплено", "Not attached", "Nicht angehängt"),
                );
                if self.size_limited {
                    let unit = l.t("МиБ", "MiB", "MiB");
                    let limit = l.t("лимит", "limit", "Limit");
                    let size = CHOOSER_BYTES / (1024 * 1024);
                    message.push_str(&format!(" ({limit}: {size} {unit})"));
                }
                message.into()
            }
        }
    }
}

fn too_many(l: ResolvedLang) -> String {
    match l {
        ResolvedLang::Ru => format!("Выберите не больше {CHOOSER_FILES} файлов"),
        ResolvedLang::En => format!("Select {CHOOSER_FILES} files or fewer"),
        ResolvedLang::De => format!("Wähle höchstens {CHOOSER_FILES} Dateien"),
    }
}

enum SelectionError {
    Read,
    Size,
}

fn bounded_read(reader: impl Read, budget: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // Read one extra byte to distinguish an exact fit from a partial file;
    // a selected file is never silently attached in truncated form.
    reader.take(budget as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read_selection(
    count: u32,
    mut path: impl FnMut(u32) -> Option<PathBuf>,
    mut read: impl FnMut(&Path, usize) -> io::Result<Vec<u8>>,
    mut budget: usize,
) -> Option<Selection> {
    if count > CHOOSER_FILES {
        return None; // Don't even inspect a subset of a rejected selection.
    }

    let mut selected = Selection::default();
    for pos in 0..count {
        let Some(path) = path(pos) else {
            selected.skipped += 1;
            continue;
        };
        match read_attachment(&path, |path| {
            let bytes = read(path, budget).map_err(|_| SelectionError::Read)?;
            if bytes.len() > budget {
                return Err(SelectionError::Size);
            }
            Ok(bytes)
        }) {
            Ok(attachment) => {
                budget -= attachment.raw_bytes.len();
                selected.files.push(attachment);
            }
            Err(error) => {
                selected.skipped += 1;
                match error {
                    SelectionError::Read => selected.unreadable = true,
                    SelectionError::Size => selected.size_limited = true,
                }
            }
        }
    }
    Some(selected)
}

#[derive(PartialEq, Eq)]
pub(super) struct Scope {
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
    pub(super) fn attachment_scope(&self) -> Option<Scope> {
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
            .title(tr(self.lang(), "attach_files"))
            .build();
        let mw = self.clone();
        picker.open_multiple(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| mw.finish_attachment_choice(scope, result),
        );
    }

    fn finish_attachment_choice(
        &self,
        old_scope: Scope,
        result: Result<gio::ListModel, glib::Error>,
    ) {
        if self.attachment_scope().as_ref() != Some(&old_scope) {
            return;
        }
        let files = match result {
            Ok(files) => files,
            Err(error) if cancelled(&error) => return,
            Err(_) => {
                self.attachment_feedback(Feedback::NotAttached);
                return;
            }
        };
        let selection = read_selection(
            files.n_items(),
            |pos| files.item(pos).and_downcast::<gio::File>()?.path(),
            |path, budget| bounded_read(std::fs::File::open(path)?, budget),
            CHOOSER_BYTES,
        );
        let l = self.lang();
        let Some(selection) = selection else {
            self.show_attachment_feedback(&too_many(l));
            return;
        };
        let message = selection.message(l);
        if !selection.files.is_empty() {
            self.add_attachments(selection.files);
        }
        self.show_attachment_feedback(&message);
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
        self.show_attachment_feedback(result.text(self.lang()));
    }

    fn show_attachment_feedback(&self, message: &str) {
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
