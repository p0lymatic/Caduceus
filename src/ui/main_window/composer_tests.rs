use super::*;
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
