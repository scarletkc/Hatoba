//! Tables as htmd writes them, less its padding, and with every cell. htmd pads each to the widest
//! one of its column, so one long cell would grow with every row, and the spaces would take up what
//! the model gets of a page. It also drops the `<th>` that names a row, or the values next to it.

use std::collections::HashMap;

use htmd::Element;
use htmd::element_handler::{Context, HandlerResult, Handlers};
use htmd::node::Node;

/// Columns one cell may span: a page can ask for any number.
const MAX_COLSPAN: usize = 100;
/// Empty cells one table may get for its merged ones, so that a small page can't grow large. Its
/// rows after that shift as if nothing were merged.
const MAX_FILLED: usize = 100_000;

pub(super) fn table(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    // htmd writes the content of these without a table.
    if !has_header(element.node) || is_in_cell(element.node) {
        return handlers.fallback(element);
    }
    let children = element.node.children();
    let (mut header, mut rows) = (None, Vec::new());
    let mut fill = MAX_FILLED;
    for part in children.iter() {
        // By column, the last row that a cell above reaches. No cell leaves its part of the table.
        let mut covered = HashMap::new();
        for (n, row) in part.children().iter().filter(|n| is(n, "tr")).enumerate() {
            let row_cells = cells(handlers, (n, &row), &mut covered, &mut fill);
            if row_cells.is_empty() {
                continue;
            }
            // A Markdown table has one header row, and it comes first.
            let first = header.is_none() && rows.is_empty();
            if first && (is(&part, "thead") || names_columns(&row)) {
                header = Some(row_cells);
            } else {
                rows.push(row_cells);
            }
        }
    }
    let mut header = header.unwrap_or_default();
    let columns = rows.iter().map(Vec::len).fold(header.len(), usize::max);
    if columns == 0 {
        return handlers.fallback(element);
    }
    header.resize(columns, String::new());
    let separator = vec!["---".to_owned(); columns];

    let mut out = String::from("\n\n");
    for caption in children.iter().filter(|n| is(n, "caption")) {
        let caption = handlers.handle(&caption, Context::BLOCK)?.content;
        out.push_str(caption.trim_ascii());
        out.push_str("\n\n");
    }
    // A row may have fewer cells than the header.
    for row in [&header, &separator].into_iter().chain(&rows) {
        out.push_str(&format!("| {} |\n", row.join(" | ")));
    }
    out.push('\n');
    Some(out.into())
}

fn is(node: &Node, tag: &str) -> bool {
    node.tag_name() == Some(tag)
}

fn is_cell(node: &Node) -> bool {
    is(node, "td") || is(node, "th")
}

/// Not the first cell: that can be an empty corner `<td>` above the row names, or itself name a row
/// whose values follow.
fn names_columns(row: &Node) -> bool {
    let children = row.children();
    let last = children.iter().rfind(is_cell);
    last.is_some_and(|n| is(&n, "th"))
}

/// The cells of a row, each in its own column: Markdown has no merged cells, so the places that one
/// covers stay empty.
fn cells(
    handlers: &dyn Handlers,
    (n, row): (usize, &Node),
    covered: &mut HashMap<usize, usize>,
    fill: &mut usize,
) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut column = 0;
    for cell in row.children().iter().filter(is_cell) {
        let Some(written) = handlers.handle(&cell, Context::BLOCK) else {
            continue;
        };
        while *fill > 0 && covered.get(&column).is_some_and(|last| *last >= n) {
            column += 1;
        }
        *fill = fill.saturating_sub(column.saturating_sub(out.len()));
        if *fill > 0 {
            out.resize(column, String::new());
        }
        let text = written.content.trim_ascii().replace('\n', " ");
        out.push(text.replace('\r', "").replace('|', "\\|"));

        let span = |name| cell.attr(name)?.trim().parse::<usize>().ok();
        let columns = span("colspan").unwrap_or(1).clamp(1, MAX_COLSPAN);
        let last = match span("rowspan").unwrap_or(1) {
            0 => usize::MAX,
            rows => n.saturating_add(rows - 1),
        };
        if last > n && column < MAX_FILLED {
            covered.extend((column..column + columns).map(|c| (c, last)));
        }
        column += columns;
    }
    out
}

fn has_header(node: &Node) -> bool {
    node.children()
        .iter()
        .any(|n| is(&n, "th") || is(&n, "thead") || (!is(&n, "table") && has_header(&n)))
}

fn is_in_cell(node: &Node) -> bool {
    std::iter::successors(node.parent(), Node::parent).any(|n| is_cell(&n))
}
