use super::*;
use crate::i18n::ResolvedLang as Lang;

/// A small, optional chat companion. It never replaces or rebuilds the composer.
pub(super) struct Inspector {
    pub root: gtk4::Box,
    stack: gtk4::Stack,
    title: gtk4::Label,
    close: gtk4::Button,
    sections: [gtk4::Label; 3],
    empty: gtk4::Label,
    model: gtk4::Label,
    cwd: gtk4::Label,
    usage: gtk4::ProgressBar,
    tools: gtk4::Label,
    files: gtk4::Button,
    changes: gtk4::Button,
    voice: gtk4::Button,
    generated: gtk4::Button,
    export: gtk4::Button,
}

fn section() -> gtk4::Label {
    gtk4::Label::builder()
        .xalign(0.)
        .margin_top(7)
        .css_classes(["heading"])
        .build()
}
fn action(icon: &str) -> gtk4::Button {
    let content = adw::ButtonContent::builder()
        .icon_name(icon)
        .halign(gtk4::Align::Start)
        .build();
    gtk4::Button::builder()
        .child(&content)
        .has_frame(false)
        .css_classes(["rail-action"])
        .build()
}
fn name_action(button: &gtk4::Button, name: &str) {
    if let Some(content) = button.child().and_downcast::<adw::ButtonContent>() {
        content.set_label(name)
    }
    button.set_tooltip_text(Some(name));
    button.update_property(&[gtk4::accessible::Property::Label(name)]);
}
impl Inspector {
    pub fn new() -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["inspector"])
            .build();
        let stack = gtk4::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .vexpand(true)
            .build();
        root.append(&stack);
        let overview = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        stack.add_named(&overview, Some("overview"));
        let head = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(8)
            .build();
        let title = gtk4::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .css_classes(["heading"])
            .build();
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat"])
            .build();
        head.append(&title);
        head.append(&close);
        overview.append(&head);
        overview.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .margin_top(12)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(12)
            .build();
        let field = || {
            gtk4::Label::builder()
                .wrap(true)
                .xalign(0.)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .selectable(true)
                .build()
        };
        let model = field();
        let cwd = field();
        cwd.add_css_class("caption");
        cwd.add_css_class("dim-label");
        let usage = gtk4::ProgressBar::builder().show_text(true).build();
        let tools = field();
        let sections = [section(), section(), section()];
        let empty = field();
        empty.add_css_class("caption");
        let files = action("folder-symbolic");
        let changes = action("document-properties-symbolic");
        let voice = action("audio-input-microphone-symbolic");
        let generated = action("folder-documents-symbolic");
        let export = action("document-save-symbolic");
        body.append(&sections[0]);
        body.append(&model);
        body.append(&usage);
        body.append(&tools);
        body.append(&sections[1]);
        body.append(&cwd);
        body.append(&empty);
        body.append(&files);
        body.append(&changes);
        body.append(&sections[2]);
        body.append(&generated);
        body.append(&export);
        body.append(&voice);
        overview.append(
            &gtk4::ScrolledWindow::builder()
                .vexpand(true)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .child(&body)
                .build(),
        );
        Self {
            root,
            stack,
            title,
            close,
            sections,
            empty,
            model,
            cwd,
            usage,
            tools,
            files,
            changes,
            voice,
            generated,
            export,
        }
    }

    pub fn show_pane(&self, widget: &impl IsA<gtk4::Widget>) {
        self.show_overview();
        self.stack.add_named(widget, Some("workspace-detail"));
        self.stack.set_visible_child(widget);
    }

    pub fn focus_workspace_return(&self, from: desktop::Route) {
        let target = match from {
            desktop::Route::Workspace => Some(&self.files),
            desktop::Route::Git => Some(&self.changes),
            _ => None,
        };
        let focus = |button: &gtk4::Button| {
            button.is_mapped() && button.is_sensitive() && button.grab_focus()
        };
        if !target.is_some_and(focus) {
            focus(&self.close);
        }
    }

    pub fn is_pane(&self, widget: &impl IsA<gtk4::Widget>) -> bool {
        self.stack.child_by_name("workspace-detail").as_ref() == Some(widget.as_ref())
    }

    pub fn show_overview(&self) {
        if let Some(detail) = self.stack.child_by_name("workspace-detail") {
            self.stack.set_visible_child_name("overview");
            self.stack.remove(&detail);
        }
    }

    pub fn label(l: Lang) -> &'static str {
        l.t("Инспектор", "Inspector", "Inspektor")
    }

    pub fn bind(&self, mw: &MainWindow) {
        let inner = Rc::downgrade(&mw.inner);
        let window = mw.window.downgrade();
        self.close.connect_clicked(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                MainWindow { inner, window }.close_inspector();
            }
        });
        let page = mw.clone();
        self.files
            .connect_clicked(move |_| desktop::Route::Workspace.open(&page));
        let page = mw.clone();
        self.changes
            .connect_clicked(move |_| desktop::Route::Git.open(&page));
        let page = mw.clone();
        self.voice
            .connect_clicked(move |_| desktop::Route::Voice.open(&page));
        let page = mw.clone();
        self.generated.connect_clicked(move |_| {
            let st = page.state().borrow();
            let messages = st
                .main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .map(|chat| chat.messages.as_slice())
                .unwrap_or_default();
            crate::ui::artifacts::show_generated(
                page.window(),
                resolve_lang(&st.config.language),
                messages,
            );
        });
        let export = mw.inner.artifacts_btn.downgrade();
        self.export.connect_clicked(move |_| {
            if let Some(export) = export.upgrade() {
                export.emit_clicked();
            }
        });
    }

    pub fn update_workspace_actions(&self, scope: Option<&workspace::Scope>) {
        self.files.set_sensitive(scope.is_some());
        self.changes
            .set_sensitive(scope.is_some_and(workspace::Scope::supports_git));
    }

    pub fn update(&self, mw: &MainWindow) {
        let l = mw.lang();
        let workspace = mw.workspace();
        let st = mw.state().borrow();
        let session = st
            .main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id));
        let model = l.t("Модель", "Model", "Modell");
        self.title.set_label(Self::label(l));
        self.close
            .set_tooltip_text(Some(l.t("Закрыть", "Close", "Schließen")));
        let (_, selected) = st.chat_model();
        self.model
            .set_text(if selected.is_empty() { model } else { selected });
        let shown_cwd = crate::ui::display_path::display_path(&workspace.0, None);
        self.cwd.set_text(&shown_cwd);
        self.cwd
            .set_tooltip_text((!workspace.0.is_empty()).then_some(workspace.0.as_str()));
        self.cwd.set_visible(!workspace.0.is_empty());
        let context = session.map(|s| &s.context_usage);
        if let Some(c) = context.filter(|c| c.max_tokens > 0) {
            self.usage.set_text(Some(&format!(
                "{} / {} · {}%",
                c.used_tokens, c.max_tokens, c.percent
            )));
            self.usage
                .set_fraction(f64::from(c.percent.min(100)) / 100.);
            self.usage.set_visible(true);
        } else {
            self.usage.set_visible(false);
        }
        let tools = session
            .into_iter()
            .flat_map(|s| s.messages.iter().rev())
            .flat_map(|m| m.tools.iter().rev())
            .take(5)
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>();
        self.tools.set_visible(!tools.is_empty());
        if !tools.is_empty() {
            self.tools.set_text(&format!(
                "{}\n{}",
                l.t("Последние операции", "Recent operations", "Letzte Vorgänge"),
                tools.join("\n")
            ));
        }
        for (h, text) in self.sections.iter().zip([
            l.t("Текущий контекст", "Current context", "Aktueller Kontext"),
            l.t("Рабочая папка", "Workspace", "Arbeitsordner"),
            l.t("Действия с чатом", "Chat actions", "Chataktionen"),
        ]) {
            h.set_label(text)
        }
        let no_workspace = workspace.0.is_empty();
        self.empty.set_label(l.t(
            "У этого чата пока нет рабочей папки.",
            "This chat has no workspace yet.",
            "Dieser Chat hat noch keinen Arbeitsordner.",
        ));
        self.empty.set_visible(no_workspace);
        name_action(&self.files, desktop::Route::Workspace.label(l));
        name_action(&self.changes, desktop::Route::Git.label(l));
        name_action(&self.voice, desktop::Route::Voice.label(l));
        name_action(
            &self.generated,
            l.t("Артефакты чата", "Chat artifacts", "Chat-Artefakte"),
        );
        self.generated.set_sensitive(session.is_some_and(|s| {
            s.messages
                .iter()
                .any(|m| m.role == MessageRole::Assistant && !m.is_streaming)
        }));
        name_action(&self.export, tr(l, "export_chat"));
        self.export
            .set_sensitive(session.is_some_and(|s| !s.messages.is_empty()));
        let connected = st.desktop_api.as_ref().is_some_and(|api| api.is_active())
            && st.connection == ConnectionStatus::Connected;
        self.update_workspace_actions(mw.workspace_scope().as_ref());
        self.voice.set_sensitive(connected);
    }
}
