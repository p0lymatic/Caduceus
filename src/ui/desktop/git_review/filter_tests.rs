use super::*;
use crate::{
    config::Config,
    state::{AppState, ConnectionStatus, SessionState},
};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{cell::RefCell, ffi::CString, time::Duration};

struct FilterWords {
    code: &'static str,
    lang: Lang,
    filter: &'static str,
    miss: &'static str,
    legacy: (&'static str, &'static str),
    clean: &'static str,
    partial: &'static str,
    unconfirmed: &'static str,
}

const TEXT: [FilterWords; 3] = [
    FilterWords {
        code: "ru",
        lang: Lang::Ru,
        filter: "Фильтр загруженных изменений",
        miss: "Нет совпадений среди загруженных файлов",
        legacy: ("Найти файл", "Нет совпадений"),
        clean: "Нет незакоммиченных изменений",
        partial: "Подтверждённые файлы: 4 / 6",
        unconfirmed: "Нет подтверждённых записей",
    },
    FilterWords {
        code: "en",
        lang: Lang::En,
        filter: "Filter loaded changes",
        miss: "No matches among loaded files",
        legacy: ("Find a file", "No matching files"),
        clean: "No uncommitted changes",
        partial: "Confirmed files: 4 / 6",
        unconfirmed: "No confirmed entries",
    },
    FilterWords {
        code: "de",
        lang: Lang::De,
        filter: "Geladene Änderungen filtern",
        miss: "Keine Treffer unter den geladenen Dateien",
        legacy: ("Datei suchen", "Keine passenden Dateien"),
        clean: "Keine nicht eingecheckten Änderungen",
        partial: "Bestätigte Dateien: 4 / 6",
        unconfirmed: "Keine bestätigten Einträge",
    },
];

#[test]
fn filter_copy_is_localized_and_preserves_classic_copy() {
    for case in TEXT {
        assert_eq!(filter_text(case.lang, true), (case.filter, case.miss));
        assert_eq!(filter_text(case.lang, false), case.legacy);
    }
}

fn descendants<T: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<T> {
    let mut result = Vec::new();
    let mut cursor = root.first_child();
    while let Some(w) = cursor {
        if let Ok(child) = w.clone().downcast::<T>() {
            result.push(child);
        }
        result.extend(descendants(&w));
        cursor = w.next_sibling();
    }
    result
}

fn label_visible(root: &impl IsA<gtk4::Widget>, expected: &str) -> bool {
    descendants::<gtk4::Label>(root)
        .iter()
        .any(|l| l.is_mapped() && l.text() == expected)
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..80 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(condition(), "fixture did not reach expected state");
}

fn check_name(entry: &gtk4::SearchEntry, title: &str) {
    let expected = CString::new(title).unwrap();
    // Test the private GTK mock accessibility context, not only placeholder text.
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            entry.upcast_ref::<gtk4::Accessible>().to_glib_none().0,
            gtk4::AccessibleProperty::Label.into_glib(),
            expected.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let value: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("accessible name mismatch: {value}");
    }
    assert_eq!(entry.accessible_role(), gtk4::AccessibleRole::SearchBox);
}

const CHAT: &str = "local-review-filter-fixture";
const ROOT: &str = "/home/fixture/review";
const MIXED: &str = "notes/План.md";

fn snapshot(page: &Page, expected_total: u32, with_rows: bool) -> Snapshot {
    let (rows, review) = if with_rows {
        (
            vec![
                json!({"path":MIXED,"staged":true,"unstaged":true,"untracked":false,"conflicted":false}),
                json!({"path":"change.txt","staged":false,"unstaged":true,"untracked":false,"conflicted":false}),
                json!({"path":"new.txt","staged":false,"unstaged":true,"untracked":true,"conflicted":false}),
                json!({"path":"conflict.txt","staged":false,"unstaged":false,"untracked":false,"conflicted":true}),
            ],
            vec![
                json!({"path":MIXED,"status":"M","staged":true}),
                json!({"path":"change.txt","status":"M","staged":false}),
                json!({"path":"new.txt","status":"?","staged":false}),
                json!({"path":"conflict.txt","status":"U","staged":false}),
            ],
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let status = json!({"branch":"test-review","changed":expected_total,"files":rows});
    let review = json!({"base":null,"files":review});
    Snapshot::Review {
        root: ROOT.into(),
        files: files(&status, Some(&review)).unwrap(),
        status,
        read: Box::new(Read::new(page).unwrap()),
    }
}

async fn exercise(mw: &MainWindow, case: &FilterWords, width: i32) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.language = case.code.into();
    }
    mw.window().set_default_size(width, 710);
    mw.retranslate();
    wait_for(|| (mw.window().width() - width).abs() <= 8).await;
    let input = descendants::<gtk4::TextView>(mw.window())
        .into_iter()
        .find(|t| t.is_mapped() && t.is_editable())
        .unwrap();
    let draft = input.buffer();
    let text = "Keep the local review draft";
    draft.set_text(text);
    draft.place_cursor(&draft.iter_at_offset(7));
    let scope = mw.workspace_scope().unwrap();
    let page = Page::workspace(mw, scope, Route::Git);
    assert_eq!(page.workspace_route, Some(Route::Git));
    let body = page.body.upgrade().unwrap();
    let preview = Rc::new(Preview::default());
    draw(&page, &snapshot(&page, 6, true), &preview);
    let entry = descendants::<gtk4::SearchEntry>(&body).pop().unwrap();
    wait_for(|| {
        entry.is_mapped()
            && entry.compute_bounds(mw.window()).is_some_and(|bounds| {
                bounds.width() > 0.
                    && bounds.height() > 0.
                    && bounds.x() >= 0.
                    && bounds.x() + bounds.width() <= mw.window().width() as f32 + 1.
            })
    })
    .await;
    assert_eq!(entry.placeholder_text().as_deref(), Some(case.filter));
    check_name(&entry, case.filter);

    let shown = |name| label_visible(&body, name);
    let count = || label_visible(mw.window(), "6");
    assert!(shown(case.partial) && count());
    assert!(!shown(case.clean) && !shown(case.miss));
    assert!(
        [Side::Index, Side::Worktree, Side::Untracked, Side::Conflict]
            .into_iter()
            .all(|side| shown(side.title(case.lang)))
    );
    entry.set_text("план");
    wait_for(|| shown(MIXED) && !shown(Side::Untracked.title(case.lang))).await;
    assert!(shown(Side::Index.title(case.lang)) && shown(Side::Worktree.title(case.lang)));
    assert!(!shown(Side::Conflict.title(case.lang)) && !shown(case.miss));
    entry.set_text("not-in-local-snapshot");
    wait_for(|| shown(case.miss) && !shown(MIXED)).await;
    assert!(shown(case.partial) && count());
    assert!(!shown(case.clean) && !shown(case.unconfirmed));
    entry.set_text("");
    wait_for(|| shown(Side::Conflict.title(case.lang)) && !shown(case.miss)).await;
    assert!(shown(MIXED) && count());
    assert_eq!(
        draft
            .text(&draft.start_iter(), &draft.end_iter(), false)
            .as_str(),
        text
    );
    assert_eq!(draft.cursor_position(), 7);

    clear(&body);
    draw(&page, &snapshot(&page, 6, false), &preview);
    assert!(shown(case.unconfirmed) && count());
    assert!(!shown(case.clean) && !shown(case.miss));
    assert!(descendants::<gtk4::SearchEntry>(&body).is_empty());

    clear(&body);
    draw(&page, &snapshot(&page, 0, false), &preview);
    assert!(shown(case.clean));
    assert!(!shown(case.miss) && !shown(case.partial) && !shown(case.unconfirmed));
    assert!(descendants::<gtk4::SearchEntry>(&body).is_empty());
    let surface = page.overlay.upgrade().unwrap();
    mw.close_workspace_pane(&surface);
    glib::timeout_future(Duration::from_millis(180)).await;
    eprintln!(
        "{} {width}px: local miss, partial summary and clean state distinct",
        case.code
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh with GTK_A11Y=test"]
fn git_review_filter_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.local-review-filter")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut requests) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
    let api = {
        let _runtime = rt.enter();
        Api::new(
            "ws://127.0.0.1:0/api/ws",
            false,
            Some("private-fixture".into()),
            "default",
            rpc,
        )
        .unwrap()
    };
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let mut st = AppState::new(cfg);
    st.connection = ConnectionStatus::Connected;
    st.desktop_api = Some(api);
    st.main_session_id = Some(CHAT.into());
    st.live_sessions.insert(
        CHAT.into(),
        SessionState {
            live_id: CHAT.into(),
            stored_id: CHAT.into(),
            info: json!({"cwd":ROOT,"terminal_backend":"local"}),
            ..Default::default()
        },
    );
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(st)), tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        for (case, width) in [(&TEXT[0], 410), (&TEXT[1], 1100), (&TEXT[2], 410)] {
            exercise(&mw, case, width).await;
        }
    });
    assert!(commands.try_recv().is_err() && requests.try_recv().is_err());
}
