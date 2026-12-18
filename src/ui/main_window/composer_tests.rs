use super::*;
use std::time::Duration;

impl MainWindow {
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
