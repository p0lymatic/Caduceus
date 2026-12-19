//! Optional snapshots on the private GTK display. All data is synthetic.
use gtk4::prelude::*;

pub(super) fn photograph(w: &gtk4::Window, name: &str) {
    let Some(dir) = std::env::var_os("CADUCEUS_QA_SHOTS") else {
        return;
    };
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(w)).snapshot(&snapshot, w.width() as f64, w.height() as f64);
    let node = snapshot.to_node().expect("mapped GTK surface");
    let texture = w.renderer().unwrap().render_texture(&node, None);
    texture
        .save_to_png(std::path::PathBuf::from(dir).join(format!("{name}.png")))
        .unwrap();
}
