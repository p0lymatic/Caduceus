use super::*;
use crate::{
    protocol::{self, GatewayEvent, IncomingFrame},
    state::BackendEvent,
    ui::widgets::ToolCopyTest,
};
use glib::translate::IntoGlib;
use serde_json::{json, Value};
use std::time::Duration;

fn children<W: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<W> {
    let mut list = Vec::new();
    let mut current = root.first_child();
    while let Some(w) = current {
        if let Ok(found) = w.clone().downcast::<W>() {
            list.push(found);
        }
        list.extend(children(&w));
        current = w.next_sibling();
    }
    list
}
fn action(card: &gtk4::Box, css: &str) -> gtk4::Button {
    children::<gtk4::Button>(card)
        .into_iter()
        .find(|b| b.has_css_class(css))
        .unwrap()
}
fn label(card: &gtk4::Box, text: &str) -> bool {
    children::<gtk4::Label>(card)
        .iter()
        .any(|label| label.text() == text)
}
async fn settle() {
    glib::timeout_future(Duration::from_millis(250)).await;
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_tool_inspection(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
        shot: impl Fn(&str),
    ) {
        let session = self.active_id().unwrap();
        let original = {
            let mut s = self.state().borrow_mut();
            let session = s.live_sessions.get_mut(&session).unwrap();
            (
                std::mem::take(&mut session.messages),
                std::mem::take(&mut session.tool_turn),
                session.is_generating,
                session.turn_started_at.take(),
            )
        };
        let original_style = self.state().borrow().config.appearance.ui_style.clone();
        let original_lang = self.state().borrow().config.language.clone();
        let draft = self.inner.input_view.buffer();
        let text = || {
            draft
                .text(&draft.start_iter(), &draft.end_iter(), false)
                .to_string()
        };
        let get_card = || {
            children::<gtk4::Box>(&self.inner.messages_box)
                .into_iter()
                .find(|box_| box_.has_css_class("tool-call-card"))
                .expect("native tool card")
        };
        let preview = |card: &gtk4::Box| {
            children::<gtk4::Label>(card)
                .into_iter()
                .filter(|l| l.has_css_class("tool-preview-text"))
                .collect::<Vec<_>>()
        };
        let dispatch = |kind: &str, payload: Value| {
            let frame = protocol::parse_frame_value(
                json!({"method":"event","params":{"session_id":session,"type":kind,"payload":payload}}),
            );
            match frame {
                IncomingFrame::Event(GatewayEvent::Tool {
                    session_id,
                    turn,
                    update,
                }) => event(BackendEvent::Tool {
                    session_id,
                    turn,
                    update,
                }),
                _ => panic!("missing synthetic tool frame"),
            }
        };
        while commands.try_recv().is_ok() {}
        draft.set_text("fixture tool draft");
        let input = format!(
            "  <b>лапки</b> https://example.invalid/fixture\t\n{}\ninput-tail  ",
            "Ж✅".repeat(900)
        );
        let output = format!(
            "  literal <a>value</a>\n\u{001b}[0m \u{202e} \0 marker\n{}\noutput-tail  ",
            "ログ😀".repeat(800)
        );
        let copied = ToolCopyTest::new();
        dispatch(
            "tool.start",
            json!({"tool_id":"tool-fixture","name":"fixture read","args_text":input,"args":{"ignored":"raw input not for this card"}}),
        );
        settle().await;
        let running = get_card();
        let header = action(&running, "tool-disclosure");
        let revealer = children::<gtk4::Revealer>(&running).pop().unwrap();
        assert!(revealer.child().is_none() && preview(&running).is_empty());
        assert!(children::<gtk4::Spinner>(&running)
            .into_iter()
            .any(|s| s.is_spinning()));
        header.emit_clicked();
        settle().await;
        assert!(revealer.reveals_child() && label(&running, "Вывод ещё не получен."));
        assert!(preview(&running)[0].text().starts_with("  <b>лапки</b>"));
        assert!(children::<gtk4::Button>(&running)
            .iter()
            .all(|b| !b.has_css_class("tool-copy-output")));
        assert!(copied.take().is_empty());
        let copy_in = action(&running, "tool-copy-input");
        assert!(copy_in.grab_focus());
        dispatch(
            "tool.complete",
            json!({
                "tool_id":"tool-fixture","name":"fixture read","duration_s":1.1,
                "result_text":output,"result":{"error":"fixture, display result supplied above","ignored":"raw output not for this card"}
            }),
        );
        settle().await;
        let completed = get_card();
        assert_ne!(completed, running);
        assert!(children::<gtk4::Revealer>(&completed)[0].reveals_child());
        assert!(children::<gtk4::Image>(&completed)
            .iter()
            .any(|i| i.has_css_class("tool-status-err")));
        assert!(gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.has_css_class("tool-copy-input")));
        let previews = preview(&completed);
        assert_eq!(previews.len(), 2);
        assert!(previews
            .iter()
            .all(|l| !l.uses_markup() && l.text().len() < 2800));
        assert!(previews[1].text().contains("literal <a>value</a>"));
        assert!(
            previews[1].text().contains("\\u{001B}")
                && previews[1].text().contains("\\u{202E}")
                && previews[1].text().contains("\\u{0000}")
        );
        assert!(!previews[1].text().contains("output-tail") && !previews[1].text().contains('\0'));
        assert!(label(
            &completed,
            "Предпросмотр сокращён. Можно скопировать весь полученный текст."
        ));
        action(&completed, "tool-copy-input").emit_clicked();
        action(&completed, "tool-copy-output").emit_clicked();
        // A detached button cannot write even if its old widget is held alive.
        copy_in.emit_clicked();
        assert_eq!(copied.take(), [input.clone(), output.clone()]);
        // A replay can replace just the received text with the same status,
        // duration and length. The visible excerpt and copied text must agree.
        let revised = output.replacen("literal", "changed", 1);
        assert_eq!(output.len(), revised.len());
        dispatch(
            "tool.complete",
            json!({
                "tool_id":"tool-fixture","name":"fixture read","duration_s":1.1,
                "result_text":revised,"result":{"error":"same fixture status"}
            }),
        );
        settle().await;
        let completed = get_card();
        assert!(preview(&completed)[1]
            .text()
            .contains("changed <a>value</a>"));
        let out = action(&completed, "tool-copy-output");
        assert!(out.grab_focus());
        out.emit_clicked();
        assert_eq!(copied.take(), [revised]);
        let key = self.chat_keys();
        let escape = gdk::Key::Escape.into_glib();
        assert!(key.emit_by_name::<bool>(
            "key-pressed",
            &[&escape, &0u32, &gdk::ModifierType::empty()]
        ));
        settle().await;
        let after = get_card();
        assert_eq!(after, completed, "disclosure never rebuilds the timeline");
        assert!(preview(&after).is_empty());
        assert!(gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.has_css_class("tool-disclosure")));

        for (style, language, input_title, output_title) in [
            ("desktop", "ru", "Вход", "Вывод"),
            ("classic", "en", "Input", "Output"),
            ("desktop", "de", "Eingabe", "Ausgabe"),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = language.into();
            }
            self.retranslate();
            for width in [410, 1100] {
                self.window.set_default_size(width, 640);
                settle().await;
                self.inner.shell.set_show_sidebar(width > 600);
                self.inner.chat_split.set_show_sidebar(false);
                let before = get_card();
                action(&before, "tool-disclosure").emit_clicked();
                settle().await;
                let visible = get_card();
                assert_eq!(before, visible);
                assert!(label(&visible, input_title) && label(&visible, output_title));
                assert_eq!(text(), "fixture tool draft");
                let payloads = children::<gtk4::ScrolledWindow>(&visible);
                assert_eq!(payloads.len(), 2);
                for view in payloads {
                    let bounds = view.compute_bounds(&self.window).unwrap();
                    assert!(
                        view.is_mapped()
                            && bounds.height() <= 128.
                            && bounds.x() >= 0.0
                            && bounds.x() + bounds.width() <= self.window.width() as f32 + 1.
                    );
                }
                let copy = action(&visible, "tool-copy-output");
                assert!(copy.is_focusable() && copy.is_mapped());
                if (style, language, width) == ("desktop", "ru", 410) {
                    shot("tool-disclosure-410");
                }
                if (style, language, width) == ("classic", "en", 1100) {
                    shot("tool-disclosure-classic");
                }
                action(&visible, "tool-disclosure").emit_clicked();
                settle().await;
                assert!(preview(&visible).is_empty());
            }
        }

        assert!(copied.take().is_empty());
        assert!(commands.try_recv().is_err());

        // A direct, already-cached navigation also retires the focused
        // Copy button and must leave focus in the persistent draft control.
        self.state().borrow_mut().live_sessions.insert(
            "tool-cached-fixture".into(),
            crate::state::SessionState {
                live_id: "tool-cached-fixture".into(),
                stored_id: "tool-cached-fixture".into(),
                ..Default::default()
            },
        );
        action(&get_card(), "tool-disclosure").emit_clicked();
        settle().await;
        assert!(action(&get_card(), "tool-copy-output").grab_focus());
        self.select_history("tool-cached-fixture");
        settle().await;
        assert_eq!(self.active_id().as_deref(), Some("tool-cached-fixture"));
        assert!(self.inner.input_view.has_focus() && text().is_empty());
        self.select_history(&session);
        settle().await;
        assert_eq!(text(), "fixture tool draft");
        assert!(commands.try_recv().is_err());
        self.state()
            .borrow_mut()
            .live_sessions
            .remove("tool-cached-fixture");

        // History closes its modal immediately; the gateway is allowed to
        // reply before the close animation finishes. Reproduce the focus
        // handoff from a focused tool Copy without retaining that widget.
        assert!(action(&get_card(), "tool-copy-output").grab_focus());
        desktop::Route::History.open(self);
        settle().await;
        let history = self.window.visible_dialog().expect("native History dialog");
        let open_label = self.lang().t("Открыть чат", "Open chat", "Chat öffnen");
        let open = children::<gtk4::Button>(&history)
            .into_iter()
            .find(|b| b.tooltip_text().as_deref() == Some(open_label))
            .expect("synthetic chat history row");
        open.emit_clicked();
        let UiCommand::ResumeSession {
            selection,
            stored_id,
            for_spotlight: false,
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!("no history request");
        };
        assert_eq!(stored_id, "tool-history-fixture");
        event(BackendEvent::SessionResumed {
            selection,
            owner: self.api(),
            live_id: "tool-history-fixture".into(),
            stored_id,
            title: "Fixture next chat".into(),
            messages: vec![],
            running: false,
            for_spotlight: false,
            execution_generation: 3,
        });
        settle().await;
        assert_eq!(self.active_id().as_deref(), Some("tool-history-fixture"));
        assert!(self.window.visible_dialog().is_none() && text().is_empty());
        self.select_history(&session);
        assert_eq!(text(), "fixture tool draft");
        self.state()
            .borrow_mut()
            .live_sessions
            .remove("tool-history-fixture");
        {
            let mut s = self.state().borrow_mut();
            s.config.appearance.ui_style = original_style;
            s.config.language = original_lang;
            let sess = s.live_sessions.get_mut(&session).unwrap();
            (
                sess.messages,
                sess.tool_turn,
                sess.is_generating,
                sess.turn_started_at,
            ) = original;
            sess.agent_status = AgentStatus::Idle;
        }
        draft.set_text("");
        self.restore_wide_window().await;
    }
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_tool_status(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
        shot: impl Fn(&str),
    ) {
        let session = "native-status-fixture";
        let previous = self.active_id().unwrap();
        let (style, lang, api) = {
            let state = self.state();
            let st = state.borrow();
            (
                st.config.appearance.ui_style.clone(),
                st.config.language.clone(),
                st.desktop_api.clone(),
            )
        };
        self.state().borrow_mut().live_sessions.insert(
            session.into(),
            crate::state::SessionState {
                live_id: session.into(),
                stored_id: session.into(),
                execution_generation: 20,
                ..Default::default()
            },
        );
        self.select_history(session);
        self.window.set_default_size(410, 640);
        self.inner.shell.set_show_sidebar(false);
        self.refresh_chat();
        self.inner
            .input_view
            .buffer()
            .set_text("don't lose this draft");
        let draft = || {
            let buf = self.inner.input_view.buffer();
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };
        let buttons = |name: &str| {
            children::<gtk4::Box>(&self.inner.messages_box)
                .into_iter()
                .find(|b| {
                    b.has_css_class("tool-call-card")
                        && action(b, "tool-disclosure")
                            .tooltip_text()
                            .is_some_and(|s| s.starts_with(name))
                })
                .unwrap_or_else(|| panic!("missing visible tool {name}"))
        };
        let dispatch = |kind: &str, g: u64, aid: &str, sid: &str, body: Value| {
            let raw = json!({"method":"event","params":{"session_id":sid,"type":kind,
                "execution_generation":g,"admission_id":aid,"payload":body}});
            let ev = match protocol::parse_frame_value(raw) {
                IncomingFrame::Event(GatewayEvent::Tool {
                    session_id,
                    turn,
                    update,
                }) => BackendEvent::Tool {
                    session_id,
                    turn,
                    update,
                },
                IncomingFrame::Event(GatewayEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                }) => BackendEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                },
                IncomingFrame::Event(GatewayEvent::MessageComplete {
                    session_id,
                    turn,
                    text,
                    error,
                    error_surface,
                    ..
                }) => BackendEvent::MessageComplete {
                    session_id,
                    turn,
                    text,
                    error,
                    error_surface,
                },
                IncomingFrame::Event(GatewayEvent::Error {
                    session_id,
                    message,
                    error_surface,
                }) => BackendEvent::BackendError {
                    session_id,
                    message,
                    error_surface,
                },
                other => panic!("invalid native fixture: {other:?}"),
            };
            event(ev);
        };
        while commands.try_recv().is_ok() {}
        dispatch("message.start", 20, "observed", session, json!({}));
        for (id, name) in [
            ("missing", "Missing fixture"),
            ("worker", "Managed worker"),
            ("positive", "Positive fixture"),
            ("empty", "Empty fixture"),
            ("lost", "Disconnect fixture"),
        ] {
            dispatch(
                "tool.start",
                20,
                "observed",
                session,
                json!({"tool_id":id,"name":name}),
            );
        }
        dispatch(
            "tool.complete",
            20,
            "observed",
            session,
            json!({"tool_id":"worker","is_error":true,
            "result":r#"{"exit_code":3,"error":null}"#}),
        );
        dispatch(
            "tool.complete",
            20,
            "observed",
            session,
            json!({"tool_id":"positive","is_error":false,"result_text":"Error: quoted"}),
        );
        dispatch(
            "tool.complete",
            20,
            "observed",
            session,
            json!({"tool_id":"empty","summary":"do not copy","result_text":""}),
        );
        dispatch(
            "tool.complete",
            20,
            "observed",
            session,
            json!({"tool_id":"worker","summary":"not a receipt"}),
        );
        settle().await;
        assert!(self.inner.stop_btn.is_visible());
        self.inner.stop_btn.emit_clicked();
        assert!(
            matches!(commands.try_recv(),Ok(UiCommand::Interrupt{live_session_id,execution_generation:20}) if live_session_id==session)
        );
        dispatch(
            "error",
            20,
            "observed",
            session,
            json!({"message":"Unrelated fixture error"}),
        );
        dispatch(
            "message.complete",
            20,
            "different-admission",
            session,
            json!({"status":"interrupted"}),
        );
        dispatch(
            "message.complete",
            20,
            "observed",
            "different-session",
            json!({"status":"error"}),
        );
        assert!(self.inner.stop_btn.is_visible() && self.inner.agent_spinner.is_spinning());
        assert_eq!(draft(), "don't lose this draft");
        dispatch(
            "message.complete",
            20,
            "observed",
            session,
            json!({"status":"interrupted"}),
        );
        dispatch(
            "tool.start",
            20,
            "observed",
            session,
            json!({"tool_id":"missing","name":"Missing fixture"}),
        );
        assert!(!self.inner.stop_btn.is_visible() && !self.inner.agent_spinner.is_spinning());
        for (style, lang, failed, no_result, empty, unknown) in [
            (
                "desktop",
                "ru",
                "Ошибка",
                "Нет результата",
                "Получен пустой вывод.",
                "Неизвестно",
            ),
            (
                "classic",
                "en",
                "Failed",
                "No result",
                "Received empty output.",
                "Unknown",
            ),
            (
                "desktop",
                "de",
                "Fehlgeschlagen",
                "Kein Ergebnis",
                "Leere Ausgabe empfangen.",
                "Unbekannt",
            ),
        ] {
            {
                let state = self.state();
                let mut st = state.borrow_mut();
                st.config.appearance.ui_style = style.into();
                st.config.language = lang.into();
            }
            self.retranslate();
            settle().await;
            assert!(label(&buttons("Managed worker"), failed));
            let success = buttons("Positive fixture");
            assert!(children::<gtk4::Image>(&success)
                .iter()
                .any(|i| i.has_css_class("tool-status-ok")));
            let absent = buttons("Missing fixture");
            assert!(label(&absent, no_result));
            assert!(children::<gtk4::Spinner>(&absent).is_empty());
            assert!(children::<gtk4::Image>(&absent)
                .iter()
                .any(|i| i.has_css_class("tool-status-neutral")));
            action(&absent, "tool-disclosure").emit_clicked();
            action(&buttons("Empty fixture"), "tool-disclosure").emit_clicked();
            settle().await;
            assert!(label(&buttons("Empty fixture"), empty));
            assert!(children::<gtk4::Button>(&absent)
                .iter()
                .all(|b| !b.has_css_class("tool-copy-output")));
            assert!(action(&absent, "tool-disclosure").grab_focus());
            assert_eq!(draft(), "don't lose this draft");
            shot(&format!("tool-status-{lang}"));
            action(&absent, "tool-disclosure").emit_clicked();
            action(&buttons("Empty fixture"), "tool-disclosure").emit_clicked();

            // Disconnect after a separate current call, not after Stop's ack.
            let g = self.state().borrow().live_sessions[session].execution_generation + 1;
            let name = format!("Disconnect {lang}");
            event(BackendEvent::ExecutionGeneration {
                session_id: session.into(),
                generation: g,
            });
            dispatch("message.start", g, &name, session, json!({}));
            dispatch(
                "tool.start",
                g,
                &name,
                session,
                json!({"tool_id":"same","name":name}),
            );
            assert!(self.inner.agent_spinner.is_spinning());
            if lang == "de" {
                let gap = |sid: &str| {
                    let wire = json!({"method":"event","params":{"session_id":sid,
                        "type":"session.replay_gap","payload":{"replay_epoch":"native-ring","latest_seq":32}}});
                    let IncomingFrame::Event(GatewayEvent::SessionReplayGap { session_id, order }) =
                        protocol::parse_frame_value(wire)
                    else {
                        panic!("native gap fixture not parsed")
                    };
                    event(BackendEvent::SessionReplayGap { session_id, order });
                };
                gap("unrelated-chat");
                assert!(self.inner.agent_spinner.is_spinning());
                gap(session);
                assert!(label(&buttons(&name), unknown));
                assert_eq!(
                    self.state().borrow().connection,
                    ConnectionStatus::Connected
                );
                assert!(
                    commands.try_recv().is_err(),
                    "loss of subscription never triggers a new read or send"
                );
            } else {
                event(BackendEvent::ConnectionChanged(
                    ConnectionStatus::Disconnected,
                ));
                assert!(label(&buttons(&name), unknown));
                assert!(!self.inner.agent_spinner.is_spinning());
                dispatch(
                    "tool.complete",
                    g,
                    &name,
                    session,
                    json!({"tool_id":"same","is_error":false,"result":"discard offline"}),
                );
                event(BackendEvent::ConnectionChanged(ConnectionStatus::Connected));
                assert!(
                    label(&buttons(&name), unknown),
                    "connection alone does not prove a verdict"
                );
            }
            assert!(!self.inner.agent_spinner.is_spinning());
            for cmd in std::iter::from_fn(|| commands.try_recv().ok()) {
                assert!(matches!(
                    cmd,
                    UiCommand::FetchCommandsCatalog | UiCommand::FetchModels
                ));
            }
        }
        {
            // Verify pretty terminal/A2A cards and raw_tool_calls toggle.
            let pretty_raw_term_in = r#"{"command":"cargo test --locked","cwd":"/repo"}"#;
            let pretty_raw_term_out = r#"{"exit_code":0,"output":"ok"}"#;
            let pretty_raw_a2a_in = r#"{"to":"researcher","message":"Проверь релиз"}"#;
            {
                let state = self.state();
                let mut st = state.borrow_mut();
                st.config.language = "ru".into();
                st.config.appearance.raw_tool_calls = false;
                let mut msg =
                    ChatMessage::plain("pretty-msg".into(), MessageRole::Assistant, String::new());
                msg.tools.push(crate::state::ToolCallItem {
                    tool_id: "pretty-term".into(),
                    run_scope: crate::state::ToolRunScope::Live,
                    name: "terminal".into(),
                    args_text: pretty_raw_term_in.into(),
                    result_text: Some(pretty_raw_term_out.into()),
                    status: crate::state::ToolStatus::Done,
                    duration_s: Some(0.5),
                });
                msg.tools.push(crate::state::ToolCallItem {
                    tool_id: "pretty-a2a".into(),
                    run_scope: crate::state::ToolRunScope::Live,
                    name: "a2a_send".into(),
                    args_text: pretty_raw_a2a_in.into(),
                    result_text: None,
                    status: crate::state::ToolStatus::Done,
                    duration_s: None,
                });
                st.live_sessions.insert(
                    session.into(),
                    crate::state::SessionState {
                        live_id: session.into(),
                        stored_id: session.into(),
                        title: "Pretty tool cards".into(),
                        messages: vec![msg],
                        ..Default::default()
                    },
                );
                st.main_session_id = Some(session.into());
            }
            self.refresh_chat();
            settle().await;
            let cards = children::<gtk4::Box>(&self.inner.messages_box)
                .into_iter()
                .filter(|b| b.has_css_class("tool-call-card"))
                .collect::<Vec<_>>();
            assert_eq!(cards.len(), 2);
            let term_card = &cards[0];
            let a2a_card = &cards[1];
            assert!(children::<gtk4::Label>(term_card)
                .iter()
                .any(|l| l.has_css_class("tool-summary") && l.text() == "$ cargo test --locked"));
            assert!(children::<gtk4::Label>(a2a_card)
                .iter()
                .any(|l| l.has_css_class("tool-summary") && l.text() == "Кому: researcher"));

            action(term_card, "tool-disclosure").emit_clicked();
            action(a2a_card, "tool-disclosure").emit_clicked();
            settle().await;
            assert!(children::<gtk4::Label>(term_card).iter().any(|l| l
                .has_css_class("tool-terminal-cmd")
                && l.text() == "$ cargo test --locked"));
            assert!(children::<gtk4::Label>(term_card)
                .iter()
                .any(|l| l.has_css_class("tool-exit-ok") && l.text() == "exit 0"));
            assert!(children::<gtk4::Label>(a2a_card)
                .iter()
                .any(|l| l.has_css_class("tool-field-key") && l.text() == "Кому:"));
            assert!(children::<gtk4::Label>(a2a_card)
                .iter()
                .any(|l| l.has_css_class("tool-field-key") && l.text() == "Сообщение:"));

            let copied = ToolCopyTest::new();
            action(term_card, "tool-copy-input").emit_clicked();
            action(term_card, "tool-copy-output").emit_clicked();
            assert_eq!(copied.take(), [pretty_raw_term_in, pretty_raw_term_out]);

            // Toggle raw JSON mode on and verify live re-render.
            self.state().borrow_mut().config.appearance.raw_tool_calls = true;
            self.refresh_chat();
            settle().await;
            let raw_cards = children::<gtk4::Box>(&self.inner.messages_box)
                .into_iter()
                .filter(|b| b.has_css_class("tool-call-card"))
                .collect::<Vec<_>>();
            assert!(children::<gtk4::Label>(&raw_cards[0])
                .iter()
                .all(|l| !l.has_css_class("tool-summary")));
            assert!(action(&raw_cards[0], "tool-disclosure")
                .tooltip_text()
                .unwrap()
                .starts_with("terminal · "));
            self.state().borrow_mut().config.appearance.raw_tool_calls = false;
            self.refresh_chat();
            settle().await;
        }
        assert_eq!(draft(), "don't lose this draft");
        self.select_history(&previous);
        {
            let state = self.state();
            let mut st = state.borrow_mut();
            st.live_sessions.remove(session);
            st.desktop_api = api;
            st.config.appearance.ui_style = style;
            st.config.language = lang;
        }
        self.restore_wide_window().await;
    }
}
