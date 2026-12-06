//! Small tables built from rows (a few lines, no sorting): recap groups, admin lists…
//! The first column takes the room left (`None` width), the others have a fixed width and are
//! right-aligned. When the row lacks room (narrow window, many columns), the text columns get
//! narrower, down to `MIN_TEXT_WIDTH`; amounts keep their width. Large or sortable listings use
//! `table::SimpleTable`.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

/// Narrowest a text column gets when the row lacks room.
const MIN_TEXT_WIDTH: f32 = 60.;

/// A column: title, width (`None`: takes the room left), text aligned left or right.
pub struct MiniColumn {
    pub title: SharedString,
    pub width: Option<f32>,
    pub left: bool,
}

/// Takes the room left, text on the left (first column, labels).
pub fn flex_col(title: SharedString) -> MiniColumn {
    MiniColumn {
        title,
        width: None,
        left: true,
    }
}

/// Fixed width, text on the left (type, bank, IBAN…).
pub fn text_col(title: SharedString, width: f32) -> MiniColumn {
    MiniColumn {
        title,
        width: Some(width),
        left: true,
    }
}

/// Fixed width, right-aligned (amounts, counts, percentages).
pub fn num_col(title: SharedString, width: f32) -> MiniColumn {
    MiniColumn {
        title,
        width: Some(width),
        left: false,
    }
}

/// A small table made of rows: the first column takes the room left (`None`), the others have
/// a fixed width and are right-aligned. Footer in bold under a line.
pub fn mini_table(
    cx: &App,
    headers: &[MiniColumn],
    rows: Vec<Vec<AnyElement>>,
    footer: Option<Vec<AnyElement>>,
) -> Div {
    let over = vec![false; rows.len()];
    let mut table = mini_table_highlight(cx, headers, rows, &over);
    if let Some(footer) = footer {
        table = table.child(
            table_row(headers, footer)
                .font_weight(FontWeight::SEMIBOLD)
                .border_t_1()
                .border_color(cx.theme().border),
        );
    }
    table
}

/// `mini_table` whose rows flagged in `highlight` have a light red background.
pub fn mini_table_highlight(
    cx: &App,
    headers: &[MiniColumn],
    rows: Vec<Vec<AnyElement>>,
    highlight: &[bool],
) -> Div {
    let mut table = v_flex().child(header_row(cx, headers));
    for (row, highlighted) in rows.into_iter().zip(highlight) {
        let mut line = table_row(headers, row)
            .text_sm()
            .border_t_1()
            .border_color(cx.theme().border);
        if *highlighted {
            line = line.bg(cx.theme().danger.opacity(0.08));
        }
        table = table.child(line);
    }
    table
}

pub fn table_row(headers: &[MiniColumn], cells: Vec<AnyElement>) -> Div {
    let mut row = h_flex().gap_4().px_2().py_1p5();
    for (column, cell) in headers.iter().zip(cells) {
        row = row.child(match column.width {
            None => div().flex_1().min_w(px(90.)).child(cell),
            Some(width) if column.left => h_flex()
                .w(px(width))
                .flex_shrink(1.)
                .min_w(px(width.min(MIN_TEXT_WIDTH)))
                .overflow_hidden()
                .child(cell),
            Some(width) => h_flex().w(px(width)).flex_none().justify_end().child(cell),
        });
    }
    row
}

/// `mini_table` whose rows can be clicked: `on_click` gets the row index.
///
/// `id` must be unique on the page: two tables with the same id would share their row ids,
/// and a click on a row of the second one would reach the first one.
pub fn mini_table_clickable(
    cx: &App,
    id: impl Into<SharedString>,
    headers: &[MiniColumn],
    rows: Vec<Vec<AnyElement>>,
    on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let on_click = Rc::new(on_click);
    let hover = cx.theme().muted;
    let mut table = v_flex().child(header_row(cx, headers));
    for (index, row) in rows.into_iter().enumerate() {
        let on_click = on_click.clone();
        table = table.child(
            table_row(headers, row)
                .id(ElementId::NamedInteger(id.clone(), index as u64))
                .text_sm()
                .border_t_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(move |_, window, cx| on_click(index, window, cx)),
        );
    }
    table
}

fn header_row(cx: &App, headers: &[MiniColumn]) -> Div {
    let cells = headers
        .iter()
        .map(|column| div().child(column.title.clone()).into_any_element())
        .collect();
    table_row(headers, cells)
        .text_xs()
        .rounded_md()
        .bg(cx.theme().table_head)
        .text_color(cx.theme().table_head_foreground)
}
