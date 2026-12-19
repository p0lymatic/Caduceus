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

fn check_accessible_text(
    widget: &impl IsA<gtk4::Accessible>,
    property: gtk4::AccessibleProperty,
    text: &str,
) {
    let expected = CString::new(text).unwrap();
    // Test the private GTK mock accessibility context, not only tooltips.
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            widget.as_ref().to_glib_none().0,
            property.into_glib(),
            expected.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let value: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("accessible text mismatch for {property:?}: {value}");
    }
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
    check_accessible_text(&entry, gtk4::AccessibleProperty::Label, case.filter);
    assert_eq!(entry.accessible_role(), gtk4::AccessibleRole::SearchBox);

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

const COPY_NAME: &str = "Notes/План 100%23 <&>.md";
const TAB_NAME: &str = "notes/visible\tcontrol.txt";
const FORMAT_NAME: &str = "notes/visible\u{200b}format.txt";
const UNKNOWN: &str = "notes/unknown.txt";
const CONFLICT: &str = "notes/conflict.txt";

fn copy_snapshot(page: &Page, combined: bool) -> Snapshot {
    let flags = |path, conflicted: Option<bool>| json!({"path":path,"staged":false,"unstaged":true,"untracked":true,"conflicted":conflicted});
    let status = json!({"branch":"test-review","changed":5, "files":[
        {"path":COPY_NAME,"staged":true,"unstaged":true,"untracked":false,"conflicted":false},
        flags(TAB_NAME, Some(false)), flags(FORMAT_NAME, Some(false)), flags(UNKNOWN, None),
        {"path":CONFLICT,"staged":false,"unstaged":false,"untracked":false,"conflicted":true}
    ]});
    let review = json!({"base":null,"files":[
        {"path":COPY_NAME,"status":"M","staged":true},{"path":TAB_NAME,"status":"?","staged":false},
        {"path":FORMAT_NAME,"status":"?","staged":false},{"path":UNKNOWN,"status":"?","staged":false},
        {"path":CONFLICT,"status":"U","staged":false}
    ]});
    Snapshot::Review {
        root: ROOT.into(),
        files: files(&status, (!combined).then_some(&review)).unwrap(),
        status,
        read: Box::new(Read::new(page).unwrap()),
    }
}

fn copy_shortcut(widget: &impl IsA<gtk4::Widget>) -> Option<gtk4::Shortcut> {
    let controllers = widget.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|i| {
            controllers
                .item(i)
                .and_downcast::<gtk4::ShortcutController>()
        })
        .find(|keys| keys.name().as_deref() == Some("git-review-copy-path"))?;
    assert_eq!(keys.n_items(), 1);
    assert_eq!(keys.scope(), gtk4::ShortcutScope::Local);
    let shortcut: gtk4::Shortcut = keys.item(0).and_downcast().unwrap();
    let trigger = shortcut
        .trigger()
        .and_downcast::<gtk4::KeyvalTrigger>()
        .unwrap();
    assert_eq!(trigger.keyval(), gtk4::gdk::Key::c);
    assert_eq!(trigger.modifiers(), gtk4::gdk::ModifierType::CONTROL_MASK);
    Some(shortcut)
}

async fn wait_copy(stage: &str, condition: impl Fn() -> bool) {
    for _ in 0..80 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(condition(), "copy fixture: {stage}");
}

async fn exercise_copy(mw: &MainWindow, case: &FilterWords, width: i32, classic: bool) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.language = case.code.into();
        st.config.appearance.ui_style = if classic { "classic" } else { "desktop" }.into();
    }
    mw.window().set_default_size(width, 710);
    mw.retranslate();
    wait_copy("window size", || (mw.window().width() - width).abs() <= 8).await;
    let mapped_editor = || {
        descendants::<gtk4::TextView>(mw.window())
            .into_iter()
            .find(|t| t.is_mapped() && t.is_editable())
    };
    wait_copy("composer mapped after style/width change", || {
        mapped_editor().is_some()
    })
    .await;
    let input = mapped_editor().unwrap();
    let draft = input.buffer();
    let text = "Keep the local review draft";
    draft.set_text(text);
    draft.place_cursor(&draft.iter_at_offset(7));
    let page = Page::workspace(mw, mw.workspace_scope().unwrap(), Route::Git);
    let body = page.body.upgrade().unwrap();
    let preview = Rc::new(Preview::default());
    draw(&page, &copy_snapshot(&page, false), &preview);
    let entry = descendants::<gtk4::SearchEntry>(&body).pop().unwrap();
    wait_copy("filter mapped", || entry.is_mapped() && entry.width() > 0).await;
    let buttons_for = |name: &str| {
        descendants::<gtk4::Button>(&body)
            .into_iter()
            .filter(|b| {
                descendants::<gtk4::Label>(b)
                    .iter()
                    .any(|label| label.text() == name)
            })
            .collect::<Vec<_>>()
    };
    let mixed = buttons_for(COPY_NAME);
    assert_eq!(mixed.len(), 2);
    for unavailable in [TAB_NAME, FORMAT_NAME, UNKNOWN] {
        let buttons = buttons_for(display_path(unavailable).as_str());
        assert_eq!(buttons.len(), 1);
        assert!(copy_shortcut(&buttons[0]).is_none());
    }
    assert!(buttons_for(CONFLICT).is_empty());
    assert!(copy_shortcut(&entry).is_none());
    assert!(copy_shortcut(&input).is_none());
    if classic {
        assert_eq!(page.workspace_route, None);
        assert!(mixed.iter().all(|b| copy_shortcut(b).is_none()));
        assert!(mixed
            .iter()
            .all(|b| !b.tooltip_text().unwrap().contains('\n')));
    } else {
        let expected = match case.lang {
            Lang::Ru => "Ctrl+C: копировать относительный путь",
            Lang::En => "Ctrl+C: copy relative path",
            Lang::De => "Strg+C: relativen Pfad kopieren",
        };
        for button in &mixed {
            assert!(button.tooltip_text().unwrap().ends_with(expected));
            check_accessible_text(button, gtk4::AccessibleProperty::Description, expected);
            check_accessible_text(button, gtk4::AccessibleProperty::KeyShortcuts, "Control+C");
        }
        let row = &mixed[0];
        let shortcut = copy_shortcut(row).unwrap();
        let press = || {
            shortcut
                .action()
                .unwrap()
                .activate(gtk4::ShortcutActionFlags::EXCLUSIVE, row, None)
        };
        let capture = crate::ui::copy_test::Capture::new(|| false);
        if !mw.window().is_active() {
            // Request ordinary activation only inside the private compositor.
            mw.window().present();
            if let Some(window) = mw.window().surface().and_downcast::<gtk4::gdk::Toplevel>() {
                window.focus(gtk4::gdk::CURRENT_TIME);
            }
            glib::timeout_future(Duration::from_millis(130)).await;
        }
        if !mw.window().is_active() {
            let activate = gtk4::Popover::builder()
                .child(&gtk4::Button::with_label("Private fixture focus"))
                .build();
            activate.set_parent(&entry);
            activate.popup();
            glib::timeout_future(Duration::from_millis(140)).await;
            activate.popdown();
            glib::timeout_future(Duration::from_millis(170)).await;
            activate.unparent();
        }
        assert!(entry.grab_focus());
        assert!(!press(), "the search field owns this key");
        if width > 800 {
            assert!(input.grab_focus());
            assert!(!press(), "composer editing owns this key");
        }
        assert!(row.grab_focus());
        wait_copy("initial row focus", || row.has_focus() && row.height() > 0).await;
        assert!(press(), "the focused native shortcut should copy");
        assert_eq!(capture.take(), [(COPY_NAME.into(), false)]);

        let title = descendants::<gtk4::Label>(row).pop().unwrap();
        title.set_text("unrelated displayed label");
        assert!(!press(), "do not copy text not in the actual label");
        title.set_text(COPY_NAME);
        entry.set_text("not-in-local-snapshot");
        assert!(row.is_mapped(), "filter rendering has not run yet");
        assert!(!press(), "an already changed filter retires the old target");
        wait_copy("filter hides row", || !row.is_mapped()).await;
        assert!(!press(), "a filtered-out row cannot copy");
        entry.set_text("план 100%23");
        wait_copy("filter remaps row", || row.is_mapped() && row.width() > 0).await;
        assert!(row.grab_focus());
        wait_copy("row focus after filtering", || row.has_focus()).await;
        wait_copy("fresh matching filter permits the same path", press).await;
        assert_eq!(capture.take(), [(COPY_NAME.into(), false)]);

        let change_configured_origin = |url| {
            let mut s = mw.state().borrow_mut();
            let id = s.config.hermes.active_instance_id.clone();
            let connection = s
                .config
                .hermes
                .instances
                .iter_mut()
                .find(|i| i.id == id)
                .unwrap();
            std::mem::replace(&mut connection.ws_url, url)
        };
        let original = change_configured_origin("ws://127.0.0.1:0/different".into());
        assert!(!press(), "a settings edit does not bless the old route");
        change_configured_origin(original);

        let old_api = mw.state().borrow_mut().desktop_api.take();
        assert!(
            !press(),
            "the actual workspace connection no longer owns this pane"
        );
        mw.state().borrow_mut().desktop_api = old_api;
        assert!(row.has_focus());
        page.serial.set(page.serial.get() + 1);
        assert!(!press(), "an older review snapshot is not the current page");
        assert!(capture.take().is_empty());

        // Older gateways' combined rows are not all known non-conflicts.
        // Leave their diff action intact and attach Copy only to proven paths.
        let header = page.header.upgrade().unwrap();
        let back = descendants::<gtk4::Button>(&header)
            .into_iter()
            .find(|b| b.is_mapped())
            .unwrap();
        assert!(back.grab_focus());
        clear(&body);
        draw(&page, &copy_snapshot(&page, true), &preview);
        assert!(copy_shortcut(&buttons_for(COPY_NAME)[0]).is_some());
        assert!(copy_shortcut(&buttons_for(UNKNOWN)[0]).is_none());
        assert!(copy_shortcut(&buttons_for(CONFLICT)[0]).is_none());
        assert!(
            !press(),
            "a retained row callback cannot act after replacement"
        );
        assert!(capture.take().is_empty());
    }
    assert_eq!(
        draft
            .text(&draft.start_iter(), &draft.end_iter(), false)
            .as_str(),
        text
    );
    assert_eq!(draft.cursor_position(), 7);
    page.close();
    glib::timeout_future(Duration::from_millis(220)).await;
    eprintln!(
        "{} {width}px {}: only focused, visible, current plain paths can copy",
        case.code,
        if classic {
            "Classic unchanged"
        } else {
            "Desktop"
        }
    );
}

fn private_review(id: &str, run: impl FnOnce(&MainWindow)) {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id(id)
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let ws = format!("ws://{}/api/ws", listener.local_addr().unwrap());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut requests) = tokio::sync::mpsc::channel::<crate::desktop_api::Rpc>(4);
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    let api = {
        let _runtime = rt.enter();
        Api::new(&ws, false, Some("private-fixture".into()), "default", rpc)
            .unwrap()
            .pin_first_route(&cfg)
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
    run(&mw);
    assert!(commands.try_recv().is_err() && requests.try_recv().is_err());
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh with GTK_A11Y=test"]
fn git_review_filter_workflows() {
    private_review("poly.caduceus.local-review-filter", |mw| {
        glib::MainContext::default().block_on(async {
            for (case, width) in [(&TEXT[0], 410), (&TEXT[1], 1100), (&TEXT[2], 410)] {
                exercise(mw, case, width).await;
            }
        });
    });
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh with GTK_A11Y=test"]
fn git_review_copy_path_workflows() {
    private_review("poly.caduceus.local-review-path-copy", |mw| {
        glib::MainContext::default().block_on(async {
            for (case, width, classic) in [
                (&TEXT[0], 410, false),
                (&TEXT[1], 1100, false),
                (&TEXT[2], 410, false),
                (&TEXT[1], 1100, true),
            ] {
                exercise_copy(mw, case, width, classic).await;
            }
        });
    });
}
