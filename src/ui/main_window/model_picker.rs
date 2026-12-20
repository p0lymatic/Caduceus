mod presets;
use super::{
    first_submit::{self, DraftModel, DraftModelMode},
    *,
};
use crate::config::models::{Library, Scope};
use crate::{
    desktop_api::{
        model_picker::{selectable, Fence, PickError, Receipt},
        Api,
    },
    i18n::ResolvedLang as Lang,
    protocol::model_picker::Choice,
    state::ModelCatalogue,
};
use std::cell::Cell;

#[derive(Clone)]
struct Owner {
    api: Api,
    instance: String,
    live: String,
    stored: String,
}

impl Owner {
    fn same(&self, other: &Self) -> bool {
        self.instance == other.instance
            && self.live == other.live
            && self.stored == other.stored
            && self.api.profile == other.api.profile
            && self.api.same_connection(&other.api)
    }
}

#[derive(Clone)]
struct Attempt {
    serial: u64,
    owner: Owner,
    choice: Choice,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Offline,
    Unavailable,
    ReadOnly,
    Busy,
    Pending,
    Choose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkNotice {
    Connecting,
    Disconnected,
    OtherBackend,
    Unknown,
}

impl LinkNotice {
    fn text(self, l: Lang) -> &'static str {
        match self {
            Self::Connecting => l.t(
                "Подключаемся к Hermes. Выбор модели пока недоступен.",
                "Connecting to Hermes. Model selection is not available yet.",
                "Verbindung zu Hermes wird aufgebaut. Die Modellwahl ist noch nicht verfügbar.",
            ),
            Self::Disconnected => l.t(
                "Нет соединения с Hermes. Проверьте Настройки → Подключение.",
                "No connection to Hermes. Check Settings → Connection.",
                "Keine Verbindung zu Hermes. Prüfe Einstellungen → Verbindung.",
            ),
            Self::OtherBackend => l.t(
                "Этот каталог моделей относится к Hermes.",
                "This model catalogue is for Hermes.",
                "Dieser Modellkatalog ist für Hermes.",
            ),
            Self::Unknown => l.t(
                "Выбор модели пока недоступен на этом подключении.",
                "Model selection is not available on this connection yet.",
                "Die Modellwahl ist für diese Verbindung noch nicht verfügbar.",
            ),
        }
    }
}

fn model_link_notice(
    configured: Option<AgentKind>,
    status: &ConnectionStatus,
    mode: Mode,
) -> Option<LinkNotice> {
    match (configured, status) {
        (Some(AgentKind::OpenClaw | AgentKind::Acp), _) => Some(LinkNotice::OtherBackend),
        (Some(AgentKind::Hermes), ConnectionStatus::Connecting) => Some(LinkNotice::Connecting),
        (Some(AgentKind::Hermes), ConnectionStatus::Disconnected | ConnectionStatus::Error(_)) => {
            Some(LinkNotice::Disconnected)
        }
        _ if matches!(mode, Mode::Offline | Mode::Unavailable) => Some(LinkNotice::Unknown),
        _ => None,
    }
}

#[derive(PartialEq, Eq)]
struct RenderKey {
    lang: Lang,
    query: String,
    selected: Choice,
    draft: Option<DraftModel>,
    catalogue: ModelCatalogue,
    scope: Scope,
    library: std::sync::Arc<Library>,
    mode: Mode,
    serial: u64,
    error: Option<PickError>,
    collapsed: Vec<String>,
}

// These tokens must all match the same displayed pair. A provider can
// satisfy some of them for every one of its rows; the remainder is checked
// against each model separately, without splitting model-ID punctuation.
fn terms_missing_from_provider<'a>(terms: &[&'a str], slug: &str, name: &str) -> Vec<&'a str> {
    let slug = slug.to_lowercase();
    let name = name.to_lowercase();
    terms
        .iter()
        .copied()
        .filter(|term| !slug.contains(*term) && !name.contains(*term))
        .collect()
}

fn model_contains_terms(model: &str, terms: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let model = model.to_lowercase();
    terms.iter().all(|term| model.contains(*term))
}

enum RowAction {
    Draft(u64, Option<Choice>),
    Live(u64, Choice),
}

type Rows = Vec<(Choice, gtk4::Button)>;
struct View {
    popover: gtk4::Popover,
    search: gtk4::SearchEntry,
    selection: gtk4::Label,
    summary: gtk4::Label,
    list: gtk4::Box,
    rows: RefCell<Rows>,
    providers: RefCell<Vec<(String, gtk4::Button)>>,
    rendered: RefCell<Option<RenderKey>>,
    accepts_clicks: Cell<bool>,
}

#[derive(Default)]
pub(super) struct Picker {
    owner: RefCell<Option<Owner>>,
    pending: RefCell<Option<Attempt>>,
    serial: Cell<u64>,
    error: Cell<Option<PickError>>,
    view: RefCell<Option<Rc<View>>>,
}

impl Picker {
    pub fn bind(&self, mw: &MainWindow) {
        mw.load_model_presets();
        let inner = Rc::downgrade(&mw.inner);
        let win = mw.window.downgrade();
        mw.inner.page_stack.connect_visible_child_notify(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) {
                MainWindow { inner, window }.refresh_model_selector();
            }
        });
    }

    fn next(&self) -> u64 {
        let n = self
            .serial
            .get()
            .checked_add(1)
            .expect("model picker serial exhausted");
        self.serial.set(n);
        n
    }
}

impl MainWindow {
    pub(super) fn model_preset(&self, choice: &Choice) -> Option<crate::config::models::Preset> {
        let st = self.state().borrow();
        st.model_presets
            .get(&Scope::new(&st.config), &choice.provider, &choice.model)
            .filter(|p| p.settings().next().is_some())
            .cloned()
    }

    fn model_owner(&self) -> Option<Owner> {
        if self.inner.opening.get().is_some()
            || self.inner.page_stack.visible_child_name().as_deref() != Some("chat")
        {
            return None;
        }
        let st = self.state().borrow();
        if st.connection != ConnectionStatus::Connected {
            return None;
        }
        let active = st.config.active_instance();
        if active.kind != AgentKind::Hermes {
            return None;
        }
        let profile = if active.profile.is_empty() {
            "default"
        } else {
            active.profile.as_str()
        };
        let api = st
            .desktop_api
            .as_ref()
            .filter(|a| a.is_active() && a.profile == profile)?;
        let live = st.main_session_id.as_ref()?;
        let session = st.live_sessions.get(live)?;
        if session.live_id != *live
            || session.stored_id != *live
            || !crate::desktop_api::saved_history::valid_id(live)
            || session.stream_loss.is_some()
            || session
                .model_connection
                .as_ref()
                .is_none_or(|proof| !proof.matches(api))
            || session.info["desktop_protocol"] != "hermes-gateway-v1"
            || session.info["profile_name"].as_str() != Some(profile)
            || !matches!(
                session.info["source"].as_str(),
                Some("cli" | "tui" | "gui" | "desktop" | "local")
            )
        {
            return None;
        }
        Some(Owner {
            api: api.clone(),
            instance: st.config.hermes.active_instance_id.clone(),
            live: live.clone(),
            stored: session.stored_id.clone(),
        })
    }

    fn sync_model_owner(&self) -> Option<Owner> {
        let picker = &self.inner.model_picker;
        let owner = self.model_owner();
        let same = match (&*picker.owner.borrow(), &owner) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same(b),
            _ => false,
        };
        if !same {
            picker.next();
            picker.owner.replace(owner.clone());
            picker.pending.take();
            picker.error.set(None);
        }
        owner
    }

    pub(in crate::ui) fn has_local_model_pick(&self, id: &str) -> bool {
        self.inner
            .model_picker
            .pending
            .borrow()
            .as_ref()
            .is_some_and(|p| p.owner.live == id)
    }

    pub(super) fn model_pick_pending(&self) -> bool {
        self.inner.model_picker.pending.borrow().is_some()
    }

    pub(super) fn refresh_model_picker(&self) {
        let owner = self.sync_model_owner();
        let picker = &self.inner.model_picker;
        let Some(view) = picker.view.borrow().clone() else {
            return;
        };
        let draft = self.draft_model();
        let (lang, selected, catalogue, mode, readout, link_notice) = {
            let st = self.state().borrow();
            let lang = resolve_lang(&st.config.language);
            let (provider, model) = st.chat_model();
            let selected = Choice {
                provider: provider.into(),
                model: model.into(),
            };
            let active = st.config.active_instance();
            let profile = if active.profile.is_empty() {
                "default"
            } else {
                active.profile.as_str()
            };
            let mode = if st.connection != ConnectionStatus::Connected {
                Mode::Offline
            } else if active.kind != AgentKind::Hermes
                || st
                    .desktop_api
                    .as_ref()
                    .is_none_or(|api| !api.is_active() || api.profile != profile)
            {
                Mode::Unavailable
            } else if picker.pending.borrow().is_some() {
                Mode::Pending
            } else if owner.is_none() {
                Mode::ReadOnly
            } else if self.is_current_generating() {
                Mode::Busy
            } else {
                Mode::Choose
            };
            let selected = match &draft {
                Some(draft) => draft.choice.clone().unwrap_or_default(),
                None => selected,
            };
            // A confirmed chat pair belongs to this exact configured
            // route and socket. The existing row checkmark still uses its
            // own projection; the readout never uses the catalogue fallback.
            let confirmed = owner.as_ref().is_some_and(|o| {
                o.api.is_first_route(
                    &DraftOwner::from_config(&st.config),
                    &active.ws_url,
                    &active.auth_token,
                )
            });
            let readout = selection_readout(
                lang,
                draft.as_ref(),
                st.main_session_id.is_some(),
                confirmed.then_some(&selected),
            );
            let configured = st
                .config
                .hermes
                .instances
                .iter()
                .find(|instance| instance.id == st.config.hermes.active_instance_id)
                .map(|instance| instance.kind);
            let link_notice = model_link_notice(configured, &st.connection, mode);
            (
                lang,
                selected,
                st.model_catalogue.clone(),
                mode,
                readout,
                link_notice,
            )
        };
        update_selection_readout(&view.selection, readout.as_deref());
        let query = view.search.text().trim().to_lowercase();
        let key = RenderKey {
            lang,
            query,
            selected,
            draft,
            catalogue,
            library: self.state().borrow().model_presets.clone(),
            scope: Scope::new(&self.state().borrow().config),
            mode,
            serial: picker.serial.get(),
            error: picker.error.get(),
            collapsed: self
                .state()
                .borrow()
                .config
                .appearance
                .collapsed_providers
                .clone(),
        };
        // Changing the explanation alone should leave mounted rows and
        // their focus alone (e.g. Connecting -> Disconnected is still Offline).
        let summary = model_summary(&key, link_notice);
        let text = summary.unwrap_or_default();
        if view.summary.label().as_str() != text {
            view.summary.set_label(text);
        }
        view.summary.set_visible(summary.is_some());
        if view.rendered.borrow().as_ref() == Some(&key) {
            return;
        }
        self.render_model_picker(&view, &key);
        view.rendered.replace(Some(key));
    }

    pub(super) fn close_model_popover(&self) -> bool {
        let view = self.inner.model_picker.view.borrow().clone();
        let Some(view) = view else { return false };
        view.accepts_clicks.set(false);
        if !view.popover.is_visible() || !view.popover.is_mapped() {
            self.inner.model_picker.view.take();
            if view.popover.parent().is_some() {
                view.popover.unparent();
            }
            return false;
        }
        if gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.is_ancestor(&view.popover))
            && !self.inner.input_view.grab_focus()
        {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
        }
        view.popover.popdown();
        true
    }

    pub(super) fn open_model_popover(&self, anchor: &gtk4::Button) {
        if self.close_model_popover() || !anchor.is_mapped() {
            return;
        }
        self.retire_chat_outline(true);
        self.load_model_presets();
        let l = self.lang();
        let popover = gtk4::Popover::new();
        popover.add_css_class("model-picker");
        popover.set_parent(anchor);
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(7)
            .margin_top(7)
            .margin_bottom(7)
            .margin_start(7)
            .margin_end(7)
            .width_request(276)
            .build();
        let search = gtk4::SearchEntry::builder()
            .placeholder_text(l.t("Найти модель", "Search models", "Modelle suchen"))
            .build();
        search.add_css_class("model-picker-search");
        content.append(&search);
        let selection = gtk4::Label::builder()
            .css_classes(["caption", "model-picker-selection"])
            .use_markup(false)
            .xalign(0.)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(32)
            .visible(false)
            .build();
        content.append(&selection);
        let summary = note("");
        summary.add_css_class("model-picker-status");
        summary.set_visible(false);
        content.append(&summary);
        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .max_content_height(260)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        content.append(&scroll);
        popover.set_child(Some(&content));
        let view = Rc::new(View {
            popover: popover.clone(),
            search: search.clone(),
            selection,
            summary,
            list,
            rows: Default::default(),
            providers: Default::default(),
            rendered: Default::default(),
            accepts_clicks: Cell::new(true),
        });
        self.inner.model_picker.view.replace(Some(view.clone()));
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        search.connect_search_changed(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                MainWindow { inner, window }.refresh_model_picker();
            }
        });
        let inner = Rc::downgrade(&self.inner);
        let window = self.window.downgrade();
        search.connect_stop_search(move |_| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), window.upgrade()) {
                MainWindow { inner, window }.close_model_popover();
            }
        });
        let ws = Rc::downgrade(&view);
        let key = gtk4::EventControllerKey::new();
        key.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Down
                && ws.upgrade().is_some_and(|v| {
                    v.rows
                        .borrow()
                        .iter()
                        .find(|(_, w)| w.is_sensitive())
                        .is_some_and(|(_, w)| w.grab_focus())
                        || v.list
                            .first_child()
                            .filter(|w| w.has_css_class("model-picker-default") && w.is_sensitive())
                            .is_some_and(|w| w.grab_focus())
                })
            {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        search.add_controller(key);
        let inner = Rc::downgrade(&self.inner);
        popover.connect_closed(move |pop| {
            if let Some(inner) = inner.upgrade() {
                if inner
                    .model_picker
                    .view
                    .borrow()
                    .as_ref()
                    .is_some_and(|v| v.popover == *pop)
                {
                    inner.model_picker.view.take();
                }
            }
            if pop.parent().is_some() {
                pop.unparent();
            }
        });
        let weak = Rc::downgrade(&view);
        popover.connect_map(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = weak
                    .upgrade()
                    .filter(|v| v.accepts_clicks.get() && v.search.is_mapped())
                {
                    view.search.grab_focus();
                }
            });
        });
        self.refresh_model_picker();
        popover.popup();
    }

    fn render_model_picker(&self, v: &View, key: &RenderKey) {
        let l = key.lang;
        let old_focus = gtk4::prelude::GtkWindowExt::focus(&self.window).and_then(|focused| {
            v.rows
                .borrow()
                .iter()
                .find(|(_, row)| {
                    focused == *row.upcast_ref::<gtk4::Widget>() || focused.is_ancestor(row)
                })
                .map(|(choice, _)| choice.clone())
        });
        let old_provider_focus =
            gtk4::prelude::GtkWindowExt::focus(&self.window).and_then(|focused| {
                v.providers
                    .borrow()
                    .iter()
                    .find(|(_, btn)| {
                        focused == *btn.upcast_ref::<gtk4::Widget>() || focused.is_ancestor(btn)
                    })
                    .map(|(slug, _)| slug.clone())
            });
        let focused_default = gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.has_css_class("model-picker-default") && w.is_ancestor(&v.list));
        let focused_editor = gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.has_css_class("model-preset-edit") && w.is_ancestor(&v.list));
        if old_focus.is_some() || old_provider_focus.is_some() || focused_default || focused_editor
        {
            // Keep a lasting GTK focus target before removing a focused row.
            if !v.search.grab_focus() {
                gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
            }
        }
        v.rows.borrow_mut().clear();
        v.providers.borrow_mut().clear();
        while let Some(w) = v.list.first_child() {
            v.list.remove(&w);
        }
        v.search
            .set_placeholder_text(Some(l.t("Найти модель", "Search models", "Modelle suchen")));
        if let Some(draft) = &key.draft {
            v.list.append(&self.model_default_row(l, draft));
        }
        let inventory = match &key.catalogue {
            ModelCatalogue::Loading => {
                if !matches!(key.mode, Mode::Offline | Mode::Unavailable) {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 7);
                    let spinner = gtk4::Spinner::new();
                    spinner.start();
                    row.append(&spinner);
                    row.append(&note(l.t(
                        "Загружаю модели…",
                        "Loading models…",
                        "Modelle werden geladen…",
                    )));
                    v.list.append(&row);
                }
                return;
            }
            ModelCatalogue::Failed => {
                v.list.append(&note(l.t(
                    "Не удалось загрузить каталог моделей.",
                    "Could not load the model catalogue.",
                    "Der Modellkatalog konnte nicht geladen werden.",
                )));
                return;
            }
            ModelCatalogue::Ready(catalogue) => catalogue,
        };
        let terms: Vec<_> = key.query.split_whitespace().collect();
        let mut displayed = 0;
        let mut total = 0;
        let mut matches = 0;
        let mut capped = false;
        let mut pinned_heading = false;
        let mut group = |pins: bool,
                         provider: &str,
                         name: &str,
                         authenticated: Option<bool>,
                         models: &[String],
                         unavailable: Option<&HashSet<String>>| {
            let remaining = terms_missing_from_provider(&terms, provider, name);
            if !pins {
                total += models.len();
            }
            let group_models: Vec<&String> = models
                .iter()
                .filter(|model| {
                    let preset = key.library.get(&key.scope, provider, model);
                    if preset.is_some_and(|p| p.pinned) != pins {
                        return false;
                    }
                    model_contains_terms(model, &remaining)
                        || preset.is_some_and(|p| {
                            let alias = p.alias.to_lowercase();
                            let model = model.to_lowercase();
                            remaining
                                .iter()
                                .all(|term| alias.contains(*term) || model.contains(*term))
                        })
                })
                .collect();
            if group_models.is_empty() {
                return;
            }
            matches += group_models.len();
            let collapsible = !pins && !provider.is_empty();
            let is_collapsed =
                collapsible && key.query.is_empty() && key.collapsed.iter().any(|s| s == provider);
            if is_collapsed {
                let btn = self.provider_heading_button(l, provider, name, group_models.len(), true);
                v.list.append(&btn);
                v.providers.borrow_mut().push((provider.to_string(), btn));
                return;
            }
            if displayed == 140 {
                capped = true;
                return;
            }
            if pins {
                if !pinned_heading {
                    pinned_heading = true;
                    let heading = note(l.t("Закреплённые", "Pinned", "Angeheftet"));
                    heading.add_css_class("heading");
                    heading.add_css_class("model-picker-provider");
                    v.list.append(&heading);
                }
            } else if collapsible {
                let btn =
                    self.provider_heading_button(l, provider, name, group_models.len(), false);
                v.list.append(&btn);
                v.providers.borrow_mut().push((provider.to_string(), btn));
            } else {
                let heading = note(name);
                heading.add_css_class("heading");
                heading.add_css_class("model-picker-provider");
                v.list.append(&heading);
            }
            for model in group_models {
                if displayed == 140 {
                    capped = true;
                    break;
                }
                let choice = Choice {
                    provider: provider.into(),
                    model: model.clone(),
                };
                let checked = choice == key.selected;
                let available = if unavailable.is_some_and(|u| u.contains(model)) {
                    Some(false)
                } else {
                    authenticated
                };
                let button = self.model_row(key, &choice, name, checked, available);
                if old_focus.as_ref() == Some(&choice) && button.is_sensitive() {
                    // Restored below, after the row is rooted.
                    button.add_css_class("model-picker-restore-focus");
                }
                let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
                button.set_hexpand(true);
                line.append(&button);
                if selectable(&choice) {
                    line.append(&self.preset_button(key, &choice));
                }
                v.list.append(&line);
                v.rows.borrow_mut().push((choice, button));
                displayed += 1;
            }
        };
        // Pinned entries share the same search, availability and selection
        // checks, but come before the row limit and are not listed twice.
        for pins in [true, false] {
            for pr in &inventory.providers {
                group(
                    pins,
                    &pr.slug,
                    &pr.name,
                    pr.authenticated,
                    &pr.models,
                    Some(&pr.unavailable),
                );
            }
        }
        group(
            false,
            "",
            l.t("Другие модели", "Other models", "Weitere Modelle"),
            None,
            &inventory.ungrouped,
            None,
        );
        if matches == 0 {
            v.list.append(&note(if total == 0 {
                l.t(
                    "В каталоге нет моделей.",
                    "No models in the catalogue.",
                    "Keine Modelle im Katalog.",
                )
            } else {
                l.t(
                    "Модели не найдены.",
                    "No matching models.",
                    "Keine passenden Modelle.",
                )
            }));
        } else if capped {
            v.list.append(&note(l.t(
                "Уточните поиск, чтобы увидеть остальные модели.",
                "Narrow your search to see more models.",
                "Suche eingrenzen, um mehr Modelle zu sehen.",
            )));
        }
        let mut restored = false;
        if let Some((_, btn)) = v
            .rows
            .borrow()
            .iter()
            .find(|(_, b)| b.has_css_class("model-picker-restore-focus"))
        {
            btn.remove_css_class("model-picker-restore-focus");
            restored = btn.grab_focus();
        }
        if !restored {
            if let Some(slug) = old_provider_focus {
                if let Some((_, btn)) = v.providers.borrow().iter().find(|(s, _)| s == &slug) {
                    btn.grab_focus();
                }
            }
        }
    }

    fn provider_heading_button(
        &self,
        l: Lang,
        slug: &str,
        name: &str,
        count: usize,
        collapsed: bool,
    ) -> gtk4::Button {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        row.append(&gtk4::Image::from_icon_name(if collapsed {
            "pan-end-symbolic"
        } else {
            "pan-down-symbolic"
        }));
        let label = gtk4::Label::builder()
            .label(name)
            .xalign(0.0)
            .hexpand(true)
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        row.append(&label);
        if collapsed {
            row.append(
                &gtk4::Label::builder()
                    .label(count.to_string())
                    .css_classes(["caption", "dim-label"])
                    .build(),
            );
        }
        let action = if collapsed {
            l.t("Развернуть", "Expand", "Ausklappen")
        } else {
            l.t("Свернуть", "Collapse", "Einklappen")
        };
        let tip = format!("{name} · {action}");
        let btn = gtk4::Button::builder()
            .css_classes(["flat", "heading", "model-picker-provider"])
            .child(&row)
            .tooltip_text(&tip)
            .build();
        btn.update_property(&[gtk4::accessible::Property::Label(&tip)]);
        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        let slug = slug.to_string();
        btn.connect_clicked(move |button| {
            let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) else {
                return;
            };
            let current = inner.model_picker.view.borrow().as_ref().is_some_and(|v| {
                v.accepts_clicks.get() && v.popover.is_visible() && button.is_ancestor(&v.list)
            });
            if !current || !button.is_mapped() {
                return;
            }
            let mw = MainWindow { inner, window };
            let save_err = {
                let mut st = mw.state().borrow_mut();
                crate::config::toggle_collapsed_provider(
                    &mut st.config.appearance.collapsed_providers,
                    &slug,
                );
                st.config.save().err()
            };
            if let Some(err) = save_err {
                tracing::warn!("Failed to save collapsed providers: {err}");
            }
            mw.refresh_model_picker();
        });
        btn
    }

    fn model_row(
        &self,
        key: &RenderKey,
        choice: &Choice,
        provider: &str,
        selected: bool,
        available: Option<bool>,
    ) -> gtk4::Button {
        let preset = key.library.get(&key.scope, &choice.provider, &choice.model);
        let alias = preset.map(|p| p.alias.as_str()).filter(|s| !s.is_empty());
        let text = gtk4::Label::builder()
            .label(alias.unwrap_or(&choice.model))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        labels.append(&text);
        if let Some(p) = preset {
            let mut fields = Vec::new();
            if p.pinned {
                fields.push(provider);
            }
            if alias.is_some() {
                fields.push(&choice.model);
            }
            fields.extend(p.settings().map(|(_, value)| value));
            if !fields.is_empty() {
                let detail = gtk4::Label::builder()
                    .label(fields.join(" · "))
                    .xalign(0.)
                    .css_classes(["caption", "dim-label"])
                    .single_line_mode(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                    .build();
                labels.append(&detail);
            }
        }
        row.append(&labels);
        let l = key.lang;
        let suffix = if selected {
            row.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
            if key.draft.is_some() {
                l.t("выбрана", "selected", "ausgewählt")
            } else {
                l.t("выбрана", "current", "aktuell")
            }
        } else if available == Some(false) {
            row.append(&gtk4::Image::from_icon_name("action-unavailable-symbolic"));
            l.t("недоступна", "unavailable", "nicht verfügbar")
        } else if available.is_none() {
            l.t(
                "подключение не подтверждено",
                "connection not confirmed",
                "Verbindung unbestätigt",
            )
        } else {
            ""
        };
        let button = gtk4::Button::builder()
            .css_classes(["flat", "model-picker-choice"])
            .child(&row)
            .sensitive(
                !selected
                    && available == Some(true)
                    && match &key.draft {
                        Some(draft) => {
                            draft.mode == DraftModelMode::Choose
                                && crate::desktop_api::first_submit::selectable_initial(choice)
                        }
                        None => key.mode == Mode::Choose && selectable(choice),
                    },
            )
            .build();
        if selected {
            button.add_css_class("model-picker-current");
        }
        let mut fallback = format!("{} · {provider}", choice.model);
        if let Some(alias) = alias {
            fallback = format!("{alias} · {fallback}");
        }
        let label = if suffix.is_empty() {
            fallback.clone()
        } else {
            format!("{fallback} · {suffix}")
        };
        button.update_property(&[gtk4::accessible::Property::Label(&label)]);
        button.set_tooltip_text(Some(&label));
        let row = if let Some(draft) = &key.draft {
            RowAction::Draft(draft.serial, Some(choice.clone()))
        } else {
            RowAction::Live(key.serial, choice.clone())
        };
        self.bind_model_row(&button, row);
        button
    }

    fn model_default_row(&self, l: Lang, draft: &DraftModel) -> gtk4::Button {
        let title = first_submit::model_default(l);
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let text = gtk4::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .build();
        row.append(&text);
        if draft.choice.is_none() {
            row.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
        }
        let button = gtk4::Button::builder()
            .css_classes(["flat", "model-picker-choice", "model-picker-default"])
            .child(&row)
            .sensitive(draft.choice.is_some() && draft.mode != DraftModelMode::Pending)
            .build();
        button.update_property(&[gtk4::accessible::Property::Label(title)]);
        self.bind_model_row(&button, RowAction::Draft(draft.serial, None));
        button
    }

    fn bind_model_row(&self, button: &gtk4::Button, action: RowAction) {
        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        button.connect_clicked(move |button| {
            if let (Some(inner), Some(window)) = (inner.upgrade(), win.upgrade()) {
                let current_row = inner.model_picker.view.borrow().as_ref().is_some_and(|v| {
                    v.accepts_clicks.get() && v.popover.is_visible() && button.is_ancestor(&v.list)
                });
                if current_row && button.is_mapped() && button.is_sensitive() {
                    let mw = MainWindow { inner, window };
                    match &action {
                        RowAction::Draft(serial, choice) => {
                            mw.set_draft_model(*serial, choice.clone())
                        }
                        RowAction::Live(serial, choice) => mw.choose_model(choice.clone(), *serial),
                    }
                }
            }
        });
    }

    fn choose_model(&self, choice: Choice, serial: u64) {
        let Some(owner) = self.sync_model_owner() else {
            return;
        };
        let picker = &self.inner.model_picker;
        if picker.serial.get() != serial
            || self.is_current_generating()
            || self.model_pick_pending()
            || !selectable(&choice)
        {
            return;
        }
        let (prior_generation, prior_revision) = {
            let st = self.state().borrow();
            let (p, m) = st.chat_model();
            if p == choice.provider && m == choice.model {
                return;
            }
            let ModelCatalogue::Ready(cat) = &st.model_catalogue else {
                return;
            };
            if !cat.offers(&choice) {
                return;
            }
            let session = &st.live_sessions[&owner.live];
            (
                session.execution_generation,
                session.info["revision"].as_u64(),
            )
        };
        let preset = self.model_preset(&choice);
        let attempt = Attempt {
            serial: picker.next(),
            owner,
            choice,
        };
        picker.pending.replace(Some(attempt.clone()));
        picker.error.set(None);
        self.refresh_model_selector();
        self.update_send_button(false);

        let inner = Rc::downgrade(&self.inner);
        let win = self.window.downgrade();
        glib::spawn_future_local(async move {
            let current = || {
                let mw = MainWindow {
                    inner: inner.upgrade()?,
                    window: win.upgrade()?,
                };
                let owner = mw.sync_model_owner()?;
                let valid = owner.same(&attempt.owner)
                    && mw
                        .inner
                        .model_picker
                        .pending
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| p.serial == attempt.serial);
                valid.then_some(mw)
            };
            if current().is_none() {
                return;
            }
            let first = attempt
                .owner
                .api
                .model_pick_fence(&attempt.owner.live)
                .await;
            let Some(mw) = current() else { return };
            let fence = match first {
                Ok(fence)
                    if mw.can_apply_model_fence(
                        &attempt,
                        fence,
                        prior_generation,
                        prior_revision,
                    ) =>
                {
                    fence
                }
                Ok(_) => {
                    mw.finish_model_pick(&attempt, Err(PickError::Changed));
                    return;
                }
                Err(error) => {
                    mw.finish_model_pick(&attempt, Err(error));
                    return;
                }
            };
            drop(mw);
            let result = attempt
                .owner
                .api
                .pick_model(&attempt.owner.live, fence, &attempt.choice)
                .await;
            let mut preset_error = None;
            if let (Ok(receipt), Some(preset)) = (&result, preset) {
                let current_model = || {
                    current().is_some_and(|mw| {
                        let st = mw.state().borrow();
                        let chat = &st.live_sessions[&attempt.owner.live];
                        !chat.is_generating
                            && chat.execution_generation <= receipt.fence.generation
                            && chat.info["revision"]
                                .as_u64()
                                .is_none_or(|n| n <= receipt.fence.revision)
                    })
                };
                preset_error = attempt
                    .owner
                    .api
                    .apply_model_preset(&attempt.owner.live, &preset, None, current_model)
                    .await
                    .err();
            }
            if let Some(mw) = current() {
                // A preset failure does not undo a confirmed model change.
                mw.finish_model_pick(&attempt, result);
                if preset_error.is_some() && mw.inner.model_picker.error.get().is_none() {
                    mw.inner.model_picker.error.set(Some(PickError::Preset));
                    mw.show_backend_notice(error_text(mw.lang(), PickError::Preset));
                    mw.refresh_model_picker();
                }
            }
        });
    }

    fn can_apply_model_fence(
        &self,
        attempt: &Attempt,
        fence: Fence,
        prior_generation: u64,
        prior_revision: Option<u64>,
    ) -> bool {
        let st = self.state().borrow();
        let session = &st.live_sessions[&attempt.owner.live];
        !session.is_generating
            && session.execution_generation == prior_generation
            && fence.generation == prior_generation
            && session.info["revision"].as_u64() == prior_revision
            && session.info["revision"]
                .as_u64()
                .is_none_or(|n| n <= fence.revision)
    }

    fn finish_model_pick(&self, attempt: &Attempt, reply: Result<Receipt, PickError>) {
        let picker = &self.inner.model_picker;
        let outcome = reply.and_then(|receipt| {
            let mut st = self.state().borrow_mut();
            let Some(s) = st.live_sessions.get_mut(&attempt.owner.live) else {
                return Err(PickError::Changed);
            };
            if s.execution_generation > receipt.fence.generation
                || s.info["revision"]
                    .as_u64()
                    .is_some_and(|n| n > receipt.fence.revision)
            {
                return Err(PickError::Changed);
            }
            s.advance(receipt.fence.generation);
            s.info["revision"] = serde_json::json!(receipt.fence.revision);
            s.info["execution_generation"] = serde_json::json!(receipt.fence.generation);
            s.info["provider"] = serde_json::json!(receipt.choice.provider);
            s.info["model"] = serde_json::json!(receipt.choice.model);
            Ok(())
        });
        picker.pending.take();
        picker.error.set(outcome.err());
        if let Err(error) = outcome {
            if picker.view.borrow().is_none() {
                self.show_backend_notice(error_text(self.lang(), error));
            }
        }
        self.refresh_model_selector();
        self.refresh_status_only();
    }
}

fn selection_readout(
    l: Lang,
    draft: Option<&DraftModel>,
    has_chat: bool,
    confirmed: Option<&Choice>,
) -> Option<String> {
    let pair = |choice: &Choice| format!("{} · {}", choice.provider, choice.model);
    if let Some(draft) = draft {
        let detail = draft
            .choice
            .as_ref()
            .map(pair)
            .unwrap_or_else(|| first_submit::model_default(l).into());
        return Some(detail);
    }
    if !has_chat {
        return None;
    }
    let Some(choice) = confirmed.filter(|c| !c.provider.is_empty() && !c.model.is_empty()) else {
        return Some(
            l.t(
                "Текущая модель не подтверждена",
                "Current model not confirmed",
                "Aktuelles Modell nicht bestätigt",
            )
            .into(),
        );
    };
    let title = l.t("В этом чате", "Current chat", "In diesem Chat");
    Some(format!("{title}: {}", pair(choice)))
}

fn update_selection_readout(label: &gtk4::Label, readout: Option<&str>) {
    if label.text().as_str() == readout.unwrap_or_default() {
        return;
    }
    label.set_label(readout.unwrap_or_default());
    label.set_tooltip_text(readout);
    if let Some(text) = readout {
        label.update_property(&[gtk4::accessible::Property::Label(text)]);
    } else {
        label.reset_property(gtk4::AccessibleProperty::Label);
    }
    label.set_visible(readout.is_some());
}

fn note(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .use_markup(false)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .max_width_chars(40)
        .css_classes(["model-picker-note"])
        .build()
}

fn model_summary(key: &RenderKey, link_notice: Option<LinkNotice>) -> Option<&'static str> {
    let l = key.lang;
    if let Some(notice) = link_notice {
        return Some(notice.text(l));
    }
    if let Some(draft) = &key.draft {
        return Some(match draft.mode {
            DraftModelMode::Choose => l.t(
                "Модель будет выбрана при первой отправке.",
                "The model is applied when you send the first message.",
                "Das Modell wird beim Senden der ersten Nachricht verwendet.",
            ),
            DraftModelMode::Unverified => first_submit::model_unverified(l),
            DraftModelMode::Command if draft.choice.is_some() => first_submit::model_command(l),
            DraftModelMode::Command => l.t(
                "Чат с командой откроется с моделью по умолчанию.",
                "A slash command opens the chat with the default model.",
                "Ein Slash-Befehl öffnet den Chat mit dem Standardmodell.",
            ),
            DraftModelMode::Pending => l.t(
                "Модель закреплена для текущей отправки.",
                "The model choice is locked for this send.",
                "Die Modellauswahl ist für diese Nachricht gesperrt.",
            ),
        });
    }
    key.error
        .map(|err| error_text(l, err))
        .or_else(|| {
            match key.mode {
        Mode::ReadOnly => Some(l.t(
            "Выбор доступен в открытом чате совместимого Hermes.",
            "Switch models in an open chat on a compatible Hermes gateway.",
            "Der Modellwechsel braucht einen offenen Chat auf einem kompatiblen Hermes-Gateway.",
        )),
        Mode::Busy => Some(l.t(
            "После ответа можно сменить модель.", "You can switch models when the response ends.",
            "Nach der Antwort kann das Modell gewechselt werden.",
        )),
        Mode::Pending => Some(pending_text(l)),
        Mode::Offline | Mode::Unavailable | Mode::Choose => None,
    }
        })
}

pub(super) fn pending_text(l: Lang) -> &'static str {
    l.t(
        "Меняю модель этого чата…",
        "Changing this chat’s model…",
        "Modell dieses Chats wird gewechselt…",
    )
}

fn error_text(l: Lang, error: PickError) -> &'static str {
    match error {
        PickError::Read | PickError::Changed => l.t(
            "Не удалось подтвердить состояние чата. Модель не переключена.",
            "Could not verify the chat state. No model switch was confirmed.",
            "Der Chatstatus konnte nicht geprüft werden. Kein Modellwechsel bestätigt.",
        ),
        PickError::Failed => l.t(
            "Hermes не подтвердил переключение модели.",
            "Hermes did not confirm the model switch.",
            "Hermes hat den Modellwechsel nicht bestätigt.",
        ),
        PickError::Deferred => l.t(
            "Hermes отложил выбор. Модель пока не изменилась.",
            "Hermes deferred the choice. The current model has not changed.",
            "Hermes hat die Auswahl verschoben. Das aktuelle Modell bleibt unverändert.",
        ),
        PickError::Preset => l.t(
            "Модель выбрана, но Hermes не подтвердил все настройки пресета.",
            "Model selected, but Hermes did not confirm all preset settings.",
            "Modell gewählt, aber Hermes hat nicht alle Vorgaben bestätigt.",
        ),
        PickError::Confirmation => l.t(
            "Hermes требует отдельного подтверждения. Выберите другую модель или подтвердите смену в совместимом клиенте.",
            "Hermes requires separate confirmation. Pick another model or confirm the change in a compatible client.",
            "Hermes verlangt eine Bestätigung. Wähle ein anderes Modell oder bestätige den Wechsel in einem kompatiblen Client.",
        ),
    }
}

#[cfg(test)]
mod tests;
