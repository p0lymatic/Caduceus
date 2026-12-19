use super::*;
use crate::{config::Config, state::SessionState, transcript};
use glib::translate::IntoGlib;

const CHAT: &str = "outline-fixture-chat";
const OTHER: &str = "outline-fixture-other";
const FIRST: &str = "Первое <&> сообщение";
const DUPLICATE: &str = "Совпадающий заголовок";
const OLD_LAST: &str = "Последний видимый вопрос";

#[test]
fn previews_use_one_visible_line_and_bound_unicode_without_control_characters() {
    assert_eq!(
        excerpt("\n  \u{202e}\n   Première  🦊\tстрока <&>\nsecond line").as_deref(),
        Some("Première 🦊 строка <&>")
    );
    let unicode = "雪".repeat(TITLE_CHARS + 4);
    let shown = excerpt(&unicode).unwrap();
    assert_eq!(shown.chars().count(), TITLE_CHARS + 1);
    assert!(shown.ends_with('…'));
    assert!(unicode.starts_with(shown.trim_end_matches('…')));
    assert_eq!(excerpt("\n \t\u{2066}\u{2069}"), None);
    assert_eq!(
        excerpt(&format!("{}not inspected", " ".repeat(SOURCE_BYTES))),
        None
    );
}

fn message(id: &str, role: MessageRole, body: &str) -> ChatMessage {
    ChatMessage::plain(id.into(), role, body.into())
}

fn find<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &impl IsA<gtk4::Widget>,
    wanted: &impl Fn(&T) -> bool,
) -> Option<T> {
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(value) = w.downcast_ref::<T>().filter(|w| wanted(w)) {
            return Some(value.clone());
        }
        if let Some(value) = find(&w, wanted) {
            return Some(value);
        }
        child = w.next_sibling();
    }
    None
}

fn palette_outline_button(mw: &MainWindow, heading: &str) -> (gtk4::Window, gtk4::Button) {
    mw.open_command_palette();
    let palette = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| w.is_visible() && w.title().as_deref() == Some(tr(mw.lang(), "command_palette")))
        .unwrap();
    let button =
        find::<gtk4::Button>(&palette, &|b| b.label().as_deref() == Some(heading)).unwrap();
    (palette, button)
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(210)).await;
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

fn append(mw: &MainWindow, row: ChatMessage) {
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(CHAT)
        .unwrap()
        .messages
        .push(row);
    mw.refresh_chat();
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let mut messages = vec![
        message(
            "first",
            MessageRole::User,
            &format!("\n{FIRST}\nHidden from the outline by its first-line rule"),
        ),
        message(
            "assistant",
            MessageRole::Assistant,
            "Assistant body must not enter this outline",
        ),
        message(
            "notice",
            MessageRole::Notice(transcript::Notice {
                kind: transcript::Kind::System,
                title: "Not a user message".into(),
                process_id: None,
            }),
            "Gateway note is not a user message",
        ),
        message("blank-user", MessageRole::User, "  \n  "),
    ];
    messages.extend((0..23).map(|i| {
        message(
            &format!("before-{i}"),
            MessageRole::Assistant,
            "Two lines of ordinary assistant text.\n\nMore points.",
        )
    }));
    // Identical titles and even IDs are still separate known mounted rows.
    messages.push(message("duplicate", MessageRole::User, DUPLICATE));
    messages.extend((0..12).map(|i| {
        message(
            &format!("between-{i}"),
            MessageRole::Assistant,
            "More assembled text.\n\nSecond paragraph.",
        )
    }));
    messages.push(message("duplicate", MessageRole::User, DUPLICATE));
    messages.push(message("last", MessageRole::User, OLD_LAST));
    messages.extend((0..11).map(|i| {
        message(
            &format!("after-{i}"),
            MessageRole::Assistant,
            "Content after the last user anchor.\n\nNot included.",
        )
    }));
    {
        let mut st = mw.state().borrow_mut();
        st.main_session_id = Some(CHAT.into());
        st.live_sessions.insert(
            CHAT.into(),
            SessionState {
                live_id: CHAT.into(),
                stored_id: CHAT.into(),
                title: "Outline fixture".into(),
                messages,
                ..Default::default()
            },
        );
        st.live_sessions.insert(
            OTHER.into(),
            SessionState {
                live_id: OTHER.into(),
                stored_id: OTHER.into(),
                messages: vec![message(
                    "other-only",
                    MessageRole::Assistant,
                    "No user body here",
                )],
                ..Default::default()
            },
        );
    }
    mw.retranslate();
    let editor = &mw.inner.input_view;
    let buf = editor.buffer();
    let draft = "Keep the selected draft and staged file";
    buf.set_text(draft);
    mw.add_attachment(Attachment {
        id: "outline-draft-file".into(),
        name: "fixture.txt".into(),
        mime: "text/plain".into(),
        is_image: false,
        base64_data: String::new(),
        raw_bytes: Vec::new(),
    });
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let check_draft = || {
        assert_eq!(
            buf.text(&buf.start_iter(), &buf.end_iter(), false).as_str(),
            draft
        );
        assert_eq!(buf.cursor_position(), 12);
        assert_eq!(
            buf.selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        assert!(focus().is_some_and(|w| focus_in(&w, editor)));
        assert_eq!(
            mw.inner.pending_attachments.borrow()[0].id,
            "outline-draft-file"
        );
    };
    let events = mw.window.observe_controllers();
    let keys = (0..events.n_items())
        .find_map(|i| {
            events
                .item(i)
                .and_downcast::<gtk4::EventControllerKey>()
                .filter(|c| c.name().as_deref() == Some("main-chat-keys"))
        })
        .unwrap();
    let press = |key: gdk::Key, code: u32| {
        keys.emit_by_name::<bool>(
            "key-pressed",
            &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
        )
    };
    let release = |key: gdk::Key, code: u32| {
        keys.emit_by_name::<()>(
            "key-released",
            &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
        );
    };
    let o = &mw.inner.chat_outline;
    let v = mw.inner.messages_scroll.vadjustment();
    let display = gtk4::prelude::WidgetExt::display(&mw.window);
    let clip = Rc::new(Cell::new(0));
    let pri = Rc::new(Cell::new(0));
    for (clipboard, writes) in [
        (display.clipboard(), &clip),
        (display.primary_clipboard(), &pri),
    ] {
        let writes = writes.clone();
        clipboard.connect_changed(move |_| writes.set(writes.get() + 1));
    }

    for (style, lang, width, heading) in [
        ("desktop", "ru", 410, "Сообщения в чате"),
        ("classic", "de", 410, "Nachrichten im Chat"),
        ("desktop", "en", 1100, "Messages in this chat"),
        ("classic", "ru", 1100, "Сообщения в чате"),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        wait_for("the actual window has the intended width", || {
            (mw.window.width() - width).abs() <= 8
        })
        .await;
        settle().await;
        assert!(editor.grab_focus());
        buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
        settle().await;
        let clipboard_events = (clip.get(), pri.get());
        let starting_y = v.value();
        let geometry = v.page_size();
        if style == "classic" && width == 410 {
            // Exercise the real discovery path on the shell which has no
            // dedicated chat-controls menu in its header.
            let (palette, button) = palette_outline_button(mw, heading);
            button.emit_clicked();
            assert!(!palette.is_visible());
        } else {
            mw.open_chat_outline(None);
        }
        assert!(o.active() && o.root.is_mapped());
        assert_eq!(o.header.text().as_str(), heading);
        assert_eq!(
            o.snapshot
                .borrow()
                .entries
                .iter()
                .map(|e| e.title.as_str())
                .collect::<Vec<_>>(),
            [FIRST, DUPLICATE, DUPLICATE, OLD_LAST],
        );
        assert!(!o.snapshot.borrow().limited);
        settle().await;
        let bounds = o.panel.compute_bounds(&mw.window).unwrap();
        assert!(
            bounds.height() > 0.
                && bounds.x() >= 0.
                && bounds.x() + bounds.width() <= mw.window.width() as f32,
            "{style} {lang} {width}: the laid-out outline panel is inside the window: {bounds:?}"
        );
        assert_eq!(
            (v.value(), v.page_size()),
            (starting_y, geometry),
            "opening is not a scroll or reflow"
        );
        assert_eq!(mw.inner.messages_scroll.hadjustment().value(), 0.);

        assert!(press(gdk::Key::Escape, 9));
        assert!(press(gdk::Key::Escape, 9));
        assert!(o.active(), "a held Escape does not return into the editor");
        release(gdk::Key::Escape, 9);
        assert!(!o.active());
        assert_eq!(v.value(), starting_y);
        check_draft();

        mw.open_chat_outline(None);
        let i = if v.value() < 100. { 2 } else { 0 };
        let row = o.rows.borrow()[i].clone();
        let chosen = o.snapshot.borrow().entries[i].clone();
        o.list.select_row(Some(&row));
        assert!(row.grab_focus());
        let before = v.value();
        assert!(press(gdk::Key::Return, 36));
        assert!(press(gdk::Key::Return, 36));
        assert!(o.active());
        assert_eq!(v.value(), before);
        release(gdk::Key::Return, 36);
        assert!(!o.active());
        wait_for(
            "explicit selection scrolls to the exact rendered user bubble",
            || {
                let context = mw.transcript_view_context().unwrap();
                let bubble = mw.outline_target(&context, &chosen).unwrap();
                let painted = bubble.compute_bounds(&mw.inner.messages_clamp).unwrap();
                let top = f64::from(painted.y());
                top >= v.value() - 3.
                    && top + f64::from(painted.height()) <= v.value() + v.page_size() + 3.
            },
        )
        .await;
        assert!((v.value() - before).abs() > 50.);
        check_draft();
        assert_eq!((clip.get(), pri.get()), clipboard_events);
        eprintln!("{style} {lang}: {width}px, outline kept viewport until deliberate navigation");
    }

    let label = find::<gtk4::Label>(&mw.inner.messages_box, &|w| {
        w.is_selectable() && w.text() == "Assistant body must not enter this outline"
    })
    .unwrap();
    assert!(label.grab_focus());
    label.select_region(3, 10);
    settle().await;
    let transcript_selection = || (label.selection_bounds(), pri.get(), clip.get());
    let partial = transcript_selection();
    assert_eq!(partial.0, Some((3, 10)));
    let (palette, action) = palette_outline_button(mw, title(mw.lang()));
    action.emit_clicked();
    assert!(o.active() && !palette.is_visible());
    assert!(press(gdk::Key::Escape, 9));
    release(gdk::Key::Escape, 9);
    settle().await;
    assert!(!o.active() && focus().as_ref() == Some(label.upcast_ref()));
    assert_eq!(
        transcript_selection(),
        partial,
        "Escape keeps the selected transcript range"
    );
    mw.open_chat_outline(None);
    let clicked = o.rows.borrow()[2].clone();
    o.list.emit_by_name::<()>("row-activated", &[&clicked]);
    assert!(!o.active());
    settle().await;
    assert!(focus().as_ref() == Some(label.upcast_ref()));
    assert_eq!(
        transcript_selection(),
        partial,
        "a row click keeps the selected transcript range"
    );
    // Actively selecting the transcript took PRIMARY, so reselect the
    // composer text after the transcript selection assertions are complete.
    assert!(editor.grab_focus());
    buf.select_range(&buf.iter_at_offset(12), &buf.iter_at_offset(3));
    settle().await;
    check_draft();

    mw.open_chat_outline(None);
    let row = o.rows.borrow()[2].clone();
    o.list.select_row(Some(&row));
    assert!(row.grab_focus());
    let saved = o.selected().unwrap();
    append(
        mw,
        message(
            "arrival",
            MessageRole::Assistant,
            "Ordinary late assistant arrival",
        ),
    );
    assert!(o.active());
    assert_eq!(
        o.rows.borrow()[2],
        row,
        "same user outline survives an inert remount"
    );
    assert!(o.selected().as_ref() == Some(&saved));

    append(
        mw,
        message("new-user", MessageRole::User, "Новый отображённый вопрос"),
    );
    assert!(o.active() && o.snapshot.borrow().entries.len() == 5);
    assert!(o.selected().as_ref() == Some(&saved));
    let y = v.value();
    o.list.emit_by_name::<()>("row-activated", &[&row]);
    settle().await;
    assert!(o.active(), "a detached old row could not choose anything");
    assert_eq!(v.value(), y);
    let click = o.rows.borrow()[4].clone();
    o.list.emit_by_name::<()>("row-activated", &[&click]);
    assert!(!o.active());
    wait_for("clicked row is now in the viewport", || {
        v.value() > y + 100.
    })
    .await;
    check_draft();

    mw.open_chat_outline(None);
    assert!(
        mw.open_chat_find(),
        "the existing Find action takes over the viewport"
    );
    assert!(mw.inner.chat_find.active() && !o.active());
    mw.open_chat_outline(None);
    assert!(
        mw.inner.chat_find.active() && !o.active(),
        "do not cover an active Find"
    );
    assert!(mw.close_focused_chat_find());
    check_draft();

    mw.open_chat_outline(None);
    let to_leave = o.rows.borrow()[0].clone();
    o.list.emit_by_name::<()>("row-activated", &[&to_leave]);
    assert!(o.tick.borrow().is_some());
    mw.select_history(OTHER);
    assert!(o.tick.borrow().is_none());
    mw.open_chat_outline(None);
    assert!(o.active() && o.snapshot.borrow().entries.is_empty());
    assert!(!o.scroll.is_visible());
    assert_eq!(o.status.text(), "Нет показанных сообщений пользователя");
    // The existing mounted registry can be capped before it sees any user row.
    o.snapshot.borrow_mut().limited = true;
    o.status(mw.lang());
    assert_eq!(
        o.status.text(),
        "В этой части ленты нет сообщений пользователя"
    );
    mw.select_history(CHAT);
    settle().await;
    assert!(!o.active());
    assert_eq!(
        buf.text(&buf.start_iter(), &buf.end_iter(), false).as_str(),
        draft
    );
    assert_eq!(mw.inner.pending_attachments.borrow()[0].name, "fixture.txt");
    let (_, stale) = palette_outline_button(mw, title(mw.lang()));
    mw.select_history(OTHER);
    mw.select_history(CHAT);
    stale.emit_clicked();
    assert!(
        !o.active(),
        "a palette item from a prior visit cannot reopen the outline"
    );
    {
        let mut st = mw.state().borrow_mut();
        let chat = st.live_sessions.get_mut(CHAT).unwrap();
        chat.messages.extend((0..124).map(|i| {
            message(
                &format!("bounded-{i}"),
                MessageRole::User,
                &format!("Visible row {i}"),
            )
        }));
    }
    mw.refresh_chat();
    settle().await;
    mw.open_chat_outline(None);
    {
        let shown = o.snapshot.borrow();
        assert_eq!(shown.entries.len(), LIMIT);
        assert!(shown.limited);
        assert_eq!(shown.entries.first().unwrap().title, "Visible row 4");
        assert_eq!(shown.entries.last().unwrap().title, "Visible row 123");
    }
    assert!(o.status.text().contains("120"));
    mw.retire_chat_outline(true);
    assert!(
        commands.try_recv().is_err(),
        "outline browsing and scoped jumps never queue any command"
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn chat_outline_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.chat-outline-workflows")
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
