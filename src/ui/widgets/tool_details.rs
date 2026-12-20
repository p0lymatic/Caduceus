//! Only the received, display-facing text is used here. A collapsed card
//! retains identity, not another copy of large arguments or tool output.
use super::*;
use crate::{desktop_api::enc, state::AppState};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Weak;

#[derive(Clone, Copy)]
pub(in crate::ui) enum ToolSurface {
    Chat,
    Spotlight,
}

#[derive(Clone, Hash, Eq, PartialEq)]
pub(super) struct ToolOwner {
    instance: String,
    profile: String,
    endpoint_tag: u64,
}

impl ToolOwner {
    pub fn from_state(state: &AppState) -> Self {
        let config = &state.config.hermes;
        let instance = config
            .instances
            .iter()
            .find(|i| i.id == config.active_instance_id);
        let profile = state
            .desktop_api
            .as_ref()
            .map(|api| api.profile.as_str())
            .or_else(|| instance.map(|i| i.profile.as_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("default");
        // Host identity stays internal: never include a gateway URL, query,
        // or token in the GTK name exposed to accessibility tools.
        let url = instance
            .map(|i| i.ws_url.as_str())
            .unwrap_or(&config.ws_url);
        let mut endpoint = DefaultHasher::new();
        reqwest::Url::parse(url)
            .ok()
            .map(|u| u.origin().ascii_serialization())
            .hash(&mut endpoint);
        Self {
            instance: config.active_instance_id.clone(),
            profile: profile.into(),
            endpoint_tag: endpoint.finish(),
        }
    }
}

pub(in crate::ui) struct ToolSource {
    state: Weak<RefCell<AppState>>,
    owner: ToolOwner,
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
            owner: ToolOwner::from_state(&state.borrow()),
            surface,
            session: session.into(),
            message: message.into(),
            index,
            id: id.into(),
        }
    }

    pub(super) fn key_prefix(&self) -> String {
        format!(
            "tool-{}:{}:{:016x}:{}:{}:",
            enc(&self.owner.instance),
            enc(&self.owner.profile),
            self.owner.endpoint_tag,
            enc(&self.session),
            enc(&self.message),
        )
    }

    pub(super) fn key(&self) -> String {
        format!("{}{}:{}", self.key_prefix(), self.index, enc(&self.id))
    }

    pub(super) fn at(&self, index: usize, tool: &ToolCallItem) -> Self {
        Self {
            state: self.state.clone(),
            owner: self.owner.clone(),
            surface: self.surface,
            session: self.session.clone(),
            message: self.message.clone(),
            index,
            id: tool.tool_id.clone(),
        }
    }

    pub(super) fn with_current_message<R>(
        &self,
        f: impl FnOnce(&crate::state::ChatMessage) -> R,
    ) -> Option<R> {
        let state = self.state.upgrade()?;
        let state = state.try_borrow().ok()?;
        if self.owner != ToolOwner::from_state(&state) {
            return None;
        }
        let active = match self.surface {
            ToolSurface::Chat => state.main_session_id.as_deref(),
            ToolSurface::Spotlight => state.spotlight_session_id.as_deref(),
        };
        if active != Some(self.session.as_str()) {
            return None;
        }
        let msg = state
            .live_sessions
            .get(&self.session)?
            .messages
            .iter()
            .find(|m| m.id == self.message)?;
        let tool = msg.tools.get(self.index)?;
        (tool.tool_id == self.id && msg.role == crate::state::MessageRole::Assistant)
            .then(|| f(msg))
    }

    fn with_current_tool<R>(&self, f: impl FnOnce(&ToolCallItem) -> R) -> Option<R> {
        self.with_current_message(|msg| f(&msg.tools[self.index]))
    }

    pub(super) fn raw_tool_calls(&self) -> bool {
        self.state
            .upgrade()
            .and_then(|s| {
                s.try_borrow()
                    .ok()
                    .map(|st| st.config.appearance.raw_tool_calls)
            })
            .unwrap_or(false)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Budget {
    pub(super) bytes: usize,
    pub(super) columns: usize,
    pub(super) lines: usize,
    pub(super) height: i32,
}
impl ToolSurface {
    pub(super) fn budget(self) -> Budget {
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

/// Only hash bytes which can influence the bounded preview. A duplicate
/// completion with changed display text may need to refresh an expanded
/// card even when its status and duration didn't change.
pub(super) fn fingerprint_tool(tool: &ToolCallItem, digest: &mut impl Hasher) {
    tool.tool_id.hash(digest);
    tool.run_scope.hash(digest);
    let mut prefix = |text: &str| {
        text.len().hash(digest);
        let sample = ToolSurface::Chat.budget().bytes + 32;
        text.as_bytes()[..text.len().min(sample)].hash(digest);
    };
    prefix(&tool.name);
    prefix(&tool.args_text);
    if let Some(output) = &tool.result_text {
        prefix(output);
    } else {
        0x3271u16.hash(digest);
    }
}

#[derive(Default)]
pub(super) struct Preview {
    pub(super) text: String,
    pub(super) truncated: bool,
    pub(super) escaped: bool,
}

fn invisible(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c,
        '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
        '\u{2028}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

pub(super) fn preview(raw: &str, budget: Budget) -> Preview {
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

pub(in crate::ui) fn header_name(raw: &str, lang: ResolvedLang) -> String {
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
    fn empty(self, l: ResolvedLang, status: &ToolStatus, has_receipt: bool) -> &'static str {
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
            Self::Output if has_receipt => l.t(
                "Получен пустой вывод.",
                "Received empty output.",
                "Leere Ausgabe empfangen.",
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

fn preview_scroll(child: &impl IsA<gtk4::Widget>, height: i32) -> gtk4::ScrolledWindow {
    let view = gtk4::ScrolledWindow::builder()
        .propagate_natural_height(true)
        .max_content_height(height)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .child(child)
        .build();
    view.add_css_class("tool-preview");
    view
}

fn plain_label(text: &str, classes: &[&str]) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .use_markup(false)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .selectable(true)
        .xalign(0.)
        .css_classes(classes.to_vec())
        .build()
}

fn render_fields_box(fields: &[tool_format::Field]) -> gtk4::Box {
    let container = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .css_classes(["tool-fields"])
        .build();
    for field in fields {
        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["tool-field-row"])
            .build();
        let key = gtk4::Label::builder()
            .label(format!("{}:", field.label))
            .use_markup(false)
            .xalign(0.)
            .yalign(0.)
            .valign(gtk4::Align::Start)
            .css_classes(["caption", "tool-field-key"])
            .build();
        row.append(&key);
        match &field.value {
            tool_format::FieldValue::Text(p) => {
                let val = plain_label(&p.text, &["tool-preview-text", "tool-field-val"]);
                val.set_hexpand(true);
                row.append(&val);
            }
            tool_format::FieldValue::Mono(p) => {
                let val = plain_label(
                    &p.text,
                    &["code-content", "tool-preview-text", "tool-field-val"],
                );
                val.set_hexpand(true);
                row.append(&val);
            }
            tool_format::FieldValue::Badge { text, css } => {
                let badge = gtk4::Label::builder()
                    .label(text)
                    .use_markup(false)
                    .xalign(0.)
                    .halign(gtk4::Align::Start)
                    .css_classes(["caption", "tool-field-badge", *css])
                    .build();
                row.append(&badge);
            }
        }
        container.append(&row);
    }
    container
}

pub(super) fn body(source: &Rc<ToolSource>, l: ResolvedLang, status: &ToolStatus) -> gtk4::Box {
    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .css_classes(["tool-card-body"])
        .build();
    let budget = source.surface.budget();
    let raw_mode = source.raw_tool_calls();
    for side in [Side::Input, Side::Output] {
        let section = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        section.add_css_class("tool-detail-section");
        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        let heading = caption(side.title(l), "tool-detail-title");
        heading.set_hexpand(true);
        head.append(&heading);
        section.append(&head);
        let formatted = source
            .with_current_tool(|t| match side {
                Side::Input => tool_format::format_input(t, budget, l, raw_mode),
                Side::Output => tool_format::format_output(t, budget, l, raw_mode),
            })
            .flatten();
        if let Some(formatted) = formatted {
            let mut truncated = false;
            let mut escaped = false;
            let content: gtk4::Widget = match formatted {
                tool_format::FormattedSection::Raw(data) => {
                    truncated = data.truncated;
                    escaped = data.escaped;
                    plain_label(&data.text, &["code-content", "tool-preview-text"]).upcast()
                }
                tool_format::FormattedSection::TerminalInput { command, meta } => {
                    truncated = command.truncated;
                    escaped = command.escaped;
                    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                    col.append(&plain_label(
                        &format!("$ {}", command.text),
                        &["code-content", "tool-preview-text", "tool-terminal-cmd"],
                    ));
                    if !meta.is_empty() {
                        col.append(&render_fields_box(&meta));
                    }
                    col.upcast()
                }
                tool_format::FormattedSection::TerminalOutput {
                    exit_code,
                    stdout,
                    stderr,
                    meta,
                } => {
                    if let Some(code) = exit_code {
                        let cls = if code == 0 {
                            "tool-exit-ok"
                        } else {
                            "tool-exit-err"
                        };
                        let badge = gtk4::Label::builder()
                            .label(format!("exit {code}"))
                            .use_markup(false)
                            .valign(gtk4::Align::Center)
                            .css_classes(["caption", "tool-exit-badge", cls])
                            .build();
                        head.append(&badge);
                    }
                    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                    if let Some(out) = stdout {
                        truncated |= out.truncated;
                        escaped |= out.escaped;
                        col.append(&plain_label(
                            &out.text,
                            &["code-content", "tool-preview-text"],
                        ));
                    }
                    if let Some(err) = stderr {
                        truncated |= err.truncated;
                        escaped |= err.escaped;
                        col.append(&plain_label(
                            &err.text,
                            &["code-content", "tool-preview-text", "tool-status-err"],
                        ));
                    }
                    if !meta.is_empty() {
                        col.append(&render_fields_box(&meta));
                    }
                    col.upcast()
                }
                tool_format::FormattedSection::Fields {
                    fields,
                    truncated: t,
                    escaped: e,
                } => {
                    truncated = t;
                    escaped = e;
                    render_fields_box(&fields).upcast()
                }
            };
            let copy_label = side.copy_label(l);
            let copy = gtk4::Button::builder()
                .icon_name("edit-copy-symbolic")
                .tooltip_text(copy_label)
                .css_classes(["flat", "tool-copy", side.style()])
                .build();
            copy.update_property(&[gtk4::accessible::Property::Label(copy_label)]);
            let source = source.clone();
            copy.connect_clicked(move |b| {
                if b.is_mapped() && b.is_sensitive() {
                    source.with_current_tool(|tool| {
                        if let Some(text) = side.text(tool) {
                            write_copy(b, text);
                        }
                    });
                }
            });
            head.append(&copy);
            section.append(&preview_scroll(&content, budget.height));
            if truncated {
                section.append(&caption(
                    l.t(
                        "Предпросмотр сокращён. Можно скопировать весь полученный текст.",
                        "Shortened preview. You can copy all received text.",
                        "Gekürzte Vorschau. Der gesamte empfangene Text lässt sich kopieren.",
                    ),
                    "tool-preview-note",
                ));
            }
            if escaped {
                section.append(&caption(l.t(
                    "Управляющие символы обозначены явно; при копировании сохраняется полученный текст.",
                    "Control characters are shown visibly; copying keeps the received text.",
                    "Steuerzeichen sind sichtbar dargestellt; beim Kopieren bleibt der empfangene Text erhalten.",
                ),"tool-preview-note"));
            }
        } else {
            let has_receipt = source
                .with_current_tool(|t| t.result_text.is_some())
                .unwrap_or(false);
            section.append(&caption(
                side.empty(l, status, has_receipt),
                "tool-preview-note",
            ));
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
    fn identical_tool_ids_do_not_transfer_across_profiles_or_hosts() {
        use crate::config::{Config, HermesInstance};
        use crate::state::{ChatMessage, MessageRole, SessionState};
        let state = Rc::new(RefCell::new(AppState::new(Config::default())));
        {
            let mut s = state.borrow_mut();
            s.config.hermes.active_instance_id = "fixture".into();
            s.config.hermes.instances = vec![HermesInstance {
                id: "fixture".into(),
                ws_url: "ws://127.0.0.1:1111/api/ws".into(),
                profile: "first".into(),
                ..Default::default()
            }];
            let mut msg = ChatMessage::plain("msg".into(), MessageRole::Assistant, String::new());
            msg.tools.push(ToolCallItem {
                tool_id: "call".into(),
                run_scope: crate::state::ToolRunScope::Live,
                name: "fixture tool".into(),
                args_text: "display".into(),
                result_text: None,
                duration_s: None,
                status: ToolStatus::Running,
            });
            s.main_session_id = Some("session".into());
            s.live_sessions.insert(
                "session".into(),
                SessionState {
                    messages: vec![msg],
                    ..Default::default()
                },
            );
        }
        let source = || ToolSource::new(&state, ToolSurface::Chat, "session", "msg", 0, "call");
        let first = source();
        assert_eq!(
            first.with_current_tool(|t| t.args_text.clone()).as_deref(),
            Some("display")
        );
        state.borrow_mut().config.hermes.instances[0].profile = "second".into();
        let second = source();
        assert_ne!(first.key(), second.key());
        assert!(first.with_current_tool(|_| ()).is_none());
        state.borrow_mut().config.hermes.instances[0].ws_url =
            "ws://127.0.0.1:2222/api/ws?token=fixture-only".into();
        let third = source();
        assert_ne!(second.key(), third.key());
        assert!(!third.key().contains("fixture-only"));
        assert!(second.with_current_tool(|_| ()).is_none());
    }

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
