//! The switch stays pinned while the choices expand to its left.
use super::{Version, kit};
use egui::{Align2, CursorIcon, Rect, Sense, Ui, UiBuilder, vec2};

const DIAMETER: f32 = 32.;
const TOP: f32 = 9.;

fn anchor(bounds: Rect) -> egui::Pos2 {
    bounds.right_top() + vec2(-14., TOP)
}

pub(super) fn overlay(ui: &Ui, bounds: Rect, width: f32) -> egui::UiStackInfo {
    let bounds = bounds.intersect(ui.clip_rect());
    let corner = anchor(bounds);
    let circle = Align2::RIGHT_TOP.anchor_size(corner, vec2(DIAMETER, DIAMETER));
    if bounds.contains_rect(circle) {
        kit::HoverActions::avoid_overlay(
            Align2::RIGHT_TOP.anchor_size(corner, vec2(width, DIAMETER)),
        )
    } else {
        egui::UiStackInfo::default()
    }
}

pub(super) fn previous_width(ui: &Ui) -> f32 {
    ui.read_response(ui.make_persistent_id("markdown-version").with("pill"))
        .map_or(DIAMETER, |r| r.rect.width())
}

fn opacity(ui: &Ui, id: egui::Id, active: kit::Toggle) -> f32 {
    let now = ui.input(|i| i.time);
    let last = ui.data_mut(|data| {
        let last = data.get_temp_mut_or_insert_with(id, || now);
        if active.is_on() {
            *last = now;
        }
        *last
    });
    let remaining = 1. - (now - last);
    if !active.is_on() && remaining > 0. {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
    }
    let bright = kit::selection(ui, id, (remaining > 0.).into());
    egui::lerp(0.55..=1., bright)
}

impl Version {
    fn label(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::Before => "Before",
            Self::After => "After",
        }
    }

    pub(in crate::ui) fn picker(self, ui: &mut Ui, bounds: Rect) -> Option<Self> {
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
        let previous = previous_width(ui);
        let open = previous > size;
        let anchor = anchor(bounds);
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
        let hover_rect = if open { full } else { circle };
        let hover = kit::HoverActions::for_rect(ui, hover_rect);
        let amount = if focused { 1. } else { hover.opacity(ui) };
        let pill =
            Align2::RIGHT_TOP.anchor_size(anchor, vec2(egui::lerp(size..=width, amount), size));
        ui.interact(pill, group, Sense::hover());
        if (previous - pill.width()).abs() > f32::EPSILON {
            // Copy actions are laid out before the switch is painted.
            ui.ctx().request_repaint();
        }
        // Keep clicks in the padding from activating links behind the pill.
        if amount > 0. {
            let mut padding = pill.intersect(bounds);
            padding.max.x = circle.left();
            ui.interact(padding, id.with("padding"), Sense::CLICK);
        }
        let mut painter = ui.painter_at(bounds);
        painter.multiply_opacity(opacity(
            ui,
            id.with("idle"),
            (focused || amount > 0.).into(),
        ));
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
                    changed = Version::Diff.picker(ui, bounds);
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
    fn idle_switch_dims_after_a_delay_and_recovers_on_hover() {
        let ctx = egui::Context::default();
        let frame = |tick: i32, active| {
            let mut alpha = 0.;
            ctx.run_ui(
                egui::RawInput {
                    time: Some(f64::from(tick) / 60.),
                    ..Default::default()
                },
                |ui| {
                    alpha = opacity(ui, ui.scope_id(), kit::Toggle::from(active));
                },
            )
            .drop_without_applying_deltas();
            alpha
        };
        assert!((frame(0, false) - 1.).abs() < f32::EPSILON);
        assert!((frame(55, false) - 1.).abs() < f32::EPSILON);
        let fading = frame(61, false);
        assert!(0.55 < fading && fading < 1.);
        for tick in 62..80 {
            frame(tick, false);
        }
        assert!((frame(80, false) - 0.55).abs() < f32::EPSILON);
        for tick in 81..100 {
            frame(tick, true);
        }
        assert!((frame(100, false) - 1.).abs() < f32::EPSILON);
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
                Version::Diff.picker(ui, bounds);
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
