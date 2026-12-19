use super::*;
use crate::{config::Config, i18n::ResolvedLang as Lang, state::SessionState};
use std::time::Duration;

impl MainWindow {
    pub(in crate::ui) async fn exercise_history_opening(
        &self,
        rx: &async_channel::Receiver<UiCommand>,
        event: impl Fn(crate::state::BackendEvent),
        shot: impl Fn(&str),
    ) {
        use crate::state::BackendEvent;
        let old = self.active_id().unwrap();
        let buf = self.inner.input_view.buffer();
        let text = || {
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };
        let take = || match rx.try_recv().unwrap() {
            UiCommand::ResumeSession {
                selection,
                stored_id,
                for_spotlight: false,
                ..
            } => (selection, stored_id),
            _ => panic!("expected a history request, never a submission"),
        };
        let resumed = |t, id: &str| BackendEvent::SessionResumed {
            selection: t,
            owner: self.api(),
            live_id: id.into(),
            stored_id: id.into(),
            title: id.into(),
            messages: vec![],
            running: false,
            for_spotlight: false,
            execution_generation: 4,
        };
        while rx.try_recv().is_ok() {}
        buf.set_text("old chat draft");
        self.select_history("id0");
        let (first, id) = take();
        assert_eq!(id, "id0");
        assert!(self.inner.opening_banner.is_revealed());
        assert!(
            !self.inner.input_view.is_editable()
                && !self.inner.add_menu_btn.is_sensitive()
                && !self.inner.send_btn.is_sensitive()
        );
        self.send_or_stop();
        assert!(rx.try_recv().is_err());
        assert_eq!(text(), "old chat draft");
        glib::timeout_future(Duration::from_millis(330)).await;
        shot("chat-opening");
        self.select_history("id1");
        let (second, id) = take();
        assert_eq!(id, "id1");
        assert_ne!(first, second);
        event(resumed(first, "id0"));
        assert_eq!(self.active_id().as_deref(), Some(old.as_str()));
        assert!(self.inner.opening_banner.is_revealed());
        // Selecting a cached third chat cancels the last foreground request
        // even though it doesn't produce another read on the WebSocket.
        self.select_history(&old);
        assert!(rx.try_recv().is_err());
        event(resumed(second, "id1"));
        assert_eq!(self.active_id().as_deref(), Some(old.as_str()));
        assert!(!self.inner.opening_banner.is_revealed());
        assert_eq!(text(), "old chat draft");
        self.select_history("id2");
        let (third, _) = take();
        self.inner
            .opening_banner
            .emit_by_name::<()>("button-clicked", &[]);
        event(resumed(third, "id2"));
        assert_eq!(self.active_id().as_deref(), Some(old.as_str()));
        self.select_history("id3");
        let (last, _) = take();
        event(resumed(last, "id3"));
        assert_eq!(self.active_id().as_deref(), Some("id3"));
        assert!(self.inner.input_view.is_editable());
        assert!(!self.inner.opening_banner.is_revealed());
        assert!(text().is_empty());
        self.select_history(&old);
        assert_eq!(text(), "old chat draft");
        buf.set_text("");
        self.state().borrow_mut().live_sessions.remove("id3");
        assert!(rx.try_recv().is_err());
    }

    /// Operate real GTK widgets directly on the private test compositor.
    pub(in crate::ui) async fn exercise_composer(
        &self,
        rx: &async_channel::Receiver<UiCommand>,
        shot: impl Fn(&str),
    ) {
        let session = self.inner.state.borrow().main_session_id.clone().unwrap();
        let settle = || glib::timeout_future(Duration::from_millis(330));
        let input = self.inner.input_view.buffer();
        let text = || {
            input
                .text(&input.start_iter(), &input.end_iter(), false)
                .to_string()
        };
        let pending = || self.inner.pending_attachments.borrow().len();
        while rx.try_recv().is_ok() {}
        for n in 0..4 {
            self.add_attachment(Attachment {
                id: format!("file-{n}"),
                name: format!("attachment-{n}-{} .txt", "очень-длинное-名".repeat(7)),
                is_image: false,
                mime: "text/plain".into(),
                base64_data: String::new(),
                raw_bytes: vec![],
            });
        }
        assert!(self.inner.attachment_disclosure.is_visible());
        assert_eq!(
            self.inner.attachment_disclosure.label().as_deref(),
            Some("Ещё вложения: 2")
        );
        let strip = &self.inner.attachments_strip;
        assert!(strip.child_at_index(1).is_some() && strip.child_at_index(2).is_none());
        self.inner.attachment_disclosure.emit_clicked();
        assert!(strip.child_at_index(3).is_some() && strip.child_at_index(4).is_none());
        let fourth = strip
            .child_at_index(3)
            .unwrap()
            .child()
            .unwrap()
            .downcast::<gtk4::Box>()
            .unwrap()
            .last_child()
            .unwrap()
            .downcast::<gtk4::Button>()
            .unwrap();
        assert!(fourth.tooltip_text().unwrap().contains("attachment-3"));
        self.inner.attachment_disclosure.emit_clicked();
        assert!(strip.child_at_index(2).is_none());
        input.set_text("сохрани черновик");
        for (width, h) in [(410, 640), (550, 630), (768, 680), (1100, 740), (410, 640)] {
            self.window.set_default_size(width, h);
            settle().await;
            if self.inner.shell.is_collapsed() {
                self.inner.shell.set_show_sidebar(false)
            }
            self.inner.chat_split.set_show_sidebar(false);
            settle().await;
            assert!(
                self.window.width() <= width + 8,
                "requested {width}, got {}",
                self.window.width()
            );
            if width == 410 {
                shot("composer-410");
            }
            for widget in [
                self.inner.input_view.clone().upcast::<gtk4::Widget>(),
                self.inner.send_btn.clone().upcast(),
                self.inner.add_menu_btn.clone().upcast(),
            ] {
                assert!(widget.is_mapped());
                let b = widget.compute_bounds(&self.window).unwrap();
                assert!(
                    b.x() >= -1. && b.x() + b.width() <= self.window.width() as f32 + 1.,
                    "control outside viewport at {width}: {b:?}"
                );
            }
            assert_eq!(text(), "сохрани черновик");
            assert_eq!(pending(), 4);
        }
        self.toggle_sidebar();
        self.inner.inspector_btn.emit_clicked();
        settle().await;
        assert!(self.inner.chat_split.shows_sidebar());
        assert!(!self.inner.shell.shows_sidebar());
        shot("inspector-410");
        self.toggle_sidebar();
        settle().await;
        assert!(self.inner.shell.shows_sidebar());
        assert!(!self.inner.chat_split.shows_sidebar());
        self.inner.shell.set_show_sidebar(false);
        {
            let mut s = self.inner.state.borrow_mut();
            let sess = s.live_sessions.get_mut(&session).unwrap();
            sess.is_generating = true;
            sess.agent_status = AgentStatus::Tool("very long remote tool 名😀".repeat(45));
        }
        input.set_text("  ");
        self.refresh_status_only();
        settle().await;
        assert!(!self.inner.send_btn.is_sensitive());
        assert!(self.inner.stop_btn.is_visible());
        self.send_or_stop();
        assert!(rx.try_recv().is_err());
        assert_eq!(pending(), 4);
        input.set_text("коррекция");
        self.inner.send_btn.emit_clicked();
        let ui = rx.try_recv().unwrap();
        assert!(matches!(ui,UiCommand::SteerSession{text,..} if text=="коррекция"));
        assert_eq!(pending(), 4);
        assert!(self.inner.attachment_notice.is_visible());
        assert!(text().is_empty());
        settle().await;
        shot("composer-busy-410");
        self.inner.stop_btn.emit_clicked();
        assert!(matches!(
            rx.try_recv().unwrap(),
            UiCommand::Interrupt { .. }
        ));
        {
            let mut s = self.inner.state.borrow_mut();
            let sess = s.live_sessions.get_mut(&session).unwrap();
            sess.is_generating = false;
            sess.agent_status = AgentStatus::Idle;
            s.connection = ConnectionStatus::Disconnected;
        }
        input.set_text("после подключения");
        self.refresh_status_only();
        self.send_or_stop();
        assert_eq!(text(), "после подключения");
        assert_eq!(pending(), 4);
        assert!(rx.try_recv().is_err());
        self.inner.state.borrow_mut().connection = ConnectionStatus::Connected;
        input.set_text("/fixture");
        // An empty catalog triggers a read, not a submit or a file transfer.
        assert!(matches!(
            rx.try_recv().unwrap(),
            UiCommand::FetchCommandsCatalog
        ));
        self.refresh_status_only();
        assert!(self.inner.attachment_notice.is_visible());
        self.send_or_stop();
        assert!(
            matches!(rx.try_recv().unwrap(),UiCommand::ExecuteSlash{command,..} if command=="/fixture")
        );
        assert_eq!(pending(), 4);
        self.inner
            .state
            .borrow_mut()
            .live_sessions
            .get_mut(&session)
            .unwrap()
            .is_generating = false;
        input.set_text("после подключения");
        self.refresh_status_only();
        self.send_or_stop();
        assert!(
            matches!(rx.try_recv().unwrap(),UiCommand::SubmitPrompt{text,attachments,..} if text=="после подключения" && attachments.len()==4)
        );
        assert_eq!(pending(), 0);
        {
            let mut s = self.inner.state.borrow_mut();
            let sess = s.live_sessions.get_mut(&session).unwrap();
            sess.messages.clear();
            sess.is_generating = false;
            sess.agent_status = AgentStatus::Idle;
            sess.turn_started_at = None;
        }
        self.window.set_default_size(1100, 740);
        settle().await;
        self.inner.shell.set_show_sidebar(true);
        self.refresh_chat();
        settle().await;
    }
}

struct ConnectionCopy {
    lang: Lang,
    code: &'static str,
    connecting: &'static str,
    offline: &'static str,
    wait_files: &'static str,
}

const RU: ConnectionCopy = ConnectionCopy {
    lang: Lang::Ru,
    code: "ru",
    connecting: "Подключаемся. Черновик остаётся здесь.",
    offline: "Нет соединения. Черновик остаётся здесь.",
    wait_files: "Вложения останутся для следующего сообщения",
};

const EN: ConnectionCopy = ConnectionCopy {
    lang: Lang::En,
    code: "en",
    connecting: "Connecting. Your draft stays here.",
    offline: "Offline. Your draft stays here.",
    wait_files: "Attachments are kept for your next message",
};

const DE: ConnectionCopy = ConnectionCopy {
    lang: Lang::De,
    code: "de",
    connecting: "Verbindung wird aufgebaut. Dein Entwurf bleibt hier.",
    offline: "Keine Verbindung. Dein Entwurf bleibt hier.",
    wait_files: "Anhänge bleiben für deine nächste Nachricht erhalten",
};

#[test]
fn composer_connection_copy_distinguishes_waiting_from_loss_without_exposing_errors() {
    for copy in [RU, EN, DE] {
        let hint = |status, draft| composer_link_hint(copy.lang, &status, draft);
        assert_eq!(hint(ConnectionStatus::Connected, true), None);
        assert_eq!(hint(ConnectionStatus::Connected, false), None);
        assert_eq!(
            hint(ConnectionStatus::Connecting, true),
            Some(copy.connecting)
        );
        assert_eq!(
            hint(ConnectionStatus::Disconnected, true),
            Some(copy.offline)
        );
        assert_eq!(
            hint(
                ConnectionStatus::Error("private synthetic transport detail".into()),
                true
            ),
            Some(copy.offline)
        );
        assert_eq!(
            hint(ConnectionStatus::Connecting, false),
            Some(tr(copy.lang, "connecting"))
        );
        assert_eq!(
            hint(ConnectionStatus::Disconnected, false),
            Some(tr(copy.lang, "no_connection"))
        );
    }
}

async fn settle_notice() {
    glib::timeout_future(Duration::from_millis(220)).await;
}

async fn exercise_connection_notice(
    mw: &MainWindow,
    commands: &async_channel::Receiver<UiCommand>,
) {
    const ID: &str = "composer-connection-fixture";
    {
        let mut st = mw.state().borrow_mut();
        st.main_session_id = Some(ID.into());
        st.live_sessions.insert(
            ID.into(),
            SessionState {
                live_id: ID.into(),
                stored_id: ID.into(),
                title: "Synthetic composer chat".into(),
                ..Default::default()
            },
        );
    }
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let editor = &mw.inner.input_view;
    let buf = editor.buffer();
    let note = &mw.inner.attachment_notice;
    let send = &mw.inner.send_btn;
    let placeholder = &mw.inner.input_placeholder;
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let text = || buf.text(&buf.start_iter(), &buf.end_iter(), false);
    let connection = |status| {
        // Use the ordinary presentation path, not the backend event whose
        // existing reconnect behavior also fetches the slash catalogue.
        mw.state().borrow_mut().connection = status;
        mw.refresh_connection();
    };
    let generating = |yes| {
        mw.state()
            .borrow_mut()
            .live_sessions
            .get_mut(ID)
            .unwrap()
            .is_generating = yes;
        mw.refresh_status_only();
    };
    let visible = |expected: Option<&str>| {
        assert_eq!(note.is_visible(), expected.is_some());
        assert_eq!(note.text().as_str(), expected.unwrap_or(""));
        assert!(!note.is_focusable() && !note.is_selectable() && !note.uses_markup());
    };
    let tooltip = |expected: &str| assert_eq!(send.tooltip_text().as_deref(), Some(expected));
    let draft = "Keep the editor draft and selection locally";
    let assert_draft = || {
        assert_eq!(text().as_str(), draft);
        assert_eq!(buf.cursor_position(), 12);
        assert_eq!(
            buf.selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        assert!(focus()
            .is_some_and(|w| w == *editor.upcast_ref::<gtk4::Widget>() || w.is_ancestor(editor)));
    };

    for (style, width, copy) in [
        ("desktop", 410, RU),
        ("classic", 410, DE),
        ("desktop", 1100, EN),
        ("classic", 1100, RU),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = copy.code.into();
            st.connection = ConnectionStatus::Disconnected;
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        for _ in 0..96 {
            if (mw.window.width() - width).abs() <= 8 {
                break;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        assert!((mw.window.width() - width).abs() <= 8);
        settle_notice().await;

        assert_eq!(text().as_str(), "");
        assert!(placeholder.is_visible() && !send.is_sensitive());
        tooltip(tr(copy.lang, "no_connection"));
        visible(None);
        connection(ConnectionStatus::Connecting);
        visible(None);
        mw.refresh_status_only(); // the existing offline status path re-renders controls
        tooltip(tr(copy.lang, "connecting"));
        assert!(placeholder.is_visible() && !send.is_sensitive());

        assert!(editor.grab_focus());
        buf.set_text(draft);
        buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
        visible(Some(copy.connecting));
        tooltip(copy.connecting);
        assert!(!placeholder.is_visible() && !send.is_sensitive());
        settle_notice().await;
        for w in [
            note.upcast_ref::<gtk4::Widget>(),
            editor.upcast_ref(),
            send.upcast_ref(),
            mw.inner.add_menu_btn.upcast_ref(),
        ] {
            assert!(w.is_mapped());
            let bounds = w.compute_bounds(&mw.window).unwrap();
            assert!(bounds.width() > 0. && bounds.height() > 0.);
            assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32);
        }
        assert_draft();
        connection(ConnectionStatus::Disconnected);
        visible(Some(copy.offline));
        mw.refresh_status_only();
        tooltip(copy.offline);
        assert_draft();
        connection(ConnectionStatus::Error(
            "synthetic transport detail, not for the draft note".into(),
        ));
        visible(Some(copy.offline));
        assert_draft();

        mw.add_attachment(Attachment {
            id: "composer-file-fixture".into(),
            name: "local-fixture.txt".into(),
            mime: "text/plain".into(),
            is_image: false,
            base64_data: "Zml4dHVyZQ==".into(),
            raw_bytes: b"fixture".to_vec(),
        });
        connection(ConnectionStatus::Connected);
        visible(None); // connection callback, no edit and no transcript reload
        assert!(
            !send.is_sensitive(),
            "a passive connection refresh must not enable Send"
        );
        mw.refresh_status_only();
        assert!(send.is_sensitive() && !mw.inner.stop_btn.is_visible());
        assert_draft();
        assert_eq!(
            mw.inner.pending_attachments.borrow()[0].raw_bytes,
            b"fixture"
        );

        // A staged file alone is still a draft, even with the placeholder.
        buf.set_text("");
        connection(ConnectionStatus::Connecting);
        visible(Some(copy.connecting));
        mw.refresh_status_only();
        assert!(placeholder.is_visible() && !send.is_sensitive());
        connection(ConnectionStatus::Disconnected);
        visible(Some(copy.offline));
        generating(true);
        assert!(!send.is_sensitive() && !mw.inner.stop_btn.is_visible());
        connection(ConnectionStatus::Connected);
        visible(Some(copy.wait_files));
        assert!(
            !mw.inner.stop_btn.is_visible(),
            "a passive connection refresh must not re-arm Stop"
        );
        mw.refresh_status_only();
        tooltip(copy.wait_files);
        assert!(mw.inner.stop_btn.is_visible() && !send.is_sensitive());
        generating(false);
        visible(None);
        assert!(send.is_sensitive() && !mw.inner.stop_btn.is_visible());

        // Preserve the connected slash-files message without asking for
        // suggestions: a slash with arguments does not open that menu.
        buf.set_text("/fixture with arguments");
        visible(Some(copy.wait_files));
        connection(ConnectionStatus::Connecting);
        visible(Some(copy.connecting));
        connection(ConnectionStatus::Connected);
        visible(Some(copy.wait_files));
        assert_eq!(text().as_str(), "/fixture with arguments");
        buf.set_text("");
        connection(ConnectionStatus::Disconnected);
        visible(Some(copy.offline));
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
        assert!(mw.inner.pending_attachments.borrow().is_empty());
        visible(None);
        assert!(placeholder.is_visible() && !send.is_sensitive());
        assert!(
            commands.try_recv().is_err(),
            "changing local connection hints never queues work"
        );
        eprintln!(
            "{style} {}: {width}px, empty/text/files-only and busy/slash transitions",
            copy.code
        );
    }

    mw.start_local_new_chat();
    buf.set_text("First local draft");
    visible(Some(RU.offline));
    connection(ConnectionStatus::Connected);
    visible(None);
    mw.refresh_status_only();
    assert!(
        !send.is_sensitive(),
        "a connected badge does not prove a first-submit route"
    );
    assert_eq!(text().as_str(), "First local draft");
    assert!(commands.try_recv().is_err());
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn composer_connection_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.composer-connection-workflows")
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
        settle_notice().await;
        exercise_connection_notice(&mw, &commands).await;
    });
}
