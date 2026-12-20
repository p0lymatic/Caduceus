use crate::{
    i18n::{tr, ResolvedLang as Lang},
    prompts::{Key, Kind, Prompt, Question},
    state::{AppState, ConnectionStatus, UiCommand},
};
use gtk4::prelude::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct Cards(RefCell<Vec<Card>>);
type Submit = Rc<dyn Fn(Vec<String>)>;
struct Card {
    root: gtk4::Box,
    error: gtk4::Label,
    key: Key,
    kind: Kind,
    lang: Lang,
}

fn offline_notice(l: Lang) -> &'static str {
    l.t(
        "Нет подключения к шлюзу — ответ не отправлен",
        "Offline — answer was not sent",
        "Offline — Antwort wurde nicht gesendet",
    )
}

fn expired_notice(l: Lang) -> &'static str {
    l.t(
        "Этот запрос больше не активен",
        "This request is no longer active",
        "Diese Anfrage ist nicht mehr aktiv",
    )
}

fn label(s: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(s)
        .xalign(0.)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .selectable(true)
        .build()
}

impl Cards {
    // Reuse inputs while a tool runs or a failed answer is being retried.
    pub fn append(
        &self,
        parent: &gtk4::Box,
        prompts: &[Prompt],
        l: Lang,
        state: &Rc<RefCell<AppState>>,
        tx: &async_channel::Sender<UiCommand>,
    ) {
        let mut old = self.0.take();
        let mut cards = Vec::new();
        for p in prompts {
            let item = if let Some(i) = old
                .iter()
                .position(|c| c.key == p.key && c.kind == p.kind && c.lang == l)
            {
                old.swap_remove(i)
            } else {
                Card::build(p, l, state, tx)
            };
            item.error.set_label(p.error.as_deref().unwrap_or_default());
            item.error.set_visible(p.error.is_some());
            item.root.set_sensitive(!p.busy);
            parent.append(&item.root);
            cards.push(item);
        }
        self.0.replace(cards);
    }
}
impl Card {
    fn build(
        p: &Prompt,
        l: Lang,
        state: &Rc<RefCell<AppState>>,
        tx: &async_channel::Sender<UiCommand>,
    ) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.add_css_class("approval-card");
        let error = label("");
        error.add_css_class("error");
        let submit: Submit = {
            let state = Rc::downgrade(state);
            let root = root.downgrade();
            let error = error.downgrade();
            let tx = tx.clone();
            let key = p.key.clone();
            let kind = p.kind.clone();
            Rc::new(move |answers| {
                let (Some(st), Some(card), Some(error)) =
                    (state.upgrade(), root.upgrade(), error.upgrade())
                else {
                    return;
                };
                let mut st = st.borrow_mut();
                if !card.is_mapped() {
                    return;
                }
                if st.connection != ConnectionStatus::Connected {
                    error.set_label(offline_notice(l));
                    error.set_visible(true);
                    return;
                }
                let Some(session) = st.live_sessions.get_mut(&key.session) else {
                    error.set_label(expired_notice(l));
                    error.set_visible(true);
                    return;
                };
                if key
                    .generation
                    .is_some_and(|g| session.execution_generation != g)
                {
                    error.set_label(expired_notice(l));
                    error.set_visible(true);
                    return;
                }
                let Some(request) = session
                    .prompts
                    .iter_mut()
                    .find(|r| r.key == key && r.kind == kind && !r.busy)
                else {
                    error.set_label(expired_notice(l));
                    error.set_visible(true);
                    return;
                };
                let Some(reply) = request.reply(&answers) else {
                    error.set_label(l.t(
                        "Проверьте длину ответа",
                        "Check the answer length",
                        "Länge der Antwort prüfen",
                    ));
                    error.set_visible(true);
                    return;
                };
                if tx.try_send(UiCommand::Respond(Box::new(reply))).is_ok() {
                    request.busy = true;
                    request.error = None;
                    drop(st);
                    card.set_sensitive(false);
                } else {
                    error.set_label(l.t(
                        "Соединение потеряно",
                        "Connection lost",
                        "Verbindung getrennt",
                    ));
                    error.set_visible(true);
                }
            })
        };
        let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        buttons.set_halign(gtk4::Align::End);
        match &p.kind {
            Kind::Approval {
                action,
                detail,
                scope,
                choices,
                edit,
            } => {
                let title = match scope.as_str() {
                    "read" => l.t(
                        "Разрешить чтение папки?",
                        "Allow reading this folder?",
                        "Lesezugriff auf Ordner zulassen?",
                    ),
                    "read_write" => l.t(
                        "Разрешить чтение и запись?",
                        "Allow reading and writing?",
                        "Lesen und Schreiben zulassen?",
                    ),
                    "network" => l.t(
                        "Разрешить доступ к сайту?",
                        "Allow access to this site?",
                        "Zugriff auf diese Website zulassen?",
                    ),
                    _ if !edit.is_empty() => l.t(
                        "Применить изменения?",
                        "Apply changes?",
                        "Änderungen übernehmen?",
                    ),
                    _ => l.t(
                        "Требуется разрешение",
                        "Permission requested",
                        "Berechtigung erforderlich",
                    ),
                };
                let heading = label(title);
                heading.add_css_class("heading");
                root.append(&heading);
                if !detail.is_empty() {
                    root.append(&label(detail))
                }
                for text in [action, edit] {
                    if text.is_empty() {
                        continue;
                    }
                    let code = label(text);
                    code.add_css_class("monospace");
                    code.add_css_class("code-content");
                    root.append(
                        &gtk4::ScrolledWindow::builder()
                            .hscrollbar_policy(gtk4::PolicyType::Never)
                            .propagate_natural_height(true)
                            .max_content_height(180)
                            .child(&code)
                            .build(),
                    );
                }
                let make = |choice: &'static str, text: &str| {
                    let b = gtk4::Button::with_label(text);
                    let send = submit.clone();
                    b.connect_clicked(move |_| send(vec![choice.to_owned()]));
                    b
                };
                let offered = |item: &str| choices.iter().any(|c| c == item);
                if offered("deny") {
                    let b = make("deny", tr(l, "deny"));
                    b.add_css_class("flat");
                    buttons.append(&b);
                }
                if offered("once") {
                    let temporary = matches!(scope.as_str(), "network" | "read" | "read_write");
                    let text = if temporary {
                        l.t("До отключения", "Until disabled", "Bis zum Abschalten")
                    } else {
                        l.t("Один раз", "Allow once", "Einmal erlauben")
                    };
                    let b = make("once", text);
                    b.add_css_class("suggested-action");
                    buttons.append(&b);
                }
                if offered("session") || offered("always") {
                    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
                    for (id, text) in [
                        (
                            "session",
                            l.t(
                                "Разрешить для этого чата",
                                "Allow for this session",
                                "Für diese Sitzung erlauben",
                            ),
                        ),
                        (
                            "always",
                            l.t("Разрешать всегда", "Always allow", "Immer erlauben"),
                        ),
                    ] {
                        if offered(id) {
                            let b = make(id, text);
                            b.add_css_class("flat");
                            list.append(&b);
                        }
                    }
                    let pop = gtk4::Popover::new();
                    pop.set_child(Some(&list));
                    buttons.append(
                        &gtk4::MenuButton::builder()
                            .icon_name("view-more-symbolic")
                            .tooltip_text(l.t(
                                "Срок разрешения",
                                "Permission duration",
                                "Gültigkeitsdauer",
                            ))
                            .popover(&pop)
                            .build(),
                    );
                }
            }
            Kind::Clarify { questions, .. } => {
                root.add_css_class("clarification");
                let fields: Vec<_> = questions.iter().map(|q| Answer::new(&root, q, l)).collect();
                let skip = gtk4::Button::with_label(l.t("Пропустить", "Skip", "Überspringen"));
                skip.add_css_class("flat");
                let send = submit.clone();
                let count = fields.len();
                skip.connect_clicked(move |_| send(vec![String::new(); count]));
                buttons.append(&skip);
                let confirm = gtk4::Button::with_label(l.t("Ответить", "Answer", "Antworten"));
                confirm.add_css_class("suggested-action");
                let last = fields.last().unwrap().other.clone();
                let weak = confirm.downgrade();
                last.connect_activate(move |_| {
                    if let Some(b) = weak.upgrade() {
                        b.emit_clicked()
                    }
                });
                confirm.connect_clicked(move |_| {
                    let values: Vec<_> = fields.iter().map(Answer::value).collect();
                    if values.iter().all(String::is_empty) {
                        fields[0].other.grab_focus();
                    } else {
                        submit(values)
                    }
                });
                buttons.append(&confirm);
            }
        }
        root.append(&error);
        root.append(&buttons);
        Self {
            root,
            error,
            key: p.key.clone(),
            kind: p.kind.clone(),
            lang: l,
        }
    }
}
struct Answer {
    other: gtk4::Entry,
    options: Vec<(String, gtk4::CheckButton)>,
    multiple: bool,
}
impl Answer {
    fn new(root: &gtk4::Box, question: &Question, l: Lang) -> Self {
        let text = label(&question.text);
        text.add_css_class("heading");
        root.append(&text);
        let other = gtk4::Entry::builder()
            .max_length(16384)
            .placeholder_text(l.t("Свой ответ…", "Your answer…", "Eigene Antwort…"))
            .build();
        let mut options: Vec<(String, gtk4::CheckButton)> = Vec::new();
        for c in &question.choices {
            let check = gtk4::CheckButton::new();
            let text = label(c);
            text.set_selectable(false);
            check.set_child(Some(&text));
            if !question.multiple {
                if let Some((_, first)) = options.first() {
                    check.set_group(Some(first))
                }
                let input = other.downgrade();
                check.connect_toggled(move |b| {
                    if b.is_active() {
                        if let Some(entry) = input.upgrade() {
                            entry.set_text("")
                        }
                    }
                });
                let opt = check.downgrade();
                other.connect_changed(move |entry| {
                    if !entry.text().is_empty() {
                        if let Some(c) = opt.upgrade() {
                            c.set_active(false)
                        }
                    }
                });
            }
            root.append(&check);
            options.push((c.clone(), check));
        }
        root.append(&other);
        Self {
            other,
            options,
            multiple: question.multiple,
        }
    }
    fn value(&self) -> String {
        let text = self.other.text();
        let mut values: Vec<_> = self
            .options
            .iter()
            .filter(|(_, b)| b.is_active())
            .map(|(s, _)| s.as_str())
            .collect();
        if !text.trim().is_empty() {
            values.push(text.trim())
        }
        if self.multiple && !values.is_empty() {
            serde_json::json!(values).to_string()
        } else {
            values.first().copied().unwrap_or_default().into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_notices_are_localized_and_non_empty() {
        for lang in [Lang::Ru, Lang::En, Lang::De] {
            assert!(!offline_notice(lang).is_empty());
            assert!(!expired_notice(lang).is_empty());
        }
    }
}
