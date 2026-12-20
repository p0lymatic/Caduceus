//! Native desktop notifications via `gio::Notification` for blocking prompts
//! and completed replies. Never includes tool arguments, outputs, or secrets.
use crate::config::NotificationsConfig;
use crate::i18n::{resolve_lang, ResolvedLang};
use crate::state::AppState;
use gtk4::{gio, prelude::*};
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Approval,
    Input,
    TurnDone,
    TurnError,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Approval, Self::Input, Self::TurnDone, Self::TurnError];

    fn slug(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Input => "input",
            Self::TurnDone => "turn-done",
            Self::TurnError => "turn-error",
        }
    }

    fn is_attention(self) -> bool {
        matches!(self, Self::Approval | Self::Input)
    }

    fn enabled_in(self, cfg: &NotificationsConfig) -> bool {
        match self {
            Self::Approval | Self::Input => cfg.prompts,
            Self::TurnDone => cfg.turn_done,
            Self::TurnError => cfg.turn_error,
        }
    }
}

pub(crate) fn should_notify(
    cfg: &NotificationsConfig,
    kind: Kind,
    window_active: bool,
    is_active_session: bool,
) -> bool {
    if !cfg.enabled || !kind.enabled_in(cfg) {
        return false;
    }
    if kind.is_attention() {
        !window_active || !is_active_session
    } else {
        !window_active && is_active_session
    }
}

#[derive(Default)]
pub(crate) struct Throttle {
    last_sent: HashMap<(Kind, String), Instant>,
}

impl Throttle {
    const WINDOW: Duration = Duration::from_secs(1);

    pub(crate) fn allow_at(&mut self, kind: Kind, key: &str, now: Instant) -> bool {
        self.last_sent
            .retain(|_, &mut at| now.saturating_duration_since(at) < Self::WINDOW);
        let entry_key = (kind, key.to_string());
        if self.last_sent.contains_key(&entry_key) {
            return false;
        }
        self.last_sent.insert(entry_key, now);
        true
    }
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Hermes".to_string();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    while out.ends_with(char::is_whitespace) {
        out.pop();
    }
    out.push('…');
    out
}

pub(crate) fn format_copy(kind: Kind, session_label: &str, lang: ResolvedLang) -> (String, String) {
    let title = match kind {
        Kind::Approval => lang.t(
            "Требуется разрешение",
            "Approval needed",
            "Genehmigung erforderlich",
        ),
        Kind::Input => lang.t("Агент ждёт ответа", "Input needed", "Eingabe erforderlich"),
        Kind::TurnDone => lang.t("Ответ готов", "Reply finished", "Antwort fertig"),
        Kind::TurnError => lang.t("Ошибка ответа", "Reply failed", "Antwort fehlgeschlagen"),
    };
    (title.to_string(), truncate_chars(session_label, 80))
}

thread_local! {
    static THROTTLE: RefCell<Throttle> = RefCell::new(Throttle::default());
}

fn session_info(state: &AppState, session_id: &str) -> (String, String) {
    if let Some(sess) = state.live_sessions.get(session_id) {
        let stored_id = if sess.stored_id.is_empty() {
            session_id.to_string()
        } else {
            sess.stored_id.clone()
        };
        let label = if !sess.title.trim().is_empty() {
            sess.title.clone()
        } else {
            state
                .sessions
                .iter()
                .find(|s| s.stored_id == stored_id)
                .map(|s| s.title.clone())
                .unwrap_or_default()
        };
        return (stored_id, label);
    }
    let label = state
        .sessions
        .iter()
        .find(|s| s.stored_id == session_id)
        .map(|s| s.title.clone())
        .unwrap_or_default();
    (session_id.to_string(), label)
}

fn tag(kind: Kind, stored_id: &str) -> String {
    format!("caduceus-{}-{stored_id}", kind.slug())
}

pub(super) fn notify(
    window: &adw::ApplicationWindow,
    state: &AppState,
    kind: Kind,
    session_id: &str,
) {
    let window_active = window.is_active();
    let is_active_session = state.main_session_id.as_deref() == Some(session_id);
    if !should_notify(
        &state.config.notifications,
        kind,
        window_active,
        is_active_session,
    ) {
        return;
    }
    let (stored_id, label) = session_info(state, session_id);
    let allowed = THROTTLE.with(|t| t.borrow_mut().allow_at(kind, &stored_id, Instant::now()));
    if !allowed || cfg!(test) {
        return;
    }
    let Some(app) = window.application() else {
        return;
    };
    if !app.is_registered() {
        return;
    }
    let lang = resolve_lang(&state.config.language);
    let (title, body) = format_copy(kind, &label, lang);
    let notif = gio::Notification::new(&title);
    notif.set_body(Some(&body));
    notif.set_priority(if kind.is_attention() {
        gio::NotificationPriority::High
    } else {
        gio::NotificationPriority::Normal
    });
    notif.set_default_action_and_target_value("app.focus-session", Some(&stored_id.to_variant()));
    app.send_notification(Some(&tag(kind, &stored_id)), &notif);
}

pub(super) fn clear_for_session(window: &adw::ApplicationWindow, stored_id: &str) {
    if cfg!(test) || stored_id.is_empty() {
        return;
    }
    let Some(app) = window.application() else {
        return;
    };
    if !app.is_registered() {
        return;
    }
    for kind in Kind::ALL {
        app.withdraw_notification(&tag(kind, stored_id));
    }
}

pub(super) fn clear_for_active(window: &adw::ApplicationWindow, state: &AppState) {
    let Some(live_id) = state.main_session_id.as_deref() else {
        return;
    };
    let (stored_id, _) = session_info(state, live_id);
    clear_for_session(window, &stored_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_notify_gates_by_prefs_focus_and_active_session() {
        let mut cfg = NotificationsConfig::default();
        assert!(should_notify(&cfg, Kind::Approval, false, true));
        assert!(should_notify(&cfg, Kind::Approval, true, false));
        assert!(!should_notify(&cfg, Kind::Approval, true, true));

        assert!(should_notify(&cfg, Kind::Input, true, false));
        assert!(!should_notify(&cfg, Kind::Input, true, true));

        assert!(should_notify(&cfg, Kind::TurnDone, false, true));
        assert!(!should_notify(&cfg, Kind::TurnDone, true, true));
        assert!(!should_notify(&cfg, Kind::TurnDone, false, false));

        assert!(should_notify(&cfg, Kind::TurnError, false, true));
        assert!(!should_notify(&cfg, Kind::TurnError, false, false));

        cfg.prompts = false;
        assert!(!should_notify(&cfg, Kind::Approval, false, false));
        assert!(!should_notify(&cfg, Kind::Input, false, false));
        assert!(should_notify(&cfg, Kind::TurnDone, false, true));

        cfg.turn_done = false;
        assert!(!should_notify(&cfg, Kind::TurnDone, false, true));
        assert!(should_notify(&cfg, Kind::TurnError, false, true));

        cfg.enabled = false;
        assert!(!should_notify(&cfg, Kind::TurnError, false, true));
    }

    #[test]
    fn throttle_dedupes_within_window_and_expires() {
        let mut throttle = Throttle::default();
        let t0 = Instant::now();
        assert!(throttle.allow_at(Kind::Approval, "s1", t0));
        assert!(!throttle.allow_at(Kind::Approval, "s1", t0 + Duration::from_millis(500)));
        assert!(throttle.allow_at(Kind::Input, "s1", t0 + Duration::from_millis(500)));
        assert!(throttle.allow_at(Kind::Approval, "s2", t0 + Duration::from_millis(500)));
        assert!(throttle.allow_at(Kind::Approval, "s1", t0 + Duration::from_millis(1100)));
    }

    #[test]
    fn format_copy_localizes_and_truncates_utf8_safely() {
        for lang in [ResolvedLang::Ru, ResolvedLang::En, ResolvedLang::De] {
            for kind in Kind::ALL {
                let (title, body) = format_copy(kind, "", lang);
                assert!(!title.is_empty());
                assert_eq!(body, "Hermes");
            }
        }
        let long_ru = "Проверка длинного заголовка чата ".repeat(5);
        let (_, body) = format_copy(Kind::TurnDone, &long_ru, ResolvedLang::Ru);
        assert!(body.chars().count() <= 80);
        assert!(body.ends_with('…'));
    }
}
