use crate::state::{AppState, UiCommand};
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct SpotlightWindow {
    window: gtk4::Window,
}

impl SpotlightWindow {
    pub fn new(
        app: &adw::Application,
        _state: Rc<RefCell<AppState>>,
        _ui_tx: async_channel::Sender<UiCommand>,
    ) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .decorated(false)
            .resizable(false)
            .default_width(760)
            .default_height(620)
            .build();
        Self { window }
    }

    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.window.set_visible(false);
        } else {
            self.window.present();
        }
    }
}
