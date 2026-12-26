//! File-tree icons from Seti UI (MIT).
//!
//! `assets/icons/seti/seti.svg` is the vector font. egui loads `seti.ttf` and
//! rasterizes the glyphs into its font atlas. The license and source commit
//! are in `assets/icons/seti/NOTICE`.

use std::path::Path;
use std::sync::Arc;

use reviewable_model::Language;
use reviewable_model::for_path;

pub(super) const SETI_FAMILY: &str = "seti";

const SETI_TTF: &[u8] = include_bytes!("../../assets/icons/seti/seti.ttf");

/// Seti sidebar colors from `styles/ui-variables.less`.
const SETI_BLUE: egui::Color32 = egui::Color32::from_rgb(0x51, 0x9a, 0xba);
const SETI_BLUE_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0x1d, 0x5b, 0x91);
const SETI_YELLOW: egui::Color32 = egui::Color32::from_rgb(0xcb, 0xcb, 0x41);
const SETI_YELLOW_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0xa2, 0x85, 0x2f);
const SETI_RED: egui::Color32 = egui::Color32::from_rgb(0xcc, 0x3e, 0x44);
const SETI_ORANGE: egui::Color32 = egui::Color32::from_rgb(0xe3, 0x79, 0x33);
const SETI_ORANGE_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(0xd0, 0x6a, 0x28);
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
    Cpp,
    CSharp,
    Kotlin,
    Ruby,
    Swift,
    File,
}

impl FileIcon {
    fn for_grammar(lang: &dyn Language) -> Self {
        match lang.id() {
            "rust" => Self::Rust,
            "python" => Self::Python,
            "javascript" => Self::JavaScript,
            "typescript" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "go" => Self::Go,
            "java" => Self::Java,
            "c" => Self::C,
            "cpp" => Self::Cpp,
            "csharp" => Self::CSharp,
            "kotlin" => Self::Kotlin,
            "ruby" => Self::Ruby,
            "swift" => Self::Swift,
            _ => Self::File,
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
            Self::Cpp => '\u{E01A}',
            Self::CSharp => '\u{E00B}',
            Self::Kotlin => '\u{E058}',
            Self::Ruby => '\u{E081}',
            // swift
            Self::Swift => '\u{E092}',
            // default
            Self::File => '\u{E023}',
        }
    }
}

#[derive(Clone, Copy)]
enum ThemeTone {
    Dark,
    Light,
}

#[derive(Clone, Copy)]
pub(super) enum EntryKind {
    File,
    Directory,
}

impl FileIcon {
    fn color(self, theme: ThemeTone) -> egui::Color32 {
        let dark_mode = matches!(theme, ThemeTone::Dark);
        match self {
            Self::Folder
            | Self::Python
            | Self::TypeScript
            | Self::Tsx
            | Self::Go
            | Self::C
            | Self::Cpp
            | Self::CSharp => {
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
            Self::Java | Self::Ruby => SETI_RED,
            Self::Swift | Self::Kotlin => {
                if dark_mode {
                    SETI_ORANGE
                } else {
                    SETI_ORANGE_ON_LIGHT
                }
            }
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
/// A directory is a folder. A file uses the grammar `for_path` selects
/// from its name and extension. Anything that grammar does not know uses the
/// generic file icon.
pub(super) fn file_icon(path: &str, kind: EntryKind) -> FileIcon {
    if matches!(kind, EntryKind::Directory) {
        return FileIcon::Folder;
    }
    match for_path(Path::new(path)) {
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

/// Glyph and theme-aware color for `icon`.
pub(super) fn icon_glyph_and_color(ui: &egui::Ui, icon: FileIcon) -> (char, egui::Color32) {
    let theme = if ui.visuals().dark_mode {
        ThemeTone::Dark
    } else {
        ThemeTone::Light
    };
    (icon.glyph(), icon.color(theme))
}

/// One line: the type glyph, then the row label, at the sidebar's button size.
pub(super) fn icon_label(ui: &egui::Ui, icon: FileIcon, name: &str) -> egui::text::LayoutJob {
    let name_font = egui::TextStyle::Button.resolve(ui.style());
    let icon_font = egui::FontId::new(name_font.size, egui::FontFamily::Name(SETI_FAMILY.into()));
    let (glyph, color) = icon_glyph_and_color(ui, icon);
    super::kit::icon_label(ui, glyph, icon_font, color, name)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use reviewable_model::for_path;
    use reviewable_model::languages;

    use super::EntryKind;
    use super::FileIcon;
    use super::SETI_TTF;
    use super::ThemeTone;
    use super::file_icon;
    use super::install_file_icon_font;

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
            ("src/sample.cpp", FileIcon::Cpp),
            ("src/sample.cs", FileIcon::CSharp),
            ("src/sample.kt", FileIcon::Kotlin),
            ("src/sample.rb", FileIcon::Ruby),
            ("Sources/App.swift", FileIcon::Swift),
        ];
        for (path, icon) in known {
            assert_eq!(file_icon(path, EntryKind::File), icon, "{path}");
            let lang = for_path(Path::new(path)).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(FileIcon::for_grammar(lang), icon, "{path}");
            assert_eq!(
                file_icon(path, EntryKind::Directory),
                FileIcon::Folder,
                "{path}"
            );
        }
        assert_eq!(
            file_icon("a.js", EntryKind::File),
            file_icon("a.jsx", EntryKind::File)
        );
        assert_eq!(
            file_icon("a.js", EntryKind::File),
            file_icon("a.mjs", EntryKind::File)
        );
        assert_eq!(
            file_icon("a.c", EntryKind::File),
            file_icon("a.h", EntryKind::File)
        );
        assert_ne!(
            file_icon("a.ts", EntryKind::File),
            file_icon("a.tsx", EntryKind::File)
        );

        let unknown = [
            "README",
            "README.md",
            "config.yaml",
            "settings.json",
            "Cargo.toml",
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
            assert!(for_path(Path::new(path)).is_none(), "{path}");
            assert_eq!(file_icon(path, EntryKind::File), FileIcon::File, "{path}");
            assert_eq!(
                file_icon(path, EntryKind::Directory),
                FileIcon::Folder,
                "{path}"
            );
        }
    }

    #[test]
    fn every_grammar_has_a_distinct_visible_glyph() {
        let mut icons = vec![FileIcon::Folder, FileIcon::File];
        for lang in languages() {
            icons.push(FileIcon::for_grammar(*lang));
        }
        let mut seen = HashSet::new();
        for icon in icons {
            let glyph = icon.glyph();
            assert!(!glyph.is_whitespace(), "{icon:?}");
            assert_ne!(glyph, '\u{FFFD}', "{icon:?}");
            assert!(seen.insert(glyph), "duplicate glyph for {icon:?}");
            assert!(
                font_has_codepoint(SETI_TTF, u32::from(glyph)),
                "{icon:?} is missing from the Seti font"
            );
        }
        for lang in languages() {
            let icon = FileIcon::for_grammar(*lang);
            assert_ne!(icon, FileIcon::File, "{}", lang.id());
            assert_ne!(icon, FileIcon::Folder, "{}", lang.id());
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
                FileIcon::Cpp,
                FileIcon::CSharp,
                FileIcon::Kotlin,
                FileIcon::Ruby,
                FileIcon::Swift,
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
                FileIcon::Cpp,
                FileIcon::CSharp,
                FileIcon::Kotlin,
                FileIcon::Ruby,
                FileIcon::Swift,
                FileIcon::File,
            ] {
                let theme = if dark {
                    ThemeTone::Dark
                } else {
                    ThemeTone::Light
                };
                let ratio = contrast(icon.color(theme), visuals.panel_fill);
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
            if format12_has(ttf, cmap + crate::idx(offset), codepoint) {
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
        let tables = usize::from(be_u16(ttf, 4)?);
        for index in 0..tables {
            let record = 12 + index * 16;
            if ttf.get(record..record + 4)? == tag {
                return Some(crate::idx(be_u32(ttf, record + 8)?));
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
