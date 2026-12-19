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
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;

#[test]
fn nested_parent_snapshots_are_exact_and_consumed_only_on_up() {
    let mut trail = Trail::new("root".into());
    let root = "  \u{2003}ПЛАН  ";
    let child = "  Straße  ";
    assert_eq!(trail.request(), ("root".into(), "".into()));
    assert!(!trail.up());
    trail.down("root/notes", root);
    assert_eq!(trail.request(), ("root/notes".into(), "".into()));
    trail.down("root/notes/archive", child);
    assert_eq!(trail.request(), ("root/notes/archive".into(), "".into()));
    assert!(trail.up());
    assert_eq!(trail.request(), ("root/notes".into(), child.into()));
    assert_eq!(
        trail.request(),
        ("root/notes".into(), "".into()),
        "Refresh stays blank"
    );
    assert!(trail.up());
    assert_eq!(trail.request(), ("root".into(), root.into()));
    assert!(!trail.up());
}

#[test]
fn repeated_paths_clear_and_other_panes_do_not_reuse_previous_filters() {
    let mut first = Trail::new("root".into());
    let mut other = Trail::new("root".into());
    first.down("root", "first visit");
    first.request();
    first.down("root", "second visit");
    first.request();
    other.down("root", "other pane");
    other.request();
    assert!(first.up());
    assert_eq!(first.request(), ("root".into(), "second visit".into()));
    assert!(other.up());
    assert_eq!(other.request(), ("root".into(), "other pane".into()));
    assert!(first.up());
    assert_eq!(first.request(), ("root".into(), "first visit".into()));
    first.down("root", "");
    assert_eq!(first.request(), ("root".into(), "".into()));
    assert!(first.up());
    assert_eq!(first.request(), ("root".into(), "".into()));
    other.down("root/child", "   ");
    assert_eq!(other.request(), ("root/child".into(), "".into()));
    assert!(other.up());
    assert_eq!(other.request(), ("root".into(), "   ".into()));
}

#[test]
fn snapshot_bound_never_truncates_search_or_caps_directory_navigation() {
    let mut trail = Trail::new("root".into());
    let limit = "ё".repeat(FILTER_BYTES / 2);
    trail.down("near", &limit);
    trail.request();
    assert!(trail.up());
    assert_eq!(trail.request(), ("root".into(), limit.clone()));
    let over = format!("{limit}X");
    trail.down("near", &over);
    trail.request();
    assert!(trail.up());
    assert_eq!(trail.request(), ("root".into(), "".into()));

    for i in 0..(FILTER_DEPTH + 3) {
        trail.down(&format!("folder{i}"), &format!("filter{i}"));
        trail.request();
    }
    assert_eq!(trail.folders.len(), FILTER_DEPTH + 4);
    assert_eq!(
        trail
            .folders
            .iter()
            .filter(|f| f.parked_filter.is_some())
            .count(),
        FILTER_DEPTH
    );
    for i in (0..(FILTER_DEPTH + 3)).rev() {
        assert!(trail.up());
        let (path, filter) = trail.request();
        assert_eq!(
            path,
            if i == 0 {
                "root".into()
            } else {
                format!("folder{}", i - 1)
            }
        );
        assert_eq!(
            filter,
            if i < 3 {
                String::new()
            } else {
                format!("filter{i}")
            }
        );
    }
    assert!(!trail.up());
}

const CHAT: &str = "local-files-parent-filter";
const ROOT: &str = "/home/fixture/project";
const NOTES: &str = "/home/fixture/project/notes";
const ARCHIVE: &str = "/home/fixture/project/notes/archive";
const ROOT_RAW: &str = "  nOtEs  ";
const NOTES_RAW: &str = "  ArChIvE  ";

#[derive(Clone, Default)]
struct Fixture {
    calls: Arc<Mutex<Vec<(Method, String)>>>,
    hold_archive: Arc<AtomicBool>,
    release: Arc<Notify>,
    root_without_notes: Arc<AtomicBool>,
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
    if uri.path() != "/api/fs/list" {
        return (StatusCode::NOT_FOUND, Json(json!({})));
    }
    let url = reqwest::Url::parse(&format!("http://fixture.invalid{uri}")).unwrap();
    let path = url.query_pairs().find(|(k, _)| k == "path").unwrap().1;
    let entry = |name, path, is_dir| json!({"name":name,"path":path,"isDirectory":is_dir});
    let entries = match path.as_ref() {
        ROOT => {
            let other = entry("other.txt", "/home/fixture/project/other.txt", false);
            if fixture.root_without_notes.swap(false, Ordering::SeqCst) {
                vec![other]
            } else {
                vec![entry("Notes", NOTES, true), other]
            }
        }
        NOTES => vec![
            entry("Archive", ARCHIVE, true),
            entry("Archive B", "/home/fixture/project/notes/archive-b", true),
            entry("child.txt", "/home/fixture/project/notes/child.txt", false),
        ],
        ARCHIVE => {
            if fixture.hold_archive.swap(false, Ordering::SeqCst) {
                fixture.release.notified().await;
            }
            vec![entry(
                "leaf.txt",
                "/home/fixture/project/notes/archive/leaf.txt",
                false,
            )]
        }
        other => panic!("unexpected listing path: {other}"),
    };
    (StatusCode::OK, Json(json!({"entries":entries})))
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

fn label_mapped(root: &impl IsA<gtk4::Widget>, text: &str) -> bool {
    descendants::<gtk4::Label>(root)
        .iter()
        .any(|label| label.is_mapped() && label.text() == text)
}

fn row_open(root: &gtk4::Box, name: &str) -> gtk4::Button {
    let row = descendants::<gtk4::Box>(root)
        .into_iter()
        .find(|row| row.has_css_class("desktop-item") && label_mapped(row, name))
        .unwrap_or_else(|| panic!("no visible row for {name}"));
    descendants::<gtk4::Button>(&row).pop().unwrap()
}

fn up_button(root: &gtk4::Box) -> gtk4::Button {
    descendants::<gtk4::Button>(root)
        .into_iter()
        .find(|b| b.is_mapped() && b.icon_name().as_deref() == Some("go-up-symbolic"))
        .unwrap()
}

async fn wait_for(stage: &str, condition: impl Fn() -> bool) {
    for _ in 0..260 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(10)).await;
    }
    assert!(condition(), "{stage}");
}

async fn listing(
    body: &gtk4::Box,
    path: &str,
    retired: Option<&gtk4::SearchEntry>,
) -> gtk4::SearchEntry {
    let current = || {
        descendants::<gtk4::SearchEntry>(body)
            .into_iter()
            .find(|s| s.is_mapped() && Some(s) != retired)
    };
    // Observe the first mapped listing, without waiting for the query to
    // filter: the following assertions must hold on that response's frame.
    wait_for(path, || label_mapped(body, path) && current().is_some()).await;
    current().unwrap()
}

fn mount(mw: &MainWindow) -> Page {
    let scope = mw.workspace_scope().unwrap();
    let page = Page::workspace(mw, scope.clone(), Route::Workspace);
    browse(&page, scope.cwd, scope.session, scope.backend);
    page
}

fn assert_requests(fixture: &Fixture, from: usize, paths: &[&str]) {
    let expected = paths
        .iter()
        .flat_map(|path| {
            [
                (
                    Method::GET,
                    "/api/tools/terminal/backends?profile=default".into(),
                ),
                (
                    Method::GET,
                    format!("/api/fs/list?path={}&profile=default", enc(path)),
                ),
            ]
        })
        .collect::<Vec<_>>();
    assert_eq!(&fixture.calls.lock().unwrap()[from..], expected.as_slice());
}

async fn exercise_restore(
    mw: &MainWindow,
    fixture: &Fixture,
    language: &str,
    width: i32,
    classic: bool,
) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.language = language.into();
        st.config.appearance.ui_style = if classic { "classic" } else { "desktop" }.into();
    }
    mw.window().set_default_size(width, 710);
    mw.retranslate();
    let editor = || {
        descendants::<gtk4::TextView>(mw.window())
            .into_iter()
            .find(|v| v.is_mapped() && v.is_editable())
    };
    wait_for("ready workspace fixture window", || {
        (mw.window().width() - width).abs() <= 8 && editor().is_some()
    })
    .await;
    let draft = editor().unwrap().buffer();
    let kept = "Keep this local files draft";
    draft.set_text(kept);
    draft.place_cursor(&draft.iter_at_offset(7));

    let from = fixture.calls.lock().unwrap().len();
    let page = mount(mw);
    let pane = page.overlay.upgrade().unwrap();
    let body = page.body.upgrade().unwrap();
    let parent = listing(&body, ROOT, None).await;
    parent.set_text("notes");
    wait_for("ordinary parent query hides unrelated row", || {
        !label_mapped(&body, "other.txt")
    })
    .await;
    parent.set_text(ROOT_RAW); // newest exact text, without waiting for search-changed
    row_open(&body, "Notes").emit_clicked();
    let notes = listing(&body, NOTES, Some(&parent)).await;
    assert!(notes.text().is_empty() && label_mapped(&body, "child.txt"));
    notes.set_text(NOTES_RAW);
    wait_for("ordinary child query hides unrelated row", || {
        !label_mapped(&body, "child.txt")
    })
    .await;
    let retired_up = up_button(&body);
    let retired_down = row_open(&body, "Archive B");
    if classic {
        fixture.hold_archive.store(true, Ordering::SeqCst);
    }
    row_open(&body, "Archive").emit_clicked();
    if classic {
        wait_for("held Classic child is on the wire", || {
            fixture.calls.lock().unwrap().len() >= from + 6
        })
        .await;
        assert!(retired_up.is_mapped() && retired_up.is_sensitive());
        assert!(retired_down.is_mapped() && retired_down.is_sensitive());
        retired_up.emit_clicked();
        retired_down.emit_clicked();
        fixture.release.notify_one();
    }
    let archive = listing(&body, ARCHIVE, Some(&notes)).await;
    assert!(archive.text().is_empty());
    archive.set_text("leaf");
    up_button(&body).emit_clicked();
    let returned_notes = listing(&body, NOTES, Some(&archive)).await;
    assert_eq!(returned_notes.text(), NOTES_RAW);
    assert!(label_mapped(&body, "Archive") && !label_mapped(&body, "child.txt"));
    retired_up.emit_clicked(); // same textual path, different view/request
    retired_down.emit_clicked();
    up_button(&body).emit_clicked();
    let returned_parent = listing(&body, ROOT, Some(&returned_notes)).await;
    assert_eq!(returned_parent.text(), ROOT_RAW);
    assert!(label_mapped(&body, "Notes") && !label_mapped(&body, "other.txt"));
    assert_requests(fixture, from, &[ROOT, NOTES, ARCHIVE, NOTES, ROOT]);

    row_open(&body, "Notes").emit_clicked();
    let fresh_notes = listing(&body, NOTES, Some(&returned_parent)).await;
    assert!(fresh_notes.text().is_empty() && label_mapped(&body, "child.txt"));
    fixture.root_without_notes.store(true, Ordering::SeqCst);
    up_button(&body).emit_clicked();
    let no_matches = listing(&body, ROOT, Some(&fresh_notes)).await;
    assert_eq!(no_matches.text(), ROOT_RAW);
    let no_match_caption = mw
        .lang()
        .t("Ничего не найдено", "No matches", "Keine Treffer");
    assert!(label_mapped(&body, no_match_caption) && !label_mapped(&body, "other.txt"));

    page.refresh();
    let refreshed = listing(&body, ROOT, Some(&no_matches)).await;
    assert!(refreshed.text().is_empty() && label_mapped(&body, "other.txt"));
    refreshed.set_text("notes");
    wait_for("existing filter works after Refresh", || {
        !label_mapped(&body, "other.txt")
    })
    .await;
    refreshed.set_text("");
    row_open(&body, "Notes").emit_clicked();
    let after_clear = listing(&body, NOTES, Some(&refreshed)).await;
    assert!(after_clear.text().is_empty());
    up_button(&body).emit_clicked();
    let cleared_parent = listing(&body, ROOT, Some(&after_clear)).await;
    assert!(cleared_parent.text().is_empty() && label_mapped(&body, "other.txt"));

    cleared_parent.set_text("notes");
    wait_for("root filter is active before close", || {
        !label_mapped(&body, "other.txt")
    })
    .await;
    page.close();
    wait_for("old page closed", || {
        !pane.is_mapped() && mw.window().visible_dialog().is_none()
    })
    .await;
    let fresh = mount(mw);
    let fresh_pane = fresh.overlay.upgrade().unwrap();
    let fresh_body = fresh.body.upgrade().unwrap();
    let fresh_parent = listing(&fresh_body, ROOT, None).await;
    assert!(fresh_parent.text().is_empty() && label_mapped(&fresh_body, "other.txt"));
    fresh.close();
    wait_for("new page closed", || {
        !fresh_pane.is_mapped() && mw.window().visible_dialog().is_none()
    })
    .await;

    assert_requests(
        fixture,
        from,
        &[
            ROOT, NOTES, ARCHIVE, NOTES, ROOT, NOTES, ROOT, ROOT, NOTES, ROOT, ROOT,
        ],
    );
    assert_eq!(
        draft
            .text(&draft.start_iter(), &draft.end_iter(), false)
            .as_str(),
        kept
    );
    assert_eq!(draft.cursor_position(), 7);
    eprintln!("{language} {width}px {}: exact parent filters, fresh/clear/no-match, unchanged GET sequence",
        if classic { "Classic incl. held stale controls" } else { "Desktop" });
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn files_parent_filter_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.files-parent-filter")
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
        exercise_restore(&mw, &fixture, "ru", 410, false).await;
        exercise_restore(&mw, &fixture, "en", 1100, true).await;
    });
    assert!(requests.try_recv().is_err() && commands.try_recv().is_err());
}
