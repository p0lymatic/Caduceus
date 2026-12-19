use crate::state::{FrameOrder, ToolPhase, ToolStatus, ToolUpdate, TurnStamp};
use serde_json::Value;

fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

pub(super) fn turn_stamp(params: &Value, payload: &Value) -> Option<TurnStamp> {
    fn identifier<'a>(row: &'a Value, key: &str) -> Option<Option<&'a str>> {
        match row.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(v) => Some(Some(nonempty(v)?)),
        }
    }
    fn generation(row: &Value) -> Option<Option<u64>> {
        match row.get("execution_generation") {
            None | Some(Value::Null) => Some(None),
            Some(v) => Some(Some(v.as_u64()?)),
        }
    }
    let outer = identifier(params, "admission_id")?;
    let inner = identifier(payload, "admission_id")?;
    if outer.zip(inner).is_some_and(|(a, b)| a != b) {
        return None;
    }
    let turn = identifier(payload, "turn_id")?;
    let id = outer
        .or(inner)
        .map(|s| format!("admission:{s}"))
        .or_else(|| turn.map(|s| format!("turn:{s}")));
    let outer = generation(params)?;
    let inner = generation(payload)?;
    if outer.zip(inner).is_some_and(|(a, b)| a != b) {
        return None;
    }
    Some(TurnStamp {
        id,
        generation: outer.or(inner),
        authority_epoch: match params.get("authority_epoch") {
            None | Some(Value::Null) => None,
            Some(epoch) => Some(
                nonempty(epoch)
                    .map(str::to_owned)
                    // The durable canonical owner publishes an integer
                    // epoch, standalone mirrors can use an opaque string.
                    .or_else(|| epoch.as_u64().map(|n| n.to_string()))?,
            ),
        },
    })
}

pub(super) fn terminal_message(payload: &Value) -> bool {
    if !payload.is_object() {
        return false;
    }
    match payload.get("status") {
        Some(Value::String(s)) => matches!(s.as_str(), "complete" | "error" | "interrupted"),
        // Standalone/gateway mirrors can omit the status. The actual
        // message.complete envelope with a body still closes the turn.
        None | Some(Value::Null) => {
            payload.get("text").is_some() || nonempty(&payload["error"]).is_some()
        }
        _ => false,
    }
}

pub(super) fn duration(payload: &Value) -> Option<f64> {
    payload["duration_s"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
}

fn json_text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

pub(super) fn reported_status(payload: &Value, displayed: Option<&str>) -> ToolStatus {
    match payload.get("is_error") {
        Some(Value::Bool(true)) => ToolStatus::Error,
        Some(Value::Bool(false)) => ToolStatus::Done,
        // A malformed explicit flag is not an implicit success or an
        // invitation to derive a verdict from arbitrary output.
        Some(_) => ToolStatus::Unverified,
        None if nonempty(&payload["result"]["error"]).is_some()
            || displayed.is_some_and(|s| s.starts_with("Error:")) =>
        {
            ToolStatus::LegacyError
        }
        None => ToolStatus::Unverified,
    }
}

pub(super) fn history_receipt(row: &Value, displayed: String) -> Option<String> {
    for key in [
        "display_content",
        "result_text",
        "text",
        "content",
        "message",
        "result",
    ] {
        let Some(value) = row.get(key) else {
            continue;
        };
        return match value {
            // SQL history stores NULL for omitted/bounded bodies; an
            // explicit live JSON result:null is handled separately.
            Value::Null if key != "result" => None,
            Value::Array(_) | Value::Object(_) if key != "result" => {
                (!displayed.is_empty()).then_some(displayed)
            }
            _ => Some(json_text(value)),
        };
    }
    None
}

pub(super) fn parse_update(kind: &str, params: &Value, payload: &Value) -> Option<ToolUpdate> {
    let id = nonempty(&payload["tool_id"]).or_else(|| nonempty(&payload["tool_call_id"]));
    let name = nonempty(&payload["name"]).or_else(|| nonempty(&payload["tool_name"]));
    if id.is_none() && name.is_none() {
        return None;
    }
    let args = payload["args_text"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            payload["args"]
                .as_object()
                .and_then(|args| serde_json::to_string_pretty(args).ok())
        })
        .or_else(|| payload["context"].as_str().map(str::to_owned));
    let phase = if kind == "tool.start" {
        ToolPhase::Started
    } else {
        // result_text is the received display projection; summary is not a
        // receipt and never becomes copyable output in place of a result.
        let receipt = payload["result_text"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                payload.get("result").map(|r| {
                    r.as_str().map(str::to_owned).unwrap_or_else(|| {
                        serde_json::to_string_pretty(r).unwrap_or_else(|_| r.to_string())
                    })
                })
            });
        let order = nonempty(&params["replay_epoch"])
            .zip(params["seq"].as_u64())
            .map(|(epoch, seq)| FrameOrder {
                epoch: epoch.to_owned(),
                seq,
            });
        ToolPhase::Completed {
            status: reported_status(payload, receipt.as_deref()),
            receipt,
            duration_s: duration(payload),
            order,
        }
    };
    Some(ToolUpdate {
        id: id.unwrap_or_default().into(),
        name: name.map(str::to_owned),
        args,
        phase,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{
        parse_frame_value, parse_transcript_messages, GatewayEvent, IncomingFrame,
    };
    use serde_json::json;

    fn complete(fixture: Value) -> (ToolStatus, Option<String>) {
        let mut payload = fixture.as_object().unwrap().clone();
        payload.insert("tool_id".into(), json!("call"));
        let val = json!({"method":"event","params":{"session_id":"fixture","type":"tool.complete",
            "admission_id":"admit","execution_generation":7,"replay_epoch":"e","seq":50,"payload":payload}});
        let IncomingFrame::Event(GatewayEvent::Tool { turn, update, .. }) = parse_frame_value(val)
        else {
            panic!("tool.complete not parsed");
        };
        assert_eq!(turn.id.as_deref(), Some("admission:admit"));
        assert_eq!(turn.generation, Some(7));
        let ToolPhase::Completed {
            status,
            receipt,
            order,
            ..
        } = update.phase
        else {
            panic!("no completion");
        };
        let order = order.unwrap();
        assert_eq!((order.epoch.as_str(), order.seq), ("e", 50));
        (status, receipt)
    }

    #[test]
    fn canonical_verdict_beats_receipt_shape_in_both_directions() {
        // gateway.run_turn_progress's managed-worker result is a JSON string.
        let result = r#"{"exit_code":3,"error":null}"#;
        assert_eq!(
            complete(json!({"is_error":true,"result":result})),
            (ToolStatus::Error, Some(result.into()))
        );
        assert_eq!(
            complete(
                json!({"is_error":false,"result":{"error":"literal fixture"},"result_text":"Error: quoted"})
            ),
            (ToolStatus::Done, Some("Error: quoted".into()))
        );
        assert_eq!(
            complete(json!({"is_error":false})),
            (ToolStatus::Done, None)
        );
        assert_eq!(
            complete(json!({"is_error":true})),
            (ToolStatus::Error, None)
        );
    }

    #[test]
    fn result_presence_is_not_a_verdict_or_a_summary() {
        for (fields, receipt) in [
            (json!({}), None),
            (json!({"summary":"Error: not a receipt"}), None),
            (json!({"result_text":null}), None),
            (json!({"result":null}), Some("null")),
            (json!({"result":false}), Some("false")),
            (json!({"result":0}), Some("0")),
            (
                json!({"result_text":"","result":{"output":"not displayed"}}),
                Some(""),
            ),
            (
                json!({"result_text":null,"result":"value","summary":"different"}),
                Some("value"),
            ),
            (
                json!({"result":{"data":{"error":"content only"}}}),
                Some("{\n  \"data\": {\n    \"error\": \"content only\"\n  }\n}"),
            ),
        ] {
            assert_eq!(
                complete(fields),
                (ToolStatus::Unverified, receipt.map(str::to_owned))
            );
        }
    }

    #[test]
    fn legacy_only_uses_narrow_failure_signals_and_malformed_flag_is_neutral() {
        assert_eq!(
            complete(json!({"result":{"error":"actual legacy error"}})).0,
            ToolStatus::LegacyError
        );
        assert_eq!(
            complete(json!({"result_text":"Error: actual legacy error"})).0,
            ToolStatus::LegacyError
        );
        for payload in [
            json!({"result":"Error-free"}),
            json!({"result":{"error":null,"exit_code":3}}),
            json!({"result":{"error":false,"success":false}}),
            json!({"is_error":"false","result":{"error":"bad flag"}}),
            json!({"is_error":0,"result_text":"Error: bad flag"}),
            json!({"is_error":null}),
        ] {
            assert_eq!(complete(payload).0, ToolStatus::Unverified);
        }
    }

    #[test]
    fn history_uses_display_projection_without_inventing_success_or_output() {
        let rows = json!({"messages":[
            {"role":"tool","tool_call_id":"1","tool_name":"terminal"},
            {"role":"tool","tool_call_id":"2","content":null},
            {"role":"tool","tool_call_id":"3","display_content":"","content":"hidden"},
            {"role":"tool","tool_call_id":"4","display_content":null,"content":"hidden"},
            {"role":"tool","tool_call_id":"5","content":"legacy received"},
            {"role":"tool","tool_call_id":"6","content":"Error: fixture"},
            {"role":"tool","tool_call_id":"7","content":"legacy-success","is_error":false},
            {"role":"tool","tool_call_id":"8","is_error":true,"result":null},
            {"role":"tool","tool_call_id":"9","content":0},
            {"role":"tool","tool_call_id":"10","content":false},
        ]});
        let messages = parse_transcript_messages(&rows);
        let tools = &messages[0].tools;
        assert_eq!(tools.len(), 10);
        assert_eq!(tools[0].name, "terminal");
        assert_eq!(
            tools
                .iter()
                .map(|t| (t.status, t.result_text.as_deref()))
                .collect::<Vec<_>>(),
            [
                (ToolStatus::Unverified, None),
                (ToolStatus::Unverified, None),
                (ToolStatus::Unverified, Some("")),
                (ToolStatus::Unverified, None),
                (ToolStatus::Unverified, Some("legacy received")),
                (ToolStatus::LegacyError, Some("Error: fixture")),
                (ToolStatus::Done, Some("legacy-success")),
                (ToolStatus::Error, Some("null")),
                (ToolStatus::Unverified, Some("0")),
                (ToolStatus::Unverified, Some("false")),
            ]
        );
    }

    #[test]
    fn legacy_child_start_can_omit_payload_but_bad_owner_shape_is_not_anonymous() {
        for fixture in [
            json!({"method":"event","params":{"session_id":"fixture","type":"message.start"}}),
            json!({"method":"event","params":{"session_id":"fixture","type":"message.start","payload":null}}),
        ] {
            assert!(
                matches!(parse_frame_value(fixture),IncomingFrame::Event(GatewayEvent::MessageStart{turn,..})
                if turn.id.is_none() && turn.generation.is_none())
            );
        }
        for fixture in [
            json!({"method":"event","params":{"session_id":"fixture","type":"message.start","payload":"no"}}),
            json!({"method":"event","params":{"session_id":"fixture","type":"message.complete","execution_generation":7,
                "payload":{"status":"complete","execution_generation":4}}}),
            json!({"method":"event","params":{"session_id":"fixture","type":"message.complete",
                "admission_id":"A","payload":{"status":"complete","admission_id":"B"}}}),
            json!({"method":"event","params":{"session_id":"fixture","type":"message.complete",
                "payload":{"status":"complete","turn_id":7}}}),
        ] {
            assert!(matches!(parse_frame_value(fixture), IncomingFrame::Unknown));
        }
    }

    #[test]
    fn numeric_canonical_epoch_and_legacy_strings_remain_fenced() {
        for (epoch, expected) in [(json!(8), "8"), (json!("legacy-owner"), "legacy-owner")] {
            let frame = parse_frame_value(json!({"method":"event","params":{
                "session_id":"fixture","type":"message.delta","admission_id":"admit",
                "authority_epoch":epoch,"execution_generation":1,"payload":{"text":"literal"}
            }}));
            assert!(
                matches!(frame,IncomingFrame::Event(GatewayEvent::MessageDelta {turn,..})
                if turn.authority_epoch.as_deref()==Some(expected) && turn.generation==Some(1))
            );
        }
        for epoch in [json!(-1), json!(false), json!(1.5), json!(""), json!({})] {
            let frame = parse_frame_value(json!({"method":"event","params":{
                "session_id":"fixture","type":"message.delta","authority_epoch":epoch,"payload":{"text":"not accepted"}
            }}));
            assert!(matches!(frame, IncomingFrame::Unknown));
        }
    }

    #[test]
    fn only_a_terminal_message_envelope_or_known_terminal_value_can_close() {
        for status in ["complete", "error", "interrupted"] {
            assert!(terminal_message(&json!({"status":status})));
        }
        assert!(terminal_message(&json!({"text":""})));
        assert!(terminal_message(&json!({"error":"known error"})));
        assert!(terminal_message(
            &json!({"status":null,"text":"standalone mirror"})
        ));
        for fixture in [
            json!({"status":"running","text":"no"}),
            json!({"status":false}),
            json!({"is_error":false,"summary":"not terminal"}),
            json!({}),
            json!([]),
        ] {
            assert!(!terminal_message(&fixture));
        }
        assert_eq!(duration(&json!({"duration_s":-1.0})), None);
    }
}
