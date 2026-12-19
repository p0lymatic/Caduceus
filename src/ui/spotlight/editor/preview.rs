//! Local-only preview. Even the camera button just changes the example.
use super::*;
pub(super) struct Preview {
    pub stage: gtk4::Box,
    clamp: adw::Clamp,
    card: gtk4::Box,
    skin: design::Skin,
    strip: design::Strip,
    question: gtk4::Label,
    response: gtk4::Box,
    answer: gtk4::Label,
    footer: gtk4::Box,
    status: gtk4::Label,
    timer: gtk4::Label,
    spinner: gtk4::Spinner,
    copy: gtk4::Button,
    open: gtk4::Button,
    new: gtk4::Button,
    mode: Cell<u32>,
    lang: Lang,
}

impl Preview {
    pub fn new(l: Lang) -> Self {
        let stage = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        stage.add_css_class("spotlight-preview-stage");
        stage.set_widget_name("spotlight-editor-preview");
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .overflow(gtk4::Overflow::Hidden)
            .css_classes(["spotlight-card"])
            .build();
        let clamp = adw::Clamp::builder()
            .child(&card)
            .tightening_threshold(380)
            .build();
        stage.append(&clamp);
        let skin = design::Skin::new(&card);
        let strip = design::Strip::new(l);
        strip.screen_reveal.set_transition_duration(0);
        strip.status_dot.set_can_target(false);
        strip.status_dot.set_focusable(false);
        strip.screenshot_toggle.set_tooltip_text(Some(l.t(
            "Показать кнопку в активном состоянии",
            "Preview the active button",
            "Aktive Schaltfläche anzeigen",
        )));
        strip.send_btn.set_tooltip_text(Some(l.t(
            "Показать ответ",
            "Show reply",
            "Antwort zeigen",
        )));
        card.append(&strip.motion.root);
        let response = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        response.add_css_class("spotlight-response-area");
        let question = gtk4::Label::builder()
            .label(l.t(
                "Где сохранить файл?",
                "Where should I save the file?",
                "Wo soll ich die Datei speichern?",
            ))
            .xalign(0.)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["spotlight-user-bubble"])
            .build();
        let answer = gtk4::Label::builder()
            .label(l.t(
                "В папке проекта рядом с README.",
                "In the project folder, next to README.",
                "Im Projektordner neben der README.",
            ))
            .xalign(0.)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["spotlight-assistant"])
            .build();
        response.append(&question);
        response.append(&answer);
        card.append(&response);
        let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        footer.add_css_class("spotlight-status-row");
        footer.set_can_target(false);
        let spinner = gtk4::Spinner::new();
        let timer = gtk4::Label::new(Some("0:03"));
        let status = gtk4::Label::builder().hexpand(true).xalign(0.).build();
        let tool = |icon: &str| {
            gtk4::Button::builder()
                .icon_name(icon)
                .css_classes(["flat", "circular"])
                .focusable(false)
                .build()
        };
        let new = tool("document-new-symbolic");
        let copy = tool("edit-copy-symbolic");
        let open = tool("view-fullscreen-symbolic");
        footer.append(&spinner);
        footer.append(&status);
        footer.append(&timer);
        for b in [&new, &copy, &open] {
            footer.append(b)
        }
        card.append(&footer);
        Self {
            stage,
            clamp,
            card,
            skin,
            strip,
            question,
            response,
            answer,
            footer,
            status,
            timer,
            spinner,
            copy,
            open,
            new,
            mode: Cell::new(0),
            lang: l,
        }
    }

    pub fn connect(&self, editor: &Rc<Editor>, modes: &gtk4::Box) {
        let weak = Rc::downgrade(editor);
        self.strip.entry.connect_changed(move |_| {
            if let Some(ed) = weak.upgrade() {
                ed.preview()
            }
        });
        let weak = Rc::downgrade(editor);
        self.strip.screenshot_toggle.connect_toggled(move |_| {
            if let Some(ed) = weak.upgrade() {
                ed.preview()
            }
        });
        let l = self.lang;
        let mut first = None;
        for (i, title) in [
            l.t("Ввод", "Input", "Eingabe"),
            l.t("Ожидание", "Thinking", "Warten"),
            l.t("Ответ", "Reply", "Antwort"),
        ]
        .iter()
        .enumerate()
        {
            let select = gtk4::ToggleButton::with_label(title);
            if i == 0 {
                select.set_active(true);
                first = Some(select.clone())
            } else {
                select.set_group(first.as_ref())
            }
            if i == 2 {
                let b = select.downgrade();
                self.strip.send_btn.connect_clicked(move |_| {
                    if let Some(b) = b.upgrade() {
                        b.set_active(true)
                    }
                });
                let b = select.downgrade();
                self.strip.entry.connect_activate(move |_| {
                    if let Some(b) = b.upgrade() {
                        b.set_active(true)
                    }
                });
            }
            let weak = Rc::downgrade(editor);
            select.connect_toggled(move |b| {
                if b.is_active() {
                    if let Some(e) = weak.upgrade() {
                        e.preview.mode.set(i as u32);
                        e.preview()
                    }
                }
            });
            modes.append(&select);
        }
    }

    pub fn update(&self, cfg: &SpotlightConfig, animations: bool) {
        let v = cfg.look();
        let active = self.mode.get() != 0;
        let busy = self.mode.get() == 1;
        let show_answer = self.mode.get() == 2;
        let enabled = animations && v.animation != "none";
        let palette = self.skin.apply(&v, enabled);
        let strip = &self.strip;
        let screen = strip.screenshot_toggle.is_active();
        let typed = !strip.entry.text().trim().is_empty();
        self.clamp.set_maximum_size(cfg.width);
        if v.placement == "bottom" {
            self.card
                .reorder_child_after(&strip.motion.root, Some(&self.footer));
        } else {
            self.card
                .reorder_child_after(&strip.motion.root, gtk4::Widget::NONE);
        }
        strip.input_row.set_spacing(v.gap);
        strip.motion.configure(&v, &palette);
        strip
            .motion
            .update(&ConnectionStatus::Connected, busy, screen, enabled);
        strip.status_dot.set_visible(v.mark != "none");
        strip
            .entry
            .set_placeholder_text(Some(design::placeholder(&v, self.lang)));
        strip
            .screenshot_toggle
            .set_visible(v.camera != "hidden" || screen);
        strip.screen_reveal.set_reveal_child(
            cfg.width >= 520 && (v.camera == "label" || (screen && v.camera == "auto")),
        );
        strip
            .send_btn
            .set_visible(busy || v.send == "show" || (v.send == "auto" && typed));
        strip.send_btn.set_sensitive(busy || typed);
        strip.send_btn.set_icon_name(if busy {
            "media-playback-stop-symbolic"
        } else {
            "go-up-symbolic"
        });
        for (class, show) in [
            ("suggested-action", typed && !busy),
            ("destructive-action", busy),
        ] {
            if show {
                strip.send_btn.add_css_class(class)
            } else {
                strip.send_btn.remove_css_class(class)
            }
        }
        if enabled {
            self.card.remove_css_class("no-motion")
        } else {
            self.card.add_css_class("no-motion")
        }
        if busy {
            self.card.add_css_class("spotlight-generating")
        } else {
            self.card.remove_css_class("spotlight-generating")
        }
        self.question.set_visible(v.question != "hidden");
        self.answer.set_visible(show_answer);
        self.response
            .set_visible(show_answer || (busy && v.question != "hidden"));
        self.spinner.set_visible(enabled && v.show_spinner && busy);
        self.spinner.set_spinning(enabled && v.show_spinner && busy);
        self.timer.set_visible(busy && v.show_timer);
        self.status.set_label(if busy {
            tr(self.lang, "thinking_status")
        } else if v.show_model {
            "Hermes"
        } else {
            ""
        });
        self.new.set_visible(!busy && v.show_reset);
        self.copy.set_visible(!busy && v.show_copy);
        self.open.set_visible(v.show_open);
        self.footer.set_visible(
            active && (busy || v.show_model || v.show_copy || v.show_open || v.show_reset),
        );
    }
    pub fn replay(&self) {
        self.card.remove_css_class("spotlight-open");
        self.strip.motion.pulse();
        let weak = self.card.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(32), move || {
            if let Some(card) = weak.upgrade() {
                card.add_css_class("spotlight-open")
            }
        });
    }
}
