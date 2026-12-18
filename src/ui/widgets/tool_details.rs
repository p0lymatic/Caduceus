//! Only the received, display-facing text is used here. A collapsed card
//! retains identity, not another copy of large arguments or tool output.
use super::*;
use crate::{desktop_api::enc, state::AppState};
use std::rc::Weak;

#[derive(Clone, Copy)]
pub(in crate::ui) enum ToolSurface {
    Chat,
    Spotlight,
}

pub(in crate::ui) struct ToolSource {
    state: Weak<RefCell<AppState>>,
    surface: ToolSurface,
    session: String,
    message: String,
    index: usize,
    id: String,
}

impl ToolSource {
    pub fn new(
        state: &Rc<RefCell<AppState>>,
        surface: ToolSurface,
        session: &str,
        message: &str,
        index: usize,
        id: &str,
    ) -> Self {
        Self {
            state: Rc::downgrade(state),
            surface,
            session: session.into(),
            message: message.into(),
            index,
            id: id.into(),
        }
    }

    pub(super) fn key(&self) -> String {
        format!(
            "tool-{}:{}:{}:{}",
            enc(&self.session),
            enc(&self.message),
            self.index,
            enc(&self.id)
        )
    }

    fn with_current_tool<R>(&self, f: impl FnOnce(&ToolCallItem) -> R) -> Option<R> {
        let state = self.state.upgrade()?;
        let state = state.try_borrow().ok()?;
        let active = match self.surface {
            ToolSurface::Chat => state.main_session_id.as_deref(),
            ToolSurface::Spotlight => state.spotlight_session_id.as_deref(),
        };
        if active != Some(self.session.as_str()) {
            return None;
        }
        let tool = state
            .live_sessions
            .get(&self.session)?
            .messages
            .iter()
            .find(|m| m.id == self.message)?
            .tools
            .get(self.index)?;
        (tool.tool_id == self.id).then(|| f(tool))
    }
}

#[derive(Clone, Copy)]
struct Budget {
    bytes: usize,
    columns: usize,
    lines: usize,
    height: i32,
}
impl ToolSurface {
    fn budget(self) -> Budget {
        match self {
            Self::Chat => Budget {
                bytes: 2800,
                columns: 132,
                lines: 14,
                height: 126,
            },
            Self::Spotlight => Budget {
                bytes: 1400,
                columns: 96,
                lines: 8,
                height: 82,
            },
        }
    }
}

#[derive(Default)]
struct Preview {
    text: String,
    truncated: bool,
    escaped: bool,
}

fn invisible(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c,
        '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
        '\u{2028}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

fn preview(raw: &str, budget: Budget) -> Preview {
    use std::fmt::Write as _;
    let mut result = Preview::default();
    let mut input = raw.chars().peekable();
    let mut lines = 1;
    let mut columns = 0;
    while let Some(c) = input.next() {
        // Keep ordinary CRLF line breaks; a bare carriage return is inert and visible.
        if c == '\r' && input.peek() == Some(&'\n') {
            continue;
        }
        let escaped = invisible(c);
        let width = if escaped {
            10
        } else if c == '\t' {
            4
        } else if c.is_ascii() {
            1
        } else {
            2
        };
        let glyph_bytes = if escaped { 10 } else { c.len_utf8() };
        if result.text.len() + glyph_bytes > budget.bytes
            || (c == '\n' && lines >= budget.lines)
            || (c != '\n' && columns + width > budget.columns)
        {
            result.truncated = true;
            break;
        }
        if escaped {
            let _ = write!(result.text, "\\u{{{:04X}}}", c as u32);
            result.escaped = true;
        } else {
            result.text.push(c);
        }
        if c == '\n' {
            lines += 1;
            columns = 0;
        } else {
            columns += width;
        }
    }
    result
}

pub(super) fn header_name(raw: &str, lang: ResolvedLang) -> String {
    let name = preview(
        raw,
        Budget {
            bytes: 260,
            columns: 78,
            lines: 1,
            height: 0,
        },
    );
    if name.text.trim().is_empty() {
        lang.t("Вызов инструмента", "Tool call", "Werkzeugaufruf")
            .into()
    } else if name.truncated {
        format!("{}…", name.text)
    } else {
        name.text
    }
}

#[derive(Clone, Copy)]
enum Side {
    Input,
    Output,
}
impl Side {
    fn title(self, l: ResolvedLang) -> &'static str {
        match self {
            Self::Input => l.t("Вход", "Input", "Eingabe"),
            Self::Output => l.t("Вывод", "Output", "Ausgabe"),
        }
    }
    fn text(self, tool: &ToolCallItem) -> Option<&str> {
        let value = match self {
            Self::Input => &tool.args_text,
            Self::Output => tool.result_text.as_ref()?,
        };
        (!value.is_empty()).then_some(value.as_str())
    }
    fn copy_label(self, l: ResolvedLang) -> &'static str {
        match self {
            Self::Input => l.t(
                "Копировать весь полученный вход",
                "Copy all received input",
                "Gesamte empfangene Eingabe kopieren",
            ),
            Self::Output => l.t(
                "Копировать весь полученный вывод",
                "Copy all received output",
                "Gesamte empfangene Ausgabe kopieren",
            ),
        }
    }
    fn style(self) -> &'static str {
        match self {
            Self::Input => "tool-copy-input",
            Self::Output => "tool-copy-output",
        }
    }
    fn empty(self, l: ResolvedLang, status: &ToolStatus) -> &'static str {
        match self {
            Self::Input => l.t(
                "Вход не получен.",
                "No input received.",
                "Keine Eingabe empfangen.",
            ),
            Self::Output if *status == ToolStatus::Running => l.t(
                "Вывод ещё не получен.",
                "Waiting for output.",
                "Warte auf Ausgabe.",
            ),
            Self::Output => l.t(
                "Вывод не получен.",
                "No output received.",
                "Keine Ausgabe empfangen.",
            ),
        }
    }
}

fn caption(text: &str, style: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .use_markup(false)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .xalign(0.)
        .css_classes(["caption", style])
        .build()
}

fn write_copy(button: &gtk4::Button, text: &str) {
    #[cfg(test)]
    if COPY_TEST.with(|value| {
        if let Some(record) = value.borrow_mut().as_mut() {
            record.push(text.to_owned());
            true
        } else {
            false
        }
    }) {
        return;
    }
    // A native C string would stop at an embedded NUL. The byte provider
    // stays plain text and offers exactly the display payload on request.
    if text.contains('\0') {
        let bytes = glib::Bytes::from_owned(text.as_bytes().to_vec());
        let provider = gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &bytes);
        let _ = button.clipboard().set_content(Some(&provider));
    } else {
        button.clipboard().set_text(text);
    }
}

pub(super) fn body(source: &Rc<ToolSource>, l: ResolvedLang, status: &ToolStatus) -> gtk4::Box {
    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .css_classes(["tool-card-body"])
        .build();
    let budget = source.surface.budget();
    for side in [Side::Input, Side::Output] {
        let section = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        section.add_css_class("tool-detail-section");
        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let heading = caption(side.title(l), "tool-detail-title");
        heading.set_hexpand(true);
        head.append(&heading);
        section.append(&head);
        if let Some(data) = source
            .with_current_tool(|t| side.text(t).map(|s| preview(s, budget)))
            .flatten()
        {
            let copy_label = side.copy_label(l);
            let copy = gtk4::Button::builder()
                .icon_name("edit-copy-symbolic")
                .tooltip_text(copy_label)
                .css_classes(["flat", "tool-copy", side.style()])
                .build();
            copy.update_property(&[gtk4::accessible::Property::Label(copy_label)]);
            let source = source.clone();
            copy.connect_clicked(move |b| {
                if b.is_mapped() {
                    source.with_current_tool(|tool| {
                        if let Some(text) = side.text(tool) {
                            write_copy(b, text);
                        }
                    });
                }
            });
            head.append(&copy);
            let lab = gtk4::Label::builder()
                .label(&data.text)
                .use_markup(false)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .selectable(true)
                .xalign(0.)
                .css_classes(["code-content", "tool-preview-text"])
                .build();
            let view = gtk4::ScrolledWindow::builder()
                .propagate_natural_height(true)
                .max_content_height(budget.height)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .child(&lab)
                .build();
            view.add_css_class("tool-preview");
            section.append(&view);
            if data.truncated {
                section.append(&caption(
                    l.t(
                        "Предпросмотр сокращён. Можно скопировать весь полученный текст.",
                        "Shortened preview. You can copy all received text.",
                        "Gekürzte Vorschau. Der gesamte empfangene Text lässt sich kopieren.",
                    ),
                    "tool-preview-note",
                ));
            }
            if data.escaped {
                section.append(&caption(l.t(
                    "Управляющие символы обозначены явно; при копировании сохраняется полученный текст.",
                    "Control characters are shown visibly; copying keeps the received text.",
                    "Steuerzeichen sind sichtbar dargestellt; beim Kopieren bleibt der empfangene Text erhalten.",
                ),"tool-preview-note"));
            }
        } else {
            section.append(&caption(side.empty(l, status), "tool-preview-note"));
        }
        body.append(&section);
    }
    body
}

#[cfg(test)]
thread_local! {
    static COPY_TEST: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Observe writes from the synthetic GTK test without accessing any clipboard.
#[cfg(test)]
pub(in crate::ui) struct CopyTest;
#[cfg(test)]
impl CopyTest {
    pub fn new() -> Self {
        COPY_TEST.with(|c| *c.borrow_mut() = Some(Vec::new()));
        Self
    }
    pub fn take(&self) -> Vec<String> {
        COPY_TEST.with(|c| std::mem::take(c.borrow_mut().as_mut().unwrap()))
    }
}
#[cfg(test)]
impl Drop for CopyTest {
    fn drop(&mut self) {
        COPY_TEST.with(|c| *c.borrow_mut() = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_protect_utf8_bytes_lines_and_extra_long_single_lines() {
        let limits = Budget {
            bytes: 23,
            columns: 80,
            lines: 4,
            height: 56,
        };
        let p = preview(&"界🧪".repeat(9000), limits);
        assert!(p.truncated && !p.escaped);
        assert!(p.text.len() <= limits.bytes);
        assert_eq!(p.text, "界🧪界🧪界🧪");
        let limit = Budget {
            bytes: 200,
            columns: 6,
            lines: 2,
            height: 56,
        };
        assert_eq!(preview(&"x".repeat(10000), limit).text, "xxxxxx");
        assert_eq!(preview("a\nb\nc", limit).text, "a\nb");
        let exact = preview("a\nb", limit);
        assert!(!exact.truncated);
    }
    #[test]
    fn plain_text_and_visible_controls_are_separate_from_the_snapshot() {
        let raw = "  <b>literal</b>\r\n\u{001b}[0m\0x\u{202e}\t tail  ";
        let p = preview(raw, ToolSurface::Chat.budget());
        assert_eq!(
            p.text,
            "  <b>literal</b>\n\\u{001B}[0m\\u{0000}x\\u{202E}\t tail  "
        );
        assert!(!p.truncated && p.escaped);
        assert!(raw.contains('\0'));
        assert_eq!(header_name("first\nsecond", ResolvedLang::En), "first…");
        assert!(ToolSurface::Spotlight.budget().height < ToolSurface::Chat.budget().height);
    }
}
