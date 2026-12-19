use super::*;
use crate::{
    config::Config,
    state::{AppState, ConnectionStatus, SessionState},
};
use axum::{
    extract::State,
    http::{Method, StatusCode, Uri},
    Json, Router,
};
use glib::translate::IntoGlib;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;

#[test]
fn preview_queries_are_literal_and_bounded_without_trimming() {
    assert_eq!(classify(""), Query::Empty);
    assert_eq!(classify(" \t "), Query::Literal);
    assert_eq!(classify("  МЕТКА [a].*  "), Query::Literal);
    assert_eq!(classify(&"ё".repeat(QUERY_BYTES / 2)), Query::Literal);
    assert_eq!(
        classify(&format!("{}x", "ё".repeat(QUERY_BYTES / 2))),
        Query::TooLong
    );
}

const CHAT: &str = "local-workspace-preview-find";
const ROOT: &str = "/home/fixture/project";
const FIRST: &str = "МЕТКА [A].";
const LAST: &str = "метка [a].";
const QUERY: &str = "мЕтКа [a].";

fn fixture_text() -> String {
    format!(
        "🦊 {FIRST}\n{}\n🥨 {LAST}\n",
        "Only fixture content on this line.\n".repeat(470)
    )
}

#[derive(Clone, Default)]
struct Fixture {
    calls: Arc<Mutex<Vec<(Method, String)>>>,
    hold_text: Arc<AtomicBool>,
    release: Arc<Notify>,
}

async fn mock(
    State(fixture): State<Fixture>,
    method: Method,
    uri: Uri,
) -> (StatusCode, Json<Value>) {
    fixture
        .calls
        .lock()
        .unwrap()
        .push((method.clone(), uri.to_string()));
    if method != Method::GET {
        return (StatusCode::METHOD_NOT_ALLOWED, Json(json!({})));
    }
    if uri.path() == "/api/tools/terminal/backends" {
        return (StatusCode::OK, Json(json!({"active":"local"})));
    }
    if uri.path() != "/api/fs/read-text" {
        return (StatusCode::NOT_FOUND, Json(json!({})));
    }
    let url = reqwest::Url::parse(&format!("http://fixture.invalid{uri}")).unwrap();
    let path = url.query_pairs().find(|(k, _)| k == "path").unwrap().1;
    if path.ends_with("error.txt") {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"detail":"Fixture access denied"})),
        );
    }
    if path.ends_with("binary.txt") {
        return (
            StatusCode::OK,
            Json(json!({"binary":true,"text":"","truncated":false,"byteSize":2048})),
        );
    }
    assert!(path.ends_with("sample.txt"));
    if fixture.hold_text.swap(false, Ordering::SeqCst) {
        fixture.release.notified().await;
    }
    let text = fixture_text();
    let bytes = text.len() + 4000;
    (
        StatusCode::OK,
        Json(json!({"binary":false,"text":text,"truncated":true,"byteSize":bytes})),
    )
}

fn descendants<T: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<T> {
    let mut all = Vec::new();
    let mut next = root.first_child();
    while let Some(w) = next {
        if let Ok(typed) = w.clone().downcast::<T>() {
            all.push(typed);
        }
        all.extend(descendants(&w));
        next = w.next_sibling();
    }
    all
}

async fn wait_for(stage: &str, condition: impl Fn() -> bool) {
    for _ in 0..280 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(12)).await;
    }
    assert!(condition(), "{stage}");
}

fn action(dialog: &adw::Dialog, tip: &str) -> gtk4::Button {
    descendants::<gtk4::Button>(dialog)
        .into_iter()
        .find(|b| b.is_mapped() && b.tooltip_text().as_deref() == Some(tip))
        .unwrap_or_else(|| panic!("no mapped {tip} action"))
}

fn search(dialog: &adw::Dialog) -> Option<gtk4::Entry> {
    descendants::<gtk4::Entry>(dialog)
        .into_iter()
        .find(|entry| entry.is_mapped() && entry.has_css_class("workspace-preview-find"))
}

fn status(dialog: &adw::Dialog) -> gtk4::Label {
    descendants::<gtk4::Label>(dialog)
        .into_iter()
        .find(|label| label.is_mapped() && label.has_css_class("workspace-preview-find-status"))
        .unwrap()
}

fn press(dialog: &adw::Dialog, key: gdk::Key, mods: gdk::ModifierType) -> bool {
    let controllers = dialog.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|i| {
            controllers
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
        })
        .filter(|controller| controller.name().as_deref() == Some("workspace-preview-find-keys"))
        .collect::<Vec<_>>();
    assert!(
        keys.len() <= 1,
        "one local controller per Workspace preview"
    );
    keys.first().is_some_and(|controller| {
        controller.emit_by_name::<bool>("key-pressed", &[&key.into_glib(), &41u32, &mods])
    })
}

fn marked(buffer: &gtk4::TextBuffer) -> Option<(i32, i32, glib::GString)> {
    let tag = buffer.tag_table().lookup(MATCH_TAG)?;
    let mut iter = buffer.start_iter();
    let mut start = None;
    let mut tail = 0;
    while !iter.is_end() {
        let at = iter.offset();
        if iter.has_tag(&tag) {
            if let Some(first) = start {
                assert_eq!(
                    at, tail,
                    "one contiguous highlighted range starting at {first}"
                );
            } else {
                start = Some(at);
            }
            tail = at + 1;
        }
        iter.forward_char();
    }
    let start = start?;
    Some((
        start,
        tail,
        buffer.text(
            &buffer.iter_at_offset(start),
            &buffer.iter_at_offset(tail),
            false,
        ),
    ))
}

fn match_start_in_view(view: &gtk4::TextView, offset: i32) -> bool {
    let spot = view.iter_location(&view.buffer().iter_at_offset(offset));
    let visible = view.visible_rect();
    spot.width() > 0
        && spot.height() > 0
        && spot.x() < visible.x() + visible.width()
        && spot.x() + spot.width() > visible.x()
        && spot.y() < visible.y() + visible.height()
        && spot.y() + spot.height() > visible.y()
}

fn open_file(parent: &Page, name: &str, backend: Option<&str>) -> adw::Dialog {
    let file = Artifact {
        kind: Kind::File,
        target: format!("{ROOT}/{name}"),
        name: name.into(),
        session: CHAT.into(),
        session_title: String::new(),
        timestamp: 0.,
    };
    preview_for_backend(parent, &file, backend.map(str::to_owned));
    parent
        .mw
        .window()
        .visible_dialog()
        .expect("specific file preview")
}

fn read_route(name: &str) -> String {
    format!(
        "/api/fs/read-text?path={}&session_id={}&profile=default",
        enc(&format!("{ROOT}/{name}")),
        enc(CHAT)
    )
}

async fn exercise(mw: &MainWindow, fixture: &Fixture, language: &str, width: i32, classic: bool) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.language = language.into();
        st.config.appearance.ui_style = if classic { "classic" } else { "desktop" }.into();
    }
    mw.window().set_default_size(width, 710);
    mw.retranslate();
    wait_for("fixture width", || (mw.window().width() - width).abs() <= 8).await;
    let from = fixture.calls.lock().unwrap().len();
    let workspace = Page::workspace(mw, mw.workspace_scope().unwrap(), Route::Workspace);
    let dialog = open_file(&workspace, "sample.txt", Some("local"));
    wait_for("workspace text Find appears", || search(&dialog).is_some()).await;
    let search_entry = search(&dialog).unwrap();
    let text = descendants::<gtk4::TextView>(&dialog)
        .into_iter()
        .find(|v| v.is_mapped() && !v.is_editable())
        .unwrap();
    let scroll = text
        .ancestor(gtk4::ScrolledWindow::static_type())
        .and_downcast::<gtk4::ScrolledWindow>()
        .unwrap();
    // get_ancestor includes the widget itself; start above the file
    // scroller to measure the enclosing page independently.
    let outer = scroll
        .parent()
        .unwrap()
        .ancestor(gtk4::ScrolledWindow::static_type())
        .and_downcast::<gtk4::ScrolledWindow>()
        .unwrap();
    let adjust = scroll.vadjustment();
    assert_ne!(adjust, outer.vadjustment());
    wait_for("loaded preview viewport can scroll", || {
        scroll.height() > 0 && adjust.upper() - adjust.page_size() > 500.
    })
    .await;
    let buffer = text.buffer();
    let l = mw.lang();
    assert_eq!(
        search_entry.placeholder_text().as_deref(),
        Some(l.t(
            "Найти в предпросмотре",
            "Find in preview",
            "In der Vorschau suchen"
        ))
    );
    assert_eq!(status(&dialog).text(), idle_status(l, true));
    assert_eq!(
        status(&dialog).accessible_role(),
        gtk4::AccessibleRole::Status
    );
    assert!(text.grab_focus());
    buffer.select_range(&buffer.iter_at_offset(5), &buffer.iter_at_offset(1));
    let marks = || {
        (
            buffer.cursor_position(),
            buffer
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
        )
    };
    let before_marks = marks();
    assert_eq!(before_marks, (5, Some((1, 5))));
    assert!(press(&dialog, gdk::Key::f, gdk::ModifierType::CONTROL_MASK));
    assert!(gtk4::prelude::RootExt::focus(mw.window())
        .is_some_and(|focus| focus.is_ancestor(&search_entry)));
    assert!(!press(
        &dialog,
        gdk::Key::Escape,
        gdk::ModifierType::empty()
    ));
    // Let the ordinary focus-to-entry adjustment finish before measuring
    // the two viewports. Navigation must not move the enclosing page.
    glib::timeout_future(Duration::from_millis(180)).await;
    let initial_inner = adjust.value();
    let initial_outer = outer.vadjustment().value();
    search_entry.set_text(QUERY);
    assert_eq!(adjust.value(), initial_inner);
    assert!(marked(&buffer).is_none());
    let prev = action(
        &dialog,
        l.t(
            "Предыдущее совпадение",
            "Previous match",
            "Vorheriger Treffer",
        ),
    );
    let next = action(
        &dialog,
        l.t("Следующее совпадение", "Next match", "Nächster Treffer"),
    );

    search_entry.emit_by_name::<()>("activate", &[]);
    let first = marked(&buffer).unwrap();
    assert_eq!(first.2, FIRST);
    assert_eq!(
        status(&dialog).text(),
        l.t(
            "Совпадение выделено в загруженной части",
            "Match highlighted in the loaded portion",
            "Treffer im geladenen Ausschnitt hervorgehoben",
        )
    );
    next.emit_clicked();
    let last = marked(&buffer).unwrap();
    assert!(last.0 > first.1 + 100);
    assert_eq!(last.2, LAST);
    wait_for("only text preview scrolled to distant match", || {
        adjust.value() > 500. && match_start_in_view(&text, last.0)
    })
    .await;
    let after_outer = outer.vadjustment().value();
    assert!(
        (after_outer - initial_outer).abs() < 1.,
        "enclosing page moved from {initial_outer} to {after_outer} during Find"
    );
    next.emit_clicked();
    assert_eq!(marked(&buffer), Some(first.clone()));
    wait_for("forward wrap shows the first match again", || {
        adjust.value() < 500. && match_start_in_view(&text, first.0)
    })
    .await;
    prev.emit_clicked();
    assert_eq!(marked(&buffer), Some(last.clone()));
    wait_for("backward wrap returns to distant match", || {
        adjust.value() > 500. && match_start_in_view(&text, last.0)
    })
    .await;
    let end_scroll = adjust.value();
    search_entry.set_text("absent literal [*].");
    assert!(marked(&buffer).is_none());
    assert_eq!(adjust.value(), end_scroll);
    next.emit_clicked();
    assert!(marked(&buffer).is_none());
    assert_eq!(
        status(&dialog).text(),
        l.t(
            "Нет совпадений в загруженной части",
            "No matches in the loaded portion",
            "Keine Treffer im geladenen Ausschnitt",
        )
    );
    assert_eq!(marks(), before_marks);
    assert_eq!(
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .as_str(),
        fixture_text()
    );
    assert_eq!(fixture.calls.lock().unwrap().len(), from + 2);

    search_entry.set_text(QUERY);
    next.emit_clicked();
    assert!(marked(&buffer).is_some());
    fixture.hold_text.store(true, Ordering::SeqCst);
    action(&dialog, l.t("Обновить", "Refresh", "Aktualisieren")).emit_clicked();
    wait_for("explicit refresh is on the wire", || {
        fixture.calls.lock().unwrap().len() >= from + 4
    })
    .await;
    assert!(marked(&buffer).is_none() && search_entry.text().is_empty());
    assert!(!next.is_sensitive());
    next.emit_clicked();
    assert!(!press(
        &dialog,
        gdk::Key::f,
        gdk::ModifierType::CONTROL_MASK
    ));
    fixture.release.notify_one();
    wait_for(
        "replacement text preview starts without previous Find",
        || search(&dialog).is_some_and(|new| new != search_entry && new.text().is_empty()),
    )
    .await;
    assert!(press(&dialog, gdk::Key::f, gdk::ModifierType::CONTROL_MASK));
    dialog.close();
    wait_for("text preview closed", || {
        mw.window().visible_dialog().as_ref() != Some(&dialog)
    })
    .await;
    assert!(!press(
        &dialog,
        gdk::Key::f,
        gdk::ModifierType::CONTROL_MASK
    ));

    for (name, marker) in [
        (
            "binary.txt",
            l.t("Двоичный файл", "Binary file", "Binärdatei"),
        ),
        (
            "error.txt",
            l.t(
                "Не удалось загрузить",
                "Could not load",
                "Laden fehlgeschlagen",
            ),
        ),
    ] {
        let excluded = open_file(&workspace, name, Some("local"));
        wait_for(marker, || {
            descendants::<adw::StatusPage>(&excluded)
                .iter()
                .any(|status| status.is_mapped() && status.title() == marker)
        })
        .await;
        assert!(search(&excluded).is_none());
        assert!(!press(
            &excluded,
            gdk::Key::f,
            gdk::ModifierType::CONTROL_MASK
        ));
        excluded.close();
        wait_for("excluded preview closed", || {
            mw.window().visible_dialog().as_ref() != Some(&excluded)
        })
        .await;
    }
    workspace.close();
    wait_for("workspace closed", || {
        mw.window().visible_dialog().is_none()
    })
    .await;

    let artifacts = Page::new(mw, mw.api().unwrap(), "Synthetic artifacts");
    let plain = open_file(&artifacts, "sample.txt", None);
    wait_for(
        "plain artifact preview loaded without workspace provenance",
        || {
            descendants::<gtk4::TextView>(&plain)
                .iter()
                .any(|v| v.is_mapped() && !v.is_editable())
        },
    )
    .await;
    assert!(search(&plain).is_none());
    assert!(!press(&plain, gdk::Key::f, gdk::ModifierType::CONTROL_MASK));
    plain.close();
    wait_for("artifact preview closed", || {
        mw.window().visible_dialog().as_ref() != Some(&plain)
    })
    .await;
    artifacts.close();
    wait_for("artifact page closed", || {
        mw.window().visible_dialog().is_none()
    })
    .await;
    glib::timeout_future(Duration::from_millis(220)).await;

    let mut expected = Vec::new();
    for file in ["sample.txt", "sample.txt", "binary.txt", "error.txt"] {
        expected.push((
            Method::GET,
            "/api/tools/terminal/backends?profile=default".into(),
        ));
        expected.push((Method::GET, read_route(file)));
    }
    expected.push((Method::GET, read_route("sample.txt")));
    assert_eq!(&fixture.calls.lock().unwrap()[from..], expected.as_slice());
    eprintln!("{language} {width}px: literal wrapped loaded-text Find, only explicit scroll, scoped refresh/close; no extra GET");
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn workspace_preview_find_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.workspace-preview-find")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();

    let fixture = Fixture::default();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (api, mut requests) = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let app = Router::new().fallback(mock).with_state(fixture.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (rpc, requests) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
        (
            Api::new(
                &origin,
                false,
                Some("private-fixture".into()),
                "default",
                rpc,
            )
            .unwrap(),
            requests,
        )
    });
    let config = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&config.appearance);
    let mut state = AppState::new(config);
    state.connection = ConnectionStatus::Connected;
    state.desktop_api = Some(api);
    state.main_session_id = Some(CHAT.into());
    state.live_sessions.insert(
        CHAT.into(),
        SessionState {
            live_id: CHAT.into(),
            stored_id: CHAT.into(),
            info: json!({"cwd":ROOT,"terminal_backend":"local"}),
            ..Default::default()
        },
    );
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(state)), tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        exercise(&mw, &fixture, "ru", 410, false).await;
        exercise(&mw, &fixture, "en", 1100, true).await;
        exercise(&mw, &fixture, "de", 410, false).await;
    });
    assert!(requests.try_recv().is_err() && commands.try_recv().is_err());
}
