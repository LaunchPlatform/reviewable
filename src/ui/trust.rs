//! The first-open banner. Names from the files until the project is trusted.

use super::kit::phosphor_icon;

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

/// Whether SourceKit-LSP has a build description it can index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SwiftBuildDescription {
    Absent,
    /// The revision being reviewed has a build description. The checked-out files do not.
    ReviewOnly,
    Present,
}

pub(in crate::ui) const BANNER_TITLE: &str = "Trust this project?";
pub(in crate::ui) const TRUST_PROJECT: &str = "Trust project";
pub(in crate::ui) const SYNTAX_ONLY: &str = "Syntax only";
pub(in crate::ui) const USE_SYNTAX_ONLY: &str = "Use syntax only";
pub(in crate::ui) const SYNTAX_STATUS: &str = "Trust status: Syntax only";
pub(in crate::ui) const TRUSTED_STATUS: &str = "Trust status: Trusted";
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
            "Names and modules come from the files as written. Trusting this project also resolves imports, types, and macros. Build scripts and procedural macros stay off."
        }
        SwiftPackage::Present => {
            "Names and modules come from the files as written. Trusting this project also resolves imports, types, and macros. Build scripts and procedural macros stay off. Trust prepares the package from Package.resolved and can run package plugins."
        }
    }
}

/// Paint the current trust mode. The label is the mode, not the switch.
pub(in crate::ui) fn show_status(ui: &mut egui::Ui, choice: crate::analysis::TrustChoice) {
    let (icon, label, tip) = match choice {
        crate::analysis::TrustChoice::Trusted => (
            "shield-check",
            TRUSTED_STATUS,
            "Trusted lets the language server resolve imports, types, and calls.",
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

pub(in crate::ui) fn show(ui: &mut egui::Ui, package: SwiftPackage) -> TrustBannerEvent {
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
                if ui.button(TRUST_PROJECT).clicked() {
                    event = TrustBannerEvent::Trust;
                }
                if ui.button(SYNTAX_ONLY).clicked() {
                    event = TrustBannerEvent::Syntax;
                }
            });
        });
    event
}

#[cfg(test)]
mod tests {
    #[test]
    fn banner_explains_what_trust_adds() {
        let body = super::banner_body(super::SwiftPackage::Absent);
        assert!(body.contains("imports"));
        assert!(body.contains("macros"));
        assert!(!body.to_lowercase().contains("rust-analyzer"));
        assert!(!body.to_lowercase().contains("parser"));
        assert!(!body.to_lowercase().contains("untrusted"));
        assert!(!body.contains("package plugins"));
    }

    #[test]
    fn banner_mentions_plugins_only_when_package_swift_is_present() {
        let body = super::banner_body(super::SwiftPackage::Present);
        assert!(body.contains("Package.resolved"), "{body}");
        assert!(body.contains("package plugins"), "{body}");
        assert!(!body.to_lowercase().contains("rust-analyzer"));
        assert!(!body.to_lowercase().contains("parser"));
        assert!(!body.to_lowercase().contains("untrusted"));
        let without = super::banner_body(super::SwiftPackage::Absent);
        assert!(!without.contains("package plugins"), "{without}");
    }

    #[test]
    fn banner_buttons_name_the_two_choices() {
        assert_eq!(super::TRUST_PROJECT, "Trust project");
        assert_eq!(super::SYNTAX_ONLY, "Syntax only");
        assert_eq!(super::USE_SYNTAX_ONLY, "Use syntax only");
        assert_eq!(super::SYNTAX_STATUS, "Trust status: Syntax only");
        assert_eq!(super::TRUSTED_STATUS, "Trust status: Trusted");
        assert!(crate::ui::kit::phosphor_icon("shield").is_some());
        assert!(crate::ui::kit::phosphor_icon("shield-check").is_some());
    }
}
