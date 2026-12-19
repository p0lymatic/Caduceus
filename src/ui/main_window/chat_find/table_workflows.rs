use super::*;
use crate::{
    config::Config,
    desktop_api::Rpc,
    state::{ConnectionStatus, SessionState},
    ui::{desktop::Route, spotlight::SpotlightWindow},
};
use serde_json::json;

const CHAT: &str = "markdown-table-test";
const OTHER: &str = "other-markdown-table-test";

fn fixture() -> String {
    format!(
        "Before table.\n\n\
         | Item | Center | Right | Four | Five | Six | Seven | Eight | Omitted column |\n\
         | :--- | :---: | ---: | --- | --- | --- | --- | --- | --- |\n\
         | {} | dupe cells | 42 | [shown link](https://example.invalid/fixture-href) | \
         <!-- hidden comment --> | empty next | dupe cells | Финиш Straße 😺 | hidden column |\n\
         | shorter | two |\n\n\
         After table.\n\n~~~rust\nlet n = 3;\n~~~\n\n\
         | Ordinary | Center | Right |\n| --- | :---: | ---: |\n| sample | second | third |\n",
        "Wrapped word ".repeat(9).trim()
    )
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
    glib::timeout_future(Duration::from_millis(205)).await;
}

fn widget<T: IsA<gtk4::Widget> + Clone + 'static>(
    root: &gtk4::Widget,
    pred: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Some(w) = root.downcast_ref::<T>().filter(|w| pred(w)) {
        return Some(w.clone());
    }
    let mut next = root.first_child();
    while let Some(w) = next {
        if let Some(w) = widget(&w, pred) {
            return Some(w);
        }
        next = w.next_sibling();
    }
    None
}

fn table(root: &impl IsA<gtk4::Widget>) -> (gtk4::Box, gtk4::ScrolledWindow, gtk4::Grid) {
    let block = widget::<gtk4::Box>(root.as_ref(), &|w| w.has_css_class("markdown-table")).unwrap();
    let scroll = widget::<gtk4::ScrolledWindow>(block.upcast_ref(), &|w| {
        w.has_css_class("markdown-table-scroll")
    })
    .unwrap();
    let grid = widget::<gtk4::Grid>(scroll.upcast_ref(), &|w| {
        w.has_css_class("markdown-table-grid")
    })
    .unwrap();
    (block, scroll, grid)
}

fn cell(grid: &gtk4::Grid, x: i32, y: i32) -> gtk4::Label {
    grid.child_at(x, y)
        .unwrap()
        .downcast::<gtk4::Label>()
        .unwrap()
}

fn visible(
    target: &gtk4::Label,
    grid: &gtk4::Grid,
    hscroll: &gtk4::ScrolledWindow,
    mw: &MainWindow,
) -> bool {
    let horizontal = hscroll.hadjustment();
    let vertical = mw.inner.messages_scroll.vadjustment();
    let Some(x) = target.compute_bounds(grid) else {
        return false;
    };
    let Some(y) = target.compute_bounds(&mw.inner.messages_clamp) else {
        return false;
    };
    // A tall neighboring cell can make the whole grid slot hundreds of
    // pixels high. Measure the actual matched glyph lines, not its padding.
    let layout = target.layout();
    let input = layout.text();
    let scale = f64::from(gtk4::pango::SCALE);
    let text_y = f64::from(y.y()) + f64::from(target.layout_offsets().1);
    let painted_match = ["Финиш", "Straße"].into_iter().all(|word| {
        input.find(word).is_some_and(|offset| {
            let rect = layout.index_to_pos(offset as i32);
            let line = text_y + f64::from(rect.y()) / scale;
            let bottom = line + f64::from(rect.height()) / scale;
            line >= vertical.value() - 2. && bottom <= vertical.value() + vertical.page_size() + 2.
        })
    });
    f64::from(x.x()) >= horizontal.value() - 2.
        && f64::from(x.x() + x.width()) <= horizontal.value() + horizontal.page_size() + 2.
        && painted_match
}

fn reply(id: &str, text: String) -> ChatMessage {
    ChatMessage::plain(id.into(), MessageRole::Assistant, text)
}

async fn main_views(mw: &MainWindow, commands: &async_channel::Receiver<UiCommand>) {
    mw.inner.shell.set_show_sidebar(false);
    mw.inner.chat_split.set_show_sidebar(false);
    {
        let mut st = mw.state().borrow_mut();
        let mut messages: Vec<_> = (0..20)
            .map(|n| reply(
                &format!("plain-fixture-{n}"),
                format!("Plain row number {n}. A short note with no table matches.\n\nSecond line.\n\nThird line."),
            ))
            .collect();
        let mut streaming = reply("table-assistant", fixture());
        streaming.is_streaming = true;
        messages.push(streaming);
        let mut current = SessionState {
            live_id: CHAT.into(),
            stored_id: CHAT.into(),
            title: "Markdown table fixture".into(),
            messages,
            ..Default::default()
        };
        current.restore_turn(true);
        st.main_session_id = Some(CHAT.into());
        st.live_sessions.insert(CHAT.into(), current);
        st.live_sessions.insert(
            OTHER.into(),
            SessionState {
                live_id: OTHER.into(),
                stored_id: OTHER.into(),
                messages: vec![reply("other-plain", "Other session, no table.".into())],
                ..Default::default()
            },
        );
    }

    let f = &mw.inner.chat_find;
    let query = |value: &str| {
        f.search.set_text(value);
        f.search.emit_by_name::<()>("search-changed", &[]);
    };
    let marked = || f.marked.borrow().as_ref().and_then(glib::WeakRef::upgrade);
    let editor = &mw.inner.input_view;
    let focus = || gtk4::prelude::GtkWindowExt::focus(&mw.window);
    let editor_focused = || focus().is_some_and(|w| focus_in(&w, editor));
    let draft = editor.buffer();
    let original = "Keep this draft and attachment untouched";
    mw.retranslate();
    draft.set_text(original);
    mw.inner.pending_attachments.replace(vec![Attachment {
        id: "local-fixture-file".into(),
        name: "fixture.txt".into(),
        mime: "text/plain".into(),
        base64_data: String::new(),
        raw_bytes: Vec::new(),
        is_image: false,
    }]);
    mw.refresh_attachments_strip();
    settle().await;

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
        wait_for("the window uses the requested physical width", || {
            (mw.window.width() - width).abs() <= 8
        })
        .await;
        settle().await;
        let (block, scroll, grid) = table(&mw.inner.messages_box);
        let mut names = Vec::new();
        visit_cells(block.upcast_ref(), |w| {
            names.push(w.text().to_string());
            true
        });
        assert_eq!(names.len(), 24);
        assert_eq!(&names[0..3], ["Item", "Center", "Right"]);
        assert_eq!(
            &names[8..11],
            [
                "Wrapped word ".repeat(9).trim().to_owned(),
                "dupe cells".to_owned(),
                "42".to_owned(),
            ]
        );
        assert_eq!(&names[16..19], ["shorter", "two", ""]);
        assert_eq!(
            (
                cell(&grid, 0, 0).xalign(),
                cell(&grid, 1, 0).xalign(),
                cell(&grid, 2, 0).xalign()
            ),
            (0., 0.5, 1.)
        );
        assert!(cell(&grid, 0, 0).has_css_class("markdown-table-header"));
        assert!(!cell(&grid, 0, 1).has_css_class("markdown-table-header"));
        assert!(cell(&grid, 0, 1).layout().line_count() > 1);
        assert!(grid.child_at(8, 0).is_none());
        assert_eq!(
            widget::<gtk4::Label>(block.upcast_ref(), &|w| w
                .has_css_class("markdown-table-limited"))
            .unwrap()
            .text(),
            mw.lang().t(
                "Часть данных таблиц в этом сообщении не показана.",
                "Some table contents in this message are not shown.",
                "Einige Tabelleninhalte dieser Nachricht werden nicht angezeigt."
            )
        );
        let h = scroll.hadjustment();
        if width == 410 {
            assert!(
                h.upper() - h.page_size() > 120.,
                "{style} needs local overflow"
            );
            scroll.emit_scroll_child(gtk4::ScrollType::End, true);
            wait_for(
                "the native table scroller can traverse columns with its horizontal End binding",
                || h.value() > 70.,
            )
            .await;
        } else {
            assert!(
                (h.upper() - h.page_size()).abs() < 2.,
                "the eight-column fixture fits the standard wide chat: {:.0}/{:.0}",
                h.page_size(),
                h.upper()
            );
        }
        // The ordinary three-column table fits both sizes without overflow.
        let small = block
            .next_sibling()
            .and_then(|mut sibling| loop {
                if sibling.has_css_class("markdown-table") {
                    break Some(sibling);
                }
                sibling = sibling.next_sibling()?;
            })
            .unwrap();
        let small_h = widget::<gtk4::ScrolledWindow>(&small, &|_| true)
            .unwrap()
            .hadjustment();
        assert!((small_h.upper() - small_h.page_size()).abs() < 2.);
        eprintln!(
            "{style} {lang}: window {}, table viewport {:.0}/{:.0}, ordinary table {:.0}/{:.0}",
            mw.window.width(),
            h.page_size(),
            h.upper(),
            small_h.page_size(),
            small_h.upper()
        );
        h.set_value(0.);
        let outer = mw.inner.messages_scroll.hadjustment();
        assert!(
            (outer.upper() - outer.page_size()).abs() < 2.,
            "the table never widens the outer conversation"
        );
        let send = mw.inner.send_btn.compute_bounds(&mw.window).unwrap();
        assert!(send.x() >= 0. && send.x() + send.width() <= mw.window.width() as f32);
        assert!(editor.grab_focus());
        assert!(
            editor_focused(),
            "standalone composer focus before Find: {:?}",
            focus()
        );
        draft.select_range(&draft.iter_at_offset(12), &draft.iter_at_offset(3));
        assert!(mw.open_chat_find());
        let target = cell(&grid, 7, 1);
        query("ФИНИШ STRASSE");
        assert_eq!(f.counter.text(), "1/1", "{style} {lang} {width}");
        assert_eq!(marked().as_ref(), Some(&target));
        for _ in 0..40 {
            if visible(&target, &grid, &scroll, mw) {
                break;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        let v = mw.inner.messages_scroll.vadjustment();
        assert!(
            visible(&target, &grid, &scroll, mw),
            "{style} {lang} {width}: target outside visible table/chat bounds: {:?}/{:?}; h={}/{}/{}, v={}/{}/{}",
            target.compute_bounds(&grid),
            target.compute_bounds(&mw.inner.messages_clamp),
            h.value(), h.page_size(), h.upper(),
            v.value(), v.page_size(), v.upper(),
        );
        if width == 410 {
            assert!(h.value() > 120.);
        }
        assert_eq!(outer.value(), 0.);

        query("dupe cells");
        assert_eq!(f.counter.text(), "1/1", "same message still counts once");
        assert_eq!(
            marked(),
            Some(cell(&grid, 1, 1)),
            "first cell in source order"
        );
        for hidden in [
            "fixture-href",
            "hidden comment",
            "hidden column",
            "Omitted column",
        ] {
            query(hidden);
            assert!(
                f.results.borrow().hits.is_empty(),
                "indexed hidden cell metadata: {hidden}"
            );
        }
        let limit = mw.lang().t(
            "Часть данных таблиц в этом сообщении не показана.",
            "Some table contents in this message are not shown.",
            "Einige Tabelleninhalte dieser Nachricht werden nicht angezeigt.",
        );
        query(limit);
        assert!(
            f.results.borrow().hits.is_empty(),
            "a view/cap label is not a message body"
        );
        for shown in ["Before table.", "shown link", "After table.", "let n = 3;"] {
            query(shown);
            assert_eq!(f.counter.text(), "1/1");
        }
        // Close before the last queued jump: the next layout must not inherit it.
        assert!(mw.close_focused_chat_find());
        settle().await;
        assert!(
            editor_focused(),
            "window focus does not return to editor: {:?}",
            focus()
        );
        assert_eq!(draft.cursor_position(), 12);
        assert_eq!(
            draft
                .selection_bounds()
                .map(|(a, b)| (a.offset(), b.offset())),
            Some((3, 12))
        );
    }

    assert!(mw.open_chat_find());
    query("новое");
    assert!(f.results.borrow().hits.is_empty());
    {
        let mut st = mw.state().borrow_mut();
        let current = st.live_sessions.get_mut(CHAT).unwrap();
        current.messages.last_mut().unwrap().text =
            fixture().replace("Финиш Straße 😺", "Новое streamed cell");
    }
    mw.inner.stream_render_at.replace(None);
    mw.update_streaming_delta();
    wait_for(
        "active finder indexes new painted table cells after the stream remount",
        || f.counter.text() == "1/1" && marked().is_some_and(|w| w.text() == "Новое streamed cell"),
    )
    .await;
    query("new missing cell");
    query("новое");
    mw.select_history(OTHER);
    assert!(!f.active());
    mw.select_history(CHAT);
    settle().await;
    assert!(!f.active() && f.results.borrow().hits.is_empty());
    assert_eq!(
        draft.text(&draft.start_iter(), &draft.end_iter(), false),
        original
    );
    assert_eq!(mw.inner.pending_attachments.borrow()[0].name, "fixture.txt");
    assert!(
        commands.try_recv().is_err(),
        "local render and Find do not send commands"
    );
}

async fn shared_renderers(
    app: &libadwaita::Application,
    mw: &MainWindow,
    tx: async_channel::Sender<UiCommand>,
    commands: &async_channel::Receiver<UiCommand>,
) {
    let id = "spotlight-table-fixture";
    let spotlight = SpotlightWindow::new(app, mw.state().clone(), tx);
    let sample = "| Merkmal | Wert |\n| --- | ---: |\n| Vorschau | 123 |\n";
    {
        let mut st = mw.state().borrow_mut();
        st.spotlight_session_id = Some(id.into());
        st.live_sessions.insert(
            id.into(),
            SessionState {
                live_id: id.into(),
                stored_id: id.into(),
                messages: vec![reply("spotlight-table-body", sample.into())],
                ..Default::default()
            },
        );
    }
    spotlight.present();
    settle().await;
    let window = app
        .windows()
        .into_iter()
        .find(|w| w.title().as_deref() == Some("Caduceus Spotlight"))
        .unwrap();
    let (_, _, grid) = table(&window);
    assert!(grid.is_mapped());
    assert_eq!(cell(&grid, 1, 1).text(), "123");
    spotlight.toggle();
    settle().await;
    assert!(commands.try_recv().is_err());

    // Actual import preview, backed by an in-memory RPC pair. Neither the
    // file picker nor the separate Import/Save controls are activated.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (rpc, mut requests) = tokio::sync::mpsc::channel::<Rpc>(8);
    let api = {
        let _entered = rt.enter();
        Api::new(
            "ws://127.0.0.1:32178/api/ws",
            false,
            Some("fixture".into()),
            "default",
            rpc,
        )
        .unwrap()
    };
    {
        let mut st = mw.state().borrow_mut();
        st.desktop_api = Some(api);
        st.connection = ConnectionStatus::Connected;
    }
    let mut next = |method, data| {
        let r = requests.try_recv().unwrap();
        assert_eq!(r.method, method);
        r.reply.send(Ok(data)).unwrap();
    };
    Route::Import.open(mw);
    settle().await;
    next(
        "session.foreign.list",
        json!({
            "host":"fixture", "sessions":[{"id":"fixture-import", "label":"Codex", "title":"Table import"}]
        }),
    );
    settle().await;
    let open = mw.window.visible_dialog().unwrap();
    let preview = mw.lang().t("Предпросмотр", "Preview", "Vorschau");
    widget::<gtk4::Button>(open.upcast_ref(), &|w| {
        w.tooltip_text().as_deref() == Some(preview)
    })
    .unwrap()
    .emit_clicked();
    settle().await;
    next(
        "session.foreign.preview",
        json!({
            "truncated":false, "messages":[{"role":"assistant", "content":sample}]
        }),
    );
    settle().await;
    let preview = mw.window.visible_dialog().unwrap();
    let (_, _, grid) = table(&preview);
    assert_eq!(cell(&grid, 0, 1).text(), "Vorschau");
    assert!(grid.is_mapped());
    preview.close();
    settle().await;
    open.close();
    settle().await;
    assert!(requests.try_recv().is_err() && commands.try_recv().is_err());
}

#[test]
#[ignore = "runs on a private Wayland display using scripts/test-desktop.sh"]
fn markdown_table_workflows() {
    libadwaita::init().unwrap();
    let app = libadwaita::Application::builder()
        .application_id("poly.caduceus.markdown-table-workflows")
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
    let mw = MainWindow::new(&app, Rc::new(RefCell::new(AppState::new(cfg))), tx.clone());
    mw.present();
    glib::MainContext::default().block_on(async {
        settle().await;
        main_views(&mw, &commands).await;
        shared_renderers(&app, &mw, tx, &commands).await;
    });
}
