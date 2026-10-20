//! Call-path diagram and the list of paths under it.

use super::Center;
use super::Cmd;
use super::EdgeCursor;
use crate::graph::Diagram;
use crate::graph::PathTone;
use crate::graph::PlacedNode;
use crate::symbols::CallEdgeKind;
use crate::symbols::CallPath;
use crate::symbols::SymbolIndex;

pub(super) const PATH_ICON_NAME: &str = "path";

pub(super) fn show_call_path(
    ui: &mut egui::Ui,
    path: &CallPath,
    index: &SymbolIndex,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
    pane: super::explain::ExplainPane,
) -> Option<String> {
    let drawn = crate::graph::diagram(path, index);
    ui.label(egui::RichText::new(format!("How code reaches {}", path.target)).strong());
    ui.label(
        "Textual path from Tree-sitter. An edge is a call or a function passed by value that resolves to this symbol's address. A different function with the same name is not included. Not a typechecked call graph and not an LLM.",
    );
    if path.definitions > 1 {
        ui.label(format!(
            "{} definitions share the name {}. This graph is only the callers and callees of this one.",
            path.definitions, path.target
        ));
    }
    if path.chains.is_empty() {
        ui.label("No callers found in the scanned files.");
    }
    let path_count = drawn.paths.len();
    let fitted = crate::graph::fit_to_width(&drawn, (ui.available_width() - 12.0).max(1.0));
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
    let hovered = paint_path_list(ui, path_rect, &fitted, cmds, pane);
    let node_hover =
        paint_diagram_band(ui, graph_rect, &fitted, hovered, cmds, editor_symbol, pane);
    if path.truncated {
        ui.label("Caller scan stopped early.");
    }
    node_hover
}

pub(super) fn path_list_height(paths: usize) -> f32 {
    if paths == 0 {
        0.0
    } else {
        26.0 + (paths as f32 * 30.0).min(150.0)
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

pub(super) fn paint_path_list(
    ui: &mut egui::Ui,
    path_rect: egui::Rect,
    diagram: &Diagram,
    cmds: &mut Vec<Cmd>,
    pane: super::explain::ExplainPane,
) -> Option<usize> {
    if diagram.paths.is_empty() || path_rect.height() < 12.0 {
        return None;
    }
    let salt = super::explain::pane_salt(pane);
    let mut child = paint_in_rect(ui, (salt, "call-paths"), path_rect)?;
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
    // Both axes stay inside the reserved rect. A wide row scrolls; it does not
    // grow the parent and cover the symbol index.
    egui::ScrollArea::both()
        .id_salt((salt, "call-path-rows"))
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
                            if ui
                                .small_button("→")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Cycle through call sites")
                                .clicked()
                            {
                                cmds.push(Cmd::CycleEdge {
                                    from: from.id.clone(),
                                    to: node.id.clone(),
                                    pane,
                                });
                            }
                        }
                        let clicked = ui
                            .small_button(&node.name)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked();
                        if clicked && !node.path.is_empty() && node.line > 0 {
                            cmds.push(Cmd::OpenSymbol {
                                path: node.path.clone(),
                                line: node.line,
                                name: node.name.clone(),
                                address: node.id.clone(),
                                pane,
                            });
                        }
                    }
                });
                if row.response.contains_pointer() {
                    hovered = Some(index);
                    ui.painter().rect_stroke(
                        row.response.rect.expand(1.0),
                        4.0,
                        egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        });
    hovered
}

pub(super) fn paint_diagram_band(
    ui: &mut egui::Ui,
    band: egui::Rect,
    fitted: &Diagram,
    hover: Option<usize>,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
    pane: super::explain::ExplainPane,
) -> Option<String> {
    let salt = super::explain::pane_salt(pane);
    let mut child = paint_in_rect(ui, (salt, "call-diagram"), band)?;
    let mut node_hover = None;
    egui::ScrollArea::both()
        .id_salt((salt, "call-diagram-scroll"))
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
            let paths = &fitted.paths;
            let highlighted = crate::graph::highlighted_path_id(paths, hover);
            for edge in &fitted.edges {
                let tone =
                    crate::graph::edge_tone(&edge.from, &edge.to, highlighted.as_deref(), paths);
                let stroke = edge_stroke(tone, edge.kind);
                let screen: Vec<egui::Pos2> = edge
                    .points
                    .iter()
                    .map(|(x, y)| origin + egui::vec2(*x, *y))
                    .collect();
                let painter = ui.painter();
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
            for (index, node) in fitted.nodes.iter().enumerate() {
                let tone = crate::graph::path_tone(&node.id, highlighted.as_deref(), paths);
                if let Some(id) =
                    paint_node(ui, origin, index, node, tone, cmds, editor_symbol, pane)
                {
                    node_hover = Some(id);
                }
            }
            if let Some(pos) = ui.input(|input| input.pointer.hover_pos())
                && ui.clip_rect().contains(pos)
                && rect.contains(pos)
            {
                let on_node = fitted
                    .nodes
                    .iter()
                    .any(|node| node_screen_rect(origin, node).contains(pos));
                let on_edge = !on_node
                    && fitted.edges.iter().any(|edge| {
                        let screen: Vec<(f32, f32)> = edge
                            .points
                            .iter()
                            .map(|(x, y)| (origin.x + x, origin.y + y))
                            .collect();
                        point_near_polyline(&screen, pos.x, pos.y, 7.0)
                    });
                if on_node || on_edge {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
            if ui.input(|input| input.pointer.primary_clicked())
                && let Some(pos) = ui.input(|input| input.pointer.interact_pos())
                && rect.contains(pos)
            {
                let on_node = fitted
                    .nodes
                    .iter()
                    .any(|node| node_screen_rect(origin, node).contains(pos));
                if !on_node {
                    for edge in fitted.edges.iter().rev() {
                        let screen: Vec<(f32, f32)> = edge
                            .points
                            .iter()
                            .map(|(x, y)| (origin.x + x, origin.y + y))
                            .collect();
                        if point_near_polyline(&screen, pos.x, pos.y, 7.0) {
                            cmds.push(Cmd::CycleEdge {
                                from: edge.from.clone(),
                                to: edge.to.clone(),
                                pane,
                            });
                            break;
                        }
                    }
                }
            }
        });
    node_hover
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

/// Widget id for one drawn box.
///
/// The pane keeps the same function clickable in both explain panes. The index
/// keeps a later visit of that function clickable in one pane.
pub(super) fn call_node_widget_id(
    pane: super::explain::ExplainPane,
    index: usize,
    address: &str,
) -> egui::Id {
    egui::Id::unique((super::explain::pane_salt(pane), "call-node", index, address))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_node(
    ui: &mut egui::Ui,
    origin: egui::Pos2,
    index: usize,
    node: &PlacedNode,
    tone: PathTone,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
    pane: super::explain::ExplainPane,
) -> Option<String> {
    let rect = egui::Rect::from_min_size(
        origin + egui::vec2(node.x, node.y),
        egui::vec2(node.w, node.h),
    );
    let response = ui
        .interact(
            rect,
            call_node_widget_id(pane, index, node.id.as_str()),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let visuals = ui.visuals();
    let base_fill = if node.target {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.extreme_bg_color
    };
    let base_stroke = if node.target {
        visuals.hyperlink_color
    } else {
        visuals.widgets.inactive.fg_stroke.color
    };
    let fill = tone_color(base_fill, tone);
    let stroke_color = tone_color(base_stroke, tone);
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
    let linked = editor_symbol == Some(node.name.as_str());
    if linked || response.hovered() {
        painter.rect_stroke(
            rect,
            8.0,
            egui::Stroke::new(2.8, visuals.hyperlink_color),
            egui::StrokeKind::Outside,
        );
    }
    let name_color = tone_color(visuals.strong_text_color(), tone);
    let kind_color = tone_color(visuals.weak_text_color(), tone);
    let inner = (rect.width() - 16.0).max(8.0);
    paint_fitted_label(
        ui,
        rect.center().x,
        rect.top() + 8.0,
        inner,
        &node.name,
        egui::FontId::proportional(13.0),
        name_color,
    );
    paint_fitted_label(
        ui,
        rect.center().x,
        rect.bottom() - 22.0,
        inner,
        &node.kind,
        egui::FontId::proportional(11.0),
        kind_color,
    );
    if response.clicked() && !node.path.is_empty() && node.line > 0 {
        cmds.push(Cmd::OpenSymbol {
            path: node.path.clone(),
            line: node.line,
            name: node.name.clone(),
            address: node.id.clone(),
            pane,
        });
    }
    response.hovered().then(|| node.id.clone())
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

pub(super) fn tone_color(color: egui::Color32, tone: PathTone) -> egui::Color32 {
    match tone {
        PathTone::Normal => color,
        PathTone::Bright => {
            let lift = |channel: u8| ((u16::from(channel) * 2 + 255) / 3) as u8;
            egui::Color32::from_rgb(lift(color.r()), lift(color.g()), lift(color.b()))
        }
        PathTone::Dim => egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
    }
}

/// Every row uses the Phosphor path icon. `row` does not change the glyph.
pub(super) fn path_icon(_row: usize) -> Option<(char, egui::FontId)> {
    super::app::phosphor_icon(PATH_ICON_NAME)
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

pub(super) fn point_near_polyline(points: &[(f32, f32)], x: f32, y: f32, pad: f32) -> bool {
    points
        .windows(2)
        .any(|pair| dist_to_segment(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1) <= pad)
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

fn path_for_symbol(index: &crate::symbols::SymbolIndex, name: &str, address: &str) -> CallPath {
    let by_name = index.textual_call_path(name);
    if by_name.address == address {
        by_name
    } else {
        index.call_path_for(address)
    }
}

impl super::ReviewApp {
    pub(super) fn cycle_edge(&mut self, from: &str, to: &str, pane: super::explain::ExplainPane) {
        let sites = self
            .session
            .as_ref()
            .filter(|session| session.index_ready)
            .map(|session| crate::symbols::sites_for_edge(&session.index, from, to))
            .unwrap_or_default();
        let cursor = match pane {
            super::explain::ExplainPane::Current => &mut self.edge_cursor,
            super::explain::ExplainPane::Before => &mut self.before_edge,
        };
        let Some(site) = advance_edge(cursor, from, to, &sites) else {
            return;
        };
        let site = site.clone();
        let from_diff = self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
        let span = (site.start_col, site.end_col);
        let dest = self.jumped_view(&site.path, site.line, &site.callee, from_diff);
        self.navigate(dest, false);
        self.jump_span = Some(span);
    }

    pub(super) fn store_call_path(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        explain: Option<super::explain::ExplainPane>,
    ) {
        let outcome = self.session.as_ref().map(|session| {
            if !session.index_ready {
                return Err("The index is still running.".to_owned());
            }
            let from_file = if file.is_empty() {
                open_path(session)
            } else {
                file.to_owned()
            };
            let at = line.or(session.highlight_line);
            if let Some(line) = at
                && let Some(pinned) = session.index.pin(name, &from_file, line)
                && pinned.best.kind == "function"
            {
                let symbol = pinned.best.clone();
                return Ok((
                    path_for_symbol(&session.index, &symbol.name, &symbol.address),
                    Some(symbol),
                ));
            }
            let resolved = session.index.resolve_at(name, &from_file, at);
            match resolved {
                Some(resolved) if resolved.unique && resolved.best.kind == "function" => {
                    let symbol = resolved.best.clone();
                    Ok((
                        path_for_symbol(&session.index, &symbol.name, &symbol.address),
                        Some(symbol),
                    ))
                }
                Some(resolved) if !resolved.unique => {
                    Err("Several symbols share that name.".to_owned())
                }
                _ => Err("No function resolved for that name.".to_owned()),
            }
        });
        match outcome {
            Some(Ok((path, visit))) => {
                if let Some(symbol) = visit {
                    let from_diff = self
                        .session
                        .as_ref()
                        .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                    let mut dest =
                        self.jumped_view(&symbol.path, symbol.start_line, &symbol.name, from_diff);
                    if symbol.address.starts_with("reviewable://") {
                        dest.address = symbol.address;
                    }
                    // Record the function before a later explain click replaces the view.
                    self.remember_visit(dest);
                }
                let pane = explain.unwrap_or(super::explain::ExplainPane::Current);
                if let Some(session) = &mut self.session {
                    super::explain::place_call_path(&mut session.explain, pane, path);
                }
                self.explain_open = true;
                self.error = None;
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
    }
}

fn open_path(session: &super::Session) -> String {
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
        match super::super::tabs::jump_load(true, "src/ui.rs", 40, "show_cursor") {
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
        let current =
            super::call_node_widget_id(super::super::explain::ExplainPane::Current, 0, node);
        let before =
            super::call_node_widget_id(super::super::explain::ExplainPane::Before, 0, node);
        assert_ne!(current, before);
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
    fn call_path_keeps_the_function_when_explain_moves_on() {
        let root = std::env::temp_dir().join(format!(
            "reviewable-call-path-history-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = TempDir(root.clone());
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
        app.session = Some(super::super::Session {
            root,
            branches: Vec::new(),
            default_branch: String::new(),
            review_branch: String::new(),
            base_branch: String::new(),
            review_oid: String::new(),
            base_oid: String::new(),
            three_dot: false,
            compare_note: String::new(),
            changes: Vec::new(),
            tree: crate::git::TreeNode {
                name: String::new(),
                rel: String::new(),
                is_dir: true,
                children: Vec::new(),
            },
            tree_truncated: false,
            index,
            index_ready: true,
            center: super::super::Center::File {
                path: target.path.clone(),
                lines: source.lines().map(str::to_owned).collect(),
                truncated: false,
            },
            explain: super::super::explain::ExplainPanes::default(),
            highlights: None,
            highlight_line: Some(target.start_line),
            scroll_line: None,
            scroll_row: None,
            scroll_name: String::new(),
            land_name: String::new(),
        });

        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            explain: None,
        });
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
        let stacked = app.tabs.earlier().len();
        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            explain: None,
        });
        assert_eq!(app.tabs.earlier().len(), stacked);
        assert_eq!(app.tabs.active().view.name, "target");

        app.apply(super::super::Cmd::OpenSymbol {
            path: caller.path.clone(),
            line: caller.start_line,
            name: caller.name.clone(),
            address: caller.address.clone(),
            pane: super::super::explain::ExplainPane::Current,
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
        let activation = crate::shell::symbol_activation(false, true, false, true);
        assert_eq!(activation, crate::shell::SymbolActivation::LocalJump);
        let opens_here = activation == crate::shell::SymbolActivation::LocalJump
            && super::super::text_view::pointer_wants_jump(true, false);
        let new_tab = activation == crate::shell::SymbolActivation::NewTab;
        assert!(opens_here);
        assert!(!new_tab);

        let root = std::env::temp_dir().join(format!(
            "reviewable-symbol-click-history-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = TempDir(root.clone());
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
        let call_line = source
            .lines()
            .position(|line| line.contains("target();"))
            .expect("call site") as u32
            + 1;
        let mut app = super::super::ReviewApp::new(None);
        app.session = Some(super::super::Session {
            root,
            branches: Vec::new(),
            default_branch: String::new(),
            review_branch: String::new(),
            base_branch: String::new(),
            review_oid: String::new(),
            base_oid: String::new(),
            three_dot: false,
            compare_note: String::new(),
            changes: Vec::new(),
            tree: crate::git::TreeNode {
                name: String::new(),
                rel: String::new(),
                is_dir: true,
                children: Vec::new(),
            },
            tree_truncated: false,
            index,
            index_ready: true,
            center: super::super::Center::File {
                path: caller.path.clone(),
                lines: source.lines().map(str::to_owned).collect(),
                truncated: false,
            },
            explain: super::super::explain::ExplainPanes::default(),
            highlights: None,
            highlight_line: Some(caller.start_line),
            scroll_line: None,
            scroll_row: None,
            scroll_name: String::new(),
            land_name: caller.name.clone(),
        });

        let open_target = || super::super::Cmd::Goto {
            name: target.name.clone(),
            file: caller.path.clone(),
            line: Some(call_line),
            column: None,
            from_diff: false,
            new_tab,
            role: crate::symbols::NameRole::Method,
            explain: None,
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
            address: other.address.clone(),
            pane: super::super::explain::ExplainPane::Current,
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

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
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
        assert_eq!(first.id, address);
        assert_eq!(second.id, address);
        assert_eq!(first.path, second.path);
        assert!(first.line > 0 && second.line > 0);
        assert_ne!(
            super::call_node_widget_id(
                super::super::explain::ExplainPane::Current,
                visits[0],
                &first.id,
            ),
            super::call_node_widget_id(
                super::super::explain::ExplainPane::Current,
                visits[1],
                &second.id,
            )
        );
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
        }
    }

    fn open_action(cmds: &[super::Cmd]) -> Option<(String, u32, String, String)> {
        cmds.iter().find_map(|cmd| match cmd {
            super::Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane: _,
            } => Some((path.clone(), *line, name.clone(), address.clone())),
            _ => None,
        })
    }

    fn activate(
        ctx: &egui::Context,
        nodes: &[crate::graph::PlacedNode],
        pos: egui::Pos2,
    ) -> Vec<super::Cmd> {
        let screen = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 700.0),
        ));
        let show = |events: Vec<egui::Event>, cmds: &mut Vec<super::Cmd>| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: screen,
                    events,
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
                            super::super::explain::ExplainPane::Current,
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
}
