use super::*;
use crate::{config::Config, state::SessionState};
use glib::value::BoxedValue;
use std::{cell::Cell, path::PathBuf, time::Duration};

#[test]
fn single_read_keeps_existing_attachment_projection_and_errors() {
    let calls = Cell::new(0);
    let path = Path::new("synthetic-nested/Щ.txt");
    let file = read_attachment(path, |asked| {
        assert_eq!(asked, path);
        calls.set(calls.get() + 1);
        Ok(vec![0, 0x7f, 0xff])
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(
        (file.name.as_str(), file.mime.as_str()),
        ("Щ.txt", "text/plain")
    );
    assert_eq!(file.raw_bytes, [0, 0x7f, 0xff]);
    assert_eq!(file.base64_data, "AH//");
    assert!(!file.is_image);

    let result = read_attachment(path, |asked| {
        assert_eq!(asked, path);
        calls.set(calls.get() + 1);
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    });
    let Err(error) = result else {
        panic!("a failed read is not an attachment")
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(calls.get(), 2);
}

#[test]
fn dismissed_file_dialog_is_not_failure_feedback() {
    for reason in [gtk4::DialogError::Dismissed, gtk4::DialogError::Cancelled] {
        assert!(cancelled(&glib::Error::new(
            reason,
            "synthetic dialog cancellation"
        )));
    }
    assert!(cancelled(&glib::Error::new(
        gio::IOErrorEnum::Cancelled,
        "synthetic I/O cancellation"
    )));
    assert!(!cancelled(&glib::Error::new(
        gtk4::DialogError::Failed,
        "synthetic failure"
    )));
}

fn child<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &gtk4::Widget,
    pred: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Some(w) = root.downcast_ref::<T>().filter(|w| pred(w)) {
        return Some(w.clone());
    }
    let mut next = root.first_child();
    while let Some(w) = next {
        if let Some(w) = child(&w, pred) {
            return Some(w);
        }
        next = w.next_sibling();
    }
    None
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

async fn settle() {
    glib::timeout_future(Duration::from_millis(230)).await;
}

async fn drops(mw: &MainWindow, present: &gio::File, absent: &gio::File) {
    let st = mw.state();
    let t = &mw.inner.input_view;
    let controllers = t.observe_controllers();
    let file_target = (0..controllers.n_items())
        .filter_map(|n| controllers.item(n).and_downcast::<gtk4::DropTarget>())
        .find(|c| c.types().contains(&gio::File::static_type()))
        .unwrap();
    assert_eq!(file_target.actions(), gdk::DragAction::COPY);
    let drop =
        |value| file_target.emit_by_name::<bool>("drop", &[&BoxedValue(value), &20f64, &10f64]);
    let attachment_count = || mw.inner.pending_attachments.borrow().len();
    let draft = t.buffer();
    let original = "Keep my composer text and selection.";
    draft.set_text(original);
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);

    for (style, lang, width) in [
        ("desktop", "ru", 410),
        ("classic", "de", 410),
        ("desktop", "en", 1100),
        ("classic", "ru", 1100),
    ] {
        {
            let mut s = st.borrow_mut();
            s.config.appearance.ui_style = style.into();
            s.config.language = lang.into();
        }
        mw.window.set_default_size(width, 640);
        mw.retranslate();
        wait_for(
            "the real window and both split views reach their intended size",
            || {
                (mw.window.width() - width).abs() <= 8
                    && mw.inner.shell.is_collapsed() == (width == 410)
                    && mw.inner.chat_split.is_collapsed() == (width == 410)
            },
        )
        .await;
        // Test a drop into a settled composer, not simultaneous GTK
        // breakpoint layout and a synthetic file signal in the same frame.
        settle().await;
        assert!(t.grab_focus());
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        let focused = || gtk4::prelude::GtkWindowExt::focus(&mw.window).unwrap();
        let check_focus = |when| {
            let focus = focused();
            assert_eq!(
                &focus,
                t.upcast_ref::<gtk4::Widget>(),
                "focus at {when}: {:?} / {:?}",
                focus.css_classes(),
                focus.tooltip_text()
            );
        };
        check_focus("before drop");
        settle().await;
        check_focus("after the no-drop editor baseline");
        assert_eq!(attachment_count(), 0);

        assert!(drop(present.to_value()));
        check_focus("after the successful drop callback");
        assert_eq!(attachment_count(), 1);
        let toast = mw.inner.attachment_feedback.upgrade().unwrap();
        let notice = |text| {
            child::<gtk4::Label>(mw.inner.notices.upcast_ref(), &|w| {
                w.is_mapped() && w.text() == text
            })
        };
        let success = mw.lang().t(
            "Файл добавлен в черновик",
            "File added to draft",
            "Datei zum Entwurf hinzugefügt",
        );
        wait_for("successful drop has a visible localized status", || {
            notice(success).is_some()
        })
        .await;
        let strip = &mw.inner.attachments_strip;
        assert!(strip.child_at_index(0).is_some() && strip.child_at_index(1).is_none());
        let chip =
            child::<gtk4::Label>(strip.upcast_ref(), &|w| w.has_css_class("attachment-name"))
                .unwrap();
        assert_eq!(chip.text(), "regular-fixture.txt");

        // The known local drop is consumed even when reading fails.
        check_focus("after the success becomes visible");
        assert!(drop(absent.to_value()));
        check_focus("after the rejected drop callback");
        assert_eq!(attachment_count(), 1);
        assert!(strip.child_at_index(1).is_none());
        assert_eq!(mw.inner.attachment_feedback.upgrade(), Some(toast.clone()));
        let rejection = mw.lang().t(
            "Файл не прикреплён: не удалось прочитать",
            "File not attached: couldn't read it",
            "Datei nicht angehängt: nicht lesbar",
        );
        wait_for(
            "the newer failure immediately replaces the old success",
            || notice(rejection).is_some(),
        )
        .await;
        let bounds = notice(rejection)
            .unwrap()
            .compute_bounds(&mw.window)
            .unwrap();
        assert!(bounds.x() >= 0. && bounds.x() + bounds.width() <= mw.window.width() as f32 + 1.);
        assert!(!toast.title().unwrap().contains("missing-private-fixture"));
        assert!(!drop("ordinary drag text".to_value()));
        assert_eq!(toast.title().as_deref(), Some(rejection));
        assert_eq!(
            draft.text(&draft.start_iter(), &draft.end_iter(), false),
            original
        );
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        check_focus("after both feedback states and ordinary text delegation");
        child::<gtk4::Button>(strip.upcast_ref(), &|w| {
            w.has_css_class("attachment-remove")
        })
        .unwrap()
        .emit_clicked();
        mw.dismiss_attachment_feedback();
        settle().await;
    }
}

fn live(st: &mut AppState, id: &str) {
    st.live_sessions.insert(
        id.into(),
        SessionState {
            live_id: id.into(),
            stored_id: id.into(),
            title: id.into(),
            ..Default::default()
        },
    );
}

fn chooser_completions(mw: &MainWindow, present: &gio::File, absent: &gio::File) {
    {
        let mut st = mw.state().borrow_mut();
        live(&mut st, "fixture-a");
        live(&mut st, "fixture-b");
    }
    mw.select_history("fixture-a");
    let old = mw.attachment_scope().unwrap();
    mw.select_history("fixture-b");
    mw.select_history("fixture-a");
    mw.finish_attachment_choice(old, Ok(present.clone()));
    assert!(mw.inner.pending_attachments.borrow().is_empty());
    assert!(mw.inner.attachment_feedback.upgrade().is_none());

    mw.finish_attachment_choice(
        mw.attachment_scope().unwrap(),
        Err(glib::Error::new(
            gtk4::DialogError::Dismissed,
            "fixture cancelled",
        )),
    );
    assert!(mw.inner.attachment_feedback.upgrade().is_none());
    mw.finish_attachment_choice(mw.attachment_scope().unwrap(), Ok(absent.clone()));
    assert!(mw.inner.pending_attachments.borrow().is_empty());
    let toast = mw.inner.attachment_feedback.upgrade().unwrap();
    assert_eq!(
        toast.title().as_deref(),
        Some(Feedback::Unreadable.text(mw.lang()))
    );
    mw.finish_attachment_choice(mw.attachment_scope().unwrap(), Ok(present.clone()));
    mw.finish_attachment_choice(mw.attachment_scope().unwrap(), Ok(present.clone()));
    let files = mw.inner.pending_attachments.borrow();
    assert_eq!(
        files.len(),
        2,
        "same-file additions keep their existing behavior"
    );
    assert_eq!(files[0].name, files[1].name);
    assert_ne!(files[0].id, files[1].id);
    assert_eq!(
        toast.title().as_deref(),
        Some(Feedback::Attached.text(mw.lang()))
    );
}

#[allow(deprecated)] // Inspect the native fallback chooser in private GTK only.
fn chooser() -> Option<gtk4::FileChooserDialog> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::FileChooserDialog>().ok())
        .find(WidgetExt::is_mapped)
}

#[allow(deprecated)] // The fallback chooser is opened by production GtkFileDialog.
async fn native_chooser(mw: &MainWindow, present: &gio::File) {
    let n = mw.inner.pending_attachments.borrow().len();
    mw.dismiss_attachment_feedback();
    mw.pick_local_attachment();
    wait_for("the actual native file chooser opens", || {
        chooser().is_some()
    })
    .await;
    chooser().unwrap().response(gtk4::ResponseType::Cancel);
    wait_for("the cancelled native chooser closes", || {
        chooser().is_none()
    })
    .await;
    assert!(mw.inner.attachment_feedback.upgrade().is_none());
    assert_eq!(mw.inner.pending_attachments.borrow().len(), n);

    mw.pick_local_attachment();
    wait_for("the real chooser reopens", || chooser().is_some()).await;
    let open = chooser().unwrap();
    open.set_file(present).unwrap();
    settle().await;
    open.response(gtk4::ResponseType::Accept);
    wait_for(
        "the actual chooser callback adds only the selected attachment",
        || mw.inner.pending_attachments.borrow().len() == n + 1,
    )
    .await;
    assert_eq!(
        mw.inner
            .attachment_feedback
            .upgrade()
            .unwrap()
            .title()
            .as_deref(),
        Some(Feedback::Attached.text(mw.lang()))
    );
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn attachment_feedback_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
        .join(format!("attachment-feedback-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let file = root.join("regular-fixture.txt");
    std::fs::write(&file, "synthetic local attachment").unwrap();
    let present = gio::File::for_path(file);
    let absent = gio::File::for_path(root.join("missing-private-fixture.txt"));

    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.attachment-feedback-workflows")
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
        drops(&mw, &present, &absent).await;
        chooser_completions(&mw, &present, &absent);
        native_chooser(&mw, &present).await;
        assert!(
            commands.try_recv().is_err(),
            "file selection never sends a gateway command"
        );
    });
}
