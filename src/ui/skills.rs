use crate::state::{AppState, UiCommand};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

pub fn open_skills_manager(
    _parent: &adw::ApplicationWindow,
    _state: Rc<RefCell<AppState>>,
    _ui_tx: async_channel::Sender<UiCommand>,
) {
}

pub fn notify_skills_updated() {}
pub fn notify_search_updated() {}
