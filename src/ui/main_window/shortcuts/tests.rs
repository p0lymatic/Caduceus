use super::*;
use crate::state::{Attachment, ChatMessage, MessageRole, SlashCommand, UiCommand};
use glib::translate::IntoGlib;
use std::cell::Cell;
use std::time::Duration;

#[test]
fn shortcut_f1_waits_for_matching_release_and_does_not_arm_from_a_modal_repeat() {
    let mut key = HelpKey::default();
    assert_eq!(key.press(67, true), glib::Propagation::Stop);
    assert_eq!(key.press(67, true), glib::Propagation::Stop);
    assert!(!key.release(68));
    assert!(key.release(67));
    assert!(!key.release(67));
    assert_eq!(key.press(67, false), glib::Propagation::Proceed);
    assert_eq!(key.press(67, true), glib::Propagation::Stop);
    assert!(!key.release(67));
    key.press(67, true);
    key.disarm();
    assert!(!key.release(67));
    key.press(67, true);
    key.press(68, true);
    assert!(!key.release(67));
    assert!(key.release(68));
}

#[test]
fn modal_f1_is_passive_and_defers_dismissal_with_other_keys_down() {
    let mut held = quick_switch::KeyHold::default();
    let mods = gdk::ModifierType::empty();
    assert_eq!(
        held.press(gdk::Key::Return, 36, mods),
        Some(glib::Propagation::Proceed)
    );
    assert_eq!(
        held.press(gdk::Key::F1, 67, mods),
        Some(glib::Propagation::Stop)
    );
    assert!(!held.consume_arm());
    assert_eq!(
        held.press(gdk::Key::Escape, 9, mods),
        Some(glib::Propagation::Stop)
    );
    assert_eq!(held.release(gdk::Key::Escape, 9), None);
    assert_eq!(held.release(gdk::Key::Return, 36), None);
    assert_eq!(held.release(gdk::Key::F1, 69), None);
    assert_eq!(held.release(gdk::Key::F1, 67), Some(true));
    assert!(!held.held());
    assert_eq!(
        held.press(gdk::Key::F1, 67, mods),
        Some(glib::Propagation::Stop)
    );
    assert_eq!(held.release(gdk::Key::F1, 67), Some(false));
}

fn key_controller(w: &impl IsA<gtk4::Widget>, name: &str) -> gtk4::EventControllerKey {
    let list = w.observe_controllers();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gtk4::EventControllerKey>())
        .find(|c| c.name().as_deref() == Some(name))
        .unwrap()
}

fn press(
    controller: &gtk4::EventControllerKey,
    key: gdk::Key,
    code: u32,
    mods: gdk::ModifierType,
) -> bool {
    controller.emit_by_name("key-pressed", &[&key.into_glib(), &code, &mods])
}

fn release(controller: &gtk4::EventControllerKey, key: gdk::Key, code: u32) {
    controller.emit_by_name::<()>(
        "key-released",
        &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
    );
}

fn find<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &gtk4::Widget,
    pred: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Some(match_) = root.downcast_ref::<T>().filter(|w| pred(w)) {
        return Some(match_.clone());
    }
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(v) = find(&w, pred) {
            return Some(v);
        }
        child = w.next_sibling();
    }
    None
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(210)).await;
}

async fn wait_for(why: &str, test: impl Fn() -> bool) {
    for _ in 0..96 {
        if test() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(test(), "{why}");
}

async fn via_palette(mw: &MainWindow) -> adw::Dialog {
    let mods = gdk::ModifierType::empty();
    mw.open_command_palette();
    settle().await;
    let palette = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| {
            w.transient_for().as_ref() == Some(mw.window.upcast_ref())
                && w.title().as_deref() == Some(tr(mw.lang(), "command_palette"))
        })
        .unwrap();
    let query = find::<gtk4::SearchEntry>(palette.upcast_ref(), &|_| true).unwrap();
    let palette_keys = key_controller(&palette, "quick-chat-palette-keys");
    query.set_text(title(mw.lang()));
    settle().await;
    assert!(!press(&palette_keys, gdk::Key::Return, 36, mods));
    query.emit_activate();
    assert!(
        palette.is_mapped() && !visible(&mw.window),
        "held Enter cannot hand off"
    );
    release(&palette_keys, gdk::Key::Return, 36);
    wait_for("the palette opens one help sheet", || {
        mw.window
            .visible_dialog()
            .is_some_and(|w| w.is_mapped() && w.has_css_class(DIALOG))
    })
    .await;
    let help = mw.window.visible_dialog().unwrap();
    assert!(!palette.is_mapped());
    assert_eq!(help.title().as_str(), title(mw.lang()));
    help
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_keyboard_help(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
    ) {
        let config = self.state().borrow().config.clone();
        let sidebar = self.inner.shell.shows_sidebar();
        let inspector = self.inner.chat_split.shows_sidebar();
        let editor = &self.inner.input_view;
        let buf = editor.buffer();
        let previous_draft = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        let previous_cursor = buf.cursor_position();
        let previous_files = self.inner.pending_attachments.borrow().clone();
        let mods = gdk::ModifierType::empty();
        let capture = self.chat_keys();
        let closed = || self.window.visible_dialog().is_none();
        let f1 = || {
            assert!(press(&capture, gdk::Key::F1, 67, mods));
            assert!(
                press(&capture, gdk::Key::F1, 67, mods),
                "F1 repeat stays consumed"
            );
            assert!(closed(), "main help waits for the physical release");
            release(&capture, gdk::Key::F1, 68);
            assert!(closed(), "a foreign key code cannot open help");
            release(&capture, gdk::Key::F1, 67);
        };
        let open = || {
            self.window
                .visible_dialog()
                .filter(|w| w.has_css_class(DIALOG))
        };
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        buf.set_text("Draft: не отправлять 123");
        self.inner.pending_attachments.replace(vec![Attachment {
            id: "keyboard-help-file".into(),
            name: "Synthetic attachment".into(),
            is_image: false,
            mime: "text/plain".into(),
            base64_data: String::new(),
            raw_bytes: Vec::new(),
        }]);
        self.refresh_attachments_strip();
        settle().await;

        let primary = Rc::new(Cell::new(0));
        let clipboard = Rc::new(Cell::new(0));
        let display = gtk4::prelude::WidgetExt::display(&self.window);
        let primary_clip = display.primary_clipboard();
        let regular_clip = display.clipboard();
        // Only observe changed signals on this private Wayland display.
        let primary_signal = primary_clip.connect_changed({
            let primary = primary.clone();
            move |_| primary.set(primary.get() + 1)
        });
        let clip_signal = regular_clip.connect_changed({
            let clipboard = clipboard.clone();
            move |_| clipboard.set(clipboard.get() + 1)
        });
        let editor_state = || {
            (
                buf.text(&buf.start_iter(), &buf.end_iter(), false),
                buf.cursor_position(),
                buf.selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
                self.inner
                    .pending_attachments
                    .borrow()
                    .iter()
                    .map(|f| f.id.clone())
                    .collect::<Vec<_>>(),
                primary.get(),
                clipboard.get(),
            )
        };

        // F1 under an unrelated Adwaita dialog cannot open a nested
        // sheet, including a repeat after that other dialog is dismissed.
        assert!(!press(
            &capture,
            gdk::Key::F1,
            67,
            gdk::ModifierType::CONTROL_MASK
        ));
        release(&capture, gdk::Key::F1, 67);
        assert!(closed());
        assert!(!press(
            &capture,
            gdk::Key::slash,
            61,
            gdk::ModifierType::CONTROL_MASK
        ));
        let other = adw::Dialog::builder()
            .child(&gtk4::Button::with_label("Fixture modal"))
            .build();
        other.present(Some(&self.window));
        assert_eq!(self.window.visible_dialog(), Some(other.clone()));
        assert!(!self.open_keyboard_help(None));
        assert!(!press(&capture, gdk::Key::F1, 67, mods));
        assert!(other.close());
        wait_for("the unrelated modal closes", closed).await;
        wait_for("main window active", || self.window.is_active()).await;
        assert!(press(&capture, gdk::Key::F1, 67, mods));
        release(&capture, gdk::Key::F1, 67);
        assert!(closed());

        let original_commands = std::mem::replace(
            &mut self.state().borrow_mut().slash_commands,
            vec![SlashCommand {
                name: "help".into(),
                description: "Synthetic command, never run".into(),
                category: "Fixture".into(),
            }],
        );
        let typed = editor_state().0;
        buf.set_text("/h");
        wait_for("the native slash suggestions open", || {
            self.slash_popover_visible()
        })
        .await;
        assert_eq!(focus(&self.window).as_ref(), Some(editor.upcast_ref()));
        let before_popup = editor_state();
        assert!(!press(&capture, gdk::Key::F1, 67, mods));
        settle().await;
        assert!(closed() && self.slash_popover_visible());
        self.hide_slash_popover();
        wait_for("explicit dismissal of suggestions", || {
            !self.slash_popover_visible()
        })
        .await;
        assert!(press(&capture, gdk::Key::F1, 67, mods));
        release(&capture, gdk::Key::F1, 67);
        assert!(
            closed(),
            "a held F1 does not arm after the popup disappears"
        );
        assert_eq!(editor_state(), before_popup);
        assert!(commands.try_recv().is_err());
        buf.set_text(&typed);
        self.state().borrow_mut().slash_commands = original_commands;

        for (style, lang, width) in [
            ("desktop", "ru", 410),
            ("classic", "de", 410),
            ("desktop", "en", 1100),
            ("classic", "ru", 1100),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert!(editor.grab_focus());
            buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
            settle().await;
            let before = editor_state();
            wait_for("F1 starts from the active main window", || {
                self.window.is_active()
            })
            .await;
            f1();
            let d = open().expect("native keyboard help");
            let close =
                find::<gtk4::Button>(d.upcast_ref(), &|w| w.has_css_class("keyboard-help-close"))
                    .unwrap();
            let scroll = find::<gtk4::ScrolledWindow>(d.upcast_ref(), &|w| {
                w.has_css_class("keyboard-help-scroll")
            })
            .unwrap();
            let bounded = |w: &gtk4::Widget| {
                w.compute_bounds(&self.window).is_some_and(|r| {
                    w.is_mapped()
                        && r.width() > 0.
                        && r.height() > 0.
                        && r.x() >= 0.
                        && r.x() + r.width() <= self.window.width() as f32
                        && r.y() >= 0.
                        && r.y() + r.height() <= self.window.height() as f32
                })
            };
            wait_for(
                "allocated help and close action within the main window",
                || {
                    bounded(close.upcast_ref())
                        && bounded(scroll.upcast_ref())
                        && scroll.vadjustment().upper() > scroll.vadjustment().page_size()
                },
            )
            .await;
            assert_eq!(d.title().as_str(), title(self.lang()));
            assert!(self.window.width() <= width + 8);
            let keys = key_controller(&d, "keyboard-help-capture");
            let strg_k = self.lang().t("Ctrl+K", "Ctrl+K", "Strg+K");
            assert!(find::<gtk4::Label>(d.upcast_ref(), &|w| {
                w.has_css_class("keyboard-help-key") && w.text() == strg_k
            })
            .is_some());
            assert!(find::<gtk4::Label>(d.upcast_ref(), &|w| {
                w.text().contains("Ctrl+/")
                    || w.text().contains("Ctrl+Space")
                    || w.text().contains("Strg+?")
            })
            .is_none());
            assert!(find::<adw::ActionRow>(d.upcast_ref(), &|w| {
                w.title().as_str() == quick_switch::title(self.lang())
                    && !w.is_activatable()
                    && !w.is_selectable()
            })
            .is_some());
            assert_eq!(editor_state(), before);
            assert!(commands.try_recv().is_err());

            // Stock close (window manager/swipe), close button, Escape
            // and a second keyboard Return all wait for matching releases.
            assert!(!press(&keys, gdk::Key::Return, 36, mods));
            assert!(press(&keys, gdk::Key::Return, 36, mods));
            assert!(press(&keys, gdk::Key::KP_Enter, 104, mods));
            assert!(press(&keys, gdk::Key::F1, 67, mods));
            assert!(!d.can_close());
            assert!(!d.close());
            close.emit_clicked();
            assert!(press(&keys, gdk::Key::Escape, 9, mods));
            release(&keys, gdk::Key::Escape, 9);
            release(&keys, gdk::Key::Return, 36);
            release(&keys, gdk::Key::F1, 67);
            assert!(!closed() && !d.can_close());
            release(&keys, gdk::Key::KP_Enter, 104);
            wait_for(
                "release closes help and restores exact editor focus",
                || closed() && focus(&self.window).as_ref() == Some(editor.upcast_ref()),
            )
            .await;
            settle().await;
            assert_eq!(editor_state(), before);
        }

        // Real Command Palette search uses the localized discoverable action.
        let before = editor_state();
        let help = via_palette(self).await;
        assert!(help.close());
        wait_for("palette help restores focus", || {
            closed() && focus(&self.window).as_ref() == Some(editor.upcast_ref())
        })
        .await;
        settle().await;
        assert_eq!(editor_state(), before);
        assert!(
            commands.try_recv().is_err(),
            "keyboard help does not act on the chat"
        );

        // A separate Find field keeps its caret/selection and stays open.
        assert!(self.open_chat_find());
        let search =
            find::<gtk4::SearchEntry>(self.inner.chat_find.root.upcast_ref(), &|_| true).unwrap();
        search.set_text("fixture local search");
        let text = gtk4::prelude::EditableExt::delegate(&search)
            .and_downcast::<gtk4::Text>()
            .unwrap();
        text.select_region(3, 10);
        settle().await;
        let query_range = (
            text.position(),
            text.selection_bounds(),
            primary.get(),
            clipboard.get(),
        );
        f1();
        let dialog = open().unwrap();
        let help_keys = key_controller(&dialog, "keyboard-help-capture");
        assert!(press(&help_keys, gdk::Key::Escape, 9, mods));
        assert!(self.inner.chat_find.active() && !closed());
        release(&help_keys, gdk::Key::Escape, 9);
        wait_for("Escape closes only help, not Find", || {
            closed() && focus(&self.window).as_ref() == Some(text.upcast_ref())
        })
        .await;
        settle().await;
        assert!(self.inner.chat_find.active());
        assert_eq!(search.text(), "fixture local search");
        assert_eq!(
            (
                text.position(),
                text.selection_bounds(),
                primary.get(),
                clipboard.get()
            ),
            query_range
        );
        let help = via_palette(self).await;
        assert!(help.close());
        wait_for("the palette handoff also restores the Find field", || {
            closed() && focus(&self.window).as_ref() == Some(text.upcast_ref())
        })
        .await;
        settle().await;
        assert_eq!(
            (
                text.position(),
                text.selection_bounds(),
                primary.get(),
                clipboard.get()
            ),
            query_range
        );
        assert!(self.close_focused_chat_find());

        // The transcript is selectable too. Using normal GtkLabel grab_focus
        // would select the whole reply and publish a new GTK PRIMARY selection.
        const REPLY_ID: &str = "keyboard-help-reply";
        const REPLY: &str = "A selectable assistant reply for the private keyboard help fixture.";
        let live_id = self.active_id().unwrap();
        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(&live_id)
            .unwrap()
            .messages
            .push(ChatMessage {
                id: REPLY_ID.into(),
                role: MessageRole::Assistant,
                text: REPLY.into(),
                thinking: String::new(),
                thinking_duration_s: None,
                tools: Vec::new(),
                attachments: Vec::new(),
                is_streaming: false,
                timestamp: None,
            });
        self.refresh_chat();
        settle().await;
        let label = find::<gtk4::Label>(self.inner.messages_box.upcast_ref(), &|w| {
            w.is_selectable() && w.text() == REPLY
        })
        .expect("actual displayed assistant label");
        assert!(label.grab_focus());
        label.select_region(3, 10);
        settle().await;
        let selected = || (label.selection_bounds(), primary.get(), clipboard.get());
        let mark = selected();
        assert_eq!(mark.0, Some((3, 10)));
        f1();
        let dialog = open().unwrap();
        let help_keys = key_controller(&dialog, "keyboard-help-capture");
        assert!(press(&help_keys, gdk::Key::Escape, 9, mods));
        release(&help_keys, gdk::Key::Escape, 9);
        let same_label = || closed() && focus(&self.window).as_ref() == Some(label.upcast_ref());
        wait_for("F1 restores the selected reply label", same_label).await;
        settle().await;
        assert_eq!(selected(), mark);
        let help = via_palette(self).await;
        assert!(help.close());
        wait_for("palette help restores the selected reply label", same_label).await;
        settle().await;
        assert_eq!(selected(), mark);
        assert!(editor.grab_focus());
        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(&live_id)
            .unwrap()
            .messages
            .retain(|m| m.id != REPLY_ID);
        self.refresh_chat();
        assert!(commands.try_recv().is_err());

        primary_clip.disconnect(primary_signal);
        regular_clip.disconnect(clip_signal);
        self.state().borrow_mut().config = config;
        self.inner.pending_attachments.replace(previous_files);
        buf.set_text(&previous_draft);
        buf.place_cursor(&buf.iter_at_offset(previous_cursor));
        self.inner.shell.set_show_sidebar(sidebar);
        self.inner.chat_split.set_show_sidebar(inspector);
        self.window.set_default_size(1100, 740);
        self.retranslate();
    }
}
