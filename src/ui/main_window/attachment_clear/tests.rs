use super::*;
use crate::{config::Config, state::SessionState};
use glib::translate::IntoGlib;
use std::{cell::Cell, time::Duration};

#[test]
fn offer_depends_on_actual_count_and_expansion_and_snapshot_is_ordered() {
    assert!(!eligible_count(0, false) && !eligible_count(1, true));
    assert!(eligible_count(2, false) && eligible_count(2, true));
    assert!(!eligible_count(4, false) && eligible_count(4, true));
    let ids = vec!["a".into(), "b".into()];
    assert!(same_files(&ids, &[fixture("a"), fixture("b")]));
    assert!(!same_files(&ids, &[fixture("b"), fixture("a")]));
    assert!(!same_files(
        &ids,
        &[fixture("a"), fixture("b"), fixture("c")]
    ));
    assert!(question(Lang::Ru, 3).contains("(3)"));
    assert!(question(Lang::En, 3).contains("Files on disk stay unchanged."));
    assert!(question(Lang::De, 3).contains("Dateien auf dem Datenträger bleiben unverändert."));
}

fn fixture(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        name: format!("Synthetische-雪-Datei {id}.txt"),
        mime: "text/plain".into(),
        is_image: false,
        base64_data: "Zml4dHVyZQ==".into(),
        raw_bytes: b"fixture".to_vec(),
    }
}

fn ids(mw: &MainWindow) -> Vec<String> {
    mw.inner
        .pending_attachments
        .borrow()
        .iter()
        .map(|file| file.id.clone())
        .collect()
}

fn plan(mw: &MainWindow) -> Rc<Plan> {
    mw.inner
        .attachment_clear
        .plan
        .borrow()
        .clone()
        .expect("confirmation panel")
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(220)).await;
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    const A: &str = "attachment-clear-a";
    const B: &str = "attachment-clear-b";
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    {
        let mut st = mw.state().borrow_mut();
        for chat in [A, B] {
            st.live_sessions.insert(
                chat.into(),
                SessionState {
                    live_id: chat.into(),
                    stored_id: chat.into(),
                    title: "Synthetic attachment draft".into(),
                    ..Default::default()
                },
            );
        }
        st.main_session_id = Some(A.into());
        st.connection = ConnectionStatus::Connected;
    }
    mw.retranslate();
    let editor = &mw.inner.input_view;
    let buf = editor.buffer();
    let text = || buf.text(&buf.start_iter(), &buf.end_iter(), false);
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let clear = &mw.inner.attachment_clear;
    let controls = mw.window.observe_controllers();
    let capture = (0..controls.n_items())
        .find_map(|i| {
            controls
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
                .filter(|c| c.name().as_deref() == Some("attachment-clear-keys"))
        })
        .unwrap();
    let press = |key: gdk::Key, code: u32| {
        capture.emit_by_name::<bool>(
            "key-pressed",
            &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
        )
    };
    let release = |key: gdk::Key, code: u32| {
        capture.emit_by_name::<()>(
            "key-released",
            &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
        );
    };
    let escape_keys = (0..controls.n_items())
        .find_map(|i| {
            controls
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
                .filter(|c| c.name().as_deref() == Some("main-chat-keys"))
        })
        .unwrap();
    let original = "Keep the selected draft text and cursor";
    let assert_draft = || {
        assert_eq!(text().as_str(), original);
        assert_eq!(buf.cursor_position(), 12);
        assert_eq!(
            buf.selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
    };
    // These are private fixture objects, not reads of clipboard contents.
    let display = gtk4::prelude::WidgetExt::display(&mw.window);
    let clipboard_changes = Rc::new(Cell::new(0));
    let primary_changes = Rc::new(Cell::new(0));
    for (clipboard, changes) in [
        (display.clipboard(), &clipboard_changes),
        (display.primary_clipboard(), &primary_changes),
    ] {
        let changes = changes.clone();
        clipboard.connect_changed(move |_| changes.set(changes.get() + 1));
    }
    let probe_path = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
        .join("Synthetische-雪-Datei a.txt");
    std::fs::write(&probe_path, b"fixture").unwrap();

    for (style, lang, width, title, prompt) in [
        ("desktop", "ru", 410, "Убрать все вложения", "Убрать вложения из черновика (4)? Файлы на диске не изменятся."),
        ("classic", "de", 410, "Alle Anhänge entfernen", "4 Anhänge aus dem Entwurf entfernen? Die Dateien auf dem Datenträger bleiben unverändert."),
        ("desktop", "en", 1100, "Remove all attachments", "Remove 4 attachments from this draft? Files on disk stay unchanged."),
        ("classic", "ru", 1100, "Убрать все вложения", "Убрать вложения из черновика (4)? Файлы на диске не изменятся."),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        for _ in 0..96 {
            if (mw.window.width() - width).abs() <= 8 { break; }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        assert!((mw.window.width() - width).abs() <= 8);
        settle().await;

        assert!(!clear.button.is_visible() && !clear.slot.is_visible());
        buf.set_text(original);
        mw.add_attachment(fixture("a"));
        assert!(!clear.button.is_visible());
        mw.add_attachment(fixture("b"));
        assert!(clear.button.is_visible());
        mw.add_attachment(fixture("c"));
        mw.add_attachment(fixture("d"));
        assert!(!clear.button.is_visible());
        assert!(mw.inner.attachment_disclosure.is_visible());
        clear.button.emit_clicked();
        assert!(!clear.slot.is_visible());
        mw.inner.attachment_disclosure.emit_clicked();
        assert!(clear.button.is_visible());
        assert_eq!(clear.button.tooltip_text().as_deref(), Some(title));

        assert!(editor.grab_focus());
        buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
        settle().await;
        let baseline = (clipboard_changes.get(), primary_changes.get());
        assert!(clear.button.grab_focus());
        assert!(press(gdk::Key::Return, 36));
        assert!(press(gdk::Key::Return, 36));
        assert!(!clear.slot.is_visible(), "opening waits for release");
        release(gdk::Key::Return, 36);
        let opened = plan(mw);
        assert_eq!(opened.prompt.text().as_str(), prompt);
        assert!(clear.slot.is_visible() && opened.confirm.is_visible());
        let stage = ids(mw);
        assert_eq!(stage, ["a", "b", "c", "d"]);
        assert!(press(gdk::Key::Return, 36));
        assert!(press(gdk::Key::Return, 36));
        release(gdk::Key::Return, 36);
        assert!(Rc::ptr_eq(&plan(mw), &opened));
        assert_eq!(ids(mw), stage, "repeated opener cannot commit the clear");
        settle().await;
        for w in [
            clear.button.upcast_ref::<gtk4::Widget>(), opened.prompt.upcast_ref(),
            opened.cancel.upcast_ref(), opened.confirm.upcast_ref(), mw.inner.send_btn.upcast_ref(),
        ] {
            assert!(w.is_mapped());
            let bounds = w.compute_bounds(&mw.window).unwrap();
            assert!(bounds.width() > 0. && bounds.height() > 0.);
            assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32);
        }

        assert!(opened.cancel.grab_focus());
        assert!(press(gdk::Key::space, 65));
        assert!(press(gdk::Key::space, 65));
        assert!(clear.slot.is_visible());
        release(gdk::Key::space, 65);
        assert_eq!(ids(mw), stage);
        assert!(!clear.slot.is_visible());
        assert_eq!(focus().as_ref(), Some(clear.button.upcast_ref::<gtk4::Widget>()));
        assert_draft();

        clear.button.emit_clicked();
        assert!(clear.slot.is_visible());
        assert!(escape_keys.emit_by_name::<bool>("key-pressed", &[
            &gdk::Key::Escape.into_glib(), &9_u32, &gdk::ModifierType::empty(),
        ]));
        assert!(!clear.slot.is_visible());
        assert_eq!(ids(mw), stage);

        // A retained confirmation and a held Enter must both be inert after
        // an ordered list change, even if the same IDs/count return.
        clear.button.emit_clicked();
        let stale = plan(mw);
        assert!(stale.confirm.grab_focus());
        assert!(press(gdk::Key::Return, 36));
        mw.inner.pending_attachments.borrow_mut().swap(0, 1);
        mw.refresh_attachments_strip();
        assert!(!clear.slot.is_visible());
        mw.inner.pending_attachments.borrow_mut().swap(0, 1);
        mw.refresh_attachments_strip();
        assert!(editor.grab_focus());
        assert!(press(gdk::Key::Return, 36), "retired confirmation cannot leak held Return to composer");
        release(gdk::Key::Return, 36);
        clear.button.emit_clicked();
        let current = plan(mw);
        assert!(!Rc::ptr_eq(&current, &stale));
        stale.confirm.emit_clicked();
        assert_eq!(ids(mw), stage);
        assert!(clear.slot.is_visible());

        assert!(current.confirm.grab_focus());
        assert!(press(gdk::Key::KP_Enter, 104));
        assert!(press(gdk::Key::KP_Enter, 104));
        assert_eq!(ids(mw), stage);
        release(gdk::Key::KP_Enter, 104);
        assert!(ids(mw).is_empty());
        assert!(!clear.slot.is_visible() && !clear.button.is_visible() && !mw.inner.attachment_disclosure.is_visible());
        assert!(mw.inner.send_btn.is_sensitive(), "the surviving text can still be sent as before");
        assert_draft();
        assert_eq!((clipboard_changes.get(), primary_changes.get()), baseline);
        assert_eq!(std::fs::read(&probe_path).unwrap(), b"fixture");
        assert!(commands.try_recv().is_err(), "neither dismissal nor clear sends a command");
        eprintln!("{style} {lang}: {width}px, ordered IDs, release/cancel/confirm and draft marks");
    }

    // Same attachment IDs in another draft, and immediate A -> B -> A.
    // The existing draft store owns each vector independently.
    mw.add_attachment(fixture("same-a"));
    mw.add_attachment(fixture("same-b"));
    clear.button.emit_clicked();
    let old_a = plan(mw);
    mw.select_history(B);
    assert!(!clear.slot.is_visible() && ids(mw).is_empty());
    buf.set_text("Separate cached draft B");
    mw.add_attachment(fixture("same-a"));
    mw.add_attachment(fixture("same-b"));
    clear.button.emit_clicked();
    let b = plan(mw);
    old_a.confirm.emit_clicked();
    assert_eq!(ids(mw), ["same-a", "same-b"]);
    mw.select_history(A);
    assert!(!clear.slot.is_visible() && text().as_str() == original);
    assert_eq!(ids(mw), ["same-a", "same-b"]);
    clear.button.emit_clicked();
    old_a.confirm.emit_clicked();
    b.confirm.emit_clicked();
    assert!(clear.slot.is_visible() && ids(mw).len() == 2);
    // Adding an item invalidates the plan; while collapsed, only +N remains.
    mw.add_attachment(fixture("new-c"));
    assert!(!clear.slot.is_visible() && !clear.button.is_visible());
    assert_eq!(ids(mw), ["same-a", "same-b", "new-c"]);
    let remove = mw
        .inner
        .attachments_strip
        .child_at_index(0)
        .unwrap()
        .child()
        .and_downcast::<gtk4::Box>()
        .unwrap()
        .last_child()
        .and_downcast::<gtk4::Button>()
        .unwrap();
    remove.emit_clicked();
    assert_eq!(
        ids(mw),
        ["same-b", "new-c"],
        "per-file remove still removes one"
    );
    assert!(clear.button.is_visible());
    mw.select_history(B);
    assert_eq!(text().as_str(), "Separate cached draft B");
    assert_eq!(ids(mw), ["same-a", "same-b"]);
    assert!(commands.try_recv().is_err());
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn attachment_clear_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.attachment-clear-workflows")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(AppState::new(cfg))), tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        settle().await;
        exercise(&mw, &commands).await;
    });
}
