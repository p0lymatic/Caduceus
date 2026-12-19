use super::*;
use crate::desktop_api::artifacts::{
    Artifact, Index, Kind, TextPreview, MAX_DOWNLOAD_BYTES, MAX_IMAGE_BYTES, SESSION_PAGE,
};
use gtk4::{gdk, gio};
use std::io::Cursor;

mod preview_find;

pub(super) fn show(p: &Page) {
    let offset = Rc::new(Cell::new(0));
    let fetch_offset = offset.clone();
    p.load_typed(
        move |api| {
            let at = fetch_offset.get();
            async move { api.artifact_index(at).await }
        },
        move |p, index| render(p, index, &offset),
    );
}

fn render(p: &Page, index: &Index, offset: &Rc<Cell<usize>>) {
    let l = p.l;
    let at = offset.get();
    p.append(&caption(l.t(
        "Файлы и ссылки из ответов в сохранённых чатах этого профиля.",
        "Files and links from replies in this profile’s saved chats.",
        "Dateien und Links aus Antworten in gespeicherten Chats dieses Profils.",
    )));
    let pager = line(6);
    let previous = icon(
        "go-previous-symbolic",
        l.t("Новые чаты", "Newer chats", "Neuere Chats"),
    );
    let next = icon(
        "go-next-symbolic",
        l.t("Старые чаты", "Older chats", "Ältere Chats"),
    );
    let count = index.total_sessions;
    let start = if count == 0 { 0 } else { (at + 1).min(count) };
    let end = at.saturating_add(SESSION_PAGE).min(count);
    let ordinal = label(&format!("{start}–{end} / {count}"));
    previous.set_sensitive(at > 0);
    next.set_sensitive(end < count);
    for (b, destination) in [
        (&previous, at.saturating_sub(SESSION_PAGE)),
        (&next, at.saturating_add(SESSION_PAGE)),
    ] {
        let p = p.clone();
        let offset = offset.clone();
        b.connect_clicked(move |_| {
            offset.set(destination);
            p.refresh();
        });
        pager.append(b);
    }
    pager.append(&ordinal);
    p.append(&pager);
    if index.limited {
        p.append(&caption(l.t(
            "Часть длинных переписок или результатов не поместилась в индекс.",
            "Some long transcripts or results exceeded the index limit.",
            "Einige lange Verläufe oder Ergebnisse überschreiten das Indexlimit.",
        )));
    }
    if !index.failed.is_empty() {
        let expand = gtk4::Expander::new(Some(&format!(
            "{} · {}",
            l.t(
                "Не все чаты загружены",
                "Some chats could not load",
                "Einige Chats konnten nicht geladen werden"
            ),
            index.failed.len()
        )));
        let detail = caption(&index.failed.join("\n"));
        detail.set_selectable(true);
        expand.set_child(Some(&detail));
        p.append(&expand);
    }
    if index.files.is_empty() {
        p.empty(
            "folder-documents-symbolic",
            l.t(
                "Нет артефактов на этой странице",
                "No artifacts on this page",
                "Keine Artefakte auf dieser Seite",
            ),
            l.t(
                "Проверьте другие чаты или обновите список.",
                "Try another page of chats or refresh the list.",
                "Sieh auf einer anderen Chatseite nach oder aktualisiere die Liste.",
            ),
        );
        return;
    }
    let filters = line(8);
    let search = gtk4::SearchEntry::builder()
        .hexpand(true)
        .placeholder_text(tr(l, "search_placeholder"))
        .build();
    let kind = gtk4::DropDown::from_strings(&[
        l.t("Все", "All", "Alle"),
        l.t("Изображения", "Images", "Bilder"),
        l.t("Файлы", "Files", "Dateien"),
        l.t("Ссылки", "Links", "Links"),
    ]);
    filters.append(&search);
    filters.append(&kind);
    p.append(&filters);
    let mut items = Vec::new();
    for file in &index.files {
        let symbol = match file.kind {
            Kind::Image => "image-x-generic-symbolic",
            Kind::File => "text-x-generic-symbolic",
            Kind::Link => "insert-link-symbolic",
        };
        let row = item(
            symbol,
            &file.name,
            &format!(
                "{} · {}",
                file.session_title,
                timestamp(&json!(file.timestamp))
            ),
        );
        let open = icon(
            "document-open-symbolic",
            l.t("Предпросмотр", "Preview", "Vorschau"),
        );
        let page = p.clone();
        let f = file.clone();
        open.connect_clicked(move |_| preview(&page, &f));
        row.append(&open);
        p.append(&row);
        let text = format!("{} {} {}", file.name, file.session_title, file.target).to_lowercase();
        items.push((file.kind, text, row.downgrade()));
    }
    let no_matches = caption(l.t("Ничего не найдено", "No matches", "Keine Treffer"));
    no_matches.set_visible(false);
    p.append(&no_matches);
    let empty = no_matches.downgrade();
    let search_ref = search.downgrade();
    let kind_ref = kind.downgrade();
    let update = Rc::new(move || {
        let (Some(search), Some(kind)) = (search_ref.upgrade(), kind_ref.upgrade()) else {
            return;
        };
        let query = search.text().trim().to_lowercase();
        let mut found = false;
        for (k, haystack, row) in &items {
            let same = matches!(
                (kind.selected(), k),
                (0, _) | (1, Kind::Image) | (2, Kind::File) | (3, Kind::Link)
            );
            let show = same && haystack.contains(&query);
            if let Some(row) = row.upgrade() {
                row.set_visible(show);
            }
            found |= show;
        }
        if let Some(empty) = empty.upgrade() {
            empty.set_visible(!found);
        }
    });
    let changed = update.clone();
    search.connect_search_changed(move |_| changed());
    kind.connect_selected_notify(move |_| update());
}

fn preview(parent: &Page, file: &Artifact) {
    preview_for_backend(parent, file, None);
}

pub(super) fn preview_for_backend(parent: &Page, file: &Artifact, backend: Option<String>) {
    if !parent.workspace_is_current() {
        return;
    }
    let p = parent.child(&file.name);
    let l = p.l;
    let original_chat = icon(
        "chat-message-new-symbolic",
        l.t(
            "Открыть исходный чат",
            "Open source chat",
            "Quellchat öffnen",
        ),
    );
    let source = parent.clone();
    let current = p.clone();
    let id = file.session.clone();
    original_chat.connect_clicked(move |_| {
        if !current.workspace_is_current() {
            return;
        }
        if current.mw.resume_from(&current.api, &id) {
            current.close();
            source.close();
        } else {
            current.error(l.t(
                "Этот чат в другом подключении или профиле.",
                "This chat belongs to a different connection or profile.",
                "Dieser Chat gehört zu einer anderen Verbindung oder einem anderen Profil.",
            ));
        }
    });
    p.header(&original_chat);
    let copy = icon("edit-copy-symbolic", tr(l, "copy"));
    let path = file.target.clone();
    let current = p.clone();
    copy.connect_clicked(move |b| {
        if current.workspace_is_current() {
            b.clipboard().set_text(&path);
        }
    });
    p.header(&copy);
    if file.kind == Kind::Link {
        p.text(&file.target, true);
        let open = button(l.t("Открыть в браузере", "Open in browser", "Im Browser öffnen"));
        let url = file.target.clone();
        p.action(&open, move |p| {
            let launch = gtk4::UriLauncher::new(&url);
            async move {
                launch
                    .launch_future(Some(p.mw.window()))
                    .await
                    .map_err(|e| e.to_string())
            }
        });
        p.append(&open);
        return;
    }
    let export = icon(
        "document-save-symbolic",
        l.t("Сохранить копию", "Save a copy", "Kopie speichern"),
    );
    let f = file.clone();
    let export_backend = backend.clone();
    p.action(&export, move |p| save(p, f.clone(), export_backend.clone()));
    p.header(&export);
    let find = if backend.is_some() && parent.workspace_scope.is_some() && file.kind == Kind::File {
        preview_find::PreviewFind::bind(&p)
    } else {
        None
    };
    let f = file.clone();
    let info = file.clone();
    let access = p.clone();
    p.load_typed(
        move |api| {
            let f = f.clone();
            let access = access.clone();
            let backend = backend.clone();
            async move {
                if let Some(backend) = backend.as_deref() {
                    workspace::check_file_scope(&api, l, &f.target, backend).await?;
                }
                access.require_workspace()?;
                match f.kind {
                    Kind::Image => {
                        let bytes = api.artifact_bytes(&f, MAX_IMAGE_BYTES).await?;
                        let pixels = gio::spawn_blocking(move || decode_image(&bytes))
                            .await
                            .map_err(|_| "Image preview failed")??;
                        Ok(Preview::Image(pixels))
                    }
                    Kind::File => api.artifact_text(&f).await.map(Preview::Text),
                    Kind::Link => unreachable!("link shown without any preview request"),
                }
            }
        },
        move |p, preview| {
            let path = caption(&info.target);
            path.set_selectable(true);
            p.append(&path);
            match preview {
                Preview::Text(v) if v.binary => p.empty(
                    "application-x-generic-symbolic",
                    l.t("Двоичный файл", "Binary file", "Binärdatei"),
                    l.t(
                        "Сохраните копию, чтобы открыть файл в подходящем приложении.",
                        "Save a copy to open the file in another app.",
                        "Speichere eine Kopie, um die Datei in einer anderen Anwendung zu öffnen.",
                    ),
                ),
                Preview::Text(v) => {
                    let info = format!(
                        "{} {}{}",
                        v.byte_size,
                        l.t("байт", "bytes", "Byte"),
                        if v.truncated {
                            l.t(
                                " · показано начало файла",
                                " · showing the start of the file",
                                " · nur Dateianfang sichtbar",
                            )
                        } else {
                            ""
                        }
                    );
                    p.append(&caption(&info));
                    let text = gtk4::TextView::builder()
                        .editable(false)
                        .monospace(true)
                        .wrap_mode(gtk4::WrapMode::WordChar)
                        .left_margin(12)
                        .right_margin(12)
                        .top_margin(12)
                        .bottom_margin(12)
                        .build();
                    text.buffer().set_text(&v.text);
                    if let Some(find) = &find {
                        find.attach(p, &text, v.truncated);
                    }
                    p.append(
                        &gtk4::ScrolledWindow::builder()
                            .min_content_height(230)
                            .max_content_height(480)
                            .propagate_natural_height(true)
                            .hscrollbar_policy(gtk4::PolicyType::Never)
                            .child(&text)
                            .css_classes(["desktop-editor"])
                            .build(),
                    );
                }
                Preview::Image(pixels) => {
                    let (w, h) = pixels.dimensions();
                    let data = glib::Bytes::from_owned(pixels.as_raw().clone());
                    let texture = gdk::MemoryTexture::new(
                        w as i32,
                        h as i32,
                        gdk::MemoryFormat::R8g8b8a8,
                        &data,
                        w as usize * 4,
                    );
                    let picture = gtk4::Picture::builder()
                        .paintable(&texture)
                        .content_fit(gtk4::ContentFit::Contain)
                        .can_shrink(true)
                        .height_request(300)
                        .build();
                    p.append(&picture);
                }
            }
        },
    );
}

enum Preview {
    Image(image::RgbaImage),
    Text(TextPreview),
}

pub(in crate::ui) fn decode_image(bytes: &[u8]) -> Result<image::RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("Unsupported image format".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map(|img| img.into_rgba8())
        .map_err(|e| e.to_string())
}

async fn save(p: Page, file: Artifact, backend: Option<String>) -> Result<()> {
    p.require_workspace()?;
    let name = file
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect::<String>();
    let dialog = gtk4::FileDialog::builder().initial_name(name).build();
    let destination = match dialog.save_future(Some(p.mw.window())).await {
        Ok(f) => f,
        Err(e) if e.matches(gtk4::DialogError::Dismissed) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    p.require_workspace()?;
    if let Some(backend) = backend.as_deref() {
        workspace::check_file_scope(&p.api, p.l, &file.target, backend).await?;
    }
    p.require_workspace()?;
    let bytes = p.api.artifact_bytes(&file, MAX_DOWNLOAD_BYTES).await?;
    p.require_workspace()?;
    destination
        .replace_contents_future(bytes, None, false, gio::FileCreateFlags::PRIVATE)
        .await
        .map_err(|(_, e)| e.to_string())?;
    p.toast(p.l.t("Копия сохранена", "Copy saved", "Kopie gespeichert"));
    Ok(())
}
