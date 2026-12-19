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

#[test]
fn title_terms_share_one_bounded_projection_without_reordering_the_rows() {
    let entry = |id: &str, title: &str, details: &str| Entry {
        id: id.into(),
        title: display_title(title, Lang::En),
        details: details.into(),
    };
    let original = vec![
        entry("pin", "ASUS: кэш, заметки", "Pinned"),
        entry("messenger", "Заметки ASUS, кэш", "Messaging"),
        entry("exact", "Локальный кэш ASUS", "Recent"),
        entry("split-cache", "Кэш", "ASUS"),
        entry("split-brand", "ASUS", "кэш"),
        entry("accent", "Straße ↔ Überprüfung", "Recent"),
        entry("no-accent", "Uberprüfung", "Straße"),
        entry("literal", "Plan: R&D /review+42_part-3", "Recent"),
        entry(
            "private(raw-id)",
            &format!("{} hidden-tail", "z".repeat(240)),
            "other-tail",
        ),
    ];
    let run = |query: &str| {
        let mut rows = original.clone();
        let best = filter_titles(&mut rows, query.trim());
        let chosen = best.map(|i| rows[i].id.clone());
        (rows.into_iter().map(|r| r.id).collect::<Vec<_>>(), chosen)
    };
    let check = |q, ids: &[&str], selected: Option<&str>| {
        let (found, chosen) = run(q);
        assert_eq!(found, ids);
        assert_eq!(chosen.as_deref(), selected);
    };
    check(" кЭШ aSUS ", &["pin", "messenger", "exact"], Some("exact"));
    check(
        "ASUS\u{2003}кэш",
        &["pin", "messenger", "exact"],
        Some("pin"),
    );
    check("кэш  ASUS", &["pin", "messenger", "exact"], Some("pin"));
    check(
        "U\u{308}BERPRÜFUNG\u{00a0}STRAẞE",
        &["accent"],
        Some("accent"),
    );
    check("Straße Uberprüfung", &[], None);
    check("/review+42_part-3 r&d", &["literal"], Some("literal"));
    check("/review42_part-3 r&d", &[], None);
    check("private(raw-id)", &[], None);
    check("hidden-tail", &[], None);
    check("other-tail", &[], None);
    assert_eq!(run("\u{2003}").0.len(), original.len());
    assert_eq!(run("\u{2003}").1, None);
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
        wait_for("the first match is visibly highlighted", || {
            quick.visible_selection().as_deref() == Some(B)
        })
        .await;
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
        wait_for("the arrow-selected row is physically visible", || {
            quick.visible_selection().as_deref() == Some(A)
        })
        .await;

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

async fn quick_title_workflow(app: &adw::Application, appearance: &str, locale: &str, width: i32) {
    use crate::config::Config;
    use gtk4::gdk::prelude::ToplevelExt;

    const CURRENT: &str = "title-fixture-current";
    const PIN: &str = "title-fixture-pin";
    const MESSENGER: &str = "title-fixture-messenger";
    const EXACT: &str = "title-fixture-exact";
    const ACCENT: &str = "title-fixture-accent";
    const PUNCT: &str = "title-fixture-punctuation";

    let mut cfg = Config {
        onboarding_completed: true,
        language: locale.into(),
        ..Default::default()
    };
    cfg.appearance.ui_style = appearance.into();
    let (rpc, mut no_calls) = tokio::sync::mpsc::channel(8);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let api = {
        let _entered = rt.enter();
        Api::new("ws://127.0.0.1:39521/api/ws", false, None, "default", rpc)
            .unwrap()
            .pin_first_route(&cfg)
    };
    let route = ChatRoute::capture(&api, &cfg).unwrap();
    let mut state = AppState::new(cfg);
    state.connection = ConnectionStatus::Connected;
    state.desktop_api = Some(api.clone());
    state.main_session_id = Some(CURRENT.into());
    state.live_sessions.insert(
        CURRENT.into(),
        SessionState {
            live_id: CURRENT.into(),
            stored_id: CURRENT.into(),
            model_connection: Some(api.model_connection_proof()),
            messages: vec![ChatMessage::plain(
                "local-title-fixture-message".into(),
                MessageRole::User,
                "This transcript-only-word is not a displayed title.".into(),
            )],
            ..Default::default()
        },
    );
    let row = |id: &str, title: &str, source: &str, pinned: bool| SessionSummary {
        stored_id: id.into(),
        title: title.into(),
        source: source.into(),
        pinned,
        message_count: 2,
        ..Default::default()
    };
    // Supply the proven already-loaded inventory directly. Filtering
    // this fixture has no HTTP server and must not ask for a replacement.
    state.sessions = vec![
        row(EXACT, "Локальный кэш ASUS", "gui", false),
        row(CURRENT, "Обычный чат", "gui", false),
        row(PIN, "ASUS: кэш, заметки", "gui", true),
        row(MESSENGER, "Заметки ASUS, кэш", "telegram", false),
        row(ACCENT, "Straße ↔ Überprüfung", "gui", false),
        row("no-accent", "Uberprüfung Straße", "gui", false),
        row(PUNCT, "Plan: R&D /review+42_part-3", "gui", false),
        SessionSummary {
            preview: "ASUS".into(),
            model: "hidden model".into(),
            ..row("split-cache", "Кэш отдельно", "gui", false)
        },
        SessionSummary {
            cwd: "/кэш".into(),
            ..row("split-brand", "ASUS отдельно", "gui", false)
        },
        row(
            "secret-raw-id",
            &format!("{} hidden-tail", "z".repeat(240)),
            "gui",
            false,
        ),
    ];
    for n in 0..24 {
        state.sessions.push(row(
            &format!("overflow-pin-{n}"),
            &format!("ZX / viewer {n}"),
            "gui",
            true,
        ));
    }
    state
        .sessions
        .push(row("overflow-exact", "Viewer ZX", "gui", false));
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(app, Rc::new(RefCell::new(state)), tx);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    mw.window.set_default_size(width, 700);
    mw.present();
    wait_for("the private main window has its target width", || {
        mw.window.is_mapped() && mw.window.width() == width
    })
    .await;
    mw.refresh_quick_switch();
    mw.commit_quick_inventory(Some(route.clone()));
    let buf = mw.inner.input_view.buffer();
    buf.set_text("A synthetic unsent draft");
    buf.place_cursor(&buf.iter_at_offset(7));
    if !mw.window.is_active() {
        mw.window.present();
        if let Some(surface) = mw.window.surface().and_downcast::<gdk::Toplevel>() {
            surface.focus(gdk::CURRENT_TIME);
        }
        settle().await;
    }
    if !mw.window.is_active() {
        // The private compositor can need a normal popup focus cycle.
        // This picker is read-only here: no catalogue/route is requested.
        mw.open_model_popover(&mw.inner.add_menu_btn);
        settle().await;
        assert!(mw.close_model_popover());
        settle().await;
    }
    assert!(
        mw.window.is_active(),
        "the private Main window has real foreground focus"
    );
    let controls = mw.window.observe_controllers();
    let ctrl_p = (0..controls.n_items())
        .filter_map(|i| controls.item(i).and_downcast::<gtk4::ShortcutController>())
        .flat_map(|c| {
            (0..c.n_items()).filter_map(move |i| c.item(i).and_downcast::<gtk4::Shortcut>())
        })
        .find(|s| {
            s.trigger()
                .is_some_and(|t| t.to_str().eq_ignore_ascii_case("<Control>p"))
        })
        .and_then(|s| s.action())
        .unwrap();
    assert!(ctrl_p.activate(gtk4::ShortcutActionFlags::empty(), &mw.window, None));
    let q = mw.inner.quick_switch.view.borrow().clone().unwrap();
    wait_for("Ctrl+P opened a bounded native search entry", || {
        q.search.compute_bounds(&q.dialog).is_some_and(|r| {
            q.dialog.is_mapped()
                && r.width() > 0.
                && r.x() >= 0.
                && r.x() + r.width() <= q.dialog.width() as f32
        })
    })
    .await;

    let main_focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    wait_for(
        "the existing Quick Switch search keeps keyboard focus",
        || {
            main_focus().is_some_and(|w| {
                w == *q.search.upcast_ref::<gtk4::Widget>() || w.is_ancestor(&q.search)
            })
        },
    )
    .await;
    let input_focus = main_focus();
    let transcript_at = mw.inner.messages_scroll.vadjustment().value();
    let ids = || {
        q.rows
            .borrow()
            .iter()
            .map(|(_, id)| id.clone())
            .collect::<Vec<_>>()
    };
    let capture = test_key(&q, gtk4::PropagationPhase::Capture);
    let arrows = test_key(&q, gtk4::PropagationPhase::Bubble);
    let quiet = || commands.try_recv().is_err();
    let enter = || {
        assert!(!press(&capture, gdk::Key::Return, 36));
        q.search.emit_activate();
    };
    let let_go = || release(&capture, gdk::Key::Return, 36);

    assert!(q.selected().is_none());
    q.search.set_text("ASUS");
    assert_eq!(q.selected().as_deref(), Some(PIN));
    assert!(!q.explicit_selection.get());
    q.search.set_text(" кЭШ aSUS ");
    assert_eq!(ids(), [PIN, MESSENGER, EXACT]);
    assert_eq!(q.selected().as_deref(), Some(EXACT));
    assert!(!q.explicit_selection.get());
    assert!(press(&arrows, gdk::Key::Up, 111));
    assert_eq!(q.selected().as_deref(), Some(MESSENGER));
    q.search.set_text("ASUS\u{2003}кэш");
    assert_eq!(ids(), [PIN, MESSENGER, EXACT]);
    assert_eq!(q.selected().as_deref(), Some(MESSENGER));
    assert!(q.explicit_selection.get());
    q.search.set_text("локальный");
    assert_eq!(ids(), [EXACT]);
    assert_eq!(q.selected().as_deref(), Some(EXACT));
    assert!(!q.explicit_selection.get());

    q.search.set_text("\u{2003}\u{00a0}");
    assert!(q.selected().is_none());
    enter();
    let_go();
    assert!(q.dialog.is_mapped() && quiet());
    for (query, expected) in [
        ("U\u{0308}BERPRÜFUNG\u{00a0}STRAẞE", Some(ACCENT)),
        ("/review+42_part-3 r&d", Some(PUNCT)),
        ("/review42_part-3 r&d", None),
        ("secret-raw-id", None),
        ("hidden-tail", None),
        ("hidden model", None),
        ("transcript-only-word", None),
        ("asus кэш отдельно", None),
    ] {
        q.search.set_text(query);
        assert_eq!(q.selected().as_deref(), expected, "{query}");
        assert_eq!(ids().first().map(String::as_str), expected, "{query}");
        assert_eq!(ids().len(), usize::from(expected.is_some()), "{query}");
        assert!(quiet());
    }
    q.search.set_text(&"あ".repeat(450));
    assert!(ids().is_empty());
    assert_eq!(
        q.empty.text(),
        mw.lang()
            .t("Сократите запрос", "Shorten the search", "Kürze die Suche"),
    );

    q.search.set_text("viewer zx");
    let overflow = ids();
    assert_eq!(overflow.len(), 25);
    assert_eq!(overflow.first().map(String::as_str), Some("overflow-pin-0"));
    assert_eq!(overflow.last().map(String::as_str), Some("overflow-exact"));
    assert_eq!(q.selected().as_deref(), Some("overflow-exact"));
    wait_for(
        "the inferred literal choice is shown below the first screen of results",
        || q.visible_selection().as_deref() == Some("overflow-exact"),
    )
    .await;
    assert_eq!(main_focus(), input_focus);
    assert!((mw.inner.messages_scroll.vadjustment().value() - transcript_at).abs() < 1.);
    enter();
    assert!(
        q.armed.borrow().is_some(),
        "the selected result was initially visible"
    );
    let range = q.scroll.vadjustment();
    range.set_value(range.lower());
    assert!(q.visible_selection().is_none());
    let_go();
    assert!(
        q.dialog.is_mapped() && quiet(),
        "a row scrolled out of view cannot open on release"
    );
    enter();
    assert!(q.armed.borrow().is_none());
    let_go();
    assert!(
        q.dialog.is_mapped() && quiet(),
        "Enter cannot arm an offscreen row"
    );

    const EXACT_QUERY: &str = "кэш ASUS";
    q.search.set_text(EXACT_QUERY);
    wait_for("exact default before query ABA", || {
        q.visible_selection().as_deref() == Some(EXACT)
    })
    .await;
    let stale = q.list.selected_row().unwrap();
    enter();
    q.search.set_text("ASUS\u{2003}кэш");
    assert_eq!(q.selected().as_deref(), Some(PIN));
    q.search.set_text(EXACT_QUERY);
    assert_eq!(q.selected().as_deref(), Some(EXACT));
    assert!(press(&capture, gdk::Key::Return, 36));
    q.search.emit_activate();
    let_go();
    q.list.emit_by_name::<()>("row-activated", &[&stale]);
    assert!(
        q.dialog.is_mapped() && quiet(),
        "a held key or retired row cannot accept query ABA"
    );

    wait_for("exact default before replacing its inventory", || {
        q.visible_selection().as_deref() == Some(EXACT)
    })
    .await;
    enter();
    mw.commit_quick_inventory(None);
    mw.refresh_quick_switch();
    assert!(ids().is_empty());
    mw.commit_quick_inventory(Some(route));
    mw.refresh_quick_switch();
    assert_eq!(q.selected().as_deref(), Some(EXACT));
    let_go();
    assert!(
        q.dialog.is_mapped() && quiet(),
        "an old inventory cannot accept after replacement"
    );
    assert_eq!(mw.active_id().as_deref(), Some(CURRENT));
    assert_eq!(
        buf.text(&buf.start_iter(), &buf.end_iter(), false),
        "A synthetic unsent draft"
    );
    assert_eq!(buf.cursor_position(), 7);
    assert!(no_calls.try_recv().is_err());

    // Only a new deliberate Return consumes the default (the third
    // visible row), through the existing guarded opening command.
    wait_for("the new inventory has laid out its selected result", || {
        q.visible_selection().as_deref() == Some(EXACT)
    })
    .await;
    enter();
    assert!(quiet());
    let_go();
    let UiCommand::ResumeSession {
        stored_id,
        for_spotlight,
        guard,
        ..
    } = commands.try_recv().expect("one explicit, normal chat open")
    else {
        panic!("expected only the existing guarded ResumeSession");
    };
    assert_eq!(stored_id, EXACT);
    assert!(!for_spotlight);
    assert!(guard.is_some_and(|guard| guard.allows(&api, &mw.state().borrow().config)));
    wait_for(
        "only Quick Switch closed after the deliberate choice",
        || mw.window.visible_dialog().is_none(),
    )
    .await;
    mw.cancel_opening();
    assert!(quiet() && no_calls.try_recv().is_err());
    mw.window.destroy();
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn quick_title_search_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.private-quick-title-search")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    crate::load_css(&crate::config::Config::default().appearance);
    glib::MainContext::default().block_on(async {
        quick_title_workflow(&app, "desktop", "ru", 410).await;
        quick_title_workflow(&app, "classic", "de", 1100).await;
    });
}

#[test]
#[ignore = "requires a private GTK display with fatal criticals"]
fn quick_switch_resize_while_closing() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.resize")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();
    let cfg = crate::config::Config {
        onboarding_completed: true,
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let mut state = AppState::new(cfg);
    state.connection = ConnectionStatus::Connected;
    let (tx, _rx) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(state)), tx);
    mw.window.set_default_size(410, 640);
    mw.present();
    glib::MainContext::default().block_on(async {
        wait_for("the compact main window maps", || {
            mw.window.is_mapped() && mw.inner.shell.is_collapsed()
        })
        .await;
        let editor = mw.inner.input_view.buffer();
        editor.set_text("Draft preserved across rapid resizes");
        for width in [1100, 410].into_iter().cycle().take(12) {
            assert!(mw.open_quick_switch(None));
            let dialog = mw.window.visible_dialog().unwrap();
            let weak = dialog.downgrade();
            wait_for("the switcher has a frame", || {
                dialog.is_mapped() && dialog.width() > 0
            })
            .await;
            glib::timeout_future(Duration::from_millis(28)).await;
            assert!(dialog.close());
            drop(dialog);
            // 'closed' signals the start of the exit animation. Resize now,
            // while the host may still be allocating the outgoing dialog.
            mw.window.set_default_size(width, 640);
            wait_for(
                "the old switcher is released and the new layout is live",
                || {
                    weak.upgrade().is_none()
                        && mw.window.width() == width
                        && mw.inner.root_stack.is_mapped()
                },
            )
            .await;
            assert!(mw.window.visible_dialog().is_none());
            assert!(mw.inner.quick_switch.view.borrow().is_none());
            assert_eq!(
                editor.text(&editor.start_iter(), &editor.end_iter(), false),
                "Draft preserved across rapid resizes"
            );
        }
        mw.window.destroy();
    });
}
