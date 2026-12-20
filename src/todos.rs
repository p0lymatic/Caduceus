//! Live agent task checklist state, matching Hermes Desktop's `todo_list` contract.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

impl TodoStatus {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "completed" => Some(Self::Completed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: TodoStatus,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoList {
    pub items: Vec<TodoItem>,
    pub revision: Option<u64>,
}

pub fn is_todo_tool_name(name: &str) -> bool {
    matches!(name, "todo_list" | "todo")
}

fn parse_array(values: &[Value]) -> Vec<TodoItem> {
    values
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let status = TodoStatus::parse(obj.get("status")?.as_str()?)?;
            let id = obj.get("id")?.as_str()?.trim();
            let content = obj.get("content")?.as_str()?.trim();
            if id.is_empty() || content.is_empty() {
                return None;
            }
            let parent = obj
                .get("parent")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|p| !p.is_empty() && *p != id)
                .map(str::to_string);
            Some(TodoItem {
                id: id.to_string(),
                content: content.to_string(),
                status,
                parent,
            })
        })
        .collect()
}

fn parse_todos_depth(value: &Value, depth: u8) -> Option<Vec<TodoItem>> {
    if depth > 2 {
        return None;
    }
    match value {
        Value::Array(arr) => Some(parse_array(arr)),
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parsed: Value = serde_json::from_str(trimmed).ok()?;
            parse_todos_depth(&parsed, depth + 1)
        }
        Value::Object(obj) => obj
            .get("todos")
            .and_then(|v| parse_todos_depth(v, depth + 1)),
        _ => None,
    }
}

pub fn parse_todos(value: &Value) -> Option<Vec<TodoItem>> {
    parse_todos_depth(value, 0)
}

fn parse_revision_depth(value: &Value, depth: u8) -> Option<u64> {
    if depth > 2 {
        return None;
    }
    match value {
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parsed: Value = serde_json::from_str(trimmed).ok()?;
            parse_revision_depth(&parsed, depth + 1)
        }
        Value::Object(obj) => {
            if let Some(rev) = obj.get("revision").and_then(Value::as_u64) {
                return Some(rev);
            }
            obj.get("result")
                .and_then(|v| parse_revision_depth(v, depth + 1))
        }
        _ => None,
    }
}

pub fn parse_revision(value: &Value) -> Option<u64> {
    parse_revision_depth(value, 0)
}

struct TodoPatch {
    id: String,
    content: Option<String>,
    status: TodoStatus,
}

fn parse_patch_depth(value: &Value, depth: u8) -> Option<Vec<TodoPatch>> {
    if depth > 2 {
        return None;
    }
    match value {
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|item| {
                    let obj = item.as_object()?;
                    let status = TodoStatus::parse(obj.get("status")?.as_str()?)?;
                    let id = obj.get("id")?.as_str()?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    let content = obj
                        .get("content")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    Some(TodoPatch {
                        id: id.to_string(),
                        content,
                        status,
                    })
                })
                .collect(),
        ),
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parsed: Value = serde_json::from_str(trimmed).ok()?;
            parse_patch_depth(&parsed, depth + 1)
        }
        Value::Object(obj) => obj
            .get("todos")
            .and_then(|v| parse_patch_depth(v, depth + 1)),
        _ => None,
    }
}

pub fn apply_merge_patch(current: &[TodoItem], args: &Value) -> Option<Vec<TodoItem>> {
    if args.get("merge").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let patches = parse_patch_depth(args, 0)?;
    if patches.is_empty() {
        return None;
    }
    let mut next = current.to_vec();
    let mut index_by_id: HashMap<String, usize> = next
        .iter()
        .enumerate()
        .map(|(i, item)| (item.id.clone(), i))
        .collect();
    for patch in patches {
        if let Some(&idx) = index_by_id.get(&patch.id) {
            if let Some(content) = patch.content {
                next[idx].content = content;
            }
            next[idx].status = patch.status;
        } else {
            let idx = next.len();
            next.push(TodoItem {
                id: patch.id.clone(),
                content: patch.content.unwrap_or_else(|| "(no description)".into()),
                status: patch.status,
                parent: None,
            });
            index_by_id.insert(patch.id, idx);
        }
    }
    Some(next)
}

/// Depth-first traversal yielding `(item, depth)` with parents before children.
/// Dangling or cyclic parents degrade cleanly to depth 0 without dropping items.
pub fn todo_tree(items: &[TodoItem]) -> Vec<(&TodoItem, usize)> {
    let ids: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let mut children: HashMap<&str, Vec<&TodoItem>> = HashMap::new();
    let mut roots = Vec::new();
    for item in items {
        if let Some(parent) = item.parent.as_deref() {
            if parent != item.id && ids.contains(parent) {
                children.entry(parent).or_default().push(item);
                continue;
            }
        }
        roots.push(item);
    }

    let mut out = Vec::with_capacity(items.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(items.len());

    fn walk<'a>(
        item: &'a TodoItem,
        depth: usize,
        children: &HashMap<&str, Vec<&'a TodoItem>>,
        seen: &mut HashSet<&'a str>,
        out: &mut Vec<(&'a TodoItem, usize)>,
    ) {
        if !seen.insert(item.id.as_str()) {
            return;
        }
        out.push((item, depth));
        if let Some(kids) = children.get(item.id.as_str()) {
            for kid in kids {
                walk(kid, depth + 1, children, seen, out);
            }
        }
    }

    for root in roots {
        walk(root, 0, &children, &mut seen, &mut out);
    }
    for item in items {
        if !seen.contains(item.id.as_str()) {
            walk(item, 0, &children, &mut seen, &mut out);
        }
    }
    out
}

/// `(completed, non_cancelled_total)`.
pub fn progress_counts(items: &[TodoItem]) -> (usize, usize) {
    let mut done = 0usize;
    let mut total = 0usize;
    for item in items {
        if item.status != TodoStatus::Cancelled {
            total += 1;
            if item.status == TodoStatus::Completed {
                done += 1;
            }
        }
    }
    (done, total)
}

pub fn progress_label(items: &[TodoItem]) -> Option<String> {
    let (done, total) = progress_counts(items);
    (total > 0).then(|| format!("{done}/{total}"))
}

pub fn is_active(items: &[TodoItem]) -> bool {
    items
        .iter()
        .any(|i| matches!(i.status, TodoStatus::Pending | TodoStatus::InProgress))
}

impl TodoList {
    fn accept_revision(&mut self, rev: Option<u64>) -> bool {
        let Some(new_rev) = rev else {
            return true;
        };
        if self.revision.is_some_and(|cur| new_rev < cur) {
            return false;
        }
        self.revision = Some(new_rev);
        true
    }

    pub fn apply_snapshot(&mut self, value: &Value, running: bool) -> bool {
        let Some(items) = parse_todos(value) else {
            return false;
        };
        let revision = parse_revision(value);
        // Ignore an unused default store `{todos: [], revision: 0}`.
        if items.is_empty() && revision.unwrap_or(0) == 0 {
            return false;
        }
        if !self.accept_revision(revision) {
            return false;
        }
        let next = if !running && is_active(&items) {
            Vec::new()
        } else {
            items
        };
        if self.items == next {
            return false;
        }
        self.items = next;
        true
    }

    pub fn apply_tool_event(&mut self, args: Option<&Value>, result: Option<&Value>) -> bool {
        if let Some(res) = result {
            if let Some(items) = parse_todos(res) {
                let revision = parse_revision(res);
                if !self.accept_revision(revision) {
                    return false;
                }
                if self.items == items {
                    return false;
                }
                self.items = items;
                return true;
            }
        }
        let Some(args) = args else {
            return false;
        };
        let next = apply_merge_patch(&self.items, args).or_else(|| parse_todos(args));
        let Some(items) = next else {
            return false;
        };
        if self.items == items {
            return false;
        }
        self.items = items;
        true
    }

    pub fn clear_stale_active(&mut self) -> bool {
        if is_active(&self.items) {
            self.items.clear();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_arrays_json_strings_and_nested_objects() {
        let expected = vec![
            TodoItem {
                id: "1".into(),
                content: "Inspect code".into(),
                status: TodoStatus::Completed,
                parent: None,
            },
            TodoItem {
                id: "2".into(),
                content: "Write tests".into(),
                status: TodoStatus::InProgress,
                parent: Some("1".into()),
            },
        ];
        let raw = json!([
            {"id": " 1 ", "content": " Inspect code ", "status": "completed", "parent": "1"},
            {"id": "2", "content": "Write tests", "status": "in_progress", "parent": "1"},
            {"id": "", "content": "Skip empty id", "status": "pending"},
            {"id": "3", "content": "Skip bad status", "status": "unknown"}
        ]);
        assert_eq!(parse_todos(&raw), Some(expected.clone()));
        assert_eq!(parse_todos(&json!({"todos": raw})), Some(expected.clone()));
        assert_eq!(
            parse_todos(&json!(
                serde_json::to_string(&json!({"todos": raw})).unwrap()
            )),
            Some(expected)
        );
    }

    #[test]
    fn merge_patch_updates_existing_and_appends_new() {
        let current = vec![
            TodoItem {
                id: "a".into(),
                content: "First".into(),
                status: TodoStatus::Pending,
                parent: None,
            },
            TodoItem {
                id: "b".into(),
                content: "Second".into(),
                status: TodoStatus::Pending,
                parent: None,
            },
        ];
        let patch = json!({
            "merge": true,
            "todos": [
                {"id": "a", "status": "completed"},
                {"id": "c", "content": "Third", "status": "in_progress"}
            ]
        });
        let merged = apply_merge_patch(&current, &patch).unwrap();
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].content, "First");
        assert_eq!(merged[0].status, TodoStatus::Completed);
        assert_eq!(merged[1].status, TodoStatus::Pending);
        assert_eq!(merged[2].content, "Third");
        assert_eq!(merged[2].status, TodoStatus::InProgress);
    }

    #[test]
    fn todo_tree_handles_nesting_dangling_parents_and_cycles() {
        let items = vec![
            TodoItem {
                id: "child".into(),
                content: "Child".into(),
                status: TodoStatus::Pending,
                parent: Some("root".into()),
            },
            TodoItem {
                id: "root".into(),
                content: "Root".into(),
                status: TodoStatus::InProgress,
                parent: None,
            },
            TodoItem {
                id: "orphan".into(),
                content: "Orphan".into(),
                status: TodoStatus::Pending,
                parent: Some("missing".into()),
            },
            TodoItem {
                id: "x".into(),
                content: "Cycle X".into(),
                status: TodoStatus::Pending,
                parent: Some("y".into()),
            },
            TodoItem {
                id: "y".into(),
                content: "Cycle Y".into(),
                status: TodoStatus::Pending,
                parent: Some("x".into()),
            },
        ];
        let walked: Vec<_> = todo_tree(&items)
            .into_iter()
            .map(|(i, d)| (i.id.as_str(), d))
            .collect();
        assert_eq!(
            walked,
            vec![("root", 0), ("child", 1), ("orphan", 0), ("x", 0), ("y", 1)]
        );
    }

    #[test]
    fn snapshot_guards_unused_store_revisions_and_idle_hydration() {
        let mut list = TodoList::default();
        assert!(!list.apply_snapshot(&json!({"todos": [], "revision": 0}), true));
        assert!(list.revision.is_none());

        let active_snap = json!({
            "todos": [{"id": "1", "content": "Run", "status": "in_progress"}],
            "revision": 3
        });
        assert!(list.apply_snapshot(&active_snap, true));
        assert_eq!(list.revision, Some(3));
        assert_eq!(list.items.len(), 1);

        let stale_snap = json!({
            "todos": [{"id": "1", "content": "Old", "status": "completed"}],
            "revision": 2
        });
        assert!(!list.apply_snapshot(&stale_snap, true));
        assert_eq!(list.items[0].content, "Run");

        let idle_active_snap = json!({
            "todos": [{"id": "1", "content": "Run", "status": "pending"}],
            "revision": 4
        });
        assert!(list.apply_snapshot(&idle_active_snap, false));
        assert!(list.items.is_empty());
        assert_eq!(list.revision, Some(4));

        let idle_done_snap = json!({
            "todos": [
                {"id": "1", "content": "Done", "status": "completed"},
                {"id": "2", "content": "Drop", "status": "cancelled"}
            ],
            "revision": 5
        });
        assert!(list.apply_snapshot(&idle_done_snap, false));
        assert_eq!(progress_counts(&list.items), (1, 1));
    }

    #[test]
    fn tool_events_and_turn_end_cleanup() {
        let mut list = TodoList::default();
        assert!(is_todo_tool_name("todo_list"));
        assert!(is_todo_tool_name("todo"));
        assert!(!is_todo_tool_name("bash"));

        let args = json!({"todos": [{"id": "1", "content": "Step A", "status": "pending"}]});
        assert!(list.apply_tool_event(Some(&args), None));
        assert_eq!(list.items.len(), 1);

        let patch = json!({"merge": true, "todos": [{"id": "1", "status": "completed"}]});
        assert!(list.apply_tool_event(Some(&patch), None));
        assert!(!list.clear_stale_active());
        assert_eq!(list.items.len(), 1);

        let active_result = json!({
            "revision": 2,
            "todos": [{"id": "1", "content": "Step A", "status": "in_progress"}]
        });
        assert!(list.apply_tool_event(Some(&args), Some(&active_result)));
        assert!(list.clear_stale_active());
        assert!(list.items.is_empty());
    }

    #[test]
    fn progress_label_formats_non_cancelled_counts() {
        assert_eq!(progress_label(&[]), None);
        let cancelled = vec![TodoItem {
            id: "1".into(),
            content: "Drop".into(),
            status: TodoStatus::Cancelled,
            parent: None,
        }];
        assert_eq!(progress_label(&cancelled), None);
        let partial = vec![
            TodoItem {
                id: "1".into(),
                content: "A".into(),
                status: TodoStatus::Completed,
                parent: None,
            },
            TodoItem {
                id: "2".into(),
                content: "B".into(),
                status: TodoStatus::InProgress,
                parent: None,
            },
            TodoItem {
                id: "3".into(),
                content: "C".into(),
                status: TodoStatus::Pending,
                parent: None,
            },
            TodoItem {
                id: "4".into(),
                content: "D".into(),
                status: TodoStatus::Cancelled,
                parent: None,
            },
        ];
        assert_eq!(progress_label(&partial), Some("1/3".into()));
        let done = vec![
            TodoItem {
                id: "1".into(),
                content: "A".into(),
                status: TodoStatus::Completed,
                parent: None,
            },
            TodoItem {
                id: "2".into(),
                content: "B".into(),
                status: TodoStatus::Completed,
                parent: None,
            },
        ];
        assert_eq!(progress_label(&done), Some("2/2".into()));
    }
}
