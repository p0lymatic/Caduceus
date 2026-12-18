//! Read-only artifact discovery. A transcript supplies names, never file authority.
use super::{enc, Api, Result};
use futures_util::{stream, StreamExt};
use pulldown_cmark::{Event, Options, Parser, Tag};
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

pub const SESSION_PAGE: usize = 20;
const MESSAGE_PAGE: usize = 64;
const MAX_MESSAGE_PAGES: usize = 24;
const MAX_SESSION_ITEMS: usize = 96;
const MAX_INDEX_ITEMS: usize = 400;
pub const MAX_DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    File,
    Link,
}

#[derive(Debug, Clone)]
pub struct Artifact {
    pub kind: Kind,
    pub target: String,
    pub name: String,
    pub session: String,
    pub session_title: String,
    pub timestamp: f64,
}

impl Artifact {
    fn route(&self, action: &str) -> Result<String> {
        if self.kind == Kind::Link || self.session.is_empty() {
            return Err("Not a Hermes file".into());
        }
        Ok(format!(
            "/api/fs/{action}?path={}&session_id={}",
            enc(&self.target),
            enc(&self.session)
        ))
    }
}

#[derive(Default)]
pub struct Index {
    pub files: Vec<Artifact>,
    pub failed: Vec<String>,
    pub total_sessions: usize,
    pub limited: bool,
}

#[derive(Clone, Deserialize)]
struct Owner {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    started_at: f64,
    #[serde(default)]
    last_active: Option<f64>,
}

impl Owner {
    fn display_name(&self) -> &str {
        self.title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.preview.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or(&self.id)
    }
}

#[derive(Deserialize)]
struct Sessions {
    sessions: Vec<Owner>,
    total: usize,
    #[serde(default)]
    errors: Vec<Value>,
}

#[derive(Deserialize)]
struct Transcript {
    messages: Vec<Value>,
    pagination: Option<Pagination>,
    profile: Option<String>,
}

#[derive(Deserialize)]
struct Pagination {
    limit: usize,
    offset: usize,
}

#[derive(Deserialize)]
pub struct TextPreview {
    pub text: String,
    pub binary: bool,
    pub truncated: bool,
    #[serde(rename = "byteSize")]
    pub byte_size: u64,
}

impl Api {
    pub async fn artifact_index(&self, offset: usize) -> Result<Index> {
        // Native HTTP grants are profile-specific: profile=all is forbidden.
        let route = format!(
            "/api/profiles/sessions?profile={}&limit={SESSION_PAGE}&offset={offset}&min_messages=1&archived=exclude&order=recent",
            enc(&self.profile)
        );
        let listing: Sessions = parse(self.get(&route).await?)?;
        let mut index = Index {
            total_sessions: listing.total,
            ..Default::default()
        };
        for error in &listing.errors {
            index.failed.push(
                error["error"]
                    .as_str()
                    .unwrap_or("Session storage unavailable")
                    .into(),
            );
        }
        // The API also returns out-of-page pins; don't let duplicate extra rows
        // change the page boundaries or issue unbounded transcript requests.
        let mut unique = HashSet::new();
        let owners = listing
            .sessions
            .into_iter()
            .filter(|s| unique.insert(s.id.clone()))
            .take(SESSION_PAGE + 16);
        let mut scan = stream::iter(owners.map(|owner| async move {
            let result = self.artifacts_for_session(&owner).await;
            (owner, result)
        }))
        .buffer_unordered(3);
        while let Some((owner, result)) = scan.next().await {
            match result {
                Ok((files, limited)) => {
                    index.files.extend(files);
                    index.limited |= limited;
                }
                Err(error) => index.failed.push(format!(
                    "{} · {error}",
                    owner.display_name().chars().take(100).collect::<String>()
                )),
            }
        }
        index.files.sort_by(|a, b| {
            b.timestamp
                .total_cmp(&a.timestamp)
                .then(a.session.cmp(&b.session))
                .then(a.target.cmp(&b.target))
        });
        if index.files.len() > MAX_INDEX_ITEMS {
            index.limited = true;
            index.files.truncate(MAX_INDEX_ITEMS);
        }
        Ok(index)
    }

    async fn artifacts_for_session(&self, owner: &Owner) -> Result<(Vec<Artifact>, bool)> {
        if owner.id.is_empty() || owner.profile.as_ref().is_some_and(|p| p != &self.profile) {
            return Err("Hermes returned a session from a different profile".into());
        }
        let mut found = Collector::new(owner);
        let mut offset = 0;
        for _ in 0..MAX_MESSAGE_PAGES {
            let data: Transcript = parse(self.get(&format!(
                "/api/sessions/{}/messages?limit={MESSAGE_PAGE}&offset={offset}&order=oldest&include_compacted=true&inline_images=false",
                enc(&owner.id)
            )).await?)?;
            if data.profile.as_ref().is_some_and(|p| p != &self.profile) {
                return Err("Hermes returned a transcript from a different profile".into());
            }
            let count = data.messages.len();
            for message in &data.messages {
                found.message(message);
            }
            if found.limited {
                break;
            }
            match data.pagination {
                None => return Ok((found.files, false)), // Older backends returned one complete page.
                Some(page) if page.offset == offset && page.limit > 0 => {
                    if count < page.limit {
                        return Ok((found.files, false));
                    }
                }
                _ => return Err("Hermes returned inconsistent transcript pagination".into()),
            }
            offset += count;
        }
        Ok((found.files, true))
    }

    pub async fn artifact_text(&self, file: &Artifact) -> Result<TextPreview> {
        let bytes = self
            .bytes(&file.route("read-text")?, 4 * 1024 * 1024)
            .await?;
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Hermes text preview".into())
    }

    pub async fn artifact_bytes(&self, file: &Artifact, limit: usize) -> Result<Vec<u8>> {
        self.bytes(&file.route("download")?, limit).await
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| "Invalid Hermes artifact response".into())
}

const FILE_EXTENSIONS: &[&str] = &[
    "avi", "bmp", "bz2", "c", "cpp", "css", "csv", "doc", "docx", "epub", "flac", "gif", "go",
    "gz", "h", "html", "htm", "java", "jpeg", "jpg", "js", "json", "kt", "m4a", "mkv", "md", "mov",
    "mp3", "mp4", "ogg", "opus", "pdf", "png", "ppt", "pptx", "py", "rb", "rs", "sh", "sql", "svg",
    "tar", "toml", "ts", "tsx", "txt", "wav", "webm", "webp", "xls", "xlsx", "xml", "yaml", "yml",
    "zip",
];

fn extension(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn unquote(raw: &str) -> &str {
    let v = raw.trim();
    if v.len() >= 2
        && matches!(v.as_bytes()[0], b'"' | b'\'' | b'`' | b'<')
        && (v.as_bytes()[0] == v.as_bytes()[v.len() - 1] || v.starts_with('<') && v.ends_with('>'))
    {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

fn candidate(raw: &str, explicit: bool, markdown: bool) -> Option<(Kind, String, String)> {
    let raw = unquote(raw);
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        return None;
    }
    if raw.starts_with("https://") || raw.starts_with("http://") {
        let u = Url::parse(raw).ok()?;
        if u.host_str().is_none() || !u.username().is_empty() || u.password().is_some() {
            return None;
        }
        let host = u.host_str()?.trim_matches(['[', ']']);
        if host.ends_with("pypi.org") && u.path().contains("/packages/") {
            return None;
        }
        let label = u
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .unwrap_or(host);
        return Some((Kind::Link, u.to_string(), label.chars().take(150).collect()));
    }
    let decoded;
    let (path, explicit) = if let Some(value) = raw.strip_prefix("#media:") {
        decoded = percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .ok()?;
        (decoded.as_ref(), true)
    } else if let Some(value) = raw.strip_prefix("file://") {
        // A gateway file URI is data; only local-style authorities are meaningful.
        let path = value
            .strip_prefix("localhost")
            .filter(|p| p.starts_with('/'))
            .unwrap_or(value);
        if !path.starts_with('/') || path.starts_with("//") {
            return None;
        }
        decoded = percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .ok()?;
        (decoded.as_ref(), explicit)
    } else if markdown {
        decoded = percent_encoding::percent_decode_str(raw)
            .decode_utf8()
            .ok()?;
        (decoded.as_ref(), explicit)
    } else {
        (raw, explicit)
    };
    if path.chars().any(char::is_control) || path.starts_with(['#', '?']) || path.starts_with("//")
    {
        return None;
    }
    let drive = path.get(..3).is_some_and(|s| {
        s.as_bytes()[0].is_ascii_alphabetic() && (s.ends_with(":/") || s.ends_with(":\\"))
    });
    let qualified = drive
        || path.starts_with(['/', '\\'])
        || path.starts_with("~/")
        || path.starts_with("./")
        || path.starts_with("../");
    if (!drive && path.contains(':')) || (!qualified && !explicit && !markdown) {
        return None;
    }
    let ext = extension(path);
    if !explicit && !FILE_EXTENSIONS.contains(&ext.as_str()) {
        return None;
    }
    let name = path.rsplit(['/', '\\']).next()?;
    if name.is_empty() || matches!(name, "." | "..") {
        return None;
    }
    let kind = if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
        Kind::Image
    } else {
        Kind::File
    };
    Some((kind, path.into(), name.into()))
}

struct Collector<'a> {
    owner: &'a Owner,
    files: Vec<Artifact>,
    seen: HashSet<String>,
    limited: bool,
    timestamp: f64,
}

impl<'a> Collector<'a> {
    fn new(owner: &'a Owner) -> Self {
        Self {
            owner,
            files: Vec::new(),
            seen: HashSet::new(),
            limited: false,
            timestamp: owner.started_at,
        }
    }
    fn add(&mut self, value: &str, explicit: bool, markdown: bool) {
        if self.limited {
            return;
        }
        let Some((kind, target, name)) = candidate(value, explicit, markdown) else {
            return;
        };
        if !self.seen.insert(target.clone()) {
            return;
        }
        if self.files.len() == MAX_SESSION_ITEMS {
            self.limited = true;
            return;
        }
        self.files.push(Artifact {
            kind,
            target,
            name,
            session: self.owner.id.clone(),
            session_title: self.owner.display_name().chars().take(150).collect(),
            timestamp: self.timestamp,
        });
    }
    fn plain_text(&mut self, text: &str) {
        // Explicit MEDIA tags permit paths with spaces and opaque extensions.
        for line in text.lines() {
            if let Some((_, media)) = line.split_once("MEDIA:") {
                self.add(media, true, false);
            }
            for word in line.split_ascii_whitespace() {
                let v = word.trim_matches(|c| {
                    matches!(
                        c,
                        '(' | ')' | '[' | ']' | '`' | '"' | '\'' | '<' | '>' | '*' | ',' | ';'
                    )
                });
                if !v.contains("](") && !v.starts_with("MEDIA:") {
                    self.add(v.trim_end_matches('.'), false, false);
                }
            }
        }
    }
    fn markdown(&mut self, text: &str) {
        let mut in_code = false;
        let mut inside_link = 0usize;
        for event in Parser::new_ext(text, Options::ENABLE_GFM) {
            match event {
                Event::Start(Tag::CodeBlock(_)) => in_code = true,
                Event::End(pulldown_cmark::TagEnd::CodeBlock) => in_code = false,
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. })
                    if !in_code =>
                {
                    inside_link += 1;
                    self.add(&dest_url, false, true);
                }
                Event::End(pulldown_cmark::TagEnd::Link | pulldown_cmark::TagEnd::Image) => {
                    inside_link = inside_link.saturating_sub(1);
                }
                Event::Text(v) if !in_code && inside_link == 0 => self.plain_text(&v),
                Event::Code(v) if !in_code => self.add(&v, false, true),
                _ => {}
            }
            if self.limited {
                break;
            }
        }
    }
    fn structured(
        &mut self,
        node: &Value,
        producer: bool,
        terminal: bool,
        key: &str,
        depth: usize,
    ) {
        if depth > 16 || self.limited {
            return;
        }
        match node {
            Value::String(v) => {
                if terminal && matches!(key, "output" | "stdout" | "path") {
                    self.markdown(v);
                } else if matches!(
                    key,
                    "artifact_file"
                        | "artifact_image"
                        | "artifact_path"
                        | "artifact_url"
                        | "file_created"
                        | "files_created"
                        | "file_written"
                        | "files_written"
                        | "files_modified"
                        | "generated_file"
                        | "generated_image"
                        | "generated_path"
                        | "generated_url"
                        | "media_tag"
                        | "output_file"
                        | "output_path"
                        | "output_url"
                        | "result_file"
                        | "result_path"
                        | "result_url"
                        | "saved_to"
                        | "screenshot_path"
                ) || producer
                    && matches!(
                        key,
                        "artifact"
                            | "artifacts"
                            | "attachment"
                            | "attachments"
                            | "download"
                            | "download_path"
                            | "image_path"
                            | "audio_path"
                            | "video_path"
                            | "file_path"
                            | "local_path"
                            | "media"
                            | "path"
                    )
                {
                    if let Some(v) = v.strip_prefix("MEDIA:") {
                        self.add(v, true, false);
                    } else {
                        self.add(v, false, true);
                    }
                }
            }
            Value::Array(values) => {
                for v in values {
                    self.structured(v, producer, terminal, key, depth + 1);
                }
            }
            Value::Object(members) => {
                for (k, v) in members {
                    self.structured(v, producer, terminal, k, depth + 1);
                }
            }
            _ => {}
        }
    }
    fn message(&mut self, message: &Value) {
        if self.limited
            || message["display_kind"] == "hidden"
            || message["active"] == false
            || message["active"] == 0
        {
            return;
        }
        let timestamp = message["timestamp"]
            .as_f64()
            .filter(|t| t.is_finite() && *t > 0.)
            .or(self.owner.last_active)
            .unwrap_or(self.owner.started_at);
        self.timestamp = if timestamp >= 10_000_000_000. {
            timestamp / 1000.
        } else {
            timestamp
        };
        let display = message
            .get("display_content")
            .map(|_| crate::protocol::extract_content_text(message));
        let text = display.as_deref().unwrap_or_else(|| {
            ["content", "text", "context"]
                .iter()
                .filter_map(|k| message[k].as_str())
                .find(|v| !v.trim().is_empty())
                .unwrap_or_default()
        });
        if !matches!(
            crate::transcript::project(message, message["role"].as_str().unwrap_or(""), text),
            crate::transcript::Projection::Conversation
        ) {
            return;
        }
        match message["role"].as_str() {
            Some("assistant") => self.markdown(text),
            Some("tool") => {
                let tool = message["tool_name"]
                    .as_str()
                    .or_else(|| message["name"].as_str())
                    .unwrap_or_default();
                let producer = tool.starts_with("bfl_flux3_")
                    || tool.split('_').any(|p| {
                        matches!(
                            p,
                            "write"
                                | "save"
                                | "render"
                                | "generate"
                                | "generation"
                                | "tts"
                                | "speech"
                                | "download"
                                | "export"
                                | "create"
                        )
                    });
                let terminal = tool == "terminal";
                let body = &message["content"];
                if body.is_object() || body.is_array() {
                    let body = if body["_multimodal"] == true {
                        &body["meta"]
                    } else {
                        body
                    };
                    self.structured(body, producer, terminal, "", 0);
                } else if let Ok(value) = serde_json::from_str::<Value>(text) {
                    self.structured(&value, producer, terminal, "", 0);
                } else {
                    if let Some(payload) = text
                        .strip_prefix("<untrusted_tool_result")
                        .and_then(|s| s.split_once("\n\n"))
                        .and_then(|(_, s)| s.rsplit_once("</untrusted_tool_result>"))
                        .and_then(|(s, _)| serde_json::from_str::<Value>(s.trim()).ok())
                    {
                        self.structured(&payload, producer, terminal, "", 0);
                    } else if producer || terminal || tool == "browser_vision" {
                        self.markdown(text);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn assistant_and_producer_results_keep_their_owning_session() {
        let owner: Owner =
            serde_json::from_value(json!({"id":"agent-1","title":"Session"})).unwrap();
        let mut found = Collector::new(&owner);
        for message in [
            json!({"role":"user","content":"https://ignore.example/ ./ignore.png"}),
            json!({"role":"assistant","content":"Read [report](#media:%2Fworkspace%2FQ1%20report.csv) and [docs](https://example.org/help).\n\nMEDIA:\"/workspace/an opaque export\"\n\n```sh\ncat /irrelevant/to/code.txt\n```"}),
            json!({"role":"tool","tool_name":"write_file","content":{"path":"./plot.png","diagnostic":"https://ignore.example/status"}}),
            json!({"role":"tool","name":"read_file","content":{"path":"/ignore.txt","result_file":"./out.json"}}),
            json!({"role":"tool","name":"terminal","content":{"outputs":[{"output":"Saved /workspace/log.csv"}]}}),
            json!({"role":"assistant","content":"[again](#media:%2Fworkspace%2FQ1%20report.csv)"}),
        ] {
            found.message(&message);
        }
        let targets = found
            .files
            .iter()
            .map(|f| f.target.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            [
                "/workspace/Q1 report.csv",
                "https://example.org/help",
                "/workspace/an opaque export",
                "./plot.png",
                "./out.json",
                "/workspace/log.csv"
            ]
        );
        assert_eq!(found.files[3].kind, Kind::Image);
        assert!(found.files.iter().all(|f| f.session == "agent-1"));
        assert_eq!(
            found.files[0].route("read-text").unwrap(),
            "/api/fs/read-text?path=%2Fworkspace%2FQ1%20report%2Ecsv&session_id=agent%2D1"
        );
        assert!(found.files[1].route("download").is_err());
    }

    #[test]
    fn candidates_refuse_authority_confusion_and_unsafe_uris() {
        for v in [
            "file://other/etc/report.txt",
            "javascript:alert(1)",
            "https://user:pass@host.test/report",
            "#media:%00report.txt",
            "//server/report.pdf",
            "#chapter",
            "https://",
            "",
        ] {
            assert!(candidate(v, true, true).is_none(), "{v}");
        }
        let (_, path, name) =
            candidate("file://localhost/workspace/report%20one.txt", false, true).unwrap();
        assert_eq!(path, "/workspace/report one.txt");
        assert_eq!(name, "report one.txt");
        let (kind, _, _) = candidate("https://example.org/pixel.png", false, true).unwrap();
        assert_eq!(
            kind,
            Kind::Link,
            "external images must not be fetched in preview"
        );
    }
}
