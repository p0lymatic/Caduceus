use super::{chat_find, quick_switch, text_scale, MainWindow};
use crate::i18n::{tr, ResolvedLang as Lang};
use gtk4::{gdk, glib, prelude::*};
use libadwaita::{self as adw, prelude::*};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

const DIALOG: &str = "keyboard-help-dialog";

pub(super) fn title(l: Lang) -> &'static str {
    l.t("Сочетания клавиш", "Keyboard shortcuts", "Tastenkürzel")
}

pub(super) fn visible(window: &adw::ApplicationWindow) -> bool {
    window
        .visible_dialog()
        .is_some_and(|d| d.has_css_class(DIALOG))
}

/// Record F1 even when it cannot open help. If a sheet or popup closes
/// under a held key, repeats must not become a fresh shortcut.
#[derive(Default)]
struct HelpKey {
    down: BTreeSet<u32>,
    armed: bool,
}

impl HelpKey {
    fn press(&mut self, code: u32, available: bool) -> glib::Propagation {
        if self.down.is_empty() {
            self.armed = available;
        }
        self.down.insert(code);
        if self.armed || available {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    fn release(&mut self, code: u32) -> bool {
        self.down.remove(&code) && self.down.is_empty() && std::mem::take(&mut self.armed)
    }
}

fn focus(window: &adw::ApplicationWindow) -> Option<gtk4::Widget> {
    gtk4::prelude::GtkWindowExt::focus(window)
}

fn selectable_label(w: &gtk4::Widget) -> bool {
    w.downcast_ref::<gtk4::Label>()
        .is_some_and(gtk4::Label::is_selectable)
}

pub(super) fn bind(mw: &MainWindow, keys: &gtk4::EventControllerKey) {
    let held = Rc::new(RefCell::new(HelpKey::default()));
    let down = held.clone();
    let inner = Rc::downgrade(&mw.inner);
    let window = mw.window.downgrade();
    keys.connect_key_pressed(move |_, key, code, mods| {
        if key != gdk::Key::F1 {
            return glib::Propagation::Proceed;
        }
        let available = !mods.intersects(gtk4::accelerator_get_default_mod_mask())
            && inner
                .upgrade()
                .zip(window.upgrade())
                .is_some_and(|(inner, window)| {
                    let mw = MainWindow { inner, window };
                    mw.window.is_active() && mw.keyboard_help_allowed()
                });
        down.borrow_mut().press(code, available)
    });
    let inner = Rc::downgrade(&mw.inner);
    let window = mw.window.downgrade();
    let up = held.clone();
    keys.connect_key_released(move |_, key, code, _| {
        let open = key == gdk::Key::F1 && up.borrow_mut().release(code);
        if open {
            if let Some((inner, window)) = inner.upgrade().zip(window.upgrade()) {
                if window.is_active() {
                    MainWindow { inner, window }.open_keyboard_help(None);
                }
            }
        }
    });
    let deactivation = held.clone();
    mw.window.connect_is_active_notify(move |window| {
        if !window.is_active() {
            deactivation.borrow_mut().disarm();
        }
    });
    mw.window.connect_visible_dialog_notify(move |window| {
        if window.visible_dialog().is_some() {
            held.borrow_mut().disarm();
        }
    });
}

struct Binding {
    keys: &'static str,
    action: &'static str,
    context: &'static str,
}

fn binding(keys: &'static str, action: &'static str) -> Binding {
    in_context(keys, action, "")
}

fn in_context(keys: &'static str, action: &'static str, context: &'static str) -> Binding {
    Binding {
        keys,
        action,
        context,
    }
}

fn group(content: &gtk4::Box, title: &str, bindings: &[Binding]) {
    let group = adw::PreferencesGroup::builder().title(title).build();
    for b in bindings {
        let keys = gtk4::Label::builder()
            .label(b.keys)
            .justify(gtk4::Justification::Right)
            .xalign(1.)
            .valign(gtk4::Align::Center)
            .css_classes(["monospace", "caption", "keyboard-help-key"])
            .build();
        let row = adw::ActionRow::builder()
            .title(b.action)
            .subtitle(b.context)
            .use_markup(false)
            .activatable(false)
            .selectable(false)
            .focusable(false)
            .build();
        row.add_suffix(&keys);
        group.add(&row);
    }
    content.append(&group);
}

fn contents(l: Lang) -> gtk4::Box {
    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(16)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(16)
        .margin_end(16)
        .build();
    let intro = gtk4::Label::builder()
        .label(l.t(
            "Главное окно: Desktop и Classic",
            "Main window: Desktop and Classic",
            "Hauptfenster: Desktop und Classic",
        ))
        .wrap(true)
        .xalign(0.)
        .css_classes(["dim-label"])
        .build();
    body.append(&intro);
    let enter = l.t("Enter", "Enter", "Eingabe");
    let shift_enter = l.t("Shift+Enter", "Shift+Enter", "Umschalt+Eingabe");
    group(
        &body,
        l.t(
            "Окно и навигация",
            "Window and navigation",
            "Fenster und Navigation",
        ),
        &[
            binding("F1", title(l)),
            binding(l.t("Ctrl+K", "Ctrl+K", "Strg+K"), tr(l, "command_palette")),
            binding(l.t("Ctrl+,", "Ctrl+,", "Strg+,"), tr(l, "settings")),
            in_context(
                l.t("Ctrl+P", "Ctrl+P", "Strg+P"),
                quick_switch::title(l),
                l.t(
                    "Среди загруженных чатов",
                    "Among loaded chats",
                    "Unter den geladenen Chats",
                ),
            ),
            binding(
                "F9",
                l.t(
                    "Показать или скрыть боковую панель",
                    "Toggle the sidebar",
                    "Seitenleiste ein- oder ausblenden",
                ),
            ),
            binding(
                l.t("Ctrl+Shift+N", "Ctrl+Shift+N", "Strg+Umschalt+N"),
                l.t("Новое окно", "New window", "Neues Fenster"),
            ),
            binding(
                l.t("Ctrl++ / Ctrl+-", "Ctrl++ / Ctrl+-", "Strg++ / Strg+-"),
                l.t("Размер текста", "Change text size", "Textgröße ändern"),
            ),
            binding(
                l.t("Ctrl+0", "Ctrl+0", "Strg+0"),
                text_scale::reset_title(l),
            ),
            in_context(
                l.t("Ctrl+Shift+C", "Ctrl+Shift+C", "Strg+Umschalt+C"),
                l.t(
                    "Скопировать последний ответ",
                    "Copy last reply",
                    "Letzte Antwort kopieren",
                ),
                l.t("В открытом чате", "In the open chat", "Im geöffneten Chat"),
            ),
            in_context(
                l.t("Shift+F10\nМеню", "Shift+F10\nMenu", "Umschalt+F10\nMenü"),
                l.t("Действия с чатом", "Chat actions", "Chat-Aktionen"),
                l.t(
                    "Когда строка чата в боковой панели в фокусе",
                    "When a chat row in the sidebar has focus",
                    "Wenn ein Chat in der Seitenleiste den Fokus hat",
                ),
            ),
        ],
    );
    group(
        &body,
        l.t(
            "Поиск по переписке",
            "Find in the conversation",
            "Im Gespräch suchen",
        ),
        &[
            in_context(
                l.t("Ctrl+F", "Ctrl+F", "Strg+F"),
                chat_find::title(l),
                l.t("В открытом чате", "In the open chat", "Im geöffneten Chat"),
            ),
            in_context(
                enter,
                l.t("Следующее совпадение", "Next match", "Nächster Treffer"),
                l.t("В поле поиска", "In the search field", "Im Suchfeld"),
            ),
            in_context(
                shift_enter,
                l.t(
                    "Предыдущее совпадение",
                    "Previous match",
                    "Vorheriger Treffer",
                ),
                l.t("В поле поиска", "In the search field", "Im Suchfeld"),
            ),
            binding(
                "Esc",
                l.t(
                    "Закрыть активный поиск",
                    "Close the focused search",
                    "Aktive Suche schließen",
                ),
            ),
        ],
    );
    group(&body, l.t("Поле сообщения", "Message editor", "Nachrichtenfeld"), &[
        in_context(enter, l.t("Отправить сообщение", "Send the message", "Nachricht senden"),
            l.t("Без подсказок команд. Во время ответа отправляет уточнение.",
                "With command suggestions closed. While a reply is running, adds guidance.",
                "Bei geschlossenen Befehlsvorschlägen. Sendet während einer Antwort eine Ergänzung.")),
        in_context(shift_enter, l.t("Новая строка", "New line", "Neue Zeile"),
            l.t("Если подсказки для команд закрыты",
                "When slash command suggestions are closed",
                "Wenn die Befehlsvorschläge geschlossen sind")),
        in_context("Esc", l.t("Остановить ответ", "Stop the reply", "Antwort stoppen"),
            l.t("Если поле пустое и нет открытых подсказок или панелей",
                "If the editor is empty and no overlay takes precedence",
                "Wenn das Textfeld leer ist und keine Einblendung Vorrang hat")),
        in_context(
            "↑ / ↓",
            l.t(
                "История отправленных сообщений",
                "Browse sent message history",
                "Gesendete Nachrichten durchblättern",
            ),
            l.t(
                "В пустом поле сообщения",
                "When the message editor is empty",
                "Wenn das Textfeld leer ist",
            ),
        ),
    ]);
    body
}

fn current_dialog(window: &adw::ApplicationWindow, dialog: &adw::Dialog) -> bool {
    window.visible_dialog().as_ref() == Some(dialog)
}

pub(super) fn guard_dialog(dialog: &adw::Dialog, window: &adw::ApplicationWindow, name: &str) {
    super::defer_dialog_release(dialog);
    let keys = gtk4::EventControllerKey::new();
    keys.set_name(Some(name));
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let held = Rc::new(RefCell::new(quick_switch::KeyHold::default()));
    let down = held.clone();
    let d = dialog.downgrade();
    keys.connect_key_pressed(move |_, key, code, mods| {
        let event = down.borrow_mut().press(key, code, mods);
        if event.is_some() {
            if let Some(d) = d.upgrade() {
                d.set_can_close(false);
            }
        }
        event.unwrap_or(glib::Propagation::Proceed)
    });
    let d = dialog.downgrade();
    let window = window.downgrade();
    let up = held.clone();
    keys.connect_key_released(move |_, key, code, _| {
        let result = up.borrow_mut().release(key, code);
        if let Some(dismiss) = result {
            if let Some((d, window)) = d.upgrade().zip(window.upgrade()) {
                if current_dialog(&window, &d) {
                    d.set_can_close(true);
                    if dismiss {
                        d.close();
                    }
                }
            }
        }
    });
    dialog.connect_close_attempt(move |_| {
        held.borrow_mut().defer_close();
    });
    dialog.add_controller(keys);
}

impl MainWindow {
    fn keyboard_help_allowed(&self) -> bool {
        self.inner.root_stack.visible_child_name().as_deref() == Some("main")
            && self.window.visible_dialog().is_none()
            // The slash popup intentionally leaves focus on the composer.
            && !self.slash_popover_visible()
            && !focus(&self.window)
                .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some())
    }

    pub(super) fn open_keyboard_help(&self, previous: Option<glib::WeakRef<gtk4::Widget>>) -> bool {
        if !self.keyboard_help_allowed() {
            return false;
        }
        let l = self.lang();
        let previous = previous.or_else(|| focus(&self.window).map(|w| w.downgrade()));
        let dialog = adw::Dialog::builder()
            .title(title(l))
            .content_width(self.window.width().saturating_sub(24).clamp(300, 490))
            .content_height(542)
            .build();
        dialog.add_css_class(DIALOG);
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr(l, "close"))
            .css_classes(["keyboard-help-close"])
            .build();
        close.update_property(&[gtk4::accessible::Property::Label(tr(l, "close"))]);
        let weak = dialog.downgrade();
        let host = self.window.downgrade();
        close.connect_clicked(move |_| {
            if let Some((d, host)) = weak.upgrade().zip(host.upgrade()) {
                if current_dialog(&host, &d) {
                    d.close();
                }
            }
        });
        header.pack_end(&close);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(
            &gtk4::ScrolledWindow::builder()
                .child(&contents(l))
                .focusable(true)
                .vexpand(true)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .css_classes(["keyboard-help-scroll"])
                .build(),
        ));
        dialog.set_child(Some(&view));
        dialog.set_focus(Some(&close));
        guard_dialog(&dialog, &self.window, "keyboard-help-capture");
        let window = self.window.downgrade();
        let inner = Rc::downgrade(&self.inner);
        let serial = self.inner.opening_serial.get();
        let page = self.inner.page_stack.visible_child_name();
        dialog.connect_closed(move |_| {
            let (previous, window, inner, page) = (
                previous.clone(),
                window.clone(),
                inner.clone(),
                page.clone(),
            );
            glib::idle_add_local_once(move || {
                let Some((window, inner)) = window.upgrade().zip(inner.upgrade()) else {
                    return;
                };
                if window.visible_dialog().is_none()
                    && inner.opening_serial.get() == serial
                    && inner.page_stack.visible_child_name() == page
                    && inner.root_stack.visible_child_name().as_deref() == Some("main")
                {
                    if let Some(prior) = previous.and_then(|w| w.upgrade()).filter(|w| {
                        w.is_mapped()
                            && w.is_sensitive()
                            && w.root()
                                .is_some_and(|r| r == *window.upcast_ref::<gtk4::Root>())
                    }) {
                        if focus(&window).as_ref() != Some(&prior) {
                            if selectable_label(&prior) {
                                // GtkWindow::set_focus calls the label's
                                // grab_focus and selects its entire text.
                                // GtkRoot sets focus without changing it.
                                gtk4::prelude::RootExt::set_focus(&window, Some(&prior));
                            } else {
                                chat_find::focus_without_selecting(prior);
                            }
                        }
                    }
                }
            });
        });
        // Adwaita's ordinary restoration can select all in Find and
        // selectable transcript labels. Clear the captured focus first,
        // then return to the exact widget without changing its selection.
        if focus(&self.window).is_some_and(|w| {
            w.is::<gtk4::Text>()
                || w.is::<gtk4::Entry>()
                || w.is::<gtk4::SearchEntry>()
                || selectable_label(&w)
        }) {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
        }
        dialog.present(Some(&self.window));
        true
    }
}

#[cfg(test)]
mod tests;
