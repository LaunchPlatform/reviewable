//! Transfer provider model IDs without changing their wire names.
use super::short_name;
use crate::ui::kit;
use egui::Ui;
use std::collections::BTreeMap;

pub(super) enum Action {
    Select(String),
    Remove(String),
}

fn list(ui: &mut Ui, title: &str, count: usize, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(102.);
            ui.horizontal(|ui| {
                ui.strong(title);
                ui.weak(count.to_string());
            });
            ui.separator();
            // Keep row controls clear of the scrollbar's full hover target.
            let spacing = ui.spacing_mut();
            spacing.scroll.floating_allocated_width =
                spacing.scroll.bar_width + spacing.item_spacing.x;
            egui::ScrollArea::vertical()
                .id_salt(title)
                .max_height(340.)
                .auto_shrink([false, true])
                .show(ui, contents);
        });
}

fn alias(ui: &mut Ui, model: &str, aliases: &mut BTreeMap<String, String>) {
    let mut name = aliases.get(model).cloned().unwrap_or_default();
    if ui
        .add(
            egui::TextEdit::singleline(&mut name)
                .id_salt("display-name")
                .char_limit(64)
                .desired_width(ui.available_width())
                .hint_text(short_name(model)),
        )
        .on_hover_text("Display name · Clear to restore the suggested name")
        .changed()
    {
        if name.trim().is_empty() {
            aliases.remove(model);
        } else {
            aliases.insert(model.to_owned(), name);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Catalog<'a> {
    Saved(&'a [String]),
    Live(&'a [String]),
}

pub(super) fn show(
    ui: &mut Ui,
    catalog: Catalog<'_>,
    selected: &[String],
    aliases: &mut BTreeMap<String, String>,
) -> Option<Action> {
    let (models, connected) = match catalog {
        Catalog::Saved(models) => (models, false),
        Catalog::Live(models) => (models, true),
    };
    let mut action = None;
    let stacked = ui.available_width() < 470.;
    let available: Vec<_> = models.iter().filter(|m| !selected.contains(m)).collect();
    let mut paint = |ui: &mut Ui, right: bool| {
        if right {
            list(ui, "Selected", selected.len(), |ui| {
                if selected.is_empty() {
                    ui.weak("Add a model from Available to choose its display name.");
                }
                for (i, model) in selected.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.push_id(model, |ui| {
                        ui.horizontal(|ui| {
                            let arrow = if stacked { "arrow-up" } else { "arrow-left" };
                            if kit::icon_button(
                                ui,
                                arrow,
                                &format!("Deselect {}", short_name(model)),
                            )
                            .clicked()
                            {
                                action = Some(Action::Remove(model.clone()));
                            }
                            ui.add(egui::Label::new(model).truncate())
                                .on_hover_text(model);
                        });
                        if connected && !models.contains(model) {
                            ui.weak("Unavailable for this account");
                        }
                        ui.horizontal(|ui| {
                            ui.weak("Display name");
                            alias(ui, model, aliases);
                        });
                    });
                }
            });
        } else {
            list(ui, "Available", available.len(), |ui| {
                if available.is_empty() {
                    ui.weak(if connected {
                        "All available models added."
                    } else {
                        "Connect to discover more models."
                    });
                }
                for (i, &model) in available.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.push_id(model, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 42.),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let name = short_name(model);
                                let arrow = if stacked { "arrow-down" } else { "arrow-right" };
                                if kit::icon_button(ui, arrow, &format!("Select {name}")).clicked()
                                {
                                    action = Some(Action::Select(model.clone()));
                                }
                                ui.vertical(|ui| {
                                    ui.add(egui::Label::new(name).truncate())
                                        .on_hover_text(model);
                                    ui.add(
                                        egui::Label::new(egui::RichText::new(model).weak().small())
                                            .truncate(),
                                    )
                                    .on_hover_text(model);
                                });
                            },
                        );
                    });
                }
            });
        }
    };
    if stacked {
        paint(ui, false);
        paint(ui, true);
    } else {
        ui.columns(2, |cols| {
            paint(&mut cols[0], false);
            paint(&mut cols[1], true);
        });
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_model_buttons_clear_the_scrollbar() {
        let models: Vec<_> = (0..8).map(|i| format!("example-{i}")).collect();
        for width in [400., 900.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            kit::install_fonts(&ctx);
            ctx.all_styles_mut(|style| style.animation_time = 0.);
            let render = || {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_width(width);
                    show(ui, Catalog::Live(&models), &[], &mut BTreeMap::new());
                })
            };
            // The scroll area discovers overflow on the first frame.
            render().drop_without_applying_deltas();
            let output = render();
            let nodes = &output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes;
            let bar = nodes
                .iter()
                .find(|(_, node)| node.role() == egui::Role::ScrollBar)
                .expect("available models should overflow")
                .1
                .bounds()
                .unwrap();
            let button = nodes
                .iter()
                .find(|(_, node)| node.label() == Some("Select Example 0"))
                .expect("first available model")
                .1
                .bounds()
                .unwrap();
            assert!(
                button.x1 < bar.x0,
                "at width {width}: {button:?} touches {bar:?}"
            );
            output.drop_without_applying_deltas();
        }
    }
}
