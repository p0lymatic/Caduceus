use crate::state::AppState;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct PointerOverlay {
    window: gtk4::Window,
}

impl PointerOverlay {
    pub fn new(app: &adw::Application, _state: Rc<RefCell<AppState>>) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .decorated(false)
            .build();
        Self { window }
    }

    pub fn window(&self) -> &gtk4::Window {
        &self.window
    }
}
