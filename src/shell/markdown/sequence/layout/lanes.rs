//! Lane centres satisfy a set of minimum distances. Each constraint points
//! right, so one pass in participant order suffices, including spanning labels.
use super::super::parser::Participant;
use super::{
    Event, Kind, Measure, Model, Panel, Primitive, Rangef, Rect, Side, Text, Vec2, pos2, vec2,
};

const ICON: f32 = 32.;
const MENU: f32 = 24.;

#[derive(Default)]
pub(super) struct Lane {
    pub(super) x: f32,
    pub(super) size: Vec2,
    pub(super) port: Vec2,
    pub(super) birth: Option<f32>,
    pub(super) death: Option<f32>,
    pub(super) active: Vec<usize>,
    label: Vec2,
    slot: f32,
    constraints: Vec<(usize, f32)>,
    reach: f32,
}

fn symbol(kind: Kind) -> bool {
    !matches!(kind, Kind::Participant | Kind::Collections | Kind::Queue)
}

impl Lane {
    fn new(person: &Participant, measure: Measure<'_>) -> Self {
        let label = measure(&person.label);
        let menu = if person.links.is_empty() {
            0.
        } else {
            MENU + 4.
        };
        let width = (label.x + menu + 28.).max(96.);
        let height = label.y.max(menu) + if symbol(person.kind) { ICON + 6. } else { 24. };
        Self {
            size: vec2(width, height),
            // Attach lifecycle arrows to the icon, not the full label box.
            port: if symbol(person.kind) {
                vec2(ICON / 2. + 2., (height - ICON) / 2.)
            } else {
                vec2(width / 2., 0.)
            },
            label,
            slot: width / 2.,
            ..Self::default()
        }
    }

    pub(super) fn head(&self, person: &Participant, y: f32, items: &mut Vec<Primitive>) {
        let rect = Rect::from_center_size(pos2(self.x, y), self.size);
        let mut center = rect.center();
        if symbol(person.kind) {
            items.push(Primitive::Symbol {
                rect: Rect::from_center_size(
                    rect.center_top() + vec2(0., ICON / 2.),
                    Vec2::splat(ICON),
                ),
                kind: person.kind,
            });
            center.y += ICON.midpoint(6.);
        } else {
            items.push(Primitive::Panel {
                rect,
                kind: Panel::Participant(person.kind),
            });
        }
        if !person.links.is_empty() {
            center.x -= MENU.midpoint(4.);
            let button = center + vec2(self.label.x / 2. + 4. + MENU / 2., 0.);
            items.push(Primitive::Links {
                rect: Rect::from_center_size(button, Vec2::splat(MENU)),
                links: person.links.clone(),
            });
        }
        items.push(Primitive::text(
            center,
            self.label,
            &person.label,
            Text::Plain,
        ));
    }

    pub(super) fn span(&self) -> Rangef {
        Rangef::point(self.x).expand(self.slot)
    }
}

pub(super) fn arrange(
    model: &Model,
    measure: Measure<'_>,
    cancelled: &impl Fn() -> bool,
) -> Option<Vec<Lane>> {
    let mut lanes = Vec::with_capacity(model.participants.len());
    for person in &model.participants {
        if cancelled() {
            return None;
        }
        lanes.push(Lane::new(person, measure));
    }
    for group in &model.groups {
        let width = measure(&group.label).x;
        if group.first == group.last {
            lanes[group.first].slot = lanes[group.first].slot.max(width / 2.);
        } else {
            let distance = width - lanes[group.first].slot - lanes[group.last].slot;
            lanes[group.last].constraints.push((group.first, distance));
        }
    }
    for (index, event) in model.events.iter().enumerate() {
        if cancelled() {
            return None;
        }
        match *event {
            // Nested activations extend to the right by half a bar per level.
            // Include that offset in the distances for this row only.
            Event::Activate(id) => lanes[id].reach += 5.,
            Event::Deactivate(id) => lanes[id].reach -= 5.,
            Event::Message {
                from,
                to,
                ref label,
                ref number,
                ..
            } => {
                let mut width = measure(label).x.max(24.) + 26.;
                if let Some(n) = number {
                    width += measure(n).x + 30.;
                }
                if let Some(id) = super::inline_actor(&model.events, index) {
                    width += lanes[id].size.x / 2.;
                }
                let first = from.min(to);
                let last = if from == to { to + 1 } else { from.max(to) };
                width += lanes[first].reach;
                if let Some(lane) = lanes.get_mut(last) {
                    lane.constraints.push((first, width));
                }
            }
            Event::Note {
                first,
                last,
                side,
                ref label,
            } => {
                let width = measure(label).x + 52.;
                match side {
                    Side::Left if first > 0 => {
                        let gap = width + lanes[first - 1].reach;
                        lanes[first].constraints.push((first - 1, gap));
                    }
                    Side::Right if last + 1 < lanes.len() => {
                        let gap = width + lanes[last].reach;
                        lanes[last + 1].constraints.push((last, gap));
                    }
                    Side::Over if first != last => {
                        lanes[last].constraints.push((first, width - 60.));
                    }
                    Side::Over => lanes[first].slot = lanes[first].slot.max(width / 2.),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for i in 1..lanes.len() {
        let base = lanes[i - 1].span().max + 40. + lanes[i].slot;
        lanes[i].x = lanes[i]
            .constraints
            .iter()
            .fold(base, |x, &(from, width)| x.max(lanes[from].x + width));
    }
    Some(lanes)
}
