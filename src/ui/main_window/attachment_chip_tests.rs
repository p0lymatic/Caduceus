use super::*;
use crate::{config::Config, i18n::ResolvedLang as Lang};
use glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
use std::{ffi::CString, time::Duration};

#[test]
fn chip_name_is_plain_basename_with_a_localized_remove_action() {
    let path = "/synthetic-child/not-shown/Короткий-<&-雪.txt";
    let name = "Короткий-<&-雪.txt";
    for (lang, expected) in [
        (Lang::Ru, "Убрать вложение"),
        (Lang::En, "Remove attachment"),
        (Lang::De, "Anhang entfernen"),
    ] {
        assert_eq!(
            attachment_chip_labels(path, lang),
            (name, format!("{expected}: {name}"))
        );
    }
    assert_eq!(
        attachment_chip_labels("", Lang::En),
        ("File", "Remove attachment: File".into())
    );
}

fn check_label(button: &gtk4::Button, title: &str) {
    let expected = CString::new(title).unwrap();
    // GTK's test API compares what the accessibility context stores,
    // independently of the tooltip. Label takes a NUL-terminated string.
    let mismatch = unsafe {
        gtk4::ffi::gtk_test_accessible_check_property(
            button.upcast_ref::<gtk4::Accessible>().to_glib_none().0,
            gtk4::AccessibleProperty::Label.into_glib(),
            expected.as_ptr(),
        )
    };
    if !mismatch.is_null() {
        let value: glib::GString = unsafe { from_glib_full(mismatch) };
        panic!("accessible name mismatch: {value}");
    }
    assert_eq!(button.accessible_role(), gtk4::AccessibleRole::Button);
}

fn chip_at(mw: &MainWindow, index: i32) -> (gtk4::Box, gtk4::Label, gtk4::Button) {
    let chip = mw
        .inner
        .attachments_strip
        .child_at_index(index)
        .unwrap()
        .child()
        .and_downcast::<gtk4::Box>()
        .unwrap();
    let button = chip.last_child().and_downcast::<gtk4::Button>().unwrap();
    let name = button.prev_sibling().and_downcast::<gtk4::Label>().unwrap();
    (chip, name, button)
}

fn fixture(id: &str, name: String) -> Attachment {
    Attachment {
        id: id.into(),
        name,
        mime: "text/plain".into(),
        is_image: false,
        base64_data: String::new(),
        raw_bytes: Vec::new(),
    }
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(230)).await;
}

async fn exercise(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    let common = "Резюме-Ä-雪-".repeat(5);
    let a = format!("{common}<&первая-🦊-редакция.txt");
    let b = format!("{common}<&вторая-🦊-редакция.txt");
    let path_a = format!("/synthetic-should-not-be-shown/{a}");
    let draft = mw.inner.input_view.buffer();
    let strip = &mw.inner.attachments_strip;
    let more = &mw.inner.attachment_disclosure;
    for (style, lang, action, count) in [
        ("desktop", "ru", "Убрать вложение", "Ещё вложения: 2"),
        ("classic", "de", "Anhang entfernen", "Weitere Anhänge: 2"),
        ("desktop", "en", "Remove attachment", "More attachments: 2"),
    ] {
        {
            let mut st = mw.state().borrow_mut();
            st.config.appearance.ui_style = style.into();
            st.config.language = lang.into();
        }
        mw.inner.pending_attachments.replace(vec![
            fixture("short-a", "one.txt".into()),
            fixture("short-b", "two.txt".into()),
            fixture("only-a", path_a.clone()),
            fixture("only-b", b.clone()),
        ]);
        mw.inner.attachments_expanded.set(false);
        mw.retranslate();
        settle().await;
        assert!((mw.window.width() - 410).abs() <= 8 && mw.inner.shell.is_collapsed());
        draft.set_text("Do not change this draft");
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        assert_eq!(more.label().as_deref(), Some(count));
        assert!(strip.child_at_index(2).is_none());
        more.emit_clicked();
        settle().await;
        assert_eq!(mw.inner.pending_attachments.borrow().len(), 4);

        for (index, basename) in [(2, &a), (3, &b)] {
            let (chip, name, button) = chip_at(mw, index);
            let label = format!("{action}: {basename}");
            assert!(chip.is_mapped() && button.is_mapped());
            assert!(!chip.is_focusable() && !name.is_focusable());
            assert!(!name.uses_markup() && name.layout().is_ellipsized());
            assert_eq!(name.text().as_str(), basename);
            assert!(chip.has_tooltip() && button.has_tooltip());
            assert_eq!(chip.tooltip_text().as_deref(), Some(basename.as_str()));
            assert!(chip.tooltip_markup().unwrap().contains("&lt;&amp;"));
            assert_eq!(button.tooltip_text().as_deref(), Some(label.as_str()));
            assert!(button.grab_focus());
            assert_eq!(
                gtk4::prelude::GtkWindowExt::focus(&mw.window).as_ref(),
                Some(button.upcast_ref::<gtk4::Widget>())
            );
            check_label(&button, &label);
        }
        // Activate the existing focused Remove control. The similarly named
        // neighbor keeps its original ID, full metadata, and draft contents.
        let (_, _, button) = chip_at(mw, 3);
        button.emit_clicked();
        settle().await;
        {
            let files = mw.inner.pending_attachments.borrow();
            assert!(files
                .iter()
                .map(|f| f.id.as_str())
                .eq(["short-a", "short-b", "only-a"]));
            assert_eq!(files[2].name, path_a);
        }
        let (_, name, button) = chip_at(mw, 2);
        assert_eq!(name.text().as_str(), a);
        check_label(&button, &format!("{action}: {a}"));
        assert_eq!(
            draft.text(&draft.start_iter(), &draft.end_iter(), false),
            "Do not change this draft"
        );
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(x, y)| (x.offset(), y.offset())),
            Some((3, 12))
        );
        assert!(
            commands.try_recv().is_err(),
            "presentation and removal never send a prompt"
        );
    }
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh env GTK_A11Y=test"]
fn attachment_chip_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    assert_eq!(std::env::var("GTK_A11Y").as_deref(), Ok("test"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.attachment-chip-workflows")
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
    mw.window.set_default_size(410, 640);
    mw.present();
    glib::MainContext::default().block_on(async {
        settle().await;
        exercise(&mw, &commands).await;
    });
}
