#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedLang {
    Ru,
    En,
    De,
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
        "empty_subtitle" => match lang {
            ResolvedLang::Ru => "Напишите сообщение или начните с готовой идеи",
            ResolvedLang::En => "Type a message or start from an idea below",
            ResolvedLang::De => "Schreiben Sie eine Nachricht oder starten Sie mit einer Idee",
        },
        "suggestion_1" => match lang {
            ResolvedLang::Ru => "Кратко объясни, что умеет Hermes",
            ResolvedLang::En => "Briefly explain what Hermes can do",
            ResolvedLang::De => "Erkläre kurz, was Hermes kann",
        },
        "suggestion_2" => match lang {
            ResolvedLang::Ru => "Проверь состояние проекта",
            ResolvedLang::En => "Review the project status",
            ResolvedLang::De => "Projektstatus prüfen",
        },
        "suggestion_3" => match lang {
            ResolvedLang::Ru => "Составь план на день",
            ResolvedLang::En => "Plan my day",
            ResolvedLang::De => "Tag planen",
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
        "file" => match lang {
            ResolvedLang::Ru => "Файл",
            ResolvedLang::En => "File",
            ResolvedLang::De => "Datei",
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
        "composer_two_row" => match lang {
            ResolvedLang::Ru => "Двухстрочная панель ввода",
            ResolvedLang::En => "Two-row composer",
            ResolvedLang::De => "Zweizeiliges Eingabefeld",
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
        _ => "",
    }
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
            "empty_subtitle",
            "suggestion_1",
            "suggestion_2",
            "suggestion_3",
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
            "composer_two_row",
            "start_working",
        ];
        for k in keys {
            assert!(!tr(ResolvedLang::Ru, k).is_empty(), "missing ru: {k}");
            assert!(!tr(ResolvedLang::En, k).is_empty(), "missing en: {k}");
            assert!(!tr(ResolvedLang::De, k).is_empty(), "missing de: {k}");
        }
        assert_eq!(resolve_lang("de"), ResolvedLang::De);
        assert_eq!(resolve_lang("ru"), ResolvedLang::Ru);
        assert_eq!(resolve_lang("en"), ResolvedLang::En);
    }
}
