use super::*;
use crate::{protocol::model_picker, state::BackendEvent};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

const FIRST: &str = "model-fixture %20";
const OTHER: &str = "other-fixture";

type Queue = Arc<Mutex<VecDeque<Reply>>>;
type Log = Arc<Mutex<Vec<(String, Value)>>>;

enum Reply {
    Immediate(Value),
    Held(Arc<Notify>, Value),
}

async fn answer(queue: &Queue) -> Value {
    let next = queue
        .lock()
        .unwrap()
        .pop_front()
        .expect("only explicit picker requests");
    match next {
        Reply::Immediate(value) => value,
        Reply::Held(gate, value) => {
            gate.notified().await;
            value
        }
    }
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(220)).await;
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..110 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(20)).await;
    }
    assert!(condition());
}

fn page(rev: u64, gen: u64) -> Value {
    json!({"session_id":FIRST,"exists":true,"runtime_revision":rev,"runtime_generation":gen})
}

fn info(provider: &str, model: &str, revision: u64, generation: u64) -> Value {
    json!({"desktop_protocol":"hermes-gateway-v1","profile_name":"default","source":"gui",
           "provider":provider,"model":model,"revision":revision,"execution_generation":generation})
}

fn catalog() -> ModelCatalogue {
    ModelCatalogue::Ready(Arc::new(model_picker::catalogue(&json!({
        "model":"profile default, not this chat","provider":"provider-default",
        "providers":[
          {"slug":"one","name":"First service","authenticated":true,"models":["shared","another"]},
          {"slug":"two","name":"Second service","authenticated":true,"models":["shared","latest"]},
          {"slug":"unavailable","name":"Unconfigured","authenticated":false,"models":["shared"]},
          {"slug":"unknown","name":"Older entry","models":["old-entry"]}
        ]
    })).unwrap()))
}

fn photograph(popover: &gtk4::Popover, name: &str) {
    let Some(dir) = std::env::var_os("CADUCEUS_QA_SHOTS") else {
        return;
    };
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(popover)).snapshot(
        &snapshot,
        f64::from(popover.width()),
        f64::from(popover.height()),
    );
    // Wayland popovers own their own surface, not the parent window's
    // GtkWidgetPaintable; snapshot the popup rather than assuming a parent frame.
    if let (Some(node), Some(renderer)) = (snapshot.to_node(), popover.renderer()) {
        renderer
            .render_texture(&node, None)
            .save_to_png(std::path::PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
}

fn label_in(parent: &impl IsA<gtk4::Widget>, expected: &str) -> bool {
    let mut child = parent.first_child();
    while let Some(w) = child {
        if w.downcast_ref::<gtk4::Label>()
            .is_some_and(|l| l.text() == expected)
            || label_in(&w, expected)
        {
            return true;
        }
        child = w.next_sibling();
    }
    false
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_model_picker(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let http: Queue = Default::default();
        let ws: Queue = Default::default();
        let log: Log = Default::default();
        let (addr, rpc) = rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (tx, mut rx) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
            let records = log.clone();
            let replies = ws.clone();
            tokio::spawn(async move {
                while let Some(call) = rx.recv().await {
                    assert_eq!(call.method, "session.mutate");
                    records
                        .lock()
                        .unwrap()
                        .push(("mutation".into(), call.params.clone()));
                    let replies = replies.clone();
                    tokio::spawn(async move {
                        let _ = call.reply.send(Ok(answer(&replies).await));
                    });
                }
            });
            let records = log.clone();
            let replies = http.clone();
            let server = axum::Router::new().fallback(move |r: axum::extract::Request| {
                let records = records.clone();
                let replies = replies.clone();
                async move {
                    assert_eq!(r.headers()["X-Hermes-Session-Token"], "synthetic-model");
                    assert_eq!(r.method(), "GET");
                    assert_eq!(
                        r.uri().to_string(),
                        "/api/sessions/model%2Dfixture%20%2520/mutation-snapshot?profile=default"
                    );
                    records
                        .lock()
                        .unwrap()
                        .push(("snapshot".into(), json!(r.uri().to_string())));
                    axum::Json(answer(&replies).await)
                }
            });
            tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
            (addr, tx)
        });
        let connect_api = || {
            let _context = rt.enter();
            Api::new(
                &format!("ws://{addr}/api/ws"),
                false,
                Some("synthetic-model".into()),
                "default",
                rpc.clone(),
            )
            .unwrap()
        };
        let api = connect_api();
        let saved_config = self.state().borrow().config.clone();
        let backup = {
            let mut s = self.state().borrow_mut();
            let mut fixture = AppState::new(saved_config.clone());
            fixture.config.appearance.ui_style = "desktop".into();
            fixture.config.language = "ru".into();
            fixture.connection = ConnectionStatus::Connected;
            fixture.main_session_id = Some(FIRST.into());
            for (id, provider, model) in [
                (FIRST, "one", "shared"),
                (OTHER, "other-owned", "other model"),
            ] {
                fixture.live_sessions.insert(
                    id.into(),
                    crate::state::SessionState {
                        live_id: id.into(),
                        stored_id: id.into(),
                        execution_generation: 2,
                        model_connection: Some(api.model_connection_proof()),
                        info: info(provider, model, 4, 2),
                        ..Default::default()
                    },
                );
            }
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
        self.inner.input_view.buffer().set_text("resident draft");
        self.inner
            .pending_attachments
            .borrow_mut()
            .push(crate::state::Attachment {
                name: "picker-fixture.txt".into(),
                mime: "text/plain".into(),
                base64_data: "dGVzdA==".into(),
                id: "model-attachment".into(),
                raw_bytes: Vec::new(),
                is_image: false,
            });
        self.refresh_attachments_strip();
        self.update_send_button(false);
        event(BackendEvent::DesktopApi(api.clone()));
        let install = |state| {
            event(BackendEvent::ModelCatalogue {
                owner: Some(api.clone()),
                state,
            })
        };
        while commands.try_recv().is_ok() {}
        settle().await;

        let picker = &self.inner.model_picker;
        let view = || picker.view.borrow().clone().expect("native picker open");
        let matches = |s| label_in(&view().list, s);
        let selected = |m: &str, p: &str| {
            let s = self.state().borrow();
            assert_eq!(s.chat_model(), (p, m));
            assert_eq!(self.inner.model_lbl.label(), m);
        };
        let preserve = || {
            let b = self.inner.input_view.buffer();
            assert_eq!(
                b.text(&b.start_iter(), &b.end_iter(), false),
                "resident draft"
            );
            assert_eq!(
                self.inner.pending_attachments.borrow()[0].name,
                "picker-fixture.txt"
            );
            assert!(commands.try_recv().is_err());
        };
        let nth = |provider: &str, model: &str| {
            view()
                .rows
                .borrow()
                .iter()
                .find(|(c, _)| c.provider == provider && c.model == model)
                .unwrap()
                .1
                .clone()
        };
        let counts = || {
            let l = log.lock().unwrap();
            (
                l.iter().filter(|(k, _)| k == "snapshot").count(),
                l.iter().filter(|(k, _)| k == "mutation").count(),
            )
        };

        self.inner.model_btn.emit_clicked();
        wait_for(|| matches("Загружаю модели…")).await;
        view().search.set_text("shArEd");
        assert_eq!(counts(), (0, 0));
        event(BackendEvent::ModelCatalogue {
            owner: Some(api.for_profile("foreign")),
            state: ModelCatalogue::Failed,
        });
        assert!(matches("Загружаю модели…"));
        install(catalog());
        wait_for(|| view().rows.borrow().len() == 3 && view().popover.is_mapped()).await;
        assert_eq!(view().search.text(), "shArEd");
        let search_focused = || {
            let search = &view().search;
            gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w == *search.upcast_ref::<gtk4::Widget>() || w.is_ancestor(search))
                || search.focus_child().is_some_and(|child| child.has_focus())
        };
        settle().await;
        assert!(
            search_focused(),
            "expected the existing SearchEntry to own focus; GTK has {:?}, modal={:?}, left={}, right={}",
            gtk4::prelude::GtkWindowExt::focus(&self.window).map(|w| w.type_().name()),
            self.window.visible_dialog().map(|d| d.type_().name()),
            self.inner.shell.shows_sidebar(),
            self.inner.chat_split.shows_sidebar()
        );
        assert!(nth("one", "shared").has_css_class("model-picker-current"));
        assert!(!nth("two", "shared").has_css_class("model-picker-current"));
        assert!(!nth("unavailable", "shared").is_sensitive());
        assert!(nth("two", "shared").is_sensitive());
        assert!(view().popover.width() <= 410);
        assert!(view().search.is_mapped());
        photograph(&view().popover, "model-popup-410");

        view().search.set_text("nothing here");
        wait_for(|| matches("Модели не найдены.")).await;
        install(ModelCatalogue::Ready(Arc::new(
            model_picker::catalogue(&json!({"providers":[]})).unwrap(),
        )));
        wait_for(|| matches("В каталоге нет моделей.")).await;
        install(ModelCatalogue::Failed);
        wait_for(|| matches("Не удалось загрузить каталог моделей.")).await;
        install(catalog());
        view().search.set_text("shared");
        wait_for(|| view().rows.borrow().len() == 3).await;
        selected("shared", "one");
        assert_eq!(counts(), (0, 0));

        let hold = Arc::new(Notify::new());
        http.lock().unwrap().push_back(Reply::Immediate(page(4, 2)));
        ws.lock().unwrap().push_back(Reply::Held(hold.clone(),json!({
            "session_id":FIRST,"operation":"model","model":"shared","provider":"two","revision":5,"execution_generation":3
        })));
        let row = nth("two", "shared");
        assert!(row.grab_focus());
        row.emit_clicked();
        row.emit_clicked();
        wait_for(|| counts() == (1, 1)).await;
        assert!(!self.inner.send_btn.is_sensitive());
        self.send_or_stop();
        preserve();
        selected("shared", "one");
        // Upstream publishes session.info before replying to session.mutate.
        event(BackendEvent::SessionInfo {
            session_id: FIRST.into(),
            data: info("two", "shared", 5, 3),
        });
        selected("shared", "one");
        hold.notify_one();
        wait_for(|| !self.model_pick_pending()).await;
        selected("shared", "two");
        assert!(nth("two", "shared").has_css_class("model-picker-current"));
        assert!(self.inner.send_btn.is_sensitive());
        let outbound = log.lock().unwrap()[1].1.clone();
        assert_eq!(outbound["session_id"], FIRST);
        assert_eq!(outbound["profile"], "default");
        assert_eq!(outbound["expected_generation"], 2);
        assert_eq!(outbound["expected_revision"], 4);
        assert_eq!(outbound["operation"], "model");
        assert_eq!(
            outbound["payload"],
            json!({"model":"shared","provider":"two"})
        );
        assert!(uuid::Uuid::parse_str(outbound["request_id"].as_str().unwrap()).is_ok());

        let candidate = |label: &str| view().search.set_text(label);
        candidate("another");
        wait_for(|| view().rows.borrow().len() == 1).await;
        http.lock().unwrap().push_back(Reply::Immediate(page(5, 3)));
        ws.lock().unwrap().push_back(Reply::Immediate(json!({
            "session_id":FIRST,"operation":"model","status":"confirmation_required","confirm":"private synthetic token"
        })));
        nth("one", "another").emit_clicked();
        wait_for(|| {
            view()
                .summary
                .text()
                .starts_with("Hermes требует отдельного подтверждения")
        })
        .await;
        selected("shared", "two");
        assert_eq!(counts(), (2, 2));
        let foreign = Arc::new(Notify::new());
        http.lock()
            .unwrap()
            .push_back(Reply::Held(foreign.clone(), page(5, 3)));
        nth("one", "another").emit_clicked();
        wait_for(|| counts() == (3, 2)).await;
        let switch = |id: &str| {
            self.state().borrow_mut().main_session_id = Some(id.into());
            self.refresh_chat();
        };
        switch(OTHER);
        selected("other model", "other-owned");
        row.emit_clicked();
        switch(FIRST);
        selected("shared", "two");
        foreign.notify_one();
        settle().await;
        assert_eq!(counts(), (3, 2));
        preserve();

        let stale_rpc = Arc::new(Notify::new());
        http.lock().unwrap().push_back(Reply::Immediate(page(5, 3)));
        ws.lock().unwrap().push_back(Reply::Held(stale_rpc.clone(),json!({
            "session_id":FIRST,"operation":"model","model":"another","provider":"one","revision":6,"execution_generation":4
        })));
        nth("one", "another").emit_clicked();
        wait_for(|| counts() == (4, 3)).await;
        switch(OTHER);
        switch(FIRST);
        stale_rpc.notify_one();
        settle().await;
        selected("shared", "two");
        assert_eq!(counts(), (4, 3));
        preserve();

        let focused = nth("one", "another");
        assert!(focused.grab_focus());
        assert!(self.close_model_popover());
        wait_for(|| picker.view.borrow().is_none()).await;
        assert!(self.inner.input_view.has_focus() || self.inner.model_btn.has_focus());
        for (style, lang, width, query, empty) in [
            ("classic", "en", 1100, "shared", "No matching models."),
            ("desktop", "de", 410, "shared", "Keine passenden Modelle."),
        ] {
            self.window.set_default_size(width, 640);
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.retranslate();
            settle().await;
            // The common composer button is visible in both shells;
            // the alternate status-bar anchor is hidden in Classic.
            assert!(self.inner.model_btn.is_mapped());
            self.inner.model_btn.emit_clicked();
            wait_for(|| view().popover.is_mapped()).await;
            candidate(query);
            wait_for(|| view().rows.borrow().len() == 3).await;
            assert!(nth("two", "shared").has_css_class("model-picker-current"));
            candidate("no matches");
            wait_for(|| matches(empty)).await;
            photograph(&view().popover, &format!("model-popup-{lang}"));
            assert!(self.close_model_popover(), "expected visible {style} popup");
            wait_for(|| picker.view.borrow().is_none()).await;
        }
        // Fresh chats have no saved history marker; replacing the socket
        // does not reuse their previous API's model authority.
        let replacement = connect_api();
        assert!(self.state().borrow().live_sessions[FIRST]
            .saved_identity
            .is_none());
        event(BackendEvent::DesktopApi(replacement.clone()));
        event(BackendEvent::ModelCatalogue {
            owner: Some(replacement),
            state: catalog(),
        });
        self.inner.model_btn.emit_clicked();
        wait_for(|| view().popover.is_mapped()).await;
        candidate("another");
        wait_for(|| view().rows.borrow().len() == 1).await;
        assert!(!nth("one", "another").is_sensitive());
        nth("one", "another").emit_clicked();
        assert_eq!(counts(), (4, 3));
        assert!(self.close_model_popover());
        wait_for(|| picker.view.borrow().is_none()).await;
        event(BackendEvent::DesktopApi(api.clone()));
        install(catalog());

        // No success inferred from an unstamped legacy or disconnected session.
        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(FIRST)
            .unwrap()
            .info["desktop_protocol"] = json!("legacy");
        self.refresh_chat();
        self.inner.model_btn.emit_clicked();
        wait_for(|| view().popover.is_mapped()).await;
        candidate("another");
        wait_for(|| view().rows.borrow().len() == 1).await;
        assert!(!nth("one", "another").is_sensitive());
        nth("one", "another").emit_clicked();
        assert_eq!(counts(), (4, 3));
        self.close_model_popover();
        wait_for(|| picker.view.borrow().is_none()).await;
        preserve();
        assert!(http.lock().unwrap().is_empty() && ws.lock().unwrap().is_empty());

        *self.state().borrow_mut() = backup;
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.window.set_default_size(1100, 740);
        self.retranslate();
        // Runtime drops on this GLib thread after scoped tasks have returned.
        rt.shutdown_background();
    }
}
