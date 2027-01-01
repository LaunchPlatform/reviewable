//! Saved preferences for the desktop window.
//!
//! The file is `user-settings.json` under the platform config directory from
//! [`directories`] (`~/.config/reviewable` on Linux). A missing file means the
//! defaults. A file that cannot be parsed is left in place and the window
//! starts from the defaults.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// Built-in proportional face. egui draws it with Ubuntu.
pub(crate) const PROPORTIONAL_FONT: &str = "proportional";
/// Built-in monospace face. egui draws it with Hack.
pub(crate) const MONOSPACE_FONT: &str = "monospace";

pub(crate) const DEFAULT_INTERFACE_SIZE: f32 = 13.0;
pub(crate) const DEFAULT_CODE_SIZE: f32 = 13.0;
pub(crate) const MAX_SYMBOL_HOVER_DELAY_MS: u16 = 5000;
pub(crate) const MAX_DELETED_LINES_POPUP_HEIGHT: u16 = 100;
pub(crate) const DEFAULT_ROW_HEIGHT: f32 = 18.0;
pub(crate) const DEFAULT_GUTTER_WIDTH: f32 = 68.0;

pub(crate) const MIN_INTERFACE_SIZE: f32 = 11.0;
pub(crate) const MAX_INTERFACE_SIZE: f32 = 22.0;
pub(crate) const MIN_CODE_SIZE: f32 = 10.0;
pub(crate) const MAX_CODE_SIZE: f32 = 24.0;

const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
const MIN_FONT_BYTES: u64 = 64;
const MAX_FONT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DISCOVERED_FACES: usize = 16;

/// Light, dark, or the operating system theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeChoice {
    #[default]
    Dark,
    Light,
    System,
}

/// Whether Zen mode draws the floating navigation map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ZenHud {
    #[default]
    Shown,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MarkdownMode {
    Preview,
    Linked,
    Split,
    Unified,
}

impl MarkdownMode {
    pub(crate) const ALL: [Self; 4] = [Self::Preview, Self::Linked, Self::Split, Self::Unified];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Linked => "Source + Preview",
            Self::Split => "Split",
            Self::Unified => "Unified",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct MarkdownViews {
    pub(crate) order: [MarkdownMode; 4],
    pub(crate) preview_files: bool,
}

impl Default for MarkdownViews {
    fn default() -> Self {
        Self {
            order: MarkdownMode::ALL,
            preview_files: true,
        }
    }
}

/// Which lists a face belongs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FaceRole {
    Interface,
    Code,
    Both,
}

impl FaceRole {
    fn serves(self, want: Self) -> bool {
        matches!(self, Self::Both) || self == want
    }
}

/// A face the settings page can offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) id: String,
    pub(crate) label: String,
}

/// A font file read from a known path.
#[derive(Clone)]
pub(crate) struct LoadedFace {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) role: FaceRole,
    pub(crate) bytes: Arc<dyn AsRef<[u8]> + Send + Sync>,
}

/// Server-issued IDs prevent a renamed or recreated account or repository
/// from silently inheriting an earlier approval.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PrAuthor {
    pub platform: String,
    pub repository: String,
    pub repository_id: String,
    pub handle: String,
    pub account_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ImageRepo {
    pub name: String,
    pub id: String,
}

/// Width of the pull request tabs. File views always use the full pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrPageWidth {
    #[default]
    Auto,
    Custom,
    Full,
}

pub(crate) const PR_WIDTH_RANGE: std::ops::RangeInclusive<u16> = 720..=2560;

fn default_pr_width() -> u16 {
    1280
}

/// Default footer for GitHub reviews.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GithubReviewAttribution {
    #[default]
    Include,
    Omit,
}

/// How much of the code pane an inline annotation uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AnnotationWidth {
    #[default]
    Reading,
    Full,
}

/// Preferences written to `user-settings.json`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct UserSettings {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) recent_projects: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) delete_branch_after_merge: bool,
    #[serde(default)]
    pub(crate) pr_page_width: PrPageWidth,
    #[serde(default = "default_pr_width")]
    pub(crate) custom_pr_width: u16,
    #[serde(default = "default_file_comments")]
    pub(crate) allow_outside_diff_file_comments: bool,
    #[serde(default)]
    pub(crate) github_review_attribution: GithubReviewAttribution,
    #[serde(default)]
    pub(crate) delete_local_branch: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) image_repos: Vec<ImageRepo>,
    #[serde(default)]
    pub(crate) markdown_views: MarkdownViews,
    #[serde(default = "github_resources")]
    pub(crate) markdown_resources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) trusted_pr_authors: Vec<PrAuthor>,
    #[serde(default)]
    pub(crate) theme: ThemeChoice,
    #[serde(default = "default_interface_size")]
    pub(crate) interface_size: f32,
    #[serde(default = "default_code_size")]
    pub(crate) code_size: f32,
    #[serde(default = "default_deleted_lines_popup_height")]
    pub(crate) deleted_lines_popup_height: u16,
    #[serde(default)]
    pub(crate) annotation_width: AnnotationWidth,
    #[serde(default = "default_symbol_hover_delay_ms")]
    pub(crate) symbol_hover_delay_ms: u16,
    #[serde(default = "default_interface_font")]
    pub(crate) interface_font: String,
    #[serde(default = "default_code_font")]
    pub(crate) code_font: String,
    #[serde(default)]
    pub(crate) zen_hud: ZenHud,
}

pub(crate) const ATTACHMENTS: &str = "https://github.com/user-attachments/assets/";

pub(crate) fn github_resources() -> Vec<String> {
    [
        "https://raw.githubusercontent.com",
        "https://user-attachments.githubusercontent.com",
        "https://user-images.githubusercontent.com",
        "https://private-user-images.githubusercontent.com",
        "https://avatars.githubusercontent.com",
        "https://camo.githubusercontent.com",
        "https://github-production-user-asset-6210df.s3.amazonaws.com",
        ATTACHMENTS,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

// Rules are exact HTTPS origins. Keep GitHub's attachment exception path-scoped.
pub(crate) fn resource_rule(input: &str) -> Option<String> {
    let input = input.trim();
    if input == ATTACHMENTS {
        return Some(input.into());
    }
    let host = input.strip_prefix("https://")?;
    let host = host.strip_suffix('/').unwrap_or(host);
    (host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && host.parse::<std::net::IpAddr>().is_err())
    .then(|| format!("https://{}", host.to_ascii_lowercase()))
}

fn default_file_comments() -> bool {
    true
}

fn default_interface_size() -> f32 {
    DEFAULT_INTERFACE_SIZE
}

fn default_symbol_hover_delay_ms() -> u16 {
    350
}

fn default_deleted_lines_popup_height() -> u16 {
    13
}

fn default_code_size() -> f32 {
    DEFAULT_CODE_SIZE
}

fn default_interface_font() -> String {
    PROPORTIONAL_FONT.to_owned()
}

fn default_code_font() -> String {
    MONOSPACE_FONT.to_owned()
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            recent_projects: Vec::new(),
            image_repos: Vec::new(),
            markdown_views: MarkdownViews::default(),
            markdown_resources: github_resources(),
            trusted_pr_authors: Vec::new(),
            pr_page_width: PrPageWidth::default(),
            custom_pr_width: default_pr_width(),
            allow_outside_diff_file_comments: default_file_comments(),
            github_review_attribution: GithubReviewAttribution::default(),
            delete_branch_after_merge: false,
            delete_local_branch: false,
            theme: ThemeChoice::Dark,
            interface_size: DEFAULT_INTERFACE_SIZE,
            code_size: DEFAULT_CODE_SIZE,
            deleted_lines_popup_height: default_deleted_lines_popup_height(),
            annotation_width: AnnotationWidth::default(),
            symbol_hover_delay_ms: default_symbol_hover_delay_ms(),
            interface_font: default_interface_font(),
            code_font: default_code_font(),
            zen_hud: ZenHud::Shown,
        }
    }
}

impl UserSettings {
    /// Clamps sizes and fills an empty font id. Unknown ids are kept so a
    /// face that is still being read can apply on a later frame.
    pub(crate) fn normalize(&mut self) {
        if !MarkdownMode::ALL
            .iter()
            .all(|m| self.markdown_views.order.contains(m))
        {
            self.markdown_views.order = MarkdownMode::ALL;
        }
        self.custom_pr_width = self
            .custom_pr_width
            .clamp(*PR_WIDTH_RANGE.start(), *PR_WIDTH_RANGE.end());
        self.symbol_hover_delay_ms = self.symbol_hover_delay_ms.min(MAX_SYMBOL_HOVER_DELAY_MS);
        self.deleted_lines_popup_height = self
            .deleted_lines_popup_height
            .clamp(1, MAX_DELETED_LINES_POPUP_HEIGHT);
        self.interface_size = clamp_size(
            self.interface_size,
            MIN_INTERFACE_SIZE,
            MAX_INTERFACE_SIZE,
            DEFAULT_INTERFACE_SIZE,
        );
        self.code_size = clamp_size(
            self.code_size,
            MIN_CODE_SIZE,
            MAX_CODE_SIZE,
            DEFAULT_CODE_SIZE,
        );
        if self.interface_font.is_empty() {
            self.interface_font = default_interface_font();
        }
        if self.code_font.is_empty() {
            self.code_font = default_code_font();
        }
    }

    /// Code row height for `code_size`, using the same proportion as the 13 px default.
    pub(crate) fn row_height(&self) -> f32 {
        DEFAULT_ROW_HEIGHT * (self.code_size / DEFAULT_CODE_SIZE)
    }

    /// Line-number column width for `code_size`.
    pub(crate) fn gutter_width(&self) -> f32 {
        DEFAULT_GUTTER_WIDTH * (self.code_size / DEFAULT_CODE_SIZE)
    }
}

fn clamp_size(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if !value.is_finite() {
        return fallback;
    }
    value.clamp(min, max)
}

/// Parsed settings, or why the file was not used.
pub(crate) fn parse_settings(text: &str) -> Result<UserSettings, String> {
    let mut settings: UserSettings = serde_json::from_str(text).map_err(|err| err.to_string())?;
    settings.markdown_resources = settings
        .markdown_resources
        .iter()
        .filter_map(|s| resource_rule(s))
        .collect();
    settings.normalize();
    Ok(settings)
}

/// What the window should start from.
pub(crate) struct StartupSettings {
    pub(crate) settings: UserSettings,
    pub(crate) warning: Option<String>,
}

/// Reads the platform settings file. A missing file is the default with no warning.
pub(crate) fn load_startup() -> StartupSettings {
    let result = startup_from(settings_path().as_deref());
    if result.warning.is_some() {
        crate::diagnostics::event(crate::diagnostics::Level::Warn, "settings", "load_failed");
    } else {
        crate::diagnostics::event(crate::diagnostics::Level::Debug, "settings", "loaded");
    }
    result
}

pub(crate) fn settings_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
        .map(|dirs| dirs.config_dir().join("user-settings.json"))
}

fn startup_from(path: Option<&Path>) -> StartupSettings {
    let Some(path) = path else {
        return StartupSettings {
            settings: UserSettings::default(),
            warning: Some(
                "Could not find a directory for settings. Reviewable is using defaults.".to_owned(),
            ),
        };
    };
    if !path.exists() {
        return StartupSettings {
            settings: UserSettings::default(),
            warning: None,
        };
    }
    match read_settings(path) {
        Ok(settings) => StartupSettings {
            settings,
            warning: None,
        },
        Err(reason) => StartupSettings {
            settings: UserSettings::default(),
            warning: Some(format!(
                "Settings could not be used ({reason}). Reviewable is using defaults."
            )),
        },
    }
}

fn read_settings(path: &Path) -> Result<UserSettings, String> {
    let meta = std::fs::metadata(path).map_err(|err| err.to_string())?;
    if meta.len() > MAX_SETTINGS_BYTES {
        return Err("settings file is too large".to_owned());
    }
    let text = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
    parse_settings(&text)
}

/// Writes `settings` atomically. The previous file stays if the replacement fails.
pub(crate) fn write_settings(path: &Path, settings: &UserSettings) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "settings path has no directory".to_owned())?;
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    let mut bytes = serde_json::to_vec_pretty(settings)
        .map_err(|err| format!("could not encode settings: {err}"))?;
    bytes.push(b'\n');
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_SETTINGS_BYTES {
        return Err("Settings exceed the file size limit.".into());
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes)
        .map_err(|err| format!("could not write {}: {err}", tmp.display()))?;
    replace_file(&tmp, path)
}

/// Moves `tmp` onto `path`. A failed replace puts the previous `path` back.
fn replace_file(tmp: &Path, path: &Path) -> Result<(), String> {
    if std::fs::rename(tmp, path).is_ok() {
        return Ok(());
    }
    if !path.exists() {
        let _ = std::fs::remove_file(tmp);
        return Err(format!("could not replace {}", path.display()));
    }
    let backup = path.with_extension("json.bak");
    if let Err(err) = std::fs::rename(path, &backup) {
        let _ = std::fs::remove_file(tmp);
        return Err(format!("could not replace {}: {err}", path.display()));
    }
    if let Err(err) = std::fs::rename(tmp, path) {
        let restored = std::fs::rename(&backup, path);
        let _ = std::fs::remove_file(tmp);
        return Err(match restored {
            Ok(()) => format!("could not replace {}: {err}", path.display()),
            Err(restore) => format!(
                "could not replace {}: {err}; could not restore the previous file: {restore}",
                path.display()
            ),
        });
    }
    let _ = std::fs::remove_file(&backup);
    Ok(())
}

/// Faces for the interface menu, builtins first.
pub(crate) fn interface_choices(loaded: &[LoadedFace]) -> Vec<Face> {
    filtered_choices(loaded, FaceRole::Interface)
}

/// Faces for the code menu, builtins first.
pub(crate) fn code_choices(loaded: &[LoadedFace]) -> Vec<Face> {
    filtered_choices(loaded, FaceRole::Code)
}

/// `selected` when it is in `choices`, otherwise `fallback`.
pub(crate) fn resolve_id(selected: &str, choices: &[Face], fallback: &str) -> String {
    if choices.iter().any(|face| face.id == selected) {
        selected.to_owned()
    } else {
        fallback.to_owned()
    }
}

fn filtered_choices(loaded: &[LoadedFace], want: FaceRole) -> Vec<Face> {
    let mut choices = Vec::new();
    for spec in builtin_faces() {
        if spec.role.serves(want) {
            push_unique(
                &mut choices,
                Face {
                    id: spec.id.to_owned(),
                    label: spec.label.to_owned(),
                },
            );
        }
    }
    for face in loaded {
        if face.role.serves(want) {
            push_unique(
                &mut choices,
                Face {
                    id: face.id.clone(),
                    label: face.label.clone(),
                },
            );
        }
    }
    choices
}

fn push_unique(choices: &mut Vec<Face>, face: Face) {
    if choices.iter().any(|existing| existing.id == face.id) {
        return;
    }
    choices.push(face);
}

struct BuiltinFace {
    id: &'static str,
    label: &'static str,
    role: FaceRole,
}

fn builtin_faces() -> [BuiltinFace; 2] {
    [
        BuiltinFace {
            id: PROPORTIONAL_FONT,
            label: "Ubuntu",
            role: FaceRole::Interface,
        },
        BuiltinFace {
            id: MONOSPACE_FONT,
            label: "Hack",
            role: FaceRole::Both,
        },
    ]
}

struct Candidate {
    id: &'static str,
    label: &'static str,
    role: FaceRole,
    paths: &'static [&'static str],
    home: &'static [&'static str],
}

/// Reads the known font files. This checks a fixed list of paths, not a directory walk.
pub(crate) fn discover_faces() -> Vec<LoadedFace> {
    collect_faces(CANDIDATES, home_dir().as_deref(), MAX_DISCOVERED_FACES)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn collect_faces(candidates: &[Candidate], home: Option<&Path>, limit: usize) -> Vec<LoadedFace> {
    let mut faces: Vec<LoadedFace> = Vec::new();
    for candidate in candidates {
        if faces.len() >= limit {
            break;
        }
        if faces.iter().any(|face| face.id == candidate.id) {
            continue;
        }
        let Some(bytes) = first_font(candidate, home) else {
            continue;
        };
        faces.push(LoadedFace {
            id: candidate.id.to_owned(),
            label: candidate.label.to_owned(),
            role: candidate.role,
            bytes,
        });
    }
    faces
}

fn first_font(
    candidate: &Candidate,
    home: Option<&Path>,
) -> Option<Arc<dyn AsRef<[u8]> + Send + Sync>> {
    for path in candidate.paths {
        if let Some(bytes) = read_font_file(Path::new(path)) {
            return Some(bytes);
        }
    }
    let home = home?;
    for relative in candidate.home {
        if let Some(bytes) = read_font_file(&home.join(relative)) {
            return Some(bytes);
        }
    }
    None
}

fn read_font_file(path: &Path) -> Option<Arc<dyn AsRef<[u8]> + Send + Sync>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    if !(MIN_FONT_BYTES..=MAX_FONT_BYTES).contains(&len) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let Ok(read_len) = u64::try_from(bytes.len()) else {
        return None;
    };
    if !(MIN_FONT_BYTES..=MAX_FONT_BYTES).contains(&read_len) || !is_font_blob(&bytes) {
        return None;
    }
    Some(Arc::new(bytes))
}

fn is_font_blob(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OTTO") || bytes.starts_with(b"true") || bytes.starts_with(&[0, 1, 0, 0])
}

const CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "inter",
        label: "Inter",
        role: FaceRole::Interface,
        paths: &[
            "/usr/share/fonts/truetype/macos/Inter-Regular.ttf",
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
            "/Library/Fonts/Inter-Regular.ttf",
        ],
        home: &[".local/share/fonts/Inter-Regular.ttf"],
    },
    Candidate {
        id: "dejavu-sans",
        label: "DejaVu Sans",
        role: FaceRole::Interface,
        paths: &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"],
        home: &[],
    },
    Candidate {
        id: "liberation-sans",
        label: "Liberation Sans",
        role: FaceRole::Interface,
        paths: &[
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        ],
        home: &[],
    },
    Candidate {
        id: "noto-sans",
        label: "Noto Sans",
        role: FaceRole::Interface,
        paths: &["/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"],
        home: &[],
    },
    Candidate {
        id: "segoe-ui",
        label: "Segoe UI",
        role: FaceRole::Interface,
        paths: &["C:\\Windows\\Fonts\\segoeui.ttf"],
        home: &[],
    },
    Candidate {
        id: "calibri",
        label: "Calibri",
        role: FaceRole::Interface,
        paths: &["C:\\Windows\\Fonts\\calibri.ttf"],
        home: &[],
    },
    Candidate {
        id: "jetbrains-mono",
        label: "JetBrains Mono",
        role: FaceRole::Code,
        paths: &[
            "/usr/share/fonts/truetype/macos/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
            "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf",
            "/Library/Fonts/JetBrainsMono-Regular.ttf",
        ],
        home: &[
            ".local/share/fonts/JetBrainsMono-Regular.ttf",
            "Library/Fonts/JetBrainsMono-Regular.ttf",
        ],
    },
    Candidate {
        id: "dejavu-sans-mono",
        label: "DejaVu Sans Mono",
        role: FaceRole::Code,
        paths: &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"],
        home: &[],
    },
    Candidate {
        id: "liberation-mono",
        label: "Liberation Mono",
        role: FaceRole::Code,
        paths: &[
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
        ],
        home: &[],
    },
    Candidate {
        id: "noto-sans-mono",
        label: "Noto Sans Mono",
        role: FaceRole::Code,
        paths: &["/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf"],
        home: &[],
    },
    Candidate {
        id: "noto-mono",
        label: "Noto Mono",
        role: FaceRole::Code,
        paths: &["/usr/share/fonts/truetype/noto/NotoMono-Regular.ttf"],
        home: &[],
    },
    Candidate {
        id: "fira-code",
        label: "Fira Code",
        role: FaceRole::Code,
        paths: &[
            "/usr/share/fonts/truetype/firacode/FiraCode-Regular.ttf",
            "/usr/share/fonts/TTF/FiraCode-Regular.ttf",
        ],
        home: &[".local/share/fonts/FiraCode-Regular.ttf"],
    },
    Candidate {
        id: "cascadia-mono",
        label: "Cascadia Mono",
        role: FaceRole::Code,
        paths: &[
            "/usr/share/fonts/truetype/cascadia-code/CascadiaMono.ttf",
            "C:\\Windows\\Fonts\\CascadiaMono.ttf",
        ],
        home: &[],
    },
    Candidate {
        id: "consolas",
        label: "Consolas",
        role: FaceRole::Code,
        paths: &["C:\\Windows\\Fonts\\consola.ttf"],
        home: &[],
    },
    Candidate {
        id: "source-code-pro",
        label: "Source Code Pro",
        role: FaceRole::Code,
        paths: &[
            "/usr/share/fonts/truetype/sourcecodepro/SourceCodePro-Regular.ttf",
            "/usr/share/fonts/opentype/source-code-pro/SourceCodePro-Regular.otf",
        ],
        home: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::Candidate;
    use super::FaceRole;
    use super::MAX_DELETED_LINES_POPUP_HEIGHT;
    use super::MONOSPACE_FONT;
    use super::PROPORTIONAL_FONT;
    use super::ThemeChoice;
    use super::UserSettings;
    use super::ZenHud;

    #[test]
    fn markdown_views_migrate_and_validate_tab_order() {
        use super::{MarkdownMode, MarkdownViews};
        assert_eq!(
            parse_settings("{}").unwrap().markdown_views,
            MarkdownViews::default()
        );
        let mut saved = parse_settings("{}").unwrap();
        saved.markdown_views.preview_files = false;
        saved.markdown_views.order.rotate_left(2);
        let load = |s: &super::UserSettings| {
            parse_settings(&serde_json::to_string(s).unwrap())
                .unwrap()
                .markdown_views
        };
        assert_eq!(load(&saved), saved.markdown_views);
        saved.markdown_views.order[0] = saved.markdown_views.order[1];
        assert_eq!(load(&saved).order, MarkdownMode::ALL);
    }
    use super::code_choices;
    use super::collect_faces;
    use super::interface_choices;
    use super::parse_settings;
    use super::resolve_id;
    use super::startup_from;
    use super::write_settings;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reviewable-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn empty_object_matches_the_defaults() {
        let settings = parse_settings("{}").expect("empty object");
        assert_eq!(settings, UserSettings::default());
    }

    #[test]
    fn partial_file_keeps_the_other_defaults() {
        let settings = parse_settings(r#"{"theme":"light","zen_hud":"hidden"}"#).expect("partial");
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.zen_hud, ZenHud::Hidden);
        assert_eq!(settings.pr_page_width, super::PrPageWidth::Auto);
        assert!(settings.allow_outside_diff_file_comments);
        assert_eq!(
            settings.github_review_attribution,
            super::GithubReviewAttribution::Include
        );
        assert!(!settings.delete_branch_after_merge && !settings.delete_local_branch);
        assert_eq!(
            settings.interface_size,
            UserSettings::default().interface_size
        );
        assert_eq!(settings.code_font, MONOSPACE_FONT);
    }

    #[test]
    fn deletion_height_defaults_and_clamps_in_lines() {
        for (json, expected) in [
            ("{}", 13),
            (r#"{"deleted_lines_popup_height":0}"#, 1),
            (
                r#"{"deleted_lines_popup_height":500}"#,
                MAX_DELETED_LINES_POPUP_HEIGHT,
            ),
        ] {
            assert_eq!(
                parse_settings(json)
                    .expect("settings")
                    .deleted_lines_popup_height,
                expected
            );
        }
    }

    #[test]
    fn sizes_clamp_and_scale_the_row_and_gutter_with_the_code_font() {
        let settings = parse_settings(r#"{"code_size":100,"interface_size":1}"#).expect("sizes");
        assert!((settings.code_size - super::MAX_CODE_SIZE).abs() < f32::EPSILON);
        assert!((settings.interface_size - super::MIN_INTERFACE_SIZE).abs() < f32::EPSILON);

        let defaults = UserSettings::default();
        let scale = settings.code_size / defaults.code_size;
        assert!((settings.row_height() / defaults.row_height() - scale).abs() < 0.001);
        assert!((settings.gutter_width() / defaults.gutter_width() - scale).abs() < 0.001);
    }

    #[test]
    fn non_finite_sizes_fall_back_instead_of_sticking() {
        let mut settings = UserSettings {
            code_size: f32::NAN,
            interface_size: f32::INFINITY,
            interface_font: String::new(),
            ..UserSettings::default()
        };
        settings.normalize();
        assert_eq!(settings, UserSettings::default());
    }

    #[test]
    fn invalid_json_is_an_error_and_a_missing_file_is_the_default() {
        assert!(parse_settings("{").is_err());
        let missing = std::env::temp_dir().join(format!(
            "reviewable-settings-missing-{}-{}.json",
            std::process::id(),
            "nope"
        ));
        let _ = std::fs::remove_file(&missing);
        let started = startup_from(Some(&missing));
        assert_eq!(started.settings, UserSettings::default());
        assert!(started.warning.is_none());
        let started = startup_from(None);
        assert!(started.warning.is_some());
    }

    #[test]
    fn malformed_old_settings_do_not_block_startup() {
        let dir = temp_dir("obsolete");
        let old = dir.join("settings.json");
        std::fs::write(&old, "incompatible").unwrap();
        let path = dir.join(super::settings_path().unwrap().file_name().unwrap());
        let started = startup_from(Some(&path));
        assert!(started.warning.is_none());
        assert_eq!(started.settings, UserSettings::default());
        write_settings(&path, &started.settings).unwrap();
        assert_eq!(std::fs::read_to_string(old).unwrap(), "incompatible");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_profile_grants_are_neither_imported_nor_overwritten() {
        let dir = temp_dir("old-grants");
        let old = dir.join("settings.json");
        let profile = r#"{
            "trusted_pr_authors": [{
                "platform":"github", "repository":"org/repo", "repository_id":"124",
                "handle":"alice", "account_id":"42"
            }],
            "image_repos": [{"name":"org/repo", "id":"124"}]
        }"#;
        std::fs::write(&old, profile).unwrap();
        let path = dir.join(super::settings_path().unwrap().file_name().unwrap());
        let startup = startup_from(Some(&path));
        assert!(startup.warning.is_none());
        assert_eq!(
            startup.settings.trusted_pr_authors,
            Vec::<super::PrAuthor>::new()
        );
        assert_eq!(startup.settings.image_repos, Vec::<super::ImageRepo>::new());
        write_settings(&path, &startup.settings).unwrap();
        assert_eq!(std::fs::read_to_string(old).unwrap(), profile);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pr_width_clamps_saved_preferences() {
        for (input, expected) in [(0, 720), (1237, 1237), (6000, 2560)] {
            let json = format!(r#"{{"pr_page_width":"custom","custom_pr_width":{input}}}"#);
            let settings = parse_settings(&json).unwrap();
            assert_eq!(settings.pr_page_width, super::PrPageWidth::Custom);
            assert_eq!(settings.custom_pr_width, expected);
        }
    }

    #[test]
    fn write_and_read_roundtrip_preserves_a_custom_choice() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("user-settings.json");
        let mut settings = UserSettings {
            theme: ThemeChoice::System,
            code_size: 16.5,
            deleted_lines_popup_height: 7,
            annotation_width: super::AnnotationWidth::Full,
            symbol_hover_delay_ms: 725,
            code_font: "jetbrains-mono".to_owned(),
            zen_hud: ZenHud::Hidden,
            pr_page_width: super::PrPageWidth::Full,
            custom_pr_width: 1537,
            allow_outside_diff_file_comments: false,
            github_review_attribution: super::GithubReviewAttribution::Omit,
            delete_branch_after_merge: true,
            delete_local_branch: true,
            ..UserSettings::default()
        };
        settings.normalize();
        write_settings(&path, &settings).expect("write");
        let started = startup_from(Some(&path));
        assert_eq!(started.settings, settings);
        assert!(started.warning.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_existing_file_falls_back_without_rewriting_itself() {
        let dir = temp_dir("corrupt");
        let path = dir.join("user-settings.json");
        std::fs::write(&path, "not json").expect("seed");
        let started = startup_from(Some(&path));
        assert_eq!(started.settings, UserSettings::default());
        assert!(started.warning.is_some());
        let left = std::fs::read_to_string(&path).expect("still there");
        assert_eq!(left, "not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_oversized_file_is_rejected() {
        let dir = temp_dir("huge");
        let path = dir.join("user-settings.json");
        let mut json = br#"{"theme":"light"}"#.to_vec();
        json.resize(usize::try_from(super::MAX_SETTINGS_BYTES).unwrap(), b' ');
        std::fs::write(&path, &json).expect("at limit");
        let started = startup_from(Some(&path));
        assert!(started.warning.is_none());
        assert_eq!(started.settings.theme, ThemeChoice::Light);

        json.push(b' ');
        std::fs::write(&path, &json).expect("over limit");
        let started = startup_from(Some(&path));
        assert!(started.warning.is_some());
        assert_eq!(started.settings, UserSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_font_id_falls_back_until_that_face_exists() {
        let loaded = [super::LoadedFace {
            id: "jetbrains-mono".to_owned(),
            label: "JetBrains Mono".to_owned(),
            role: FaceRole::Code,
            bytes: std::sync::Arc::new(Vec::<u8>::new()),
        }];
        assert_eq!(
            resolve_id("jetbrains-mono", &code_choices(&[]), MONOSPACE_FONT),
            MONOSPACE_FONT
        );
        assert_eq!(
            resolve_id("jetbrains-mono", &code_choices(&loaded), MONOSPACE_FONT),
            "jetbrains-mono"
        );
        let interface = interface_choices(&loaded);
        assert!(interface.iter().any(|face| face.id == PROPORTIONAL_FONT));
        assert!(!interface.iter().any(|face| face.id == "jetbrains-mono"));
    }

    #[test]
    fn discovery_reads_a_real_font_file_and_skips_the_rest() {
        let dir = temp_dir("font");
        let font = dir.join("Demo-Regular.ttf");
        let mut bytes = vec![0_u8; 80];
        bytes[..4].copy_from_slice(b"OTTO");
        std::fs::write(&font, &bytes).expect("font");
        std::fs::write(
            dir.join("notes.txt"),
            b"hello this is not a font file at all!!",
        )
        .expect("text");
        std::fs::create_dir(dir.join("nested")).expect("dir");
        let candidates = [
            Candidate {
                id: "demo",
                label: "Demo",
                role: FaceRole::Code,
                paths: &[],
                home: &["Demo-Regular.ttf"],
            },
            Candidate {
                id: "missing",
                label: "Missing",
                role: FaceRole::Code,
                paths: &["/no/such/font.ttf"],
                home: &[],
            },
            Candidate {
                id: "text",
                label: "Text",
                role: FaceRole::Interface,
                paths: &[],
                home: &["notes.txt"],
            },
            Candidate {
                id: "dir",
                label: "Dir",
                role: FaceRole::Code,
                paths: &[],
                home: &["nested"],
            },
        ];
        let faces = collect_faces(&candidates, Some(&dir), 8);
        assert_eq!(faces.len(), 1);
        let found = faces.first().expect("demo face");
        assert_eq!(found.id, "demo");
        assert_eq!(found.role, FaceRole::Code);
        let capped = collect_faces(&candidates, Some(&dir), 0);
        assert!(capped.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
