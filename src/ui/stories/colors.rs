//! Live swatches from the same visual roles as the application.
use super::{Story, StoryState};
use crate::ui::kit::AnnotationKind;
use crate::ui::{ai::widgets, appearance, inline_annotations::thread, minimap, text_view};
use crate::{diff::LineKind, highlight::TokenKind};
use egui::{Color32, RichText, Ui, vec2};

pub(super) const STORY: Story = Story {
    folder: "",
    tags: &["theme"],
    group: "Foundations",
    name: "Colors",
    make: || Box::new(Colors),
};
struct Colors;

impl StoryState for Colors {
    fn ui(&mut self, ui: &mut Ui) {
        appearance::apply_colors(ui.visuals_mut());
        let shade = appearance::Shade::current(ui);
        ui.weak("Switch themes above to compare colors. Click any swatch to copy its hex value.");
        ui.add_space(10.);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let v = ui.visuals();
            let interface = [
                ("Panel", v.panel_fill),
                ("Window", v.window_fill()),
                ("Input", v.text_edit_bg_color()),
                ("Border", v.widgets.noninteractive.bg_stroke.color),
                ("Text", v.text_color()),
                ("Secondary", v.weak_text_color()),
                ("Link", v.hyperlink_color),
                ("Selection", v.selection.bg_fill),
                ("Warning", v.warn_fg_color),
                ("Error", v.error_fg_color),
            ];
            group(ui, "Interface", &interface);
            controls(ui);
            ui.scope(|ui| {
                widgets::style(ui);
                let v = ui.visuals();
                let colors = [
                    ("Panel", v.panel_fill),
                    ("AI annotation card", v.window_fill()),
                    ("Message", v.widgets.inactive.bg_fill),
                    ("Text", v.text_color()),
                    ("Active tab", crate::ui::kit::accent(ui)),
                    ("Active chat", thread::green(ui)),
                    ("Deleted line", thread::red(ui)),
                    ("Annotation background", v.faint_bg_color),
                    ("Added line", thread::green(ui)),
                ];
                group(ui, "Inspection", &colors);
            });
            group(
                ui,
                "Pull request actions",
                &crate::ui::pulls::action_colors(ui),
            );
            let tags = super::tags::palette(shade);
            group(ui, "Tag text", &tags.map(|t| (t.name, t.ink)));
            group(ui, "Tag backgrounds", &tags.map(|t| (t.name, t.fill)));
            group(ui, "Minimap", &minimap::SWATCHES);
            let (add, added) = text_view::line_colors(Some(LineKind::Added), shade);
            let (del, deleted) = text_view::line_colors(Some(LineKind::Removed), shade);
            let (hunk, header) = text_view::line_colors(Some(LineKind::HunkHeader), shade);
            group(
                ui,
                "Diff",
                &[
                    ("Added row", add),
                    ("Added span", text_view::edit_color(LineKind::Added, shade)),
                    ("Added text", added),
                    ("Deleted row", del),
                    (
                        "Deleted span",
                        text_view::edit_color(LineKind::Removed, shade),
                    ),
                    ("Deleted text", deleted),
                    ("Hunk", hunk),
                    ("Hunk text", header),
                ],
            );
            let tokens = [
                ("Keyword", TokenKind::Keyword),
                ("Function", TokenKind::Function),
                ("Type", TokenKind::Type),
                ("String", TokenKind::String),
                ("Number", TokenKind::Number),
                ("Constant", TokenKind::Constant),
                ("Comment", TokenKind::Comment),
                ("Property", TokenKind::Property),
                ("Punctuation", TokenKind::Punct),
                ("Variable", TokenKind::Variable),
            ];
            group(
                ui,
                "Syntax",
                &tokens.map(|(label, kind)| (label, text_view::token_color(kind, shade))),
            );
            group(
                ui,
                "Syntax on changed lines",
                &tokens.map(|(label, kind)| (label, text_view::diff_token_color(kind, shade))),
            );
        });
    }
}

fn controls(ui: &mut Ui) {
    group(
        ui,
        "Annotations · code, Inspection and minimap",
        &[AnnotationKind::Ai, AnnotationKind::Review].map(|kind| (kind.label(), kind.color(ui))),
    );
    group(
        ui,
        "Buttons",
        &[
            ("Resting", ui.visuals().widgets.inactive.weak_bg_fill),
            ("Hovered", ui.visuals().widgets.hovered.weak_bg_fill),
            ("Primary", crate::ui::kit::accent(ui)),
        ],
    );
}

fn group(ui: &mut Ui, title: &str, colors: &[(&str, Color32)]) {
    ui.strong(title);
    ui.separator();
    let columns = crate::ui::kit::clamped_usize((ui.available_width() / 176.).floor()).clamp(1, 5);
    for row in colors.chunks(columns) {
        ui.columns(columns, |cells| {
            for (cell, &(name, color)) in cells.iter_mut().zip(row) {
                swatch(cell, name, color);
            }
        });
    }
    ui.add_space(12.);
}

fn swatch(ui: &mut Ui, name: &str, color: Color32) {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let hex = if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    };
    ui.horizontal(|ui| {
        let response = ui
            .add(
                egui::Button::new("")
                    .fill(color)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .min_size(vec2(44., 36.)),
            )
            .on_hover_text("Copy hex value");
        if response.clicked() {
            ui.ctx().copy_text(hex.clone());
        }
        ui.vertical(|ui| {
            ui.label(name);
            ui.label(RichText::new(hex).monospace().weak());
        });
    });
}
