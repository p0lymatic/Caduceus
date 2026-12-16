use crate::config::AgentKind;
use crate::state::BackendEvent;
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use std::path::PathBuf;

pub fn brand_icon_url(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Hermes => {
            "https://cdn.jsdelivr.net/gh/NousResearch/hermes-agent@main/apps/desktop/assets/icon-dark.png"
        }
        AgentKind::OpenClaw => {
            "https://cdn.jsdelivr.net/gh/homarr-labs/dashboard-icons/png/openclaw.png"
        }
        AgentKind::Acp => "https://github.com/agentclientprotocol.png?size=128",
    }
}

pub fn brand_icon_filename(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Hermes => "hermes.png",
        AgentKind::OpenClaw => "openclaw.png",
        AgentKind::Acp => "acp.png",
    }
}

pub fn cache_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".cache")
        .join("caduceus")
        .join("icons")
}

pub fn cached_icon_path(kind: AgentKind) -> PathBuf {
    cache_dir().join(brand_icon_filename(kind))
}

pub fn agent_icon(kind: AgentKind, size: i32) -> gtk4::Image {
    let path = cached_icon_path(kind);
    if path.exists() {
        let file = gio::File::for_path(&path);
        if let Ok(tex) = gdk::Texture::from_file(&file) {
            let img = gtk4::Image::from_paintable(Some(&tex));
            img.set_pixel_size(size);
            img.add_css_class("brand-avatar");
            return img;
        }
    }
    let img = gtk4::Image::from_icon_name("network-server-symbolic");
    img.set_pixel_size(size);
    img
}

pub async fn ensure_brand_icons_cached(ev_tx: async_channel::Sender<BackendEvent>) {
    let dir = cache_dir();
    if let Err(err) = tokio::fs::create_dir_all(&dir).await {
        tracing::warn!("Failed to create icon cache dir: {err}");
        return;
    }

    let mut downloaded_any = false;
    for kind in [AgentKind::Hermes, AgentKind::OpenClaw, AgentKind::Acp] {
        let dest = cached_icon_path(kind);
        if dest.exists() {
            continue;
        }
        let tmp = dir.join(format!("{}.tmp", brand_icon_filename(kind)));
        let url = brand_icon_url(kind);
        let status = tokio::process::Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "10",
                "-o",
                &tmp.to_string_lossy(),
                url,
            ])
            .status()
            .await;

        match status {
            Ok(s) if s.success() => {
                if tokio::fs::rename(&tmp, &dest).await.is_ok() {
                    downloaded_any = true;
                }
            }
            _ => {
                let _ = tokio::fs::remove_file(&tmp).await;
            }
        }
    }

    if downloaded_any {
        let _ = ev_tx.send(BackendEvent::BrandIconsReady).await;
    }
}
