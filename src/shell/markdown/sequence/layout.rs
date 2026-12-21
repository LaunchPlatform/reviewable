//! Resolve lane spacing and event geometry on the Markdown worker. Coordinates
//! are in egui points. The painter only needs to translate and clip this list.
mod frames;
mod lanes;
#[cfg(test)]
mod tests;

use super::parser::{Arrow, Event, Frame, Kind, Model, Side};
use egui::{Color32, Pos2, Rect, Vec2, emath::Rangef, pos2, vec2};
use frames::OpenFrame;
use lanes::Lane;

const MAX_EXTENT: f32 = 32_768.;
const GAP: f32 = 12.;
type Measure<'a> = &'a dyn Fn(&str) -> Vec2;

#[derive(Debug)]
pub(crate) struct Scene {
    pub(crate) size: Vec2,
    pub(crate) items: Vec<Primitive>,
}

#[derive(Debug)]
pub(crate) enum Primitive {
    Lifeline([Pos2; 2]),
    Message {
        points: Vec<Pos2>,
        arrow: Arrow,
    },
    Panel {
        rect: Rect,
        kind: Panel,
    },
    Text {
        rect: Rect,
        label: String,
        kind: Text,
    },
    Divider([Pos2; 2]),
    Symbol {
        rect: Rect,
        kind: Kind,
    },
    Links {
        rect: Rect,
        links: Vec<(String, String)>,
    },
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum Panel {
    Group(Option<Color32>),
    Highlight(Option<Color32>),
    Frame,
    Participant(Kind),
    Note,
    Activation,
    Tag,
    Number,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum Text {
    Plain,
    Title,
    Label,
    Tag,
    Number,
}

impl Primitive {
    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Lifeline([a, b]) | Self::Divider([a, b]) => Rect::from_two_pos(*a, *b),
            Self::Message { points, .. } => Rect::from_points(points),
            Self::Panel { rect, .. }
            | Self::Text { rect, .. }
            | Self::Symbol { rect, .. }
            | Self::Links { rect, .. } => *rect,
        }
    }

    fn translate(&mut self, delta: Vec2) {
        let points: &mut [Pos2] = match self {
            Self::Lifeline(line) | Self::Divider(line) => line,
            Self::Message { points, .. } => points,
            Self::Panel { rect, .. }
            | Self::Text { rect, .. }
            | Self::Symbol { rect, .. }
            | Self::Links { rect, .. } => {
                *rect = rect.translate(delta);
                return;
            }
        };
        for point in points {
            *point += delta;
        }
    }

    fn text(center: Pos2, size: Vec2, label: &str, kind: Text) -> Self {
        Self::Text {
            rect: Rect::from_center_size(center, size),
            label: label.to_owned(),
            kind,
        }
    }
}

// Creation precedes a message. Destruction follows it, possibly after the
// message's implicit activation change. Reserve room in that message's row.
fn inline_actor(events: &[Event], index: usize) -> Option<usize> {
    if let Some(Event::Create(id)) = index.checked_sub(1).map(|i| &events[i]) {
        return Some(*id);
    }
    events[index + 1..]
        .iter()
        .take_while(|e| {
            matches!(
                e,
                Event::Activate(_) | Event::Deactivate(_) | Event::Destroy(_)
            )
        })
        .find_map(|e| {
            if let Event::Destroy(id) = e {
                Some(*id)
            } else {
                None
            }
        })
}

struct Plot<'a> {
    lanes: Vec<Lane>,
    frames: Vec<OpenFrame>,
    highlights: Vec<Primitive>,
    bars: Vec<Rect>,
    items: Vec<Primitive>,
    measure: Measure<'a>,
    y: f32,
    anchor: f32,
}

impl Plot<'_> {
    fn include(&mut self, span: Rangef) {
        if let Some(frame) = self.frames.last_mut() {
            frame.include(span);
        }
    }

    fn note(&mut self, first: usize, last: usize, placement: Side, label: &str) {
        let left = self.lanes[first].x;
        let right = self.lanes[last].x;
        let size = (self.measure)(label);
        let width = size.x + 24.;
        let span = match placement {
            Side::Left => Rangef::new(left - 16. - width, left - 16.),
            Side::Right => {
                let start = self.edge(last, 1., 0.) + 16.;
                Rangef::new(start, start + width)
            }
            Side::Over => Rangef::point(left.midpoint(right))
                .expand((width / 2.).max((right - left) / 2. + 24.)),
        };
        let rect = Rect::from_x_y_ranges(span, self.y..=self.y + size.y + 16.);
        self.items.push(Primitive::Panel {
            rect,
            kind: Panel::Note,
        });
        self.items
            .push(Primitive::text(rect.center(), size, label, Text::Plain));
        self.y = rect.bottom() + GAP;
        self.include(span);
    }

    fn edge(&self, id: usize, direction: f32, extra: f32) -> f32 {
        let lane = &self.lanes[id];
        let count =
            f32::from(u16::try_from(lane.active.len()).expect("parser bounds activation depth"))
                + extra;
        lane.x
            + if direction > 0. {
                5. * count
            } else {
                -5. * count.min(1.)
            }
    }

    fn message(&mut self, events: &[Event], index: usize) {
        let Event::Message {
            from,
            to,
            ref label,
            arrow,
            ref number,
        } = events[index]
        else {
            return;
        };
        let inline = inline_actor(events, index);
        let half = inline.map_or(Vec2::ZERO, |id| self.lanes[id].size / 2.);
        let size = (self.measure)(label);
        let badge = number
            .as_ref()
            .map(|n| (self.measure)(n) + vec2(12., 8.))
            .unwrap_or_default();
        let up = (badge.y / 2.).max(6.);
        let y = self.y + (size.y + up + 5.).max(half.y);
        let direction = if from <= to { 1. } else { -1. };
        // A reverse half-arrow can activate its visual start. Self-calls
        // leave the old stack before returning to the new activation.
        let extra =
            |id| f32::from(matches!(events.get(index + 1), Some(Event::Activate(i)) if *i == id));
        let mut start = self.edge(from, direction, if from == to { 0. } else { extra(from) });
        let target = if from == to { 1. } else { -direction };
        let mut end = self.edge(to, target, extra(to));
        let mut below = up;
        if let Some(id) = inline {
            let lane = &mut self.lanes[id];
            let center = y + lane.port.y;
            below = half.y + lane.port.y;
            if index > 0 && matches!(events[index - 1], Event::Create(_)) {
                lane.birth = Some(center);
            } else {
                lane.death = Some(center);
            }
            if from == id {
                start = lane.x + direction * (lane.port.x + 2.);
            }
            if to == id {
                end = lane.x + target * (lane.port.x + 2.);
            }
            let span = Rangef::point(lane.x).expand(half.x);
            self.include(span);
        }
        let badge_offset = if number.is_some() { badge.x + 6. } else { 0. };
        let elbow = start.max(end) + 46. + badge_offset;
        let (points, far) = if from == to {
            self.anchor = y + 24.;
            (
                vec![
                    pos2(start, y),
                    pos2(elbow, y),
                    pos2(elbow, self.anchor),
                    pos2(end, self.anchor),
                ],
                elbow.max(start + size.x + 12.),
            )
        } else {
            self.anchor = y;
            (vec![pos2(start, y), pos2(end, y)], end)
        };
        self.items.push(Primitive::Message { points, arrow });
        // The shaft stops at a bar's near edge. Enclose the entire stack
        // even when its outermost activation started before this frame.
        self.include(
            Rangef::new(
                self.edge(from.min(to), -1., 0.),
                self.edge(from.max(to), 1., 0.),
            )
            .union(Rangef::new(start, far).as_positive()),
        );
        let center = pos2(start.midpoint(far), y - up - 5. - size.y / 2.);
        if !label.is_empty() {
            self.items
                .push(Primitive::text(center, size, label, Text::Label));
        }
        if let Some(n) = number {
            let x = start + direction * (badge.x / 2. + if arrow.bidirectional { 14. } else { 4. });
            let rect = Rect::from_center_size(pos2(x, y), badge);
            self.items.push(Primitive::Panel {
                rect,
                kind: Panel::Number,
            });
            self.items.push(Primitive::text(
                rect.center(),
                badge - vec2(12., 8.),
                n,
                Text::Number,
            ));
        }
        self.y = self.anchor + below + GAP;
    }

    fn event(&mut self, events: &[Event], index: usize) -> Option<()> {
        match events[index] {
            Event::Message { .. } => {
                self.message(events, index);
                return Some(());
            }
            Event::Note {
                first,
                last,
                side,
                ref label,
            } => self.note(first, last, side, label),
            Event::Start {
                kind,
                ref label,
                color,
            } => self.frames.push(OpenFrame::new(
                &mut self.y,
                kind,
                color,
                label,
                self.measure,
            )),
            Event::Branch { keyword, ref label } => {
                self.frames
                    .last_mut()?
                    .caption(&mut self.y, keyword, label, self.measure);
            }
            Event::End => {
                let span = self.frames.pop()?.finish(
                    self.y,
                    &self.lanes,
                    &mut self.items,
                    &mut self.highlights,
                );
                self.include(span);
                self.y += GAP;
            }
            Event::Activate(id) => {
                let lane = &mut self.lanes[id];
                let top = self
                    .anchor
                    .max(lane.birth.map_or(0., |y| y + lane.size.y / 2.));
                let x = lane.active.last().map_or(lane.x, |i| self.bars[*i].right());
                lane.active.push(self.bars.len());
                self.bars.push(Rect::from_min_max(
                    pos2(x - 5., top),
                    pos2(x + 5., f32::INFINITY),
                ));
                self.include(Rangef::point(x).expand(5.));
                return Some(());
            }
            Event::Deactivate(id) => {
                let lane = &mut self.lanes[id];
                let bar = &mut self.bars[lane.active.pop()?];
                bar.max.y = lane
                    .death
                    .map_or(self.anchor.max(bar.min.y + 6.), |y| y - lane.size.y / 2.);
                return Some(());
            }
            Event::Create(_) | Event::Destroy(_) => return Some(()),
        }
        self.anchor = self.y - GAP / 2.;
        Some(())
    }
}

pub(super) fn prepare(
    model: Model,
    measure: &impl Fn(&str) -> (f32, f32),
    cancelled: &impl Fn() -> bool,
) -> Option<Scene> {
    // Reserve room for hinting differences between the worker's unit scale
    // and fractional pixels per point in the host window.
    let measure = |text: &str| {
        if text.is_empty() {
            return Vec2::ZERO;
        }
        let (width, height) = measure(text);
        vec2(width * 1.06, height * 1.06)
    };
    let lanes = lanes::arrange(&model, &measure, cancelled)?;
    let title_size = measure(&model.title);
    let group_top = if model.title.is_empty() {
        0.
    } else {
        title_size.y + GAP
    };
    let group_height = model
        .groups
        .iter()
        .map(|g| measure(&g.label).y + 16.)
        .fold(0., f32::max);
    let head_top = group_top + group_height;
    let head_height = lanes.iter().map(|l| l.size.y).fold(0., f32::max);
    let mut plot = Plot {
        lanes,
        frames: Vec::new(),
        highlights: Vec::new(),
        bars: Vec::new(),
        items: Vec::new(),
        measure: &measure,
        y: head_top + head_height + GAP,
        anchor: head_top + head_height,
    };
    for i in 0..model.events.len() {
        if cancelled() || plot.y > MAX_EXTENT {
            return None;
        }
        plot.event(&model.events, i)?;
    }
    if !plot.frames.is_empty() || cancelled() {
        return None;
    }
    let bottom = plot.y + GAP;
    let height = bottom + if model.mirror { head_height } else { 0. };
    let mut items = Vec::new();
    for group in &model.groups {
        let span = plot.lanes[group.first]
            .span()
            .union(plot.lanes[group.last].span())
            .expand(12.);
        let rect = Rect::from_x_y_ranges(span, group_top..=height + 10.);
        items.push(Primitive::Panel {
            rect,
            kind: Panel::Group(group.color),
        });
        if !group.label.is_empty() {
            let center = pos2(span.center(), group_top + group_height / 2.);
            items.push(Primitive::text(
                center,
                measure(&group.label),
                &group.label,
                Text::Plain,
            ));
        }
    }
    // Inner highlights close first. Draw outer ones behind them and all
    // lifelines behind the message labels, notes and actor symbols.
    items.extend(plot.highlights.into_iter().rev());
    for (lane, person) in plot.lanes.iter().zip(&model.participants) {
        let half = lane.size.y / 2.;
        let start = lane.birth.unwrap_or(head_top + head_height - half);
        let end = lane.death.map_or(bottom, |y| y - half);
        lane.head(person, start, &mut plot.items);
        if model.mirror || lane.death.is_some() {
            lane.head(person, end + half, &mut plot.items);
        }
        items.push(Primitive::Lifeline([
            pos2(lane.x, start + half),
            pos2(lane.x, end),
        ]));
        for &active in &lane.active {
            plot.bars[active].max.y = end;
        }
    }
    for rect in plot.bars {
        // An activation on the terminal message to a destroyed lifeline
        // would start inside the participant box, after its own end.
        if !rect.is_positive() {
            return None;
        }
        items.push(Primitive::Panel {
            rect,
            kind: Panel::Activation,
        });
    }
    items.extend(plot.items);
    finish(items, height, model.title, title_size)
}

fn finish(
    mut items: Vec<Primitive>,
    height: f32,
    title: String,
    title_size: Vec2,
) -> Option<Scene> {
    let span = items
        .iter()
        .fold(Rangef::NOTHING, |r, p| r.union(p.bounds().x_range()));
    let size = vec2(span.span().max(title_size.x) + 2. * GAP, height + 3. * GAP);
    if size.x > MAX_EXTENT || size.y > MAX_EXTENT || !size.is_finite() {
        return None;
    }
    if !title.is_empty() {
        items.push(Primitive::Text {
            rect: Rect::from_center_size(pos2(span.center(), title_size.y / 2.), title_size),
            label: title,
            kind: Text::Title,
        });
    }
    let delta = vec2(size.x / 2. - span.center(), GAP);
    for item in &mut items {
        item.translate(delta);
    }
    Some(Scene { size, items })
}
