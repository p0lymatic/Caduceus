use super::*;
use crate::desktop_api::Api;

/// Runs only on an explicitly selected, disposable gateway. No user keys,
/// no model calls. All edits target sessions created by the test.
#[tokio::test]
#[ignore = "requires an isolated Hermes installation and CADUCEUS_TEST_GATEWAY_PORT"]
async fn disposable_gateway() {
    let dir = std::path::PathBuf::from(std::env::var_os("HERMES_HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(dir.starts_with(std::env::temp_dir()));
    let port = std::env::var("CADUCEUS_TEST_GATEWAY_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let (url, protos) = probe_hermes_gateway_attach("").await.unwrap();
    let parsed = reqwest::Url::parse(&url).unwrap();
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    assert_eq!(parsed.port(), Some(port));
    let mut req = url.as_str().into_client_request().unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&protos).unwrap(),
    );
    let (socket, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let (rpc_tx, rpc_rx) = mpsc::channel(32);
    let api = Api::new(&url, true, None, "", rpc_tx).unwrap();
    let (cmd, rx) = async_channel::unbounded();
    let (tx, events) = async_channel::unbounded();
    let instance = api.clone();
    let worker = tokio::spawn(async move {
        handle_connection(
            socket,
            &mut Config::default(),
            false,
            &rx,
            &tx,
            rpc_rx,
            Some(instance),
        )
        .await
    });
    let next = || async {
        tokio::time::timeout(Duration::from_secs(12), events.recv())
            .await
            .unwrap()
            .unwrap()
    };
    loop {
        match next().await {
            BackendEvent::ConnectionChanged(ConnectionStatus::Connected) => break,
            BackendEvent::ConnectionChanged(ConnectionStatus::Error(e)) => panic!("{e}"),
            _ => {}
        }
    }
    eprintln!("Disposable gateway connected; creating fixture session");
    cmd.send(UiCommand::CreateSession {
        for_spotlight: false,
    })
    .await
    .unwrap();
    let sid = loop {
        match next().await {
            BackendEvent::SessionCreated { stored_id, .. } => break stored_id,
            BackendEvent::ManagementError(e) | BackendEvent::BackendError { message: e, .. } => {
                panic!("{e}")
            }
            _ => {}
        }
    };
    assert!(!sid.is_empty());
    eprintln!("Fixture session created; verifying the mutation contract");
    let name = format!("GTK test {}", uuid::Uuid::new_v4());
    api.edit_session(&sid, "rename", json!({"title":name}))
        .await
        .unwrap();
    api.edit_session(&sid, "pin", json!({"pinned":true}))
        .await
        .unwrap();
    let path = format!("/api/sessions/{}", crate::desktop_api::enc(&sid));
    let detail = api.get(&path).await.unwrap();
    assert_eq!(detail["title"], name);
    assert!(detail["pinned"] == 1 || detail["pinned"] == true);
    let branch = api.edit_session(&sid, "branch", json!({})).await.unwrap();
    let child = branch["branched_session_id"].as_str().unwrap();
    assert_ne!(child, sid);
    api.edit_session(child, "archive", json!({"archived":true,"pinned":false}))
        .await
        .unwrap();
    api.edit_session(child, "archive", json!({"archived":false}))
        .await
        .unwrap();
    for target in [child, sid.as_str()] {
        api.edit_session(target, "delete", json!({})).await.unwrap();
        let snapshot = api
            .get(&format!("/api/sessions/{target}/mutation-snapshot"))
            .await
            .unwrap();
        assert_eq!(snapshot["exists"], false);
    }
    let imported = format!("gtk-{}", uuid::Uuid::new_v4().simple());
    let artifact = dir
        .parent()
        .expect("private fixture directory")
        .join("fixture-report.csv");
    std::fs::write(&artifact, "fixture,42\n").unwrap();
    let messages = json!([
        {"role":"user","content":"First"},
        {"role":"assistant","content":"First answer"},
        {"role":"user","content":"Last"},
        {"role":"assistant","content":format!("Last answer\n\nMEDIA:\"{}\"", artifact.display())}
    ]);
    api.import_transcript(&imported, "GTK import", "hermes-fixture", &messages)
        .await
        .unwrap();
    eprintln!("Fixture imported; verifying artifact and capability HTTP routes");
    let artifacts = api.artifact_index(0).await.unwrap();
    let exported = artifacts
        .files
        .iter()
        .find(|f| f.session == imported && f.name == "fixture-report.csv")
        .unwrap();
    assert_eq!(
        api.artifact_text(exported).await.unwrap().text,
        "fixture,42\n"
    );
    assert_eq!(
        api.artifact_bytes(exported, 1024).await.unwrap(),
        b"fixture,42\n"
    );
    assert!(api.get("/api/skills").await.unwrap().is_array());
    assert!(api.get("/api/tools/toolsets").await.unwrap().is_array());
    assert!(api.get("/api/mcp/servers").await.unwrap()["servers"].is_array());
    let resume = |id: String| api.rpc("session.resume", json!({"session_id":id,"source":"gui"}));
    let history = parse_transcript_messages(&resume(imported.clone()).await.unwrap());
    assert_eq!(history.len(), 4);
    let branch = api
        .edit_session(
            &imported,
            "branch",
            json!({"through_message_id":history[1].saved_row().unwrap()}),
        )
        .await
        .unwrap();
    let fork = branch["branched_session_id"].as_str().unwrap();
    let prefix = parse_transcript_messages(&resume(fork.into()).await.unwrap());
    assert_eq!(prefix.len(), 2);
    assert_eq!(prefix[1].text, "First answer");
    let result = api
        .edit_session(
            fork,
            "rewind",
            json!({"target_message_id":prefix[0].saved_row().unwrap()}),
        )
        .await
        .unwrap();
    assert_eq!(result["rewound_count"], 2);
    assert!(parse_transcript_messages(&resume(fork.into()).await.unwrap()).is_empty());
    assert_eq!(
        parse_transcript_messages(&resume(imported.clone()).await.unwrap()).len(),
        4
    );
    for id in [fork, &imported] {
        api.edit_session(id, "delete", json!({})).await.unwrap();
    }
    worker.abort();
}

/// Real client loop and WebSocket framing over an in-memory duplex; no installed
/// gateway, HTTP server, accounts or provider. Record every outgoing method.
#[tokio::test]
async fn wire_resume_scopes_projects_dedupes_and_never_resubmits() {
    use crate::state::MessageRole;
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (cmd, rx) = async_channel::unbounded();
    let (events, mut_events) = async_channel::unbounded();
    let (tx, rpc_rx) = mpsc::channel(16);
    let owner = Api::new("ws://127.0.0.1:9/api/ws", false, None, "demo", tx).unwrap();
    let task = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &events,
            rpc_rx,
            Some(owner),
        )
        .await
    });
    let resume = |id: &str| UiCommand::ResumeSession {
        selection: if id == "selected" { 23 } else { 7 },
        stored_id: id.into(),
        for_spotlight: false,
        guard: None,
    };
    cmd.send(resume("previous")).await.unwrap();
    cmd.send(resume("selected")).await.unwrap();
    let mut pending = Vec::new();
    tokio::time::timeout(Duration::from_secs(5),async {
        while pending.len()<2 {
            let frame=server.next().await.unwrap().unwrap();let req:Value=serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let method=req["method"].as_str().unwrap();
            assert!(!matches!(method,"prompt.submit"|"session.steer"));
            if method=="session.resume" {pending.push(req["id"].clone());}
            else {server.send(Message::Text(json!({"jsonrpc":"2.0","id":req["id"],"result":{"sessions":[],"servers":[],"plugins":[]}}).to_string().into())).await.unwrap();}
        }
    }).await.unwrap();
    let snapshot = |id: &Value, name: &str, g: u64| json!({"jsonrpc":"2.0","id":id,"result":{"session_id":format!("live-{name}"),"resumed":name,"profile":"demo","execution_generation":g,"running":true,"messages":[{"row_id":5,"role":"user","text":"asked"}],"inflight":{"user":"asked","assistant":"part","streaming":true}}});
    for frame in [
        snapshot(&pending[1], "selected", 2),
        snapshot(&pending[0], "previous", 1),
        snapshot(&pending[1], "selected", 2),
    ] {
        server
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }
    let first = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let e = mut_events.recv().await.unwrap();
            if matches!(e, BackendEvent::SessionResumed { .. }) {
                break e;
            }
        }
    })
    .await
    .unwrap();
    cmd.send(resume("next")).await.unwrap();
    let req: Value = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let msg = server.next().await.unwrap().unwrap();
            let r: Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
            assert_ne!(r["method"], "prompt.submit");
            if r["method"] == "session.resume" {
                break r;
            }
        }
    })
    .await
    .unwrap();
    let mut foreign = snapshot(&req["id"], "next", 3);
    foreign["result"]["info"]["profile_name"] = json!("other");
    server
        .send(Message::Text(foreign.to_string().into()))
        .await
        .unwrap();
    server.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    let mut resumed = 0;
    let mut refused = false;
    for ev in std::iter::once(first).chain(std::iter::from_fn(|| mut_events.try_recv().ok())) {
        match ev {
            BackendEvent::SessionResumed {
                selection,
                live_id,
                stored_id,
                messages,
                owner,
                ..
            } => {
                assert_eq!(selection, 23);
                assert_eq!(
                    (live_id.as_str(), stored_id.as_str()),
                    ("live-selected", "selected")
                );
                assert_eq!(owner.unwrap().profile, "demo");
                assert_eq!(messages.len(), 2);
                assert_eq!(messages[0].role, MessageRole::User);
                assert_eq!(messages[1].text, "part");
                assert!(messages[1].is_streaming);
                resumed += 1;
            }
            BackendEvent::ResumeFailed { selection: 7, .. } => refused = true,
            _ => {}
        }
    }
    assert_eq!(resumed, 1);
    assert!(refused);
    assert!(resume_identity(
        &json!({"session_id":"bad","resumed":"s","stored_session_id":"other"}),
        "s",
        None
    )
    .is_none());
}

/// Quick Switch reuses the already-selected resume method. The worker must
/// not send a stale menu activation across a changed socket, nor dispatch a
/// cancelled selection kept in its channel.
#[tokio::test]
async fn scoped_picker_uses_one_resume_only_on_the_same_socket_profile() {
    use crate::desktop_api::sessions::{ChatRoute, ResumeGuard};
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (cmd, input) = async_channel::unbounded();
    let (event, events) = async_channel::unbounded();
    let (tx, rpc) = mpsc::channel(8);
    let (other_tx, _other_rpc) = mpsc::channel(8);
    let mut cfg = Config::default();
    cfg.hermes.instances[0].profile = "demo".into();
    let connect = |tx| {
        Api::new("ws://127.0.0.1:9/api/ws", false, None, "demo", tx)
            .unwrap()
            .pin_first_route(&cfg)
    };
    let api = connect(tx);
    let other = connect(other_tx);
    let current = ChatRoute::capture(&api, &cfg).unwrap();
    let stale = ResumeGuard::new(ChatRoute::capture(&other, &cfg).unwrap());
    let cancelled = ResumeGuard::new(current.clone());
    cancelled.retire();
    let valid = ResumeGuard::new(current);
    let task = tokio::spawn(async move {
        handle_connection(sock, &mut cfg, false, &input, &event, rpc, Some(api)).await
    });
    let next =
        |message: Message| -> Value { serde_json::from_str(message.to_text().unwrap()).unwrap() };
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let req = next(server.next().await.unwrap().unwrap());
            let response = json!({"jsonrpc":"2.0","id":req["id"],"result":{"sessions":[],"servers":[],"plugins":[]}});
            server.send(Message::Text(response.to_string().into())).await.unwrap();
            if req["method"] == "session.list" { break; }
        }
        loop {
            if matches!(events.recv().await.unwrap(), BackendEvent::ConnectionChanged(ConnectionStatus::Connected)) {
                break;
            }
        }
        for (selection, id, guard) in [(1,"other-socket",stale),(2,"cancelled",cancelled),(3,"chosen-fixture",valid)] {
            cmd.send(UiCommand::ResumeSession { selection, stored_id:id.into(), for_spotlight:false, guard:Some(guard) }).await.unwrap();
        }
        loop {
            let req=next(server.next().await.unwrap().unwrap());
            assert!(!matches!(req["method"].as_str(),Some("prompt.submit" | "session.steer")));
            if req["method"]=="session.resume" {
                assert_eq!(req["params"]["session_id"],"chosen-fixture");
                assert_eq!(req["params"]["profile"],"demo");
                let response=json!({"jsonrpc":"2.0","id":req["id"],"result":{"session_id":"chosen-live","stored_session_id":"chosen-fixture","info":{"profile_name":"demo"},"messages":[]}});
                server.send(Message::Text(response.to_string().into())).await.unwrap();
                break;
            }
        }
        let mut refusals=Vec::new();
        loop {
            match events.recv().await.unwrap() {
                BackendEvent::ResumeFailed { selection,.. } => refusals.push(selection),
                BackendEvent::SessionResumed { selection,live_id,.. } => {
                    assert_eq!((selection,live_id.as_str()),(3,"chosen-live"));
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(refusals,[1,2]);
        assert!(tokio::time::timeout(Duration::from_millis(50),async {
            loop {
                let req=next(server.next().await.unwrap().unwrap());
                assert_ne!(req["method"],"session.resume");
                assert_ne!(req["method"],"prompt.submit");
            }
        }).await.is_err());
    }).await.unwrap();
    server.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn resume_checks_all_declared_profile_projections_before_exposing_rows() {
    let base = json!({"session_id":"same","stored_session_id":"same","info": {}});
    let parse = |row: &Value| resume_identity(row, "same", Some("demo"));
    assert!(parse(&base).is_some(), "unadvertised legacy profile");
    for field in ["profile", "profile_name"] {
        for nested in [false, true] {
            let mut projected = base.clone();
            let part = if nested {
                &mut projected["info"]
            } else {
                &mut projected
            };
            part[field] = json!("demo");
            assert!(parse(&projected).is_some());
            for wrong in [json!("other"), json!(42), json!({"name":"demo"})] {
                let mut projected = base.clone();
                let part = if nested {
                    &mut projected["info"]
                } else {
                    &mut projected
                };
                part[field] = wrong;
                assert!(parse(&projected).is_none());
            }
        }
    }
}

#[test]
fn canonical_tip_needs_verified_lineage_not_just_a_different_live_handle() {
    let snapshot = json!({"session_id":"root","stored_session_id":"root","profile":"default"});
    assert!(resume_identity(&snapshot, "tip", Some("default")).is_none());
    assert_eq!(
        resume_owners(&snapshot, "tip", Some("default")),
        Some(("root", "root"))
    );
    assert!(resume_owners(&snapshot, "tip", Some("other")).is_none());
    let proof =
        json!({"requested_session_id":"root","session_id":"newest","path":["root","tip","newest"]});
    assert!(lineage_proves("root", "tip", &proof));
    assert!(!lineage_proves("root", "unrelated", &proof));
    assert!(!lineage_proves("other", "tip", &proof));
    assert!(!lineage_proves(
        "root",
        "tip",
        &json!({"requested_session_id":"root","session_id":"other","path":["root","tip"]})
    ));
}

/// Drive actual coalesced frames through the Hermes client, including the
/// ordinary Stop acknowledgement. No HTTP, real gateway, shell or model.
#[tokio::test]
async fn wire_tool_verdict_fences_and_stop_ack_remain_distinct() {
    use crate::state::{SessionState, ToolStatus};
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (commands, rx) = async_channel::unbounded();
    let (events, received) = async_channel::unbounded();
    let (_unused, rpc_rx) = mpsc::channel(8);
    let task = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &events,
            rpc_rx,
            None,
        )
        .await
    });
    let wire = |kind: &str, g: u64, admission: &str, session: &str, payload: Value| {
        json!({"method":"event","params":{"session_id":session,"type":kind,
            "execution_generation":g,"admission_id":admission,"payload":payload}})
    };
    let send = |batch: Vec<Value>| {
        Message::Text(
            batch
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        )
    };
    let mut sess = SessionState {
        live_id: "fixture".into(),
        ..Default::default()
    };
    let event_timeout = || async {
        tokio::time::timeout(Duration::from_secs(5), received.recv())
            .await
            .unwrap()
            .unwrap()
    };
    let apply = |s: &mut SessionState, e: BackendEvent| -> bool {
        match e {
            BackendEvent::ExecutionGeneration {
                session_id,
                generation,
            } if session_id == "fixture" => {
                s.advance(generation);
            }
            BackendEvent::MessageStart {
                session_id,
                turn,
                notice,
            } if session_id == "fixture" => {
                s.start_turn(turn, notice);
            }
            BackendEvent::Tool {
                session_id,
                turn,
                update,
            } if session_id == "fixture" => {
                s.update_tool(turn, update);
            }
            BackendEvent::MessageComplete {
                session_id,
                turn,
                text,
                error,
                ..
            } if session_id == "fixture" => return s.finish_turn(turn, text, error, "Error"),
            BackendEvent::SessionReplayGap { session_id, order } if session_id == "fixture" => {
                return s.lose_subscription(order)
            }
            _ => {}
        }
        false
    };
    server
        .send(send(vec![
            wire("message.start", 4, "admission-A", "fixture", json!({})),
            wire(
                "tool.start",
                4,
                "admission-A",
                "fixture",
                json!({"name":"terminal","tool_id":"dupe"}),
            ),
            wire(
                "tool.start",
                4,
                "admission-A",
                "fixture",
                json!({"name":"missing tool","tool_id":"missing"}),
            ),
            wire(
                "tool.complete",
                4,
                "admission-A",
                "fixture",
                json!({"name":"terminal","tool_id":"dupe",
            "result":r#"{"exit_code":3,"error":null}"#,"is_error":true}),
            ),
        ]))
        .await
        .unwrap();
    while sess.messages.first().is_none_or(|m| {
        m.tools
            .first()
            .is_none_or(|t| t.status != ToolStatus::Error)
    }) {
        apply(&mut sess, event_timeout().await);
    }
    assert!(sess.is_generating);
    commands
        .send(UiCommand::Interrupt {
            live_session_id: "fixture".into(),
            execution_generation: 4,
        })
        .await
        .unwrap();
    let id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = server.next().await.unwrap().unwrap();
            let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert!(!matches!(
                req["method"].as_str(),
                Some("prompt.submit" | "session.steer")
            ));
            if req["method"] == "session.interrupt" {
                assert_eq!(req["params"]["session_id"], "fixture");
                assert_eq!(req["params"]["execution_generation"], 4);
                break req["id"].clone();
            }
        }
    })
    .await
    .unwrap();
    server
        .send(send(vec![
            json!({"id":id,"result":{"interrupted":true,"status":"interrupted",
                "session_id":"fixture","execution_generation":99}}),
            wire(
                "message.complete",
                3,
                "older",
                "fixture",
                json!({"status":"complete"}),
            ),
            wire(
                "message.complete",
                4,
                "wrong-same-generation",
                "fixture",
                json!({"status":"error"}),
            ),
            wire(
                "message.complete",
                4,
                "admission-A",
                "fixture",
                json!({"status":"running","text":"malformed"}),
            ),
            wire(
                "message.complete",
                4,
                "admission-A",
                "other",
                json!({"status":"error"}),
            ),
            wire(
                "error",
                4,
                "admission-A",
                "fixture",
                json!({"message":"out of turn"}),
            ),
            wire(
                "tool.complete",
                4,
                "admission-A",
                "fixture",
                json!({"name":"terminal","tool_id":"dupe","summary":"not a receipt"}),
            ),
        ]))
        .await
        .unwrap();
    loop {
        let ev = event_timeout().await;
        assert!(
            !matches!(&ev,BackendEvent::MessageComplete{session_id,turn,..} if session_id=="fixture"
            && (turn.generation==Some(3) || turn.id.as_deref()==Some("admission:admission-A")))
        );
        let barrier = matches!(&ev, BackendEvent::Tool { .. });
        assert!(!apply(&mut sess, ev));
        if barrier {
            break;
        }
    }
    assert!(sess.is_generating);
    assert_eq!(
        sess.execution_generation, 4,
        "an ACK or general error is not a new running execution"
    );
    assert_eq!(sess.messages[0].tools[0].status, ToolStatus::Error);
    assert!(sess.messages[0].tools[0]
        .result_text
        .as_ref()
        .unwrap()
        .contains("\"exit_code\":3"));
    assert_eq!(sess.messages[0].tools[1].status, ToolStatus::Running);

    server
        .send(send(vec![wire(
            "message.complete",
            4,
            "admission-A",
            "fixture",
            json!({"status":"interrupted"}),
        )]))
        .await
        .unwrap();
    while !apply(&mut sess, event_timeout().await) {}
    assert!(!sess.is_generating);
    assert_eq!(sess.messages[0].tools[1].status, ToolStatus::Unverified);
    assert_eq!(sess.messages[0].tools[1].result_text, None);
    let gap = |sid: &str| {
        json!({"method":"event","params":{"session_id":sid,"type":"session.replay_gap",
        "payload":{"replay_epoch":"owner-ring","latest_seq":102}}})
    };
    server
        .send(send(vec![
            wire("message.start", 5, "next", "fixture", json!({})),
            wire(
                "tool.start",
                5,
                "next",
                "fixture",
                json!({"name":"pending","tool_id":"dupe"}),
            ),
            gap("other"),
            gap("fixture"),
        ]))
        .await
        .unwrap();
    loop {
        let ev = event_timeout().await;
        if matches!(&ev,BackendEvent::SessionReplayGap{session_id,..} if session_id=="other") {
            assert!(
                sess.is_generating,
                "gap in another session cannot retire this one"
            );
        }
        if apply(&mut sess, ev) {
            break;
        }
    }
    assert_eq!(sess.messages[1].tools[0].status, ToolStatus::Unknown);
    assert!(!sess.is_generating);
    server.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn wire_model_catalogue_loads_once_and_failures_stay_scoped() {
    use crate::state::ModelCatalogue;
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (cmd, rx) = async_channel::unbounded();
    let (events, received) = async_channel::unbounded();
    let (tx, rpc_rx) = mpsc::channel(16);
    let api = Api::new("ws://127.0.0.1:9/api/ws", false, None, "demo", tx).unwrap();
    let owner = api.clone();
    let worker = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &events,
            rpc_rx,
            Some(owner),
        )
        .await
    });
    let mut routes = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), async {
        while routes.len() < 7 {
            let frame = server.next().await.unwrap().unwrap();
            let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let method = req["method"].as_str().unwrap();
            assert!(!matches!(method, "config.set" | "session.mutate" | "prompt.submit"));
            routes.push(method.to_owned());
            let response = if method == "model.options" {
                assert_eq!(req["params"], json!({"profile":"demo"}));
                json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32014,"message":"synthetic unavailable"}})
            } else {
                json!({"jsonrpc":"2.0","id":req["id"],"result":{"sessions":[],"servers":[],"plugins":[]}})
            };
            server.send(Message::Text(response.to_string().into())).await.unwrap();
        }
    }).await.unwrap();
    assert_eq!(routes.iter().filter(|x| *x == "model.options").count(), 1);
    let next = || async {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match received.recv().await.unwrap() {
                    BackendEvent::ModelCatalogue { owner, state } => break (owner.unwrap(), state),
                    BackendEvent::BackendError { message, .. } => {
                        panic!("a catalogue failure is not a turn error: {message}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap()
    };
    let (owner, state) = next().await;
    assert!(owner.same_connection(&api));
    assert_eq!(owner.profile, "demo");
    assert!(matches!(state, ModelCatalogue::Failed));
    server
        .send(Message::Text(
            json!({"jsonrpc":"2.0","method":"event","params":{
                "type":"gateway.ready","payload":{"session_authority":true}
            }})
            .to_string()
            .into(),
        ))
        .await
        .unwrap();
    // A real canonical owner sends ready before session.list, not after.
    for (version, result) in [
        ("1.0", json!({"model":"bad-frame","providers":[]})),
        (
            "2.0",
            json!({"profile":"foreign","model":"wrong-profile","providers":[]}),
        ),
        (
            "2.0",
            json!({"profile_name":"foreign","model":"wrong-profile","providers":[]}),
        ),
        ("2.0", json!({"ok":false,"model":"failed","providers":[]})),
        (
            "2.0",
            json!({"error":"not found","model":"failed","providers":[]}),
        ),
    ] {
        cmd.send(UiCommand::FetchModels).await.unwrap();
        let request = tokio::time::timeout(Duration::from_secs(3), server.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let req: Value = serde_json::from_str(request.to_text().unwrap()).unwrap();
        assert_eq!(req["params"], json!({"profile":"demo"}));
        server
            .send(Message::Text(
                json!({"jsonrpc":version,"id":req["id"],"result":result})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert!(matches!(next().await.1, ModelCatalogue::Failed));
        assert!(!api.can_request_first_model(), "a late ready cannot opt in");
    }
    // Preferences can already explicitly refresh; superseded inventory
    // results never replace a newer read even if the old response arrives last.
    let mut ids = Vec::new();
    for _ in 0..2 {
        cmd.send(UiCommand::FetchModels).await.unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(3), server.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(req["method"], "model.options");
        ids.push(req["id"].clone());
    }
    for (id, model) in [(ids[1].clone(), "new"), (ids[0].clone(), "stale")] {
        server
            .send(Message::Text(
                json!({"jsonrpc":"2.0","id":id,"result":{"model":model,"providers":[]}})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
    }
    let (_, state) = next().await;
    let ModelCatalogue::Ready(cat) = state else {
        panic!("expected a validated result")
    };
    assert_eq!(cat.preferred.model, "new");
    assert!(cat.providers.is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), received.recv())
            .await
            .is_err()
    );
    worker.abort();
}

#[tokio::test]
async fn wire_first_message_uses_one_live_admission_and_no_retired_frames() {
    use crate::desktop_api::first_submit::{Admission, Permit};
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (_cmd, rx) = async_channel::unbounded();
    let (tx_events, events) = async_channel::unbounded();
    let (tx, rpc_rx) = mpsc::channel(16);
    let api = Api::new("ws://127.0.0.1:9/api/ws", false, None, "demo", tx).unwrap();
    let owner = api.clone();
    let worker = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &tx_events,
            rpc_rx,
            Some(owner),
        )
        .await
    });
    let wire = tokio::spawn(async move {
        let mut operations = Vec::new();
        while let Some(Ok(frame)) = server.next().await {
            let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let method = req["method"].as_str().unwrap();
            let params = &req["params"];
            let result = match method {
                "session.create" => {
                    operations.push("create");
                    assert_eq!(params, &json!({"source":"gui","profile":"demo"}));
                    if operations.len() == 1 {
                        json!({"session_id":"wrong-dialect","stored_session_id":"wrong-dialect",
                            "message_count":0,"messages":[],"info":{"desktop_contract":8,"profile_name":"demo"}})
                    } else {
                        json!({"session_id":"only","stored_session_id":"only","running":false,
                            "messages":[],"message_count":0,"pending":[],"prompts":[],"revision":0,
                            "authority_epoch":8,"execution_generation":0,"last_sequence":0,
                            "replay_epoch":"e","subscription_id":"sub",
                            "info":{"desktop_protocol":"hermes-gateway-v1","source":"gui","profile_name":"demo","profile_id":"opaque"}})
                    }
                }
                "prompt.submit" => {
                    operations.push("submit");
                    assert_eq!(
                        params,
                        &json!({"session_id":"only","profile":"demo","text":"fixture once","submission_id":"one-key"})
                    );
                    for (order, kind, payload) in [
                        (1, "message.start", json!({})),
                        (2, "message.delta", json!({"text":"first real wire delta"})),
                        (
                            3,
                            "message.complete",
                            json!({"status":"complete","text":"first real wire delta"}),
                        ),
                    ] {
                        server.send(Message::Text(json!({"jsonrpc":"2.0","method":"event","params":{
                            "session_id":"only","type":kind,"seq":order,"replay_epoch":"e",
                            "authority_epoch":8,"admission_id":"admit-once","execution_generation":1,
                            "payload":payload
                        }}).to_string().into())).await.unwrap();
                    }
                    json!({"ref":{"session_id":"only","profile_id":"opaque"},"authority_epoch":8,
                        "execution_generation":1,"admission_id":"admit-once","status":"started","sequence":1,"outcome":null})
                }
                "file.attach" | "image.attach_bytes" | "session.resume" => {
                    panic!("unexpected {method}")
                }
                "session.list" => json!({"sessions":[],"scope":"stored"}),
                _ => json!({"sessions":[],"servers":[],"plugins":[]}),
            };
            server
                .send(Message::Text(
                    json!({"jsonrpc":"2.0","id":req["id"],"result":result})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            if operations.len() == 3 {
                let more = tokio::time::timeout(Duration::from_millis(100), server.next()).await;
                assert!(
                    more.is_err(),
                    "a duplicate or retired request reached the socket"
                );
                return operations;
            }
        }
        panic!("fake connection closed early")
    });
    let retired = Permit::default();
    assert!(!retired.retire());
    assert!(api.first_create("no-first", None, &retired).await.is_err());
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Ok(event) = events.recv().await {
            if matches!(
                event,
                BackendEvent::ConnectionChanged(ConnectionStatus::Connected)
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    let wrong = Permit::default();
    assert!(api
        .first_create("wrong-dialect", None, &wrong)
        .await
        .is_err());
    assert!(!wrong.retire());
    let owner = Permit::default();
    let created = api.first_create("one-key", None, &owner).await.unwrap();
    assert!(owner.confirm_created());
    let (left, right) = tokio::join!(
        api.first_admit(&created, "one-key", "fixture once", &[], &owner),
        api.first_admit(&created, "one-key", "fixture once", &[], &owner)
    );
    assert!([left, right].contains(&Admission::Accepted { terminal: false }));
    assert!([left, right].contains(&Admission::Unknown));
    assert!(owner.retire());
    let observed = tokio::time::timeout(Duration::from_secs(2), async {
        let mut result = Vec::new();
        loop {
            match events.recv().await.unwrap() {
                BackendEvent::ExecutionGeneration {
                    session_id,
                    generation,
                } if session_id == "only" => {
                    assert_eq!(generation, 1);
                    result.push("generation");
                }
                BackendEvent::MessageStart {
                    session_id, turn, ..
                } if session_id == "only" => {
                    assert_eq!(turn.authority_epoch.as_deref(), Some("8"));
                    result.push("start");
                }
                BackendEvent::MessageDelta {
                    session_id,
                    turn,
                    text,
                } if session_id == "only" => {
                    assert_eq!(turn.authority_epoch.as_deref(), Some("8"));
                    assert_eq!(text.as_deref(), Some("first real wire delta"));
                    result.push("delta");
                }
                BackendEvent::MessageComplete {
                    session_id,
                    turn,
                    text,
                    ..
                } if session_id == "only" => {
                    assert_eq!(turn.authority_epoch.as_deref(), Some("8"));
                    assert_eq!(text, "first real wire delta");
                    result.push("complete");
                    break result;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(observed, ["generation", "start", "delta", "complete"]);
    assert_eq!(wire.await.unwrap(), ["create", "create", "submit"]);
    worker.abort();
}

#[tokio::test]
async fn prechat_model_is_pinned_only_to_the_existing_canonical_create() {
    use crate::{
        desktop_api::first_submit::{CreateFailure, Permit},
        protocol::model_picker::Choice,
    };
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (_cmd, rx) = async_channel::unbounded();
    let (tx_events, events) = async_channel::unbounded();
    let (tx, rpc_rx) = mpsc::channel(16);
    let api = Api::new("ws://127.0.0.1:9/api/ws", false, None, "demo", tx).unwrap();
    let owner = api.clone();
    let worker = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &tx_events,
            rpc_rx,
            Some(owner),
        )
        .await
    });
    let wire = tokio::spawn(async move {
        server
            .send(Message::Text(
                json!({"jsonrpc":"2.0","method":"event","params":{
                    "type":"gateway.ready","payload":{"session_authority":true}
                }})
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
        let mut creates = Vec::new();
        let mut catalogues = 0;
        while let Some(Ok(frame)) = server.next().await {
            let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let result = match req["method"].as_str().unwrap() {
                "session.create" => {
                    let p = &req["params"];
                    let key = p["request_id"].as_str().unwrap();
                    let mut expected = json!({"source":"gui","profile":"demo","request_id":key});
                    if key != "use-default" {
                        expected["model"] = json!("vendor/model");
                        expected["provider"] = json!("p-two");
                    }
                    assert_eq!(*p, expected);
                    creates.push(key.to_owned());
                    let mut info = json!({"desktop_protocol":"hermes-gateway-v1","source":"gui",
                         "profile_name":"demo","profile_id":"opaque","launch_request":{"source":"gui"}});
                    if key != "use-default" {
                        for field in ["provider", "model"] {
                            info[field] = p[field].clone();
                            info["launch_request"][field] = p[field].clone();
                        }
                    }
                    if key == "alias" {
                        info["launch_request"]["base_url"] = json!("https://example.invalid/alias");
                    }
                    let mut reply = json!({"session_id":key,"stored_session_id":key,"running":false,"messages":[],"message_count":0,
                        "pending":[],"prompts":[],"revision":0,"authority_epoch":8,"execution_generation":0,
                        "last_sequence":0,"replay_epoch":"e","subscription_id":"sub","info":info});
                    if key == "top-level-alias" {
                        reply["route_derived"] = json!(["base_url"]);
                    }
                    reply
                }
                "model.options" => {
                    assert_eq!(req["params"], json!({"profile":"demo"}));
                    catalogues += 1;
                    json!({"providers":[]})
                }
                "session.list" => json!({"sessions":[],"scope":"stored"}),
                "client.capabilities"
                | "commands.catalog"
                | "mcp.servers.list"
                | "mcp.servers.status"
                | "plugins.list" => json!({"sessions":[],"servers":[],"plugins":[]}),
                other => panic!("unexpected wire operation {other}"),
            };
            server
                .send(Message::Text(
                    json!({"jsonrpc":"2.0","id":req["id"],"result":result})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            if creates.len() == 4 {
                assert!(
                    tokio::time::timeout(Duration::from_millis(100), server.next())
                        .await
                        .is_err()
                );
                return (creates, catalogues);
            }
        }
        panic!("fake connection closed early")
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(event) = events.recv().await {
            if let BackendEvent::CanonicalGatewayReady(peer) = event {
                assert!(peer.same_connection(&api));
                assert_eq!(peer.profile, "demo");
                return;
            }
        }
        panic!("expected attestation");
    })
    .await
    .unwrap();
    let choice = Choice {
        provider: "p-two".into(),
        model: "vendor/model".into(),
    };
    assert_eq!(
        api.first_create("exact", Some(&choice), &Permit::default())
            .await
            .unwrap()
            .info["provider"],
        "p-two"
    );
    assert!(matches!(
        api.first_create("alias", Some(&choice), &Permit::default())
            .await,
        Err(CreateFailure::ModelUnconfirmed)
    ));
    assert!(matches!(
        api.first_create("top-level-alias", Some(&choice), &Permit::default())
            .await,
        Err(CreateFailure::ModelUnconfirmed)
    ));
    assert_eq!(
        api.first_create("use-default", None, &Permit::default())
            .await
            .unwrap()
            .stored,
        "use-default"
    );
    assert_eq!(
        wire.await.unwrap(),
        (
            ["exact", "alias", "top-level-alias", "use-default"]
                .map(str::to_string)
                .to_vec(),
            1
        )
    );
    worker.abort();
}

#[tokio::test]
async fn spotlight_malformed_create_never_queues_files_or_prompt() {
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let (a, b) = tokio::io::duplex(128 * 1024);
    let sock = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (cmd, rx) = async_channel::unbounded();
    let (tx_events, events) = async_channel::unbounded();
    let (_tx, rpc_rx) = mpsc::channel(16);
    let worker = tokio::spawn(async move {
        handle_connection(
            sock,
            &mut Config::default(),
            false,
            &rx,
            &tx_events,
            rpc_rx,
            None,
        )
        .await
    });
    cmd.send(UiCommand::SubmitPrompt {
        live_session_id: None,
        for_spotlight: true,
        text: "fixture only".into(),
        attachments: vec![Attachment {
            id: "file".into(),
            name: "file.txt".into(),
            mime: "text/plain".into(),
            base64_data: "dGVzdA==".into(),
            raw_bytes: b"test".to_vec(),
            is_image: false,
        }],
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(frame)) = server.next().await {
            let req: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let method = req["method"].as_str().unwrap();
            assert!(!matches!(
                method,
                "prompt.submit" | "file.attach" | "image.attach_bytes"
            ));
            let reply = if method == "session.create" {
                json!({"session_id":"","stored_session_id":"bad"})
            } else {
                json!({"sessions":[],"servers":[],"plugins":[]})
            };
            server
                .send(Message::Text(
                    json!({"jsonrpc":"2.0","id":req["id"],"result":reply})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            if method == "session.create" {
                break;
            }
        }
        loop {
            match events.recv().await.unwrap() {
                BackendEvent::SessionCreated { .. } => panic!("malformed create was projected"),
                BackendEvent::SpotlightStartFailed(_) => break,
                _ => {}
            }
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(100), server.next())
                .await
                .is_err()
        );
    })
    .await
    .unwrap();
    worker.abort();
}
