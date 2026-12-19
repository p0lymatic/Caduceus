use super::*;
use crate::state::{Attachment, BackendEvent, ChatMessage, FrameOrder, SessionState};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const STORED: &str = "saved %20 雪";
const LIVE: &str = "saved-fixture-live";
const UNCONFIRMED: &str = "unsaved-fixture";
const OTHER: &str = "saved-fixture-other";

enum Reply {
    Json(Value),
    Held(Arc<Notify>, Value),
    Redirect,
}

type Log = Arc<Mutex<Vec<(String, String)>>>;

fn page(text: Option<&str>) -> Value {
    let rows = text
        .map(|s| {
            json!({"id":52,"session_id":STORED,"role":"assistant",
        "content":"model-only fixture","display_content":s,"reasoning":"not in preview"})
        })
        .into_iter()
        .collect::<Vec<_>>();
    json!({"session_id":STORED,"profile":"default","messages":rows,
        "pagination":{"order":"latest","offset":0,"limit":120,"returned":rows.len()}})
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..120 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(17)).await;
    }
    assert!(condition());
}

fn labels(root: &impl IsA<gtk4::Widget>) -> Vec<gtk4::Label> {
    let mut list = Vec::new();
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Ok(l) = w.clone().downcast::<gtk4::Label>() {
            list.push(l);
        }
        list.extend(labels(&w));
        child = w.next_sibling();
    }
    list
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_saved_history(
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
        let replies: Arc<Mutex<VecDeque<Reply>>> = Default::default();
        let (addr, rpc) = rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (tx, mut rx) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
            let records = log.clone();
            tokio::spawn(async move {
                while let Some(call) = rx.recv().await {
                    records
                        .lock()
                        .unwrap()
                        .push(("RPC".into(), call.method.into()));
                    let _ = call
                        .reply
                        .send(Err("snapshot test never requests RPC".into()));
                }
            });
            let records = log.clone();
            let replies = replies.clone();
            let router = axum::Router::new().fallback(move |req: axum::extract::Request| {
                let records = records.clone();
                let replies = replies.clone();
                async move {
                    assert_eq!(req.headers()["X-Hermes-Session-Token"], "saved-fixture");
                    let method = req.method().to_string();
                    let route = req.uri().to_string();
                    records
                        .lock()
                        .unwrap()
                        .push((method.clone(), route.clone()));
                    assert_eq!(method, "GET");
                    assert_eq!(
                        route,
                        concat!(
                            "/api/sessions/saved%20%2520%20%E9%9B%AA/messages",
                            "?order=latest&offset=0&limit=120&inline_images=false&profile=default"
                        )
                    );
                    let reply = replies
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("explicit test snapshot");
                    match reply {
                        Reply::Json(v) => axum::Json(v).into_response(),
                        Reply::Held(wait, v) => {
                            wait.notified().await;
                            axum::Json(v).into_response()
                        }
                        Reply::Redirect => (
                            StatusCode::TEMPORARY_REDIRECT,
                            [(header::LOCATION, "/api/forbidden-other")],
                        )
                            .into_response(),
                    }
                }
            });
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            (addr, tx)
        });
        let api = || {
            let _context = rt.enter();
            Api::new(
                &format!("ws://{addr}/api/ws"),
                false,
                Some("saved-fixture".into()),
                "default",
                rpc.clone(),
            )
            .unwrap()
        };
        let before = self.active_id().unwrap();
        let (previous_api, old_lang, old_style) = {
            let st = self.state().borrow();
            (
                st.desktop_api.clone(),
                st.config.language.clone(),
                st.config.appearance.ui_style.clone(),
            )
        };
        let state = self.state();
        let real_api = api();
        event(BackendEvent::DesktopApi(real_api.clone()));
        {
            let mut s = state.borrow_mut();
            s.config.language = "ru".into();
            s.config.appearance.ui_style = "desktop".into();
            s.live_sessions.insert(
                OTHER.into(),
                SessionState {
                    live_id: OTHER.into(),
                    stored_id: OTHER.into(),
                    ..Default::default()
                },
            );
        }
        self.window.set_default_size(410, 640);
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        self.retranslate();
        while commands.try_recv().is_ok() {}
        let bar = &self.inner.saved_history.banner;
        let gap = |sid: &str| {
            event(BackendEvent::SessionReplayGap {
                session_id: sid.into(),
                order: FrameOrder {
                    epoch: "fixture-ring".into(),
                    seq: 5,
                },
            })
        };
        let request_count = || log.lock().unwrap().len();
        let open = || bar.emit_by_name::<()>("button-clicked", &[]);
        let strip = &self.inner.saved_history;
        let close = || strip.close.emit_clicked();
        let visible = || strip.panel.is_visible();
        let has = |text: &str| {
            visible()
                && labels(&strip.panel)
                    .iter()
                    .any(|l| l.text() == text && l.is_mapped() && !l.uses_markup())
        };
        let enqueue = |reply| replies.lock().unwrap().push_back(reply);
        let draft = || {
            let buf = self.inner.input_view.buffer();
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };
        let preserve = || {
            assert_eq!(draft(), "leave this draft untouched");
            assert_eq!(
                self.inner.pending_attachments.borrow()[0].id,
                "saved-fixture-attachment"
            );
            let s = state.borrow();
            assert_eq!(
                s.live_sessions[LIVE]
                    .messages
                    .iter()
                    .map(|m| m.text.as_str())
                    .collect::<Vec<_>>(),
                ["previously visible", "unconfirmed local segment"]
            );
        };
        event(BackendEvent::SessionCreated {
            owner: None,
            live_id: UNCONFIRMED.into(),
            stored_id: UNCONFIRMED.into(),
            title: "unconfirmed".into(),
            for_spotlight: false,
            execution_generation: 6,
        });
        gap(UNCONFIRMED);
        assert!(bar.button_label().is_none() && !bar.is_revealed());
        open();
        assert_eq!(request_count(), 0);

        // Only this pre-existing outside route explicitly opens a fixture
        // saved session once. The new snapshot action never emits that command.
        assert!(self.request_history(STORED));
        let UiCommand::ResumeSession {
            selection,
            stored_id,
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!("fixture initial selection");
        };
        assert_eq!(stored_id, STORED);
        event(BackendEvent::SessionResumed {
            selection,
            owner: Some(real_api.clone()),
            live_id: LIVE.into(),
            stored_id: STORED.into(),
            title: "Synthetic saved session".into(),
            running: false,
            for_spotlight: false,
            execution_generation: 7,
            messages: vec![
                ChatMessage::plain(
                    "message-41".into(),
                    MessageRole::Assistant,
                    "previously visible".into(),
                ),
                ChatMessage::plain(
                    "ephemeral-local".into(),
                    MessageRole::Assistant,
                    "unconfirmed local segment".into(),
                ),
            ],
        });
        self.inner
            .input_view
            .buffer()
            .set_text("leave this draft untouched");
        self.add_attachment(Attachment {
            id: "saved-fixture-attachment".into(),
            name: "synthetic.txt".into(),
            is_image: false,
            mime: "text/plain".into(),
            base64_data: String::new(),
            raw_bytes: b"fixture only".to_vec(),
        });
        gap(OTHER);
        assert!(!bar.is_revealed());
        gap(LIVE);
        assert!(
            bar.is_revealed()
                && bar.button_label().as_deref() == Some("Обновить сохранённую историю")
        );
        assert_eq!(request_count(), 0);
        glib::timeout_future(Duration::from_millis(220)).await;
        shot("saved-history-banner-410");

        let wait = Arc::new(Notify::new());
        enqueue(Reply::Held(
            wait.clone(),
            page(Some("<b>latest saved reply</b> https://example.invalid/")),
        ));
        open();
        open();
        wait_for(|| request_count() == 1 && has("Загружаю снимок…")).await;
        assert!(self.inner.input_view.is_editable() && self.inner.input_view.is_sensitive());
        assert!(self.inner.input_view.grab_focus());
        wait.notify_one();
        wait_for(|| has("<b>latest saved reply</b> https://example.invalid/")).await;
        assert!(self.inner.input_view.has_focus());
        assert!(!has("model-only fixture") && !has("not in preview"));
        glib::timeout_future(Duration::from_millis(210)).await;
        shot("saved-history-snapshot-410");
        assert!(
            bar.is_revealed(),
            "reading the snapshot does not recover the stream"
        );
        close();
        wait_for(|| !visible()).await;
        preserve();

        let stale = Arc::new(Notify::new());
        enqueue(Reply::Held(stale.clone(), page(Some("stale A response"))));
        open();
        wait_for(|| request_count() == 2).await;
        let retired = strip.serial.get();
        self.select_history(OTHER);
        self.select_history(STORED);
        wait_for(|| !visible() && strip.serial.get() > retired).await;
        enqueue(Reply::Json(page(Some("only the second A reply"))));
        open();
        wait_for(|| has("only the second A reply")).await;
        stale.notify_one();
        glib::timeout_future(Duration::from_millis(220)).await;
        assert!(has("only the second A reply") && !has("stale A response"));
        assert_eq!(request_count(), 3);
        close();
        wait_for(|| !visible()).await;
        preserve();

        let closed_early = Arc::new(Notify::new());
        enqueue(Reply::Held(
            closed_early.clone(),
            page(Some("closed preview text")),
        ));
        open();
        wait_for(|| request_count() == 4 && visible()).await;
        assert!(strip.close.grab_focus());
        close();
        wait_for(|| !visible()).await;
        closed_early.notify_one();
        glib::timeout_future(Duration::from_millis(170)).await;
        assert!(self.inner.input_view.has_focus() && !visible());
        preserve();

        // A replacement connection at the same endpoint cannot consume
        // an old request, even without changing the displayed saved ID.
        let prior_connection = Arc::new(Notify::new());
        enqueue(Reply::Held(
            prior_connection.clone(),
            page(Some("stale connection text")),
        ));
        open();
        wait_for(|| request_count() == 5).await;
        event(BackendEvent::DesktopApi(api()));
        wait_for(|| !visible()).await;
        prior_connection.notify_one();
        glib::timeout_future(Duration::from_millis(220)).await;
        assert!(!visible() && bar.is_revealed());
        preserve();

        // A transport loss hides the HTTP action until an API for the same
        // proven origin/profile is genuinely usable again. Reopening no RPC.
        event(BackendEvent::ConnectionChanged(
            ConnectionStatus::Disconnected,
        ));
        let offline = || {
            assert!(
                bar.is_revealed(),
                "the loss banner must survive without an API"
            );
            assert_eq!(
                bar.title().as_str(),
                "Связь с чатом потеряна. Для просмотра истории нужно подключение."
            );
            assert!(strip
                .scope
                .borrow()
                .as_ref()
                .is_some_and(|s| s.api.is_none()));
            // The AdwBanner string property may normalize an unset label
            // to empty once set_button_label has assigned a value.
            assert!(bar.button_label().as_deref().is_none_or(str::is_empty));
        };
        offline();
        open();
        event(BackendEvent::ConnectionChanged(ConnectionStatus::Connected));
        offline();
        event(BackendEvent::DesktopApi(real_api.for_profile("foreign")));
        assert!(!bar.is_revealed());
        open();
        assert_eq!(request_count(), 5);
        let foreign_host = {
            let _context = rt.enter();
            Api::new(
                "ws://127.0.0.1:9/api/ws",
                false,
                Some("unrelated-fixture".into()),
                "default",
                rpc.clone(),
            )
            .unwrap()
        };
        event(BackendEvent::DesktopApi(foreign_host));
        assert!(!bar.is_revealed());
        open();
        assert_eq!(request_count(), 5);
        event(BackendEvent::DesktopApi(api()));
        assert!(bar.is_revealed());
        assert_eq!(request_count(), 5);
        for (style, lang, text, action, width) in [
            (
                "classic",
                "en",
                "No saved conversation text to preview.",
                "Refresh saved history",
                1100,
            ),
            (
                "desktop",
                "de",
                "Kein gespeicherter Gesprächstext für die Vorschau.",
                "Gespeicherten Verlauf aktualisieren",
                410,
            ),
        ] {
            {
                let mut s = state.borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            assert_eq!(bar.button_label().as_deref(), Some(action));
            enqueue(Reply::Json(page(None)));
            open();
            wait_for(|| has(text)).await;
            shot(&format!("saved-history-empty-{lang}"));
            close();
            wait_for(|| !visible()).await;
            preserve();
        }
        let mut foreign = page(Some("must not show foreign data"));
        foreign["messages"][0]["session_id"] = json!("foreign-ancestor");
        enqueue(Reply::Json(foreign));
        open();
        wait_for(||has("Hermes hat diesen Chat und das Profil nicht bestätigt. Der Verlauf wurde nicht geöffnet.")).await;
        assert!(!has("must not show foreign data"));
        close();
        wait_for(|| !visible()).await;
        enqueue(Reply::Redirect);
        open();
        wait_for(||has("Der gespeicherte Verlauf konnte nicht geladen werden. Vorschau schließen und erneut versuchen.")).await;
        close();
        wait_for(|| !visible()).await;
        assert_eq!(request_count(), 9);
        assert!(log.lock().unwrap().iter().all(|(m, _)| m == "GET"));
        assert!(replies.lock().unwrap().is_empty());
        preserve();
        for cmd in std::iter::from_fn(|| commands.try_recv().ok()) {
            assert!(matches!(
                cmd,
                UiCommand::FetchCommandsCatalog | UiCommand::FetchModels
            ));
        }

        self.select_history(&before);
        {
            let mut s = state.borrow_mut();
            for sid in [LIVE, OTHER, UNCONFIRMED] {
                s.live_sessions.remove(sid);
            }
            s.desktop_api = previous_api;
            s.config.language = old_lang;
            s.config.appearance.ui_style = old_style;
        }
        self.window.set_default_size(1100, 740);
        self.inner.shell.set_show_sidebar(true);
        self.retranslate();
    }
}
