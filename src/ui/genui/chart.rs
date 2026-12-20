//! Native Cairo chart renderer for `<chart>` (`bar`, `line`, `donut`, `sparkline`).

use crate::genui::{ChartKind, ChartSeries, ChartSpec};
use gtk4::{cairo, gdk, prelude::*};
use libadwaita as adw;
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::Rc;

const DEFAULT_PALETTE: &[(f64, f64, f64)] = &[
    (0.208, 0.518, 0.894), // Adwaita blue #3584e4
    (0.180, 0.761, 0.494), // Adwaita green #2ec27e
    (0.961, 0.761, 0.067), // Adwaita yellow #f5c211
    (0.902, 0.380, 0.0),   // Adwaita orange #e66100
    (0.569, 0.255, 0.675), // Adwaita purple #9141ac
    (0.878, 0.106, 0.141), // Adwaita red #e01b24
];

fn parse_series_color(color: Option<&str>, idx: usize) -> (f64, f64, f64) {
    if let Some(s) = color {
        if let Ok(rgba) = gdk::RGBA::parse(s.trim()) {
            return (rgba.red() as f64, rgba.green() as f64, rgba.blue() as f64);
        }
    }
    DEFAULT_PALETTE[idx % DEFAULT_PALETTE.len()]
}

fn format_val(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 && v.abs() < 1e9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

pub(super) fn build_chart(spec: &ChartSpec) -> gtk4::Box {
    let container = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["genui-chart"])
        .build();

    if let Some(title) = &spec.title {
        let lbl = gtk4::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        container.append(&lbl);
    }

    let area = gtk4::DrawingArea::builder()
        .content_height(spec.height.clamp(48, 480))
        .hexpand(true)
        .build();

    let hover_x: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    let series = Rc::new(spec.series.clone());
    let kind = spec.kind;

    let hx_draw = hover_x.clone();
    let series_draw = series.clone();
    area.set_draw_func(move |_area, cr, width, height| {
        let w = width as f64;
        let h = height as f64;
        if w < 10.0 || h < 10.0 {
            return;
        }
        let is_dark = adw::StyleManager::default().is_dark();
        let fg = if is_dark {
            (0.95, 0.95, 0.97)
        } else {
            (0.14, 0.14, 0.18)
        };
        let grid_alpha = if is_dark { 0.12 } else { 0.10 };

        match kind {
            ChartKind::Bar => draw_bar(cr, w, h, &series_draw, fg, grid_alpha, hx_draw.get()),
            ChartKind::Line => draw_line(cr, w, h, &series_draw, fg, grid_alpha, hx_draw.get()),
            ChartKind::Sparkline => draw_sparkline(cr, w, h, &series_draw, hx_draw.get()),
            ChartKind::Donut => draw_donut(cr, w, h, &series_draw, fg),
        }
    });

    // Hover motion controller for exact value tooltip.
    let motion = gtk4::EventControllerMotion::new();
    let hx_move = hover_x.clone();
    let series_tip = series.clone();
    let area_weak = area.downgrade();
    motion.connect_motion(move |_ctrl, x, _y| {
        hx_move.set(Some(x));
        if let Some(a) = area_weak.upgrade() {
            let w = a.width() as f64;
            if let Some(tip) = hover_tooltip(&series_tip, kind, x, w) {
                a.set_tooltip_text(Some(&tip));
            } else {
                a.set_tooltip_text(None);
            }
            a.queue_draw();
        }
    });
    let hx_leave = hover_x;
    let area_leave = area.downgrade();
    motion.connect_leave(move |_| {
        hx_leave.set(None);
        if let Some(a) = area_leave.upgrade() {
            a.set_tooltip_text(None);
            a.queue_draw();
        }
    });
    area.add_controller(motion);

    container.append(&area);

    // Compact legend for multi-series or donut charts.
    if spec.series.len() > 1 || (kind == ChartKind::Donut && !spec.series.is_empty()) {
        let legend = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .row_spacing(4)
            .column_spacing(10)
            .build();
        if kind == ChartKind::Donut {
            if let Some(s) = spec.series.first() {
                for (i, v) in s.values.iter().enumerate() {
                    let lbl = s
                        .labels
                        .get(i)
                        .filter(|t| !t.is_empty())
                        .cloned()
                        .unwrap_or_else(|| format!("#{}", i + 1));
                    let c = parse_series_color(None, i);
                    legend.insert(&legend_item(&lbl, &format_val(*v), c), -1);
                }
            }
        } else {
            for (i, s) in spec.series.iter().enumerate() {
                let c = parse_series_color(s.color.as_deref(), i);
                let name = if s.name.is_empty() {
                    format!("Series {}", i + 1)
                } else {
                    s.name.clone()
                };
                legend.insert(&legend_item(&name, "", c), -1);
            }
        }
        container.append(&legend);
    }

    container
}

fn legend_item(name: &str, suffix: &str, color: (f64, f64, f64)) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(5)
        .build();
    let dot = gtk4::DrawingArea::builder()
        .content_width(10)
        .content_height(10)
        .valign(gtk4::Align::Center)
        .build();
    dot.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(color.0, color.1, color.2);
        cr.arc(
            w as f64 / 2.0,
            h as f64 / 2.0,
            w.min(h) as f64 / 2.0,
            0.0,
            TAU,
        );
        let _ = cr.fill();
    });
    let text = if suffix.is_empty() {
        name.to_string()
    } else {
        format!("{name}: {suffix}")
    };
    let lbl = gtk4::Label::builder()
        .label(text)
        .css_classes(["caption", "dim-label"])
        .build();
    row.append(&dot);
    row.append(&lbl);
    row
}

fn hover_tooltip(series: &[ChartSeries], kind: ChartKind, x: f64, width: f64) -> Option<String> {
    if kind == ChartKind::Donut || width < 40.0 {
        return None;
    }
    let max_len = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if max_len == 0 {
        return None;
    }
    let pad_l = if kind == ChartKind::Sparkline {
        4.0
    } else {
        38.0
    };
    let pad_r = 12.0;
    let plot_w = (width - pad_l - pad_r).max(1.0);
    let frac = ((x - pad_l) / plot_w).clamp(0.0, 1.0);
    let idx = if kind == ChartKind::Bar {
        (frac * max_len as f64).floor() as usize
    } else {
        (frac * (max_len.saturating_sub(1)) as f64).round() as usize
    }
    .min(max_len - 1);

    let mut lines = Vec::new();
    if let Some(label) = series
        .iter()
        .find_map(|s| s.labels.get(idx).filter(|l| !l.is_empty()))
    {
        lines.push(label.clone());
    }
    for (i, s) in series.iter().enumerate() {
        if let Some(&v) = s.values.get(idx) {
            let name = if s.name.is_empty() {
                if series.len() == 1 {
                    String::new()
                } else {
                    format!("Series {}", i + 1)
                }
            } else {
                format!("{}: ", s.name)
            };
            lines.push(format!("{name}{}", format_val(v)));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[allow(clippy::too_many_arguments)]
fn draw_axes(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    pad_l: f64,
    pad_r: f64,
    pad_t: f64,
    pad_b: f64,
    min_v: f64,
    max_v: f64,
    fg: (f64, f64, f64),
    grid_alpha: f64,
) {
    let plot_w = (w - pad_l - pad_r).max(1.0);
    let plot_h = (h - pad_t - pad_b).max(1.0);
    cr.set_font_size(10.0);
    for step in 0..=4 {
        let t = step as f64 / 4.0;
        let y = pad_t + plot_h * (1.0 - t);
        cr.set_source_rgba(fg.0, fg.1, fg.2, grid_alpha);
        cr.set_line_width(1.0);
        cr.move_to(pad_l, y);
        cr.line_to(pad_l + plot_w, y);
        let _ = cr.stroke();

        let val = min_v + (max_v - min_v) * t;
        cr.set_source_rgba(fg.0, fg.1, fg.2, 0.55);
        cr.move_to(2.0, y + 3.5);
        let _ = cr.show_text(&format_val(val));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_x_labels(
    cr: &cairo::Context,
    labels: &[String],
    count: usize,
    pad_l: f64,
    plot_w: f64,
    h: f64,
    fg: (f64, f64, f64),
    centered: bool,
) {
    if labels.is_empty() || count == 0 {
        return;
    }
    cr.set_font_size(10.0);
    cr.set_source_rgba(fg.0, fg.1, fg.2, 0.55);
    let stride = (count as f64 / 6.0).ceil().max(1.0) as usize;
    for i in (0..count).step_by(stride) {
        let Some(lbl) = labels.get(i).filter(|s| !s.is_empty()) else {
            continue;
        };
        let x = if centered {
            pad_l + (i as f64 + 0.5) / count as f64 * plot_w
        } else if count == 1 {
            pad_l + plot_w * 0.5
        } else {
            pad_l + i as f64 / (count - 1) as f64 * plot_w
        };
        let short: String = lbl.chars().take(10).collect();
        cr.move_to((x - 14.0).max(pad_l), h - 6.0);
        let _ = cr.show_text(&short);
    }
}

fn value_bounds(series: &[ChartSeries], zero_base: bool) -> (f64, f64) {
    let mut min_v = if zero_base { 0.0_f64 } else { f64::INFINITY };
    let mut max_v = if zero_base {
        0.0_f64
    } else {
        f64::NEG_INFINITY
    };
    for s in series {
        for &v in &s.values {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
    }
    if !min_v.is_finite() || !max_v.is_finite() {
        return (0.0, 1.0);
    }
    if (max_v - min_v).abs() < 1e-9 {
        return (min_v - 1.0, max_v + 1.0);
    }
    (min_v, max_v * 1.08)
}

fn draw_bar(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    series: &[ChartSeries],
    fg: (f64, f64, f64),
    grid_alpha: f64,
    hover_x: Option<f64>,
) {
    let max_len = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if max_len == 0 {
        return;
    }
    let (pad_l, pad_r, pad_t, pad_b) = (38.0, 12.0, 10.0, 22.0);
    let plot_w = (w - pad_l - pad_r).max(1.0);
    let plot_h = (h - pad_t - pad_b).max(1.0);
    let (min_v, max_v) = value_bounds(series, true);
    draw_axes(
        cr, w, h, pad_l, pad_r, pad_t, pad_b, min_v, max_v, fg, grid_alpha,
    );

    let group_w = plot_w / max_len as f64;
    let s_count = series.len().max(1);
    let bar_w = ((group_w * 0.72) / s_count as f64).max(2.0);
    let group_offset = (group_w - bar_w * s_count as f64) * 0.5;
    let hover_idx = hover_x
        .map(|hx| (((hx - pad_l) / plot_w).clamp(0.0, 0.9999) * max_len as f64).floor() as usize);

    for (si, s) in series.iter().enumerate() {
        let c = parse_series_color(s.color.as_deref(), si);
        for (i, &v) in s.values.iter().enumerate() {
            let norm = ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0);
            let bh = norm * plot_h;
            let bx = pad_l + i as f64 * group_w + group_offset + si as f64 * bar_w;
            let by = pad_t + plot_h - bh;
            let alpha = if hover_idx == Some(i) { 1.0 } else { 0.82 };
            cr.set_source_rgba(c.0, c.1, c.2, alpha);
            rounded_top_rect(cr, bx, by, (bar_w - 1.0).max(1.5), bh, 3.0);
            let _ = cr.fill();
        }
    }

    if let Some(labels) = series.iter().map(|s| &s.labels).find(|l| !l.is_empty()) {
        draw_x_labels(cr, labels, max_len, pad_l, plot_w, h, fg, true);
    }
}

fn draw_line(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    series: &[ChartSeries],
    fg: (f64, f64, f64),
    grid_alpha: f64,
    hover_x: Option<f64>,
) {
    let max_len = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if max_len == 0 {
        return;
    }
    let (pad_l, pad_r, pad_t, pad_b) = (38.0, 12.0, 12.0, 22.0);
    let plot_w = (w - pad_l - pad_r).max(1.0);
    let plot_h = (h - pad_t - pad_b).max(1.0);
    let (min_v, max_v) = value_bounds(series, false);
    draw_axes(
        cr, w, h, pad_l, pad_r, pad_t, pad_b, min_v, max_v, fg, grid_alpha,
    );

    let hover_idx = hover_x.map(|hx| {
        (((hx - pad_l) / plot_w).clamp(0.0, 1.0) * (max_len.saturating_sub(1)) as f64).round()
            as usize
    });

    if let Some(idx) = hover_idx {
        let x = if max_len == 1 {
            pad_l + plot_w * 0.5
        } else {
            pad_l + idx as f64 / (max_len - 1) as f64 * plot_w
        };
        cr.set_source_rgba(fg.0, fg.1, fg.2, 0.2);
        cr.set_line_width(1.0);
        cr.move_to(x, pad_t);
        cr.line_to(x, pad_t + plot_h);
        let _ = cr.stroke();
    }

    for (si, s) in series.iter().enumerate() {
        if s.values.is_empty() {
            continue;
        }
        let c = parse_series_color(s.color.as_deref(), si);
        let pts: Vec<(f64, f64)> = s
            .values
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = if s.values.len() == 1 {
                    pad_l + plot_w * 0.5
                } else {
                    pad_l + i as f64 / (s.values.len() - 1) as f64 * plot_w
                };
                let norm = ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0);
                (x, pad_t + plot_h * (1.0 - norm))
            })
            .collect();

        // Soft area fill for single-series charts.
        if series.len() == 1 && pts.len() >= 2 {
            cr.move_to(pts[0].0, pad_t + plot_h);
            for &(x, y) in &pts {
                cr.line_to(x, y);
            }
            cr.line_to(pts[pts.len() - 1].0, pad_t + plot_h);
            cr.close_path();
            cr.set_source_rgba(c.0, c.1, c.2, 0.14);
            let _ = cr.fill();
        }

        cr.set_source_rgba(c.0, c.1, c.2, 0.95);
        cr.set_line_width(2.2);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.set_line_cap(cairo::LineCap::Round);
        for (i, &(x, y)) in pts.iter().enumerate() {
            if i == 0 {
                cr.move_to(x, y);
            } else {
                cr.line_to(x, y);
            }
        }
        let _ = cr.stroke();

        for (i, &(x, y)) in pts.iter().enumerate() {
            let r = if hover_idx == Some(i) { 4.8 } else { 2.8 };
            cr.set_source_rgb(c.0, c.1, c.2);
            cr.arc(x, y, r, 0.0, TAU);
            let _ = cr.fill();
        }
    }

    if let Some(labels) = series.iter().map(|s| &s.labels).find(|l| !l.is_empty()) {
        draw_x_labels(cr, labels, max_len, pad_l, plot_w, h, fg, false);
    }
}

fn draw_sparkline(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    series: &[ChartSeries],
    hover_x: Option<f64>,
) {
    let Some(s) = series.first().filter(|s| !s.values.is_empty()) else {
        return;
    };
    let (pad_l, pad_r, pad_t, pad_b) = (4.0, 4.0, 4.0, 4.0);
    let plot_w = (w - pad_l - pad_r).max(1.0);
    let plot_h = (h - pad_t - pad_b).max(1.0);
    let (min_v, max_v) = value_bounds(std::slice::from_ref(s), false);
    let c = parse_series_color(s.color.as_deref(), 0);
    let pts: Vec<(f64, f64)> = s
        .values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = if s.values.len() == 1 {
                pad_l + plot_w * 0.5
            } else {
                pad_l + i as f64 / (s.values.len() - 1) as f64 * plot_w
            };
            let norm = ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0);
            (x, pad_t + plot_h * (1.0 - norm))
        })
        .collect();

    if pts.len() >= 2 {
        cr.move_to(pts[0].0, pad_t + plot_h);
        for &(x, y) in &pts {
            cr.line_to(x, y);
        }
        cr.line_to(pts[pts.len() - 1].0, pad_t + plot_h);
        cr.close_path();
        cr.set_source_rgba(c.0, c.1, c.2, 0.16);
        let _ = cr.fill();
    }

    cr.set_source_rgba(c.0, c.1, c.2, 0.95);
    cr.set_line_width(2.0);
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();

    if let Some(hx) = hover_x {
        let idx = (((hx - pad_l) / plot_w).clamp(0.0, 1.0) * (pts.len().saturating_sub(1)) as f64)
            .round() as usize;
        if let Some(&(x, y)) = pts.get(idx) {
            cr.set_source_rgb(c.0, c.1, c.2);
            cr.arc(x, y, 4.0, 0.0, TAU);
            let _ = cr.fill();
        }
    }
}

fn draw_donut(cr: &cairo::Context, w: f64, h: f64, series: &[ChartSeries], fg: (f64, f64, f64)) {
    let Some(s) = series.first() else { return };
    let total: f64 = s.values.iter().map(|v| v.max(0.0)).sum();
    if total <= 1e-9 {
        return;
    }
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.42).max(16.0);
    let thickness = (r * 0.36).max(8.0);
    let mut angle = -TAU * 0.25;

    cr.set_line_width(thickness);
    for (i, &v) in s.values.iter().enumerate() {
        let slice = (v.max(0.0) / total) * TAU;
        if slice <= 0.001 {
            continue;
        }
        let c = parse_series_color(None, i);
        cr.set_source_rgb(c.0, c.1, c.2);
        cr.arc(cx, cy, r - thickness * 0.5, angle, angle + slice - 0.02);
        let _ = cr.stroke();
        angle += slice;
    }

    let text = format_val(total);
    cr.set_source_rgba(fg.0, fg.1, fg.2, 0.85);
    cr.set_font_size((r * 0.32).clamp(11.0, 22.0));
    if let Ok(ext) = cr.text_extents(&text) {
        cr.move_to(cx - ext.width() * 0.5, cy + ext.height() * 0.5);
        let _ = cr.show_text(&text);
    }
}

fn rounded_top_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h);
    if h <= 0.5 || w <= 0.5 {
        return;
    }
    cr.new_sub_path();
    cr.move_to(x, y + h);
    cr.line_to(x, y + r);
    cr.arc(
        x + r,
        y + r,
        r,
        std::f64::consts::PI,
        std::f64::consts::PI * 1.5,
    );
    cr.line_to(x + w - r, y);
    cr.arc(x + w - r, y + r, r, std::f64::consts::PI * 1.5, TAU);
    cr.line_to(x + w, y + h);
    cr.close_path();
}
