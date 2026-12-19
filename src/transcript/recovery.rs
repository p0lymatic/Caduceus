//! Rebuild only the active tail of a *verified session.resume* response.
//! This is local display reconstruction: no API, producer, resend or retry.
use super::*;
use serde_json::Value;

fn pieces<'a>(text: &'a str, corrections: &[&str], offsets: &Value) -> Vec<&'a str> {
    let count = corrections.len();
    let mut fallback = vec![""; count + 1];
    fallback[0] = text;
    let Some(offsets) = offsets.as_array().filter(|v| v.len() == count) else {
        return fallback;
    };
    // These cuts are Python len(str) (Unicode scalars), NOT UTF-8 bytes or the
    // separate UTF-16 offsets the gateway uses for streaming delta frames.
    let mut iter = text.char_indices();
    let (mut current, mut last) = (0usize, 0usize);
    let mut out = Vec::with_capacity(count + 1);
    for raw in offsets {
        let Some(cut) = raw
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n >= current)
        else {
            return fallback;
        };
        let mut end = last;
        while current < cut {
            let Some((byte, c)) = iter.next() else {
                return fallback;
            };
            end = byte + c.len_utf8();
            current += 1;
        }
        out.push(&text[last..end]);
        last = end;
    }
    out.push(&text[last..]);
    out
}

fn equivalent(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
}

fn active_start(rows: &[ChatMessage], inputs: &[&str], reply: &str) -> Option<usize> {
    let mut best = None;
    // Search only the current tail. If a correction repeats the original
    // wording, prefer the row explaining the longest accepted input sequence.
    let mut tails = 0;
    for (i, candidate) in rows.iter().enumerate().rev() {
        if matches!(&candidate.role, MessageRole::Notice(n) if n.kind != Kind::Failed) {
            break;
        }
        if candidate.role != MessageRole::User {
            continue;
        }
        if tails >= inputs.len() {
            break;
        }
        tails += 1;
        if !equivalent(&candidate.text, inputs[0]) {
            continue;
        }
        let mut seen = 0;
        if rows[i + 1..]
            .iter()
            .filter(|row| row.role == MessageRole::User)
            .all(|row| {
                seen += 1;
                inputs.get(seen).is_some_and(|s| equivalent(&row.text, s))
            })
            && best.is_none_or(|(_, score)| seen > score)
        {
            best = Some((i, seen))
        }
    }
    let (i, seen) = best?;
    let tail = &rows[i + 1..];
    if seen == 0 && !rows[i].id.starts_with("inflight-user-") {
        // Identical prompts in *different* turns are common. A finished,
        // incompatible previous answer is not evidence this is the same turn.
        let stored = tail
            .iter()
            .filter(|m| m.role == MessageRole::Assistant && !m.is_streaming && !m.text.is_empty())
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !stored.is_empty()
            && (reply.is_empty() || (!stored.starts_with(reply) && !reply.starts_with(&stored)))
        {
            return None;
        }
    }
    Some(i)
}

fn restore_segment(
    rows: &mut Vec<ChatMessage>,
    start: usize,
    end: usize,
    text: &str,
    live: bool,
    id: usize,
) -> usize {
    let last =
        (start..end).rfind(|&i| rows[i].role == MessageRole::Assistant && !rows[i].text.is_empty());
    let prefix = rows[start..end]
        .iter()
        .filter(|m| m.role == MessageRole::Assistant && !m.text.is_empty())
        .map(|m| m.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if !prefix.is_empty() {
        if prefix.starts_with(text) {
            // A snapshot that lags a committed answer must neither truncate it nor restart it.
            if let Some(i) = last {
                if rows[i].saved_row().is_none() && !live {
                    rows[i].is_streaming = false;
                }
            }
            return 0;
        }
        if let Some(more) = text.strip_prefix(&prefix) {
            if let Some(i) = last {
                if i + 1 == end {
                    rows[i].text.push_str(more);
                    rows[i].is_streaming = live;
                    return 0;
                }
            }
        } else {
            // A divergent durable answer is a stronger record than a stale snapshot.
            return 0;
        }
    }
    let rest = text.strip_prefix(&prefix).unwrap_or(text);
    if rest.is_empty() && !live {
        return 0;
    }
    if start < end
        && rows[end - 1].role == MessageRole::Assistant
        && rows[end - 1].text.is_empty()
        && rows[end - 1].is_streaming
    {
        rows[end - 1].text = rest.to_owned();
        rows[end - 1].is_streaming = live;
        return 0;
    }
    let mut answer = ChatMessage::plain(
        format!("inflight-answer-{id}"),
        MessageRole::Assistant,
        rest.into(),
    );
    answer.is_streaming = live;
    rows.insert(end, answer);
    1
}

/// Project a legacy flat assistant snapshot against its own committed turn,
/// before merging or splitting it for display. Never expose a raw model-only
/// prefix because a reconnect raced the durable display projection.
fn visible_snapshot<'a>(
    inflight: &'a Value,
    durable_tail: &[Value],
    corrections: &[&str],
) -> std::borrow::Cow<'a, Value> {
    use std::borrow::Cow;
    let reply = inflight["assistant"].as_str().unwrap_or("");
    if reply.is_empty() || durable_tail.is_empty() {
        return Cow::Borrowed(inflight);
    }
    let parts = pieces(reply, corrections, &inflight["correction_offsets"]);
    let mut visible: Vec<Cow<'_, str>> = parts.iter().map(|p| Cow::Borrowed(*p)).collect();
    let mut phase = 0;
    for row in durable_tail {
        match row["role"].as_str() {
            Some("user" | "human") => {
                if !corrections
                    .get(phase)
                    .is_some_and(|c| equivalent(c, &crate::protocol::raw_content_text(row)))
                {
                    break;
                }
                phase += 1;
            }
            Some("assistant") if !parts[phase].is_empty() => {
                let raw = crate::protocol::raw_content_text(row);
                let current = parts[phase];
                if raw.is_empty() || !(raw.starts_with(current) || current.starts_with(&raw)) {
                    continue;
                }
                let display = crate::protocol::extract_content_text(row);
                let projected = match project(row, "assistant", &display) {
                    Projection::Hidden | Projection::Notice(..) => String::new(),
                    Projection::Conversation if row.get("display_content").is_some() => display,
                    _ => continue,
                };
                if projected != raw {
                    visible[phase] = Cow::Owned(projected);
                }
            }
            _ => {}
        }
    }
    if visible.iter().all(|p| matches!(p, Cow::Borrowed(_))) {
        return Cow::Borrowed(inflight);
    }
    // Raw offsets stop being valid after text was projected. Recompute the
    // Unicode-scalar cuts only from the accepted, displayable phase strings.
    let mut count = 0;
    let offsets: Vec<_> = visible
        .iter()
        .take(corrections.len())
        .map(|p| {
            count += p.chars().count();
            count
        })
        .collect();
    let mut view = inflight.clone();
    view["assistant"] = Value::String(visible.concat());
    view["correction_offsets"] = serde_json::json!(offsets);
    Cow::Owned(view)
}

pub(crate) fn apply(rows: &mut Vec<ChatMessage>, frame: &Value, running: bool) {
    let inflight = &frame["inflight"];
    let Some(text) = inflight["user"].as_str().filter(|s| !s.trim().is_empty()) else {
        return;
    };
    let error = inflight["error"].as_str().unwrap_or("").trim();
    if !running && error.is_empty() {
        return;
    }
    let corrections: Vec<&str> = inflight["corrections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut text = text.to_owned();
    let mut projection = project(inflight, "user", &text);
    // Inspect only the active user run. A projected/hidden/explicitly human
    // stored row is stronger evidence than the same raw text in a legacy snapshot.
    let durable = frame["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut durable_tail = &[][..];
    for (index, row) in durable
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| matches!(r["role"].as_str(), Some("user" | "human")))
        .take(corrections.len() + 1)
    {
        let raw = crate::protocol::raw_content_text(row);
        if equivalent(&raw, &text) {
            durable_tail = &durable[index + 1..];
            let visible = crate::protocol::extract_content_text(row);
            let durable = project(row, "user", &visible);
            if visible.is_empty() || matches!(durable, Projection::Hidden) {
                return;
            }
            if row["display_kind"].is_string()
                || row.get("display_content").is_some()
                || !row["author"].is_null()
                || row["turn_origin"].is_string()
            {
                projection = durable;
                text = visible;
            }
            break;
        }
        if !corrections.iter().any(|c| equivalent(c, &raw)) {
            break;
        }
    }
    let snapshot = visible_snapshot(inflight, durable_tail, &corrections);
    let inflight = snapshot.as_ref();
    match projection {
        Projection::Hidden => return,
        Projection::Notice(n, body) => {
            let message =
                ChatMessage::plain("inflight-notice".into(), MessageRole::Notice(n), body);
            restore_projected_notice(rows, inflight, running, message);
            return;
        }
        Projection::Conversation => {}
    }
    let text = text.as_str();
    if corrections.iter().any(|s| s.trim().is_empty()) {
        return;
    }
    let mut inputs = vec![text];
    inputs.extend(corrections.iter().copied());
    let reply = inflight["assistant"].as_str().unwrap_or("");
    let chunks = pieces(reply, &corrections, &inflight["correction_offsets"]);
    let mut i = active_start(rows, &inputs, reply).unwrap_or_else(|| {
        rows.push(ChatMessage::plain(
            "inflight-user-0".into(),
            MessageRole::User,
            text.into(),
        ));
        rows.len() - 1
    });
    for (phase, input) in inputs.iter().enumerate() {
        if phase > 0
            && (i >= rows.len()
                || rows[i].role != MessageRole::User
                || !equivalent(&rows[i].text, input))
        {
            rows.insert(
                i,
                ChatMessage::plain(
                    format!("inflight-user-{phase}"),
                    MessageRole::User,
                    (*input).into(),
                ),
            );
        }
        let start = i + 1;
        let end = (start..rows.len())
            .find(|&j| rows[j].role != MessageRole::Assistant)
            .unwrap_or(rows.len());
        let streaming = phase + 1 == inputs.len()
            && running
            && error.is_empty()
            && inflight["streaming"].as_bool().unwrap_or(true);
        i = end + restore_segment(rows, start, end, chunks[phase], streaming, phase);
    }
    if !error.is_empty()
        && !rows[i..]
            .iter()
            .any(|m| matches!(&m.role,MessageRole::Notice(n) if n.kind==Kind::Failed))
    {
        rows.insert(
            i,
            ChatMessage::plain(
                "inflight-error".into(),
                MessageRole::Notice(Notice {
                    kind: Kind::Failed,
                    title: String::new(),
                    process_id: None,
                }),
                error.into(),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::parse_transcript_messages;
    use serde_json::json;
    fn run(frame: &Value) -> Vec<ChatMessage> {
        let mut rows = parse_transcript_messages(frame);
        apply(&mut rows, frame, frame["running"] == true);
        rows
    }
    #[test]
    fn projections_rebuild_unicode_redirects_without_a_second_send() {
        let mut frame = json!({"running":true,"messages":[{"row_id":11,"role":"user","text":"same"},{"row_id":12,"role":"assistant","text":"А😀"},{"row_id":13,"role":"user","text":"same"}],"inflight":{"user":"same","assistant":"А😀Б","streaming":true,"corrections":["same"],"correction_offsets":[2]}});
        let mut rows = run(&frame);
        assert_eq!(
            rows.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["same", "А😀", "same", "Б"]
        );
        assert_eq!(rows[2].saved_row(), Some(13));
        assert!(rows[3].is_streaming);
        apply(&mut rows, &frame, true);
        assert_eq!(rows.len(), 4);
        frame["messages"] = json!([]);
        frame["inflight"]["correction_offsets"] = json!([900]);
        let views = run(&frame);
        assert_eq!(views[1].text, "А😀Б");
        assert_eq!(views[2].text, "same");
        for offsets in [json!([2, 0]), json!(["no"]), json!([1.5]), json!([])] {
            assert_eq!(pieces("А😀Б", &["b", "c"], &offsets), ["А😀Б", "", ""]);
        }
    }
    #[test]
    fn retained_failure_and_stale_partial_never_replace_a_newer_final_answer() {
        let mut f = json!({"running":false,"messages":[{"row_id":2,"role":"user","text":"u"},{"row_id":3,"role":"assistant","text":"half plus"}],"inflight":{"user":"u","assistant":"half","error":"disconnected"}});
        let mut rows = run(&f);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].text, "half plus");
        assert!(!rows[1].is_streaming);
        assert!(matches!(&rows[2].role,MessageRole::Notice(n) if n.kind==Kind::Failed));
        apply(&mut rows, &f, false);
        assert_eq!(rows.len(), 3);
        f["running"] = json!(true);
        f["inflight"]["error"] = Value::Null;
        f["inflight"]["assistant"] = json!("unrelated new reply");
        let rows = run(&f);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[2].text, "u");
        assert_eq!(rows[3].text, "unrelated new reply");
        f["inflight"]["assistant"] = json!("half plus");
        let rows = run(&f);
        assert_eq!(rows.len(), 2);
        assert!(!rows[1].is_streaming);
    }
    #[test]
    fn assistant_model_only_copies_never_return_on_resume() {
        let mut f = serde_json::json!({"running":true,"messages":[{"role":"user","text":"u"},{"row_id":2,"role":"assistant","content":[{"type":"text","text":"private header: raw answer"}],"display_content":"answer"}],"inflight":{"user":"u","assistant":"private header: raw answer"}});
        for snapshot in [
            "private header: raw answer",
            "private header:",
            "private header: raw answer (later)",
        ] {
            f["inflight"]["assistant"] = serde_json::json!(snapshot);
            assert_eq!(
                run(&f).iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
                ["u", "answer"]
            );
        }
        f["messages"][1]["display_content"] = serde_json::json!("");
        assert!(run(&f).iter().all(|m| m.text == "u" || m.text.is_empty()));
        f["messages"][1]
            .as_object_mut()
            .unwrap()
            .remove("display_content");
        f["messages"][1]["display_kind"] = serde_json::json!("hidden");
        assert!(run(&f).iter().all(|m| m.text == "u" || m.text.is_empty()));
        f["inflight"]["assistant"] = serde_json::json!("different response");
        assert_eq!(run(&f).last().unwrap().text, "different response");
        f["inflight"] = serde_json::json!({"user":"u","corrections":["c"],"correction_offsets":[9],"assistant":"phase-oneprivate header: raw answer"});
        f["messages"]
            .as_array_mut()
            .unwrap()
            .insert(1, serde_json::json!({"role":"user","text":"c"}));
        let rows = run(&f);
        assert!(rows.iter().any(|m| m.text == "phase-one"));
        assert!(!rows.iter().any(|m| m.text.contains("private")));
    }
    #[test]
    fn durable_author_and_projected_text_beat_inflight_model_copy() {
        let raw=format!("[IMPORTANT: Background process proc_001122334455 completed normally (exit code 0).\nCommand: fixture\nOutput:\nok]\n\n{FOOTER}");
        let mut f = json!({"running":true,"messages":[{"row_id":1,"role":"user","display_kind":"hidden","content":[{"type":"text","text":raw}]}],"inflight":{"user":raw,"assistant":"partial"}});
        assert!(run(&f).is_empty());
        f["messages"][0]["display_kind"] = json!("steer");
        let rows = run(&f);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].role, MessageRole::User);
        f["messages"][0]["display_content"] = json!("shown");
        let rows = run(&f);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "shown");
        assert_eq!(rows[1].text, "partial");
        let row = |display: Value| {
            let v = json!({"messages":[{"role":"assistant","content":"answer","reasoning":"internal","display_reasoning":display}]});
            parse_transcript_messages(&v)[0].thinking.clone()
        };
        assert_eq!(row(json!("")), "");
        assert_eq!(row(json!("projected")), "projected");
    }
}
