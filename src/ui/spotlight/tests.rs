use super::*;
use crate::{config::Config, state::SessionState};
use std::time::Duration;

fn widgets<T: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
) -> Vec<T> {
    let mut list = Vec::new();
    let mut child = root.first_child();
    while let Some(w) = child {
        if let Ok(found) = w.clone().downcast::<T>() {
            list.push(found);
        }
        list.extend(widgets(&w));
        child = w.next_sibling();
    }
    list
}

fn button(root: &impl IsA<gtk4::Widget>, title: &str) -> gtk4::Button {
    let buttons = widgets::<gtk4::Button>(root);
    buttons
        .iter()
        .find(|b| b.is_visible() && b.label().as_deref() == Some(title))
        .or_else(|| {
            buttons
                .iter()
                .find(|b| b.is_mapped() && b.tooltip_text().as_deref() == Some(title))
        })
        .or_else(|| {
            buttons
                .iter()
                .find(|b| b.is_visible() && b.tooltip_text().as_deref() == Some(title))
        })
        .cloned()
        .unwrap_or_else(|| panic!("Missing editor action: {title}"))
}

async fn open_editor(sp: &SpotlightWindow) -> adw::Window {
    sp.inner.status_dot.emit_clicked();
    let menu = sp.inner.chooser.upgrade().expect("design menu");
    button(&menu, "Редактор дизайна…").emit_clicked();
    settle().await;
    assert!(sp.inner.editing.get() && sp.window.is_mapped());
    let editor = sp.inner.editor.upgrade().expect("Spotlight design editor");
    assert!(editor.is_mapped());
    editor
}

async fn name_preset(window: &adw::Window, name: &str) {
    use adw::prelude::*;
    settle().await;
    let dialog = window
        .visible_dialog()
        .expect("name dialog")
        .downcast::<adw::AlertDialog>()
        .unwrap();
    let input = dialog
        .extra_child()
        .unwrap()
        .downcast::<gtk4::Entry>()
        .unwrap();
    input.set_text(name);
    button(&dialog, "Сохранить").emit_clicked();
    settle().await;
}

async fn exercise_editor(sp: &SpotlightWindow, shot: &impl Fn(&gtk4::Window, &str)) {
    use adw::prelude::*;
    let editor = open_editor(sp).await;
    let preview = widgets::<gtk4::Box>(&editor)
        .into_iter()
        .find(|box_| box_.widget_name() == "spotlight-editor-preview")
        .unwrap();
    let answer = widgets::<gtk4::Label>(&preview)
        .into_iter()
        .find(|lab| lab.label() == "В папке проекта рядом с README.")
        .unwrap();
    let spinner = widgets::<gtk4::Spinner>(&preview)
        .into_iter()
        .next()
        .unwrap();
    assert!(!answer.is_visible() && !spinner.is_visible());
    shot(editor.upcast_ref(), "spotlight-editor-input");
    button(&editor, "Ожидание")
        .downcast::<gtk4::ToggleButton>()
        .unwrap()
        .set_active(true);
    settle().await;
    assert!(!answer.is_visible() && spinner.is_visible());
    shot(editor.upcast_ref(), "spotlight-editor-thinking");
    button(&editor, "Ответ")
        .downcast::<gtk4::ToggleButton>()
        .unwrap()
        .set_active(true);
    settle().await;
    assert!(answer.is_visible() && !spinner.is_visible());
    shot(editor.upcast_ref(), "spotlight-editor-reply");

    let edit_placeholder = widgets::<adw::EntryRow>(&editor)
        .into_iter()
        .find(|r| r.title() == "Подсказка в пустом поле")
        .unwrap();
    let rise_row = |w: &adw::Window| {
        widgets::<adw::SpinRow>(w)
            .into_iter()
            .find(|r| r.title() == "Поднять окно при открытии, px")
            .unwrap()
    };
    rise_row(&editor).set_value(180.);
    edit_placeholder.set_text("Только предпросмотр");
    assert_ne!(
        sp.inner.entry.placeholder_text().as_deref(),
        Some("Только предпросмотр")
    );
    button(&editor, "Отмена").emit_clicked();
    settle().await;
    assert!(sp.window.is_mapped() && !sp.inner.editing.get());
    assert_eq!(sp.inner.entry.text(), "Черновик");
    assert!(Config::load_or_create()
        .spotlight
        .look()
        .placeholder
        .is_empty());

    assert_eq!(sp.inner.state.borrow().config.spotlight.launch_rise, 0);
    let editor = open_editor(sp).await;
    button(&editor, "Сохранить копию").emit_clicked();
    name_preset(&editor, "Копия").await;
    let more = widgets::<gtk4::MenuButton>(&editor)
        .into_iter()
        .find(|b| b.tooltip_text().as_deref() == Some("Управление пресетами"))
        .unwrap();
    let pop = more.popover().unwrap();
    more.popup();
    button(&pop, "Переименовать").emit_clicked();
    name_preset(&editor, "Переименованная копия").await;
    let export = Config::config_path().with_file_name("qa-spotlight.toml");
    super::editor::library::choose_fixture(&export);
    more.popup();
    button(&pop, "Экспорт пресета…").emit_clicked();
    settle().await;
    let look: Look = toml::from_str(&std::fs::read_to_string(&export).unwrap()).unwrap();
    assert_eq!(look.name, "Переименованная копия");

    super::editor::library::choose_fixture(&export);
    more.popup();
    button(&pop, "Импорт пресета…").emit_clicked();
    name_preset(&editor, "Импортированная копия").await;
    button(&editor, "Удалить пресет").emit_clicked();
    settle().await;
    let confirm = editor.visible_dialog().expect("delete confirmation");
    button(&confirm, "Удалить").emit_clicked();
    settle().await;
    let selector = widgets::<gtk4::DropDown>(&editor)
        .into_iter()
        .find(|p| p.tooltip_text().as_deref() == Some("Пресет"))
        .unwrap();
    selector.set_selected(BUILTINS.len() as u32);
    let placeholder = widgets::<adw::EntryRow>(&editor)
        .into_iter()
        .find(|r| r.title() == "Подсказка в пустом поле")
        .unwrap();
    placeholder.set_text("Применённый дизайн");
    rise_row(&editor).set_value(110.);
    button(&editor, "Применить").emit_clicked();
    settle().await;
    assert!(sp.window.is_mapped() && !sp.inner.editing.get());
    assert_eq!(sp.inner.entry.text(), "Черновик");
    assert_eq!(
        sp.inner.entry.placeholder_text().as_deref(),
        Some("Применённый дизайн")
    );
    let cfg = Config::load_or_create().spotlight;
    assert_eq!(cfg.launch_rise, 110);
    assert_eq!(cfg.variants.len(), 1);
    assert_eq!(cfg.look().name, "Переименованная копия");
    sp.select_design("minimal");
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(365)).await;
}

impl SpotlightWindow {
    /// Runs on the GTK workflow's private display. The channel emulates the
    /// screenshot portal, so no host screen or agent account is accessed.
    pub(crate) async fn exercise(app: &adw::Application, shot: impl Fn(&gtk4::Window, &str)) {
        let config = Config {
            language: "ru".into(),
            ..Default::default()
        };
        let mut state = AppState::new(config);
        state.connection = ConnectionStatus::Connected;
        let st = Rc::new(RefCell::new(state));
        let (tx, rx) = async_channel::unbounded();
        let sp = Self::new(app, st.clone(), tx);
        sp.toggle();
        settle().await;
        shot(&sp.window, "spotlight");
        assert!(Config::config_path().starts_with(std::env::temp_dir()));
        sp.inner.status_dot.emit_clicked();
        settle().await;
        let menu = sp.inner.chooser.upgrade().expect("preset menu");
        assert!(menu.is_mapped());
        menu.popdown();
        settle().await;
        let draft = "Черновик";
        sp.inner.entry.set_text(draft);
        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert_eq!(sp.inner.look.borrow().base, *id);
            assert_eq!(sp.inner.entry.text(), draft);
            assert!(sp.window.is_mapped());
            assert!(
                sp.inner.card.height() < 85,
                "idle {id} reserved {}px",
                sp.inner.card.height()
            );
            shot(&sp.window, &format!("spotlight-{id}-input"));
        }
        sp.select_design("minimal");
        assert_eq!(Config::load_or_create().spotlight.preset, "minimal");
        exercise_editor(&sp, &shot).await;
        assert!(rx.try_recv().is_err(), "preview must never submit a prompt");
        let style = adw::StyleManager::default();
        style.set_color_scheme(adw::ColorScheme::ForceDark);
        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert!(
                sp.inner.card.height() < 85,
                "dark idle {id} reserves extra space"
            );
            assert_eq!(sp.inner.entry.text(), draft);
            shot(&sp.window, &format!("spotlight-{id}-input-dark"));
        }
        style.set_color_scheme(adw::ColorScheme::ForceLight);
        sp.select_design("minimal");
        let entry = &sp.inner.entry;
        let send = &sp.inner.send_btn;
        let prompt = "Объясни, что изменилось на экране";
        entry.set_text(prompt);
        sp.inner.screenshot_toggle.set_active(true);
        settle().await;
        shot(&sp.window, "spotlight-screen");
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(first),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("capture expected")
        };
        assert!(sp.window.is_mapped());
        sp.complete_captured_prompt(first, None);
        settle().await;
        assert!(sp.window.is_mapped() && entry.is_editable() && send.is_sensitive());
        assert_eq!(entry.text(), prompt);
        assert!(rx.try_recv().is_err());
        shot(&sp.window, "spotlight-failed");
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(second),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        sp.interrupt();
        send.emit_clicked();
        settle().await;
        let UiCommand::CaptureScreenshot {
            target: CaptureTarget::Spotlight(third),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        sp.complete_captured_prompt(second, None);
        assert!(sp.capturing() && rx.try_recv().is_err());
        let img = image::RgbImage::from_pixel(100, 50, image::Rgb([120, 130, 220]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let att = Attachment {
            id: "fixture".into(),
            name: "screen.png".into(),
            mime: "image/png".into(),
            is_image: true,
            base64_data: String::new(),
            raw_bytes: bytes.into_inner(),
        };
        sp.complete_captured_prompt(third, Some(att));
        settle().await;
        assert!(sp.window.is_mapped() && sp.inner.status_revealer.reveals_child());
        assert!(!sp.inner.card.has_css_class("capturing"));
        assert!(
            matches!(rx.try_recv(),Ok(UiCommand::SubmitPrompt{for_spotlight:true, text,attachments,..}) if text==prompt && attachments.len()==1)
        );
        shot(&sp.window, "spotlight-thinking");
        let user = st.borrow_mut().pending_spotlight_user_msg.take().unwrap();
        let mut answer = user.clone();
        answer.id = "test".into();
        answer.role = MessageRole::Assistant;
        answer.attachments.clear();
        answer.text="**Появилось новое меню проекта.**\n\nТеперь можно открыть чат в новом окне или создать ветку, сохранив исходную переписку.".to_string();
        st.borrow_mut().live_sessions.insert(
            "sample".into(),
            SessionState {
                live_id: "sample".into(),
                stored_id: "sample".into(),
                messages: vec![user, answer],
                ..Default::default()
            },
        );
        st.borrow_mut().spotlight_session_id = Some("sample".into());
        sp.refresh_response();
        settle().await;
        assert!(sp.inner.copy_btn.is_visible() && sp.inner.open_main_btn.is_visible());
        shot(&sp.window, "spotlight-answer");
        {
            // Spotlight uses the same received tool text but a shorter
            // scroll budget so the floating composer stays accessible.
            let mut state = st.borrow_mut();
            let msg = state
                .live_sessions
                .get_mut("sample")
                .unwrap()
                .messages
                .last_mut()
                .unwrap();
            msg.tools.push(crate::state::ToolCallItem {
                tool_id: "spot-tool".into(),
                run_scope: crate::state::ToolRunScope::Live,
                name: "fixture spotlight tool".into(),
                args_text: "literal input".into(),
                result_text: Some("reply\\n".repeat(2000)),
                status: crate::state::ToolStatus::Done,
                duration_s: None,
            });
        }
        let was_shown = sp.inner.look.borrow().show_tools;
        sp.inner.look.borrow_mut().show_tools = true;
        sp.refresh_response();
        settle().await;
        let disclosure = button(&sp.window, "fixture spotlight tool · Успешно");
        disclosure.emit_clicked();
        settle().await;
        let views = widgets::<gtk4::ScrolledWindow>(&sp.inner.response_box);
        let output = views
            .iter()
            .find(|v| v.has_css_class("tool-preview") && v.max_content_height() == 82)
            .unwrap();
        assert!(output.is_mapped() && output.height() <= 84);
        assert!(button(&sp.window, "Копировать весь полученный вывод").is_mapped());
        shot(&sp.window, "spotlight-tool-preview");
        let copy_out = button(&sp.window, "Копировать весь полученный вывод");
        assert!(copy_out.grab_focus());
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .is_generating = true;
        let keys = sp.window.observe_controllers();
        let key = (0..keys.n_items())
            .find_map(|i| keys.item(i).and_downcast::<gtk4::EventControllerKey>())
            .unwrap();
        use glib::translate::IntoGlib;
        let escape = gdk::Key::Escape.into_glib();
        assert!(key.emit_by_name::<bool>(
            "key-pressed",
            &[&escape, &0u32, &gdk::ModifierType::empty()]
        ));
        settle().await;
        assert!(sp.window.is_mapped() && !copy_out.is_mapped() && rx.try_recv().is_err());
        {
            // The compact floating shell keeps ordinary tool cards rather
            // than adding another level of keyboard disclosure.
            let mut s = st.borrow_mut();
            let tools = &mut s
                .live_sessions
                .get_mut("sample")
                .unwrap()
                .messages
                .last_mut()
                .unwrap()
                .tools;
            for name in ["read_file", "search_files"] {
                tools.push(crate::state::ToolCallItem {
                    tool_id: name.into(),
                    run_scope: crate::state::ToolRunScope::Live,
                    name: name.into(),
                    args_text: String::new(),
                    result_text: Some("received".into()),
                    status: crate::state::ToolStatus::Done,
                    duration_s: None,
                });
            }
        }
        sp.refresh_response();
        settle().await;
        assert!(widgets::<gtk4::Box>(&sp.inner.response_box)
            .iter()
            .all(|w| !w.has_css_class("tool-steps")));
        assert!(button(&sp.window, "Чтение файла (read_file) · Успешно").is_mapped());
        assert!(button(&sp.window, "Поиск файлов (search_files) · Успешно").is_mapped());
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .tools
            .truncate(1);
        sp.refresh_response();
        assert!(gtk4::prelude::GtkWindowExt::focus(&sp.window)
            .is_some_and(|w| w.has_css_class("tool-disclosure")));
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .is_generating = false;
        sp.inner.look.borrow_mut().show_tools = was_shown;
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .messages
            .last_mut()
            .unwrap()
            .tools
            .clear();
        sp.refresh_response();

        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert_eq!(sp.inner.look.borrow().base, *id);
            assert!(
                sp.inner.screenshot_toggle.is_active() && sp.inner.screenshot_toggle.is_visible()
            );
            assert!(sp.inner.last_answer.borrow().is_some());
            shot(&sp.window, &format!("spotlight-{id}-answer"));
        }
        sp.select_design("minimal");
        let style = adw::StyleManager::default();
        style.set_color_scheme(adw::ColorScheme::ForceDark);
        settle().await;
        shot(&sp.window, "spotlight-dark");
        for id in BUILTINS {
            sp.select_design(id);
            settle().await;
            assert!(sp.inner.response_revealer.reveals_child());
            shot(&sp.window, &format!("spotlight-{id}-answer-dark"));
        }
        sp.select_design("minimal");
        {
            let mut state = st.borrow_mut();
            let s = state.live_sessions.get_mut("sample").unwrap();
            s.is_generating = true;
            s.agent_status = AgentStatus::Thinking;
            s.messages[1].thinking = "Проверяю…".into();
        }
        sp.refresh_response();
        let question = sp.inner.response_box.first_child().unwrap();
        for _ in 0..60 {
            st.borrow_mut()
                .live_sessions
                .get_mut("sample")
                .unwrap()
                .messages[1]
                .text
                .push_str("\n\nПроверка прокрутки");
            sp.queue_stream_update();
        }
        settle().await;
        assert_eq!(sp.inner.response_box.first_child().unwrap(), question);
        let adjustment = sp.inner.response_scroll.vadjustment();
        assert!(adjustment.upper() > adjustment.page_size());
        adjustment.set_value(0.);
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .messages[1]
            .text
            .push('…');
        sp.queue_stream_update();
        settle().await;
        assert!(adjustment.value() < 2.);
        assert!(sp.window.height() <= st.borrow().config.spotlight.max_height);
        shot(&sp.window, "spotlight-long");
        st.borrow_mut()
            .live_sessions
            .get_mut("sample")
            .unwrap()
            .is_generating = false;
        sp.dismiss();
        sp.present();
        settle().await;
        assert!(sp.window.is_visible() && !sp.inner.closing.get());
        st.borrow_mut().config.appearance.animations_enabled = false;
        sp.sync_preferences();
        sp.reset_session();
        st.borrow_mut().connection = ConnectionStatus::Disconnected;
        sp.refresh_connection();
        entry.set_text("unsent");
        send.emit_clicked();
        assert_eq!(entry.text(), "unsent");
        assert!(rx.try_recv().is_err() && !send.is_sensitive());
        settle().await;
        shot(&sp.window, "spotlight-offline");
        sp.window.set_visible(false);
        style.set_color_scheme(adw::ColorScheme::ForceLight);
    }
}

// A static widget snapshot always includes every glyph. Check that edits
// also invalidate the backing strip when there are no animation ticks.
async fn check_input_redraw(sp: &SpotlightWindow) {
    let canvas = sp.inner.motion.root.child().unwrap();
    let backing = gtk4::WidgetPaintable::new(Some(&canvas));
    let redrawn = Rc::new(Cell::new(false));
    let flag = redrawn.clone();
    backing.connect_invalidate_contents(move |_| flag.set(true));
    let entry = &sp.inner.entry;
    let text = entry.delegate().and_downcast::<gtk4::Text>().unwrap();
    for edit in ["г", "р", "р", "delete", "compose", "clear"] {
        redrawn.set(false);
        match edit {
            "delete" => entry.delete_text(2, 3),
            "compose" => text.emit_preedit_changed("é"),
            "clear" => entry.set_text(""),
            c => text.emit_insert_at_cursor(c),
        }
        settle().await;
        assert!(redrawn.get(), "input strip did not redraw after {edit}");
    }
}

#[test]
#[ignore = "requires a private GTK display"]
fn spotlight_launch_placement_workflow() {
    use adw::prelude::*;
    assert!(Config::config_path().starts_with(std::env::temp_dir()));
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("poly.caduceus.placement")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk4::gio::Cancellable::NONE).unwrap();
    let mut cfg = Config {
        language: "ru".into(),
        ..Default::default()
    };
    cfg.appearance.animations_enabled = false;
    cfg.spotlight.hide_on_focus_lost = false;
    crate::load_css(&cfg.appearance);
    let mut initial = AppState::new(cfg);
    initial.connection = ConnectionStatus::Connected;
    let st = Rc::new(RefCell::new(initial));
    let (tx, _) = async_channel::unbounded();
    let sp = SpotlightWindow::new(&app, st.clone(), tx.clone());
    glib::MainContext::default().block_on(async {
        sp.present();
        settle().await;
        let height = sp.window.height();
        let card = sp.inner.card.height();
        let width = sp.window.width();
        assert!(height > card && card > 0);
        check_input_redraw(&sp).await;
        for rise in [90, 160, 0, 60, 0] {
            sp.dismiss();
            settle().await;
            st.borrow_mut().config.spotlight.launch_rise = rise;
            sp.present();
            settle().await;
            let panel = sp.window.child().unwrap();
            if rise == 90 {
                crate::ui::test_support::photograph(&sp.window, "spotlight-raised");
            }
            assert_eq!(sp.inner.card.height(), card);
            assert_eq!(sp.window.width(), width);
            assert_eq!(panel.height(), height);
            assert!(
                (sp.window.height() - height - 2 * rise).abs() <= 2,
                "rise={rise} initial={height} window={} panel={}",
                sp.window.height(),
                panel.height()
            );
            assert!(sp.inner.entry.has_focus() || sp.inner.entry.focus_child().is_some());
            if rise == 160 {
                check_raised_replies(&sp, height).await;
            }
        }

        // An unrelated preferences change must not clamp a width originally
        // picked in the design editor. Test on a private configuration only.
        st.borrow_mut().config.spotlight.width = 440;
        crate::ui::preferences::open_preferences(&sp.window, st.clone(), tx, Rc::new(|| {}));
        settle().await;
        let prefs = gtk4::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<adw::PreferencesWindow>().ok())
            .unwrap();
        let row = widgets::<adw::SpinRow>(&prefs)
            .into_iter()
            .find(|r| r.title() == "Поднять окно при открытии, px")
            .unwrap();
        row.set_value(120.);
        settle().await;
        let saved = Config::load_or_create().spotlight;
        assert_eq!((saved.width, saved.launch_rise), (440, 120));
        assert_eq!(st.borrow().config.spotlight, saved);
        let pins: Vec<_> = widgets::<adw::SwitchRow>(&prefs)
            .into_iter()
            .filter(|r| r.title() == "Всегда сверху")
            .collect();
        assert_eq!(pins.len(), 2);
        let above = |name| app.action_state(name).unwrap().get::<bool>().unwrap();
        pins[0].set_active(true);
        assert!(above("spotlight-always-on-top"));
        assert!(!above("overlay-always-on-top"));
        pins[1].set_active(true);
        pins[0].set_active(false);
        assert!(!above("spotlight-always-on-top"));
        assert!(above("overlay-always-on-top"));
        assert!(Config::load_or_create().overlay.always_on_top);
        pins[1].set_active(false);
        assert_eq!(st.borrow().config.spotlight, saved);
        let mode = widgets::<adw::ComboRow>(&prefs)
            .into_iter()
            .find(|r| r.title() == "Новый чат")
            .unwrap();
        let delay = widgets::<adw::SpinRow>(&prefs)
            .into_iter()
            .find(|r| r.title() == "Пауза, мин")
            .unwrap();
        assert_eq!(mode.selected(), 2);
        assert!(delay.get_visible());
        assert_eq!(delay.value(), 3.);
        assert_eq!(Config::load_or_create().spotlight.new_chat_after_minutes, 3);
        mode.set_selected(0);
        assert!(!delay.get_visible());
        assert_eq!(Config::load_or_create().spotlight.new_chat_after_minutes, 0);
        mode.set_selected(2);
        assert!(delay.get_visible());
        assert_eq!(Config::load_or_create().spotlight.new_chat_after_minutes, 3);
        delay.set_value(7.);
        assert_eq!(Config::load_or_create().spotlight.new_chat_after_minutes, 7);
        mode.set_selected(1);
        let immediate = Config::load_or_create().spotlight;
        assert!(immediate.clear_on_close && !delay.get_visible());
        assert_eq!(immediate.new_chat_after_minutes, 0);
        mode.set_selected(2);
        delay.set_value(3.);
        assert!(!st.borrow().config.spotlight.clear_on_close);
        crate::ui::test_support::photograph(prefs.upcast_ref(), "spotlight-preferences");
        prefs.close();
        settle().await;
        sp.window.destroy();

        // Exercise the first map too. No previous allocation or monitor is
        // available when a desktop shortcut starts a fresh process.
        let mut state = AppState::new(Config::load_or_create());
        state.connection = ConnectionStatus::Connected;
        state.config.appearance.animations_enabled = true;
        let (tx, _) = async_channel::unbounded();
        let fresh = SpotlightWindow::new(&app, Rc::new(RefCell::new(state)), tx);
        fresh.present();
        settle().await;
        let panel = fresh.window.child().unwrap();
        let reserve = fresh.window.height() - panel.height();
        assert_eq!(fresh.window.width(), saved.width);
        assert!(
            (reserve - saved.launch_rise * 2).abs() <= 2,
            "reserve={reserve}"
        );
        assert!(fresh.inner.entry.has_focus() || fresh.inner.entry.focus_child().is_some());
        crate::ui::test_support::photograph(&fresh.window, "spotlight-first-launch");
        fresh.window.destroy();
        check_session_timer(&app).await;
    });
}

async fn check_session_timer(app: &adw::Application) {
    let mut state = AppState::new(Config::load_or_create());
    state.config.appearance.animations_enabled = false;
    state.connection = ConnectionStatus::Connected;
    state.spotlight_session_id = Some("old".into());
    state.main_session_id = Some("old".into());
    state.live_sessions.insert(
        "old".into(),
        SessionState {
            live_id: "old".into(),
            messages: vec![ChatMessage::plain(
                "answer".into(),
                MessageRole::Assistant,
                "Reply".into(),
            )],
            ..Default::default()
        },
    );
    let state = Rc::new(RefCell::new(state));
    let (tx, rx) = async_channel::unbounded();
    let sp = SpotlightWindow::new(app, state.clone(), tx);
    let hide_for = |seconds| {
        sp.dismiss();
        assert!(!sp.window.is_visible());
        sp.inner.hidden_session.borrow_mut().as_mut().unwrap().since -=
            Duration::from_secs(seconds);
    };
    sp.present();
    settle().await;
    sp.inner.entry.set_text("draft");
    for _ in 0..2 {
        hide_for(120);
        sp.present();
        assert_eq!(sp.inner.last_answer.borrow().as_deref(), Some("Reply"));
    }

    // Neither an unfinished answer nor a newly arrived prompt may be abandoned.
    state
        .borrow_mut()
        .live_sessions
        .get_mut("old")
        .unwrap()
        .is_generating = true;
    sp.dismiss();
    assert!(sp.inner.hidden_session.borrow().is_none());
    state
        .borrow_mut()
        .live_sessions
        .get_mut("old")
        .unwrap()
        .is_generating = false;
    sp.present();
    hide_for(240);
    assert!(state
        .borrow_mut()
        .live_sessions
        .get_mut("old")
        .unwrap()
        .restore_prompts(
            &serde_json::json!({"prompts":[{"kind":"approval","command":"apply","prompt_id":"r1","choices":["once","deny"]}]})
        ));
    sp.present();
    assert_eq!(state.borrow().spotlight_session_id.as_deref(), Some("old"));
    state
        .borrow_mut()
        .live_sessions
        .get_mut("old")
        .unwrap()
        .prompts
        .clear();

    hide_for(180);
    sp.present();
    settle().await;
    assert!(state.borrow().spotlight_session_id.is_none());
    assert!(sp.inner.last_answer.borrow().is_none());
    assert_eq!(state.borrow().main_session_id.as_deref(), Some("old"));
    assert_eq!(state.borrow().live_sessions["old"].messages.len(), 1);
    assert_eq!(sp.inner.entry.text(), "draft");
    assert!(rx.is_empty());
    sp.submit_prompt();
    assert!(matches!(rx.try_recv().unwrap(), UiCommand::SubmitPrompt {
        live_session_id: None, for_spotlight: true, text, ..
    } if text == "draft"));
    sp.window.destroy();
}

async fn check_raised_replies(sp: &SpotlightWindow, idle: i32) {
    let panel = sp.window.child().unwrap();
    let reserved = sp.window.height();
    let state = &sp.inner.state;
    let answer = |text: String| {
        let mut st = state.borrow_mut();
        st.connection = ConnectionStatus::Connected;
        st.spotlight_session_id = Some("fixture".into());
        st.live_sessions.insert(
            "fixture".into(),
            SessionState {
                live_id: "fixture".into(),
                messages: vec![ChatMessage::plain(
                    "answer".into(),
                    MessageRole::Assistant,
                    text,
                )],
                ..Default::default()
            },
        );
        drop(st);
        sp.refresh_response();
    };
    // A short answer uses the transparent area below the input, without
    // resizing the top-level window or pushing the input up a second time.
    answer("Готово.".into());
    settle().await;
    assert!(panel.height() > idle && panel.height() < reserved);
    assert_eq!(sp.window.height(), reserved);
    assert!(sp.inner.copy_btn.is_mapped());
    crate::ui::test_support::photograph(&sp.window, "spotlight-short-reply");
    sp.dismiss();
    settle().await;
    sp.present();
    settle().await;
    assert!(panel.height() > idle && panel.height() < reserved);
    assert_eq!(sp.window.height(), reserved);

    // A long answer may outgrow the reserve and must still scroll.
    answer("Длинный ответ.\n".repeat(90));
    settle().await;
    let adjustment = sp.inner.response_scroll.vadjustment();
    assert!(adjustment.upper() > adjustment.page_size() && adjustment.page_size() > 0.);
    assert!(panel.height() > reserved && panel.height() <= sp.window.height());
    crate::ui::test_support::photograph(&sp.window, "spotlight-long-reply");
    sp.dismiss();
    settle().await;
    sp.present();
    settle().await;
    assert!(panel.height() > reserved);
    assert!(
        (sp.window.height() - panel.height()).abs() <= 2,
        "window={} panel={}",
        sp.window.height(),
        panel.height()
    );

    // Status chrome without a reply must not raise the window further either.
    {
        let mut st = state.borrow_mut();
        st.live_sessions.remove("fixture");
        st.spotlight_session_id = None;
        st.connection = ConnectionStatus::Disconnected;
    }
    sp.dismiss();
    settle().await;
    sp.present();
    settle().await;
    assert_eq!(sp.window.height(), reserved);

    state.borrow_mut().connection = ConnectionStatus::Connected;
    sp.refresh_response();
    settle().await;
    assert_eq!(panel.height(), idle);
    assert_eq!(sp.window.height(), reserved);
}
