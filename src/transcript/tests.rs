use super::*;
use crate::{
    desktop_api::sessions::conversation_text,
    protocol::{parse_frame_value, parse_transcript_messages, GatewayEvent, IncomingFrame},
    state::SessionState,
};
use serde_json::json;

const HEAD: &str = "[IMPORTANT: Background process proc_a10b20c30d40 completed normally (exit code 0).\nCommand: fixture\nOutput:\n<b>literal</b> [file](file:///invalid/report.txt)]";

fn classify(row: Value) -> Option<ChatMessage> {
    parse_transcript_messages(&json!({"messages":[row]}))
        .into_iter()
        .next()
}
fn sample() -> String {
    format!("{HEAD}\n\n{FOOTER}")
}
fn notice(m: &ChatMessage) -> &Notice {
    match &m.role {
        MessageRole::Notice(n) => n,
        other => panic!("expected notice, got {other:?}"),
    }
}
fn start_frame(payload: Value) -> (String, Option<String>, Option<ChatMessage>) {
    match parse_frame_value(
        json!({"method":"event","params":{"session_id":"fixture","type":"message.start","payload":payload}}),
    ) {
        IncomingFrame::Event(GatewayEvent::MessageStart {
            session_id,
            turn,
            notice,
        }) => (session_id, turn.id, notice),
        _ => panic!("missing start"),
    }
}

#[test]
fn screenshots_legacy_envelope_is_display_only_and_never_seeded() {
    let payload = sample();
    for row in [
        json!({"row_id":23,"role":"user","text":payload}),
        json!({"id":23,"role":"user","content":[{"type":"text","text":payload}]}),
    ] {
        let msg = classify(row.clone()).unwrap();
        assert_eq!(notice(&msg).kind, Kind::Process);
        assert!(notice(&msg).title.contains("exit code 0"));
        assert_eq!(msg.saved_row(), Some(23));
        assert!(msg.text.starts_with("Command: fixture\nOutput:"));
        assert!(!msg.text.contains(FOOTER));
        assert!(crate::desktop_api::sessions::copy_text(&json!([row.clone()]), true).is_empty());
        // A person can paste the complete wire fixture in an unrelated JSON transcript.
        assert_eq!(conversation_text(&json!([row]))[0]["content"], payload);
    }
}

#[test]
fn ordinary_authors_and_quotes_keep_their_words() {
    let raw = sample();
    let mutations = [
        HEAD.into(),
        FOOTER.into(),
        format!("look:\n{raw}"),
        format!("{raw}\nwhat?"),
        raw.replace("proc_a10b20c30d40", "proc_not_an_id"),
        raw.replace("\nCommand:", "\nAction:"),
        raw.replace("\nOutput:", "\nResults:"),
        raw.replace("exit code 0", "exit code normal"),
        raw.replace("completed normally", "some prose"),
        raw.replace("\n\n[INTERNAL", "\n[INTERNAL"),
        format!("> {raw}"),
        format!("{{\"display_kind\":\"process_complete\",\"text\":{raw:?}}}"),
        raw.replace(" (exit code 0).", " (exit code 0):"),
        raw.replace("proc_a10b20c30d40", "proc_abcdef"),
        raw.replace("proc_", "job_"),
        raw.replace("]\n\n[INTERNAL", "\n\n[INTERNAL"),
    ];
    for text in mutations {
        let m = classify(json!({"role":"user","content":text})).unwrap();
        assert_eq!(m.role, MessageRole::User, "{text}");
        assert_eq!(m.text, text);
    }
    for extra in [
        json!({"display_kind":"steer"}),
        json!({"turn_origin":"human"}),
        json!({"author":{"id":"fixture"}}),
        json!({"author":"a person"}),
    ] {
        let mut row = json!({"role":"user","text":raw});
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let m = classify(row).unwrap();
        assert_eq!(m.role, MessageRole::User);
        assert_eq!(m.text, raw);
    }
    assert_eq!(
        classify(json!({"role":"assistant","content":raw}))
            .unwrap()
            .role,
        MessageRole::Assistant
    );
    let hidden = sample();
    assert!(classify(json!({"role":"user","content":hidden,"display_content":""})).is_none());
    let displayed =
        json!({"role":"user","content":hidden,"display_content":"what I actually wrote"});
    assert_eq!(
        classify(displayed.clone()).unwrap().text,
        "what I actually wrote"
    );
    assert_eq!(
        conversation_text(&json!([displayed]))[0]["content"],
        "what I actually wrote"
    );
    let tool = classify(json!({"role":"tool","content":raw})).unwrap();
    assert_eq!(tool.tools[0].result_text.as_deref(), Some(raw.as_str()));
}

#[test]
fn authoritative_types_and_visibility_win_over_prose() {
    for (wire, expect) in [
        ("process_complete", Kind::Process),
        ("internal_notification", Kind::Internal),
        ("async_delegation_complete", Kind::Delegation),
        ("model_switch", Kind::Model),
        ("auto_continue", Kind::Continue),
        ("personality_switch", Kind::Personality),
        ("failed_turn", Kind::Failed),
        ("content_refused", Kind::Refused),
        ("plugin_card", Kind::Plugin),
    ] {
        for metadata in [
            json!({"display_text":"a summary"}),
            json!(r#"{"display_text":"a summary"}"#),
        ] {
            let row = json!({"role":"user","content":"body","display_kind":wire,"display_metadata":metadata});
            let m = classify(row.clone()).unwrap();
            assert_eq!(notice(&m).kind, expect);
            assert_eq!(notice(&m).title, "a summary");
            for l in [ResolvedLang::Ru, ResolvedLang::En, ResolvedLang::De] {
                assert!(!expect.label(l).is_empty());
            }
            assert!(conversation_text(&json!([row])).is_empty());
        }
    }
    assert_eq!(
        notice(&classify(json!({"role":"system","content":"example"})).unwrap()).kind,
        Kind::System
    );
    let row = json!({"role":"user","text":HEAD,"display_kind":"internal_notification","display_metadata":"not json"});
    assert_eq!(notice(&classify(row).unwrap()).kind, Kind::Process);
    let m = classify(json!({"role":"user","text":"old","display_kind":"content_refused","display_metadata":{"content_refused":{"notice":"annotation"}}})).unwrap();
    assert_eq!(m.text, "annotation\n\nold");
    for extra in [
        json!({"display_kind":"hidden"}),
        json!({"active":false}),
        json!({"active":0}),
        json!({"display_metadata":"{\"model_only\":true}"}),
    ] {
        let mut row = json!({"role":"user","text":sample()});
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(classify(row).is_none());
    }
    for meta in [
        json!({"turn_origin":"process_notification"}),
        json!({"metadata":{"notification_origin":"process_registry_synthetic"}}),
    ] {
        let mut r = json!({"role":"user","content":"server diagnostic"});
        r.as_object_mut()
            .unwrap()
            .extend(meta.as_object().unwrap().clone());
        assert_eq!(notice(&classify(r).unwrap()).kind, Kind::Internal);
    }
    let raw="[ASYNC DELEGATION COMPLETE]\nprivate goal\n--- RESULT ---\nvisible result\nFull live transcript (complete tool/assistant trace): /unused";
    let m =
        classify(json!({"role":"user","content":raw,"display_kind":"async_delegation_complete"}))
            .unwrap();
    assert_eq!(m.text, "visible result");
}

#[test]
fn older_batches_signals_watch_and_heartbeats() {
    let batch = format!("[IMPORTANT: 2{BATCH_END}\n\n{HEAD}\n\n{HEAD}\n\n{FOOTER}");
    let m = classify(json!({"role":"user","content":batch})).unwrap();
    assert_eq!(notice(&m).kind, Kind::Process);
    assert!(!m.text.contains("consolidated response"));
    for text in [
        batch.replace("2 background", "1 background"),
        batch.replace("2 background", "3 background"),
        batch.replace("a10b20c30d40", "xyz"),
    ] {
        assert_eq!(
            classify(json!({"role":"user","content":text}))
                .unwrap()
                .role,
            MessageRole::User
        );
    }
    let watch = sample()
        .replace(
            "completed normally (exit code 0)",
            "matched watch pattern \"ping\"",
        )
        .replace("\nOutput:", "\nMatched output:");
    let lost = sample().replace(
        "completed normally (exit code 0)",
        "marked lost because the process backend disappeared (exit code ?)",
    );
    let killed = sample()
        .replace(
            "completed normally (exit code 0)",
            "terminated by Hermes (exit code -15, SIGTERM)",
        )
        .replace("\nCommand:", "\nStarted by subagent example.\nCommand:");
    let handoff = sample().replace(
        "\nCommand:",
        "\nHanded off to you by a subagent before it finished. Purpose: test\nCommand:",
    );
    let folded = batch.replace(BATCH_END, FOLD_END);
    for text in [watch, lost, killed, handoff, folded] {
        assert_eq!(
            notice(&classify(json!({"role":"user","content":text})).unwrap()).kind,
            Kind::Process
        );
    }
    let hb = format!("[Background process proc_a10b20c30d40 heartbeat #5 — still running after 1m (next in 60s).\nCommand: fixture\nOutput since last heartbeat:\nquiet]\n\n{FOOTER}");
    assert!(classify(json!({"role":"user","content":hb})).is_none());
    assert_eq!(
        classify(json!({"role":"user","content":hb.replace("#5", "#five")}))
            .unwrap()
            .role,
        MessageRole::User
    );
}

#[test]
fn replay_scope_duplicate_and_snapshot_converge() {
    let row = json!({"row_id":8,"role":"user","content":sample(),"display_kind":"process_complete","display_metadata":{"display_text":"fixture done"}});
    let historical = classify(row.clone()).unwrap();
    let (sid, id, card) = start_frame(
        json!({"turn_id":"turn-7","display_kind":"process_complete","display_text":"fixture done","text":sample()}),
    );
    assert_eq!(sid, "fixture");
    let card = card.unwrap();
    assert!(same_notice(&card, &historical));
    let mut a = SessionState::default();
    let mut b = SessionState::default();
    assert!(start(&mut a, id.clone(), Some(card.clone())));
    a.is_generating = true;
    assert!(!start(&mut a, id.clone(), Some(card.clone())));
    assert!(start(&mut a, None, Some(card.clone())));
    assert!(start(&mut b, id.clone(), Some(card.clone())));
    assert_eq!((a.messages.len(), b.messages.len()), (1, 1));
    a.is_generating = false;
    assert!(!start(&mut a, id, Some(card.clone())));
    assert!(start(&mut a, Some("turn-8".into()), Some(card.clone())));
    assert_eq!(a.messages.len(), 2);
    let mut history = vec![historical];
    let inflight = json!({"user":sample(),"assistant":"half","display_kind":"process_complete","display_metadata":{"display_text":"fixture done"},"streaming":true});
    restore_notice(&mut history, &inflight, true);
    restore_notice(&mut history, &inflight, true);
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].saved_row(), Some(8));
    assert!(history[1].is_streaming);
    history[1].text = "half already complete".into();
    history[1].is_streaming = false;
    restore_notice(&mut history, &inflight, true);
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].text, "half already complete");
    assert!(!history[1].is_streaming);
    let mut orphan = vec![];
    let mut failed = inflight.clone();
    failed["error"] = json!("offline");
    restore_notice(&mut orphan, &failed, false);
    restore_notice(&mut orphan, &failed, false);
    assert_eq!(orphan.len(), 3);
    assert_eq!(notice(&orphan[2]).kind, Kind::Failed);
    assert!(!orphan[1].is_streaming);
    let other_row = json!({"role":"user","content":sample().replace("a10b20c30d40","111122223333"),"display_kind":"process_complete","display_metadata":{"display_text":"fixture done"}});
    assert!(!same_notice(&card, &classify(other_row).unwrap()));
    for turn in ["one", "two"] {
        let wire = json!({"method":"event","params":{"session_id":"fixture","type":"message.start","admission_id":"stable","payload":{"turn_id":turn,"display_kind":"process_complete","display_text":"a summary"}}});
        assert!(
            matches!(parse_frame_value(wire),IncomingFrame::Event(GatewayEvent::MessageStart{turn,..}) if turn.id.as_deref()==Some("admission:stable"))
        );
    }
    let (_, _, ordinary) = start_frame(json!({"text":"human text"}));
    assert!(ordinary.is_none());
    let mut ordinary = vec![];
    restore_notice(
        &mut ordinary,
        &json!({"user":"typed","assistant":"answer"}),
        false,
    );
    assert!(ordinary.is_empty());
    assert!(matches!(
        parse_frame_value(json!({"method":"event","params":{"type":"message.start","payload":{}}})),
        IncomingFrame::Unknown
    ));
}
