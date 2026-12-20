//! Collapsible checklist strip above the composer displaying the active
//! session's live `todo_list` state. All item text is rendered as plain text.
use super::*;
use crate::i18n::ResolvedLang;
use crate::todos::{progress_counts, todo_tree, TodoItem, TodoStatus};

pub(super) struct TodoPanel {
    pub root: gtk4::Box,
    title_lbl: gtk4::Label,
    count_lbl: gtk4::Label,
    active_lbl: gtk4::Label,
    progress: gtk4::ProgressBar,
    list: gtk4::Box,
    last_sig: RefCell<String>,
}

impl TodoPanel {
    pub fn new(lang: ResolvedLang) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .css_classes(["todo-panel"])
            .build();

        let header = gtk4::Button::builder()
            .css_classes(["flat", "todo-panel-header"])
            .build();
        let hrow = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        let chevron = gtk4::Image::builder()
            .icon_name("pan-end-symbolic")
            .css_classes(["tool-chevron"])
            .build();
        let title_lbl = gtk4::Label::builder()
            .label(title(lang))
            .xalign(0.0)
            .css_classes(["heading", "caption"])
            .build();
        let count_lbl = gtk4::Label::builder()
            .label("0/0")
            .css_classes(["caption", "dim-label"])
            .build();
        let active_lbl = gtk4::Label::builder()
            .label("")
            .xalign(0.0)
            .hexpand(true)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .use_markup(false)
            .css_classes(["caption", "dim-label"])
            .build();
        hrow.append(&chevron);
        hrow.append(&gtk4::Image::from_icon_name("view-list-symbolic"));
        hrow.append(&title_lbl);
        hrow.append(&count_lbl);
        hrow.append(&active_lbl);
        header.set_child(Some(&hrow));
        header.update_state(&[gtk4::accessible::State::Expanded(Some(false))]);

        let progress = gtk4::ProgressBar::builder()
            .css_classes(["todo-progress"])
            .build();

        let list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .margin_top(2)
            .margin_bottom(4)
            .build();
        let revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(160)
            .reveal_child(false)
            .child(&list)
            .build();

        root.append(&header);
        root.append(&progress);
        root.append(&revealer);

        let expanded = Rc::new(Cell::new(false));
        let chev_c = chevron.clone();
        let rev_c = revealer.clone();
        header.connect_clicked(move |btn| {
            let next = !expanded.get();
            expanded.set(next);
            chev_c.set_icon_name(Some(if next {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            }));
            rev_c.set_reveal_child(next);
            btn.update_state(&[gtk4::accessible::State::Expanded(Some(next))]);
        });

        Self {
            root,
            title_lbl,
            count_lbl,
            active_lbl,
            progress,
            list,
            last_sig: RefCell::new(String::new()),
        }
    }

    pub fn update(&self, items: &[TodoItem], lang: ResolvedLang) {
        if items.is_empty() {
            if self.root.is_visible() {
                self.root.set_visible(false);
                self.last_sig.borrow_mut().clear();
            }
            return;
        }
        let sig = format!("{lang:?}:{items:?}");
        if self.last_sig.borrow().as_str() == sig && self.root.is_visible() {
            return;
        }
        self.last_sig.replace(sig);

        let (done, total) = progress_counts(items);
        self.title_lbl.set_label(title(lang));
        self.count_lbl.set_label(&format!("{done}/{total}"));
        let fraction = if total > 0 {
            (done as f64 / total as f64).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.progress.set_fraction(fraction);

        let current_text = items
            .iter()
            .find(|i| i.status == TodoStatus::InProgress)
            .map(|i| i.content.as_str())
            .unwrap_or("");
        self.active_lbl.set_label(current_text);
        self.active_lbl.set_visible(!current_text.is_empty());

        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        for (item, depth) in todo_tree(items) {
            let (icon_name, row_class) = match item.status {
                TodoStatus::Completed => ("object-select-symbolic", "todo-row-done"),
                TodoStatus::InProgress => ("media-playback-start-symbolic", "todo-row-active"),
                TodoStatus::Pending => ("radio-symbolic", "todo-row-pending"),
                TodoStatus::Cancelled => ("window-close-symbolic", "todo-row-cancelled"),
            };
            let row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .margin_start(6 + (depth.min(4) as i32) * 14)
                .margin_end(6)
                .css_classes([row_class])
                .build();
            row.append(&gtk4::Image::from_icon_name(icon_name));
            row.append(
                &gtk4::Label::builder()
                    .label(&item.content)
                    .xalign(0.0)
                    .hexpand(true)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .use_markup(false)
                    .css_classes(["caption"])
                    .build(),
            );
            self.list.append(&row);
        }
        self.root.set_visible(true);
    }
}

fn title(l: ResolvedLang) -> &'static str {
    l.t("Задачи", "Tasks", "Aufgaben")
}

impl MainWindow {
    pub(in crate::ui) fn refresh_todos(&self) {
        let (items, lang) = {
            let st = self.inner.state.borrow();
            let lang = resolve_lang(&st.config.language);
            let items = st
                .main_session_id
                .as_ref()
                .and_then(|id| st.live_sessions.get(id))
                .map(|s| s.todos.items.clone())
                .unwrap_or_default();
            (items, lang)
        };
        self.inner.todo_panel.update(&items, lang);
    }
}
