//! Desktop REST and JSON-RPC requests are bound to one live chat connection.
//! A window opened on a previous connection cannot dispatch to its replacement.
pub(crate) mod artifacts;
pub(crate) mod first_submit;
pub(crate) mod model_picker;
pub(crate) mod saved_history;
pub(crate) mod sessions;
pub(crate) mod settings;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::{redirect::Policy, Client, Method, Url};
use serde_json::{json, Value};
use std::fmt;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::time::timeout;

pub type Result<T> = std::result::Result<T, String>;
pub struct Rpc {
    pub method: &'static str,
    pub params: Value,
    pub reply: oneshot::Sender<std::result::Result<Value, WireError>>,
    pub(crate) first: Option<first_submit::Transmission>,
}

#[derive(Debug)]
pub enum WireError {
    Transport(String),
    Remote(crate::protocol::RpcError),
    Invalid,
}

impl From<&str> for WireError {
    fn from(value: &str) -> Self {
        Self::Transport(value.to_owned())
    }
}

impl From<String> for WireError {
    fn from(value: String) -> Self {
        Self::Transport(value)
    }
}

impl WireError {
    fn message(self) -> String {
        match self {
            Self::Transport(message) => message,
            Self::Remote(error) => error.message,
            Self::Invalid => "Invalid Hermes reply".into(),
        }
    }
}

#[derive(Clone)]
pub struct Api {
    inner: Arc<Connection>,
    pub profile: String,
}

struct Connection {
    first_route: Option<first_submit::RoutePin>,
    first_canonical: std::sync::atomic::AtomicBool,
    canonical_ready: std::sync::atomic::AtomicU8,
    edits: sessions::Edits,
    rpc: mpsc::Sender<Rpc>,
    runtime: Handle,
    http: Client,
    origin: Url,
    auth: Auth,
    launch_profile: String,
}

enum Auth {
    Native(Box<Mutex<Option<Tickets>>>),
    Session(Option<String>),
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Api")
            .field("profile", &self.profile)
            .finish_non_exhaustive()
    }
}

/// Encode one path component or query value. Keep dots encoded so that two
/// literal dots in an identifier never select a parent resource.
pub fn enc(input: &str) -> String {
    utf8_percent_encode(input, NON_ALPHANUMERIC).to_string()
}

fn origin(ws: &str, native: bool) -> Result<Url> {
    let mut url = Url::parse(ws).map_err(|_| "Invalid Hermes URL")?;
    let scheme = match url.scheme() {
        "ws" => "http",
        "wss" => "https",
        _ => return Err("Not a Hermes WebSocket".into()),
    };
    if native && !matches!(url.host_str(), Some("127.0.0.1" | "[::1]")) {
        return Err("Local gateway must use loopback".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Use a token instead of credentials in the gateway URL".into());
    }
    url.set_scheme(scheme).map_err(|_| "Invalid API scheme")?;
    url.set_query(None);
    url.set_fragment(None);
    let prefix = url.path().strip_suffix("/api/ws").unwrap_or("").to_string();
    url.set_path(&format!("{prefix}/"));
    Ok(url)
}

fn endpoint(base: &Url, path: &str) -> Result<Url> {
    let route = path.split('?').next().unwrap_or("");
    if !route.starts_with("/api/")
        || path.contains(['#', '\\'])
        || route.split('/').any(|part| {
            let decoded = percent_encoding::percent_decode_str(part).decode_utf8_lossy();
            decoded == ".." || decoded == "."
        })
    {
        return Err("Invalid API route".into());
    }
    let url = base.join(&path[1..]).map_err(|_| "Invalid API route")?;
    if url.origin() != base.origin() {
        return Err("API origin changed".into());
    }
    Ok(url)
}

fn purpose(method: &Method, route: &str) -> &'static str {
    let path = route
        .split('?')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if *method == Method::POST && path == "/api/profiles" {
        return "native-profile-create";
    }
    if matches!(*method, Method::PATCH | Method::DELETE)
        && path
            .strip_prefix("/api/profiles/")
            .is_some_and(|s| !s.is_empty() && !s.contains('/'))
    {
        return "native-profile-registry";
    }
    "native-http"
}

// One broker per live native socket. Each ticket is requested once and sent
// straight to the matching origin in a header. Never log the helper output.
struct Tickets {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    sequence: u64,
}

impl Tickets {
    async fn start(connection: &Connection) -> Result<Self> {
        let mut cmd = Command::new("hermes");
        if !connection.launch_profile.is_empty() {
            cmd.args(["-p", &connection.launch_profile]);
        }
        let mut child = cmd
            .args(["gateway", "tickets", "--serve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut broker = Self {
            input: child.stdin.take().ok_or("Missing Hermes stdin")?,
            output: BufReader::new(child.stdout.take().ok_or("Missing Hermes stdout")?),
            _child: child,
            sequence: 0,
        };
        let hello = broker.read().await?;
        if hello["protocol"] != 1
            || hello["type"] != "hello"
            || hello["endpoint"]["api_origin"] != connection.origin.origin().ascii_serialization()
        {
            return Err("Hermes gateway changed. Reconnect before continuing.".into());
        }
        Ok(broker)
    }

    async fn read(&mut self) -> Result<Value> {
        let mut line = String::new();
        self.output
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        let value: Value =
            serde_json::from_str(&line).map_err(|_| "Hermes ticket service unavailable")?;
        if let Some(message) = value["error"]["message"].as_str() {
            return Err(message.into());
        }
        Ok(value)
    }

    async fn issue(&mut self, profile: &str, purpose: &str) -> Result<String> {
        self.sequence += 1;
        let mut request = json!({"purpose":purpose, "id":self.sequence});
        if !profile.is_empty() {
            request["profile"] = json!(profile);
        }
        self.input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let reply = self.read().await?;
        if reply["id"] != self.sequence || reply["ok"] != true {
            return Err("Hermes refused the ticket".into());
        }
        reply["ticket"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "Missing gateway ticket".into())
    }
}

impl Api {
    pub fn new(
        ws: &str,
        native: bool,
        token: Option<String>,
        profile: &str,
        rpc: mpsc::Sender<Rpc>,
    ) -> Result<Self> {
        let origin = origin(ws, native)?;
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .redirect(Policy::none());
        if native || matches!(origin.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")) {
            builder = builder.no_proxy();
        }
        let auth = if native {
            Auth::Native(Box::default())
        } else {
            let session = token.or_else(|| {
                Url::parse(ws)
                    .ok()?
                    .query_pairs()
                    .find(|(k, _)| k == "token")
                    .map(|(_, v)| v.into_owned())
            });
            Auth::Session(session)
        };
        Ok(Self {
            profile: if profile.is_empty() {
                "default".into()
            } else {
                profile.to_string()
            },
            inner: Arc::new(Connection {
                first_route: None,
                first_canonical: Default::default(),
                canonical_ready: Default::default(),
                edits: Default::default(),
                rpc,
                runtime: Handle::current(),
                origin,
                auth,
                launch_profile: profile.into(),
                http: builder.build().map_err(|e| e.to_string())?,
            }),
        })
    }

    pub fn for_profile(&self, profile: &str) -> Self {
        Self {
            inner: self.inner.clone(),
            profile: profile.to_string(),
        }
    }

    pub fn native(&self) -> bool {
        matches!(self.inner.auth, Auth::Native(_))
    }
    pub fn is_active(&self) -> bool {
        !self.inner.rpc.is_closed()
    }
    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub async fn rpc(&self, method: &'static str, params: Value) -> Result<Value> {
        self.rpc_wire(method, params, None)
            .await
            .map_err(WireError::message)
    }

    async fn rpc_wire(
        &self,
        method: &'static str,
        params: Value,
        first: Option<first_submit::Transmission>,
    ) -> std::result::Result<Value, WireError> {
        let sender = self.inner.rpc.clone();
        let limit = if first.is_some() { 30 } else { 60 };
        let task = self.inner.runtime.spawn(async move {
            timeout(Duration::from_secs(limit), async {
                let (reply, result) = oneshot::channel();
                sender
                    .send(Rpc {
                        method,
                        params,
                        reply,
                        first,
                    })
                    .await
                    .map_err(|_| WireError::from("Hermes disconnected"))?;
                result
                    .await
                    .map_err(|_| WireError::from("Hermes disconnected"))?
            })
            .await
            .map_err(|_| WireError::from("Hermes request timed out"))?
        });
        task.await
            .map_err(|_| WireError::from("Hermes request cancelled"))?
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.json(Method::GET, path, None).await
    }
    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.json(Method::POST, path, Some(body)).await
    }
    pub async fn put(&self, path: &str, body: Value) -> Result<Value> {
        self.json(Method::PUT, path, Some(body)).await
    }
    pub async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.json(Method::PATCH, path, Some(body)).await
    }
    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.json(Method::DELETE, path, None).await
    }

    pub async fn json(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let api = self.clone();
        let path = path.to_string();
        self.inner
            .runtime
            .spawn(async move {
                let bytes = api.request(method, &path, body, 32 * 1024 * 1024).await?;
                decode_json(&bytes)
            })
            .await
            .map_err(|_| "Hermes request cancelled")?
    }

    /// The normal FastAPI missing-route response is capability evidence.
    /// A resource-specific 404, malformed JSON, proxy error, or denied request
    /// does not authorize trying a different endpoint.
    pub(crate) async fn get_optional_route(
        &self,
        path: &str,
        limit: usize,
    ) -> Result<Option<Value>> {
        let api = self.clone();
        let path = path.to_string();
        self.inner
            .runtime
            .spawn(async move {
                let (status, bytes) = api.request_raw(Method::GET, &path, None, limit).await?;
                if missing_route(status, &bytes) {
                    return Ok(None);
                }
                let body = checked_response(status, bytes)?;
                if body.is_empty() {
                    return Err("Empty Hermes JSON response".into());
                }
                decode_json(&body).map(Some)
            })
            .await
            .map_err(|_| "Hermes request cancelled")?
    }

    pub async fn bytes(&self, path: &str, limit: usize) -> Result<Vec<u8>> {
        let api = self.clone();
        let path = path.to_string();
        self.inner
            .runtime
            .spawn(async move { api.request(Method::GET, &path, None, limit).await })
            .await
            .map_err(|_| "Download cancelled")?
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let (status, bytes) = self.request_raw(method, path, body, limit).await?;
        checked_response(status, bytes)
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        limit: usize,
    ) -> Result<(reqwest::StatusCode, Vec<u8>)> {
        let mut url = endpoint(&self.inner.origin, path)?;
        // Many dashboard readers resolve their own default profile instead of
        // inheriting the request context. Pin that selector on the wire, too.
        if !path.starts_with("/api/profiles") && !url.query_pairs().any(|(k, _)| k == "profile") {
            url.query_pairs_mut().append_pair("profile", &self.profile);
        }
        if !self.is_active() {
            return Err("Hermes disconnected".into());
        }
        let seconds = match (method.as_str(), path.split('?').next().unwrap_or("")) {
            ("POST", "/api/profiles") => 300,
            ("POST", p) if p.ends_with("/install") => 300,
            ("POST", p) if p.starts_with("/api/cron/jobs/") && p.ends_with("/trigger") => 86400,
            (_, p) if p.starts_with("/api/audio/") => 600,
            _ => 60,
        };
        let mut request = self
            .inner
            .http
            .request(method.clone(), url)
            .timeout(Duration::from_secs(seconds));
        match &self.inner.auth {
            Auth::Native(lock) => {
                let mut slot = lock.lock().await;
                // Taking the broker out also discards its stream on cancellation/timeout.
                let ticket = timeout(Duration::from_secs(10), async {
                    let mut broker = match slot.take() {
                        Some(existing) => existing,
                        None => Tickets::start(&self.inner).await?,
                    };
                    let ticket = broker.issue(&self.profile, purpose(&method, path)).await?;
                    *slot = Some(broker);
                    Ok::<_, String>(ticket)
                })
                .await
                .map_err(|_| "Hermes ticket service timed out")??;
                request = request.header("X-Hermes-Gateway-Ticket", ticket);
            }
            Auth::Session(Some(token)) => {
                request = request.header("X-Hermes-Session-Token", token);
            }
            Auth::Session(None) => {}
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        if !self.is_active() {
            return Err("Hermes disconnected".into());
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        let status = response.status();
        let mut bytes = vec![];
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| e.without_url().to_string())?
        {
            if bytes.len().saturating_add(chunk.len()) > limit {
                return Err("Hermes response too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, bytes))
    }
}

fn missing_route(status: reqwest::StatusCode, bytes: &[u8]) -> bool {
    status == reqwest::StatusCode::NOT_FOUND
        && serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v == json!({"detail":"Not Found"}))
}

fn checked_response(status: reqwest::StatusCode, bytes: Vec<u8>) -> Result<Vec<u8>> {
    if !status.is_success() {
        let detail = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .as_ref()
            .and_then(error_detail);
        return Err(match detail {
            Some(message) => format!("{status} · {message}"),
            None => status.to_string(),
        });
    }
    Ok(bytes)
}

fn decode_json(bytes: &[u8]) -> Result<Value> {
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid Hermes JSON response")?;
    if v.get("ok") == Some(&Value::Bool(false)) {
        return Err(error_detail(&v).unwrap_or_else(|| "Hermes rejected this operation".into()));
    }
    Ok(v)
}

fn error_detail(v: &Value) -> Option<String> {
    [
        v["detail"].as_str(),
        v["error"]["message"].as_str(),
        v["error"].as_str(),
        v["message"].as_str(),
        v["detail"][0]["msg"].as_str(),
    ]
    .into_iter()
    .flatten()
    .next()
    .map(|message| message.chars().take(512).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_real_missing_route_can_select_legacy_review() {
        use reqwest::StatusCode;
        for non_missing in [
            StatusCode::OK,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::INTERNAL_SERVER_ERROR,
        ] {
            assert!(!super::missing_route(
                non_missing,
                br#"{"detail":"Not Found"}"#
            ));
        }
        assert!(!super::missing_route(
            StatusCode::NOT_FOUND,
            b"<html>404</html>"
        ));
        assert!(!super::missing_route(
            StatusCode::NOT_FOUND,
            br#"{"detail":"Repository not found"}"#
        ));
        assert!(super::missing_route(
            StatusCode::NOT_FOUND,
            br#"{"detail":"Not Found"}"#
        ));
    }

    use super::*;
    #[test]
    fn native_credentials_stay_on_loopback_and_inside_api() {
        assert!(origin("ws://remote.invalid/api/ws", true).is_err());
        let base = origin("ws://127.0.0.1:4123/api/ws?ticket=private", true).unwrap();
        assert_eq!(base.as_str(), "http://127.0.0.1:4123/");
        for path in [
            "https://example.org",
            "//example.org",
            "/api/../a",
            "/api/%2E%2e/foo",
            "/api/\\/test",
        ] {
            assert!(endpoint(&base, path).is_err());
        }
        let base = origin("wss://server.example/sub/api/ws?token=private", false).unwrap();
        assert_eq!(
            endpoint(&base, "/api/status").unwrap().as_str(),
            "https://server.example/sub/api/status"
        );
    }
    #[test]
    fn profile_maintenance_uses_the_right_grant() {
        assert_eq!(
            purpose(&Method::POST, "/api/profiles"),
            "native-profile-create"
        );
        assert_eq!(
            purpose(&Method::PATCH, "/api/profiles/active?x=1"),
            "native-profile-registry"
        );
        assert_eq!(purpose(&Method::GET, "/api/profiles/active"), "native-http");
        assert_eq!(
            purpose(&Method::DELETE, "/api/profiles/a/soul"),
            "native-http"
        );
    }
    #[tokio::test]
    async fn stale_connection_cannot_send() {
        let (tx, rx) = mpsc::channel(1);
        let api = Api::new(
            "ws://127.0.0.1:1/api/ws",
            false,
            Some("private".into()),
            "",
            tx,
        )
        .unwrap();
        assert!(!format!("{api:?}").contains("private"));
        drop(rx);
        assert!(api
            .get("/api/status")
            .await
            .unwrap_err()
            .contains("disconnected"));
        assert!(api.rpc("inbox.list", json!({})).await.is_err());
    }

    #[tokio::test]
    #[ignore = "requires a running local Hermes gateway, reads metadata only"]
    async fn local_gateway_contract() {
        let reply = Command::new("hermes")
            .args(["gateway", "tickets", "--serve"])
            .stdin(Stdio::null())
            .output()
            .await
            .unwrap();
        let hello: Value = serde_json::from_slice(&reply.stdout).unwrap();
        let origin = hello["endpoint"]["api_origin"].as_str().unwrap();
        let (tx, _rx) = mpsc::channel(1);
        let api = Api::new(
            &format!("{}/api/ws", origin.replacen("http", "ws", 1)),
            true,
            None,
            "",
            tx,
        )
        .unwrap();
        let (status, profiles, jobs) = tokio::join!(
            api.get("/api/status"),
            api.get("/api/profiles"),
            api.get("/api/cron/jobs?profile=default")
        );
        assert!(status.unwrap()["version"].is_string());
        assert!(profiles.unwrap()["profiles"].is_array());
        assert!(jobs.unwrap().is_array());
    }
}
