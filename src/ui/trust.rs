//! View-only defaults and explicit, snapshot-scoped analysis choices.

use super::kit::phosphor_icon;
use crate::analysis::TrustChoice;

pub(in crate::ui) enum TrustBannerEvent {
    None,
    Select(TrustChoice),
    Syntax,
}

/// Whether the open repository has a `Package.swift`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SwiftPackage {
    Absent,
    Present,
}

pub(in crate::ui) use crate::analysis::providers::SwiftBuildDescription;

pub(in crate::ui) const BANNER_TITLE: &str = "Choose analysis for this snapshot";
pub(in crate::ui) const TRUST_PROJECT: &str = "Analysis…";
pub(in crate::ui) const SYNTAX_ONLY: &str = "View only";
pub(in crate::ui) const USE_SYNTAX_ONLY: &str = "Use view only";
pub(in crate::ui) const SYNTAX_STATUS: &str = "View only";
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
            "View only keeps language servers off. Docker analyzes Rust source offline. Host tools can run project code, read or change your files and use the network."
        }
        SwiftPackage::Present => {
            "View only keeps language servers off. Docker analyzes Rust source offline. Host tools can run project code, read or change your files and use the network. Swift may run package plugins."
        }
    }
}

/// Paint the current trust mode. The label is the mode, not the switch.
pub(in crate::ui) fn show_status(ui: &mut egui::Ui, choice: crate::analysis::TrustChoice) {
    let (icon, label, tip) = match choice {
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
        TrustChoice::IsolatedRust => (
            "shield",
            "Rust · Docker",
            "Linux Rust snapshot. No checkout mount or network. Only syntax is available if Docker fails.",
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

const CHOICES: [(TrustChoice, &str, &str); 3] = [
    (
        TrustChoice::IsolatedRust,
        "Rust in Docker",
        "Requires a local worker image. Uses a Linux snapshot without external dependencies.",
    ),
    (
        TrustChoice::HostRust,
        "Run Rust on host",
        "Only for trusted code. Runs Rust tools on this checkout once.",
    ),
    (
        TrustChoice::HostSwift,
        "Run Swift on host",
        "Only for trusted code. Swift preparation can run plugins.",
    ),
];

pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    package: SwiftPackage,
    available: &[TrustChoice],
) -> TrustBannerEvent {
    let mut event = TrustBannerEvent::None;
    let fill = ui.visuals().extreme_bg_color;
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some((glyph, font)) = phosphor_icon("shield-warning") {
                    ui.label(egui::RichText::new(glyph.to_string()).font(font));
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(BANNER_TITLE).strong());
                    ui.label(banner_body(package));
                });
                if ui.button(SYNTAX_ONLY).clicked() {
                    event = TrustBannerEvent::Syntax;
                }
                for (choice, label, help) in CHOICES {
                    if ui
                        .add_enabled(available.contains(&choice), egui::Button::new(label))
                        .on_hover_text(help)
                        .on_disabled_hover_text(
                            "Requires an indexed project with matching sources and build support.",
                        )
                        .clicked()
                    {
                        event = TrustBannerEvent::Select(choice);
                    }
                }
            });
        });
    event
}

#[cfg(test)]
mod tests {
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
}
