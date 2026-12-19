use super::*;
use crate::{
    config::Config,
    state::{SessionState, UiCommand},
};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{ffi::CString, io::Cursor, time::Duration};

const A: &str = "inline-image-fixture-a";
const B: &str = "inline-image-fixture-b";
const SIZE: (u32, u32) = (600, 108);
const LEFT: [u8; 4] = [224, 18, 42, 255];
const RIGHT: [u8; 4] = [21, 179, 68, 255];

fn image(left: [u8; 4], right: [u8; 4]) -> Arc<Attachment> {
    let source = image::RgbaImage::from_fn(SIZE.0, SIZE.1, |x, _| {
        image::Rgba(if x < 42 {
            left
        } else if x >= SIZE.0 - 42 {
            right
        } else {
            [24, 45, 202, 255]
        })
    });
    let mut png = Cursor::new(Vec::new());
    source.write_to(&mut png, image::ImageFormat::Png).unwrap();
    Arc::new(Attachment {
        id: "same-attachment-id".into(),
        name: "same-name.png".into(),
        is_image: true,
        mime: "image/png".into(),
        base64_data: String::new(),
        raw_bytes: png.into_inner(),
    })
}

fn ordinary_file() -> Attachment {
    Attachment {
        id: "retained-file".into(),
        name: "fixture.txt".into(),
        is_image: false,
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: b"synthetic; no disk reads".to_vec(),
    }
}

fn message_with_image(image: Arc<Attachment>) -> ChatMessage {
    let mut m = ChatMessage::plain(
        "same-message-id".into(),
        MessageRole::User,
        "Изображение · image".into(),
    );
    let invalid = Attachment {
        is_image: true,
        name: "not-an-image.png".into(),
        ..ordinary_file()
    };
    m.attachments = vec![image, ordinary_file().into(), invalid.into()];
    m
}

#[test]
fn existing_bounded_decoder_keeps_both_original_edges() {
    assert!(!acceptable_size(0));
    assert!(acceptable_size(1));
    assert!(acceptable_size(MAX_IMAGE_BYTES));
    assert!(!acceptable_size(MAX_IMAGE_BYTES + 1));
    let image = image(LEFT, RIGHT);
    let pixels = crate::ui::desktop::decode_image(&image.raw_bytes).unwrap();
    assert_eq!(pixels.dimensions(), SIZE);
    assert_eq!(pixels.get_pixel(0, 40).0, LEFT);
    assert_eq!(pixels.get_pixel(SIZE.0 - 1, 40).0, RIGHT);
    assert!(crate::ui::desktop::decode_image(b"plain fixture, not an image").is_err());
}

fn collect<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &impl IsA<gtk4::Widget>,
    css: &str,
) -> Vec<T> {
    let mut found = Vec::new();
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Some(typed) = w.downcast_ref::<T>().filter(|w| w.has_css_class(css)) {
            found.push(typed.clone());
        }
        found.extend(collect(&w, css));
        child = w.next_sibling();
    }
    found
}

fn opener(mw: &MainWindow) -> gtk4::Button {
    let buttons = collect::<gtk4::Button>(&mw.inner.messages_box, OPEN);
    assert_eq!(
        buttons.len(),
        1,
        "Only the displayed local image opens a viewer"
    );
    buttons[0].clone()
}

fn label(button: &gtk4::Button, value: &str) {
    assert_eq!(button.tooltip_text().as_deref(), Some(value));
    let a = button.upcast_ref::<gtk4::Accessible>();
    let title = CString::new(value).unwrap();
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            a.to_glib_none().0,
            gtk4::AccessibleProperty::Label.into_glib(),
            title.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let mismatch: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("native accessible name mismatch: {mismatch}");
    }
}

fn keys(dialog: &adw::Dialog) -> gtk4::EventControllerKey {
    let list = dialog.observe_controllers();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gtk4::EventControllerKey>())
        .find(|c| c.name().as_deref() == Some(KEYS))
        .unwrap()
}

fn press(keys: &gtk4::EventControllerKey, key: gdk::Key, code: u32) -> bool {
    keys.emit_by_name(
        "key-pressed",
        &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
    )
}

fn release(keys: &gtk4::EventControllerKey, key: gdk::Key, code: u32) {
    keys.emit_by_name::<()>(
        "key-released",
        &[&key.into_glib(), &code, &gdk::ModifierType::empty()],
    );
}

fn fixture_modal(mw: &MainWindow) -> gtk4::Window {
    let peer = gtk4::Window::builder()
        .transient_for(&mw.window)
        .modal(true)
        .default_width(260)
        .default_height(140)
        .child(&gtk4::Label::new(Some("Private fixture modal")))
        .build();
    peer.present();
    peer
}

async fn wait_for(why: &str, check: impl Fn() -> bool) {
    for _ in 0..100 {
        if check() {
            return;
        }
        glib::timeout_future(Duration::from_millis(25)).await;
    }
    assert!(check(), "{why}");
}

async fn current_dialog(mw: &MainWindow) -> adw::Dialog {
    wait_for("the fit-only content has been laid out", || {
        mw.window.visible_dialog().is_some_and(|d| {
            collect::<gtk4::Picture>(&d, PICTURE)
                .iter()
                .any(|p| p.is_mapped() && p.width() > 0 && p.height() > 0)
        })
    })
    .await;
    mw.window.visible_dialog().unwrap()
}

async fn dismissed(mw: &MainWindow, d: &adw::Dialog) {
    wait_for("the viewer was dismissed", || {
        mw.window.visible_dialog().is_none() && !d.is_mapped()
    })
    .await;
}

fn verify_own_texture(mw: &MainWindow, d: &adw::Dialog, left: [u8; 4], right: [u8; 4]) {
    let pictures = collect::<gtk4::Picture>(d, PICTURE);
    assert_eq!(pictures.len(), 1);
    let picture = &pictures[0];
    assert!(picture.can_shrink());
    assert_eq!(picture.content_fit(), gtk4::ContentFit::Contain);
    assert!(picture.width() >= 230 && picture.height() >= 85);
    let bounds = picture
        .compute_bounds(&mw.window)
        .expect("picture belongs to Main");
    assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32);
    let texture = picture.paintable().and_downcast::<gdk::Texture>().unwrap();
    assert_eq!(
        (texture.width(), texture.height()),
        (SIZE.0 as i32, SIZE.1 as i32)
    );
    // The test reads its synthetic in-process paintable, not a screenshot,
    // a system clipboard, an image on disk or a private chat.
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let pixel = |x: usize| {
        let i = stride * 40 + x * 4;
        &bytes[i..i + 4]
    };
    assert_eq!(pixel(0), left);
    assert_eq!(pixel((SIZE.0 - 1) as usize), right);
}

fn editor_state(mw: &MainWindow) -> (String, i32, Option<(i32, i32)>, Vec<String>) {
    let buffer = mw.inner.input_view.buffer();
    (
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string(),
        buffer.cursor_position(),
        buffer
            .selection_bounds()
            .map(|(a, b)| (a.offset(), b.offset())),
        mw.inner
            .pending_attachments
            .borrow()
            .iter()
            .map(|a| a.id.clone())
            .collect(),
    )
}

async fn exercise(mw: &MainWindow, ui: &async_channel::Receiver<UiCommand>) {
    let viewer = &mw.inner.inline_image;
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    {
        let mut st = mw.state().borrow_mut();
        for (chat, img) in [(A, image(LEFT, RIGHT)), (B, image(RIGHT, LEFT))] {
            st.live_sessions.insert(
                chat.into(),
                SessionState {
                    live_id: chat.into(),
                    stored_id: chat.into(),
                    title: chat.into(),
                    messages: vec![message_with_image(img)],
                    ..Default::default()
                },
            );
        }
        st.main_session_id = Some(A.into());
    }
    mw.retranslate();
    let editor = &mw.inner.input_view;
    let buffer = editor.buffer();
    let text = "Keep this draft unchanged, вместе с файлом";
    buffer.set_text(text);
    mw.inner.pending_attachments.replace(vec![ordinary_file()]);
    mw.refresh_attachments_strip();

    for (style, lang, width, open, close) in [
        (
            "desktop",
            "ru",
            410,
            "Открыть изображение",
            "Закрыть изображение",
        ),
        ("desktop", "en", 1100, "Open image", "Close image"),
        ("classic", "de", 410, "Bild öffnen", "Bild schließen"),
        ("classic", "en", 1100, "Open image", "Close image"),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.window.set_default_size(width, 740);
        mw.retranslate();
        let b = opener(mw);
        wait_for(
            "Main and its existing thumbnail have reached the requested width",
            || (mw.window.width() - width).abs() <= 2 && b.is_mapped() && b.width() > 0,
        )
        .await;
        glib::timeout_future(Duration::from_millis(210)).await;
        label(&b, open);
        assert!(b.is_sensitive() && b.is_focusable() && !b.gets_focus_on_click());
        // Pointer activation must not move focus out of the selected
        // composer first. Key activation starts with the button already
        // focused; take its baseline after that stock GTK focus transition.
        let prior_focus = if style == "classic" {
            assert!(b.grab_focus());
            b.clone().upcast::<gtk4::Widget>()
        } else {
            assert!(editor.grab_focus());
            editor.clone().upcast::<gtk4::Widget>()
        };
        buffer.select_range(&buffer.iter_at_offset(7), &buffer.iter_at_offset(2));
        glib::timeout_future(Duration::from_millis(120)).await;
        let before = editor_state(mw);
        assert_eq!(before.2, Some((2, 7)), "{style}: pre-activation selection");
        assert_eq!(
            gtk4::prelude::GtkWindowExt::focus(&mw.window).as_ref(),
            Some(&prior_focus)
        );
        if style == "classic" {
            // GtkButton's stock keyboard activation signal, not a new shortcut.
            b.emit_activate();
        } else {
            b.emit_clicked();
        }
        assert_eq!(
            editor_state(mw),
            before,
            "{style}: immediately after activation"
        );
        let dialog = current_dialog(mw).await;
        assert_eq!(editor_state(mw), before, "{style}: mapped viewer");
        b.emit_clicked();
        assert_eq!(mw.window.visible_dialog().as_ref(), Some(&dialog));
        verify_own_texture(mw, &dialog, LEFT, RIGHT);
        let dismiss = collect::<gtk4::Button>(&dialog, CLOSE).pop().unwrap();
        label(&dismiss, close);
        assert!(dismiss.is_sensitive() && dismiss.is_focusable());
        match (style, lang) {
            ("desktop", "ru") => {
                let capture = keys(&dialog);
                let close_attempts = Rc::new(Cell::new(0));
                let count = close_attempts.clone();
                dialog.connect_close_attempt(move |_| count.set(count.get() + 1));
                assert!(dismiss.grab_focus());
                assert!(!press(&capture, gdk::Key::Return, 36));
                dismiss.emit_activate();
                wait_for("the stock Close action attempted dismissal", || {
                    close_attempts.get() == 1
                })
                .await;
                assert!(!dialog.can_close());
                assert!(press(&capture, gdk::Key::Return, 36));
                release(&capture, gdk::Key::Return, 37);
                assert_eq!(mw.window.visible_dialog().as_ref(), Some(&dialog));
                assert_eq!(editor_state(mw), before);
                assert!(ui.try_recv().is_err());
                release(&capture, gdk::Key::Return, 36);
            }
            ("classic", "de") => {
                let capture = keys(&dialog);
                assert!(press(&capture, gdk::Key::Escape, 9));
                assert_eq!(mw.window.visible_dialog().as_ref(), Some(&dialog));
                release(&capture, gdk::Key::Escape, 9);
            }
            _ => dismiss.emit_clicked(),
        }
        dismissed(mw, &dialog).await;
        assert!(viewer.active.borrow().is_none());
        assert_eq!(editor_state(mw), before, "{style}: dismissed viewer");
        assert_eq!(
            gtk4::prelude::GtkWindowExt::focus(&mw.window).as_ref(),
            Some(&prior_focus)
        );
        assert!(ui.try_recv().is_err());
    }

    // Reopen normally; a harmless same-chat remount must keep the one viewer.
    let prior = opener(mw);
    prior.emit_clicked();
    let dialog = current_dialog(mw).await;
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(A)
        .unwrap()
        .messages
        .push(ChatMessage::plain(
            "next".into(),
            MessageRole::Assistant,
            "Ordinary append.".into(),
        ));
    mw.refresh_chat();
    assert_eq!(mw.window.visible_dialog().as_ref(), Some(&dialog));
    verify_own_texture(mw, &dialog, LEFT, RIGHT);
    // Even if dismissal must wait for a physical key-up, no paintable
    // from the previous owner can remain visible during that wait.
    let capture = keys(&dialog);
    assert!(!press(&capture, gdk::Key::Return, 36));
    mw.state().borrow_mut().config.hermes.instances[0].profile = "fixture-other".into();
    mw.refresh_chat();
    assert!(viewer.active.borrow().is_none());
    assert_eq!(mw.window.visible_dialog().as_ref(), Some(&dialog));
    assert!(collect::<gtk4::Picture>(&dialog, PICTURE)[0]
        .paintable()
        .is_none());
    release(&capture, gdk::Key::Return, 36);
    dismissed(mw, &dialog).await;
    assert!(viewer.active.borrow().is_none());
    prior.emit_clicked();
    assert!(viewer.active.borrow().is_none());
    mw.state().borrow_mut().config.hermes.instances[0]
        .profile
        .clear();
    mw.refresh_chat();
    assert_eq!(editor_state(mw).0, text);
    assert_eq!(editor_state(mw).3, ["retained-file"]);

    // Replace the attachment object without changing either displayed name or
    // wire IDs, *before* refreshing/discarding the previously mounted widget.
    let stale = opener(mw);
    mw.state()
        .borrow_mut()
        .live_sessions
        .get_mut(A)
        .unwrap()
        .messages[0]
        .attachments[0] = image(RIGHT, LEFT);
    stale.emit_clicked();
    assert!(viewer.active.borrow().is_none());
    mw.refresh_chat();
    let new = opener(mw);
    wait_for("the new same-name thumbnail is mapped", || new.is_mapped()).await;
    assert_ne!(stale, new);
    new.emit_clicked();
    // Retirement is synchronous, even if a decode has already been queued.
    assert!(viewer.decoding.get());
    mw.select_history(B);
    mw.select_history(A);
    assert!(viewer.active.borrow().is_none());
    wait_for("the retired decode finished without presenting", || {
        !viewer.decoding.get()
    })
    .await;
    assert!(mw.window.visible_dialog().is_none());
    new.emit_clicked();
    assert!(viewer.active.borrow().is_none());

    let latest = opener(mw);
    wait_for("the returned current thumbnail is mapped", || {
        latest.is_mapped()
    })
    .await;
    let peer = fixture_modal(mw);
    wait_for("synthetic Main transient shown", || peer.is_mapped()).await;
    latest.emit_clicked();
    assert!(viewer.active.borrow().is_none() && !viewer.decoding.get());
    peer.close();
    wait_for("synthetic Main transient dismissed", || !peer.is_mapped()).await;

    latest.emit_clicked();
    assert!(viewer.decoding.get());
    let peer = fixture_modal(mw);
    assert!(peer.is_mapped());
    wait_for("the preview decode is discarded behind the modal", || {
        !viewer.decoding.get()
    })
    .await;
    assert!(peer.is_mapped() && mw.window.visible_dialog().is_none());
    assert!(viewer.active.borrow().is_none());
    peer.close();
    wait_for("second synthetic Main transient dismissed", || {
        !peer.is_mapped()
    })
    .await;

    latest.emit_clicked();
    let dialog = current_dialog(mw).await;
    verify_own_texture(mw, &dialog, RIGHT, LEFT);
    dialog.close();
    dismissed(mw, &dialog).await;
    assert_eq!(editor_state(mw).0, text);
    assert_eq!(editor_state(mw).3, ["retained-file"]);
    assert!(
        ui.try_recv().is_err(),
        "viewing cached images queues no command"
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh env GTK_A11Y=test"]
fn inline_image_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.inline-image-workflows")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let config = Config {
        onboarding_completed: true,
        language: "ru".into(),
        ..Default::default()
    };
    crate::load_css(&config.appearance);
    let (tx, ui) = async_channel::unbounded();
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(AppState::new(config))), tx);
    mw.present();
    glib::MainContext::default().block_on(async {
        exercise(&mw, &ui).await;
    });
}
