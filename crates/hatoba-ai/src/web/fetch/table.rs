//! Tables as htmd writes them, less its padding, and with every cell. htmd pads each to the widest
//! one of its column, so one long cell would grow with every row, and the spaces would take up what
//! the model gets of a page. It also drops the `<th>` that names a row, or the values next to it.

use htmd::Element;
use htmd::element_handler::{Context, HandlerResult, Handlers};
use htmd::node::Node;

pub(super) fn table(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    // htmd writes the content of these without a table.
    if !has_header(element.node) || is_in_cell(element.node) {
        return handlers.fallback(element);
    }
    let children = element.node.children();
    let (mut header, mut rows) = (None, Vec::new());
    for part in children.iter() {
        for row in part.children().iter().filter(|n| is(n, "tr")) {
            let row_cells = cells(handlers, &row);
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

fn cells(handlers: &dyn Handlers, row: &Node) -> Vec<String> {
    let write = |cell: Node| {
        let text = handlers.handle(&cell, Context::BLOCK)?.content;
        let text = text.trim_ascii().replace('\n', " ").replace('\r', "");
        Some(text.replace('|', "\\|"))
    };
    let children = row.children();
    children.iter().filter(is_cell).filter_map(write).collect()
}

fn has_header(node: &Node) -> bool {
    node.children()
        .iter()
        .any(|n| is(&n, "th") || is(&n, "thead") || (!is(&n, "table") && has_header(&n)))
}

fn is_in_cell(node: &Node) -> bool {
    std::iter::successors(node.parent(), Node::parent).any(|n| is_cell(&n))
}
