//! Status controls share the Overview card with the existing merge options.
use super::{Color32, Details, Event, Pull, PullStatus, RichText, State, Ui, kit, sidebar};
use crate::ui::pulls::lifecycle::Action;

const READY: Color32 = Color32::from_rgb(21, 102, 192);
pub(super) const MERGE: Color32 = Color32::from_rgb(31, 130, 84);

fn draft(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(241, 190, 101)
    } else {
        Color32::from_rgb(145, 84, 0)
    }
}

fn reopen(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(192, 164, 255)
    } else {
        Color32::from_rgb(105, 61, 189)
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn action_colors(ui: &Ui) -> [(&'static str, Color32); 5] {
    [
        ("Merge", MERGE),
        ("Ready for review", READY),
        ("Draft", draft(ui)),
        ("Reopen", reopen(ui)),
        ("Close", sidebar::removed_count_color(ui)),
    ]
}

// Separate atoms center each font independently. With a shared baseline the
// larger Phosphor glyph pushes the text below the center of the button.
pub(super) fn button(icon: &str, text: &str, color: Color32, size: f32) -> egui::Button<'static> {
    let mut atoms = egui::Atoms::new(RichText::new(text).color(color));
    if let Some((glyph, mut font)) = kit::phosphor_icon(icon) {
        font.size = size;
        atoms.push_left(RichText::new(glyph.to_string()).font(font).color(color));
    }
    egui::Button::new(atoms).gap(5.).corner_radius(6)
}

fn control(ui: &mut Ui, action: Action, width: f32) -> bool {
    let text = action.label();
    let (button, height) = match action {
        Action::Ready => (
            button("paper-plane-tilt", text, Color32::WHITE, 19.).fill(READY),
            34.,
        ),
        Action::Reopen => {
            let color = reopen(ui);
            (
                button("arrow-counter-clockwise", text, color, 19.)
                    .stroke((1., color))
                    .fill(color.gamma_multiply(0.10)),
                34.,
            )
        }
        Action::Draft => {
            let color = draft(ui);
            (
                button("pencil-simple", text, color, 17.)
                    .stroke((1., color))
                    .fill(Color32::TRANSPARENT),
                28.,
            )
        }
        Action::Close => (
            button("x-circle", text, sidebar::removed_count_color(ui), 17.).frame(false),
            28.,
        ),
    };
    ui.add_sized([width, height], button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn show(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    let allowed = |action| d.actions(p.status).any(|a| a == action);
    let available = s.worker.is_none() && !s.writing && s.current_merge().is_none();
    if s.confirm_close && allowed(Action::Close) {
        ui.separator();
        ui.strong(format!("Close #{} without merging?", p.number));
        ui.horizontal_wrapped(|ui| {
            let close =
                RichText::new(Action::Close.label()).color(sidebar::removed_count_color(ui));
            if ui
                .add_enabled(available, egui::Button::new(close))
                .clicked()
            {
                *event = Some(Event::ChangeStatus(Action::Close));
            }
            if ui.button("Cancel").clicked() {
                *event = Some(Event::Cancel);
            }
        });
        return;
    }
    if p.status == PullStatus::Open && !d.conflict {
        ui.add_enabled_ui(!s.writing, |ui| super::merge_controls(ui, s, p, d, event));
    }
    if s.confirm {
        return;
    }
    ui.add_enabled_ui(available, |ui| {
        for action in [Action::Ready, Action::Reopen] {
            if allowed(action) && control(ui, action, ui.available_width()) {
                *event = Some(Event::ChangeStatus(action));
            }
        }
        let draft = allowed(Action::Draft);
        let close = allowed(Action::Close);
        if !draft && !close {
            return;
        }
        ui.separator();
        let width = ui.available_width();
        let compact = width < 230.;
        ui.spacing_mut().button_padding.x = if compact { 3. } else { 7. };
        let close_width = if compact { 80. } else { 94. };
        if !draft {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if control(ui, Action::Close, close_width) {
                    *event = Some(Event::ConfirmClose);
                }
            });
            return;
        }
        let draft_width = if compact || !close {
            width
        } else {
            width - close_width - ui.spacing().item_spacing.x
        };
        ui.horizontal_wrapped(|ui| {
            if control(ui, Action::Draft, draft_width) {
                *event = Some(Event::ChangeStatus(Action::Draft));
            }
            if close && control(ui, Action::Close, close_width) {
                *event = Some(Event::ConfirmClose);
            }
        });
    });
}
