//! Window drop overlay and folder classification for OS drag-and-drop.
//!
//! Draws from borrowed props with no filesystem I/O during paint. The host
//! classifies hovered and dropped paths once per change and maps accepted
//! folders to `Cmd`.

use std::path::Path;
use std::path::PathBuf;

use super::kit::phosphor_icon;

const FOLDER_ICON: &str = "folder-open";
const WARNING_ICON: &str = "warning-circle";

/// What the user is currently hovering over the window during an OS drag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DropPreview {
    /// A single folder ready to be opened for review.
    Folder(PathBuf),
    /// A single dragged item whose filesystem path the OS did not expose yet.
    Unknown,
    /// A single dragged item that is not a folder (for example, a regular file).
    NotAFolder(PathBuf),
    /// More than one distinct item dragged at once.
    Multiple(usize),
}

/// Resolution of items released onto the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DropOutcome {
    /// Open this dropped folder for review.
    OpenFolder(PathBuf),
    /// Explain why the drop was rejected; keep any open review session intact.
    Rejected(String),
}

pub(in crate::ui) struct DropOverlayProps<'a> {
    /// Screen rectangle the overlay covers (the window viewport in the app, or the story stage).
    pub rect: egui::Rect,
    /// What the user is hovering.
    pub preview: &'a DropPreview,
}

/// Pure path-level classification of hovered items with no filesystem I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum HoveredCandidate {
    /// One concrete path whose directory status should be probed off the UI thread.
    Single(PathBuf),
    /// One dragged item whose filesystem path the OS did not expose yet.
    Unknown,
    /// More than one distinct item dragged at once.
    Multiple(usize),
}

/// Pure path-level classification of dropped items with no filesystem I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DroppedCandidate {
    /// One concrete path to validate and open on a background thread.
    Single(PathBuf),
    /// Drop can be rejected immediately without touching disk.
    Rejected(String),
}

/// Classifies `files` currently hovered over the window without performing disk I/O.
///
/// Deduplicates repeated identical paths that some windowing backends emit while dragging.
pub(in crate::ui) fn classify_hovered_paths(
    files: &[egui::HoveredFile],
) -> Option<HoveredCandidate> {
    if files.is_empty() {
        return None;
    }

    let mut distinct_paths: Vec<&Path> = Vec::new();
    let mut unknown_count = 0usize;

    for file in files {
        match file.path.as_deref() {
            Some(path) if !path.as_os_str().is_empty() => {
                if !distinct_paths.contains(&path) {
                    distinct_paths.push(path);
                }
            }
            _ => {
                unknown_count += 1;
            }
        }
    }

    let total = distinct_paths.len() + unknown_count;
    if total > 1 {
        return Some(HoveredCandidate::Multiple(total));
    }

    match distinct_paths.first().copied() {
        Some(path) => Some(HoveredCandidate::Single(path.to_path_buf())),
        None => Some(HoveredCandidate::Unknown),
    }
}

/// Classifies `files` currently hovered over the window using `is_dir`.
#[cfg(test)]
pub(in crate::ui) fn classify_hovered<F>(
    files: &[egui::HoveredFile],
    mut is_dir: F,
) -> Option<DropPreview>
where
    F: FnMut(&Path) -> bool,
{
    match classify_hovered_paths(files)? {
        HoveredCandidate::Multiple(count) => Some(DropPreview::Multiple(count)),
        HoveredCandidate::Unknown => Some(DropPreview::Unknown),
        HoveredCandidate::Single(path) if is_dir(&path) => Some(DropPreview::Folder(path)),
        HoveredCandidate::Single(path) => Some(DropPreview::NotAFolder(path)),
    }
}

/// Classifies paths released onto the window without performing disk I/O.
pub(in crate::ui) fn resolve_dropped_paths(paths: &[PathBuf]) -> Option<DroppedCandidate> {
    if paths.is_empty() {
        return None;
    }

    let mut distinct: Vec<&Path> = Vec::new();
    let mut empty_count = 0usize;

    for path in paths {
        if path.as_os_str().is_empty() {
            empty_count += 1;
        } else if !distinct.contains(&path.as_path()) {
            distinct.push(path.as_path());
        }
    }

    if distinct.len() + empty_count > 1 {
        return Some(DroppedCandidate::Rejected(
            "Drop one folder at a time to open for review.".to_owned(),
        ));
    }

    let Some(path) = distinct.first().copied() else {
        return Some(DroppedCandidate::Rejected(
            "Dropped item has no local folder path.".to_owned(),
        ));
    };

    Some(DroppedCandidate::Single(path.to_path_buf()))
}

/// Validates on a worker thread that a dropped path exists and is a folder.
pub(in crate::ui) fn validate_dropped_folder(path: &Path) -> Result<(), String> {
    validate_dropped_folder_with(path, Path::exists, Path::is_dir)
}

fn validate_dropped_folder_with<E, D>(
    path: &Path,
    mut exists: E,
    mut is_dir: D,
) -> Result<(), String>
where
    E: FnMut(&Path) -> bool,
    D: FnMut(&Path) -> bool,
{
    if is_dir(path) {
        Ok(())
    } else if !exists(path) {
        Err(format!("Dropped folder does not exist: {}", path.display()))
    } else {
        Err(format!(
            "Drop a folder to open for review ({} is not a folder).",
            item_name(path)
        ))
    }
}

/// Resolves paths released onto the window into either a folder to open or a rejection message.
#[cfg(test)]
pub(in crate::ui) fn resolve_dropped<E, D>(
    paths: &[PathBuf],
    exists: E,
    is_dir: D,
) -> Option<DropOutcome>
where
    E: FnMut(&Path) -> bool,
    D: FnMut(&Path) -> bool,
{
    match resolve_dropped_paths(paths)? {
        DroppedCandidate::Rejected(message) => Some(DropOutcome::Rejected(message)),
        DroppedCandidate::Single(path) => match validate_dropped_folder_with(&path, exists, is_dir)
        {
            Ok(()) => Some(DropOutcome::OpenFolder(path)),
            Err(message) => Some(DropOutcome::Rejected(message)),
        },
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Accept,
    Reject,
}

impl Tone {
    fn accent(self, visuals: &egui::Visuals) -> egui::Color32 {
        match (self, visuals.dark_mode) {
            (Self::Accept, true) => egui::Color32::from_rgb(110, 175, 255),
            (Self::Accept, false) => egui::Color32::from_rgb(28, 102, 210),
            (Self::Reject, true) => egui::Color32::from_rgb(245, 190, 100),
            (Self::Reject, false) => egui::Color32::from_rgb(185, 105, 15),
        }
    }

    fn wash(self, visuals: &egui::Visuals) -> egui::Color32 {
        let color = self.accent(visuals);
        let alpha = if visuals.dark_mode { 22 } else { 18 };
        egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
    }

    fn icon_name(self) -> &'static str {
        match self {
            Self::Accept => FOLDER_ICON,
            Self::Reject => WARNING_ICON,
        }
    }
}

pub(in crate::ui) fn show(ui: &egui::Ui, props: &DropOverlayProps<'_>) {
    if props.rect.width() < 1.0 || props.rect.height() < 1.0 {
        return;
    }

    let tone = match props.preview {
        DropPreview::Folder(_) | DropPreview::Unknown => Tone::Accept,
        DropPreview::NotAFolder(_) | DropPreview::Multiple(_) => Tone::Reject,
    };

    let inset = (props.rect.width().min(props.rect.height()) * 0.04).clamp(6.0, 16.0);
    let frame_rect = props.rect.shrink(inset);
    let card_max_w = (frame_rect.width() - 32.0).clamp(120.0, 480.0);

    egui::Area::new(ui.make_persistent_id("drop-overlay"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(frame_rect.center())
        .constrain_to(frame_rect)
        .show(ui.ctx(), |ui| {
            let visuals = ui.visuals();
            let scrim = if visuals.dark_mode {
                egui::Color32::from_rgba_unmultiplied(12, 16, 22, 185)
            } else {
                egui::Color32::from_rgba_unmultiplied(245, 247, 250, 195)
            };
            let accent = tone.accent(visuals);
            let wash = tone.wash(visuals);

            let backdrop = ui.painter().with_clip_rect(props.rect);
            backdrop.rect_filled(props.rect, 0.0, scrim);
            backdrop.rect(
                frame_rect,
                12.0,
                wash,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );

            egui::Frame::window(ui.style())
                .stroke(egui::Stroke::new(1.5, accent))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(24, 18))
                .show(ui, |ui| {
                    ui.set_max_width(card_max_w);
                    ui.vertical_centered(|ui| {
                        paint_card_contents(ui, props.preview, tone, accent);
                    });
                });
        });
}

fn paint_card_contents(
    ui: &mut egui::Ui,
    preview: &DropPreview,
    tone: Tone,
    accent: egui::Color32,
) {
    if let Some((glyph, mut font)) = phosphor_icon(tone.icon_name()) {
        font.size = 28.0;
        ui.label(
            egui::RichText::new(glyph.to_string())
                .font(font)
                .color(accent),
        );
        ui.add_space(6.0);
    }

    match preview {
        DropPreview::Folder(path) => {
            ui.label(
                egui::RichText::new("Drop folder to open for review")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(6.0);
            ui.label(egui::RichText::new(item_name(path)).strong());
            ui.label(
                egui::RichText::new(path.display().to_string())
                    .monospace()
                    .small()
                    .weak(),
            );
        }
        DropPreview::Unknown => {
            ui.label(
                egui::RichText::new("Drop folder to open for review")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Release to open the dropped folder.").weak());
        }
        DropPreview::NotAFolder(path) => {
            ui.label(
                egui::RichText::new("Drop a folder to open for review")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(egui::RichText::new(format!("{} is not a folder.", item_name(path))).weak());
        }
        DropPreview::Multiple(count) => {
            ui.label(
                egui::RichText::new("Drop one folder at a time")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "Reviewable opens one folder per window ({count} items dragged)."
                ))
                .weak(),
            );
        }
    }
}

fn item_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::Path;
    use std::path::PathBuf;

    use super::DropOutcome;
    use super::DropOverlayProps;
    use super::DropPreview;
    use super::FOLDER_ICON;
    use super::WARNING_ICON;
    use super::classify_hovered;
    use super::resolve_dropped;

    fn hovered(path: Option<&str>) -> egui::HoveredFile {
        egui::HoveredFile {
            path: path.map(PathBuf::from),
            ..Default::default()
        }
    }

    #[test]
    fn classify_hovered_handles_empty_folder_file_unknown_and_duplicates() {
        assert_eq!(classify_hovered(&[], |_| true), None);

        let repo = PathBuf::from("/work/reviewable");
        assert_eq!(
            classify_hovered(&[hovered(Some("/work/reviewable"))], |p| p == repo),
            Some(DropPreview::Folder(repo.clone()))
        );
        // Repeated HoveredFile events for the same path collapse to one folder.
        assert_eq!(
            classify_hovered(
                &[
                    hovered(Some("/work/reviewable")),
                    hovered(Some("/work/reviewable")),
                ],
                |p| p == repo
            ),
            Some(DropPreview::Folder(repo))
        );

        let file = PathBuf::from("/work/reviewable/README.md");
        assert_eq!(
            classify_hovered(&[hovered(Some("/work/reviewable/README.md"))], |_| false),
            Some(DropPreview::NotAFolder(file))
        );

        assert_eq!(
            classify_hovered(&[hovered(None)], |_| false),
            Some(DropPreview::Unknown)
        );
        assert_eq!(
            classify_hovered(&[hovered(Some(""))], |_| false),
            Some(DropPreview::Unknown)
        );

        assert_eq!(
            classify_hovered(
                &[hovered(Some("/work/one")), hovered(Some("/work/two"))],
                |_| true
            ),
            Some(DropPreview::Multiple(2))
        );
        assert_eq!(
            classify_hovered(&[hovered(None), hovered(None)], |_| true),
            Some(DropPreview::Multiple(2))
        );
    }

    #[test]
    fn resolve_dropped_accepts_a_single_folder_and_rejects_other_drops() {
        assert_eq!(resolve_dropped(&[], |_| true, |_| true), None);

        let repo = PathBuf::from("/work/reviewable");
        assert_eq!(
            resolve_dropped(std::slice::from_ref(&repo), |_| true, |p| p == repo),
            Some(DropOutcome::OpenFolder(repo.clone()))
        );
        // Duplicate identical paths resolve to the single folder.
        assert_eq!(
            resolve_dropped(&[repo.clone(), repo.clone()], |_| true, |p| p == repo),
            Some(DropOutcome::OpenFolder(repo))
        );

        let file = PathBuf::from("/work/reviewable/Cargo.toml");
        assert_eq!(
            resolve_dropped(std::slice::from_ref(&file), |_| true, |_| false),
            Some(DropOutcome::Rejected(
                "Drop a folder to open for review (Cargo.toml is not a folder).".to_owned()
            ))
        );

        let missing = PathBuf::from("/work/deleted-dir");
        assert_eq!(
            resolve_dropped(std::slice::from_ref(&missing), |_| false, |_| false),
            Some(DropOutcome::Rejected(
                "Dropped folder does not exist: /work/deleted-dir".to_owned()
            ))
        );

        assert_eq!(
            resolve_dropped(&[PathBuf::new()], |_| false, |_| false),
            Some(DropOutcome::Rejected(
                "Dropped item has no local folder path.".to_owned()
            ))
        );

        assert_eq!(
            resolve_dropped(
                &[PathBuf::from("/work/a"), PathBuf::from("/work/b")],
                |_| true,
                |_| true
            ),
            Some(DropOutcome::Rejected(
                "Drop one folder at a time to open for review.".to_owned()
            ))
        );
    }

    #[test]
    fn overlay_icons_exist_and_all_states_paint_in_dark_and_light_mode() {
        assert!(
            crate::ui::kit::phosphor_icon(FOLDER_ICON).is_some(),
            "missing phosphor icon {FOLDER_ICON}"
        );
        assert!(
            crate::ui::kit::phosphor_icon(WARNING_ICON).is_some(),
            "missing phosphor icon {WARNING_ICON}"
        );

        let previews = [
            (
                DropPreview::Folder(PathBuf::from("/home/ada/code/reviewable")),
                "Drop folder to open for review",
            ),
            (DropPreview::Unknown, "Drop folder to open for review"),
            (
                DropPreview::NotAFolder(PathBuf::from("/home/ada/code/reviewable/Cargo.toml")),
                "Cargo.toml is not a folder.",
            ),
            (DropPreview::Multiple(3), "Drop one folder at a time"),
        ];

        for dark in [true, false] {
            for (preview, expected_text) in &previews {
                let ctx = egui::Context::default();
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                crate::ui::kit::install_fonts(&ctx);
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
                let mut texts = Vec::new();
                for frame in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(rect),
                        time: Some(f64::from(frame) * 0.05),
                        ..Default::default()
                    };
                    let output = ctx.run_ui(input, |ui| {
                        super::show(ui, &DropOverlayProps { rect, preview });
                    });
                    texts.clear();
                    for clipped in &output.shapes {
                        collect_text(&clipped.shape, &mut texts);
                    }
                    output.drop_without_applying_deltas();
                }
                assert!(
                    texts.iter().any(|text| text.contains(expected_text)),
                    "overlay should paint {expected_text:?} for {preview:?}, got {texts:?}"
                );
            }
        }
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_dropped_accepts_a_symlink_to_a_folder() {
        let dir = crate::test_support::TempDir::with_files("drop-symlink", &[("repo/a.txt", "")]);
        let link = dir.join("repo-link");
        std::os::unix::fs::symlink(dir.join("repo"), &link).unwrap();
        let outcome = resolve_dropped(std::slice::from_ref(&link), Path::exists, Path::is_dir);
        assert_eq!(outcome, Some(DropOutcome::OpenFolder(link)));
    }
}
