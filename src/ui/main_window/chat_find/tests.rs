use super::*;
use crate::{
    protocol,
    state::{SessionState, ToolCallItem, ToolRunScope, ToolStatus},
};
use glib::translate::IntoGlib;
use serde_json::json;

#[test]
fn literal_unicode_uses_casefold_and_canonical_equivalence_without_source_offsets() {
    assert_eq!(fold("Straße Σίσυφος"), fold("STRASSE ΣΊΣΥΦΟΣ"));
    assert_eq!(fold("КОНТРОЛЬ Ё"), fold("контроль Е\u{308}"));
    assert_eq!(fold("Café 😺"), fold("CAFE\u{301} 😺"));
    assert_eq!(utf8_prefix("а🦊вы", 5), "а");
    assert_eq!(utf8_prefix("а🦊вы", 6), "а🦊");
    assert_eq!(utf8_prefix("Café", 100), "Café");
}

#[test]
fn row_navigation_wraps_and_keeps_stable_identity_after_a_remount() {
    let a = Key {
        id: "a".into(),
        position: 0,
    };
    let b = Key {
        id: "b".into(),
        position: 1,
    };
    let c = Key {
        id: "c".into(),
        position: 2,
    };
    let moved = Key {
        id: "b".into(),
        position: 9,
    };
    assert_eq!(restored_index([&a, &c, &moved].into_iter(), Some(&b), 1), 2);
    assert_eq!(restored_index([&a, &b, &c].into_iter(), Some(&b), 0), 1);
    assert_eq!(restored_index([&a, &c].into_iter(), Some(&b), 4), 1);
    assert_eq!(restored_index([&a, &c].into_iter(), None, 4), 0);
    assert_eq!(stepped(0, 3, true), 2);
    assert_eq!(stepped(2, 3, false), 0);
    assert_eq!(stepped(0, 0, true), 0);
    assert_eq!(stepped(0, 1, false), 0);
}

fn row(id: &str, role: MessageRole, text: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role,
        text: text.into(),
        thinking: String::new(),
        thinking_duration_s: None,
        tools: Vec::new(),
        attachments: Vec::new(),
        is_streaming: false,
    }
}

fn file(name: &str) -> Attachment {
    Attachment {
        id: name.into(),
        name: name.into(),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }
}

fn child_with(root: &impl IsA<gtk4::Widget>, class: &str) -> Option<gtk4::Widget> {
    let mut child = root.first_child();
    while let Some(w) = child {
        if w.has_css_class(class) {
            return Some(w);
        }
        if let Some(found) = child_with(&w, class) {
            return Some(found);
        }
        child = w.next_sibling();
    }
    None
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(225)).await;
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_chat_find(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
    ) {
        const A: &str = "find-fixture-a";
        const B: &str = "find-fixture-b";
        let first = protocol::parse_transcript_messages(&json!({"messages":[
            {"row_id":71,"role":"user","content":"Straße STRASSE — Контроль Café"},
            {"row_id":72,"role":"assistant",
             "content":"model-only-body-needle",
             "display_content":"**STRASSE**, [КОНТРОЛЬ](https://example.invalid/href-only-needle)\n\n```code-language-needle\ncode-body-visible-needle\n```"},
            {"row_id":73,"role":"system","content":"system-only-needle"}
        ]}));
        assert_eq!(first[0].saved_row(), Some(71));
        let mut history = first;
        history[0]
            .attachments
            .push(file("sent-file-only-needle").into());
        history[1].thinking = "reasoning-only-needle".into();
        history[1].tools.push(ToolCallItem {
            tool_id: "find-tool".into(),
            run_scope: ToolRunScope::Unbound,
            name: "read".into(),
            args_text: "input-only-needle".into(),
            result_text: Some("output-only-needle".into()),
            status: ToolStatus::Done,
            duration_s: None,
        });
        for i in 0..28 {
            history.push(row(&format!("filler-{i}"), MessageRole::Assistant,
                "Filler visible paragraph for a real scroll range.\n\nA second line.\n\nA third line."));
        }
        let mut live = row(
            "streaming-find",
            MessageRole::Assistant,
            "Live text has not matched yet.",
        );
        live.is_streaming = true;
        history.push(live);
        let style = self.state().borrow().config.appearance.ui_style.clone();
        let lang = self.state().borrow().config.language.clone();
        let selection = self.active_id();
        let drawers = (
            self.inner.shell.shows_sidebar(),
            self.inner.chat_split.shows_sidebar(),
        );
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        {
            let mut s = self.state().borrow_mut();
            s.config.appearance.ui_style = "desktop".into();
            s.config.language = "ru".into();
            s.main_session_id = Some(A.into());
            s.live_sessions.insert(
                A.into(),
                SessionState {
                    live_id: A.into(),
                    stored_id: A.into(),
                    title: "Fixture A".into(),
                    messages: history,
                    is_generating: true,
                    ..Default::default()
                },
            );
            s.live_sessions.insert(
                B.into(),
                SessionState {
                    live_id: B.into(),
                    stored_id: B.into(),
                    title: "Fixture B".into(),
                    messages: vec![row(
                        "fixture-b-user",
                        MessageRole::User,
                        "other-chat-only-needle",
                    )],
                    ..Default::default()
                },
            );
        }
        self.window.set_default_size(410, 640);
        self.retranslate();
        settle().await;
        while commands.try_recv().is_ok() {}
        let f = &self.inner.chat_find;
        let mut capped = Mounted::default();
        let dummy = gtk4::Label::new(Some("isolated row budget"));
        for i in 0..=ROW_LIMIT {
            capped.user("synthetic", i, &dummy);
        }
        assert!(capped.limited && capped.rows.len() == ROW_LIMIT);
        assert_eq!(capped.rows.front().unwrap().key.position, 1);
        let buffer = self.inner.input_view.buffer();
        let original_draft = "local-draft-only-needle stays exactly";
        buffer.set_text(original_draft);
        self.inner
            .pending_attachments
            .replace(vec![file("draft-file")]);
        self.refresh_attachments_strip();
        let check_draft = || {
            assert_eq!(
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                original_draft
            );
            assert_eq!(buffer.cursor_position(), 12);
            assert_eq!(
                buffer
                    .selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
                Some((3, 12))
            );
            assert_eq!(
                self.inner.pending_attachments.borrow()[0].name,
                "draft-file"
            );
        };
        let tool = child_with(&self.inner.messages_box, "tool-disclosure")
            .unwrap()
            .downcast::<gtk4::Button>()
            .unwrap();
        tool.emit_clicked();
        settle().await;
        assert!(child_with(&self.inner.messages_box, "tool-preview-text").is_some());

        let key_command = self.window.observe_controllers();
        let key = (0..key_command.n_items())
            .find_map(|i| {
                key_command
                    .item(i)
                    .and_downcast::<gtk4::EventControllerKey>()
            })
            .unwrap();
        let escape = || {
            key.emit_by_name::<bool>(
                "key-pressed",
                &[
                    &gdk::Key::Escape.into_glib(),
                    &0u32,
                    &gdk::ModifierType::empty(),
                ],
            )
        };
        let ctrl_f = (0..key_command.n_items())
            .filter_map(|i| {
                key_command
                    .item(i)
                    .and_downcast::<gtk4::ShortcutController>()
            })
            .flat_map(|c| {
                (0..c.n_items()).filter_map(move |i| c.item(i).and_downcast::<gtk4::Shortcut>())
            })
            .find(|s| {
                s.trigger()
                    .is_some_and(|t| t.to_str().eq_ignore_ascii_case("<Control>f"))
            })
            .unwrap()
            .action()
            .unwrap();
        let shortcut = || ctrl_f.activate(gtk4::ShortcutActionFlags::empty(), &self.window, None);
        let search = |q: &str| {
            f.search.set_text(q);
            f.search.emit_by_name::<()>("search-changed", &[]);
        };
        let active = || {
            f.results
                .borrow()
                .hits
                .get(f.results.borrow().at)
                .map(|h| h.key.clone())
        };
        let keys = || {
            f.results
                .borrow()
                .hits
                .iter()
                .map(|h| h.key.clone())
                .collect::<Vec<_>>()
        };
        let adjustment = self.inner.messages_scroll.vadjustment();
        assert!(self.inner.input_view.grab_focus());
        buffer.select_range(&buffer.iter_at_offset(12), &buffer.iter_at_offset(3));
        check_draft();
        self.inner.latest_scroll.follow.set(true);
        self.request_latest_motion(); // This idle must yield to the newly opened finder.
        assert!(shortcut());
        assert!(f.active() && f.search.is_mapped());
        assert!(!f.counter.is_visible());
        search("strasse");
        settle().await;
        assert_eq!(keys().len(), 2, "one hit per rendered message");
        assert_eq!(f.counter.text(), "1/2");
        assert!(
            adjustment.value() < 60.0,
            "queued end-scroll beat the first hit"
        );
        assert!(child_with(&self.inner.messages_box, MARK).is_some());
        assert!(shortcut());
        assert_eq!(f.search.text(), "strasse");
        assert!(f.search.selection_bounds().is_none());
        check_draft();
        let editor_widget = gtk4::prelude::GtkWindowExt::focus(&self.window).unwrap();
        assert!(focus_in(&editor_widget, &f.search));

        self.inner.chat_find.search.emit_activate();
        assert_eq!(f.counter.text(), "2/2");
        let later = active().unwrap();
        let search_controllers = f.search.observe_controllers();
        let shift = (0..search_controllers.n_items())
            .find_map(|i| {
                search_controllers
                    .item(i)
                    .and_downcast::<gtk4::EventControllerKey>()
                    .filter(|c| c.propagation_phase() == gtk4::PropagationPhase::Capture)
            })
            .unwrap();
        shift.emit_by_name::<bool>(
            "key-pressed",
            &[
                &gdk::Key::Return.into_glib(),
                &0u32,
                &gdk::ModifierType::SHIFT_MASK,
            ],
        );
        f.search.emit_activate();
        assert_eq!(f.counter.text(), "1/2");
        f.previous.emit_clicked();
        assert_eq!(active(), Some(later.clone()));
        settle().await;
        let before = adjustment.value();

        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(A)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .text
            .push_str(" STRASSE streamed result.");
        self.inner.stream_render_at.replace(None);
        self.update_streaming_delta();
        glib::timeout_future(Duration::from_millis(265)).await;
        assert_eq!(active(), Some(later.clone()));
        assert_eq!(f.counter.text(), "2/3");
        assert!(
            (adjustment.value() - before).abs() < 2.,
            "live update moved the reader"
        );
        f.next.emit_clicked();
        settle().await;
        assert_eq!(f.counter.text(), "3/3");
        assert!(
            adjustment.value() > before + 50.,
            "jump did not reveal the offscreen match"
        );
        f.next.emit_clicked();
        settle().await;
        assert_eq!(f.counter.text(), "1/3");

        for unseen in [
            "model-only-body-needle",
            "href-only-needle",
            "code-language-needle",
            "system-only-needle",
            "reasoning-only-needle",
            "input-only-needle",
            "output-only-needle",
            "local-draft-only-needle",
            "sent-file-only-needle",
            "other-chat-only-needle",
        ] {
            search(unseen);
            assert!(
                keys().is_empty(),
                "{unseen} is not a displayed message body"
            );
        }
        search("код");
        assert_eq!(f.counter.text(), "Нет совпадений");
        search("контроль");
        assert_eq!(keys().len(), 2);
        search("CAFE\u{301}");
        assert_eq!(keys().len(), 1);
        search("code-body-visible-needle");
        assert_eq!(keys().len(), 1);

        assert!(escape());
        assert!(!f.active() && f.search.text().is_empty());
        assert!(self.inner.input_view.has_focus());
        assert!(child_with(&self.inner.messages_box, "tool-preview-text").is_some());
        assert!(self.is_current_generating());
        check_draft();
        assert!(commands.try_recv().is_err());

        // Reopening never inherits a search from another mounted chat, even
        // if query navigation already posted an idle callback before A→B→A.
        assert!(shortcut());
        search("strasse");
        f.previous.emit_clicked();
        self.select_history(B);
        assert!(!f.active() && f.search.text().is_empty());
        assert!(self.open_chat_find());
        search("other-chat-only-needle");
        assert_eq!(keys().len(), 1);
        self.select_history(A);
        settle().await;
        assert!(!f.active() && f.results.borrow().hits.is_empty());
        assert!(child_with(&self.inner.messages_box, MARK).is_none());
        assert!(shortcut());
        search("other-chat-only-needle");
        assert!(keys().is_empty());

        for (style, lang, width, title, no) in [
            ("desktop", "ru", 410, "Найти в чате", "Нет совпадений"),
            ("classic", "en", 1100, "Find in chat", "No matches"),
            ("classic", "en", 410, "Find in chat", "No matches"),
            ("desktop", "de", 410, "Im Chat suchen", "Keine Treffer"),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert!(f.active() && f.search.is_mapped() && self.inner.send_btn.is_mapped());
            assert_eq!(f.search.placeholder_text().as_deref(), Some(title));
            assert_eq!(f.counter.text(), no);
            assert!(self.window.width() <= width + 24);
            let close = f.close.compute_bounds(&self.window).unwrap();
            assert!(close.x() + close.width() <= self.window.width() as f32);
        }

        // Budget is UTF-8 bounded, and the counter says it is incomplete.
        {
            let mut s = self.state().borrow_mut();
            s.live_sessions.get_mut(A).unwrap().messages.push(row(
                "long-find",
                MessageRole::User,
                &format!(
                    "bounded-start 😺 {} LATE-VISIBLE-STRASSE {} bounded-end",
                    "много слов ".repeat(250),
                    "ж ".repeat(ROW_BYTES / 3 + 5)
                ),
            ));
        }
        self.refresh_chat();
        search("bounded-end");
        assert!(keys().is_empty());
        assert!(f.counter.text().ends_with('+'));
        search("bounded-start");
        assert_eq!(keys().len(), 1);
        assert!(f.counter.text().ends_with('+'));
        search("late-visible-straße");
        assert_eq!(keys().len(), 1);
        let label = f.marked.borrow().as_ref().unwrap().upgrade().unwrap();
        let painted_target = || {
            let bounds = label.compute_bounds(&self.inner.messages_clamp)?;
            let layout = label.layout();
            let text = layout.text();
            let after = text.find("LATE-VISIBLE-STRASSE")? + "LATE-VISIBLE-STRASSE".len() - 1;
            let line = layout.index_to_pos(after as i32);
            Some(
                f64::from(bounds.y())
                    + f64::from(label.layout_offsets().1)
                    + f64::from(line.y()) / f64::from(gtk4::pango::SCALE),
            )
        };
        let within_view = |y: f64| {
            y - adjustment.value() >= -2. && y - adjustment.value() < adjustment.page_size()
        };
        // GTK may still be allocating this long label when the debounce
        // expires. Observe the actual target instead of a fixed delay.
        for _ in 0..45 {
            glib::timeout_future(Duration::from_millis(25)).await;
            if painted_target().is_some_and(|y| y > 200. && within_view(y)) {
                break;
            }
        }
        let bounds = label.compute_bounds(&self.inner.messages_clamp).unwrap();
        let target = painted_target().unwrap();
        let located = matching_line(&label, "late-visible-straße", ROW_BYTES)
            .unwrap()
            .0;
        assert!(
            (f64::from(bounds.y()) + located - target).abs() < 36.,
            "Pango locator landed on another line: located={located} target={target}"
        );
        assert!(
            target - adjustment.value() >= -2.
                && target - adjustment.value() < adjustment.page_size(),
            "found line is outside the viewport: y={target} scroll={} page={} upper={}",
            adjustment.value(),
            adjustment.page_size(),
            adjustment.upper(),
        );
        assert!(escape());
        assert!(
            commands.try_recv().is_err(),
            "finding never issues a gateway command"
        );
        assert_eq!(
            buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
            original_draft
        );
        assert_eq!(
            self.inner.pending_attachments.borrow()[0].name,
            "draft-file"
        );

        {
            let mut s = self.state().borrow_mut();
            s.config.appearance.ui_style = style;
            s.config.language = lang;
            s.main_session_id = selection;
            s.live_sessions.remove(A);
            s.live_sessions.remove(B);
        }
        self.window.set_default_size(1100, 740);
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.retranslate();
    }
}
