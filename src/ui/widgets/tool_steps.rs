//! An optional compact presentation of known quiet activity. It only groups
//! the ordered tool rows of one assistant message, not missing text segments.
use super::{build_tool_card, ExpandedCards, ToolFocus, ToolSource, ToolSurface};
use crate::i18n::ResolvedLang;
use crate::state::{AppState, ChatMessage, ToolCallItem, ToolStatus};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

fn quiet(tool: &ToolCallItem) -> bool {
    tool.status == ToolStatus::Done
        && !tool.tool_id.is_empty()
        && tool.result_text.as_deref().is_some_and(|s| !s.trim().is_empty())
        && matches!(tool.name.as_str(), "read_file" | "search_files" | "skill_view" | "web_search" | "web_extract")
}

fn run_at(tools: &[ToolCallItem], start: usize) -> Range<usize> {
    let count = tools[start..].iter().take_while(|t| quiet(t)).count();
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
            let anchor = ToolSource::new(self.state, ToolSurface::Chat, self.session, &self.message.id, i, &tools[i].tool_id);
            let end = span.end;
            if span.len() > 1 {
                row.append(&StepsSource { anchor, span }.build(self.lang, self.expanded, self.steps, self.previous_focus, tools));
            } else {
                row.append(&build_tool_card(&tools[i], self.lang, anchor, self.expanded));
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
            && (self.span.start == 0 || !quiet(&tools[self.span.start - 1]))
            && run_at(tools, self.span.start) == self.span
    }

    fn body(&self, lang: ResolvedLang, expanded: &ExpandedCards) -> Option<gtk4::Box> {
        self.anchor.with_current_message(|message| {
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
                body.append(&build_tool_card(tool, lang, self.anchor.at(index, tool), expanded));
            }
            Some(body)
        }).flatten()
    }

    fn contains_key(&self, tools: &[ToolCallItem], prefix: &str, key: &str) -> bool {
        let Some((index, _)) = key.strip_prefix(prefix).and_then(|tail| tail.split_once(':')) else {
            return false;
        };
        let Ok(index) = index.parse::<usize>() else { return false; };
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
        let text = format!("{} · {}", lang.t("Шаги", "Steps", "Schritte"), self.span.len());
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
        let label = gtk4::Label::builder().label(&text).xalign(0.0).hexpand(true)
            .css_classes(["tool-name"]).build();
        let chevron = gtk4::Image::builder().icon_name("pan-end-symbolic")
            .css_classes(["tool-chevron"]).build();
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.append(&chevron);
        row.append(&gtk4::Image::builder().icon_name("view-list-symbolic").css_classes(["tool-icon"]).build());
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
        let preserve_focus = previous_focus.is_some_and(|focus| focus.belongs_to(
            |key| self.contains_key(tools, &prefix, key)
        ));
        let open = preserve_focus || steps.get(&key).unwrap_or_else(|| {
            expanded.borrow().iter().any(|k| self.contains_key(tools, &prefix, k))
        });
        let shown = open && self.body(lang, expanded).is_some_and(|body| {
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
            let Some(rev) = rev_weak.upgrade().filter(|_| header.is_mapped()) else { return; };
            let open = !rev.reveals_child();
            if open {
                if let Some(body) = rev.child() {
                    if !self.anchor.with_current_message(|m| self.same_run(&m.tools)).unwrap_or(false) {
                        return;
                    }
                    body.set_sensitive(true);
                } else {
                    let Some(body) = self.body(lang, &expanded) else { return; };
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
