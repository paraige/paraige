//! Chart wrappers over gpui-component charts: money axes, readable tooltips, long series
//! downsampled, stacked areas. Colors come from `palette` (RUST/06-ui-kit.md §5).
//!
//! The charts are not clickable: drilling down goes through a list or legend next to them.

use std::cell::Cell;
use std::rc::Rc;

pub use gpui_kit::component::chart::SankeyHit;
use gpui_kit::component::chart::{AreaChart, BarChart, LineChart, PieChart, SankeyChart};
use gpui_kit::component::plot::shape::{Arc, Pie, SankeyLink};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Bounds, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, SharedString, Stateful, Styled as _, Window, canvas, div, point,
    px,
};
use paraige_core::chart_data::{downsample_last, stack_cumulative};
use paraige_core::settings::Locale;
use paraige_core::{Date, format};

use crate::i18n::tr;
use crate::ui::{locale, palette, values};

/// Long daily series are reduced to this many points before drawing.
const MAX_POINTS: usize = 400;
pub const CHART_HEIGHT: f32 = 280.;

/// One slice of a pie, one bar, one legend entry or one sankey node.
#[derive(Debug, Clone)]
pub struct Item {
    pub label: SharedString,
    pub value: f64,
    pub color: Hsla,
}

/// One series of an evolution chart: one value (euros) per date.
#[derive(Debug, Clone)]
pub struct Series {
    pub name: SharedString,
    pub values: Vec<f64>,
    pub color: Hsla,
}

/// Keeps the `palette::SERIES_COUNT - 1` biggest items and groups the others into "Autres"
/// (only when there are more than `palette::SERIES_COUNT`). Items keep their own color.
pub fn group_others(mut items: Vec<Item>, cx: &App) -> Vec<Item> {
    if items.len() <= palette::SERIES_COUNT {
        return items;
    }
    items.sort_by(|a, b| b.value.total_cmp(&a.value));
    let others: f64 = items[palette::SERIES_COUNT - 1..]
        .iter()
        .map(|item| item.value)
        .sum();
    items.truncate(palette::SERIES_COUNT - 1);
    items.push(Item {
        label: tr("common.others"),
        value: others,
        color: palette::others(cx),
    });
    items
}

/// Inner radius of the rings, as a share of the outer radius.
const RING_INNER_RATIO: f32 = 0.55;
/// Angle left empty between two slices, in radians.
const RING_PAD_ANGLE: f32 = 0.01;

/// Ring chart of a breakdown; negative values are left out. Tooltip: "label: amount (share)".
/// Each slice shows its share ("23 %") at its middle.
pub fn pie(cx: &App, id: &'static str, items: Vec<Item>) -> Div {
    let labels = slice_labels(cx, &items, CHART_HEIGHT);
    sized(ring(cx, id, items)).relative().children(labels)
}

/// Slices smaller than this share get no label (it would not fit).
const MIN_LABELED_SHARE: f64 = 0.04;

/// "23 %" at the middle of each slice of a ring `height` pixels high. Same geometry as
/// `PieChart`: centred, outer radius = 40 % of the height. Plain divs above the chart: they
/// take no mouse events, so the slices' tooltips still work.
fn slice_labels(cx: &App, items: &[Item], height: f32) -> Vec<Div> {
    let values: Vec<f32> = items
        .iter()
        .map(|item| item.value.max(0.) as f32)
        .filter(|value| *value > 0.)
        .collect();
    let total: f32 = values.iter().sum();
    if total <= 0. {
        return Vec::new();
    }
    let outer = height * 0.4;
    let arc = Arc::new()
        .inner_radius(outer * RING_INNER_RATIO)
        .outer_radius(outer);
    let locale = locale(cx);
    Pie::<f32>::new()
        .value(|value| Some(*value))
        .pad_angle(RING_PAD_ANGLE)
        .arcs(&values)
        .into_iter()
        .filter(|slice| f64::from(*slice.data / total) >= MIN_LABELED_SHARE)
        .map(|slice| {
            let share = f64::from(*slice.data / total);
            let centre = arc.centroid(&slice);
            // Centred in the chart, then moved to the slice's middle.
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .left(px(centre.x))
                        .top(px(centre.y))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .child(format::percent(share * 100., 0, locale)),
                )
        })
        .collect()
}

/// A ring `height` pixels high whose slices can be clicked: `on_click` receives the index of the
/// clicked item in `items` (all values must be positive). The chart itself has no click event:
/// the slice under the cursor is found with the chart's own geometry (`Pie`, `Arc::contains`).
pub fn clickable_pie(
    cx: &App,
    id: &'static str,
    items: Vec<Item>,
    height: f32,
    on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let values: Vec<f32> = items.iter().map(|item| item.value as f32).collect();
    let labels = slice_labels(cx, &items, height);
    // Where the chart was laid out this frame (window coordinates), for the click handler.
    let chart_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let store_bounds = chart_bounds.clone();
    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .cursor_pointer()
        .child(ring(cx, id, items))
        .children(labels)
        .child(
            canvas(
                move |bounds, _, _| store_bounds.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let Some(bounds) = chart_bounds.get() else {
                return;
            };
            let local = event.position - bounds.origin;
            let position = point(local.x.as_f32(), local.y.as_f32());
            if let Some(index) = slice_at(&values, position, &bounds) {
                on_click(index, window, cx);
            }
        })
}

/// Index of the slice under `position` (relative to the chart's top-left corner), if any.
fn slice_at(
    values: &[f32],
    position: gpui_kit::Point<f32>,
    bounds: &Bounds<Pixels>,
) -> Option<usize> {
    // Same layout as `PieChart`: outer radius = 40 % of the height. A little margin outside
    // covers the hovered slice, which lifts out of the ring.
    let outer = bounds.size.height.as_f32() * 0.4;
    let arc = Arc::new()
        .inner_radius(outer * RING_INNER_RATIO)
        .outer_radius(outer + 8.);
    Pie::<f32>::new()
        .value(|value| Some(*value))
        .pad_angle(RING_PAD_ANGLE)
        .arcs(values)
        .into_iter()
        .find(|slice| arc.contains(slice, position, bounds))
        .map(|slice| slice.index)
}

fn ring(cx: &App, id: &'static str, items: Vec<Item>) -> PieChart<Item> {
    let items: Vec<Item> = items.into_iter().filter(|item| item.value > 0.0).collect();
    let locale = locale(cx);
    PieChart::new(items)
        .id(id)
        .value(|item| item.value as f32)
        .color(|item| item.color)
        .inner_radius_ratio(RING_INNER_RATIO)
        .pad_angle(RING_PAD_ANGLE)
        .tooltip_name(|item| item.label.clone())
        .tooltip_value(move |_, value, share| {
            format!(
                "{} ({})",
                format::money_compact(f64::from(value), locale),
                format::percent(f64::from(share), 1, locale)
            )
            .into()
        })
}

/// A point of an evolution chart, after downsampling.
struct Point {
    label: SharedString,
    /// Value of each series (what the tooltip shows).
    values: Vec<f64>,
    /// Cumulative values (what is drawn): series k = series 0 + … + k.
    stacked: Vec<f64>,
}

/// Stacked areas (balances of accounts, values of assets over time). `dates` and every
/// series have the same length. The tooltip shows each series' own value and the total.
pub fn stacked_area(cx: &App, id: &'static str, dates: &[Date], series: Vec<Series>) -> Div {
    let locale = locale(cx);
    let mut sampled_dates = dates.to_vec();
    let mut sampled = Vec::with_capacity(series.len());
    for one in &series {
        let (kept_dates, kept_values) = downsample_last(dates, &one.values, MAX_POINTS);
        sampled_dates = kept_dates;
        sampled.push(kept_values);
    }
    let stacked = stack_cumulative(&sampled);
    let points: Vec<Point> = sampled_dates
        .iter()
        .enumerate()
        .map(|(index, &date)| Point {
            label: format::date(date, locale).into(),
            values: sampled.iter().map(|values| values[index]).collect(),
            stacked: stacked.iter().map(|values| values[index]).collect(),
        })
        .collect();

    let names: Rc<Vec<(SharedString, Hsla)>> = Rc::new(
        series
            .iter()
            .map(|one| (one.name.clone(), one.color))
            .collect(),
    );
    let mut chart = AreaChart::new(points)
        .id(id)
        .x(|point| point.label.clone())
        .x_tick_count(6)
        .linear()
        .y_axis(true)
        .y_tick_format(move |value| format::money_compact(value, locale));
    // Highest cumulative first, each filled from the axis: the areas look stacked.
    for (index, one) in series.iter().enumerate().rev() {
        chart = chart
            .y(move |point: &Point| point.stacked[index])
            .stroke(one.color)
            .fill(area_fill(one.color, cx))
            .name(one.name.clone());
    }
    let chart = chart.tooltip_content(move |point, _, cx| {
        series_tooltip(cx, &point.label, &names, &point.values, locale)
    });
    sized(chart)
}

/// Opaque, softened version of a series color for stacked areas: each area is filled from the
/// axis, so translucent fills would mix in the lower layers; opaque ones stack cleanly.
fn area_fill(color: Hsla, cx: &App) -> Hsla {
    let mut fill = color;
    fill.a = 1.;
    // Lighter (light theme) or darker (dark theme), and less saturated, so that fills stay calm.
    fill.s *= 0.6;
    if palette::is_dark(cx) {
        fill.l *= 0.6;
    } else {
        fill.l += (1. - fill.l) * 0.5;
    }
    fill
}

/// Tooltip of an evolution chart: date, one row per series (color, name, amount), total.
fn series_tooltip(
    cx: &App,
    title: &SharedString,
    names: &[(SharedString, Hsla)],
    values: &[f64],
    locale: Locale,
) -> Div {
    let mut rows = v_flex().gap_1().text_xs().child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground)
            .child(title.clone()),
    );
    for ((name, color), value) in names.iter().zip(values).rev() {
        rows = rows.child(tooltip_row(cx, Some(*color), name.clone(), *value, locale));
    }
    if values.len() > 1 {
        let total = tooltip_row(cx, None, tr("common.total"), values.iter().sum(), locale);
        rows = rows.child(total.font_weight(FontWeight::SEMIBOLD));
    }
    rows
}

fn tooltip_row(
    cx: &App,
    color: Option<Hsla>,
    name: SharedString,
    value: f64,
    locale: Locale,
) -> Div {
    let mut row = h_flex().gap_2().justify_between();
    let mut label = h_flex().gap_1();
    if let Some(color) = color {
        label = label.child(swatch(color));
    }
    row = row.child(label.child(div().text_color(cx.theme().muted_foreground).child(name)));
    row.child(
        div()
            .font_features(values::tabular_numbers())
            .text_color(cx.theme().foreground)
            .child(format::money_compact(value, locale)),
    )
}

/// Single line (price of an asset, balance of one account).
pub fn line(cx: &App, id: &'static str, dates: &[Date], values: &[f64], color: Hsla) -> Div {
    let locale = locale(cx);
    let (dates, values) = downsample_last(dates, values, MAX_POINTS);
    let points: Vec<(SharedString, f64)> = dates
        .iter()
        .zip(values)
        .map(|(&date, value)| (SharedString::from(format::date(date, locale)), value))
        .collect();
    sized(
        LineChart::new(points)
            .id(id)
            .x(|point| point.0.clone())
            .y(|point| point.1)
            .stroke(color)
            .linear()
            .x_tick_count(6)
            .y_axis(true)
            .y_tick_format(move |value| format::money_compact(value, locale))
            .tooltip_value(move |_, value| format::money_compact(value, locale).into()),
    )
}

/// The smallest of 1, 2, 2.5, 4, 5, 8, 10 × a power of ten that is at least `value` (0 for 0).
fn nice_bound(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let power = 10f64.powf(value.log10().floor());
    [1.0, 2.0, 2.5, 4.0, 5.0, 8.0, 10.0]
        .into_iter()
        .map(|step| step * power)
        .find(|bound| *bound >= value)
        .unwrap_or(10.0 * power)
}

/// Projection fan: a band from `low` to `high` (the range of the hypotheses) and the `mid`
/// line, one point per label; a dashed line at `target`. The band is drawn as the `high` area
/// with the `low` area painted over it in the card's color. The tooltip shows the three values.
/// The data of a projection fan.
pub struct Fan {
    /// One label per point (the years).
    pub labels: Vec<SharedString>,
    pub low: Vec<f64>,
    pub mid: Vec<f64>,
    pub high: Vec<f64>,
    /// Names of low, mid and high, for the tooltip.
    pub names: [SharedString; 3],
    /// A dashed line at this value (a goal).
    pub target: Option<f64>,
}

pub fn fan(cx: &App, id: &'static str, fan: Fan) -> Div {
    let locale = locale(cx);
    let Fan {
        labels,
        low,
        mid,
        high,
        names,
        target,
    } = fan;
    let points: Vec<Point> = labels
        .into_iter()
        .enumerate()
        .map(|(index, label)| Point {
            label,
            values: vec![low[index], mid[index], high[index]],
            stacked: Vec::new(),
        })
        .collect();
    let line = cx.theme().primary;
    let mut band = line;
    band.a = 0.22;
    let mut none = line;
    none.a = 0.0;
    let mut edge = line;
    edge.a = 0.35;
    // Round bounds (0 to 4 M€ rather than 0 to 3.8 M€): the ticks fall on round amounts.
    let top = nice_bound(high.iter().copied().fold(0.0, f64::max));
    let bottom = -nice_bound(-low.iter().copied().fold(0.0, f64::min));
    let mut chart = AreaChart::new(points)
        .id(id)
        .x(|point| point.label.clone())
        .x_tick_count(7)
        .linear()
        .y_domain(bottom, top)
        .y_padding(0.0, 0.0)
        .y_tick_count(5)
        .y_axis(true)
        .y_tick_format(move |value| format::money_compact(value, locale))
        .y(|point: &Point| point.values[2])
        .stroke(edge)
        .fill(band)
        .name(names[2].clone())
        .y(|point: &Point| point.values[0])
        .stroke(edge)
        .fill(cx.theme().background)
        .name(names[0].clone())
        .y(|point: &Point| point.values[1])
        .stroke(line)
        .fill(none)
        .name(names[1].clone());
    if let Some(target) = target {
        chart = chart.reference_line(target);
    }
    let names = Rc::new(names);
    let chart = chart.tooltip_content(move |point, _, cx| {
        let mut rows = v_flex().gap_1().text_xs().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(point.label.clone()),
        );
        for index in [2, 1, 0] {
            rows = rows.child(tooltip_row(
                cx,
                None,
                names[index].clone(),
                point.values[index],
                locale,
            ));
        }
        rows
    });
    sized(chart)
}

/// Vertical bars, one per item (months, budgets).
pub fn bars(cx: &App, id: &'static str, items: Vec<Item>) -> Div {
    let locale = locale(cx);
    sized(
        BarChart::new(items)
            .id(id)
            .band(|item| item.label.clone())
            .value(|item| item.value)
            .fill(|item, _, _, _| item.color)
            .value_axis(true)
            .value_tick_format(move |value| format::money_compact(value, locale))
            .tooltip_value(move |_, value| format::money_compact(value, locale).into()),
    )
}

/// Flows between nodes (cash flow). `links` refer to nodes by their index in `nodes`.
pub fn sankey(
    cx: &App,
    id: &'static str,
    nodes: Vec<Item>,
    links: Vec<(usize, usize, f64)>,
) -> Div {
    sankey_with(cx, id, nodes, links, CHART_HEIGHT, None)
}

/// Called with the node or link clicked in a Sankey (patched gpui-component, PARAIGE_PATCH.md).
pub type SankeyClick = Rc<dyn Fn(SankeyHit, &mut Window, &mut App)>;

/// `sankey` with a height of its own (enlarged view) and, optionally, clickable nodes and links.
pub fn sankey_with(
    cx: &App,
    id: &'static str,
    nodes: Vec<Item>,
    links: Vec<(usize, usize, f64)>,
    height: f32,
    on_click: Option<SankeyClick>,
) -> Div {
    let locale = locale(cx);
    let links = links
        .into_iter()
        .map(|(source, target, value)| SankeyLink::new(source, target, value));
    let mut chart = SankeyChart::new(nodes, links)
        .id(id)
        .node_color(|node| node.color)
        .node_label(|node| node.label.clone())
        .value_label(move |_, value| format::money_compact(value, locale).into())
        .tooltip_name(|node| node.label.clone())
        .tooltip_value(move |_, value| format::money_compact(value, locale).into());
    if let Some(on_click) = on_click {
        chart = chart.on_click(move |hit, window, cx| on_click(hit, window, cx));
    }
    div().w_full().h(px(height)).overflow_hidden().child(chart)
}

/// Color swatch + label (+ value), one entry per item. Shown as soon as there are 2 series.
pub fn legend(cx: &App, items: &[Item], show_values: bool) -> Div {
    let locale = locale(cx);
    let mut list = h_flex().flex_wrap().gap_x_4().gap_y_1().text_sm();
    for item in items {
        let mut entry = h_flex().gap_1p5().child(swatch(item.color)).child(
            div()
                .text_color(cx.theme().foreground)
                .child(item.label.clone()),
        );
        if show_values {
            entry = entry.child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .font_features(values::tabular_numbers())
                    .child(format::money_compact(item.value, locale)),
            );
        }
        list = list.child(entry);
    }
    list
}

fn swatch(color: Hsla) -> Div {
    div().size_2p5().flex_none().rounded_sm().bg(color)
}

/// Charts need a parent with a height. `overflow_hidden` keeps every chart inside its own
/// box: a chart scrolled out of view could otherwise be drawn over the top of the page.
fn sized(chart: impl IntoElement) -> Div {
    div()
        .w_full()
        .h(px(CHART_HEIGHT))
        .overflow_hidden()
        .child(chart)
}
