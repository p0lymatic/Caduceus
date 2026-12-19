//! An explicit, bounded snapshot read. This neither attaches a viewer
//! nor gives returned rows authority to replace the live transcript.
use super::{enc, Api};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

pub const LATEST_ROWS: usize = 120;
const READ_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Owner {
    endpoint: reqwest::Url,
    profile: String,
    native: bool,
}

impl Owner {
    pub fn profile(&self) -> &str {
        &self.profile
    }
}

impl Api {
    /// Compare a proven route across reconnects; outstanding requests
    /// still require same_connection, not merely this address.
    /// The endpoint has no userinfo, fragment, or token.
    pub fn saved_history_owner(&self) -> Option<Owner> {
        (!self.profile.trim().is_empty()).then(|| Owner {
            endpoint: self.inner.origin.clone(),
            profile: self.profile.clone(),
            native: self.native(),
        })
    }

    pub async fn read_saved_history(&self, id: &str) -> Result<Snapshot, Error> {
        if self.saved_history_owner().is_none() {
            return Err(Error::Owner);
        }
        let route = path(id).ok_or(Error::Owner)?;
        let bytes = self
            .bytes(&route, READ_LIMIT)
            .await
            .map_err(|_| Error::Read)?;
        decode(&bytes, id, &self.profile)
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 512
        && !matches!(id, "." | "..")
        && !id.chars().any(char::is_control)
}

fn path(id: &str) -> Option<String> {
    valid_id(id).then(|| {
        format!(
        "/api/sessions/{}/messages?order=latest&offset=0&limit={LATEST_ROWS}&inline_images=false",
        enc(id)
    )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Read,
    Owner,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Notice,
}

#[derive(Debug)]
pub struct Excerpt {
    pub role: Role,
    pub text: String,
    pub clipped: bool,
}

#[derive(Debug)]
pub struct Snapshot {
    pub excerpts: Vec<Excerpt>,
}

#[derive(Deserialize)]
struct WirePage {
    #[serde(default)]
    ok: Option<bool>,
    session_id: String,
    profile: String,
    messages: Vec<Value>,
    pagination: Pagination,
}

#[derive(Deserialize)]
struct Pagination {
    order: String,
    offset: usize,
    limit: usize,
    returned: usize,
}

fn decode(bytes: &[u8], id: &str, profile: &str) -> Result<Snapshot, Error> {
    if bytes.len() > READ_LIMIT {
        return Err(Error::Invalid);
    }
    let page: WirePage = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    if page.ok == Some(false) {
        return Err(Error::Read);
    }
    if profile.trim().is_empty()
        || page.profile != profile
        || !valid_id(id)
        || page.session_id != id
    {
        return Err(Error::Owner);
    }
    let count = page.messages.len();
    let Pagination {
        order,
        offset,
        limit,
        returned,
    } = page.pagination;
    if order != "latest"
        || offset != 0
        || limit != LATEST_ROWS
        || count > limit
        || returned != count
    {
        return Err(Error::Invalid);
    }

    let mut ids = HashSet::with_capacity(count);
    let mut excerpts = Vec::new();
    for row in &page.messages {
        // This endpoint can resolve an ID or return physical ancestors.
        // Neither is permission to display a different chat in this view.
        if row["session_id"].as_str() != Some(id) {
            return Err(Error::Owner);
        }
        let row_id = row["id"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or(Error::Invalid)?;
        if !ids.insert(row_id)
            || row
                .get("row_id")
                .is_some_and(|alias| alias.as_u64() != Some(row_id))
        {
            return Err(Error::Invalid);
        }
        let role = row["role"].as_str().ok_or(Error::Invalid)?;
        if let Some(excerpt) = display_excerpt(row, role)? {
            excerpts.push(excerpt);
        }
    }
    Ok(Snapshot { excerpts })
}

fn display_excerpt(row: &Value, role: &str) -> Result<Option<Excerpt>, Error> {
    use crate::transcript::Projection;
    // Keep tool internals, system context, attachments and reasoning out
    // of this plain conversation preview.
    if matches!(role, "tool" | "system") {
        return Ok(None);
    }
    let role_kind = match role {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return Err(Error::Invalid),
    };
    let text = crate::protocol::extract_content_text(row);
    let (kind, body) = match crate::transcript::project(row, role, &text) {
        Projection::Hidden => return Ok(None),
        Projection::Notice(notice, body) => {
            // Include the classified notice title in the same plain, bounded excerpt.
            let shown = match (notice.title.as_str(), body.trim()) {
                ("", _) => body,
                (_, "") => notice.title,
                (title, details) if title == details => body,
                (title, _) => format!("{title}\n\n{body}"),
            };
            (Role::Notice, shown)
        }
        Projection::Conversation => (role_kind, text),
    };
    if body.trim().is_empty() {
        return Ok(None);
    }
    let (text, clipped) = excerpt(&body);
    Ok(Some(Excerpt {
        role: kind,
        text,
        clipped,
    }))
}

fn excerpt(input: &str) -> (String, bool) {
    // Limit both layout work and single long lines. Replacing controls is
    // display-only; this snapshot has no raw-copy or link launch action.
    let mut text = String::new();
    let mut lines = 1;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        let c = match c {
            '\r' => '\n',
            '\n' | '\t' => c,
            c if c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') =>
            {
                '�'
            }
            _ => c,
        };
        if text.len() + c.len_utf8() > 6144 || (c == '\n' && lines == 28) {
            return (text, true);
        }
        lines += usize::from(c == '\n');
        text.push(c);
    }
    (text, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({"profile":"demo","session_id":"fixture-full",
        "pagination":{"order":"latest","offset":0,"limit":120,"returned":5},
        "messages":[
            {"id":41,"session_id":"fixture-full","role":"user","content":"first"},
            {"id":42,"session_id":"fixture-full","role":"tool","content":"not a reply"},
            {"id":46,"session_id":"fixture-full","role":"assistant","content":"model text","display_content":"<b>literal</b>","reasoning":"not displayed"},
            {"id":49,"session_id":"fixture-full","role":"user","display_kind":"process_complete","content":"system output"},
            {"id":51,"session_id":"fixture-full","role":"assistant","display_kind":"hidden","content":"hidden"}
        ]})
    }
    fn parse(value: Value) -> Result<Snapshot, Error> {
        decode(value.to_string().as_bytes(), "fixture-full", "demo")
    }

    #[test]
    fn exact_owner_and_physical_rows_project_only_visible_conversation() {
        let page = parse(fixture()).unwrap();
        assert_eq!(
            page.excerpts
                .iter()
                .map(|e| (e.role, e.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (Role::User, "first"),
                (Role::Assistant, "<b>literal</b>"),
                (Role::Notice, "system output")
            ]
        );
        for key in ["profile", "session_id"] {
            let mut other = fixture();
            other[key] = json!("foreign");
            assert_eq!(parse(other).unwrap_err(), Error::Owner);
            let mut omitted = fixture();
            omitted.as_object_mut().unwrap().remove(key);
            assert_eq!(parse(omitted).unwrap_err(), Error::Invalid);
        }
        let mut ancestor = fixture();
        ancestor["messages"][0]["session_id"] = json!("compression-parent");
        assert_eq!(parse(ancestor).unwrap_err(), Error::Owner);
        assert!(decode(fixture().to_string().as_bytes(), "fixture-full", "").is_err());
    }

    #[test]
    fn title_only_machine_notice_keeps_its_role_next_to_similar_human_text() {
        let mut page = fixture();
        page["messages"][0]["content"] = json!("I wrote that the background check timed out.");
        page["messages"][0]["display_text"] = json!("Background check timed out");
        page["messages"][3]["display_content"] = json!("");
        page["messages"][3]["display_metadata"] =
            json!({"display_text":"Background check timed out"});
        page["messages"][4]["display_kind"] = json!("process_complete");
        page["messages"][4]["display_metadata"] =
            json!({"model_only":true,"display_text":"hidden title"});

        let page = parse(page).unwrap();
        assert_eq!(
            page.excerpts
                .iter()
                .map(|e| (e.role, e.text.as_str(), e.clipped))
                .collect::<Vec<_>>(),
            [
                (
                    Role::User,
                    "I wrote that the background check timed out.",
                    false
                ),
                (Role::Assistant, "<b>literal</b>", false),
                (Role::Notice, "Background check timed out", false),
            ]
        );
    }

    #[test]
    fn notice_excerpt_preserves_body_only_and_never_repeats_identical_copy() {
        for (title, body, expected) in [
            (" ", " \t", None),
            ("", "Existing detail", Some("Existing detail")),
            ("Check failed", " Check failed ", Some(" Check failed ")),
            (
                "Check failed",
                "No results were returned.",
                Some("Check failed\n\nNo results were returned."),
            ),
        ] {
            let row =
                json!({"display_kind":"internal_notification","display_text":title,"content":body});
            let actual = display_excerpt(&row, "user").unwrap();
            assert_eq!(
                actual
                    .as_ref()
                    .map(|e| (e.role, e.text.as_str(), e.clipped)),
                expected.map(|text| (Role::Notice, text, false)),
            );
        }
    }

    #[test]
    fn notice_title_and_detail_share_existing_plain_excerpt_limits() {
        let mut row = json!({
            "display_kind":"internal_notification",
            "display_text":"<status>\u{202e}",
            "content":"🙂".repeat(2000),
        });
        let displayed = display_excerpt(&row, "user").unwrap().unwrap();
        assert_eq!(displayed.role, Role::Notice);
        assert!(displayed.text.starts_with("<status>�\n\n🙂"));
        assert!(displayed.clipped && displayed.text.len() <= 6144);
        assert!(displayed.text.len() + '🙂'.len_utf8() > 6144);

        row["content"] = json!("Detail.\n".repeat(30));
        let displayed = display_excerpt(&row, "user").unwrap().unwrap();
        assert!(displayed.text.starts_with("<status>�\n\nDetail."));
        assert!(displayed.clipped && displayed.text.lines().count() == 28);
    }

    #[test]
    fn inconsistent_page_has_no_empty_success_or_partial_preview() {
        for (key, bad) in [
            ("returned", json!(6)),
            ("limit", json!(119)),
            ("offset", json!(1)),
            ("order", json!("oldest")),
        ] {
            let mut invalid = fixture();
            invalid["pagination"][key] = bad;
            assert_eq!(parse(invalid).unwrap_err(), Error::Invalid);
        }
        for (key, bad) in [
            ("id", json!(41)),
            ("id", json!(0)),
            ("id", json!("42")),
            ("row_id", json!(99)),
            ("role", json!("unknown")),
        ] {
            let mut invalid = fixture();
            invalid["messages"][1][key] = bad;
            assert_eq!(parse(invalid).unwrap_err(), Error::Invalid);
        }
        for (ok, expected) in [
            (json!(false), Error::Read),
            (json!("false"), Error::Invalid),
        ] {
            let mut rejected = fixture();
            rejected["ok"] = ok;
            assert_eq!(parse(rejected).unwrap_err(), expected);
        }
        let mut too_many = fixture();
        too_many["messages"] = json!(vec![json!({"id":1}); 121]);
        too_many["pagination"]["returned"] = json!(121);
        assert_eq!(parse(too_many).unwrap_err(), Error::Invalid);
        let mut empty = fixture();
        empty["messages"] = json!([]);
        empty["pagination"]["returned"] = json!(0);
        assert!(parse(empty).unwrap().excerpts.is_empty());
    }

    #[test]
    fn single_component_and_plain_utf8_budget_are_bounded() {
        assert_eq!(path("chat %20 / 雪").as_deref(),
            Some("/api/sessions/chat%20%2520%20%2F%20%E9%9B%AA/messages?order=latest&offset=0&limit=120&inline_images=false"));
        for invalid in ["", "..", "\x00"] {
            assert!(path(invalid).is_none());
        }
        assert_eq!(excerpt("line\r\nA\0\u{202e}"), ("line\nA��".into(), false));
        let (body, clipped) = excerpt(&"雪😀".repeat(2000));
        assert!(clipped && body.len() <= 6144 && body.is_char_boundary(body.len()));
        let (lines, clipped) = excerpt(&"line\n".repeat(40));
        assert!(clipped && lines.lines().count() == 28);
        assert!(decode(&vec![0; READ_LIMIT + 1], "a", "demo").is_err());
    }
}
