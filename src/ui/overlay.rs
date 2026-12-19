use crate::state::AppState;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone)]
struct PointerTarget {
    x: f64,
    y: f64,
    label: Option<String>,
}

#[derive(Clone)]
pub struct PointerOverlay {
    window: gtk4::Window,
    inner: Rc<OverlayInner>,
}

struct OverlayInner {
    state: Rc<RefCell<AppState>>,
    drawing_area: gtk4::DrawingArea,
    target: RefCell<Option<PointerTarget>>,
    hide_timer: RefCell<Option<glib::SourceId>>,
}

fn apply_empty_input_region(window: &gtk4::Window) {
    if let Some(surface) = window.surface() {
        let empty = cairo::Region::create();
        surface.set_input_region(&empty);
    }
}

impl PointerOverlay {
    pub fn new(app: &adw::Application, state: Rc<RefCell<AppState>>) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .title("Caduceus Overlay")
            .decorated(false)
            .focusable(false)
            .can_focus(false)
            .css_classes(["transparent-window"])
            .build();
        super::keep_above::sync(&window, &state.borrow().config);
        window.maximize();

        let drawing_area = gtk4::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .build();
        window.set_child(Some(&drawing_area));

        window.connect_realize(|w| {
            apply_empty_input_region(w);
        });
        window.connect_map(|w| {
            apply_empty_input_region(w);
            let w_idle = w.clone();
            glib::idle_add_local_once(move || {
                apply_empty_input_region(&w_idle);
            });
        });
        window.connect_show(|w| {
            apply_empty_input_region(w);
        });

        let inner = Rc::new(OverlayInner {
            state,
            drawing_area: drawing_area.clone(),
            target: RefCell::new(None),
            hide_timer: RefCell::new(None),
        });

        let inner_draw = inner.clone();
        drawing_area.set_draw_func(move |_, cr, width, height| {
            let Some(tgt) = inner_draw.target.borrow().clone() else {
                return;
            };
            let offset_px = inner_draw.state.borrow().config.overlay.top_bar_offset_px as f64;
            draw_pointer(cr, width as f64, height as f64, offset_px, &tgt);
        });

        let key_ctrl = gtk4::EventControllerKey::new();
        let inner_esc = inner.clone();
        let win_esc = window.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(id) = inner_esc.hide_timer.borrow_mut().take() {
                    id.remove();
                }
                *inner_esc.target.borrow_mut() = None;
                win_esc.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(key_ctrl);

        Self { window, inner }
    }

    pub fn show_pointer(&self, x: f64, y: f64, label: Option<String>, duration_sec: Option<u64>) {
        if let Some(id) = self.inner.hide_timer.borrow_mut().take() {
            id.remove();
        }

        *self.inner.target.borrow_mut() = Some(PointerTarget { x, y, label });
        if !self.window.is_visible() {
            self.window.maximize();
            self.window.set_visible(true);
        }
        apply_empty_input_region(&self.window);
        let win_idle = self.window.clone();
        glib::idle_add_local_once(move || {
            apply_empty_input_region(&win_idle);
        });
        self.inner.drawing_area.queue_draw();

        let secs = duration_sec.unwrap_or_else(|| {
            self.inner
                .state
                .borrow()
                .config
                .overlay
                .default_duration_sec
        });
        let secs = secs.max(1);
        let ov = self.clone();
        let source_id =
            glib::timeout_add_local_once(std::time::Duration::from_secs(secs), move || {
                *ov.inner.hide_timer.borrow_mut() = None;
                ov.clear_pointer();
            });
        *self.inner.hide_timer.borrow_mut() = Some(source_id);
    }

    pub fn clear_pointer(&self) {
        if let Some(id) = self.inner.hide_timer.borrow_mut().take() {
            id.remove();
        }
        *self.inner.target.borrow_mut() = None;
        self.inner.drawing_area.queue_draw();
        self.window.set_visible(false);
    }
}

fn normalize_coord(val: f64) -> f64 {
    let n = if val > 1.0 { val / 1000.0 } else { val };
    n.clamp(0.0, 1.0)
}

fn draw_pointer(
    cr: &cairo::Context,
    width: f64,
    height: f64,
    top_bar_offset_px: f64,
    tgt: &PointerTarget,
) {
    let nx = normalize_coord(tgt.x);
    let ny = normalize_coord(tgt.y);
    let px = (nx * width).clamp(4.0, (width - 4.0).max(4.0));
    let py = (ny * height - top_bar_offset_px).clamp(4.0, (height - 4.0).max(4.0));

    // Outer translucent halo ring
    cr.set_source_rgba(0.21, 0.52, 0.89, 0.24);
    cr.arc(px, py, 28.0, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();

    // Crisp accent ring
    cr.set_source_rgba(0.21, 0.52, 0.89, 0.95);
    cr.set_line_width(3.0);
    cr.arc(px, py, 16.0, 0.0, std::f64::consts::TAU);
    let _ = cr.stroke();

    // Inner target dot
    cr.set_source_rgba(1.0, 0.35, 0.25, 0.95);
    cr.arc(px, py, 4.5, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();

    // High-contrast pointer arrow aimed directly at (px, py)
    cr.save().ok();
    cr.move_to(px, py);
    cr.line_to(px + 10.0, py + 24.0);
    cr.line_to(px + 16.0, py + 17.0);
    cr.line_to(px + 25.0, py + 14.0);
    cr.close_path();
    cr.set_source_rgba(0.10, 0.12, 0.16, 0.92);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.98);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
    cr.restore().ok();

    if let Some(ref text) = tgt.label {
        if !text.trim().is_empty() {
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
            cr.set_font_size(14.0);
            if let Ok(ext) = cr.text_extents(text) {
                let pad_x = 12.0;
                let pad_y = 8.0;
                let box_w = ext.width() + pad_x * 2.0;
                let box_h = ext.height() + pad_y * 2.0;

                let mut bx = px + 24.0;
                let mut by = py + 26.0;
                if bx + box_w > width - 12.0 {
                    bx = (px - box_w - 16.0).max(12.0);
                }
                if by + box_h > height - 12.0 {
                    by = (py - box_h - 16.0).max(12.0);
                }

                let r = 8.0;
                cr.new_sub_path();
                cr.arc(bx + box_w - r, by + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
                cr.arc(
                    bx + box_w - r,
                    by + box_h - r,
                    r,
                    0.0,
                    std::f64::consts::FRAC_PI_2,
                );
                cr.arc(
                    bx + r,
                    by + box_h - r,
                    r,
                    std::f64::consts::FRAC_PI_2,
                    std::f64::consts::PI,
                );
                cr.arc(
                    bx + r,
                    by + r,
                    r,
                    std::f64::consts::PI,
                    3.0 * std::f64::consts::FRAC_PI_2,
                );
                cr.close_path();

                cr.set_source_rgba(0.11, 0.12, 0.15, 0.92);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.21, 0.52, 0.89, 0.9);
                cr.set_line_width(1.5);
                let _ = cr.stroke();

                cr.set_source_rgba(0.98, 0.98, 0.99, 1.0);
                cr.move_to(bx + pad_x, by + pad_y + ext.height());
                let _ = cr.show_text(text);
            }
        }
    }
}
