//! The stack grows up from the target branch. A solid path marks the merge scope.
use super::{Details, Event, Pull, PullStatus, State, badge, icon_label, sidebar};
use crate::ui::pulls::github::{MergePlan, StackPull};
use egui::{Frame, Margin, Pos2, Shape, Stroke, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    Above,
    Current,
    Below,
    Base,
}

pub(super) fn show(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    let history = matches!(d.plan, MergePlan::History { .. });
    let (base, pulls, remaining, summary) = match &d.plan {
        MergePlan::History { base, members, .. } => {
            let merged = members
                .iter()
                .filter(|pr| pr.status == PullStatus::Merged)
                .count();
            (
                base,
                members,
                &[][..],
                format!("{merged} of {} merged", members.len()),
            )
        }
        MergePlan::Stack {
            base,
            pulls,
            remaining,
            ..
        } if p.status.is_open() => {
            let count = d.plan.included().count();
            let total = pulls.len() + remaining.len();
            let summary = if count == pulls.len() && remaining.iter().all(|pr| pr.status.is_open())
            {
                format!("{count} of {total} included")
            } else {
                format!("{count} to merge")
            };
            (base, pulls, remaining.as_slice(), summary)
        }
        _ => return,
    };
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.label(icon_label(ui, "stack", "PR stack"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(summary);
        });
    });
    let x = ui.cursor().left() + 9.;
    let mut path_color = ui.visuals().weak_text_color();
    let mut previous = None;
    let above = remaining.iter().rev().map(|pr| (pr, Position::Above));
    let through_current = pulls.iter().rev().map(|pr| {
        (
            pr,
            if pr.number == p.number {
                Position::Current
            } else {
                Position::Below
            },
        )
    });
    for (member, position) in above.chain(through_current) {
        let center = pos2(x, member_row(ui, s, member, position, &d.plan, event));
        path_color = if !history && member.status.is_open() {
            sidebar::added_count_color(ui)
        } else {
            ui.visuals().weak_text_color()
        };
        draw_node(ui, previous, center, position, path_color);
        previous = Some((center, position));
    }
    let target = ui.horizontal_wrapped(|ui| {
        ui.add_space(24.);
        super::status_badge(ui, "git-branch", base, ui.visuals().hyperlink_color);
        ui.weak("Base");
    });
    draw_node(
        ui,
        previous,
        pos2(x, target.response.rect.center().y),
        Position::Base,
        path_color,
    );
    ui.separator();
}

fn member_row(
    ui: &mut Ui,
    s: &State,
    member: &StackPull,
    position: Position,
    plan: &MergePlan,
    event: &mut Option<Event>,
) -> f32 {
    let accent = ui.visuals().hyperlink_color;
    let frame = if position == Position::Current {
        Frame::NONE
            .fill(accent.gamma_multiply(0.09))
            .stroke((1., accent.gamma_multiply(0.45)))
    } else {
        Frame::NONE
    };
    let row = frame
        .outer_margin(Margin {
            left: 24,
            ..Margin::ZERO
        })
        .inner_margin(Margin::symmetric(8, 5))
        .corner_radius(6.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.;
            ui.horizontal_wrapped(|ui| {
                pull_link(ui, s, member, position, event);
                member_status(ui, member, position, plan);
            });
            ui.add(egui::Label::new(&member.title).wrap());
        });
    row.response.rect.center().y
}

fn member_status(ui: &mut Ui, member: &StackPull, position: Position, plan: &MergePlan) {
    let accent = ui.visuals().hyperlink_color;
    if position == Position::Current {
        badge(ui, "Current", accent);
    }
    if matches!(plan, MergePlan::History { .. }) || !member.status.is_open() {
        let (_, label, color) = super::pull_badge(ui, member.status);
        ui.colored_label(color, label);
    } else {
        if position == Position::Above {
            ui.weak("Stays open");
        } else if position == Position::Below {
            ui.colored_label(sidebar::added_count_color(ui), "Included");
        }
        if member.status == PullStatus::Draft {
            ui.weak("Draft");
        }
    }
}

fn draw_node(
    ui: &Ui,
    previous: Option<(Pos2, Position)>,
    center: Pos2,
    position: Position,
    path_color: egui::Color32,
) {
    let painter = ui.painter();
    let muted = ui.visuals().weak_text_color();
    let stroke = Stroke::new(2., path_color);
    if let Some((from, kind)) = previous {
        let start = from + vec2(0., if kind == Position::Current { 8. } else { 5. });
        let end = center
            - vec2(
                0.,
                if position == Position::Current {
                    8.
                } else {
                    5.
                },
            );
        if kind == Position::Above {
            painter.extend(Shape::dashed_line(
                &[start, end],
                Stroke::new(1.5, muted),
                4.,
                4.,
            ));
        } else {
            painter.line_segment([start, end], stroke);
        }
    }
    match position {
        Position::Above => {
            painter.circle_stroke(center, 4., Stroke::new(1.5, muted));
        }
        Position::Current => {
            painter.circle_stroke(center, 7., stroke);
            painter.circle_filled(center, 4., path_color);
        }
        Position::Below => {
            painter.circle_filled(center, 5., path_color);
        }
        Position::Base => {
            painter.line_segment([center - vec2(0., 5.), center], stroke);
            painter.add(Shape::line(
                vec![center - vec2(5., 5.), center, center + vec2(5., -5.)],
                stroke,
            ));
        }
    }
}

fn pull_link(
    ui: &mut Ui,
    s: &State,
    member: &StackPull,
    position: Position,
    event: &mut Option<Event>,
) {
    let label = format!("#{}", member.number);
    if position == Position::Current {
        ui.strong(label);
    } else if let Some(index) = s.list.iter().position(|pr| pr.number == member.number) {
        let link = ui.link(label);
        if link.clicked() || link.middle_clicked() {
            *event = Some(
                if link.middle_clicked() || ui.input(|i| i.modifiers.command) {
                    Event::OpenTab(index)
                } else {
                    Event::Open(index)
                },
            );
        }
    } else {
        ui.hyperlink_to(
            label,
            format!("https://github.com/{}/pull/{}", s.repo, member.number),
        );
    }
}

#[cfg(feature = "storybook")]
impl State {
    // Keep sibling clicks local so the fixture never opens a fictitious GitHub URL.
    pub(in crate::ui) fn prepare_stack_links(&mut self) {
        let Some(details) = &self.details else { return };
        let (lower, upper) = match &details.plan {
            MergePlan::Stack {
                pulls, remaining, ..
            } => (pulls, remaining.as_slice()),
            MergePlan::History { members, .. } => (members, &[][..]),
            _ => return,
        };
        for member in lower.iter().chain(upper) {
            if !self.list.iter().any(|p| p.number == member.number) {
                self.list.push(Pull {
                    number: member.number,
                    title: member.title.clone(),
                    status: member.status,
                    ..Pull::default()
                });
            }
        }
    }

    pub(in crate::ui) fn preview_stack(&self, ui: &mut Ui) -> Option<String> {
        let pull = self.current()?;
        let details = self.details.as_ref()?;
        let mut event = None;
        super::card(ui).inner_margin(14).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            show(ui, self, pull, details, &mut event);
        });
        match event? {
            Event::Open(i) => Some(format!("Open #{}", self.list[i].number)),
            Event::OpenTab(i) => Some(format!("Open #{} in new tab", self.list[i].number)),
            _ => None,
        }
    }
}
