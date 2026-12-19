use super::*;
use crate::{
    desktop_api::Api,
    state::{BackendEvent, SessionState},
};
use gtk4::glib::translate::IntoGlib;
use serde_json::json;
use std::time::Duration;

fn realistic_page(mut page: serde_json::Value) -> serde_json::Value {
    for row in page["sessions"].as_array_mut().unwrap() {
        let default = row["profile"].as_str() == Some("default");
        row["is_default_profile"] = json!(default);
        if row.get("archived").is_none() {
            row["archived"] = json!(false);
        }
    }
    page
}

#[test]
fn exact_inventory_scope_omits_foreign_stale_and_unverifiable_pages() {
    let owned = realistic_page(json!({"offset":0,"limit":100,
        "sessions":[{"id":"one","profile":"default"}],"storage":{}}));
    assert!(proven_page(&owned, "default"));
    let mut with_pins = owned.clone();
    with_pins["sessions"] = json!(vec![
        json!({"id":"later-pin","profile":"default","is_default_profile":true,"archived":false,"pinned":true});
        PAGE + 1
    ]);
    assert!(
        proven_page(&with_pins, "default"),
        "REST back-fills proven pins beyond LIMIT"
    );
    assert!(!proven_page(&owned, "foreign"));
    for (field, wrong) in [
        ("offset", json!(1)),
        ("limit", json!(50)),
        ("storage", json!({"default":"corrupt"})),
        ("ok", json!(false)),
        ("profile", json!("foreign")),
        ("sessions", json!([{"id":"one"}])),
        ("sessions", json!([{"id":"one","profile":null}])),
        (
            "sessions",
            json!([{"id":"one","profile":"default"},{"id":"two","profile":"foreign"}]),
        ),
        (
            "sessions",
            json!(vec![json!({"id":"one","profile":"default"}); ROW_CAP + 1]),
        ),
    ] {
        let mut bad = owned.clone();
        bad[field] = wrong;
        assert!(!proven_page(&bad, "default"), "{field}");
    }
    for (field, wrong) in [
        ("is_default_profile", json!(false)),
        ("is_default_profile", json!("true")),
        ("profile_name", json!("foreign")),
        ("archived", json!("true")),
    ] {
        let mut bad = owned.clone();
        bad["sessions"][0][field] = wrong;
        assert!(!proven_page(&bad, "default"), "{field}");
    }
    assert!(proven_page(
        &json!({"offset":0,"limit":100,"sessions":[]}),
        "default"
    ));
}

#[test]
fn held_keys_cancel_without_accepting_unmatched_releases() {
    let mods = gdk::ModifierType::empty();
    let mut keys = KeyHold::default();
    assert_eq!(
        keys.press(gdk::Key::Return, 36, mods),
        Some(glib::Propagation::Proceed)
    );
    assert!(keys.consume_arm());
    assert_eq!(
        keys.press(gdk::Key::Return, 36, mods),
        Some(glib::Propagation::Stop)
    );
    assert!(!keys.consume_arm());
    assert_eq!(
        keys.press(gdk::Key::Escape, 9, mods),
        Some(glib::Propagation::Stop)
    );
    assert_eq!(keys.release(gdk::Key::Escape, 9), None);
    assert_eq!(keys.release(gdk::Key::KP_Enter, 104), None);
    assert!(keys.held());
    assert_eq!(keys.release(gdk::Key::Return, 36), Some(true));
    assert!(!keys.held());

    assert_eq!(
        keys.press(gdk::Key::Return, 36, mods),
        Some(glib::Propagation::Proceed)
    );
    assert_eq!(
        keys.press(gdk::Key::KP_Enter, 104, mods),
        Some(glib::Propagation::Stop)
    );
    assert!(keys.defer_close());
    assert_eq!(keys.release(gdk::Key::Return, 36), None);
    assert!(keys.held());
    assert_eq!(keys.release(gdk::Key::KP_Enter, 104), Some(true));
    assert!(!keys.held());
}

#[test]
fn local_display_groups_order_title_only_eligibility_and_no_ambiguous_identity() {
    let row = |id: &str, title: &str, source: &str| SessionSummary {
        stored_id: id.into(),
        title: title.into(),
        source: source.into(),
        preview: format!("not a search index for {id}"),
        message_count: 2,
        ..Default::default()
    };
    let mut archived = row("archived", "Archived private", "gui");
    archived.archived = true;
    let options = candidates(
        &[
            row("recent", "Überblick", "gui"),
            row("pinned", "Überblick", "gui"),
            row("messaging", "Überblick", "telegram"),
            row("faux-clone", "Überblick", "gui"),
            row("cron", "Background run", "cron"),
            row("dup", "Wrong first", "gui"),
            row("dup", "Wrong second", "gui"),
            row(".", "Invalid id", "gui"),
            row(" padded", "Whitespace in raw id", "gui"),
            archived,
            SessionSummary {
                stored_id: "empty".into(),
                ..Default::default()
            },
        ],
        Some(&vec!["pinned".into()]),
        Some("empty"),
        Lang::En,
    );
    assert_eq!(
        options.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        ["pinned", "messaging", "recent", "faux-clone", "empty"]
    );
    assert_eq!(options[0].details, "Pinned");
    assert_eq!(options[1].details, "Messaging");
    assert_eq!(options[2].details, "Recent · #1");
    assert_eq!(options[3].details, "Recent · #2");
    assert!(options[4].details.contains("Current chat"));
    assert!(chat_find::fold("Übersicht Straße")
        .contains(chat_find::fold("U\u{308}BERSICHT STRASSE").as_str()));
    assert_eq!(
        display_title("private\0\nlabel", Lang::En),
        "private  label"
    );
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(210)).await;
}

async fn wait_for(why: &str, condition: impl Fn() -> bool) {
    for _ in 0..95 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(condition(), "{why}");
}

fn test_key(v: &View, phase: gtk4::PropagationPhase) -> gtk4::EventControllerKey {
    let controllers = v.dialog.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|i| {
            controllers
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
        })
        .find(|k| {
            k.propagation_phase() == phase
                && k.name()
                    .as_deref()
                    .is_some_and(|s| s.starts_with("quick-chat-"))
        })
        .unwrap()
}

fn press(keys: &gtk4::EventControllerKey, k: gdk::Key, code: u32) -> bool {
    keys.emit_by_name::<bool>(
        "key-pressed",
        &[&k.into_glib(), &code, &gdk::ModifierType::empty()],
    )
}
fn release(keys: &gtk4::EventControllerKey, k: gdk::Key, code: u32) {
    keys.emit_by_name::<()>(
        "key-released",
        &[&k.into_glib(), &code, &gdk::ModifierType::empty()],
    );
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_quick_switch(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
    ) {
        use std::sync::{Arc, Mutex};
        use tokio::sync::Notify;
        const A: &str = "quick-fixture-a";
        const B: &str = "quick-fixture-b";
        const C: &str = "quick-fixture-c";
        let hits = Arc::new(Mutex::new(Vec::new()));
        let delayed = Arc::new(Mutex::new(None::<Arc<Notify>>));
        let page = Arc::new(Mutex::new(realistic_page(
            json!({"offset":0,"limit":100,"storage":{},"sessions":[
                {"id": A,"title":"Закреплённая тема","pinned":true,"profile":"default","message_count":3},
                {"id": B,"title":"Übersicht Straße","source":"telegram","profile":"default","message_count":2},
                {"id": C,"profile":"default","message_count":2},
                {"id":"archived-secret","title":"Archived fixture","archived":true,"profile":"default","message_count":3},
                {"id":"blank-fixture","profile":"default"},
                {"id":"duplicate","title":"Ambiguous A","profile":"default"},
                {"id":"duplicate","title":"Ambiguous B","profile":"default"}
            ]}),
        )));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let url = rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let reports = hits.clone();
            let replies = page.clone();
            let holds = delayed.clone();
            let app = axum::Router::new().fallback(move |r: axum::extract::Request| {
                let reports = reports.clone();
                let replies = replies.clone();
                let holds = holds.clone();
                async move {
                    reports
                        .lock()
                        .unwrap()
                        .push((r.method().to_string(), r.uri().to_string()));
                    let packet = replies.lock().unwrap().clone();
                    let hold = holds.lock().unwrap().take();
                    if let Some(wait) = hold {
                        wait.notified().await;
                    }
                    axum::Json(packet)
                }
            });
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            format!("ws://{addr}/api/ws")
        });
        let (rpc, mut no_calls) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
        let fixture_api = |cfg: &crate::config::Config| {
            let _context = rt.enter();
            Api::new(
                &url,
                false,
                Some("private-quick".into()),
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
            mock.connection = ConnectionStatus::Connected;
            let api = fixture_api(&mock.config);
            mock.desktop_api = Some(api.clone());
            mock.main_session_id = Some(A.into());
            for id in [A, B] {
                mock.live_sessions.insert(
                    id.into(),
                    SessionState {
                        live_id: id.into(),
                        stored_id: id.into(),
                        title: id.into(),
                        model_connection: Some(api.model_connection_proof()),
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
        let view = || self.inner.quick_switch.view.borrow().clone().unwrap();
        let is_closed = || self.inner.quick_switch.view.borrow().is_none();
        let count = || hits.lock().unwrap().len();
        let buf = self.inner.input_view.buffer();
        let draft = || {
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };
        let editors = || {
            (
                draft(),
                buf.cursor_position(),
                buf.selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
                self.inner
                    .pending_attachments
                    .borrow()
                    .iter()
                    .map(|a| a.id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        buf.set_text("private draft for A");
        self.inner.pending_attachments.replace(vec![Attachment {
            id: "quick-original-file".into(),
            name: "fixture.txt".into(),
            mime: "text/plain".into(),
            base64_data: String::new(),
            raw_bytes: vec![],
            is_image: false,
        }]);
        self.refresh_attachments_strip();
        assert!(self.inner.input_view.grab_focus());
        buf.select_range(&buf.iter_at_offset(7), &buf.iter_at_offset(2));
        let before = editors();

        // Missing/untagged data is not an authoritative empty list. Opening
        // and filtering while unavailable do not start a dashboard read.
        assert!(self.open_quick_switch(None));
        let quick = view();
        wait_for("the private native picker is visible and focused", || {
            quick.dialog.is_mapped()
                && gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|f| {
                    f.is_ancestor(&quick.search) || f == *quick.search.upcast_ref::<gtk4::Widget>()
                })
        })
        .await;
        assert!(quick.empty.text().contains("недоступен"));
        assert_eq!(
            editors(),
            before,
            "opening with an empty query preserves the editor"
        );
        quick.search.set_text("u\u{308}BERSICHT STRASSE");
        settle().await;
        assert_eq!(count(), 0);
        assert!(commands.try_recv().is_err());
        assert!(quick.rows.borrow().is_empty());

        // Simulate the app's *existing* background sidebar read with a real
        // private response. It fills the already-open picker with same query.
        self.reload_history();
        wait_for("the current named/owned inventory arrives", || {
            quick.rows.borrow().len() == 1
        })
        .await;
        assert_eq!(quick.search.text(), "u\u{308}BERSICHT STRASSE");
        assert_eq!(quick.selected().as_deref(), Some(B));
        let keys = test_key(&quick, gtk4::PropagationPhase::Capture);
        press(&keys, gdk::Key::Return, 36);
        quick.search.emit_by_name::<()>("activate", &[]);
        quick.search.set_text("Закреплённая");
        assert!(press(&keys, gdk::Key::Return, 36));
        quick.search.emit_by_name::<()>("activate", &[]);
        release(&keys, gdk::Key::Return, 36);
        assert!(
            !is_closed(),
            "a held key must not rearm on a newly typed query"
        );
        assert_eq!(self.active_id().as_deref(), Some(A));
        assert!(commands.try_recv().is_err());
        let (_, v) = hits.lock().unwrap()[0].clone();
        assert!(v.contains("limit=100") && v.contains("profile=default"));
        assert_eq!(editors(), before);
        quick.search.set_text("quick-fixture-b");
        assert!(quick.rows.borrow().is_empty());
        assert!(quick.empty.text().contains("Нет совпадений"));
        quick.search.set_text("");
        assert_eq!(quick.rows.borrow().len(), 3);
        assert!(quick.selected().is_none());
        let keys = test_key(&quick, gtk4::PropagationPhase::Capture);
        press(&keys, gdk::Key::Return, 36);
        quick.search.emit_by_name::<()>("activate", &[]);
        release(&keys, gdk::Key::Return, 36);
        assert!(!is_closed(), "blank Return cannot implicitly pick a chat");
        assert!(commands.try_recv().is_err());
        let arrows = test_key(&quick, gtk4::PropagationPhase::Bubble);
        assert!(press(&arrows, gdk::Key::Down, 116));
        assert_eq!(quick.selected().as_deref(), Some(A));

        // A pressed Return is not a promise to pick an earlier highlight.
        // If a real row selection changes (even A → C → A), require a new key.
        let (first, last) = {
            let rows = quick.rows.borrow();
            (
                rows.first().unwrap().0.clone(),
                rows.last().unwrap().0.clone(),
            )
        };
        press(&keys, gdk::Key::Return, 36);
        quick.search.emit_by_name::<()>("activate", &[]);
        quick.list.select_row(Some(&last));
        quick.list.emit_by_name::<()>("row-activated", &[&last]);
        quick.list.select_row(Some(&first));
        release(&keys, gdk::Key::Return, 36);
        assert!(!is_closed());
        assert_eq!(quick.selected().as_deref(), Some(A));
        assert!(commands.try_recv().is_err());

        // Refocusing the same picker is single-instance. Current selection
        // closes on key release, with no draft, network or history mutation.
        assert!(self.open_quick_switch(None));
        assert!(Rc::ptr_eq(&view(), &quick));
        for i in 0..3 {
            assert_eq!(press(&keys, gdk::Key::Return, 36), i > 0);
            quick.search.emit_by_name::<()>("activate", &[]);
            assert!(!is_closed());
        }
        release(&keys, gdk::Key::Return, 36);
        wait_for("current chat selection dismisses on release", &is_closed).await;
        assert_eq!(editors(), before);
        assert_eq!(self.active_id().as_deref(), Some(A));
        assert_eq!(count(), 1);
        assert!(commands.try_recv().is_err());

        for (style, lang, width, heading) in [
            ("desktop", "ru", 410, "Перейти к чату"),
            ("classic", "en", 1100, "Go to chat"),
            ("classic", "de", 410, "Zu einem Chat wechseln"),
            ("desktop", "de", 1100, "Zu einem Chat wechseln"),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert!(self.open_quick_switch(None));
            let q = view();
            wait_for("mapped localized picker", || q.dialog.is_mapped()).await;
            assert_eq!(q.dialog.title().as_str(), heading);
            wait_for(
                "the localized search is allocated inside the native dialog",
                || {
                    q.search.compute_bounds(&self.window).is_some_and(|area| {
                        area.width() > 0.
                            && area.x() >= 0.
                            && area.x() + area.width() <= self.window.width() as f32
                    })
                },
            )
            .await;
            assert!(self.window.width() <= width + 8);
            let keys = test_key(&q, gtk4::PropagationPhase::Capture);
            assert!(press(&keys, gdk::Key::Escape, 9));
            assert!(
                !is_closed(),
                "held Escape must not propagate into the active composer"
            );
            release(&keys, gdk::Key::Escape, 9);
            wait_for("Escape restores the same window", &is_closed).await;
            assert_eq!(editors(), before);
            assert!(commands.try_recv().is_err());
        }
        assert_eq!(count(), 1);

        // Going through the existing Ctrl+K palette uses one native chooser.
        // Held Return cannot cross the modal handoff or commit a default row.
        fn entry_under(w: &gtk4::Widget) -> Option<gtk4::SearchEntry> {
            if let Some(e) = w.downcast_ref::<gtk4::SearchEntry>() {
                return Some(e.clone());
            }
            let mut child = w.first_child();
            while let Some(w) = child {
                if let Some(e) = entry_under(&w) {
                    return Some(e);
                }
                child = w.next_sibling();
            }
            None
        }
        self.open_command_palette();
        settle().await;
        let palette = gtk4::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk4::Window>().ok())
            .find(|w| {
                w.transient_for().as_ref() == Some(self.window.upcast_ref())
                    && w.title().as_deref() == Some(tr(self.lang(), "command_palette"))
            })
            .expect("existing Ctrl+K palette");
        let entry = entry_under(palette.upcast_ref()).unwrap();
        let controllers = palette.observe_controllers();
        let keys = (0..controllers.n_items())
            .filter_map(|i| {
                controllers
                    .item(i)
                    .and_downcast::<gtk4::EventControllerKey>()
            })
            .find(|k| k.name().as_deref() == Some("quick-chat-palette-keys"))
            .unwrap();
        entry.set_text(title(self.lang()));
        settle().await;
        for i in 0..3 {
            assert_eq!(press(&keys, gdk::Key::Return, 36), i > 0);
            entry.emit_by_name::<()>("activate", &[]);
            assert!(is_closed() && palette.is_mapped());
        }
        release(&keys, gdk::Key::Return, 36);
        wait_for("the existing action opens the one native picker", || {
            !is_closed()
        })
        .await;
        let q = view();
        assert!(q.selected().is_none() && q.search.text().is_empty());
        let keys = test_key(&q, gtk4::PropagationPhase::Capture);
        press(&keys, gdk::Key::Return, 36);
        q.search.emit_by_name::<()>("activate", &[]);
        assert!(!q.dialog.can_close());
        assert!(
            !q.dialog.close(),
            "native Close defers rather than exposing the editor"
        );
        release(&keys, gdk::Key::KP_Enter, 104);
        assert!(q.dialog.is_mapped() && !q.dialog.can_close());
        press(&keys, gdk::Key::Escape, 9);
        release(&keys, gdk::Key::Escape, 9);
        assert!(
            !is_closed(),
            "Escape cannot expose composer while Return remains held"
        );
        release(&keys, gdk::Key::Return, 36);
        wait_for("both released, no chat opened", &is_closed).await;
        assert_eq!(editors(), before);
        assert_eq!(count(), 1);
        assert!(commands.try_recv().is_err());

        // A proven same-socket cached chat can switch without a resume.
        assert!(self.open_quick_switch(None));
        let q = view();
        q.search.set_text("Übersicht");
        let target = q.rows.borrow()[0].0.clone();
        q.list.emit_by_name::<()>("row-activated", &[&target]);
        wait_for("one explicit cached switch", || {
            is_closed() && self.active_id().as_deref() == Some(B)
        })
        .await;
        assert!(draft().is_empty());
        buf.set_text("separate B");
        assert!(commands.try_recv().is_err());
        assert!(self.open_quick_switch(None));
        let q = view();
        q.search.set_text("Закреплённая");
        let row = q.rows.borrow()[0].0.clone();
        q.list.emit_by_name::<()>("row-activated", &[&row]);
        wait_for("returns to correct draft", || {
            is_closed() && self.active_id().as_deref() == Some(A)
        })
        .await;
        // The pre-existing per-chat draft persists its caret and attachments.
        assert_eq!(draft(), before.0);
        assert_eq!(editors().1, before.1);
        assert_eq!(editors().3, before.3);
        assert!(commands.try_recv().is_err());

        // A refresh retires old widget identity even if the same text/id arrives.
        assert!(self.open_quick_switch(None));
        let q = view();
        q.search.set_text(tr(self.lang(), "new_chat"));
        let stale = q.rows.borrow()[0].0.clone();
        let hold = Arc::new(Notify::new());
        delayed.lock().unwrap().replace(hold.clone());
        self.reload_history();
        wait_for("existing second read, not picker-owned", || count() == 2).await;
        q.list.emit_by_name::<()>("row-activated", &[&stale]);
        assert!(commands.try_recv().is_err());
        assert!(q.rows.borrow().is_empty());
        hold.notify_one();
        wait_for("same owner fresh list fills query again", || {
            q.rows.borrow().len() == 1
        })
        .await;
        q.list.emit_by_name::<()>("row-activated", &[&stale]);
        assert!(commands.try_recv().is_err());
        // Cold selection uses the same intentional opening, with a scope guard.
        let row = q.rows.borrow()[0].0.clone();
        q.list.emit_by_name::<()>("row-activated", &[&row]);
        let UiCommand::ResumeSession {
            selection,
            stored_id,
            guard: Some(guard),
            for_spotlight: false,
        } = commands.try_recv().unwrap()
        else {
            panic!("one scoped resume");
        };
        assert_eq!(stored_id, C);
        let banner = self.inner.opening_banner.title();
        assert!(banner.contains(tr(self.lang(), "new_chat")));
        assert!(
            !banner.contains(C),
            "untitled rows never reveal their raw stored ID"
        );
        let cfg = self.state().borrow().config.clone();
        let api = self.api().unwrap();
        assert!(guard.allows(&api, &cfg));
        assert!(commands.try_recv().is_err());
        self.cancel_opening();
        assert!(!guard.allows(&api, &cfg));
        event(BackendEvent::SessionResumed {
            selection,
            owner: Some(api.clone()),
            stored_id: C.into(),
            live_id: "late-fixture".into(),
            title: "Too late".into(),
            messages: vec![],
            running: false,
            for_spotlight: false,
            execution_generation: 3,
        });
        assert_eq!(self.active_id().as_deref(), Some(A));
        assert_eq!(draft(), before.0);
        wait_for("intentional picker closed", &is_closed).await;
        assert!(commands.try_recv().is_err());

        // A same-ID replacement socket never inherits the page. A late old
        // REST response must not paint rows or issue a resume on that socket.
        assert!(self.open_quick_switch(None));
        let q = view();
        q.search.set_text(tr(self.lang(), "new_chat"));
        let keys = test_key(&q, gtk4::PropagationPhase::Capture);
        press(&keys, gdk::Key::Return, 36);
        q.search.emit_by_name::<()>("activate", &[]);
        let stale = q.rows.borrow()[0].0.clone();
        let hold = Arc::new(Notify::new());
        delayed.lock().unwrap().replace(hold.clone());
        self.reload_history();
        wait_for("old scoped read pending", || count() == 3).await;
        event(BackendEvent::DesktopApi(fixture_api(&cfg)));
        q.list.emit_by_name::<()>("row-activated", &[&stale]);
        assert!(q.rows.borrow().is_empty());
        assert!(q.search.text().is_empty());
        // A → B → A using even the original connection handle cannot
        // revive the page that was outstanding before the visible swap.
        event(BackendEvent::DesktopApi(api));
        assert!(q.rows.borrow().is_empty());
        hold.notify_one();
        settle().await;
        assert!(q.rows.borrow().is_empty());
        assert!(commands.try_recv().is_err());
        assert_eq!(count(), 3);
        assert!(no_calls.try_recv().is_err());
        press(&keys, gdk::Key::Escape, 9);
        release(&keys, gdk::Key::Escape, 9);
        assert!(
            !is_closed(),
            "a route replacement must not forget a physical Return hold"
        );
        release(&keys, gdk::Key::Return, 36);
        wait_for("closed after replacement and key release", &is_closed).await;
        assert!(commands.try_recv().is_err());

        // The same stored/live textual id on a proven replacement is not
        // the still-displayed old socket's live chat. An explicit choice
        // can do one fresh resume, even if the old generation was higher.
        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(A)
            .unwrap()
            .execution_generation = 18;
        let fresh_api = fixture_api(&cfg);
        event(BackendEvent::DesktopApi(fresh_api.clone()));
        self.reload_history();
        wait_for("new connection inventory", || {
            self.inner.quick_switch.inventory.borrow().is_some()
        })
        .await;
        assert!(self.open_quick_switch(None));
        let fresh = view();
        fresh.search.set_text("Закреплённая");
        let row = fresh.rows.borrow()[0].0.clone();
        fresh.list.emit_by_name::<()>("row-activated", &[&row]);
        let UiCommand::ResumeSession {
            selection,
            stored_id,
            guard: Some(guard),
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!("same id on replacement must resume");
        };
        assert_eq!(stored_id, A);
        assert!(guard.allows(&fresh_api, &cfg));
        event(BackendEvent::SessionResumed {
            selection,
            owner: Some(fresh_api.clone()),
            live_id: A.into(),
            stored_id: A.into(),
            title: "Owned same-ID replacement".into(),
            messages: vec![],
            running: false,
            for_spotlight: false,
            execution_generation: 2,
        });
        wait_for("fresh chat accepted for exact owner", &is_closed).await;
        let st = self.state().borrow();
        let same = &st.live_sessions[A];
        assert_eq!(same.execution_generation, 2);
        assert!(same.model_connection.as_ref().unwrap().matches(&fresh_api));
        drop(st);
        assert_eq!(draft(), before.0);
        assert_eq!(count(), 4);
        assert!(commands.try_recv().is_err());

        *self.state().borrow_mut() = backup;
        self.invalidate_sidebar_page();
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.window.set_default_size(1100, 740);
        self.retranslate();
    }
}
