use crate::config::Config;
use std::collections::HashMap;
use std::time::Instant;

mod tool_lifecycle;
pub use tool_lifecycle::{FrameOrder, ToolPhase, ToolTurn, ToolUpdate, TurnStamp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AgentStatus {
    #[default]
    Idle,
    Thinking,
    Tool(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    MainWindow,
    Spotlight(u64),
}

#[derive(Debug, Clone, Default)]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub max_tokens: u64,
    pub percent: u8,
}

#[derive(Debug, Clone)]
pub struct SkillCategory {
    pub category: String,
    pub skills: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SkillSearchHit {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub is_image: bool,
    pub mime: String,
    pub base64_data: String,
    pub raw_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionSummary {
    pub source: String,
    pub model: String,
    pub cwd: String,
    pub pinned: bool,
    pub unread: bool,
    pub running: bool,
    pub archived: bool,
    pub last_active: f64,
    pub parent_id: String,
    pub stored_id: String,
    pub title: String,
    pub preview: String,
    pub started_at: f64,
    pub message_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    Notice(crate::transcript::Notice),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    /// Progress was lost; a finished or interrupted call is not proven.
    Unknown,
    /// The turn ended or a completion/history row arrived, without a verdict.
    Unverified,
    /// Only a narrow failure marker from a legacy payload.
    LegacyError,
    /// The producer explicitly reported success or failure.
    Done,
    Error,
}

/// A presentation grouping boundary, not a persisted id or mutation target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolRunScope {
    Live,
    HistoryAssistant(usize),
    Unbound,
}

#[derive(Debug, Clone)]
pub struct ToolCallItem {
    pub tool_id: String,
    pub run_scope: ToolRunScope,
    pub name: String,
    pub args_text: String,
    pub result_text: Option<String>,
    pub status: ToolStatus,
    pub duration_s: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    pub text: String,
    pub thinking: String,
    pub thinking_duration_s: Option<f64>,
    pub tools: Vec<ToolCallItem>,
    // Mounted messages keep immutable attachment identity across local clones.
    pub attachments: Vec<std::sync::Arc<Attachment>>,
    pub is_streaming: bool,
    pub timestamp: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub enum ModelCatalogue {
    #[default]
    Loading,
    Ready(std::sync::Arc<crate::protocol::model_picker::Catalogue>),
    Failed,
}

impl PartialEq for ModelCatalogue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loading, Self::Loading) | (Self::Failed, Self::Failed) => true,
            (Self::Ready(a), Self::Ready(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for ModelCatalogue {}

#[derive(Debug, Clone)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub category: String,
}

#[derive(Debug, Clone)]
pub struct McpServerRow {
    pub name: String,
    pub transport: String,
    pub url: Option<String>,
    pub command: Option<String>,
    pub enabled: bool,
    pub status: String,
    pub tools_count: usize,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct PluginRow {
    pub name: String,
    pub key: String,
    pub version: String,
    pub enabled: bool,
    pub description: String,
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    FetchSessions,
    CreateSession {
        for_spotlight: bool,
    },
    ResumeSession {
        selection: u64,
        stored_id: String,
        for_spotlight: bool,
        guard: Option<crate::desktop_api::sessions::ResumeGuard>,
    },
    RenameSession {
        session_id: String,
        title: String,
    },
    DeleteSession {
        stored_id: String,
        live_id: Option<String>,
    },
    SubmitPrompt {
        live_session_id: Option<String>,
        for_spotlight: bool,
        text: String,
        attachments: Vec<Attachment>,
    },
    Interrupt {
        live_session_id: String,
        execution_generation: u64,
    },
    Respond(Box<crate::prompts::Reply>),
    CaptureScreenshot {
        target: CaptureTarget,
        max_width: u32,
        jpeg_quality: u8,
    },
    FetchSkills,
    SearchSkills(String),
    InstallSkill(String),
    ReloadSkills,
    FetchModels,
    CompressSession {
        live_session_id: String,
    },
    SteerSession {
        live_session_id: String,
        text: String,
        execution_generation: u64,
    },
    ExecuteSlash {
        live_session_id: Option<String>,
        command: String,
    },
    FetchCommandsCatalog,
    FetchMcpServers,
    TestMcpServer {
        name: String,
    },
    AddMcpServer {
        name: String,
        config: serde_json::Value,
    },
    RemoveMcpServer {
        name: String,
    },
    ReloadMcp,
    FetchPlugins,
    TogglePlugin {
        key: String,
        enable: bool,
    },
    Reconnect(Config),
    UpdateConfig(Config),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenUiSurface {
    Panel,
    Window,
    Dock,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    Subagent {
        session_id: String,
        kind: String,
        data: serde_json::Value,
    },
    DesktopApi(crate::desktop_api::Api),
    CanonicalGatewayReady(crate::desktop_api::Api),
    ConnectionChanged(ConnectionStatus),
    ConnectionNote(String),
    ManagementError(String),
    SpotlightStartFailed(String),
    SessionsLoaded(Vec<SessionSummary>),
    SessionsChanged,
    SessionInfo {
        session_id: String,
        data: serde_json::Value,
    },
    SessionCreated {
        owner: Option<crate::desktop_api::Api>,
        live_id: String,
        stored_id: String,
        title: String,
        for_spotlight: bool,
        execution_generation: u64,
    },
    ResumeFailed {
        selection: u64,
        for_spotlight: bool,
        message: String,
    },
    SessionResumed {
        selection: u64,
        owner: Option<crate::desktop_api::Api>,
        live_id: String,
        stored_id: String,
        title: String,
        messages: Vec<ChatMessage>,
        running: bool,
        for_spotlight: bool,
        execution_generation: u64,
    },
    ExecutionGeneration {
        session_id: String,
        generation: u64,
    },
    SessionTitleUpdated {
        session_id: String,
        title: String,
    },
    SessionDeleted {
        stored_id: String,
    },
    MessageStart {
        session_id: String,
        turn: TurnStamp,
        notice: Option<ChatMessage>,
    },
    MessageDelta {
        session_id: String,
        turn: TurnStamp,
        text: Option<String>,
    },
    ReasoningDelta {
        session_id: String,
        turn: TurnStamp,
        text: String,
    },
    MessageInterim {
        session_id: String,
        turn: TurnStamp,
        text: String,
        already_streamed: bool,
    },
    SessionReplayGap {
        session_id: String,
        order: FrameOrder,
    },
    ToolGenerating {
        session_id: String,
        turn: TurnStamp,
        name: String,
    },
    Tool {
        session_id: String,
        turn: TurnStamp,
        update: ToolUpdate,
    },
    TodoUpdated {
        session_id: String,
        payload: serde_json::Value,
    },
    StatusUpdate {
        session_id: String,
        turn: TurnStamp,
        kind: String,
        text: String,
    },
    UsageUpdated {
        session_id: String,
        usage: ContextUsage,
    },
    Request(Box<crate::prompts::Prompt>),
    AnswerResult {
        key: crate::prompts::Key,
        error: Option<String>,
    },
    RequestCancelled {
        session_id: String,
        generation: Option<u64>,
        request_id: String,
    },
    MessageComplete {
        session_id: String,
        turn: TurnStamp,
        text: String,
        error: Option<String>,
        error_surface: Option<Box<crate::error_surface::ErrorSurface>>,
    },
    PromptRejected {
        session_id: String,
        message: String,
    },
    BackendError {
        session_id: Option<String>,
        message: String,
        error_surface: Option<Box<crate::error_surface::ErrorSurface>>,
    },
    ScreenshotCaptured {
        target: CaptureTarget,
        attachment: Attachment,
    },
    ScreenshotFailed {
        target: CaptureTarget,
        error: String,
    },
    SkillsLoaded(Vec<SkillCategory>),
    SkillsSearchResults(Vec<SkillSearchHit>),
    SkillInstalled {
        name: String,
        ok: bool,
    },
    ModelCatalogue {
        owner: Option<crate::desktop_api::Api>,
        state: ModelCatalogue,
    },
    CommandsCatalogLoaded(Vec<SlashCommand>),
    SlashOutput {
        session_id: String,
        output: String,
    },
    SessionCompressed {
        session_id: String,
        message: String,
    },
    McpServersLoaded(Vec<McpServerRow>),
    McpActionResult {
        message: String,
        ok: bool,
    },
    PluginsLoaded(Vec<PluginRow>),
    ToolsLoaded(Vec<(String, Vec<String>)>),
    BrandIconsReady,
    ShowPointer {
        x: f64,
        y: f64,
        label: Option<String>,
        duration_sec: Option<u64>,
    },
    ClearPointer,
    ShowGenUi {
        id: String,
        source: String,
        surface: GenUiSurface,
    },
    PatchGenUi {
        id: Option<String>,
        patch: crate::genui::UiPatch,
    },
    CloseGenUi {
        id: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct SavedIdentity {
    pub instance: String,
    pub owner: crate::desktop_api::saved_history::Owner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamLoss {
    Subscription,
    Connection,
}

#[derive(Debug, Default)]
pub struct SessionState {
    pub prompts: Vec<crate::prompts::Prompt>,
    pub info: serde_json::Value,
    pub live_id: String,
    pub stored_id: String,
    pub title: String,
    pub execution_generation: u64,
    pub saved_identity: Option<SavedIdentity>,
    pub model_connection: Option<crate::desktop_api::model_picker::ConnectionProof>,
    pub stream_loss: Option<StreamLoss>,
    pub messages: Vec<ChatMessage>,
    pub todos: crate::todos::TodoList,
    pub tool_turn: ToolTurn,
    pub start_ids: std::collections::VecDeque<String>,
    pub agent_status: AgentStatus,
    pub compacting: bool,
    pub is_generating: bool,
    pub context_usage: ContextUsage,
    pub turn_started_at: Option<Instant>,
    pub last_turn_duration_s: Option<f64>,
}

pub struct AppState {
    pub config: Config,
    pub rosters: HashMap<String, crate::agents::Roster>,
    pub desktop_api: Option<crate::desktop_api::Api>,
    pub connection: ConnectionStatus,
    pub connection_note: String,
    pub sessions: Vec<SessionSummary>,
    pub live_sessions: HashMap<String, SessionState>,
    pub unread_finished: std::collections::HashSet<String>,
    pub main_session_id: Option<String>,
    pub spotlight_session_id: Option<String>,
    pub skills: Vec<SkillCategory>,
    pub skill_search_results: Vec<SkillSearchHit>,
    pub(crate) hermes_settings: crate::desktop_api::settings::Settings,
    pub current_model: String,
    pub model_catalogue: ModelCatalogue,
    pub model_presets: std::sync::Arc<crate::config::models::Library>,
    pub current_provider: String,
    pub slash_commands: Vec<SlashCommand>,
    pub mcp_servers: Vec<McpServerRow>,
    pub plugins: Vec<PluginRow>,
    pub pending_spotlight_user_msg: Option<ChatMessage>,
    pub auto_resume_attempted: bool,
    pub startup_session: Option<String>,
    pub agent_tools: Vec<(String, Vec<String>)>,
}

impl AppState {
    pub fn model_alias(&self, provider: &str, model: &str) -> Option<&str> {
        let scope = crate::config::models::Scope::new(&self.config);
        self.model_presets
            .get(&scope, provider, model)
            .map(|p| p.alias.as_str())
            .filter(|s| !s.is_empty())
    }

    /// The connection-wide catalogue can describe a draft's default. It
    /// doesn't say what a different or already-open chat is actually using.
    pub fn model_for(&self, session: Option<&str>) -> (&str, &str) {
        use crate::protocol::model_picker::safe_id;
        match session {
            None => (&self.current_provider, &self.current_model),
            Some(id) => {
                let info = self.live_sessions.get(id).map(|s| &s.info);
                let field = |key| {
                    info.and_then(|v| v[key].as_str())
                        .filter(|s| safe_id(s))
                        .unwrap_or_default()
                };
                (field("provider"), field("model"))
            }
        }
    }

    pub fn chat_model(&self) -> (&str, &str) {
        self.model_for(self.main_session_id.as_deref())
    }

    pub fn new(config: Config) -> Self {
        Self {
            config,
            rosters: HashMap::new(),
            desktop_api: None,
            connection: ConnectionStatus::Disconnected,
            connection_note: String::new(),
            sessions: Vec::new(),
            live_sessions: HashMap::new(),
            unread_finished: std::collections::HashSet::new(),
            main_session_id: None,
            spotlight_session_id: None,
            skills: Vec::new(),
            skill_search_results: Vec::new(),
            hermes_settings: Default::default(),
            current_model: String::new(),
            model_catalogue: ModelCatalogue::Loading,
            model_presets: Default::default(),
            current_provider: String::new(),
            slash_commands: Vec::new(),
            mcp_servers: Vec::new(),
            plugins: Vec::new(),
            pending_spotlight_user_msg: None,
            auto_resume_attempted: false,
            startup_session: None,
            agent_tools: Vec::new(),
        }
    }
}

impl ChatMessage {
    pub fn plain(id: String, role: MessageRole, text: String) -> Self {
        Self {
            id,
            role,
            text,
            thinking: String::new(),
            thinking_duration_s: None,
            tools: Vec::new(),
            attachments: Vec::new(),
            is_streaming: false,
            timestamp: None,
        }
    }
    pub fn saved_row(&self) -> Option<u64> {
        self.id
            .strip_prefix("message-")?
            .parse()
            .ok()
            .filter(|n| *n > 0)
    }
}

impl SessionState {
    pub fn apply_compaction_status(&mut self, kind: &str) -> Option<bool> {
        match kind {
            "compacting" | "compressing" => {
                self.compacting = true;
                Some(true)
            }
            "compacted" | "ready" => {
                self.compacting = false;
                Some(false)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod compaction_tests {
    use super::SessionState;

    #[test]
    fn apply_compaction_status_tracks_start_and_finish_pairs() {
        let mut sess = SessionState::default();
        assert!(!sess.compacting);
        assert_eq!(sess.apply_compaction_status("compacting"), Some(true));
        assert!(sess.compacting);
        assert_eq!(sess.apply_compaction_status("compacted"), Some(false));
        assert!(!sess.compacting);
        assert_eq!(sess.apply_compaction_status("compressing"), Some(true));
        assert!(sess.compacting);
        assert_eq!(sess.apply_compaction_status("ready"), Some(false));
        assert!(!sess.compacting);
        assert_eq!(sess.apply_compaction_status("thinking"), None);
        assert!(!sess.compacting);
    }
}
