use crate::i18n::{tr, ResolvedLang};
use gtk4::prelude::*;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

mod table;

pub(super) const INLINE_CODE_OPEN: &str =
    "<span font_family=\"JetBrains Mono, Fira Code, Adwaita Mono, monospace\">";
pub(super) const INLINE_CODE_CLOSE: &str = "</span>";
pub use table::Table;
pub(crate) use table::{is_table_cell, reveal_cell, visit_cells};

pub(crate) const CODE_SCROLLER: &str = "markdown-code-scroll";

#[derive(Debug, Clone, PartialEq)]
pub enum MdBlock {
    RichText(String),
    Code { lang: String, code: String },
    GenUi { source: String, unclosed: bool },
    GenUiPatch { source: String, unclosed: bool },
    Table(Table),
    Image { url: String, alt: String },
}

pub fn escape_pango(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn parse_markdown_blocks(md: &str) -> Vec<MdBlock> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);

    let mut parser = Parser::new_ext(md, opts);
    let mut blocks: Vec<MdBlock> = Vec::new();
    let mut markup = String::new();
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut link_url: Option<String> = None;
    let mut image: Option<(String, String)> = None;

    let mut quote_depth = 0usize;
    let mut tables = table::Budget::default();
    while let Some(event) = parser.next() {
        match event {
            Event::Start(Tag::Table(alignments)) => {
                flush_markup(&mut markup, &mut blocks, quote_depth, false);
                if let Some(table) = tables.read(alignments, &mut parser) {
                    blocks.push(MdBlock::Table(table));
                }
            }
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => {
                    if !markup.is_empty() && !markup.ends_with('\n') {
                        markup.push('\n');
                    }
                    let size = match level {
                        pulldown_cmark::HeadingLevel::H1 => "xx-large",
                        pulldown_cmark::HeadingLevel::H2 => "x-large",
                        pulldown_cmark::HeadingLevel::H3 => "large",
                        _ => "medium",
                    };
                    markup.push_str(&format!("<span size=\"{size}\" weight=\"bold\">"));
                }
                Tag::BlockQuote(_) => {
                    quote_depth += 1;
                    markup.push_str("<i>");
                }
                Tag::CodeBlock(kind) => {
                    flush_markup(&mut markup, &mut blocks, quote_depth, false);
                    in_code_block = true;
                    code_buf.clear();
                    code_lang = match kind {
                        CodeBlockKind::Fenced(lang) => lang.trim().to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::List(start) => {
                    list_stack.push(start);
                }
                Tag::Item => {
                    if !markup.is_empty() && !markup.ends_with('\n') {
                        markup.push('\n');
                    }
                    let indent = "  ".repeat(list_stack.len().saturating_sub(1));
                    match list_stack.last_mut() {
                        Some(Some(idx)) => {
                            markup.push_str(&format!("{indent}{idx}. "));
                            *idx += 1;
                        }
                        _ => {
                            markup.push_str(&format!("{indent}• "));
                        }
                    }
                }
                Tag::Emphasis => markup.push_str("<i>"),
                Tag::Strong => markup.push_str("<b>"),
                Tag::Strikethrough => markup.push_str("<s>"),
                Tag::Link { dest_url, .. } => {
                    link_url = Some(dest_url.to_string());
                    markup.push_str(&format!("<a href=\"{}\">", escape_attr(&dest_url)));
                }
                Tag::Image { dest_url, .. } => {
                    flush_markup(&mut markup, &mut blocks, quote_depth, false);
                    image = Some((dest_url.to_string(), String::new()));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    markup.push_str("\n\n");
                }
                TagEnd::Heading(_) => {
                    markup.push_str("</span>\n\n");
                }
                TagEnd::BlockQuote(_) => {
                    quote_depth = quote_depth.saturating_sub(1);
                    markup.push_str("</i>\n");
                }
                TagEnd::CodeBlock => {
                    in_code_block = false;
                    let code = code_buf.trim_end_matches('\n').to_string();
                    if code_lang.trim().eq_ignore_ascii_case("caduceus-ui") {
                        blocks.push(MdBlock::GenUi {
                            source: code,
                            unclosed: false,
                        });
                    } else if code_lang.trim().eq_ignore_ascii_case("caduceus-ui-patch") {
                        blocks.push(MdBlock::GenUiPatch {
                            source: code,
                            unclosed: false,
                        });
                    } else {
                        blocks.push(MdBlock::Code {
                            lang: code_lang.clone(),
                            code,
                        });
                    }
                    code_lang.clear();
                    code_buf.clear();
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        markup.push('\n');
                    }
                }
                TagEnd::Item => {
                    if !markup.ends_with('\n') {
                        markup.push('\n');
                    }
                }
                TagEnd::Emphasis => markup.push_str("</i>"),
                TagEnd::Strong => markup.push_str("</b>"),
                TagEnd::Strikethrough => markup.push_str("</s>"),
                TagEnd::Link if link_url.take().is_some() => {
                    markup.push_str("</a>");
                }
                TagEnd::Image => {
                    if let Some((url, alt)) = image.take() {
                        if !url.trim().is_empty() {
                            blocks.push(MdBlock::Image { url, alt });
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, alt)) = image.as_mut() {
                    alt.push_str(&text);
                } else if in_code_block {
                    code_buf.push_str(&text);
                } else {
                    markup.push_str(&escape_pango(&text));
                }
            }
            Event::Code(code) => {
                if let Some((_, alt)) = image.as_mut() {
                    alt.push_str(&code);
                } else if in_code_block {
                    code_buf.push_str(&code);
                } else {
                    markup.push_str(INLINE_CODE_OPEN);
                    markup.push_str(&escape_pango(&code));
                    markup.push_str(INLINE_CODE_CLOSE);
                }
            }
            Event::SoftBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else {
                    markup.push('\n');
                }
            }
            Event::HardBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else {
                    markup.push('\n');
                }
            }
            Event::Rule => {
                markup.push_str("\n────────\n");
            }
            _ => {}
        }
    }

    if in_code_block && !code_buf.is_empty() {
        let code = code_buf.trim_end_matches('\n').to_string();
        if code_lang.trim().eq_ignore_ascii_case("caduceus-ui") {
            blocks.push(MdBlock::GenUi {
                source: code,
                unclosed: true,
            });
        } else if code_lang.trim().eq_ignore_ascii_case("caduceus-ui-patch") {
            blocks.push(MdBlock::GenUiPatch {
                source: code,
                unclosed: true,
            });
        } else {
            blocks.push(MdBlock::Code {
                lang: code_lang,
                code,
            });
        }
    } else if in_code_block && code_lang.trim().eq_ignore_ascii_case("caduceus-ui") {
        blocks.push(MdBlock::GenUi {
            source: String::new(),
            unclosed: true,
        });
    } else if in_code_block && code_lang.trim().eq_ignore_ascii_case("caduceus-ui-patch") {
        blocks.push(MdBlock::GenUiPatch {
            source: String::new(),
            unclosed: true,
        });
    } else {
        flush_markup(&mut markup, &mut blocks, quote_depth, true);
    }

    blocks
}

fn flush_markup(
    buf: &mut String,
    blocks: &mut Vec<MdBlock>,
    open_quotes: usize,
    final_document_flush: bool,
) {
    // When a table or code block splits a quote, complete the Pango tags
    // for this label and start balanced tags for subsequent prose.
    if open_quotes != 0 {
        buf.truncate(buf.trim_end().len());
        for _ in 0..open_quotes {
            buf.push_str("</i>");
        }
    }
    let value = buf.trim();
    let mut content = value;
    while let Some(rest) = content
        .strip_prefix("<i>")
        .or_else(|| content.strip_prefix("</i>"))
    {
        content = rest.trim_start();
    }
    // A standalone quote can intentionally project no visible text
    // (for example it contains only an HTML comment). Keep that inert
    // projection at EOF so the renderer does not fall back to raw input.
    if !content.is_empty() || (final_document_flush && blocks.is_empty() && !value.is_empty()) {
        blocks.push(MdBlock::RichText(value.into()));
    }
    buf.clear();
    for _ in 0..open_quotes {
        buf.push_str("<i>");
    }
}

pub(crate) struct CodeView<'a> {
    pub card: &'a gtk4::Box,
    pub header: &'a gtk4::Box,
    pub language: &'a gtk4::Label,
    pub copy: &'a gtk4::Button,
    pub label: &'a gtk4::Label,
    pub scroll: &'a gtk4::ScrolledWindow,
    pub ordinal: usize,
    pub source: &'a str,
}

pub fn render_markdown_into(container: &gtk4::Box, md: &str, ui_lang: ResolvedLang) {
    render_markdown_with_code(container, md, ui_lang, |_| {});
}

fn trailing_genui_fence_is_unclosed(md: &str) -> bool {
    let mut open_lang: Option<String> = None;
    let mut open_len = 0usize;
    let mut open_ch = '`';
    for line in md.lines() {
        let trimmed = line.trim_start();
        let fence_ch = trimmed.chars().next();
        if let Some(ch) = fence_ch.filter(|&c| c == '`' || c == '~') {
            let count = trimmed.chars().take_while(|&c| c == ch).count();
            if count >= 3 {
                let rest = trimmed[count..].trim();
                if open_lang.is_none() {
                    open_lang = Some(rest.split_whitespace().next().unwrap_or("").to_string());
                    open_len = count;
                    open_ch = ch;
                } else if ch == open_ch && count >= open_len && rest.is_empty() {
                    open_lang = None;
                }
            }
        }
    }
    open_lang.is_some_and(|l| l.eq_ignore_ascii_case("caduceus-ui"))
}

pub(crate) fn render_markdown_with_code(
    container: &gtk4::Box,
    md: &str,
    ui_lang: ResolvedLang,
    decorate_code: impl FnMut(CodeView<'_>),
) {
    render_markdown_with_genui(
        container,
        md,
        ui_lang,
        None,
        |_| false,
        |_, _| {},
        decorate_code,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_markdown_with_genui(
    container: &gtk4::Box,
    md: &str,
    ui_lang: ResolvedLang,
    genui_host: Option<&crate::ui::genui::GenUiHost>,
    is_collapsed: impl Fn(usize) -> bool,
    on_toggle_collapsed: impl Fn(usize, bool) + 'static,
    mut decorate_code: impl FnMut(CodeView<'_>),
) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    let mut blocks = parse_markdown_blocks(md);
    if trailing_genui_fence_is_unclosed(md) {
        if let Some(MdBlock::GenUi { unclosed, .. }) = blocks.last_mut() {
            *unclosed = true;
        }
    }
    if blocks.is_empty() && !md.trim().is_empty() {
        let lbl = gtk4::Label::builder()
            .label(md)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .selectable(true)
            .xalign(0.0)
            .build();
        container.append(&lbl);
        return;
    }

    let on_toggle_rc = std::rc::Rc::new(on_toggle_collapsed);
    let mut ordinal = 0;
    let mut genui_ordinal = 0;
    for block in blocks {
        match block {
            MdBlock::Table(table) => container.append(&table.widget(ui_lang)),
            MdBlock::Image { url, alt } => container.append(&image_widget(&url, &alt, ui_lang)),
            MdBlock::RichText(pango) => {
                let lbl = gtk4::Label::builder()
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .selectable(true)
                    .xalign(0.0)
                    .build();
                lbl.set_markup(&pango);
                container.append(&lbl);
            }
            MdBlock::GenUi { source, unclosed } => {
                if let Some(host_base) = genui_host {
                    let mut host = host_base.clone();
                    let idx = genui_ordinal;
                    let toggle = on_toggle_rc.clone();
                    host.on_toggle_collapsed = Some(std::rc::Rc::new(move |val| toggle(idx, val)));
                    let widget = crate::ui::genui::render_inline_card(
                        &source,
                        unclosed,
                        is_collapsed(idx),
                        ui_lang,
                        host,
                    );
                    container.append(&widget);
                    genui_ordinal += 1;
                } else {
                    let card = render_code_block(
                        "caduceus-ui",
                        &source,
                        ui_lang,
                        ordinal,
                        &mut decorate_code,
                    );
                    ordinal += 1;
                    container.append(&card);
                }
            }
            MdBlock::GenUiPatch { source, unclosed } => {
                if genui_host.is_some() {
                    let pill = gtk4::Box::builder()
                        .orientation(gtk4::Orientation::Horizontal)
                        .spacing(6)
                        .halign(gtk4::Align::Start)
                        .css_classes(["genui-patch-pill"])
                        .build();
                    let ic = gtk4::Image::from_icon_name(if unclosed {
                        "view-refresh-symbolic"
                    } else {
                        "emblem-ok-symbolic"
                    });
                    ic.add_css_class("dim-label");
                    let lbl = gtk4::Label::builder()
                        .label(tr(ui_lang, "genui_patch_applied"))
                        .css_classes(["caption", "dim-label"])
                        .build();
                    pill.append(&ic);
                    pill.append(&lbl);
                    container.append(&pill);
                } else {
                    let card = render_code_block(
                        "caduceus-ui-patch",
                        &source,
                        ui_lang,
                        ordinal,
                        &mut decorate_code,
                    );
                    ordinal += 1;
                    container.append(&card);
                }
            }
            MdBlock::Code { lang, code } => {
                let card = render_code_block(&lang, &code, ui_lang, ordinal, &mut decorate_code);
                ordinal += 1;
                container.append(&card);
            }
        }
    }
}

fn render_code_block(
    lang: &str,
    code: &str,
    ui_lang: ResolvedLang,
    ordinal: usize,
    decorate_code: &mut impl FnMut(CodeView<'_>),
) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["code-block"])
        .build();

    let header = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes(["code-header"])
        .build();

    let lang_text = if lang.is_empty() { "code" } else { lang };
    let lang_lbl = gtk4::Label::builder()
        .label(lang_text)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["code-lang"])
        .build();
    header.append(&lang_lbl);

    let copy_btn = gtk4::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(tr(ui_lang, "copy"))
        .css_classes(["flat", "circular"])
        .build();
    let code_for_copy = code.to_string();
    copy_btn.connect_clicked(move |btn| {
        #[cfg(test)]
        if crate::ui::copy_test::record(&code_for_copy) {
            return;
        }
        btn.display().clipboard().set_text(&code_for_copy);
    });
    header.append(&copy_btn);
    card.append(&header);

    let scroller = gtk4::ScrolledWindow::builder()
        .css_classes([CODE_SCROLLER])
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .build();

    let code_lbl = gtk4::Label::builder()
        .label(code)
        .selectable(true)
        .xalign(0.0)
        .css_classes(["code-content"])
        .build();
    card.set_direction(gtk4::TextDirection::Ltr);
    scroller.set_child(Some(&code_lbl));
    card.append(&scroller);
    decorate_code(CodeView {
        card: &card,
        header: &header,
        language: &lang_lbl,
        copy: &copy_btn,
        label: &code_lbl,
        scroll: &scroller,
        ordinal,
        source: code,
    });
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_pango() {
        assert_eq!(escape_pango("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn comment_only_quote_retains_its_empty_display_projection() {
        assert_eq!(
            parse_markdown_blocks("> <!-- not visible -->\n"),
            [MdBlock::RichText("<i></i>".into())]
        );
    }

    #[test]
    fn markdown_images_become_image_blocks_with_alt_text() {
        assert_eq!(
            parse_markdown_blocks("Before\n\n![A chart](https://example.test/chart.png)\n\nAfter"),
            [
                MdBlock::RichText("Before".into()),
                MdBlock::Image {
                    url: "https://example.test/chart.png".into(),
                    alt: "A chart".into()
                },
                MdBlock::RichText("After".into())
            ]
        );
    }

    #[test]
    fn streaming_fence_keeps_code_when_closed() {
        let open = concat!(
            "Код ниже.\n\n",
            "```rust\n",
            "fn пример() {\n",
            "    let valeur = \"雪 & 🦊\";\n",
            "\n",
            "    // <вывод>\n",
            "}",
        );
        let before = MdBlock::RichText("Код ниже.".into());
        let code = MdBlock::Code {
            lang: "rust".into(),
            code: "fn пример() {\n    let valeur = \"雪 & 🦊\";\n\n    // <вывод>\n}".into(),
        };

        assert_eq!(parse_markdown_blocks(open), [before.clone(), code.clone()]);
        // A trailing newline may arrive before the closing fence itself.
        assert_eq!(
            parse_markdown_blocks(&format!("{open}\n")),
            [before.clone(), code.clone()]
        );
        assert_eq!(
            parse_markdown_blocks(&format!("{open}\n```\n\nГотово.")),
            [before, code, MdBlock::RichText("Готово.".into())]
        );
    }

    #[test]
    fn nested_bullets_preserve_ordered_list_numbering() {
        let list = "3. First\n   - inner one\n   - inner two\n4. Second\n";
        assert_eq!(
            parse_markdown_blocks(list),
            [MdBlock::RichText(
                "3. First\n  • inner one\n  • inner two\n4. Second".into()
            )]
        );
    }

    #[test]
    fn multiline_prose_and_rule_keep_distinct_lines() {
        let md = concat!(
            "Первая\n",
            "вторая  \n",
            "третья\n",
            "\n---\n\n",
            "После черты.\n",
        );
        let rendered = parse_markdown_blocks(md);
        let [MdBlock::RichText(text)] = rendered.as_slice() else {
            panic!("expected rich text around the divider, got {rendered:?}");
        };
        let lines: Vec<_> = text.lines().filter(|line| !line.is_empty()).collect();
        let [first, second, third, rule, after] = lines.as_slice() else {
            panic!("expected visible text on either side of the divider, got {lines:?}");
        };
        assert_eq!((*first, *second, *third), ("Первая", "вторая", "третья"));
        assert!(!rule.is_empty() && rule.chars().all(|ch| ch == '─'));
        assert_eq!(*after, "После черты.");
    }

    #[test]
    fn test_markdown_blocks_split() {
        let md =
            "# Title\n\nHello **world** `x < 1`.\n\n```rust\nfn main() {}\n```\n\n- one\n- two\n";
        let blocks = parse_markdown_blocks(md);
        assert_eq!(blocks.len(), 3);
        match &blocks[0] {
            MdBlock::RichText(s) => {
                assert!(s.contains("<b>world</b>"));
                assert!(s.contains(&format!("{INLINE_CODE_OPEN}x &lt; 1{INLINE_CODE_CLOSE}")));
            }
            _ => panic!("expected rich text"),
        }
        match &blocks[1] {
            MdBlock::Code { lang, code } => {
                assert_eq!(lang, "rust");
                assert_eq!(code, "fn main() {}");
            }
            _ => panic!("expected code block"),
        }
        match &blocks[2] {
            MdBlock::RichText(s) => {
                assert!(s.contains("• one"));
                assert!(s.contains("• two"));
            }
            _ => panic!("expected list"),
        }
    }
}

thread_local! {
    static IMAGE_CACHE: std::cell::RefCell<std::collections::HashMap<String, gtk4::gdk::Texture>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

const IMAGE_MAX: u32 = 720;

fn decode_image(bytes: &[u8]) -> Option<gtk4::gdk::Texture> {
    let bytes = match image::load_from_memory(bytes) {
        Ok(image) if image.width() > IMAGE_MAX || image.height() > IMAGE_MAX => {
            let thumb = image.thumbnail(IMAGE_MAX, IMAGE_MAX);
            let mut png = std::io::Cursor::new(Vec::new());
            thumb.write_to(&mut png, image::ImageFormat::Png).ok()?;
            png.into_inner()
        }
        _ => bytes.to_vec(),
    };
    gtk4::gdk::Texture::from_bytes(&gtk4::glib::Bytes::from(&bytes)).ok()
}

fn local_image(url: &str) -> Option<Vec<u8>> {
    if let Some(rest) = url.strip_prefix("data:") {
        use base64::Engine as _;
        let (_, payload) = rest.split_once(',')?;
        return base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .ok();
    }
    if url.starts_with("file://") {
        let (bytes, _) = gtk4::gio::File::for_uri(url)
            .load_contents(None::<&gtk4::gio::Cancellable>)
            .ok()?;
        return Some(bytes.to_vec());
    }
    None
}

fn fetch_image(url: &str) -> Result<Vec<u8>, String> {
    if let Some(bytes) = local_image(url) {
        return Ok(bytes);
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("unsupported image address".into());
    }
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("Caduceus/{}", crate::version::VERSION))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client.get(url).send().map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("Image returned {}", response.status()));
    }
    let bytes = response.bytes().map_err(|e| e.to_string())?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("Image is too large".into());
    }
    Ok(bytes.to_vec())
}

fn show_texture(holder: &gtk4::Box, texture: &gtk4::gdk::Texture, alt: &str) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
    let picture = gtk4::Picture::for_paintable(texture);
    picture.set_content_fit(gtk4::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_halign(gtk4::Align::Fill);
    if !alt.is_empty() {
        picture.set_tooltip_text(Some(alt));
    }
    holder.append(&picture);
}

fn image_failed(holder: &gtk4::Box, url: &str, lang: ResolvedLang) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
    let link = gtk4::LinkButton::with_label(url, tr(lang, "image_open"));
    link.set_halign(gtk4::Align::Start);
    link.set_tooltip_text(Some(url));
    holder.append(&link);
}

fn image_widget(url: &str, alt: &str, lang: ResolvedLang) -> gtk4::Widget {
    let holder = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .halign(gtk4::Align::Fill)
        .css_classes(["markdown-image"])
        .build();
    if let Some(texture) = IMAGE_CACHE.with(|c| c.borrow().get(url).cloned()) {
        show_texture(&holder, &texture, alt);
        return holder.upcast();
    }
    if let Some(bytes) = local_image(url) {
        if let Some(texture) = decode_image(&bytes) {
            IMAGE_CACHE.with(|c| c.borrow_mut().insert(url.to_string(), texture.clone()));
            show_texture(&holder, &texture, alt);
            return holder.upcast();
        }
        image_failed(&holder, url, lang);
        return holder.upcast();
    }

    let loading = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    loading.append(&gtk4::Spinner::new());
    loading.append(
        &gtk4::Label::builder()
            .label(tr(lang, "image_loading"))
            .css_classes(["dim-label"])
            .build(),
    );
    holder.append(&loading);

    let weak = holder.downgrade();
    let url_owned = url.to_string();
    let url_key = url.to_string();
    let alt = alt.to_string();
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(fetch_image(&url_owned));
    });
    gtk4::glib::spawn_future_local(async move {
        let result = rx.recv().await.unwrap_or_else(|_| Err("cancelled".into()));
        let Some(holder) = weak.upgrade() else {
            return;
        };
        match result.and_then(|bytes| {
            decode_image(&bytes).ok_or_else(|| "Unsupported image format".to_string())
        }) {
            Ok(texture) => {
                IMAGE_CACHE.with(|c| c.borrow_mut().insert(url_key, texture.clone()));
                show_texture(&holder, &texture, &alt);
            }
            Err(err) => {
                tracing::warn!("Chat image failed: {err}");
                image_failed(&holder, &url_key, lang);
            }
        }
    });
    holder.upcast()
}
