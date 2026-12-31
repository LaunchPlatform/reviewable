//! Float the version switch over the preview, yielding to nearby Copy actions.
use super::{Version, kit};
use egui::{Align2, CursorIcon, Rect, Sense, Ui, UiBuilder, vec2};

const DIAMETER: f32 = 32.;
const TOP: f32 = 9.;

fn placement(bounds: Rect, mut anchor: egui::Pos2, width: f32, copies: &[Rect]) -> Rect {
    let size = vec2(width, DIAMETER);
    for copy in copies {
        if Align2::RIGHT_TOP
            .anchor_size(anchor, size)
            .intersects(*copy)
        {
            if copy.bottom() + 5. + DIAMETER <= bounds.bottom() {
                anchor.y = copy.bottom() + 5.;
            } else {
                // A shallow preview may only have room alongside the actions.
                anchor.x = copy.left() - DIAMETER - 5.;
            }
        }
    }
    Align2::RIGHT_TOP.anchor_size(anchor, size)
}

impl Version {
    fn label(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::Before => "Before",
            Self::After => "After",
        }
    }

    pub(in crate::ui) fn picker(self, ui: &mut Ui, bounds: Rect, copies: &[Rect]) -> Option<Self> {
        let bounds = bounds.intersect(ui.clip_rect());
        let size = DIAMETER;
        let font = egui::TextStyle::Button.resolve(ui.style());
        let padding = if bounds.width() < 600. { 10. } else { 18. };
        let buttons = [Self::Diff, Self::Before, Self::After].map(|version| {
            let label = ui.painter().layout_no_wrap(
                version.label().into(),
                font.clone(),
                ui.visuals().text_color(),
            );
            (version, label.size().x.ceil() + padding)
        });
        let width = buttons.iter().map(|(_, w)| w).sum::<f32>() + size + 8.;
        let id = ui.make_persistent_id("markdown-version");
        let group = id.with("pill");
        let open = ui
            .read_response(group)
            .is_some_and(|r| r.rect.width() > size);
        let origin = bounds.right_top() + vec2(-14., TOP);
        let collapsed = placement(bounds, origin, size, copies);
        // A capped reading column may leave room for just the circle in the gutter.
        let target = if open || ui.rect_contains_pointer(collapsed) {
            placement(bounds, origin, width, copies)
        } else {
            collapsed
        };
        // Animate only the collision offset, never the viewport's own movement.
        let delta = target.right_top() - origin;
        let duration = ui.style().animation_time.min(0.14);
        let anchor = origin
            + vec2(
                ui.ctx()
                    .animate_value_with_time(id.with("x"), delta.x, duration),
                ui.ctx()
                    .animate_value_with_time(id.with("y"), delta.y, duration),
            );
        let circle = Align2::RIGHT_TOP.anchor_size(anchor, vec2(size, size));
        if !bounds.contains_rect(circle) {
            return None;
        }
        let trigger = ui
            .interact(circle, id, Sense::click())
            .accessible_name(format!("Markdown preview version, {}", self.label()))
            .on_hover_cursor(CursorIcon::PointingHand);
        if trigger.clicked() && ui.input(egui::InputState::has_touch_screen) {
            trigger.request_focus();
        }

        let full = Align2::RIGHT_TOP.anchor_size(anchor, vec2(width, size));
        let mut left = full.left() + 4.;
        let mut choices = buttons.map(|(version, width)| {
            let rect =
                Rect::from_min_size(egui::pos2(left, full.top() + 4.), vec2(width, size - 8.));
            left += width;
            let child = ui.new_child(
                UiBuilder::new()
                    .scope_id(id.with(version.label()))
                    .max_rect(rect)
                    .layout(egui::Layout::centered_and_justified(
                        egui::Direction::LeftToRight,
                    )),
            );
            (version, child)
        });
        let focused = trigger.has_focus()
            // Tab releases the trigger before egui assigns focus to the first choice.
            || trigger.lost_focus()
            || choices
                .iter()
                .any(|(_, child)| child.memory(|m| m.has_focus(child.next_auto_id())));
        // Keep the path from the resting trigger hot as the pill moves away.
        let hover_rect = collapsed.union(if open { full } else { circle });
        let hover = kit::HoverActions::for_rect(ui, hover_rect);
        let amount = if focused { 1. } else { hover.opacity(ui) };
        let pill =
            Align2::RIGHT_TOP.anchor_size(anchor, vec2(egui::lerp(size..=width, amount), size));
        ui.interact(pill, group, Sense::hover());
        if open != (pill.width() > size) {
            // Placement reads the previous frame's width, even with motion disabled.
            ui.ctx().request_repaint();
        }
        // Keep clicks in the padding from activating links behind the pill.
        if amount > 0. {
            let mut padding = pill.intersect(bounds);
            padding.max.x = circle.left();
            ui.interact(padding, id.with("padding"), Sense::CLICK);
        }
        let painter = ui.painter_at(bounds);
        let shadow = egui::epaint::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(50),
        };
        painter.add(shadow.as_shape(pill, 16));
        painter.rect(
            pill,
            16,
            ui.visuals().window_fill(),
            ui.visuals().window_stroke(),
            egui::StrokeKind::Inside,
        );
        if trigger.has_focus() {
            painter.circle_stroke(circle.center(), 14., ui.visuals().selection.stroke);
        }
        let icon = match self {
            Self::Diff => "git-diff",
            Self::Before => "arrow-counter-clockwise",
            Self::After => "arrow-clockwise",
        };
        if let Some((glyph, font)) = kit::phosphor_icon(icon) {
            painter.text(
                circle.center(),
                Align2::CENTER_CENTER,
                glyph,
                font,
                kit::accent(ui),
            );
        }
        let mut changed = None;
        if amount > 0. {
            for (version, child) in &mut choices {
                child.shrink_clip_rect(pill.shrink(2.).intersect(bounds));
                let covered = (pill.left() - child.max_rect().left()).max(0.);
                child.multiply_opacity(amount * (1. - covered / child.max_rect().width()).max(0.));
                child.spacing_mut().button_padding.x = 2.;
                let button = kit::choice::button(child, (*version == self).into(), version.label())
                    .corner_radius(12);
                let response = child.add(button).on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked() && *version != self {
                    changed = Some(*version);
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_reaches_the_versions_without_a_pointer() {
        let ctx = egui::Context::default();
        let paint = |events| {
            let mut changed = None;
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let bounds = ui.available_rect_before_wrap();
                    changed = Version::Diff.picker(ui, bounds, &[]);
                },
            )
            .drop_without_applying_deltas();
            changed
        };
        let key = |key| {
            [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect()
        };
        paint(vec![]);
        // Focus the circle, then Diff and Before.
        for _ in 0..3 {
            paint(key(egui::Key::Tab));
            paint(vec![]);
        }
        assert!(paint(key(egui::Key::Enter)) == Some(Version::Before));
    }

    #[test]
    fn a_copy_outside_the_circle_only_moves_the_switch_during_a_reveal() {
        let ctx = egui::Context::default();
        let frame = |tick: i32, pointer, copy_x| {
            let mut pill = Rect::NOTHING;
            let input = egui::RawInput {
                time: Some(f64::from(tick) / 60.),
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let bounds = Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 300.));
                let copy = Rect::from_min_size(egui::pos2(copy_x, 16.), vec2(28., 24.));
                Version::Diff.picker(ui, bounds, &[copy]);
                let id = ui.make_persistent_id("markdown-version").with("pill");
                pill = ui.read_response(id).unwrap().rect;
            })
            .drop_without_applying_deltas();
            pill
        };
        let away = egui::pos2(40., 160.);
        let home = frame(0, away, 770.);
        assert_eq!(home.top(), TOP);
        let mut moved = home;
        for tick in 1..20 {
            moved = frame(tick, home.center(), 770.);
            if tick == 4 {
                assert!(moved.top() > TOP && moved.top() < 45.);
            }
        }
        assert!(moved.top() >= 45. && moved.width() > DIAMETER);
        for tick in 20..50 {
            frame(tick, away, 770.);
        }
        assert_eq!(frame(50, away, 770.), home);
        for tick in 51..70 {
            moved = frame(tick, away, 860.);
        }
        assert!(moved.top() >= 45.);
        frame(70, away, 500.);
        let returning = frame(72, away, 500.);
        assert!(TOP < returning.top() && returning.top() < moved.top());
        assert_eq!(frame(90, away, 500.), home);
        for tick in 91..110 {
            let clear = frame(tick, home.center(), 500.);
            assert_eq!(clear.right_top(), home.right_top());
        }
    }

    #[test]
    fn reveals_from_the_circle_and_retracts_without_moving_the_document() {
        let ctx = egui::Context::default();
        let frame = |tick: i32, pointer| {
            let mut pill = Rect::NOTHING;
            let input = egui::RawInput {
                time: Some(f64::from(tick) / 60.),
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let bounds = Rect::from_min_size(ui.next_widget_position(), vec2(340., 220.));
                let cursor = ui.next_widget_position();
                Version::Diff.picker(ui, bounds, &[]);
                assert_eq!(cursor, ui.next_widget_position());
                let id = ui.make_persistent_id("markdown-version").with("pill");
                pill = ui.read_response(id).unwrap().rect;
            })
            .drop_without_applying_deltas();
            pill
        };
        let away = egui::pos2(20., 160.);
        let closed = frame(0, away);
        assert_eq!(closed.width(), closed.height());
        let opening = frame(1, closed.center());
        let mut open = opening;
        for tick in 2..16 {
            open = frame(tick, closed.center());
        }
        assert!(closed.width() < opening.width() && opening.width() < open.width());
        assert_eq!(open.right_top(), closed.right_top());
        assert_eq!(frame(16, open.left_center() + vec2(15., 0.)), open);
        let closing = frame(17, away);
        assert!(closed.width() < closing.width() && closing.width() < open.width());
        for tick in 18..32 {
            frame(tick, away);
        }
        assert_eq!(frame(32, open.center()), closed);
    }
}
