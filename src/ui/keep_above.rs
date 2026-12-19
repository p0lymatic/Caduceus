//! Wayland leaves window stacking to the compositor. The bundled GNOME
//! extension observes read-only GTK actions, never raises or focuses a window.
use crate::config::{spotlight::SpotlightConfig, Config};
use crate::i18n::{tr, ResolvedLang};
use gtk4::{gio, glib};
use libadwaita::{self as adw, prelude::*};
use std::path::Path;

const UUID: &str = "caduceus-keep-above@p0lymatic.github.io";
const EXTENSION: &[u8] = include_bytes!(
    "../../integrations/gnome-shell/caduceus-keep-above@p0lymatic.github.io/extension.js"
);
const METADATA: &[u8] = include_bytes!(
    "../../integrations/gnome-shell/caduceus-keep-above@p0lymatic.github.io/metadata.json"
);

pub(super) fn sync(window: &gtk4::Window, cfg: &Config) {
    let Some(app) = window.application() else {
        return;
    };
    for (name, value) in [
        ("spotlight-always-on-top", cfg.spotlight.always_on_top),
        ("overlay-always-on-top", cfg.overlay.always_on_top),
    ] {
        if let Some(action) = app.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_state(&value.to_variant());
        } else {
            let action = gio::SimpleAction::new_stateful(name, None, &value.to_variant());
            action.set_enabled(false);
            app.add_action(&action);
        }
    }
}

fn install_files(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    glib::file_set_contents(dir.join("extension.js"), EXTENSION)?;
    glib::file_set_contents(dir.join("metadata.json"), METADATA)?;
    Ok(())
}

fn install(shell: &gio::Settings) -> Result<(), Box<dyn std::error::Error>> {
    let dir = glib::user_data_dir()
        .join("gnome-shell/extensions")
        .join(UUID);
    install_files(&dir)?;
    // Shell discovers new extensions at login. Preserve all unrelated choices.
    let enabled = shell.strv("enabled-extensions");
    let disabled = shell.strv("disabled-extensions");
    let mut next: Vec<_> = enabled.iter().map(|s| s.as_str()).collect();
    if !next.contains(&UUID) {
        next.push(UUID);
        shell.set_strv("enabled-extensions", next)?;
    }
    if disabled.iter().any(|id| id == UUID) {
        let other: Vec<_> = disabled
            .iter()
            .map(|id| id.as_str())
            .filter(|id| *id != UUID)
            .collect();
        shell.set_strv("disabled-extensions", other)?;
    }
    Ok(())
}

fn shell_settings() -> Option<gio::Settings> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !desktop.split(':').any(|s| s.eq_ignore_ascii_case("GNOME")) {
        return None;
    }
    let schema = gio::SettingsSchemaSource::default()?.lookup("org.gnome.shell", true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

async fn extension_active() -> Option<bool> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let result = bus
        .call_future(
            Some("org.gnome.Shell.Extensions"),
            "/org/gnome/Shell/Extensions",
            "org.gnome.Shell.Extensions",
            "GetExtensionInfo",
            Some(&(UUID,).to_variant()),
            Some(glib::VariantTy::new("(a{sv})").ok()?),
            gio::DBusCallFlags::NONE,
            2500,
        )
        .await
        .ok()?;
    let info = glib::VariantDict::new(Some(&result.child_value(0)));
    Some(info.lookup::<f64>("state").ok()?? == 1.)
}

fn update_setup(
    row: &adw::ActionRow,
    button: &gtk4::Button,
    shell: &gio::Settings,
    l: ResolvedLang,
) {
    let dir = glib::user_data_dir()
        .join("gnome-shell/extensions")
        .join(UUID);
    let installed = std::fs::read(dir.join("extension.js")).is_ok_and(|js| js == EXTENSION)
        && std::fs::read(dir.join("metadata.json")).is_ok_and(|meta| meta == METADATA);
    let enabled = installed
        && shell.strv("enabled-extensions").iter().any(|id| id == UUID)
        && !shell
            .strv("disabled-extensions")
            .iter()
            .any(|id| id == UUID);
    row.set_visible(true);
    button.set_visible(!enabled);
    if !enabled {
        row.set_subtitle(l.t(
            "Установите расширение для обоих окон, затем войдите в сеанс заново.",
            "Install the extension for both windows, then sign out and back in.",
            "Erweiterung für beide Fenster installieren, dann ab- und wieder anmelden.",
        ));
    } else if shell.boolean("disable-user-extensions") {
        row.set_subtitle(l.t(
            "Включите пользовательские расширения в GNOME.",
            "Enable user extensions in GNOME Extensions.",
            "Benutzererweiterungen in GNOME aktivieren.",
        ));
    } else {
        row.set_subtitle(l.t(
            "Выйдите из сеанса и войдите снова, чтобы GNOME загрузил расширение.",
            "Sign out and back in to load the GNOME extension.",
            "Zum Laden der GNOME-Erweiterung ab- und wieder anmelden.",
        ));
        let weak = row.downgrade();
        glib::spawn_future_local(async move {
            if let (Some(active), Some(row)) = (extension_active().await, weak.upgrade()) {
                if active {
                    row.set_visible(false);
                } else {
                    row.set_subtitle(l.t(
                        "Проверьте Caduceus – Keep Above в расширениях GNOME.",
                        "Check Caduceus – Keep Above in GNOME Extensions.",
                        "Caduceus – Keep Above in GNOME-Erweiterungen prüfen.",
                    ));
                }
            }
        });
    }
}

pub(super) fn pin_row(
    group: &adw::PreferencesGroup,
    active: bool,
    l: ResolvedLang,
) -> adw::SwitchRow {
    let pin = adw::SwitchRow::builder()
        .title(l.t("Всегда сверху", "Always on Top", "Immer im Vordergrund"))
        .active(active)
        .build();
    group.add(&pin);
    let Some(shell) = shell_settings() else {
        pin.set_subtitle(l.t(
            "Требуется GNOME Shell",
            "Requires GNOME Shell",
            "GNOME Shell erforderlich",
        ));
        pin.set_sensitive(active);
        return pin;
    };
    let setup = adw::ActionRow::builder()
        .title("Caduceus – Keep Above")
        .visible(false)
        .build();
    let button = gtk4::Button::builder()
        .label(l.t("Настроить", "Set up", "Einrichten"))
        .valign(gtk4::Align::Center)
        .build();
    setup.add_suffix(&button);
    group.add(&setup);
    let row = setup.downgrade();
    let settings = shell.clone();
    button.connect_clicked(move |button| {
        let Some(row) = row.upgrade() else { return };
        match install(&settings) {
            Ok(()) => update_setup(&row, button, &settings, l),
            Err(err) => {
                tracing::warn!("Failed to install GNOME extension: {err}");
                row.set_subtitle(l.t(
                    "Не удалось установить расширение",
                    "Could not install extension",
                    "Installation fehlgeschlagen",
                ));
            }
        }
    });
    let refresh = move |pin: &adw::SwitchRow| {
        if pin.is_active() {
            update_setup(&setup, &button, &shell, l);
        } else {
            setup.set_visible(false);
        }
    };
    refresh(&pin);
    pin.connect_active_notify(refresh);
    pin
}

pub(super) fn spotlight_rows(
    group: &adw::PreferencesGroup,
    cfg: &SpotlightConfig,
    l: ResolvedLang,
) -> (adw::SwitchRow, adw::SwitchRow) {
    let pin = pin_row(group, cfg.always_on_top, l);
    let hide = adw::SwitchRow::builder()
        .title(tr(l, "hide_on_focus_lost"))
        .active(cfg.hide_on_focus_lost)
        .build();
    group.add(&hide);
    pin.bind_property("active", &hide, "visible")
        .sync_create()
        .invert_boolean()
        .build();
    (pin, hide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_extension_installs_with_the_expected_id_and_actions() {
        let dir = std::env::temp_dir()
            .join(uuid::Uuid::new_v4().to_string())
            .join(UUID);
        install_files(&dir).unwrap();
        install_files(&dir).unwrap();
        let metadata: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["uuid"], UUID);
        let source = std::fs::read_to_string(dir.join("extension.js")).unwrap();
        for id in [
            crate::APP_ID,
            "spotlight-always-on-top",
            "overlay-always-on-top",
        ] {
            assert!(source.contains(id));
        }
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}
