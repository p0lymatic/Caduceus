//! A label for the local transcript boundary, not a history pagination control.
use crate::{
    config::AgentKind,
    i18n::ResolvedLang as Lang,
    state::{AppState, SessionState},
};
use gtk4::prelude::*;

pub(super) const CLASS: &str = "loaded-transcript-start";

/// A new chat doesn't need a boundary hint under its first live turn.
/// Reserve the marker for a chat we actually restored for this profile.
pub(super) fn restored(st: &AppState, session: &SessionState) -> bool {
    let Some(identity) = &session.saved_identity else {
        return false;
    };
    let active = st.config.active_instance();
    let profile = if active.profile.is_empty() {
        "default"
    } else {
        &active.profile
    };
    active.kind == AgentKind::Hermes
        && identity.instance == st.config.hermes.active_instance_id
        && identity.owner.profile() == profile
        && st
            .desktop_api
            .as_ref()
            .is_none_or(|api| api.saved_history_owner().as_ref() == Some(&identity.owner))
}

pub(super) fn title(l: Lang) -> &'static str {
    l.t(
        "Начало загруженной ленты",
        "Start of loaded messages",
        "Beginn der geladenen Nachrichten",
    )
}

pub(super) fn marker(l: Lang) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes([CLASS])
        .build();
    let line = || {
        gtk4::Separator::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build()
    };
    let label = gtk4::Label::builder()
        .label(title(l))
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .justify(gtk4::Justification::Center)
        .css_classes(["caption", "dim-label"])
        .build();
    row.append(&line());
    row.append(&label);
    row.append(&line());
    row
}

#[cfg(test)]
mod tests;
