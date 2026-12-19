use super::*;
use crate::state::{BackendEvent, SessionState};
use std::time::Duration;

#[test]
fn actual_below_fold_not_the_number_of_messages() {
    let g = Geometry {
        lower: 10.,
        upper: 810.,
        page: 300.,
        value: 420.,
    };
    assert_eq!(g.end(), 510.);
    assert_eq!(g.gap(), 90.);
    assert_eq!(g.bound(1000.), 510.);
    assert_eq!(g.bound(0.), 10.);
    assert_eq!(Geometry { value: 510., ..g }.gap(), 0.);
    assert_eq!(
        Geometry {
            upper: 210.,
            value: 10.,
            ..g
        }
        .end(),
        10.
    );
    assert_eq!(Geometry { value: 100., ..g }.extent(), g.extent());
}

fn chat(id: &str, count: usize, running: bool) -> SessionState {
    let mut messages = (0..count)
        .map(|i| {
            ChatMessage::plain(
                format!("{id}-row-{i}"),
                MessageRole::Assistant,
                format!(
                    "Row {i}. {}\n\nSecond visible paragraph.",
                    "A wrapped line preserves a real reading point when the window changes width. "
                        .repeat(3)
                ),
            )
        })
        .collect::<Vec<_>>();
    if running {
        messages.last_mut().unwrap().is_streaming = true;
    }
    let mut s = SessionState {
        live_id: id.into(),
        stored_id: id.into(),
        title: id.into(),
        messages,
        ..Default::default()
    };
    s.restore_turn(running);
    s
}

async fn wait_for(why: &str, cond: impl Fn() -> bool) {
    for _ in 0..70 {
        if cond() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(cond(), "{why}");
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(240)).await;
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_latest_scroll(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
    ) {
        const A: &str = "latest-fixture-a";
        const B: &str = "latest-fixture-b";
        let backup = {
            let mut s = self.state().borrow_mut();
            let mut next = AppState::new(s.config.clone());
            next.connection = ConnectionStatus::Connected;
            next.config.language = "ru".into();
            next.config.appearance.ui_style = "desktop".into();
            next.main_session_id = Some(A.into());
            next.live_sessions.insert(A.into(), chat(A, 27, true));
            next.live_sessions.insert(B.into(), chat(B, 19, false));
            std::mem::replace(&mut *s, next)
        };
        let drawers = (
            self.inner.shell.shows_sidebar(),
            self.inner.chat_split.shows_sidebar(),
        );
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        self.window.set_default_size(410, 640);
        self.retranslate();
        let scroll = &self.inner.latest_scroll;
        let adj = self.inner.messages_scroll.vadjustment();
        let g = || Geometry::read(&adj).unwrap();
        let at_end = || Geometry::read(&adj).is_some_and(|g| g.gap() <= END_EPS);
        let row = |i| {
            scroll
                .mounted
                .borrow()
                .bounds(i, &self.inner.messages_clamp, &self.inner.messages_box)
                .unwrap()
                .0
        };
        wait_for(
            "the selected chat initially shows its last loaded message",
            || at_end() && Geometry::read(&adj).is_some_and(|g| g.end() > 1000.),
        )
        .await;
        assert!(!scroll.button.is_visible());
        while commands.try_recv().is_ok() {}

        let buffer = self.inner.input_view.buffer();
        let draft = "private synthetic draft stays here";
        buffer.set_text(draft);
        assert!(self.inner.input_view.grab_focus());
        buffer.select_range(&buffer.iter_at_offset(12), &buffer.iter_at_offset(3));
        self.inner.pending_attachments.replace(vec![Attachment {
            id: "latest-file".into(),
            name: "fixture-file.txt".into(),
            mime: "text/plain".into(),
            base64_data: String::new(),
            raw_bytes: Vec::new(),
            is_image: false,
        }]);
        self.refresh_attachments_strip();
        settle().await;
        let check_draft = || {
            assert_eq!(
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                draft
            );
            assert_eq!(buffer.cursor_position(), 12);
            assert_eq!(
                buffer
                    .selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
                Some((3, 12))
            );
            assert_eq!(self.inner.pending_attachments.borrow()[0].id, "latest-file");
        };

        // Move via the native adjustment (as a real scroll-bar would) and
        // keep the same rendered row while the application accepts deltas.
        adj.set_value(row(7) + 8.);
        let y = adj.value();
        assert!(!scroll.follow.get() && scroll.button.is_visible());
        assert_eq!(scroll.label.text(), "К последним");
        let delta = |words: &str| {
            self.inner.stream_render_at.replace(None);
            event(BackendEvent::MessageDelta {
                session_id: A.into(),
                turn: Default::default(),
                text: Some(words.into()),
            });
        };
        let upper = g().upper;
        delta(&format!("\n\n{}", "Live synthetic growth. ".repeat(60)));
        wait_for("live reply grows against the private event fixture", || {
            g().upper > upper + 40.
        })
        .await;
        settle().await;
        assert!(
            (adj.value() - y).abs() < 2.,
            "live reply moved someone reading far above"
        );
        assert!(!scroll.follow.get() && scroll.button.is_visible());

        // Recreate rows and change heights above the view; numeric Y alone
        // would show a different message, so assert the actual visible row.
        {
            let mut s = self.state().borrow_mut();
            let chat = s.live_sessions.get_mut(A).unwrap();
            chat.messages[2].text.push_str(&format!(
                "\n\n{}",
                "Extra paragraph above reading. ".repeat(44)
            ));
        }
        self.refresh_chat();
        wait_for("same row and inset survive recreation", || {
            (adj.value() - (row(7) + 8.)).abs() < 2. && adj.value() > y + 30.
        })
        .await;
        assert!(!scroll.follow.get());

        for (style, lang, width, title) in [
            ("desktop", "ru", 410, "К последним"),
            ("classic", "en", 1100, "Jump to latest"),
            ("classic", "de", 410, "Zu den neuesten"),
            ("desktop", "de", 1100, "Zu den neuesten"),
        ] {
            {
                let mut s = self.state().borrow_mut();
                s.config.appearance.ui_style = style.into();
                s.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            assert_eq!(scroll.label.text(), title);
            assert!(!scroll.follow.get() && scroll.button.is_mapped());
            let bounds = scroll.button.compute_bounds(&self.window).unwrap();
            assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= self.window.width() as f32);
            assert!(
                (adj.value() - (row(7) + 8.)).abs() < 2.,
                "resize changed the reading row"
            );
        }
        check_draft();

        // Pointer activation must not move GTK focus away from the editor,
        // alter its selection, or trigger Send/Stop. New deltas then follow.
        assert!(!scroll.button.gets_focus_on_click());
        assert!(self.inner.input_view.grab_focus());
        let prior_focus = gtk4::prelude::GtkWindowExt::focus(&self.window);
        scroll.button.emit_clicked();
        wait_for("jump brings the viewport to the physical end", || {
            at_end() && !scroll.button.is_visible()
        })
        .await;
        assert!(scroll.follow.get());
        assert_eq!(
            gtk4::prelude::GtkWindowExt::focus(&self.window),
            prior_focus
        );
        check_draft();
        let upper = g().upper;
        delta(&format!("\n\n{}", "Followed synthetic tail. ".repeat(80)));
        wait_for("tail growth remains followed", || {
            g().upper > upper + 40. && at_end()
        })
        .await;
        assert!(!scroll.button.is_visible());

        // A same-frame wheel request wins over a queued end snap.
        self.request_latest_motion();
        self.manual_latest_motion(Motion::Earlier);
        adj.set_value(row(6) + 5.);
        let y = adj.value();
        settle().await;
        assert!(!scroll.follow.get() && (adj.value() - y).abs() < 2.);

        // A geometry clamp is not a user's decision to follow.
        let original = {
            let mut s = self.state().borrow_mut();
            let current = s.live_sessions.get_mut(A).unwrap();
            std::mem::replace(&mut current.messages, chat(A, 1, false).messages)
        };
        self.refresh_chat();
        wait_for("shorter document has nothing below", || {
            at_end() && !scroll.button.is_visible()
        })
        .await;
        assert!(!scroll.follow.get());
        self.state()
            .borrow_mut()
            .live_sessions
            .get_mut(A)
            .unwrap()
            .messages = original;
        self.refresh_chat();
        wait_for(
            "growing mounted rows give the shortcut back without following",
            || scroll.button.is_visible() && g().gap() > SHOW_GAP,
        )
        .await;
        assert!(!scroll.follow.get());

        // A real native modal suspends the local button and viewport
        // writes, even as the chat receives data. Closing it restores
        // the affordance without waiting for any new scroll or message.
        wait_for("the previous layout has settled", || !scroll.reflow.get()).await;
        let y = row(6) + 5.;
        adj.set_value(y);
        assert!((adj.value() - y).abs() < 2. && !scroll.follow.get());
        let dialog = adw::AlertDialog::new(Some("Local fixture"), None);
        dialog.add_response("dismiss", "Dismiss");
        dialog.present(Some(&self.window));
        wait_for("the native modal owns interaction", || {
            self.window.visible_dialog().is_some() && !scroll.button.is_visible()
        })
        .await;
        scroll.button.emit_clicked();
        delta("\n\nReply growth behind the modal is only local.");
        settle().await;
        assert!(!scroll.follow.get() && (adj.value() - y).abs() < 2.);
        assert!(dialog.close());
        wait_for("dismissal returns the local latest action", || {
            self.window.visible_dialog().is_none() && scroll.button.is_visible()
        })
        .await;
        settle().await;
        assert!(
            !scroll.follow.get() && (adj.value() - y).abs() < 2.,
            "closing a dialog changed reading position {y} → {}",
            adj.value()
        );

        // Find owns the same viewport. A scheduled bottom motion and a
        // retained old button signal cannot steal its reading position.
        adj.set_value(row(5) + 6.);
        let y = adj.value();
        scroll.follow.set(true);
        self.request_latest_motion();
        assert!(self.open_chat_find());
        scroll.button.emit_clicked();
        delta(&format!(
            "\n\n{}",
            "Growth while Find owns the viewport. ".repeat(48)
        ));
        settle().await;
        assert!(self.inner.chat_find.active() && !scroll.button.is_visible());
        assert!(!scroll.follow.get() && (adj.value() - y).abs() < 2.);
        assert!(self.close_focused_chat_find());
        settle().await;
        assert!(scroll.button.is_visible() && !scroll.follow.get());
        // A stock focus-driven adjustment may reach the end without
        // asking to follow. Explicit wheel-down/End then has no numeric
        // change to observe, but must re-arm even in that case.
        adj.set_value(g().end());
        assert!(!scroll.follow.get() && !scroll.button.is_visible());
        self.inner
            .messages_scroll
            .emit_scroll_child(gtk4::ScrollType::End, false);
        assert!(scroll.follow.get() && !scroll.button.is_visible());
        adj.set_value(row(5) + 6.);
        let controllers = self
            .inner
            .messages_scroll
            .vscrollbar()
            .observe_controllers();
        let thumb_press = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i).and_downcast::<gtk4::GestureClick>())
            .find(|g| g.propagation_phase() == gtk4::PropagationPhase::Capture)
            .expect("our native scrollbar observer");
        thumb_press.emit_by_name::<()>("pressed", &[&1_i32, &3_f64, &3_f64]);
        // A held thumb can outlive animated wheel events. Click's stop
        // signal (distance/time threshold) is not the end of that drag.
        thumb_press.emit_by_name::<()>("stopped", &[]);
        glib::timeout_future(MANUAL_SETTLE + Duration::from_millis(70)).await;
        assert!(scroll.scrollbar_held.get());
        adj.set_value(g().end());
        assert!(
            scroll.follow.get(),
            "a long actual scrollbar drag to the end re-arms"
        );
        thumb_press.emit_by_name::<()>("released", &[&1_i32, &3_f64, &3_f64]);
        assert!(!scroll.scrollbar_held.get());
        adj.set_value(row(5) + 6.);
        assert!(!scroll.follow.get() && scroll.button.is_visible());

        // Keyboard focus lands in a neutral, still-mounted native view
        // after the button vanishes, not on the busy composer's Stop.
        assert!(scroll.button.grab_focus());
        scroll.button.emit_clicked();
        wait_for("keyboard jump reaches bottom", || {
            at_end() && !scroll.button.is_visible()
        })
        .await;
        let focused = gtk4::prelude::GtkWindowExt::focus(&self.window).unwrap();
        assert_eq!(
            focused,
            *self.inner.messages_scroll.upcast_ref::<gtk4::Widget>()
        );
        assert!(self.is_current_generating());
        assert!(commands.try_recv().is_err());

        // A selectable label may be the focused GTK descendant when a
        // real live update replaces the body or a final render clears rows.
        // Destroy it while focused, then pass through a strict native frame.
        let focus_streaming_label = || {
            let body = self.inner.streaming_body_box.borrow();
            let label = body
                .as_ref()
                .unwrap()
                .first_child()
                .and_downcast::<gtk4::Label>()
                .unwrap();
            assert!(label.is_selectable() && label.grab_focus());
            assert_eq!(
                gtk4::prelude::GtkWindowExt::focus(&self.window).as_ref(),
                Some(label.upcast_ref())
            );
            label.downgrade()
        };
        let still_scroller = || {
            gtk4::prelude::GtkWindowExt::focus(&self.window).as_ref()
                == Some(self.inner.messages_scroll.upcast_ref())
        };
        let editor_snapshot = || {
            (
                buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                buffer.cursor_position(),
                buffer
                    .selection_bounds()
                    .map(|(a, b)| (a.offset(), b.offset())),
                self.inner
                    .pending_attachments
                    .borrow()
                    .iter()
                    .map(|a| a.id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let retired = focus_streaming_label();
        // GTK can transfer PRIMARY on the test's deliberate text-label
        // focus. Compare the editor after that input, before the redraw.
        let editor_before_delta = editor_snapshot();
        delta("\n\nRerender when a selectable reply is focused.");
        settle().await;
        assert!(retired.upgrade().is_none_or(|w| !w.is_mapped()));
        assert!(still_scroller(), "focus never remains in the retired body");
        assert_eq!(editor_snapshot(), editor_before_delta);
        let retired = focus_streaming_label();
        let editor_before_remount = editor_snapshot();
        {
            let mut s = self.state().borrow_mut();
            let m = s
                .live_sessions
                .get_mut(A)
                .unwrap()
                .messages
                .last_mut()
                .unwrap();
            m.text
                .push_str("\n\nRetire the complete transcript widgets.");
        }
        self.refresh_chat();
        settle().await;
        assert!(retired.upgrade().is_none_or(|w| !w.is_mapped()));
        assert!(still_scroller(), "focus never remains in a retired row");
        assert_eq!(editor_snapshot(), editor_before_remount);
        assert_eq!(editor_before_remount.0, draft);
        assert_eq!(editor_before_remount.3, ["latest-file"]);
        assert!(commands.try_recv().is_err());

        adj.set_value(row(4) + 6.);
        let epoch = scroll.serial.get();
        scroll.button.emit_clicked(); // A owns this request only.
        self.select_history(B);
        assert_ne!(scroll.serial.get(), epoch);
        settle().await;
        wait_for("B lays out on selection", &at_end).await;
        adj.set_value(row(3) + 4.);
        let b = adj.value();
        settle().await;
        assert!(
            self.active_id().as_deref() == Some(B)
                && !scroll.follow.get()
                && (adj.value() - b).abs() < 2.
        );
        let epoch = scroll.serial.get();
        self.select_history(A);
        assert_ne!(scroll.serial.get(), epoch);
        settle().await;
        assert_eq!(
            buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
            draft
        );
        assert_eq!(self.inner.pending_attachments.borrow()[0].id, "latest-file");
        assert!(commands.try_recv().is_err(), "jump and scrolling are local");

        // A visit can be retired and restored without an intermediate
        // GTK allocation (identical extents need not emit 'changed').
        // A fresh user scroll still wins against the old restored row.
        self.select_history(B);
        self.select_history(A);
        settle().await;
        wait_for("the returned view initially reaches its end", &at_end).await;
        scroll.geometry.take();
        self.inner
            .messages_scroll
            .emit_scroll_child(gtk4::ScrollType::Start, false);
        wait_for(
            "native Home scrolls on the first input after a visit",
            || (adj.value() - g().lower).abs() <= END_EPS,
        )
        .await;
        settle().await;
        assert!(
            (adj.value() - g().lower).abs() <= END_EPS
                && !scroll.follow.get()
                && scroll.button.is_visible(),
            "old geometry did not pull the newly reading viewport back"
        );

        event(BackendEvent::ConnectionChanged(
            ConnectionStatus::Disconnected,
        ));
        settle().await;
        adj.set_value(row(4) + 6.);
        assert!(scroll.button.is_visible());
        scroll.button.emit_clicked();
        wait_for("offline jump still reaches the local end", || {
            at_end() && !scroll.button.is_visible()
        })
        .await;
        assert!(commands.try_recv().is_err());

        *self.state().borrow_mut() = backup;
        self.window.set_default_size(1100, 740);
        self.inner.shell.set_show_sidebar(drawers.0);
        self.inner.chat_split.set_show_sidebar(drawers.1);
        self.retranslate();
    }
}

fn quick_child<T: IsA<gtk4::Widget> + Clone + 'static>(root: &impl IsA<gtk4::Widget>) -> Option<T> {
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(match_) = w.downcast_ref::<T>() {
            return Some(match_.clone());
        }
        if let Some(inner) = quick_child::<T>(&w) {
            return Some(inner);
        }
        child = w.next_sibling();
    }
    None
}

fn ctrl_p_action(mw: &MainWindow) -> gtk4::ShortcutAction {
    let controls = mw.window.observe_controllers();
    (0..controls.n_items())
        .filter_map(|i| controls.item(i).and_downcast::<gtk4::ShortcutController>())
        .flat_map(|c| {
            (0..c.n_items()).filter_map(move |i| c.item(i).and_downcast::<gtk4::Shortcut>())
        })
        .find(|s| {
            s.trigger()
                .is_some_and(|t| t.to_str().eq_ignore_ascii_case("<Control>p"))
        })
        .and_then(|s| s.action())
        .expect("installed Main Ctrl+P action")
}

async fn cached_visit_flow(app: &adw::Application, style: &str, locale: &str, width: i32) {
    use crate::{
        config::Config,
        desktop_api::Api,
        state::{SavedIdentity, SessionSummary},
    };
    const A: &str = "cached-synthetic-a";
    const B: &str = "cached-synthetic-b";
    const DRAFT: &str = "Unsent only: черновик 🦊";
    let kept = format!("{A}-row-7");
    let other = format!("{B}-row-4");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // Only the route/proof is in process. There is deliberately no real
    // gateway, and this receiver records any unexpected RPC.
    let link = |port: u32, config: &Config| {
        let _entered = runtime.enter();
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let api = Api::new(
            &format!("ws://127.0.0.1:{port}/api/ws"),
            false,
            None,
            "default",
            tx,
        )
        .unwrap()
        .pin_first_route(config);
        (api, rx)
    };
    let mut config = Config {
        onboarding_completed: true,
        language: locale.into(),
        ..Default::default()
    };
    config.appearance.ui_style = style.into();
    let (api, mut socket) = link(39501, &config);
    let stamp = |session: &mut SessionState, api: &Api, config: &Config| {
        session.saved_identity = api.saved_history_owner().map(|owner| SavedIdentity {
            instance: config.hermes.active_instance_id.clone(),
            owner,
        });
        session.model_connection = Some(api.model_connection_proof());
    };
    let mut st = AppState::new(config);
    st.connection = ConnectionStatus::Connected;
    st.desktop_api = Some(api.clone());
    st.main_session_id = Some(A.into());
    for id in [A, B] {
        let mut session = chat(id, 28, id == A);
        stamp(&mut session, &api, &st.config);
        st.live_sessions.insert(id.into(), session);
        st.sessions.push(SessionSummary {
            stored_id: id.into(),
            title: id.into(),
            message_count: 28,
            ..Default::default()
        });
    }
    let (tx, rx) = async_channel::unbounded();
    let mw = MainWindow::new(app, Rc::new(RefCell::new(st)), tx);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    mw.window.set_default_size(width, 673);
    mw.present();
    mw.refresh_sessions();

    let s = &mw.inner.latest_scroll;
    let adjust = mw.inner.messages_scroll.vadjustment();
    let end = || Geometry::read(&adjust).is_some_and(|g| g.gap() <= END_EPS && g.end() > 200.);
    let row_top = |id: &str| {
        let rows = s.mounted.borrow();
        rows.unique(id)
            .and_then(|at| rows.bounds(at, &mw.inner.messages_clamp, &mw.inner.messages_box))
            .map(|(top, _)| top)
    };
    let at = |id: &str, inset: f64| {
        row_top(id).is_some_and(|top| (adjust.value() - top - inset).abs() < 2.)
    };
    let open = |id: &str| {
        if width == 410 {
            assert!(mw.inner.shell.is_collapsed());
            mw.inner.shell.set_show_sidebar(true);
        }
        let list = &mw.inner.session_list;
        let row = (0..256)
            .map_while(|i| list.row_at_index(i))
            .find(|row| row.has_css_class("session-row") && row.widget_name() == id)
            .expect("an already loaded cached sidebar row");
        list.emit_by_name::<()>("row-activated", &[&row]);
        assert_eq!(mw.active_id().as_deref(), Some(id));
        if width == 410 {
            assert!(!mw.inner.shell.shows_sidebar());
        }
    };
    let wheels = mw.inner.messages_scroll.observe_controllers();
    let wheel = (0..wheels.n_items())
        .filter_map(|i| wheels.item(i).and_downcast::<gtk4::EventControllerScroll>())
        .find(|w| w.propagation_phase() == gtk4::PropagationPhase::Capture)
        .unwrap();
    let nudge = || assert!(!wheel.emit_by_name::<bool>("scroll", &[&0_f64, &-1_f64]));
    let read = |id: &str, inset: f64| {
        nudge();
        adjust.set_value(row_top(id).unwrap() + inset);
        assert!(s.manual_read.get() && !s.follow.get());
    };
    wait_for("initial latest is physically visible", || {
        mw.window.width() == width && end()
    })
    .await;

    let buf = mw.inner.input_view.buffer();
    buf.set_text(DRAFT);
    buf.place_cursor(&buf.iter_at_offset(8));
    mw.add_attachment(Attachment {
        id: "local-readable-file".into(),
        name: "fixture.txt".into(),
        is_image: false,
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
    });
    read(&kept, 8.);
    let first_y = adjust.value();
    if width == 410 {
        open(B);
    } else {
        // The real Quick Switch acceptance keeps its modal visible until
        // select_history_with returns. It may remember the old viewport,
        // but the new one can move only after that modal has dismissed.
        mw.refresh_quick_switch();
        let lease =
            crate::desktop_api::sessions::ChatRoute::capture(&api, &mw.state().borrow().config);
        assert!(lease.is_some());
        mw.commit_quick_inventory(lease);
        assert!(mw.open_quick_switch(None));
        wait_for("the existing Quick Switch modal is on screen", || {
            mw.window.visible_dialog().is_some_and(|d| d.is_mapped())
        })
        .await;
        let quick = mw.window.visible_dialog().unwrap();
        let list = quick_child::<gtk4::ListBox>(&quick).unwrap();
        let row = (0..2)
            .filter_map(|n| list.row_at_index(n))
            .find(|row| {
                row.child()
                    .and_then(|col| col.first_child())
                    .and_downcast::<gtk4::Label>()
                    .is_some_and(|label| label.text() == B)
            })
            .expect("our second cached chat in the real switcher");
        list.emit_by_name::<()>("row-activated", &[&row]);
        drop(quick);
        wait_for("cached choice dismissed only its Quick Switch", || {
            mw.window.visible_dialog().is_none()
        })
        .await;
        assert_eq!(mw.active_id().as_deref(), Some(B));
        settle().await;
    }
    wait_for("a first cached selection still follows latest", end).await;
    adjust.set_value(row_top(&other).unwrap() + 5.); // focus-driven motion, not reader input
    assert!(!s.manual_read.get());
    buf.set_text("Different draft for B");
    if width == 410 {
        open(A);
    } else {
        use glib::translate::IntoGlib;
        use std::{cell::Cell, rc::Rc};

        // Only request focus for this fixture's own private Wayland
        // toplevel. Never inject global input or override the GTK guard.
        if !mw.window.is_active() {
            mw.window.present();
            if let Some(surface) = mw.window.surface().and_downcast::<gdk::Toplevel>() {
                surface.focus(gdk::CURRENT_TIME);
            }
            settle().await;
        }
        if !mw.window.is_active() {
            mw.open_model_popover(&mw.inner.model_btn);
            settle().await;
            assert!(mw.close_model_popover());
            settle().await;
        }
        assert!(
            mw.window.is_active(),
            "the private compositor denied normal window activation"
        );
        let old_y = adjust.value();
        assert!(
            (old_y - first_y).abs() > 50.,
            "the two positions are distinct"
        );
        let ctrl_p = ctrl_p_action(&mw);
        assert!(ctrl_p.activate(gtk4::ShortcutActionFlags::empty(), &mw.window, None));
        wait_for("Ctrl+P opened the existing mapped Quick Switch", || {
            mw.window.visible_dialog().is_some_and(|d| d.is_mapped())
        })
        .await;
        let quick = mw.window.visible_dialog().unwrap();
        let search = quick_child::<gtk4::SearchEntry>(&quick).unwrap();
        let list = quick_child::<gtk4::ListBox>(&quick).unwrap();
        search.set_text(A);
        let selected = list
            .selected_row()
            .expect("filter selected the cached A result");
        assert!(selected
            .child()
            .and_then(|col| col.first_child())
            .and_downcast::<gtk4::Label>()
            .is_some_and(|label| label.text() == A));
        let results = quick_child::<gtk4::ScrolledWindow>(&quick).unwrap();
        wait_for(
            "cached A's chosen row is visible before accepting Enter",
            || {
                let a = results.vadjustment();
                selected.is_mapped()
                    && selected.compute_bounds(&list).is_some_and(|r| {
                        r.height() > 0.
                            && f64::from(r.y()) >= a.value() - 1.
                            && f64::from(r.y() + r.height()) <= a.value() + a.page_size() + 1.
                    })
            },
        )
        .await;

        // Observe the actual position for the whole interval in which the
        // old dialog owns the viewport, including the native close signal
        // after the cached selection has taken effect.
        let moved = Rc::new(Cell::new(false));
        let check = moved.clone();
        let host = mw.window.downgrade();
        let visible = quick.downgrade();
        let observed = adjust.connect_value_changed(move |a| {
            if host
                .upgrade()
                .zip(visible.upgrade())
                .is_some_and(|(host, dialog)| host.visible_dialog().as_ref() == Some(&dialog))
                && (a.value() - old_y).abs() >= 2.
            {
                check.set(true);
            }
        });
        let closed = Rc::new(Cell::new(None));
        let receipt = closed.clone();
        let get = weak_main(&mw);
        let position = adjust.clone();
        quick.connect_closed(move |_| {
            let from_a = get().is_some_and(|mw| mw.active_id().as_deref() == Some(A));
            receipt.set(Some((from_a, position.value())));
        });

        let controls = quick.observe_controllers();
        let capture = (0..controls.n_items())
            .filter_map(|i| controls.item(i).and_downcast::<gtk4::EventControllerKey>())
            .find(|keys| keys.name().as_deref() == Some("quick-chat-capture"))
            .unwrap();
        let enter = gdk::Key::Return.into_glib();
        let modifiers = gdk::ModifierType::empty();
        assert!(!capture.emit_by_name::<bool>("key-pressed", &[&enter, &36u32, &modifiers]));
        search.emit_activate();
        settle().await;
        assert_eq!(mw.active_id().as_deref(), Some(B));
        assert_eq!(mw.window.visible_dialog().as_ref(), Some(&quick));
        assert!((adjust.value() - old_y).abs() < 2.);
        assert!(rx.try_recv().is_err() && socket.try_recv().is_err());

        capture.emit_by_name::<()>("key-released", &[&enter, &36u32, &modifiers]);
        drop(quick);
        wait_for("cached A selection closed Quick Switch", || {
            closed.get().is_some() && mw.window.visible_dialog().is_none()
        })
        .await;
        let (selected_a, last_y) = closed.get().unwrap();
        adjust.disconnect(observed);
        assert!(selected_a && (last_y - old_y).abs() < 2.);
        assert!(
            !moved.get(),
            "restoration moved the viewport before dismissal"
        );
    }
    wait_for("same cached row and inset", || at(&kept, 8.)).await;
    assert!(!s.follow.get() && s.manual_read.get());
    assert_eq!(buf.text(&buf.start_iter(), &buf.end_iter(), false), DRAFT);
    assert_eq!(buf.cursor_position(), 8);
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "local-readable-file"
    );
    assert!(rx.try_recv().is_err() && socket.try_recv().is_err());
    open(B);
    wait_for("a passive adjustment did not become a bookmark", end).await;
    read(&other, 5.);
    open(A);
    wait_for(
        "the first confirmed position survives multiple visits",
        || at(&kept, 8.),
    )
    .await;
    open(B);
    wait_for("the second chat keeps its own location", || at(&other, 5.)).await;
    assert_eq!(
        buf.text(&buf.start_iter(), &buf.end_iter(), false),
        "Different draft for B"
    );

    // While A isn't shown, its anchor moves later in the mounted order
    // and its former numeric Y no longer leads to the right message.
    {
        let mut st = mw.state().borrow_mut();
        let a = st.live_sessions.get_mut(A).unwrap();
        a.messages.insert(
            0,
            ChatMessage::plain(
                "inserted synthetic row".into(),
                MessageRole::Assistant,
                "This grows earlier rows. ".repeat(100),
            ),
        );
    }
    open(A);
    wait_for("same stable row at its new position", || {
        at(&kept, 8.) && adjust.value() > first_y + 50.
    })
    .await;
    assert_eq!(buf.text(&buf.start_iter(), &buf.end_iter(), false), DRAFT);
    assert_eq!(buf.cursor_position(), 8);
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "local-readable-file"
    );

    let old = adjust.upper();
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(A)
        .unwrap()
        .messages
        .last_mut()
        .unwrap()
        .text
        .push_str(&format!("\n\n{}", "Synthetic streamed text. ".repeat(170)));
    mw.update_streaming_delta();
    wait_for(
        "streaming changes size without moving the visible bookmark",
        || adjust.upper() > old + 50. && at(&kept, 8.),
    )
    .await;
    let resized = if width == 410 { 550 } else { 970 };
    mw.window.set_default_size(resized, 680);
    wait_for("same cached reading location across a resize", || {
        mw.window.width() == resized && at(&kept, 8.)
    })
    .await;
    mw.window.set_default_size(width, 673);
    wait_for("initial geometry restored", || {
        mw.window.width() == width && at(&kept, 8.)
    })
    .await;

    // A real captured first wheel action must beat the scheduled restoration,
    // even if the intermediate cached chat hasn't reached a new GTK allocation.
    open(B);
    open(A);
    assert!(s.bookmarks.borrow().prepared().is_some());
    nudge();
    let manual = adjust.lower() + 144.;
    adjust.set_value(manual);
    settle().await;
    assert!((adjust.value() - manual).abs() < 2. && !s.follow.get());
    assert!(s.bookmarks.borrow().prepared().is_none());

    open(B);
    wait_for("B's independent location", || at(&other, 5.)).await;
    open(A);
    assert!(s.bookmarks.borrow().prepared().is_some());
    assert!(mw.open_chat_find());
    assert!(s.bookmarks.borrow().prepared().is_none());
    settle().await;
    let found = row_top(&kept).unwrap() + 18.;
    mw.latest_find_scroll(found);
    settle().await;
    assert!(mw.inner.chat_find.active() && (adjust.value() - found).abs() < 2.);
    assert!(mw.close_focused_chat_find());

    read(&kept, 7.);
    s.button.emit_clicked(); // too early to lay out; intent belongs only to A.
    open(B);
    open(A);
    wait_for("explicit Jump forgot the old remembered position", end).await;
    assert!(s.follow.get());

    read(&kept, 9.);
    open(B);
    // A missing anchor must fall back to the new end, never to its old Y.
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(A)
        .unwrap()
        .messages
        .retain(|m| m.id != kept);
    open(A);
    wait_for("missing anchor uses normal latest", end).await;
    assert!(s.bookmarks.borrow().prepared().is_none());

    read(&format!("{A}-row-5"), 8.);
    open(B);
    // Replacing the backend proof on an otherwise identical session/profile
    // cannot inherit the old reading visit.
    let config = mw.state().borrow().config.clone();
    let (other_socket_api, mut other_socket) = link(39501, &config);
    {
        let mut st = mw.state().borrow_mut();
        st.desktop_api = Some(other_socket_api.clone());
        for session in st.live_sessions.values_mut() {
            stamp(session, &other_socket_api, &config);
        }
    }
    mw.refresh_chat();
    open(A);
    wait_for("same textual IDs on a new socket use latest", end).await;

    read(&format!("{A}-row-5"), 6.);
    open(B);
    mw.inner
        .opening_serial
        .set(mw.inner.opening_serial.get() + 1);
    mw.refresh_chat();
    open(A);
    wait_for("a new history load fence forgets cached reading", end).await;
    assert_eq!(buf.text(&buf.start_iter(), &buf.end_iter(), false), DRAFT);
    assert_eq!(
        mw.inner.pending_attachments.borrow()[0].id,
        "local-readable-file"
    );
    assert!(
        rx.try_recv().is_err() && socket.try_recv().is_err() && other_socket.try_recv().is_err()
    );
    mw.window.destroy();
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn cached_reading_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.private-cached-reading")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    crate::load_css(&crate::config::Config::default().appearance);
    glib::MainContext::default().block_on(async {
        for (style, locale, width) in [
            ("desktop", "ru", 410),
            ("classic", "de", 1100),
            ("classic", "en", 410),
            ("desktop", "en", 1100),
        ] {
            cached_visit_flow(&app, style, locale, width).await;
        }
    });
}
