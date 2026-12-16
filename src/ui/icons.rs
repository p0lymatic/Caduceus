use crate::config::AgentKind;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

pub const HERMES_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
  <defs>
    <linearGradient id="hg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#fbbf24"/>
      <stop offset="100%" stop-color="#d97706"/>
    </linearGradient>
  </defs>
  <rect x="4" y="4" width="56" height="56" rx="14" fill="#1f2430" stroke="#f59e0b" stroke-opacity="0.45" stroke-width="2"/>
  <line x1="32" y1="13" x2="32" y2="51" stroke="url(#hg)" stroke-width="3.2" stroke-linecap="round"/>
  <circle cx="32" cy="15" r="3.6" fill="url(#hg)"/>
  <path d="M16 22 C22 17, 27 18, 32 22 C37 18, 42 17, 48 22" fill="none" stroke="#f8fafc" stroke-width="2.6" stroke-linecap="round"/>
  <path d="M22 27 C17 32, 45 36, 23 43 C18 45, 39 48, 32 50" fill="none" stroke="#94a3b8" stroke-width="2.4" stroke-linecap="round"/>
  <path d="M42 27 C47 32, 19 36, 41 43 C46 45, 25 48, 32 50" fill="none" stroke="url(#hg)" stroke-width="2.4" stroke-linecap="round"/>
</svg>"##;

pub const OPENCLAW_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
  <defs>
    <linearGradient id="og" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#fb7185"/>
      <stop offset="100%" stop-color="#dc2626"/>
    </linearGradient>
  </defs>
  <rect x="4" y="4" width="56" height="56" rx="14" fill="#1f1b24" stroke="#ef4444" stroke-opacity="0.45" stroke-width="2"/>
  <path d="M32 48 C22 48, 16 40, 17 30 C18 22, 23 16, 28 14 L25 26 L32 29 L32 48 Z" fill="url(#og)"/>
  <path d="M32 48 C42 48, 48 40, 47 30 C46 22, 41 16, 36 14 L39 26 L32 29 L32 48 Z" fill="#f87171"/>
  <circle cx="26" cy="36" r="2.2" fill="#1f1b24"/>
  <circle cx="38" cy="36" r="2.2" fill="#1f1b24"/>
</svg>"##;

pub const ACP_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
  <defs>
    <linearGradient id="ag" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#38bdf8"/>
      <stop offset="100%" stop-color="#0284c7"/>
    </linearGradient>
  </defs>
  <rect x="4" y="4" width="56" height="56" rx="14" fill="#18222d" stroke="#0ea5e9" stroke-opacity="0.45" stroke-width="2"/>
  <line x1="20" y1="22" x2="44" y2="22" stroke="#7dd3fc" stroke-width="2.6" stroke-linecap="round"/>
  <line x1="20" y1="22" x2="32" y2="44" stroke="#7dd3fc" stroke-width="2.6" stroke-linecap="round"/>
  <line x1="44" y1="22" x2="32" y2="44" stroke="#7dd3fc" stroke-width="2.6" stroke-linecap="round"/>
  <circle cx="20" cy="22" r="5" fill="url(#ag)"/>
  <circle cx="44" cy="22" r="5" fill="url(#ag)"/>
  <circle cx="32" cy="44" r="5.5" fill="#f8fafc" stroke="#0284c7" stroke-width="2"/>
</svg>"##;

pub fn svg_image(svg_bytes: &'static [u8], size: i32) -> gtk4::Image {
    let gbytes = glib::Bytes::from_static(svg_bytes);
    if let Ok(tex) = gdk::Texture::from_bytes(&gbytes) {
        let img = gtk4::Image::from_paintable(Some(&tex));
        img.set_pixel_size(size);
        img
    } else {
        let img = gtk4::Image::from_icon_name("network-server-symbolic");
        img.set_pixel_size(size);
        img
    }
}

pub fn agent_icon(kind: AgentKind, size: i32) -> gtk4::Image {
    let bytes = match kind {
        AgentKind::Hermes => HERMES_SVG,
        AgentKind::OpenClaw => OPENCLAW_SVG,
        AgentKind::Acp => ACP_SVG,
    };
    svg_image(bytes, size)
}
