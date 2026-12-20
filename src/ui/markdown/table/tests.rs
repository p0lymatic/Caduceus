use super::*;
use crate::ui::markdown::{parse_markdown_blocks, MdBlock};

fn projected(md: &str) -> Table {
    let blocks = parse_markdown_blocks(md);
    let [MdBlock::Table(table)] = blocks.as_slice() else {
        panic!("expected one table, got {blocks:?}");
    };
    table.clone()
}

fn generated(columns: usize, rows: usize, value: &str) -> String {
    let make = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(columns));
    let mut md = make("head");
    md.push_str(&make("---"));
    md.push_str(&make(value).repeat(rows));
    md
}

#[test]
fn headers_alignment_short_rows_and_surrounding_blocks() {
    let md = "Before.\n\n| Left | Centre | Right |\n| :--- | :---: | ---: |\n\
              | a\\|b | | 7 |\n| short |\n| extra | retained | row | not a column |\n\
              \nAfter.\n\n~~~rust\nlet n = 7;\n~~~\n";
    let blocks = parse_markdown_blocks(md);
    let [MdBlock::RichText(before), MdBlock::Table(table), MdBlock::RichText(after), MdBlock::Code { lang, code }] =
        blocks.as_slice()
    else {
        panic!("expected prose, table, prose, code: {blocks:?}");
    };
    assert_eq!((before.as_str(), after.as_str()), ("Before.", "After."));
    assert_eq!((lang.as_str(), code.as_str()), ("rust", "let n = 7;"));
    assert_eq!(
        table.columns,
        [Alignment::Left, Alignment::Center, Alignment::Right]
    );
    assert_eq!(
        table.rows,
        [
            ["Left", "Centre", "Right"],
            ["a|b", "", "7"],
            ["short", "", ""],
            ["extra", "retained", "row"]
        ]
    );
    assert!(!table.limited);
    assert_eq!(projected("| live | head |\n| --- | --- |\n").rows.len(), 1);
    assert!(matches!(
        parse_markdown_blocks("| not | a table |\n| -- |\n").as_slice(),
        [MdBlock::RichText(_)]
    ));
}

#[test]
fn cell_inline_markup_is_balanced_and_attributes_are_not_emitted() {
    let md = concat!(
        "| **Размер** | _Daten_ | ~~Alt~~ |\n",
        "| --- | --- | --- |\n",
        "| \x60a < b & 雪\x60 | [plain](https://example.invalid/hidden) | ",
        "![visible alt](https://example.invalid/image) <!-- private --> <i>text</i> |\n",
    );
    let table = projected(md);
    assert_eq!(
        table.rows[0],
        ["<b>Размер</b>", "<i>Daten</i>", "<s>Alt</s>"]
    );
    assert_eq!(
        table.rows[1][0],
        format!(
            "{}a &lt; b &amp; 雪{}",
            super::super::INLINE_CODE_OPEN,
            super::super::INLINE_CODE_CLOSE
        )
    );
    assert_eq!(table.rows[1][1], "plain");
    let last = &table.rows[1][2];
    assert!(last.contains("visible alt") && last.ends_with("text"));
    assert!(!last.contains('<') && !last.contains("private") && !last.contains("example"));
}

#[test]
fn quoted_table_does_not_break_the_markup_on_either_side() {
    let blocks = parse_markdown_blocks(
        "> Before quote.\n>\n> | A | B |\n> | --- | --- |\n> | One | Two |\n>\n> After quote.\n",
    );
    let [MdBlock::RichText(before), MdBlock::Table(_), MdBlock::RichText(after)] =
        blocks.as_slice()
    else {
        panic!("expected quoted prose around its own table: {blocks:?}");
    };
    assert!(before.starts_with("<i>Before quote.") && before.ends_with("</i>"));
    assert!(after.starts_with("<i>After quote.") && after.ends_with("</i>"));
    assert!(matches!(
        parse_markdown_blocks("> | A |\n> | --- |\n> | keep |\n").as_slice(),
        [MdBlock::Table(_)]
    ));
}

#[test]
fn nested_quote_keeps_literal_fence_table_and_prose_in_order() {
    let source = concat!(
        "> Внешняя цитата.\n>\n",
        "> > Перед примером.\n> >\n",
        "> > ~~~text\n",
        "> >   [literal] < & 雪\n",
        "> >\n",
        "> >     | not | a table |\n",
        "> > ~~~\n> >\n",
        "> > | Key | Value |\n",
        "> > | --- | --- |\n",
        "> > | note | Значение |\n",
        "> >\n",
        "> > После таблицы.\n>\n",
        "> Конец цитаты.\n",
        "\nОбычный текст.\n",
    );
    let blocks = parse_markdown_blocks(source);
    let [MdBlock::RichText(before), MdBlock::Code { lang, code }, MdBlock::Table(table), MdBlock::RichText(after)] =
        blocks.as_slice()
    else {
        panic!("expected quoted prose, one code block, one table, and resumed prose: {blocks:?}");
    };

    assert_eq!(lang, "text");
    assert_eq!(code, "  [literal] < & 雪\n\n    | not | a table |");
    assert_eq!(table.rows, [["Key", "Value"], ["note", "Значение"]]);
    assert!(!table.limited);

    // Check displayed words and their order without snapshotting markup.
    let prose = |markup: &str| {
        markup
            .split('<')
            .flat_map(|part| {
                let text = part.split_once('>').map_or(part, |(_, text)| text);
                text.split_whitespace()
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(prose(before), "Внешняя цитата. Перед примером.");
    assert_eq!(prose(after), "После таблицы. Конец цитаты. Обычный текст.");
    assert!(after.ends_with("Обычный текст."));
}

#[test]
fn limits_are_explicit_and_never_cut_a_utf8_scalar_or_inline_tag() {
    let table = projected(&generated(COLUMNS + 1, ROWS + 2, "visible"));
    assert_eq!(table.columns.len(), COLUMNS);
    assert_eq!(table.rows.len(), ROWS);
    assert!(table.rows.iter().all(|row| row.len() == COLUMNS));
    assert!(table.limited);

    let wide = format!("**a{}lost**", "雪".repeat(CELL_BYTES));
    let table = projected(&generated(1, 1, &wide));
    let text = &table.rows[1][0];
    assert!(text.starts_with("<b>a雪") && text.ends_with("</b>…"));
    assert!(!text.contains("lost"));
    assert_eq!(
        text.trim_start_matches("<b>")
            .trim_end_matches("</b>…")
            .len(),
        1 + (CELL_BYTES - 1) / 3 * 3
    );
    assert!(table.limited);

    let mut cell = Cell::default();
    let mut budget = 32;
    cell.event(Event::Text("before\0after".into()), &mut budget);
    assert_eq!(cell.finish(), "before�after");
}

#[test]
fn row_cell_and_table_budgets_are_shared_across_one_reply() {
    let chunk = generated(COLUMNS, ROWS, "value");
    let md = format!("{chunk}\n{chunk}\n{chunk}\n\nAfter the budget.");
    let blocks = parse_markdown_blocks(&md);
    let [MdBlock::Table(first), MdBlock::Table(second), MdBlock::Table(omitted), MdBlock::RichText(after)] =
        blocks.as_slice()
    else {
        panic!("expected a bounded table sequence and separate prose");
    };
    assert_eq!(first.rows.len(), ROWS);
    assert_eq!(second.rows.len(), CELLS / COLUMNS - ROWS);
    assert!(second.limited && omitted.limited && omitted.rows.is_empty());
    assert_eq!(after, "After the budget.");

    let md = format!(
        "{}\n\nLast paragraph.",
        format!("{}\n", generated(1, 1, "tiny")).repeat(TABLES + 4)
    );
    let blocks = parse_markdown_blocks(&md);
    assert_eq!(blocks.len(), TABLES + 2);
    assert!(matches!(&blocks[TABLES], MdBlock::Table(t) if t.limited && t.rows.is_empty()));
    assert_eq!(
        blocks.last(),
        Some(&MdBlock::RichText("Last paragraph.".into()))
    );

    let value = "水".repeat(CELL_BYTES / 3);
    let blocks = parse_markdown_blocks(&format!(
        "{}\n{}\n\nEnd.",
        generated(2, ROWS, &value),
        generated(4, 2, "tail")
    ));
    assert!(matches!(&blocks[0], MdBlock::Table(t) if t.limited && t.rows.len() < ROWS));
    assert!(matches!(&blocks[1], MdBlock::Table(t) if t.limited && t.rows.is_empty()));
    assert_eq!(blocks.last(), Some(&MdBlock::RichText("End.".into())));
}
