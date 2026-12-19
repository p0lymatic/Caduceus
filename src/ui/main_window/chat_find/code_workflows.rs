use super::*;
use crate::{config::Config, state::SessionState, ui::markdown::CODE_SCROLLER};

const CHAT: &str = "code-find-fixture";
const OTHER: &str = "code-find-other";

fn fixture_code(title: &str, repeats: usize, needle: &str) -> String {
    format!(
        "~~~text\n{title}\n{}\t{needle}{}\n~~~",
        "prefix ".repeat(repeats),
        " suffix".repeat(60)
    )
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

fn find_code(root: &gtk4::Widget, title: &str) -> Option<gtk4::Label> {
    if let Some(label) = root
        .downcast_ref::<gtk4::Label>()
        .filter(|w| w.has_css_class("code-content") && w.text().starts_with(title))
    {
        return Some(label.clone());
    }
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(label) = find_code(&w, title) {
            return Some(label);
        }
        child = w.next_sibling();
    }
    None
}

struct Code {
    label: gtk4::Label,
    viewport: gtk4::Viewport,
    h: gtk4::Adjustment,
}

impl Code {
    fn new(mw: &MainWindow, title: &str) -> Self {
        let label = find_code(mw.inner.messages_box.upcast_ref(), title).unwrap();
        let viewport = label.parent().and_downcast::<gtk4::Viewport>().unwrap();
        let scroll = viewport
            .parent()
            .and_downcast::<gtk4::ScrolledWindow>()
            .unwrap();
        assert!(scroll.has_css_class(CODE_SCROLLER));
        Self {
            label,
            viewport,
            h: scroll.hadjustment(),
        }
    }

    /// Independent pixel observation via character rectangles and the
    /// actually painted viewport, not production's Pango line x-ranges.
    fn painted(&self, needle: &str) -> (f64, f64, f64, f64) {
        let layout = self.label.layout();
        let input = layout.text();
        let start = input.find(needle).unwrap();
        let last = start + needle.char_indices().last().unwrap().0;
        let first = layout.index_to_pos(start as i32);
        let last = layout.index_to_pos(last as i32);
        let (ox, oy) = self.label.layout_offsets();
        let scale = f64::from(gtk4::pango::SCALE);
        let x = |pango_x: i32| {
            let at =
                gtk4::graphene::Point::new((f64::from(ox) + f64::from(pango_x) / scale) as f32, 0.);
            f64::from(self.label.compute_point(&self.viewport, &at).unwrap().x())
        };
        (
            x(first.x()),
            x(last.x() + last.width()),
            f64::from(oy) + f64::from(first.y()) / scale,
            f64::from(first.height()) / scale,
        )
    }

    fn x_visible(&self, needle: &str) -> bool {
        let (left, right, _, _) = self.painted(needle);
        left >= -1. && right <= self.h.page_size() + 1.
    }

    fn y_visible(&self, mw: &MainWindow, needle: &str) -> bool {
        let (_, _, y, height) = self.painted(needle);
        let bounds = self.label.compute_bounds(&mw.inner.messages_clamp).unwrap();
        let v = mw.inner.messages_scroll.vadjustment();
        let top = f64::from(bounds.y()) + y;
        top >= v.value() - 2. && top + height <= v.value() + v.page_size() + 2.
    }
}

fn message(id: &str, text: String) -> ChatMessage {
    ChatMessage::plain(id.into(), MessageRole::Assistant, text)
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let mut rows = vec![
        message("code-first", fixture_code("First fixture", 42, "Far-Hit")),
        message("code-second", fixture_code("Second fixture", 30, "Far-Hit")),
    ];
    rows.extend((0..14).map(|i| {
        message(
            &format!("plain-{i}"),
            format!("Ordinary fixture text {i}.\n\nAnother visible line."),
        )
    }));
    rows.push(message(
        "code-unicode",
        fixture_code("Unicode fixture", 37, "Straße"),
    ));
    rows.push(message(
        "code-short",
        "~~~text\nShort fixture: near-short\n~~~".into(),
    ));
    let mut live = message(
        "code-live",
        fixture_code("Live fixture", 37, "Not-yet-matching"),
    );
    live.is_streaming = true;
    rows.push(live);
    {
        let mut st = mw.state().borrow_mut();
        let mut session = SessionState {
            live_id: CHAT.into(),
            stored_id: CHAT.into(),
            title: "Code Find fixture".into(),
            messages: rows,
            ..Default::default()
        };
        session.restore_turn(true);
        st.main_session_id = Some(CHAT.into());
        st.live_sessions.insert(CHAT.into(), session);
        st.live_sessions.insert(
            OTHER.into(),
            SessionState {
                live_id: OTHER.into(),
                stored_id: OTHER.into(),
                messages: vec![message("other-only", "Other complete reply".into())],
                ..Default::default()
            },
        );
    }
    mw.retranslate();
    let editor = &mw.inner.input_view;
    let draft = editor.buffer();
    let text = "Keep this draft and attachment untouched";
    draft.set_text(text);
    mw.inner.pending_attachments.replace(vec![Attachment {
        id: "local-code-fixture".into(),
        name: "fixture.txt".into(),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }]);
    mw.refresh_attachments_strip();
    let find = &mw.inner.chat_find;
    let query = |value: &str| {
        find.search.set_text(value);
        find.search.emit_by_name::<()>("search-changed", &[]);
    };
    let next = || find.search.emit_by_name::<()>("activate", &[]);
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);

    for (style, lang, width) in [
        ("desktop", "ru", 410),
        ("classic", "de", 410),
        ("desktop", "en", 1100),
        ("classic", "ru", 1100),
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
        let a = Code::new(mw, "First fixture");
        let b = Code::new(mw, "Second fixture");
        let unicode = Code::new(mw, "Unicode fixture");
        let short = Code::new(mw, "Short fixture");
        let outer = mw.inner.messages_scroll.hadjustment();
        assert!((outer.upper() - outer.page_size()).abs() < 2.);
        b.h.set_value(49.);
        unicode.h.set_value(61.);
        assert!(!a.x_visible("Far-Hit") && !b.x_visible("Far-Hit"));
        assert!(!unicode.x_visible("Straße") && short.x_visible("near-short"));
        assert!(editor.grab_focus());
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        assert!(mw.open_chat_find());
        wait_for("Find editor takes its normal focus", || {
            focus().is_some_and(|w| focus_in(&w, &find.search))
        })
        .await;

        query("FAR-HIT");
        assert_eq!(find.counter.text(), "1/2");
        wait_for("typing jumps to the first result vertically", || {
            a.y_visible(mw, "Far-Hit")
        })
        .await;
        settle().await; // let any post-allocation Find jump complete
        assert!(!a.x_visible("Far-Hit"));
        assert_eq!(
            (a.h.value(), b.h.value(), unicode.h.value()),
            (0., 49., 61.)
        );

        next();
        assert_eq!(find.counter.text(), "2/2");
        wait_for("Enter navigates within the second code pane only", || {
            b.x_visible("Far-Hit") && b.y_visible(mw, "Far-Hit")
        })
        .await;
        assert!(b.h.value() > 49.);
        assert_eq!(a.h.value(), 0.);
        let second = b.h.value();

        find.previous.emit_clicked();
        assert_eq!(find.counter.text(), "1/2");
        wait_for(
            "Previous reveals the first far-right glyphs in their own code pane",
            || a.x_visible("Far-Hit") && a.y_visible(mw, "Far-Hit"),
        )
        .await;
        assert!(a.h.value() > 0.);
        assert_eq!((b.h.value(), unicode.h.value()), (second, 61.));
        let first = a.h.value();

        // Going back must not recenter a hit the reader already sees.
        let chosen = first + 33.;
        a.h.set_value(chosen);
        wait_for("manual viewport move still shows the first hit", || {
            a.x_visible("Far-Hit")
        })
        .await;
        next();
        find.previous.emit_clicked();
        settle().await;
        assert_eq!((a.h.value(), b.h.value()), (chosen, second));

        // Reveal in both directions, including after scrolling to the tail.
        a.h.set_value(a.h.upper() - a.h.page_size());
        wait_for(
            "the first hit is now to the left of the visible code",
            || a.painted("Far-Hit").1 < 0.,
        )
        .await;
        next();
        find.previous.emit_clicked();
        wait_for("previous reveals a hit to the left", || {
            a.x_visible("Far-Hit")
        })
        .await;
        assert_eq!(b.h.value(), second);
        let first = a.h.value();

        query("STRASSE");
        assert_eq!(
            find.counter.text(),
            "1/1",
            "Unicode case folding still works"
        );
        wait_for("Unicode fallback still jumps vertically", || {
            unicode.y_visible(mw, "Straße")
        })
        .await;
        next(); // one hit wraps to itself, but still does not move sideways
        settle().await;
        assert_eq!(
            (a.h.value(), b.h.value(), unicode.h.value()),
            (first, second, 61.)
        );
        assert!(
            !unicode.x_visible("Straße"),
            "ambiguous horizontal mapping is manual"
        );
        query("near-short");
        wait_for("ordinary short code remains searchable", || {
            short.y_visible(mw, "near-short")
        })
        .await;
        next();
        settle().await;
        assert_eq!(short.h.value(), 0.);
        assert_eq!(outer.value(), 0.);
        assert!(focus().is_some_and(|w| focus_in(&w, &find.search)));
        assert!(mw.close_focused_chat_find());
        assert!(focus().is_some_and(|w| focus_in(&w, editor)));
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        eprintln!(
            "{style} {lang}: {width}px, first code viewport {:.0}/{:.0}, revealed offset {:.0}",
            a.h.page_size(),
            a.h.upper(),
            first
        );
    }

    assert!(mw.open_chat_find());
    let a = Code::new(mw, "First fixture");
    let b = Code::new(mw, "Second fixture");
    a.h.set_value(47.);
    wait_for("initial match is offscreen before the new query", || {
        !a.x_visible("Far-Hit")
    })
    .await;
    // Press Enter before the editable's debounced search-changed: this
    // initial explicit navigation should still resolve the first hit.
    find.search.set_text("far-hit");
    next();
    wait_for("initial active wide Find has navigated", || {
        a.h.value() > 47. && a.x_visible("Far-Hit")
    })
    .await;
    a.h.set_value(51.);
    b.h.set_value(68.);
    {
        let mut st = mw.state().borrow_mut();
        st.live_sessions
            .get_mut(CHAT)
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .text = fixture_code("Live fixture", 37, "Far-Hit");
    }
    mw.inner.stream_render_at.replace(None);
    mw.update_streaming_delta();
    wait_for("the stream adds a result without navigating", || {
        find.counter.text() == "1/3"
    })
    .await;
    let live = Code::new(mw, "Live fixture");
    assert_eq!((a.h.value(), b.h.value(), live.h.value()), (51., 68., 0.));
    next();
    next();
    wait_for("explicit navigation can reveal the streamed result", || {
        live.x_visible("Far-Hit")
    })
    .await;
    assert_eq!(a.h.value(), 51.);

    // Reject an already queued explicit code jump after A -> B -> A.
    next();
    mw.select_history(OTHER);
    mw.select_history(CHAT);
    settle().await;
    assert!(!find.active());
    assert_eq!(a.h.value(), 51., "retained old label was not moved");
    assert_eq!(Code::new(mw, "First fixture").h.value(), 0.);
    assert_eq!(
        draft.text(&draft.start_iter(), &draft.end_iter(), false),
        text
    );
    assert_eq!(mw.inner.pending_attachments.borrow()[0].name, "fixture.txt");
    assert!(commands.try_recv().is_err(), "local Find sends no commands");
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn markdown_code_find_workflows() {
    libadwaita::init().unwrap();
    let app = libadwaita::Application::builder()
        .application_id("poly.caduceus.markdown-code-find-workflows")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();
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
