#[cfg(test)]
mod copy_test;
mod desktop;
pub(crate) mod display_path;
pub(crate) mod genui;
pub mod icons;
pub(crate) mod input_sanitize;
mod keep_above;
mod keep_awake;
pub mod main_window;
pub mod markdown;
mod notifications;
pub mod overlay;
pub mod preferences;
mod prompts;
pub mod skills;
pub mod spotlight;
#[cfg(test)]
mod test_support;
pub mod tools;
pub mod welcome;
pub mod widgets;
mod wordmark;

use crate::state::{
    AgentStatus, AppState, BackendEvent, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    ModelCatalogue, SavedIdentity, SessionState, StreamLoss, UiCommand,
};
use std::cell::RefCell;
use std::rc::Rc;

pub fn handle_backend_event(
    event: BackendEvent,
    state: &Rc<RefCell<AppState>>,
    main_win: &main_window::MainWindow,
    spotlight: &spotlight::SpotlightWindow,
    overlay: &overlay::PointerOverlay,
    ui_tx: &async_channel::Sender<UiCommand>,
) {
    match event {
        BackendEvent::SpotlightStartFailed(message) => spotlight.failed_to_start(&message),
        BackendEvent::ManagementError(message) => main_win.show_error(&message),
        BackendEvent::ResumeFailed {
            selection,
            for_spotlight,
            message,
        } => {
            if for_spotlight || main_win.finish_opening(selection) {
                main_win.show_error(&message);
            }
        }
        BackendEvent::SessionsChanged => main_win.reload_history(),
        BackendEvent::SessionInfo { session_id, data } => {
            let holds_projection = main_win.has_local_model_pick(&session_id);
            let mut st = state.borrow_mut();
            let current = st.main_session_id.as_deref() == Some(&session_id);
            let foreign_profile = current
                && data["profile_name"].as_str().is_some_and(|p| {
                    let active = st.config.active_instance();
                    p != if active.profile.is_empty() {
                        "default"
                    } else {
                        active.profile.as_str()
                    }
                });
            let Some(sess) = st.live_sessions.get_mut(&session_id) else {
                return;
            };
            let canonical = sess.info["desktop_protocol"] == "hermes-gateway-v1"
                || data["desktop_protocol"] == "hermes-gateway-v1";
            if foreign_profile
                || (canonical
                    && data["revision"]
                        .as_u64()
                        .zip(sess.info["revision"].as_u64())
                        .is_some_and(|(new, current)| new < current))
            {
                return;
            }
            let mut changed = false;
            let previous_generation = sess.execution_generation;
            if let Some(n) = data["execution_generation"].as_u64() {
                if n < sess.execution_generation {
                    return;
                }
                changed |= sess.advance(n);
            }
            if let Some(title) = data["title"].as_str() {
                sess.title = title.into()
            }
            changed |= sess.restore_prompts(&data);
            // The canonical owner may publish session.info before replying
            // to our picker. Keep its non-model fences, but let the exact
            // correlated receipt confirm our current projection.
            let keep_model = holds_projection
                || (data["operation"] == "model" && data.get("status").is_some())
                || (canonical
                    && sess.info["revision"].is_u64()
                    && (data["revision"].as_u64().is_none()
                        || data["execution_generation"].as_u64().is_none()));
            if !keep_model
                && data.get("model").is_some()
                && data.get("provider").is_none()
                && data["model"] != sess.info["model"]
            {
                if let Some(info) = sess.info.as_object_mut() {
                    info.remove("provider");
                }
            }
            if let Some(fields) = data.as_object() {
                for (k, v) in fields {
                    if !matches!(k.as_str(), "prompts" | "open_requests")
                        && !(keep_model && matches!(k.as_str(), "model" | "provider"))
                    {
                        sess.info[k] = v.clone()
                    }
                }
            }
            let generation_changed = sess.execution_generation != previous_generation;
            let todos_changed = data
                .get("todo_state")
                .is_some_and(|ts| sess.todos.apply_snapshot(ts, sess.is_generating));
            let spot = st.spotlight_session_id.as_deref() == Some(&session_id);
            if current && data.get("tools").is_some() {
                st.agent_tools = crate::protocol::parse_tools_map(data.get("tools"));
            }
            drop(st);
            if changed && spot {
                spotlight.refresh_response();
            }
            if current {
                if changed || (generation_changed && main_win.has_draft_reuse_rows()) {
                    main_win.refresh_chat();
                } else if todos_changed {
                    main_win.refresh_todos();
                }
                main_win.refresh_saved_history();
                main_win.refresh_model_selector();
                main_win.refresh_status_only();
                if data["operation"] == "compress" {
                    let sid = data["new_session_id"]
                        .as_str()
                        .unwrap_or(&session_id)
                        .to_string();
                    main_win.request_history(&sid);
                }
            }
            if todos_changed {
                main_win.refresh_sessions();
            }
        }
        BackendEvent::Subagent {
            session_id,
            kind,
            data,
        } => {
            state
                .borrow_mut()
                .rosters
                .entry(session_id)
                .or_default()
                .update(&kind, &data);
            main_win.refresh_agents_count();
        }
        BackendEvent::DesktopApi(api) => {
            let replaced = {
                let mut st = state.borrow_mut();
                let replaced = st
                    .desktop_api
                    .as_ref()
                    .is_some_and(|old| !old.same_connection(&api) || old.profile != api.profile);
                if replaced || st.desktop_api.is_none() {
                    st.model_catalogue = ModelCatalogue::Loading;
                    st.hermes_settings = Default::default();
                }
                st.desktop_api = Some(api);
                replaced
            };
            if replaced {
                // Invalidate immediately. Only ConnectionChanged(Connected)
                // confirms the new socket has answered its protocol probe.
                preferences::notify_hermes_config_loaded();
            }
            main_win.sync_inline_viewer();
            main_win.refresh_quick_switch();
            main_win.refresh_first_submit();
            main_win.refresh_model_selector();
            main_win.refresh_status_only();
            main_win.refresh_saved_history();
        }
        BackendEvent::CanonicalGatewayReady(api) => {
            if state
                .borrow()
                .desktop_api
                .as_ref()
                .is_some_and(|active| active.same_connection(&api) && active.profile == api.profile)
            {
                main_win.refresh_model_selector();
                main_win.refresh_status_only();
            }
        }
        BackendEvent::ConnectionChanged(status) => {
            let connected = matches!(status, ConnectionStatus::Connected);
            {
                let mut st = state.borrow_mut();
                let lost_link = !connected && st.connection == ConnectionStatus::Connected;
                st.connection = status;
                if !connected {
                    // Allow the next healthy connection to auto-open the
                    // most recent session again.
                    st.auto_resume_attempted = false;
                    st.desktop_api = None;
                    st.model_catalogue = ModelCatalogue::Loading;
                    st.rosters.clear();
                    st.unread_finished.clear();
                    for session in st.live_sessions.values_mut() {
                        if lost_link && session.saved_identity.is_some() {
                            session.stream_loss = Some(StreamLoss::Connection);
                        }
                        session.prompts.clear();
                        session.todos = Default::default();
                        session.compacting = false;
                        session.lose_turn();
                    }
                }
            }
            preferences::connection_changed(state);
            keep_awake::sync_state(main_win.window(), &state.borrow());
            if !connected {
                main_win.cancel_opening();
            }
            main_win.refresh_connection();
            spotlight.refresh_connection();
            if !connected {
                main_win.refresh_chat();
                main_win.refresh_sessions();
                spotlight.refresh_response();
            }
            if connected {
                // Slash popup + model/provider menus are fed by Hermes.
                let _ = ui_tx.send_blocking(UiCommand::FetchCommandsCatalog);
            }
        }
        BackendEvent::ConnectionNote(note) => {
            state.borrow_mut().connection_note = note;
            main_win.refresh_connection();
            spotlight.refresh_connection();
        }
        BackendEvent::SessionsLoaded(sessions) => {
            main_win.invalidate_sidebar_page();
            let keep_draft = main_win.keeps_local_first_draft();
            let auto_resume = {
                let mut st = state.borrow_mut();
                st.sessions = sessions;
                if keep_draft {
                    // A reconnect/list refresh is not permission to move
                    // away from a retained, possibly already delivered draft.
                    None
                } else if let Some(id) = st.startup_session.take() {
                    st.auto_resume_attempted = true;
                    Some(id)
                } else if st.main_session_id.is_none() && !st.auto_resume_attempted {
                    // Prefer the most recent conversation that actually has
                    // messages; empty sessions (e.g. created by another
                    // client) should not hijack the landing view.
                    let by_started =
                        |a: &&crate::state::SessionSummary, b: &&crate::state::SessionSummary| {
                            a.started_at
                                .partial_cmp(&b.started_at)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        };
                    let latest = st
                        .sessions
                        .iter()
                        .filter(|s| s.message_count > 0)
                        .max_by(by_started)
                        .or_else(|| st.sessions.iter().max_by(by_started))
                        .map(|s| s.stored_id.clone());
                    if latest.is_some() {
                        st.auto_resume_attempted = true;
                    }
                    latest
                } else {
                    None
                }
            };
            main_win.refresh_sessions();
            main_win.reload_history();
            if let Some(stored_id) = auto_resume {
                main_win.request_history(&stored_id);
            }
        }
        BackendEvent::SessionCreated {
            owner,
            live_id,
            stored_id,
            title,
            for_spotlight,
            execution_generation,
        } => {
            {
                if !for_spotlight && main_win.first_submit_pending() {
                    return;
                }
                let mut st = state.borrow_mut();
                let mut messages = Vec::new();
                let mut is_generating = false;
                let mut agent_status = AgentStatus::Idle;
                let mut turn_started_at = None;
                if owner.as_ref().is_some_and(|o| {
                    st.desktop_api.as_ref().is_none_or(|a| {
                        !a.is_active() || !a.same_connection(o) || a.profile != o.profile
                    })
                }) {
                    return;
                }
                let pending = if for_spotlight {
                    st.pending_spotlight_user_msg.take()
                } else {
                    None
                };
                if let Some(pending_msg) = pending {
                    messages.push(pending_msg);
                    is_generating = true;
                    agent_status = AgentStatus::Thinking;
                    turn_started_at = Some(std::time::Instant::now());
                }
                let model_connection = owner.as_ref().and_then(|owner| {
                    st.desktop_api
                        .as_ref()
                        .filter(|api| {
                            api.is_active()
                                && api.same_connection(owner)
                                && api.profile == owner.profile
                        })
                        .map(crate::desktop_api::Api::model_connection_proof)
                });
                st.live_sessions.insert(
                    live_id.clone(),
                    SessionState {
                        live_id: live_id.clone(),
                        model_connection,
                        stored_id,
                        title,
                        execution_generation,
                        messages,
                        agent_status,
                        is_generating,
                        turn_started_at,
                        ..Default::default()
                    },
                );
                if for_spotlight {
                    st.spotlight_session_id = Some(live_id);
                } else {
                    st.main_session_id = Some(live_id);
                }
            }
            if for_spotlight {
                spotlight.refresh_response();
            } else {
                main_win.refresh_sessions();
                main_win.refresh_chat();
            }
        }
        BackendEvent::SessionResumed {
            selection,
            owner,
            live_id,
            stored_id,
            title,
            messages,
            running,
            for_spotlight,
            execution_generation,
        } => {
            // Match the exact foreground request, even if a cached chat has
            // since been picked and no second wire request was necessary.
            if !for_spotlight && !main_win.finish_opening(selection) {
                return;
            }
            {
                let mut st = state.borrow_mut();
                if owner.as_ref().is_some_and(|o| {
                    !st.desktop_api.as_ref().is_some_and(|a| {
                        a.is_active() && a.same_connection(o) && a.profile == o.profile
                    })
                }) {
                    return;
                }
                if execution_generation > 0
                    && st.live_sessions.get(&live_id).is_some_and(|old| {
                        old.stored_id == stored_id
                            && owner.as_ref().is_none_or(|api| {
                                old.model_connection
                                    .as_ref()
                                    .is_some_and(|p| p.matches(api))
                            })
                            && old.execution_generation > execution_generation
                    })
                {
                    return;
                }
                let saved_identity = owner
                    .as_ref()
                    .filter(|_| crate::desktop_api::saved_history::valid_id(&stored_id))
                    .and_then(|a| a.saved_history_owner())
                    .map(|owner| SavedIdentity {
                        owner,
                        instance: st.config.hermes.active_instance_id.clone(),
                    });
                let mut session = SessionState {
                    live_id: live_id.clone(),
                    stored_id,
                    title,
                    execution_generation,
                    saved_identity,
                    model_connection: owner
                        .as_ref()
                        .map(crate::desktop_api::Api::model_connection_proof),
                    messages,
                    ..Default::default()
                };
                session.restore_turn(running);
                if !for_spotlight {
                    st.unread_finished.remove(&session.stored_id);
                }
                st.live_sessions.insert(live_id.clone(), session);
                if for_spotlight {
                    st.spotlight_session_id = Some(live_id);
                } else {
                    st.main_session_id = Some(live_id);
                }
            }
            if for_spotlight {
                spotlight.refresh_response();
            } else {
                main_win.refresh_sessions();
                main_win.refresh_chat();
            }
            keep_awake::sync_state(main_win.window(), &state.borrow());
        }
        BackendEvent::ExecutionGeneration {
            session_id,
            generation,
        } => {
            change_requests(&session_id, state, main_win, spotlight, |sess| {
                sess.advance(generation)
            });
        }
        BackendEvent::SessionTitleUpdated { session_id, title } => {
            {
                let mut st = state.borrow_mut();
                for sess in st.live_sessions.values_mut() {
                    if sess.live_id == session_id || sess.stored_id == session_id {
                        sess.title = title.clone();
                    }
                }
                for row in &mut st.sessions {
                    if row.stored_id == session_id {
                        row.title = title.clone();
                    }
                }
            }
            main_win.refresh_sessions();
            main_win.refresh_status_only();
        }
        BackendEvent::SessionDeleted { stored_id } => {
            // A read already in flight must not resurrect a deleted chat.
            main_win.discard_pending_sidebar_page();
            {
                let mut st = state.borrow_mut();
                st.sessions.retain(|s| s.stored_id != stored_id);
                let inst = st.config.hermes.active_instance_id.clone();
                let mut color_removed = false;
                if let Some(map) = st.config.hermes.session_colors.get_mut(&inst) {
                    color_removed = map.remove(&stored_id).is_some();
                    if map.is_empty() {
                        st.config.hermes.session_colors.remove(&inst);
                    }
                }
                if color_removed {
                    let _ = st.config.save();
                }
                st.unread_finished.remove(&stored_id);
                let removed_live: Vec<String> = st
                    .live_sessions
                    .iter()
                    .filter(|(_, v)| v.stored_id == stored_id)
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in removed_live {
                    st.live_sessions.remove(&k);
                    st.rosters.remove(&k);
                    if st.main_session_id.as_deref() == Some(&k) {
                        st.main_session_id = None;
                    }
                    if st.spotlight_session_id.as_deref() == Some(&k) {
                        st.spotlight_session_id = None;
                    }
                }
            }
            main_win.refresh_sessions();
            main_win.refresh_chat();
            main_win.clear_deleted_draft(&stored_id);
            spotlight.refresh_response();
        }
        BackendEvent::MessageStart {
            session_id,
            turn,
            notice,
        } => {
            change_turn(&session_id, state, main_win, spotlight, |sess| {
                sess.start_turn(turn, notice)
            });
            main_win.refresh_sessions();
        }
        BackendEvent::MessageDelta {
            session_id,
            turn,
            text,
        } => {
            let Some((is_main, is_spot)) = apply_turn(&session_id, state, |sess| {
                if !sess.accept_activity(turn) {
                    return false;
                }
                sess.compacting = false;
                let msg = sess.turn_response();
                if let Some(chunk) = text {
                    msg.text.push_str(&chunk);
                } else if !msg.text.is_empty() && !msg.text.ends_with('\n') {
                    msg.text.push_str("\n\n");
                }
                true
            }) else {
                return;
            };
            if is_main {
                main_win.update_streaming_delta();
            }
            if is_spot {
                spotlight.queue_stream_update();
            }
        }
        BackendEvent::ReasoningDelta {
            session_id,
            turn,
            text,
        } => {
            let Some((is_main, is_spot)) = apply_turn(&session_id, state, |sess| {
                if !sess.accept_activity(turn) {
                    return false;
                }
                if !matches!(sess.agent_status, AgentStatus::Tool(_)) {
                    sess.agent_status = AgentStatus::Thinking;
                }
                sess.turn_response().thinking.push_str(&text);
                true
            }) else {
                return;
            };
            if is_main {
                main_win.update_streaming_reasoning();
            }
            if is_spot {
                spotlight.queue_stream_update();
            }
        }
        BackendEvent::MessageInterim {
            session_id,
            turn,
            text,
            already_streamed,
        } => {
            let Some((is_main, is_spot)) = apply_turn(&session_id, state, |sess| {
                if !sess.accept_activity(turn) {
                    return false;
                }
                sess.compacting = false;
                let msg = sess.turn_response();
                if !already_streamed && !text.is_empty() {
                    if !msg.text.is_empty() && !msg.text.ends_with('\n') {
                        msg.text.push_str("\n\n");
                    }
                    msg.text.push_str(&text);
                }
                true
            }) else {
                return;
            };
            if is_main {
                main_win.update_streaming_delta();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::SessionReplayGap { session_id, order } => {
            // The socket can stay healthy after loss of this one
            // subscription. Do not start a new turn or claim completion.
            change_turn(&session_id, state, main_win, spotlight, |sess| {
                sess.lose_subscription(order)
            });
        }
        BackendEvent::ToolGenerating {
            session_id,
            turn,
            name,
        } => {
            let Some((is_main, is_spot)) = apply_turn(&session_id, state, |sess| {
                if name.is_empty() || !sess.accepts_status(&turn) {
                    return false;
                }
                sess.agent_status = AgentStatus::Tool(name);
                true
            }) else {
                return;
            };
            if is_main {
                main_win.refresh_status_only();
            }
            if is_spot {
                spotlight.refresh_status_only();
            }
        }
        BackendEvent::StatusUpdate {
            session_id,
            turn,
            kind,
            text,
        } => {
            if matches!(
                kind.as_str(),
                "compacting" | "compressing" | "compacted" | "ready"
            ) {
                let outcome = {
                    let mut st = state.borrow_mut();
                    if st.connection != ConnectionStatus::Connected {
                        None
                    } else if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                        let next = sess.apply_compaction_status(&kind);
                        let is_main = st.main_session_id.as_deref() == Some(session_id.as_str());
                        let is_spot =
                            st.spotlight_session_id.as_deref() == Some(session_id.as_str());
                        Some((is_main, is_spot, next))
                    } else {
                        None
                    }
                };
                if let Some((is_main, is_spot, next)) = outcome {
                    if is_main {
                        main_win.refresh_status_only();
                        if next == Some(false) && !text.trim().is_empty() {
                            main_win.show_backend_notice(text.trim());
                        }
                    }
                    if is_spot {
                        spotlight.refresh_status_only();
                    }
                }
                return;
            }
            let Some((is_main, is_spot)) = apply_turn(&session_id, state, |sess| {
                if text.is_empty() || !sess.accepts_status(&turn) {
                    return false;
                }
                sess.agent_status = AgentStatus::Tool(text);
                true
            }) else {
                return;
            };
            if is_main {
                main_win.refresh_status_only();
            }
            if is_spot {
                spotlight.refresh_status_only();
            }
        }
        BackendEvent::Tool {
            session_id,
            turn,
            update,
        } => {
            let tool_id = update.id.clone();
            let raw_name = update.name.clone();
            let raw_args = update.args.clone();
            let raw_receipt = match &update.phase {
                crate::state::ToolPhase::Completed { receipt, .. } => receipt.clone(),
                _ => None,
            };
            change_turn(&session_id, state, main_win, spotlight, |sess| {
                let updated = sess.update_tool(turn, update);
                if updated {
                    let stored = sess
                        .messages
                        .iter()
                        .rev()
                        .flat_map(|m| m.tools.iter().rev())
                        .find(|t| t.tool_id == tool_id);
                    let name = raw_name
                        .as_deref()
                        .or_else(|| stored.map(|t| t.name.as_str()));
                    if name.is_some_and(crate::todos::is_todo_tool_name) {
                        let args_json = raw_args
                            .as_deref()
                            .or_else(|| stored.map(|t| t.args_text.as_str()))
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
                        let result_json = raw_receipt
                            .as_deref()
                            .or_else(|| stored.and_then(|t| t.result_text.as_deref()))
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
                        sess.todos
                            .apply_tool_event(args_json.as_ref(), result_json.as_ref());
                    }
                }
                updated
            });
        }
        BackendEvent::TodoUpdated {
            session_id,
            payload,
        } => {
            let (updated, current) = {
                let mut st = state.borrow_mut();
                if st.connection != ConnectionStatus::Connected {
                    (false, false)
                } else if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    let changed = sess.todos.apply_snapshot(&payload, true);
                    let is_main = st.main_session_id.as_deref() == Some(session_id.as_str());
                    (changed, changed && is_main)
                } else {
                    (false, false)
                }
            };
            if current {
                main_win.refresh_todos();
            }
            if updated {
                main_win.refresh_sessions();
            }
        }
        BackendEvent::Request(p) => {
            let session_id = p.key.session.clone();
            let kind = match p.kind {
                crate::prompts::Kind::Approval { .. } => notifications::Kind::Approval,
                crate::prompts::Kind::Clarify { .. } => notifications::Kind::Input,
            };
            let mut inserted = false;
            change_requests(&session_id, state, main_win, spotlight, |sess| {
                inserted = sess.request(*p);
                inserted
            });
            if inserted {
                main_win.refresh_sessions();
                notifications::notify(main_win.window(), &state.borrow(), kind, &session_id);
            }
        }
        BackendEvent::AnswerResult { key, error } => {
            let mut changed = false;
            change_requests(&key.session, state, main_win, spotlight, |sess| {
                let Some(i) = sess.prompts.iter().position(|p| p.key == key) else {
                    return false;
                };
                if error.is_some() {
                    sess.prompts[i].busy = false;
                    sess.prompts[i].error = error;
                } else {
                    sess.prompts.remove(i);
                }
                changed = true;
                true
            });
            if changed {
                main_win.refresh_sessions();
            }
        }
        BackendEvent::RequestCancelled {
            session_id,
            generation,
            request_id,
        } => {
            let mut changed = false;
            change_requests(&session_id, state, main_win, spotlight, |sess| {
                if generation.is_some_and(|n| n != sess.execution_generation) {
                    return false;
                }
                let before = sess.prompts.len();
                sess.prompts.retain(|p| {
                    p.key.id != request_id
                        && p.key.rpc.as_ref().and_then(|id| id.as_str())
                            != Some(request_id.as_str())
                });
                changed = sess.prompts.len() != before;
                changed
            });
            if changed {
                main_win.refresh_sessions();
            }
        }
        BackendEvent::MessageComplete {
            session_id,
            turn,
            text,
            error,
            error_surface,
        } => {
            let lang = crate::i18n::resolve_lang(&state.borrow().config.language);
            let display_error = error_surface
                .as_ref()
                .map(|s| crate::error_surface::format_error_surface(s, lang))
                .or(error);
            let had_error = display_error.is_some();
            let mut did_finish = false;
            change_turn(&session_id, state, main_win, spotlight, |sess| {
                let finished = sess.finish_turn(
                    turn,
                    text,
                    display_error,
                    crate::i18n::tr(lang, "error_prefix"),
                );
                if finished {
                    sess.todos.clear_stale_active();
                    sess.compacting = false;
                    did_finish = true;
                }
                finished
            });
            if did_finish {
                {
                    let mut st = state.borrow_mut();
                    if st.main_session_id.as_deref() != Some(session_id.as_str()) {
                        let unread_key = st
                            .live_sessions
                            .get(&session_id)
                            .map(|s| {
                                if s.stored_id.is_empty() {
                                    s.live_id.clone()
                                } else {
                                    s.stored_id.clone()
                                }
                            })
                            .unwrap_or_else(|| session_id.clone());
                        st.unread_finished.insert(unread_key);
                    }
                }
                main_win.refresh_sessions();
                let kind = if had_error {
                    notifications::Kind::TurnError
                } else {
                    notifications::Kind::TurnDone
                };
                notifications::notify(main_win.window(), &state.borrow(), kind, &session_id);
            }
        }
        BackendEvent::PromptRejected {
            session_id,
            message,
        } => {
            change_turn(&session_id, state, main_win, spotlight, |sess| {
                sess.reject_optimistic_turn();
                true
            });
            show_backend_error(Some(session_id), &message, state, main_win, spotlight);
        }
        BackendEvent::BackendError {
            session_id,
            message,
            error_surface,
        } => {
            let lang = crate::i18n::resolve_lang(&state.borrow().config.language);
            let display_msg = error_surface
                .as_ref()
                .map(|s| crate::error_surface::format_error_surface(s, lang))
                .unwrap_or(message);
            // Session/auth/management errors are not receipts for the active turn.
            show_backend_error(session_id, &display_msg, state, main_win, spotlight);
        }
        BackendEvent::ScreenshotCaptured { target, attachment } => match target {
            CaptureTarget::MainWindow => {
                main_win.present();
                main_win.add_attachment(attachment);
            }
            CaptureTarget::Spotlight(id) => {
                spotlight.complete_captured_prompt(id, Some(attachment));
            }
        },
        BackendEvent::ScreenshotFailed { target, error } => {
            tracing::warn!("Screenshot failed: {error}");
            match target {
                CaptureTarget::MainWindow => main_win.present(),
                CaptureTarget::Spotlight(id) => spotlight.complete_captured_prompt(id, None),
            }
        }
        BackendEvent::ShowPointer {
            x,
            y,
            label,
            duration_sec,
        } => {
            overlay.show_pointer(x, y, label, duration_sec);
        }
        BackendEvent::ClearPointer => {
            overlay.clear_pointer();
        }
        BackendEvent::ShowGenUi {
            id,
            source,
            surface,
        } => {
            main_win.show_mcp_genui(&id, &source, surface);
        }
        BackendEvent::PatchGenUi { id, patch } => {
            main_win.patch_mcp_genui(id.as_deref(), &patch);
        }
        BackendEvent::CloseGenUi { id } => {
            main_win.close_mcp_genui(id.as_deref());
        }
        BackendEvent::UsageUpdated { session_id, usage } => {
            let is_main = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.context_usage = usage;
                }
                is_main
            };
            if is_main {
                main_win.refresh_usage();
            }
        }
        BackendEvent::SkillsLoaded(cats) => {
            state.borrow_mut().skills = cats;
            skills::notify_skills_updated();
        }
        BackendEvent::SkillsSearchResults(hits) => {
            state.borrow_mut().skill_search_results = hits;
            skills::notify_search_updated();
        }
        BackendEvent::SkillInstalled { name: _, ok: _ } => {
            skills::notify_skills_updated();
        }
        BackendEvent::BrandIconsReady => {
            main_win.refresh_connection();
            main_win.refresh_welcome_icons();
        }
        BackendEvent::ModelCatalogue {
            owner,
            state: catalogue,
        } => {
            {
                let mut st = state.borrow_mut();
                let active = st.config.active_instance();
                let profile = if active.profile.is_empty() {
                    "default"
                } else {
                    active.profile.as_str()
                };
                if active.kind != crate::config::AgentKind::Hermes
                    || !owner.as_ref().is_some_and(|owner| {
                        owner.profile == profile
                            && owner.is_active()
                            && st.desktop_api.as_ref().is_some_and(|api| {
                                api.same_connection(owner) && api.profile == owner.profile
                            })
                    })
                {
                    return;
                }
                if let ModelCatalogue::Ready(value) = &catalogue {
                    st.current_model.clone_from(&value.preferred.model);
                    st.current_provider.clone_from(&value.preferred.provider);
                }
                st.model_catalogue = catalogue;
            }
            main_win.refresh_model_selector();
        }
        BackendEvent::CommandsCatalogLoaded(cmds) => {
            state.borrow_mut().slash_commands = cmds;
            main_win.refresh_slash_popover();
        }
        BackendEvent::SlashOutput { session_id, output } => {
            let is_main = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        role: MessageRole::Assistant,
                        text: output,
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: Vec::new(),
                        is_streaming: false,
                        timestamp: Some(chrono::Utc::now().timestamp() as f64),
                    });
                }
                is_main
            };
            if is_main {
                main_win.refresh_chat();
            }
        }
        BackendEvent::SessionCompressed {
            session_id,
            message,
        } => {
            let is_main = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.compacting = false;
                    sess.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        role: MessageRole::Assistant,
                        text: message,
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: Vec::new(),
                        is_streaming: false,
                        timestamp: Some(chrono::Utc::now().timestamp() as f64),
                    });
                }
                is_main
            };
            if is_main {
                main_win.refresh_chat();
                main_win.refresh_usage();
            }
        }
        BackendEvent::McpServersLoaded(rows) => {
            state.borrow_mut().mcp_servers = rows;
        }
        BackendEvent::McpActionResult { .. } => {}
        BackendEvent::PluginsLoaded(rows) => {
            state.borrow_mut().plugins = rows;
        }
        BackendEvent::ToolsLoaded(tools) => {
            state.borrow_mut().agent_tools = tools;
        }
    }
}

fn change_requests(
    id: &str,
    state: &Rc<RefCell<AppState>>,
    main: &main_window::MainWindow,
    spotlight: &spotlight::SpotlightWindow,
    change: impl FnOnce(&mut SessionState) -> bool,
) {
    let mut st = state.borrow_mut();
    let Some(sess) = st.live_sessions.get_mut(id) else {
        return;
    };
    let previous_generation = sess.execution_generation;
    let changed = change(sess);
    let generation_changed = sess.execution_generation != previous_generation;
    if !changed && !generation_changed {
        return;
    }
    let in_chat = st.main_session_id.as_deref() == Some(id);
    let in_spot = st.spotlight_session_id.as_deref() == Some(id);
    drop(st);
    // Idle turns can advance their execution fence without changing a
    // request/spinner. Retire only mounted local actions on that new fence.
    if in_chat && (changed || (generation_changed && main.has_draft_reuse_rows())) {
        main.refresh_chat();
    }
    if in_spot && changed {
        spotlight.refresh_response();
    }
}

fn apply_turn(
    id: &str,
    state: &Rc<RefCell<AppState>>,
    apply: impl FnOnce(&mut SessionState) -> bool,
) -> Option<(bool, bool)> {
    let mut st = state.borrow_mut();
    // Events are ordered on the backend's one current transport. An
    // instance/profile switch clears the sessions before opening that
    // transport; buffered old events cannot act while it is connecting.
    if st.connection != ConnectionStatus::Connected || !apply(st.live_sessions.get_mut(id)?) {
        return None;
    }
    Some((
        st.main_session_id.as_deref() == Some(id),
        st.spotlight_session_id.as_deref() == Some(id),
    ))
}

fn change_turn(
    id: &str,
    state: &Rc<RefCell<AppState>>,
    main: &main_window::MainWindow,
    spotlight: &spotlight::SpotlightWindow,
    apply: impl FnOnce(&mut SessionState) -> bool,
) {
    if let Some((in_chat, in_spot)) = apply_turn(id, state, apply) {
        if in_chat {
            main.refresh_chat();
        }
        if in_spot {
            spotlight.refresh_response();
        }
        keep_awake::sync_state(main.window(), &state.borrow());
    }
}

fn show_backend_error(
    id: Option<String>,
    message: &str,
    state: &Rc<RefCell<AppState>>,
    main: &main_window::MainWindow,
    spotlight: &spotlight::SpotlightWindow,
) {
    let st = state.borrow();
    if st.connection != ConnectionStatus::Connected {
        return;
    }
    let in_chat = id.is_none() || st.main_session_id.as_ref() == id.as_ref();
    let in_spot = id.is_some() && st.spotlight_session_id.as_ref() == id.as_ref();
    drop(st);
    if in_chat {
        main.show_backend_notice(message);
    }
    if in_spot {
        spotlight.notice(message);
    }
}
mod artifacts;
