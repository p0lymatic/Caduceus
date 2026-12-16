use crate::state::{AppState, UiCommand};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

pub fn open_welcome(
    _parent: &adw::ApplicationWindow,
    _state: Rc<RefCell<AppState>>,
    _ui_tx: async_channel::Sender<UiCommand>,
    _on_done: Rc<dyn Fn()>,
) {
}
