# Patched copy of gpui-component 0.12.0

Used through `[patch.crates-io]` in `paraige-rs/Cargo.toml`. **Remove this folder and the patch section as
soon as a gpui-component release fixes the bug below.**

## Fix: Sankey links drawn at the wrong place

`src/chart/sankey_chart.rs`, in `paint`: the link ribbons were built at `Point::default()` (the window's
origin) while `PathCache::get` expects them built at `bounds.origin`. The links were therefore drawn shifted
towards the top-left of the window (clipped by the chart, or over other content when the chart was
scrolled out of view). One-line fix: pass `bounds.origin` to `sankey_link_path`.

Found on 2026-12-01 with the Paraige gallery (`PARAIGE_START_PAGE=gallery:charts`). Worth reporting upstream
(github.com/longbridge/gpui-kit).

## Addition: clicks on the Sankey nodes and links

`src/chart/sankey_chart.rs`: `SankeyChart::on_click(|hit: SankeyHit, window, cx| …)`, with
`SankeyHit::Node(index)` or `SankeyHit::Link { source, target }` (exported from `chart`). The chart has
no click event of its own, and its layout depends on text measured while painting, so it cannot be
recomputed from outside. The patch inserts a hitbox in `prepaint` (clicks under a dialog are ignored),
finds the node or the link under the cursor in `paint` (`hit_test`: node rectangles, then the ribbon's
cubic Bézier, at least 6 px thick) and shows a pointing hand over them. Marked `PARAIGE PATCH` in the code.

Paraige uses it on the Cash flow page (click on a flow → its transactions). Worth proposing upstream; if
it is refused, keep this addition when updating gpui-component.
