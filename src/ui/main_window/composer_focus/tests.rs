use super::*;
use crate::{config::Config, state::SessionState};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{cell::Cell, ffi::CString, time::Duration};

const A: &str = "composer-focus-synthetic-a";
const B: &str = "composer-focus-synthetic-b";
const DRAFT: &str = "Leave this черновик 🦊 unchanged";

const WORDS: [(Lang, &str, &str); 3] = [
    (Lang::Ru, "Перейти к полю сообщения", "Поле сообщения"),
    (Lang::En, "Focus message box", "Message box"),
    (Lang::De, "Zum Nachrichtenfeld wechseln", "Nachrichtenfeld"),
];

#[test]
fn editor_and_action_names_describe_different_things() {
    for (lang, action, field) in WORDS {
        assert_eq!(title(lang), action);
        assert_eq!(label(lang), field);
    }
}

fn descendant<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &impl IsA<gtk4::Widget>,
    wanted: &impl Fn(&T) -> bool,
) -> Option<T> {
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(value) = w.downcast_ref::<T>().filter(|w| wanted(w)) {
            return Some(value.clone());
        }
        if let Some(value) = descendant(&w, wanted) {
            return Some(value);
        }
        child = w.next_sibling();
    }
    None
}

async fn wait_for(why: &str, test: impl Fn() -> bool) {
    for _ in 0..96 {
        if test() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(test(), "{why}");
}

async fn quiet_frame() {
    glib::timeout_future(Duration::from_millis(160)).await;
}

fn active_palette(mw: &MainWindow) -> Option<gtk4::Window> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::Window>().ok())
        .find(|w| {
            w.is_mapped()
                && w.transient_for().as_ref() == Some(mw.window.upcast_ref())
                && w.title().as_deref() == Some(tr(mw.lang(), "command_palette"))
        })
}

async fn palette(mw: &MainWindow) -> gtk4::Window {
    let units = mw.window.observe_controllers();
    let action = (0..units.n_items())
        .filter_map(|i| units.item(i).and_downcast::<gtk4::ShortcutController>())
        .flat_map(|c| {
            (0..c.n_items()).filter_map(move |i| c.item(i).and_downcast::<gtk4::Shortcut>())
        })
        .find(|s| {
            s.trigger()
                .is_some_and(|t| t.to_str().eq_ignore_ascii_case("<Control>k"))
        })
        .unwrap()
        .action()
        .unwrap();
    assert!(action.activate(gtk4::ShortcutActionFlags::empty(), &mw.window, None));
    wait_for("actual Ctrl+K palette maps", || {
        active_palette(mw).is_some()
    })
    .await;
    active_palette(mw).unwrap()
}

fn keys(w: &gtk4::Window) -> gtk4::EventControllerKey {
    let list = w.observe_controllers();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gtk4::EventControllerKey>())
        .find(|c| c.name().as_deref() == Some("quick-chat-palette-keys"))
        .unwrap()
}

fn press(keys: &gtk4::EventControllerKey, code: u32) -> bool {
    keys.emit_by_name(
        "key-pressed",
        &[
            &gdk::Key::Return.into_glib(),
            &code,
            &gdk::ModifierType::empty(),
        ],
    )
}

fn release(keys: &gtk4::EventControllerKey, code: u32) {
    keys.emit_by_name::<()>(
        "key-released",
        &[
            &gdk::Key::Return.into_glib(),
            &code,
            &gdk::ModifierType::empty(),
        ],
    );
}

fn find_action(palette: &gtk4::Window, text: &str) -> Option<gtk4::Button> {
    descendant::<gtk4::Button>(palette, &|b| b.label().as_deref() == Some(text))
}

async fn filter(w: &gtk4::Window, word: &str) -> (gtk4::SearchEntry, gtk4::Button) {
    let search = descendant::<gtk4::SearchEntry>(w, &|_| true).unwrap();
    let action = find_action(w, word).expect("one existing-palette action");
    search.set_text(word);
    wait_for("localized palette filter is settled", || {
        action.is_mapped()
            && !search.text().is_empty()
            && gtk4::prelude::RootExt::focus(w).is_some_and(|f| f.is_ancestor(&search))
    })
    .await;
    (search, action)
}

fn marks(b: &gtk4::TextBuffer) -> (String, i32, Option<(i32, i32)>) {
    (
        b.text(&b.start_iter(), &b.end_iter(), false).to_string(),
        b.cursor_position(),
        b.selection_bounds().map(|(a, z)| (a.offset(), z.offset())),
    )
}

fn check_name(editor: &gtk4::TextView, expected: &str) {
    let expected = CString::new(expected).unwrap();
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            editor.upcast_ref::<gtk4::Accessible>().to_glib_none().0,
            gtk4::AccessibleProperty::Label.into_glib(),
            expected.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let value: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("editor accessible name mismatch: {value}");
    }
}

async fn not_offered(mw: &MainWindow, text: &str) {
    let w = palette(mw).await;
    assert!(find_action(&w, text).is_none());
    w.close();
    wait_for("only palette dismissed", || !w.is_mapped()).await;
}

async fn run(app: &adw::Application, appearance: &str, numeric: i32) {
    let mut cfg = Config {
        onboarding_completed: true,
        language: "en".into(),
        ..Default::default()
    };
    cfg.appearance.ui_style = appearance.into();
    let mut st = AppState::new(cfg);
    // In the narrow case an accidental activation would actually reach
    // the command queue; in the wide case the offline editor still works.
    if numeric == 410 {
        st.connection = ConnectionStatus::Connected;
    }
    st.main_session_id = Some(A.into());
    for id in [A, B] {
        st.live_sessions.insert(
            id.into(),
            SessionState {
                live_id: id.into(),
                stored_id: id.into(),
                messages: (0..24)
                    .map(|n| {
                        ChatMessage::plain(
                            format!("{id}-{n}"),
                            if n % 2 == 0 {
                                MessageRole::User
                            } else {
                                MessageRole::Assistant
                            },
                            format!(
                                "Row {n} has enough content to read.

findable résumé"
                            ),
                        )
                    })
                    .collect(),
                ..Default::default()
            },
        );
    }
    let (tx, rx) = async_channel::unbounded();
    let mw = MainWindow::new(app, Rc::new(RefCell::new(st)), tx);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    mw.window.set_default_size(numeric, 710);
    mw.present();
    wait_for("main layout is mapped at the requested width", || {
        mw.window.width() == numeric && mw.inner.input_view.is_mapped()
    })
    .await;
    if numeric != 410 {
        assert!(!mw.inner.shell.is_collapsed());
        mw.inner.shell.set_show_sidebar(true);
    }
    let input = &mw.inner.input_view;
    let text = input.buffer();
    let layout = mw.inner.messages_scroll.vadjustment();
    text.set_text(DRAFT);
    mw.add_attachment(Attachment {
        id: "scratch-file".into(),
        name: "scratch.txt".into(),
        is_image: false,
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
    });

    let display = gtk4::prelude::WidgetExt::display(&mw.window);
    let primary_clip = display.primary_clipboard();
    let normal_clip = display.clipboard();
    let primary_changes = Rc::new(Cell::new(0));
    let normal_changes = Rc::new(Cell::new(0));
    let p = primary_changes.clone();
    let c = normal_changes.clone();
    // Observe only change counts on the private display, never read either clipboard.
    let p_handler = primary_clip.connect_changed(move |_| p.set(p.get() + 1));
    let c_handler = normal_clip.connect_changed(move |_| c.set(c.get() + 1));

    for ((locale, word, field), code) in WORDS.into_iter().zip(["ru", "en", "de"]) {
        mw.inner.state.borrow_mut().config.language = code.into();
        mw.retranslate();
        assert_eq!(mw.lang(), locale);
        check_name(input, field);

        // Open the existing Find through its own palette action. Focusing
        // the composer must not close Find or change its search/hit/scroll.
        let find_palette = palette(&mw).await;
        let (_, start_find) = filter(&find_palette, chat_find::title(locale)).await;
        start_find.emit_clicked();
        wait_for("existing Find opens from Ctrl+K", || {
            mw.inner.chat_find.active()
        })
        .await;
        let find = descendant::<gtk4::SearchEntry>(&mw.inner.chat_find.root, &|_| true).unwrap();
        find.set_text("résumé");
        let counter = descendant::<gtk4::Label>(&mw.inner.chat_find.root, &|w| {
            w.has_css_class("chat-find-count")
        })
        .unwrap();
        wait_for("loaded matches are indexed", || {
            counter.text().contains("24")
        })
        .await;
        quiet_frame().await;
        let count = counter.text();
        let scroll_at = layout.lower() + (layout.upper() - layout.page_size()) * 0.38;
        layout.set_value(scroll_at);
        quiet_frame().await;
        assert!(layout.value() > 0.);
        let y = layout.value();
        // Opening and typing in the existing Find surface are separate
        // actions. Set and verify the editor's range when those are settled.
        text.select_range(&text.iter_at_offset(13), &text.iter_at_offset(4));
        quiet_frame().await;
        let before = marks(&text);
        assert_eq!(before.2, Some((4, 13)));
        let old_clipboards = (primary_changes.get(), normal_changes.get());

        let w = palette(&mw).await;
        let (search, action) = filter(&w, word).await;
        if numeric == 410 {
            let enter = keys(&w);
            assert!(!press(&enter, 36));
            search.emit_activate();
            assert!(
                press(&enter, 36),
                "auto-repeat is absorbed by the old palette"
            );
            search.emit_activate();
            release(&enter, 37);
            assert!(w.is_mapped());
            assert!(rx.try_recv().is_err());
            release(&enter, 36);
        } else {
            action.emit_clicked();
        }
        wait_for("one explicit action focuses the existing editor", || {
            !w.is_mapped()
                && gtk4::prelude::RootExt::focus(&mw.window).as_ref() == Some(input.upcast_ref())
        })
        .await;
        quiet_frame().await;
        assert!(mw.inner.chat_find.active());
        assert_eq!(mw.inner.shell.shows_sidebar(), numeric != 410);
        assert_eq!(find.text(), "résumé");
        assert_eq!(counter.text(), count);
        assert!((layout.value() - y).abs() < 1.);
        assert_eq!(marks(&text), before);
        assert_eq!(
            (primary_changes.get(), normal_changes.get()),
            old_clipboards
        );
        assert_eq!(mw.inner.pending_attachments.borrow()[0].id, "scratch-file");
        assert_eq!(mw.active_id().as_deref(), Some(A));
        assert!(rx.try_recv().is_err());
        mw.close_focused_chat_find();
    }
    primary_clip.disconnect(p_handler);
    normal_clip.disconnect(c_handler);

    let word = title(mw.lang());
    if numeric == 410 {
        assert!(mw.inner.shell.is_collapsed() && mw.inner.chat_split.is_collapsed());
        for drawer in [&mw.inner.shell, &mw.inner.chat_split] {
            drawer.set_show_sidebar(true);
            not_offered(&mw, word).await;
            assert!(
                drawer.shows_sidebar(),
                "action did not dismiss the covering drawer"
            );
            drawer.set_show_sidebar(false);
        }
    }
    mw.inner.opening.set(Some(17));
    not_offered(&mw, word).await;
    assert_eq!(mw.inner.opening.replace(None), Some(17));

    input.set_editable(false);
    not_offered(&mw, word).await;
    assert!(!input.is_editable());
    input.set_editable(true);

    let extra = Attachment {
        id: "another-scratch-file".into(),
        name: "another.txt".into(),
        is_image: false,
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
    };
    mw.add_attachment(extra);
    let clear = &mw.inner.attachment_clear;
    let show =
        descendant::<gtk4::Button>(&clear.row, &|b| b.has_css_class("attachment-clear")).unwrap();
    show.emit_clicked();
    assert!(clear.slot.is_visible());
    not_offered(&mw, word).await;
    assert!(clear.slot.is_visible(), "confirmation was not dismissed");
    descendant::<gtk4::Button>(&clear.slot, &|b| b.has_css_class("attachment-clear-cancel"))
        .unwrap()
        .emit_clicked();
    assert!(!clear.slot.is_visible());
    assert_eq!(mw.inner.pending_attachments.borrow().len(), 2);

    let dest = gtk4::Label::new(Some("Local fixture page"));
    mw.show_destination(&dest);
    not_offered(&mw, word).await;
    assert!(dest.is_mapped());
    mw.close_destination(&dest);
    wait_for("the restored chat editor is mapped", || input.is_mapped()).await;

    let w = palette(&mw).await;
    let (search, old_button) = filter(&w, word).await;
    let enter = keys(&w);
    assert!(!press(&enter, 36));
    search.emit_activate();
    mw.select_history(B);
    mw.select_history(A);
    release(&enter, 36);
    assert!(
        w.is_mapped(),
        "old action cannot change focus in a different visit"
    );
    assert!(!old_button.is_sensitive());
    w.close();
    wait_for("old palette closed", || !w.is_mapped()).await;
    old_button.emit_clicked();
    assert_eq!(marks(&text).0, DRAFT);
    assert_eq!(mw.inner.pending_attachments.borrow()[0].id, "scratch-file");

    if numeric != 410 {
        mw.start_local_new_chat();
        assert_eq!(mw.active_id(), None);
        assert_eq!(
            mw.inner.state.borrow().connection,
            ConnectionStatus::Disconnected
        );
        text.set_text("Unsent local text");
        text.place_cursor(&text.iter_at_offset(7));
        let before = marks(&text);
        let w = palette(&mw).await;
        let (_, button) = filter(&w, word).await;
        button.emit_clicked();
        wait_for(
            "the provisional offline editor can still take focus",
            || {
                !w.is_mapped()
                    && gtk4::prelude::RootExt::focus(&mw.window).as_ref()
                        == Some(input.upcast_ref())
            },
        )
        .await;
        assert_eq!(marks(&text), before);
    }
    assert!(rx.try_recv().is_err());
    mw.window.destroy();
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn composer_focus_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.private-composer-focus")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    crate::load_css(&Config::default().appearance);
    glib::MainContext::default().block_on(async {
        run(&app, "desktop", 410).await;
        run(&app, "classic", 1100).await;
    });
}
