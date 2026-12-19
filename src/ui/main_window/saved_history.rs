//! An explicit inspection of saved conversation text; the live transcript
//! and composer are not populated from these reads.
use super::*;
use crate::{
    desktop_api::{
        saved_history::{self, Error, Role, Snapshot},
        Api,
    },
    i18n::ResolvedLang as Lang,
    state::StreamLoss,
};

#[derive(Clone)]
struct Scope {
    instance: String,
    live: String,
    stored: String,
    loss: StreamLoss,
    api: Option<Api>,
}

impl Scope {
    fn same(&self, other: &Self) -> bool {
        self.instance == other.instance
            && self.live == other.live
            && self.stored == other.stored
            && self.loss == other.loss
            && match (&self.api, &other.api) {
                (Some(a), Some(b)) => a.same_connection(b) && a.profile == b.profile,
                (None, None) => true,
                _ => false,
            }
    }
}

pub(super) struct Strip {
    pub root: gtk4::Box,
    banner: adw::Banner,
    panel: gtk4::Box,
    title: gtk4::Label,
    close: gtk4::Button,
    body: gtk4::Box,
    scope: RefCell<Option<Scope>>,
    serial: std::cell::Cell<u64>,
    loading: std::cell::Cell<bool>,
    rendered_lang: std::cell::Cell<Option<Lang>>,
}

impl Strip {
    pub fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let banner = adw::Banner::builder()
            .use_markup(false)
            .revealed(false)
            .build();
        banner.add_css_class("saved-history-loss");
        root.append(&banner);
        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(5)
            .visible(false)
            .css_classes(["saved-history-preview"])
            .build();
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let title = caption("");
        title.add_css_class("heading");
        title.set_hexpand(true);
        top.append(&title);
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "saved-history-close"])
            .build();
        top.append(&close);
        panel.append(&top);
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .css_classes(["saved-history-content"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .max_content_height(180)
            .propagate_natural_height(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&body)
            .build();
        panel.append(&scroll);
        root.append(&panel);
        Self {
            root,
            banner,
            panel,
            title,
            close,
            body,
            scope: Default::default(),
            serial: Default::default(),
            loading: Default::default(),
            rendered_lang: Default::default(),
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        let inner = Rc::downgrade(&mw.inner);
        let window = mw.window.downgrade();
        self.banner.connect_button_clicked(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                MainWindow { inner, window }.open_saved_snapshot();
            }
        });
        let inner = Rc::downgrade(&mw.inner);
        let window = mw.window.downgrade();
        self.close.connect_clicked(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                let mw = MainWindow { inner, window };
                mw.inner.saved_history.retire(&mw.inner.input_view);
            }
        });
        let inner = Rc::downgrade(&mw.inner);
        let window = mw.window.downgrade();
        mw.inner.page_stack.connect_visible_child_notify(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                MainWindow { inner, window }.refresh_saved_history();
            }
        });
    }

    fn next_serial(&self) -> u64 {
        let n = self
            .serial
            .get()
            .checked_add(1)
            .expect("saved history view serial exhausted");
        self.serial.set(n);
        n
    }

    pub(super) fn preview_visible(&self) -> bool {
        self.panel.is_visible()
    }

    fn contains_focus(&self) -> bool {
        self.root
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|w| w.is_ancestor(&self.root))
    }

    fn clear_body(&self) {
        while let Some(w) = self.body.first_child() {
            self.body.remove(&w);
        }
    }

    fn retire(&self, editor: &gtk4::TextView) {
        self.next_serial();
        self.loading.set(false);
        // GTK must not retain a focus pointer into a disappearing preview
        // or banner action. Do not steal focus from any other control.
        if self.contains_focus() && !editor.grab_focus() {
            if let Some(root) = self.root.root() {
                root.set_focus(None::<&gtk4::Widget>);
            }
        }
        self.panel.set_visible(false);
        self.clear_body();
    }
}

impl MainWindow {
    fn saved_history_scope(&self) -> Option<Scope> {
        if self.inner.opening.get().is_some()
            || self.inner.page_stack.visible_child_name().as_deref() != Some("chat")
        {
            return None;
        }
        let st = self.state().borrow();
        let live = st.main_session_id.as_ref()?;
        let session = st.live_sessions.get(live)?;
        let identity = session.saved_identity.as_ref()?;
        let loss = session.stream_loss?;
        if session.live_id != *live
            || !saved_history::valid_id(&session.stored_id)
            || identity.instance != st.config.hermes.active_instance_id
        {
            return None;
        }
        let active = st.config.active_instance();
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            active.profile.as_str()
        };
        if active.kind != crate::config::AgentKind::Hermes
            || identity.owner.profile() != profile
            || session.info["profile_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .is_some_and(|p| p != profile)
        {
            return None;
        }
        let api = st
            .desktop_api
            .as_ref()
            .filter(|a| a.is_active() && st.connection == ConnectionStatus::Connected);
        if api.is_some_and(|a| a.saved_history_owner().as_ref() != Some(&identity.owner)) {
            return None;
        }
        Some(Scope {
            instance: identity.instance.clone(),
            live: live.clone(),
            stored: session.stored_id.clone(),
            loss,
            api: api.cloned(),
        })
    }

    pub(in crate::ui) fn refresh_saved_history(&self) {
        let strip = &self.inner.saved_history;
        let scope = self.saved_history_scope();
        let changed = match (&*strip.scope.borrow(), &scope) {
            (Some(a), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            strip.scope.replace(scope.clone());
            strip.retire(&self.inner.input_view);
        }
        let l = self.lang();
        let language_changed = strip.rendered_lang.replace(Some(l)) != Some(l);
        if !changed && !language_changed {
            return;
        }
        strip.title.set_label(l.t(
            "Сохранённая история",
            "Saved history",
            "Gespeicherter Verlauf",
        ));
        let close = l.t(
            "Закрыть сохранённую историю",
            "Close saved history",
            "Gespeicherten Verlauf schließen",
        );
        strip.close.set_tooltip_text(Some(close));
        strip
            .close
            .update_property(&[gtk4::accessible::Property::Label(close)]);
        if let Some(scope) = scope {
            let text = if scope.api.is_none() {
                l.t(
                    "Связь с чатом потеряна. Для просмотра истории нужно подключение.",
                    "Live chat disconnected. Reconnect to read saved history.",
                    "Verbindung zum Chat verloren. Zum Lesen erneut verbinden.",
                )
            } else {
                match scope.loss {
                    StreamLoss::Subscription => l.t(
                        "Часть обновлений чата пропущена",
                        "Some live chat updates were missed",
                        "Einige Live-Aktualisierungen fehlen",
                    ),
                    StreamLoss::Connection => l.t(
                        "Чат потерял соединение. Новые сообщения могли не отобразиться.",
                        "Chat connection was lost. Some updates may be missing.",
                        "Die Chat-Verbindung wurde unterbrochen. Aktualisierungen können fehlen.",
                    ),
                }
            };
            strip.banner.set_title(text);
            strip
                .banner
                .set_button_label(scope.api.is_some().then_some(l.t(
                    "Обновить сохранённую историю",
                    "Refresh saved history",
                    "Gespeicherten Verlauf aktualisieren",
                )));
            strip.banner.set_revealed(true);
        } else {
            strip.banner.set_button_label(None);
            strip.banner.set_revealed(false);
        }
    }

    pub(super) fn close_focused_saved_history(&self) -> bool {
        let strip = &self.inner.saved_history;
        if strip.panel.is_visible() && strip.contains_focus() {
            strip.retire(&self.inner.input_view);
            return true;
        }
        false
    }

    fn owns_snapshot(&self, scope: &Scope, ticket: u64) -> bool {
        self.refresh_saved_history();
        let strip = &self.inner.saved_history;
        strip.serial.get() == ticket
            && strip.panel.is_visible()
            && strip
                .scope
                .borrow()
                .as_ref()
                .is_some_and(|active| active.same(scope))
    }

    fn open_saved_snapshot(&self) {
        self.refresh_saved_history();
        let strip = &self.inner.saved_history;
        let Some(scope) = strip.scope.borrow().clone() else {
            return;
        };
        let Some(api) = scope.api.clone() else {
            return;
        };
        if strip.loading.replace(true) {
            return;
        }
        if strip
            .body
            .root()
            .and_then(|r| r.focus())
            .is_some_and(|w| w.is_ancestor(&strip.body))
            && !self.inner.input_view.grab_focus()
        {
            if let Some(root) = strip.body.root() {
                root.set_focus(None::<&gtk4::Widget>);
            }
        }
        let l = self.lang();
        strip.clear_body();
        let message = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let loading = gtk4::Spinner::new();
        loading.start();
        message.append(&loading);
        message.append(&caption(l.t(
            "Загружаю снимок…",
            "Loading saved history…",
            "Gespeicherter Verlauf wird geladen…",
        )));
        strip.body.append(&message);
        let ticket = strip.next_serial();
        self.retire_chat_outline(true);
        strip.panel.set_visible(true);

        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        glib::spawn_future_local(async move {
            let current = || {
                let mw = MainWindow {
                    inner: inner.upgrade()?,
                    window: window.upgrade()?,
                };
                mw.owns_snapshot(&scope, ticket).then_some(mw)
            };
            if current().is_none() {
                return;
            }
            let result = api.read_saved_history(&scope.stored).await;
            let Some(mw) = current() else {
                return;
            };
            let l = mw.lang();
            let strip = &mw.inner.saved_history;
            strip.loading.set(false);
            strip.clear_body();
            match result {
                Ok(snapshot) => paint(&strip.body, snapshot, l),
                Err(error) => strip.body.append(&caption(match error {
                    Error::Owner => l.t(
                        "Hermes не подтвердил точный чат и профиль. История не открыта.",
                        "Hermes did not confirm this exact chat and profile. History was not opened.",
                        "Hermes hat diesen Chat und das Profil nicht bestätigt. Der Verlauf wurde nicht geöffnet.",
                    ),
                    Error::Invalid => l.t(
                        "Не удалось проверить страницу сохранённой истории.",
                        "The saved history page could not be verified.",
                        "Die gespeicherte Verlaufsseite konnte nicht geprüft werden.",
                    ),
                    Error::Read => l.t(
                        "Не удалось загрузить сохранённую историю. Закройте просмотр и попробуйте ещё раз.",
                        "Could not load saved history. Close the preview and try again.",
                        "Der gespeicherte Verlauf konnte nicht geladen werden. Vorschau schließen und erneut versuchen.",
                    ),
                })),
            }
        });
    }
}

fn caption(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .use_markup(false)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .max_width_chars(72)
        .build()
}

fn paint(body: &gtk4::Box, snapshot: Snapshot, l: Lang) {
    let title = caption(l.t(
        "Снимок текста из последних сохранённых строк (до 120). Не восстанавливает поток и не меняет открытый чат.",
        "Text preview from the most recent saved rows (up to 120). It does not reconnect the stream or change the open chat.",
        "Textvorschau der letzten gespeicherten Zeilen (bis zu 120). Sie stellt den Stream nicht wieder her und ändert den Chat nicht.",
    ));
    title.add_css_class("saved-history-explanation");
    body.append(&title);
    if snapshot.excerpts.is_empty() {
        body.append(&caption(l.t(
            "Нет сохранённого текста для просмотра.",
            "No saved conversation text to preview.",
            "Kein gespeicherter Gesprächstext für die Vorschau.",
        )));
        return;
    }
    for msg in snapshot.excerpts {
        let heading = caption(match msg.role {
            Role::User => l.t("Вы", "You", "Du"),
            Role::Assistant => l.t("Ассистент", "Assistant", "Assistent"),
            Role::Notice => l.t("Система", "System", "System"),
        });
        heading.add_css_class("heading");
        let text = caption(&msg.text);
        text.add_css_class("saved-history-excerpt");
        text.set_selectable(true);
        let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        row.add_css_class("saved-history-row");
        row.append(&heading);
        row.append(&text);
        if msg.clipped {
            let note = caption(l.t(
                "Фрагмент сокращён.",
                "Excerpt shortened.",
                "Auszug gekürzt.",
            ));
            note.add_css_class("caption");
            row.append(&note);
        }
        body.append(&row);
    }
}

#[cfg(test)]
mod tests;
