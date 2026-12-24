//! The "About Reviewable" dialog and the bottom-bar version button that opens it.

use super::kit::phosphor_icon;
use crate::ui::kit;

/// Application copyright notice matching `LICENSE`.
pub(in crate::ui) const COPYRIGHT: &str = "Copyright (c) 2026 Launch Platform LLC";

/// Full license text bundled from the repository root `LICENSE`.
const LICENSE_TEXT: &str = include_str!("../../LICENSE");

/// Seti UI file-type icon attribution bundled from `assets/icons/seti/NOTICE`.
const SETI_NOTICE: &str = include_str!("../../assets/icons/seti/NOTICE");

/// Short description shown in the About dialog explaining what Reviewable is for.
const APP_OVERVIEW: &str = "\
Reviewable is a desktop code review tool. Open a local Git repository to read unified or split diffs, browse files, and inspect \
definitions and call paths offline. Connect GitHub to comment on pull requests, reply \
to threads, and submit reviews.";

/// Core technologies listed in the About dialog's basic info section.
const TECH_STACK: &str = "Rust, egui, gitoxide, Tree-sitter";

/// Third-party icon and font notices shown alongside the main MIT license.
const THIRD_PARTY_SUMMARY: &str = "\
Phosphor Icons via iconflow (MIT License)\n\
Seti UI file-type icons (MIT License, Copyright (c) 2014 Jesse Weed)\n\
tree-sitter-swift (MIT License)";

/// Metadata painted by the About dialog.
pub(in crate::ui) struct AboutProps<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub summary: &'a str,
    pub overview: &'a str,
    pub author: &'a str,
    pub copyright: &'a str,
    pub license: &'a str,
    pub license_text: &'a str,
    pub third_party_summary: &'a str,
    pub third_party_notice: &'a str,
    pub repository: &'a str,
    pub os: &'a str,
    pub arch: &'a str,
    pub stack: &'a str,
}

impl AboutProps<'static> {
    /// Compile-time metadata for this Reviewable build.
    pub(in crate::ui) const fn current() -> Self {
        Self {
            name: "Reviewable",
            version: env!("CARGO_PKG_VERSION"),
            summary: env!("CARGO_PKG_DESCRIPTION"),
            overview: APP_OVERVIEW,
            author: env!("CARGO_PKG_AUTHORS"),
            copyright: COPYRIGHT,
            license: env!("CARGO_PKG_LICENSE"),
            license_text: LICENSE_TEXT,
            third_party_summary: THIRD_PARTY_SUMMARY,
            third_party_notice: SETI_NOTICE,
            repository: env!("CARGO_PKG_REPOSITORY"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            stack: TECH_STACK,
        }
    }
}

/// Event emitted by the About dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum AboutEvent {
    Close,
}

/// Event emitted by the bottom-bar version button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum VersionBadgeEvent {
    Clicked,
}

/// Formats the short version label shown in the bottom bar (for example `v0.0.3`).
pub(in crate::ui) fn version_label(version: &str) -> String {
    format!("v{version}")
}

/// Marks preview builds on the version button and reveals their target on hover.
pub(in crate::ui) fn show_version_button(
    ui: &mut egui::Ui,
    version: &str,
    preview: Option<&str>,
) -> Option<VersionBadgeEvent> {
    let button = if preview.is_some() {
        let label = egui::RichText::new(format!("{} · Preview", version_label(version)))
            .color(egui::Color32::BLACK);
        egui::Button::new(label)
            .fill(egui::Color32::from_rgb(255, 191, 47))
            .stroke(egui::Stroke::NONE)
    } else {
        egui::Button::new(version_label(version)).frame_when_inactive(false)
    };
    let response = ui
        .add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            if let Some(identity) = preview {
                ui.label(identity);
            }
            ui.label("About Reviewable");
        });
    response.clicked().then_some(VersionBadgeEvent::Clicked)
}

/// Draws the "About Reviewable" dialog window.
pub(in crate::ui) fn show(ui: &egui::Ui, props: &AboutProps<'_>) -> Option<AboutEvent> {
    let mut event = None;
    let mut open = true;
    let author = format_authors(props.author);
    let platform = format_platform(props.os, props.arch);

    egui::Window::new(format!("About {}", props.name))
        .id(ui.make_persistent_id("about-window"))
        .constrain_to(ui.clip_rect().intersect(ui.ctx().content_rect()))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .show(ui.ctx(), |ui| {
            paint_header(ui, props);
            ui.add_space(6.0);
            ui.label(props.overview);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            paint_details_grid(ui, props, &author, &platform);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            paint_license_section(ui, props);
            ui.add_space(8.0);
            paint_footer(ui, props, &author, &platform, &mut event);
        });

    if !open {
        event = Some(AboutEvent::Close);
    }
    event
}

fn paint_header(ui: &mut egui::Ui, props: &AboutProps<'_>) {
    ui.horizontal(|ui| {
        if let Some((glyph, font)) = phosphor_icon("git-diff") {
            ui.label(egui::RichText::new(glyph.to_string()).font(font));
        }
        ui.label(egui::RichText::new(props.name).heading().strong());
        ui.label(
            egui::RichText::new(version_label(props.version))
                .monospace()
                .weak(),
        );
    });
    if !props.summary.is_empty() {
        ui.label(egui::RichText::new(props.summary).weak());
    }
}

fn paint_details_grid(ui: &mut egui::Ui, props: &AboutProps<'_>, author: &str, platform: &str) {
    egui::Grid::new(ui.make_persistent_id("about-details"))
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            detail_key(ui, "Version");
            ui.monospace(version_label(props.version));
            ui.end_row();

            detail_key(ui, "Author");
            ui.label(author);
            ui.end_row();

            detail_key(ui, "Copyright");
            ui.label(props.copyright);
            ui.end_row();

            detail_key(ui, "License");
            ui.label(props.license);
            ui.end_row();

            detail_key(ui, "Repository");
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink(props.repository)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if ui
                    .add(kit::small_button("Copy"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Copy repository URL")
                    .clicked()
                {
                    ui.ctx().copy_text(props.repository.to_owned());
                }
            });
            ui.end_row();

            detail_key(ui, "Platform");
            ui.monospace(platform);
            ui.end_row();

            detail_key(ui, "Built with");
            ui.label(props.stack);
            ui.end_row();
        });
}

fn detail_key(ui: &mut egui::Ui, label: &str) {
    ui.label(egui::RichText::new(label).strong());
}

fn paint_license_section(ui: &mut egui::Ui, props: &AboutProps<'_>) {
    egui::CollapsingHeader::new("License & third-party notices")
        .id_salt(ui.make_persistent_id("about-license-header"))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(ui.make_persistent_id("about-license-scroll"))
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(props.license_text.trim())
                            .monospace()
                            .small(),
                    );
                    if !props.third_party_summary.is_empty() {
                        ui.add_space(6.0);
                        ui.separator();
                        ui.label(egui::RichText::new("Third-party icons").strong());
                        ui.label(props.third_party_summary);
                    }
                    if !props.third_party_notice.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(props.third_party_notice.trim())
                                .monospace()
                                .small(),
                        );
                    }
                });
        });
}

fn paint_footer(
    ui: &mut egui::Ui,
    props: &AboutProps<'_>,
    author: &str,
    platform: &str,
    event: &mut Option<AboutEvent>,
) {
    ui.horizontal(|ui| {
        if ui
            .add(kit::button("Copy info"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Copy version and app details to clipboard")
            .clicked()
        {
            ui.ctx()
                .copy_text(clipboard_summary(props, author, platform));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(kit::button("Close"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *event = Some(AboutEvent::Close);
            }
        });
    });
}

fn format_authors(raw: &str) -> String {
    let joined: Vec<&str> = raw
        .split(':')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if joined.is_empty() {
        "Launch Platform LLC".to_owned()
    } else {
        joined.join(", ")
    }
}

fn format_platform(os: &str, arch: &str) -> String {
    let os_name = match os {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        other => other,
    };
    format!("{os_name} ({arch})")
}

fn clipboard_summary(props: &AboutProps<'_>, author: &str, platform: &str) -> String {
    format!(
        "{name} {ver}\n\
         Author: {author}\n\
         Copyright: {copyright}\n\
         License: {license}\n\
         Repository: {repo}\n\
         Platform: {platform}",
        name = props.name,
        ver = version_label(props.version),
        copyright = props.copyright,
        license = props.license,
        repo = props.repository,
    )
}

#[cfg(test)]
mod tests {
    use super::AboutProps;
    use super::COPYRIGHT;
    use super::LICENSE_TEXT;
    use super::clipboard_summary;
    use super::format_authors;
    use super::format_platform;
    use super::version_label;

    #[test]
    fn current_props_match_cargo_and_license_metadata() {
        let props = AboutProps::current();
        assert_eq!(props.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(props.license, env!("CARGO_PKG_LICENSE"));
        assert_eq!(props.repository, env!("CARGO_PKG_REPOSITORY"));
        assert!(
            LICENSE_TEXT.contains(COPYRIGHT),
            "copyright line must match LICENSE"
        );
        assert!(!props.overview.is_empty(), "app overview must be populated");
        assert!(!props.author.is_empty(), "author must be populated");
    }

    #[test]
    fn author_and_platform_formatting_handles_common_inputs() {
        assert_eq!(format_authors("Alice:Bob"), "Alice, Bob");
        assert_eq!(format_authors("Launch Platform LLC"), "Launch Platform LLC");
        assert_eq!(format_authors(""), "Launch Platform LLC");
        assert_eq!(format_platform("macos", "aarch64"), "macOS (aarch64)");
        assert_eq!(format_platform("linux", "x86_64"), "Linux (x86_64)");
        assert_eq!(format_platform("windows", "x86_64"), "Windows (x86_64)");
        assert_eq!(version_label("0.0.3"), "v0.0.3");
    }

    #[test]
    fn clipboard_summary_includes_key_about_fields() {
        let props = AboutProps::current();
        let author = format_authors(props.author);
        let platform = format_platform(props.os, props.arch);
        let summary = clipboard_summary(&props, &author, &platform);
        assert!(summary.contains(&version_label(props.version)));
        assert!(summary.contains(&author));
        assert!(summary.contains(props.copyright));
        assert!(summary.contains(props.license));
        assert!(summary.contains(props.repository));
        assert!(summary.contains(&platform));
    }
}
