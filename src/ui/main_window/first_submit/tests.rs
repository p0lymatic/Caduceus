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

fn manual_create(id: &str) -> Value {
    let mut reply = create(id);
    let info = &mut reply["info"];
    info["model"] = json!("shared-model");
    info["provider"] = json!("p-two");
    info["launch_request"] = json!({"source":"gui","model":"shared-model","provider":"p-two"});
    reply
}

fn find_in(
    parent: &impl IsA<gtk4::Widget>,
    filter: &impl Fn(&gtk4::Widget) -> bool,
) -> Option<gtk4::Widget> {
    let mut child = parent.first_child();
    while let Some(w) = child {
        if filter(&w) {
            return Some(w);
        }
        if let Some(found) = find_in(&w, filter) {
            return Some(found);
        }
        child = w.next_sibling();
    }
    None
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
                    if call.method == "config.get" {
                        assert_eq!(call.params, json!({"key":"full","profile":"default"}));
                        assert!(call.first.is_none());
                        let _ = call.reply.send(Ok(json!({"config":{}})));
                        continue;
                    }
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
                    model_connection: Some(api.model_connection_proof()),
                    messages: vec![ChatMessage::plain(
                        "peer-old-user".into(),
                        MessageRole::User,
                        "Previous peer text".into(),
                    )],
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
        let previous_chat_action = self.message_to_draft_buttons().pop().unwrap();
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
        previous_chat_action.emit_clicked();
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
            error_surface: None,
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

        let previous_first_action = self.message_to_draft_buttons().pop().unwrap();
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
        previous_first_action.emit_clicked();
        assert_eq!(editor(), "possible delivery, do not repeat");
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

        // A plan is local to this provisional draft, not an already
        // working provider. The same model id from another provider is
        // a different choice. All requests still use the first-send gate.
        self.inner.new_session_btn.emit_clicked();
        let original = self.state().borrow().config.hermes.clone();
        let canonical = self.api().unwrap();
        let catalog = crate::protocol::model_picker::catalogue(&json!({"model":"shared-model","provider":"p-one",
            "providers":[
                {"slug":"p-one","name":"First service","authenticated":true,"models":["shared-model"]},
                {"slug":"p-two","name":"Second service","authenticated":true,"models":["shared-model"]}
            ]
        })).unwrap();
        event(BackendEvent::ModelCatalogue {
            owner: Some(canonical.clone()),
            state: crate::state::ModelCatalogue::Ready(Arc::new(catalog)),
        });
        let choice_row = || {
            find_in(&self.inner.model_btn, &|w| {
                w.has_css_class("model-picker-choice")
                    && w.tooltip_text()
                        .as_deref()
                        .is_some_and(|s| s.starts_with("shared-model · Second service"))
            })
            .unwrap()
            .downcast::<gtk4::Button>()
            .unwrap()
        };
        let reset = || {
            find_in(&self.inner.model_btn, &|w| {
                w.has_css_class("model-picker-default")
            })
            .unwrap()
            .downcast::<gtk4::Button>()
            .unwrap()
        };
        let search = || {
            find_in(&self.inner.model_btn, &|w| w.is::<gtk4::SearchEntry>())
                .unwrap()
                .downcast::<gtk4::SearchEntry>()
                .unwrap()
        };
        let plan = || self.draft_model_label().flatten().map(|c| c.provider);
        let parked = || self.close_model_popover();
        put("planned first text", vec![file("planned-file", false)]);
        self.inner.model_btn.emit_clicked();
        settle().await;
        assert!(!choice_row().is_sensitive() && !reset().is_sensitive());
        choice_row().emit_clicked();
        assert_eq!(plan(), None);
        search().set_text("second");
        assert!(canonical.note_gateway_ready(true));
        event(BackendEvent::CanonicalGatewayReady(canonical.clone()));
        settle().await;
        assert_eq!(search().text(), "second");
        assert!(choice_row().is_sensitive());
        choice_row().emit_clicked();
        assert_eq!(plan().as_deref(), Some("p-two"));
        assert!(choice_row().has_css_class("model-picker-current"));
        assert_eq!(editor(), "planned first text");
        assert_eq!(labels(), ["planned-file"]);
        assert_eq!(buf.cursor_position(), 3);
        assert!(parked());
        settle().await;
        assert!(self.inner.input_view.has_focus() || self.inner.model_btn.has_focus());
        assert_eq!(
            count(),
            16,
            "opening, filtering and choosing changed no RPC"
        );
        assert!(commands.try_recv().is_err());

        // The slash bootstrap needs an explicit reset. It is never
        // resubmitted as text or silently sent with a default.
        put("/help", vec![file("planned-file", false)]);
        assert!(!self.inner.send_btn.is_sensitive());
        self.send_or_stop();
        self.inner.model_btn.emit_clicked();
        settle().await;
        assert!(!choice_row().is_sensitive() && reset().is_sensitive());
        reset().emit_clicked();
        assert_eq!(plan(), None);
        assert_eq!(editor(), "/help");
        assert_eq!(count(), 16);
        assert!(parked());
        settle().await;
        put("planned first text", vec![file("planned-file", false)]);

        for (style, lang, width) in [
            ("desktop", "ru", 410),
            ("classic", "en", 1100),
            ("classic", "en", 410),
            ("desktop", "de", 410),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.language = lang.into();
                s.config.appearance.ui_style = style.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert_eq!(self.inner.model_lbl.text(), "shared-model");
            self.inner.model_btn.emit_clicked();
            settle().await;
            if plan().is_none() {
                choice_row().emit_clicked();
            }
            assert!(choice_row().has_css_class("model-picker-current") && reset().is_sensitive());
            assert!(self.inner.input_view.is_mapped() && self.inner.send_btn.is_mapped());
            assert!(self.window.width() <= width + 24);
            let send = self.inner.send_btn.compute_bounds(&self.window).unwrap();
            assert!(send.x() + send.width() <= self.window.width() as f32);
            assert!(parked());
            settle().await;
            shot(&format!("prechat-model-{lang}-{width}"));
        }
        assert_eq!(count(), 16);

        // A receipt with the same model/provider strings but a derived
        // endpoint is not authorization to send this draft or its file.
        let mut alias = manual_create("alias-route");
        alias["info"]["launch_request"]["base_url"] = json!("https://example.invalid/fixture");
        queue(Then::Now(Ok(alias)));
        self.send_or_stop();
        wait_for("the alias decision retires the attempt", || !pending()).await;
        assert!(banner.is_revealed() && banner.title().contains("nicht bestätigt"));
        assert!(self.active_id().is_none());
        assert_eq!(count(), 17);
        assert_eq!(editor(), "planned first text");
        assert_eq!(labels(), ["planned-file"]);
        assert_eq!(plan().as_deref(), Some("p-two"));

        let held = Arc::new(Notify::new());
        queue(Then::Hold(
            held.clone(),
            Ok(manual_create("retired-model-plan")),
        ));
        self.send_or_stop();
        self.send_or_stop();
        wait_for("one create with a locked model", || count() == 18).await;
        {
            let mut s = self.state().borrow_mut();
            let mut active = s.config.active_instance();
            active.profile = "different".into();
            let id = s.config.hermes.active_instance_id.clone();
            s.config.hermes.instances.retain(|i| i.id != id);
            active.id = id;
            s.config.hermes.instances.push(active);
        }
        self.refresh_chat();
        assert!(!pending() && plan().is_none());
        assert_eq!(editor(), "other configured draft");
        assert_eq!(labels(), ["other-config-file"]);
        self.state().borrow_mut().config.hermes = original;
        self.refresh_chat();
        assert_eq!(plan().as_deref(), Some("p-two"));
        assert_eq!(editor(), "planned first text");
        assert_eq!(labels(), ["planned-file"]);
        held.notify_one();
        settle().await;
        assert_eq!(
            count(),
            18,
            "late receipt must not launch its file or prompt"
        );

        // A preset is applied only to the confirmed pair, before either
        // the attachment or the prompt. The alias stays entirely local.
        use crate::config::models::{Library, Preset, Scope};
        let scope = Scope::new(&self.state().borrow().config);
        let choice = Choice {
            provider: "p-two".into(),
            model: "shared-model".into(),
        };
        let preset = Preset {
            alias: "Writer".into(),
            effort: "high".into(),
            speed: "normal".into(),
            pinned: true,
        };
        let fixture_path = crate::config::Config::config_dir().join("first-presets.toml");
        self.state().borrow_mut().model_presets =
            Library::save(&fixture_path, &scope, &choice, preset)
                .unwrap()
                .into();
        self.refresh_model_selector();
        assert_eq!(self.inner.model_lbl.text(), "Writer");
        queue(Then::Now(Ok(manual_create("wrong-scope"))));
        queue(Then::Now(Ok(
            json!({"key":"reasoning","value":"high","scope":"global"}),
        )));
        self.send_or_stop();
        wait_for("unconfirmed preset preserves the draft", || !pending()).await;
        assert_eq!(count(), 20);
        assert!(self.active_id().is_none());
        assert_eq!(editor(), "planned first text");
        assert_eq!(labels(), ["planned-file"]);
        queue(Then::Now(Ok(manual_create("confirmed-model"))));
        queue(Then::Now(Ok(
            json!({"key":"reasoning","value":"high","scope":"session"}),
        )));
        queue(Then::Now(Ok(json!({"key":"fast","value":"normal"}))));
        queue(Then::Now(Ok(ack_file("planned-file.txt"))));
        queue(Then::Now(Ok(admitted("confirmed-model"))));
        self.send_or_stop();
        wait_for("confirmed model gets the first message", || {
            self.active_id().as_deref() == Some("confirmed-model")
        })
        .await;
        assert!(editor().is_empty() && labels().is_empty());
        assert_eq!(self.inner.model_lbl.text(), "Writer");
        assert_eq!(count(), 25);
        {
            let wire = log.lock().unwrap();
            assert_eq!(wire[20].0, "session.create");
            assert_eq!(wire[20].1["model"], "shared-model");
            assert_eq!(wire[20].1["provider"], "p-two");
            assert!(uuid::Uuid::parse_str(wire[20].1["request_id"].as_str().unwrap()).is_ok());
            assert_eq!(
                wire[21],
                (
                    "config.set",
                    json!({"key":"reasoning","value":"high","session_id":"confirmed-model","profile":"default","scope":"session"})
                )
            );
            assert_eq!(
                wire[22],
                (
                    "config.set",
                    json!({"key":"fast","value":"normal","session_id":"confirmed-model","profile":"default"})
                )
            );
            assert_eq!(wire[23].0, "file.attach");
            assert_eq!(wire[24].0, "prompt.submit");
            assert_eq!(
                wire[24].1["text"],
                "planned first text @file:planned-file.txt"
            );
        }
        self.inner.new_session_btn.emit_clicked();
        assert_eq!(plan(), None);
        assert_eq!(self.inner.model_lbl.text(), "shared-model");
        assert!(answers.lock().unwrap().is_empty());
        no_submit();

        *self.state().borrow_mut() = backup;
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.window.set_default_size(1100, 740);
        self.retranslate();
        rt.shutdown_background();
    }
}
