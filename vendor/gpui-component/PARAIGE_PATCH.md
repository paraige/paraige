# Patched copy of gpui-component 1.0.0

Used through `[patch.crates-io]` in `paraige-rs/Cargo.toml`. **Remove this folder and its patch line as soon
as a gpui-component release offers clicks on the Sankey chart.** (The Sankey link placement bug patched
here in 0.12.0 is fixed upstream since 1.0.0.)

## Addition: clicks on the Sankey nodes and links

`src/chart/sankey_chart.rs`: `SankeyChart::on_click(|hit: SankeyHit, window, cx| …)`, with
`SankeyHit::Node(index)` or `SankeyHit::Link { source, target }` (exported from `chart`). The chart has
no click event of its own, and its layout depends on text measured while painting, so it cannot be
recomputed from outside. The patch inserts a hitbox in `prepaint` (clicks under a dialog are ignored),
finds the node or the link under the cursor in `paint` (`hit_test`: node rectangles, then the ribbon's
cubic Bézier, at least 6 px thick) and shows a pointing hand over them. Marked `PARAIGE PATCH` in the code.

Paraige uses it on the Cash flow page (click on a flow → its transactions). Worth proposing upstream; if
it is refused, keep this addition when updating gpui-component.
