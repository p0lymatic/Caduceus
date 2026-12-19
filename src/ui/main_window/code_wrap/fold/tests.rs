use super::*;
use crate::{config::Config, state::SessionState};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{ffi::CString, time::Duration};

const A: &str = "fold-fixture-a";
const B: &str = "fold-fixture-b";
const TAIL: &str = "tail-only-fixture";
const HEAD: &str = "head-only-fixture";

#[test]
fn short_blocks_have_no_disclosure_and_excerpt_keeps_line_and_byte_budgets() {
    assert!(excerpt(&"line\n".repeat(LONG - 1)).is_none());
    let source = (0..LONG)
        .map(|i| format!("  {i} 雪"))
        .collect::<Vec<_>>()
        .join("\n");
    let (n, shown) = excerpt(&source).unwrap();
    assert_eq!(n, LONG);
    assert_eq!(shown, "  0 雪\n  1 雪\n  2 雪\n  3 雪\n  4 雪\n  5 雪");
    assert_eq!(expanded_title(Lang::De), "Code einklappen");
    assert_eq!(expand_title(Lang::Ru, 48), "Показать все 48 строк");
    assert_eq!(expand_title(Lang::Ru, 51), "Показать все 51 строку");
    assert_eq!(expand_title(Lang::Ru, 112), "Показать все 112 строк");
    let long_line = format!(" x{}\n{}", "🦊".repeat(BYTES), "line\n".repeat(LONG));
    let (n, shown) = excerpt(&long_line).unwrap();
    assert_eq!(n, LONG + 1);
    assert!(shown.len() <= BYTES && shown.ends_with('🦊'));
    assert!(long_line.starts_with(shown) && !shown.contains('\n'));
}

fn child<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &impl IsA<gtk4::Widget>,
    wanted: &impl Fn(&T) -> bool,
) -> Option<T> {
    for w in siblings(root) {
        if let Some(found) = w.downcast_ref::<T>().filter(|w| wanted(w)) {
            return Some(found.clone());
        }
        if let Some(found) = child(&w, wanted) {
            return Some(found);
        }
    }
    None
}

struct Code {
    full: gtk4::ScrolledWindow,
    label: gtk4::Label,
    button: Option<gtk4::Button>,
    wrap: Option<gtk4::ToggleButton>,
    copy: gtk4::Button,
}

fn code(mw: &MainWindow, prefix: &str) -> Code {
    let full = child::<gtk4::ScrolledWindow>(&mw.inner.messages_box, &|w| {
        w.has_css_class(CODE_SCROLLER)
            && child::<gtk4::Label>(w, &|l| l.text().starts_with(prefix)).is_some()
    })
    .unwrap();
    let label = child::<gtk4::Label>(&full, &|l| l.has_css_class("code-content")).unwrap();
    let card = full.parent().unwrap();
    let button = child::<gtk4::Button>(&card, &|b| b.has_css_class(BUTTON));
    let wrap = child::<gtk4::ToggleButton>(&card, &|w| w.has_css_class(TOGGLE));
    let copy = child::<gtk4::Button>(&card, &|b| {
        b.icon_name().as_deref() == Some("edit-copy-symbolic")
    })
    .unwrap();
    Code {
        full,
        label,
        button,
        wrap,
        copy,
    }
}

fn assert_disclosure(b: &gtk4::Button, title: &str, expanded: bool) {
    let caption = b.child().and_downcast::<gtk4::Label>().unwrap();
    assert_eq!(caption.text().as_str(), title);
    assert_eq!(b.tooltip_text().as_deref(), Some(title));
    assert!(b.is_focusable() && !b.gets_focus_on_click());
    let a = b.upcast_ref::<gtk4::Accessible>();
    let title = CString::new(title).unwrap();
    let states = unsafe {
        [
            gtk4::ffi::gtk_test_accessible_check_property(
                a.to_glib_none().0,
                gtk4::AccessibleProperty::Label.into_glib(),
                title.as_ptr(),
            ),
            gtk4::ffi::gtk_test_accessible_check_state(
                a.to_glib_none().0,
                gtk4::AccessibleState::Expanded.into_glib(),
                expanded.into_glib(),
            ),
        ]
    };
    for state in states {
        if !state.is_null() {
            let mismatch: glib::GString = unsafe { from_glib_full(state) };
            panic!("native disclosure state/name mismatch: {mismatch}");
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

fn long_source(first: &str, last: &str) -> String {
    let middle = (1..=46)
        .map(|i| format!("  literal row {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("{first}\n{middle}\n{last}")
}

fn code_message(id: &str, source: &str) -> ChatMessage {
    ChatMessage::plain(
        id.into(),
        MessageRole::Assistant,
        format!("~~~text\n{source}\n~~~"),
    )
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let source = long_source(
        HEAD,
        &format!("  <<{}>> {TAIL} suffix", "prefix ".repeat(55)),
    );
    let second = format!("other-code-start\n{} trailing\nend", "space ".repeat(90));
    {
        let mut st = mw.state().borrow_mut();
        for chat in [A, B] {
            let mut messages = vec![
                code_message("same-long-id", &source),
                code_message("second-code-id", &second),
            ];
            messages.extend((0..30).map(|i| {
                ChatMessage::plain(
                    format!("filler-{i}"),
                    MessageRole::Assistant,
                    format!("Plain unrelated row {i}.\n\nMore ordinary text."),
                )
            }));
            if chat == A {
                let mut live = code_message("live-code", &long_source("Live-fixture", "live-end"));
                live.is_streaming = true;
                messages.push(live);
            }
            let mut session = SessionState {
                live_id: chat.into(),
                stored_id: chat.into(),
                title: "Native code disclosure".into(),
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
    let draft = editor.buffer();
    let original = "Keep this selected draft and attachment untouched";
    draft.set_text(original);
    mw.inner.pending_attachments.replace(vec![Attachment {
        id: "fold-fixture-file".into(),
        name: "fixture.txt".into(),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }]);
    mw.refresh_attachments_strip();
    let active_focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let writes = Rc::new(Cell::new(0));
    let count = writes.clone();
    gtk4::prelude::WidgetExt::display(&mw.window)
        .clipboard()
        .connect_changed(move |_| count.set(count.get() + 1));

    for (style, lang, width, open, show, no_hit) in [
        (
            "desktop",
            "ru",
            410,
            "Свернуть код",
            "Показать все 48 строк",
            "Нет совпадений",
        ),
        (
            "classic",
            "de",
            410,
            "Code einklappen",
            "Alle 48 Zeilen anzeigen",
            "Keine Treffer",
        ),
        (
            "desktop",
            "en",
            1100,
            "Collapse code",
            "Show all 48 lines",
            "No matches",
        ),
        (
            "classic",
            "ru",
            1100,
            "Свернуть код",
            "Показать все 48 строк",
            "Нет совпадений",
        ),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        wait_for("actual GTK window width", || {
            (mw.window.width() - width).abs() <= 8
        })
        .await;
        settle().await;
        let a = code(mw, HEAD);
        let b = code(mw, "other-code-start");
        let tall = code(mw, "Live-fixture");
        let key = a.button.as_ref().unwrap();
        let wrap = a.wrap.as_ref().unwrap();
        assert!(a.full.is_visible() && a.full.is_mapped());
        assert!(b.button.is_none() && tall.button.is_none() && tall.wrap.is_none());
        assert_disclosure(key, open, true);
        assert!(wrap.is_visible());
        assert_eq!(a.label.text().as_str(), source);
        let b_h = b.full.hadjustment();
        b_h.set_value(59.);
        assert_eq!(b_h.value(), 59.);
        let open_height = a.full.height();
        let v = mw.inner.messages_scroll.vadjustment();
        let x = mw.inner.messages_scroll.hadjustment();

        assert!(editor.grab_focus());
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        assert!(mw.open_chat_find());
        let search = child::<gtk4::SearchEntry>(&mw.inner.chat_find.root, &|w| {
            w.has_css_class("chat-find-entry")
        })
        .unwrap();
        let counter = child::<gtk4::Label>(&mw.inner.chat_find.root, &|w| {
            w.has_css_class("chat-find-count")
        })
        .unwrap();
        let query = |s: &str| {
            search.set_text(s);
            search.emit_by_name::<()>("search-changed", &[]);
        };
        let next = || search.emit_by_name::<()>("activate", &[]);
        mw.latest_find_scroll(0.);
        query(TAIL);
        assert_eq!(counter.text(), "1/1");
        // The user explicitly jumps but folds the old rendered block before
        // the frame: neither that stale jump nor re-indexing can move X/Y.
        next();
        key.emit_clicked();
        assert!(!a.full.is_visible() && !a.label.is_mapped() && !wrap.is_visible());
        assert_eq!(counter.text().as_str(), no_hit);
        settle().await;
        assert_disclosure(key, show, false);
        assert!(key.is_mapped());
        let bounds = key.compute_bounds(&mw.window).unwrap();
        assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32);
        assert!(!key
            .child()
            .and_downcast::<gtk4::Label>()
            .unwrap()
            .layout()
            .is_ellipsized());
        let preview = a.full.next_sibling().unwrap();
        assert!(preview.has_css_class(PREVIEW) && preview.is_mapped());
        let preview_height = preview.height();
        assert!(preview_height < open_height);
        assert!(a.copy.is_mapped());
        assert_eq!(
            a.copy.tooltip_text().as_deref(),
            Some(mw.lang().t(
                "Скопировать весь код",
                "Copy full code",
                "Ganzen Code kopieren"
            ))
        );
        let preview_label =
            child::<gtk4::Label>(&preview, &|l| l.has_css_class("code-content")).unwrap();
        assert!(
            source.starts_with(preview_label.text().as_str())
                && !preview_label.text().contains(TAIL)
        );
        assert_eq!(
            a.label.text().as_str(),
            source,
            "full code and Copy stay exact"
        );
        assert_eq!(
            v.value(),
            0.,
            "cancelled Find request did not move to the hidden tail"
        );
        assert_eq!(a.full.hadjustment().value(), 0.);
        assert_eq!(x.value(), 0.);
        assert_eq!(b_h.value(), 59.);
        assert!(b.full.is_visible() && b.label.text().as_str() == second);
        assert_eq!(search.text(), TAIL);
        assert!(active_focus()
            .is_some_and(|w| w == *search.upcast_ref::<gtk4::Widget>() || w.is_ancestor(&search)));

        key.emit_clicked();
        assert!(a.full.is_visible() && !preview.is_visible() && wrap.is_visible());
        assert_disclosure(key, open, true);
        assert_eq!(
            a.copy.tooltip_text().as_deref(),
            Some(tr(mw.lang(), "copy"))
        );
        assert_eq!(counter.text(), "1/1");
        assert_eq!(search.text(), TAIL);
        settle().await;
        assert_eq!(
            v.value(),
            0.,
            "restoring search visibility is not navigation"
        );
        next();
        wait_for(
            "a deliberate later step reaches the real displayed tail",
            || v.value() > 200. && a.full.hadjustment().value() > 200.,
        )
        .await;

        // Separate proof of what actually remains searchable while folded.
        mw.latest_find_scroll(0.);
        key.emit_clicked();
        assert_eq!(counter.text().as_str(), no_hit);
        query(HEAD);
        assert_eq!(counter.text(), "1/1");
        let note =
            child::<gtk4::Label>(&preview, &|l| l.has_css_class("markdown-code-excerpt-note"))
                .unwrap();
        query(note.text().as_str());
        assert_eq!(
            counter.text().as_str(),
            no_hit,
            "the preview hint is not source text"
        );
        assert!(mw.close_focused_chat_find());
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        key.emit_clicked();
        assert_eq!(writes.get(), 0, "disclosures do not update a clipboard");
        eprintln!(
            "{style} {lang}: {}px; open {open_height}px, preview {}px; tail 1→0→1",
            mw.window.width(),
            preview_height
        );
    }

    // A normal locale remount retains both independent code choices.
    let old = code(mw, HEAD);
    let old_click = old.button.as_ref().unwrap();
    old.wrap.as_ref().unwrap().emit_clicked();
    assert!(old.label.wraps());
    assert!(old_click.grab_focus());
    old_click.emit_clicked();
    assert_eq!(
        active_focus().as_ref(),
        Some(old_click.upcast_ref::<gtk4::Widget>())
    );
    mw.state().borrow_mut().config.language = "de".into();
    mw.retranslate();
    settle().await;
    let attached = code(mw, HEAD);
    let control = attached.button.as_ref().unwrap();
    assert!(!attached.full.is_visible() && attached.label.wraps());
    old_click.emit_clicked();
    assert!(!attached.full.is_visible(), "retiring control was inert");

    let page = gtk4::Label::new(Some("Private fixture destination"));
    mw.show_destination(&page);
    settle().await;
    assert!(
        !attached.full.is_visible(),
        "do not reveal old code behind another page"
    );
    mw.close_destination(&page);
    wait_for("returning reloads a view with open, unwrapped code", || {
        control.is_mapped() && attached.full.is_visible() && !attached.label.wraps()
    })
    .await;
    control.emit_clicked();
    assert!(!attached.full.is_visible());
    mw.select_history(B);
    settle().await;
    assert!(code(mw, HEAD).full.is_visible());
    mw.select_history(A);
    settle().await;
    assert!(code(mw, HEAD).full.is_visible());
    control.emit_clicked();
    assert!(code(mw, HEAD).full.is_visible());
    assert_eq!(
        draft.text(&draft.start_iter(), &draft.end_iter(), false),
        original
    );
    assert_eq!(mw.inner.pending_attachments.borrow()[0].name, "fixture.txt");
    assert!(
        commands.try_recv().is_err(),
        "local folding never sends a command"
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh env GTK_A11Y=test"]
fn code_fold_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.code-fold-workflows")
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
