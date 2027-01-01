//! Interactive file map. The scene is derived solely
//! from the selected, test-filtered caller walk and its indexed excerpts.
use super::camera::{self, Camera, Layout, Plane, WIDTH, port_y};
use super::paint::Canvas;
use super::route::{self, Action, Pin, Routes, Start};
use super::scene::{DEFAULT_DEPTH, Link, Port, Scene};
use super::{CallPathEvent, CallPathProps, CallPathReport, TestVisibility};
use crate::symbols::CallEdgeKind;
use crate::ui::kit;
use egui::{CursorIcon, Pos2, Ui, Vec2, vec2};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Copy, Default)]
struct State {
    revision: u64,
    camera: Option<Camera>,
    destination: Option<Camera>,
    pin: Option<Pin>,
    clicked_call: Option<usize>,
    menu_port: Option<Port>,
    playback: super::motion::Playback,
}

impl State {
    fn pin_route(&mut self, seed: Start, routes: &Routes) -> usize {
        // A double-click starts with a single click. Re-selecting the
        // same call should keep the route the user is inspecting.
        let mut pin = self
            .pin
            .filter(|p| p.start == seed)
            .unwrap_or_else(|| Pin::new(seed));
        routes.select(&mut pin);
        self.pin = Some(pin);
        pin.choice
    }

    fn double_click(&mut self, marker: Option<usize>, curve: Option<usize>) -> Option<usize> {
        // A first click can put a new badge over the curve. A displaced
        // badge can also overlap a different curve. Keep the first hit.
        self.clicked_call
            .take()
            .filter(|&slot| Some(slot) == marker || Some(slot) == curve)
    }

    fn navigate(&mut self, destination: Camera) {
        self.destination = Some(destination);
    }

    fn update(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        fit: Camera,
        factor: f32,
        planes: &[Plane],
    ) -> Camera {
        let mut camera = self.camera.unwrap_or(fit);
        let drag = response.drag_delta();
        let origin = response.rect.center();
        let hover = response.hover_pos();
        let wheel = if hover.is_some() {
            ui.input_mut(|i| {
                let delta = std::mem::take(&mut i.smooth_scroll_delta);
                (delta.y * 0.004).exp() * i.zoom_delta()
            })
        } else {
            1.
        };
        if drag != Vec2::ZERO || (wheel * factor - 1.).abs() > f32::EPSILON {
            self.destination = None;
            camera.center -= drag * camera.inverse_scale();
            camera.zoom_at(hover.unwrap_or(origin) - origin, wheel * factor, planes);
            self.camera = Some(camera);
        }
        if let Some(dest) = self.destination {
            let t = ui.input(|i| 1. - (-16. * i.stable_dt).exp());
            camera.center += (dest.center - camera.center) * t;
            camera.zoom += (dest.zoom - camera.zoom) * t;
            if camera.center.distance(dest.center) < 0.4 && (camera.zoom - dest.zoom).abs() < 0.002
            {
                camera = dest;
                self.destination = None;
            }
            self.camera = Some(camera);
            ui.ctx().request_repaint();
        }
        camera
    }
}

struct Geometry {
    rects: Vec<egui::Rect>,
    curves: Vec<Vec<Pos2>>,
}

#[derive(Clone, Default)]
struct Branches {
    expanded: BTreeSet<String>,
    geometry: Option<Arc<Geometry>>,
    routes: Option<(Start, Arc<Routes>)>,
    cached: Option<Arc<(Scene, Vec<usize>)>>,
    revision: u64,
}

impl Branches {
    fn routes(&mut self, scene: &Scene, seed: Option<Start>) -> Arc<Routes> {
        let Some(seed) = seed else {
            return Arc::default();
        };
        if let Some((previous, routes)) = &self.routes
            && *previous == seed
        {
            return Arc::clone(routes);
        }
        let routes = Arc::new(Routes::find(scene, seed));
        self.routes = Some((seed, Arc::clone(&routes)));
        routes
    }
}

// egui keeps temporary data for the lifetime of the context. Reuse the
// widget's slots and drop projections when their source view changes.
fn reset_replaced_view(ui: &Ui, key: egui::Id, view: u64, generation: u64) {
    ui.data_mut(|d| {
        let previous = d.get_temp::<(u64, u64)>(key);
        if previous == Some((view, generation)) {
            return;
        }
        let refresh = previous.is_some_and(|(id, _)| id == view);
        d.insert_temp(key, (view, generation));
        if !refresh {
            d.remove::<usize>(key);
            d.remove::<Layout>(key.with("layout"));
        }
        d.remove::<super::motion::Motion>(key.with("motion"));
        // Picks, routes and geometry refer to the previous scene's slot
        // numbers. Only file paths and camera coordinates survive a refresh.
        for layer in 0..=super::scene::MAX_DEPTH {
            let branch = key.with(("branches", layer));
            if refresh && let Some(old) = d.get_temp::<Branches>(branch) {
                d.insert_temp(
                    branch,
                    Branches {
                        expanded: old.expanded,
                        ..Default::default()
                    },
                );
            } else {
                d.remove::<Branches>(branch);
            }
            for layout in [Layout::Layered, Layout::Radial] {
                let slot = key.with((layer, layout));
                if refresh && let Some(old) = d.get_temp::<State>(slot) {
                    d.insert_temp(
                        slot,
                        State {
                            camera: old.camera,
                            ..Default::default()
                        },
                    );
                } else {
                    d.remove::<State>(slot);
                }
            }
        }
    });
}

fn controls(ui: &mut Ui, key: egui::Id, max: usize) -> (usize, Layout, f32, bool) {
    let mode_key = key.with("layout");
    let mut layout = ui
        .data(|d| d.get_temp::<Layout>(mode_key))
        .unwrap_or_default();
    let mut layers = ui
        .data(|d| d.get_temp::<usize>(key))
        .unwrap_or(DEFAULT_DEPTH)
        .min(max);
    let mut factor = 1.;
    let mut reset = false;
    ui.horizontal_wrapped(|ui| {
        if let Some(next) = kit::choice::group(
            ui,
            layout,
            &[(Layout::Layered, "Layered"), (Layout::Radial, "Radial")],
        ) {
            layout = next;
            ui.data_mut(|d| d.insert_temp(mode_key, next));
        }
        ui.separator();
        ui.label("Layers");
        let previous = layers;
        egui::ComboBox::from_id_salt(key.with("layers"))
            .width(80.)
            .selected_text(format!("{layers} of {max}"))
            .show_ui(ui, |ui| {
                for n in 1..=max {
                    ui.selectable_value(&mut layers, n, n.to_string());
                }
            });
        if layers != previous {
            ui.data_mut(|d| d.insert_temp(key, layers));
        }
        ui.separator();
        if kit::icon_button(ui, "minus", "Zoom out").clicked() {
            factor = 0.75;
        }
        if kit::icon_button(ui, "plus", "Zoom in").clicked() {
            factor = 1.33;
        }
        reset = kit::icon_button(ui, "frame-corners", "Fit all files").clicked();
    });
    (layers, layout, factor, reset)
}

#[expect(
    clippy::too_many_lines,
    reason = "Input, painting and navigation share one interpolated projection for the frame"
)]
pub(in crate::ui) fn show(
    ui: &mut Ui,
    props: &CallPathProps<'_>,
    visibility: TestVisibility,
) -> CallPathReport {
    let view = props.view;
    let key = ui.make_persistent_id(("file-map", visibility == TestVisibility::IncludeTests));
    reset_replaced_view(ui, key, view.id, view.generation);
    let full = view.scene(visibility);
    let target = full.panels.iter().flat_map(|p| &p.nodes).find(|n| n.target);
    let mut focus_target = false;
    if let Some(n) = target {
        ui.horizontal(|ui| {
            focus_target = kit::icon_button(ui, "target", "Focus target").clicked();
            let ink = super::paint::accent(ui, 0);
            ui.strong(egui::RichText::new("Target").color(ink));
            let name = format!("{}()", n.name);
            ui.monospace(egui::RichText::new(name).color(ink));
            ui.add(egui::Label::new(format!("{} · {}", n.path, n.line)).truncate())
                .on_hover_text(&n.path);
        });
    }
    let max = full.links.iter().map(|l| l.depth).max().unwrap_or(1);
    let (layers, layout, factor, reset) = controls(ui, key, max);
    let branch_id = key.with(("branches", layers));
    let mut branches = ui
        .data(|d| d.get_temp::<Branches>(branch_id))
        .unwrap_or_default();
    let slot_id = key.with((layers, layout));
    let revision = branches.revision;
    let id = slot_id.with(revision);
    let mut state = ui
        .data(|d| d.get_temp::<State>(slot_id))
        .filter(|state| state.revision == revision)
        .unwrap_or_default();
    if reset {
        state = State::default();
    }
    state.revision = revision;
    let projection = Arc::clone(
        branches
            .cached
            .get_or_insert_with(|| Arc::new(full.visible(layers, &branches.expanded))),
    );
    let (scene, counts) = projection.as_ref();
    let size = ui.available_size();
    let size = vec2(
        size.x.max(1.),
        (size.y.min(ui.clip_rect().height()) - 90.).max(60.),
    );
    let planes = layout.arrange(scene, size);
    if focus_target
        && let Some(plane) = planes.first()
        && let Some(n) = target
    {
        state.pin = None;
        state.navigate(Camera::focus(
            *plane,
            port_y(
                &scene.panels[0],
                Port {
                    panel: 0,
                    node: 0,
                    line: n.line,
                },
            ),
            size.x,
        ));
    }
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let camera = state.update(ui, &response, Camera::fit(&planes, size), factor, &planes);
    let rects: Vec<_> = planes
        .iter()
        .map(|&plane| camera.project(plane, rect.center()))
        .collect();
    let motion = super::motion::Frame::new(ui, key, id, &projection, rects);
    let rects = &motion.rects;
    let mut canvas = Canvas {
        ui,
        painter: ui.painter_at(rect),
        scene,
        rects,
        trace: BTreeSet::new(),
        selected: None,
        through: None,
        starts: BTreeSet::new(),
        editor: props.editor_symbol,
    };
    canvas
        .painter
        .rect_filled(rect, 6., ui.visuals().extreme_bg_color);
    motion.departing(&canvas, &projection);
    let pointer = response.hover_pos();
    // Hit-test the exact geometry we paint, even while highlighting a call.
    // Playback does not change geometry. Reuse the detours until a
    // file moves, or expansion replaces the visible scene.
    if branches
        .geometry
        .as_ref()
        .is_some_and(|g| g.rects != *rects)
    {
        branches.geometry = None;
    }
    let mut curves = branches
        .geometry
        .get_or_insert_with(|| {
            Arc::new(Geometry {
                rects: rects.clone(),
                curves: scene.links.iter().map(|link| canvas.curve(link)).collect(),
            })
        })
        .curves
        .clone();
    let badge = pointer.and_then(|p| {
        rects.iter().enumerate().position(|(i, &r)| {
            (counts[i] > 0 || branches.expanded.contains(&scene.panels[i].path))
                && super::paint::badge(r).contains(p)
        })
    });
    let curve = pointer
        .filter(|&p| badge.is_none() && !rects.iter().any(|r| r.shrink(3.).contains(p)))
        .and_then(|p| nearest(&curves, p, 7.));
    let file = pointer.and_then(|p| rects.iter().position(|r| r.contains(p)));
    let hovered_node = file
        .zip(pointer)
        .and_then(|(i, p)| canvas.function_at(i, p));
    let call_row = file.and_then(|slot| {
        let pos = pointer?;
        let rect = rects[slot];
        // Only readable source rows are interactive. Keep definition clicks
        // and the compact file preview's zoom gesture intact.
        if curve.is_some()
            || hovered_node.is_some()
            || rect.width() / WIDTH < 0.72
            || !camera::body(rect).contains(pos)
        {
            return None;
        }
        let line = source_row(
            &scene.panels[slot],
            camera::source_y(rect, &scene.panels[slot], pos.y),
        )?
        .number;
        let mut calls = scene
            .links
            .iter()
            .enumerate()
            .filter(|(_, link)| link.from.panel == slot && link.from.line == line);
        let (slot, _) = calls.next()?;
        // A shared line cannot identify which outgoing call to open.
        calls.next().is_none().then_some(slot)
    });
    let hovered = curve.or(call_row);
    let hovered_port = hovered_node.and_then(|n| {
        let panel = file?;
        let node = scene.panels[panel]
            .nodes
            .iter()
            .position(|other| other.id == n.id)?;
        Some(Port {
            panel,
            node,
            line: n.line,
        })
    });
    if response.secondary_clicked() {
        state.menu_port = hovered_port;
    }
    let mut action = state
        .menu_port
        .map_or(Action::None, |port| route::menu(&response, port, scene));
    if !response.context_menu_opened() {
        state.menu_port = None;
    }
    let start = hovered.map(Start::Edge).or_else(|| {
        hovered_port
            .filter(|&port| !scene.node(port).target)
            .map(|port| Start::Function(port.panel, port.node))
    });
    let mut routes = branches.routes(scene, state.pin.map(|pin| pin.start).or(start));
    let mut numbers = route::Markers::place(
        &canvas,
        routes.path(state.pin.map_or(0, |pin| pin.choice)),
        &curves,
    );
    let marker = state
        .pin
        .and_then(|_| pointer.and_then(|pos| numbers.hit(pos)));
    let numbered = marker.map(|step| routes.path(state.pin.map_or(0, |pin| pin.choice))[step]);
    let zoom = if response.double_clicked() && badge.is_none() {
        state.double_click(numbered, hovered)
    } else {
        if response.clicked() {
            state.clicked_call = numbered.or(hovered);
        }
        None
    };
    if response.clicked() && badge.is_none() && zoom.is_none() {
        if let (Some(pin), Some(step)) = (&mut state.pin, marker) {
            pin.select_hop(step);
            response.request_focus();
        } else if let Some(seed) = start {
            if let Some(slot) = call_row {
                action = Action::Open(scene.links[slot]);
            }
            response.request_focus();
            routes = branches.routes(scene, start);
            let choice = state.pin_route(seed, &routes);
            numbers = route::Markers::place(&canvas, routes.path(choice), &curves);
        }
    }
    let path = routes.path(state.pin.map_or(0, |pin| pin.choice));
    if path.is_empty()
        || state
            .pin
            .as_mut()
            .is_some_and(|pin| route::keys(ui, response.id, pin, path.len()))
    {
        state.pin = None;
    }
    let definition = state.pin.and_then(|pin| pin.definition);
    let active = state
        .pin
        .filter(|pin| pin.definition.is_none())
        .map(|pin| pin.hop);
    canvas.selected = active.and_then(|i| path.get(i).copied()).or(hovered);
    canvas.through = routes.through;
    canvas.trace.extend(&routes.matching);
    canvas.starts.extend(&routes.starts);
    canvas.trace.extend(path.iter().copied());
    let call_hint = if call_row.is_some() {
        "Click to open next call site"
    } else {
        "Click to pin this route"
    };
    let map_id = response.id;
    let follow = zoom.map(|slot| {
        let points = &curves[slot];
        let link = &scene.links[slot];
        let at = pointer.unwrap_or_default();
        if points
            .last()
            .is_some_and(|end| end.distance(at) < points[0].distance(at))
        {
            link.from
        } else {
            link.to
        }
    });
    if let Some(other) = follow {
        state.navigate(focus(scene, &planes, other, size.x));
    }
    let base = canvas.painter.clone();

    canvas.painter.multiply_opacity(motion.link_opacity);
    let route = (definition.is_none() && !path.is_empty() && ui.style().animation_time > 0.)
        .then(|| id.with((path, state.pin.is_some())));
    let hop = state.playback.sample(route, path, ui.input(|i| i.time));
    let highlight = if let Some(port) = definition {
        let strength = kit::interaction(
            ui,
            id.with(("definition", port.panel, port.node)),
            kit::Toggle::On,
        );
        Some(super::paint::FunctionHighlight::new(scene, port, strength))
    } else {
        hop.map(|(slot, t)| super::paint::FunctionHighlight::playing(scene, slot, t))
    };
    let pulse = hop.and_then(|(slot, t)| super::motion::along(&curves[slot], t));
    if route.is_some() {
        ui.ctx().request_repaint();
    }
    // Keep the highlighted stroke visible even along shared segments.
    for (slot, points) in curves.iter_mut().enumerate() {
        if Some(slot) != canvas.selected {
            canvas.link(slot, std::mem::take(points));
        }
    }
    if let Some(slot) = canvas.selected {
        canvas.link(slot, std::mem::take(&mut curves[slot]));
    }
    if let Some(pos) = pulse {
        let ink = super::paint::through_color(ui);
        canvas
            .painter
            .circle_filled(pos, 10., ink.gamma_multiply(0.32));
        canvas
            .painter
            .circle_filled(pos, 6., ui.visuals().extreme_bg_color);
        canvas.painter.circle_filled(pos, 4.5, ink);
    }
    for slot in (0..rects.len()).rev() {
        canvas.painter = base.clone();
        canvas.painter.multiply_opacity(motion.opacity[slot]);
        canvas.panel(
            slot,
            file,
            highlight.as_ref().filter(|c| c.port.panel == slot),
        );
    }
    for (slot, &count) in counts.iter().enumerate() {
        canvas.painter = base.clone();
        canvas.painter.multiply_opacity(motion.opacity[slot]);
        canvas.badges(slot, count, &branches.expanded);
    }
    canvas.painter = base;
    let fade = ui
        .ctx()
        .animate_bool(key.with("hop-numbers"), !path.is_empty());
    canvas.painter.multiply_opacity(fade);
    numbers.paint(&canvas, active, path);
    let mut report = CallPathReport::default();
    if let Some(slot) = badge {
        let path = &scene.panels[slot].path;
        let open = branches.expanded.contains(path);
        if response.clicked() {
            if open {
                branches.expanded.remove(path);
            } else {
                branches.expanded.insert(path.clone());
            }
            branches.cached = None;
            branches.geometry = None;
            branches.routes = None;
            branches.revision += 1;
            ui.ctx().request_repaint();
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(if open {
                format!("Collapse callers of {path}")
            } else {
                format!("Expand {} callers of {path}", counts[slot])
            });
    } else if let Some(step) = marker {
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}\nClick to focus this step · Double-click to zoom",
                description(scene, &scene.links[path[step]])
            ));
    } else if let Some(slot) = hovered {
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text_at_pointer(format!(
                "{}\n{call_hint} · Double-click to zoom",
                description(scene, &scene.links[slot])
            ));
    } else if let Some(slot) = file {
        if matches!(start, Some(Start::Function(..)))
            && !path.is_empty()
            && rects[slot].width() / WIDTH < 0.72
            && !response.double_clicked()
        {
            report.node_hover = canvas
                .function_at(slot, response.hover_pos().unwrap_or_default())
                .map(|node| node.id.clone());
            response.on_hover_cursor(CursorIcon::PointingHand);
        } else {
            report = inspect_file(&canvas, slot, planes[slot], response, &mut state);
        }
    } else if response.clicked() {
        state.pin = None;
    } else {
        response.on_hover_and_drag_cursor(CursorIcon::Grab);
    }
    if state.destination.is_some() {
        ui.ctx().request_repaint();
    }
    if let Some(pin) = &mut state.pin {
        let strip = route::strip(ui, scene, &routes, pin, key.with("strip"));
        if !matches!(strip, Action::None) {
            action = strip;
        }
    } else if !path.is_empty() {
        routes.hint(ui, scene, call_hint);
    } else {
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Click a curve to pin its route · Double-click to zoom · Scroll to zoom · Drag to pan",
                )
                .weak(),
            )
            .truncate(),
        );
    }
    match action {
        Action::Clear => state.pin = None,
        Action::Focus(mut port) => {
            port.line = scene.node(port).line;
            state.navigate(focus(scene, &planes, port, size.x));
        }
        Action::Definition(port) => report.events.push(open_definition(scene.node(port))),
        Action::Retarget(port) => report
            .events
            .push(CallPathEvent::Retarget(scene.node(port).id.clone())),
        Action::Open(link) => report.events.push(CallPathEvent::CycleEdge {
            from: scene.node(link.from).id.clone(),
            to: scene.node(link.to).id.clone(),
        }),
        Action::Select => ui.memory_mut(|m| m.request_focus(map_id)),
        Action::None => {}
    }
    if !matches!(action, Action::None) {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| {
        d.insert_temp(slot_id, state);
        d.insert_temp(branch_id, branches);
    });
    report
}

fn open_definition(node: &crate::graph::CallNode) -> CallPathEvent {
    CallPathEvent::Open {
        path: node.path.clone(),
        line: node.line,
        name: node.name.clone(),
        address: node.id.clone(),
    }
}

fn source_row(panel: &super::scene::Panel, local: f32) -> Option<&super::scene::Row> {
    panel
        .rows
        .iter()
        .enumerate()
        .find(|(i, _)| (camera::row_y(*i) - local).abs() <= camera::LINE / 2.)
        .map(|(_, row)| row)
}

fn inspect_file(
    canvas: &Canvas<'_>,
    slot: usize,
    plane: Plane,
    response: egui::Response,
    state: &mut State,
) -> CallPathReport {
    let mut report = CallPathReport::default();
    let panel = &canvas.scene.panels[slot];
    let rect = canvas.rects[slot];
    let scale = rect.width() / WIDTH;
    let local = camera::source_y(rect, panel, response.hover_pos().unwrap_or_default().y);
    let row = source_row(panel, local);
    let node = canvas.function_at(slot, response.hover_pos().unwrap_or_default());
    report.node_hover = node.map(|n| n.id.clone());
    let open = node.filter(|n| scale >= 0.72 && !n.path.is_empty() && n.line > 0);
    if response.clicked() {
        if let Some(node) = open {
            report.events.push(open_definition(node));
        } else {
            let line = node.map_or(local, |n| {
                port_y(
                    panel,
                    Port {
                        panel: slot,
                        node: 0,
                        line: n.line,
                    },
                )
            });
            state.navigate(Camera::focus(plane, line, response.rect.width()));
        }
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui_at_pointer(|ui| {
            ui.label(&panel.path);
            if let Some(n) = node {
                ui.monospace(format!("{}() · line {}", n.name, n.line));
            }
            if let Some(row) = row.filter(|row| row.text.len() > 58) {
                ui.monospace(&row.text);
            }
            if let Some(node) = open {
                ui.label(format!("Open {} in editor", node.name));
            }
        });
    report
}

fn focus(scene: &Scene, planes: &[Plane], port: Port, width: f32) -> Camera {
    Camera::focus(
        planes[port.panel],
        port_y(&scene.panels[port.panel], port),
        width,
    )
}

fn nearest(curves: &[Vec<Pos2>], p: Pos2, radius: f32) -> Option<usize> {
    curves
        .iter()
        .enumerate()
        .flat_map(|(slot, curve)| {
            curve.windows(2).map(move |pair| {
                let [a, b] = [pair[0], pair[1]];
                (slot, super::dist_to_segment(p.x, p.y, a.x, a.y, b.x, b.y))
            })
        })
        .filter(|(_, d)| *d < radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(slot, _)| slot)
}

fn description(scene: &Scene, link: &Link) -> String {
    let verb = match link.kind {
        CallEdgeKind::Direct => "calls",
        CallEdgeKind::Value => "passes",
    };
    let from = scene.node(link.from);
    let to = scene.node(link.to);
    format!(
        "{} {verb} {}\n{}:{} → {}:{}",
        from.name, to.name, from.path, link.from.line, to.path, link.to.line
    )
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn sequence_story(ui: &mut Ui, view: &super::CallPathView) {
    let scene = &view.production_maps;
    let Some(link) = scene
        .links
        .iter()
        .find(|l| scene.node(l.from).name == "on_submit")
    else {
        return;
    };
    let id = ui.make_persistent_id("sequence");
    let mut pin = ui
        .data(|d| d.get_temp::<Pin>(id))
        .unwrap_or_else(|| Pin::new(Start::Function(link.from.panel, link.from.node)));
    let routes = Routes::find(scene, pin.start);
    if routes.path(pin.choice).is_empty() {
        return;
    }
    let action = route::strip(ui, scene, &routes, &mut pin, id);
    match action {
        Action::Clear => pin = Pin::new(pin.start),
        Action::Open(link) => {
            ui.label(description(scene, &link));
        }
        Action::Definition(port) | Action::Retarget(port) | Action::Focus(port) => {
            ui.label(&scene.node(port).path);
        }
        _ => {}
    }
    ui.data_mut(|d| d.insert_temp(id, pin));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_picker_opens_at_six_and_honors_a_deeper_selection() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let key = ui.make_persistent_id("deep");
            assert_eq!(controls(ui, key, 20).0, 6);
            ui.data_mut(|d| d.insert_temp(key, 17_usize));
        })
        .drop_without_applying_deltas();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let key = ui.make_persistent_id("deep");
            assert_eq!(controls(ui, key, 20).0, 17);
            assert_eq!(controls(ui, key.with("short"), 3).0, 3);
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn route_buttons_highlight_only_the_opened_definition_without_animation() {
        use egui::{Event, Shape};
        let ctx = egui::Context::default();
        let view = crate::ui::fixtures::shared_edge_view();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let frame = |events| {
            let mut report = CallPathReport::default();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    report = show(
                        ui,
                        &CallPathProps {
                            view: &view,
                            editor_symbol: None,
                        },
                        TestVisibility::ProductionOnly,
                    );
                },
            );
            let mut labels = std::collections::BTreeMap::new();
            let mut highlighted = Vec::new();
            for s in &output.shapes {
                let Shape::Text(text) = &s.shape else {
                    continue;
                };
                let label = text.galley.text();
                let center = text.visual_bounding_rect().center();
                labels.insert(label.to_owned(), center);
                if ["main", "helper", "target"].contains(&label) && output.shapes.iter().any(|band| {
                    matches!(&band.shape, Shape::Rect(r) if r.fill.r() > r.fill.b() && r.rect.contains(center))
                }) {
                    highlighted.push(label.to_owned());
                }
            }
            output.drop_without_applying_deltas();
            (labels, highlighted, report.events)
        };
        let click = |label: &str| {
            let labels = frame(vec![]).0;
            let pos = *labels
                .get(label)
                .unwrap_or_else(|| panic!("missing {label} in {labels:?}"));
            let button = |pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(true)]);
            let events = frame(vec![button(false)]).2;
            let highlighted = frame(vec![Event::PointerGone]).1;
            (events, highlighted)
        };
        click("main"); // Pin the route in the map.
        let (events, _) = click("2");
        assert!(events.is_empty(), "marker opened a call site: {events:?}");
        assert!(frame(vec![]).0.contains_key("Hop 2 of 2"));
        for name in ["main", "helper", "target"] {
            let (events, highlighted) = click(&format!("lib.rs\n{name}"));
            assert!(
                matches!(events.as_slice(), [CallPathEvent::Open { name: opened, .. }] if opened == name)
            );
            assert_eq!(highlighted, [name]);
        }
        let (events, highlighted) = click("→");
        assert!(matches!(
            events.as_slice(),
            [CallPathEvent::CycleEdge { .. }]
        ));
        assert!(
            highlighted.is_empty(),
            "arrow left a definition selected: {highlighted:?}"
        );
    }

    #[test]
    fn clicking_a_shared_call_again_keeps_the_inspected_caller() {
        let view = crate::ui::fixtures::shared_edge_view();
        let scene = &view.production_maps;
        let shared = scene
            .links
            .iter()
            .position(|link| scene.node(link.from).name == "helper")
            .unwrap();
        let seed = Start::Edge(shared);
        let routes = Routes::find(scene, seed);
        let mut state = State::default();
        state.pin_route(seed, &routes);
        state.pin.as_mut().unwrap().choice = 1;
        let choice = state.pin_route(seed, &routes);
        let path = routes.path(choice);
        assert_eq!(scene.node(scene.links[path[0]].from).name, "other");
        assert_eq!(path[state.pin.unwrap().hop], shared);
    }

    #[test]
    fn a_displaced_number_follows_its_own_call_even_over_another_curve() {
        let clicked = || State {
            clicked_call: Some(3),
            ..State::default()
        };
        assert_eq!(clicked().double_click(Some(3), None), Some(3));
        assert_eq!(clicked().double_click(Some(3), Some(5)), Some(3));
        assert_eq!(clicked().double_click(Some(5), Some(3)), Some(3));
        assert_eq!(clicked().double_click(Some(5), None), None);
    }

    #[test]
    fn refreshed_map_discards_old_links_but_preserves_layout() {
        let ctx = egui::Context::default();
        let mut view = crate::ui::fixtures::call_path_view("run", &[&["caller"]]);
        let id = view.id;
        for count in [1, 0, 1] {
            let callers: &[&[&str]] = if count == 1 { &[&["caller"]] } else { &[] };
            view = crate::ui::fixtures::call_path_view("run", callers);
            view.id = id;
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let key = ui.make_persistent_id(("file-map", false));
                show(
                    ui,
                    &CallPathProps {
                        view: &view,
                        editor_symbol: None,
                    },
                    TestVisibility::ProductionOnly,
                );
                ui.data_mut(|data| {
                    let branches = data
                        .get_temp::<Branches>(key.with(("branches", 1_usize)))
                        .unwrap();
                    assert_eq!(branches.cached.unwrap().0.links.len(), count);
                    if count == 0 {
                        assert_eq!(
                            data.get_temp::<Layout>(key.with("layout")),
                            Some(Layout::Radial)
                        );
                    }
                    data.insert_temp(key.with("layout"), Layout::Radial);
                });
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn replacing_targets_releases_previous_file_maps() {
        let ctx = egui::Context::default();
        for name in ["first", "second", "third"] {
            let view = crate::ui::fixtures::call_path_view(name, &[&["caller"]]);
            ctx.run_ui(egui::RawInput::default(), |ui| {
                show(
                    ui,
                    &CallPathProps {
                        view: &view,
                        editor_symbol: None,
                    },
                    TestVisibility::ProductionOnly,
                );
            })
            .drop_without_applying_deltas();
        }
        assert_eq!(ctx.data(egui::util::IdTypeMap::count::<Branches>), 1);
        assert_eq!(ctx.data(egui::util::IdTypeMap::count::<State>), 1);
    }

    #[test]
    fn clicking_the_call_row_opens_the_call_instead_of_recentering() {
        let index = crate::symbols::SymbolIndex::from_source_tree(
            &[(
                "src/lib.rs".to_owned(),
                "fn target() {}\nfn caller() {\n    target();\n}\n".to_owned(),
            )]
            .into(),
            "abc",
            crate::git::review::Retention::Session,
            &std::sync::atomic::AtomicBool::new(false),
        );
        let address = |name: &str| {
            index
                .symbols
                .iter()
                .find(|s| s.name == name)
                .unwrap()
                .address
                .clone()
        };
        let view = super::super::CallPathView::new(index.call_path_for(&address("target")), &index);
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut report = CallPathReport::default();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1000., 600.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    report = show(
                        ui,
                        &CallPathProps {
                            view: &view,
                            editor_symbol: None,
                        },
                        TestVisibility::ProductionOnly,
                    );
                },
            );
            let row = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().trim() == "target();" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            (row, report.events)
        };
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(egui::pos2(500., 300.)),
            egui::Event::Zoom(3.),
        ]);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let pos = frame(vec![]).0.expect("visible caller source");
        frame(vec![egui::Event::PointerMoved(pos), button(pos, true)]);
        assert_eq!(
            frame(vec![button(pos, false)]).1,
            [CallPathEvent::CycleEdge {
                from: address("caller"),
                to: address("target")
            }]
        );
    }

    #[test]
    fn hovering_and_pinning_preserve_the_curve_until_a_double_click() {
        let ctx = egui::Context::default();
        let view = crate::ui::fixtures::shared_edge_view();
        let state = std::cell::Cell::new(State::default());
        let opened = std::cell::RefCell::new(Vec::new());
        let frame = |tick: i32, events| {
            let input = egui::RawInput {
                time: Some(f64::from(tick) / 30.),
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let report = show(
                    ui,
                    &CallPathProps {
                        view: &view,
                        editor_symbol: None,
                    },
                    TestVisibility::ProductionOnly,
                );
                let key = ui
                    .make_persistent_id(("file-map", false))
                    .with((2_usize, Layout::Layered));
                opened.borrow_mut().extend(report.events);
                state.set(ui.data(|d| d.get_temp::<State>(key)).unwrap());
            });
            let paths: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Path(path) = &shape.shape
                        && !path.closed
                        && path.points.len() > 3
                    {
                        Some((path.points.clone(), path.stroke.width))
                    } else {
                        None
                    }
                })
                .collect();
            output.drop_without_applying_deltas();
            paths
        };
        let idle = frame(0, vec![]);
        let (curve, width) = idle
            .iter()
            .max_by_key(|(points, _)| points.len())
            .expect("curved caller");
        let at = curve[curve.len() / 2];
        for tick in 1..=10 {
            let paths = frame(tick, vec![egui::Event::PointerMoved(at)]);
            assert!(
                paths.iter().any(|(points, w)| points == curve && w > width),
                "lost the original highlighted curve at frame {tick}"
            );
        }
        let click = |tick| {
            for (offset, pressed) in [(0, true), (1, false)] {
                frame(
                    tick + offset,
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        };
        click(11);
        assert!(opened.borrow().is_empty(), "curve opened a call site");
        assert!(matches!(
            state.get().pin.map(|p| p.start),
            Some(Start::Edge(_))
        ));
        assert!(state.get().destination.is_none());
        assert!(frame(13, vec![]).iter().any(|(points, _)| points == curve));
        click(14);
        assert!(opened.borrow().is_empty(), "zoom opened a call site");
        assert!(state.get().destination.is_some());
    }
}
