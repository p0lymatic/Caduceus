use super::*;
use crate::state::{Attachment, BackendEvent};
use serde_json::json;
use std::time::Duration;

#[test]
fn reuse_bounds_and_command_like_sources() {
    let source = |text: &str| ChatMessage::plain("source".into(), MessageRole::User, text.into());
    assert!(reusable(&source(
        "  Übung в чате\n/this is a line of ordinary text"
    )));
    for ignored in [
        "",
        " \n\t ",
        "/example",
        "\u{2003}\n/example",
        "zero\0byte",
        "ctrl\u{001b}",
    ] {
        assert!(!reusable(&source(ignored)));
    }
    assert!(reusable(&source(&"é".repeat(REUSE_BYTES / 2))));
    assert!(!reusable(&source(&"é".repeat(REUSE_BYTES / 2 + 1))));
    let mut streaming = source("partial");
    streaming.is_streaming = true;
    assert!(!reusable(&streaming));
    assert!(!reusable(&ChatMessage::plain(
        "answer".into(),
        MessageRole::Assistant,
        "an assistant is not user input".into()
    )));

    assert_eq!(separator(None, "next"), "");
    assert_eq!(separator(Some('x'), "next"), "\n");
    assert_eq!(separator(Some('\n'), "next"), "");
    assert_eq!(separator(Some('\r'), "next"), "");
    assert_eq!(separator(Some('x'), "\r\nnext"), "");
}

fn file(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        name: format!("{id}.txt"),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(250)).await;
}

impl MainWindow {
    pub(in crate::ui) fn message_to_draft_buttons(&self) -> Vec<gtk4::Button> {
        fn walk(w: &gtk4::Widget, found: &mut Vec<gtk4::Button>) {
            if w.has_css_class("message-to-draft") {
                if let Some(b) = w.downcast_ref::<gtk4::Button>() {
                    found.push(b.clone());
                }
            }
            let mut child = w.first_child();
            while let Some(w) = child {
                walk(&w, found);
                child = w.next_sibling();
            }
        }
        let mut found = Vec::new();
        walk(self.inner.messages_box.upcast_ref(), &mut found);
        found
    }

    pub(in crate::ui) async fn exercise_reuse_draft(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
    ) {
        const A: &str = "reuse-fixture-a";
        const B: &str = "reuse-fixture-b";
        const DISPLAY: &str = "редактируемый текст – Küste\n/example is a quoted second line";
        const TAIL: &str = "\nДополнительный текст";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let (rpc, mut no_calls) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let fixture_api = |cfg: &crate::config::Config| {
            let _context = runtime.enter();
            Api::new(
                &url,
                false,
                Some("private-reuse".into()),
                "default",
                rpc.clone(),
            )
            .unwrap()
            .pin_first_route(cfg)
        };
        let backup = {
            let mut s = self.state().borrow_mut();
            let mut mock = AppState::new(s.config.clone());
            mock.config.appearance.ui_style = "desktop".into();
            mock.config.language = "ru".into();
            let api = fixture_api(&mock.config);
            mock.desktop_api = Some(api.clone());
            mock.connection = ConnectionStatus::Connected;
            mock.main_session_id = Some(A.into());
            let mut messages = crate::protocol::parse_transcript_messages(&json!({"messages":[
                {"row_id":93,"role":"user","content":"RAW NEVER APPENDED","display_content":DISPLAY},
                {"row_id":94,"role":"user","content":"  /catalog-fixture"},
                {"row_id":95,"role":"assistant","content":"assistant only"},
                {"row_id":96,"role":"user","display_kind":"process_complete","content":"system only"},
                {"row_id":97,"role":"user","content":"model-only input","display_kind":"hidden"},
                {"row_id":98,"role":"user","content":TAIL}
            ]}));
            messages[0].attachments.push(file("old-source-file").into());
            let mut file_only =
                ChatMessage::plain("file-only".into(), MessageRole::User, "".into());
            file_only.attachments.push(file("only-file").into());
            messages.push(file_only);
            for (id, rows) in [
                (A, messages),
                (
                    B,
                    vec![ChatMessage::plain(
                        "b-source".into(),
                        MessageRole::User,
                        "B text".into(),
                    )],
                ),
            ] {
                mock.live_sessions.insert(
                    id.into(),
                    SessionState {
                        live_id: id.into(),
                        stored_id: id.into(),
                        title: id.into(),
                        messages: rows,
                        model_connection: Some(api.model_connection_proof()),
                        execution_generation: 7,
                        ..Default::default()
                    },
                );
            }
            std::mem::replace(&mut *s, mock)
        };
        let drawers = (
            self.inner.shell.shows_sidebar(),
            self.inner.chat_split.shows_sidebar(),
        );
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        self.window.set_default_size(410, 640);
        self.retranslate();
        settle().await;
        while commands.try_recv().is_ok() {}

        let buffer = self.inner.input_view.buffer();
        let text = || {
            buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string()
        };
        let pending = || {
            self.inner
                .pending_attachments
                .borrow()
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>()
        };
        let selection = || {
            buffer
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset()))
        };
        let no_wire = || {
            assert!(
                commands.try_recv().is_err(),
                "local actions never enqueue UI commands"
            );
            assert!(
                matches!(listener.accept(), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock)
            );
        };

        // Mouse focus stays in the already-focused composer without replacing
        // text or its selection. A held reactivation is one edit, not a send.
        let buttons = self.message_to_draft_buttons();
        assert_eq!(buttons.len(), 2, "only projected, non-command user text");
        let body = buttons[0].clone();
        assert!(body.is_mapped() && !body.gets_focus_on_click());
        buffer.set_text("мой черновик");
        assert!(self.inner.input_view.grab_focus());
        buffer.select_range(&buffer.iter_at_offset(5), &buffer.iter_at_offset(1));
        self.inner
            .pending_attachments
            .replace(vec![file("new-original-file")]);
        self.refresh_attachments_strip();
        body.emit_clicked();
        body.emit_clicked();
        assert_eq!(text(), format!("мой черновик\n{DISPLAY}"));
        assert_eq!(buffer.cursor_position(), 5);
        assert_eq!(selection(), Some((1, 5)));
        assert!(self.inner.input_view.has_focus() && !self.slash_popover_visible());
        assert_eq!(pending(), ["new-original-file"]);
        assert_eq!(
            self.state().borrow().live_sessions[A].messages[0].text,
            DISPLAY
        );
        assert_eq!(
            self.state().borrow().live_sessions[A].messages[0].attachments[0].id,
            "old-source-file"
        );
        no_wire();

        // Keyboard activation leaves focus on the row, not on Send/Stop.
        assert!(buttons[1].grab_focus());
        buttons[1].emit_clicked();
        assert!(gtk4::prelude::GtkWindowExt::focus(&self.window)
            .as_ref()
            .is_some_and(|w| w == buttons[1].upcast_ref::<gtk4::Widget>()));
        assert_eq!(text(), format!("мой черновик\n{DISPLAY}{TAIL}"));
        assert!(!self.slash_popover_visible());
        no_wire();

        // A selection ending at the insertion boundary would transiently
        // change GTK PRIMARY. Leave it and the draft alone until deselected.
        let original = text();
        buffer.select_range(&buffer.end_iter(), &buffer.iter_at_offset(3));
        let end_selection = selection();
        assert!(!body.is_sensitive());
        assert!(body.tooltip_text().unwrap().contains("Снимите выделение"));
        body.emit_clicked();
        assert_eq!(text(), original);
        assert_eq!(selection(), end_selection);
        assert_eq!(pending(), ["new-original-file"]);
        no_wire();
        buffer.place_cursor(&buffer.end_iter());
        assert!(body.is_sensitive());
        body.emit_clicked();
        assert_eq!(text(), format!("{original}\n{DISPLAY}"));
        assert!(selection().is_none());
        no_wire();

        // A past leading slash stays Copy-only. A command in the current
        // draft is not reinterpreted, consumed, or combined with another row.
        buffer.set_text("  /catalog-fixture");
        let old_cmd = text();
        no_wire();
        body.emit_clicked();
        assert_eq!(text(), old_cmd);
        assert_eq!(pending(), ["new-original-file"]);
        assert!(!self.slash_popover_visible());
        no_wire();

        // An explicitly typed "/" is the existing command flow. Its one
        // outstanding catalog request/popup are not caused or altered by Add.
        buffer.set_text("/catalog-fixture");
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::FetchCommandsCatalog)
        ));
        body.emit_clicked();
        assert_eq!(text(), "/catalog-fixture");
        assert!(!self.slash_popover_visible());
        no_wire();
        event(BackendEvent::CommandsCatalogLoaded(vec![
            crate::state::SlashCommand {
                name: "catalog-fixture".into(),
                description: "fixture".into(),
                category: "fixture".into(),
            },
        ]));
        assert!(self.slash_popover_visible());
        body.emit_clicked();
        assert_eq!(text(), "/catalog-fixture");
        assert!(self.slash_popover_visible());
        no_wire();
        buffer.set_text("draft for A");

        for (style, lang, width, title) in [
            ("desktop", "ru", 410, "Добавить текст в черновик"),
            ("classic", "en", 1100, "Add text to draft"),
            ("classic", "de", 410, "Text zum Entwurf hinzufügen"),
            ("desktop", "de", 1100, "Text zum Entwurf hinzufügen"),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            let b = &self.message_to_draft_buttons()[0];
            assert_eq!(b.tooltip_text().as_deref(), Some(title));
            assert!(b.is_mapped() && !b.gets_focus_on_click());
            let r = b.compute_bounds(&self.window).unwrap();
            assert!(r.x() >= 0. && r.x() + r.width() <= self.window.width() as f32);
        }

        // Old widgets may still receive a retained signal even after they
        // have been unparented. Neither ABA visits nor route changes revive them.
        let stale = self.message_to_draft_buttons()[0].clone();
        self.select_history(B);
        buffer.set_text("separate B");
        stale.emit_clicked();
        assert_eq!(text(), "separate B");
        self.select_history(A);
        stale.emit_clicked();
        assert_eq!(text(), "draft for A");
        assert_eq!(pending(), ["new-original-file"]);

        // A genuine idle execution fence can change with no prompts or
        // spinner to trigger the normal refresh. Current row actions remount
        // once, and old retained actions don't edit the current buffer.
        let old = self.message_to_draft_buttons()[0].clone();
        event(BackendEvent::SessionInfo {
            session_id: A.into(),
            data: json!({"title":"Renamed same chat","execution_generation":8,
                        "profile_name":"default"}),
        });
        assert!(!old.is_mapped());
        old.emit_clicked();
        assert_eq!(text(), "draft for A");
        let current = self.message_to_draft_buttons()[0].clone();
        current.emit_clicked();
        assert_eq!(text(), format!("draft for A\n{DISPLAY}"));
        buffer.set_text("draft for A");
        event(BackendEvent::SessionInfo {
            session_id: A.into(),
            data: json!({"execution_generation":8, "context_pct":33}),
        });
        assert_eq!(current, self.message_to_draft_buttons()[0]);

        event(BackendEvent::ExecutionGeneration {
            session_id: A.into(),
            generation: 9,
        });
        assert!(!current.is_mapped());
        current.emit_clicked();
        assert_eq!(text(), "draft for A");
        let current = self.message_to_draft_buttons()[0].clone();
        current.emit_clicked();
        assert_eq!(text(), format!("draft for A\n{DISPLAY}"));
        buffer.set_text("draft for A");
        let config = self.state().borrow().config.clone();
        let new_api = fixture_api(&config);
        let original = self
            .state()
            .borrow_mut()
            .desktop_api
            .replace(new_api)
            .unwrap();
        current.emit_clicked();
        assert_eq!(text(), "draft for A");
        self.refresh_chat();
        assert!(self.message_to_draft_buttons().is_empty());

        self.state().borrow_mut().desktop_api.replace(original);
        self.refresh_chat();
        let current = self.message_to_draft_buttons()[0].clone();
        {
            let mut s = self.state().borrow_mut();
            let instance = s.config.hermes.active_instance_id.clone();
            let active = s
                .config
                .hermes
                .instances
                .iter_mut()
                .find(|i| i.id == instance)
                .unwrap();
            active.profile = "foreign".into();
        }
        current.emit_clicked();
        assert_eq!(text(), "draft for A");
        self.refresh_chat();
        assert!(self.message_to_draft_buttons().is_empty());
        assert!(text().is_empty() && pending().is_empty());
        self.state().borrow_mut().config = config;
        self.refresh_chat();
        assert_eq!(text(), "draft for A");
        assert_eq!(pending(), ["new-original-file"]);

        let retained = self.message_to_draft_buttons()[0].clone();
        assert!(self.request_history("unopened-fixture"));
        assert!(matches!(
            commands.try_recv(),
            Ok(UiCommand::ResumeSession { .. })
        ));
        retained.emit_clicked();
        assert_eq!(text(), "draft for A");
        self.cancel_opening();
        no_wire();

        // Appending never hands the provisional editor to a new session.
        self.start_local_new_chat();
        buffer.set_text("separate first draft");
        retained.emit_clicked();
        assert_eq!(text(), "separate first draft");
        assert!(!self.first_submit_pending());
        assert!(self.active_id().is_none());
        assert!(no_calls.try_recv().is_err());
        no_wire();

        *self.state().borrow_mut() = backup;
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.window.set_default_size(1100, 740);
        self.retranslate();
    }
}
