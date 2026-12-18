use super::*;
use crate::{config::Config, state::SessionState};
use std::time::Duration;

async fn settle() {
    glib::timeout_future(Duration::from_millis(365)).await;
}

impl SpotlightWindow {
    /// Runs on the GTK workflow's private display. The channel emulates the
    /// screenshot portal, so no host screen or agent account is accessed.
    pub(crate) async fn exercise(app: &adw::Application, shot: impl Fn(&gtk4::Window, &str)) {
        let config = Config {
            language: "ru".into(),
            ..Default::default()
        };
        let mut state = AppState::new(config);
        state.connection = ConnectionStatus::Connected;
        let st = Rc::new(RefCell::new(state));
        let (tx, rx) = async_channel::unbounded();
        let sp = Self::new(app, st.clone(), tx);
        sp.toggle();
        settle().await;
        shot(&sp.window, "spotlight");
        assert!(Config::config_path().starts_with(std::env::temp_dir()));
        sp.inner.status_dot.emit_clicked();
        settle().await;
        let menu = sp.inner.chooser.upgrade().expect("preset menu");
        assert!(menu.is_mapped());
        menu.popdown();
        settle().await;
        let draft = "Черновик";
        sp.inner.entry.set_text(draft);
        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert_eq!(sp.inner.look.borrow().base, *id);
            assert_eq!(sp.inner.entry.text(), draft);
            assert!(sp.window.is_mapped());
            assert!(
                sp.inner.card.height() < 85,
                "idle {id} reserved {}px",
                sp.inner.card.height()
            );
            shot(&sp.window, &format!("spotlight-{id}-input"));
        }
        sp.select_design("minimal");
        assert_eq!(Config::load_or_create().spotlight.preset, "minimal");
        let entry = &sp.inner.entry;
        let send = &sp.inner.send_btn;
        let prompt = "Объясни, что изменилось на экране";
        entry.set_text(prompt);
        sp.inner.screenshot_toggle.set_active(true);
        settle().await;
        shot(&sp.window, "spotlight-screen");
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(first),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("capture expected")
        };
        assert!(sp.window.is_mapped());
        sp.complete_captured_prompt(first, None);
        settle().await;
        assert!(sp.window.is_mapped() && entry.is_editable() && send.is_sensitive());
        assert_eq!(entry.text(), prompt);
        assert!(rx.try_recv().is_err());
        shot(&sp.window, "spotlight-failed");
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(second),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        sp.interrupt();
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(third),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        sp.complete_captured_prompt(second, None);
        assert!(sp.capturing() && rx.try_recv().is_err());
        let img = image::RgbImage::from_pixel(100, 50, image::Rgb([120, 130, 220]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let att = Attachment {
            id: "fixture".into(),
            name: "screen.png".into(),
            mime: "image/png".into(),
            is_image: true,
            base64_data: String::new(),
            raw_bytes: bytes.into_inner(),
        };
        sp.complete_captured_prompt(third, Some(att));
        settle().await;
        assert!(sp.window.is_mapped() && sp.inner.status_revealer.reveals_child());
        assert!(!sp.inner.card.has_css_class("capturing"));
        assert!(
            matches!(rx.try_recv(),Ok(UiCommand::SubmitPrompt{for_spotlight:true, text,attachments,..}) if text==prompt && attachments.len()==1)
        );
        shot(&sp.window, "spotlight-thinking");
        let user = st.borrow_mut().pending_spotlight_user_msg.take().unwrap();
        let mut answer = user.clone();
        answer.id = "test".into();
        answer.role = MessageRole::Assistant;
        answer.attachments.clear();
        answer.text="**Появилось новое меню проекта.**\n\nТеперь можно открыть чат в новом окне или создать ветку, сохранив исходную переписку.".to_string();
        st.borrow_mut().live_sessions.insert(
            "sample".into(),
            SessionState {
                live_id: "sample".into(),
                stored_id: "sample".into(),
                messages: vec![user, answer],
                ..Default::default()
            },
        );
        st.borrow_mut().spotlight_session_id = Some("sample".into());
        sp.refresh_response();
        settle().await;
        assert!(sp.inner.copy_btn.is_visible() && sp.inner.open_main_btn.is_visible());
        shot(&sp.window, "spotlight-answer");
        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert_eq!(sp.inner.look.borrow().base, *id);
            assert!(
                sp.inner.screenshot_toggle.is_active() && sp.inner.screenshot_toggle.is_visible()
            );
            assert!(sp.inner.last_answer.borrow().is_some());
            shot(&sp.window, &format!("spotlight-{id}-answer"));
        }
        sp.select_design("minimal");
        let style = adw::StyleManager::default();
        style.set_color_scheme(adw::ColorScheme::ForceDark);
        settle().await;
        shot(&sp.window, "spotlight-dark");
        {
            let mut state = st.borrow_mut();
            let s = state.live_sessions.get_mut("sample").unwrap();
            s.is_generating = true;
            s.agent_status = AgentStatus::Thinking;
            s.messages[1].thinking = "Проверяю…".into();
        }
        sp.refresh_response();
        let question = sp.inner.response_box.first_child().unwrap();
        for _ in 0..60 {
            st.borrow_mut()
                .live_sessions
                .get_mut("sample")
                .unwrap()
                .messages[1]
                .text
                .push_str("\n\nПроверка прокрутки");
            sp.queue_stream_update();
        }
        settle().await;
        assert_eq!(sp.inner.response_box.first_child().unwrap(), question);
        let adjustment = sp.inner.response_scroll.vadjustment();
        assert!(adjustment.upper() > adjustment.page_size());
        adjustment.set_value(0.);
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .messages[1]
            .text
            .push_str("…");
        sp.queue_stream_update();
        settle().await;
        assert!(adjustment.value() < 2.);
        assert!(sp.window.height() <= st.borrow().config.spotlight.max_height);
        shot(&sp.window, "spotlight-long");
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .is_generating = false;
        sp.dismiss();
        sp.present();
        settle().await;
        assert!(sp.window.is_visible() && !sp.inner.closing.get());
        st.borrow_mut().config.appearance.animations_enabled = false;
        sp.sync_preferences();
        sp.reset_session();
        st.borrow_mut().connection = ConnectionStatus::Disconnected;
        sp.refresh_connection();
        entry.set_text("unsent");
        send.emit_clicked();
        assert_eq!(entry.text(), "unsent");
        assert!(rx.try_recv().is_err() && !send.is_sensitive());
        settle().await;
        shot(&sp.window, "spotlight-offline");
        sp.window.set_visible(false);
        style.set_color_scheme(adw::ColorScheme::ForceLight);
    }
}
