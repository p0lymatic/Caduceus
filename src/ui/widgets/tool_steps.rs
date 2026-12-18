//! An optional compact presentation of known quiet activity. It only groups
//! the ordered tool rows of one assistant message, not missing text segments.
use super::{build_tool_card, ExpandedCards, ToolFocus, ToolSource, ToolSurface};
use crate::i18n::ResolvedLang;
use crate::state::{AppState, ChatMessage, ToolCallItem, ToolRunScope, ToolStatus};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

fn quiet(tool: &ToolCallItem) -> bool {
    tool.status == ToolStatus::Done
        && tool.run_scope != ToolRunScope::Unbound
        && !tool.tool_id.is_empty()
        && matches!(
            tool.name.as_str(),
            "read_file" | "search_files" | "skill_view" | "web_search" | "web_extract"
        )
        && tool
            .result_text
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
}

fn run_at(tools: &[ToolCallItem], start: usize) -> Range<usize> {
    let scope = tools[start].run_scope;
    let count = tools[start..]
        .iter()
        .take_while(|t| t.run_scope == scope && quiet(t))
        .count();
    start..start + count.max(1)
}

/// Only visited disclosures are recorded; a separately collapsed group
/// never reopens just because it had a previously-open child. Bounded and
/// keyed by the same origin/profile/session/message as individual cards.
#[derive(Clone, Default)]
pub(in crate::ui) struct StepDisclosures(Rc<RefCell<VecDeque<(String, bool)>>>);

impl StepDisclosures {
    fn get(&self, key: &str) -> Option<bool> {
        self.0.borrow().iter().find(|(k, _)| k == key).map(|p| p.1)
    }

    fn put(&self, key: &str, open: bool) {
        let mut states = self.0.borrow_mut();
        if let Some(at) = states.iter().position(|(k, _)| k == key) {
            states.remove(at);
        }
        if states.len() == 128 {
            states.pop_front();
        }
        states.push_back((key.into(), open));
    }
}

pub(in crate::ui) struct ToolSteps<'a> {
    pub state: &'a Rc<RefCell<AppState>>,
    pub session: &'a str,
    pub message: &'a ChatMessage,
    pub lang: ResolvedLang,
    pub expanded: &'a ExpandedCards,
    pub steps: &'a StepDisclosures,
    pub previous_focus: Option<&'a ToolFocus>,
}

impl ToolSteps<'_> {
    pub fn append(self, row: &gtk4::Box) {
        let tools = &self.message.tools;
        let mut i = 0;
        while i < tools.len() {
            let span = run_at(tools, i);
            let anchor = ToolSource::new(
                self.state,
                ToolSurface::Chat,
                self.session,
                &self.message.id,
                i,
                &tools[i].tool_id,
            );
            let end = span.end;
            if span.len() > 1 {
                row.append(&StepsSource { anchor, span }.build(
                    self.lang,
                    self.expanded,
                    self.steps,
                    self.previous_focus,
                    tools,
                ));
            } else {
                row.append(&build_tool_card(
                    &tools[i],
                    self.lang,
                    anchor,
                    self.expanded,
                ));
            }
            i = end;
        }
    }
}

struct StepsSource {
    anchor: ToolSource,
    span: Range<usize>,
}
impl StepsSource {
    fn key(&self) -> String {
        // Count is not identity: appending the next quiet tool must keep a
        // live disclosure and its focused child open.
        format!("steps-{}", self.anchor.key())
    }

    fn same_run(&self, tools: &[ToolCallItem]) -> bool {
        self.span.end <= tools.len()
            && self.span.start.checked_sub(1).is_none_or(|prev| {
                tools[prev].run_scope != tools[self.span.start].run_scope || !quiet(&tools[prev])
            })
            && run_at(tools, self.span.start) == self.span
    }

    fn body(&self, lang: ResolvedLang, expanded: &ExpandedCards) -> Option<gtk4::Box> {
        self.anchor
            .with_current_message(|message| {
                if !self.same_run(&message.tools) {
                    return None;
                }
                let body = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(4)
                    .css_classes(["tool-steps-body"])
                    .build();
                for index in self.span.clone() {
                    let tool = &message.tools[index];
                    body.append(&build_tool_card(
                        tool,
                        lang,
                        self.anchor.at(index, tool),
                        expanded,
                    ));
                }
                Some(body)
            })
            .flatten()
    }

    fn contains_key(&self, tools: &[ToolCallItem], prefix: &str, key: &str) -> bool {
        let Some((index, _)) = key
            .strip_prefix(prefix)
            .and_then(|tail| tail.split_once(':'))
        else {
            return false;
        };
        let Ok(index) = index.parse::<usize>() else {
            return false;
        };
        self.span.contains(&index) && self.anchor.at(index, &tools[index]).key() == key
    }

    fn build(
        self,
        lang: ResolvedLang,
        expanded: &ExpandedCards,
        steps: &StepDisclosures,
        previous_focus: Option<&ToolFocus>,
        tools: &[ToolCallItem],
    ) -> gtk4::Box {
        let key = self.key();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["tool-card", "tool-steps"])
            .build();
        card.set_widget_name(&key);
        let text = format!(
            "{} · {}",
            lang.t("Шаги", "Steps", "Schritte"),
            self.span.len()
        );
        let header = gtk4::Button::builder()
            .tooltip_text(&text)
            .css_classes(["flat", "tool-card-header", "tool-steps-disclosure"])
            .build();
        header.update_property(&[
            gtk4::accessible::Property::Label(&text),
            gtk4::accessible::Property::Description(lang.t(
                "Успешные действия чтения и поиска",
                "Successful read and search calls",
                "Erfolgreiche Lese- und Suchaufrufe",
            )),
        ]);
        let label = gtk4::Label::builder()
            .label(&text)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["tool-name"])
            .build();
        let chevron = gtk4::Image::builder()
            .icon_name("pan-end-symbolic")
            .css_classes(["tool-chevron"])
            .build();
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.append(&chevron);
        row.append(
            &gtk4::Image::builder()
                .icon_name("view-list-symbolic")
                .css_classes(["tool-icon"])
                .build(),
        );
        row.append(&label);
        header.set_child(Some(&row));
        card.append(&header);
        let rev = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(150)
            .build();
        card.append(&rev);

        // A live lone tool can become a group on the next completion.
        // If that tool was focused/open, keep it reachable on the already
        // in-progress inspection. This is separate from explicit Collapse.
        let prefix = self.anchor.key_prefix();
        let preserve_focus = previous_focus.is_some_and(|focus| {
            focus.belongs_to(&key, |key| self.contains_key(tools, &prefix, key))
        });
        let open = preserve_focus
            || steps.get(&key).unwrap_or_else(|| {
                expanded
                    .borrow()
                    .iter()
                    .any(|k| self.contains_key(tools, &prefix, k))
            });
        let shown = open
            && self.body(lang, expanded).is_some_and(|body| {
                rev.set_child(Some(&body));
                true
            });
        if shown {
            steps.put(&key, true);
            chevron.add_css_class("expanded");
        }
        rev.set_reveal_child(shown);
        header.update_state(&[gtk4::accessible::State::Expanded(Some(shown))]);
        rev.connect_child_revealed_notify(|revealer| {
            if !revealer.reveals_child() && !revealer.is_child_revealed() {
                revealer.set_child(None::<&gtk4::Widget>);
            }
        });

        let states = steps.clone();
        let expanded = expanded.clone();
        let rev_weak = rev.downgrade();
        header.connect_clicked(move |header| {
            let Some(rev) = rev_weak.upgrade().filter(|_| header.is_mapped()) else {
                return;
            };
            let open = !rev.reveals_child();
            if open {
                if let Some(body) = rev.child() {
                    if !self
                        .anchor
                        .with_current_message(|m| self.same_run(&m.tools))
                        .unwrap_or(false)
                    {
                        return;
                    }
                    body.set_sensitive(true);
                } else {
                    let Some(body) = self.body(lang, &expanded) else {
                        return;
                    };
                    rev.set_child(Some(&body));
                }
                chevron.add_css_class("expanded");
            } else {
                header.grab_focus();
                if let Some(body) = rev.child() {
                    body.set_sensitive(false);
                }
                chevron.remove_css_class("expanded");
            }
            states.put(&key, open);
            header.update_state(&[gtk4::accessible::State::Expanded(Some(open))]);
            rev.set_reveal_child(open);
            if !open && !rev.is_child_revealed() {
                rev.set_child(None::<&gtk4::Widget>);
            }
        });
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, status: ToolStatus, receipt: Option<&str>) -> ToolCallItem {
        ToolCallItem {
            tool_id: "stable-id".into(),
            run_scope: ToolRunScope::Live,
            name: name.into(),
            args_text: String::new(),
            result_text: receipt.map(str::to_owned),
            status,
            duration_s: None,
        }
    }

    #[test]
    fn only_adjacent_explicit_safe_receipts_form_a_run() {
        let yes = item("read_file", ToolStatus::Done, Some("result"));
        let also = item("web_search", ToolStatus::Done, Some("result"));
        let mut no_id = yes.clone();
        no_id.tool_id.clear();
        let tools = [
            yes.clone(),
            also.clone(),
            item("read_file", ToolStatus::Running, None),
            yes.clone(),
            item("read_file", ToolStatus::Unknown, None),
            yes.clone(),
            item("read_file", ToolStatus::Unverified, Some("unproven")),
            item("read_file", ToolStatus::Unverified, None),
            item("read_file", ToolStatus::LegacyError, Some("legacy")),
            item("read_file", ToolStatus::Error, Some("failed")),
            item("read_file", ToolStatus::Done, None),
            item("read_file", ToolStatus::Done, Some(" \n")),
            item("write_file", ToolStatus::Done, Some("saved")),
            item("clarify", ToolStatus::Done, Some("answer")),
            item("terminal", ToolStatus::Done, Some("ok")),
            item("wrapper_read_file", ToolStatus::Done, Some("ok")),
            no_id,
            yes,
            also,
        ];
        let mut at = 0;
        let mut runs = vec![];
        while at < tools.len() {
            let span = run_at(&tools, at);
            at = span.end;
            if span.len() > 1 {
                runs.push(span);
            }
        }
        assert_eq!(runs, [0..2, 17..19]);
    }

    #[test]
    fn exact_saved_tool_declarations_keep_blank_assistant_boundaries() {
        use serde_json::json;
        let projected = crate::protocol::parse_transcript_messages(&json!({"messages":[
            {"row_id":31,"role":"assistant","content":"first response",
                "tool_calls":[{"id":"one","function":{"name":"read_file","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"one","name":"read_file","is_error":false,"content":"first receipt"},
            {"row_id":32,"role":"assistant","content":null,
                "tool_calls":[{"id":"two","function":{"name":"read_file","arguments":"{}"}},{"id":"three","function":{"name":"search_files","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"two","name":"read_file","is_error":false,"content":"second receipt"},
            {"role":"tool","tool_call_id":"three","name":"search_files","is_error":false,"content":"third receipt"},
            {"role":"tool","tool_call_id":"orphan","name":"read_file","is_error":false,"content":"unproven"},
            {"role":"assistant","content":null},
            {"role":"tool","tool_call_id":"three","name":"search_files","is_error":false,"content":"earlier reused id"},
        ]}));
        // Same existing projection, different proven raw owners: 1 + 2 + 1 + 1, never 5.
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].saved_row(), Some(31));
        let tools = &projected[0].tools;
        assert_eq!(
            tools.iter().map(|t| t.run_scope).collect::<Vec<_>>(),
            [
                ToolRunScope::HistoryAssistant(0),
                ToolRunScope::HistoryAssistant(2),
                ToolRunScope::HistoryAssistant(2),
                ToolRunScope::Unbound,
                ToolRunScope::Unbound
            ]
        );
        assert_eq!(run_at(tools, 0), 0..1);
        assert_eq!(run_at(tools, 1), 1..3);
        assert_eq!(run_at(tools, 3), 3..4);
        assert_eq!(run_at(tools, 4), 4..5);
    }

    #[test]
    fn disclosure_identity_includes_its_origin_profile_session_and_assistant_row() {
        let config = crate::config::Config::default();
        let state = Rc::new(RefCell::new(AppState::new(config)));
        let steps = StepDisclosures::default();
        let anchor = |session, message| StepsSource {
            anchor: ToolSource::new(&state, ToolSurface::Chat, session, message, 0, "same-tool"),
            span: 0..2,
        };
        let old = anchor("same-live", "same-message").key();
        steps.put(&old, true);
        assert!(steps
            .get(&anchor("different-live", "same-message").key())
            .is_none());
        assert!(steps
            .get(&anchor("same-live", "different-message").key())
            .is_none());
        {
            let mut s = state.borrow_mut();
            let id = s.config.hermes.active_instance_id.clone();
            let i = s
                .config
                .hermes
                .instances
                .iter_mut()
                .find(|i| i.id == id)
                .unwrap();
            i.profile = "test-profile".into();
        }
        let other_profile = anchor("same-live", "same-message").key();
        assert_ne!(other_profile, old);
        assert!(steps.get(&other_profile).is_none());
        {
            let mut s = state.borrow_mut();
            let id = s.config.hermes.active_instance_id.clone();
            let i = s
                .config
                .hermes
                .instances
                .iter_mut()
                .find(|i| i.id == id)
                .unwrap();
            i.ws_url = "ws://127.0.0.1:99/api/ws".into();
        }
        let other_host = anchor("same-live", "same-message").key();
        assert_ne!(other_host, other_profile);
        assert!(steps.get(&other_host).is_none());
    }

    #[test]
    fn only_explicit_or_focus_retained_disclosures_are_bounded_by_identity() {
        let steps = StepDisclosures::default();
        assert_eq!(steps.get("unseen"), None);
        steps.put("known", true);
        steps.put("known", false);
        assert_eq!(steps.get("known"), Some(false));
        for n in 0..128 {
            steps.put(&format!("other-{n}"), true);
        }
        assert_eq!(steps.0.borrow().len(), 128);
        assert_eq!(steps.get("known"), None);
        assert_eq!(steps.get("other-127"), Some(true));
    }
}
