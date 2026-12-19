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
                    if call.method == "config.set" {
                        records
                            .lock()
                            .unwrap()
                            .push(("preset".into(), call.params.clone()));
                        let _ = call.reply.send(Ok(
                            json!({"key":"reasoning","value":"medium","scope":"session"}),
                        ));
                        continue;
                    }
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
        let scope = Scope::new(&self.state().borrow().config);
        let fixture = crate::config::Config::config_dir().join("live-presets.toml");
        self.state().borrow_mut().model_presets = Library::save(
            &fixture,
            &scope,
            &Choice {
                provider: "two".into(),
                model: "shared".into(),
            },
            crate::config::models::Preset {
                effort: "medium".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .into();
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
        assert_eq!(
            log.lock().unwrap()[2],
            (
                "preset".into(),
                json!({
                    "key":"reasoning","value":"medium","scope":"session","session_id":FIRST,"profile":"default"
                })
            )
        );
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

#[test]
fn link_notice_names_hermes_only_when_the_backend_is_configured() {
    use ConnectionStatus::*;
    assert_eq!(
        model_link_notice(Some(AgentKind::Hermes), &Connecting, Mode::Offline),
        Some(LinkNotice::Connecting),
    );
    for state in [Disconnected, Error("not for display".into())] {
        assert_eq!(
            model_link_notice(Some(AgentKind::Hermes), &state, Mode::Offline),
            Some(LinkNotice::Disconnected),
        );
    }
    for kind in [AgentKind::OpenClaw, AgentKind::Acp] {
        assert_eq!(
            model_link_notice(Some(kind), &Connected, Mode::Unavailable),
            Some(LinkNotice::OtherBackend),
        );
    }
    assert_eq!(
        model_link_notice(Some(AgentKind::Hermes), &Connected, Mode::Unavailable),
        Some(LinkNotice::Unknown),
    );
    assert_eq!(
        model_link_notice(None, &Connecting, Mode::Offline),
        Some(LinkNotice::Unknown)
    );
    assert_eq!(
        model_link_notice(Some(AgentKind::Hermes), &Connected, Mode::Choose),
        None
    );
}

const PUNCTUATED: &str = "DeepSeek/DeepSeek-R1.2:Free_Chat+Next";

#[test]
fn filter_terms_all_match_one_pair_and_remain_literal() {
    let matches = |query: &str, slug, name, model| {
        let lower = query.trim().to_lowercase();
        let terms: Vec<_> = lower.split_whitespace().collect();
        model_contains_terms(model, &terms_missing_from_provider(&terms, slug, name))
    };
    let pair = |query| matches(query, "openrouter", "Open Router", PUNCTUATED);
    for query in [
        "",
        "\t \u{2003}",
        "DeepSeek",
        "Open Router",
        "OpenRouter DeepSeek",
        " DeepSeek\u{00a0}\u{2003}OPENROUTER\t",
        "Router openrouter deepseek",
        "deepseek deepseek",
        "deepseek/deepseek-r1.2:free_chat+next",
        "FREE_CHAT+NEXT OPENROUTER",
    ] {
        assert!(pair(query), "{query:?}");
    }
    for query in [
        "otherprovider deepseek",
        "openrouter/deepseek-r1.2",
        "deepseek/deepseek-r1.2:free-chat+next",
        "deepseek/deepseek-r1.2:free_chat-next",
        "deepseek/r1.2",
        "deepseek unavailable",
    ] {
        assert!(!pair(query), "{query:?}");
    }
    assert!(matches("ПРОВАЙДЕР модель", "ru", "Провайдер", "Модель/v1"));
    assert!(!matches(
        "openrouter deepseek",
        "direct",
        "Direct",
        PUNCTUATED
    ));
    assert!(
        !["deepseek-chat", "qwen-coder"]
            .into_iter()
            .any(|model| matches("deepseek coder", "openrouter", "Open Router", model)),
        "different models cannot supply each other's terms",
    );
}

#[test]
fn passive_caption_uses_only_a_complete_chat_pair_or_a_local_draft_plan() {
    let choice = Choice {
        provider: "two".into(),
        model: "shared".into(),
    };
    let default = DraftModel {
        serial: 1,
        choice: None,
        mode: DraftModelMode::Choose,
    };
    let manual = DraftModel {
        choice: Some(choice.clone()),
        ..default.clone()
    };
    let partial = Choice {
        provider: "".into(),
        model: "shared".into(),
    };
    for (l, live, unknown, planned, unset) in [
        (
            Lang::Ru,
            "В этом чате: two · shared",
            "Текущая модель не подтверждена",
            "two · shared",
            "По умолчанию",
        ),
        (
            Lang::En,
            "Current chat: two · shared",
            "Current model not confirmed",
            "two · shared",
            "Default",
        ),
        (
            Lang::De,
            "In diesem Chat: two · shared",
            "Aktuelles Modell nicht bestätigt",
            "two · shared",
            "Standard",
        ),
    ] {
        assert_eq!(
            selection_readout(l, None, true, Some(&choice)).as_deref(),
            Some(live)
        );
        assert_eq!(
            selection_readout(l, None, true, Some(&partial)).as_deref(),
            Some(unknown)
        );
        assert_eq!(
            selection_readout(l, None, true, None).as_deref(),
            Some(unknown)
        );
        assert!(selection_readout(l, None, false, Some(&choice)).is_none());
        assert_eq!(
            selection_readout(l, Some(&default), false, None).as_deref(),
            Some(unset)
        );
        assert_eq!(
            selection_readout(l, Some(&manual), false, None).as_deref(),
            Some(planned)
        );
    }
}

fn readout_inventory(providers: Value) -> ModelCatalogue {
    ModelCatalogue::Ready(Arc::new(
        model_picker::catalogue(&json!({
            "model":"profile-not-a-session", "provider":"preferred-only", "providers":providers,
        }))
        .unwrap(),
    ))
}

fn check_readout(view: &View, text: &str) {
    assert!(view.selection.is_mapped());
    assert_eq!(view.selection.text().as_str(), text);
    assert_eq!(view.selection.tooltip_text().as_deref(), Some(text));
    assert!(gtk4::test_accessible_has_property(
        &view.selection,
        gtk4::AccessibleProperty::Label
    ));
    assert!(!view.selection.is_selectable() && !view.selection.is_focusable());
    assert!(!view.selection.uses_markup());
    let panel = view.popover.child().unwrap();
    assert_eq!(
        view.search.next_sibling().as_ref(),
        Some(view.selection.upcast_ref())
    );
    assert!(view.selection.is_ancestor(&panel));
}

async fn check_readout_layout(view: &View, width: i32) {
    let panel = view.popover.child().unwrap();
    // Fresh popovers are mapped before the native surface allocates their
    // labels. Check real bounds once both have a settled allocation.
    wait_for(|| {
        panel.width() > 0
            && panel.width() <= width
            && view.selection.compute_bounds(&panel).is_some_and(|bounds| {
                bounds.width() > 0. && bounds.x() + bounds.width() <= panel.width() as f32 + 1.
            })
    })
    .await;
}

async fn readout_layout(mw: &MainWindow, style: &str, locale: &str, width: i32) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.appearance.ui_style = style.into();
        st.config.language = locale.into();
    }
    mw.window.set_default_size(width, 640);
    mw.retranslate();
    wait_for(|| (mw.window.width() - width).abs() <= 8).await;
    settle().await;
}

async fn check_model_link_transitions(mw: &MainWindow, view: &Rc<View>, draft_view: bool) {
    let (connecting, offline, unknown, other) = match mw.lang() {
        Lang::Ru => (
            "Подключаемся к Hermes. Выбор модели пока недоступен.",
            "Нет соединения с Hermes. Проверьте Настройки → Подключение.",
            "Выбор модели пока недоступен на этом подключении.",
            "Этот каталог моделей относится к Hermes.",
        ),
        Lang::En => (
            "Connecting to Hermes. Model selection is not available yet.",
            "No connection to Hermes. Check Settings → Connection.",
            "Model selection is not available on this connection yet.",
            "This model catalogue is for Hermes.",
        ),
        Lang::De => (
            "Verbindung zu Hermes wird aufgebaut. Die Modellwahl ist noch nicht verfügbar.",
            "Keine Verbindung zu Hermes. Prüfe Einstellungen → Verbindung.",
            "Die Modellwahl ist für diese Verbindung noch nicht verfügbar.",
            "Dieser Modellkatalog ist für Hermes.",
        ),
    };
    let (api, original, choice) = {
        let st = mw.state().borrow();
        let (provider, model) = st.chat_model();
        (
            st.desktop_api.clone().unwrap(),
            st.connection.clone(),
            (provider.to_owned(), model.to_owned()),
        )
    };
    let plan = mw.draft_model().map(|draft| draft.choice);
    let query = view.search.text();
    view.search.set_text("shared");
    view.search.emit_by_name::<()>("search-changed", &[]);
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let prior_focus = focus();
    let buffer = mw.inner.input_view.buffer();
    let draft_text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
    let cursor = buffer.cursor_position();
    let change = |state, api, kind| {
        {
            let mut st = mw.state().borrow_mut();
            st.connection = state;
            st.desktop_api = api;
            if let Some(kind) = kind {
                let active = st.config.hermes.active_instance_id.clone();
                st.config
                    .hermes
                    .instances
                    .iter_mut()
                    .find(|i| i.id == active)
                    .unwrap()
                    .kind = kind;
            }
        }
        mw.refresh_model_selector();
    };
    let check = |expected| {
        assert!(view.popover.is_mapped());
        assert!(Rc::ptr_eq(
            view,
            mw.inner.model_picker.view.borrow().as_ref().unwrap()
        ));
        assert!(view.summary.is_visible());
        assert_eq!(view.summary.text(), expected);
        assert_eq!(view.search.text(), "shared");
        assert_eq!(focus(), prior_focus);
        assert_eq!(
            buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
            draft_text
        );
        assert_eq!(buffer.cursor_position(), cursor);
    };
    let rows = || {
        view.rows
            .borrow()
            .iter()
            .map(|(_, row)| row.clone())
            .collect::<Vec<_>>()
    };
    let default = || {
        view.list
            .first_child()
            .is_some_and(|row| row.has_css_class("model-picker-default"))
    };

    change(ConnectionStatus::Connecting, None, None);
    check(connecting);
    let unchanged = rows();
    assert_eq!(unchanged.len(), 3);
    assert!(unchanged.iter().all(|row| !row.is_sensitive()));
    assert_eq!(default(), draft_view);

    change(ConnectionStatus::Disconnected, None, None);
    let panel = view.popover.child().unwrap();
    wait_for(|| {
        panel.width() > 0
            && panel.width() <= mw.window.width()
            && view.summary.compute_bounds(&panel).is_some_and(|bounds| {
                bounds.width() > 0. && bounds.x() + bounds.width() <= panel.width() as f32 + 1.
            })
    })
    .await;
    check(offline);
    assert_eq!(
        rows(),
        unchanged,
        "a passive change of copy does not remount the list"
    );
    assert_eq!(default(), draft_view);

    change(
        ConnectionStatus::Error("private fake error detail".into()),
        None,
        None,
    );
    check(offline);
    assert_eq!(rows(), unchanged);

    change(ConnectionStatus::Connected, None, None);
    check(unknown);
    assert!(rows().iter().all(|row| !row.is_sensitive()));
    assert_eq!(default(), draft_view);
    let mut wrong_profile = api.clone();
    wrong_profile.profile = "synthetic-other".into();
    change(ConnectionStatus::Connected, Some(wrong_profile), None);
    check(unknown);

    change(ConnectionStatus::Connected, None, Some(AgentKind::OpenClaw));
    check(other);

    change(original, Some(api), Some(AgentKind::Hermes));
    assert!(rows().iter().any(|row| row.is_sensitive()));
    {
        let st = mw.state().borrow();
        assert_eq!(st.chat_model(), (choice.0.as_str(), choice.1.as_str()));
    }
    assert_eq!(mw.draft_model().map(|draft| draft.choice), plan);
    assert_eq!(default(), draft_view);
    view.search.set_text(&query);
    view.search.emit_by_name::<()>("search-changed", &[]);
    assert_eq!(focus(), prior_focus);
}

async fn passive_readout(
    mw: &MainWindow,
    commands: &async_channel::Receiver<UiCommand>,
    rpc: &mut tokio::sync::mpsc::Receiver<crate::desktop_api::Rpc>,
) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let picker = &mw.inner.model_picker;
    let view = || picker.view.borrow().clone().unwrap();
    let draft = mw.inner.input_view.buffer();
    let resident = "Keep the local draft unchanged";
    draft.set_text(resident);
    let install = |data| {
        mw.state().borrow_mut().model_catalogue = data;
        mw.refresh_model_selector();
    };
    let search = |q: &str| {
        let v = view();
        v.search.set_text(q);
        v.search.emit_by_name::<()>("search-changed", &[]);
    };
    for (style, locale, width, expected) in [
        ("desktop", "ru", 410, "В этом чате: two · shared"),
        ("classic", "de", 410, "In diesem Chat: two · shared"),
        ("desktop", "en", 1100, "Current chat: two · shared"),
        ("classic", "en", 1100, "Current chat: two · shared"),
    ] {
        readout_layout(mw, style, locale, width).await;
        install(catalog());
        assert!(mw.inner.model_btn.is_mapped());
        mw.inner.model_btn.emit_clicked();
        wait_for(|| {
            picker
                .view
                .borrow()
                .as_ref()
                .is_some_and(|v| v.popover.is_mapped())
        })
        .await;
        settle().await;
        let v = view();
        check_readout(&v, expected);
        check_model_link_transitions(mw, &v, false).await;
        check_readout(&v, expected);
        assert!(v.rows.borrow().iter().any(|(c, w)| {
            c.provider == "two" && c.model == "shared" && w.has_css_class("model-picker-current")
        }));
        assert!(!v.rows.borrow().iter().any(|(c, w)| {
            c.provider == "one" && c.model == "shared" && w.has_css_class("model-picker-current")
        }));
        search("First service");
        assert_eq!(v.search.text(), "First service");
        assert!(v
            .rows
            .borrow()
            .iter()
            .all(|(c, w)| c.provider == "one" && !w.has_css_class("model-picker-current")));
        check_readout(&v, expected);
        search("shared");
        assert_eq!(
            v.rows
                .borrow()
                .iter()
                .map(|(c, _)| c.provider.as_str())
                .collect::<Vec<_>>(),
            ["one", "two", "unavailable"],
        );
        for query in ["SECOND shared", "  SHARED\u{00a0}\u{2003} second\t"] {
            search(query);
            assert_eq!(v.search.text(), query, "search keeps the typed input");
            let rows = v.rows.borrow();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (rows[0].0.provider.as_str(), rows[0].0.model.as_str()),
                ("two", "shared")
            );
            assert!(rows[0].1.has_css_class("model-picker-current"));
        }
        search("another SERVICE");
        {
            let rows = v.rows.borrow();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (rows[0].0.provider.as_str(), rows[0].0.model.as_str()),
                ("one", "another")
            );
            assert!(!rows[0].1.has_css_class("model-picker-current"));
        }
        assert_eq!(mw.state().borrow().chat_model(), ("two", "shared"));
        assert!(picker.pending.borrow().is_none());
        search("no matches in this catalogue");
        assert!(v.rows.borrow().is_empty());
        check_readout(&v, expected);
        install(readout_inventory(json!([])));
        assert!(v.rows.borrow().is_empty());
        check_readout(&v, expected);
        assert!(gtk4::prelude::GtkWindowExt::focus(&mw.window)
            .is_some_and(|focus| focus == *v.search.upcast_ref::<gtk4::Widget>()
                || focus.is_ancestor(&v.search)));
        check_readout_layout(&v, width).await;
        assert!(mw.close_model_popover());
        wait_for(|| picker.view.borrow().is_none()).await;
    }

    // The pinned current pair is still present above an active 140-row cap.
    let top: Vec<_> = (0..142).map(|i| format!("item-{i}")).collect();
    install(readout_inventory(json!([
        {"slug":"many","name":"Many models","authenticated":true,"models":top},
        {"slug":"two","name":"Second service","authenticated":true,"models":["shared"]},
        {"slug":"openrouter","name":"Open Router","authenticated":true,"models":[PUNCTUATED]},
        {"slug":"direct","name":"Direct","authenticated":true,"models":[PUNCTUATED]},
    ])));
    mw.inner.model_btn.emit_clicked();
    wait_for(|| {
        picker
            .view
            .borrow()
            .as_ref()
            .is_some_and(|v| v.selection.is_mapped())
    })
    .await;
    let v = view();
    assert_eq!(v.rows.borrow().len(), 140);
    assert!(v.rows.borrow().iter().all(|(c, _)| c.provider == "many"));
    let ordered = v
        .rows
        .borrow()
        .iter()
        .map(|(c, _)| c.clone())
        .collect::<Vec<_>>();
    check_readout(&v, "Current chat: two · shared");
    assert!(label_in(&v.list, "Narrow your search to see more models."));
    for query in [
        "OPENROUTER deepseek",
        "deepseek/deepseek-r1.2:free_chat+next OPENROUTER",
    ] {
        search(query);
        let rows = v.rows.borrow();
        assert_eq!(rows.len(), 1, "filter runs before the initial 140-row cap");
        assert_eq!(
            (rows[0].0.provider.as_str(), rows[0].0.model.as_str()),
            ("openrouter", PUNCTUATED)
        );
        assert!(!rows[0].1.has_css_class("model-picker-current"));
        assert!(!label_in(&v.list, "Narrow your search to see more models."));
    }
    search("deepseek/deepseek-r1.2:free-chat+next");
    assert!(v.rows.borrow().is_empty() && label_in(&v.list, "No matching models."));
    search("models   MANY");
    assert_eq!(
        v.rows.borrow().iter().map(|(c, _)| c).collect::<Vec<_>>(),
        ordered.iter().collect::<Vec<_>>()
    );
    assert!(label_in(&v.list, "Narrow your search to see more models."));
    check_readout(&v, "Current chat: two · shared");
    assert_eq!(mw.state().borrow().chat_model(), ("two", "shared"));
    assert!(picker.pending.borrow().is_none());
    for (pending, message) in [
        (ModelCatalogue::Loading, "Loading models…"),
        (
            ModelCatalogue::Failed,
            "Could not load the model catalogue.",
        ),
    ] {
        install(pending);
        assert!(v.rows.borrow().is_empty() && label_in(&v.list, message));
        check_readout(&v, "Current chat: two · shared");
    }

    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions.get_mut(FIRST).unwrap().info = json!({
            "desktop_protocol":"hermes-gateway-v1",
            "profile_name":"default",
            "source":"gui",
            "model":"unsafely-unpaired",
        });
    }
    mw.refresh_model_selector();
    check_readout(&v, "Current model not confirmed");
    assert_eq!(
        draft.text(&draft.start_iter(), &draft.end_iter(), false),
        resident
    );

    let model = format!("{} · literal <&>", "雪-UTF8-".repeat(38));
    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions.get_mut(FIRST).unwrap().info = info("two", &model, 4, 2);
    }
    mw.refresh_model_selector();
    settle().await;
    check_readout(&v, &format!("Current chat: two · {model}"));
    check_readout_layout(&v, 1100).await;
    assert!(v.selection.layout().is_ellipsized());
    assert!(v
        .selection
        .tooltip_markup()
        .unwrap()
        .contains("&lt;&amp;&gt;"));

    // A replacement for this session without the original socket proof
    // must not retain an old caption even when its model strings are valid.
    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions.get_mut(FIRST).unwrap().model_connection = None;
    }
    mw.refresh_model_selector();
    check_readout(&v, "Current model not confirmed");
    assert!(mw.close_model_popover());
    wait_for(|| picker.view.borrow().is_none()).await;

    // Model selection here is a local plan for the first send, not a
    // model.mutate or prompt action. Catalogue defaults are never echoed as
    // a known current pair.
    mw.start_local_new_chat();
    draft.set_text("Separate provisional draft");
    install(catalog());
    mw.inner.model_btn.emit_clicked();
    wait_for(|| {
        picker
            .view
            .borrow()
            .as_ref()
            .is_some_and(|v| v.selection.is_mapped())
    })
    .await;
    let v = view();
    check_readout(&v, "Default");
    check_model_link_transitions(mw, &v, true).await;
    check_readout(&v, "Default");
    let choose = v
        .rows
        .borrow()
        .iter()
        .find(|(c, _)| c.provider == "two" && c.model == "shared")
        .map(|(_, row)| row.clone())
        .unwrap();
    assert!(choose.is_sensitive());
    // Editing an alias never selects the model and never sends an RPC.
    let edit = choose
        .next_sibling()
        .unwrap()
        .downcast::<gtk4::Button>()
        .unwrap();
    edit.emit_clicked();
    settle().await;
    let dialog = mw
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    let content = dialog.extra_child().unwrap();
    let mut alias = None;
    let mut fields = Vec::new();
    let mut pin = None;
    let mut save = None;
    let mut widgets = vec![dialog.clone().upcast::<gtk4::Widget>()];
    while let Some(w) = widgets.pop() {
        if let Some(row) = w.downcast_ref::<adw::EntryRow>() {
            alias = Some(row.clone());
        }
        if let Some(row) = w.downcast_ref::<adw::ComboRow>() {
            fields.push(row.clone());
        }
        if let Some(row) = w.downcast_ref::<adw::SwitchRow>() {
            pin = Some(row.clone());
        }
        if let Some(btn) = w
            .downcast_ref::<gtk4::Button>()
            .filter(|b| b.label().as_deref() == Some("Save"))
        {
            save = Some(btn.clone());
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            widgets.push(c);
        }
    }
    assert!(content.is_mapped());
    let alias = alias.unwrap();
    alias.set_text(&"x".repeat(65));
    assert!(!dialog.is_response_enabled("save"));
    alias.set_text("Writer");
    fields[0].set_selected(5);
    fields[1].set_selected(1);
    pin.unwrap().set_active(true);
    settle().await;
    crate::ui::test_support::photograph(mw.window.upcast_ref(), "model-preset");
    save.unwrap().emit_clicked();
    wait_for(|| mw.window.visible_dialog().is_none()).await;
    settle().await;
    let library = Library::load(&Library::path()).unwrap();
    let scope = Scope::new(&mw.state().borrow().config);
    let saved = library.get(&scope, "two", "shared").unwrap();
    assert_eq!(
        (&*saved.alias, &*saved.effort, &*saved.speed),
        ("Writer", "high", "normal")
    );
    assert!(saved.pinned && library.get(&scope, "one", "shared").is_none());
    assert!(mw.draft_model().unwrap().choice.is_none());
    mw.inner.model_btn.emit_clicked();
    wait_for(|| {
        picker
            .view
            .borrow()
            .as_ref()
            .is_some_and(|v| v.selection.is_mapped())
    })
    .await;
    settle().await;
    let v = view();
    photograph(&v.popover, "model-aliases");
    assert_eq!(v.rows.borrow()[0].0.provider, "two");
    search("WRit second shared");
    assert_eq!(v.rows.borrow().len(), 1);
    let choose = v.rows.borrow()[0].1.clone();
    assert!(label_in(&choose, "Writer"));
    choose.emit_clicked();
    assert_eq!(mw.inner.model_lbl.text(), "Writer");
    assert_eq!(mw.inner.status.model_label.text(), "Writer");
    assert!(mw
        .inner
        .model_btn
        .tooltip_text()
        .unwrap()
        .contains("two · shared"));
    check_readout(&v, "two · shared");
    search("no matching draft model");
    assert!(v.rows.borrow().is_empty());
    assert!(v
        .list
        .first_child()
        .is_some_and(|row| row.has_css_class("model-picker-default")));
    check_readout(&v, "two · shared");
    assert_eq!(
        draft.text(&draft.start_iter(), &draft.end_iter(), false),
        "Separate provisional draft"
    );
    assert!(
        rpc.try_recv().is_err() && commands.try_recv().is_err(),
        "display and a local plan never call the gateway"
    );
    assert!(mw.close_model_popover());
    wait_for(|| picker.view.borrow().is_none()).await;
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh env GTK_A11Y=test"]
fn model_picker_selection_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.passive-model-readout")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let cfg = crate::config::Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut requests) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(8);
    let api = {
        let _entered = rt.enter();
        // Port zero is an in-memory proof fixture, not a reachable network service.
        Api::new(
            "ws://127.0.0.1:0/api/ws",
            false,
            Some("fixture-only".into()),
            "default",
            rpc,
        )
        .unwrap()
        .pin_first_route(&cfg)
    };
    assert!(api.note_gateway_ready(true));
    let mut st = AppState::new(cfg);
    st.connection = ConnectionStatus::Connected;
    st.current_model = "profile-not-a-session".into();
    st.current_provider = "preferred-only".into();
    st.live_sessions.insert(
        FIRST.into(),
        crate::state::SessionState {
            live_id: FIRST.into(),
            stored_id: FIRST.into(),
            model_connection: Some(api.model_connection_proof()),
            info: info("two", "shared", 4, 2),
            execution_generation: 2,
            ..Default::default()
        },
    );
    st.main_session_id = Some(FIRST.into());
    st.desktop_api = Some(api);

    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(st)), tx);
    mw.window.set_default_size(410, 640);
    mw.present();
    glib::MainContext::default().block_on(async {
        settle().await;
        passive_readout(&mw, &commands, &mut requests).await;
    });
}
