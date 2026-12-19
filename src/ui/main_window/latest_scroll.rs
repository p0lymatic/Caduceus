//! Owns the Main transcript's follow/reading motion. Find is an explicit,
//! exclusive navigation action; none of these paths fetch messages.
use super::{
    chat_find::{Context, TranscriptScope},
    *,
};
use crate::i18n::ResolvedLang as Lang;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

mod bookmarks;

const SHOW_GAP: f64 = 20.;
const END_EPS: f64 = 1.;
// GTK may animate an explicit wheel/key movement over frames.
const MANUAL_SETTLE: Duration = Duration::from_millis(650);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    Earlier,
    Later,
    Scrollbar,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Geometry {
    lower: f64,
    upper: f64,
    page: f64,
    value: f64,
}

impl Geometry {
    fn read(w: &gtk4::Adjustment) -> Option<Self> {
        let g = Self {
            lower: w.lower(),
            upper: w.upper(),
            page: w.page_size(),
            value: w.value(),
        };
        ([g.lower, g.upper, g.page, g.value]
            .into_iter()
            .all(f64::is_finite)
            && g.page > 0.
            && g.upper >= g.lower)
            .then_some(g)
    }

    fn extent(self) -> (f64, f64, f64) {
        (self.lower, self.upper, self.page)
    }
    fn end(self) -> f64 {
        (self.upper - self.page).max(self.lower)
    }
    fn gap(self) -> f64 {
        (self.end() - self.value).max(0.)
    }
    fn bound(self, value: f64) -> f64 {
        value.clamp(self.lower, self.end())
    }
}

struct Row {
    id: String,
    widget: glib::WeakRef<gtk4::Widget>,
}

#[derive(Default)]
pub(super) struct Mounted {
    scope: Option<TranscriptScope>,
    rows: Vec<Row>,
}

impl Mounted {
    pub fn new(scope: Option<TranscriptScope>) -> Self {
        Self {
            scope,
            rows: Vec::new(),
        }
    }

    pub fn add(&mut self, id: &str, widget: &impl IsA<gtk4::Widget>) {
        self.rows.push(Row {
            id: id.into(),
            widget: widget.as_ref().downgrade(),
        });
    }

    fn bounds(&self, at: usize, clamp: &adw::Clamp, parent: &gtk4::Box) -> Option<(f64, f64)> {
        let widget = self.rows.get(at)?.widget.upgrade()?;
        if widget.parent().as_ref() != Some(parent.upcast_ref()) {
            return None;
        }
        let rect = widget.compute_bounds(clamp)?;
        (rect.height() > 0. && rect.width() > 0.)
            .then(|| (f64::from(rect.y()), f64::from(rect.height())))
    }

    fn locate(&self, key: &RowKey) -> Option<usize> {
        if self.rows.get(key.at).is_some_and(|row| row.id == key.id) {
            return Some(key.at);
        }
        self.unique(&key.id)
    }

    fn unique(&self, id: &str) -> Option<usize> {
        let mut found = self.rows.iter().enumerate().filter(|(_, row)| row.id == id);
        let at = found.next()?.0;
        found.next().is_none().then_some(at)
    }
}

struct RowKey {
    id: String,
    at: usize,
    inset: f64,
}
struct Reading {
    row: Option<RowKey>,
    y: f64,
}

pub(super) struct Scroll {
    pub button: gtk4::Button,
    label: gtk4::Label,
    context: RefCell<Option<Context>>,
    owner: RefCell<Option<TranscriptScope>>,
    mounted: RefCell<Mounted>,
    pub follow: Cell<bool>,
    serial: Cell<u64>,
    explicit: Cell<bool>,
    moving: Cell<bool>,
    manual: Cell<Option<Instant>>,
    scrollbar_held: Cell<bool>,
    reflow: Cell<bool>,
    geometry: Cell<Option<Geometry>>,
    reading: RefCell<Option<Reading>>,
    bookmarks: RefCell<bookmarks::Bookmarks>,
    manual_read: Cell<bool>,
    pending: RefCell<Option<gtk4::TickCallbackId>>,
    idle: Cell<Option<u64>>,
}

impl Scroll {
    pub fn new(l: Lang) -> Self {
        let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
        pill.append(&gtk4::Image::from_icon_name("go-bottom-symbolic"));
        let label = gtk4::Label::new(None);
        pill.append(&label);
        let button = gtk4::Button::builder()
            .child(&pill)
            .focus_on_click(false)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::End)
            .margin_bottom(10)
            .visible(false)
            .css_classes(["pill", "chat-jump-latest"])
            .build();
        let scroll = Self {
            button,
            label,
            context: Default::default(),
            owner: Default::default(),
            mounted: Default::default(),
            follow: Cell::new(true),
            serial: Default::default(),
            explicit: Default::default(),
            moving: Default::default(),
            manual: Default::default(),
            scrollbar_held: Default::default(),
            reflow: Default::default(),
            geometry: Default::default(),
            reading: Default::default(),
            bookmarks: Default::default(),
            manual_read: Default::default(),
            pending: Default::default(),
            idle: Default::default(),
        };
        scroll.translate(l);
        scroll
    }

    pub fn translate(&self, l: Lang) {
        self.label
            .set_label(l.t("К последним", "Jump to latest", "Zu den neuesten"));
        let exact = l.t(
            "К последним загруженным сообщениям",
            "Jump to the latest loaded messages",
            "Zu den zuletzt geladenen Nachrichten",
        );
        self.button.set_tooltip_text(Some(exact));
        self.button
            .update_property(&[gtk4::accessible::Property::Label(exact)]);
    }

    fn invalidate(&self) {
        self.serial.set(self.serial.get().wrapping_add(1));
        self.idle.set(None);
        if let Some(tick) = self.pending.take() {
            tick.remove();
        }
    }

    pub fn bind(&self, mw: &MainWindow) {
        let get = weak_main(mw);
        let clicked = get.clone();
        self.button.connect_clicked(move |_| {
            if let Some(mw) = clicked() {
                mw.jump_latest_loaded();
            }
        });
        let mapped = get.clone();
        mw.inner.messages_scroll.connect_map(move |_| {
            if let Some(mw) = mapped() {
                mw.sync_latest_scroll();
                mw.request_latest_motion();
            }
        });
        let modal = get.clone();
        mw.window.connect_visible_dialog_notify(move |window| {
            if let Some(mw) = modal() {
                let s = &mw.inner.latest_scroll;
                if window.visible_dialog().is_some() {
                    s.bookmarks.borrow_mut().consume();
                    s.invalidate();
                    s.explicit.set(false);
                    s.manual.set(None);
                    s.scrollbar_held.set(false);
                } else {
                    mw.request_latest_motion();
                }
                mw.update_latest_button();
            }
        });
        let adj = mw.inner.messages_scroll.vadjustment();
        let changed = get.clone();
        adj.connect_changed(move |_| {
            if let Some(mw) = changed() {
                mw.observe_latest_geometry();
            }
        });
        let changed = get.clone();
        adj.connect_value_changed(move |_| {
            if let Some(mw) = changed() {
                mw.observe_latest_geometry();
            }
        });
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let wheel = get.clone();
        scroll.connect_scroll(move |_, _, dy| {
            if dy != 0. {
                if let Some(mw) = wheel() {
                    mw.manual_latest_motion(if dy < 0. {
                        Motion::Earlier
                    } else {
                        Motion::Later
                    });
                }
            }
            glib::Propagation::Proceed
        });
        mw.inner.messages_scroll.add_controller(scroll);
        let key = get.clone();
        mw.inner
            .messages_scroll
            .connect_scroll_child(move |_, how, horizontal| {
                use gtk4::ScrollType::{
                    End, PageBackward, PageDown, PageForward, PageUp, Start, StepBackward,
                    StepDown, StepForward, StepUp,
                };
                // Use GTK's scroll action, not the key before a focused text
                // widget has had a chance to handle it as a caret movement.
                let direction = match (how, horizontal) {
                    (Start | StepBackward | StepUp | PageBackward | PageUp, false) => {
                        Some(Motion::Earlier)
                    }
                    (End | StepForward | StepDown | PageForward | PageDown, false) => {
                        Some(Motion::Later)
                    }
                    _ => None,
                };
                if let Some((mw, direction)) = key().zip(direction) {
                    mw.manual_latest_motion(direction);
                }
                false // let GTK perform the actual native scroll
            });
        let focus = get.clone();
        mw.window.connect_focus_widget_notify(move |_| {
            if let Some(mw) = focus() {
                mw.inner.latest_scroll.manual.set(None);
            }
        });
        // A thumb can be held longer than the smooth-wheel budget.
        // Observe its native gesture without claiming the GTK scroll.
        let bar = mw.inner.messages_scroll.vscrollbar();
        let press = gtk4::GestureClick::new();
        press.set_button(1);
        press.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let held = get.clone();
        press.connect_pressed(move |_, _, _, _| {
            if let Some(mw) = held() {
                mw.manual_latest_motion(Motion::Scrollbar);
            }
        });
        let finish = move || {
            if let Some(mw) = get() {
                mw.inner.latest_scroll.scrollbar_held.set(false);
            }
        };
        let released = finish.clone();
        press.connect_released(move |_, _, _, _| released());
        let lost = finish.clone();
        press.connect_unpaired_release(move |_, _, _, _, _| lost());
        let end = finish.clone();
        press.connect_end(move |_, _| end());
        let cancelled = finish.clone();
        press.connect_cancel(move |_, _| cancelled());
        bar.connect_unmap(move |_| finish());
        bar.add_controller(press);
    }
}

fn weak_main(mw: &MainWindow) -> impl Fn() -> Option<MainWindow> + Clone + 'static {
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
    fn latest_interactive(&self) -> bool {
        let s = &self.inner.latest_scroll;
        !self.inner.chat_find.active()
            && self.window.visible_dialog().is_none()
            && s.context.borrow().is_some()
            && s.mounted.borrow().scope.is_some()
            && s.mounted.borrow().scope == *s.owner.borrow()
    }

    pub(super) fn sync_latest_scroll(&self) {
        self.sync_reading_bookmarks();
        let s = &self.inner.latest_scroll;
        let owner = TranscriptScope::from_state(&self.state().borrow());
        let shown = self.transcript_view_context();
        let same = match (&*s.context.borrow(), &shown) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        let same_owner = *s.owner.borrow() == owner;
        if !same || !same_owner {
            s.invalidate();
            s.manual.set(None);
            s.scrollbar_held.set(false);
            s.explicit.set(false);
            s.context.replace(shown);
            if !same_owner {
                s.owner.replace(owner);
                s.follow.set(true); // initial view of a different chat
                s.manual_read.set(false);
                s.reading.take();
                s.reflow.set(false);
                s.geometry.take();
            }
            self.request_latest_motion();
        }
        self.update_latest_button();
    }

    fn update_latest_button(&self) {
        let s = &self.inner.latest_scroll;
        let mapped = self.inner.messages_scroll.is_mapped();
        let below = Geometry::read(&self.inner.messages_scroll.vadjustment())
            .is_some_and(|g| g.gap() > SHOW_GAP);
        let visible =
            self.latest_interactive() && !self.inner.chat_outline.active() && mapped && below;
        if s.button.is_visible()
            && !visible
            && gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|w| {
                w == *s.button.upcast_ref::<gtk4::Widget>() || w.is_ancestor(&s.button)
            })
            && (!self.latest_interactive() || !self.inner.messages_scroll.grab_focus())
        {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
        }
        s.button.set_visible(visible);
    }

    fn remember_latest_reading(&self) {
        let s = &self.inner.latest_scroll;
        let Some(g) = Geometry::read(&self.inner.messages_scroll.vadjustment()) else {
            return;
        };
        let m = s.mounted.borrow();
        let parent = &self.inner.messages_box;
        let clamp = &self.inner.messages_clamp;
        // Render order follows the vertical box. Search the first row
        // intersecting the top without walking every row on each wheel tick.
        let at = m.rows.partition_point(|r| {
            let Some(w) = r.widget.upgrade() else {
                return false;
            };
            w.compute_bounds(clamp).is_some_and(|rect| {
                rect.height() > 0. && f64::from(rect.y() + rect.height()) <= g.value + END_EPS
            })
        });
        let row = m.bounds(at, clamp, parent).map(|(top, _)| RowKey {
            id: m.rows[at].id.clone(),
            at,
            inset: g.value - top,
        });
        drop(m);
        s.reading.replace(Some(Reading { row, y: g.value }));
    }

    pub(super) fn before_latest_layout(&self) {
        if self.inner.chat_find.active() {
            return; // Find owns any pending position in this viewport.
        }
        let s = &self.inner.latest_scroll;
        if !s.explicit.get() && self.transcript_selection_active() {
            s.follow.set(false);
        }
        if self.latest_interactive() && !s.follow.get() && !s.reflow.get() {
            self.remember_latest_reading();
        }
        s.reflow.set(true);
        s.manual.set(None);
    }

    pub(super) fn mount_latest_rows(&self, rows: Mounted) {
        self.inner.latest_scroll.mounted.replace(rows);
        self.request_latest_motion();
        self.update_latest_button();
    }

    pub(super) fn pause_latest_for_transcript_navigation(&self) {
        let s = &self.inner.latest_scroll;
        s.bookmarks.borrow_mut().consume();
        s.manual_read.set(false);
        s.invalidate();
        s.follow.set(false);
        s.explicit.set(false);
        s.manual.set(None);
        s.scrollbar_held.set(false);
        s.reflow.set(false);
        self.remember_latest_reading();
        self.update_latest_button();
    }

    pub(super) fn end_latest_transcript_navigation(&self) {
        let s = &self.inner.latest_scroll;
        s.reflow.set(false);
        self.sync_latest_scroll();
        if self.latest_interactive() && !s.follow.get() {
            self.remember_latest_reading();
        }
    }

    pub(super) fn latest_find_scroll(&self, value: f64) {
        if self.inner.chat_find.active() {
            self.write_latest_value(value);
            self.remember_latest_reading();
        }
    }

    pub(super) fn latest_outline_scroll(&self, value: f64) {
        if !self.latest_interactive() {
            return;
        }
        // Explicit navigation behaves like choosing a reading position,
        // never like re-arming follow-to-bottom.
        self.pause_latest_for_transcript_navigation();
        self.write_latest_value(value);
        self.remember_latest_reading();
        self.update_latest_button();
    }

    fn manual_latest_motion(&self, motion: Motion) {
        let s = &self.inner.latest_scroll;
        if !self.latest_interactive() {
            return;
        }
        self.invalidate_outline_jump();
        if s.bookmarks.borrow_mut().consume() {
            s.follow.set(false);
        }
        s.manual_read.set(true);
        // A fast A → B → A can remount with an identical physical
        // extent, so GTK need not send another 'changed'. Use current
        // bounds before native keyboard/wheel/thumb motion moves them.
        let physical = Geometry::read(&self.inner.messages_scroll.vadjustment());
        s.geometry.set(physical);
        s.invalidate();
        s.explicit.set(false);
        s.reflow.set(false);
        match motion {
            Motion::Earlier => {
                s.manual.set(None);
                s.scrollbar_held.set(false);
                s.follow.set(false);
                self.remember_latest_reading();
            }
            Motion::Later => {
                s.scrollbar_held.set(false);
                s.manual.set(Some(Instant::now() + MANUAL_SETTLE));
                if !self.inner.chat_outline.active() && physical.is_some_and(|g| g.gap() <= END_EPS)
                {
                    // GTK doesn't signal when End or a wheel-down action
                    // lands where we already are after a layout clamp.
                    s.follow.set(true);
                    s.manual_read.set(false);
                }
            }
            Motion::Scrollbar => {
                s.manual.set(None);
                s.scrollbar_held.set(true);
            }
        }
    }

    fn observe_latest_geometry(&self) {
        let s = &self.inner.latest_scroll;
        let new = Geometry::read(&self.inner.messages_scroll.vadjustment());
        let previous = s.geometry.replace(new);
        if s.moving.get() {
            return;
        }
        if self.latest_interactive() {
            if let Some(new) = new {
                if previous.is_none_or(|old| old.extent() != new.extent()) {
                    // A clamp/resize is not a request to resume following.
                    s.reflow.set(true);
                    self.request_latest_motion();
                } else if (!s.reflow.get() || s.scrollbar_held.get())
                    && previous.is_some_and(|old| (old.value - new.value).abs() > 0.01)
                {
                    s.invalidate();
                    s.explicit.set(false);
                    s.reflow.set(false);
                    let user = s.scrollbar_held.get()
                        || s.manual.get().is_some_and(|until| Instant::now() <= until);
                    s.follow.set(
                        !self.inner.chat_outline.active()
                            && new.gap() <= END_EPS
                            && (s.follow.get() || user),
                    );
                    if s.follow.get() {
                        s.manual_read.set(false);
                        s.manual.set(None);
                    }
                    self.remember_latest_reading();
                }
            }
        }
        self.update_latest_button();
    }

    fn jump_latest_loaded(&self) {
        self.sync_latest_scroll();
        let s = &self.inner.latest_scroll;
        if !s.button.is_visible() || !self.latest_interactive() {
            return;
        }
        self.invalidate_outline_jump();
        s.bookmarks.borrow_mut().consume();
        s.manual_read.set(false);
        s.invalidate();
        s.follow.set(true);
        s.explicit.set(true);
        s.manual.set(None);
        s.scrollbar_held.set(false);
        s.reading.take();
        self.request_latest_motion();
    }

    pub(super) fn request_latest_motion(&self) {
        let s = &self.inner.latest_scroll;
        if self.latest_interactive()
            && (s.follow.get() || s.reflow.get() || s.bookmarks.borrow().prepared().is_some())
            && s.pending.borrow().is_none()
            && s.idle.get().is_none()
        {
            self.queue_latest_frame(s.serial.get(), 3);
        }
    }

    fn queue_latest_frame(&self, serial: u64, remaining: u8) {
        let get = weak_main(self);
        let cb = self.inner.messages_scroll.add_tick_callback(move |_, _| {
            if let Some(mw) = get() {
                let s = &mw.inner.latest_scroll;
                s.pending.take();
                s.idle.set(Some(serial));
                let get = get.clone();
                glib::idle_add_local_once(move || {
                    if let Some(mw) = get() {
                        let s = &mw.inner.latest_scroll;
                        if s.idle.get() == Some(serial) {
                            s.idle.set(None);
                            mw.settle_latest_scroll(serial, remaining);
                        }
                    }
                });
            }
            glib::ControlFlow::Break
        });
        self.inner.latest_scroll.pending.replace(Some(cb));
    }

    fn settle_latest_scroll(&self, serial: u64, remaining: u8) {
        self.sync_latest_scroll();
        let s = &self.inner.latest_scroll;
        if s.serial.get() != serial || !self.latest_interactive() {
            return;
        }
        let retry = || {
            if remaining > 0 && s.pending.borrow().is_none() {
                self.queue_latest_frame(serial, remaining - 1);
                true
            } else {
                false
            }
        };
        let adj = self.inner.messages_scroll.vadjustment();
        let Some(g) = Geometry::read(&adj) else {
            if !retry() {
                if s.bookmarks.borrow_mut().consume() {
                    s.follow.set(true);
                }
                s.reflow.set(false);
                s.explicit.set(false);
            }
            return;
        };
        let bookmark = s.bookmarks.borrow().prepared().cloned();
        let restored = if let Some(bookmark) = bookmark {
            let at = s.mounted.borrow().unique(&bookmark.id);
            let target = at.and_then(|at| {
                s.mounted
                    .borrow()
                    .bounds(at, &self.inner.messages_clamp, &self.inner.messages_box)
            });
            let ready = target.filter(|(top, height)| {
                self.inner.messages_scroll.is_mapped() && top + height <= g.upper + 1.
            });
            if at.is_some() && ready.is_none() && retry() {
                return;
            }
            s.bookmarks.borrow_mut().consume();
            s.follow.set(true);
            ready
                .map(|(top, height)| g.bound(top + bookmark.inset.min((height - 1.).max(0.))))
                .filter(|y| g.end() - y > END_EPS)
        } else {
            None
        };
        if let Some(value) = restored {
            s.follow.set(false);
            s.manual_read.set(true);
            self.write_latest_value(value);
            self.remember_latest_reading();
        } else if s.scrollbar_held.get() {
            self.remember_latest_reading();
        } else if s.follow.get() {
            if !s.explicit.get() && self.transcript_selection_active() {
                s.follow.set(false);
                self.remember_latest_reading();
            } else {
                self.write_latest_value(g.end());
            }
        } else if s.reflow.get() {
            let target = {
                let reading = s.reading.borrow();
                let mounted = s.mounted.borrow();
                reading.as_ref().map(|anchor| {
                    let Some(key) = anchor.row.as_ref() else {
                        return (anchor.y, true);
                    };
                    let Some(at) = mounted.locate(key) else {
                        return (anchor.y, true);
                    };
                    mounted
                        .bounds(at, &self.inner.messages_clamp, &self.inner.messages_box)
                        .map_or((anchor.y, false), |(top, height)| {
                            (
                                top + key.inset.min((height - 1.).max(0.)),
                                top + height <= g.upper + 1.,
                            )
                        })
                })
            };
            if let Some((value, ready)) = target {
                if !ready && retry() {
                    return;
                }
                self.write_latest_value(g.bound(value));
            }
            self.remember_latest_reading();
        }
        s.reflow.set(false);
        s.explicit.set(false);
        self.update_latest_button();
    }

    /// GTK can snapshot the formerly focused label after its row was
    /// unparented. Move focus only if the retiring subtree actually owns
    /// it. Preserve the existing composer fallback for tool disclosure;
    /// otherwise use the neutral transcript, never a Send/Stop action.
    pub(super) fn park_latest_focus(&self, retiring: &impl IsA<gtk4::Widget>) -> Option<ToolFocus> {
        let root = retiring.root()?;
        let _focused = root.focus().filter(|w| w.is_ancestor(retiring))?;
        let tool = ToolFocus::capture(retiring);
        let parked = if tool.is_some() {
            self.inner.input_view.grab_focus()
        } else {
            self.inner.messages_scroll.grab_focus()
        };
        if !parked || root.focus().is_some_and(|w| w.is_ancestor(retiring)) {
            root.set_focus(None::<&gtk4::Widget>);
        }
        tool
    }

    fn transcript_selection_active(&self) -> bool {
        gtk4::prelude::GtkWindowExt::focus(&self.window)
            .filter(|w| w.is_ancestor(&self.inner.messages_box))
            .and_downcast::<gtk4::Label>()
            .is_some_and(|w| w.selection_bounds().is_some())
    }

    fn write_latest_value(&self, value: f64) {
        let s = &self.inner.latest_scroll;
        let adj = self.inner.messages_scroll.vadjustment();
        s.moving.set(true);
        adj.set_value(value);
        s.moving.set(false);
        s.geometry.set(Geometry::read(&adj));
    }
}

#[cfg(test)]
mod tests;
