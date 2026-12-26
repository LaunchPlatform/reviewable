//! A file's nearest layer is independent of a call's position on a route.
//! Index the visible edges, preserving call order even when a file repeats.
use super::scene::{Port, Scene};
use crate::ui::kit;
use egui::{Align2, CursorIcon, FontId, Pos2, Rect, Ui, vec2};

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
}

impl Pin {
    pub(super) fn new(start: Start) -> Self {
        Self {
            start,
            choice: 0,
            hop: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct Routes {
    paths: Vec<Vec<usize>>,
    limited: bool,
}

impl Routes {
    pub(super) fn find(scene: &Scene, start: Start) -> Self {
        let mut routes = Self::default();
        let mut work = std::collections::VecDeque::new();
        for (i, l) in scene.links.iter().enumerate() {
            if start == Start::Edge(i) || start == Start::Function(l.from.panel, l.from.node) {
                work.push_back(vec![i]);
            }
        }
        // Bound both the result and the search on heavily branched graphs.
        for _ in 0..512 {
            let Some(path) = work.pop_front() else { break };
            let to = scene.links[path[path.len() - 1]].to;
            if scene.node(to).target {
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
                if (link.from.panel, link.from.node) == (to.panel, to.node) {
                    let mut next = path.clone();
                    next.push(i);
                    work.push_back(next);
                }
            }
        }
        routes.limited = !work.is_empty();
        routes
    }

    pub(super) fn path(&self, choice: usize) -> &[usize] {
        self.paths.get(choice).map_or(&[], Vec::as_slice)
    }

    pub(super) fn hint(&self, ui: &mut Ui, scene: &Scene) {
        let path = self.path(0);
        let Some(&first) = path.first() else { return };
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
            pin.hop = 0;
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
            && !panels.iter().any(|r| r.expand(9.).contains(p))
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

    pub(super) fn paint(&self, canvas: &super::paint::Canvas<'_>, active: Option<usize>) {
        let painter = &canvas.painter;
        for (step, marker) in self.0.iter().enumerate() {
            let Some((anchor, pos)) = *marker else {
                continue;
            };
            let ink = super::paint::accent(
                canvas.ui,
                if step + 1 == self.0.len() {
                    0
                } else if Some(step) == active {
                    1
                } else {
                    2
                },
            );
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
            pin.hop = (pin.hop + 1).min(len.saturating_sub(1));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
            pin.hop = pin.hop.saturating_sub(1);
        }
        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
    })
}

fn chip(
    ui: &mut Ui,
    scene: &Scene,
    port: Port,
    number: usize,
    current: Option<usize>,
    width: f32,
) -> egui::Response {
    let node = scene.node(port);
    let file = node.path.rsplit('/').next().unwrap_or(&node.path);
    let text = if number == 0 {
        "Start".to_owned()
    } else {
        format!("→ {number}")
    };
    let ink = super::paint::accent(
        ui,
        if node.target {
            0
        } else if number == 0 || current == Some(number) {
            1
        } else {
            2
        },
    );
    let title = super::paint::short_name(&format!("{text}  {file}"), width - 16.);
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
    let background = ink.gamma_multiply(if current == Some(number) { 0.27 } else { 0.075 });
    ui.add_sized(
        vec2(width, 40.),
        egui::Button::new(job)
            .wrap_mode(egui::TextWrapMode::Extend)
            .fill(background)
            .stroke((
                1.,
                ink.gamma_multiply(if current == Some(number) { 1. } else { 0.35 }),
            )),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .on_hover_text(format!("{}() · {}:{}", node.name, node.path, node.line))
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Clear,
    Focus(Port),
    Open,
    Select,
    None,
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
    let width = ((ui.available_width() - 4. * crate::count_f32(path.len()))
        / crate::count_f32(path.len() + 1))
    .clamp(122., 190.);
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
                let start = scene.links[path[0]].from;
                if chip(ui, scene, start, 0, None, width).clicked() {
                    action = Action::Focus(start);
                }
                for (i, &edge) in path.iter().enumerate() {
                    let port = scene.links[edge].to;
                    let response = chip(ui, scene, port, i + 1, Some(pin.hop + 1), width);
                    if changed && i == pin.hop {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    if response.clicked() {
                        pin.hop = i;
                        action = Action::Select;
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
            pin.hop = pin.hop.saturating_sub(1);
            action = Action::Select;
        }
        ui.strong(format!("Hop {} of {}", pin.hop + 1, path.len()));
        if kit::icon_button(ui, "arrow-right", "Next hop (→)").clicked() {
            pin.hop = (pin.hop + 1).min(path.len() - 1);
            action = Action::Select;
        }
        let link = &scene.links[path[pin.hop]];
        if kit::icon_button(ui, "arrow-square-out", "Open next call site in editor").clicked() {
            action = Action::Open;
        }
        if ui.available_width() < 125. {
            return;
        }
        let w = ((ui.available_width() - 36.) / 2.).clamp(38., 320.);
        for (i, port) in [link.from, link.to].into_iter().enumerate() {
            if i == 1 {
                ui.label("→");
            }
            let node = scene.node(port);
            let label = format!(
                "{} · {}:{}",
                node.name,
                node.path.rsplit('/').next().unwrap_or_default(),
                port.line
            );
            if ui
                .add_sized(vec2(w, 22.), egui::Button::new(label).truncate())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(&node.path)
                .clicked()
            {
                action = Action::Focus(port);
            }
        }
    });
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
        assert_eq!(names(chosen.path(0)), ["side", "target"]);
    }

    #[test]
    fn only_the_focused_map_steps_and_stops_at_the_target() {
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
        use egui::Key::{ArrowLeft, ArrowRight, Escape};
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
