use crate::state::BackendEvent;

pub async fn run_server(_bind: String, _ev_tx: async_channel::Sender<BackendEvent>) {}
