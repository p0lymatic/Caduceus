pub mod main_window;
pub mod markdown;
pub mod overlay;
pub mod preferences;
pub mod spotlight;

use crate::state::{AppState, BackendEvent, UiCommand};
use std::cell::RefCell;
use std::rc::Rc;

pub fn handle_backend_event(
    _event: BackendEvent,
    _state: &Rc<RefCell<AppState>>,
    _main_win: &main_window::MainWindow,
    _spotlight: &spotlight::SpotlightWindow,
    _overlay: &overlay::PointerOverlay,
    _ui_tx: &async_channel::Sender<UiCommand>,
) {
}
