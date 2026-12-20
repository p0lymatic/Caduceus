//! Prevent system suspend via GTK's native application inhibitor while an agent
//! turn is running (or always), without any platform-specific polling.
use crate::config::KeepAwakeMode;
use crate::i18n::{resolve_lang, ResolvedLang};
use crate::state::{AppState, ConnectionStatus};
use gtk4::{glib, prelude::*};
use std::cell::RefCell;

thread_local! {
    static ACTIVE: RefCell<Option<(glib::WeakRef<gtk4::Window>, u32)>> = const { RefCell::new(None) };
}

pub(crate) const MODES: [KeepAwakeMode; 3] = [
    KeepAwakeMode::Off,
    KeepAwakeMode::WhileWorking,
    KeepAwakeMode::Always,
];

pub(crate) fn should_inhibit(mode: KeepAwakeMode, any_running: bool) -> bool {
    match mode {
        KeepAwakeMode::Off => false,
        KeepAwakeMode::WhileWorking => any_running,
        KeepAwakeMode::Always => true,
    }
}

pub(crate) fn any_running(state: &AppState) -> bool {
    state.connection == ConnectionStatus::Connected
        && state.live_sessions.values().any(|s| s.is_generating)
}

pub(crate) fn group_title(l: ResolvedLang) -> &'static str {
    l.t("Питание", "Power", "Energie")
}

pub(crate) fn row_title(l: ResolvedLang) -> &'static str {
    l.t(
        "Не давать засыпать",
        "Keep computer awake",
        "Ruhezustand verhindern",
    )
}

pub(crate) fn row_subtitle(l: ResolvedLang) -> &'static str {
    l.t(
        "Предотвращает переход в спящий режим во время длительной работы агента",
        "Prevents system sleep during long agent runs",
        "Verhindert den Ruhezustand bei längeren Agentenläufen",
    )
}

pub(crate) fn mode_label(mode: KeepAwakeMode, l: ResolvedLang) -> &'static str {
    match mode {
        KeepAwakeMode::Off => l.t("Выключено", "Off", "Aus"),
        KeepAwakeMode::WhileWorking => {
            l.t("Пока работает агент", "While working", "Während der Arbeit")
        }
        KeepAwakeMode::Always => l.t("Всегда", "Always", "Immer"),
    }
}

pub(crate) fn inhibit_reason(l: ResolvedLang) -> &'static str {
    l.t(
        "Агент Hermes выполняет задачу",
        "Hermes Agent is running a task",
        "Hermes Agent führt eine Aufgabe aus",
    )
}

pub(super) fn sync_state(window: &impl IsA<gtk4::Window>, state: &AppState) {
    let want = should_inhibit(state.config.keep_awake, any_running(state));
    let Some(app) = window.application() else {
        return;
    };
    let lang = resolve_lang(&state.config.language);
    ACTIVE.with(|cell| {
        if want {
            let still_held = cell
                .borrow()
                .as_ref()
                .is_some_and(|(w, cookie)| *cookie != 0 && w.upgrade().is_some());
            if !still_held {
                let cookie = app.inhibit(
                    Some(window),
                    gtk4::ApplicationInhibitFlags::SUSPEND,
                    Some(inhibit_reason(lang)),
                );
                if cookie != 0 {
                    *cell.borrow_mut() =
                        Some((window.upcast_ref::<gtk4::Window>().downgrade(), cookie));
                } else {
                    *cell.borrow_mut() = None;
                }
            }
        } else if let Some((_, cookie)) = cell.borrow_mut().take() {
            if cookie != 0 {
                app.uninhibit(cookie);
            }
        }
    });
}

pub(super) fn release(window: &impl IsA<gtk4::Window>) {
    let target = window.upcast_ref::<gtk4::Window>();
    ACTIVE.with(|cell| {
        let should_clear = cell
            .borrow()
            .as_ref()
            .is_some_and(|(w, _)| w.upgrade().is_none_or(|held| &held == target));
        if should_clear {
            if let Some((_, cookie)) = cell.borrow_mut().take() {
                if cookie != 0 {
                    if let Some(app) = window.application() {
                        app.uninhibit(cookie);
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::state::SessionState;

    #[test]
    fn should_inhibit_matches_mode_and_running_state() {
        assert!(!should_inhibit(KeepAwakeMode::Off, false));
        assert!(!should_inhibit(KeepAwakeMode::Off, true));
        assert!(!should_inhibit(KeepAwakeMode::WhileWorking, false));
        assert!(should_inhibit(KeepAwakeMode::WhileWorking, true));
        assert!(should_inhibit(KeepAwakeMode::Always, false));
        assert!(should_inhibit(KeepAwakeMode::Always, true));
    }

    #[test]
    fn any_running_requires_connected_state_and_generating_session() {
        let mut st = AppState::new(Config::default());
        assert!(!any_running(&st));

        let sess = SessionState {
            live_id: "live-1".into(),
            stored_id: "stored-1".into(),
            title: "Test".into(),
            is_generating: true,
            ..Default::default()
        };
        st.live_sessions.insert("live-1".into(), sess);
        assert!(!any_running(&st));

        st.connection = ConnectionStatus::Connected;
        assert!(any_running(&st));

        if let Some(s) = st.live_sessions.get_mut("live-1") {
            s.is_generating = false;
        }
        assert!(!any_running(&st));
    }

    #[test]
    fn labels_are_localized_and_non_empty() {
        for lang in [ResolvedLang::Ru, ResolvedLang::En, ResolvedLang::De] {
            assert!(!group_title(lang).is_empty());
            assert!(!row_title(lang).is_empty());
            assert!(!row_subtitle(lang).is_empty());
            assert!(!inhibit_reason(lang).is_empty());
            for mode in MODES {
                assert!(!mode_label(mode, lang).is_empty());
            }
        }
    }
}
