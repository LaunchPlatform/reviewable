//! Call-path diagram and the list of paths under it.
//!
//! Hovering a path row brightens that path. Hovering an edge brightens every
//! path that uses it. Several edges often share the last stretch into a box.
//! The pointer collects every edge on that stretch, draws them on top, and
//! lights each → for that hop. Clicking cycles those paths, one edge after
//! another, and jumps to the next call site. The arrow in a path row continues
//! that same call-site cycle.

mod camera;
pub(in crate::ui) mod map;
mod motion;
mod paint;
mod route;
mod scene;

use super::Center;
use super::EdgeCursor;
use crate::graph::Diagram;
use crate::graph::PathTone;
use crate::graph::PlacedNode;
use crate::symbols::CallEdgeKind;
use crate::symbols::CallPath;
use crate::symbols::SymbolIndex;
use std::sync::Arc;

pub(super) const PATH_ICON_NAME: &str = "path";

/// A call path and its diagram, laid out once when the path is stored.
#[derive(Clone, Debug)]
pub(in crate::ui) struct CallPathView {
    id: u64,
    pub path: CallPath,
    /// Every caller, including tests.
    pub diagram: Diagram,
    /// Test callers removed. This is what the panel draws until Show tests is on.
    pub production: Diagram,
    production_truncated: bool,
    maps: Arc<scene::Scene>,
    production_maps: Arc<scene::Scene>,
}

impl CallPathView {
    pub(in crate::ui) fn new(path: CallPath, index: &SymbolIndex) -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let filtered = index.production_call_path(&path);
        let production = crate::graph::diagram(&filtered, index);
        let diagram = crate::graph::diagram(&path, index);
        let maps = Arc::new(scene::Scene::build(
            &diagram,
            index,
            TestVisibility::IncludeTests,
        ));
        // Test callers can first appear beyond the diagram's two hops.
        let production_maps = Arc::new(scene::Scene::build(
            &production,
            index,
            TestVisibility::ProductionOnly,
        ));
        Self {
            maps,
            production_maps,
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            path,
            diagram,
            production,
            production_truncated: filtered.truncated,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TestVisibility {
    ProductionOnly,
    IncludeTests,
}

pub(super) fn included_diagram(view: &CallPathView, visibility: TestVisibility) -> &Diagram {
    match visibility {
        TestVisibility::IncludeTests => &view.diagram,
        TestVisibility::ProductionOnly => &view.production,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FittedKey {
    view_id: u64,
    visibility: TestVisibility,
    available_bits: u32,
    source_width_bits: u32,
    node_count: usize,
    edge_count: usize,
}

#[derive(Clone)]
struct CachedFittedDiagram {
    key: FittedKey,
    diagram: std::sync::Arc<Diagram>,
}

enum FittedDiagram<'a> {
    Borrowed(&'a Diagram),
    Owned(std::sync::Arc<Diagram>),
}

impl std::ops::Deref for FittedDiagram<'_> {
    type Target = Diagram;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(diagram) => diagram,
            Self::Owned(diagram) => diagram,
        }
    }
}

fn fitted_diagram<'a>(
    ui: &egui::Ui,
    view: &'a CallPathView,
    visibility: TestVisibility,
    available: f32,
) -> FittedDiagram<'a> {
    let drawn = included_diagram(view, visibility);
    let available = available.max(1.0);
    if drawn.width <= available || drawn.width <= 1.0 {
        return FittedDiagram::Borrowed(drawn);
    }
    let key = FittedKey {
        view_id: view.id,
        visibility,
        available_bits: available.to_bits(),
        source_width_bits: drawn.width.to_bits(),
        node_count: drawn.nodes.len(),
        edge_count: drawn.edges.len(),
    };
    let cache_id = ui.make_persistent_id("call-path-fitted");
    if let Some(cached) = ui.data(|data| data.get_temp::<CachedFittedDiagram>(cache_id))
        && cached.key == key
    {
        return FittedDiagram::Owned(cached.diagram);
    }
    let fitted = std::sync::Arc::new(crate::graph::fit_to_width(drawn, available));
    ui.data_mut(|data| {
        data.insert_temp(
            cache_id,
            CachedFittedDiagram {
                key,
                diagram: std::sync::Arc::clone(&fitted),
            },
        );
    });
    FittedDiagram::Owned(fitted)
}

/// No stored choice means tests stay hidden.
pub(super) fn remembered_show_tests(stored: Option<bool>) -> bool {
    stored.unwrap_or(false)
}

pub(in crate::ui) struct CallPathProps<'a> {
    pub view: &'a CallPathView,
    /// Symbol address under the pointer in the code view. Its box is outlined.
    pub editor_symbol: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CallPathEvent {
    Open {
        path: String,
        line: u32,
        name: String,
        address: String,
    },
    /// Step to the next call site on the edge `from` -> `to`.
    ///
    /// The arrow in a path row sends this. A click on the diagram edge cycles
    /// the paths that use that edge and sends this too, so the editor jumps to
    /// the next call site. Both controls share one call-site cursor.
    CycleEdge { from: String, to: String },
}

#[derive(Default)]
pub(in crate::ui) struct CallPathReport {
    pub events: Vec<CallPathEvent>,
    /// Address of the box under the pointer.
    pub node_hover: Option<String>,
}

fn toolbar(ui: &mut egui::Ui) -> (TestVisibility, bool) {
    let tests_id = ui.make_persistent_id("call-path-show-tests");
    let mut show_tests = remembered_show_tests(ui.data(|data| data.get_temp(tests_id)));
    let map_id = ui.make_persistent_id("call-path-map");
    let mut spatial = ui.data(|d| d.get_temp(map_id)).unwrap_or(false);
    ui.horizontal_wrapped(|ui| {
        use crate::ui::kit;
        for (mode, icon, title) in [
            (false, "tree-structure", "Paths"),
            (true, "map-trifold", "File map"),
        ] {
            let label = kit::action_label(ui, icon, title, egui::Color32::PLACEHOLDER);
            if kit::choice::toggle(ui, (mode == spatial).into(), label).clicked() {
                spatial = mode;
                ui.data_mut(|d| d.insert_temp(map_id, mode));
            }
        }
        if ui.checkbox(&mut show_tests, "Show tests").changed() {
            ui.data_mut(|data| data.insert_temp(tests_id, show_tests));
        }
    });
    let visibility = if show_tests {
        TestVisibility::IncludeTests
    } else {
        TestVisibility::ProductionOnly
    };
    (visibility, spatial)
}

/// The notes, diagram, and path rows. Widget ids are salted from `ui`,
/// so a host that shows two diagrams wraps each in its own `push_id`.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &CallPathProps<'_>) -> CallPathReport {
    let path = &props.view.path;
    let mut report = CallPathReport::default();
    let events = &mut report.events;
    let (visibility, spatial) = toolbar(ui);
    let truncated = match visibility {
        TestVisibility::IncludeTests => path.truncated,
        TestVisibility::ProductionOnly => props.view.production_truncated,
    };
    let drawn = included_diagram(props.view, visibility);
    if path.definitions > 1 {
        ui.label(format!(
            "{} definitions share the name {}. This graph is only the callers and callees of this one.",
            path.definitions, path.target
        ));
    }
    if drawn.paths.is_empty() {
        ui.label("No callers found.");
    }
    if spatial {
        if truncated
            || match visibility {
                TestVisibility::ProductionOnly => props.view.production_maps.limited,
                TestVisibility::IncludeTests => props.view.maps.limited,
            }
        {
            ui.weak("Not every caller is shown.");
        }
        return map::show(ui, props, visibility);
    }
    let path_count = drawn.paths.len();
    let fitted = fitted_diagram(ui, props.view, visibility, ui.available_width() - 12.0);
    let raw_height = ui.available_height();
    let available = if raw_height.is_finite() {
        raw_height.max(1.0)
    } else {
        480.0
    };
    // Keep the path rows, then let the graph use the rest of its natural height.
    // A short window scrolls the graph inside its rect instead of covering the rows.
    let path_h = path_list_height(path_count).min(available * 0.45);
    let graph_budget = (available - path_h - 40.0).max(96.0);
    let graph_h = (fitted.height + 12.0).clamp(96.0, graph_budget);
    let band_h = (graph_h + path_h).min(available);
    let (band_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), band_h),
        egui::Sense::hover(),
    );
    let graph_h = if path_h > 0.0 {
        (band_rect.height() - path_h).max(0.0)
    } else {
        band_rect.height()
    };
    let graph_rect =
        egui::Rect::from_min_size(band_rect.min, egui::vec2(band_rect.width(), graph_h));
    let path_rect = egui::Rect::from_min_max(
        egui::pos2(band_rect.left(), graph_rect.bottom()),
        band_rect.max,
    );
    // Interact with the rows before painting the graph so hover is this frame's path.
    // `new_child` does not move the parent cursor, which already sits below the band.
    // Row outlines are stroked after the graph, because an edge click in this frame
    // changes which path is current.
    let pin_id = ui.make_persistent_id("call-path-edge-pin");
    let mut pin = load_edge_pin(ui, pin_id);
    if !pin_matches(pin.as_ref(), &fitted.paths) {
        pin = None;
    }
    let listed = paint_path_list(ui, path_rect, &fitted, events, &mut pin);
    let painted = paint_diagram_band(
        ui,
        graph_rect,
        &fitted,
        listed.hovered,
        events,
        props.editor_symbol,
        &mut pin,
    );
    report.node_hover = painted.node_hover;
    stroke_path_rows(ui, path_rect, &listed.rects, &painted.focus);
    stroke_edge_arrows(ui, path_rect, &fitted, &listed.arrows, &painted.focus.edges);
    store_edge_pin(ui, pin_id, pin.as_ref());
    if truncated {
        ui.label("Not every caller is shown.");
    }
    report
}

pub(super) fn path_list_height(paths: usize) -> f32 {
    if paths == 0 {
        0.0
    } else {
        26.0 + (crate::count_f32(paths) * 30.0).min(150.0)
    }
}

pub(super) fn paint_in_rect(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    rect: egui::Rect,
) -> Option<egui::Ui> {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return None;
    }
    let clip = rect.intersect(ui.clip_rect());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(rect));
    child.set_clip_rect(clip);
    Some(child)
}

struct PathList {
    hovered: Option<usize>,
    rects: Vec<egui::Rect>,
    /// One entry per →. `step` is the node the arrow points at.
    arrows: Vec<PathArrow>,
}

struct PathArrow {
    path_index: usize,
    step: usize,
    rect: egui::Rect,
}

fn step_label(chain: &[crate::graph::CallNode], node: &crate::graph::CallNode) -> String {
    if chain
        .iter()
        .any(|other| other.name == node.name && other.id != node.id)
    {
        format!("{} · {}", node.name, source_label(&node.path, node.line))
    } else {
        node.name.clone()
    }
}

fn paint_path_list(
    ui: &mut egui::Ui,
    path_rect: egui::Rect,
    diagram: &Diagram,
    events: &mut Vec<CallPathEvent>,
    pin: &mut Option<EdgePin>,
) -> PathList {
    if diagram.paths.is_empty() || path_rect.height() < 12.0 {
        return PathList {
            hovered: None,
            rects: Vec::new(),
            arrows: Vec::new(),
        };
    }
    let Some(mut child) = paint_in_rect(ui, "call-paths", path_rect) else {
        return PathList {
            hovered: None,
            rects: Vec::new(),
            arrows: Vec::new(),
        };
    };
    child.painter().rect_filled(
        path_rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8),
    );
    child.painter().hline(
        path_rect.x_range(),
        path_rect.top(),
        egui::Stroke::new(1.0, child.visuals().widgets.noninteractive.bg_stroke.color),
    );
    let mut hovered = None;
    let mut rects = Vec::with_capacity(diagram.paths.len());
    let mut arrows = Vec::new();
    // Both axes stay inside the reserved rect. A wide row scrolls; it does not
    // grow the parent and cover the symbol index.
    egui::ScrollArea::both()
        .id_salt("call-path-rows")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.label(egui::RichText::new("Paths").small().weak());
            for (index, chain) in diagram.paths.iter().enumerate() {
                let row = ui.horizontal(|ui| {
                    if let Some((glyph, font)) = path_icon(index) {
                        ui.label(egui::RichText::new(glyph.to_string()).font(font));
                    }
                    for (step, node) in chain.iter().enumerate() {
                        if step > 0 {
                            let from = &chain[step - 1];
                            let arrow = ui
                                .add(crate::ui::kit::small_button("→"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Cycle through call sites");
                            arrows.push(PathArrow {
                                path_index: index,
                                step,
                                rect: arrow.rect,
                            });
                            if arrow.clicked() {
                                events.push(CallPathEvent::CycleEdge {
                                    from: from.id.clone(),
                                    to: node.id.clone(),
                                });
                            }
                        }
                        let clicked = ui
                            .add(crate::ui::kit::small_button(step_label(chain, node)))
                            .on_hover_text(format!("{}:{}", node.path, node.line))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked();
                        if node.test {
                            ui.label(egui::RichText::new("test").small().weak());
                        }
                        if clicked && !node.path.is_empty() && node.line > 0 {
                            events.push(CallPathEvent::Open {
                                path: node.path.clone(),
                                line: node.line,
                                name: node.name.clone(),
                                address: node.id.clone(),
                            });
                        }
                    }
                });
                if pin
                    .as_ref()
                    .is_some_and(|pin| pin.reveal && pin.path_index == index)
                {
                    ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
                    if let Some(pin) = pin.as_mut() {
                        pin.reveal = false;
                    }
                }
                if row.response.contains_pointer() {
                    hovered = Some(index);
                }
                rects.push(row.response.rect);
            }
        });
    PathList {
        hovered,
        rects,
        arrows,
    }
}

struct DiagramFrame {
    node_hover: Option<String>,
    focus: PathFocus,
}

fn paint_diagram_band(
    ui: &mut egui::Ui,
    band: egui::Rect,
    fitted: &Diagram,
    row_hover: Option<usize>,
    events: &mut Vec<CallPathEvent>,
    editor_symbol: Option<&str>,
    pin: &mut Option<EdgePin>,
) -> DiagramFrame {
    let Some(mut child) = paint_in_rect(ui, "call-diagram", band) else {
        return DiagramFrame {
            node_hover: None,
            focus: path_focus(&fitted.paths, row_hover, &[], pin.as_ref()),
        };
    };
    let mut node_hover = None;
    let focus = egui::ScrollArea::both()
        .id_salt("call-diagram-scroll")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let width = fitted.width.max(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, fitted.height.max(96.0)),
                egui::Sense::hover(),
            );
            let origin = egui::pos2(
                rect.left() + (width - fitted.width).max(0.0) / 2.0,
                rect.top(),
            );
            let clip = ui.clip_rect();
            let edge_hover = ui
                .input(|input| input.pointer.hover_pos())
                .filter(|pos| edge_pointer(*pos, clip, rect, fitted, origin))
                .map(|pos| edges_at(&fitted.edges, origin, pos))
                .unwrap_or_default();
            if ui.input(|input| input.pointer.primary_clicked())
                && let Some(pos) = ui.input(|input| input.pointer.interact_pos())
                && edge_pointer(pos, clip, rect, fitted, origin)
            {
                let under = edges_at(&fitted.edges, origin, pos);
                let steps = cycle_steps(&fitted.paths, &under);
                if let Some(next) = advance_steps(pin.as_ref(), &steps) {
                    events.push(CallPathEvent::CycleEdge {
                        from: next.from.clone(),
                        to: next.to.clone(),
                    });
                    *pin = Some(next);
                }
            }
            let focus = path_focus(&fitted.paths, row_hover, &edge_hover, pin.as_ref());
            let mut hovered_edges = Vec::new();
            for edge in &fitted.edges {
                let hovered = focus
                    .edges
                    .iter()
                    .any(|(from, to)| edge.from == *from && edge.to == *to);
                if hovered {
                    hovered_edges.push(edge);
                    continue;
                }
                let tone =
                    crate::graph::edge_tone(&edge.from, &edge.to, &focus.bright, &fitted.paths);
                paint_routed_edge(ui.painter(), origin, edge, edge_stroke(tone, edge.kind));
            }
            for edge in hovered_edges {
                paint_routed_edge(ui.painter(), origin, edge, hovered_edge_stroke(edge.kind));
            }
            for (index, node) in fitted.nodes.iter().enumerate() {
                let tone = crate::graph::path_tone(&node.id, &focus.bright, &fitted.paths);
                if let Some(id) = paint_node(ui, origin, index, node, tone, events, editor_symbol) {
                    node_hover = Some(id);
                }
            }
            if !edge_hover.is_empty()
                || ui
                    .input(|input| input.pointer.hover_pos())
                    .is_some_and(|pos| {
                        clip.contains(pos)
                            && rect.contains(pos)
                            && node_contains(fitted, origin, pos)
                    })
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            focus
        })
        .inner;
    DiagramFrame { node_hover, focus }
}

fn paint_routed_edge(
    painter: &egui::Painter,
    origin: egui::Pos2,
    edge: &crate::graph::DiagramEdge,
    stroke: egui::Stroke,
) {
    let screen: Vec<egui::Pos2> = edge
        .points
        .iter()
        .map(|(x, y)| origin + egui::vec2(*x, *y))
        .collect();
    if edge.kind == CallEdgeKind::Value {
        for shape in egui::Shape::dashed_line(&screen, stroke, 8.0, 5.0) {
            painter.add(shape);
        }
    } else {
        for pair in screen.windows(2) {
            painter.line_segment([pair[0], pair[1]], stroke);
        }
    }
    if let [.., prev, tip] = screen.as_slice() {
        let delta = *tip - *prev;
        if delta.length() > 1.0 {
            painter.arrow(
                *tip - delta.normalized() * 9.0,
                delta.normalized() * 9.0,
                stroke,
            );
        }
    }
}

/// The path an edge click is stepping through. Stored on the diagram's `Ui`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EdgePin {
    from: String,
    to: String,
    path_index: usize,
    /// Scroll that path's row into view once, on the frame after the click.
    reveal: bool,
}

/// What this frame brightens. An empty `bright` list leaves the graph at the normal tone.
struct PathFocus {
    bright: Vec<usize>,
    /// Path rows to outline.
    rows: Vec<usize>,
    /// The path in the click cycle, outlined more strongly when other rows are too.
    active: Option<usize>,
    /// Edges drawn on top. Every edge under the pointer, or the one a click has pinned.
    edges: Vec<(String, String)>,
}

/// One step of an edge click: a path that uses one edge under the pointer.
struct CycleStep {
    from: String,
    to: String,
    path_index: usize,
}

fn path_focus(
    paths: &[Vec<crate::graph::CallNode>],
    row_hover: Option<usize>,
    under: &[&crate::graph::DiagramEdge],
    pin: Option<&EdgePin>,
) -> PathFocus {
    // A path row under the pointer wins. That is the existing "brighten this path".
    if let Some(index) = row_hover.filter(|index| paths.get(*index).is_some()) {
        return PathFocus {
            bright: vec![index],
            rows: vec![index],
            active: Some(index),
            edges: Vec::new(),
        };
    }
    if !under.is_empty() {
        let steps = cycle_steps(paths, under);
        let through = step_paths(&steps);
        let pinned = pin.filter(|pin| {
            steps.iter().any(|step| {
                step.from == pin.from && step.to == pin.to && step.path_index == pin.path_index
            })
        });
        // After a click, the graph shows one path so the next click can move it.
        // The rows still mark every path on every edge that shares this stretch.
        if let Some(pin) = pinned {
            return PathFocus {
                bright: vec![pin.path_index],
                rows: through,
                active: Some(pin.path_index),
                edges: vec![(pin.from.clone(), pin.to.clone())],
            };
        }
        return PathFocus {
            bright: through.clone(),
            rows: through,
            active: None,
            edges: under
                .iter()
                .map(|edge| (edge.from.clone(), edge.to.clone()))
                .collect(),
        };
    }
    if let Some(pin) = pin.filter(|pin| pin_matches(Some(pin), paths)) {
        return PathFocus {
            bright: vec![pin.path_index],
            rows: vec![pin.path_index],
            active: Some(pin.path_index),
            edges: Vec::new(),
        };
    }
    PathFocus {
        bright: Vec::new(),
        rows: Vec::new(),
        active: None,
        edges: Vec::new(),
    }
}

/// Paths of every edge under the pointer, in diagram order, then path order.
fn cycle_steps(
    paths: &[Vec<crate::graph::CallNode>],
    under: &[&crate::graph::DiagramEdge],
) -> Vec<CycleStep> {
    let mut steps = Vec::new();
    for edge in under {
        for path_index in crate::graph::paths_through_edge(paths, &edge.from, &edge.to) {
            steps.push(CycleStep {
                from: edge.from.clone(),
                to: edge.to.clone(),
                path_index,
            });
        }
    }
    steps
}

fn step_paths(steps: &[CycleStep]) -> Vec<usize> {
    let mut paths = Vec::new();
    for step in steps {
        if !paths.contains(&step.path_index) {
            paths.push(step.path_index);
        }
    }
    paths
}

/// The next path that contains `from` -> `to`. The first click selects the first one.
#[cfg(test)]
fn advance_pin(pin: Option<&EdgePin>, from: &str, to: &str, through: &[usize]) -> Option<EdgePin> {
    let steps: Vec<CycleStep> = through
        .iter()
        .map(|path_index| CycleStep {
            from: from.to_owned(),
            to: to.to_owned(),
            path_index: *path_index,
        })
        .collect();
    advance_steps(pin, &steps)
}

/// The next path on any edge under the pointer. A new stretch starts at its first path.
fn advance_steps(pin: Option<&EdgePin>, steps: &[CycleStep]) -> Option<EdgePin> {
    if steps.is_empty() {
        return None;
    }
    let current = pin.and_then(|pin| {
        steps.iter().position(|step| {
            step.from == pin.from && step.to == pin.to && step.path_index == pin.path_index
        })
    });
    let next = match current {
        Some(pos) => &steps[(pos + 1) % steps.len()],
        None => &steps[0],
    };
    Some(EdgePin {
        from: next.from.clone(),
        to: next.to.clone(),
        path_index: next.path_index,
        reveal: true,
    })
}

fn pin_matches(pin: Option<&EdgePin>, paths: &[Vec<crate::graph::CallNode>]) -> bool {
    let Some(pin) = pin else {
        return false;
    };
    crate::graph::paths_through_edge(paths, &pin.from, &pin.to).contains(&pin.path_index)
}

fn load_edge_pin(ui: &egui::Ui, id: egui::Id) -> Option<EdgePin> {
    ui.data(|data| data.get_temp(id))
}

fn store_edge_pin(ui: &egui::Ui, id: egui::Id, pin: Option<&EdgePin>) {
    ui.data_mut(|data| {
        if let Some(pin) = pin {
            data.insert_temp(id, pin.clone());
        } else {
            data.remove::<EdgePin>(id);
        }
    });
}

fn stroke_path_rows(ui: &egui::Ui, clip: egui::Rect, rects: &[egui::Rect], focus: &PathFocus) {
    if focus.rows.is_empty() {
        return;
    }
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let color = ui.visuals().hyperlink_color;
    for (index, rect) in rects.iter().enumerate() {
        if !focus.rows.contains(&index) {
            continue;
        }
        let emphasize = focus.active == Some(index) && focus.rows.len() > 1;
        let width = if emphasize { 2.2 } else { 1.0 };
        painter.rect_stroke(
            rect.expand(1.0),
            4.0,
            egui::Stroke::new(width, color),
            egui::StrokeKind::Outside,
        );
    }
}

fn stroke_edge_arrows(
    ui: &egui::Ui,
    clip: egui::Rect,
    diagram: &Diagram,
    arrows: &[PathArrow],
    edges: &[(String, String)],
) {
    if edges.is_empty() {
        return;
    }
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let color = ui.visuals().hyperlink_color;
    let fill = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 56);
    for arrow in arrows {
        let Some(chain) = diagram.paths.get(arrow.path_index) else {
            continue;
        };
        if arrow.step == 0 {
            continue;
        }
        let Some(target) = chain.get(arrow.step) else {
            continue;
        };
        let Some(source) = chain.get(arrow.step - 1) else {
            continue;
        };
        if !edges
            .iter()
            .any(|(from, to)| source.id == *from && target.id == *to)
        {
            continue;
        }
        painter.rect_filled(arrow.rect, 4.0, fill);
        painter.rect_stroke(
            arrow.rect.expand(1.0),
            4.0,
            egui::Stroke::new(1.8, color),
            egui::StrokeKind::Outside,
        );
    }
}

fn edge_pointer(
    pos: egui::Pos2,
    clip: egui::Rect,
    content: egui::Rect,
    diagram: &Diagram,
    origin: egui::Pos2,
) -> bool {
    clip.contains(pos) && content.contains(pos) && !node_contains(diagram, origin, pos)
}

fn node_contains(diagram: &Diagram, origin: egui::Pos2, pos: egui::Pos2) -> bool {
    diagram
        .nodes
        .iter()
        .any(|node| node_screen_rect(origin, node).contains(pos))
}

/// Every edge whose line passes within the hit radius of `pos`, in diagram order.
///
/// Two edges into the same box share the last vertical stretch. That stretch
/// belongs to each of them. Picking the shorter one would make a click cycle
/// only that edge's paths.
fn edges_at(
    edges: &[crate::graph::DiagramEdge],
    origin: egui::Pos2,
    pos: egui::Pos2,
) -> Vec<&crate::graph::DiagramEdge> {
    edges
        .iter()
        .filter(|edge| {
            let screen: Vec<(f32, f32)> = edge
                .points
                .iter()
                .map(|(x, y)| (origin.x + x, origin.y + y))
                .collect();
            distance_to_polyline(&screen, pos.x, pos.y) <= 7.0
        })
        .collect()
}

fn hovered_edge_stroke(kind: CallEdgeKind) -> egui::Stroke {
    let mut stroke = edge_stroke(PathTone::Bright, kind);
    stroke.width = 3.4;
    stroke
}

pub(super) fn edge_stroke(tone: PathTone, kind: CallEdgeKind) -> egui::Stroke {
    let (width, color) = match (kind, tone) {
        (CallEdgeKind::Value, PathTone::Bright) => (2.6, egui::Color32::from_rgb(255, 196, 112)),
        (CallEdgeKind::Value, PathTone::Dim) => {
            (1.0, egui::Color32::from_rgba_unmultiplied(214, 164, 86, 48))
        }
        (CallEdgeKind::Value, PathTone::Normal) => (1.6, egui::Color32::from_rgb(214, 164, 86)),
        (CallEdgeKind::Direct, PathTone::Bright) => (2.6, egui::Color32::from_rgb(150, 210, 255)),
        (CallEdgeKind::Direct, PathTone::Dim) => (
            1.0,
            egui::Color32::from_rgba_unmultiplied(150, 176, 204, 48),
        ),
        (CallEdgeKind::Direct, PathTone::Normal) => (1.6, egui::Color32::from_rgb(150, 176, 204)),
    };
    egui::Stroke::new(width, color)
}

/// Widget id for one drawn box, salted from the Ui the diagram is drawn in.
///
/// The parent keeps the same function clickable in both context panes. The
/// index keeps a later visit of that function clickable in one diagram.
pub(super) fn call_node_widget_id(ui: &egui::Ui, index: usize, address: &str) -> egui::Id {
    ui.make_persistent_id(("call-node", index, address))
}

fn source_label(path: &str, line: u32) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    format!("{file}:{line}")
}

fn node_role(node: &PlacedNode) -> (&'static str, &'static str) {
    if node.target {
        ("Target", "target")
    } else if node.test {
        ("Test caller", "flask")
    } else {
        ("Caller", "arrow-bend-down-right")
    }
}

struct NodeColors {
    fill: egui::Color32,
    name: egui::Color32,
    detail: egui::Color32,
}

// Path focus changes borders and edges. Text remains opaque in every state.
fn node_colors(visuals: &egui::Visuals, node: &PlacedNode) -> NodeColors {
    use egui::Color32 as Color;
    match (visuals.dark_mode, node.target) {
        (true, true) => NodeColors {
            fill: Color::from_rgb(12, 67, 96),
            name: Color::WHITE,
            detail: Color::from_rgb(193, 228, 249),
        },
        (true, false) => NodeColors {
            fill: Color::from_gray(30),
            name: Color::from_gray(245),
            detail: Color::from_gray(195),
        },
        (false, true) => NodeColors {
            fill: Color::from_rgb(216, 239, 255),
            name: Color::from_rgb(8, 42, 65),
            detail: Color::from_rgb(23, 76, 106),
        },
        (false, false) => NodeColors {
            fill: Color::from_gray(247),
            name: Color::from_gray(25),
            detail: Color::from_gray(76),
        },
    }
}

pub(super) fn paint_node(
    ui: &mut egui::Ui,
    origin: egui::Pos2,
    index: usize,
    node: &PlacedNode,
    tone: PathTone,
    events: &mut Vec<CallPathEvent>,
    editor_symbol: Option<&str>,
) -> Option<String> {
    let rect = egui::Rect::from_min_size(
        origin + egui::vec2(node.x, node.y),
        egui::vec2(node.w, node.h),
    );
    let response = ui
        .interact(
            rect,
            call_node_widget_id(ui, index, node.id.as_str()),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let visuals = ui.visuals();
    let (role, _) = node_role(node);
    let response = response.on_hover_text(format!(
        "{} · {} {}\n{}:{}",
        role, node.kind, node.name, node.path, node.line
    ));
    let colors = node_colors(visuals, node);
    let fill = colors.fill;
    let stroke_color = if node.target || matches!(tone, PathTone::Bright) {
        visuals.hyperlink_color
    } else {
        let stroke = visuals.widgets.inactive.fg_stroke.color;
        if matches!(tone, PathTone::Dim) {
            stroke.gamma_multiply(0.5)
        } else {
            stroke
        }
    };
    let width = match tone {
        PathTone::Bright => 2.4,
        PathTone::Dim => 1.0,
        PathTone::Normal => {
            if node.target {
                2.0
            } else {
                1.2
            }
        }
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, fill);
    painter.rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(width, stroke_color),
        egui::StrokeKind::Inside,
    );
    let linked = editor_symbol == Some(node.id.as_str());
    if linked || response.hovered() {
        painter.rect_stroke(
            rect,
            8.0,
            egui::Stroke::new(2.8, visuals.hyperlink_color),
            egui::StrokeKind::Outside,
        );
    }
    paint_node_labels(ui, rect, node, &colors);
    if response.clicked() && !node.path.is_empty() && node.line > 0 {
        events.push(CallPathEvent::Open {
            path: node.path.clone(),
            line: node.line,
            name: node.name.clone(),
            address: node.id.clone(),
        });
    }
    response.hovered().then(|| node.id.clone())
}

fn paint_node_labels(ui: &egui::Ui, rect: egui::Rect, node: &PlacedNode, colors: &NodeColors) {
    let (role, icon) = node_role(node);
    let painter = ui.painter();
    let inner = (rect.width() - 16.0).max(8.0);
    let icon_width = if let Some((glyph, font)) = super::kit::phosphor_icon(icon)
        && ui
            .ctx()
            .fonts(|fonts| fonts.definitions().families.contains_key(&font.family))
    {
        painter.text(
            rect.left_center() + egui::vec2(18.0, 0.0),
            egui::Align2::CENTER_CENTER,
            glyph,
            font,
            colors.name,
        );
        24.0
    } else {
        0.0
    };
    let center = rect.center().x + icon_width * 0.5;
    paint_fitted_label(
        ui,
        center,
        rect.top() + 8.0,
        inner - icon_width,
        &node.name,
        egui::FontId::proportional(14.0),
        colors.name,
    );
    let detail = if node.path.is_empty() {
        role.to_owned()
    } else {
        source_label(&node.path, node.line)
    };
    paint_fitted_label(
        ui,
        center,
        rect.bottom() - 23.0,
        inner - icon_width,
        &detail,
        egui::FontId::proportional(12.0),
        colors.detail,
    );
}

pub(super) fn paint_fitted_label(
    ui: &egui::Ui,
    center_x: f32,
    top: f32,
    max_width: f32,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: max_width.max(8.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        },
        ..Default::default()
    };
    job.append(text, 0.0, egui::TextFormat::simple(font, color));
    let galley = ui.painter().layout_job(job);
    let x = center_x - galley.rect.width() * 0.5;
    ui.painter().galley(egui::pos2(x, top), galley, color);
}

/// Every row uses the Phosphor path icon. `row` does not change the glyph.
pub(super) fn path_icon(_row: usize) -> Option<(char, egui::FontId)> {
    super::kit::phosphor_icon(PATH_ICON_NAME)
}

pub(super) fn advance_edge<'a>(
    cursor: &mut Option<EdgeCursor>,
    from: &str,
    to: &str,
    sites: &'a [crate::symbols::LocatedCall],
) -> Option<&'a crate::symbols::LocatedCall> {
    if sites.is_empty() {
        return None;
    }
    let index = match cursor {
        Some(current) if current.from == from && current.to == to => current.next % sites.len(),
        _ => 0,
    };
    *cursor = Some(EdgeCursor {
        from: from.to_owned(),
        to: to.to_owned(),
        next: index + 1,
    });
    sites.get(index)
}

pub(super) fn node_screen_rect(origin: egui::Pos2, node: &PlacedNode) -> egui::Rect {
    egui::Rect::from_min_size(
        origin + egui::vec2(node.x, node.y),
        egui::vec2(node.w, node.h),
    )
}

fn distance_to_polyline(points: &[(f32, f32)], x: f32, y: f32) -> f32 {
    points
        .windows(2)
        .map(|pair| dist_to_segment(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1))
        .fold(f32::MAX, f32::min)
}

pub(super) fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len2 = abx * abx + aby * aby;
    if len2 <= f32::EPSILON {
        return ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0);
    let qx = ax + abx * t;
    let qy = ay + aby * t;
    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
}

pub(super) fn resolve_call_path<'a>(
    index: &'a crate::symbols::SymbolIndex,
    name: &str,
    from_file: &str,
    at: Option<u32>,
    column: Option<u32>,
    role: crate::symbols::NameRole,
) -> Result<&'a crate::symbols::Symbol, String> {
    if column.is_none()
        && let Some(line) = at
        && let Some(pinned) = index.pin(name, from_file, line)
        && pinned.best.is_function()
    {
        return Ok(pinned.best);
    }
    let resolved = index.resolve_at_column(name, from_file, at, column, role);
    match resolved {
        Some(resolved) if resolved.unique && resolved.best.is_function() => Ok(resolved.best),
        Some(resolved) if !resolved.unique => Err("Several symbols share that name.".to_owned()),
        _ => Err("No function resolved for that name.".to_owned()),
    }
}

impl super::ReviewApp {
    pub(super) fn cycle_edge(
        &mut self,
        from: &str,
        to: &str,
        pane: super::context::panel::ContextPane,
    ) {
        let sites = self
            .session
            .as_ref()
            .and_then(|session| session.index_for(pane))
            .map(|index| crate::symbols::sites_for_edge(index, from, to))
            .unwrap_or_default();
        let cursor = match pane {
            super::context::panel::ContextPane::Current => &mut self.edge_cursor,
            super::context::panel::ContextPane::Before => &mut self.before_edge,
        };
        let Some(site) = advance_edge(cursor, from, to, &sites) else {
            return;
        };
        let site = site.clone();
        let source = if self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, Center::Diff { .. }))
        {
            super::tabs::JumpSource::Diff
        } else {
            super::tabs::JumpSource::File
        };
        let span = (site.start_col, site.end_col);
        let Some(target) = self.session.as_ref().and_then(|session| {
            super::references::reference_target(session, pane, &site.path, site.line, span)
        }) else {
            self.error = Some("The indexed call site is unavailable.".to_owned());
            return;
        };
        let mut dest = self.jumped_view_on(&site.path, site.line, &site.callee, source, pane);
        dest.reference = Some(target);
        self.navigate(&dest, super::tabs::TabTarget::Current);
    }

    pub(super) fn store_call_path(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        context_pane: Option<super::context::panel::ContextPane>,
    ) {
        let pane = context_pane.unwrap_or(super::context::panel::ContextPane::Current);
        let outcome = self.session.as_ref().map(|session| {
            let Some(index) = session.index_for(pane) else {
                return Err("The index is still running.".to_owned());
            };
            let from_file = if file.is_empty() {
                open_path(session)
            } else {
                file.to_owned()
            };
            let from_file = session.source_path(pane, &from_file);
            let at = line.or(session.highlight_line);
            resolve_call_path(index, name, from_file, at, column, role)
                .map(|symbol| (index.call_path_for(&symbol.address), Some(symbol.clone())))
        });
        match outcome {
            Some(Ok((path, visit))) => {
                if let Some(symbol) = visit {
                    let Some(dest) = self.definition_view(&symbol.address, &symbol.name, pane)
                    else {
                        self.error = Some(
                            "The function is no longer available in this revision.".to_owned(),
                        );
                        return;
                    };
                    // Record the function before a later context click replaces the view.
                    self.remember_visit(&dest);
                }
                if let Some(session) = &mut self.session
                    && let Some(index) = session.index_for(pane)
                {
                    let view = CallPathView::new(path, index);
                    super::context::panel::place_call_path(&mut session.context, pane, view);
                }
                self.context_ui.open = true;
                self.error = None;
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
    }
}

pub(super) fn open_path(session: &super::Session) -> String {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => path.clone(),
        Center::None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn edge_and_arrow_share_one_cycle() {
        let sites = vec![
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 40,
                start_col: 4,
                end_col: 20,
                text: "self.show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
                address: String::new(),
            },
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 41,
                start_col: 4,
                end_col: 22,
                text: "Type::show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
                address: String::new(),
            },
        ];
        let mut cursor = None;
        let first = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let second = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let wrapped = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        assert_eq!(first, "self.show_cursor(");
        assert_eq!(second, "Type::show_cursor(");
        assert_eq!(wrapped, first);
        let line = "    self.show_cursor(name);";
        let selection = super::super::text_view::span_selection(line, 4, 21, 0, 0);
        assert_eq!(
            super::super::text_view::range_text(&[line], selection.anchor, selection.head),
            "self.show_cursor("
        );
        match super::super::tabs::jump_load(
            super::super::tabs::JumpSource::Diff,
            "src/ui.rs",
            40,
            "show_cursor",
        ) {
            super::super::JumpLoad::Diff { path, line, .. } => {
                assert_eq!(path, "src/ui.rs");
                assert_eq!(line, 40);
            }
            super::super::JumpLoad::File { .. } => {
                panic!("a call site opened from a diff stays a diff")
            }
        }
    }
    #[test]
    fn same_function_on_two_panes_gets_two_widget_ids() {
        let node = "reviewable://commit/abc/src/symbols.rs#sym/fn:resolve_role@b1";
        let ids = node_ids(&[
            (super::super::context::panel::ContextPane::Current, 0, node),
            (super::super::context::panel::ContextPane::Before, 0, node),
        ]);
        assert_ne!(ids[0], ids[1]);
    }
    /// Box ids the way Context scopes them: one `push_id` per pane.
    fn node_ids(
        boxes: &[(super::super::context::panel::ContextPane, usize, &str)],
    ) -> Vec<egui::Id> {
        let ctx = egui::Context::default();
        let mut ids = Vec::new();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            for (pane, index, address) in boxes {
                let salt = super::super::context::panel::pane_salt(*pane);
                ids.push(
                    ui.push_id(salt, |ui| super::call_node_widget_id(ui, *index, address))
                        .inner,
                );
            }
        })
        .drop_without_applying_deltas();
        ids
    }

    #[test]
    fn hovering_an_edge_marks_every_path_that_uses_it_and_a_click_cycles_them() {
        let drawn = crate::ui::fixtures::shared_edge_view().diagram;
        let shared = edge_named(&drawn, "helper", "target");
        let alone = edge_named(&drawn, "side", "target");
        let through = crate::graph::paths_through_edge(&drawn.paths, &shared.from, &shared.to);
        assert_eq!(through.len(), 2, "helper reaches target on two paths");
        assert!(
            through
                .iter()
                .all(|index| path_has(&drawn, *index, "helper"))
        );
        let side_paths = crate::graph::paths_through_edge(&drawn.paths, &alone.from, &alone.to);
        assert_eq!(side_paths.len(), 1);
        assert!(path_has(&drawn, side_paths[0], "side"));
        assert!(!through.contains(&side_paths[0]));

        let hover = super::path_focus(&drawn.paths, None, &[shared], None);
        assert_eq!(hover.bright, through);
        assert_eq!(hover.rows, through);
        assert_eq!(hover.active, None);
        assert_eq!(hover.edges, vec![(shared.from.clone(), shared.to.clone())]);

        let mut pin = super::advance_pin(None, &shared.from, &shared.to, &through);
        let first = pin.as_ref().expect("first path").path_index;
        assert_eq!(first, through[0]);
        let held = super::path_focus(&drawn.paths, None, &[shared], pin.as_ref());
        assert_eq!(held.bright, vec![first]);
        assert_eq!(held.rows, through);
        assert_eq!(held.active, Some(first));

        pin = super::advance_pin(pin.as_ref(), &shared.from, &shared.to, &through);
        let second = pin.as_ref().expect("second path").path_index;
        assert_eq!(second, through[1]);
        assert_ne!(first, second);
        pin = super::advance_pin(pin.as_ref(), &shared.from, &shared.to, &through);
        assert_eq!(pin.as_ref().expect("wrap").path_index, first);

        let resting = super::path_focus(&drawn.paths, None, &[], pin.as_ref());
        assert_eq!(resting.bright, vec![first]);
        assert_eq!(resting.rows, vec![first]);
        assert_eq!(resting.edges, Vec::new());

        let row = super::path_focus(&drawn.paths, Some(side_paths[0]), &[shared], pin.as_ref());
        assert_eq!(row.bright, vec![side_paths[0]]);
        assert_eq!(row.edges, Vec::new());

        let switched =
            super::advance_pin(pin.as_ref(), &alone.from, &alone.to, &side_paths).expect("side");
        assert_eq!(switched.path_index, side_paths[0]);
        assert_eq!(switched.from, alone.from);
        assert!(switched.reveal);
    }

    #[test]
    fn hovering_an_edge_marks_the_arrows_for_that_hop() {
        let drawn = crate::ui::fixtures::shared_edge_view().diagram;
        let ctx = egui::Context::default();
        super::super::kit::install_fonts(&ctx);
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(720.0, 280.0),
        ));
        let mut listed = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |ui| {
                let mut events = Vec::new();
                let mut pin = None;
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 240.0));
                listed = Some(super::paint_path_list(
                    ui,
                    rect,
                    &drawn,
                    &mut events,
                    &mut pin,
                ));
            },
        );
        let listed = listed.expect("path list");
        output.drop_without_applying_deltas();
        let shared = edge_named(&drawn, "helper", "target");
        let marked = arrows_for(&drawn, &listed.arrows, &shared.from, &shared.to);
        assert_eq!(marked.len(), 2, "both paths through helper → target");
        assert!(
            marked
                .iter()
                .all(|rect| rect.width() > 1.0 && rect.height() > 1.0)
        );
        let main = edge_named(&drawn, "main", "helper");
        assert_eq!(
            arrows_for(&drawn, &listed.arrows, &main.from, &main.to).len(),
            1
        );
        let side = edge_named(&drawn, "side", "target");
        assert_eq!(
            arrows_for(&drawn, &listed.arrows, &side.from, &side.to).len(),
            1
        );
        let stroked = ctx.run_ui(
            egui::RawInput {
                screen_rect: screen,
                ..Default::default()
            },
            |ui| {
                super::stroke_edge_arrows(
                    ui,
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 240.0)),
                    &drawn,
                    &listed.arrows,
                    &[(shared.from.clone(), shared.to.clone())],
                );
            },
        );
        let rings = stroked
            .shapes
            .iter()
            .filter(|clipped| rect_stroke_width(&clipped.shape) > 1.5)
            .count();
        stroked.drop_without_applying_deltas();
        assert_eq!(rings, marked.len(), "each matching → gets a highlight ring");
    }

    fn arrows_for(
        diagram: &crate::graph::Diagram,
        arrows: &[super::PathArrow],
        from: &str,
        to: &str,
    ) -> Vec<egui::Rect> {
        arrows
            .iter()
            .filter(|arrow| {
                let Some(chain) = diagram.paths.get(arrow.path_index) else {
                    return false;
                };
                arrow.step > 0
                    && chain
                        .get(arrow.step - 1)
                        .is_some_and(|node| node.id == from)
                    && chain.get(arrow.step).is_some_and(|node| node.id == to)
            })
            .map(|arrow| arrow.rect)
            .collect()
    }

    #[test]
    fn clicking_the_drawn_edge_pins_that_paths_cycle() {
        let drawn = crate::ui::fixtures::shared_edge_view().diagram;
        let shared = edge_named(&drawn, "helper", "target");
        let (x, y) = open_segment_midpoint(&shared.points);
        let ctx = egui::Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(drawn.width + 80.0, drawn.height + 80.0),
        ));
        let band = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(drawn.width, drawn.height.max(96.0)),
        );
        let pos = egui::pos2(x, y);
        let mut pin = None;
        let mut cycles = Vec::new();
        let mut saw_thick_edge = false;
        let mut frame = |input: Vec<egui::Event>, pin: &mut Option<super::EdgePin>| {
            let mut events = Vec::new();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: screen,
                    events: input,
                    ..Default::default()
                },
                |ui| {
                    ui.style_mut().spacing.item_spacing = egui::vec2(0.0, 0.0);
                    super::paint_diagram_band(ui, band, &drawn, None, &mut events, None, pin);
                },
            );
            cycles.extend(events.iter().filter_map(|event| match event {
                super::CallPathEvent::CycleEdge { from, to } => Some((from.clone(), to.clone())),
                super::CallPathEvent::Open { .. } => None,
            }));
            saw_thick_edge |= output
                .shapes
                .iter()
                .any(|clipped| stroke_width(&clipped.shape) > 3.0);
            output.drop_without_applying_deltas();
        };
        frame(vec![egui::Event::PointerMoved(pos)], &mut pin);
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            &mut pin,
        );
        frame(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            &mut pin,
        );
        let through = crate::graph::paths_through_edge(&drawn.paths, &shared.from, &shared.to);
        let pinned = pin.expect("clicking the edge selects a path through it");
        assert_eq!(pinned.from, shared.from);
        assert_eq!(pinned.to, shared.to);
        assert_eq!(pinned.path_index, through[0]);
        assert!(pinned.reveal);
        assert_eq!(
            cycles,
            vec![(shared.from.clone(), shared.to.clone())],
            "cycling the edge also jumps to that edge's call site"
        );
        assert!(
            saw_thick_edge,
            "the edge under the pointer is drawn highlighted"
        );
    }

    fn edge_named<'a>(
        diagram: &'a crate::graph::Diagram,
        from: &str,
        to: &str,
    ) -> &'a crate::graph::DiagramEdge {
        diagram
            .edges
            .iter()
            .find(|edge| {
                node_name(diagram, &edge.from) == from && node_name(diagram, &edge.to) == to
            })
            .unwrap_or_else(|| panic!("missing edge {from} -> {to}"))
    }

    fn node_name<'a>(diagram: &'a crate::graph::Diagram, id: &str) -> &'a str {
        diagram
            .nodes
            .iter()
            .find(|node| node.id == id)
            .map_or("", |node| node.name.as_str())
    }

    fn path_has(diagram: &crate::graph::Diagram, index: usize, name: &str) -> bool {
        diagram.paths[index].iter().any(|node| node.name == name)
    }

    fn open_segment_midpoint(points: &[(f32, f32)]) -> (f32, f32) {
        let index = points.len() / 2;
        let (ax, ay) = points[index - 1];
        let (bx, by) = points[index];
        (f32::midpoint(ax, bx), f32::midpoint(ay, by))
    }

    #[test]
    fn an_overlapping_run_hits_every_edge_on_that_stretch() {
        let drawn = crate::ui::fixtures::shared_edge_view().diagram;
        let shared = edge_named(&drawn, "helper", "target");
        let side = edge_named(&drawn, "side", "target");
        let (x, y) = shared_stem(&shared.points, &side.points);
        let hit = super::edges_at(&drawn.edges, egui::Pos2::ZERO, egui::pos2(x, y));
        let ids: Vec<(&str, &str)> = hit
            .iter()
            .map(|edge| (edge.from.as_str(), edge.to.as_str()))
            .collect();
        assert!(
            ids.contains(&(&shared.from, &shared.to)) && ids.contains(&(&side.from, &side.to)),
            "the last stretch into the target belongs to both edges, got {ids:?}"
        );
        let (sx, sy) = side
            .points
            .windows(2)
            .find(|pair| (pair[1].0 - pair[0].0).abs() > (pair[1].1 - pair[0].1).abs())
            .map(|pair| {
                (
                    f32::midpoint(pair[0].0, pair[1].0),
                    f32::midpoint(pair[0].1, pair[1].1),
                )
            })
            .expect("side edge has a horizontal run");
        let hit = super::edges_at(&drawn.edges, egui::Pos2::ZERO, egui::pos2(sx, sy));
        assert_eq!(hit.len(), 1, "a private run is only that edge");
        assert_eq!(hit[0].from, side.from);
        assert_eq!(hit[0].to, side.to);
    }

    /// A point on the vertical run both edges draw into the same box.
    fn shared_stem(shorter: &[(f32, f32)], longer: &[(f32, f32)]) -> (f32, f32) {
        let (x, top) = shorter[shorter.len() - 2];
        let (_, bottom) = shorter[shorter.len() - 1];
        let y = f32::midpoint(top, bottom);
        let on_longer = longer.windows(2).any(|pair| {
            super::dist_to_segment(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1) <= 7.0
        });
        assert!(
            on_longer,
            "the shorter edge's last hop should lie on the longer edge"
        );
        (x, y)
    }

    #[test]
    fn clicking_a_shared_stretch_cycles_every_overlapping_edge() {
        let drawn = crate::ui::fixtures::shared_edge_view().diagram;
        let shared = edge_named(&drawn, "helper", "target");
        let side = edge_named(&drawn, "side", "target");
        let (x, y) = shared_stem(&shared.points, &side.points);
        let under = super::edges_at(&drawn.edges, egui::Pos2::ZERO, egui::pos2(x, y));
        let steps = super::cycle_steps(&drawn.paths, &under);
        assert!(steps.len() >= 3, "two helper paths and the side path");
        let mut pin = None;
        let mut seen = Vec::new();
        for _ in 0..steps.len() {
            pin = super::advance_steps(pin.as_ref(), &steps);
            let step = pin.as_ref().expect("step");
            seen.push((step.from.clone(), step.to.clone(), step.path_index));
        }
        assert!(
            seen.iter()
                .any(|(from, to, _)| from == &shared.from && to == &shared.to)
        );
        assert!(
            seen.iter()
                .any(|(from, to, _)| from == &side.from && to == &side.to)
        );
        let again = super::advance_steps(pin.as_ref(), &steps).expect("wrap");
        assert_eq!(again.path_index, seen[0].2);
        assert_eq!(again.from, seen[0].0);
    }

    fn stroke_width(shape: &egui::Shape) -> f32 {
        match shape {
            egui::Shape::LineSegment { stroke, .. } => stroke.width,
            egui::Shape::Path(path) => path.stroke.width,
            _ => 0.0,
        }
    }

    fn rect_stroke_width(shape: &egui::Shape) -> f32 {
        match shape {
            egui::Shape::Rect(rect) => rect.stroke.width,
            _ => 0.0,
        }
    }

    #[test]
    fn narrow_panels_preserve_space_for_the_icon_and_both_label_rows() {
        let view = crate::ui::fixtures::shared_edge_view();
        let fitted = crate::graph::fit_to_width(&view.diagram, 120.0);
        assert!(fitted.width > 120.0);
        assert!(
            fitted
                .nodes
                .iter()
                .all(|node| node.w >= 109.9 && node.h >= 55.9)
        );
    }

    #[test]
    fn node_roles_have_distinct_icons_and_readable_labels() {
        fn luminance(color: egui::Color32) -> f32 {
            let rgb = egui::Rgba::from(color);
            0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
        }
        let mut icons = std::collections::HashSet::new();
        let mut node = crate::ui::fixtures::shared_edge_view()
            .diagram
            .nodes
            .remove(0);
        for (target, test) in [(true, false), (false, false), (false, true)] {
            node.target = target;
            node.test = test;
            let (_, icon) = super::node_role(&node);
            let (glyph, _) = crate::ui::kit::phosphor_icon(icon).expect("role icon");
            assert!(icons.insert(glyph));
            for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
                let palette = super::node_colors(&visuals, &node);
                let bg = luminance(palette.fill);
                for ink in [palette.name, palette.detail] {
                    assert_eq!(ink.a(), 255);
                    let fg = luminance(ink);
                    assert!((fg.max(bg) + 0.05) / (fg.min(bg) + 0.05) >= 4.5);
                }
            }
        }
        assert_eq!(super::source_label("src/git/mod.rs", 685), "mod.rs:685");
        assert_eq!(super::source_label("src/git/cli.rs", 261), "cli.rs:261");
    }

    #[test]
    fn two_path_rows_use_the_same_icon() {
        let first = super::path_icon(0).expect("path icon");
        let second = super::path_icon(1).expect("path icon");
        assert_eq!(first.0, second.0);
        let icon = iconflow::try_icon(
            iconflow::Pack::Phosphor,
            super::PATH_ICON_NAME,
            iconflow::Style::Regular,
            iconflow::Size::Regular,
        )
        .expect("phosphor path");
        assert_eq!(u32::from(first.0), icon.codepoint);
        assert_eq!(u32::from(second.0), icon.codepoint);
    }

    #[test]
    fn call_path_keeps_the_function_when_context_moves_on() {
        let temp = crate::test_support::TempDir::new("call-path-history");
        let root = temp.to_path_buf();
        let source = "fn caller() {\n    target();\n}\nfn target() {}\n";
        std::fs::write(root.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&root);
        let target = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "target" && symbol.kind == "function")
            .expect("target function")
            .clone();
        let caller = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "caller" && symbol.kind == "function")
            .expect("caller function")
            .clone();
        let mut app = super::super::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(root, index, &target.path, source);
        session.highlight_line = Some(target.start_line);
        app.session = Some(session);

        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            column: None,
            role: crate::symbols::NameRole::Value,
            context_pane: None,
        });
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
        let stacked = app.tabs.earlier().len();
        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            column: None,
            role: crate::symbols::NameRole::Value,
            context_pane: None,
        });
        assert_eq!(app.tabs.earlier().len(), stacked);
        assert_eq!(app.tabs.active().view.name, "target");

        app.apply(super::super::Cmd::OpenSymbol {
            path: caller.path.clone(),
            line: caller.start_line,
            name: caller.name.clone(),
            address: caller.address,
            pane: super::super::context::panel::ContextPane::Current,
        });
        assert_eq!(app.tabs.active().view.name, "caller");
        let listed = app.tabs.earlier();
        assert_eq!(listed[0].name, "target");
        assert_eq!(listed[0].path, target.path);
        assert_eq!(listed[0].line, target.start_line);
        let label = crate::shell::history_label(&listed[0]);
        assert!(label.contains("target") && label.contains(&target.path));
        assert_eq!(
            listed.iter().filter(|view| view.name == "target").count(),
            1
        );

        app.go_back_tab();
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
    }

    #[test]
    fn ctrl_or_cmd_click_records_the_symbol_it_opens() {
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let command = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        let mac = egui::Modifiers {
            mac_cmd: true,
            ..Default::default()
        };
        assert!(super::super::text_view::jump_modifiers(ctrl));
        assert!(super::super::text_view::jump_modifiers(command));
        assert!(super::super::text_view::jump_modifiers(mac));
        let activation = crate::shell::symbol_activation(
            crate::shell::ClickModifiers::CtrlOrCmd,
            crate::shell::ClickCount::Single,
            crate::shell::LocalDefinition::Present,
        );
        assert_eq!(activation, crate::shell::SymbolActivation::LocalJump);
        let opens_here = activation == crate::shell::SymbolActivation::LocalJump
            && super::super::text_view::pointer_wants_jump(
                super::super::text_view::JumpModifier::Active,
                super::super::text_view::ClickKind::Single,
            );
        let new_tab = activation == crate::shell::SymbolActivation::NewTab;
        assert!(opens_here);
        assert!(!new_tab);

        let temp = crate::test_support::TempDir::new("symbol-click-history");
        let root = temp.to_path_buf();
        let source = "fn caller() {\n    target();\n}\nfn target() {}\nfn other() {}\n";
        std::fs::write(root.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&root);
        let symbol = |name: &str| {
            index
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.kind == "function")
                .unwrap_or_else(|| panic!("{name} function"))
                .clone()
        };
        let caller = symbol("caller");
        let target = symbol("target");
        let other = symbol("other");
        let call_line = u32::try_from(
            source
                .lines()
                .position(|line| line.contains("target();"))
                .expect("call site"),
        )
        .expect("line fits u32")
            + 1;
        let mut app = super::super::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(root, index, &caller.path, source);
        session.highlight_line = Some(caller.start_line);
        session.land_name = caller.name.clone();
        app.session = Some(session);

        let open_target = || super::super::Cmd::Goto {
            name: target.name.clone(),
            file: caller.path.clone(),
            line: Some(call_line),
            column: None,
            from_diff: false,
            new_tab,
            role: crate::symbols::NameRole::Method,
            context_pane: None,
        };
        app.apply(open_target());
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
        let stacked = app.tabs.earlier().len();
        assert_eq!(app.tabs.earlier()[0].name, "caller");
        app.apply(open_target());
        assert_eq!(app.tabs.earlier().len(), stacked);
        assert_eq!(app.tabs.active().view.name, "target");

        app.apply(super::super::Cmd::OpenSymbol {
            path: other.path.clone(),
            line: other.start_line,
            name: other.name.clone(),
            address: other.address,
            pane: super::super::context::panel::ContextPane::Current,
        });
        assert_eq!(app.tabs.active().view.name, "other");
        let listed = app.tabs.earlier();
        assert_eq!(listed[0].name, "target");
        assert_eq!(listed[0].path, target.path);
        assert_eq!(listed[0].line, target.start_line);
        assert_eq!(
            listed.iter().filter(|view| view.name == "target").count(),
            1
        );

        app.go_back_tab();
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
    }

    #[test]
    fn second_visit_of_a_function_opens_the_same_symbol() {
        let address = "reviewable://worktree/src/walk.rs#sym/fn:walk@b20";
        let outer = "reviewable://worktree/src/walk.rs#sym/fn:outer@b80";
        let mut index = crate::symbols::SymbolIndex::default();
        index.symbols.push(function("walk", 4, address));
        index.symbols.push(function("outer", 20, outer));
        let path = crate::symbols::CallPath {
            target: "walk".to_owned(),
            address: address.to_owned(),
            chains: vec![vec![
                call("walk", 4, address),
                call("outer", 20, outer),
                call("walk", 4, address),
            ]],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = crate::graph::diagram(&path, &index);
        let visits: Vec<usize> = drawn
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.name == "walk")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(visits.len(), 2, "a recursive visit stays a second box");
        let first = &drawn.nodes[visits[0]];
        let second = &drawn.nodes[visits[1]];
        assert!(!first.target);
        assert!(second.target);
        assert_eq!(first.id, address);
        assert_eq!(second.id, address);
        assert_eq!(first.path, second.path);
        assert!(first.line > 0 && second.line > 0);
        let current = super::super::context::panel::ContextPane::Current;
        let ids = node_ids(&[
            (current, visits[0], &first.id),
            (current, visits[1], &second.id),
        ]);
        assert_ne!(ids[0], ids[1]);
        let ctx = egui::Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let opened = |index: usize| {
            let node = &drawn.nodes[index];
            let pos = egui::pos2(node.x + node.w * 0.5, node.y + node.h * 0.5);
            open_action(&activate(&ctx, &drawn.nodes, pos))
        };
        let from_first = opened(visits[0]);
        let from_second = opened(visits[1]);
        let expect = Some((
            first.path.clone(),
            first.line,
            first.name.clone(),
            address.to_owned(),
        ));
        assert_eq!(from_first, expect);
        assert_eq!(from_second, expect);
    }

    fn function(name: &str, line: u32, address: &str) -> crate::symbols::Symbol {
        crate::symbols::Symbol {
            name: name.to_owned(),
            kind: "function".to_owned(),
            path: "src/walk.rs".to_owned(),
            start_line: line,
            end_line: line + 3,
            signature_end_line: line,
            signature: format!("fn {name}()"),
            enclosing: None,
            body: String::new(),
            body_start: 0,
            address: address.to_owned(),
        }
    }

    fn call(name: &str, line: u32, address: &str) -> crate::symbols::CallSite {
        crate::symbols::CallSite {
            name: name.to_owned(),
            path: "src/walk.rs".to_owned(),
            line,
            address: address.to_owned(),
            test: false,
        }
    }

    fn open_action(events: &[super::CallPathEvent]) -> Option<(String, u32, String, String)> {
        events.iter().find_map(|event| match event {
            super::CallPathEvent::Open {
                path,
                line,
                name,
                address,
            } => Some((path.clone(), *line, name.clone(), address.clone())),
            super::CallPathEvent::CycleEdge { .. } => None,
        })
    }

    fn activate(
        ctx: &egui::Context,
        nodes: &[crate::graph::PlacedNode],
        pos: egui::Pos2,
    ) -> Vec<super::CallPathEvent> {
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 700.0),
        ));
        let show = |input: Vec<egui::Event>, cmds: &mut Vec<super::CallPathEvent>| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: screen,
                    events: input,
                    ..Default::default()
                },
                |ui| {
                    for (index, node) in nodes.iter().enumerate() {
                        super::paint_node(
                            ui,
                            egui::Pos2::ZERO,
                            index,
                            node,
                            crate::graph::PathTone::Normal,
                            cmds,
                            None,
                        );
                    }
                },
            )
            .drop_without_applying_deltas();
        };
        let mut ignored = Vec::new();
        show(vec![egui::Event::PointerMoved(pos)], &mut ignored);
        show(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            &mut ignored,
        );
        let mut cmds = Vec::new();
        show(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
            &mut cmds,
        );
        cmds
    }

    #[test]
    fn call_path_test_grandparents_do_not_hide_a_production_caller() {
        let temp = crate::test_support::TempDir::new("filtered-callers");
        temp.write(
            "lib.rs",
            "
fn leaf() {}
fn middle() { leaf(); }
#[test] fn a() { middle(); }
#[test] fn b() { middle(); }
#[test] fn c() { middle(); }
fn visible() { middle(); }",
        );
        let index = crate::symbols::index_repo(&temp);
        let path = index.textual_call_path("leaf");
        assert!(path.truncated);
        let view = super::CallPathView::new(path, &index);
        assert!(
            view.production
                .nodes
                .iter()
                .any(|node| node.name == "visible")
        );
        assert!(view.production.nodes.iter().all(|node| !node.test));
    }

    #[test]
    fn call_path_keeps_distinct_same_line_callers() {
        let temp = crate::test_support::TempDir::new("same-line");
        temp.write("src/lib.rs", "fn leaf(){} mod a {pub fn run(){crate::leaf();}} mod b {pub fn run(){crate::a::run();}}");
        let index = crate::symbols::index_repo(&temp);
        let path = index.textual_call_path("leaf");
        assert_eq!(path.chains.len(), 1);
        let chain = &path.chains[0];
        assert_eq!(chain.len(), 3);
        assert_ne!(chain[0].address, chain[1].address);
    }

    #[test]
    fn test_callers_are_marked_and_hidden_until_requested() {
        let temp = crate::test_support::TempDir::new("test-callers");
        std::fs::write(
            temp.join("lib.rs"),
            "\
fn target() {}
fn production() { target(); }
#[cfg(test)]
fn helper() { target(); }
#[test]
fn checks_target() { target(); }
#[tokio::test]
async fn checks_tokio() { target(); }
#[async_std::test]
async fn checks_async_std() { target(); }
#[test]
fn checks_via_production() { production(); }
",
        )
        .unwrap();
        let index = crate::symbols::index_repo(&temp);
        let target = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "target" && symbol.is_function())
            .expect("target");
        let path = index.call_path_for(&target.address);
        let direct = |name: &str| {
            path.chains.iter().find_map(|chain| {
                let caller = chain.iter().rev().nth(1)?;
                (caller.name == name).then_some(caller)
            })
        };
        let checks = direct("checks_target").expect("test caller");
        assert!(checks.test, "a #[test] caller is not a normal caller");
        assert!(direct("checks_tokio").is_some_and(|site| site.test));
        assert!(direct("checks_async_std").is_some_and(|site| site.test));
        let helper = direct("helper").expect("cfg(test) helper");
        assert!(!helper.test);
        let production = direct("production").expect("production caller");
        assert!(!production.test);
        let view = super::CallPathView::new(path, &index);
        let default_visibility = if super::remembered_show_tests(None) {
            super::TestVisibility::IncludeTests
        } else {
            super::TestVisibility::ProductionOnly
        };
        let shown = super::included_diagram(&view, default_visibility);
        assert!(
            shown
                .nodes
                .iter()
                .all(|node| node.name != "checks_target" && node.name != "checks_tokio"),
            "the default filter kept a test caller"
        );
        assert!(
            shown
                .nodes
                .iter()
                .any(|node| node.name == "production" && !node.test)
        );
        assert!(
            shown
                .nodes
                .iter()
                .any(|node| node.name == "helper" && !node.test)
        );
        assert!(
            view.diagram
                .nodes
                .iter()
                .any(|node| node.name == "checks_target" && node.test)
        );
        assert!(
            view.diagram
                .paths
                .iter()
                .flatten()
                .any(|node| node.name == "checks_target" && node.test)
        );
        let with_tests = super::included_diagram(&view, super::TestVisibility::IncludeTests);
        assert!(
            with_tests
                .nodes
                .iter()
                .any(|node| node.name == "checks_target" && node.test)
        );
    }

    #[test]
    fn fitted_diagram_borrows_when_wide_enough_and_caches_scaled_result() {
        let view = crate::ui::fixtures::shared_edge_view();
        let wide_width = view.production.width + 64.0;
        let narrow_width = (view.production.width * 0.8).max(80.0);
        let ctx = egui::Context::default();

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            // Wide enough: returns Borrowed directly without cloning or caching.
            let borrowed =
                super::fitted_diagram(ui, &view, super::TestVisibility::ProductionOnly, wide_width);
            assert!(matches!(borrowed, super::FittedDiagram::Borrowed(_)));
            assert!(std::ptr::eq(
                &raw const *borrowed,
                &raw const view.production
            ));

            // Narrow width: computes and caches an Arc<Diagram>.
            let first = super::fitted_diagram(
                ui,
                &view,
                super::TestVisibility::ProductionOnly,
                narrow_width,
            );
            let super::FittedDiagram::Owned(first_arc) = first else {
                panic!("expected scaled owned diagram");
            };
            assert!((first_arc.width - narrow_width).abs() < 1.0);

            // Second frame at the same width reuses the exact same Arc.
            let second = super::fitted_diagram(
                ui,
                &view,
                super::TestVisibility::ProductionOnly,
                narrow_width,
            );
            let super::FittedDiagram::Owned(second_arc) = second else {
                panic!("expected cached owned diagram");
            };
            assert!(std::sync::Arc::ptr_eq(&first_arc, &second_arc));

            // Changing width recomputes.
            let resized = super::fitted_diagram(
                ui,
                &view,
                super::TestVisibility::ProductionOnly,
                narrow_width - 20.0,
            );
            let super::FittedDiagram::Owned(resized_arc) = resized else {
                panic!("expected resized owned diagram");
            };
            assert!(!std::sync::Arc::ptr_eq(&first_arc, &resized_arc));

            // Toggling visibility recomputes.
            let with_tests = super::fitted_diagram(
                ui,
                &view,
                super::TestVisibility::IncludeTests,
                narrow_width - 20.0,
            );
            let super::FittedDiagram::Owned(tests_arc) = with_tests else {
                panic!("expected recomputed diagram on visibility change");
            };
            assert!(!std::sync::Arc::ptr_eq(&resized_arc, &tests_arc));

            // A fresh CallPathView gets a distinct id and recomputes.
            let view_other = crate::ui::fixtures::shared_edge_view();
            let other = super::fitted_diagram(
                ui,
                &view_other,
                super::TestVisibility::IncludeTests,
                narrow_width - 20.0,
            );
            let super::FittedDiagram::Owned(other_arc) = other else {
                panic!("expected recomputed diagram for new view");
            };
            assert!(!std::sync::Arc::ptr_eq(&tests_arc, &other_arc));
        });
        output.textures_delta.clear();
    }
}
