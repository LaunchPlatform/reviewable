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
    Present,
}

pub(in crate::ui) const BANNER_TITLE: &str = "Trust this project?";
pub(in crate::ui) const TRUST_PROJECT: &str = "Trust project";
pub(in crate::ui) const SYNTAX_ONLY: &str = "Syntax only";
pub(in crate::ui) const USE_SYNTAX_ONLY: &str = "Use syntax only";
pub(in crate::ui) const TRUSTED: &str = "Trusted";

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
    }
}
