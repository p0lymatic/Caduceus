//! A bounded, inert view of GFM table events. It has no interaction with
//! image, URL, attachment or gateway handlers.
use super::{escape_pango, ResolvedLang};
use gtk4::{prelude::*, Justification};
use pulldown_cmark::{Alignment, Event, Tag, TagEnd};

const COLUMNS: usize = 8;
const ROWS: usize = 41; // header + data
const CELL_BYTES: usize = 768;
const TABLES: usize = 12;
const CELLS: usize = 384;
const TEXT_BYTES: usize = 48 * 1024;
const TABLE: &str = "markdown-table";
const SCROLLER: &str = "markdown-table-scroll";
const GRID: &str = "markdown-table-grid";
const CELL: &str = "markdown-table-cell";

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    columns: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    limited: bool,
}

pub(super) struct Budget {
    tables: usize,
    cells: usize,
    text: usize,
    omitted: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            tables: TABLES,
            cells: CELLS,
            text: TEXT_BYTES,
            omitted: false,
        }
    }
}

impl Budget {
    pub(super) fn read<'a>(
        &mut self,
        mut columns: Vec<Alignment>,
        events: &mut impl Iterator<Item = Event<'a>>,
    ) -> Option<Table> {
        let mut limited = columns.len() > COLUMNS;
        columns.truncate(COLUMNS);
        let width = columns.len();
        if width == 0 || self.tables == 0 || self.cells < width || self.text == 0 {
            events
                .take_while(|event| !matches!(event, Event::End(TagEnd::Table)))
                .for_each(drop);
            return if std::mem::replace(&mut self.omitted, true) {
                None
            } else {
                Some(Table {
                    columns: Vec::new(),
                    rows: Vec::new(),
                    limited: true,
                })
            };
        }
        self.tables -= 1;
        let mut rows = Vec::new();
        let mut row: Option<Vec<String>> = None;
        let mut cell: Option<Cell> = None;
        for event in events {
            match event {
                // In pulldown-cmark the head contains cells directly, not
                // a TableRow. Missing trailing cells still have start/end.
                Event::Start(Tag::TableHead | Tag::TableRow) => {
                    let allowed = rows.len() < ROWS && self.cells >= width && self.text > 0;
                    limited |= !allowed;
                    if allowed {
                        self.cells -= width;
                        row = Some(Vec::with_capacity(width));
                    }
                }
                Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                    if let Some(mut row) = row.take() {
                        row.resize_with(width, String::new);
                        rows.push(row);
                    }
                }
                Event::Start(Tag::TableCell) => {
                    if row.as_ref().is_some_and(|r| r.len() < width) {
                        cell = Some(Cell::default());
                    }
                }
                Event::End(TagEnd::TableCell) => {
                    if let (Some(row), Some(cell)) = (row.as_mut(), cell.take()) {
                        limited |= cell.limited;
                        row.push(cell.finish());
                    }
                }
                Event::End(TagEnd::Table) => break,
                event => {
                    if let Some(cell) = cell.as_mut() {
                        cell.event(event, &mut self.text);
                    }
                }
            }
        }
        Some(Table {
            columns,
            rows,
            limited,
        })
    }
}

const INLINE: [(&str, &str); 4] = [
    ("<i>", "</i>"),
    ("<b>", "</b>"),
    ("<s>", "</s>"),
    (super::INLINE_CODE_OPEN, super::INLINE_CODE_CLOSE),
];

#[derive(Default)]
struct Cell {
    markup: String,
    depth: [usize; 3],
    style: u8,
    bytes: usize,
    limited: bool,
}

impl Cell {
    fn event(&mut self, event: Event<'_>, remaining: &mut usize) {
        match event {
            Event::Start(Tag::Emphasis) => self.depth[0] += 1,
            Event::Start(Tag::Strong) => self.depth[1] += 1,
            Event::Start(Tag::Strikethrough) => self.depth[2] += 1,
            Event::End(TagEnd::Emphasis) => self.depth[0] = self.depth[0].saturating_sub(1),
            Event::End(TagEnd::Strong) => self.depth[1] = self.depth[1].saturating_sub(1),
            Event::End(TagEnd::Strikethrough) => self.depth[2] = self.depth[2].saturating_sub(1),
            Event::Text(text) => self.append(&text, false, remaining),
            Event::Code(code) => self.append(&code, true, remaining),
            Event::SoftBreak | Event::HardBreak => self.append("\n", false, remaining),
            // Links and images contribute only their text/alt children.
            // Raw HTML, attributes, and comments are never exposed here.
            _ => {}
        }
    }

    fn set_style(&mut self, style: u8) {
        if self.style == style {
            return;
        }
        for (i, (_, close)) in INLINE.iter().enumerate().rev() {
            if self.style & (1 << i) != 0 {
                self.markup.push_str(close);
            }
        }
        for (i, (open, _)) in INLINE.iter().enumerate() {
            if style & (1 << i) != 0 {
                self.markup.push_str(open);
            }
        }
        self.style = style;
    }

    fn append(&mut self, input: &str, code: bool, remaining: &mut usize) {
        if self.limited {
            return;
        }
        let local = CELL_BYTES.saturating_sub(self.bytes);
        let limit = local.min(*remaining);
        let exhausts_table_text = *remaining <= local;
        let mut text = String::new();
        for ch in input.chars() {
            let ch = if ch.is_control() && !matches!(ch, '\n' | '\t') {
                '�'
            } else {
                ch
            };
            if text.len() + ch.len_utf8() > limit {
                self.limited = true;
                break;
            }
            text.push(ch);
        }
        if !text.is_empty() {
            let mut style = (code as u8) << 3;
            for (i, depth) in self.depth.iter().enumerate() {
                if *depth != 0 {
                    style |= 1 << i;
                }
            }
            self.set_style(style);
            self.bytes += text.len();
            *remaining -= text.len();
            self.markup.push_str(&escape_pango(&text));
        }
        // When the shared budget ends within a UTF-8 scalar, don't use
        // its unusable remainder to mount more empty/ellipsis-only rows.
        if self.limited && exhausts_table_text {
            *remaining = 0;
        }
    }

    fn finish(mut self) -> String {
        self.set_style(0);
        if self.limited {
            self.markup.push('…');
        }
        self.markup
    }
}

pub(super) fn limit_text(lang: ResolvedLang) -> &'static str {
    lang.t(
        "Часть данных таблиц в этом сообщении не показана.",
        "Some table contents in this message are not shown.",
        "Einige Tabelleninhalte dieser Nachricht werden nicht angezeigt.",
    )
}

impl Table {
    pub(super) fn widget(self, lang: ResolvedLang) -> gtk4::Box {
        let block = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .css_classes([TABLE])
            .build();
        if !self.rows.is_empty() {
            let grid = gtk4::Grid::builder().css_classes([GRID]).build();
            for (y, row) in self.rows.iter().enumerate() {
                for (x, text) in row.iter().enumerate() {
                    let (xalign, justify) = match self.columns[x] {
                        Alignment::Center => (0.5, Justification::Center),
                        Alignment::Right => (1., Justification::Right),
                        Alignment::None | Alignment::Left => (0., Justification::Left),
                    };
                    let label = gtk4::Label::builder()
                        .css_classes([CELL])
                        .width_request(76)
                        .max_width_chars(24)
                        .wrap(true)
                        .wrap_mode(gtk4::pango::WrapMode::WordChar)
                        .selectable(!text.is_empty())
                        .hexpand(true)
                        .xalign(xalign)
                        .yalign(0.)
                        .justify(justify)
                        .build();
                    if y == 0 {
                        label.add_css_class("markdown-table-header");
                    }
                    label.set_markup(text);
                    grid.attach(&label, x as i32, y as i32, 1, 1);
                }
            }
            let scroll = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Automatic)
                .vscrollbar_policy(gtk4::PolicyType::Never)
                .propagate_natural_height(true)
                .overlay_scrolling(false)
                .focusable(true)
                .css_classes([SCROLLER])
                .child(&grid)
                .build();
            scroll.update_property(&[gtk4::accessible::Property::Label(lang.t(
                "Таблица",
                "Table",
                "Tabelle",
            ))]);
            block.append(&scroll);
        }
        if self.limited {
            block.append(
                &gtk4::Label::builder()
                    .css_classes(["caption", "dim-label", "markdown-table-limited"])
                    .label(limit_text(lang))
                    .xalign(0.)
                    .wrap(true)
                    .wrap_mode(gtk4::pango::WrapMode::WordChar)
                    .build(),
            );
        }
        block
    }
}

fn table_grid(scroll: &gtk4::ScrolledWindow) -> Option<gtk4::Grid> {
    scroll
        .child()
        .and_downcast::<gtk4::Viewport>()?
        .child()
        .and_downcast::<gtk4::Grid>()
        .filter(|grid| grid.has_css_class(GRID))
}

/// Visit only actual displayed cell labels, in visual row/column order,
/// not GTK child stacking order or the overflow notice.
pub(crate) fn visit_cells(block: &gtk4::Widget, mut visit: impl FnMut(&gtk4::Label) -> bool) {
    if !block.has_css_class(TABLE) {
        return;
    }
    let Some(scroll) = block
        .first_child()
        .and_downcast::<gtk4::ScrolledWindow>()
        .filter(|w| w.is_visible() && w.has_css_class(SCROLLER))
    else {
        return;
    };
    let Some(grid) = table_grid(&scroll).filter(|w| w.is_visible()) else {
        return;
    };
    'rows: for y in 0..ROWS as i32 {
        for x in 0..COLUMNS as i32 {
            let Some(widget) = grid.child_at(x, y) else {
                if x == 0 {
                    break 'rows;
                }
                break;
            };
            if let Some(label) = widget
                .downcast_ref::<gtk4::Label>()
                .filter(|w| w.is_visible() && w.has_css_class(CELL))
            {
                if !visit(label) {
                    return;
                }
            }
        }
    }
}

pub(crate) fn is_table_cell(label: &gtk4::Label) -> bool {
    label.has_css_class(CELL)
}

/// For an explicit Find jump only. Return false when the nested
/// adjustment has not been allocated yet so the caller can retry.
pub(crate) fn reveal_cell(label: &gtk4::Label) -> bool {
    if !is_table_cell(label) {
        return true;
    }
    let Some(scroll) = label
        .ancestor(gtk4::ScrolledWindow::static_type())
        .and_downcast::<gtk4::ScrolledWindow>()
        .filter(|w| w.has_css_class(SCROLLER))
    else {
        return false;
    };
    let Some(grid) = table_grid(&scroll) else {
        return false;
    };
    let Some(bounds) = label.compute_bounds(&grid) else {
        return false;
    };
    let adjustment = scroll.hadjustment();
    let page = adjustment.page_size();
    let left = f64::from(bounds.x());
    let width = f64::from(bounds.width());
    let right = left + width.min(page);
    if page <= 0. || width <= 0. || right > adjustment.upper() + 1. {
        return false;
    }
    let current = adjustment.value();
    let target = if left < current {
        left
    } else if right > current + page {
        right - page
    } else {
        return true;
    };
    adjustment.set_value(target.clamp(
        adjustment.lower(),
        (adjustment.upper() - page).max(adjustment.lower()),
    ));
    true
}

#[cfg(test)]
mod tests;
