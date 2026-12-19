use super::*;
use crate::{config::Config, state::SessionState, ui::copy_test::Capture};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{cell::Cell, ffi::CString, time::Duration};

struct Words {
    code: &'static str,
    lang: Lang,
    note: &'static str,
    message: &'static str,
    code_name: &'static str,
    full_code: &'static str,
}

const WORDS: [Words; 3] = [
    Words {
        code: "ru",
        lang: Lang::Ru,
        note: "Скопировано",
        message: "Копировать сообщение",
        code_name: "Копировать код",
        full_code: "Скопировать весь код",
    },
    Words {
        code: "en",
        lang: Lang::En,
        note: "Copied",
        message: "Copy message",
        code_name: "Copy code",
        full_code: "Copy full code",
    },
    Words {
        code: "de",
        lang: Lang::De,
        note: "Kopiert",
        message: "Nachricht kopieren",
        code_name: "Code kopieren",
        full_code: "Ganzen Code kopieren",
    },
];

#[test]
fn completed_code_label_and_existing_confirmation_are_localized() {
    for case in WORDS {
        assert_eq!(code_copy_name(case.lang), case.code_name);
        assert_eq!(tr(case.lang, "copied"), case.note);
    }
}

fn descendants<T: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<T> {
    let mut result = Vec::new();
    let mut cursor = root.first_child();
    while let Some(w) = cursor {
        if let Ok(child) = w.clone().downcast::<T>() {
            result.push(child);
        }
        result.extend(descendants(&w));
        cursor = w.next_sibling();
    }
    result
}

fn check_name(button: &gtk4::Button, title: &str) {
    let title = CString::new(title).unwrap();
    // Read the name from GTK's private test accessibility context.
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            button.upcast_ref::<gtk4::Accessible>().to_glib_none().0,
            gtk4::AccessibleProperty::Label.into_glib(),
            title.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let value: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("accessible name mismatch: {value}");
    }
}

async fn wait_for(condition: impl Fn() -> bool) {
    for _ in 0..80 {
        if condition() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(condition(), "copy fixture did not reach expected state");
}

fn toast_is(mw: &MainWindow, title: &str) -> adw::Toast {
    let toast = mw
        .inner
        .copy_feedback
        .upgrade()
        .expect("feedback after copy");
    assert_eq!(toast.title().as_deref(), Some(title));
    assert_eq!(toast.timeout(), 2);
    assert!(toast.button_label().is_none_or(|label| label.is_empty()));
    toast
}

fn code_cards(mw: &MainWindow) -> Vec<gtk4::Box> {
    descendants::<gtk4::Box>(&mw.inner.messages_box)
        .into_iter()
        .filter(|b| b.has_css_class("code-block"))
        .collect()
}

fn code_button(card: &gtk4::Box) -> gtk4::Button {
    descendants::<gtk4::Button>(card)
        .into_iter()
        .find(|b| b.icon_name().as_deref() == Some("edit-copy-symbolic"))
        .unwrap()
}

const CHAT: &str = "copy-feedback-fixture";
const OTHER: &str = "copy-feedback-other";
const QUESTION: &str = "  Вопрос <&> / Frage\nSecond visible line 🙂  ";
const CODE: &str = "  hello = 'код 🦊'\n  opaque <&> literal";
const DRAFT: &str = "Keep this selected draft, please.";

async fn exercise(
    mw: &MainWindow,
    sink: &Capture,
    case: &Words,
    layout: (&str, i32),
    fixture: (&str, &str),
    clipboard_signals: impl Fn() -> (usize, usize),
) {
    let (style, width) = layout;
    let (markdown, long) = fixture;
    {
        let mut st = mw.state().borrow_mut();
        st.config.language = case.code.into();
        st.config.appearance.ui_style = style.into();
    }
    mw.window.set_default_size(width, 690);
    mw.retranslate();
    wait_for(|| (mw.window.width() - width).abs() <= 8).await;
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    glib::timeout_future(Duration::from_millis(210)).await;
    wait_for(|| mw.transcript_view_context().is_some() && mw.inner.messages_box.is_mapped()).await;
    let editor = &mw.inner.input_view;
    let draft = editor.buffer();
    draft.set_text(DRAFT);
    let messages: Vec<_> = descendants::<gtk4::Button>(&mw.inner.messages_box)
        .into_iter()
        .filter(|b| b.tooltip_text().as_deref() == Some(case.message))
        .collect();
    assert_eq!(messages.len(), 2);
    for button in &messages {
        check_name(button, case.message);
    }
    let cards = code_cards(mw);
    assert_eq!(cards.len(), 2);
    let short_copy = code_button(&cards[0]);
    let full_copy = code_button(&cards[1]);
    check_name(&short_copy, case.code_name);
    check_name(&full_copy, case.code_name);
    let fold = descendants::<gtk4::Button>(&cards[1])
        .into_iter()
        .find(|b| b.has_css_class("markdown-code-disclosure"))
        .unwrap();
    fold.emit_clicked();
    assert_eq!(full_copy.tooltip_text().as_deref(), Some(case.full_code));
    check_name(&full_copy, case.full_code);
    assert!(mw.inner.copy_feedback.upgrade().is_none() && sink.take().is_empty());

    // Finish the fixture's layout changes before selecting the editor text.
    glib::timeout_future(Duration::from_millis(210)).await;
    assert!(editor.grab_focus());
    draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
    glib::timeout_future(Duration::from_millis(155)).await;
    let before = clipboard_signals();
    let check_editor = |stage: &str| {
        assert_eq!(
            draft
                .text(&draft.start_iter(), &draft.end_iter(), false)
                .as_str(),
            DRAFT,
        );
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12)),
            "{style} {} {width}: composer selection {stage}",
            case.code
        );
        assert_eq!(
            gtk4::prelude::GtkWindowExt::focus(&mw.window).as_ref(),
            Some(editor.upcast_ref())
        );
        assert_eq!(clipboard_signals(), before);
    };

    for (button, payload) in [
        (&messages[0], QUESTION),
        (&messages[1], markdown),
        (&short_copy, CODE),
        (&full_copy, long),
    ] {
        check_editor("before pressing Copy");
        let bounds = button.compute_bounds(&mw.window).unwrap();
        assert!(
            button.is_mapped()
                && bounds.width() > 0.
                && bounds.x() >= 0.
                && bounds.x() + bounds.width() <= mw.window.width() as f32 + 1.
        );
        button.emit_clicked();
        assert_eq!(sink.take(), vec![(payload.to_owned(), false)]);
        let toast = toast_is(mw, case.note);
        // Existing repeated intentional copies still write once each, but
        // should not stack a queue of "Copied" toasts.
        button.emit_clicked();
        assert_eq!(sink.take(), vec![(payload.to_owned(), true)]);
        assert_eq!(toast_is(mw, case.note), toast);
        check_editor("after feedback");
        toast.dismiss();
        wait_for(|| mw.inner.copy_feedback.upgrade().is_none()).await;
    }

    fold.emit_clicked();
    check_name(&full_copy, case.code_name);
    assert!(sink.take().is_empty() && mw.inner.copy_feedback.upgrade().is_none());
    eprintln!(
        "{style} {} {width}px: message, answer, and settled code write once before feedback",
        case.code
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh with GTK_A11Y=test"]
fn copy_feedback_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.copy-feedback-workflows")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();

    let long = (0..54)
        .map(|i| format!("  source line {i} · хвост"))
        .collect::<Vec<_>>()
        .join("\n");
    let markdown = format!("Plain reply\n\n```text\n{CODE}\n```\n\n```text\n{long}\n```");
    let cfg = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&cfg.appearance);
    let mut st = AppState::new(cfg);
    st.main_session_id = Some(CHAT.into());
    st.live_sessions.insert(
        CHAT.into(),
        SessionState {
            live_id: CHAT.into(),
            stored_id: CHAT.into(),
            messages: vec![
                ChatMessage::plain("question".into(), MessageRole::User, QUESTION.into()),
                ChatMessage::plain("answer".into(), MessageRole::Assistant, markdown.clone()),
            ],
            ..Default::default()
        },
    );
    st.live_sessions.insert(
        OTHER.into(),
        SessionState {
            live_id: OTHER.into(),
            stored_id: OTHER.into(),
            ..Default::default()
        },
    );
    let (tx, commands) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(st)), tx);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    mw.present();

    let display = gtk4::prelude::WidgetExt::display(&mw.window);
    let primary = Rc::new(Cell::new(0));
    let regular = Rc::new(Cell::new(0));
    for (clipboard, count) in [
        (display.primary_clipboard(), primary.clone()),
        (display.clipboard(), regular.clone()),
    ] {
        clipboard.connect_changed(move |_| count.set(count.get() + 1));
    }
    let inner = Rc::downgrade(&mw.inner);
    let sink = Capture::new(move || inner.upgrade().unwrap().copy_feedback.upgrade().is_some());
    glib::MainContext::default().block_on(async {
        for (case, style, width) in [
            (&WORDS[0], "desktop", 410),
            (&WORDS[1], "desktop", 1100),
            (&WORDS[2], "classic", 410),
            (&WORDS[1], "classic", 1100),
        ] {
            exercise(&mw, &sink, case, (style, width), (&markdown, &long), || {
                (primary.get(), regular.get())
            })
            .await;
        }

        let old = descendants::<gtk4::Button>(&mw.inner.messages_box)
            .into_iter()
            .find(|b| b.tooltip_text().as_deref() == Some(WORDS[1].message))
            .unwrap();
        mw.select_history(OTHER);
        let before_stale = regular.get();
        old.emit_clicked();
        assert!(sink.take().is_empty() && mw.inner.copy_feedback.upgrade().is_none());
        assert_eq!(regular.get(), before_stale);

        // The shared renderer still copies a live block with its old behavior.
        mw.select_history(CHAT);
        {
            let mut state = mw.state().borrow_mut();
            let session = state.live_sessions.get_mut(CHAT).unwrap();
            session.messages.last_mut().unwrap().is_streaming = true;
            session.is_generating = true;
        }
        mw.refresh_chat();
        let card = code_cards(&mw).remove(0);
        let hot_copy = code_button(&card);
        assert_eq!(
            hot_copy.tooltip_text().as_deref(),
            Some(tr(Lang::En, "copy"))
        );
        let before_hot = regular.get();
        hot_copy.emit_clicked();
        assert_eq!(sink.take(), vec![(CODE.to_owned(), false)]);
        assert!(mw.inner.copy_feedback.upgrade().is_none());
        assert_eq!(regular.get(), before_hot);
    });
    // The test display can signal its initial clipboard ownership on
    // realization; every activation is measured around that click instead.
    let command = commands.try_recv();
    assert!(command.is_err(), "unexpected UI command: {command:?}");
}
