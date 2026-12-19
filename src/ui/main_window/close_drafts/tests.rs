use super::*;
use crate::{config::Config, state::SessionState};
use glib::translate::IntoGlib;

const A: &str = "local-close-fixture-a";
const B: &str = "local-close-fixture-b";
const C: &str = "local-close-fixture-c";

#[test]
fn the_warning_counts_drafts_not_names_or_data() {
    assert_eq!(
        body(Lang::Ru, 2),
        "Черновики в этом окне: 2. Они хранятся только в памяти."
    );
    assert_eq!(
        body(Lang::En, 1),
        "Drafts in this window: 1. They are kept only in memory."
    );
    assert_eq!(
        body(Lang::De, 4),
        "Entwürfe in diesem Fenster: 4. Sie liegen nur im Arbeitsspeicher."
    );
}

fn setup(
    app: &adw::Application,
    style: &str,
    lang: &str,
    width: i32,
) -> (MainWindow, async_channel::Receiver<UiCommand>) {
    let mut cfg = Config {
        onboarding_completed: true,
        language: lang.into(),
        ..Default::default()
    };
    cfg.appearance.ui_style = style.into();
    let mut state = AppState::new(cfg);
    state.main_session_id = Some(A.into());
    for id in [A, B, C] {
        state.live_sessions.insert(
            id.into(),
            SessionState {
                live_id: id.into(),
                stored_id: id.into(),
                ..Default::default()
            },
        );
    }
    let (tx, rx) = async_channel::unbounded();
    let mw = MainWindow::new(app, Rc::new(RefCell::new(state)), tx);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    mw.window.set_default_size(width, 700);
    mw.present();
    mw.retranslate();
    (mw, rx)
}

fn attachment(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        name: "fixture-local-name-must-not-be-in-warning.txt".into(),
        is_image: false,
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: b"synthetic fixture only".to_vec(),
    }
}

async fn wait_for(why: &str, check: impl Fn() -> bool) {
    for _ in 0..96 {
        if check() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(check(), "{why}");
}

async fn prompt(mw: &MainWindow, n: usize) -> adw::AlertDialog {
    mw.window.close();
    wait_for("the close warning is mapped", || {
        mw.window.visible_dialog().is_some_and(|s| s.is_mapped())
    })
    .await;
    let alert = mw
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    let l = mw.lang();
    assert_eq!(alert.heading().as_deref(), Some(title(l)));
    assert_eq!(alert.body().as_str(), body(l, n));
    assert_eq!(alert.default_response().as_deref(), Some(CANCEL));
    assert_eq!(alert.close_response(), CANCEL);
    assert_eq!(
        alert.response_appearance(CLOSE),
        adw::ResponseAppearance::Destructive
    );
    assert!(!alert.body().contains("fixture-local-name"));
    alert
}

fn find_button(root: &impl IsA<gtk4::Widget>, title: &str) -> Option<gtk4::Button> {
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(b) = w
            .downcast_ref::<gtk4::Button>()
            .filter(|b| b.label().as_deref() == Some(title))
        {
            return Some(b.clone());
        }
        if let Some(b) = find_button(&w, title) {
            return Some(b);
        }
        child = w.next_sibling();
    }
    None
}

fn confirm(mw: &MainWindow, dialog: &adw::AlertDialog) {
    find_button(dialog, action(mw.lang()))
        .unwrap()
        .emit_clicked();
}

fn text(mw: &MainWindow) -> String {
    let buffer = mw.inner.input_view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}

fn keys(mw: &MainWindow) -> gtk4::EventControllerKey {
    let controls = mw.window.observe_controllers();
    (0..controls.n_items())
        .find_map(|i| {
            controls
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
                .filter(|c| c.name().as_deref() == Some("main-chat-keys"))
        })
        .unwrap()
}

fn press(keys: &gtk4::EventControllerKey, key: gdk::Key, code: u32) -> bool {
    keys.emit_by_name::<bool>(
        "key-pressed",
        &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
    )
}

fn release(keys: &gtk4::EventControllerKey, key: gdk::Key, code: u32) {
    keys.emit_by_name::<()>(
        "key-released",
        &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
    );
}

async fn done(mw: &MainWindow) {
    wait_for("the alert closed and the decision finished", || {
        mw.window.visible_dialog().is_none() && mw.inner.close_drafts.plan.borrow().is_none()
    })
    .await;
}

async fn exercise_desktop(app: &adw::Application) {
    let (mw, commands) = setup(app, "desktop", "ru", 410);
    wait_for("Desktop narrow window is mapped", || {
        mw.window.is_mapped() && mw.window.width() == 410
    })
    .await;
    let (peer, other_commands) = setup(app, "classic", "en", 1100);
    wait_for("independent peer is mapped", || peer.window.is_mapped()).await;
    let other_editor = peer.inner.input_view.buffer();
    other_editor.set_text("Draft in a different window");
    let peer_alert = prompt(&peer, 1).await;
    find_button(&peer_alert, "Cancel").unwrap().emit_clicked();
    done(&peer).await;
    assert!(mw.window.is_mapped() && peer.window.is_mapped());

    // Test a genuine local-window close when no draft has been entered,
    // even while another window has text. Nothing should count the peer.
    let (empty, empty_commands) = setup(app, "desktop", "en", 1100);
    wait_for("empty fixture is mapped", || empty.window.is_mapped()).await;
    empty.window.close();
    wait_for("empty fixture closes normally without a prompt", || {
        !empty.window.is_mapped()
    })
    .await;
    assert!(empty.window.visible_dialog().is_none() && empty_commands.try_recv().is_err());
    assert!(peer.window.is_mapped() && mw.window.is_mapped());
    assert_eq!(text(&peer), "Draft in a different window");

    mw.add_attachment(attachment("attachment-first"));
    let alert = prompt(&mw, 1).await;
    mw.window.close();
    assert!(mw.window.is_mapped());
    let alert = if let Some(visible) = mw.window.visible_dialog() {
        assert_eq!(&visible, alert.upcast_ref::<adw::Dialog>());
        alert
    } else {
        // Stock Adwaita may route a second close request to the modal's
        // Cancel response. It must not close the host or stack a new alert.
        done(&mw).await;
        assert_eq!(
            mw.inner.pending_attachments.borrow()[0].id,
            "attachment-first"
        );
        prompt(&mw, 1).await
    };
    let keys = keys(&mw);
    // The native response button stays the safe default. A held Return
    // must not reach the composer after that default action closes the alert.
    assert!(!press(&keys, gdk::Key::Return, 36));
    find_button(&alert, tr(mw.lang(), "cancel"))
        .unwrap()
        .emit_clicked();
    done(&mw).await;
    assert!(press(&keys, gdk::Key::Return, 36));
    release(&keys, gdk::Key::Return, 36);
    assert!(mw.window.is_mapped());
    assert!(text(&mw).is_empty());
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "attachment-first"
    );

    let alert = prompt(&mw, 1).await;
    assert!(!press(&keys, gdk::Key::Escape, 9));
    // The public close action follows the same Cancel response as Escape.
    assert!(alert.close());
    done(&mw).await;
    assert!(press(&keys, gdk::Key::Escape, 9));
    release(&keys, gdk::Key::Escape, 9);
    assert!(mw.window.is_mapped());
    assert_eq!(mw.inner.pending_attachments.borrow().len(), 1);

    let own_modal = adw::AlertDialog::new(Some("Another synthetic dialog"), None);
    own_modal.add_response("ok", "OK");
    own_modal.present(Some(&mw.window));
    mw.window.close();
    assert!(mw.window.is_mapped());
    if let Some(visible) = mw.window.visible_dialog() {
        assert_eq!(&visible, own_modal.upcast_ref::<adw::Dialog>());
        assert!(own_modal.close());
    }
    assert!(mw.inner.close_drafts.plan.borrow().is_none());
    done(&mw).await;

    // Move the file-only draft into the local stash and keep another
    // in the editor. Editing with the same length invalidates the consent.
    mw.select_history(B);
    let editor = mw.inner.input_view.buffer();
    editor.set_text("Do not display this draft!");
    let alert = prompt(&mw, 2).await;
    assert!(!alert.body().contains("display this draft"));
    editor.set_text("Do not discard this draft!");
    confirm(&mw, &alert);
    done(&mw).await;
    assert!(mw.window.is_mapped());
    assert_eq!(text(&mw), "Do not discard this draft!");
    assert!(mw.inner.pending_attachments.borrow().is_empty());

    mw.select_history(A);
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "attachment-first"
    );
    let alert = prompt(&mw, 2).await;
    // A replacement file in a pending chooser-like completion need
    // not change the count, but must make the old choice stale.
    mw.inner
        .pending_attachments
        .replace(vec![attachment("attachment-new")]);
    mw.refresh_attachments_strip();
    confirm(&mw, &alert);
    done(&mw).await;
    assert!(mw.window.is_mapped());
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "attachment-new"
    );

    let alert = prompt(&mw, 2).await;
    mw.select_history(B);
    mw.select_history(A);
    confirm(&mw, &alert);
    done(&mw).await;
    assert!(
        mw.window.is_mapped(),
        "returning to the same draft is a new visit"
    );

    let alert = prompt(&mw, 2).await;
    mw.select_history(C);
    assert!(text(&mw).is_empty() && mw.inner.pending_attachments.borrow().is_empty());
    confirm(&mw, &alert);
    done(&mw).await;
    assert!(
        mw.window.is_mapped(),
        "old confirmation cannot close a different visit"
    );
    // All nonempty drafts are now stashed. A fresh confirmation closes
    // precisely this fixture window without manually touching any draft.
    let alert = prompt(&mw, 2).await;
    confirm(&mw, &alert);
    wait_for("confirmed close affected only the first fixture", || {
        !mw.window.is_mapped()
    })
    .await;
    assert!(peer.window.is_mapped());
    assert_eq!(text(&peer), "Draft in a different window");
    assert_eq!(mw.inner.drafts.borrow().len(), 2);
    assert!(commands.try_recv().is_err() && other_commands.try_recv().is_err());
    peer.window.destroy();
}

async fn exercise_classic(app: &adw::Application) {
    let (mw, commands) = setup(app, "classic", "de", 1100);
    wait_for("Classic wide window is mapped", || {
        mw.window.is_mapped() && mw.window.width() == 1100
    })
    .await;
    let editor = mw.inner.input_view.buffer();
    editor.set_text("Nur im Entwurf");
    editor.place_cursor(&editor.iter_at_offset(5));
    mw.set_daemon_mode(true);
    mw.window.close();
    wait_for("hide mode hides without a warning", || {
        !mw.window.is_mapped()
    })
    .await;
    assert!(mw.window.visible_dialog().is_none());
    assert!(mw.inner.close_drafts.plan.borrow().is_none());
    assert_eq!(text(&mw), "Nur im Entwurf");
    assert_eq!(editor.cursor_position(), 5);
    mw.present();
    wait_for("reopened same local window", || mw.window.is_mapped()).await;

    mw.set_daemon_mode(false);
    let alert = prompt(&mw, 1).await;
    mw.set_daemon_mode(true);
    confirm(&mw, &alert);
    done(&mw).await;
    assert!(
        mw.window.is_mapped(),
        "mode change retired the old close confirmation"
    );
    assert_eq!(text(&mw), "Nur im Entwurf");
    mw.window.close();
    wait_for("future hide request retains normal behavior", || {
        !mw.window.is_mapped()
    })
    .await;
    assert!(mw.window.visible_dialog().is_none());
    assert!(commands.try_recv().is_err());
    mw.window.destroy();
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn draft_close_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.private-draft-close")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    crate::load_css(&Config::default().appearance);
    glib::MainContext::default().block_on(async {
        exercise_desktop(&app).await;
        exercise_classic(&app).await;
    });
}
