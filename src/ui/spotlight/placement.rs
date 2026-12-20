//! Wayland places top-level windows. Give a centering compositor a taller
//! transparent surface and pin the card to its top. Replies can grow into
//! the reserve without permanently reducing the scrollable answer height.
use super::*;
use gtk4::cairo::{RectangleInt, Region};

fn launch_height(natural: i32, rise: i32, screen: i32) -> i32 {
    // Leave room for shell chrome even on a laptop with fractional scaling.
    let available = (screen - 96).max(0);
    if rise <= 0 || available <= natural {
        return -1;
    }
    (natural + 2 * rise).min(available)
}

pub(super) fn prepare(window: &gtk4::Window, rise: i32, width: i32, excluded: &[&gtk4::Widget]) {
    if rise == 0 {
        window.set_height_request(-1);
        return;
    }
    if window.is_mapped() {
        return;
    }
    let display = gtk4::prelude::WidgetExt::display(window);
    let monitor = window
        .surface()
        .and_then(|s| display.monitor_at_surface(&s))
        .or_else(|| display.monitors().item(0).and_downcast::<gdk::Monitor>());
    let screen = monitor.map_or(768, |m| m.geometry().height());
    // Measure the compact bar without replies or status chrome so re-opening
    // with an answer does not stack another 2 * rise on top of its height.
    // Use the widget's own visible flag (`get_visible`), not `is_visible`,
    // because the window itself is hidden before presenting.
    let hidden: Vec<&gtk4::Widget> = excluded
        .iter()
        .copied()
        .filter(|w| w.get_visible())
        .collect();
    for widget in &hidden {
        widget.set_visible(false);
    }
    let natural = window
        .child()
        .unwrap()
        .measure(gtk4::Orientation::Vertical, width)
        .1;
    for widget in hidden {
        widget.set_visible(true);
    }
    window.set_height_request(launch_height(natural, rise, screen));
}

// A transparent pixel is still clickable by default. Keep the input region
// in step with the animated revealers, including frames where only the card
// changes size and the top-level surface stays exactly the same size.
pub(super) fn bind(window: &gtk4::Window, panel: &gtk4::Box) {
    let handler = Rc::new(RefCell::new(None));
    let active = handler.clone();
    let panel = panel.downgrade();
    window.connect_map(move |window| {
        let Some(clock) = window.frame_clock() else {
            return;
        };
        let Some(surface) = window.surface() else {
            return;
        };
        let weak = panel.clone();
        let last = Cell::new(None);
        // Run after GTK allocated the panel, but before GDK commits this
        // frame. After paint, the region would wait for the next redraw,
        // leaving the last row of a newly displayed reply unclickable.
        let id = clock.connect_local("layout", true, move |_| {
            let panel = weak.upgrade()?;
            let size = (surface.width(), surface.height(), panel.height());
            if size.0 > 0 && size.2 > 0 && last.replace(Some(size)) != Some(size) {
                let area = RectangleInt::new(0, 0, size.0, size.1.min(size.2));
                surface.set_input_region(&Region::create_rectangle(&area));
            }
            None
        });
        *active.borrow_mut() = Some((clock, id));
    });
    window.connect_unmap(move |_| {
        if let Some((clock, id)) = handler.borrow_mut().take() {
            clock.disconnect(id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_centered_launch_needs_extra_space_and_small_screens_are_bounded() {
        assert_eq!(launch_height(90, 0, 1080), -1);
        assert_eq!(launch_height(90, 100, 1080), 290);
        assert_eq!(launch_height(90, 320, 720), 624);
        assert_eq!(launch_height(640, 180, 720), -1);
    }
}
