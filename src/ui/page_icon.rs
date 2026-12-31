//! Icon selection for navigation targets, independent of their display labels.

use super::file_icons::{EntryKind, FileIcon, SETI_FAMILY, file_icon, icon_glyph_and_color};
use crate::shell::{InternalPage, ViewKind, ViewSnapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PageIcon {
    File(FileIcon),
    Phosphor(char, egui::FontFamily),
}

impl PageIcon {
    pub(super) fn of(view: &ViewSnapshot) -> Option<Self> {
        match view.kind {
            ViewKind::Internal(page) => Self::internal(page),
            ViewKind::PullReview(n) | ViewKind::PullCommits(n) | ViewKind::PullDiff(n) => {
                Self::internal(InternalPage::PullRequest(n))
            }
            ViewKind::File | ViewKind::Diff => {
                (!view.path.is_empty()).then(|| Self::File(file_icon(&view.path, EntryKind::File)))
            }
            ViewKind::None => None,
        }
    }

    pub(super) fn internal(page: InternalPage) -> Option<Self> {
        Self::phosphor(super::kit::page_icon(page))
    }

    pub(super) fn phosphor(name: &str) -> Option<Self> {
        let (glyph, font) = super::kit::phosphor_icon(name)?;
        Some(Self::Phosphor(glyph, font.family))
    }

    pub(super) fn glyph(
        &self,
        ui: &egui::Ui,
        size: f32,
        foreground: egui::Color32,
    ) -> (char, egui::FontId, egui::Color32) {
        match self {
            Self::File(icon) => {
                let (glyph, color) = icon_glyph_and_color(ui, *icon);
                let font = egui::FontId::new(size, egui::FontFamily::Name(SETI_FAMILY.into()));
                (glyph, font, color)
            }
            Self::Phosphor(glyph, family) => {
                (*glyph, egui::FontId::new(size, family.clone()), foreground)
            }
        }
    }

    pub(super) fn rich_text(&self, ui: &egui::Ui, size: f32) -> egui::RichText {
        let (glyph, font, color) = self.glyph(ui, size, egui::Color32::PLACEHOLDER);
        let text = egui::RichText::new(glyph.to_string()).font(font);
        if color == egui::Color32::PLACEHOLDER {
            text
        } else {
            text.color(color)
        }
    }

    pub(super) fn label(&self, ui: &egui::Ui, text: &str) -> egui::text::LayoutJob {
        let size = egui::TextStyle::Button.resolve(ui.style()).size;
        let (glyph, font, color) = self.glyph(ui, size, egui::Color32::PLACEHOLDER);
        super::kit::icon_label(ui, glyph, font, color, text)
    }
}
