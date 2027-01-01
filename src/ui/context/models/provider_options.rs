//! The same provider identity is used on the chooser, saved rows and editor.
use super::super::cli_providers::CLI;
use super::{ApiModelConfig, Editor, Protocol, ProviderPreset, presets};
use crate::ui::kit;
use egui::{Color32, Image, Ui, Vec2};

pub(super) enum ProviderOption {
    Api(&'static ProviderPreset),
    Cli(usize),
}

impl ProviderOption {
    fn name(&self) -> &'static str {
        match self {
            Self::Api(p) => p.0,
            Self::Cli(i) => CLI[*i].title,
        }
    }
}

impl Editor {
    pub(super) fn from_preset(p: &ProviderPreset) -> Self {
        Self {
            draft: ApiModelConfig {
                display_name: p.0.into(),
                access: super::new_access(),
                api_root: p.1.into(),
                profile: "default".into(),
                region: "us-east-1".into(),
                protocol: if p.0 == "Bedrock" {
                    Protocol::BedrockConverse
                } else {
                    Protocol::ChatCompletions
                },
                provider_model_id: p.2.into(),
                ..ApiModelConfig::default()
            },
            ..Self::default()
        }
    }
}

pub(super) fn provider(target: &ApiModelConfig) -> &'static str {
    if target.protocol == Protocol::BedrockConverse {
        return "Bedrock";
    }
    presets()
        .find(|p| !p.1.is_empty() && p.1 == target.api_root)
        .map_or("Custom", |p| p.0)
}

// Pre-rasterized masks avoid file IO or SVG parsing on the UI thread.
fn logo(ui: &Ui, name: &'static str, size: f32) -> Option<Image<'static>> {
    let mask: &[u8; 4096] = match name {
        "Codex CLI" => include_bytes!("../../../../assets/icons/providers/codex.a8"),
        "Grok Build" => include_bytes!("../../../../assets/icons/providers/grok.a8"),
        "Ollama" => include_bytes!("../../../../assets/icons/providers/ollama.a8"),
        "LM Studio" => include_bytes!("../../../../assets/icons/providers/lmstudio.a8"),
        "OpenAI" => include_bytes!("../../../../assets/icons/providers/openai.a8"),
        "Gemini" => include_bytes!("../../../../assets/icons/providers/gemini.a8"),
        "OpenRouter" => include_bytes!("../../../../assets/icons/providers/openrouter.a8"),
        "Anthropic" => include_bytes!("../../../../assets/icons/providers/anthropic.a8"),
        "Bedrock" => include_bytes!("../../../../assets/icons/providers/bedrock.a8"),
        _ => return None,
    };
    let id = egui::Id::unique(("provider-logo", name));
    let texture = ui
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let pixels = mask
                .iter()
                .copied()
                .map(Color32::from_white_alpha)
                .collect();
            let handle = ui.ctx().load_texture(
                name,
                egui::ColorImage::new([64, 64], pixels),
                egui::TextureOptions::LINEAR,
            );
            ui.data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
    Some(Image::new((texture.id(), Vec2::splat(size))).tint(ui.visuals().strong_text_color()))
}

pub(in crate::ui::context) fn mark(ui: &mut Ui, name: &'static str) {
    if let Some(image) = logo(ui, name, 23.) {
        ui.add(image);
    } else {
        kit::icon(ui, "plugs", 22.);
    }
}

pub(super) fn choose(ui: &mut Ui) -> Option<ProviderOption> {
    ui.heading("Choose a provider");
    ui.add_space(8.);
    let mut choice = None;
    let width = ui.available_width();
    let columns: u8 = if width >= 560. {
        3
    } else if width >= 350. {
        2
    } else {
        1
    };
    let gap = 10.;
    let cell = ((width + gap) / f32::from(columns) - gap).floor();
    let mut provider_options = (0..CLI.len())
        .map(ProviderOption::Cli)
        .chain(presets().map(ProviderOption::Api))
        .peekable();
    while provider_options.peek().is_some() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for option in provider_options.by_ref().take(usize::from(columns)) {
                let name = option.name();
                let button = if let Some(image) = logo(ui, name, 30.) {
                    egui::Button::new((image, egui::RichText::new(name).size(16.).strong()))
                } else {
                    egui::Button::new(kit::action_label(
                        ui,
                        "plugs",
                        "Custom endpoint",
                        Color32::PLACEHOLDER,
                    ))
                };
                if ui
                    .add(kit::animated(
                        button
                            .min_size(egui::vec2(cell, 78.))
                            .corner_radius(10.)
                            .wrap(),
                    ))
                    .accessible_name(name)
                    .on_hover_text(match option {
                        ProviderOption::Api(_) => "API provider",
                        ProviderOption::Cli(_) => "CLI provider",
                    })
                    .clicked()
                {
                    choice = Some(option);
                }
            }
        });
        ui.add_space(5.);
    }
    choice
}
