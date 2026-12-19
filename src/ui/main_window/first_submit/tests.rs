use super::*;
use crate::{
    desktop_api::{Rpc, WireError},
    state::BackendEvent,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

type Reply = Result<Value, WireError>;
enum Then {
    Now(Reply),
    Hold(Arc<Notify>, Reply),
}
type Log = Arc<Mutex<Vec<(&'static str, Value)>>>;

fn file(id: &str, image: bool) -> Attachment {
    Attachment {
        id: id.into(),
        name: format!("{id}.{}", if image { "png" } else { "txt" }),
        mime: if image { "image/png" } else { "text/plain" }.into(),
        base64_data: "c3ludGhldGljIGZpeHR1cmU=".into(),
        raw_bytes: b"synthetic fixture".to_vec(),
        is_image: image,
    }
}

fn create(id: &str) -> Value {
    json!({"session_id":id,"stored_session_id":id,"running":false,"message_count":0,
        "messages":[],"pending":[],"prompts":[],"authority_epoch":4,"last_sequence":0,
        "replay_epoch":"owner-epoch","subscription_id":"exact-subscription","revision":0,"execution_generation":0,
        "info":{"desktop_protocol":"hermes-gateway-v1","source":"gui","profile_name":"default",
                "profile_id":"opaque-owner","title":id}})
}

fn admitted(id: &str) -> Value {
    json!({"ref":{"session_id":id,"profile_id":"opaque-owner"},"status":"queued",
        "admission_id":"admission-id","sequence":1,"authority_epoch":4,"execution_generation":null,"outcome":null})
}

fn ack_file(path: &str) -> Value {
    json!({"attached":true,"path":format!("/tmp/synthetic/{path}"),"ref_path":path,"ref_text":format!("@file:{path}")})
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(220)).await;
}

async fn wait_for(name: &str, condition: impl Fn() -> bool) {
    for _ in 0..110 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(20)).await;
    }
    assert!(condition(), "{name}");
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_first_submit(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
        shot: impl Fn(&str),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let log: Log = Default::default();
        let answers: Arc<Mutex<VecDeque<Then>>> = Default::default();
        let connect = {
            let _context = rt.enter();
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Rpc>(8);
            let records = log.clone();
            let replies = answers.clone();
            tokio::spawn(async move {
                while let Some(call) = rx.recv().await {
                    let wire = call.first.expect("only guarded scoped first RPC");
                    if !wire.dispatch() {
                        let _ = call.reply.send(Err("Retired".into()));
                        continue;
                    }
                    records.lock().unwrap().push((call.method, call.params));
                    let next = replies
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("only explicit requests");
                    tokio::spawn(async move {
                        let reply = match next {
                            Then::Now(reply) => reply,
                            Then::Hold(gate, reply) => {
                                gate.notified().await;
                                reply
                            }
                        };
                        let _ = call.reply.send(reply);
                    });
                }
            });
            move || {
                Api::new(
                    "ws://127.0.0.1:9/api/ws",
                    false,
                    Some("private-fixture".into()),
                    "default",
                    tx.clone(),
                )
                .unwrap()
                .pin_first_route(&self.state().borrow().config)
            }
        };
        let api = {
            let _context = rt.enter();
            connect()
        };
        let backup = {
            let mut s = self.state().borrow_mut();
            let mut fixture = AppState::new(s.config.clone());
            fixture.config.appearance.ui_style = "desktop".into();
            fixture.config.language = "ru".into();
            fixture.connection = ConnectionStatus::Connected;
            fixture.desktop_api = Some(api.clone());
            fixture.main_session_id = Some("peer".into());
            fixture.live_sessions.insert(
                "peer".into(),
                crate::state::SessionState {
                    live_id: "peer".into(),
                    stored_id: "peer".into(),
                    title: "Peer fixture".into(),
                    ..Default::default()
                },
            );
            std::mem::replace(&mut *s, fixture)
        };
        let drawers = (
            self.inner.shell.shows_sidebar(),
            self.inner.chat_split.shows_sidebar(),
        );
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        self.window.set_default_size(410, 640);
        self.retranslate();
        while commands.try_recv().is_ok() {}
        settle().await;

        let buf = self.inner.input_view.buffer();
        let initial = "  первый черновик  ";
        let count = || log.lock().unwrap().len();
        let queue = |reply| answers.lock().unwrap().push_back(reply);
        let banner = &self.inner.first_submit.banner;
        let pending = || self.first_submit_pending();
        let labels = || {
            self.inner
                .pending_attachments
                .borrow()
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>()
        };
        let editor = || {
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };
        let put = |text: &str, files: Vec<Attachment>| {
            buf.set_text(text);
            buf.place_cursor(&buf.iter_at_offset(3));
            self.inner.pending_attachments.replace(files);
            self.refresh_attachments_strip();
            self.update_send_button(false);
        };
        let no_submit = || {
            assert!(
                std::iter::from_fn(|| commands.try_recv().ok()).all(|cmd| !matches!(
                    cmd,
                    UiCommand::SubmitPrompt { .. }
                        | UiCommand::ExecuteSlash { .. }
                        | UiCommand::ResumeSession { .. }
                ))
            );
        };

        // New stays entirely local until the user actually sends.
        self.inner.new_session_btn.emit_clicked();
        assert!(self.active_id().is_none());
        assert_eq!(count(), 0);
        assert!(commands.try_recv().is_err());
        put(initial, vec![file("report", false), file("photo", true)]);
        let create_gate = Arc::new(Notify::new());
        queue(Then::Hold(create_gate.clone(), Ok(create("retired"))));
        self.send_or_stop();
        self.send_or_stop();
        wait_for("one create, no uploads while held", || count() == 1).await;
        assert!(pending() && !self.inner.send_btn.is_sensitive());
        assert!(self.inner.input_view.is_editable());
        assert_eq!(editor(), initial);
        assert_eq!(buf.cursor_position(), 3);
        assert_eq!(labels(), ["report", "photo"]);
        settle().await;
        assert!(banner.is_revealed() && self.inner.send_btn.is_mapped());
        shot("first-send-pending-410");

        // A -> B -> A never revives a staged create. Neither draft nor
        // remote focus changes when the old result eventually arrives.
        self.select_history("peer");
        assert_eq!(self.active_id().as_deref(), Some("peer"));
        self.inner.new_session_btn.emit_clicked();
        assert!(self.active_id().is_none());
        assert_eq!(editor(), initial);
        assert_eq!(labels(), ["report", "photo"]);
        assert_eq!(buf.cursor_position(), 3);
        create_gate.notify_one();
        settle().await;
        assert!(!pending());
        assert!(!self.state().borrow().live_sessions.contains_key("retired"));
        assert_eq!(count(), 1);
        no_submit();

        let mut malformed = create("not-mine");
        malformed["info"]["profile_name"] = json!("foreign");
        queue(Then::Now(Ok(malformed)));
        self.send_or_stop();
        wait_for("wrong scope kept draft", || !pending()).await;
        assert_eq!(count(), 2);
        assert_eq!(editor(), initial);
        assert_eq!(labels(), ["report", "photo"]);
        assert!(banner.title().contains("Не удалось подтвердить"));

        queue(Then::Now(Ok(create("file-failed"))));
        queue(Then::Now(Ok(
            json!({"attached":true,"path":"/tmp/fake","ref_path":"report.txt"}),
        )));
        self.send_or_stop();
        wait_for("missing ref_text stops the whole plan", || !pending()).await;
        assert_eq!(count(), 4);
        assert!(self.active_id().is_none());
        assert_eq!(editor(), initial);
        assert_eq!(labels(), ["report", "photo"]);
        assert!(banner.title().contains("вложение"));
        assert!(log
            .lock()
            .unwrap()
            .iter()
            .all(|(m, _)| *m != "prompt.submit"));

        // The reports and images are each validated, then a single prompt
        // is admitted on the created subscription.
        let ack = Arc::new(Notify::new());
        queue(Then::Now(Ok(create("accepted"))));
        queue(Then::Now(Ok(ack_file("report.txt"))));
        queue(Then::Now(Ok(
            json!({"attached":true,"path":"/tmp/photo.png","mime":"image/png"}),
        )));
        queue(Then::Hold(ack.clone(), Ok(admitted("accepted"))));
        self.send_or_stop();
        wait_for(
            "exact first data staged and one prompt awaiting receipt",
            || count() == 8,
        )
        .await;
        assert_eq!(editor(), initial);
        assert_eq!(labels(), ["report", "photo"]);
        assert!(self.active_id().is_none());
        assert!(self.state().borrow().live_sessions["accepted"]
            .messages
            .is_empty());
        put(
            "напечатано пока шёл ответ",
            vec![
                file("report", false),
                file("photo", true),
                file("follow-up", false),
            ],
        );
        let turn = crate::state::TurnStamp {
            id: Some("admission:admission-id".into()),
            generation: Some(1),
            ..Default::default()
        };
        event(BackendEvent::ExecutionGeneration {
            session_id: "accepted".into(),
            generation: 1,
        });
        event(BackendEvent::MessageStart {
            session_id: "accepted".into(),
            turn: turn.clone(),
            notice: None,
        });
        event(BackendEvent::MessageComplete {
            session_id: "accepted".into(),
            turn,
            text: "early answer".into(),
            error: None,
        });
        ack.notify_one();
        wait_for("only a scoped admission opens the accepted chat", || {
            self.active_id().as_deref() == Some("accepted")
        })
        .await;
        assert_eq!(editor(), "напечатано пока шёл ответ");
        assert_eq!(buf.cursor_position(), 3);
        assert_eq!(labels(), ["follow-up"]);
        {
            let state = self.state().borrow();
            let session = &state.live_sessions["accepted"];
            assert!(
                !session.is_generating,
                "late acceptance must not reopen an ended turn"
            );
            assert_eq!(session.messages.len(), 2);
            assert_eq!(session.messages[0].text, "первый черновик");
            assert_eq!(session.messages[0].attachments.len(), 2);
            assert_eq!(session.messages[1].text, "early answer");
        }
        let rows = log.lock().unwrap()[4..8].to_vec();
        assert_eq!(
            rows.iter().map(|(m, _)| *m).collect::<Vec<_>>(),
            [
                "session.create",
                "file.attach",
                "image.attach_bytes",
                "prompt.submit"
            ]
        );
        assert_eq!(rows[0].1, json!({"source":"gui","profile":"default"}));
        for (_, v) in &rows[1..] {
            assert_eq!(v["session_id"], "accepted");
            assert_eq!(v["profile"], "default");
        }
        assert_eq!(rows[3].1["text"], "первый черновик @file:report.txt");
        assert_eq!(
            rows[3].1["attachments"],
            json!([{"path":"/tmp/photo.png","mime":"image/png"}])
        );
        assert!(uuid::Uuid::parse_str(rows[3].1["submission_id"].as_str().unwrap()).is_ok());
        no_submit();

        self.inner.new_session_btn.emit_clicked();
        put(
            "possible delivery, do not repeat",
            vec![file("unknown", false)],
        );
        let pending_ack = Arc::new(Notify::new());
        queue(Then::Now(Ok(create("uncertain"))));
        queue(Then::Now(Ok(ack_file("unknown.txt"))));
        queue(Then::Hold(pending_ack.clone(), Ok(admitted("uncertain"))));
        self.send_or_stop();
        wait_for("prompt actually handed to authenticated socket", || {
            count() == 11
        })
        .await;
        event(BackendEvent::ConnectionChanged(
            ConnectionStatus::Disconnected,
        ));
        assert!(banner.title().contains("мог получить"));
        assert!(!pending());
        let replacement = {
            let _context = rt.enter();
            connect()
        };
        event(BackendEvent::DesktopApi(replacement));
        event(BackendEvent::ConnectionChanged(ConnectionStatus::Connected));
        event(BackendEvent::SessionsLoaded(vec![
            crate::state::SessionSummary {
                stored_id: "peer".into(),
                message_count: 9,
                ..Default::default()
            },
        ]));
        assert!(self.active_id().is_none());
        no_submit();
        self.send_or_stop();
        assert!(!self.inner.send_btn.is_sensitive());
        pending_ack.notify_one();
        settle().await;
        assert_eq!(count(), 11);
        assert_eq!(editor(), "possible delivery, do not repeat");
        assert_eq!(labels(), ["unknown"]);
        assert!(self.active_id().is_none());
        assert_eq!(buf.cursor_position(), 3);

        for (style, lang, width, needle) in [
            ("classic", "en", 1100, "Hermes may have received"),
            (
                "desktop",
                "de",
                410,
                "Hermes könnte die vorherige Nachricht",
            ),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.language = lang.into();
                s.config.appearance.ui_style = style.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert!(banner.title().contains(needle));
            assert!(banner.is_revealed() && self.inner.input_view.is_mapped());
            assert!(!self.inner.send_btn.is_sensitive());
            shot(&format!("first-send-unknown-{lang}"));
        }

        put("new and different text", Vec::new());
        queue(Then::Now(Ok(create("refused"))));
        queue(Then::Now(Err(WireError::Remote(
            crate::protocol::RpcError {
                code: Some(4001),
                message: "permission_denied".into(),
                data: Some(json!({"reason":"permission_denied"})),
            },
        ))));
        self.send_or_stop();
        wait_for("concrete rejection is not an ambiguous send", || !pending()).await;
        assert_eq!(count(), 13);
        assert!(banner.title().contains("nicht angenommen"));
        assert_eq!(editor(), "new and different text");
        assert!(self.inner.send_btn.is_sensitive());
        assert!(self.active_id().is_none());
        assert!(!self.state().borrow().live_sessions["refused"].is_generating);
        no_submit();

        // Editing the endpoint or profile of an identically named client
        // does not expose a provisional draft from another scope.
        let original = self.state().borrow().config.hermes.clone();
        for change_profile in [true, false] {
            {
                let mut s = self.state().borrow_mut();
                let mut active = s.config.active_instance();
                if change_profile {
                    active.profile = "different".into();
                } else {
                    active.ws_url = "ws://127.0.0.1:42/api/ws?token=fixture-only".into();
                }
                let id = s.config.hermes.active_instance_id.clone();
                s.config.hermes.instances.retain(|i| i.id != id);
                active.id = id;
                s.config.hermes.instances.push(active);
            }
            self.refresh_chat();
            assert!(editor().is_empty() && labels().is_empty());
            assert!(!banner.is_revealed());
            put(
                "other configured draft",
                vec![file("other-config-file", false)],
            );
            assert!(!self.inner.send_btn.is_sensitive());
            self.send_or_stop();
            settle().await;
            assert_eq!(
                count(),
                13,
                "old yet connected socket cannot route the new configuration's draft"
            );
            self.state().borrow_mut().config.hermes = original.clone();
            self.refresh_chat();
            assert_eq!(editor(), "new and different text");
            assert!(labels().is_empty());
            assert_eq!(count(), 13);
        }

        {
            let mut s = self.state().borrow_mut();
            let mut active = s.config.active_instance();
            active.auth_token = "rotated-synthetic-token".into();
            let id = s.config.hermes.active_instance_id.clone();
            s.config.hermes.instances.retain(|i| i.id != id);
            active.id = id;
            s.config.hermes.instances.push(active);
        }
        self.refresh_chat();
        assert_eq!(
            editor(),
            "new and different text",
            "token rotation must not move this draft"
        );
        assert!(!self.inner.send_btn.is_sensitive());
        self.send_or_stop();
        settle().await;
        assert_eq!(count(), 13);
        self.state().borrow_mut().config.hermes = original;
        self.refresh_chat();

        // A provisional slash opens only a verified empty chat. It
        // cannot become model input or run until a second explicit Send.
        put("/help", vec![file("command-file", false)]);
        queue(Then::Now(Ok(create("command-chat"))));
        self.send_or_stop();
        wait_for(
            "the local command draft gets its own confirmed chat",
            || self.active_id().as_deref() == Some("command-chat"),
        )
        .await;
        assert_eq!(count(), 14);
        assert_eq!(log.lock().unwrap().last().unwrap().0, "session.create");
        assert_eq!(editor(), "/help");
        assert_eq!(buf.cursor_position(), 3);
        assert_eq!(labels(), ["command-file"]);
        assert!(self.state().borrow().live_sessions["command-chat"]
            .messages
            .is_empty());
        no_submit();
        self.send_or_stop();
        let command = std::iter::from_fn(|| commands.try_recv().ok())
            .find(|cmd| matches!(cmd, UiCommand::ExecuteSlash { .. }));
        assert!(
            matches!(command,Some(UiCommand::ExecuteSlash{ live_session_id:Some(id), command }) if id=="command-chat" && command=="/help")
        );
        assert_eq!(labels(), ["command-file"]);
        assert_eq!(count(), 14);

        // A fast admission can clear the composer before the next key
        // event of a double Return. The explicit Stop is still available.
        self.inner.new_session_btn.emit_clicked();
        put("quick accepted message", Vec::new());
        queue(Then::Now(Ok(create("fast-accept"))));
        queue(Then::Now(Ok(admitted("fast-accept"))));
        self.composer_return();
        wait_for("the quick admission clears only its sent draft", || {
            self.active_id().as_deref() == Some("fast-accept")
        })
        .await;
        assert!(editor().is_empty() && self.is_current_generating());
        no_submit();
        self.composer_return();
        assert!(
            commands.try_recv().is_err(),
            "an empty Return interrupted the new turn"
        );
        self.inner.send_btn.emit_clicked();
        assert!(
            matches!(commands.try_recv(),Ok(UiCommand::Interrupt { live_session_id, .. }) if live_session_id=="fast-accept")
        );
        assert_eq!(count(), 16);
        assert!(answers.lock().unwrap().is_empty());

        *self.state().borrow_mut() = backup;
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.window.set_default_size(1100, 740);
        self.retranslate();
        rt.shutdown_background();
    }
}
