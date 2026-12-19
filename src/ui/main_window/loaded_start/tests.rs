use super::*;
use crate::{
    config::Config,
    desktop_api::{Api, Rpc},
    state::{ChatMessage, ConnectionStatus, MessageRole, SavedIdentity, UiCommand},
    ui::main_window::MainWindow,
};
use gtk4::glib;
use libadwaita as adw;
use std::{cell::RefCell, rc::Rc, time::Duration};

async fn settle() {
    glib::timeout_future(Duration::from_millis(215)).await;
}

async fn wait_for(why: &str, condition: impl Fn() -> bool) {
    for _ in 0..88 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(condition(), "{why}");
}

fn widget_with<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &gtk4::Widget,
    pred: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Some(w) = root.downcast_ref::<T>().filter(|w| pred(w)) {
        return Some(w.clone());
    }
    let mut next = root.first_child();
    while let Some(w) = next {
        if let Some(w) = widget_with(&w, pred) {
            return Some(w);
        }
        next = w.next_sibling();
    }
    None
}

fn start(mw: &MainWindow) -> Option<gtk4::Widget> {
    mw.inner
        .messages_box
        .first_child()
        .filter(|w| w.has_css_class(CLASS))
}

fn session(id: &str, identity: Option<SavedIdentity>, messages: Vec<ChatMessage>) -> SessionState {
    SessionState {
        live_id: id.into(),
        stored_id: id.into(),
        title: id.into(),
        saved_identity: identity,
        messages,
        ..Default::default()
    }
}

fn reply(n: usize) -> ChatMessage {
    ChatMessage::plain(
        format!("marker-fixture-row-{n}"),
        MessageRole::Assistant,
        format!(
            "Body {n}. {}\n\nA second mounted paragraph for this row.",
            "A wrapped visible line of entirely synthetic test text. ".repeat(5)
        ),
    )
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    const SAVED: &str = "loaded-marker-resumed-fixture";
    const LOCAL: &str = "loaded-marker-unrestored-fixture";
    const EMPTY: &str = "loaded-marker-empty-fixture";
    const NOTICE: &str = "loaded-marker-notice-fixture";

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut no_requests) = tokio::sync::mpsc::channel::<Rpc>(8);
    let api = {
        let _runtime = rt.enter();
        Api::new(
            "ws://127.0.0.1:32178/api/ws",
            false,
            Some("loaded-marker-synthetic".into()),
            "default",
            rpc,
        )
        .unwrap()
    };
    let restored = SavedIdentity {
        instance: mw.state().borrow().config.hermes.active_instance_id.clone(),
        owner: api.saved_history_owner().unwrap(),
    };
    {
        let mut st = mw.state().borrow_mut();
        st.desktop_api = Some(api);
        st.connection = ConnectionStatus::Connected;
        st.main_session_id = Some(SAVED.into());
        let mut visible = (0..20).map(reply).collect::<Vec<_>>();
        visible.last_mut().unwrap().is_streaming = true;
        let mut chat = session(SAVED, Some(restored.clone()), visible);
        chat.restore_turn(true);
        st.live_sessions.insert(SAVED.into(), chat);
        st.live_sessions
            .insert(LOCAL.into(), session(LOCAL, None, vec![reply(100)]));
        st.live_sessions
            .insert(EMPTY.into(), session(EMPTY, Some(restored.clone()), vec![]));
        st.live_sessions.insert(
            NOTICE.into(),
            session(
                NOTICE,
                Some(restored),
                vec![ChatMessage::plain(
                    "loaded-marker-notice-row".into(),
                    MessageRole::Notice(crate::transcript::Notice {
                        kind: crate::transcript::Kind::Process,
                        title: "Synthetic background status".into(),
                        process_id: None,
                    }),
                    "Notice body isn't a loaded conversation message.".into(),
                )],
            ),
        );
    }
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let scroller = &mw.inner.messages_scroll;
    let adjustment = scroller.vadjustment();
    let end = || (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
    let at_end = || (adjustment.value() - end()).abs() < 2.;
    let editor = &mw.inner.input_view;
    let buf = editor.buffer();
    mw.retranslate();
    buf.set_text("Draft of the local test remains intact");
    settle().await;

    for (style, lang, width) in [
        ("desktop", "ru", 410),
        ("classic", "de", 410),
        ("desktop", "en", 1100),
        ("classic", "ru", 1100),
    ] {
        {
            let mut s = mw.state().borrow_mut();
            s.config.appearance.ui_style = style.into();
            s.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        settle().await;
        scroller.emit_scroll_child(gtk4::ScrollType::Start, false);
        wait_for("at the first loaded row", || {
            (adjustment.value() - adjustment.lower()).abs() < 2.
        })
        .await;
        let marker = start(mw).expect("a single start marker before the first restored row");
        let text = widget_with::<gtk4::Label>(&marker, &|_| true).unwrap();
        assert_eq!(text.text().as_str(), title(mw.lang()));
        assert!(!marker.is_focusable() && !text.is_selectable() && !text.is_focusable());
        assert!(!text.uses_markup());
        let bounds = marker
            .compute_bounds(&mw.window)
            .expect("native allocation for marker");
        assert!(bounds.height() > 0. && bounds.height() < 48.);
        assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32);
        assert!(mw.window.width() <= width + 8);
        mw.refresh_chat();
        assert_eq!(
            start(mw).as_ref(),
            Some(&marker),
            "an unchanged update doesn't recreate the marker"
        );

        assert!(editor.grab_focus());
        buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
        assert!(mw.open_chat_find());
        let find = &mw.inner.chat_find.root;
        let query = widget_with::<gtk4::SearchEntry>(find.upcast_ref(), &|_| true).unwrap();
        let count =
            widget_with::<gtk4::Label>(find.upcast_ref(), &|w| w.has_css_class("chat-find-count"))
                .unwrap();
        query.set_text(text.text().as_str());
        query.emit_by_name::<()>("search-changed", &[]);
        wait_for("Find does not index the boundary label", || {
            count.text().as_str() == mw.lang().t("Нет совпадений", "No matches", "Keine Treffer")
        })
        .await;
        query.set_text("Body 0.");
        query.emit_by_name::<()>("search-changed", &[]);
        wait_for("Find still indexes real bodies", || {
            count.text().as_str() == "1/1"
        })
        .await;
        assert!(mw.close_focused_chat_find());
        settle().await;
        assert_eq!(buf.cursor_position(), 12);
        assert_eq!(
            buf.selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        assert_eq!(
            buf.text(&buf.start_iter(), &buf.end_iter(), false),
            "Draft of the local test remains intact"
        );
    }

    // Reader position is still measured against a real row, not the marker.
    let row_at = || {
        let mut row = start(mw).unwrap();
        for _ in 0..7 {
            row = row.next_sibling().unwrap();
        }
        row
    };
    let row_top =
        |w: &gtk4::Widget| f64::from(w.compute_bounds(&mw.inner.messages_clamp).unwrap().y());
    scroller.emit_scroll_child(gtk4::ScrollType::Start, false);
    settle().await;
    let row = row_at();
    let real_text = widget_with::<gtk4::Label>(&row, &|w| w.is_selectable()).unwrap();
    assert!(real_text.grab_focus());
    real_text.select_region(3, 10);
    settle().await;
    adjustment.set_value(row_top(&row) + 7.);
    settle().await;
    let y = adjustment.value();
    let inset = y - row_top(&row);
    assert!(!mw.inner.latest_scroll.follow.get());
    let old_marker = start(mw).unwrap();
    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions
            .get_mut(SAVED)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .text
            .push_str(&format!(
                "\n\n{}",
                "Extra visible stream content.".repeat(80)
            ));
    }
    mw.update_streaming_delta();
    settle().await;
    assert_eq!(start(mw).as_ref(), Some(&old_marker));
    assert_eq!(real_text.selection_bounds(), Some((3, 10)));
    assert!((adjustment.value() - y).abs() < 2.);

    assert!(editor.grab_focus());
    // The test deliberately selected the transcript above; GTK's PRIMARY
    // moves to that selection. Make a fresh editor selection for remount.
    buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
    {
        let mut st = mw.state().borrow_mut();
        let selected = st.live_sessions.get_mut(SAVED).unwrap();
        selected.messages.last_mut().unwrap().is_streaming = false;
        selected.is_generating = false;
    }
    mw.refresh_chat();
    settle().await;
    assert!(!mw.inner.latest_scroll.follow.get());
    assert!((adjustment.value() - row_top(&row_at()) - inset).abs() < 2.);
    assert!(mw.inner.latest_scroll.button.is_visible());
    mw.inner.latest_scroll.button.emit_clicked();
    wait_for(
        "the existing latest jump still reaches the final reply",
        || at_end() && !mw.inner.latest_scroll.button.is_visible(),
    )
    .await;
    assert!(start(mw).is_some());
    assert_eq!(
        buf.selection_bounds()
            .map(|(a, b)| (a.offset(), b.offset())),
        Some((3, 12))
    );

    // A cached switch to a new, empty, or notice-only conversation must
    // not inherit the restored chat's decorative boundary.
    for id in [LOCAL, EMPTY, NOTICE] {
        mw.select_history(id);
        settle().await;
        assert!(start(mw).is_none());
    }
    mw.select_history(SAVED);
    settle().await;
    assert!(start(mw).is_some());
    assert_eq!(
        buf.text(&buf.start_iter(), &buf.end_iter(), false),
        "Draft of the local test remains intact"
    );
    assert!(commands.try_recv().is_err());
    assert!(no_requests.try_recv().is_err());
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn loaded_start_workflows() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.loaded-start-workflows")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let st = Rc::new(RefCell::new(AppState::new(cfg)));
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, st, tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        settle().await;
        exercise(&mw, &commands).await;
    });
}
