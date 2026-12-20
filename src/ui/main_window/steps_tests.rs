use super::*;
use crate::{
    protocol::{parse_frame_value, parse_transcript_messages, GatewayEvent, IncomingFrame},
    state::{BackendEvent, SessionState},
    ui::widgets::ToolCopyTest,
};
use glib::translate::IntoGlib;
use serde_json::{json, Value};

fn find_all<W: IsA<gtk4::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk4::Widget>,
    css: &str,
) -> Vec<W> {
    let mut list = Vec::new();
    let mut next = root.first_child();
    while let Some(w) = next {
        if w.has_css_class(css) {
            if let Ok(found) = w.clone().downcast::<W>() {
                list.push(found);
            }
        }
        list.extend(find_all(&w, css));
        next = w.next_sibling();
    }
    list
}

fn button(row: &gtk4::Box, css: &str) -> gtk4::Button {
    find_all::<gtk4::Button>(row, css).remove(0)
}

fn revealer(row: &gtk4::Box) -> gtk4::Revealer {
    row.last_child().and_downcast().unwrap()
}

async fn settle() {
    glib::timeout_future(std::time::Duration::from_millis(210)).await;
}

impl MainWindow {
    pub(in crate::ui) async fn exercise_tool_steps(
        &self,
        commands: &async_channel::Receiver<UiCommand>,
        event: impl Fn(BackendEvent),
        shot: impl Fn(&str),
    ) {
        let prev = self.active_id().unwrap();
        let (style, lang) = {
            let st = self.state().borrow();
            (
                st.config.appearance.ui_style.clone(),
                st.config.language.clone(),
            )
        };
        let hist_id = "steps-historical";
        let live_id = "steps-live";
        let history = || {
            parse_transcript_messages(&json!({"messages":[
                {"row_id":11,"role":"assistant","content":"first response",
                "tool_calls":[{"id":"read"},{"id":"search"},{"id":"error"},{"id":"neutral"},{"id":"denied"},{"id":"no"},{"id":"more"}]},
                {"role":"tool","tool_call_id":"read","name":"read_file","is_error":false,"content":"first fixture"},
                {"role":"tool","tool_call_id":"search","name":"search_files","is_error":false,"content":"second fixture"},
                {"role":"tool","tool_call_id":"error","name":"read_file","is_error":true,"content":"failure fixture"},
                {"role":"tool","tool_call_id":"neutral","name":"read_file","content":"unverified fixture"},
                {"role":"tool","tool_call_id":"denied","name":"clarify","is_error":false,"content":"kept visible"},
                {"role":"tool","tool_call_id":"no","name":"search_files","is_error":false},
                {"role":"tool","tool_call_id":"more","name":"skill_view","is_error":false,"content":"another single"},
                {"row_id":21,"role":"assistant","content":null,"tool_calls":[{"id":"after-blank"}]},
            {"role":"tool","tool_call_id":"after-blank","name":"web_search","is_error":false,"content":"separately declared step"},
            {"row_id":12,"role":"assistant","content":"separate response",
                "tool_calls":[{"id":"read"},{"id":"search"}]},
                {"role":"tool","tool_call_id":"read","name":"read_file","is_error":false,"content":"third fixture"},
                {"role":"tool","tool_call_id":"search","name":"search_files","is_error":false,"content":"fourth fixture"}
            ]}))
        };
        for (sid, messages) in [
            (hist_id, history()),
            ("steps-detached", history()),
            (live_id, vec![]),
        ] {
            self.state().borrow_mut().live_sessions.insert(
                sid.into(),
                SessionState {
                    live_id: sid.into(),
                    stored_id: sid.into(),
                    messages,
                    execution_generation: 3,
                    ..Default::default()
                },
            );
        }
        while commands.try_recv().is_ok() {}
        self.inner.shell.set_show_sidebar(false);
        self.inner.chat_split.set_show_sidebar(false);
        let groups = || find_all::<gtk4::Box>(&self.inner.messages_box, "tool-steps");
        let draft = || {
            let buf = self.inner.input_view.buffer();
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string()
        };

        self.select_history(hist_id);
        for (style, lang, label, width) in [
            ("desktop", "ru", "Шаги · 2", 410),
            ("classic", "en", "Steps · 2", 1100),
            ("desktop", "de", "Schritte · 2", 410),
        ] {
            {
                let mut st = self.state().borrow_mut();
                st.config.appearance.ui_style = style.into();
                st.config.language = lang.into();
            }
            self.window.set_default_size(width, 640);
            self.retranslate();
            settle().await;
            let grouped = groups();
            assert_eq!(grouped.len(), 2, "one group per assistant response");
            assert!(grouped.iter().all(|g| revealer(g).child().is_none()));
            assert!(grouped
                .iter()
                .all(
                    |g| button(g, "tool-steps-disclosure").tooltip_text().as_deref() == Some(label)
                ));
            let heads = find_all::<gtk4::Button>(&self.inner.messages_box, "tool-disclosure")
                .iter()
                .map(|b| b.tooltip_text().unwrap().to_string())
                .collect::<Vec<_>>();
            assert_eq!(
                heads
                    .iter()
                    .map(|s| s.split_once(" · ").unwrap().0)
                    .collect::<Vec<_>>(),
                match lang {
                    "ru" => [
                        "Чтение файла (read_file)",
                        "Чтение файла (read_file)",
                        "Уточнение (clarify)",
                        "Поиск файлов (search_files)",
                        "Навык (skill_view)",
                        "Поиск в сети (web_search)",
                    ],
                    "en" => [
                        "Read file (read_file)",
                        "Read file (read_file)",
                        "Clarify (clarify)",
                        "Search files (search_files)",
                        "Skill (skill_view)",
                        "Web search (web_search)",
                    ],
                    _ => [
                        "Datei lesen (read_file)",
                        "Datei lesen (read_file)",
                        "Rückfrage (clarify)",
                        "Dateien suchen (search_files)",
                        "Skill (skill_view)",
                        "Websuche (web_search)",
                    ],
                }
            );
            assert!(heads.iter().any(|h| h.contains(match lang {
                "ru" => "Ошибка",
                "en" => "Failed",
                _ => "Fehlgeschlagen",
            })));
            if lang == "ru" {
                shot("tool-steps-collapsed-410");
            }
            let first = &grouped[0];
            let h = button(first, "tool-steps-disclosure");
            assert!(h.is_mapped() && h.grab_focus());
            h.emit_clicked();
            settle().await;
            assert_eq!(find_all::<gtk4::Box>(first, "tool-call-card").len(), 2);
            let cards = find_all::<gtk4::Button>(first, "tool-disclosure");
            assert!(cards[0].tooltip_text().unwrap().contains("(read_file) · "));
            assert!(cards[1]
                .tooltip_text()
                .unwrap()
                .contains("(search_files) · "));
            assert!(revealer(&grouped[1]).child().is_none());
            shot(&format!("tool-steps-{lang}"));
            h.emit_clicked();
            settle().await;
            assert!(revealer(first).child().is_none());
            assert_eq!(groups()[0], *first, "toggling only updates this disclosure");
        }

        // Equal durable message and tool IDs in another chat must not open it.
        let prior = groups();
        let old_header = button(&prior[0], "tool-steps-disclosure");
        old_header.emit_clicked();
        settle().await;
        assert!(revealer(&prior[0]).reveals_child());
        self.select_history("steps-detached");
        settle().await;
        old_header.emit_clicked();
        assert!(self.inner.input_view.has_focus());
        assert!(groups().iter().all(|g| revealer(g).child().is_none()));

        self.select_history(live_id);
        self.inner
            .input_view
            .buffer()
            .set_text("preserved steps draft");
        let dispatch = |kind: &str, body: Value| {
            let raw = json!({"method":"event","params":{"session_id":live_id,"type":kind,
                "execution_generation":3,"admission_id":"focused-steps","payload":body}});
            let ev = match parse_frame_value(raw) {
                IncomingFrame::Event(GatewayEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                }) => BackendEvent::MessageStart {
                    session_id,
                    turn,
                    notice,
                },
                IncomingFrame::Event(GatewayEvent::Tool {
                    session_id,
                    turn,
                    update,
                }) => BackendEvent::Tool {
                    session_id,
                    turn,
                    update,
                },
                _ => panic!("live steps wire fixture missing"),
            };
            event(ev);
        };
        let start =
            |id: &str, name: &str| dispatch("tool.start", json!({"tool_id":id,"name":name}));
        let complete = |id: &str, out: &str| {
            dispatch(
                "tool.complete",
                json!({"tool_id":id,"is_error":false,"result_text":out}),
            )
        };
        let focused_class = |css: &str| {
            gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|w| w.has_css_class(css))
        };
        let copy = ToolCopyTest::new();
        dispatch("message.start", json!({}));
        start("one", "read_file");
        complete("one", "first exact output");
        assert!(groups().is_empty(), "one step is never wrapped");
        let one = find_all::<gtk4::Box>(&self.inner.messages_box, "tool-call-card").remove(0);
        button(&one, "tool-disclosure").emit_clicked();
        settle().await;
        assert!(button(&one, "tool-copy-output").grab_focus());
        start("two", "search_files");
        assert!(groups().is_empty(), "live call isn't folded");
        complete("two", "second output");
        settle().await;
        let first = &groups()[0];
        let key = first.widget_name();
        assert!(
            revealer(first).reveals_child(),
            "focused step stays visible as group forms"
        );
        assert!(focused_class("tool-copy-output"));
        button(first, "tool-copy-output").emit_clicked();
        assert_eq!(copy.take(), ["first exact output"]);
        start("three", "web_search");
        complete("three", "third output");
        settle().await;
        let after = &groups()[0];
        assert_eq!(after.widget_name(), key);
        assert!(revealer(after).reveals_child() && focused_class("tool-copy-output"));
        assert_eq!(
            button(after, "tool-steps-disclosure")
                .tooltip_text()
                .as_deref(),
            Some("Schritte · 3")
        );
        assert_eq!(find_all::<gtk4::Box>(after, "tool-call-card").len(), 3);

        let old_copy = button(after, "tool-copy-output");
        let group_header = button(after, "tool-steps-disclosure");
        group_header.emit_clicked();
        // GTK may still be animating the disappearing content. The
        // detached/insensitive Copy action must not read or write anything.
        old_copy.emit_clicked();
        assert!(copy.take().is_empty());
        assert!(focused_class("tool-steps-disclosure"));
        group_header.emit_clicked();
        settle().await;
        assert!(button(after, "tool-copy-output").grab_focus());
        let key = self.chat_keys();
        let escape = || {
            key.emit_by_name::<bool>(
                "key-pressed",
                &[
                    &gdk::Key::Escape.into_glib(),
                    &0u32,
                    &gdk::ModifierType::empty(),
                ],
            )
        };
        let inner_disappearing = button(after, "tool-copy-output");
        assert!(escape());
        inner_disappearing.emit_clicked();
        assert!(copy.take().is_empty());
        assert!(focused_class("tool-disclosure") && revealer(after).reveals_child());
        assert!(escape());
        settle().await;
        assert!(focused_class("tool-steps-disclosure") && revealer(after).child().is_none());
        assert_eq!(draft(), "preserved steps draft");
        start("four", "read_file");
        complete("four", "fourth output");
        settle().await;
        let after = &groups()[0];
        assert!(
            revealer(after).child().is_none(),
            "explicitly collapsed group stays closed on live append"
        );
        assert_eq!(
            button(after, "tool-steps-disclosure")
                .tooltip_text()
                .as_deref(),
            Some("Schritte · 4")
        );
        assert!(focused_class("tool-steps-disclosure"));
        assert_eq!(draft(), "preserved steps draft");
        assert!(commands.try_recv().is_err() && copy.take().is_empty());
        self.select_history(&prev);
        {
            let mut s = self.state().borrow_mut();
            for sid in [hist_id, live_id, "steps-detached"] {
                s.live_sessions.remove(sid);
            }
            s.config.appearance.ui_style = style;
            s.config.language = lang;
        }
        self.restore_wide_window().await;
    }
}
