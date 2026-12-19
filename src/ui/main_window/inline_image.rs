//! A fit-only view of the exact RAM image that produced a mounted thumbnail.
use super::{chat_find, MainWindow};
use crate::{
    desktop_api::artifacts::MAX_IMAGE_BYTES,
    i18n::ResolvedLang as Lang,
    state::{AppState, Attachment, ChatMessage, MessageRole},
    ui::widgets::{thumbnail_frame, thumbnail_texture},
};
use gtk4::{gdk, gio, glib, prelude::*};
use libadwaita::{self as adw, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Weak},
};

const THUMB_WIDTH: i32 = 96;
const THUMB_HEIGHT: i32 = 72;
const THUMB_LIMIT: usize = 96;
const OPEN: &str = "inline-image-open";
const PICTURE: &str = "inline-image-fit";
const CLOSE: &str = "inline-image-close";
const KEYS: &str = "inline-image-capture";

fn open_label(l: Lang) -> &'static str {
    l.t("Открыть изображение", "Open image", "Bild öffnen")
}

fn close_label(l: Lang) -> &'static str {
    l.t("Закрыть изображение", "Close image", "Bild schließen")
}

fn title(l: Lang) -> &'static str {
    l.t("Изображение", "Image", "Bild")
}

fn acceptable_size(size: usize) -> bool {
    size != 0 && size <= MAX_IMAGE_BYTES
}

#[derive(Default)]
pub(super) struct Viewer {
    thumbs: RefCell<VecDeque<Thumbnail>>,
    active: RefCell<Option<Rc<View>>>,
    decoding: Cell<bool>,
}

struct Thumbnail {
    source: Weak<Attachment>,
    texture: Option<gdk::Texture>,
}

impl Viewer {
    fn thumbnail(&self, source: &Arc<Attachment>) -> Option<gtk4::Widget> {
        let key = Arc::downgrade(source);
        let mut thumbs = self.thumbs.borrow_mut();
        let entry = if let Some(pos) = thumbs.iter().position(|t| t.source.ptr_eq(&key)) {
            thumbs.remove(pos)?
        } else {
            // Cache only small textures, and only in this window. A weak
            // allocation identity cannot collide with another attachment's
            // name/ID or retain the original encoded image after removal.
            thumbs.retain(|t| t.source.strong_count() != 0);
            if thumbs.len() == THUMB_LIMIT {
                thumbs.pop_front();
            }
            Thumbnail {
                source: key,
                texture: thumbnail_texture(&source.raw_bytes, THUMB_WIDTH, THUMB_HEIGHT),
            }
        };
        let widget = entry
            .texture
            .as_ref()
            .map(|texture| thumbnail_frame(texture, THUMB_WIDTH, THUMB_HEIGHT));
        thumbs.push_back(entry);
        widget
    }

    fn owns(&self, view: &Rc<View>) -> bool {
        self.active
            .borrow()
            .as_ref()
            .is_some_and(|v| Rc::ptr_eq(v, view))
    }
}

#[derive(Clone)]
struct Source {
    transcript: Rc<chat_find::TranscriptScope>,
    message_id: String,
    row: usize,
    slot: usize,
    attachment: Weak<Attachment>,
    opener: glib::WeakRef<gtk4::Button>,
}

impl Source {
    fn current(&self, state: &AppState) -> Option<Arc<Attachment>> {
        let chat = state.live_sessions.get(state.main_session_id.as_ref()?)?;
        let message = chat.messages.get(self.row)?;
        let original = self.attachment.upgrade()?;
        let attachment = message.attachments.get(self.slot)?;
        (message.id == self.message_id
            && message.role == MessageRole::User
            && Arc::ptr_eq(attachment, &original)
            && attachment.is_image
            && acceptable_size(attachment.raw_bytes.len()))
        .then_some(original)
    }

    fn mounted(&self, mw: &MainWindow) -> bool {
        self.opener.upgrade().is_some_and(|button| {
            button.is_mapped()
                && button.is_sensitive()
                && button.is_ancestor(&mw.inner.messages_box)
        })
    }
}

struct View {
    source: Source,
    context: chat_find::Context,
    was_active: bool,
    dialog: glib::WeakRef<adw::Dialog>,
    picture: glib::WeakRef<gtk4::Picture>,
}

fn weak_window(mw: &MainWindow) -> impl Fn() -> Option<MainWindow> + Clone + 'static {
    let inner = Rc::downgrade(&mw.inner);
    let window = mw.window.downgrade();
    move || {
        Some(MainWindow {
            inner: inner.upgrade()?,
            window: window.upgrade()?,
        })
    }
}

impl MainWindow {
    pub(super) fn inline_thumbnail(
        &self,
        scope: Option<&Rc<chat_find::TranscriptScope>>,
        message: &ChatMessage,
        row: usize,
        slot: usize,
        attachment: &Arc<Attachment>,
        lang: Lang,
    ) -> Option<gtk4::Widget> {
        let thumb = self.inner.inline_image.thumbnail(attachment)?;
        let Some(scope) = scope.filter(|_| acceptable_size(attachment.raw_bytes.len())) else {
            return Some(thumb);
        };
        let label = open_label(lang);
        let button = gtk4::Button::builder()
            .css_classes(["flat", OPEN])
            .tooltip_text(label)
            .focus_on_click(false)
            .halign(gtk4::Align::Start)
            .child(&thumb)
            .build();
        button.update_property(&[gtk4::accessible::Property::Label(label)]);
        let source = Source {
            transcript: scope.clone(),
            message_id: message.id.clone(),
            row,
            slot,
            attachment: Arc::downgrade(attachment),
            opener: button.downgrade(),
        };
        let get_window = weak_window(self);
        button.connect_clicked(move |_| {
            if let Some(mw) = get_window() {
                mw.open_inline_image(&source);
            }
        });
        Some(button.upcast())
    }

    fn can_present_inline_image(&self) -> bool {
        self.window.is_mapped()
            && self.window.visible_dialog().is_none()
            && !self.has_main_transient_modal(None)
            && !self.slash_popover_visible()
            && !gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some())
    }

    fn open_inline_image(&self, source: &Source) {
        let viewer = &self.inner.inline_image;
        if viewer.decoding.get()
            || viewer.active.borrow().is_some()
            || !self.can_present_inline_image()
            || !source.mounted(self)
        {
            return;
        }
        let Some(context) = self
            .transcript_view_context()
            .filter(|context| context.same_transcript(&source.transcript))
        else {
            return;
        };
        let Some(image) = source.current(&self.state().borrow()) else {
            return;
        };
        let view = Rc::new(View {
            source: source.clone(),
            context,
            was_active: self.window.is_active(),
            dialog: Default::default(),
            picture: Default::default(),
        });
        viewer.active.replace(Some(view.clone()));
        viewer.decoding.set(true);
        let get_window = weak_window(self);
        glib::spawn_future_local(async move {
            let pixels =
                gio::spawn_blocking(move || super::desktop::decode_image(&image.raw_bytes)).await;
            let Some(mw) = get_window() else { return };
            let viewer = &mw.inner.inline_image;
            viewer.decoding.set(false);
            if !viewer.owns(&view) {
                return;
            }
            if !mw.can_present_inline_image()
                || (view.was_active && !mw.window.is_active())
                || !view.source.mounted(&mw)
                || !mw
                    .transcript_view_context()
                    .is_some_and(|now| view.context.same(&now))
                || view.source.current(&mw.state().borrow()).is_none()
            {
                viewer.active.take();
                return;
            }
            match pixels {
                Ok(Ok(pixels)) => mw.present_inline_image(&view, pixels),
                _ => {
                    viewer.active.take();
                    mw.show_backend_notice(mw.lang().t(
                        "Не удалось открыть изображение",
                        "Could not open the image",
                        "Das Bild konnte nicht geöffnet werden",
                    ));
                }
            };
        });
    }

    pub(in crate::ui) fn sync_inline_viewer(&self) {
        let viewer = &self.inner.inline_image;
        let view = viewer.active.borrow().clone();
        if let Some(view) = view {
            let valid = self
                .transcript_view_context()
                .is_some_and(|now| view.context.same(&now))
                && view.source.current(&self.state().borrow()).is_some();
            if !valid {
                // Invalidate before closing, as ::closed can synchronously
                // run. Closing the exact viewer never dismisses another modal.
                viewer.active.take();
                if let Some(dialog) = view.dialog.upgrade().filter(|d| d.parent().is_some()) {
                    // A physically held key can defer dismissal. Invalidate
                    // the image itself immediately, not only after key-up.
                    if let Some(picture) = view.picture.upgrade() {
                        picture.set_paintable(None::<&gdk::Paintable>);
                    }
                    dialog.close();
                }
            }
        }
    }

    fn present_inline_image(&self, view: &Rc<View>, pixels: image::RgbaImage) {
        let lang = self.lang();
        let (width, height) = pixels.dimensions();
        let data = glib::Bytes::from_owned(pixels.into_raw());
        let texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &data,
            width as usize * 4,
        );
        let picture = gtk4::Picture::builder()
            .paintable(&texture)
            .alternative_text(title(lang))
            .content_fit(gtk4::ContentFit::Contain)
            .css_classes([PICTURE])
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(12)
            .build();
        let dialog = adw::Dialog::builder()
            .title(title(lang))
            .content_width(self.window.width().saturating_sub(24).clamp(280, 820))
            .content_height(self.window.height().saturating_sub(48).clamp(240, 570))
            .build();
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(close_label(lang))
            .css_classes([CLOSE])
            .build();
        close.update_property(&[gtk4::accessible::Property::Label(close_label(lang))]);
        let weak = dialog.downgrade();
        let host = self.window.downgrade();
        close.connect_clicked(move |_| {
            if let Some((dialog, host)) = weak.upgrade().zip(host.upgrade()) {
                if host.visible_dialog().as_ref() == Some(&dialog) {
                    dialog.close();
                }
            }
        });

        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        header.pack_end(&close);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&picture));
        dialog.set_child(Some(&toolbar));
        // Repeated activation while the image opens must not trigger Close
        // or Send. Leave normal Tab navigation and dialog dismissal intact.
        dialog.set_focus(Some(&picture));
        super::shortcuts::guard_dialog(&dialog, &self.window, KEYS);

        let inner = Rc::downgrade(&self.inner);
        let key = Rc::downgrade(view);
        dialog.connect_closed(move |_| {
            if let Some((inner, view)) = inner.upgrade().zip(key.upgrade()) {
                if inner.inline_image.owns(&view) {
                    inner.inline_image.active.take();
                }
            }
        });
        view.dialog.set(Some(&dialog));
        view.picture.set(Some(&picture));
        dialog.present(Some(&self.window));
    }
}

#[cfg(test)]
mod tests;
