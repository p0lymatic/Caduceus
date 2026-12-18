mod desktop;
pub mod icons;
pub mod main_window;
pub mod markdown;
pub mod overlay;
pub mod preferences;
mod prompts;
pub mod skills;
pub mod spotlight;
pub mod tools;
pub mod welcome;
pub mod widgets;
mod wordmark;

use crate::state::{
    AgentStatus, AppState, BackendEvent, CaptureTarget, ChatMessage, ConnectionStatus, MessageRole,
    SessionState, ToolCallItem, ToolStatus, UiCommand,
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
            let mut st = state.borrow_mut();
            let current = st.main_session_id.as_deref() == Some(&session_id);
            let Some(sess) = st.live_sessions.get_mut(&session_id) else {
                return;
            };
            let mut changed = false;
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
            if let Some(fields) = data.as_object() {
                for (k, v) in fields {
                    if !matches!(k.as_str(), "prompts" | "open_requests") {
                        sess.info[k] = v.clone()
                    }
                }
            }
            let spot = st.spotlight_session_id.as_deref() == Some(&session_id);
            if current {
                if let Some(model) = data["model"].as_str().filter(|s| !s.is_empty()) {
                    st.current_model = model.into()
                }
                if let Some(provider) = data["provider"].as_str().filter(|s| !s.is_empty()) {
                    st.current_provider = provider.into()
                }
                if data.get("tools").is_some() {
                    st.agent_tools = crate::protocol::parse_tools_map(data.get("tools"));
                }
            }
            drop(st);
            if changed && spot {
                spotlight.refresh_response();
            }
            if current {
                if changed {
                    main_win.refresh_chat();
                }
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
            state.borrow_mut().desktop_api = Some(api);
            main_win.refresh_workspace();
        }
        BackendEvent::ConnectionChanged(status) => {
            let connected = matches!(status, ConnectionStatus::Connected);
            {
                let mut st = state.borrow_mut();
                st.connection = status;
                if !connected {
                    // Allow the next healthy connection to auto-open the
                    // most recent session again.
                    st.auto_resume_attempted = false;
                    st.desktop_api = None;
                    st.rosters.clear();
                    for session in st.live_sessions.values_mut() {
                        session.prompts.clear();
                    }
                }
            }
            if !connected {
                main_win.cancel_opening();
            }
            main_win.refresh_connection();
            spotlight.refresh_connection();
            if !connected {
                main_win.refresh_chat();
                spotlight.refresh_response();
            }
            if connected {
                // Slash popup + model/provider menus are fed by Hermes.
                let _ = ui_tx.send_blocking(UiCommand::FetchCommandsCatalog);
                let _ = ui_tx.send_blocking(UiCommand::FetchModels);
            }
        }
        BackendEvent::ConnectionNote(note) => {
            state.borrow_mut().connection_note = note;
            main_win.refresh_connection();
            spotlight.refresh_connection();
        }
        BackendEvent::SessionsLoaded(sessions) => {
            let auto_resume = {
                let mut st = state.borrow_mut();
                st.sessions = sessions;
                if let Some(id) = st.startup_session.take() {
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
            live_id,
            stored_id,
            title,
            for_spotlight,
            execution_generation,
        } => {
            {
                let mut st = state.borrow_mut();
                let mut messages = Vec::new();
                let mut is_generating = false;
                let mut agent_status = AgentStatus::Idle;
                let mut turn_started_at = None;
                let pending = if for_spotlight {
                    st.pending_spotlight_user_msg.take()
                } else {
                    st.pending_main_user_msg.take()
                };
                if let Some(pending_msg) = pending {
                    messages.push(pending_msg);
                    is_generating = true;
                    agent_status = AgentStatus::Thinking;
                    turn_started_at = Some(std::time::Instant::now());
                }
                st.live_sessions.insert(
                    live_id.clone(),
                    SessionState {
                        live_id: live_id.clone(),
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
                            && old.execution_generation > execution_generation
                    })
                {
                    return;
                }
                st.live_sessions.insert(
                    live_id.clone(),
                    SessionState {
                        live_id: live_id.clone(),
                        stored_id,
                        title,
                        execution_generation,
                        messages,
                        agent_status: if running {
                            AgentStatus::Thinking
                        } else {
                            AgentStatus::Idle
                        },
                        is_generating: running,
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
            {
                let mut st = state.borrow_mut();
                st.sessions.retain(|s| s.stored_id != stored_id);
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
            turn_id,
            notice,
        } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    if !crate::transcript::start(sess, turn_id, notice) {
                        return;
                    }
                    sess.is_generating = true;
                    sess.agent_status = AgentStatus::Thinking;
                    if sess.turn_started_at.is_none() {
                        sess.turn_started_at = Some(std::time::Instant::now());
                    }
                    let needs_msg = !matches!(
                        sess.messages.last(),
                        Some(m) if m.role == MessageRole::Assistant && m.is_streaming
                    );
                    if needs_msg {
                        sess.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            role: MessageRole::Assistant,
                            text: String::new(),
                            thinking: String::new(),
                            thinking_duration_s: None,
                            tools: Vec::new(),
                            attachments: Vec::new(),
                            is_streaming: true,
                        });
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_chat();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::MessageDelta { session_id, text } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.is_generating = true;
                    let msg = ensure_streaming_assistant(sess);
                    if let Some(chunk) = text {
                        msg.text.push_str(&chunk);
                    } else if !msg.text.is_empty() && !msg.text.ends_with('\n') {
                        msg.text.push_str("\n\n");
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.update_streaming_delta();
            }
            if is_spot {
                spotlight.queue_stream_update();
            }
        }
        BackendEvent::ReasoningDelta { session_id, text } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.is_generating = true;
                    sess.agent_status = AgentStatus::Thinking;
                    if sess.turn_started_at.is_none() {
                        sess.turn_started_at = Some(std::time::Instant::now());
                    }
                    let msg = ensure_streaming_assistant(sess);
                    msg.thinking.push_str(&text);
                }
                (is_main, is_spot)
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
            text,
            already_streamed,
        } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    let msg = ensure_streaming_assistant(sess);
                    if !already_streamed && !text.is_empty() {
                        if !msg.text.is_empty() && !msg.text.ends_with('\n') {
                            msg.text.push_str("\n\n");
                        }
                        msg.text.push_str(&text);
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.update_streaming_delta();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::ToolGenerating { session_id, name } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.agent_status = AgentStatus::Tool(name);
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_status_only();
            }
            if is_spot {
                spotlight.refresh_status_only();
            }
        }
        BackendEvent::ToolStart {
            session_id,
            tool_id,
            name,
            args_text,
        } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.agent_status = AgentStatus::Tool(name.clone());
                    let msg = ensure_streaming_assistant(sess);
                    msg.tools.push(ToolCallItem {
                        tool_id,
                        name,
                        args_text,
                        result_text: None,
                        status: ToolStatus::Running,
                        duration_s: None,
                    });
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_chat();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::ToolComplete {
            session_id,
            tool_id,
            name,
            result_text,
            is_error,
            duration_s,
        } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    let msg = ensure_streaming_assistant(sess);
                    if let Some(tc) = msg.tools.iter_mut().rev().find(|t| t.tool_id == tool_id) {
                        tc.result_text = Some(result_text);
                        tc.status = if is_error {
                            ToolStatus::Error
                        } else {
                            ToolStatus::Done
                        };
                        tc.duration_s = duration_s;
                    } else {
                        msg.tools.push(ToolCallItem {
                            tool_id,
                            name,
                            args_text: String::new(),
                            result_text: Some(result_text),
                            status: if is_error {
                                ToolStatus::Error
                            } else {
                                ToolStatus::Done
                            },
                            duration_s,
                        });
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_chat();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::StatusUpdate {
            session_id,
            kind: _,
            text,
        } => {
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    if !text.is_empty() {
                        sess.agent_status = AgentStatus::Tool(text);
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_status_only();
            }
            if is_spot {
                spotlight.refresh_status_only();
            }
        }
        BackendEvent::Request(p) => {
            let session_id = p.key.session.clone();
            change_requests(&session_id, state, main_win, spotlight, |sess| {
                sess.request(*p)
            });
        }
        BackendEvent::AnswerResult { key, error } => {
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
                true
            });
        }
        BackendEvent::RequestCancelled {
            session_id,
            request_id,
        } => {
            change_requests(&session_id, state, main_win, spotlight, |sess| {
                let before = sess.prompts.len();
                sess.prompts.retain(|p| {
                    p.key.id != request_id
                        && p.key.rpc.as_ref().and_then(|id| id.as_str())
                            != Some(request_id.as_str())
                });
                sess.prompts.len() != before
            });
        }
        BackendEvent::MessageComplete {
            session_id,
            text,
            status: _,
            error,
        } => {
            let lang = crate::i18n::resolve_lang(&state.borrow().config.language);
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let is_main = st.main_session_id.as_deref() == Some(&session_id);
                let is_spot = st.spotlight_session_id.as_deref() == Some(&session_id);
                if let Some(sess) = st.live_sessions.get_mut(&session_id) {
                    sess.is_generating = false;
                    sess.agent_status = AgentStatus::Idle;
                    if let Some(t0) = sess.turn_started_at.take() {
                        sess.last_turn_duration_s = Some(t0.elapsed().as_secs_f64());
                    }
                    let msg = ensure_streaming_assistant(sess);
                    if msg.text.trim().is_empty() && !text.trim().is_empty() {
                        msg.text = text;
                    }
                    if let Some(err) = error {
                        if !err.is_empty() {
                            if !msg.text.is_empty() {
                                msg.text.push_str("\n\n");
                            }
                            msg.text.push_str(&format!(
                                "**{}:** {err}",
                                crate::i18n::tr(lang, "error_prefix")
                            ));
                        }
                    }
                    msg.is_streaming = false;
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_chat();
            }
            if is_spot {
                spotlight.refresh_response();
            }
        }
        BackendEvent::BackendError {
            session_id,
            message,
        } => {
            let lang = crate::i18n::resolve_lang(&state.borrow().config.language);
            let (is_main, is_spot) = {
                let mut st = state.borrow_mut();
                let target_sid = session_id.or_else(|| st.main_session_id.clone());
                let is_main = target_sid.as_deref() == st.main_session_id.as_deref();
                let is_spot = target_sid.as_deref() == st.spotlight_session_id.as_deref();
                if let Some(sid) = target_sid {
                    if let Some(sess) = st.live_sessions.get_mut(&sid) {
                        sess.is_generating = false;
                        sess.agent_status = AgentStatus::Idle;
                        let msg = ensure_streaming_assistant(sess);
                        if !msg.text.is_empty() {
                            msg.text.push_str("\n\n");
                        }
                        msg.text.push_str(&format!(
                            "**{}:** {message}",
                            crate::i18n::tr(lang, "error_prefix")
                        ));
                        msg.is_streaming = false;
                    }
                }
                (is_main, is_spot)
            };
            if is_main {
                main_win.refresh_chat();
            }
            if is_spot {
                spotlight.refresh_response();
            }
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
        BackendEvent::HermesConfigLoaded(cfg) => {
            state.borrow_mut().hermes_remote_config = cfg;
            preferences::notify_hermes_config_loaded();
        }
        BackendEvent::HermesConfigSaved {
            key: _,
            ok: _,
            message: _,
        } => {}
        BackendEvent::BrandIconsReady => {
            main_win.refresh_connection();
            main_win.refresh_welcome_icons();
        }
        BackendEvent::ModelsLoaded {
            current_model,
            models,
        } => {
            {
                let mut st = state.borrow_mut();
                if !current_model.is_empty() {
                    st.current_model = current_model;
                }
                if !models.is_empty() {
                    st.available_models = models;
                }
            }
            main_win.refresh_model_selector();
        }
        BackendEvent::ProvidersLoaded {
            current_provider,
            current_model,
            providers,
        } => {
            {
                let mut st = state.borrow_mut();
                if !current_provider.is_empty() {
                    st.current_provider = current_provider;
                }
                if !current_model.is_empty() {
                    st.current_model = current_model;
                }
                if !providers.is_empty() {
                    st.available_providers = providers;
                }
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
                    sess.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        role: MessageRole::Assistant,
                        text: message,
                        thinking: String::new(),
                        thinking_duration_s: None,
                        tools: Vec::new(),
                        attachments: Vec::new(),
                        is_streaming: false,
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
    if !change(sess) {
        return;
    }
    let in_chat = st.main_session_id.as_deref() == Some(id);
    let in_spot = st.spotlight_session_id.as_deref() == Some(id);
    drop(st);
    if in_chat {
        main.refresh_chat();
    }
    if in_spot {
        spotlight.refresh_response();
    }
}

fn ensure_streaming_assistant(sess: &mut SessionState) -> &mut ChatMessage {
    let is_last_streaming = matches!(
        sess.messages.last(),
        Some(m) if m.role == MessageRole::Assistant && m.is_streaming
    );
    if !is_last_streaming {
        sess.messages.push(ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            text: String::new(),
            thinking: String::new(),
            thinking_duration_s: None,
            tools: Vec::new(),
            attachments: Vec::new(),
            is_streaming: true,
        });
    }
    sess.messages.last_mut().expect("just pushed")
}
mod artifacts;
