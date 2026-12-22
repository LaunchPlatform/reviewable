//! View-only defaults and explicit, snapshot-scoped analysis choices.

use super::kit::labeled_icon;
use super::kit::phosphor_icon;
use crate::analysis::TrustChoice;

pub(in crate::ui) enum TrustBannerEvent {
    None,
    Trust,
    Syntax,
}

/// Whether the open repository has a `Package.swift`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SwiftPackage {
    Absent,
    Present,
}

pub(in crate::ui) use crate::analysis::providers::SwiftBuildDescription;

pub(in crate::ui) const BANNER_TITLE: &str = "Container mode · Rust or Swift in Podman or Docker";
pub(in crate::ui) const TRUST_PROJECT: &str = "Analysis…";
pub(in crate::ui) const SYNTAX_ONLY: &str = "Syntax parse only";
pub(in crate::ui) const USE_SYNTAX_ONLY: &str = "Syntax parse only";
pub(in crate::ui) const SYNTAX_STATUS: &str = "Syntax only";
pub(in crate::ui) const TRUSTED_STATUS: &str = "Rust on host";
pub(in crate::ui) const NO_SWIFT_BUILD: &str =
    "No Package.swift, buildServer.json, or compile_commands.json.";
pub(in crate::ui) const NO_SWIFT_BUILD_DETAIL: &str = "SourceKit-LSP starts only when the repository has one of those files. Installing the Swift toolchain does not start it by itself. File names still work.";
pub(in crate::ui) const SWIFT_BUILD_NOT_CHECKED_OUT: &str =
    "This review has a Swift build description. The checked-out files do not.";
pub(in crate::ui) const SWIFT_BUILD_NOT_CHECKED_OUT_DETAIL: &str = "SourceKit-LSP reads the checked-out files. Check out the revision you are reviewing, then refresh. File names still work.";
pub(in crate::ui) const NO_SWIFT_LINKS: &str =
    "SourceKit-LSP did not resolve names. File names still work.";

pub(in crate::ui) fn banner_body(package: SwiftPackage) -> &'static str {
    match package {
        SwiftPackage::Absent => {
            "Host tools can run project code, read or change files and use the network."
        }
        SwiftPackage::Present => {
            "Host tools can run project code, read or change files and use the network. Swift may run package plugins."
        }
    }
}

/// Paint the current trust mode. The label is the mode, not the switch.
pub(in crate::ui) fn show_status(ui: &mut egui::Ui, choice: crate::analysis::TrustChoice) {
    let (icon, label, tip) = match choice {
        TrustChoice::Pending => (
            "hourglass",
            "Waiting for index…",
            "Analysis starts when this snapshot is indexed.",
        ),
        TrustChoice::HostRust => (
            "shield-warning",
            TRUSTED_STATUS,
            "Rust tools run with your account permissions.",
        ),
        TrustChoice::HostSwift => (
            "shield-warning",
            "Swift on host",
            "Swift tools run with your account permissions.",
        ),
        TrustChoice::IsolatedSwift => (
            "shield",
            "Swift · Container",
            "SourceKit-LSP uses a synthetic Linux module without project build scripts or plugins.",
        ),
        TrustChoice::IsolatedRust => (
            "shield",
            "Rust · Container",
            "Offline Linux workspace. Rust dependencies come from a read-only image. Switch to syntax only to stop the server.",
        ),
        crate::analysis::TrustChoice::Syntax | crate::analysis::TrustChoice::Ask => (
            "shield",
            SYNTAX_STATUS,
            "Names come from the files. The language server stays off.",
        ),
    };
    if let Some((glyph, font)) = phosphor_icon(icon) {
        ui.label(egui::RichText::new(glyph.to_string()).font(font));
    }
    ui.label(label).on_hover_text(tip);
}

pub(in crate::ui) fn provider_for(
    mode: crate::settings::LspMode,
    index: &crate::symbols::SymbolIndex,
    swift: SwiftBuildDescription,
) -> Option<TrustChoice> {
    [
        TrustChoice::IsolatedRust,
        TrustChoice::IsolatedSwift,
        TrustChoice::HostRust,
        TrustChoice::HostSwift,
    ]
    .into_iter()
    .find(|choice| mode.allows(*choice) && choice.eligible(index, swift))
}

pub(in crate::ui) const UNSUPPORTED: &str =
    "No supported language server for this snapshot in the selected mode. Using syntax only.";

pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    package: SwiftPackage,
    mode: crate::settings::LspMode,
) -> TrustBannerEvent {
    let mut event = TrustBannerEvent::None;
    let visuals = ui.visuals();
    let (title, accent) = match mode {
        crate::settings::LspMode::Container => (BANNER_TITLE, visuals.warn_fg_color),
        crate::settings::LspMode::Host => (
            "Host mode · Rust or Swift",
            if visuals.dark_mode {
                egui::Color32::from_rgb(255, 130, 120)
            } else {
                visuals.error_fg_color
            },
        ),
    };
    let fill = visuals.extreme_bg_color.lerp_to_gamma(accent, 0.10);
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.5, accent))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some((glyph, font)) = phosphor_icon("shield-warning") {
                    ui.label(egui::RichText::new(glyph.to_string()).font(font).color(accent));
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(title).strong().color(accent));
                    if mode == crate::settings::LspMode::Host {
                        ui.colored_label(ui.visuals().strong_text_color(), banner_body(package));
                    } else {
                        ui.colored_label(
                            ui.visuals().strong_text_color(),
                            "Builds download tools and request locked crates by name and version. Analysis runs offline.",
                        );
                    }
                });
                if ui.button(labeled_icon("eye", SYNTAX_ONLY)).clicked() {
                    event = TrustBannerEvent::Syntax;
                }
                if ui.button(labeled_icon("shield-check", "Trust the project"))
                    .on_hover_text("Start analysis for this snapshot once indexing finishes. Change the mode in Settings.")
                    .clicked() {
                    event = TrustBannerEvent::Trust;
                }
            });
        });
    event
}

impl TrustChoice {
    pub(in crate::ui) fn eligible(
        self,
        index: &crate::symbols::SymbolIndex,
        swift: SwiftBuildDescription,
    ) -> bool {
        if self == Self::IsolatedSwift {
            return index.swift_sources_available();
        }
        self.provider()
            .is_some_and(|kind| crate::analysis::providers::Provider::eligible(kind, index, swift))
    }
}

impl crate::settings::LspMode {
    pub(in crate::ui) fn allows(self, choice: TrustChoice) -> bool {
        match choice {
            TrustChoice::Ask | TrustChoice::Syntax | TrustChoice::Pending => true,
            TrustChoice::IsolatedRust | TrustChoice::IsolatedSwift => self == Self::Container,
            TrustChoice::HostRust | TrustChoice::HostSwift => self == Self::Host,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn swift_container_needs_no_project_build_description() {
        use crate::settings::LspMode;
        let dir = crate::test_support::TempDir::with_files(
            "swift-container",
            &[("App.swift", "func demo() {}")],
        );
        let index = crate::symbols::index_repo(&dir);
        let swift = super::SwiftBuildDescription::Absent;
        let choice =
            super::provider_for(LspMode::Container, &index, swift).expect("isolated Swift");
        assert_eq!(
            choice.provider(),
            Some(crate::analysis::AnalyzerKind::Swift)
        );
        assert!(!LspMode::Host.allows(choice));
        assert_eq!(super::provider_for(LspMode::Host, &index, swift), None);
    }

    #[test]
    fn trust_banner_has_a_contrasting_warning_border_in_both_themes() {
        use crate::settings::{LspMode, ThemeChoice, UserSettings};
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let ctx = egui::Context::default();
            crate::ui::appearance::apply_style(
                &ctx,
                &UserSettings {
                    theme,
                    ..Default::default()
                },
                &[],
            );
            let mut borders = Vec::new();
            for mode in [LspMode::Container, LspMode::Host] {
                let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                    super::show(ui, super::SwiftPackage::Absent, mode);
                });
                frame.textures_delta.clear();
                let banner = frame
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.rect.height() > 35.0
                                && rect.stroke.width >= 1.0
                                && rect.stroke.color.r() > rect.stroke.color.b() =>
                        {
                            Some(rect)
                        }
                        _ => None,
                    })
                    .expect("visible warm-colored warning border");
                let luminance = |color| {
                    let c = egui::Rgba::from(color);
                    c.r() * 0.2126 + c.g() * 0.7152 + c.b() * 0.0722 + 0.05
                };
                let fg = luminance(banner.stroke.color);
                let bg = luminance(banner.fill);
                assert!(fg.max(bg) / fg.min(bg) >= 4.5);
                borders.push(banner.stroke.color);
            }
            assert_ne!(borders[0], borders[1]);
        }
    }

    #[test]
    fn banner_explains_host_permissions_and_swift_preparation() {
        for package in [super::SwiftPackage::Absent, super::SwiftPackage::Present] {
            let body = super::banner_body(package);
            assert!(body.contains("run project code"));
            assert!(body.contains("network"));
            assert_eq!(
                body.contains("package plugins"),
                package == super::SwiftPackage::Present
            );
        }
    }
    #[test]
    fn banner_clicks_return_the_choice_the_user_saw() {
        use super::TrustBannerEvent;

        for label in ["Trust the project", super::SYNTAX_ONLY] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut event = TrustBannerEvent::None;
            let mut frame = |events| {
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        event = super::show(
                            ui,
                            super::SwiftPackage::Absent,
                            crate::settings::LspMode::Container,
                        );
                    },
                )
            };
            let output = frame(Vec::new());
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().ends_with(label) => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .expect("trust choice is visible");
            output.drop_without_applying_deltas();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![
                egui::Event::PointerMoved(pos),
                button(true),
                button(false),
            ])
            .drop_without_applying_deltas();
            assert!(
                matches!(
                    (label, event),
                    ("Trust the project", TrustBannerEvent::Trust)
                        | (super::SYNTAX_ONLY, TrustBannerEvent::Syntax)
                ),
                "wrong trust choice for {label}"
            );
        }
    }
}
