use super::*;
use crate::{config::Config, state::SessionState, ui::markdown::CODE_SCROLLER};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{ffi::CString, time::Duration};

#[test]
fn remembered_choices_are_bounded_and_distinguish_block_and_source_replacements() {
    let a = Key::new("one", 0, 0, "source");
    let other_row = Key::new("one", 1, 0, "source");
    let other_block = Key::new("one", 0, 1, "source");
    let replacement = Key::new("one", 0, 0, "source  ");
    let w = Wraps::default();
    w.remember(&a, true);
    for different in [&other_row, &other_block, &replacement] {
        assert!(!w.retained.borrow().contains(different));
    }
    for i in 1..=RETAINED {
        w.remember(&Key::new("one", 0, i, "source"), true);
    }
    assert_eq!(w.retained.borrow().len(), RETAINED);
    assert!(!w
        .retained
        .borrow()
        .contains(&Key::new("one", 0, RETAINED, "source")));
    w.remember(&a, false);
    assert!(!w.retained.borrow().contains(&a));
    w.remember(&replacement, true);
    assert!(w.retained.borrow().contains(&replacement));
}

struct Block {
    label: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
    toggle: Option<gtk4::ToggleButton>,
    copy: gtk4::Button,
}

fn visit<T: IsA<gtk4::Widget> + Clone + 'static>(
    parent: &impl IsA<gtk4::Widget>,
    wanted: &impl Fn(&T) -> bool,
) -> Option<T> {
    for w in siblings(parent) {
        if let Some(found) = w.downcast_ref::<T>().filter(|w| wanted(w)) {
            return Some(found.clone());
        }
        if let Some(found) = visit(&w, wanted) {
            return Some(found);
        }
    }
    None
}

fn block(mw: &MainWindow, starts: &str) -> Block {
    let label = visit::<gtk4::Label>(&mw.inner.messages_box, &|w| {
        w.has_css_class("code-content") && w.text().starts_with(starts)
    })
    .unwrap();
    let scroll = label
        .parent()
        .unwrap()
        .parent()
        .and_downcast::<gtk4::ScrolledWindow>()
        .unwrap();
    assert!(scroll.has_css_class(CODE_SCROLLER));
    let header = scroll.prev_sibling().unwrap();
    let toggle = visit::<gtk4::ToggleButton>(&header, &|b| b.has_css_class(TOGGLE));
    let copy = visit::<gtk4::Button>(&header, &|b| {
        b.icon_name().as_deref() == Some("edit-copy-symbolic")
    })
    .unwrap();
    Block {
        label,
        scroll,
        toggle,
        copy,
    }
}

fn check_accessible(w: &gtk4::ToggleButton, title: &str, active: bool) {
    let name = CString::new(title).unwrap();
    let a = w.upcast_ref::<gtk4::Accessible>();
    assert_eq!(w.tooltip_text().as_deref(), Some(title));
    assert!(w.is_focusable() && !w.gets_focus_on_click());
    assert_eq!(w.is_active(), active);
    assert!(gtk4::test_accessible_has_state(
        a,
        gtk4::AccessibleState::Pressed
    ));
    // Test context only; compare what the accessibility API actually reads.
    let values = unsafe {
        [
            gtk4::ffi::gtk_test_accessible_check_property(
                a.to_glib_none().0,
                gtk4::AccessibleProperty::Label.into_glib(),
                name.as_ptr(),
            ),
            gtk4::ffi::gtk_test_accessible_check_state(
                a.to_glib_none().0,
                gtk4::AccessibleState::Pressed.into_glib(),
                if active {
                    gtk4::AccessibleTristate::True
                } else {
                    gtk4::AccessibleTristate::False
                }
                .into_glib(),
            ),
        ]
    };
    for value in values {
        if !value.is_null() {
            let mismatch: glib::GString = unsafe { from_glib_full(value) };
            panic!("native accessible label/pressed state mismatch: {mismatch}");
        }
    }
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(220)).await;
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

fn fenced(source: &str, lang: &str) -> String {
    format!("~~~{lang}\n{source}\n~~~")
}

fn content() -> (String, String, String) {
    let a = format!(
        "  First fixture, <&> unchanged\n{}\twrap-needle still literal\n\n  Last indentation",
        "prefix ".repeat(65)
    );
    let b = format!(
        "Second fixture — Straße / 雪\n    {}  stay",
        "long_word_".repeat(75)
    );
    let language = "very-long-language-marker-".repeat(12);
    let md = format!("{}\n\n{}", fenced(&a, &language), fenced(&b, "text"));
    (a, b, md)
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    const A: &str = "wrap-fixture-a";
    const B: &str = "wrap-fixture-b";
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let (a_text, b_text, md) = content();
    {
        let mut st = mw.state().borrow_mut();
        for chat in [A, B] {
            let mut messages = vec![ChatMessage::plain(
                "same-assistant-message".into(),
                MessageRole::Assistant,
                md.clone(),
            )];
            if chat == A {
                let mut live = ChatMessage::plain(
                    "streaming-message".into(),
                    MessageRole::Assistant,
                    fenced("Live fixture: still streaming", "text"),
                );
                live.is_streaming = true;
                messages.push(live);
            }
            let mut session = SessionState {
                live_id: chat.into(),
                stored_id: chat.into(),
                title: "Native wrap lines fixture".into(),
                messages,
                ..Default::default()
            };
            session.restore_turn(chat == A);
            st.live_sessions.insert(chat.into(), session);
        }
        st.main_session_id = Some(A.into());
    }
    mw.retranslate();
    let editor = &mw.inner.input_view;
    let buffer = editor.buffer();
    let draft = "Keep the selected draft and attachment untouched";
    buffer.set_text(draft);
    mw.inner.pending_attachments.replace(vec![Attachment {
        id: "local-fixture-file".into(),
        name: "fixture.txt".into(),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }]);
    mw.refresh_attachments_strip();
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);

    // Observe signal counts only in the isolated display, without reading or
    // setting clipboard contents or activating Copy.
    let clip_changes = Rc::new(Cell::new(0));
    let primary_changes = Rc::new(Cell::new(0));
    let display = gtk4::prelude::WidgetExt::display(&mw.window);
    for (clipboard, changes) in [
        (display.clipboard(), &clip_changes),
        (display.primary_clipboard(), &primary_changes),
    ] {
        let changes = changes.clone();
        clipboard.connect_changed(move |_| changes.set(changes.get() + 1));
    }

    for (style, lang, width, title) in [
        ("desktop", "ru", 410, "Переносить строки"),
        ("classic", "de", 410, "Zeilen umbrechen"),
        ("desktop", "en", 1100, "Wrap lines"),
        ("classic", "ru", 1100, "Переносить строки"),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        wait_for("physical window width", || {
            (mw.window.width() - width).abs() <= 8
        })
        .await;
        settle().await;
        let a = block(mw, "  First fixture");
        let b = block(mw, "Second fixture");
        let live = block(mw, "Live fixture");
        assert!(live.toggle.is_none(), "streaming code has no Wrap action");
        let a_toggle = a.toggle.as_ref().unwrap();
        let b_toggle = b.toggle.as_ref().unwrap();
        assert!(a_toggle.is_mapped() && b_toggle.is_mapped() && a.copy.is_mapped());
        check_accessible(a_toggle, title, false);
        check_accessible(b_toggle, title, false);
        let lang_label = a_toggle
            .prev_sibling()
            .and_downcast::<gtk4::Label>()
            .unwrap();
        assert!(
            lang_label.layout().is_ellipsized(),
            "a long language label must not force a wide chat"
        );
        assert_eq!(a.label.text().as_str(), a_text);
        assert_eq!(b.label.text().as_str(), b_text);
        assert!(!a.label.wraps() && !b.label.wraps());
        let lines = a.label.layout().line_count();
        let old_height = a.scroll.height();
        let h_a = a.scroll.hadjustment();
        let h_b = b.scroll.hadjustment();
        assert!(h_a.upper() - h_a.page_size() > 200.);
        h_b.set_value(73.);

        assert!(editor.grab_focus());
        buffer.select_range(&buffer.iter_at_offset(12), &buffer.iter_at_offset(3));
        let clipboard_before = clip_changes.get();
        let primary_before = primary_changes.get();
        a_toggle.emit_clicked();
        wait_for(
            "GTK wraps and allocates more actual lines at this panel width",
            || a.label.layout().line_count() > lines && a.scroll.height() > old_height,
        )
        .await;
        check_accessible(a_toggle, title, true);
        assert!(a.label.wraps() && a.label.layout().is_wrapped() && !b.label.wraps());
        assert_eq!(a.scroll.hscrollbar_policy(), gtk4::PolicyType::Never);
        assert_eq!(h_a.value(), 0.);
        assert!((h_a.upper() - h_a.page_size()).abs() < 2.);
        assert_eq!(h_b.value(), 73.);
        let outer = mw.inner.messages_scroll.hadjustment();
        assert!((outer.upper() - outer.page_size()).abs() < 2.);
        assert_eq!(a.label.text().as_str(), a_text);
        assert_eq!(b.label.text().as_str(), b_text);
        assert_eq!(
            primary_changes.get(),
            primary_before,
            "wrap never owns the selection"
        );
        assert!(focus()
            .is_some_and(|w| w == *editor.upcast_ref::<gtk4::Widget>() || w.is_ancestor(editor)));
        assert_eq!(buffer.cursor_position(), 12);
        assert_eq!(
            buffer
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );

        // A Find hit still belongs to the shown code label. When wrapped the
        // actual painted match line is visible without horizontal motion.
        assert!(mw.open_chat_find());
        let find_bar = &mw.inner.chat_find.root;
        let field =
            visit::<gtk4::SearchEntry>(find_bar, &|w| w.has_css_class("chat-find-entry")).unwrap();
        let counter =
            visit::<gtk4::Label>(find_bar, &|w| w.has_css_class("chat-find-count")).unwrap();
        field.set_text("WRAP-NEEDLE");
        field.emit_by_name::<()>("search-changed", &[]);
        field.emit_by_name::<()>("activate", &[]);
        assert_eq!(counter.text(), "1/1");
        wait_for(
            "the wrapped visible Find line is in the transcript viewport",
            || {
                let layout = a.label.layout();
                let start = layout.text().find("wrap-needle").unwrap() as i32;
                let rect = layout.index_to_pos(start);
                let scale = f64::from(gtk4::pango::SCALE);
                let bounds = a.label.compute_bounds(&mw.inner.messages_clamp).unwrap();
                let y = f64::from(bounds.y())
                    + f64::from(a.label.layout_offsets().1)
                    + f64::from(rect.y()) / scale;
                let v = mw.inner.messages_scroll.vadjustment();
                y >= v.value() - 3.
                    && y + f64::from(rect.height()) / scale <= v.value() + v.page_size() + 3.
            },
        )
        .await;
        assert_eq!(h_a.value(), 0.);
        // A new explicit Find step issued while wrapped is still vertical
        // if unwrapping reflows the label before that frame.
        field.emit_by_name::<()>("activate", &[]);
        a_toggle.emit_clicked();
        wait_for(
            "the same widget offers manual horizontal overflow again",
            || a.label.layout().line_count() == lines && h_a.upper() - h_a.page_size() > 200.,
        )
        .await;
        check_accessible(a_toggle, title, false);
        assert_eq!(h_a.value(), 0., "toggle itself does not run Find");
        assert_eq!(counter.text(), "1/1");
        assert_eq!(field.text(), "WRAP-NEEDLE");
        field.emit_by_name::<()>("activate", &[]);
        wait_for(
            "a deliberate unwrapped Find step can reveal horizontally",
            || h_a.value() > 200.,
        )
        .await;
        assert_eq!(h_b.value(), 73.);
        assert_eq!(outer.value(), 0.);
        assert_eq!(clip_changes.get(), clipboard_before, "wrap never copies");
        assert!(mw.close_focused_chat_find());
        assert_eq!(buffer.cursor_position(), 12);
        assert_eq!(
            buffer
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        eprintln!(
            "{style} {lang}: {width}px, wrapped lines proved; same unwrapped code {lines} lines, {}/{}px",
            h_a.page_size(), h_a.upper()
        );
    }

    // Same chat and code across a locale refresh; both panes are remounted.
    let old = block(mw, "  First fixture");
    let old_toggle = old.toggle.as_ref().unwrap();
    assert!(old_toggle.grab_focus());
    assert_eq!(
        focus().as_ref(),
        Some(old_toggle.upcast_ref::<gtk4::Widget>())
    );
    old_toggle.emit_clicked();
    assert_eq!(
        focus().as_ref(),
        Some(old_toggle.upcast_ref::<gtk4::Widget>())
    );
    mw.state().borrow_mut().config.language = "de".into();
    mw.retranslate();
    settle().await;
    let remounted = block(mw, "  First fixture");
    let active = remounted.toggle.as_ref().unwrap();
    assert_ne!(old_toggle, active);
    check_accessible(active, "Zeilen umbrechen", true);
    assert!(remounted.label.wraps());
    assert!(!block(mw, "Second fixture").toggle.unwrap().is_active());
    old_toggle.emit_clicked(); // retained widget no longer in the transcript
    assert!(active.is_active() && remounted.label.wraps());

    // An embedded destination leaves the GtkWidgets alive, but not the
    // formatting choice, and a hidden stale activation changes nothing.
    let away = gtk4::Label::new(Some("Local fixture page"));
    mw.show_destination(&away);
    settle().await;
    assert!(!active.is_active() && !remounted.label.wraps());
    active.emit_clicked();
    assert!(!active.is_active() && !remounted.label.wraps());
    mw.close_destination(&away);
    wait_for("the existing Wrap control maps on return", || {
        active.is_mapped()
    })
    .await;
    active.emit_clicked();
    assert!(active.is_active());

    // Even identical message ID, ordinal, bytes, provider/profile defaults
    // in the other cached chat must not inherit the setting.
    mw.select_history(B);
    settle().await;
    let theirs = block(mw, "  First fixture");
    assert!(!theirs.toggle.as_ref().unwrap().is_active() && !theirs.label.wraps());
    theirs.toggle.as_ref().unwrap().emit_clicked();
    mw.select_history(A);
    settle().await;
    let now = block(mw, "  First fixture");
    assert!(!now.toggle.as_ref().unwrap().is_active() && !now.label.wraps());
    active.emit_clicked();
    assert!(!now.toggle.as_ref().unwrap().is_active());

    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions
            .get_mut(A)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .text = fenced("Live fixture: more streamed words", "text");
    }
    mw.inner.stream_render_at.replace(None);
    mw.update_streaming_delta();
    wait_for("stream redraw is still the plain renderer", || {
        let hot = block(mw, "Live fixture");
        hot.label.text() == "Live fixture: more streamed words" && hot.toggle.is_none()
    })
    .await;
    assert_eq!(
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
        draft
    );
    assert_eq!(mw.inner.pending_attachments.borrow()[0].name, "fixture.txt");
    assert!(
        commands.try_recv().is_err(),
        "local wrapping never sends a command"
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh env GTK_A11Y=test"]
fn code_wrap_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.code-wrap-workflows")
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
