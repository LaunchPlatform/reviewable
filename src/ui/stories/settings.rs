//! Settings page stories. The page fills the editor area the story gives it.

use super::Story;
use super::StoryState;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::ZenHud;
use crate::settings::code_choices;
use crate::settings::interface_choices;
use crate::ui::appearance::CodeMetrics;
use crate::ui::appearance::interface_font;
use crate::ui::settings::SettingsEvent;
use crate::ui::settings::SettingsProps;
use crate::ui::settings::UiMetrics;

const GROUP: &str = "Settings";

fn story(name: &'static str, make: fn() -> Box<dyn StoryState>) -> Story {
    Story {
        folder: "Integrations/Pages",
        tags: &["configuration"],
        group: GROUP,
        name,
        make,
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "markdown"],
            group: GROUP,
            name: "Markdown views",
            make: || Box::new(MarkdownFixture::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "pull-requests"],
            group: GROUP,
            name: "Pull request width",
            make: || Box::new(WidthFixture::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "diagnostics"],
            group: GROUP,
            name: "Diagnostics",
            make: || Box::new(Diagnostics::default()),
        },
        story("Permission lists", || {
            let mut settings = UserSettings::default();
            for (name, handle) in [
                ("atlas/web", "maya"),
                ("atlas/desktop-client", "release-bot"),
            ] {
                settings.image_repos.push(crate::settings::ImageRepo {
                    name: name.into(),
                    id: name.into(),
                });
                settings.trusted_pr_authors.push(crate::settings::PrAuthor {
                    platform: "github.com".into(),
                    repository: name.into(),
                    repository_id: name.into(),
                    handle: handle.into(),
                    account_id: handle.into(),
                });
            }
            Box::new(SettingsFixture {
                settings,
                notice: None,
                last: "none".to_owned(),
                metrics: UiMetrics::default(),
            })
        }),
        story("Defaults", || {
            Box::new(SettingsFixture {
                settings: UserSettings::default(),
                notice: None,
                last: "none".to_owned(),
                metrics: UiMetrics::default(),
            })
        }),
        story("Large code, map hidden", || {
            let mut settings = UserSettings {
                theme: ThemeChoice::Light,
                code_size: 22.0,
                deleted_lines_popup_height: 6,
                annotation_width: crate::settings::AnnotationWidth::Full,
                symbol_hover_delay_ms: 0,
                zen_hud: ZenHud::Hidden,
                ..UserSettings::default()
            };
            settings.normalize();
            Box::new(SettingsFixture {
                settings,
                notice: Some(
                    "Could not save settings: the settings directory is not writable.".to_owned(),
                ),
                last: "none".to_owned(),
                metrics: UiMetrics::default(),
            })
        }),
    ]
}

#[derive(Default)]
struct MarkdownFixture(UserSettings);

impl StoryState for MarkdownFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut events = Vec::new();
        crate::ui::settings::markdown_views(ui, &self.0, &mut events);
        for event in events {
            apply(&mut self.0, &event);
        }
    }
}

#[derive(Default)]
struct WidthFixture(UserSettings);

impl StoryState for WidthFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut events = Vec::new();
        crate::ui::settings::pr_width(ui, &self.0, &mut events);
        for event in events {
            apply(&mut self.0, &event);
        }
    }
}

#[derive(Default)]
struct Diagnostics {
    events: Vec<SettingsEvent>,
    metrics: UiMetrics<'static>,
}
impl StoryState for Diagnostics {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let prior = self.events.len();
        crate::ui::settings::diagnostics(ui, &mut self.events, None, None, self.metrics);
        for event in &self.events[prior..] {
            toggle_metrics(&mut self.metrics, event);
        }
        ui.label(format!("Last event: {:?}", self.events.last()));
    }
}

fn toggle_metrics(metrics: &mut UiMetrics<'static>, event: &SettingsEvent) {
    if matches!(event, SettingsEvent::ToggleUiMetrics) {
        metrics.enabled = !metrics.enabled;
        metrics.latest = Some("UI 60.0 fps 60 frames/60 passes | p95 ms total 3.20 | dropped 0");
    }
}

struct SettingsFixture {
    metrics: UiMetrics<'static>,
    settings: UserSettings,
    notice: Option<String>,
    last: String,
}

impl StoryState for SettingsFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let interface_fonts = interface_choices(&[]);
        let code_fonts = code_choices(&[]);
        let props = SettingsProps {
            metrics: self.metrics,
            settings: &self.settings,
            interface_fonts: &interface_fonts,
            code_fonts: &code_fonts,
            interface_font: interface_font(&self.settings, &[]),
            code_font: CodeMetrics::from_settings(&self.settings, &[]).font,
            notice: self.notice.as_deref(),
            diagnostic_status: None,
            pending_action: None,
        };
        for event in crate::ui::settings::show(ui, &props) {
            self.last = format!("{event:?}");
            toggle_metrics(&mut self.metrics, &event);
            apply(&mut self.settings, &event);
            if matches!(event, SettingsEvent::RestoreDefaults) {
                self.notice = None;
            }
        }
    }
}

fn apply(settings: &mut UserSettings, event: &SettingsEvent) {
    match event {
        SettingsEvent::ToggleUiMetrics
        | SettingsEvent::ToggleDiagnostics
        | SettingsEvent::OpenLogs
        | SettingsEvent::ClearLogs => {}
        SettingsEvent::Theme(theme) => settings.theme = *theme,
        SettingsEvent::InterfaceSize(size) => settings.interface_size = *size,
        SettingsEvent::AnnotationWidth(width) => settings.annotation_width = *width,
        SettingsEvent::SymbolHoverDelay(ms) => settings.symbol_hover_delay_ms = *ms,
        SettingsEvent::DeletedLinesPopupHeight(lines) => {
            settings.deleted_lines_popup_height = *lines;
        }
        SettingsEvent::CodeSize(size) => settings.code_size = *size,
        SettingsEvent::InterfaceFont(id) => settings.interface_font.clone_from(id),
        SettingsEvent::CodeFont(id) => settings.code_font.clone_from(id),
        SettingsEvent::CustomPrWidth(value) => settings.custom_pr_width = *value,
        SettingsEvent::PrPageWidth(value) => settings.pr_page_width = *value,
        SettingsEvent::AllowOutsideDiffFileComments(value) => {
            settings.allow_outside_diff_file_comments = *value;
        }
        SettingsEvent::GithubReviewAttribution(value) => {
            settings.github_review_attribution = *value;
        }
        SettingsEvent::MarkdownViews(views) => settings.markdown_views = *views,
        SettingsEvent::ZenHud(hud) => settings.zen_hud = *hud,
        SettingsEvent::DeleteLocalBranch(value) => settings.delete_local_branch = *value,
        SettingsEvent::DeleteBranchAfterMerge(value) => settings.delete_branch_after_merge = *value,
        SettingsEvent::TrustResource(origin) => {
            if !settings.markdown_resources.contains(origin) {
                settings.markdown_resources.push(origin.clone());
            }
        }
        SettingsEvent::RevokeResource(origin) => {
            settings.markdown_resources.retain(|s| s != origin);
        }
        SettingsEvent::RevokeImages(i) => {
            settings.image_repos.remove(*i);
        }
        SettingsEvent::RevokeAuthor(i) => {
            settings.trusted_pr_authors.remove(*i);
        }
        SettingsEvent::RestoreDefaults => *settings = UserSettings::default(),
    }
    settings.normalize();
}
