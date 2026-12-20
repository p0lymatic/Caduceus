use super::*;
use std::collections::BTreeMap;

const MAX_DOCUMENTS: usize = 24;
const MAX_VERSIONS: usize = 20;
const MAX_BYTES_PER_VERSION: usize = 1024 * 1024;

#[derive(Default)]
struct Document {
    title: String,
    extension: String,
    versions: Vec<String>,
}

fn tag_title(source: &str, tag: &str) -> Option<String> {
    let source_end = source.floor_char_boundary(source.len().min(4096));
    let head = &source[..source_end];
    let lower = head.to_ascii_lowercase();
    let start = lower.find(&format!("<{tag}"))?;
    let open = lower[start..].find('>')? + start + 1;
    let end = lower[open..].find(&format!("</{tag}>"))? + open;
    let title: String = head[open..end]
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>'))
        .take(72)
        .collect();
    (!title.is_empty()).then_some(title)
}

fn classify(language: &str, code: &str) -> Option<(String, String)> {
    let head = &code[..code.floor_char_boundary(code.len().min(4096))];
    let lang = language
        .split_ascii_whitespace()
        .next()?
        .to_ascii_lowercase();
    if matches!(lang.as_str(), "html" | "htm" | "xhtml") {
        let lower = head.to_ascii_lowercase();
        let document = ["<!doctype html", "<html", "<head", "<body"]
            .iter()
            .any(|tag| lower.contains(tag));
        if (document && code.len() >= 160) || (code.len() >= 1200 && lower.contains('<')) {
            return Some((
                tag_title(code, "title")
                    .or_else(|| tag_title(code, "h1"))
                    .unwrap_or_else(|| "HTML".into()),
                "html".into(),
            ));
        }
        return None;
    }
    if lang == "svg" {
        return (code.len() >= 2000 && head.to_ascii_lowercase().contains("<svg")).then(|| {
            (
                tag_title(code, "title").unwrap_or_else(|| "SVG".into()),
                "svg".into(),
            )
        });
    }
    if matches!(
        lang.as_str(),
        "text"
            | "txt"
            | "plaintext"
            | "markdown"
            | "md"
            | "mermaid"
            | "listing"
            | "diff"
            | "patch"
            | "log"
            | "output"
            | "console"
            | "shell-session"
    ) || (code.len() < 3000 && code.lines().take(48).count() < 48)
    {
        return None;
    }
    let ext = match lang.as_str() {
        "rust" => "rs",
        "python" => "py",
        "javascript" => "js",
        "typescript" => "ts",
        "ruby" => "rb",
        "bash" => "sh",
        s if s.len() <= 10 && s.bytes().all(|b| b.is_ascii_alphanumeric()) => s,
        _ => "txt",
    };
    let title = title_from_code(head).unwrap_or(lang.clone());
    Some((title, ext.to_string()))
}

fn title_from_code(head: &str) -> Option<String> {
    let first = head.lines().find(|line| !line.trim().is_empty())?.trim();
    for prefix in ["//", "#", "--", "/*"] {
        if let Some(name) = first
            .strip_prefix(prefix)
            .and_then(|v| v.split_whitespace().next())
        {
            if name.contains('.')
                && name.len() <= 96
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
            {
                return Some(name.rsplit('/').next().unwrap_or(name).into());
            }
        }
    }
    for line in head.lines().take(48) {
        let mut words = line.split_whitespace().peekable();
        while words
            .peek()
            .is_some_and(|s| matches!(*s, "pub" | "export" | "async" | "default"))
        {
            words.next();
        }
        if words.next().is_some_and(|s| {
            matches!(
                s,
                "fn" | "def" | "function" | "class" | "struct" | "interface" | "enum"
            )
        }) {
            let name = words
                .next()
                .unwrap_or("")
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !name.is_empty() {
                return Some(name.chars().take(72).collect());
            }
        }
    }
    None
}

fn documents(messages: &[ChatMessage]) -> (Vec<Document>, bool) {
    // Collect newest versions first so trimming never loses the latest reply.
    let mut list = Vec::<Document>::new();
    let mut indices = BTreeMap::new();
    let mut trimmed = false;
    let mut bytes = 0;
    for message in messages
        .iter()
        .rev()
        .filter(|m| m.role == MessageRole::Assistant && !m.is_streaming)
    {
        for block in parse_markdown_blocks(&message.text).into_iter().rev() {
            let (title, extension, code) = match block {
                MdBlock::Code { lang, code } => {
                    let Some((title, extension)) = classify(&lang, &code) else {
                        continue;
                    };
                    (title, extension, code)
                }
                MdBlock::GenUi { source, .. } => {
                    let title = crate::genui::validate(&source)
                        .title
                        .unwrap_or_else(|| "Interface".into());
                    (title, "cui.xml".into(), source)
                }
                _ => continue,
            };
            let key = (title.to_lowercase(), extension.clone());
            if code.len() > MAX_BYTES_PER_VERSION || bytes + code.len() > 4 * MAX_BYTES_PER_VERSION
            {
                trimmed = true;
                continue;
            }
            let at = if let Some(i) = indices.get(&key) {
                *i
            } else {
                if list.len() >= MAX_DOCUMENTS {
                    trimmed = true;
                    continue;
                }
                let i = list.len();
                indices.insert(key, i);
                list.push(Document {
                    title,
                    extension,
                    ..Default::default()
                });
                i
            };
            let v = &mut list[at].versions;
            if v.contains(&code) {
                continue;
            }
            if v.len() >= MAX_VERSIONS {
                trimmed = true;
                continue;
            }
            bytes += code.len();
            v.push(code);
        }
    }
    (list, trimmed)
}

pub(in crate::ui) fn show_generated(
    parent: &impl IsA<gtk4::Window>,
    lang: ResolvedLang,
    messages: &[ChatMessage],
) {
    let (list, trimmed) = documents(messages);
    let list = Rc::new(list);
    let win = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .title(lang.t("Артефакты чата", "Chat artifacts", "Chat-Artefakte"))
        .default_width(700)
        .default_height(570)
        .build();
    let layout = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    if list.is_empty() {
        layout.append(&gtk4::Label::builder().wrap(true).vexpand(true)
            .label(lang.t(
                "В ответах пока нет больших блоков кода, HTML или SVG. Короткие фрагменты доступны через экспорт чата.",
                "No substantial code, HTML or SVG in the replies yet. Short snippets are available in chat export.",
                "In den Antworten gibt es noch keinen größeren Code, kein HTML und kein SVG. Kurze Ausschnitte findest du im Chat-Export.",
            )).build());
        win.set_child(Some(&layout));
        win.present();
        return;
    }
    let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let names = list.iter().map(|d| d.title.as_str()).collect::<Vec<_>>();
    let select = gtk4::DropDown::from_strings(&names);
    select.set_hexpand(true);
    let version = gtk4::DropDown::from_strings(&[]);
    let copy = gtk4::Button::from_icon_name("edit-copy-symbolic");
    copy.set_tooltip_text(Some(tr(lang, "copy")));
    let save = gtk4::Button::from_icon_name("document-save-symbolic");
    save.set_tooltip_text(Some(tr(lang, "save")));
    for widget in [
        select.upcast_ref::<gtk4::Widget>(),
        version.upcast_ref(),
        copy.upcast_ref(),
        save.upcast_ref(),
    ] {
        head.append(widget);
    }
    layout.append(&head);
    let info = gtk4::Label::builder()
        .wrap(true)
        .xalign(0.)
        .css_classes(["caption", "dim-label"])
        .label(if trimmed {
            lang.t(
                "Исходный текст · часть версий опущена из-за лимита.",
                "Source view · some versions exceeded the limit.",
                "Quellansicht · einige Versionen überschreiten das Limit.",
            )
        } else {
            lang.t(
                "Исходный текст · код не выполняется.",
                "Source view · code does not execute.",
                "Quellansicht · Code wird nicht ausgeführt.",
            )
        })
        .build();
    layout.append(&info);
    let view = gtk4::TextView::builder()
        .monospace(true)
        .editable(false)
        .left_margin(12)
        .right_margin(12)
        .top_margin(12)
        .bottom_margin(12)
        .build();
    let buf = view.buffer();
    layout.append(
        &gtk4::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .css_classes(["desktop-editor"])
            .build(),
    );

    let fill_versions = {
        let data = list.clone();
        let buffer = buf.clone();
        let versions = version.downgrade();
        move |selection: u32| {
            let (Some(document), Some(versions)) =
                (data.get(selection as usize), versions.upgrade())
            else {
                return;
            };
            let names = gtk4::StringList::new(&[]);
            for i in 0..document.versions.len() {
                let name = if i == 0 {
                    lang.t("Последняя", "Latest", "Neueste").to_string()
                } else {
                    format!(
                        "{} {}",
                        lang.t("Версия", "Version", "Version"),
                        document.versions.len() - i
                    )
                };
                names.append(&name);
            }
            versions.set_model(Some(&names));
            versions.set_selected(0);
            buffer.set_text(&document.versions[0]);
        }
    };
    fill_versions(0);
    select.connect_selected_notify(move |s| fill_versions(s.selected()));
    let data = list.clone();
    let current = select.downgrade();
    version.connect_selected_notify(move |v| {
        if let Some(content) = current
            .upgrade()
            .and_then(|s| data.get(s.selected() as usize))
            .and_then(|document| document.versions.get(v.selected() as usize))
        {
            buf.set_text(content);
        }
    });
    let text_view = view.downgrade();
    copy.connect_clicked(move |b| {
        if let Some(view) = text_view.upgrade() {
            let buf = view.buffer();
            b.clipboard()
                .set_text(&buf.text(&buf.start_iter(), &buf.end_iter(), false));
        }
    });
    let weak = win.downgrade();
    save.connect_clicked(move |_| {
        let (Some(win), Some(document)) = (weak.upgrade(), list.get(select.selected() as usize))
        else {
            return;
        };
        let Some(content) = document.versions.get(version.selected() as usize) else {
            return;
        };
        let title: String = document
            .title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .collect();
        let title = if title.trim_matches('.').is_empty() {
            "artifact"
        } else {
            title.as_str()
        };
        let name = if title.ends_with(&format!(".{}", document.extension)) {
            title.to_string()
        } else {
            format!("{title}.{}", document.extension)
        };
        let bytes = content.as_bytes().to_vec();
        glib::spawn_future_local(async move {
            let dialog = gtk4::FileDialog::builder().initial_name(name).build();
            let error = match dialog.save_future(Some(&win)).await {
                Ok(file) => file
                    .replace_contents_future(bytes, None, false, gio::FileCreateFlags::PRIVATE)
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
    win.set_child(Some(&layout));
    win.present();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_snippets_stay_inline_and_documents_keep_stable_versions() {
        let message = |role, content: &str| {
            ChatMessage {
            id: String::new(), role,
            text: format!("```html\n<!doctype html><title>Status dashboard</title><body>{}{content}</body>\n```", "status ".repeat(20)),
            thinking: String::new(), thinking_duration_s: None, tools: vec![], attachments: vec![], is_streaming: false, timestamp: None
        }
        };
        let (docs, trimmed) = documents(&[
            message(MessageRole::User, "ignore"),
            message(MessageRole::Assistant, "v1"),
            message(MessageRole::Assistant, "v2"),
            message(MessageRole::Assistant, "v2"),
        ]);
        assert!(!trimmed);
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].title, "Status dashboard");
        assert_eq!(docs[0].versions.len(), 2);
        assert!(docs[0].versions[0].contains("v2") && docs[0].versions[1].contains("v1"));
        assert!(classify("rust", "fn main() {}").is_none());
    }
}
