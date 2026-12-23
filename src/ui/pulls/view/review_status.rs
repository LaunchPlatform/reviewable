//! Submitted reviews are separate from the viewer's pending inline comments.
use super::{Color32, Details, State, Ui, card, icon_label, profile, sidebar, status_badge};

const MAX_DOTS: usize = 3;

fn decision(ui: &Ui, state: &str) -> (&'static str, &'static str, Color32) {
    let muted = ui.visuals().weak_text_color();
    match state {
        "APPROVED" => ("check-circle", "Approved", sidebar::added_count_color(ui)),
        "CHANGES_REQUESTED" => (
            "pencil-simple",
            "Changes requested",
            ui.visuals().warn_fg_color,
        ),
        "COMMENTED" => ("chat-circle", "Commented", ui.visuals().hyperlink_color),
        "DISMISSED" => ("minus-circle", "Dismissed", muted),
        _ => ("clock", "Review status unavailable", muted),
    }
}

pub(super) fn badge(ui: &mut Ui, d: &Details) {
    let muted = ui.visuals().weak_text_color();
    if d.reviews
        .iter()
        .any(|(_, state)| state == "CHANGES_REQUESTED")
    {
        let (icon, text, color) = decision(ui, "CHANGES_REQUESTED");
        status_badge(ui, icon, text, color);
    } else if d.review_total > d.reviews.len() {
        // A later page could contain a request for changes.
        status_badge(
            ui,
            "chat-circle",
            &format!("{} reviews", d.review_total),
            muted,
        );
    } else if d.reviews.is_empty() {
        status_badge(ui, "clock", "No reviews", muted);
    } else {
        let approvals = d
            .reviews
            .iter()
            .filter(|(_, state)| state == "APPROVED")
            .count();
        if approvals == 0 {
            status_badge(ui, "chat-circle", "No approvals", muted);
        } else {
            let text = if approvals == 1 {
                "1 approval".into()
            } else {
                format!("{approvals} approvals")
            };
            status_badge(ui, "check-circle", &text, sidebar::added_count_color(ui));
        }
    }
}

pub(super) fn dots<'a>(atoms: &mut egui::Atoms<'a>, d: &'a Details) {
    let total = d.review_total.max(d.reviews.len());
    let visible = d.reviews.len().min(MAX_DOTS);
    for (i, (login, state)) in d.reviews.iter().take(visible).enumerate() {
        atoms.push_right(egui::Atom::paint(egui::vec2(8., 16.), move |ui, args| {
            let (_, text, color) = decision(ui, state);
            ui.painter().circle_filled(args.rect.center(), 3.5, color);
            if ui.rect_contains_pointer(args.rect.expand(2.)) {
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    ui.scope_id().with(("review-dot", i)),
                    args.rect,
                )
                .show(|ui| {
                    let name = if login.is_empty() {
                        "Unknown user".into()
                    } else {
                        format!("@{login}")
                    };
                    ui.label(format!("{name} · {text}"));
                });
            }
        }));
    }
    if total > visible {
        atoms.push_right(egui::RichText::new(format!("+{}", total - visible)).small());
    }
}

pub(super) fn details(ui: &mut Ui, s: &State, d: &Details) {
    if d.reviews.is_empty() && d.review_total == 0 {
        return;
    }
    card(ui).inner_margin(12).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.strong("Review details");
        for (login, state) in &d.reviews {
            ui.horizontal_wrapped(|ui| {
                profile(ui, s, login);
                let (icon, text, color) = decision(ui, state);
                let mut label = icon_label(ui, icon, text);
                for section in &mut label.sections {
                    section.format.color = color;
                }
                ui.label(label);
            });
        }
        if d.review_total > d.reviews.len() {
            ui.weak(format!(
                "Showing {} of {} reviews. View all on GitHub.",
                d.reviews.len(),
                d.review_total
            ));
        }
    });
}

#[cfg(feature = "storybook")]
impl State {
    pub(in crate::ui) fn preview_review_status(&self, ui: &mut Ui) {
        if let Some(d) = &self.details {
            ui.horizontal_wrapped(|ui| badge(ui, d));
            details(ui, self, d);
        }
    }
}
