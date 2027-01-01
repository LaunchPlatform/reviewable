//! Settings page: theme, fonts, sizes, and the Zen navigation map.
//!
//! The page fills the editor tab. It is not a floating window.

use super::kit::{self, choice};
use crate::settings::Face;
use crate::settings::GithubReviewAttribution;
use crate::settings::MAX_CODE_SIZE;
use crate::settings::MAX_INTERFACE_SIZE;
use crate::settings::MIN_CODE_SIZE;
use crate::settings::MIN_INTERFACE_SIZE;
use crate::settings::PrPageWidth;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::ZenHud;

/// What the settings page can change.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum SettingsEvent {
    Theme(ThemeChoice),
    InterfaceSize(f32),
    CodeSize(f32),
    DeletedLinesPopupHeight(u16),
    AnnotationWidth(crate::settings::AnnotationWidth),
    SymbolHoverDelay(u16),
    InterfaceFont(String),
    CodeFont(String),
    MarkdownViews(crate::settings::MarkdownViews),
    ZenHud(ZenHud),
    PrPageWidth(PrPageWidth),
    CustomPrWidth(u16),
    AllowOutsideDiffFileComments(bool),
    GithubReviewAttribution(GithubReviewAttribution),
    DeleteBranchAfterMerge(bool),
    DeleteLocalBranch(bool),
    RevokeAuthor(usize),
    ToggleDiagnostics,
    ToggleUiMetrics,
    OpenLogs,
    ClearLogs,
    RevokeImages(usize),
    TrustResource(String),
    RevokeResource(String),
    RestoreDefaults,
}

#[derive(Clone, Copy, Default)]
pub(in crate::ui) struct UiMetrics<'a> {
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) latest: Option<&'a str>,
}

/// Borrowed preferences and the faces available on this machine.
pub(in crate::ui) struct SettingsProps<'a> {
    pub(in crate::ui) metrics: UiMetrics<'a>,
    pub(in crate::ui) settings: &'a UserSettings,
    pub(in crate::ui) interface_fonts: &'a [Face],
    pub(in crate::ui) code_fonts: &'a [Face],
    pub(in crate::ui) interface_font: egui::FontId,
    pub(in crate::ui) code_font: egui::FontId,
    pub(in crate::ui) pending_action: Option<crate::diagnostics::Action>,
    pub(in crate::ui) diagnostic_status: Option<&'static str>,
    pub(in crate::ui) notice: Option<&'a str>,
}

const CODE_SAMPLE: &str = "fn review(path: &str) -> Diff {";
const INTERFACE_SAMPLE: &str = "Interface font preview";
/// Draws the settings page into the editor tab. `events` are applied by the host.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &SettingsProps<'_>) -> Vec<SettingsEvent> {
    let mut events = Vec::new();
    kit::internal_page(ui, crate::shell::InternalPage::Settings, |ui| {
        paint_body(ui, props, &mut events);
    });
    events
}

fn paint_body(ui: &mut egui::Ui, props: &SettingsProps<'_>, events: &mut Vec<SettingsEvent>) {
    if let Some(notice) = props.notice {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    section(ui, "palette", "Theme", "The window color.");
    theme_row(ui, props.settings.theme, events);
    ui.separator();
    section(ui, "text-aa", "Interface", "Labels, buttons, and lists.");
    let interface_size = size_row(
        ui,
        "interface-size",
        props.settings.interface_size,
        MIN_INTERFACE_SIZE,
        MAX_INTERFACE_SIZE,
    );
    if (interface_size - props.settings.interface_size).abs() > f32::EPSILON {
        events.push(SettingsEvent::InterfaceSize(interface_size));
    }
    font_combo(
        ui,
        "interface-font",
        &props.settings.interface_font,
        props.interface_fonts,
        events,
        SettingsEvent::InterfaceFont,
    );
    let mut sample = props.interface_font.clone();
    sample.size = interface_size;
    ui.label(egui::RichText::new(INTERFACE_SAMPLE).font(sample));
    ui.separator();
    code_section(ui, props, events);
    ui.separator();
    markdown_views(ui, props.settings, events);
    ui.separator();
    section(
        ui,
        "map-trifold",
        "Zen navigation",
        "The map over the code.",
    );
    zen_row(ui, props.settings.zen_hud, events);
    ui.label(
        egui::RichText::new("J, K, and the other Zen keys keep working when the map is hidden.")
            .weak(),
    );
    ui.separator();
    pull_settings(ui, props.settings, events);
    author_settings(ui, props.settings, events);
    diagnostics(
        ui,
        events,
        props.pending_action,
        props.diagnostic_status,
        props.metrics,
    );
    image_settings(ui, props.settings, events);
    ui.separator();
    if kit::menu_button(ui, "arrow-counter-clockwise", "Restore defaults").clicked() {
        events.push(SettingsEvent::RestoreDefaults);
    }
}

pub(in crate::ui) fn diagnostics(
    ui: &mut egui::Ui,
    events: &mut Vec<SettingsEvent>,
    pending: Option<crate::diagnostics::Action>,
    status: Option<&str>,
    metrics: UiMetrics<'_>,
) {
    use crate::diagnostics;
    section(
        ui,
        "pulse",
        "Diagnostics",
        "Local operation timing, version, and sanitized error details. Up to four 1 MiB files, replaced as they fill. No code, comments, or credentials.",
    );
    let summary = diagnostics::summary();
    ui.label(&summary);
    let id = ui.make_persistent_id("confirm-clear-logs");
    let confirming = ui.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        if ui
            .add(kit::button(if diagnostics::verbose() {
                "Restore startup level"
            } else {
                "Enable debug until exit"
            }))
            .clicked()
        {
            events.push(SettingsEvent::ToggleDiagnostics);
        }
        if ui
            .add_enabled(pending.is_none(), kit::button("Open logs folder"))
            .clicked()
        {
            events.push(SettingsEvent::OpenLogs);
        }
        if ui.add(kit::button("Copy diagnostic info")).clicked() {
            ui.ctx().copy_text(summary);
        }
        if confirming {
            if ui
                .add_enabled(pending.is_none(), kit::button("Delete all logs now"))
                .clicked()
            {
                events.push(SettingsEvent::ClearLogs);
                ui.data_mut(|d| d.remove::<bool>(id));
            }
            if ui.add(kit::button("Cancel")).clicked() {
                ui.data_mut(|d| d.remove::<bool>(id));
            }
        } else if ui
            .add_enabled(pending.is_none(), kit::button("Clear logs…"))
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(id, true));
        }
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let mut enabled = metrics.enabled;
        if ui
            .checkbox(&mut enabled, "Record UI metrics for this session")
            .changed()
        {
            events.push(SettingsEvent::ToggleUiMetrics);
        }
        if ui
            .add_enabled(metrics.latest.is_some(), kit::button("Copy latest metrics"))
            .clicked()
            && let Some(line) = metrics.latest
        {
            ui.ctx().copy_text(line.to_owned());
        }
    });
    ui.weak("Measures frame rate, panel timings and repaint requests. Copy the latest one-second summary here or follow it in the terminal.");
    if let Some(status) = status {
        ui.label(status);
    }
}

fn author_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    section(
        ui,
        "git-pull-request",
        "Trusted PR authors",
        "Trust applies only to the listed repository. If you also trust the local project, Reviewable runs language servers for these PRs. Revoke to ask again on the next review.",
    );
    if settings.trusted_pr_authors.is_empty() {
        ui.weak("No trusted PR authors.");
    }
    for (index, author) in settings.trusted_pr_authors.iter().enumerate() {
        let key = (&author.platform, &author.repository_id, &author.account_id);
        if permission_row(ui, key, "Revoke", |ui| {
            ui.strong(format!("@{}", author.handle));
            ui.label(format!("{}/{}", author.platform, author.repository));
        })
        .clicked()
        {
            events.push(SettingsEvent::RevokeAuthor(index));
        }
    }
    ui.separator();
}

// Reserve the action column first so even long URLs wrap beside it.
// Key focus to the permission, since removing one row shifts all later rows.
fn permission_row(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    action: &str,
    label: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let id = ui.make_persistent_id((action, key));
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
        let mut row = egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(6, 2))
            .corner_radius(5)
            .begin(ui);
        let content = &mut row.content_ui;
        let size = egui::vec2(
            content.available_width().min(600.),
            content.spacing().interact_size.y,
        );
        let button = content
            .allocate_ui_with_layout(
                size,
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let button = ui.add(kit::animated(
                        egui::Button::new(action).min_size(egui::vec2(80., 0.)),
                    ));
                    if button.hovered() || button.has_focus() {
                        ui.visuals_mut().override_text_color =
                            Some(ui.visuals().strong_text_color());
                    }
                    ui.spacing_mut().item_spacing.y = 2.;
                    ui.with_layout(
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        label,
                    );
                    button
                },
            )
            .inner;
        if ui.is_rect_visible(button.rect) {
            let highlight =
                kit::interaction(ui, id, (button.hovered() || button.has_focus()).into());
            row.frame.fill = ui
                .visuals()
                .selection
                .bg_fill
                .gamma_multiply(0.55 * highlight);
        }
        row.end(ui);
        button
    })
    .inner
}

fn resources_anchor() -> egui::Id {
    egui::Id::unique("settings-markdown-resources")
}

pub(in crate::ui) fn reveal_resources(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(resources_anchor(), ()));
}

fn image_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    if ui
        .data_mut(|data| data.remove_temp::<()>(resources_anchor()))
        .is_some()
    {
        ui.scroll_to_cursor(Some(egui::Align::Min));
    }
    ui.separator();
    section(
        ui,
        "image",
        "Markdown resources",
        "Allow images from these HTTPS sites in Markdown previews and pull requests. Subdomains need separate entries.",
    );
    let id = ui.make_persistent_id("resource-origin");
    let mut input = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut input)
                .hint_text("https://images.example.org")
                .char_limit(265),
        );
        let rule = crate::settings::resource_rule(&input);
        if ui
            .add_enabled(rule.is_some(), kit::button("Add site"))
            .clicked()
            && let Some(origin) = rule
        {
            events.push(SettingsEvent::TrustResource(origin));
            input.clear();
        }
    });
    if !input.is_empty() && crate::settings::resource_rule(&input).is_none() {
        ui.weak("Enter an HTTPS origin without a path, port or wildcard.");
    }
    ui.data_mut(|d| d.insert_temp(id, input));
    for origin in &settings.markdown_resources {
        if permission_row(ui, origin, "Remove", |ui| {
            ui.monospace(origin);
        })
        .clicked()
        {
            events.push(SettingsEvent::RevokeResource(origin.clone()));
        }
    }
    ui.separator();
    section(
        ui,
        "image",
        "External PR images",
        "These repositories may load images from third-party hosts in descriptions and comments. Add a repository from the warning on a pull request.",
    );
    if settings.image_repos.is_empty() {
        ui.weak("No repositories allowed.");
    }
    for (index, repo) in settings.image_repos.iter().enumerate() {
        if permission_row(ui, &repo.id, "Revoke", |ui| {
            ui.label(format!("github.com/{}", repo.name));
        })
        .clicked()
        {
            events.push(SettingsEvent::RevokeImages(index));
        }
    }
}

pub(super) fn pull_width(
    ui: &mut egui::Ui,
    settings: &UserSettings,
    events: &mut Vec<SettingsEvent>,
) {
    let mut mode = settings.pr_page_width;
    ui.horizontal_wrapped(|ui| {
        ui.label("Page width");
        if let Some(width) = choice::group(
            ui,
            mode,
            &[
                (PrPageWidth::Auto, "Auto"),
                (PrPageWidth::Custom, "Custom"),
                (PrPageWidth::Full, "Full width"),
            ],
        ) {
            mode = width;
            events.push(SettingsEvent::PrPageWidth(width));
        }
    });
    ui.add_enabled_ui(mode == PrPageWidth::Custom, |ui| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Custom maximum");
            let mut width = settings.custom_pr_width;
            ui.spacing_mut().slider_width = (ui.available_width() - 110.).clamp(64., 280.);
            if ui
                .add(egui::Slider::new(&mut width, crate::settings::PULL_WIDTH_RANGE).suffix(" pt"))
                .labelled_by(label.id)
                .changed()
            {
                events.push(SettingsEvent::CustomPrWidth(width));
            }
        });
    });
    ui.weak("Auto adapts to the pane up to 1,440 pt. Diffs always use the full width.");
}

fn pull_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    section(
        ui,
        "git-merge",
        "Pull requests",
        "Page layout and defaults for reviews and merges.",
    );
    pull_width(ui, settings, events);
    ui.add_space(8.0);
    let mut attribution = settings.github_review_attribution == GithubReviewAttribution::Include;
    if ui
        .checkbox(
            &mut attribution,
            "Include “Reviewed with Reviewable” in GitHub reviews by default",
        )
        .changed()
    {
        events.push(SettingsEvent::GithubReviewAttribution(if attribution {
            GithubReviewAttribution::Include
        } else {
            GithubReviewAttribution::Omit
        }));
    }
    ui.weak("The footer links to Reviewable on GitHub.");
    ui.add_space(8.0);
    let mut fallback = settings.allow_outside_diff_file_comments;
    if ui
        .checkbox(
            &mut fallback,
            "Use file comments for lines outside the GitHub diff",
        )
        .changed()
    {
        events.push(SettingsEvent::AllowOutsideDiffFileComments(fallback));
    }
    ui.weak("Include the selected code and a permanent link. Turn off to require a range within one diff hunk.");
    ui.add_space(8.0);
    let mut delete = settings.delete_branch_after_merge;
    if ui
        .checkbox(
            &mut delete,
            "Delete the source branch after merging by default",
        )
        .changed()
    {
        events.push(SettingsEvent::DeleteBranchAfterMerge(delete));
    }
    let mut local = settings.delete_local_branch;
    if ui
        .checkbox(
            &mut local,
            "Also delete the local branch after GitHub confirms deletion",
        )
        .changed()
    {
        events.push(SettingsEvent::DeleteLocalBranch(local));
    }
    ui.weak("Applies to automatic and manual deletion. Changed branches and branches checked out in any worktree are kept.");
    ui.separator();
}

fn section(ui: &mut egui::Ui, symbol: &str, title: &str, detail: &str) {
    ui.horizontal_wrapped(|ui| {
        kit::icon(ui, symbol, 18.);
        ui.strong(egui::RichText::new(title).size(kit::section_size(ui)));
    });
    ui.label(egui::RichText::new(detail).weak());
}

fn theme_row(ui: &mut egui::Ui, current: ThemeChoice, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
        if let Some(theme) = choice::group(
            ui,
            current,
            &[
                (ThemeChoice::Dark, "Dark"),
                (ThemeChoice::Light, "Light"),
                (ThemeChoice::System, "Match system"),
            ],
        ) {
            events.push(SettingsEvent::Theme(theme));
        }
    });
}

fn code_section(ui: &mut egui::Ui, props: &SettingsProps<'_>, events: &mut Vec<SettingsEvent>) {
    section(ui, "code", "Code", "Diff and file text.");
    let code_size = size_row(
        ui,
        "code-size",
        props.settings.code_size,
        MIN_CODE_SIZE,
        MAX_CODE_SIZE,
    );
    if (code_size - props.settings.code_size).abs() > f32::EPSILON {
        events.push(SettingsEvent::CodeSize(code_size));
    }
    font_combo(
        ui,
        "code-font",
        &props.settings.code_font,
        props.code_fonts,
        events,
        SettingsEvent::CodeFont,
    );
    let mut code_sample = props.code_font.clone();
    code_sample.size = code_size;
    ui.label(egui::RichText::new(CODE_SAMPLE).font(code_sample));
    deletion_height(ui, props.settings.deleted_lines_popup_height, events);
    hover_delay(ui, props.settings.symbol_hover_delay_ms, events);
    let mut full_width = props.settings.annotation_width == crate::settings::AnnotationWidth::Full;
    if ui
        .checkbox(&mut full_width, "Use the full width for inline annotations")
        .on_hover_text("AI notes and review comments normally wrap at a comfortable reading width.")
        .changed()
    {
        events.push(SettingsEvent::AnnotationWidth(if full_width {
            crate::settings::AnnotationWidth::Full
        } else {
            crate::settings::AnnotationWidth::Reading
        }));
    }
}

fn hover_delay(ui: &mut egui::Ui, mut ms: u16, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Symbol hover delay (ms)");
        let response = ui
            .add(
                egui::DragValue::new(&mut ms)
                    .range(0..=crate::settings::MAX_SYMBOL_HOVER_DELAY_MS)
                    .speed(10),
            )
            .labelled_by(label.id);
        if response.changed() {
            events.push(SettingsEvent::SymbolHoverDelay(ms));
        }
    });
    ui.weak("Hold Ctrl or Cmd to show the toolbar immediately. Set to 0 to skip the delay.");
}

fn deletion_height(ui: &mut egui::Ui, mut lines: u16, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Deleted lines popup height (lines)");
        let response = ui
            .add(
                egui::DragValue::new(&mut lines)
                    .range(1..=crate::settings::MAX_DELETED_LINES_POPUP_HEIGHT),
            )
            .labelled_by(label.id);
        if response.changed() {
            events.push(SettingsEvent::DeletedLinesPopupHeight(lines));
        }
    });
    ui.weak("Unified diffs show up to this many deleted lines when the popup opens.");
}

fn size_row(ui: &mut egui::Ui, salt: &str, value: f32, min: f32, max: f32) -> f32 {
    let mut size = value;
    ui.push_id(salt, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Size");
            ui.spacing_mut().slider_width = (ui.available_width() - 96.).clamp(64., 280.);
            ui.add(
                egui::Slider::new(&mut size, min..=max)
                    .clamping(egui::SliderClamping::Edits)
                    .step_by(0.5)
                    .fixed_decimals(1),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        });
    });
    size
}

fn font_combo(
    ui: &mut egui::Ui,
    salt: &str,
    selected: &str,
    choices: &[Face],
    events: &mut Vec<SettingsEvent>,
    choose: fn(String) -> SettingsEvent,
) {
    let label = choice_label(selected, choices);
    ui.horizontal_wrapped(|ui| {
        ui.label("Font");
        egui::ComboBox::from_id_salt(ui.make_persistent_id(salt))
            .selected_text(label)
            .width(ui.available_width().min(320.))
            .truncate()
            .show_ui(ui, |ui| {
                for face in choices {
                    let response = choice::toggle(ui, (face.id == selected).into(), &face.label);
                    if response.clicked() && face.id != selected {
                        events.push(choose(face.id.clone()));
                    }
                }
            });
    });
}

fn choice_label(id: &str, choices: &[Face]) -> String {
    choices
        .iter()
        .find(|face| face.id == id)
        .map_or_else(|| id.to_owned(), |face| face.label.clone())
}

pub(super) fn markdown_views(
    ui: &mut egui::Ui,
    settings: &crate::settings::UserSettings,
    events: &mut Vec<SettingsEvent>,
) {
    use crate::settings::MarkdownMode;
    let mut views = settings.markdown_views;
    section(
        ui,
        "eye",
        "Markdown views",
        "Diffs start in the first view and remember your choice until you quit. In Zen, Tab moves forward and Shift+Tab moves back.",
    );
    ui.horizontal_wrapped(|ui| {
        ui.label("Zen Tab order");
        for index in 0..4 {
            if index > 0 {
                ui.weak("→");
            }
            egui::ComboBox::from_id_salt(("markdown-order", index))
                .width(80.)
                .selected_text(views.order[index].label())
                .show_ui(ui, |ui| {
                    for (other, mode) in views.order.into_iter().enumerate() {
                        if ui.selectable_label(index == other, mode.label()).clicked() {
                            views.order.swap(index, other);
                        }
                    }
                });
        }
        if views.order != MarkdownMode::ALL && ui.link("Reset order").clicked() {
            views.order = MarkdownMode::ALL;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Read-only files");
        if let Some(value) = choice::group(
            ui,
            views.preview_files,
            &[(true, "Preview"), (false, "Source")],
        ) {
            views.preview_files = value;
        }
    });
    if views != settings.markdown_views {
        events.push(SettingsEvent::MarkdownViews(views));
    }
}

fn zen_row(ui: &mut egui::Ui, current: ZenHud, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Navigation map");
        if let Some(hud) = choice::group(
            ui,
            current,
            &[(ZenHud::Shown, "Show"), (ZenHud::Hidden, "Hide")],
        ) {
            events.push(SettingsEvent::ZenHud(hud));
        }
    });
}

#[test]
fn permission_actions_stay_aligned_beside_wrapped_sites() {
    let ctx = egui::Context::default();
    for width in [260., 1100.] {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(width);
            let right = ui.max_rect().right();
            let mut actions = Vec::new();
            for site in [
                "https://example.org",
                "https://github-production-user-asset-6210df.s3.amazonaws.com",
            ] {
                let mut label = egui::Rect::NOTHING;
                let button = permission_row(ui, site, "Remove", |ui| {
                    label = ui.monospace(site).rect;
                });
                assert!(
                    label.right() <= button.rect.left(),
                    "URL overlaps its action"
                );
                assert!(button.rect.right() <= right, "action clipped");
                actions.push(button.rect);
            }
            assert_eq!(actions[0].right(), actions[1].right());
        });
        output.textures_delta.clear();
    }
}
