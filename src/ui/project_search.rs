//! VSCode-style project-wide search panel for the left sidebar.
//!
//! Paints from borrowed [`ProjectSearchProps`] and returns [`ProjectSearchReport`].
//! Does not read `ReviewApp`, `RepositorySession`, or `Cmd`.

use std::collections::HashSet;

use super::file_icons::EntryKind;
use super::file_icons::SETI_FAMILY;
use super::file_icons::file_icon;
use super::kit::row::RowState;
use super::kit::{
    COMPACT_SIZE as ICON_BUTTON_SIZE, choice, compact_icon_button, describe, icon_control,
    phosphor_icon,
};
use super::progress;
use crate::search::FileSearchResults;
use crate::search::MatchCase;
use crate::search::MatchWord;
use crate::search::ProjectSearchResults;
use crate::search::SearchMatch;

const CARE_DOWN_ICON: &str = "caret-down";
const CARET_RIGHT_ICON: &str = "caret-right";
const DETAILS_ICON: &str = "dots-three";
const REFRESH_ICON: &str = "arrow-clockwise";
const CLEAR_ICON: &str = "x";
const COLLAPSE_ALL_ICON: &str = "arrows-in-line-vertical";
const EXPAND_ALL_ICON: &str = "arrows-out-line-vertical";

const PANEL_PAD_X: i8 = 8;
const PANEL_PAD_TOP: i8 = 4;
const PANEL_PAD_BOTTOM: i8 = 6;
const ROW_GAP: f32 = 4.0;
const ROW_PAD_X: f32 = 6.0;

/// Whether the include/exclude filter inputs are expanded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum FilterVisibility {
    /// Hide the include/exclude fields until requested.
    #[default]
    Hidden,
    /// Show the include/exclude fields below the search toolbar.
    Shown,
}

impl FilterVisibility {
    pub(in crate::ui) fn toggled(self) -> Self {
        match self {
            Self::Hidden => Self::Shown,
            Self::Shown => Self::Hidden,
        }
    }
}

/// Whether the search input should request keyboard focus on this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum FocusRequest {
    /// Leave focus alone.
    #[default]
    None,
    /// Focus the query input and select its contents.
    Query,
}

/// Currently selected match row in the results list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ActiveHitRef<'a> {
    pub(in crate::ui) path: &'a str,
    pub(in crate::ui) line: u32,
    pub(in crate::ui) start: usize,
}

/// Live progress snapshot while a background search thread is running.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct SearchProgressView<'a> {
    pub(in crate::ui) detail: &'a str,
    pub(in crate::ui) fraction: Option<f32>,
}

/// Borrowed state for an open repository's project search panel.
pub(in crate::ui) struct ProjectSearchRepo<'a> {
    pub(in crate::ui) query: &'a str,
    pub(in crate::ui) case: MatchCase,
    pub(in crate::ui) word: MatchWord,
    pub(in crate::ui) filters: FilterVisibility,
    pub(in crate::ui) include: &'a str,
    pub(in crate::ui) exclude: &'a str,
    pub(in crate::ui) results: &'a ProjectSearchResults,
    /// Query text that produced `results`.
    pub(in crate::ui) searched_query: &'a str,
    pub(in crate::ui) collapsed: &'a HashSet<String>,
    pub(in crate::ui) active_hit: Option<ActiveHitRef<'a>>,
    pub(in crate::ui) searching: Option<SearchProgressView<'a>>,
    pub(in crate::ui) focus: FocusRequest,
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct ProjectSearchProps<'a> {
    /// Absent until a repository is open.
    pub(in crate::ui) repo: Option<ProjectSearchRepo<'a>>,
}

/// User actions emitted by the project search sidebar panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ProjectSearchEvent {
    QueryChanged(String),
    ToggleCase,
    ToggleWord,
    ToggleFilters,
    IncludeChanged(String),
    ExcludeChanged(String),
    Submit,
    Clear,
    Cancel,
    ToggleFileCollapsed(String),
    CollapseAll,
    ExpandAll,
    OpenHit {
        path: String,
        line: u32,
        start: usize,
        end: usize,
        command: bool,
    },
}

/// Everything [`show`] reports for one frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct ProjectSearchReport {
    pub(in crate::ui) events: Vec<ProjectSearchEvent>,
    pub(in crate::ui) took_focus: bool,
    pub(in crate::ui) focused_input: bool,
}

/// Paints the project search panel in the left sidebar.
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    props: &ProjectSearchProps<'_>,
) -> ProjectSearchReport {
    let mut report = ProjectSearchReport::default();
    let available_width = ui.available_width().max(0.0);
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: PANEL_PAD_X,
            right: PANEL_PAD_X,
            top: PANEL_PAD_TOP,
            bottom: PANEL_PAD_BOTTOM,
        })
        .show(ui, |ui| {
            let inner_width = (available_width - 2.0 * f32::from(PANEL_PAD_X)).max(0.0);
            ui.set_max_width(inner_width);
            let Some(repo) = &props.repo else {
                ui.label("Open a repository to search across project files.");
                return;
            };

            paint_query_row(ui, repo, &mut report);
            ui.add_space(6.0);
            paint_options_row(ui, repo, &mut report);

            if repo.filters == FilterVisibility::Shown {
                ui.add_space(6.0);
                paint_filter_inputs(ui, repo, &mut report);
            }

            ui.add_space(4.0);
            paint_summary_row(ui, repo, &mut report);
            paint_progress_divider(ui, repo.searching);
            ui.add_space(2.0);
            paint_results(ui, repo, &mut report);
        });

    report
}

fn paint_query_row(
    ui: &mut egui::Ui,
    repo: &ProjectSearchRepo<'_>,
    report: &mut ProjectSearchReport,
) {
    let query_id = ui.make_persistent_id("project-search-query");
    let mut text = repo.query.to_owned();
    let has_clear = !repo.query.is_empty();
    let clear_reserve = if has_clear {
        ICON_BUTTON_SIZE + ROW_GAP
    } else {
        0.0
    };
    let input_width = (ui.available_width() - clear_reserve).max(24.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_GAP;
        if repo.focus == FocusRequest::Query {
            ui.memory_mut(|mem| mem.request_focus(query_id));
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(query_id)
                .desired_width(input_width)
                .hint_text("Search in project"),
        );
        if repo.focus == FocusRequest::Query {
            response.request_focus();
            if let Some(mut edit_state) = egui::TextEdit::load_state(ui.ctx(), query_id) {
                edit_state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::select_all_str(&text)));
                edit_state.store(ui.ctx(), query_id);
            }
            report.took_focus = true;
        }
        if response.has_focus() {
            report.focused_input = true;
        }
        if response.changed() {
            report.events.push(ProjectSearchEvent::QueryChanged(text));
        }
        if (response.lost_focus() || response.has_focus())
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
            && !repo.query.is_empty()
        {
            report.events.push(ProjectSearchEvent::Submit);
        }
        if repo.searching.is_some()
            && (response.has_focus() || response.lost_focus())
            && ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            report.events.push(ProjectSearchEvent::Cancel);
        }
        if has_clear && compact_icon_button(ui, CLEAR_ICON, "×", "Clear search").clicked() {
            report.events.push(ProjectSearchEvent::Clear);
        }
    });
}

fn paint_options_row(
    ui: &mut egui::Ui,
    repo: &ProjectSearchRepo<'_>,
    report: &mut ProjectSearchReport,
) {
    let has_files = !repo.results.files.is_empty();
    let all_collapsed = has_files
        && repo
            .results
            .files
            .iter()
            .all(|file| repo.collapsed.contains(&file.path));
    let filters_active = repo.filters == FilterVisibility::Shown
        || !repo.include.trim().is_empty()
        || !repo.exclude.trim().is_empty();

    let (left_events, right_events) = egui::Sides::new().show(
        ui,
        |ui| {
            let mut events = Vec::new();
            ui.spacing_mut().item_spacing.x = ROW_GAP;
            ui.spacing_mut().button_padding = egui::vec2(5.0, 2.0);
            if choice::match_case(ui, (repo.case == MatchCase::Sensitive).into()).clicked() {
                events.push(ProjectSearchEvent::ToggleCase);
            }
            if describe(
                choice::toggle(ui, (repo.word == MatchWord::WholeWord).into(), "Word"),
                "Match whole word",
            )
            .clicked()
            {
                events.push(ProjectSearchEvent::ToggleWord);
            }
            ui.spacing_mut().button_padding.x = 2.;
            let label = icon_control(DETAILS_ICON, "…", 14.);
            let filter = choice::button(ui, filters_active.into(), label)
                .min_size(egui::Vec2::splat(ICON_BUTTON_SIZE));
            if describe(ui.add(filter), "Files to include / exclude")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                events.push(ProjectSearchEvent::ToggleFilters);
            }
            events
        },
        |ui| {
            let mut events = Vec::new();
            ui.spacing_mut().item_spacing.x = ROW_GAP;
            if has_files {
                let (icon, fallback, tip, event) = if all_collapsed {
                    (
                        EXPAND_ALL_ICON,
                        "+",
                        "Expand all files",
                        ProjectSearchEvent::ExpandAll,
                    )
                } else {
                    (
                        COLLAPSE_ALL_ICON,
                        "−",
                        "Collapse all files",
                        ProjectSearchEvent::CollapseAll,
                    )
                };
                if compact_icon_button(ui, icon, fallback, tip).clicked() {
                    events.push(event);
                }
            }
            if !repo.query.is_empty()
                && compact_icon_button(ui, REFRESH_ICON, "↻", "Refresh search").clicked()
            {
                events.push(ProjectSearchEvent::Submit);
            }
            events
        },
    );
    report.events.extend(left_events);
    report.events.extend(right_events);
}

fn paint_filter_inputs(
    ui: &mut egui::Ui,
    repo: &ProjectSearchRepo<'_>,
    report: &mut ProjectSearchReport,
) {
    let width = ui.available_width().max(24.0);
    let include_id = ui.make_persistent_id("project-search-include");
    let exclude_id = ui.make_persistent_id("project-search-exclude");

    ui.label(egui::RichText::new("Files to include").small().weak());
    ui.add_space(2.0);
    let mut include = repo.include.to_owned();
    let inc_resp = ui.add(
        egui::TextEdit::singleline(&mut include)
            .id(include_id)
            .desired_width(width)
            .hint_text("e.g. *.rs, src/**"),
    );
    if inc_resp.has_focus() {
        report.focused_input = true;
    }
    if inc_resp.changed() {
        report
            .events
            .push(ProjectSearchEvent::IncludeChanged(include));
    }
    if inc_resp.lost_focus()
        && ui.input(|input| input.key_pressed(egui::Key::Enter))
        && !repo.query.is_empty()
    {
        report.events.push(ProjectSearchEvent::Submit);
    }

    ui.add_space(6.0);
    ui.label(egui::RichText::new("Files to exclude").small().weak());
    ui.add_space(2.0);
    let mut exclude = repo.exclude.to_owned();
    let exc_resp = ui.add(
        egui::TextEdit::singleline(&mut exclude)
            .id(exclude_id)
            .desired_width(width)
            .hint_text("e.g. tests/**, *.lock"),
    );
    if exc_resp.has_focus() {
        report.focused_input = true;
    }
    if exc_resp.changed() {
        report
            .events
            .push(ProjectSearchEvent::ExcludeChanged(exclude));
    }
    if exc_resp.lost_focus()
        && ui.input(|input| input.key_pressed(egui::Key::Enter))
        && !repo.query.is_empty()
    {
        report.events.push(ProjectSearchEvent::Submit);
    }
}

fn paint_summary_row(
    ui: &mut egui::Ui,
    repo: &ProjectSearchRepo<'_>,
    report: &mut ProjectSearchReport,
) {
    const SUMMARY_ROW_HEIGHT: f32 = 22.0;
    let width = ui.available_width().max(0.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, SUMMARY_ROW_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(SUMMARY_ROW_HEIGHT);
            if let Some(progress) = repo.searching {
                egui::Sides::new().shrink_left().show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        progress::paint_spinner(ui, 11.0);
                        let label = if progress.detail.is_empty() {
                            "Searching…"
                        } else {
                            progress.detail
                        };
                        ui.add(
                            egui::Label::new(egui::RichText::new(label).small().weak()).truncate(),
                        );
                    },
                    |ui| {
                        if ui
                            .add(crate::ui::kit::small_button("Cancel"))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            report.events.push(ProjectSearchEvent::Cancel);
                        }
                    },
                );
                return;
            }

            if repo.query.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("Type to search across all project files.")
                            .small()
                            .weak(),
                    )
                    .truncate(),
                );
                return;
            }

            if repo.searched_query.is_empty() {
                return;
            }

            let summary = format_summary(repo.results);
            ui.add(egui::Label::new(egui::RichText::new(summary).small().weak()).truncate());
        },
    );
}

/// Fixed-height divider between the search summary and results.
///
/// While a slow search is running, paints a thin progress bar in the exact same
/// slot so showing or hiding progress never shifts the layout.
fn paint_progress_divider(ui: &mut egui::Ui, searching: Option<SearchProgressView<'_>>) {
    const STRIP_HEIGHT: f32 = 6.0;
    const BAR_HEIGHT: f32 = 2.5;
    let width = ui.available_width().max(0.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, STRIP_HEIGHT), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    if let Some(view) = searching {
        let bar_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(width, BAR_HEIGHT));
        progress::paint_bar_in_rect(ui, bar_rect, view.fraction);
    } else {
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().hline(rect.x_range(), rect.center().y, stroke);
    }
}

fn format_summary(results: &ProjectSearchResults) -> String {
    if results.total_matches == 0 {
        return "No results found.".to_owned();
    }
    let result_word = if results.total_matches == 1 {
        "result"
    } else {
        "results"
    };
    let file_count = results.files.len();
    let file_word = if file_count == 1 { "file" } else { "files" };
    let cap_note = if results.truncated { " (capped)" } else { "" };
    format!(
        "{} {result_word} in {file_count} {file_word}{cap_note}",
        results.total_matches
    )
}

#[derive(Clone, Copy)]
enum ResultRow {
    File(usize),
    Hit { file_idx: usize, match_idx: usize },
}

fn flatten_visible_rows(
    results: &ProjectSearchResults,
    collapsed: &HashSet<String>,
) -> Vec<ResultRow> {
    let mut rows = Vec::with_capacity(results.files.len() + results.total_matches);
    for (file_idx, file) in results.files.iter().enumerate() {
        rows.push(ResultRow::File(file_idx));
        if !collapsed.contains(&file.path) {
            for match_idx in 0..file.matches.len() {
                rows.push(ResultRow::Hit {
                    file_idx,
                    match_idx,
                });
            }
        }
    }
    rows
}

fn paint_results(
    ui: &mut egui::Ui,
    repo: &ProjectSearchRepo<'_>,
    report: &mut ProjectSearchReport,
) {
    if repo.results.files.is_empty() {
        return;
    }

    let rows = flatten_visible_rows(repo.results, repo.collapsed);
    let body_font = egui::TextStyle::Body.resolve(ui.style());
    let mono_font = egui::FontId::new(
        (body_font.size - 1.0).max(11.0),
        egui::FontFamily::Monospace,
    );
    let body_h = ui.ctx().fonts_mut(|fonts| fonts.row_height(&body_font));
    let row_h = (body_h + 2.0 * ui.spacing().button_padding.y).max(22.0);
    let metrics = ResultMetrics {
        body_font,
        mono_font,
        body_h,
        row_h,
    };

    egui::ScrollArea::vertical()
        .id_salt("sidebar-search-results")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let row_width = ui.available_width().max(0.0);
            for row_index in range {
                match rows[row_index] {
                    ResultRow::File(file_idx) => {
                        let file = &repo.results.files[file_idx];
                        let collapsed = repo.collapsed.contains(&file.path);
                        let response = paint_file_header(
                            ui,
                            file,
                            if collapsed {
                                CollapseState::Collapsed
                            } else {
                                CollapseState::Expanded
                            },
                            row_width,
                            &metrics,
                        );
                        if response.clicked() {
                            report
                                .events
                                .push(ProjectSearchEvent::ToggleFileCollapsed(file.path.clone()));
                        }
                    }
                    ResultRow::Hit {
                        file_idx,
                        match_idx,
                    } => {
                        let file = &repo.results.files[file_idx];
                        let hit = &file.matches[match_idx];
                        let selected = repo.active_hit.is_some_and(|active| {
                            active.path == file.path
                                && active.line == hit.line
                                && active.start == hit.start
                        });
                        let response = paint_match_row(
                            ui,
                            &file.path,
                            match_idx,
                            hit,
                            RowState::from(selected),
                            row_width,
                            &metrics,
                        );
                        if response.clicked() {
                            report.events.push(ProjectSearchEvent::OpenHit {
                                path: file.path.clone(),
                                line: hit.line,
                                start: hit.start,
                                end: hit.end,
                                command: super::text_view::ctrl_or_cmd(ui),
                            });
                        }
                    }
                }
            }
        });
}

struct ResultMetrics {
    body_font: egui::FontId,
    mono_font: egui::FontId,
    body_h: f32,
    row_h: f32,
}

#[derive(Clone, Copy)]
enum CollapseState {
    Expanded,
    Collapsed,
}

fn paint_file_header(
    ui: &mut egui::Ui,
    file: &FileSearchResults,
    collapse: CollapseState,
    row_width: f32,
    metrics: &ResultMetrics,
) -> egui::Response {
    let desired = egui::vec2(row_width, metrics.row_h);
    let (_, rect) = ui.allocate_space(desired);
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id(("search-file", file.path.as_str())),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&file.path);

    if ui.is_rect_visible(rect) {
        let color = RowState::Idle.paint(ui, &response);

        // Paint count pill on the right so it never gets pushed off-screen.
        let count_text = file.matches.len().to_string();
        let count_font = egui::FontId::new(
            (metrics.body_font.size - 1.5).max(10.0),
            egui::FontFamily::Proportional,
        );
        let count_galley =
            ui.painter()
                .layout_no_wrap(count_text, count_font, ui.visuals().weak_text_color());
        let badge_pad_x = 6.0;
        let badge_w = count_galley.size().x + 2.0 * badge_pad_x;
        let badge_h = (count_galley.size().y + 2.0).min(rect.height() - 4.0);
        let badge_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - badge_w - ROW_PAD_X,
                rect.center().y - badge_h * 0.5,
            ),
            egui::vec2(badge_w, badge_h),
        );
        ui.painter().rect_filled(
            badge_rect,
            badge_h * 0.5,
            ui.visuals().widgets.inactive.bg_fill,
        );
        ui.painter().galley(
            egui::pos2(
                badge_rect.center().x - count_galley.size().x * 0.5,
                badge_rect.center().y - count_galley.size().y * 0.5,
            ),
            count_galley,
            ui.visuals().weak_text_color(),
        );

        let text_clip = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(
                (badge_rect.left() - ROW_PAD_X).max(rect.left()),
                rect.bottom(),
            ),
        )
        .intersect(ui.clip_rect());

        let job = file_header_job(ui, &file.path, collapse, metrics);
        let galley = ui.painter().layout_job(job);
        let pos = egui::pos2(
            rect.left() + ROW_PAD_X,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter_at(text_clip).galley(pos, galley, color);
    }

    response
}

fn file_header_job(
    ui: &egui::Ui,
    path: &str,
    collapse: CollapseState,
    metrics: &ResultMetrics,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let caret_name = match collapse {
        CollapseState::Expanded => CARE_DOWN_ICON,
        CollapseState::Collapsed => CARET_RIGHT_ICON,
    };
    let caret_fallback = match collapse {
        CollapseState::Expanded => "▾",
        CollapseState::Collapsed => "▸",
    };
    match phosphor_icon(caret_name) {
        Some((glyph, mut font)) => {
            font.size = (metrics.body_font.size - 1.0).max(11.0);
            job.append(
                &glyph.to_string(),
                0.0,
                egui::TextFormat {
                    font_id: font,
                    color: ui.visuals().weak_text_color(),
                    valign: egui::Align::Center,
                    line_height: Some(metrics.body_h),
                    ..Default::default()
                },
            );
        }
        None => {
            job.append(
                caret_fallback,
                0.0,
                egui::TextFormat {
                    font_id: metrics.body_font.clone(),
                    color: ui.visuals().weak_text_color(),
                    valign: egui::Align::Center,
                    line_height: Some(metrics.body_h),
                    ..Default::default()
                },
            );
        }
    }

    // File type Seti glyph.
    let icon = file_icon(path, EntryKind::File);
    let seti_font = egui::FontId::new(
        metrics.body_font.size,
        egui::FontFamily::Name(SETI_FAMILY.into()),
    );
    let (glyph, icon_color) = super::file_icons::icon_glyph_and_color(ui, icon);
    job.append(
        &glyph.to_string(),
        4.0,
        egui::TextFormat {
            font_id: seti_font,
            color: icon_color,
            valign: egui::Align::Center,
            line_height: Some(metrics.body_h),
            ..Default::default()
        },
    );

    let (dir, name) = match path.rsplit_once('/') {
        Some((dir, name)) => (Some(dir), name),
        None => (None, path),
    };
    job.append(
        name,
        4.0,
        egui::TextFormat {
            font_id: metrics.body_font.clone(),
            color: ui.visuals().strong_text_color(),
            valign: egui::Align::Center,
            line_height: Some(metrics.body_h),
            ..Default::default()
        },
    );
    if let Some(dir) = dir {
        job.append(
            dir,
            6.0,
            egui::TextFormat {
                font_id: egui::FontId::new(
                    (metrics.body_font.size - 1.0).max(10.5),
                    egui::FontFamily::Proportional,
                ),
                color: ui.visuals().weak_text_color(),
                valign: egui::Align::Center,
                line_height: Some(metrics.body_h),
                ..Default::default()
            },
        );
    }

    job
}

fn paint_match_row(
    ui: &mut egui::Ui,
    path: &str,
    match_idx: usize,
    hit: &SearchMatch,
    state: RowState,
    row_width: f32,
    metrics: &ResultMetrics,
) -> egui::Response {
    let desired = egui::vec2(row_width, metrics.row_h);
    let (_, rect) = ui.allocate_space(desired);
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id(("search-hit", path, hit.line, hit.start, match_idx)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{path}:{}\n{}", hit.line, hit.preview));

    if ui.is_rect_visible(rect) {
        let color = state.paint(ui, &response);

        let job = match_row_job(ui, hit, metrics);
        let galley = ui.painter().layout_job(job);
        let indent = 20.0;
        let pos = egui::pos2(
            rect.left() + indent,
            rect.center().y - galley.size().y * 0.5,
        );
        let clip = egui::Rect::from_min_max(
            rect.min,
            egui::pos2((rect.right() - ROW_PAD_X).max(rect.left()), rect.bottom()),
        )
        .intersect(ui.clip_rect());
        ui.painter_at(clip).galley(pos, galley, color);
    }

    response
}

fn match_row_job(
    ui: &egui::Ui,
    hit: &SearchMatch,
    metrics: &ResultMetrics,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let line_label = format!("{:>4}  ", hit.line);
    job.append(
        &line_label,
        0.0,
        egui::TextFormat {
            font_id: metrics.mono_font.clone(),
            color: ui.visuals().weak_text_color(),
            valign: egui::Align::Center,
            line_height: Some(metrics.body_h),
            ..Default::default()
        },
    );

    let (before, matched, after) = hit.preview_parts();
    let normal_fmt = egui::TextFormat {
        font_id: metrics.mono_font.clone(),
        color: ui.visuals().text_color(),
        valign: egui::Align::Center,
        line_height: Some(metrics.body_h),
        ..Default::default()
    };
    let highlight_fill = if ui.visuals().dark_mode {
        egui::Color32::from_rgba_unmultiplied(255, 200, 64, 95)
    } else {
        egui::Color32::from_rgba_unmultiplied(255, 208, 64, 150)
    };
    let highlight_text = if ui.visuals().dark_mode {
        egui::Color32::from_rgb(255, 245, 200)
    } else {
        egui::Color32::from_rgb(30, 24, 0)
    };
    let match_fmt = egui::TextFormat {
        font_id: metrics.mono_font.clone(),
        color: highlight_text,
        background: highlight_fill,
        valign: egui::Align::Center,
        line_height: Some(metrics.body_h),
        ..Default::default()
    };

    if !before.is_empty() {
        job.append(before, 0.0, normal_fmt.clone());
    }
    if !matched.is_empty() {
        job.append(matched, 0.0, match_fmt);
    }
    if !after.is_empty() {
        job.append(after, 0.0, normal_fmt);
    }

    job
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::search::FileSearchResults;
    use crate::search::MatchCase;
    use crate::search::MatchWord;
    use crate::search::ProjectSearchResults;

    use super::CARE_DOWN_ICON;
    use super::CARET_RIGHT_ICON;
    use super::CLEAR_ICON;
    use super::COLLAPSE_ALL_ICON;
    use super::DETAILS_ICON;
    use super::EXPAND_ALL_ICON;
    use super::FilterVisibility;
    use super::FocusRequest;
    use super::ProjectSearchEvent;
    use super::ProjectSearchProps;
    use super::ProjectSearchRepo;
    use super::REFRESH_ICON;
    use super::SearchProgressView;

    fn sample_results() -> ProjectSearchResults {
        ProjectSearchResults {
            files: vec![
                FileSearchResults {
                    path: "src/ui/sidebar.rs".to_owned(),
                    matches: vec![
                        crate::ui::fixtures::sidebar_hit(20, "pub(in crate::ui) enum SidebarTab {"),
                        crate::ui::fixtures::sidebar_hit(
                            67,
                            "    ui.selectable_value(&mut tab, SidebarTab::Files, \"Files\");",
                        ),
                    ],
                },
                FileSearchResults {
                    path: "src/ui/app/mod.rs".to_owned(),
                    matches: vec![crate::ui::fixtures::sidebar_hit(
                        43,
                        "            sidebar_tab: SidebarTab::Git,",
                    )],
                },
            ],
            total_matches: 3,
            files_scanned: 12,
            truncated: false,
        }
    }

    #[test]
    fn sidebar_previews_highlight_the_whole_query() {
        for results in [sample_results(), crate::ui::fixtures::search_results()] {
            for file in results.files {
                for hit in file.matches {
                    assert_eq!(hit.preview_parts().1, "SidebarTab");
                }
            }
        }
    }

    #[test]
    fn all_project_search_phosphor_icons_exist() {
        for icon in [
            CARE_DOWN_ICON,
            CARET_RIGHT_ICON,
            DETAILS_ICON,
            REFRESH_ICON,
            CLEAR_ICON,
            COLLAPSE_ALL_ICON,
            EXPAND_ALL_ICON,
        ] {
            assert!(
                crate::ui::kit::phosphor_icon(icon).is_some(),
                "missing phosphor icon {icon}"
            );
        }
    }

    #[test]
    fn clicking_a_match_row_emits_open_hit_with_exact_location() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);

        let results = sample_results();
        let collapsed = HashSet::new();
        let props = ProjectSearchProps {
            repo: Some(ProjectSearchRepo {
                query: "SidebarTab",
                case: MatchCase::Insensitive,
                word: MatchWord::Any,
                filters: FilterVisibility::Hidden,
                include: "",
                exclude: "",
                results: &results,
                searched_query: "SidebarTab",
                collapsed: &collapsed,
                active_hit: None,
                searching: None,
                focus: FocusRequest::None,
            }),
        };

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 520.0));
        let mut hit_pos = None;
        let first = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        for clipped in &first.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text().contains("SidebarTab::Files")
            {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                hit_pos = Some(rect.center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = hit_pos.expect("match row should paint");

        let mut events = Vec::new();
        for pressed in [true, false] {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    events.extend(super::show(ui, &props).events);
                },
            );
            output.drop_without_applying_deltas();
        }
        assert_eq!(
            events,
            vec![ProjectSearchEvent::OpenHit {
                path: "src/ui/sidebar.rs".to_owned(),
                line: 67,
                start: 34,
                end: 44,
                command: false,
            }]
        );
    }

    #[test]
    fn searching_state_shows_cancel_button_and_emits_cancel_event() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);

        let results = ProjectSearchResults::default();
        let collapsed = HashSet::new();
        let props = ProjectSearchProps {
            repo: Some(ProjectSearchRepo {
                query: "needle",
                case: MatchCase::Insensitive,
                word: MatchWord::Any,
                filters: FilterVisibility::Hidden,
                include: "",
                exclude: "",
                results: &results,
                searched_query: "",
                collapsed: &collapsed,
                active_hit: None,
                searching: Some(SearchProgressView {
                    detail: "14 / 100 files",
                    fraction: Some(0.14),
                }),
                focus: FocusRequest::None,
            }),
        };

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 520.0));
        let mut cancel_pos = None;
        let first = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        for clipped in &first.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Cancel"
            {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                cancel_pos = Some(rect.center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = cancel_pos.expect("Cancel button should paint while searching");

        let mut events = Vec::new();
        for pressed in [true, false] {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    events.extend(super::show(ui, &props).events);
                },
            );
            output.drop_without_applying_deltas();
        }
        assert_eq!(events, vec![ProjectSearchEvent::Cancel]);
    }

    #[test]
    fn search_sidebar_keeps_horizontal_padding_and_never_overflows_right_edge() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let results = sample_results();
        let empty_results = ProjectSearchResults::default();
        let collapsed = HashSet::new();
        let pad = f32::from(super::PANEL_PAD_X);
        let cases = padding_test_cases(&results, &empty_results, &collapsed);

        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            ctx.set_visuals(visuals);
            for width in [180.0_f32, 240.0, 280.0, 360.0] {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 520.0));
                for (name, props) in &cases {
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ui| {
                            crate::ui::kit::column_ui(ui, screen, "col-search-test", |ui| {
                                let _ = super::show(ui, props);
                            });
                        },
                    );
                    let shapes = output.shapes.clone();
                    output.drop_without_applying_deltas();
                    for clipped in &shapes {
                        assert_shape_within_padding(
                            &clipped.shape,
                            clipped.clip_rect,
                            screen,
                            pad,
                            name,
                            width,
                        );
                    }
                }
            }
        }
    }

    fn padding_test_cases<'a>(
        results: &'a ProjectSearchResults,
        empty_results: &'a ProjectSearchResults,
        collapsed: &'a HashSet<String>,
    ) -> [(&'static str, ProjectSearchProps<'a>); 3] {
        [
            (
                "empty",
                ProjectSearchProps {
                    repo: Some(ProjectSearchRepo {
                        query: "",
                        case: MatchCase::Insensitive,
                        word: MatchWord::Any,
                        filters: FilterVisibility::Hidden,
                        include: "",
                        exclude: "",
                        results: empty_results,
                        searched_query: "",
                        collapsed,
                        active_hit: None,
                        searching: None,
                        focus: FocusRequest::None,
                    }),
                },
            ),
            (
                "results-and-filters",
                ProjectSearchProps {
                    repo: Some(ProjectSearchRepo {
                        query: "SidebarTab",
                        case: MatchCase::Sensitive,
                        word: MatchWord::WholeWord,
                        filters: FilterVisibility::Shown,
                        include: "src/**/*.rs",
                        exclude: "**/tests.rs",
                        results,
                        searched_query: "SidebarTab",
                        collapsed,
                        active_hit: None,
                        searching: None,
                        focus: FocusRequest::None,
                    }),
                },
            ),
            (
                "searching",
                ProjectSearchProps {
                    repo: Some(ProjectSearchRepo {
                        query: "needle",
                        case: MatchCase::Insensitive,
                        word: MatchWord::Any,
                        filters: FilterVisibility::Hidden,
                        include: "",
                        exclude: "",
                        results: empty_results,
                        searched_query: "",
                        collapsed,
                        active_hit: None,
                        searching: Some(SearchProgressView {
                            detail: "14 / 100 files · 5 matches",
                            fraction: Some(0.14),
                        }),
                        focus: FocusRequest::None,
                    }),
                },
            ),
        ]
    }

    fn assert_shape_within_padding(
        shape: &egui::Shape,
        clip_rect: egui::Rect,
        screen: egui::Rect,
        pad: f32,
        case: &str,
        width: f32,
    ) {
        let min_left = screen.left() + pad - 1.5;
        let max_right = screen.right() - pad + 1.5;
        match shape {
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    assert_shape_within_padding(child, clip_rect, screen, pad, case, width);
                }
            }
            egui::Shape::Rect(rect) => {
                if rect.fill == egui::Color32::TRANSPARENT && rect.stroke.width <= 0.0 {
                    return;
                }
                let visible = rect.rect.intersect(clip_rect);
                if visible.width() <= 0.0 || visible.height() <= 0.0 {
                    return;
                }
                assert!(
                    rect.rect.left() >= min_left,
                    "rect in {case} at width {width} breached left padding: {:?} (min {min_left})",
                    rect.rect
                );
                assert!(
                    rect.rect.right() <= max_right,
                    "rect in {case} at width {width} overflowed right padding: {:?} (max {max_right})",
                    rect.rect
                );
            }
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                let visible = rect.intersect(clip_rect);
                if visible.width() <= 0.0 || visible.height() <= 0.0 {
                    return;
                }
                assert!(
                    visible.left() >= min_left,
                    "text {:?} in {case} at width {width} breached left padding: {:?} (min {min_left})",
                    text.galley.text(),
                    visible
                );
                assert!(
                    visible.right() <= max_right,
                    "text {:?} in {case} at width {width} overflowed right padding: {:?} (max {max_right})",
                    text.galley.text(),
                    visible
                );
            }
            _ => {}
        }
    }
}
