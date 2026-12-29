//! A file's nearest layer is independent of a call's position on a route.
//! Index the visible edges, preserving call order even when a file repeats.
use super::scene::{Port, Scene};
use crate::ui::kit;
use egui::{Align2, CursorIcon, FontId, Pos2, Rect, Ui, vec2};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Start {
    Function(usize, usize),
    Edge(usize),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pin {
    pub(super) start: Start,
    pub(super) choice: usize,
    pub(super) hop: usize,
    pub(super) definition: Option<Port>,
}

impl Pin {
    pub(super) fn new(start: Start) -> Self {
        Self {
            start,
            choice: 0,
            hop: 0,
            definition: None,
        }
    }

    pub(super) fn select_hop(&mut self, hop: usize) {
        self.hop = hop;
        self.definition = None;
    }
}

#[derive(Default)]
pub(super) struct Routes {
    paths: Vec<Vec<usize>>,
    limited: bool,
    pub(super) through: Option<usize>,
    pub(super) matching: BTreeSet<usize>,
    pub(super) starts: BTreeSet<usize>,
}

fn key(port: Port) -> (usize, usize) {
    (port.panel, port.node)
}

// Count remaining calls backwards from the target. For a fixed first edge,
// the rest of the route cannot go back through its caller.
fn distances(scene: &Scene, start: Start) -> BTreeMap<(usize, usize), usize> {
    let mut queue = VecDeque::new();
    let mut distance = BTreeMap::new();
    for link in &scene.links {
        if scene.node(link.to).target && distance.insert(key(link.to), 0).is_none() {
            queue.push_back(key(link.to));
        }
    }
    while let Some(next) = queue.pop_front() {
        for link in &scene.links {
            let from = key(link.from);
            if key(link.to) == next
                && !distance.contains_key(&from)
                && !matches!(start, Start::Edge(i) if key(scene.links[i].from) == from)
            {
                distance.insert(from, distance[&next] + 1);
                queue.push_back(from);
            }
        }
    }
    distance
}

// Working backwards from an edge can branch just as much as working
// towards the target. Prefer callers nearest a visible root on that side.
fn caller_distances(scene: &Scene) -> BTreeMap<(usize, usize), usize> {
    let called: BTreeSet<_> = scene.links.iter().map(|l| key(l.to)).collect();
    let mut distance = BTreeMap::new();
    let mut queue = VecDeque::new();
    for link in &scene.links {
        let from = key(link.from);
        if !called.contains(&from) && distance.insert(from, 0).is_none() {
            queue.push_back(from);
        }
    }
    while let Some(next) = queue.pop_front() {
        for link in &scene.links {
            let to = key(link.to);
            if key(link.from) == next && !distance.contains_key(&to) {
                distance.insert(to, distance[&next] + 1);
                queue.push_back(to);
            }
        }
    }
    distance
}

type NodeKey = (usize, usize);

fn segment(
    scene: &Scene,
    start: Port,
    end: Option<Port>,
    blocked: &BTreeSet<NodeKey>,
) -> Option<BTreeSet<NodeKey>> {
    let mut queue = VecDeque::from([(start, BTreeSet::new())]);
    let mut seen = blocked.clone();
    while let Some((at, mut path)) = queue.pop_front() {
        if !seen.insert(key(at)) {
            continue;
        }
        path.insert(key(at));
        if end.map_or_else(|| scene.node(at).target, |goal| key(goal) == key(at)) {
            return Some(path);
        }
        if !scene.node(at).target {
            for link in &scene.links {
                if key(link.from) == key(at) {
                    queue.push_back((link.to, path.clone()));
                }
            }
        }
    }
    None
}

// Two ordered calls need disjoint paths between them and on to the target.
// At a repeated node, try avoiding it on either side. Bound retries on highly
// recursive graphs so tracing a curve cannot enumerate every simple path.
fn connected(scene: &Scene, first: usize, second: usize) -> bool {
    let a = scene.links[first];
    let b = scene.links[second];
    if scene.node(a.from).target || scene.node(b.from).target {
        return false;
    }
    let bridge = BTreeSet::from([key(a.from), key(b.to)]);
    let tail = BTreeSet::from([key(a.from), key(a.to), key(b.from)]);
    let mut work = VecDeque::from([(bridge, tail)]);
    for _ in 0..32 {
        let Some((left, mut right)) = work.pop_front() else {
            break;
        };
        let Some(middle) = segment(scene, a.to, Some(b.from), &left) else {
            continue;
        };
        let Some(last) = segment(scene, b.to, None, &right) else {
            continue;
        };
        let Some(&repeat) = middle.intersection(&last).next() else {
            return true;
        };
        let mut alternate = left.clone();
        alternate.insert(repeat);
        work.push_back((alternate, right.clone()));
        right.insert(repeat);
        work.push_back((left, right));
    }
    false
}

impl Routes {
    pub(super) fn find(scene: &Scene, start: Start) -> Self {
        let mut routes = Self::default();
        let mut callers = BTreeMap::new();
        if let Start::Edge(slot) = start {
            routes.through = Some(slot);
            callers = caller_distances(scene);
        }
        let upstream = |i: usize| {
            callers
                .get(&key(scene.links[i].from))
                .copied()
                .unwrap_or_default()
        };
        // Prioritize shortest possible total length, then scene order. Ties
        // follow one branch to completion before expanding its siblings.
        let remaining = distances(scene, start);
        let mut work = BinaryHeap::new();
        for (i, l) in scene.links.iter().enumerate() {
            if (start == Start::Edge(i) || start == Start::Function(l.from.panel, l.from.node))
                && let Some(&steps) = remaining.get(&key(l.to))
            {
                work.push(Reverse((1 + steps + upstream(i), Reverse(1), vec![i])));
            }
        }
        // Bound both the result and the search on heavily branched graphs.
        for _ in 0..512 {
            let Some(Reverse((_, _, path))) = work.pop() else {
                break;
            };
            let to = scene.links[path[path.len() - 1]].to;
            if scene.node(to).target {
                if routes.through.is_some() {
                    let mut extended = false;
                    for (i, link) in scene.links.iter().enumerate() {
                        if key(link.to) == key(scene.links[path[0]].from)
                            && !scene.node(link.from).target
                            && !path
                                .iter()
                                .any(|&j| key(scene.links[j].from) == key(link.from))
                        {
                            let mut next = vec![i];
                            next.extend_from_slice(&path);
                            work.push(Reverse((
                                next.len() + upstream(i),
                                Reverse(next.len()),
                                next,
                            )));
                            extended = true;
                        }
                    }
                    if extended {
                        continue;
                    }
                    routes.matching.extend(&path);
                    routes.starts.insert(scene.links[path[0]].from.panel);
                }
                routes.paths.push(path);
                if routes.paths.len() == 32 {
                    break;
                }
                continue;
            }
            if path.iter().any(|&i| {
                let from = scene.links[i].from;
                (from.panel, from.node) == (to.panel, to.node)
            }) {
                continue;
            }
            for (i, link) in scene.links.iter().enumerate() {
                if key(link.from) == key(to)
                    && let Some(&steps) = remaining.get(&key(link.to))
                {
                    let mut next = path.clone();
                    next.push(i);
                    work.push(Reverse((
                        next.len() + steps + upstream(next[0]),
                        Reverse(next.len()),
                        next,
                    )));
                }
            }
        }
        routes.limited = !work.is_empty();
        if routes.limited
            && let Some(slot) = routes.through
        {
            routes.include_branches(scene, slot);
        }
        routes
    }

    // For the overview, check each remaining edge independently of the
    // numbered sample. One recursive branch cannot hide unrelated routes.
    fn include_branches(&mut self, scene: &Scene, slot: usize) {
        for i in 0..scene.links.len() {
            if !self.matching.contains(&i)
                && (connected(scene, i, slot) || connected(scene, slot, i))
            {
                self.matching.insert(i);
            }
        }
        let called: BTreeSet<_> = self
            .matching
            .iter()
            .map(|&i| key(scene.links[i].to))
            .collect();
        for &i in &self.matching {
            let from = scene.links[i].from;
            if !called.contains(&key(from)) {
                self.starts.insert(from.panel);
            }
        }
    }

    pub(super) fn select(&self, pin: &mut Pin) {
        let hop = self
            .through
            .and_then(|slot| self.path(pin.choice).iter().position(|&i| i == slot))
            .unwrap_or_default();
        pin.select_hop(hop);
    }

    pub(super) fn path(&self, choice: usize) -> &[usize] {
        self.paths.get(choice).map_or(&[], Vec::as_slice)
    }

    pub(super) fn hint(&self, ui: &mut Ui, scene: &Scene) {
        let path = self.path(0);
        let Some(&first) = path.first() else { return };
        if let Some(slot) = self.through {
            let link = scene.links[slot];
            let count = self.paths.len();
            ui.add(egui::Label::new(egui::RichText::new(format!(
                "{} → {}  ·  {count}{} route{} through this call  ·  Click to pin and open call site  ·  Double-click to zoom",
                scene.node(link.from).name, scene.node(link.to).name,
                if self.limited { "+" } else { "" }, if count == 1 && !self.limited { "" } else { "s" }
            )).strong()).truncate());
            return;
        }
        let name = &scene.node(scene.links[first].from).name;
        let label = if self.paths.len() > 1 || self.limited {
            format!(
                " · {}{} routes",
                self.paths.len(),
                if self.limited { "+" } else { "" }
            )
        } else {
            String::new()
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "{}  →  {}   ·   {} hop{}{}   ·   Click to pin",
                    name,
                    scene.node(scene.links[path[path.len() - 1]].to).name,
                    path.len(),
                    if path.len() == 1 { "" } else { "s" },
                    label
                ))
                .strong(),
            )
            .truncate(),
        );
    }

    fn switch(&self, ui: &mut Ui, pin: &mut Pin) -> bool {
        if self.paths.len() < 2 {
            return false;
        }
        let label = format!(
            "Route {} / {}{}",
            pin.choice + 1,
            self.paths.len(),
            if self.limited { "+" } else { "" }
        );
        if ui
            .button(label)
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Next visible route to the target")
            .clicked()
        {
            pin.choice = (pin.choice + 1) % self.paths.len();
            self.select(pin);
            return true;
        }
        false
    }
}

// Prefer the middle of the curve. On short loops move the badge into the
// nearest free space, with a leader back to its original point.
fn position(points: &[Pos2], panels: &[Rect], used: &[Pos2], clip: Rect) -> Option<(Pos2, Pos2)> {
    let free = |p: Pos2| {
        clip.shrink(10.).contains(p)
            && !panels.iter().any(|r| {
                r.expand(9.).contains(p) || super::paint::badge_band(*r).expand(10.).contains(p)
            })
            && used.iter().all(|a| a.distance(p) > 21.)
    };
    let mid = *points.get(points.len() / 2)?;
    let mut best = None;
    let mut cost = f32::INFINITY;
    for pair in points.windows(2) {
        for t in [0., 0.5] {
            let anchor = pair[0].lerp(pair[1], t);
            if !clip.contains(anchor) {
                continue;
            }
            for offset in [
                vec2(0., 0.),
                vec2(0., -18.),
                vec2(0., 18.),
                vec2(18., 0.),
                vec2(-18., 0.),
                vec2(0., -34.),
                vec2(0., 34.),
            ] {
                let p = anchor + offset;
                let score = anchor.distance(mid) + offset.length() * 2.;
                if score < cost && free(p) {
                    cost = score;
                    best = Some((anchor, p));
                }
            }
        }
    }
    best
}

pub(super) struct Markers(Vec<Option<(Pos2, Pos2)>>);

impl Markers {
    pub(super) fn place(
        canvas: &super::paint::Canvas<'_>,
        path: &[usize],
        curves: &[Vec<Pos2>],
    ) -> Self {
        let mut used = Vec::new();
        Self(
            path.iter()
                .map(|&slot| {
                    let (anchor, pos) = position(
                        &curves[slot],
                        canvas.rects,
                        &used,
                        canvas.painter.clip_rect(),
                    )?;
                    used.push(pos);
                    Some((anchor, pos))
                })
                .collect(),
        )
    }

    pub(super) fn hit(&self, point: Pos2) -> Option<usize> {
        self.0
            .iter()
            .position(|marker| marker.is_some_and(|(_, p)| p.distance(point) <= 10.))
    }

    pub(super) fn paint(
        &self,
        canvas: &super::paint::Canvas<'_>,
        active: Option<usize>,
        path: &[usize],
    ) {
        let painter = &canvas.painter;
        for (step, marker) in self.0.iter().enumerate() {
            let Some((anchor, pos)) = *marker else {
                continue;
            };
            let slot = path[step];
            let ink = if Some(slot) == canvas.through {
                super::paint::through_color(canvas.ui)
            } else {
                super::paint::accent(
                    canvas.ui,
                    canvas.scene.panels[canvas.scene.links[slot].from.panel]
                        .depth
                        .max(1),
                )
            };
            let bg = canvas.ui.visuals().extreme_bg_color;
            painter.line_segment([anchor, pos], (1.5, ink));
            painter.circle_filled(pos, 11., bg);
            if Some(step) == active {
                painter.circle_stroke(pos, 12., (1.5, ink));
            }
            painter.circle_filled(pos, 9., ink);
            painter.text(
                pos,
                Align2::CENTER_CENTER,
                step + 1,
                FontId::monospace(13.),
                bg,
            );
        }
    }
}

pub(super) fn keys(ui: &Ui, id: egui::Id, pin: &mut Pin, len: usize) -> bool {
    if !ui.memory(|m| m.has_focus(id)) {
        return false;
    }
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                escape: true,
                ..egui::EventFilter::default()
            },
        );
    });
    ui.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
            pin.select_hop((pin.hop + 1).min(len.saturating_sub(1)));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
            pin.select_hop(pin.hop.saturating_sub(1));
        }
        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
    })
}

fn chip(
    ui: &mut Ui,
    scene: &Scene,
    port: Port,
    current: kit::Toggle,
    width: f32,
) -> egui::Response {
    let node = scene.node(port);
    let file = node.path.rsplit('/').next().unwrap_or(&node.path);
    let ink = super::paint::accent(
        ui,
        if node.target {
            0
        } else {
            scene.panels[port.panel].depth.max(1)
        },
    );
    let title = super::paint::short_name(file, width - 16.);
    let name = super::paint::short_name(&node.name, (width - 14.) * 0.88);
    let mut job = egui::text::LayoutJob::default();
    for (label, size, color) in [
        (format!("{title}\n"), 11., ink),
        (name, 13., ui.visuals().strong_text_color()),
    ] {
        job.append(
            &label,
            0.,
            egui::TextFormat {
                font_id: FontId::monospace(size),
                color,
                ..egui::TextFormat::default()
            },
        );
    }
    let background = ink.gamma_multiply(if current.is_on() { 0.27 } else { 0.075 });
    ui.add_sized(
        vec2(width, 40.),
        egui::Button::new(job)
            .wrap_mode(egui::TextWrapMode::Extend)
            .fill(background)
            .stroke((
                1.,
                ink.gamma_multiply(if current.is_on() { 1. } else { 0.35 }),
            )),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .on_hover_text(format!(
        "Open {}() · {}:{}\nRight-click for actions",
        node.name, node.path, node.line
    ))
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Clear,
    Focus(Port),
    Definition(Port),
    Retarget(Port),
    Open(super::scene::Link),
    Select,
    None,
}

pub(super) fn menu(response: &egui::Response, port: Port, scene: &Scene) -> Action {
    let mut action = Action::None;
    response.context_menu(|ui| {
        let node = scene.node(port);
        ui.strong(format!("{}()", node.name));
        ui.separator();
        for (icon, label, event) in [
            ("target", "Set as target", Action::Retarget(port)),
            (
                "arrow-square-out",
                "Open definition",
                Action::Definition(port),
            ),
            ("magnifying-glass", "Focus on map", Action::Focus(port)),
        ] {
            if matches!(event, Action::Retarget(_)) && node.target {
                continue;
            }
            let text = kit::action_label(ui, icon, label, egui::Color32::PLACEHOLDER);
            if ui
                .button(text)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                action = event;
                ui.close();
            }
        }
    });
    action
}

pub(super) fn strip(
    ui: &mut Ui,
    scene: &Scene,
    routes: &Routes,
    pin: &mut Pin,
    id: egui::Id,
) -> Action {
    let mut action = Action::None;
    let path = routes.path(pin.choice);
    let width = ((ui.available_width() - 46. * crate::count_f32(path.len()))
        / crate::count_f32(path.len() + 1))
    .clamp(108., 174.);
    let changed = ui.data_mut(|d| {
        let previous = d.get_temp::<(usize, usize, Start)>(id);
        let current = (pin.choice, pin.hop, pin.start);
        d.insert_temp(id, current);
        previous != Some(current)
    });
    egui::ScrollArea::horizontal()
        .id_salt(id)
        .max_height(46.)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.horizontal(|ui| {
                let mut port = scene.links[path[0]].from;
                for i in 0..=path.len() {
                    if i > 0 {
                        let link = scene.links[path[i - 1]];
                        port = link.to;
                        let tint =
                            super::paint::accent(ui, scene.panels[link.from.panel].depth.max(1));
                        let label = if link.kind == crate::symbols::CallEdgeKind::Value {
                            "⇢"
                        } else {
                            "→"
                        };
                        let connector = ui
                            .add_sized(
                                vec2(38., 30.),
                                egui::Button::new(egui::RichText::new(label).size(19.).color(tint))
                                    .selected(pin.definition.is_none() && pin.hop == i - 1),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{} → {} · {}:{}\nOpen next call site",
                                scene.node(link.from).name,
                                scene.node(link.to).name,
                                scene.node(link.from).path,
                                link.from.line
                            ));
                        if connector.clicked() {
                            pin.select_hop(i - 1);
                            action = Action::Open(link);
                        }
                        if changed && i == pin.hop + 1 {
                            connector.scroll_to_me(Some(egui::Align::Center));
                        }
                    }
                    let current = pin
                        .definition
                        .map_or(i == pin.hop + 1, |selected| key(selected) == key(port));
                    let response = chip(ui, scene, port, current.into(), width);
                    if response.clicked() {
                        action = Action::Definition(port);
                    }
                    let event = menu(&response, port, scene);
                    if !matches!(event, Action::None) {
                        action = event;
                    }
                }
            });
        });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        if kit::icon_button(ui, "x", "Clear route (Esc)").clicked() {
            action = Action::Clear;
        }
        if routes.switch(ui, pin) {
            action = Action::Select;
        }
        let path = routes.path(pin.choice);
        if kit::icon_button(ui, "arrow-left", "Previous hop (←)").clicked() {
            pin.select_hop(pin.hop.saturating_sub(1));
            action = Action::Select;
        }
        ui.strong(format!("Hop {} of {}", pin.hop + 1, path.len()));
        if kit::icon_button(ui, "arrow-right", "Next hop (→)").clicked() {
            pin.select_hop((pin.hop + 1).min(path.len() - 1));
            action = Action::Select;
        }
        if ui.available_width() > 180. {
            ui.weak("Right-click a function for actions");
        }
    });
    if let Action::Definition(port) = action {
        pin.definition = Some(port);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_are_separate_ordered_routes_and_cycles_do_not_repeat() {
        let view = crate::ui::fixtures::shared_edge_view();
        let (mut scene, _) = view.maps.visible(2, &std::collections::BTreeSet::new());
        let edge = |name: &str| {
            *scene
                .links
                .iter()
                .find(|l| scene.node(l.from).name == name)
                .unwrap()
        };
        let main = edge("main");
        let side = edge("side");
        let helper = edge("helper");
        scene.links.push(super::super::scene::Link {
            from: main.from,
            to: side.from,
            ..main
        });
        scene.links.push(super::super::scene::Link {
            from: helper.from,
            to: main.from,
            ..helper
        });
        let routes = Routes::find(&scene, Start::Function(main.from.panel, main.from.node));
        let names = |path: &[usize]| {
            path.iter()
                .map(|&i| scene.node(scene.links[i].to).name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(routes.paths.len(), 2);
        assert_eq!(names(routes.path(0)), ["helper", "target"]);
        assert_eq!(names(routes.path(1)), ["side", "target"]);
        let chosen = Routes::find(&scene, Start::Edge(scene.links.len() - 2));
        assert_eq!(chosen.paths.len(), 1);
        // other → helper → main → side → target. The helper → main cycle
        // must not pull main in a second time.
        assert_eq!(names(chosen.path(0)), ["helper", "main", "side", "target"]);
        assert_eq!(
            scene.node(scene.links[chosen.path(0)[0]].from).name,
            "other"
        );
    }

    #[test]
    fn selecting_a_shared_call_includes_both_callers_and_both_continuations() {
        let view = crate::ui::fixtures::shared_edge_view();
        let (mut scene, _) = view.maps.visible(2, &std::collections::BTreeSet::new());
        let selected = scene
            .links
            .iter()
            .position(|l| scene.node(l.from).name == "helper")
            .unwrap();
        let direct = scene.links[selected];
        let side = *scene
            .links
            .iter()
            .find(|l| scene.node(l.from).name == "side")
            .unwrap();
        // Split helper → target into helper → bridge → {target, side → target}.
        let node = scene.node(direct.from).clone();
        let nodes = &mut scene.panels[0].nodes;
        let bridge = Port {
            panel: 0,
            node: nodes.len(),
            line: 15,
        };
        nodes.push(node);
        scene.links[selected].to = bridge;
        scene.links.push(super::super::scene::Link {
            from: bridge,
            ..direct
        });
        scene.links.push(super::super::scene::Link {
            from: bridge,
            to: side.from,
            ..direct
        });
        let routes = Routes::find(&scene, Start::Edge(selected));
        let mut actual = routes
            .paths
            .iter()
            .map(|path| {
                assert_eq!(path[1], selected);
                (
                    scene.node(scene.links[path[0]].from).name.as_str(),
                    path.len(),
                )
            })
            .collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(
            actual,
            [("main", 3), ("main", 4), ("other", 3), ("other", 4)]
        );
    }

    #[test]
    fn a_recursive_shortcut_must_not_hide_the_longer_valid_route() {
        let view = crate::ui::fixtures::shared_edge_view();
        let (mut scene, _) = view.maps.visible(2, &BTreeSet::new());
        let template = scene
            .links
            .iter()
            .copied()
            .find(|l| scene.node(l.to).target)
            .unwrap();
        let caller = scene.node(template.from).clone();
        let nodes = &mut scene.panels[0].nodes;
        let [start, split, exit, before, after, detour, join] = std::array::from_fn(|_| {
            let point = Port {
                panel: 0,
                node: nodes.len(),
                line: 1,
            };
            nodes.push(caller.clone());
            point
        });
        // The shortest bridge consumes the only exit to the target.
        scene.links = [
            (start, split),
            (before, after),
            (split, exit),
            (exit, before),
            (after, exit),
            (exit, template.to),
        ]
        .into_iter()
        .map(|(from, to)| super::super::scene::Link {
            from,
            to,
            ..template
        })
        .collect();
        assert!(!connected(&scene, 0, 1));
        for (from, to) in [(split, detour), (detour, join), (join, before)] {
            scene.links.push(super::super::scene::Link {
                from,
                to,
                ..template
            });
        }
        assert!(connected(&scene, 0, 1));
    }

    #[test]
    fn dense_layers_still_offer_shortest_routes_before_the_budget_runs_out() {
        let view = crate::ui::fixtures::shared_edge_view();
        let (mut scene, _) = view.maps.visible(2, &std::collections::BTreeSet::new());
        let template = scene
            .links
            .iter()
            .copied()
            .find(|l| scene.node(l.to).target)
            .unwrap();
        let caller = scene.node(template.from).clone();
        scene.links.clear();
        let mut previous = vec![template.to];
        for width in [4, 3, 4, 4, 4, 1] {
            let mut layer = Vec::new();
            for _ in 0..width {
                let nodes = &mut scene.panels[0].nodes;
                let from = Port {
                    panel: 0,
                    node: nodes.len(),
                    line: 1,
                };
                nodes.push(caller.clone());
                for &to in &previous {
                    scene.links.push(super::super::scene::Link {
                        from,
                        to,
                        ..template
                    });
                }
                layer.push(from);
            }
            previous = layer;
        }
        let routes = Routes::find(&scene, Start::Function(0, previous[0].node));
        assert!(routes.limited);
        assert_eq!(routes.paths.len(), 32);
        assert!(routes.paths.iter().all(|path| path.len() == 6));
        let edge = scene.links.len() - 1;
        let all = Routes::find(&scene, Start::Edge(edge));
        assert!(all.limited);
        assert!(all.paths.iter().all(|path| path[0] == edge));
        // Every direct caller is reachable, even if the numbered sample
        // spends its entire budget on one of the intermediate branches.
        // The last layer has four parallel choices. The other three
        // are siblings of the selected edge, not part of the route.
        let immediate = scene.links[edge].to;
        let expected: BTreeSet<_> = scene
            .links
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                *i == edge || l.from.node == immediate.node || l.from.node < immediate.node - 3
            })
            .map(|(i, _)| i)
            .collect();
        assert_eq!(all.matching, expected);
        let left = scene.links[4].from;
        let right = scene.links[8].from;
        for (from, to) in [(left, right), (right, left)] {
            scene.links.push(super::super::scene::Link {
                from,
                to,
                ..template
            });
        }
        let recursive = Routes::find(&scene, Start::Edge(edge));
        assert!(expected.is_subset(&recursive.matching));
    }

    #[test]
    fn only_the_focused_map_steps_and_stops_at_the_target() {
        use egui::Key::{ArrowLeft, ArrowRight, Escape};
        let ctx = egui::Context::default();
        let mut pin = Pin::new(Start::Edge(0));
        let mut press = |key: egui::Key, focused: usize| {
            let events = [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect();
            let mut clear = false;
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..egui::RawInput::default()
                },
                |ui| {
                    let maps = [ui.button("first"), ui.button("second")];
                    maps[focused].request_focus();
                    clear = keys(ui, maps[0].id, &mut pin, 3);
                },
            )
            .drop_without_applying_deltas();
            (pin.hop, clear)
        };
        assert_eq!(press(ArrowRight, 1), (0, false));
        assert_eq!(press(ArrowRight, 0), (1, false));
        assert_eq!(press(ArrowRight, 0), (2, false));
        assert_eq!(press(ArrowRight, 0), (2, false));
        assert_eq!(press(ArrowLeft, 0), (1, false));
        assert_eq!(press(Escape, 0), (1, true));
    }

    #[test]
    fn overlapping_hops_use_distinct_badges_outside_file_panels() {
        let panel = Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(90., 200.));
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(300., 200.));
        let points = [
            egui::pos2(90., 90.),
            egui::pos2(110., 100.),
            egui::pos2(90., 110.),
        ];
        let mut used = vec![];
        for _ in 0..3 {
            let (_, p) = position(&points, &[panel], &used, clip).unwrap();
            assert!(p.x >= 99.);
            assert!(used.iter().all(|old| old.distance(p) >= 20.));
            used.push(p);
        }
    }
}
