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
    pub banner: adw::Banner,
    scope: RefCell<Option<Scope>>,
    serial: std::cell::Cell<u64>,
    rendered_lang: std::cell::Cell<Option<Lang>>,
    dialog: RefCell<Option<glib::WeakRef<adw::Dialog>>>,
}

impl Strip {
    pub fn new() -> Self {
        let banner = adw::Banner::builder()
            .use_markup(false)
            .revealed(false)
            .build();
        banner.add_css_class("saved-history-loss");
        Self {
            banner,
            scope: Default::default(),
            serial: Default::default(),
            rendered_lang: Default::default(),
            dialog: Default::default(),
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

    fn retire(&self) {
        self.next_serial();
        let old = self.dialog.borrow_mut().take();
        if let Some(old) = old
            .and_then(|w| w.upgrade())
            .filter(|d| d.parent().is_some())
        {
            old.force_close();
        }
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
            strip.retire();
        }
        let l = self.lang();
        let language_changed = strip.rendered_lang.replace(Some(l)) != Some(l);
        if !changed && !language_changed {
            return;
        }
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

    fn owns_snapshot(&self, scope: &Scope, ticket: u64) -> bool {
        self.refresh_saved_history();
        let strip = &self.inner.saved_history;
        strip.serial.get() == ticket
            && strip
                .scope
                .borrow()
                .as_ref()
                .is_some_and(|active| active.same(scope))
            && strip
                .dialog
                .borrow()
                .as_ref()
                .and_then(|w| w.upgrade())
                .is_some_and(|d| {
                    d.parent().is_some() && self.window.visible_dialog().as_ref() == Some(&d)
                })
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
        if strip
            .dialog
            .borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some_and(|d| d.parent().is_some())
        {
            return;
        }

        let l = self.lang();
        let dialog = adw::Dialog::builder()
            .title(l.t(
                "Сохранённая история",
                "Saved history",
                "Gespeicherter Verlauf",
            ))
            .content_width(630)
            .content_height(490)
            .build();
        dialog.add_css_class("saved-history-preview");
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(11)
            .margin_start(16)
            .margin_end(16)
            .margin_top(12)
            .margin_bottom(18)
            .css_classes(["saved-history-content"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&body)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&scroll));
        dialog.set_child(Some(&toolbar));
        let loading = gtk4::Spinner::new();
        loading.start();
        body.append(&loading);
        body.append(&caption(l.t(
            "Загружаю снимок…",
            "Loading saved history…",
            "Gespeicherter Verlauf wird geladen…",
        )));
        let ticket = strip.next_serial();
        strip.dialog.replace(Some(dialog.downgrade()));

        let close_inner = Rc::downgrade(&self.inner);
        dialog.connect_closed(move |_| {
            if let Some(inner) = close_inner.upgrade() {
                if inner.saved_history.serial.get() == ticket {
                    inner.saved_history.next_serial();
                    inner.saved_history.dialog.borrow_mut().take();
                }
            }
        });
        dialog.present(Some(&self.window));

        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        let body = body.downgrade();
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
            let (Some(mw), Some(body)) = (current(), body.upgrade()) else {
                return;
            };
            let l = mw.lang();
            while let Some(w) = body.first_child() {
                body.remove(&w);
            }
            match result {
                Ok(snapshot) => paint(&body, snapshot, l),
                Err(error) => body.append(&caption(match error {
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
                        "Не удалось загрузить сохранённую историю. Закройте окно и попробуйте ещё раз.",
                        "Could not load saved history. Close this window and try again.",
                        "Der gespeicherte Verlauf konnte nicht geladen werden. Fenster schließen und erneut versuchen.",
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
