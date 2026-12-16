use crate::config::Config;
use crate::state::{BackendEvent, UiCommand};

pub async fn run_backend(
    _config: Config,
    _debug_ws: bool,
    ui_rx: async_channel::Receiver<UiCommand>,
    _ev_tx: async_channel::Sender<BackendEvent>,
) {
    while let Ok(_cmd) = ui_rx.recv().await {}
}
