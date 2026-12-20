use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static RETRANSLATORS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// Register a callback that re-applies localized strings to live widgets.
/// Called from the GTK main thread whenever the language setting changes.
pub fn register_retranslator(cb: Rc<dyn Fn()>) {
    RETRANSLATORS.with(|c| c.borrow_mut().push(cb));
}

/// Notify every registered window that the UI language changed.
pub fn notify_language_changed() {
    let callbacks: Vec<Rc<dyn Fn()>> = RETRANSLATORS.with(|c| c.borrow().clone());
    for cb in callbacks {
        cb();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedLang {
    Ru,
    En,
    De,
}

impl ResolvedLang {
    pub fn t<'a>(self, ru: &'a str, en: &'a str, de: &'a str) -> &'a str {
        match self {
            Self::Ru => ru,
            Self::En => en,
            Self::De => de,
        }
    }
}

pub fn detect_system_lang() -> ResolvedLang {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let low = val.trim().to_lowercase();
            if low.starts_with("de") {
                return ResolvedLang::De;
            }
            if low.starts_with("ru") {
                return ResolvedLang::Ru;
            }
            if low.starts_with("en") {
                return ResolvedLang::En;
            }
        }
    }
    ResolvedLang::En
}

pub fn resolve_lang(setting: &str) -> ResolvedLang {
    match setting.trim().to_lowercase().as_str() {
        "ru" => ResolvedLang::Ru,
        "en" => ResolvedLang::En,
        "de" => ResolvedLang::De,
        _ => detect_system_lang(),
    }
}

pub fn tr(lang: ResolvedLang, key: &str) -> &'static str {
    match key {
        "pin_chat" => match lang {
            ResolvedLang::Ru => "Закрепить",
            ResolvedLang::En => "Pin chat",
            ResolvedLang::De => "Chat anheften",
        },
        "unpin_chat" => match lang {
            ResolvedLang::Ru => "Открепить",
            ResolvedLang::En => "Unpin chat",
            ResolvedLang::De => "Chat lösen",
        },
        "artifacts" => match lang {
            ResolvedLang::Ru => "Артефакты",
            ResolvedLang::En => "Artifacts",
            ResolvedLang::De => "Artefakte",
        },
        "export_chat" => match lang {
            ResolvedLang::Ru => "Экспорт чата",
            ResolvedLang::En => "Export chat",
            ResolvedLang::De => "Chat exportieren",
        },
        "no_code" => match lang {
            ResolvedLang::Ru => "В ответах пока нет блоков кода",
            ResolvedLang::En => "No code blocks in replies yet",
            ResolvedLang::De => "Noch keine Codeblöcke in Antworten",
        },
        "command_palette" => match lang {
            ResolvedLang::Ru => "Палитра команд",
            ResolvedLang::En => "Command palette",
            ResolvedLang::De => "Befehlspalette",
        },
        "ui_style" => match lang {
            ResolvedLang::Ru => "Интерфейс",
            ResolvedLang::En => "Interface",
            ResolvedLang::De => "Oberfläche",
        },
        "ui_classic" => match lang {
            ResolvedLang::Ru => "Классический Caduceus",
            ResolvedLang::En => "Classic Caduceus",
            ResolvedLang::De => "Klassisches Caduceus",
        },
        "sessions" => match lang {
            ResolvedLang::Ru => "Сессии",
            ResolvedLang::En => "Sessions",
            ResolvedLang::De => "Sitzungen",
        },
        "new_session" => match lang {
            ResolvedLang::Ru => "Новая сессия",
            ResolvedLang::En => "New session",
            ResolvedLang::De => "Neue Sitzung",
        },
        "new_chat" => match lang {
            ResolvedLang::Ru => "Новый чат",
            ResolvedLang::En => "New chat",
            ResolvedLang::De => "Neuer Chat",
        },
        "empty_title" => match lang {
            ResolvedLang::Ru => "Чем помочь?",
            ResolvedLang::En => "How can I help?",
            ResolvedLang::De => "Wie kann ich helfen?",
        },
        "search" => match lang {
            ResolvedLang::Ru => "Поиск",
            ResolvedLang::En => "Search",
            ResolvedLang::De => "Suchen",
        },
        "search_placeholder" => match lang {
            ResolvedLang::Ru => "Поиск...",
            ResolvedLang::En => "Search...",
            ResolvedLang::De => "Suchen...",
        },
        "skills" => match lang {
            ResolvedLang::Ru => "Скиллы",
            ResolvedLang::En => "Skills",
            ResolvedLang::De => "Fähigkeiten",
        },
        "tools" => match lang {
            ResolvedLang::Ru => "Инструменты",
            ResolvedLang::En => "Tools",
            ResolvedLang::De => "Werkzeuge",
        },
        "settings" => match lang {
            ResolvedLang::Ru => "Настройки",
            ResolvedLang::En => "Settings",
            ResolvedLang::De => "Einstellungen",
        },
        "sidebar" => match lang {
            ResolvedLang::Ru => "Панель",
            ResolvedLang::En => "Sidebar",
            ResolvedLang::De => "Seitenleiste",
        },
        "select_instance" => match lang {
            ResolvedLang::Ru => "Выбрать инстанс",
            ResolvedLang::En => "Select instance",
            ResolvedLang::De => "Instanz wählen",
        },
        "message_placeholder" => match lang {
            ResolvedLang::Ru => "Сообщение...",
            ResolvedLang::En => "Message...",
            ResolvedLang::De => "Nachricht...",
        },
        "add" => match lang {
            ResolvedLang::Ru => "Добавить",
            ResolvedLang::En => "Add",
            ResolvedLang::De => "Hinzufügen",
        },
        "screenshot" => match lang {
            ResolvedLang::Ru => "Скриншот",
            ResolvedLang::En => "Screenshot",
            ResolvedLang::De => "Bildschirmfoto",
        },
        "files" => match lang {
            ResolvedLang::Ru => "Файлы",
            ResolvedLang::En => "Files",
            ResolvedLang::De => "Dateien",
        },
        "send" => match lang {
            ResolvedLang::Ru => "Отправить",
            ResolvedLang::En => "Send",
            ResolvedLang::De => "Senden",
        },
        "stop" => match lang {
            ResolvedLang::Ru => "Стоп",
            ResolvedLang::En => "Stop",
            ResolvedLang::De => "Stopp",
        },
        "model" => match lang {
            ResolvedLang::Ru => "Модель",
            ResolvedLang::En => "Model",
            ResolvedLang::De => "Modell",
        },
        "allow" => match lang {
            ResolvedLang::Ru => "Разрешить",
            ResolvedLang::En => "Allow",
            ResolvedLang::De => "Erlauben",
        },
        "deny" => match lang {
            ResolvedLang::Ru => "Отклонить",
            ResolvedLang::En => "Deny",
            ResolvedLang::De => "Ablehnen",
        },
        "rename" => match lang {
            ResolvedLang::Ru => "Переименовать",
            ResolvedLang::En => "Rename",
            ResolvedLang::De => "Umbenennen",
        },
        "delete" => match lang {
            ResolvedLang::Ru => "Удалить",
            ResolvedLang::En => "Delete",
            ResolvedLang::De => "Löschen",
        },
        "cancel" => match lang {
            ResolvedLang::Ru => "Отмена",
            ResolvedLang::En => "Cancel",
            ResolvedLang::De => "Abbrechen",
        },
        "save" => match lang {
            ResolvedLang::Ru => "Сохранить",
            ResolvedLang::En => "Save",
            ResolvedLang::De => "Speichern",
        },
        "connection" => match lang {
            ResolvedLang::Ru => "Подключение",
            ResolvedLang::En => "Connection",
            ResolvedLang::De => "Verbindung",
        },
        "appearance" => match lang {
            ResolvedLang::Ru => "Внешний вид",
            ResolvedLang::En => "Appearance",
            ResolvedLang::De => "Erscheinungsbild",
        },
        "language" => match lang {
            ResolvedLang::Ru => "Язык",
            ResolvedLang::En => "Language",
            ResolvedLang::De => "Sprache",
        },
        "priority_inference" => match lang {
            ResolvedLang::Ru => "Приоритетная генерация",
            ResolvedLang::En => "Priority inference",
            ResolvedLang::De => "Priorisierte Generierung",
        },
        "overlay_mcp_bind" => match lang {
            ResolvedLang::Ru => "MCP-сервер оверлея",
            ResolvedLang::En => "Overlay MCP bind",
            ResolvedLang::De => "Overlay-MCP-Adresse",
        },
        "overlay_mcp_token" => match lang {
            ResolvedLang::Ru => "MCP-токен оверлея",
            ResolvedLang::En => "Overlay MCP token",
            ResolvedLang::De => "Overlay-MCP-Token",
        },
        "update_available" => match lang {
            ResolvedLang::Ru => "Доступно обновление",
            ResolvedLang::En => "Update available",
            ResolvedLang::De => "Update verfügbar",
        },
        "update_now" => match lang {
            ResolvedLang::Ru => "Обновить",
            ResolvedLang::En => "Update",
            ResolvedLang::De => "Aktualisieren",
        },
        "update_open" => match lang {
            ResolvedLang::Ru => "Открыть страницу",
            ResolvedLang::En => "Open release page",
            ResolvedLang::De => "Release-Seite öffnen",
        },
        "update_later" => match lang {
            ResolvedLang::Ru => "Позже",
            ResolvedLang::En => "Later",
            ResolvedLang::De => "Später",
        },
        "update_check" => match lang {
            ResolvedLang::Ru => "Проверить обновления",
            ResolvedLang::En => "Check for updates",
            ResolvedLang::De => "Nach Updates suchen",
        },
        "update_current" => match lang {
            ResolvedLang::Ru => "Установлена последняя версия",
            ResolvedLang::En => "You have the latest version",
            ResolvedLang::De => "Die aktuelle Version ist installiert",
        },
        "update_failed" => match lang {
            ResolvedLang::Ru => "Не удалось проверить обновления",
            ResolvedLang::En => "Could not check for updates",
            ResolvedLang::De => "Update-Prüfung fehlgeschlagen",
        },
        "update_installed" => match lang {
            ResolvedLang::Ru => "Обновление установлено. Перезапустите Caduceus.",
            ResolvedLang::En => "Update installed. Restart Caduceus.",
            ResolvedLang::De => "Update installiert. Caduceus neu starten.",
        },
        "updates" => match lang {
            ResolvedLang::Ru => "Обновления",
            ResolvedLang::En => "Updates",
            ResolvedLang::De => "Updates",
        },
        "panels" => match lang {
            ResolvedLang::Ru => "Панели",
            ResolvedLang::En => "Panels",
            ResolvedLang::De => "Panels",
        },
        "image_loading" => match lang {
            ResolvedLang::Ru => "Загрузка изображения…",
            ResolvedLang::En => "Loading image…",
            ResolvedLang::De => "Bild wird geladen…",
        },
        "image_open" => match lang {
            ResolvedLang::Ru => "Открыть изображение",
            ResolvedLang::En => "Open image",
            ResolvedLang::De => "Bild öffnen",
        },
        "panel_background" => match lang {
            ResolvedLang::Ru => "Фон панели",
            ResolvedLang::En => "Panel background",
            ResolvedLang::De => "Panelhintergrund",
        },
        "panel_text" => match lang {
            ResolvedLang::Ru => "Текст панели",
            ResolvedLang::En => "Panel text",
            ResolvedLang::De => "Paneltext",
        },
        "system_color" => match lang {
            ResolvedLang::Ru => "Системный цвет",
            ResolvedLang::En => "System color",
            ResolvedLang::De => "Systemfarbe",
        },
        "panel_reset" => match lang {
            ResolvedLang::Ru => "Сбросить цвет панели",
            ResolvedLang::En => "Reset panel color",
            ResolvedLang::De => "Panelfarbe zurücksetzen",
        },
        "composer_show_model" => match lang {
            ResolvedLang::Ru => "Выбор модели в панели",
            ResolvedLang::En => "Model picker in composer",
            ResolvedLang::De => "Modellauswahl im Eingabefeld",
        },
        "composer_show_timer" => match lang {
            ResolvedLang::Ru => "Таймер тёрна",
            ResolvedLang::En => "Turn timer",
            ResolvedLang::De => "Antwort-Timer",
        },
        "composer_show_context" => match lang {
            ResolvedLang::Ru => "Индикатор контекста",
            ResolvedLang::En => "Context usage ring",
            ResolvedLang::De => "Kontext-Anzeige",
        },
        "composer_max_height" => match lang {
            ResolvedLang::Ru => "Макс. высота ввода",
            ResolvedLang::En => "Max composer height",
            ResolvedLang::De => "Max. Eingabehöhe",
        },
        "import_file" => match lang {
            ResolvedLang::Ru => "Импорт файла",
            ResolvedLang::En => "Import file",
            ResolvedLang::De => "Datei importieren",
        },
        "create_skill" => match lang {
            ResolvedLang::Ru => "Создать скилл",
            ResolvedLang::En => "Create skill",
            ResolvedLang::De => "Fähigkeit erstellen",
        },
        "next" => match lang {
            ResolvedLang::Ru => "Далее",
            ResolvedLang::En => "Next",
            ResolvedLang::De => "Weiter",
        },
        "back" => match lang {
            ResolvedLang::Ru => "Назад",
            ResolvedLang::En => "Back",
            ResolvedLang::De => "Zurück",
        },
        "start_working" => match lang {
            ResolvedLang::Ru => "Начать работу",
            ResolvedLang::En => "Get started",
            ResolvedLang::De => "Loslegen",
        },
        "connected" => match lang {
            ResolvedLang::Ru => "Подключено",
            ResolvedLang::En => "Connected",
            ResolvedLang::De => "Verbunden",
        },
        "connecting" => match lang {
            ResolvedLang::Ru => "Подключение",
            ResolvedLang::En => "Connecting",
            ResolvedLang::De => "Verbinde…",
        },
        "disconnected" => match lang {
            ResolvedLang::Ru => "Отключено",
            ResolvedLang::En => "Disconnected",
            ResolvedLang::De => "Getrennt",
        },
        "error" => match lang {
            ResolvedLang::Ru => "Ошибка",
            ResolvedLang::En => "Error",
            ResolvedLang::De => "Fehler",
        },
        "status" => match lang {
            ResolvedLang::Ru => "Статус",
            ResolvedLang::En => "Status",
            ResolvedLang::De => "Status",
        },
        "ws_url" => match lang {
            ResolvedLang::Ru => "URL сервера",
            ResolvedLang::En => "Server URL",
            ResolvedLang::De => "Server-URL",
        },
        "auth_token" => match lang {
            ResolvedLang::Ru => "Токен авторизации",
            ResolvedLang::En => "Auth token",
            ResolvedLang::De => "Auth-Token",
        },
        "acp_command" => match lang {
            ResolvedLang::Ru => "Команда ACP",
            ResolvedLang::En => "ACP command",
            ResolvedLang::De => "ACP-Befehl",
        },
        "reconnect" => match lang {
            ResolvedLang::Ru => "Переподключить",
            ResolvedLang::En => "Reconnect",
            ResolvedLang::De => "Neu verbinden",
        },
        "screenshots" => match lang {
            ResolvedLang::Ru => "Скриншоты",
            ResolvedLang::En => "Screenshots",
            ResolvedLang::De => "Bildschirmfotos",
        },
        "screenshot_max_width" => match lang {
            ResolvedLang::Ru => "Макс. ширина",
            ResolvedLang::En => "Max width",
            ResolvedLang::De => "Max. Breite",
        },
        "jpeg_quality" => match lang {
            ResolvedLang::Ru => "Качество JPEG",
            ResolvedLang::En => "JPEG quality",
            ResolvedLang::De => "JPEG-Qualität",
        },
        "hide_on_capture" => match lang {
            ResolvedLang::Ru => "Скрывать окно при захвате",
            ResolvedLang::En => "Hide window while capturing",
            ResolvedLang::De => "Fenster beim Aufnehmen ausblenden",
        },
        "hide_on_focus_lost" => match lang {
            ResolvedLang::Ru => "Скрывать при потере фокуса",
            ResolvedLang::En => "Hide when focus is lost",
            ResolvedLang::De => "Bei Fokusverlust ausblenden",
        },
        "spotlight_rise" => lang.t(
            "Поднять окно при открытии, px",
            "Raise window on open, px",
            "Fenster beim Öffnen anheben, px",
        ),
        "spotlight_rise_hint" => lang.t(
            "0 — обычное положение. Применяется при следующем открытии Spotlight.",
            "0 keeps the usual position. Takes effect the next time Spotlight opens.",
            "0 behält die normale Position bei. Gilt ab dem nächsten Öffnen von Spotlight.",
        ),
        "window_width" => match lang {
            ResolvedLang::Ru => "Ширина окна",
            ResolvedLang::En => "Window width",
            ResolvedLang::De => "Fensterbreite",
        },
        "overlay" => match lang {
            ResolvedLang::Ru => "Оверлей",
            ResolvedLang::En => "Overlay",
            ResolvedLang::De => "Overlay",
        },
        "top_bar_offset" => match lang {
            ResolvedLang::Ru => "Отступ верхней панели, px",
            ResolvedLang::En => "Top bar offset, px",
            ResolvedLang::De => "Abstand der oberen Leiste, px",
        },
        "display_duration" => match lang {
            ResolvedLang::Ru => "Таймаут показа, с",
            ResolvedLang::En => "Display timeout, s",
            ResolvedLang::De => "Anzeigedauer, s",
        },
        "typography" => match lang {
            ResolvedLang::Ru => "Типографика",
            ResolvedLang::En => "Typography",
            ResolvedLang::De => "Typografie",
        },
        "font_size" => match lang {
            ResolvedLang::Ru => "Размер шрифта",
            ResolvedLang::En => "Font size",
            ResolvedLang::De => "Schriftgröße",
        },
        "mono_font" => match lang {
            ResolvedLang::Ru => "Моноширинный шрифт",
            ResolvedLang::En => "Monospace font",
            ResolvedLang::De => "Monospace-Schrift",
        },
        "code_font_size" => match lang {
            ResolvedLang::Ru => "Размер кода",
            ResolvedLang::En => "Code size",
            ResolvedLang::De => "Codegröße",
        },
        "style" => match lang {
            ResolvedLang::Ru => "Стиль",
            ResolvedLang::En => "Style",
            ResolvedLang::De => "Stil",
        },
        "accent_color" => match lang {
            ResolvedLang::Ru => "Акцентный цвет",
            ResolvedLang::En => "Accent color",
            ResolvedLang::De => "Akzentfarbe",
        },
        "bubble_style" => match lang {
            ResolvedLang::Ru => "Стиль сообщений",
            ResolvedLang::En => "Message style",
            ResolvedLang::De => "Nachrichtenstil",
        },
        "message_spacing" => match lang {
            ResolvedLang::Ru => "Интервал сообщений",
            ResolvedLang::En => "Message spacing",
            ResolvedLang::De => "Nachrichtenabstand",
        },
        "card_radius" => match lang {
            ResolvedLang::Ru => "Скругление карточек",
            ResolvedLang::En => "Card corner radius",
            ResolvedLang::De => "Eckenradius",
        },
        "chat_width" => match lang {
            ResolvedLang::Ru => "Ширина ленты",
            ResolvedLang::En => "Chat width",
            ResolvedLang::De => "Chatbreite",
        },
        "animations" => match lang {
            ResolvedLang::Ru => "Анимации",
            ResolvedLang::En => "Animations",
            ResolvedLang::De => "Animationen",
        },
        "composer" => match lang {
            ResolvedLang::Ru => "Панель ввода",
            ResolvedLang::En => "Composer",
            ResolvedLang::De => "Eingabefeld",
        },
        "agent" => match lang {
            ResolvedLang::Ru => "Агент",
            ResolvedLang::En => "Agent",
            ResolvedLang::De => "Agent",
        },
        "provider" => match lang {
            ResolvedLang::Ru => "Провайдер",
            ResolvedLang::En => "Provider",
            ResolvedLang::De => "Anbieter",
        },
        "reasoning_effort" => match lang {
            ResolvedLang::Ru => "Уровень рассуждений",
            ResolvedLang::En => "Reasoning effort",
            ResolvedLang::De => "Denkaufwand",
        },
        "approval_mode" => match lang {
            ResolvedLang::Ru => "Подтверждение действий",
            ResolvedLang::En => "Action approval",
            ResolvedLang::De => "Aktionsbestätigung",
        },
        "thinking_mode" => match lang {
            ResolvedLang::Ru => "Режим рассуждений",
            ResolvedLang::En => "Thinking display",
            ResolvedLang::De => "Denkmodus",
        },
        "working_dir" => match lang {
            ResolvedLang::Ru => "Рабочая директория",
            ResolvedLang::En => "Working directory",
            ResolvedLang::De => "Arbeitsverzeichnis",
        },
        "auto_lang" => match lang {
            ResolvedLang::Ru => "Авто",
            ResolvedLang::En => "Auto",
            ResolvedLang::De => "Automatisch",
        },
        "accent_system" => match lang {
            ResolvedLang::Ru => "Системный",
            ResolvedLang::En => "System",
            ResolvedLang::De => "System",
        },
        "accent_amber" => match lang {
            ResolvedLang::Ru => "Янтарный",
            ResolvedLang::En => "Amber",
            ResolvedLang::De => "Bernstein",
        },
        "accent_blue" => match lang {
            ResolvedLang::Ru => "Синий",
            ResolvedLang::En => "Blue",
            ResolvedLang::De => "Blau",
        },
        "accent_green" => match lang {
            ResolvedLang::Ru => "Зелёный",
            ResolvedLang::En => "Green",
            ResolvedLang::De => "Grün",
        },
        "accent_purple" => match lang {
            ResolvedLang::Ru => "Фиолетовый",
            ResolvedLang::En => "Purple",
            ResolvedLang::De => "Violett",
        },
        "accent_rose" => match lang {
            ResolvedLang::Ru => "Розовый",
            ResolvedLang::En => "Rose",
            ResolvedLang::De => "Rosé",
        },
        "accent_teal" => match lang {
            ResolvedLang::Ru => "Бирюзовый",
            ResolvedLang::En => "Teal",
            ResolvedLang::De => "Türkis",
        },
        "bubble_filled" => match lang {
            ResolvedLang::Ru => "Карточка",
            ResolvedLang::En => "Card",
            ResolvedLang::De => "Karte",
        },
        "bubble_outlined" => match lang {
            ResolvedLang::Ru => "Контур",
            ResolvedLang::En => "Outline",
            ResolvedLang::De => "Umriss",
        },
        "bubble_minimal" => match lang {
            ResolvedLang::Ru => "Минимальный",
            ResolvedLang::En => "Minimal",
            ResolvedLang::De => "Minimal",
        },
        "spacing_compact" => match lang {
            ResolvedLang::Ru => "Компактный",
            ResolvedLang::En => "Compact",
            ResolvedLang::De => "Kompakt",
        },
        "spacing_normal" => match lang {
            ResolvedLang::Ru => "Обычный",
            ResolvedLang::En => "Normal",
            ResolvedLang::De => "Normal",
        },
        "spacing_spacious" => match lang {
            ResolvedLang::Ru => "Просторный",
            ResolvedLang::En => "Spacious",
            ResolvedLang::De => "Geräumig",
        },
        "approval_manual" => match lang {
            ResolvedLang::Ru => "Ручной",
            ResolvedLang::En => "Manual",
            ResolvedLang::De => "Manuell",
        },
        "approval_smart" => match lang {
            ResolvedLang::Ru => "Умный",
            ResolvedLang::En => "Smart",
            ResolvedLang::De => "Intelligent",
        },
        "approval_auto" => match lang {
            ResolvedLang::Ru => "Авто",
            ResolvedLang::En => "Auto",
            ResolvedLang::De => "Automatisch",
        },
        "thinking_collapsed" => match lang {
            ResolvedLang::Ru => "Свёрнутый",
            ResolvedLang::En => "Collapsed",
            ResolvedLang::De => "Eingeklappt",
        },
        "thinking_truncated" => match lang {
            ResolvedLang::Ru => "Сокращённый",
            ResolvedLang::En => "Truncated",
            ResolvedLang::De => "Gekürzt",
        },
        "thinking_full" => match lang {
            ResolvedLang::Ru => "Полный",
            ResolvedLang::En => "Full",
            ResolvedLang::De => "Vollständig",
        },
        "effort_none" => match lang {
            ResolvedLang::Ru => "Нет",
            ResolvedLang::En => "None",
            ResolvedLang::De => "Keine",
        },
        "effort_minimal" => match lang {
            ResolvedLang::Ru => "Минимальный",
            ResolvedLang::En => "Minimal",
            ResolvedLang::De => "Minimal",
        },
        "effort_low" => match lang {
            ResolvedLang::Ru => "Низкий",
            ResolvedLang::En => "Low",
            ResolvedLang::De => "Niedrig",
        },
        "effort_medium" => match lang {
            ResolvedLang::Ru => "Средний",
            ResolvedLang::En => "Medium",
            ResolvedLang::De => "Mittel",
        },
        "effort_high" => match lang {
            ResolvedLang::Ru => "Высокий",
            ResolvedLang::En => "High",
            ResolvedLang::De => "Hoch",
        },
        "effort_xhigh" => match lang {
            ResolvedLang::Ru => "Очень высокий",
            ResolvedLang::En => "Extra high",
            ResolvedLang::De => "Sehr hoch",
        },
        "effort_max" => match lang {
            ResolvedLang::Ru => "Максимум",
            ResolvedLang::En => "Max",
            ResolvedLang::De => "Maximum",
        },
        "hermes_agent_behavior" => match lang {
            ResolvedLang::Ru => "Поведение агента",
            ResolvedLang::En => "Agent behavior",
            ResolvedLang::De => "Agentenverhalten",
        },
        "hermes_approvals" => match lang {
            ResolvedLang::Ru => "Подтверждения",
            ResolvedLang::En => "Approvals",
            ResolvedLang::De => "Genehmigungen",
        },
        "hermes_display" => match lang {
            ResolvedLang::Ru => "Отображение",
            ResolvedLang::En => "Display",
            ResolvedLang::De => "Anzeige",
        },
        "hermes_compression" => match lang {
            ResolvedLang::Ru => "Сжатие контекста",
            ResolvedLang::En => "Context compression",
            ResolvedLang::De => "Kontextkomprimierung",
        },
        "hermes_terminal" => match lang {
            ResolvedLang::Ru => "Терминал",
            ResolvedLang::En => "Terminal",
            ResolvedLang::De => "Terminal",
        },
        "hermes_web" => match lang {
            ResolvedLang::Ru => "Веб-инструменты",
            ResolvedLang::En => "Web tools",
            ResolvedLang::De => "Web-Werkzeuge",
        },
        "hermes_browser" => match lang {
            ResolvedLang::Ru => "Браузер",
            ResolvedLang::En => "Browser",
            ResolvedLang::De => "Browser",
        },
        "hermes_tools" => match lang {
            ResolvedLang::Ru => "Инструменты и вывод",
            ResolvedLang::En => "Tools and output",
            ResolvedLang::De => "Werkzeuge und Ausgabe",
        },
        "steer_send" => match lang {
            ResolvedLang::Ru => "Отправить без прерывания",
            ResolvedLang::En => "Send without interrupting",
            ResolvedLang::De => "Ohne Unterbrechen senden",
        },
        "context_label" => match lang {
            ResolvedLang::Ru => "Контекст",
            ResolvedLang::En => "Context",
            ResolvedLang::De => "Kontext",
        },
        "compact" => match lang {
            ResolvedLang::Ru => "Компакт",
            ResolvedLang::En => "Compact",
            ResolvedLang::De => "Kompakt",
        },
        "compact_hint" => match lang {
            ResolvedLang::Ru => "Компактировать контекст (session.compress)",
            ResolvedLang::En => "Compact context (session.compress)",
            ResolvedLang::De => "Kontext komprimieren (session.compress)",
        },
        "retry" => match lang {
            ResolvedLang::Ru => "Повторить",
            ResolvedLang::En => "Retry",
            ResolvedLang::De => "Erneut versuchen",
        },
        "no_connection" => match lang {
            ResolvedLang::Ru => "Нет подключения",
            ResolvedLang::En => "Not connected",
            ResolvedLang::De => "Keine Verbindung",
        },
        "no_link" => match lang {
            ResolvedLang::Ru => "Нет связи",
            ResolvedLang::En => "Offline",
            ResolvedLang::De => "Keine Verbindung",
        },
        "connection_error" => match lang {
            ResolvedLang::Ru => "Ошибка подключения",
            ResolvedLang::En => "Connection error",
            ResolvedLang::De => "Verbindungsfehler",
        },
        "hermes_unavailable" => match lang {
            ResolvedLang::Ru => "Hermes недоступен — проверьте, что сервер запущен",
            ResolvedLang::En => "Hermes is unavailable — check that the server is running",
            ResolvedLang::De => "Hermes ist nicht erreichbar — läuft der Server?",
        },
        "hermes_unavailable_err" => match lang {
            ResolvedLang::Ru => "Hermes недоступен",
            ResolvedLang::En => "Hermes unavailable",
            ResolvedLang::De => "Hermes nicht erreichbar",
        },
        "select_model" => match lang {
            ResolvedLang::Ru => "Выбрать модель",
            ResolvedLang::En => "Select model",
            ResolvedLang::De => "Modell auswählen",
        },
        "choice_deny" => match lang {
            ResolvedLang::Ru => "Запрещать",
            ResolvedLang::En => "Block",
            ResolvedLang::De => "Blockieren",
        },
        "choice_approve" => match lang {
            ResolvedLang::Ru => "Разрешать",
            ResolvedLang::En => "Allow",
            ResolvedLang::De => "Erlauben",
        },
        "choice_interrupt" => match lang {
            ResolvedLang::Ru => "Прервать",
            ResolvedLang::En => "Interrupt",
            ResolvedLang::De => "Unterbrechen",
        },
        "choice_queue" => match lang {
            ResolvedLang::Ru => "В очередь",
            ResolvedLang::En => "Queue",
            ResolvedLang::De => "In Warteschlange",
        },
        "choice_steer" => match lang {
            ResolvedLang::Ru => "Подсказать",
            ResolvedLang::En => "Steer",
            ResolvedLang::De => "Steuern",
        },
        "attach_files" => match lang {
            ResolvedLang::Ru => "Прикрепить файлы",
            ResolvedLang::En => "Attach files",
            ResolvedLang::De => "Dateien anhängen",
        },
        "seconds_short" => match lang {
            ResolvedLang::Ru => "с",
            ResolvedLang::En => "s",
            ResolvedLang::De => "s",
        },
        "approved" => match lang {
            ResolvedLang::Ru => "Разрешено",
            ResolvedLang::En => "Allowed",
            ResolvedLang::De => "Erlaubt",
        },
        "denied" => match lang {
            ResolvedLang::Ru => "Отклонено",
            ResolvedLang::En => "Denied",
            ResolvedLang::De => "Abgelehnt",
        },
        "mcp_servers" => match lang {
            ResolvedLang::Ru => "MCP-серверы",
            ResolvedLang::En => "MCP servers",
            ResolvedLang::De => "MCP-Server",
        },
        "agent_tools" => match lang {
            ResolvedLang::Ru => "Инструменты агента",
            ResolvedLang::En => "Agent tools",
            ResolvedLang::De => "Agenten-Werkzeuge",
        },
        "plugins" => match lang {
            ResolvedLang::Ru => "Плагины",
            ResolvedLang::En => "Plugins",
            ResolvedLang::De => "Plugins",
        },
        "compact_context" => match lang {
            ResolvedLang::Ru => "Компактировать контекст",
            ResolvedLang::En => "Compact context",
            ResolvedLang::De => "Kontext komprimieren",
        },
        "screenshot_screen" => match lang {
            ResolvedLang::Ru => "Скриншот экрана",
            ResolvedLang::En => "Screen screenshot",
            ResolvedLang::De => "Bildschirmfoto",
        },
        "no_key" => match lang {
            ResolvedLang::Ru => "нет ключа",
            ResolvedLang::En => "no key",
            ResolvedLang::De => "kein Schlüssel",
        },
        "models" => match lang {
            ResolvedLang::Ru => "Модели",
            ResolvedLang::En => "Models",
            ResolvedLang::De => "Modelle",
        },
        "add_instance" => match lang {
            ResolvedLang::Ru => "Добавить инстанс",
            ResolvedLang::En => "Add instance",
            ResolvedLang::De => "Instanz hinzufügen",
        },
        "new_instance" => match lang {
            ResolvedLang::Ru => "Новый инстанс",
            ResolvedLang::En => "New instance",
            ResolvedLang::De => "Neue Instanz",
        },
        "name" => match lang {
            ResolvedLang::Ru => "Название",
            ResolvedLang::En => "Name",
            ResolvedLang::De => "Name",
        },
        "acp_command_hint" => match lang {
            ResolvedLang::Ru => "Команда ACP, например claude-code-acp",
            ResolvedLang::En => "ACP command, e.g. claude-code-acp",
            ResolvedLang::De => "ACP-Befehl, z. B. claude-code-acp",
        },
        "acp_args_hint" => match lang {
            ResolvedLang::Ru => "Аргументы через пробел",
            ResolvedLang::En => "Space-separated arguments",
            ResolvedLang::De => "Durch Leerzeichen getrennte Argumente",
        },
        "send_enter" => match lang {
            ResolvedLang::Ru => "Отправить (Enter)",
            ResolvedLang::En => "Send (Enter)",
            ResolvedLang::De => "Senden (Enter)",
        },
        "copy_answer" => match lang {
            ResolvedLang::Ru => "Копировать ответ",
            ResolvedLang::En => "Copy answer",
            ResolvedLang::De => "Antwort kopieren",
        },
        "open_in_window" => match lang {
            ResolvedLang::Ru => "Открыть в окне",
            ResolvedLang::En => "Open in window",
            ResolvedLang::De => "Im Fenster öffnen",
        },
        "copied" => match lang {
            ResolvedLang::Ru => "Скопировано",
            ResolvedLang::En => "Copied",
            ResolvedLang::De => "Kopiert",
        },
        "stop_generation" => match lang {
            ResolvedLang::Ru => "Остановить",
            ResolvedLang::En => "Stop",
            ResolvedLang::De => "Stoppen",
        },
        "refresh" => match lang {
            ResolvedLang::Ru => "Обновить",
            ResolvedLang::En => "Refresh",
            ResolvedLang::De => "Aktualisieren",
        },
        "check" => match lang {
            ResolvedLang::Ru => "Проверить",
            ResolvedLang::En => "Check",
            ResolvedLang::De => "Prüfen",
        },
        "new_mcp_server" => match lang {
            ResolvedLang::Ru => "Новый MCP-сервер",
            ResolvedLang::En => "New MCP server",
            ResolvedLang::De => "Neuer MCP-Server",
        },
        "command" => match lang {
            ResolvedLang::Ru => "Команда",
            ResolvedLang::En => "Command",
            ResolvedLang::De => "Befehl",
        },
        "copy" => match lang {
            ResolvedLang::Ru => "Копировать",
            ResolvedLang::En => "Copy",
            ResolvedLang::De => "Kopieren",
        },
        "error_prefix" => match lang {
            ResolvedLang::Ru => "Ошибка",
            ResolvedLang::En => "Error",
            ResolvedLang::De => "Fehler",
        },
        "agent_select" => match lang {
            ResolvedLang::Ru => "Выбор агента",
            ResolvedLang::En => "Choose an agent",
            ResolvedLang::De => "Agent auswählen",
        },
        "acp_args" => match lang {
            ResolvedLang::Ru => "Аргументы ACP",
            ResolvedLang::En => "ACP arguments",
            ResolvedLang::De => "ACP-Argumente",
        },
        "appearance_step" => match lang {
            ResolvedLang::Ru => "Оформление",
            ResolvedLang::En => "Appearance",
            ResolvedLang::De => "Erscheinungsbild",
        },
        "tools_count" => match lang {
            ResolvedLang::Ru => "инструментов",
            ResolvedLang::En => "tools",
            ResolvedLang::De => "Werkzeuge",
        },
        "thinking" => match lang {
            ResolvedLang::Ru => "Размышления",
            ResolvedLang::En => "Thinking",
            ResolvedLang::De => "Denken",
        },
        "thinking_status" => match lang {
            ResolvedLang::Ru => "Думает...",
            ResolvedLang::En => "Thinking...",
            ResolvedLang::De => "Denkt...",
        },
        "using_tool" => match lang {
            ResolvedLang::Ru => "Использует",
            ResolvedLang::En => "Using",
            ResolvedLang::De => "Verwendet",
        },
        "genui_building" => match lang {
            ResolvedLang::Ru => "Собираю интерфейс…",
            ResolvedLang::En => "Building interface…",
            ResolvedLang::De => "Oberfläche wird erstellt…",
        },
        "genui_default_title" => match lang {
            ResolvedLang::Ru => "Интерфейс",
            ResolvedLang::En => "Interface",
            ResolvedLang::De => "Oberfläche",
        },
        "genui_show" => match lang {
            ResolvedLang::Ru => "Показать интерфейс",
            ResolvedLang::En => "Show interface",
            ResolvedLang::De => "Oberfläche zeigen",
        },
        "genui_collapse" => match lang {
            ResolvedLang::Ru => "Свернуть интерфейс",
            ResolvedLang::En => "Collapse interface",
            ResolvedLang::De => "Oberfläche einklappen",
        },
        "genui_close" => match lang {
            ResolvedLang::Ru => "Закрыть",
            ResolvedLang::En => "Close",
            ResolvedLang::De => "Schließen",
        },
        "genui_source" => match lang {
            ResolvedLang::Ru => "Исходник",
            ResolvedLang::En => "Source",
            ResolvedLang::De => "Quelltext",
        },
        "genui_open_panel" => match lang {
            ResolvedLang::Ru => "Открыть в боковой панели",
            ResolvedLang::En => "Open in side panel",
            ResolvedLang::De => "In Seitenleiste öffnen",
        },
        "genui_open_window" => match lang {
            ResolvedLang::Ru => "Открыть в отдельном окне",
            ResolvedLang::En => "Open in separate window",
            ResolvedLang::De => "In eigenem Fenster öffnen",
        },
        "genui_error_title" => match lang {
            ResolvedLang::Ru => "Не удалось отобразить интерфейс",
            ResolvedLang::En => "Could not render interface",
            ResolvedLang::De => "Oberfläche konnte nicht dargestellt werden",
        },
        "genui_pin_dock" => match lang {
            ResolvedLang::Ru => "Закрепить над полем ввода",
            ResolvedLang::En => "Pin above composer",
            ResolvedLang::De => "Über dem Eingabefeld anheften",
        },
        "genui_pinned_badge" => match lang {
            ResolvedLang::Ru => "Закреплено над вводом",
            ResolvedLang::En => "Pinned above composer",
            ResolvedLang::De => "Über Eingabefeld angeheftet",
        },
        "genui_dock_collapse" => match lang {
            ResolvedLang::Ru => "Свернуть панель",
            ResolvedLang::En => "Collapse panel",
            ResolvedLang::De => "Leiste einklappen",
        },
        "genui_dock_expand" => match lang {
            ResolvedLang::Ru => "Развернуть панель",
            ResolvedLang::En => "Expand panel",
            ResolvedLang::De => "Leiste ausklappen",
        },
        "genui_patch_applied" => match lang {
            ResolvedLang::Ru => "Обновление интерфейса",
            ResolvedLang::En => "Interface updated",
            ResolvedLang::De => "Oberfläche aktualisiert",
        },
        _ => "",
    }
}

/// Localized title and description for a curated Hermes config key.
pub fn hermes_setting(lang: ResolvedLang, key: &str) -> Option<(&'static str, &'static str)> {
    let (ru, en, de) = match key {
        "agent.max_turns" => (
            ("Лимит ходов агента", "Пусто или 0 — без ограничения"),
            ("Agent turn limit", "Empty or 0 — unlimited"),
            ("Max. Agentenschritte", "Leer oder 0 — unbegrenzt"),
        ),
        "agent.run_budget_seconds" => (
            (
                "Бюджет времени на ход, с",
                "Максимальная длительность ответа",
            ),
            ("Turn time budget, s", "Max duration of a turn"),
            ("Zeitbudget pro Zug, s", "Maximale Dauer eines Zuges"),
        ),
        "agent.gateway_timeout" => (
            (
                "Таймаут простоя шлюза, с",
                "Сбрасывает только полностью простаивающий ход",
            ),
            ("Gateway idle timeout, s", "Only aborts a fully idle turn"),
            (
                "Gateway-Leerlauf-Timeout, s",
                "Bricht nur völlig inaktive Züge ab",
            ),
        ),
        "agent.reasoning_echo" => (
            (
                "Возвращать рассуждения модели",
                "Эхо reasoning в ответе API",
            ),
            (
                "Echo model reasoning",
                "Return reasoning in the API response",
            ),
            (
                "Modell-Denkweise zurückspiegeln",
                "Reasoning in der API-Antwort ausgeben",
            ),
        ),
        "agent.verify_on_stop" => (
            (
                "Проверка перед завершением",
                "Агент проверяет результат перед остановкой",
            ),
            (
                "Verify before stopping",
                "Agent verifies its result before finishing",
            ),
            (
                "Prüfen vor dem Beenden",
                "Agent prüft das Ergebnis vor Abschluss",
            ),
        ),
        "approvals.destructive_slash_confirm" => (
            (
                "Подтверждать опасные команды",
                "Спрашивать перед /clear, /new и /undo",
            ),
            (
                "Confirm destructive commands",
                "Ask before /clear, /new and /undo",
            ),
            (
                "Destruktive Befehle bestätigen",
                "Vor /clear, /new und /undo fragen",
            ),
        ),
        "approvals.mcp_reload_confirm" => (
            (
                "Подтверждать перезагрузку MCP",
                "Спрашивать перед пересборкой MCP-инструментов",
            ),
            ("Confirm MCP reload", "Ask before rebuilding MCP tools"),
            (
                "MCP-Neuladen bestätigen",
                "Vor dem Neuaufbau der MCP-Werkzeuge fragen",
            ),
        ),
        "approvals.approvers_only" => (
            (
                "Только назначенные подтверждающие",
                "Подтверждать могут только approvers и админы",
            ),
            ("Approvers only", "Only listed approvers/admins can approve"),
            (
                "Nur Genehmiger",
                "Nur gelistete Genehmiger/Admins dürfen bestätigen",
            ),
        ),
        "approvals.timeout" => (
            ("Таймаут подтверждения, с", "Сколько ждать ответа на запрос"),
            ("Approval timeout, s", "How long to wait for an answer"),
            ("Genehmigungs-Timeout, s", "Wartezeit auf eine Antwort"),
        ),
        "approvals.denial_breaker_threshold" => (
            ("Порог последовательных отказов", "0 — отключено"),
            ("Consecutive denials threshold", "0 — disabled"),
            (
                "Schwelle aufeinanderfolgender Ablehnungen",
                "0 — deaktiviert",
            ),
        ),
        "approvals.cron_mode" => (
            (
                "Опасные команды в cron",
                "deny — запрещать, approve — разрешать",
            ),
            (
                "Dangerous commands in cron",
                "deny — block, approve — allow",
            ),
            (
                "Gefährliche Befehle in Cron",
                "deny — blockieren, approve — erlauben",
            ),
        ),
        "approvals.unattended_mode" => (
            (
                "Опасные команды без оператора",
                "deny — запрещать, approve — разрешать",
            ),
            (
                "Dangerous commands unattended",
                "deny — block, approve — allow",
            ),
            (
                "Gefährliche Befehle unbeaufsichtigt",
                "deny — blockieren, approve — erlauben",
            ),
        ),
        "display.show_reasoning" => (
            (
                "Показывать рассуждения",
                "Потоковый вывод размышлений модели",
            ),
            ("Show reasoning", "Stream the model's reasoning"),
            ("Reasoning anzeigen", "Denkprozess des Modells streamen"),
        ),
        "display.reasoning_full" => (
            (
                "Полные рассуждения",
                "Не сворачивать итоговый блок рассуждений",
            ),
            (
                "Full reasoning",
                "Do not collapse the final reasoning block",
            ),
            (
                "Vollständiges Reasoning",
                "Abschließenden Reasoning-Block nicht einklappen",
            ),
        ),
        "display.bell_on_complete" => (
            (
                "Звуковой сигнал по завершении",
                "Терминальный bell после ответа",
            ),
            ("Bell on completion", "Terminal bell after a reply"),
            (
                "Signalton bei Abschluss",
                "Terminal-Signalton nach der Antwort",
            ),
        ),
        "display.bell_on_prompt" => (
            (
                "Звуковой сигнал при запросе",
                "Bell при открытии подтверждения или вопроса",
            ),
            ("Bell on prompt", "Bell when an approval or question opens"),
            (
                "Signalton bei Nachfrage",
                "Signalton bei Bestätigung oder Frage",
            ),
        ),
        "display.timestamps" => (
            ("Время сообщений", "Показывать метки времени"),
            ("Message timestamps", "Show timestamps"),
            ("Nachrichten-Zeitstempel", "Zeitstempel anzeigen"),
        ),
        "display.busy_input_mode" => (
            (
                "Ввод во время ответа",
                "interrupt — прервать, queue — в очередь, steer — подсказать",
            ),
            ("Input while busy", "interrupt, queue or steer"),
            ("Eingabe während Antwort", "interrupt, queue oder steer"),
        ),
        "display.interim_assistant_messages" => (
            (
                "Промежуточные сообщения",
                "Показывать реплики между вызовами инструментов",
            ),
            (
                "Interim assistant messages",
                "Show messages between tool calls",
            ),
            (
                "Zwischennachrichten",
                "Nachrichten zwischen Werkzeugaufrufen anzeigen",
            ),
        ),
        "display.compact" => (
            ("Компактный режим", "Меньше отступов в интерфейсе Hermes"),
            ("Compact mode", "Tighter spacing in the Hermes UI"),
            ("Kompaktmodus", "Engere Abstände in der Hermes-Oberfläche"),
        ),
        "compression.enabled" => (
            (
                "Автосжатие контекста",
                "Сжимать историю при приближении к лимиту",
            ),
            (
                "Auto context compression",
                "Compress history near the context limit",
            ),
            (
                "Automatische Kontextkomprimierung",
                "Verlauf nahe am Limit komprimieren",
            ),
        ),
        "compression.threshold" => (
            ("Порог сжатия", "Доля заполнения контекста (0–1)"),
            ("Compression threshold", "Context fill ratio (0–1)"),
            ("Komprimierungsschwelle", "Kontextfüllgrad (0–1)"),
        ),
        "compression.target_ratio" => (
            (
                "Целевая доля после сжатия",
                "Доля контекста, остающаяся после сжатия",
            ),
            (
                "Target ratio after compression",
                "Context share left after compression",
            ),
            (
                "Zielanteil nach Komprimierung",
                "Verbleibender Kontextanteil",
            ),
        ),
        "compression.protect_last_n" => (
            (
                "Защищать последние сообщений",
                "Сколько последних сообщений не сжимать",
            ),
            ("Protect last messages", "Number of recent messages to keep"),
            (
                "Letzte Nachrichten schützen",
                "Anzahl der zuletzt zu behaltenden Nachrichten",
            ),
        ),
        "compression.max_attempts" => (
            ("Макс. попыток сжатия", "Число повторов при неудаче"),
            ("Max compression attempts", "Retries on failure"),
            ("Max. Komprimierungsversuche", "Wiederholungen bei Fehlern"),
        ),
        "compression.progress_notices" => (
            ("Уведомления о сжатии", "Показывать прогресс сжатия"),
            ("Compression progress notices", "Show compression progress"),
            (
                "Hinweise zur Komprimierung",
                "Fortschritt der Komprimierung anzeigen",
            ),
        ),
        "terminal.timeout" => (
            ("Таймаут команд, с", "Максимальное время выполнения команды"),
            ("Command timeout, s", "Max command run time"),
            ("Befehls-Timeout, s", "Maximale Ausführungszeit"),
        ),
        "terminal.persistent_shell" => (
            (
                "Постоянная оболочка",
                "Сохранять состояние shell между командами",
            ),
            ("Persistent shell", "Keep shell state between commands"),
            (
                "Dauerhafte Shell",
                "Shell-Zustand zwischen Befehlen behalten",
            ),
        ),
        "terminal.process_wait_auto_notify" => (
            (
                "Уведомлять о фоновых процессах",
                "Сообщать о завершении фоновых команд",
            ),
            (
                "Notify about background processes",
                "Report when background commands finish",
            ),
            (
                "Über Hintergrundprozesse informieren",
                "Abschluss von Hintergrundbefehlen melden",
            ),
        ),
        "web.cache_enabled" => (
            (
                "Кэшировать веб-результаты",
                "Повторно использовать загрузки и поиск",
            ),
            ("Cache web results", "Reuse fetches and searches"),
            ("Web-Ergebnisse cachen", "Abrufe und Suchen wiederverwenden"),
        ),
        "web.cache_ttl_minutes" => (
            ("Время жизни кэша, мин", "Сколько хранить результаты"),
            ("Cache TTL, min", "How long to keep results"),
            ("Cache-Dauer, min", "Wie lange Ergebnisse aufbewahrt werden"),
        ),
        "web.extract_char_limit" => (
            (
                "Лимит символов страницы",
                "Максимум текста из одной страницы",
            ),
            ("Page text limit", "Max characters extracted per page"),
            ("Textlimit pro Seite", "Maximale Zeichen pro Seite"),
        ),
        "web.keyless_fallback" => (
            ("Поиск без ключа API", "Использовать резервный поиск"),
            ("Keyless fallback", "Use fallback search without a key"),
            (
                "Schlüsselloser Fallback",
                "Alternativsuche ohne API-Schlüssel",
            ),
        ),
        "browser.headed" => (
            (
                "Показывать окно браузера",
                "Открывать видимое окно вместо headless",
            ),
            (
                "Show browser window",
                "Open a visible window instead of headless",
            ),
            (
                "Browserfenster anzeigen",
                "Sichtbares Fenster statt Headless",
            ),
        ),
        "browser.inactivity_timeout" => (
            ("Таймаут неактивности, с", "Закрывать браузер после простоя"),
            ("Inactivity timeout, s", "Close the browser after idle time"),
            ("Inaktivitäts-Timeout, s", "Browser nach Leerlauf schließen"),
        ),
        "browser.command_timeout" => (
            (
                "Таймаут команд браузера, с",
                "Максимальное время одного действия",
            ),
            ("Browser command timeout, s", "Max time for one action"),
            ("Browser-Befehls-Timeout, s", "Maximale Zeit pro Aktion"),
        ),
        "browser.allow_private_urls" => (
            (
                "Разрешить локальные адреса",
                "Доступ к localhost и частным сетям",
            ),
            (
                "Allow private URLs",
                "Access localhost and private networks",
            ),
            (
                "Private URLs erlauben",
                "Zugriff auf localhost und private Netze",
            ),
        ),
        "tool_output.max_bytes" => (
            (
                "Макс. размер вывода, байт",
                "Обрезка результата инструмента",
            ),
            ("Max output size, bytes", "Truncate tool results"),
            ("Max. Ausgabegröße, Bytes", "Werkzeugergebnisse kürzen"),
        ),
        "tool_output.max_lines" => (
            ("Макс. строк вывода", "Обрезка результата по строкам"),
            ("Max output lines", "Truncate tool results by line"),
            (
                "Max. Ausgabezeilen",
                "Werkzeugergebnisse nach Zeilen kürzen",
            ),
        ),
        "file_read_max_chars" => (
            (
                "Макс. символов при чтении файла",
                "Лимит на один вызов чтения",
            ),
            ("Max chars per file read", "Limit for one read call"),
            ("Max. Zeichen beim Lesen", "Limit pro Leseaufruf"),
        ),
        "mcp_discovery_timeout" => (
            (
                "Таймаут обнаружения MCP, с",
                "Сколько ждать ответа MCP-серверов",
            ),
            (
                "MCP discovery timeout, s",
                "How long to wait for MCP servers",
            ),
            ("MCP-Erkennungs-Timeout, s", "Wartezeit auf MCP-Server"),
        ),
        _ => return None,
    };
    Some(match lang {
        ResolvedLang::Ru => ru,
        ResolvedLang::En => en,
        ResolvedLang::De => de,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_i18n_all_languages() {
        let keys = [
            "sessions",
            "new_session",
            "new_chat",
            "empty_title",
            "search",
            "skills",
            "tools",
            "settings",
            "message_placeholder",
            "send",
            "stop",
            "language",
            "priority_inference",
            "overlay_mcp_bind",
            "overlay_mcp_token",
            "start_working",
            "connected",
            "reconnect",
            "screenshots",
            "typography",
            "composer",
            "hermes_agent_behavior",
            "hermes_approvals",
            "hermes_display",
            "hermes_compression",
            "hermes_terminal",
            "hermes_web",
            "hermes_browser",
            "hermes_tools",
            "choice_deny",
            "choice_approve",
            "effort_xhigh",
            "steer_send",
            "thinking_status",
            "using_tool",
        ];
        for k in keys {
            assert!(!tr(ResolvedLang::Ru, k).is_empty(), "missing ru: {k}");
            assert!(!tr(ResolvedLang::En, k).is_empty(), "missing en: {k}");
            assert!(!tr(ResolvedLang::De, k).is_empty(), "missing de: {k}");
        }
        let settings = [
            "agent.max_turns",
            "agent.gateway_timeout",
            "approvals.destructive_slash_confirm",
            "approvals.cron_mode",
            "display.busy_input_mode",
            "compression.enabled",
            "terminal.timeout",
            "web.cache_enabled",
            "browser.headed",
            "tool_output.max_bytes",
            "mcp_discovery_timeout",
        ];
        for k in settings {
            for lang in [ResolvedLang::Ru, ResolvedLang::En, ResolvedLang::De] {
                let (title, desc) = hermes_setting(lang, k).expect("missing hermes setting");
                assert!(!title.is_empty(), "empty title for {k}");
                assert!(!desc.is_empty(), "empty description for {k}");
            }
        }
        assert!(hermes_setting(ResolvedLang::Ru, "unknown.key").is_none());
        assert_eq!(resolve_lang("de"), ResolvedLang::De);
        assert_eq!(resolve_lang("ru"), ResolvedLang::Ru);
        assert_eq!(resolve_lang("en"), ResolvedLang::En);
    }
}
