use crate::state::{AppState, UiCommand};
use libadwaita as adw;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct MainWindow {
    window: adw::ApplicationWindow,
}

impl MainWindow {
    pub fn new(
        app: &adw::Application,
        _state: Rc<RefCell<AppState>>,
        _ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Caduceus")
            .default_width(1100)
            .default_height(740)
            .build();
        Self { window }
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn set_daemon_mode(&self, daemon: bool) {
        self.window.set_hide_on_close(daemon);
    }
}
