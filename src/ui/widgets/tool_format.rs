//! Pure, GTK-free formatting of tool call headers and input/output bodies.
//! All user-facing text passes through `tool_details::preview` so UTF-8 byte,
//! line, and column budgets as well as control/BiDi escaping stay consistent.
use super::tool_details::{header_name, preview, Budget, Preview};
use crate::i18n::ResolvedLang;
use crate::state::ToolCallItem;
use serde_json::{Map, Value};

const MAX_FIELDS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolKind {
    Terminal,
    A2a,
    FileRead,
    FileWrite,
    Search,
    Web,
    MemoryTask,
    Generic,
}

#[derive(Debug, Clone)]
pub(super) struct ToolHeader {
    pub display_name: String,
    pub raw_name: String,
    pub summary: Option<String>,
    pub summary_mono: bool,
}

impl ToolHeader {
    pub fn tooltip(&self, status: &str, raw_mode: bool) -> String {
        if raw_mode || self.display_name == self.raw_name {
            format!("{} · {status}", self.raw_name)
        } else {
            format!("{} ({}) · {status}", self.display_name, self.raw_name)
        }
    }
}

pub(super) enum FieldValue {
    Text(Preview),
    Mono(Preview),
    Badge { text: String, css: &'static str },
}

pub(super) struct Field {
    pub label: String,
    pub value: FieldValue,
}

pub(super) enum FormattedSection {
    Raw(Preview),
    TerminalInput {
        command: Preview,
        meta: Vec<Field>,
    },
    TerminalOutput {
        exit_code: Option<i64>,
        stdout: Option<Preview>,
        stderr: Option<Preview>,
        meta: Vec<Field>,
    },
    Fields {
        fields: Vec<Field>,
        truncated: bool,
        escaped: bool,
    },
}

fn summary_budget() -> Budget {
    Budget {
        bytes: 180,
        columns: 72,
        lines: 1,
        height: 0,
    }
}

fn split_mcp(raw: &str) -> Option<(&str, &str)> {
    let rest = raw.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    if server.is_empty() || tool.is_empty() {
        return None;
    }
    Some((server, tool))
}

fn base_name(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some((_, tool)) = split_mcp(&lower) {
        return tool.to_owned();
    }
    if let Some((_, tool)) = lower.split_once(':') {
        if !tool.is_empty() {
            return tool.to_owned();
        }
    }
    lower
}

pub(super) fn classify(raw_name: &str) -> ToolKind {
    let n = base_name(raw_name);
    if matches!(
        n.as_str(),
        "terminal" | "bash" | "shell" | "exec" | "sh" | "run_command" | "execute_command"
    ) || n.contains("terminal")
        || n.contains("bash")
        || n.contains("shell")
    {
        ToolKind::Terminal
    } else if n.contains("a2a")
        || matches!(
            n.as_str(),
            "send_message"
                | "message_agent"
                | "delegate_task"
                | "delegate"
                | "call_agent"
                | "sessions_send"
                | "agent_message"
                | "ask_agent"
        )
    {
        ToolKind::A2a
    } else if matches!(
        n.as_str(),
        "read_file" | "view_file" | "cat" | "get_file" | "list_dir" | "list_directory"
    ) {
        ToolKind::FileRead
    } else if matches!(
        n.as_str(),
        "write_file"
            | "create_file"
            | "edit_file"
            | "replace_file"
            | "patch"
            | "apply_patch"
            | "delete_file"
            | "remove_file"
    ) {
        ToolKind::FileWrite
    } else if matches!(
        n.as_str(),
        "search_files"
            | "grep"
            | "grep_search"
            | "find_files"
            | "find_by_name"
            | "glob"
            | "ripgrep"
            | "session_search"
    ) {
        ToolKind::Search
    } else if matches!(
        n.as_str(),
        "web_search" | "web_extract" | "web_fetch" | "fetch" | "http_request"
    ) || n.starts_with("browser_")
    {
        ToolKind::Web
    } else if matches!(
        n.as_str(),
        "memory"
            | "todo"
            | "todo_write"
            | "cronjob"
            | "schedule"
            | "skill_view"
            | "skills_list"
            | "clarify"
    ) || n.starts_with("schedule_")
    {
        ToolKind::MemoryTask
    } else {
        ToolKind::Generic
    }
}

fn localized_name(raw_name: &str, lang: ResolvedLang) -> String {
    let n = base_name(raw_name);
    let label = match n.as_str() {
        "terminal" | "bash" | "shell" | "exec" | "sh" | "run_command" | "execute_command" => {
            Some(lang.t("Терминал", "Terminal", "Terminal"))
        }
        "delegate_task" | "delegate" => Some(lang.t("Делегирование", "Delegate", "Delegieren")),
        "send_message" | "message_agent" | "call_agent" | "sessions_send" | "agent_message"
        | "ask_agent" => Some(lang.t("A2A", "A2A", "A2A")),
        "read_file" | "view_file" | "cat" | "get_file" => {
            Some(lang.t("Чтение файла", "Read file", "Datei lesen"))
        }
        "list_dir" | "list_directory" => {
            Some(lang.t("Список файлов", "List files", "Ordnerinhalt"))
        }
        "write_file" | "create_file" => {
            Some(lang.t("Запись файла", "Write file", "Datei schreiben"))
        }
        "edit_file" | "replace_file" | "patch" | "apply_patch" => {
            Some(lang.t("Правка файла", "Edit file", "Datei bearbeiten"))
        }
        "delete_file" | "remove_file" => {
            Some(lang.t("Удаление файла", "Delete file", "Datei löschen"))
        }
        "search_files" | "grep" | "grep_search" | "find_files" | "find_by_name" | "glob"
        | "ripgrep" => Some(lang.t("Поиск файлов", "Search files", "Dateien suchen")),
        "session_search" => Some(lang.t("Поиск по сессиям", "Session search", "Sitzungssuche")),
        "web_search" => Some(lang.t("Поиск в сети", "Web search", "Websuche")),
        "web_extract" | "web_fetch" | "fetch" | "http_request" => {
            Some(lang.t("Веб-страница", "Web page", "Webseite"))
        }
        "memory" => Some(lang.t("Память", "Memory", "Speicher")),
        "todo" | "todo_write" => Some(lang.t("Задачи", "Tasks", "Aufgaben")),
        "cronjob" => Some(lang.t("Расписание", "Schedule", "Zeitplan")),
        "skill_view" | "skills_list" => Some(lang.t("Навык", "Skill", "Skill")),
        "clarify" => Some(lang.t("Уточнение", "Clarify", "Rückfrage")),
        _ if n.contains("a2a") => Some(lang.t("A2A", "A2A", "A2A")),
        _ if n.starts_with("schedule_") => Some(lang.t("Расписание", "Schedule", "Zeitplan")),
        _ if n.starts_with("browser_") => Some(lang.t("Браузер", "Browser", "Browser")),
        _ => None,
    };
    if let Some(text) = label {
        return text.to_owned();
    }
    if let Some((server, tool)) = split_mcp(raw_name.trim()) {
        return header_name(&format!("{server} · {tool}"), lang);
    }
    header_name(raw_name, lang)
}

fn parse_json_object(raw: &str) -> Option<Map<String, Value>> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    match serde_json::from_str::<Value>(trimmed).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn first_str<'a>(
    map: &'a Map<String, Value>,
    keys: &[&'static str],
) -> Option<(&'static str, &'a str)> {
    for &key in keys {
        if let Some(s) = map.get(key).and_then(Value::as_str) {
            if !s.trim().is_empty() {
                return Some((key, s));
            }
        }
    }
    None
}

fn format_summary_text(raw: &str) -> String {
    let first_line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or(raw);
    let p = preview(first_line.trim(), summary_budget());
    if p.truncated {
        format!("{}…", p.text)
    } else {
        p.text
    }
}

fn looks_like_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn looks_mono(key: &str, value: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "path"
            | "file_path"
            | "file"
            | "filename"
            | "target_file"
            | "cwd"
            | "workdir"
            | "dir"
            | "directory"
            | "root"
            | "url"
            | "uri"
            | "command"
            | "cmd"
            | "pattern"
            | "regex"
            | "glob"
            | "patch"
            | "diff"
            | "old_string"
            | "new_string"
            | "stdout"
            | "stderr"
    ) || looks_like_url(value)
}

fn line_range_suffix(map: &Map<String, Value>) -> Option<String> {
    let start = map
        .get("start_line")
        .or_else(|| map.get("offset"))
        .and_then(Value::as_i64);
    let end = map.get("end_line").and_then(Value::as_i64);
    let limit = map.get("limit").and_then(Value::as_i64);
    match (start, end, limit) {
        (Some(s), Some(e), _) => Some(format!(":L{s}-{e}")),
        (Some(s), None, Some(l)) if l > 0 => Some(format!(":L{s}-{}", s + l - 1)),
        (Some(s), None, _) => Some(format!(":L{s}")),
        (None, Some(e), _) => Some(format!(":L1-{e}")),
        _ => None,
    }
}

fn build_summary(
    kind: ToolKind,
    map: &Map<String, Value>,
    lang: ResolvedLang,
) -> (Option<String>, bool) {
    match kind {
        ToolKind::Terminal => {
            if let Some((_, cmd)) = first_str(map, &["command", "cmd"]) {
                return (Some(format_summary_text(&format!("$ {cmd}"))), true);
            }
        }
        ToolKind::A2a => {
            if let Some((_, to)) = first_str(
                map,
                &[
                    "to",
                    "target",
                    "agent",
                    "agent_id",
                    "recipient",
                    "peer",
                    "session_key",
                ],
            ) {
                let prefix = lang.t("Кому", "To", "An");
                return (Some(format_summary_text(&format!("{prefix}: {to}"))), false);
            }
            if let Some((_, msg)) = first_str(
                map,
                &["message", "prompt", "text", "content", "task", "goal"],
            ) {
                return (Some(format_summary_text(msg)), false);
            }
        }
        ToolKind::FileRead | ToolKind::FileWrite => {
            if let Some((_, path)) = first_str(
                map,
                &["path", "file_path", "file", "filename", "target_file"],
            ) {
                let text = match line_range_suffix(map) {
                    Some(suffix) => format!("{path}{suffix}"),
                    None => path.to_owned(),
                };
                return (Some(format_summary_text(&text)), true);
            }
        }
        ToolKind::Search => {
            if let Some((_, pat)) = first_str(map, &["pattern", "query", "regex", "glob"]) {
                return (Some(format_summary_text(pat)), true);
            }
            if let Some((_, path)) = first_str(map, &["path", "dir", "directory", "root"]) {
                return (Some(format_summary_text(path)), true);
            }
        }
        ToolKind::Web => {
            if let Some((_, q)) = first_str(map, &["query", "q"]) {
                return (Some(format_summary_text(q)), false);
            }
            if let Some((_, url)) = first_str(map, &["url", "uri"]) {
                return (Some(format_summary_text(url)), true);
            }
        }
        ToolKind::MemoryTask => {
            let action = first_str(map, &["action", "op", "mode"]).map(|(_, s)| s);
            let target = first_str(
                map,
                &["target", "key", "name", "title", "skill", "question"],
            )
            .map(|(_, s)| s);
            match (action, target) {
                (Some(a), Some(t)) => {
                    return (Some(format_summary_text(&format!("{a}: {t}"))), false)
                }
                (Some(a), None) => return (Some(format_summary_text(a)), false),
                (None, Some(t)) => return (Some(format_summary_text(t)), false),
                _ => {}
            }
        }
        ToolKind::Generic => {}
    }
    if let Some((_, val)) = first_str(
        map,
        &[
            "command",
            "cmd",
            "path",
            "file_path",
            "url",
            "query",
            "to",
            "target",
            "name",
            "title",
            "action",
            "id",
        ],
    ) {
        return (Some(format_summary_text(val)), looks_like_url(val));
    }
    (None, false)
}

pub(super) fn format_header(tool: &ToolCallItem, lang: ResolvedLang, raw_mode: bool) -> ToolHeader {
    let raw_name = header_name(&tool.name, lang);
    if raw_mode {
        return ToolHeader {
            display_name: raw_name.clone(),
            raw_name,
            summary: None,
            summary_mono: false,
        };
    }
    let display_name = localized_name(&tool.name, lang);
    let kind = classify(&tool.name);
    let (summary, summary_mono) = parse_json_object(&tool.args_text)
        .map(|map| build_summary(kind, &map, lang))
        .unwrap_or((None, false));
    ToolHeader {
        display_name,
        raw_name,
        summary,
        summary_mono,
    }
}

fn humanize_key(key: &str, lang: ResolvedLang) -> String {
    match key.to_ascii_lowercase().as_str() {
        "to" | "target" | "agent" | "agent_id" | "recipient" | "peer" | "session_key" => {
            lang.t("Кому", "To", "An").into()
        }
        "from" | "sender" => lang.t("От", "From", "Von").into(),
        "message" | "prompt" => lang.t("Сообщение", "Message", "Nachricht").into(),
        "reply" | "response" => lang.t("Ответ", "Reply", "Antwort").into(),
        "status" | "state" => lang.t("Статус", "Status", "Status").into(),
        "error" => lang.t("Ошибка", "Error", "Fehler").into(),
        "command" | "cmd" => lang.t("Команда", "Command", "Befehl").into(),
        "cwd" | "workdir" => lang.t("Папка", "Directory", "Verzeichnis").into(),
        "timeout" | "timeout_s" | "timeout_ms" => lang.t("Таймаут", "Timeout", "Zeitlimit").into(),
        "background" => lang.t("Фон", "Background", "Hintergrund").into(),
        "path" | "file_path" | "file" | "filename" | "target_file" => {
            lang.t("Файл", "File", "Datei").into()
        }
        "dir" | "directory" | "root" => lang.t("Путь", "Path", "Pfad").into(),
        "pattern" | "regex" | "glob" => lang.t("Паттерн", "Pattern", "Muster").into(),
        "query" | "q" => lang.t("Запрос", "Query", "Abfrage").into(),
        "url" | "uri" => "URL".into(),
        "action" | "op" | "mode" => lang.t("Действие", "Action", "Aktion").into(),
        "content" | "text" | "value" => lang.t("Содержимое", "Content", "Inhalt").into(),
        "task" | "goal" => lang.t("Задача", "Task", "Aufgabe").into(),
        "title" => lang.t("Заголовок", "Title", "Titel").into(),
        "name" => lang.t("Имя", "Name", "Name").into(),
        "skill" => lang.t("Навык", "Skill", "Skill").into(),
        "question" => lang.t("Вопрос", "Question", "Frage").into(),
        _ => {
            let mut out = String::new();
            for (i, part) in key.split(['_', '-']).filter(|s| !s.is_empty()).enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                let mut chars = part.chars();
                if let Some(first) = chars.next() {
                    if i == 0 {
                        out.extend(first.to_uppercase());
                    } else {
                        out.push(first);
                    }
                    out.extend(chars);
                }
            }
            if out.is_empty() {
                key.to_owned()
            } else {
                out
            }
        }
    }
}

struct FieldCollector {
    budget: Budget,
    remaining_bytes: usize,
    remaining_lines: usize,
    fields: Vec<Field>,
    truncated: bool,
    escaped: bool,
}

impl FieldCollector {
    fn new(budget: Budget) -> Self {
        Self {
            budget,
            remaining_bytes: budget.bytes,
            remaining_lines: budget.lines.max(4),
            fields: Vec::new(),
            truncated: false,
            escaped: false,
        }
    }

    fn sub_budget(&self) -> Option<Budget> {
        if self.fields.len() >= MAX_FIELDS || self.remaining_bytes < 16 || self.remaining_lines == 0
        {
            return None;
        }
        Some(Budget {
            bytes: self.remaining_bytes,
            columns: self.budget.columns,
            lines: self.remaining_lines,
            height: self.budget.height,
        })
    }

    fn consume(&mut self, p: &Preview) {
        let lines = p.text.bytes().filter(|&b| b == b'\n').count() + 1;
        self.remaining_bytes = self.remaining_bytes.saturating_sub(p.text.len());
        self.remaining_lines = self.remaining_lines.saturating_sub(lines);
        self.truncated |= p.truncated;
        self.escaped |= p.escaped;
    }

    fn push_value(
        &mut self,
        label: String,
        key: &str,
        value: &Value,
        force_mono: bool,
        lang: ResolvedLang,
    ) {
        let Some(sub) = self.sub_budget() else {
            self.truncated = true;
            return;
        };
        let fv = match value {
            Value::Null => FieldValue::Badge {
                text: "null".into(),
                css: "tool-badge-neutral",
            },
            Value::Bool(b) => FieldValue::Badge {
                text: if *b {
                    lang.t("Да", "Yes", "Ja").into()
                } else {
                    lang.t("Нет", "No", "Nein").into()
                },
                css: if *b {
                    "tool-badge-yes"
                } else {
                    "tool-badge-neutral"
                },
            },
            Value::Number(n) => {
                let p = preview(&n.to_string(), sub);
                self.consume(&p);
                FieldValue::Mono(p)
            }
            Value::String(s) => {
                let p = preview(s, sub);
                self.consume(&p);
                if force_mono || looks_mono(key, s) {
                    FieldValue::Mono(p)
                } else {
                    FieldValue::Text(p)
                }
            }
            Value::Array(_) | Value::Object(_) => {
                let raw = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                let p = preview(&raw, sub);
                self.consume(&p);
                FieldValue::Mono(p)
            }
        };
        self.fields.push(Field { label, value: fv });
    }

    fn push_text(&mut self, label: String, text: &str, mono: bool) {
        let Some(sub) = self.sub_budget() else {
            self.truncated = true;
            return;
        };
        let p = preview(text, sub);
        self.consume(&p);
        self.fields.push(Field {
            label,
            value: if mono {
                FieldValue::Mono(p)
            } else {
                FieldValue::Text(p)
            },
        });
    }

    fn finish(self) -> FormattedSection {
        FormattedSection::Fields {
            fields: self.fields,
            truncated: self.truncated,
            escaped: self.escaped,
        }
    }
}

fn push_remaining(
    collector: &mut FieldCollector,
    map: &Map<String, Value>,
    consumed: &[&str],
    lang: ResolvedLang,
) {
    for (k, v) in map {
        if consumed.contains(&k.as_str()) {
            continue;
        }
        collector.push_value(humanize_key(k, lang), k, v, false, lang);
    }
}

pub(super) fn format_input(
    tool: &ToolCallItem,
    budget: Budget,
    lang: ResolvedLang,
    raw_mode: bool,
) -> Option<FormattedSection> {
    if tool.args_text.is_empty() {
        return None;
    }
    if raw_mode {
        return Some(FormattedSection::Raw(preview(&tool.args_text, budget)));
    }
    let Some(map) = parse_json_object(&tool.args_text) else {
        return Some(FormattedSection::Raw(preview(&tool.args_text, budget)));
    };
    if map.is_empty() {
        return Some(FormattedSection::Raw(preview(&tool.args_text, budget)));
    }
    let kind = classify(&tool.name);
    match kind {
        ToolKind::Terminal => {
            if let Some((cmd_key, cmd)) = first_str(&map, &["command", "cmd"]) {
                let command = preview(cmd, budget);
                let mut meta = FieldCollector::new(budget);
                let mut consumed = vec![cmd_key];
                if let Some((k, cwd)) = first_str(&map, &["cwd", "workdir"]) {
                    meta.push_text(
                        lang.t("Папка", "Directory", "Verzeichnis").into(),
                        cwd,
                        true,
                    );
                    consumed.push(k);
                }
                for key in ["timeout", "timeout_s", "timeout_ms"] {
                    if let Some(v) = map.get(key) {
                        meta.push_value(
                            lang.t("Таймаут", "Timeout", "Zeitlimit").into(),
                            key,
                            v,
                            true,
                            lang,
                        );
                        consumed.push(key);
                    }
                }
                if let Some(v) = map.get("background") {
                    meta.push_value(
                        lang.t("Фон", "Background", "Hintergrund").into(),
                        "background",
                        v,
                        false,
                        lang,
                    );
                    consumed.push("background");
                }
                push_remaining(&mut meta, &map, &consumed, lang);
                return Some(FormattedSection::TerminalInput {
                    command,
                    meta: meta.fields,
                });
            }
        }
        ToolKind::A2a => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, to)) = first_str(
                &map,
                &[
                    "to",
                    "target",
                    "agent",
                    "agent_id",
                    "recipient",
                    "peer",
                    "session_key",
                ],
            ) {
                c.push_text(lang.t("Кому", "To", "An").into(), to, false);
                consumed.push(k);
            }
            if let Some((k, msg)) = first_str(
                &map,
                &["message", "prompt", "text", "content", "task", "goal"],
            ) {
                c.push_text(
                    lang.t("Сообщение", "Message", "Nachricht").into(),
                    msg,
                    false,
                );
                consumed.push(k);
            }
            push_remaining(&mut c, &map, &consumed, lang);
            return Some(c.finish());
        }
        ToolKind::FileRead | ToolKind::FileWrite => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, path)) = first_str(
                &map,
                &["path", "file_path", "file", "filename", "target_file"],
            ) {
                c.push_text(lang.t("Файл", "File", "Datei").into(), path, true);
                consumed.push(k);
            }
            if let Some(suffix) = line_range_suffix(&map) {
                let range = suffix.trim_start_matches(':');
                c.push_text(lang.t("Строки", "Lines", "Zeilen").into(), range, true);
                consumed.extend(["offset", "limit", "start_line", "end_line"]);
            }
            for key in ["old_string", "new_string", "content", "patch", "diff"] {
                if let Some(v) = map.get(key) {
                    c.push_value(humanize_key(key, lang), key, v, true, lang);
                    consumed.push(key);
                }
            }
            push_remaining(&mut c, &map, &consumed, lang);
            return Some(c.finish());
        }
        ToolKind::Search => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, pat)) = first_str(&map, &["pattern", "query", "regex", "glob"]) {
                c.push_text(lang.t("Запрос", "Query", "Abfrage").into(), pat, true);
                consumed.push(k);
            }
            if let Some((k, path)) = first_str(&map, &["path", "dir", "directory", "root"]) {
                c.push_text(lang.t("Путь", "Path", "Pfad").into(), path, true);
                consumed.push(k);
            }
            push_remaining(&mut c, &map, &consumed, lang);
            return Some(c.finish());
        }
        ToolKind::Web => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, q)) = first_str(&map, &["query", "q"]) {
                c.push_text(lang.t("Запрос", "Query", "Abfrage").into(), q, false);
                consumed.push(k);
            }
            for key in ["url", "urls", "uri"] {
                if let Some(v) = map.get(key) {
                    c.push_value("URL".into(), key, v, true, lang);
                    consumed.push(key);
                }
            }
            push_remaining(&mut c, &map, &consumed, lang);
            return Some(c.finish());
        }
        ToolKind::MemoryTask => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, action)) = first_str(&map, &["action", "op", "mode"]) {
                c.push_text(lang.t("Действие", "Action", "Aktion").into(), action, false);
                consumed.push(k);
            }
            if let Some((k, target)) = first_str(&map, &["target", "key", "name", "title", "skill"])
            {
                c.push_text(lang.t("Цель", "Target", "Ziel").into(), target, false);
                consumed.push(k);
            }
            if let Some((k, content)) =
                first_str(&map, &["content", "text", "value", "prompt", "question"])
            {
                c.push_text(
                    lang.t("Содержимое", "Content", "Inhalt").into(),
                    content,
                    false,
                );
                consumed.push(k);
            }
            push_remaining(&mut c, &map, &consumed, lang);
            return Some(c.finish());
        }
        ToolKind::Generic => {}
    }
    let mut c = FieldCollector::new(budget);
    push_remaining(&mut c, &map, &[], lang);
    Some(c.finish())
}

pub(super) fn format_output(
    tool: &ToolCallItem,
    budget: Budget,
    lang: ResolvedLang,
    raw_mode: bool,
) -> Option<FormattedSection> {
    let raw = tool.result_text.as_deref().filter(|s| !s.is_empty())?;
    if raw_mode {
        return Some(FormattedSection::Raw(preview(raw, budget)));
    }
    let Some(map) = parse_json_object(raw) else {
        return Some(FormattedSection::Raw(preview(raw, budget)));
    };
    if map.is_empty() {
        return Some(FormattedSection::Raw(preview(raw, budget)));
    }
    match classify(&tool.name) {
        ToolKind::Terminal => {
            let has_terminal_field = ["exit_code", "returncode", "output", "stdout", "stderr"]
                .iter()
                .any(|k| map.contains_key(*k));
            if !has_terminal_field {
                return Some(FormattedSection::Raw(preview(raw, budget)));
            }
            let exit_code = map
                .get("exit_code")
                .or_else(|| map.get("returncode"))
                .and_then(Value::as_i64);
            let stdout = map
                .get("output")
                .or_else(|| map.get("stdout"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| preview(s, budget));
            let stderr = map
                .get("stderr")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| preview(s, budget));
            let mut meta = FieldCollector::new(budget);
            push_remaining(
                &mut meta,
                &map,
                &["exit_code", "returncode", "output", "stdout", "stderr"],
                lang,
            );
            Some(FormattedSection::TerminalOutput {
                exit_code,
                stdout,
                stderr,
                meta: meta.fields,
            })
        }
        ToolKind::A2a => {
            let mut c = FieldCollector::new(budget);
            let mut consumed = Vec::new();
            if let Some((k, from)) = first_str(&map, &["from", "sender", "agent"]) {
                c.push_text(lang.t("От", "From", "Von").into(), from, false);
                consumed.push(k);
            }
            if let Some((k, status)) = first_str(&map, &["status", "state"]) {
                c.push_text(lang.t("Статус", "Status", "Status").into(), status, false);
                consumed.push(k);
            }
            if let Some((k, reply)) = first_str(
                &map,
                &[
                    "reply", "response", "message", "text", "content", "result", "output",
                ],
            ) {
                c.push_text(lang.t("Ответ", "Reply", "Antwort").into(), reply, false);
                consumed.push(k);
            }
            if let Some((k, err)) = first_str(&map, &["error"]) {
                c.push_text(lang.t("Ошибка", "Error", "Fehler").into(), err, false);
                consumed.push(k);
            }
            push_remaining(&mut c, &map, &consumed, lang);
            Some(c.finish())
        }
        _ => {
            let mut c = FieldCollector::new(budget);
            push_remaining(&mut c, &map, &[], lang);
            Some(c.finish())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ToolRunScope, ToolStatus};
    use crate::ui::widgets::ToolSurface;

    fn item(name: &str, args: &str, result: Option<&str>) -> ToolCallItem {
        ToolCallItem {
            tool_id: "t1".into(),
            run_scope: ToolRunScope::Live,
            name: name.into(),
            args_text: args.into(),
            result_text: result.map(str::to_owned),
            status: ToolStatus::Done,
            duration_s: None,
        }
    }

    #[test]
    fn terminal_header_input_and_output_with_exit_code() {
        let tc = item(
            "terminal",
            r#"{"command":"cargo test --locked","cwd":"/repo","timeout":30}"#,
            Some(r#"{"exit_code":0,"output":"ok\n"}"#),
        );
        let head = format_header(&tc, ResolvedLang::Ru, false);
        assert_eq!(head.display_name, "Терминал");
        assert_eq!(head.raw_name, "terminal");
        assert_eq!(head.summary.as_deref(), Some("$ cargo test --locked"));
        assert!(head.summary_mono);
        assert_eq!(
            head.tooltip("Успешно", false),
            "Терминал (terminal) · Успешно"
        );

        let budget = ToolSurface::Chat.budget();
        match format_input(&tc, budget, ResolvedLang::Ru, false).unwrap() {
            FormattedSection::TerminalInput { command, meta } => {
                assert_eq!(command.text, "cargo test --locked");
                assert_eq!(meta.len(), 2);
                assert_eq!(meta[0].label, "Папка");
                assert_eq!(meta[1].label, "Таймаут");
            }
            _ => panic!("expected TerminalInput"),
        }

        match format_output(&tc, budget, ResolvedLang::Ru, false).unwrap() {
            FormattedSection::TerminalOutput {
                exit_code,
                stdout,
                stderr,
                ..
            } => {
                assert_eq!(exit_code, Some(0));
                assert_eq!(stdout.unwrap().text, "ok\n");
                assert!(stderr.is_none());
            }
            _ => panic!("expected TerminalOutput"),
        }
    }

    #[test]
    fn a2a_aliases_format_to_and_message() {
        let tc = item(
            "a2a_send",
            r#"{"agent":"researcher","prompt":"Проверь релиз","priority":"high"}"#,
            Some(r#"{"from":"researcher","status":"ok","reply":"Готово"}"#),
        );
        let head = format_header(&tc, ResolvedLang::Ru, false);
        assert_eq!(head.display_name, "A2A");
        assert_eq!(head.summary.as_deref(), Some("Кому: researcher"));
        assert!(!head.summary_mono);

        let budget = ToolSurface::Chat.budget();
        match format_input(&tc, budget, ResolvedLang::Ru, false).unwrap() {
            FormattedSection::Fields { fields, .. } => {
                assert_eq!(fields[0].label, "Кому");
                assert_eq!(fields[1].label, "Сообщение");
                assert_eq!(fields[2].label, "Priority");
            }
            _ => panic!("expected Fields"),
        }
        match format_output(&tc, budget, ResolvedLang::Ru, false).unwrap() {
            FormattedSection::Fields { fields, .. } => {
                assert_eq!(fields[0].label, "От");
                assert_eq!(fields[1].label, "Статус");
                assert_eq!(fields[2].label, "Ответ");
            }
            _ => panic!("expected Fields"),
        }
    }

    #[test]
    fn raw_mode_keeps_original_name_and_raw_sections() {
        let tc = item(
            "read_file",
            r#"{"path":"src/main.rs"}"#,
            Some(r#"{"content":"fn main() {}"}"#),
        );
        let head = format_header(&tc, ResolvedLang::Ru, true);
        assert_eq!(head.display_name, "read_file");
        assert!(head.summary.is_none());
        assert_eq!(head.tooltip("Успешно", true), "read_file · Успешно");

        let budget = ToolSurface::Chat.budget();
        assert!(matches!(
            format_input(&tc, budget, ResolvedLang::Ru, true),
            Some(FormattedSection::Raw(_))
        ));
        assert!(matches!(
            format_output(&tc, budget, ResolvedLang::Ru, true),
            Some(FormattedSection::Raw(_))
        ));
    }

    #[test]
    fn mcp_and_generic_json_and_plain_fallback() {
        let mcp = item("mcp__github__list_issues", r#"{"repo":"a/b"}"#, None);
        let head = format_header(&mcp, ResolvedLang::En, false);
        assert_eq!(head.display_name, "github · list_issues");
        assert_eq!(
            head.tooltip("Succeeded", false),
            "github · list_issues (mcp__github__list_issues) · Succeeded"
        );

        let plain = item("custom_tool", "not json", Some("plain output"));
        let budget = ToolSurface::Spotlight.budget();
        assert!(matches!(
            format_input(&plain, budget, ResolvedLang::En, false),
            Some(FormattedSection::Raw(_))
        ));
        assert!(matches!(
            format_output(&plain, budget, ResolvedLang::En, false),
            Some(FormattedSection::Raw(_))
        ));
    }

    #[test]
    fn files_search_web_and_budget_escaping() {
        let file = item(
            "read_file",
            r#"{"path":"src/lib.rs","offset":10,"limit":5}"#,
            None,
        );
        assert_eq!(
            format_header(&file, ResolvedLang::En, false)
                .summary
                .as_deref(),
            Some("src/lib.rs:L10-14")
        );

        let web = item("web_search", r#"{"query":"gtk4 rust"}"#, None);
        assert_eq!(
            format_header(&web, ResolvedLang::De, false).display_name,
            "Websuche"
        );

        let noisy = item(
            "a2a_send",
            "{\"to\":\"a\u{202e}b\",\"message\":\"x\"}",
            None,
        );
        match format_input(
            &noisy,
            ToolSurface::Spotlight.budget(),
            ResolvedLang::En,
            false,
        )
        .unwrap()
        {
            FormattedSection::Fields { escaped, .. } => assert!(escaped),
            _ => panic!("expected Fields"),
        }
    }
}
