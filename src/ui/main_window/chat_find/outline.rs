//! Local outline of rendered user-role bubbles. No history/load operation.
use super::{super::quick_switch::KeyHold, *};
use std::hash::{DefaultHasher, Hash, Hasher};

const LIMIT: usize = 120;
const SOURCE_BYTES: usize = 4096;
const TITLE_CHARS: usize = 84;

pub(in crate::ui) fn title(l: Lang) -> &'static str {
    l.t(
        "Сообщения в чате",
        "Messages in this chat",
        "Nachrichten im Chat",
    )
}

fn excerpt(text: &str) -> Option<String> {
    for line in utf8_prefix(text, SOURCE_BYTES).lines() {
        let mut result = String::new();
        let mut count = 0;
        let mut gap = false;
        for c in line.chars() {
            if c.is_whitespace() {
                gap = !result.is_empty();
            } else if !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                if count + usize::from(gap) >= TITLE_CHARS {
                    result.push('…');
                    break;
                }
                if gap {
                    result.push(' ');
                }
                result.push(c);
                count += 1 + usize::from(gap);
                gap = false;
            }
        }
        if !result.is_empty() {
            return Some(result);
        }
    }
    None
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    key: Key,
    stamp: u64,
    title: String,
}

fn stamp(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    // The row key is the identity; this bounded stamp only distinguishes
    // changes to the part sampled for its preview.
    text.len().hash(&mut h);
    utf8_prefix(text, SOURCE_BYTES).hash(&mut h);
    h.finish()
}

fn visible_user(anchor: &Anchor, parent: &gtk4::Box) -> Option<gtk4::Label> {
    let Body::User(user) = &anchor.body else {
        return None;
    };
    user.upgrade()
        .filter(|w| w.is_visible() && w.is_mapped() && w.is_ancestor(parent))
}

#[derive(Default, PartialEq, Eq)]
struct Snapshot {
    entries: Vec<Entry>,
    limited: bool,
}

fn snapshot(mounted: &Mounted, parent: &gtk4::Box) -> Snapshot {
    let mut result = Snapshot {
        limited: mounted.limited,
        ..Default::default()
    };
    for anchor in mounted.rows.iter().rev() {
        let Some(label) = visible_user(anchor, parent) else {
            continue;
        };
        let text = label.text();
        let Some(title) = excerpt(&text) else {
            continue;
        };
        if result.entries.len() == LIMIT {
            result.limited = true;
            break;
        }
        result.entries.push(Entry {
            key: anchor.key.clone(),
            stamp: stamp(&text),
            title,
        });
    }
    result.entries.reverse();
    result
}

enum Pick {
    Close,
    Row(Entry),
}

pub(in crate::ui) struct Outline {
    pub root: adw::Clamp,
    panel: gtk4::Box,
    header: gtk4::Label,
    close: gtk4::Button,
    status: gtk4::Label,
    list: gtk4::ListBox,
    scroll: gtk4::ScrolledWindow,
    context: RefCell<Option<Context>>,
    before: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
    rows: RefCell<Vec<gtk4::ListBoxRow>>,
    snapshot: RefCell<Snapshot>,
    keys: RefCell<KeyHold>,
    armed: RefCell<Option<Pick>>,
    serial: Cell<u64>,
    tick: RefCell<Option<gtk4::TickCallbackId>>,
}

impl Outline {
    pub fn new(l: Lang) -> Self {
        let close = gtk4::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.add_css_class("chat-outline-close");
        let header = gtk4::Label::builder()
            .css_classes(["heading"])
            .hexpand(true)
            .xalign(0.)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        bar.append(&header);
        bar.append(&close);
        let status = gtk4::Label::builder()
            .css_classes(["caption", "dim-label", "chat-outline-status"])
            .wrap(true)
            .xalign(0.)
            .build();
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .activate_on_single_click(true)
            .css_classes(["boxed-list", "chat-outline-list"])
            .build();
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(220)
            .child(&list)
            .build();
        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .css_classes(["chat-outline"])
            .accessible_role(gtk4::AccessibleRole::Navigation)
            .build();
        panel.append(&bar);
        panel.append(&status);
        panel.append(&scroll);
        let root = adw::Clamp::builder()
            .maximum_size(430)
            .tightening_threshold(360)
            .halign(gtk4::Align::Fill)
            .valign(gtk4::Align::Start)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .child(&panel)
            .visible(false)
            .build();
        let o = Self {
            root,
            panel,
            header,
            close,
            status,
            list,
            scroll,
            context: Default::default(),
            before: Default::default(),
            rows: Default::default(),
            snapshot: Default::default(),
            keys: Default::default(),
            armed: Default::default(),
            serial: Default::default(),
            tick: Default::default(),
        };
        o.translate(l);
        o
    }

    pub fn active(&self) -> bool {
        self.root.is_visible()
    }

    fn translate(&self, l: Lang) {
        self.header.set_label(title(l));
        self.panel
            .update_property(&[gtk4::accessible::Property::Label(title(l))]);
        let close = l.t(
            "Закрыть список сообщений",
            "Close message list",
            "Nachrichtenliste schließen",
        );
        self.close.set_tooltip_text(Some(close));
        self.close
            .update_property(&[gtk4::accessible::Property::Label(close)]);
        self.status(l);
    }

    fn status(&self, l: Lang) {
        let snap = self.snapshot.borrow();
        self.scroll.set_visible(!snap.entries.is_empty());
        self.status
            .set_label(match (snap.entries.is_empty(), snap.limited) {
                (true, true) => l.t(
                    "В этой части ленты нет сообщений пользователя",
                    "No user messages in this part of the conversation",
                    "In diesem Teil des Chats gibt es keine Benutzernachrichten",
                ),
                (true, false) => l.t(
                    "Нет показанных сообщений пользователя",
                    "No displayed user messages",
                    "Keine angezeigten Benutzernachrichten",
                ),
                (false, true) => l.t(
                    "Часть загруженной ленты · до 120 сообщений пользователя",
                    "Part of the loaded conversation · up to 120 user messages",
                    "Teil des geladenen Chats · bis zu 120 Benutzernachrichten",
                ),
                (false, false) => l.t(
                    "Сообщения пользователя из загруженной ленты",
                    "User messages from the loaded conversation",
                    "Benutzernachrichten im geladenen Chat",
                ),
            });
    }

    fn at(&self, row: &gtk4::ListBoxRow) -> Option<Entry> {
        let position = usize::try_from(row.index()).ok()?;
        if self.rows.borrow().get(position)? != row {
            return None;
        }
        self.snapshot.borrow().entries.get(position).cloned()
    }

    fn selected(&self) -> Option<Entry> {
        self.at(&self.list.selected_row()?)
    }

    fn invalidate(&self) {
        self.serial.set(self.serial.get().wrapping_add(1));
        self.armed.take();
        self.keys.borrow_mut().cancel_pick();
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }

    fn clear_rows(&self) {
        for row in self.rows.take() {
            self.list.remove(&row);
        }
        self.snapshot.replace(Snapshot::default());
    }

    pub fn bind(&self, mw: &MainWindow) {
        let get = weak_window(mw);
        let selection = get.clone();
        self.list.connect_row_activated(move |_, row| {
            if let Some(mw) = selection() {
                let o = &mw.inner.chat_outline;
                if !o.keys.borrow().held() {
                    if let Some(entry) = o.at(row) {
                        mw.jump_chat_outline(entry);
                    }
                }
            }
        });
        let changed = get.clone();
        self.list.connect_row_selected(move |_, _| {
            if let Some(mw) = changed() {
                mw.inner.chat_outline.armed.take();
            }
        });
        let dismiss = get.clone();
        self.close.connect_clicked(move |_| {
            if let Some(mw) = dismiss() {
                let o = &mw.inner.chat_outline;
                if o.keys.borrow_mut().defer_close() {
                    o.armed.take();
                } else {
                    mw.retire_chat_outline(true);
                }
            }
        });
        let modal = get.clone();
        mw.window.connect_visible_dialog_notify(move |window| {
            if window.visible_dialog().is_some() {
                if let Some(mw) = modal() {
                    mw.retire_chat_outline(false);
                }
            }
        });
        let focus = get.clone();
        mw.window.connect_focus_widget_notify(move |_| {
            if let Some(mw) = focus() {
                mw.inner.chat_outline.armed.take();
            }
        });
        let visible = get.clone();
        mw.window.connect_visible_notify(move |w| {
            if !w.is_visible() {
                if let Some(mw) = visible() {
                    mw.retire_chat_outline(false);
                }
            }
        });
        mw.window.connect_is_active_notify(move |w| {
            if !w.is_active() {
                if let Some(mw) = get() {
                    let o = &mw.inner.chat_outline;
                    o.keys.replace(KeyHold::default());
                    o.armed.take();
                }
            }
        });
    }
}

fn action_key(key: gdk::Key) -> Option<gdk::Key> {
    match key {
        gdk::Key::space
        | gdk::Key::KP_Space
        | gdk::Key::Return
        | gdk::Key::KP_Enter
        | gdk::Key::ISO_Enter => Some(gdk::Key::Return),
        gdk::Key::Escape => Some(key),
        _ => None,
    }
}

impl MainWindow {
    fn outline_focused(&self) -> bool {
        gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| focus_in(&w, &self.inner.chat_outline.root))
    }

    fn outline_snapshot(&self, context: &Context) -> Option<Snapshot> {
        let m = self.inner.chat_find.mounted.borrow();
        (m.scope.as_ref() == Some(&context.transcript))
            .then(|| snapshot(&m, &self.inner.messages_box))
    }

    pub(in crate::ui::main_window) fn sync_chat_outline(&self, now: Option<&Context>) {
        let o = &self.inner.chat_outline;
        let same = match (o.context.borrow().as_ref(), now) {
            (Some(old), Some(new)) => old.same(new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            o.context.replace(now.cloned());
            self.retire_chat_outline(false);
        }
    }

    pub(in crate::ui) fn translate_chat_outline(&self, l: Lang) {
        self.inner.chat_outline.translate(l);
    }

    fn outline_available(&self) -> bool {
        self.window.is_visible()
            && !self.inner.chat_find.active()
            && self.window.visible_dialog().is_none()
            && !self.slash_popover_visible()
            && !self.inner.saved_history.preview_visible()
            && !self.inner.attachment_clear.slot.is_visible()
            && !gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.ancestor(gtk4::Popover::static_type()).is_some())
    }

    pub(in crate::ui::main_window) fn chat_outline_ticket(&self) -> Option<(Context, u64)> {
        if !self.outline_available() {
            return None;
        }
        let ctx = self.transcript_view_context()?;
        (self.inner.chat_find.mounted.borrow().scope.as_ref() == Some(&ctx.transcript))
            .then(|| (ctx, self.inner.chat_outline.serial.get()))
    }

    pub(in crate::ui::main_window) fn open_chat_outline(
        &self,
        prior: Option<glib::WeakRef<gtk4::Widget>>,
    ) {
        self.sync_chat_find();
        let o = &self.inner.chat_outline;
        if o.active() || o.keys.borrow().held() || self.chat_outline_ticket().is_none() {
            return;
        }
        o.invalidate();
        o.before.replace(
            prior.or_else(|| {
                gtk4::prelude::GtkWindowExt::focus(&self.window).map(|w| w.downgrade())
            }),
        );
        o.root.set_visible(true);
        self.pause_latest_for_transcript_navigation();
        self.refresh_chat_outline();
        if let Some(row) = o.list.selected_row() {
            if row.grab_focus() {
                return;
            }
        }
        o.close.grab_focus();
    }

    pub(super) fn refresh_chat_outline(&self) {
        let o = &self.inner.chat_outline;
        if !o.active() {
            return;
        }
        let Some(new) = self
            .transcript_view_context()
            .as_ref()
            .and_then(|ctx| self.outline_snapshot(ctx))
        else {
            self.retire_chat_outline(false);
            return;
        };
        if *o.snapshot.borrow() == new {
            o.status(self.lang());
            return;
        }
        let selected = o.selected();
        let had_row_focus = gtk4::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.is_ancestor(&o.list));
        if had_row_focus {
            o.close.grab_focus();
        }
        o.armed.take();
        o.clear_rows();
        for (i, entry) in new.entries.iter().enumerate() {
            let item = gtk4::Box::builder()
                .spacing(8)
                .margin_top(7)
                .margin_bottom(7)
                .margin_start(9)
                .margin_end(9)
                .build();
            let index = gtk4::Label::builder()
                .label((i + 1).to_string())
                .css_classes(["numeric", "dim-label"])
                .build();
            let caption = gtk4::Label::builder()
                .label(&entry.title)
                .xalign(0.)
                .hexpand(true)
                .single_line_mode(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            item.append(&index);
            item.append(&caption);
            let row = gtk4::ListBoxRow::builder()
                .focusable(true)
                .child(&item)
                .build();
            row.update_property(&[gtk4::accessible::Property::Label(entry.title.as_str())]);
            o.list.append(&row);
            o.rows.borrow_mut().push(row);
        }
        let selected = selected
            .as_ref()
            .and_then(|p| new.entries.iter().position(|e| e == p))
            .unwrap_or(0);
        o.snapshot.replace(new);
        o.status(self.lang());
        if let Some(row) = o.rows.borrow().get(selected) {
            o.list.select_row(Some(row));
            if had_row_focus {
                row.grab_focus();
            }
        }
    }

    pub(in crate::ui) fn invalidate_outline_jump(&self) {
        let o = &self.inner.chat_outline;
        if !o.active() {
            o.invalidate();
        }
    }

    pub(in crate::ui) fn retire_chat_outline(&self, restore: bool) {
        let o = &self.inner.chat_outline;
        o.invalidate();
        if !o.active() {
            return;
        }
        let prior = o.before.take();
        if self.outline_focused() {
            let restored = restore
                && prior
                    .and_then(|w| w.upgrade())
                    .filter(|w| {
                        w.is_mapped()
                            && w.is_sensitive()
                            && w.root()
                                .is_some_and(|root| root == *self.window.upcast_ref::<gtk4::Root>())
                    })
                    .is_some_and(|prior| {
                        if prior
                            .downcast_ref::<gtk4::Label>()
                            .is_some_and(gtk4::Label::is_selectable)
                        {
                            // Match keyboard help: GtkLabel::grab_focus selects
                            // all its text, while GtkRoot preserves the selection.
                            gtk4::prelude::RootExt::set_focus(&self.window, Some(&prior));
                            gtk4::prelude::RootExt::focus(&self.window).as_ref() == Some(&prior)
                        } else {
                            focus_without_selecting(prior)
                        }
                    });
            if !restored && !self.inner.messages_scroll.grab_focus() {
                gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
            }
        }
        o.root.set_visible(false);
        o.clear_rows();
        self.end_latest_transcript_navigation();
    }

    pub(in crate::ui) fn outline_key_pressed(
        &self,
        key: gdk::Key,
        code: u32,
        mods: gdk::ModifierType,
    ) -> Option<glib::Propagation> {
        let k = action_key(key)?;
        let o = &self.inner.chat_outline;
        let focused = o.active() && self.outline_focused();
        let mut keys = o.keys.borrow_mut();
        if !focused && !keys.held() {
            return None;
        }
        keys.press(k, code, mods)?;
        if k == gdk::Key::Escape {
            o.armed.take();
        } else if keys.consume_arm() && focused {
            let close = gtk4::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| focus_in(&w, &o.close));
            o.armed.replace(if close {
                Some(Pick::Close)
            } else {
                o.selected().map(Pick::Row)
            });
        }
        Some(glib::Propagation::Stop)
    }

    pub(in crate::ui) fn outline_key_released(&self, key: gdk::Key, code: u32) {
        let Some(k) = action_key(key) else { return };
        let o = &self.inner.chat_outline;
        let released = o.keys.borrow_mut().release(k, code);
        let Some(dismiss) = released else { return };
        let armed = o.armed.take();
        if !o.active() || !self.outline_focused() {
            return;
        }
        if dismiss || matches!(armed, Some(Pick::Close)) {
            self.retire_chat_outline(true);
        } else if let Some(Pick::Row(entry)) = armed {
            if o.selected().as_ref() == Some(&entry) {
                self.jump_chat_outline(entry);
            }
        }
    }

    fn jump_chat_outline(&self, entry: Entry) {
        let o = &self.inner.chat_outline;
        let Some(context) = self.transcript_view_context() else {
            return;
        };
        if !o.active()
            || !self.outline_available()
            || !o
                .context
                .borrow()
                .as_ref()
                .is_some_and(|old| old.same(&context))
            || self.outline_target(&context, &entry).is_none()
        {
            return;
        }
        self.retire_chat_outline(true);
        self.queue_outline_jump(entry, context, o.serial.get(), 3);
    }

    fn outline_target(&self, context: &Context, entry: &Entry) -> Option<gtk4::Widget> {
        let m = self.inner.chat_find.mounted.borrow();
        if m.scope.as_ref() != Some(&context.transcript) {
            return None;
        }
        let anchor = m.rows.iter().find(|r| r.key == entry.key)?;
        let label = visible_user(anchor, &self.inner.messages_box)?;
        let text = label.text();
        if stamp(&text) != entry.stamp || excerpt(&text).as_ref() != Some(&entry.title) {
            return None;
        }
        label.parent().filter(|w| {
            w.has_css_class("user-bubble")
                && w.parent().as_ref() == Some(self.inner.messages_box.upcast_ref())
        })
    }

    fn queue_outline_jump(&self, entry: Entry, context: Context, serial: u64, remaining: u8) {
        let get = weak_window(self);
        let idle_get = get.clone();
        let job = RefCell::new(Some((entry, context)));
        let tick = self.inner.messages_scroll.add_tick_callback(move |_, _| {
            if let Some(mw) = get() {
                mw.inner.chat_outline.tick.take();
            }
            if let Some((entry, context)) = job.take() {
                let get = idle_get.clone();
                glib::idle_add_local_once(move || {
                    let Some(mw) = get() else { return };
                    let o = &mw.inner.chat_outline;
                    if o.serial.get() != serial
                        || o.active()
                        || !mw.outline_available()
                        || !mw
                            .transcript_view_context()
                            .is_some_and(|now| context.same(&now))
                    {
                        return;
                    }
                    let Some(row) = mw.outline_target(&context, &entry) else {
                        return;
                    };
                    let adj = mw.inner.messages_scroll.vadjustment();
                    let page = adj.page_size();
                    let bounds = row.compute_bounds(&mw.inner.messages_clamp).filter(|r| {
                        page > 0.
                            && r.height() > 0.
                            && r.width() > 0.
                            && f64::from(r.y()) + f64::from(r.height()).min(page)
                                <= adj.upper() + 1.
                    });
                    if let Some(bounds) = bounds {
                        let top = (f64::from(bounds.y()) - 8.)
                            .clamp(adj.lower(), (adj.upper() - page).max(adj.lower()));
                        mw.latest_outline_scroll(top);
                    } else if remaining > 0 {
                        mw.queue_outline_jump(entry, context, serial, remaining - 1);
                    }
                });
            }
            glib::ControlFlow::Break
        });
        self.inner.chat_outline.tick.replace(Some(tick));
    }
}

#[cfg(test)]
mod tests;
