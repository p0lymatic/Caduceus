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
