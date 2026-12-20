use super::markdown::{parse_markdown_blocks, MdBlock};
mod generated;
use crate::i18n::{tr, ResolvedLang};
use crate::state::{ChatMessage, MessageRole};
pub(super) use generated::show_generated;
use gtk4::{gio, glib, prelude::*};
use std::rc::Rc;

fn files(messages: &[ChatMessage]) -> Vec<(String, String)> {
    let mut transcript = String::new();
    let mut result = Vec::new();
    for message in messages {
        if let MessageRole::Notice(notice) = &message.role {
            transcript.push_str("## Hermes · ");
            transcript.push_str(notice.kind.label(ResolvedLang::En));
            transcript.push_str("\n\n");
            if !notice.title.is_empty() {
                for line in notice.title.lines() {
                    transcript.push_str("    ");
                    transcript.push_str(line);
                    transcript.push('\n');
                }
                transcript.push_str("\n\n");
            }
            // Indent each line literally. A command in process output is not an artifact.
            for line in message.text.lines() {
                transcript.push_str("    ");
                transcript.push_str(line);
                transcript.push('\n');
            }
            transcript.push('\n');
            continue;
        }
        if message.text.is_empty() {
            continue;
        }
        let assistant = message.role == MessageRole::Assistant;
        transcript.push_str(if assistant {
            "## Assistant\n\n"
        } else {
            "## User\n\n"
        });
        transcript.push_str(&message.text);
        transcript.push_str("\n\n");
        if assistant {
            for block in parse_markdown_blocks(&message.text) {
                match block {
                    MdBlock::Code { lang, code } => {
                        let ext = match lang.split_whitespace().next().unwrap_or("") {
                            "rust" => "rs",
                            "python" => "py",
                            "javascript" => "js",
                            "typescript" => "ts",
                            "bash" => "sh",
                            "markdown" => "md",
                            v if !v.is_empty()
                                && v.len() <= 12
                                && v.bytes().all(|b| b.is_ascii_alphanumeric()) =>
                            {
                                v
                            }
                            _ => "txt",
                        };
                        result.push((format!("snippet-{}.{}", result.len() + 1, ext), code));
                    }
                    MdBlock::GenUi { source, .. } => {
                        result.push((format!("ui-{}.cui.xml", result.len() + 1), source));
                    }
                    _ => {}
                }
            }
        }
    }
    result.insert(0, ("chat.md".into(), transcript));
    result
}

pub fn show(parent: &impl IsA<gtk4::Window>, lang: ResolvedLang, messages: &[ChatMessage]) {
    let files = Rc::new(files(messages));
    let win = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .title(tr(lang, "export_chat"))
        .default_width(680)
        .default_height(520)
        .build();
    let body = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    body.set_margin_start(16);
    body.set_margin_top(16);
    body.set_margin_end(16);
    body.set_margin_bottom(16);
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let names: Vec<_> = files.iter().map(|f| f.0.as_str()).collect();
    let picker = gtk4::DropDown::from_strings(&names);
    picker.set_hexpand(true);
    let copy = gtk4::Button::from_icon_name("edit-copy-symbolic");
    copy.set_tooltip_text(Some(tr(lang, "copy")));
    let save = gtk4::Button::with_label(tr(lang, "save"));
    save.add_css_class("suggested-action");
    bar.append(&picker);
    bar.append(&copy);
    bar.append(&save);
    body.append(&bar);
    if files.len() == 1 {
        let hint = gtk4::Label::new(Some(tr(lang, "no_code")));
        hint.add_css_class("dim-label");
        body.append(&hint);
    }
    let preview = gtk4::TextView::builder()
        .monospace(true)
        .editable(false)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .left_margin(14)
        .right_margin(14)
        .top_margin(12)
        .bottom_margin(12)
        .build();
    let buffer = preview.buffer();
    let items = files.clone();
    picker.connect_selected_notify(move |p| {
        if let Some((_, text)) = items.get(p.selected() as usize) {
            buffer.set_text(text);
        }
    });
    let initial = usize::from(files.len() > 1);
    picker.set_selected(initial as u32);
    preview.buffer().set_text(&files[initial].1);
    body.append(
        &gtk4::ScrolledWindow::builder()
            .child(&preview)
            .vexpand(true)
            .css_classes(["card"])
            .build(),
    );
    let selected = picker.clone();
    let items = files.clone();
    copy.connect_clicked(move |btn| {
        btn.clipboard()
            .set_text(&items[selected.selected() as usize].1)
    });
    let weak = win.downgrade();
    save.connect_clicked(move |_| {
        let Some(win) = weak.upgrade() else { return };
        let (name, text) = files[picker.selected() as usize].clone();
        glib::spawn_future_local(async move {
            let dialog = gtk4::FileDialog::builder().initial_name(name).build();
            let error = match dialog.save_future(Some(&win)).await {
                Ok(file) => file
                    .replace_contents_future(
                        text.into_bytes(),
                        None,
                        false,
                        gio::FileCreateFlags::PRIVATE,
                    )
                    .await
                    .err()
                    .map(|(_, e)| e),
                Err(e) if e.matches(gtk4::DialogError::Dismissed) => None,
                Err(e) => Some(e),
            };
            if let Some(e) = error {
                gtk4::AlertDialog::builder()
                    .message(e.to_string())
                    .build()
                    .show(Some(&win));
            }
        });
    });
    win.set_child(Some(&body));
    win.present();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_only_extracts_assistant_code_and_omits_private_details() {
        let message = |role| ChatMessage {
            id: String::new(),
            role,
            text: "```rust\nlet a = 1;\n```".into(),
            thinking: "private".into(),
            thinking_duration_s: None,
            tools: vec![],
            attachments: vec![],
            is_streaming: false,
            timestamp: None,
        };
        let machine = message(MessageRole::Notice(crate::transcript::Notice {
            kind: crate::transcript::Kind::Process,
            title: "Fixture status".into(),
            process_id: None,
        }));
        let result = files(&[
            message(MessageRole::User),
            message(MessageRole::Assistant),
            machine,
        ]);
        assert_eq!(result[0].1.matches("## User").count(), 1);
        assert!(result[0].1.contains("## Hermes · Background process"));
        assert_eq!(result.len(), 2);
        assert!(!result[0].1.contains("private"));
        assert_eq!(result[1].0, "snippet-1.rs");
        assert_eq!(result[1].1.trim(), "let a = 1;");
    }
}
