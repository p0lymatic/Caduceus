//! Only a completed hide starts an idle interval. No background timer or
//! backend session is needed until the next prompt is actually submitted.
use super::{adw, SpotlightConfig, SpotlightWindow};
use crate::config::spotlight::{DEFAULT_IDLE_MINUTES, MAX_IDLE_MINUTES};
use crate::i18n::ResolvedLang;
use adw::prelude::*;
use std::time::{Duration, Instant};

pub(super) struct HiddenSession {
    pub(super) id: String,
    pub(super) since: Instant,
}

impl HiddenSession {
    fn expired(&self, current: Option<&str>, minutes: u32, now: Instant) -> bool {
        minutes > 0
            && current == Some(self.id.as_str())
            && now.saturating_duration_since(self.since)
                >= Duration::from_secs(u64::from(minutes) * 60)
    }
}

impl SpotlightWindow {
    fn can_detach_session(&self) -> bool {
        let st = self.inner.state.borrow();
        let session = st
            .spotlight_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id));
        !self.is_generating() && session.is_none_or(|s| s.prompts.is_empty())
    }

    pub(super) fn detach_session(&self) {
        self.inner.state.borrow_mut().spotlight_session_id = None;
        self.inner.history.borrow_mut().reset();
        self.inner.notice.take();
        self.inner.follow.set(true);
        self.inner.expanded_cards.borrow_mut().clear();
    }

    pub(super) fn session_hidden(&self) {
        self.inner.hidden_session.take();
        let st = self.inner.state.borrow();
        let cfg = &st.config.spotlight;
        let remember_input = cfg.remember_input;
        let clear = cfg.clear_on_close;
        let timed = cfg.new_chat_after_minutes > 0;
        drop(st);
        if self.can_detach_session() {
            if clear {
                self.detach_session();
            } else if timed {
                *self.inner.hidden_session.borrow_mut() = self
                    .inner
                    .state
                    .borrow()
                    .spotlight_session_id
                    .clone()
                    .map(|id| HiddenSession {
                        id,
                        since: Instant::now(),
                    });
            }
        }
        if !remember_input {
            self.inner.entry.set_text("");
        }
    }

    pub(super) fn resume_session(&self) {
        let Some(hidden) = self.inner.hidden_session.take() else {
            return;
        };
        let st = self.inner.state.borrow();
        let expired = hidden.expired(
            st.spotlight_session_id.as_deref(),
            st.config.spotlight.new_chat_after_minutes,
            Instant::now(),
        );
        drop(st);
        if expired && self.can_detach_session() {
            self.detach_session();
        }
    }
}

#[derive(Clone)]
pub struct SessionRows {
    mode: adw::ComboRow,
    minutes: adw::SpinRow,
}

impl SessionRows {
    pub fn new(group: &adw::PreferencesGroup, cfg: &SpotlightConfig, l: ResolvedLang) -> Self {
        let labels = gtk4::StringList::new(&[
            l.t(
                "Продолжать текущий чат",
                "Continue current chat",
                "Aktuellen Chat fortsetzen",
            ),
            l.t(
                "Сразу после скрытия",
                "As soon as Spotlight hides",
                "Sofort nach dem Ausblenden",
            ),
            l.t("По таймеру", "After a delay", "Nach einer Wartezeit"),
        ]);
        let selected = if cfg.clear_on_close {
            1
        } else if cfg.new_chat_after_minutes > 0 {
            2
        } else {
            0
        };
        let mode = adw::ComboRow::builder()
            .title(l.t("Новый чат", "New chat", "Neuer Chat"))
            .model(&labels)
            .selected(selected)
            .build();
        let minutes = adw::SpinRow::with_range(1., MAX_IDLE_MINUTES as f64, 1.);
        minutes.set_title(l.t("Пауза, мин", "Delay in minutes", "Wartezeit in Minuten"));
        minutes.set_subtitle(l.t(
            "Таймер идёт, пока Spotlight скрыт. История сохраняется.",
            "Only time spent hidden counts. Your chat stays in history.",
            "Nur die Zeit im Hintergrund zählt. Der Chat bleibt im Verlauf.",
        ));
        minutes.set_value(if cfg.new_chat_after_minutes == 0 {
            DEFAULT_IDLE_MINUTES as f64
        } else {
            cfg.new_chat_after_minutes as f64
        });
        minutes.set_visible(selected == 2);
        let delay = minutes.clone();
        mode.connect_selected_notify(move |row| delay.set_visible(row.selected() == 2));
        group.add(&mode);
        group.add(&minutes);
        Self { mode, minutes }
    }

    pub fn connect_changed(&self, changed: impl Fn(&Self) + Clone + 'static) {
        let minutes = self.minutes.clone();
        let change_mode = changed.clone();
        self.mode.connect_selected_notify(move |mode| {
            change_mode(&Self {
                mode: mode.clone(),
                minutes: minutes.clone(),
            });
        });
        let mode = self.mode.downgrade();
        self.minutes.connect_value_notify(move |minutes| {
            if let Some(mode) = mode.upgrade() {
                changed(&Self {
                    mode,
                    minutes: minutes.clone(),
                });
            }
        });
    }

    pub fn apply(&self, cfg: &mut SpotlightConfig) {
        cfg.clear_on_close = self.mode.selected() == 1;
        cfg.new_chat_after_minutes = if self.mode.selected() == 2 {
            self.minutes.value().round() as u32
        } else {
            0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_hidden_chat_expires_at_the_deadline() {
        let since = Instant::now();
        let hidden = HiddenSession {
            id: "original".into(),
            since,
        };
        let deadline = since + Duration::from_secs(180);
        assert!(!hidden.expired(Some("original"), 3, deadline - Duration::from_millis(1)));
        assert!(hidden.expired(Some("original"), 3, deadline));
        assert!(!hidden.expired(Some("original"), 0, deadline));
        assert!(!hidden.expired(Some("other"), 3, deadline));
        assert!(!hidden.expired(None, 3, deadline));
    }

    #[test]
    fn old_configs_preserve_their_policy_and_minutes_are_bounded() {
        for clear in [true, false] {
            let mut cfg: SpotlightConfig =
                toml::from_str(&format!("clear_on_close = {clear}")).unwrap();
            assert_eq!(cfg.new_chat_after_minutes, DEFAULT_IDLE_MINUTES);
            cfg.normalize();
            assert_eq!(cfg.clear_on_close, clear);
            assert_eq!(
                cfg.new_chat_after_minutes,
                if clear { 0 } else { DEFAULT_IDLE_MINUTES }
            );
            cfg.new_chat_after_minutes = u32::MAX;
            cfg.normalize();
            assert_eq!(cfg.clear_on_close, clear);
            assert_eq!(
                cfg.new_chat_after_minutes,
                if clear { 0 } else { MAX_IDLE_MINUTES }
            );
        }
        let mut explicit_zero: SpotlightConfig =
            toml::from_str("clear_on_close = false\nnew_chat_after_minutes = 0").unwrap();
        explicit_zero.normalize();
        assert!(!explicit_zero.clear_on_close);
        assert_eq!(explicit_zero.new_chat_after_minutes, 0);
    }
}
