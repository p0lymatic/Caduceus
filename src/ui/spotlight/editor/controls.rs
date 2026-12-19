use super::*;
fn group(page: &adw::PreferencesPage, title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    page.add(&group);
    group
}
fn number(
    group: &adw::PreferencesGroup,
    title: &str,
    current: i32,
    range: (i32, i32, i32),
    update: impl Fn(i32) + 'static,
) {
    let row = adw::SpinRow::with_range(range.0 as f64, range.1 as f64, range.2 as f64);
    row.set_title(title);
    row.set_value(current as f64);
    row.connect_value_notify(move |r| update(r.value().round() as i32));
    group.add(&row)
}
fn toggle(
    group: &adw::PreferencesGroup,
    title: &str,
    current: bool,
    update: impl Fn(bool) + 'static,
) {
    let row = adw::SwitchRow::builder()
        .title(title)
        .active(current)
        .build();
    row.connect_active_notify(move |r| update(r.is_active()));
    group.add(&row)
}
fn choice(
    group: &adw::PreferencesGroup,
    title: &str,
    current: &str,
    keys: &'static [&'static str],
    options: &[&str],
    update: impl Fn(&str) + 'static,
) {
    debug_assert_eq!(options.len(), keys.len());
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk4::StringList::new(options))
        .selected(keys.iter().position(|v| *v == current).unwrap_or_default() as u32)
        .build();
    row.connect_selected_notify(move |r| {
        if let Some(value) = keys.get(r.selected() as usize) {
            update(value)
        }
    });
    group.add(&row)
}

impl Editor {
    pub(super) fn controls(self: &Rc<Self>, stack: &gtk4::Stack) {
        let l = self.l;
        let cfg = self.cfg.borrow().clone();
        let v = cfg.look();
        let page = |id: &str, title: &str| {
            let p = adw::PreferencesPage::new();
            stack.add_titled(&p, Some(id), title);
            p
        };
        macro_rules! field {
            ($group:expr,$name:ident,$label:expr,$range:expr) => {{
                let e = self.clone();
                number(&$group, $label, v.$name, $range, move |n| {
                    e.change(|a| a.$name = n)
                })
            }};
        }
        macro_rules! switch {
            ($group:expr,$name:ident,$label:expr) => {{
                let e = self.clone();
                toggle(&$group, $label, v.$name, move |b| e.change(|a| a.$name = b))
            }};
        }
        macro_rules! select {
            ($group:expr,$name:ident,$label:expr,$keys:expr,$options:expr) => {{
                let e = self.clone();
                choice(&$group, $label, &v.$name, $keys, $options, move |k| {
                    e.change(|a| a.$name = k.to_owned())
                })
            }};
        }
        let style = page("style", l.t("Стиль", "Style", "Stil"));
        let palette = group(&style, l.t("Цвета", "Colours", "Farben"));
        select!(
            palette,
            scheme,
            l.t("Тема", "Theme", "Farbschema"),
            SCHEMES,
            &[
                l.t("Системная", "System", "System"),
                l.t("Светлая", "Light", "Hell"),
                l.t("Тёмная", "Dark", "Dunkel")
            ]
        );
        select!(
            palette,
            surface,
            l.t("Фон", "Surface", "Fläche"),
            SURFACES,
            &[
                l.t("Однотонный", "Solid", "Einfarbig"),
                l.t("Градиент", "Gradient", "Verlauf"),
                l.t("Жидкое стекло", "Liquid glass", "Flüssiges Glas")
            ]
        );
        let colors = design::Palette::new(&v);
        self.color(
            &palette,
            0,
            l.t("Цвет фона", "Background", "Hintergrund"),
            &colors.bg,
        );
        self.color(&palette, 1, l.t("Текст", "Text", "Text"), &colors.fg);
        self.color(
            &palette,
            2,
            l.t("Акцент", "Accent", "Akzent"),
            &colors.accent,
        );
        field!(
            palette,
            opacity,
            l.t("Непрозрачность, %", "Opacity, %", "Deckkraft, %"),
            (60, 100, 1)
        );
        let letters = group(&style, l.t("Типографика", "Typography", "Schrift"));
        self.font(&letters, &v.font);
        field!(
            letters,
            input_size,
            l.t("Размер ввода, px", "Input size, px", "Eingabegröße, px"),
            (12, 30, 1)
        );
        field!(
            letters,
            font_weight,
            l.t("Насыщенность шрифта", "Input weight", "Schriftstärke"),
            (300, 800, 50)
        );
        field!(
            letters,
            answer_size,
            l.t("Размер ответа, px", "Reply size, px", "Antwortgröße, px"),
            (11, 26, 1)
        );
        let text = adw::EntryRow::builder()
            .title(l.t("Подсказка в пустом поле", "Placeholder", "Platzhalter"))
            .text(&v.placeholder)
            .build();
        let e = self.clone();
        text.connect_changed(move |r| e.change(|a| a.placeholder = r.text().into()));
        letters.add(&text);

        let geometry = page("layout", l.t("Размеры", "Layout", "Layout"));
        let size = group(
            &geometry,
            l.t(
                "Окно · для всех пресетов",
                "Window · all presets",
                "Fenster · alle Vorlagen",
            ),
        );
        let e = self.clone();
        let width = super::super::window_width_row(l, cfg.width);
        width.connect_value_notify(move |row| {
            e.cfg.borrow_mut().width = row.value().round() as i32;
            e.preview();
        });
        size.add(&width);
        let e = self.clone();
        number(
            &size,
            l.t(
                "Максимальная высота, px",
                "Maximum height, px",
                "Maximale Höhe, px",
            ),
            cfg.max_height,
            (350, 1400, 10),
            move |n| {
                e.cfg.borrow_mut().max_height = n;
                e.preview()
            },
        );
        let e = self.clone();
        let rise = super::super::launch_rise_row(l, cfg.launch_rise);
        rise.connect_value_notify(move |row| {
            e.cfg.borrow_mut().launch_rise = row.value().round() as i32;
        });
        size.add(&rise);
        let frame = group(&geometry, l.t("Панель", "Panel", "Leiste"));
        select!(
            frame,
            placement,
            l.t("Поле ввода", "Input position", "Eingabeposition"),
            ALIGNMENT,
            &[
                l.t("Сверху", "Top", "Oben"),
                l.t("Снизу", "Bottom", "Unten")
            ]
        );
        field!(
            frame,
            radius,
            l.t("Скругление, px", "Corner radius, px", "Eckenradius, px"),
            (0, 42, 1)
        );
        field!(
            frame,
            border,
            l.t("Обводка, px", "Border, px", "Rahmen, px"),
            (0, 4, 1)
        );
        field!(
            frame,
            shadow,
            l.t("Тень, %", "Shadow, %", "Schatten, %"),
            (0, 65, 1)
        );
        field!(
            frame,
            gutter,
            l.t(
                "Отступы по бокам, px",
                "Side padding, px",
                "Seitenabstand, px"
            ),
            (4, 36, 1)
        );
        field!(
            frame,
            padding,
            l.t(
                "Отступы по вертикали, px",
                "Vertical padding, px",
                "Vertikaler Abstand, px"
            ),
            (3, 26, 1)
        );
        field!(
            frame,
            gap,
            l.t("Промежутки, px", "Spacing, px", "Zwischenraum, px"),
            (0, 20, 1)
        );
        field!(
            frame,
            controls_size,
            l.t(
                "Размер кнопок, px",
                "Button size, px",
                "Schaltflächengröße, px"
            ),
            (26, 48, 1)
        );

        let parts = page("parts", l.t("Элементы", "Controls", "Elemente"));
        let input = group(&parts, l.t("Строка ввода", "Input bar", "Eingabezeile"));
        input.set_description(Some(l.t("Ctrl+, открывает меню, даже если значок скрыт. Активный захват экрана и кнопка остановки остаются видимыми.",
            "Ctrl+, opens the menu even with no icon. Active screen capture and Stop stay visible.",
            "Strg+, öffnet das Menü auch ohne Symbol. Aktive Aufnahme und Stopp bleiben sichtbar.")));
        select!(
            input,
            mark,
            l.t("Значок слева", "Leading icon", "Symbol links"),
            MARKS,
            &[
                l.t("Лупа", "Search", "Suche"),
                l.t("Индикатор", "Status dot", "Statuspunkt"),
                l.t("Книга", "Book", "Buch"),
                l.t("Терминал", "Terminal", "Terminal"),
                l.t("Кольцо", "Ring", "Ring"),
                l.t("Сфера", "Orb", "Kugel"),
                l.t("Скрыть", "Hide", "Ausblenden")
            ]
        );
        switch!(
            input,
            show_status,
            l.t(
                "Индикатор подключения",
                "Connection badge",
                "Verbindungsstatus"
            )
        );
        select!(
            input,
            camera,
            l.t("Снимок экрана", "Screenshot", "Bildschirmaufnahme"),
            CAMERA,
            &[
                l.t(
                    "Текст при включении",
                    "Label when active",
                    "Text bei Aktivierung"
                ),
                l.t("Значок", "Icon", "Symbol"),
                l.t("С подписью", "Label", "Mit Text"),
                l.t("Только Ctrl+S", "Ctrl+S only", "Nur Strg+S")
            ]
        );
        select!(
            input,
            send,
            l.t("Отправка", "Send button", "Senden"),
            SEND,
            &[
                l.t("При вводе", "While typing", "Beim Tippen"),
                l.t("Всегда", "Always", "Immer"),
                l.t("Только Enter", "Enter only", "Nur Eingabetaste")
            ]
        );
        select!(
            input,
            buttons,
            l.t("Стиль кнопок", "Button style", "Schaltflächen"),
            ACTIONS,
            &[
                l.t("Плоские", "Flat", "Flach"),
                l.t("Заливка", "Filled", "Gefüllt"),
                l.t("Круглые", "Round", "Rund")
            ]
        );
        let reply = group(&parts, l.t("Переписка", "Conversation", "Unterhaltung"));
        select!(
            reply,
            question,
            l.t("Ваш запрос", "Your question", "Deine Frage"),
            QUESTION,
            &[
                l.t("Текст", "Text", "Text"),
                l.t("Плашка", "Bubble", "Sprechblase"),
                l.t("Цитата", "Quote", "Zitat"),
                l.t("Скрыть", "Hide", "Ausblenden")
            ]
        );
        switch!(
            reply,
            show_thumbnails,
            l.t("Миниатюры вложений", "Thumbnails", "Vorschaubilder")
        );
        switch!(
            reply,
            show_reasoning,
            l.t("Размышления", "Reasoning", "Gedankengang")
        );
        switch!(
            reply,
            show_tools,
            l.t("Вызовы инструментов", "Tool calls", "Werkzeugaufrufe")
        );
        let actions = group(&parts, l.t("Нижняя строка", "Status bar", "Statusleiste"));
        switch!(
            actions,
            show_spinner,
            l.t("Индикатор ожидания", "Spinner", "Warteanzeige")
        );
        switch!(
            actions,
            show_timer,
            l.t("Таймер ответа", "Elapsed time", "Laufzeit")
        );
        switch!(actions, show_model, l.t("Модель", "Model", "Modell"));
        switch!(actions, show_reset, tr(l, "new_chat"));
        switch!(actions, show_copy, tr(l, "copy_answer"));
        switch!(actions, show_open, tr(l, "open_in_window"));

        let behavior = page("motion", l.t("Поведение", "Behaviour", "Verhalten"));
        let motion = group(&behavior, l.t("Анимации", "Motion", "Animationen"));
        select!(
            motion,
            animation,
            l.t("Появление окна", "Window entrance", "Einblenden"),
            ANIMATIONS,
            &[
                l.t("Затухание", "Fade", "Überblenden"),
                l.t("Сдвиг", "Slide", "Schieben"),
                l.t("Пружина", "Spring", "Federn"),
                l.t("Выключено", "Off", "Aus")
            ]
        );
        field!(
            motion,
            duration,
            l.t("Длительность, мс", "Duration, ms", "Dauer, ms"),
            (70, 550, 5)
        );
        switch!(
            motion,
            activity_line,
            l.t("Линия активности", "Activity line", "Aktivitätslinie")
        );
        let general = group(
            &behavior,
            l.t("Для всех пресетов", "All presets", "Alle Vorlagen"),
        );
        macro_rules! option {
            ($name:ident,$label:expr) => {{
                let e = self.clone();
                toggle(&general, $label, cfg.$name, move |b| {
                    e.cfg.borrow_mut().$name = b
                });
            }};
        }
        let (pin, hide) = crate::ui::keep_above::spotlight_rows(&general, &cfg, l);
        let e = self.clone();
        pin.connect_active_notify(move |row| e.cfg.borrow_mut().always_on_top = row.is_active());
        let e = self.clone();
        hide.connect_active_notify(move |row| {
            e.cfg.borrow_mut().hide_on_focus_lost = row.is_active()
        });
        option!(
            clear_screen_after_send,
            l.t(
                "Отключать снимок после отправки",
                "Turn capture off after sending",
                "Aufnahme nach dem Senden deaktivieren"
            )
        );
        option!(
            remember_input,
            l.t(
                "Сохранять черновик при скрытии",
                "Keep draft when hidden",
                "Entwurf beim Ausblenden behalten"
            )
        );
        let rows = session::SessionRows::new(&general, &cfg, l);
        let e = self.clone();
        rows.connect_changed(move |rows| rows.apply(&mut e.cfg.borrow_mut()));
    }
}

impl Editor {
    fn color(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        index: usize,
        title: &str,
        color: &str,
    ) {
        let l = self.l;
        let row = adw::ActionRow::builder().title(title).build();
        let dialog = gtk4::ColorDialog::builder()
            .with_alpha(false)
            .title(title)
            .build();
        let pick = gtk4::ColorDialogButton::new(Some(dialog));
        pick.set_valign(gtk4::Align::Center);
        if let Ok(c) = gdk::RGBA::parse(color) {
            pick.set_rgba(&c)
        }
        self.colors.borrow_mut().push(pick.downgrade());
        let set = move |v: &mut Look, s: String| match index {
            0 => v.background = s,
            1 => v.foreground = s,
            _ => v.accent = s,
        };
        let e = self.clone();
        pick.connect_rgba_notify(move |b| {
            let c = b.rgba();
            let byte = |x: f32| (x * 255.).round() as u8;
            let value = format!(
                "#{:02x}{:02x}{:02x}",
                byte(c.red()),
                byte(c.green()),
                byte(c.blue())
            );
            e.change(|v| set(v, value));
        });
        let reset = icon(
            "edit-undo-symbolic",
            l.t(
                "Автоматический цвет",
                "Automatic colour",
                "Automatische Farbe",
            ),
        );
        reset.set_valign(gtk4::Align::Center);
        let e = self.clone();
        reset.connect_clicked(move |_| e.change(|v| set(v, String::new())));
        row.add_suffix(&reset);
        row.add_suffix(&pick);
        group.add(&row)
    }
    fn font(self: &Rc<Self>, group: &adw::PreferencesGroup, current: &str) {
        let l = self.l;
        let row = adw::ActionRow::builder()
            .title(l.t("Шрифт", "Font", "Schriftart"))
            .build();
        let select = gtk4::FontDialogButton::new(Some(gtk4::FontDialog::new()));
        select.set_valign(gtk4::Align::Center);
        select.set_level(gtk4::FontLevel::Family);
        let system = select
            .settings()
            .gtk_font_name()
            .map(|name| gtk4::pango::FontDescription::from_string(&name))
            .unwrap_or_else(|| gtk4::pango::FontDescription::from_string("Sans"));
        let mut initial = system.clone();
        if !current.is_empty() {
            initial.set_family(current)
        }
        select.set_font_desc(&initial);
        let e = self.clone();
        select.connect_font_desc_notify(move |b| {
            if let Some(name) = b.font_desc().and_then(|d| d.family()) {
                e.change(|v| v.font = name.to_string());
            }
        });
        let reset = icon(
            "edit-undo-symbolic",
            l.t("Системный шрифт", "System font", "Systemschrift"),
        );
        reset.set_valign(gtk4::Align::Center);
        let e = self.clone();
        let weak = select.downgrade();
        reset.connect_clicked(move |_| {
            if let Some(b) = weak.upgrade() {
                b.set_font_desc(&system)
            }
            e.change(|v| v.font.clear());
        });
        row.add_suffix(&reset);
        row.add_suffix(&select);
        group.add(&row)
    }
}
