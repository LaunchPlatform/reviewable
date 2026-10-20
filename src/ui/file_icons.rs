//! File-tree icons from Seti UI (MIT).
//!
//! `assets/icons/seti/seti.svg` is the vector font. egui loads `seti.ttf` and
//! rasterizes the glyphs into its font atlas. The license and source commit
//! are in `assets/icons/seti/NOTICE`.

use std::path::Path;
use std::sync::Arc;

use reviewable_model::Lang;

use crate::index_files::language_of;

pub(super) const SETI_FAMILY: &str = "seti";

const SETI_TTF: &[u8] = include_bytes!("../../assets/icons/seti/seti.ttf");

/// Seti sidebar colors from `styles/ui-variables.less`.
const SETI_BLUE: egui::Color32 = egui::Color32::from_rgb(0x51, 0x9a, 0xba);
const SETI_BLUE_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0x1d, 0x5b, 0x91);
const SETI_YELLOW: egui::Color32 = egui::Color32::from_rgb(0xcb, 0xcb, 0x41);
const SETI_YELLOW_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0xa2, 0x85, 0x2f);
const SETI_RED: egui::Color32 = egui::Color32::from_rgb(0xcc, 0x3e, 0x44);
const SETI_GREY: egui::Color32 = egui::Color32::from_rgb(0x6d, 0x80, 0x86);
const SETI_WHITE: egui::Color32 = egui::Color32::from_rgb(0xd4, 0xd7, 0xd6);
const SETI_INK: egui::Color32 = egui::Color32::from_rgb(0x4d, 0x5a, 0x5e);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum FileIcon {
    Folder,
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    Java,
    C,
    File,
}

impl FileIcon {
    fn for_grammar(lang: Lang) -> Self {
        match lang {
            Lang::Rust => Self::Rust,
            Lang::Python => Self::Python,
            Lang::JavaScript => Self::JavaScript,
            Lang::TypeScript => Self::TypeScript,
            Lang::Tsx => Self::Tsx,
            Lang::Go => Self::Go,
            Lang::Java => Self::Java,
            Lang::C => Self::C,
        }
    }

    /// Private-use codepoint in the Seti font.
    fn glyph(self) -> char {
        match self {
            // folder
            Self::Folder => '\u{E032}',
            // rust
            Self::Rust => '\u{E082}',
            // python
            Self::Python => '\u{E07B}',
            // javascript
            Self::JavaScript => '\u{E051}',
            // typescript
            Self::TypeScript => '\u{E099}',
            // react, the Seti glyph for .tsx
            Self::Tsx => '\u{E07D}',
            // go2, the Seti glyph for .go
            Self::Go => '\u{E03A}',
            // java
            Self::Java => '\u{E050}',
            // c
            Self::C => '\u{E00C}',
            // default
            Self::File => '\u{E023}',
        }
    }

    fn color(self, dark_mode: bool) -> egui::Color32 {
        match self {
            Self::Folder | Self::Python | Self::TypeScript | Self::Tsx | Self::Go | Self::C => {
                if dark_mode {
                    SETI_BLUE
                } else {
                    SETI_BLUE_ON_LIGHT
                }
            }
            Self::JavaScript => {
                if dark_mode {
                    SETI_YELLOW
                } else {
                    SETI_YELLOW_ON_LIGHT
                }
            }
            Self::Java => SETI_RED,
            Self::Rust => SETI_GREY,
            Self::File => {
                if dark_mode {
                    SETI_WHITE
                } else {
                    SETI_INK
                }
            }
        }
    }
}

/// Icon for one tree row.
///
/// A directory is a folder. A file uses the grammar `language_of` selects
/// from its name and extension. Anything that grammar does not know uses the
/// generic file icon.
pub(super) fn file_icon(path: &str, is_dir: bool) -> FileIcon {
    if is_dir {
        return FileIcon::Folder;
    }
    match language_of(Path::new(path)) {
        Some(lang) => FileIcon::for_grammar(lang),
        None => FileIcon::File,
    }
}

pub(super) fn install_file_icon_font(definitions: &mut egui::FontDefinitions) {
    definitions.font_data.insert(
        SETI_FAMILY.to_owned(),
        Arc::new(egui::FontData::from_static(SETI_TTF)),
    );
    let fallbacks: Vec<String> = definitions.font_data.keys().cloned().collect();
    let family = definitions
        .families
        .entry(egui::FontFamily::Name(SETI_FAMILY.into()))
        .or_default();
    family.insert(0, SETI_FAMILY.to_owned());
    for fallback in fallbacks {
        if fallback != SETI_FAMILY {
            family.push(fallback);
        }
    }
}

/// One line: the type glyph, then the row label, at the sidebar's button size.
pub(super) fn icon_label(ui: &egui::Ui, icon: FileIcon, name: &str) -> egui::text::LayoutJob {
    let name_font = egui::TextStyle::Button.resolve(ui.style());
    let row_height = ui.ctx().fonts_mut(|fonts| fonts.row_height(&name_font));
    let icon_font = egui::FontId::new(name_font.size, egui::FontFamily::Name(SETI_FAMILY.into()));
    let mark = icon.glyph().to_string();
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &mark,
        0.0,
        egui::TextFormat {
            font_id: icon_font,
            color: icon.color(ui.visuals().dark_mode),
            valign: egui::Align::Center,
            line_height: Some(row_height),
            ..Default::default()
        },
    );
    job.append(
        name,
        ui.spacing().icon_spacing,
        egui::TextFormat {
            font_id: name_font,
            color: egui::Color32::PLACEHOLDER,
            valign: egui::Align::Center,
            line_height: Some(row_height),
            ..Default::default()
        },
    );
    job
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use reviewable_model::Lang;

    use super::FileIcon;
    use super::SETI_TTF;
    use super::file_icon;
    use super::install_file_icon_font;
    use crate::index_files::language_of;

    #[test]
    fn file_icon_follows_name_extension_and_grammar() {
        let known = [
            ("src/lib.rs", FileIcon::Rust),
            ("lib.rs", FileIcon::Rust),
            ("pkg/app.py", FileIcon::Python),
            ("web/app.js", FileIcon::JavaScript),
            ("web/app.mjs", FileIcon::JavaScript),
            ("web/app.cjs", FileIcon::JavaScript),
            ("web/view.jsx", FileIcon::JavaScript),
            ("web/types.ts", FileIcon::TypeScript),
            ("web/types.d.ts", FileIcon::TypeScript),
            ("web/view.tsx", FileIcon::Tsx),
            ("cmd/main.go", FileIcon::Go),
            ("src/Main.java", FileIcon::Java),
            ("src/util.c", FileIcon::C),
            ("include/util.h", FileIcon::C),
        ];
        for (path, icon) in known {
            assert_eq!(file_icon(path, false), icon, "{path}");
            let lang = language_of(Path::new(path)).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(FileIcon::for_grammar(lang), icon, "{path}");
            assert_eq!(file_icon(path, true), FileIcon::Folder, "{path}");
        }
        assert_eq!(file_icon("a.js", false), file_icon("a.jsx", false));
        assert_eq!(file_icon("a.js", false), file_icon("a.mjs", false));
        assert_eq!(file_icon("a.c", false), file_icon("a.h", false));
        assert_ne!(file_icon("a.ts", false), file_icon("a.tsx", false));

        let unknown = [
            "README",
            "notes.txt",
            "Makefile",
            "archive.tar.gz",
            "lib.rs.bak",
            "Lib.RS",
            "Main.Java",
            ".gitignore",
            "",
        ];
        for path in unknown {
            assert!(language_of(Path::new(path)).is_none(), "{path}");
            assert_eq!(file_icon(path, false), FileIcon::File, "{path}");
            assert_eq!(file_icon(path, true), FileIcon::Folder, "{path}");
        }
    }

    #[test]
    fn every_grammar_has_a_distinct_visible_glyph() {
        let icons = [
            FileIcon::Folder,
            FileIcon::for_grammar(Lang::Rust),
            FileIcon::for_grammar(Lang::Python),
            FileIcon::for_grammar(Lang::JavaScript),
            FileIcon::for_grammar(Lang::TypeScript),
            FileIcon::for_grammar(Lang::Tsx),
            FileIcon::for_grammar(Lang::Go),
            FileIcon::for_grammar(Lang::Java),
            FileIcon::for_grammar(Lang::C),
            FileIcon::File,
        ];
        let mut seen = HashSet::new();
        for icon in icons {
            let glyph = icon.glyph();
            assert!(!glyph.is_whitespace(), "{icon:?}");
            assert_ne!(glyph, '\u{FFFD}', "{icon:?}");
            assert!(seen.insert(glyph), "duplicate glyph for {icon:?}");
            assert!(
                font_has_codepoint(SETI_TTF, glyph as u32),
                "{icon:?} is missing from the Seti font"
            );
        }
        for lang in [
            Lang::Rust,
            Lang::Python,
            Lang::JavaScript,
            Lang::TypeScript,
            Lang::Tsx,
            Lang::Go,
            Lang::Java,
            Lang::C,
        ] {
            let icon = FileIcon::for_grammar(lang);
            assert_ne!(icon, FileIcon::File, "{}", lang.name());
            assert_ne!(icon, FileIcon::Folder, "{}", lang.name());
        }
    }

    #[test]
    fn seti_glyphs_take_space_in_an_egui_font() {
        let ctx = egui::Context::default();
        let mut definitions = egui::FontDefinitions::default();
        install_file_icon_font(&mut definitions);
        ctx.set_fonts(definitions);
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let font = egui::FontId::new(16.0, egui::FontFamily::Name(super::SETI_FAMILY.into()));
            for icon in [
                FileIcon::Folder,
                FileIcon::Rust,
                FileIcon::Python,
                FileIcon::JavaScript,
                FileIcon::TypeScript,
                FileIcon::Tsx,
                FileIcon::Go,
                FileIcon::Java,
                FileIcon::C,
                FileIcon::File,
            ] {
                let galley = ctx.fonts_mut(|fonts| {
                    fonts.layout(
                        icon.glyph().to_string(),
                        font.clone(),
                        egui::Color32::WHITE,
                        f32::INFINITY,
                    )
                });
                assert!(
                    galley.rect.width() > 8.0,
                    "{icon:?} glyph width {}",
                    galley.rect.width()
                );
            }
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn icon_colors_clear_the_sidebar_background() {
        for dark in [true, false] {
            let visuals = if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
            for icon in [
                FileIcon::Folder,
                FileIcon::Rust,
                FileIcon::Python,
                FileIcon::JavaScript,
                FileIcon::TypeScript,
                FileIcon::Tsx,
                FileIcon::Go,
                FileIcon::Java,
                FileIcon::C,
                FileIcon::File,
            ] {
                let ratio = contrast(icon.color(dark), visuals.panel_fill);
                assert!(
                    ratio >= 3.0,
                    "{icon:?} on {} sidebar contrast {ratio:.2}",
                    if dark { "dark" } else { "light" }
                );
            }
        }
    }

    fn contrast(fg: egui::Color32, bg: egui::Color32) -> f32 {
        let lum = |color: egui::Color32| {
            let channel = |byte: u8| {
                let s = f32::from(byte) / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
        };
        let (hi, lo) = {
            let left = lum(fg);
            let right = lum(bg);
            if left > right {
                (left, right)
            } else {
                (right, left)
            }
        };
        (hi + 0.05) / (lo + 0.05)
    }

    fn font_has_codepoint(ttf: &[u8], codepoint: u32) -> bool {
        let Some(cmap) = table_offset(ttf, *b"cmap") else {
            return false;
        };
        let Some(subtables) = be_u16(ttf, cmap + 2) else {
            return false;
        };
        for index in 0..subtables {
            let record = cmap + 4 + usize::from(index) * 8;
            let Some(offset) = be_u32(ttf, record + 4) else {
                return false;
            };
            if format12_has(ttf, cmap + offset as usize, codepoint) {
                return true;
            }
        }
        false
    }

    fn format12_has(ttf: &[u8], sub: usize, codepoint: u32) -> bool {
        let Some(format) = be_u16(ttf, sub) else {
            return false;
        };
        if format != 12 {
            return false;
        }
        let Some(groups) = be_u32(ttf, sub + 12) else {
            return false;
        };
        let mut offset = sub + 16;
        for _ in 0..groups {
            let Some(start) = be_u32(ttf, offset) else {
                return false;
            };
            let Some(end) = be_u32(ttf, offset + 4) else {
                return false;
            };
            let Some(glyph) = be_u32(ttf, offset + 8) else {
                return false;
            };
            if (start..=end).contains(&codepoint) {
                return glyph.wrapping_add(codepoint.wrapping_sub(start)) != 0;
            }
            offset += 12;
        }
        false
    }

    fn table_offset(ttf: &[u8], tag: [u8; 4]) -> Option<usize> {
        let tables = be_u16(ttf, 4)? as usize;
        for index in 0..tables {
            let record = 12 + index * 16;
            if ttf.get(record..record + 4)? == tag {
                return Some(be_u32(ttf, record + 8)? as usize);
            }
        }
        None
    }

    fn be_u16(data: &[u8], offset: usize) -> Option<u16> {
        let bytes = data.get(offset..offset + 2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn be_u32(data: &[u8], offset: usize) -> Option<u32> {
        let bytes = data.get(offset..offset + 4)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}
