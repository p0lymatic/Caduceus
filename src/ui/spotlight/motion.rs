//! Draw only the compact input strip. The frame clock sleeps once the
//! animation settles and never renders the transcript as part of the effect.
use super::*;
use gtk4::cairo::{Context, LinearGradient, RadialGradient};
use std::f64::consts::TAU;

#[derive(Default)]
struct State {
    enabled: Cell<bool>,
    ticking: Cell<bool>,
    busy: Cell<bool>,
    strength: Cell<f64>,
    hover: Cell<f64>,
    target: Cell<f64>,
    phase: Cell<f64>,
    flash: Cell<f64>,
    screen: Cell<bool>,
    status: Cell<u8>,
}

#[derive(Clone)]
pub(super) struct Motion {
    state: Rc<State>,
    canvas: glib::WeakRef<gtk4::DrawingArea>,
    pub root: gtk4::Overlay,
}

impl Motion {
    pub fn new(row: &gtk4::Box) -> Self {
        let root = gtk4::Overlay::new();
        let canvas = gtk4::DrawingArea::builder()
            .can_target(false)
            .hexpand(true)
            .build();
        root.set_child(Some(&canvas));
        root.add_overlay(row);
        root.set_measure_overlay(row, true);
        let state = Rc::new(State::default());
        state.hover.set(0.26);
        state.target.set(0.26);
        let s = state.clone();
        canvas.set_draw_func(move |w, cr, ww, hh| {
            let rtl = w.direction() == gtk4::TextDirection::Rtl;
            if rtl {
                cr.translate(ww as f64, 0.);
                cr.scale(-1., 1.)
            }
            draw(&s, cr, ww as f64, hh as f64);
        });
        let pointer = gtk4::EventControllerMotion::new();
        let state_move = state.clone();
        let weak = canvas.downgrade();
        pointer.connect_motion(move |_, x, _| {
            if let Some(w) = weak
                .upgrade()
                .filter(|w| w.width() > 0 && state_move.enabled.get())
            {
                let t = x / w.width() as f64;
                state_move
                    .target
                    .set(if w.direction() == gtk4::TextDirection::Rtl {
                        1. - t
                    } else {
                        t
                    });
                wake(&state_move, &w)
            }
        });
        let state_leave = state.clone();
        let weak = canvas.downgrade();
        pointer.connect_leave(move |_| {
            state_leave.target.set(0.26);
            if let Some(w) = weak.upgrade() {
                wake(&state_leave, &w)
            }
        });
        root.add_controller(pointer);
        Self {
            state,
            canvas: canvas.downgrade(),
            root,
        }
    }

    pub fn update(&self, connection: &ConnectionStatus, busy: bool, screen: bool, enabled: bool) {
        let Some(w) = self.canvas.upgrade() else {
            return;
        };
        let s = &self.state;
        let status = match connection {
            ConnectionStatus::Connected => 2,
            ConnectionStatus::Connecting => 1,
            _ => 0,
        };
        let changed = (s.busy.replace(busy) != busy)
            | (s.status.replace(status) != status)
            | (s.screen.replace(screen) != screen)
            | (s.enabled.replace(enabled) != enabled);
        if changed {
            self.pulse()
        } else if busy && enabled {
            wake(s, &w)
        }
    }

    pub fn pulse(&self) {
        if let Some(w) = self.canvas.upgrade() {
            self.state.flash.set(1.);
            wake(&self.state, &w)
        }
    }
}

fn wake(s: &Rc<State>, area: &gtk4::DrawingArea) {
    if !s.enabled.get() {
        s.strength.set(if s.busy.get() { 1. } else { 0. });
        s.flash.set(0.);
        s.hover.set(0.26);
        area.queue_draw();
        return;
    }
    if !area.is_mapped() || s.ticking.replace(true) {
        return;
    }
    let s = s.clone();
    let last = Cell::new(0);
    area.add_tick_callback(move |w, clock| {
        if !s.enabled.get() || !w.is_mapped() {
            s.ticking.set(false);
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        let dt = if last.get() == 0 {
            1. / 60.
        } else {
            ((now - last.get()) as f64 * 1e-6).min(0.05)
        };
        if dt < 0.014 {
            return glib::ControlFlow::Continue;
        }
        last.set(now);
        let busy = s.busy.get();
        let dest = if busy { 1. } else { 0. };
        let level = dest + (s.strength.get() - dest) * (-dt * 5.6).exp();
        let pos = s.target.get() + (s.hover.get() - s.target.get()) * (-dt * 8.4).exp();
        let flash = s.flash.get() * (-dt * 4.8).exp();
        s.strength.set(level);
        s.hover.set(pos);
        s.flash.set(flash);
        s.phase
            .set((s.phase.get() + dt * (1.3 + level * 1.6 + flash * 4.)) % (TAU * 10.));
        w.queue_draw();
        if !busy && level < 0.002 && flash < 0.002 && (pos - s.target.get()).abs() < 0.001 {
            s.ticking.set(false);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn glow(cr: &Context, x: f64, y: f64, r: f64, c: (f64, f64, f64), a: f64) {
    let g = RadialGradient::new(x, y, 0., x, y, r);
    g.add_color_stop_rgba(0., c.0, c.1, c.2, a);
    g.add_color_stop_rgba(1., c.0, c.1, c.2, 0.);
    let _ = cr.set_source(&g);
    let _ = cr.paint();
}

fn draw(s: &State, cr: &Context, w: f64, h: f64) {
    let time = s.phase.get();
    let level = s.strength.get();
    let flash = s.flash.get();
    let cover = s.screen.get();
    let (blue, teal, violet) = ((0.16, 0.4, 1.), (0., 0.78, 0.85), (0.52, 0.27, 1.));
    let _ = cr.save();
    // The soft edge of the wash stops at the border of the entry.
    cr.rectangle(0., 0., w, h);
    cr.clip();
    glow(
        cr,
        22.,
        h * 0.48,
        136.,
        blue,
        0.085 + level * 0.08 + flash * 0.14,
    );
    glow(
        cr,
        w * s.hover.get(),
        -20.,
        w * 0.33,
        teal,
        0.055 + level * 0.045,
    );
    glow(
        cr,
        w - 15.,
        h,
        184.,
        if cover { teal } else { violet },
        if cover { 0.145 } else { 0.058 } + level * 0.05,
    );
    if level > 0.001 || flash > 0.002 {
        let a = level + flash * 0.45;
        let pos = (time * 0.6).sin() * 0.43 + 0.5;
        glow(cr, w * pos, h + 36., w * 0.26, violet, a * 0.132);
        let line = LinearGradient::new(0., 0., w, 0.);
        for (offset, c) in [(0., blue), (0.42, violet), (0.74, teal), (1., blue)] {
            line.add_color_stop_rgba(
                offset,
                c.0,
                c.1,
                c.2,
                a * (0.12 + 0.67 * (1. - (offset - pos).abs()).powi(3)),
            );
        }
        let _ = cr.set_source(&line);
        cr.set_line_width(1.25);
        cr.move_to(0., h - 0.7);
        cr.line_to(w, h - 0.7);
        let _ = cr.stroke();
    }
    let _ = cr.restore();

    // Small glass sphere, with two independently moving ribbons clipped to
    // its lens. Its status badge uses the verified connection state.
    let x = 32.;
    let y = h / 2.;
    let _ = cr.save();
    cr.translate(x, y);
    let radius = 13.8 + level * 0.65 * (time * 1.7).sin() + flash * 1.6;
    glow(cr, 0., 1., radius + 7., blue, 0.24 + level * 0.2);
    cr.arc(0., 0., radius, 0., TAU);
    cr.clip();
    let iris = RadialGradient::new(-6., -9., 0., 1., 0., 19.);
    iris.add_color_stop_rgb(0., 0.52, 0.92, 1.);
    iris.add_color_stop_rgb(0.44, 0.26, 0.55, 1.);
    iris.add_color_stop_rgb(0.76, 0.25, 0.24, 0.9);
    iris.add_color_stop_rgb(1., 0.08, 0.11, 0.47);
    let _ = cr.set_source(&iris);
    let _ = cr.paint();
    cr.rotate(-0.4 + time.sin() * 0.24);
    for (i, c) in [teal, violet].into_iter().enumerate() {
        let phase = time + i as f64 * 2.7;
        let depth = phase.sin() * 6.;
        let grad = LinearGradient::new(0., -7., 0., 16.);
        grad.add_color_stop_rgba(0., c.0, c.1, c.2, 0.95);
        grad.add_color_stop_rgba(1., c.0, c.1, c.2, 0.17);
        cr.move_to(-18., -3. + depth);
        cr.curve_to(
            -3.,
            -15. - depth,
            -2.,
            12. + depth,
            18.,
            -6. + phase.cos() * 4.,
        );
        cr.line_to(18., 18.);
        cr.line_to(-18., 18.);
        cr.close_path();
        let _ = cr.set_source(&grad);
        let _ = cr.fill();
    }
    glow(cr, 6., 10., 11., (0.28, 0.89, 1.), 0.86);
    glow(cr, -5., -10., 10., (1., 1., 1.), 0.56);
    cr.arc(0., 0., radius - 0.6, 0., TAU);
    cr.set_line_width(1.);
    cr.set_source_rgba(1., 1., 1., 0.38);
    let _ = cr.stroke();
    cr.move_to(-9., -4.);
    cr.curve_to(-4., -13., 3., -9., 5., -8.);
    cr.curve_to(-3., -9., -6., -4., -9., -4.);
    cr.set_source_rgba(1., 1., 1., 0.8);
    let _ = cr.fill();
    let _ = cr.restore();

    let (r, g, b) = match s.status.get() {
        2 => (0.12, 0.73, 0.48),
        1 => (0.97, 0.65, 0.14),
        _ => (0.97, 0.32, 0.35),
    };
    cr.arc(x + 10.5, y + 10., 4.1, 0., TAU);
    cr.set_source_rgb(r, g, b);
    let _ = cr.fill_preserve();
    cr.set_line_width(1.6);
    cr.set_source_rgba(1., 1., 1., 0.93);
    let _ = cr.stroke();
}
