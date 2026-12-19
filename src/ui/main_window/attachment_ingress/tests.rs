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
        Ok::<_, io::Error>(vec![0, 0x7f, 0xff])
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

#[test]
fn over_count_selection_does_not_inspect_or_read_a_subset() {
    assert!(read_selection(
        CHOOSER_FILES + 1,
        |_| panic!("over-limit selection cannot inspect paths"),
        |_, _| panic!("over-limit selection cannot read files"),
        CHOOSER_BYTES,
    )
    .is_none());

    let max = read_selection(
        CHOOSER_FILES,
        |pos| Some(PathBuf::from(format!("fixture-{pos}.txt"))),
        |_, _| Ok(Vec::new()),
        CHOOSER_BYTES,
    )
    .unwrap();
    assert_eq!(max.files.len(), CHOOSER_FILES as usize);
}

#[test]
fn partial_read_failure_keeps_successes_in_list_order() {
    let names = ["last.txt", "absent.txt", "first.txt"];
    let mut reads = Vec::new();
    let selected = read_selection(
        names.len() as u32,
        |pos| Some(names[pos as usize].into()),
        |path, budget| {
            let name = path.to_str().unwrap();
            reads.push((name.to_owned(), budget));
            if name == "absent.txt" {
                Err(io::Error::from(io::ErrorKind::NotFound))
            } else {
                Ok(vec![0x42])
            }
        },
        5,
    )
    .unwrap();
    assert_eq!(
        reads
            .iter()
            .map(|(name, budget)| (name.as_str(), *budget))
            .collect::<Vec<_>>(),
        [("last.txt", 5), ("absent.txt", 4), ("first.txt", 4),]
    );
    assert_eq!(
        selected
            .files
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        ["last.txt", "first.txt"]
    );
    assert_eq!(selected.skipped, 1);
    assert_eq!(
        selected.message(ResolvedLang::En),
        "Added: 2 · Not attached: 1"
    );
}

#[test]
fn one_extra_byte_rejects_an_oversized_file_without_truncating_the_batch() {
    let names = [
        "large.txt",
        "left.txt",
        "exact.txt",
        "past.txt",
        "empty.txt",
    ];
    let mut budgets = Vec::new();
    let selected = read_selection(
        names.len() as u32,
        |pos| Some(names[pos as usize].into()),
        |path, budget| {
            budgets.push(budget);
            let name = path.to_str().unwrap();
            let input: &[u8] = match name {
                "large.txt" => &[1; 19],
                "left.txt" => b"12",
                "exact.txt" => b"abc",
                "past.txt" => b"a",
                _ => b"",
            };
            let mut reader = io::Cursor::new(input);
            let bytes = bounded_read(&mut reader, budget)?;
            assert_eq!(reader.position() as usize, input.len().min(budget + 1));
            Ok(bytes)
        },
        5,
    )
    .unwrap();
    assert_eq!(budgets, [5, 5, 3, 0, 0]);
    assert_eq!(
        selected
            .files
            .iter()
            .map(|a| a.raw_bytes.as_slice())
            .collect::<Vec<_>>(),
        [b"12".as_slice(), b"abc".as_slice(), b"".as_slice(),]
    );
    assert_eq!(selected.skipped, 2);
    assert!(selected.size_limited && !selected.unreadable);
    assert_eq!(
        selected.message(ResolvedLang::En),
        "Added: 3 · Not attached: 2 (limit: 32 MiB)"
    );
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

fn chooser_model(files: impl IntoIterator<Item = gio::File>) -> gio::ListModel {
    let model = gio::ListStore::new::<glib::Object>();
    for file in files {
        model.append(&file);
    }
    model.upcast()
}

async fn chooser_layout(mw: &MainWindow, style: &str, lang: &str, width: i32) {
    {
        let mut st = mw.state().borrow_mut();
        st.config.appearance.ui_style = style.into();
        st.config.language = lang.into();
    }
    mw.window.set_default_size(width, 640);
    mw.retranslate();
    wait_for(
        "the chooser fixture uses the requested physical window width",
        || {
            (mw.window.width() - width).abs() <= 8
                && mw.inner.shell.is_collapsed() == (width == 410)
        },
    )
    .await;
    settle().await;
}

async fn chooser_completions(
    mw: &MainWindow,
    present: &gio::File,
    second: &gio::File,
    absent: &gio::File,
) {
    {
        let mut st = mw.state().borrow_mut();
        live(&mut st, "fixture-a");
        live(&mut st, "fixture-b");
    }
    mw.select_history("fixture-a");
    let old = mw.attachment_scope().unwrap();
    mw.select_history("fixture-b");
    mw.select_history("fixture-a");
    mw.finish_attachment_choice(old, Ok(chooser_model([present.clone()])));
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
    mw.finish_attachment_choice(
        mw.attachment_scope().unwrap(),
        Ok(chooser_model([absent.clone()])),
    );
    assert!(mw.inner.pending_attachments.borrow().is_empty());
    let toast = mw.inner.attachment_feedback.upgrade().unwrap();
    assert_eq!(
        toast.title().as_deref(),
        Some(Feedback::Unreadable.text(mw.lang()))
    );

    let mut appended = 0;
    for (style, lang, width) in [
        ("desktop", "ru", 410),
        ("classic", "de", 410),
        ("desktop", "en", 1100),
        ("classic", "ru", 1100),
    ] {
        chooser_layout(mw, style, lang, width).await;

        let editor = &mw.inner.input_view;
        assert!(editor.grab_focus());
        let draft = editor.buffer();
        let text = "Keep the current chooser draft";
        draft.set_text(text);
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        settle().await;
        let children = mw.inner.attachments_strip.observe_children();
        let removed = Rc::new(Cell::new(0));
        let added = Rc::new(Cell::new(0));
        let (seen_removed, seen_added) = (removed.clone(), added.clone());
        let signal = children.connect_items_changed(move |_, _, r, a| {
            seen_removed.set(seen_removed.get() + r);
            seen_added.set(seen_added.get() + a);
        });

        mw.finish_attachment_choice(
            mw.attachment_scope().unwrap(),
            Ok(chooser_model([
                second.clone(),
                absent.clone(),
                present.clone(),
            ])),
        );
        children.disconnect(signal);
        assert_eq!(removed.get(), if appended == 0 { 0 } else { 2 });
        assert_eq!(added.get(), 2, "one strip update for the entire group");
        {
            let files = mw.inner.pending_attachments.borrow();
            assert_eq!(files.len(), appended + 2);
            assert_eq!(&files[appended].name, "second-fixture.txt");
            assert_eq!(&files[appended + 1].name, "regular-fixture.txt");
        }
        appended += 2;
        let summary = mw.lang().t(
            "Добавлено: 2 · Не прикреплено: 1",
            "Added: 2 · Not attached: 1",
            "Hinzugefügt: 2 · Nicht angehängt: 1",
        );
        wait_for(
            "the attachment toast aggregates partial results in this locale",
            || {
                child::<gtk4::Label>(mw.inner.notices.upcast_ref(), &|w| {
                    w.is_mapped() && w.text() == summary
                })
                .is_some()
            },
        )
        .await;
        assert_eq!(
            draft.text(&draft.start_iter(), &draft.end_iter(), false),
            text
        );
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
        assert_eq!(
            gtk4::prelude::GtkWindowExt::focus(&mw.window).as_ref(),
            Some(editor.upcast_ref::<gtk4::Widget>())
        );
        let pre_existing = mw.inner.pending_attachments.borrow()[0].id.clone();
        let over_limit = chooser_model((0..CHOOSER_FILES + 1).map(|_| present.clone()));
        mw.finish_attachment_choice(mw.attachment_scope().unwrap(), Ok(over_limit));
        assert_eq!(mw.inner.pending_attachments.borrow().len(), appended);
        assert_eq!(mw.inner.pending_attachments.borrow()[0].id, pre_existing);
        let limit = mw.lang().t(
            "Выберите не больше 8 файлов",
            "Select 8 files or fewer",
            "Wähle höchstens 8 Dateien",
        );
        wait_for(
            "an oversized selection is wholly rejected with a localized hint",
            || {
                child::<gtk4::Label>(mw.inner.notices.upcast_ref(), &|w| {
                    w.is_mapped() && w.text() == limit
                })
                .is_some()
            },
        )
        .await;
        assert_eq!(
            &*mw.inner.pending_attachments.borrow()[0].name,
            "second-fixture.txt"
        );
    }
    assert!(mw.inner.attachment_disclosure.is_visible());
    assert!(mw.inner.attachments_strip.child_at_index(2).is_none());
    mw.inner.attachment_disclosure.emit_clicked();
    assert!(mw.inner.attachments_strip.child_at_index(7).is_some());
    mw.inner.attachment_disclosure.emit_clicked();
}

#[allow(deprecated)] // Inspect the native fallback chooser in private GTK only.
fn chooser() -> Option<gtk4::FileChooserDialog> {
    gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk4::FileChooserDialog>().ok())
        .find(WidgetExt::is_mapped)
}

#[allow(deprecated)] // Test both public GTK list widgets the fallback may use.
fn select_real_files(dialog: &gtk4::FileChooserDialog) -> bool {
    if let Some(model) = child::<gtk4::ColumnView>(dialog.upcast_ref(), &|w| {
        w.is_mapped()
            && w.model()
                .is_some_and(|m| m.is::<gtk4::MultiSelection>() && m.n_items() == 2)
    })
    .and_then(|view| view.model())
    {
        return model.select_all();
    }
    if let Some(model) = child::<gtk4::ListView>(dialog.upcast_ref(), &|w| {
        w.is_mapped()
            && w.model()
                .is_some_and(|m| m.is::<gtk4::MultiSelection>() && m.n_items() == 2)
    })
    .and_then(|view| view.model())
    {
        return model.select_all();
    }
    if let Some(view) = child::<gtk4::TreeView>(dialog.upcast_ref(), &|w| {
        w.is_mapped()
            && w.selection().mode() == gtk4::SelectionMode::Multiple
            && w.model().is_some_and(|m| m.iter_n_children(None) == 2)
    }) {
        view.selection().select_all();
        return true;
    }
    false
}

#[allow(deprecated)] // The fallback chooser is opened by production GtkFileDialog.
async fn native_chooser(mw: &MainWindow, present: &gio::File, second: &gio::File) {
    for (style, lang, width) in [
        ("desktop", "ru", 410),
        ("classic", "de", 410),
        ("desktop", "en", 1100),
        ("classic", "ru", 1100),
    ] {
        chooser_layout(mw, style, lang, width).await;
        native_two_files(mw, present, second).await;
        eprintln!("{style} {lang} {width}: real native chooser returned two files");
    }
}

#[allow(deprecated)] // The fallback chooser is opened by production GtkFileDialog.
async fn native_two_files(mw: &MainWindow, present: &gio::File, second: &gio::File) {
    let n = mw.inner.pending_attachments.borrow().len();
    mw.dismiss_attachment_feedback();
    mw.pick_local_attachment();
    wait_for("the actual native multi-select chooser opens", || {
        chooser().is_some()
    })
    .await;
    let dialog = chooser().unwrap();
    assert!(dialog.selects_multiple(), "not enabled by the test");
    assert_eq!(
        dialog.title().as_deref(),
        Some(tr(mw.lang(), "attach_files"))
    );
    drop(dialog);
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
    let folder = present.parent().unwrap();
    assert!(open.set_current_folder(Some(&folder)).unwrap());
    wait_for(
        "the real chooser has both files selected in its private fixture directory",
        || {
            open.current_folder().is_some_and(|f| f.equal(&folder))
                && select_real_files(&open)
                && open.files().n_items() == 2
        },
    )
    .await;
    let files = open.files();
    let order: Vec<_> = (0..files.n_items())
        .map(|pos| {
            let selected = files.item(pos).and_downcast::<gio::File>().unwrap();
            assert!(selected.equal(present) || selected.equal(second));
            selected.basename().unwrap().to_string_lossy().into_owned()
        })
        .collect();
    open.response(gtk4::ResponseType::Accept);
    wait_for("the actual chooser callback adds both files", || {
        mw.inner.pending_attachments.borrow().len() == n + 2
    })
    .await;
    let pending = mw.inner.pending_attachments.borrow();
    assert_eq!(
        pending[n..]
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        order
    );
    assert_eq!(
        mw.inner
            .attachment_feedback
            .upgrade()
            .unwrap()
            .title()
            .as_deref(),
        Some(mw.lang().t(
            "В черновик добавлено файлов: 2",
            "Files added to draft: 2",
            "Dateien zum Entwurf hinzugefügt: 2",
        ))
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
    let second = root.join("second-fixture.txt");
    std::fs::write(&second, "another synthetic local attachment").unwrap();
    let second = gio::File::for_path(second);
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
        chooser_completions(&mw, &present, &second, &absent).await;
        native_chooser(&mw, &present, &second).await;
        assert!(
            commands.try_recv().is_err(),
            "file selection never sends a gateway command"
        );
    });
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn composer_menu_localization_workflows() {
    assert!(std::env::var("WAYLAND_DISPLAY")
        .unwrap()
        .starts_with("caduceus-qa-"));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.composer-menu-localization")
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
        let draft = mw.inner.input_view.buffer();
        let text = "Keep this local draft while the locale changes";
        draft.set_text(text);
        let plus = &mw.inner.add_menu_btn;
        let open_popover = || child::<gtk4::Popover>(plus.upcast_ref(), &WidgetExt::is_mapped);

        // One already-created GTK window and one connected button, in
        // both shells. Inspect only the two labels, never their actions.
        for (style, width) in [("desktop", 410), ("classic", 1100)] {
            for (locale, tip, screenshot, files) in [
                ("ru", "Добавить", "Скриншот", "Файлы"),
                ("de", "Hinzufügen", "Bildschirmfoto", "Dateien"),
                ("en", "Add", "Screenshot", "Files"),
                ("ru", "Добавить", "Скриншот", "Файлы"),
            ] {
                chooser_layout(&mw, style, locale, width).await;
                assert_eq!(plus.tooltip_text().as_deref(), Some(tip));
                plus.emit_clicked();
                wait_for("the existing plus popover is mapped", || {
                    open_popover().is_some()
                })
                .await;
                let popover = open_popover().unwrap();
                let rows = popover.child().and_downcast::<gtk4::Box>().unwrap();
                let mut labels = Vec::new();
                let mut next = rows.first_child();
                while let Some(row) = next {
                    next = row.next_sibling();
                    let name = child::<gtk4::Label>(&row, &WidgetExt::is_mapped).unwrap();
                    labels.push(name.text().to_string());
                }
                assert_eq!(labels, [screenshot, files], "{style}, locale {locale}");
                assert!(commands.try_recv().is_err(), "opening the menu is passive");
                popover.popdown();
                wait_for("the previous popover is no longer visible", || {
                    open_popover().is_none()
                })
                .await;
            }
        }
        assert_eq!(
            draft.text(&draft.start_iter(), &draft.end_iter(), false),
            text
        );
        assert!(mw.inner.pending_attachments.borrow().is_empty());
        assert!(
            commands.try_recv().is_err(),
            "no screenshot, file picker or RPC was invoked"
        );
    });
}
