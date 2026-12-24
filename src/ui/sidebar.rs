//! The left column: the Git view (branch switcher, commit history, changed files)
//! and the working-tree file browser.

use super::commits::CommitClick;
use super::commits::CommitSelection;
use super::commits::CommitsEvent;
use super::commits::CommitsProps;
use super::commits::HistoryTail;
use super::file_icons::EntryKind;
use super::file_icons::file_icon;
use super::file_icons::icon_label;
use super::global_search::GlobalSearchProps;
use super::global_search::GlobalSearchReport;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::git::FileListMark;
use crate::worktree::TreeNode;
use std::collections::HashMap;

const GIT_TAB_ICON: &str = "git-branch";
const FILES_TAB_ICON: &str = "files";
const SEARCH_TAB_ICON: &str = "magnifying-glass";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SideTab {
    Pulls,
    Git,
    Files,
    Search,
}

impl SideTab {
    const fn icon_name(self) -> &'static str {
        match self {
            Self::Pulls => "git-pull-request",
            Self::Git => GIT_TAB_ICON,
            Self::Files => FILES_TAB_ICON,
            Self::Search => SEARCH_TAB_ICON,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Pulls => "PRs",
            Self::Git => "Git",
            Self::Files => "Files",
            Self::Search => "Search",
        }
    }
}

pub(in crate::ui) struct SidebarProps<'a> {
    pub marks: super::marks::View<'a>,
    pub review: bool,
    pub pulls: &'a super::pulls::State,
    pub tab: SideTab,
    /// Upper-pane share for the Git commits/changed-files split (`0.5` by default).
    pub git_split_ratio: f32,
    /// Absent until a repository is open.
    pub repo: Option<SidebarRepo<'a>>,
    /// Global project search panel props.
    pub search: GlobalSearchProps<'a>,
}

pub(in crate::ui) struct SidebarRepo<'a> {
    pub branches: &'a [String],
    /// Remote-tracking names with the fetch host used to pick the branch icon.
    pub remote_tips: &'a [crate::git::RemoteTip],
    pub checked_out: Option<&'a str>,
    pub review: &'a str,
    pub base: &'a str,
    pub changes: &'a [ChangedFile],
    pub tree: &'a TreeNode,
    pub commits: &'a [CommitSummary],
    pub commit_index: Option<&'a HashMap<String, usize>>,
    pub branch_diff_range: Option<(&'a str, &'a str)>,
    pub commits_tail: HistoryTail,
    pub commit_selection: &'a CommitSelection,
    /// Path open in the center pane, highlighted in both lists.
    pub selected: Option<&'a str>,
    pub hunks: Option<(usize, usize)>,
}

/// `command` is Ctrl or Cmd held on the click. The host decides what it means.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum SidebarEvent {
    Mark(crate::ui::marks::Action),
    StepHunk(super::nav::NavKey),
    PullRequest(super::pulls::Event),
    Tab(SideTab),
    Change { path: String, command: bool },
    File { path: String, command: bool },
    SelectBranch(String),
    Refresh,
    Pull,
    Fetch,
    ClickCommit { oid: String, click: CommitClick },
    SwapCommitSelection,
    ClearCommitSelection,
    LoadMoreCommits,
    GitSplitRatio(f32),
}

/// Output from one frame of [`show`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::ui) struct SidebarReport {
    pub event: Option<SidebarEvent>,
    pub search: GlobalSearchReport,
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &SidebarProps<'_>) -> SidebarReport {
    let mut tab = props.tab;
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top: 4,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| show_tabs(ui, &mut tab));
        });
    let mut event = (tab != props.tab).then_some(SidebarEvent::Tab(tab));
    let mut search = GlobalSearchReport::default();
    let pulls = props.pulls;
    if props.review && !pulls.visible() && tab != SideTab::Pulls {
        ui.weak("Review unavailable. Check the PRs list.");
        if ui.button("Working tree").clicked() {
            event = Some(SidebarEvent::PullRequest(super::pulls::Event::LeaveReview));
        }
        return SidebarReport { event, search };
    }
    if props.review && tab != SideTab::Pulls {
        event = super::pulls::context_header(ui, pulls).or(event);
        if tab != SideTab::Git {
            event = super::pulls::review_files(ui, pulls).or(event);
        }
    }
    match tab {
        SideTab::Git if props.review => {
            event =
                super::pulls::review_git(ui, pulls, props.git_split_ratio, props.marks).or(event);
        }
        SideTab::Files if props.review => {
            if let Some(tree) = pulls.reviewed_tree() {
                egui::ScrollArea::both()
                    .id_salt("review-files")
                    .show(ui, |ui| {
                        show_tree(ui, &tree.root, 0, pulls.browsed_path(), &mut event);
                    });
            }
        }
        SideTab::Pulls => {
            if props.repo.is_none() {
                ui.label("Open a repository to view pull requests.");
            } else if let Some(action) = super::pulls::column(
                ui,
                props.pulls,
                props.git_split_ratio,
                if props.review {
                    props.marks
                } else {
                    super::marks::View::default()
                },
            ) {
                event = Some(action);
            }
        }
        SideTab::Git => {
            show_git(
                ui,
                props.repo.as_ref(),
                props.git_split_ratio,
                props.marks,
                &mut event,
            );
        }
        SideTab::Files => {
            egui::ScrollArea::both()
                .id_salt("sidebar-files")
                .auto_shrink([false, false])
                .show(ui, |ui| show_files(ui, props.repo.as_ref(), &mut event));
        }
        SideTab::Search => {
            search = super::global_search::show(ui, &props.search);
        }
    }
    SidebarReport { event, search }
}

fn show_tabs(ui: &mut egui::Ui, tab: &mut SideTab) {
    let tabs = [
        SideTab::Pulls,
        SideTab::Git,
        SideTab::Files,
        SideTab::Search,
    ];
    ui.spacing_mut().item_spacing.x = 4.;
    ui.spacing_mut().button_padding = egui::vec2(5., 2.);
    let labels = tabs.map(|candidate| side_tab_label(ui, candidate));
    let available = ui.available_width()
        - 3. * ui.spacing().item_spacing.x
        - 8. * ui.spacing().button_padding.x;
    let width =
        |job: &egui::text::LayoutJob| ui.fonts_mut(|f| f.layout_job(job.clone()).size().x.ceil());
    let compact = labels.iter().map(width).sum::<f32>() > available;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let minimal = compact
        && tabs
            .iter()
            .map(|t| {
                ui.painter()
                    .layout_no_wrap(t.title().into(), font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
                    .ceil()
            })
            .sum::<f32>()
            > available;
    if minimal {
        ui.spacing_mut().button_padding.x = 2.;
    }
    for (candidate, label) in tabs.into_iter().zip(labels) {
        let text: egui::WidgetText = if !compact {
            label.into()
        } else if minimal
            && candidate != SideTab::Pulls
            && let Some((icon, mut icon_font)) = super::kit::phosphor_icon(candidate.icon_name())
        {
            icon_font.size = font.size;
            egui::RichText::new(icon.to_string()).font(icon_font).into()
        } else {
            egui::RichText::new(candidate.title())
                .font(font.clone())
                .into()
        };
        ui.selectable_value(tab, candidate, text)
            .on_hover_text(candidate.title())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}

fn side_tab_label(ui: &egui::Ui, tab: SideTab) -> egui::text::LayoutJob {
    let text_font = egui::TextStyle::Button.resolve(ui.style());
    let row_height = ui.ctx().fonts_mut(|fonts| fonts.row_height(&text_font));
    let mut job = egui::text::LayoutJob::default();
    let mut leading_space = 0.0;
    if let Some((glyph, mut icon_font)) = super::kit::phosphor_icon(tab.icon_name()) {
        icon_font.size = text_font.size;
        job.append(
            &glyph.to_string(),
            0.0,
            egui::TextFormat {
                font_id: icon_font,
                color: egui::Color32::PLACEHOLDER,
                valign: egui::Align::Center,
                line_height: Some(row_height),
                ..Default::default()
            },
        );
        leading_space = 4.0;
    }
    job.append(
        tab.title(),
        leading_space,
        egui::TextFormat {
            font_id: text_font,
            color: egui::Color32::PLACEHOLDER,
            valign: egui::Align::Center,
            line_height: Some(row_height),
            ..Default::default()
        },
    );
    job
}

fn show_git(
    ui: &mut egui::Ui,
    repo: Option<&SidebarRepo<'_>>,
    split_ratio: f32,
    marks: super::marks::View<'_>,
    event: &mut Option<SidebarEvent>,
) {
    let Some(repo) = repo else {
        ui.label("Open a repository to view commits and changed files.");
        return;
    };
    let commits_props = CommitsProps {
        marks,
        branches: repo.branches,
        remote_tips: repo.remote_tips,
        current_branch: repo.review,
        base_branch: repo.base,
        checked_out: repo.checked_out,
        commits: repo.commits,
        commit_index: repo.commit_index,
        branch_diff_range: repo.branch_diff_range,
        tail: repo.commits_tail,
        selection: repo.commit_selection,
        changes: repo.changes,
        selected_path: repo.selected,
        hunks: repo.hunks,
        split_ratio,
    };
    if let Some(commits_event) = super::commits::show(ui, &commits_props) {
        *event = Some(match commits_event {
            CommitsEvent::SelectBranch(branch) => SidebarEvent::SelectBranch(branch),
            CommitsEvent::Mark(a) => SidebarEvent::Mark(a),
            CommitsEvent::StepHunk(key) => SidebarEvent::StepHunk(key),
            CommitsEvent::Refresh => SidebarEvent::Refresh,
            CommitsEvent::Pull => SidebarEvent::Pull,
            CommitsEvent::Fetch => SidebarEvent::Fetch,
            CommitsEvent::ClickCommit { oid, click } => SidebarEvent::ClickCommit { oid, click },
            CommitsEvent::SwapSelection => SidebarEvent::SwapCommitSelection,
            CommitsEvent::ClearSelection => SidebarEvent::ClearCommitSelection,
            CommitsEvent::LoadMore => SidebarEvent::LoadMoreCommits,
            CommitsEvent::Change { path, command } => SidebarEvent::Change { path, command },
            CommitsEvent::SplitRatio(ratio) => SidebarEvent::GitSplitRatio(ratio),
        });
    }
}

pub(super) enum Choice {
    Open(usize, bool),
    Mark(super::marks::Action),
}

fn review_row(
    ui: &egui::Ui,
    file: &ChangedFile,
    width: f32,
    state: RowState,
    metrics: &ChangeRowMetrics,
    comments: usize,
    files: Option<&super::marks::Files>,
) -> (egui::text::LayoutJob, String) {
    use super::marks::Rating;
    use std::fmt::Write as _;
    let path = full_change_path(file);
    let mut tip = match file.stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => format!("{path}  {added}  {removed}"),
        Some(FileListMark::Marker(m)) => format!("{path}  {m}"),
        None => path,
    };
    if comments > 0 {
        let _ = write!(
            tip,
            "\n{comments} review comment{}",
            if comments == 1 { "" } else { "s" }
        );
    }
    let mut badge = String::new();
    let mut color = ui.visuals().strong_text_color();
    if let Some(m) = files.and_then(|m| m.hunks(&file.path)) {
        let total = file.hunk_count;
        let [good, q, bad] = m.counts;
        let marked = good + q + bad;
        let _ = write!(
            tip,
            "\n{good} good · {q} questions · {bad} bad · {total} total"
        );
        let r = if bad > 0 {
            Rating::Bad
        } else if q > 0 {
            Rating::Question
        } else {
            Rating::Good
        };
        color = r.color(ui.ctx().theme());
        if bad + q > 0 || good == total {
            badge.push_str(r.symbol());
        }
        if bad > 0 && q > 0 {
            badge.push('?');
        }
        if marked != total {
            if !badge.is_empty() {
                badge.push(' ');
            }
            let _ = write!(badge, "{marked}/{total}");
        }
    }
    let badge_width = ui
        .painter()
        .layout_no_wrap(badge.clone(), metrics.text_font.clone(), color)
        .size()
        .x;
    let slot = if files.is_some() {
        metrics.review_width.max(badge_width + 10.)
    } else {
        0.
    };
    let compact;
    let display = if width - slot < 214. && matches!(file.stat, crate::git::FileStat::Lines { .. })
    {
        compact = ChangedFile {
            stat: crate::git::FileStat::Unknown,
            ..file.clone()
        };
        &compact
    } else {
        file
    };
    let (mut job, _) = change_job(ui, display, width - slot, state, metrics, comments);
    if !badge.is_empty() {
        let used = ui.painter().layout_job(job.clone()).size().x;
        job.append(
            &badge,
            (width - badge_width - used - 2.).max(6.),
            egui::TextFormat::simple(metrics.text_font.clone(), color),
        );
    }
    (job, tip)
}

pub(in crate::ui) fn show_change_rows(
    ui: &mut egui::Ui,
    id_prefix: &'static str,
    marks: Option<&super::marks::Files>,
    changes: &[ChangedFile],
    selected: Option<&str>,
    comment_counts: Option<&std::collections::HashMap<String, usize>>,
    mut hover: impl FnMut(usize),
) -> Option<Choice> {
    let mut picked = None;
    let selection_id = ui.make_persistent_id((id_prefix, "selected-file"));
    let reveal_selection = ui.data_mut(|data| {
        let previous = data.get_temp::<String>(selection_id);
        if previous.as_deref() == selected {
            return false;
        }
        if let Some(path) = selected {
            data.insert_temp(selection_id, path.to_owned());
        } else {
            data.remove::<String>(selection_id);
        }
        true
    });
    let row_width = ui.available_width().max(0.0);
    let text_budget = (row_width - 2.0 * ui.spacing().button_padding.x).max(0.0);
    let metrics = ChangeRowMetrics::new(ui, changes);
    for (index, file) in changes.iter().enumerate() {
        let state = if selected == Some(file.path.as_str()) {
            RowState::Selected
        } else {
            RowState::Idle
        };
        let count = comment_counts
            .and_then(|counts| counts.get(&file.path))
            .copied()
            .unwrap_or_default();
        let (job, tip) = review_row(ui, file, text_budget, state, &metrics, count, marks);
        let mut response = show_change_row(
            ui,
            (id_prefix, index, file.path.as_str()),
            job,
            state,
            row_width,
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered()
            && !egui::Popup::is_any_open(ui.ctx())
            && matches!(state, RowState::Idle)
        {
            hover(index);
        }
        if reveal_selection && matches!(state, RowState::Selected) {
            response.scroll_to_me(None);
        }
        if marks.is_some() && file.hunk_count > 0 {
            response.context_menu(|ui| {
                use super::marks::{Action, Rating};
                ui.strong(file.path.rsplit('/').next().unwrap_or(&file.path));
                ui.separator();
                for (r, label) in [
                    (Rating::Good, "Mark all good"),
                    (Rating::Question, "Mark all as questions"),
                    (Rating::Bad, "Mark all bad"),
                    (Rating::Clear, "Clear all marks"),
                ] {
                    let enabled =
                        r != Rating::Clear || marks.is_some_and(|m| m.count(&file.path) > 0);
                    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                        picked = Some(Choice::Mark(Action::File(index, r)));
                        ui.close();
                    }
                }
            });
        }
        response = response.on_hover_text(tip);
        if response.clicked() || response.middle_clicked() {
            picked = Some(Choice::Open(
                index,
                response.middle_clicked() || super::text_view::ctrl_or_cmd(ui),
            ));
        }
    }
    picked
}

fn show_files(ui: &mut egui::Ui, repo: Option<&SidebarRepo<'_>>, event: &mut Option<SidebarEvent>) {
    let Some(repo) = repo else {
        ui.label("Open a repository to browse files.");
        return;
    };
    ui.label(egui::RichText::new("Working tree").small().weak());
    show_tree(ui, repo.tree, 0, repo.selected, event);
}

fn show_tree(
    ui: &mut egui::Ui,
    node: &TreeNode,
    depth: usize,
    selected: Option<&str>,
    event: &mut Option<SidebarEvent>,
) {
    for child in &node.children {
        let kind = if child.is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        let icon = file_icon(&child.name, kind);
        let label = icon_label(ui, icon, &child.name);
        if child.is_dir {
            egui::CollapsingHeader::new(label)
                .id_salt(&child.rel)
                .default_open(depth == 0)
                .show(ui, |ui| show_tree(ui, child, depth + 1, selected, event));
        } else {
            let state = if selected == Some(child.rel.as_str()) {
                RowState::Selected
            } else {
                RowState::Idle
            };
            if show_file_row(ui, &child.rel, label, state)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *event = Some(SidebarEvent::File {
                    path: child.rel.clone(),
                    command: super::text_view::ctrl_or_cmd(ui),
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RowState {
    Idle,
    Selected,
}

/// File row aligned with a collapsing header: the glyph starts at `indent`.
fn show_file_row(
    ui: &mut egui::Ui,
    id_salt: &str,
    text: egui::text::LayoutJob,
    state: RowState,
) -> egui::Response {
    let selected = matches!(state, RowState::Selected);
    let button_padding = ui.spacing().button_padding;
    let available = ui.available_rect_before_wrap();
    let text_pos = available.min + egui::vec2(ui.spacing().indent, 0.0);
    let wrap_width = (available.right() - text_pos.x).max(0.0);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        wrap_width,
        egui::TextStyle::Button,
    );
    let desired_size = egui::vec2(
        (text_pos.x + galley.size().x + button_padding.x - available.left())
            .max(ui.spacing().interact_size.x),
        (galley.size().y + 2.0 * button_padding.y).max(ui.spacing().interact_size.y),
    );
    let (_, rect) = ui.allocate_space(desired_size);
    let response = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pos = egui::pos2(text_pos.x, response.rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, visuals.text_color());
    }
    response
}

const SHORTHAND_ICON_NAME: &str = "dots-three";
pub(super) const RENAME_ARROW: &str = " -> ";

struct ChangeRowMetrics {
    text_font: egui::FontId,
    icon_font: egui::FontId,
    icon_glyph: String,
    icon_width: f32,
    row_height: f32,
    removed_width: f32,
    review_width: f32,
}

impl ChangeRowMetrics {
    fn new(ui: &egui::Ui, changes: &[ChangedFile]) -> Self {
        let size = egui::TextStyle::Body.resolve(ui.style()).size;
        let text_font = egui::FontId::new(size, egui::FontFamily::Monospace);
        let (icon_char, icon_font) = match super::kit::phosphor_icon(SHORTHAND_ICON_NAME) {
            Some((glyph, mut font)) => {
                font.size = size * 0.9;
                (glyph, font)
            }
            None => ('\u{2026}', text_font.clone()),
        };
        let (row_height, icon_width) = ui.ctx().fonts_mut(|fonts| {
            (
                fonts.row_height(&text_font),
                fonts.glyph_width(&icon_font, icon_char),
            )
        });
        let max_removed = changes
            .iter()
            .filter_map(|file| match file.stat {
                crate::git::FileStat::Lines { removed, .. } => Some(removed),
                _ => None,
            })
            .max()
            .unwrap_or_default();
        let removed_width = ui.ctx().fonts_mut(|fonts| {
            format!(" −{max_removed}")
                .chars()
                .map(|ch| fonts.glyph_width(&text_font, ch))
                .sum()
        });
        Self {
            removed_width,
            review_width: if changes.iter().any(|c| c.hunk_count > 1) {
                52.
            } else {
                22.
            },
            text_font,
            icon_font,
            icon_glyph: icon_char.to_string(),
            icon_width,
            row_height,
        }
    }
}

/// Single-line selectable row for a changed file. Never wraps; clips only if
/// `max_width` is narrower than the row's irreducible minimum.
fn show_change_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    text: egui::text::LayoutJob,
    state: RowState,
    max_width: f32,
) -> egui::Response {
    let selected = matches!(state, RowState::Selected);
    let button_padding = ui.spacing().button_padding;
    let available = ui.available_rect_before_wrap();
    let row_width = max_width.min(available.width()).max(0.0);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let desired_size = egui::vec2(
        row_width,
        (galley.size().y + 2.0 * button_padding.y).max(25.),
    );
    let (_, rect) = ui.allocate_space(desired_size);
    let response = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pos = egui::pos2(
            rect.left() + button_padding.x,
            rect.center().y - galley.size().y / 2.0,
        );
        let clip = rect.intersect(ui.clip_rect());
        ui.painter_at(clip)
            .galley(pos, galley, visuals.text_color());
    }
    response
}

fn full_change_path(file: &ChangedFile) -> String {
    match &file.old_path {
        Some(old) => format!("{old}{RENAME_ARROW}{}", file.path),
        None => file.path.clone(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PathPart {
    Text(String),
    Shorthand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FittedPath {
    parts: Vec<PathPart>,
    shortened: bool,
}

struct Measure<F> {
    text: F,
    icon_width: f32,
}

fn push_text(parts: &mut Vec<PathPart>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(PathPart::Text(last)) = parts.last_mut() {
        last.push_str(text);
    } else {
        parts.push(PathPart::Text(text.to_owned()));
    }
}

fn append_parts(dst: &mut Vec<PathPart>, src: &[PathPart]) {
    for part in src {
        match part {
            PathPart::Text(text) => push_text(dst, text),
            PathPart::Shorthand => dst.push(PathPart::Shorthand),
        }
    }
}

fn parts_width<F: FnMut(&str) -> f32>(parts: &[PathPart], measure: &mut Measure<F>) -> f32 {
    parts
        .iter()
        .map(|part| match part {
            PathPart::Text(text) => (measure.text)(text),
            PathPart::Shorthand => measure.icon_width,
        })
        .sum()
}

fn split_path(path: &str) -> (Vec<&str>, &str) {
    match path.rsplit_once('/') {
        Some((dir, file)) if !dir.is_empty() && !file.is_empty() => {
            let parents = dir.split('/').filter(|seg| !seg.is_empty()).collect();
            (parents, file)
        }
        _ => (Vec::new(), path),
    }
}

fn shortenable_parents<F: FnMut(&str) -> f32>(
    parents: &[&str],
    measure: &mut Measure<F>,
) -> Vec<bool> {
    parents
        .iter()
        .map(|seg| {
            let mut chars = seg.chars();
            let Some(first) = chars.next() else {
                return false;
            };
            if chars.next().is_none() {
                return false;
            }
            let mut buf = [0u8; 4];
            let first_w = (measure.text)(first.encode_utf8(&mut buf));
            first_w + measure.icon_width < (measure.text)(seg)
        })
        .collect()
}

fn build_parent_parts(
    parents: &[&str],
    can_shorten: &[bool],
    shorten_count: usize,
    drop_count: usize,
    filename: &str,
) -> Vec<PathPart> {
    let mut parts = Vec::new();
    if drop_count > 0 {
        parts.push(PathPart::Shorthand);
        push_text(&mut parts, "/");
    }
    for (index, seg) in parents.iter().enumerate().skip(drop_count) {
        if index < shorten_count && can_shorten[index] {
            if let Some(first) = seg.chars().next() {
                let mut buf = [0u8; 4];
                push_text(&mut parts, first.encode_utf8(&mut buf));
                parts.push(PathPart::Shorthand);
            }
        } else {
            push_text(&mut parts, seg);
        }
        push_text(&mut parts, "/");
    }
    push_text(&mut parts, filename);
    parts
}

/// Fit one repo-relative path into `budget`:
/// 1. Full path if it fits.
/// 2. Shorten parent folders outermost-first to `<char><icon>/`.
/// 3. Collapse leading parent folders into `<icon>/...`.
/// 4. Filename alone, or middle/prefix-shortened filename so stats stay visible.
fn fit_path<F: FnMut(&str) -> f32>(
    path: &str,
    budget: f32,
    measure: &mut Measure<F>,
) -> FittedPath {
    if (measure.text)(path) <= budget {
        return FittedPath {
            parts: vec![PathPart::Text(path.to_owned())],
            shortened: false,
        };
    }

    let (parents, filename) = split_path(path);
    if !parents.is_empty() {
        let can_shorten = shortenable_parents(&parents, measure);
        for shorten_count in 1..=parents.len() {
            if !can_shorten[shorten_count - 1] {
                continue;
            }
            let parts = build_parent_parts(&parents, &can_shorten, shorten_count, 0, filename);
            if parts_width(&parts, measure) <= budget {
                return FittedPath {
                    parts,
                    shortened: true,
                };
            }
        }
        for drop_count in 1..=parents.len() {
            let parts =
                build_parent_parts(&parents, &can_shorten, parents.len(), drop_count, filename);
            if parts_width(&parts, measure) <= budget {
                return FittedPath {
                    parts,
                    shortened: true,
                };
            }
        }
        if (measure.text)(filename) <= budget {
            return FittedPath {
                parts: vec![PathPart::Text(filename.to_owned())],
                shortened: true,
            };
        }
    }

    FittedPath {
        parts: shorten_filename(filename, budget, measure),
        shortened: true,
    }
}

fn combine_rename(old: &[PathPart], new: &[PathPart]) -> Vec<PathPart> {
    let mut parts = Vec::with_capacity(old.len() + new.len() + 1);
    append_parts(&mut parts, old);
    push_text(&mut parts, RENAME_ARROW);
    append_parts(&mut parts, new);
    parts
}

pub(super) fn rename_title(
    old: &str,
    new: &str,
    budget: f32,
    measure: impl Fn(&str) -> f32,
) -> String {
    // A move can otherwise shorten to two identical basenames.
    let (from, before) = old.rsplit_once('/').unwrap_or((".", old));
    let (to, after) = new.rsplit_once('/').unwrap_or((".", new));
    if before == after && measure(old) + measure(RENAME_ARROW) + measure(new) > budget {
        let parents = from.rsplit('/').zip(to.rsplit('/'));
        for (left, right) in std::iter::once((from, to)).chain(parents) {
            let compact = format!("{{{left}{RENAME_ARROW}{right}}}/{after}");
            if left != right && measure(&compact) <= budget {
                return compact;
            }
        }
        let abbreviated = format!("…{RENAME_ARROW}{after}");
        return if measure(&abbreviated) <= budget {
            abbreviated
        } else {
            after.to_owned()
        };
    }
    let mut metrics = Measure {
        icon_width: measure("…"),
        text: measure,
    };
    let mut title = String::new();
    for part in fit_rename_path(old, new, budget, &mut metrics).parts {
        match part {
            PathPart::Text(text) => title.push_str(&text),
            PathPart::Shorthand => title.push('…'),
        }
    }
    title
}

fn fit_rename_path<F: FnMut(&str) -> f32>(
    old: &str,
    new: &str,
    budget: f32,
    measure: &mut Measure<F>,
) -> FittedPath {
    let arrow_w = (measure.text)(RENAME_ARROW);
    if (measure.text)(old) + arrow_w + (measure.text)(new) <= budget {
        return FittedPath {
            parts: vec![PathPart::Text(format!("{old}{RENAME_ARROW}{new}"))],
            shortened: false,
        };
    }

    let (old_parents, old_file) = split_path(old);
    let (new_parents, new_file) = split_path(new);
    let old_can = shortenable_parents(&old_parents, measure);
    let new_can = shortenable_parents(&new_parents, measure);

    let full_new = vec![PathPart::Text(new.to_owned())];
    for shorten in 1..=old_parents.len() {
        if !old_can[shorten - 1] {
            continue;
        }
        let old_parts = build_parent_parts(&old_parents, &old_can, shorten, 0, old_file);
        let parts = combine_rename(&old_parts, &full_new);
        if parts_width(&parts, measure) <= budget {
            return FittedPath {
                parts,
                shortened: true,
            };
        }
    }

    let short_old = build_parent_parts(&old_parents, &old_can, old_parents.len(), 0, old_file);
    for shorten in 1..=new_parents.len() {
        if !new_can[shorten - 1] {
            continue;
        }
        let new_parts = build_parent_parts(&new_parents, &new_can, shorten, 0, new_file);
        let parts = combine_rename(&short_old, &new_parts);
        if parts_width(&parts, measure) <= budget {
            return FittedPath {
                parts,
                shortened: true,
            };
        }
    }

    let short_new = build_parent_parts(&new_parents, &new_can, new_parents.len(), 0, new_file);
    for drop in 1..=old_parents.len() {
        let old_parts =
            build_parent_parts(&old_parents, &old_can, old_parents.len(), drop, old_file);
        let parts = combine_rename(&old_parts, &short_new);
        if parts_width(&parts, measure) <= budget {
            return FittedPath {
                parts,
                shortened: true,
            };
        }
    }

    let bare_old = vec![PathPart::Text(old_file.to_owned())];
    if !old_parents.is_empty() {
        let parts = combine_rename(&bare_old, &short_new);
        if parts_width(&parts, measure) <= budget {
            return FittedPath {
                parts,
                shortened: true,
            };
        }
    }

    for drop in 1..=new_parents.len() {
        let new_parts =
            build_parent_parts(&new_parents, &new_can, new_parents.len(), drop, new_file);
        let parts = combine_rename(&bare_old, &new_parts);
        if parts_width(&parts, measure) <= budget {
            return FittedPath {
                parts,
                shortened: true,
            };
        }
    }

    let bare_new = vec![PathPart::Text(new_file.to_owned())];
    let bare_pair = combine_rename(&bare_old, &bare_new);
    if parts_width(&bare_pair, measure) <= budget {
        return FittedPath {
            parts: bare_pair,
            shortened: true,
        };
    }

    if measure.icon_width + arrow_w + (measure.text)(new_file) <= budget {
        let mut parts = vec![PathPart::Shorthand];
        push_text(&mut parts, &format!("{RENAME_ARROW}{new_file}"));
        return FittedPath {
            parts,
            shortened: true,
        };
    }

    let mut fitted = fit_path(new, budget, measure);
    fitted.shortened = true;
    fitted
}

fn shorten_filename<F: FnMut(&str) -> f32>(
    filename: &str,
    budget: f32,
    measure: &mut Measure<F>,
) -> Vec<PathPart> {
    if (measure.text)(filename) <= budget {
        return vec![PathPart::Text(filename.to_owned())];
    }
    let text_budget = budget - measure.icon_width;
    if text_budget <= 0.0 {
        return if measure.icon_width <= budget {
            vec![PathPart::Shorthand]
        } else {
            Vec::new()
        };
    }
    let chars: Vec<char> = filename.chars().collect();
    if chars.len() <= 1 {
        return vec![PathPart::Shorthand];
    }
    let widths: Vec<f32> = chars
        .iter()
        .map(|ch| {
            let mut buf = [0u8; 4];
            (measure.text)(ch.encode_utf8(&mut buf))
        })
        .collect();

    let mut left = 0usize;
    let mut right = chars.len();
    let mut left_w = 0.0f32;
    let mut right_w = 0.0f32;
    loop {
        if left + 1 >= right {
            break;
        }
        let next_left = widths[left];
        let next_right = widths[right - 1];
        if left_w <= right_w && left_w + right_w + next_left <= text_budget {
            left_w += next_left;
            left += 1;
        } else if left_w + right_w + next_right <= text_budget {
            right_w += next_right;
            right -= 1;
        } else if left_w + right_w + next_left <= text_budget {
            left_w += next_left;
            left += 1;
        } else {
            break;
        }
    }

    if left < 2 || chars.len() - right < 3 {
        let mut prefix = String::new();
        let mut used = 0.0f32;
        for (ch, w) in chars.iter().zip(&widths) {
            if used + *w > text_budget {
                break;
            }
            used += *w;
            prefix.push(*ch);
        }
        let mut parts = Vec::new();
        push_text(&mut parts, &prefix);
        parts.push(PathPart::Shorthand);
        return parts;
    }

    let prefix: String = chars[..left].iter().collect();
    let suffix: String = chars[right..].iter().collect();
    let mut parts = Vec::new();
    push_text(&mut parts, &prefix);
    parts.push(PathPart::Shorthand);
    push_text(&mut parts, &suffix);
    parts
}

fn fit_change_parts<F: FnMut(&str) -> f32>(
    file: &ChangedFile,
    max_width: f32,
    measure: &mut Measure<F>,
) -> FittedPath {
    let mark = file.status.chars().next().unwrap_or('?');
    let prefix = format!("{mark}  ");
    let stat_text = match file.stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => format!("  {added} {removed}"),
        Some(FileListMark::Marker(marker)) => format!("  {marker}"),
        None => String::new(),
    };
    let reserved = (measure.text)(&prefix) + (measure.text)(&stat_text);
    let path_budget = (max_width - reserved).max(0.0);
    match &file.old_path {
        Some(old) => fit_rename_path(old, &file.path, path_budget, measure),
        None => fit_path(&file.path, path_budget, measure),
    }
}

struct CommentBadge {
    icon: char,
    font: egui::FontId,
    number: String,
    width: f32,
}

impl CommentBadge {
    fn new(ui: &egui::Ui, metrics: &ChangeRowMetrics, count: usize) -> Option<Self> {
        (count > 0).then(|| {
            let (icon, mut font) = super::kit::phosphor_icon("chat-circle")
                .unwrap_or_else(|| ('#', metrics.text_font.clone()));
            font.size = metrics.text_font.size;
            let number = format!(" {count}");
            let width = ui.ctx().fonts_mut(|fonts| {
                fonts.glyph_width(&font, icon)
                    + number
                        .chars()
                        .map(|ch| fonts.glyph_width(&metrics.text_font, ch))
                        .sum::<f32>()
                    + 6.
            });
            Self {
                icon,
                font,
                number,
                width,
            }
        })
    }
}

fn change_job(
    ui: &egui::Ui,
    file: &ChangedFile,
    max_width: f32,
    state: RowState,
    metrics: &ChangeRowMetrics,
    count: usize,
) -> (egui::text::LayoutJob, bool) {
    let badge = CommentBadge::new(ui, metrics, count);
    let max_width = max_width - badge.as_ref().map_or(0., |b| b.width);
    let (mut fitted, mut gap, removed_pad) = ui.ctx().fonts_mut(|fonts| {
        let mut measure = Measure {
            text: |text: &str| {
                text.chars()
                    .map(|ch| fonts.glyph_width(&metrics.text_font, ch))
                    .sum::<f32>()
            },
            icon_width: metrics.icon_width,
        };
        let (stat_width, removed_pad) = match file.stat.list_mark() {
            Some(FileListMark::Counts { added, removed }) => (
                (measure.text)(&format!("  {added}")) + metrics.removed_width,
                metrics.removed_width - (measure.text)(&format!(" {removed}")),
            ),
            Some(FileListMark::Marker(marker)) => ((measure.text)(&format!("  {marker}")), 0.),
            None => (0., 0.),
        };
        let fitted = fit_change_parts(file, max_width - removed_pad, &mut measure);
        let used = (measure.text)("M  ") + parts_width(&fitted.parts, &mut measure) + stat_width;
        (fitted, (max_width - used).max(0.), removed_pad)
    });

    let mut job = egui::text::LayoutJob::default();
    let text_format = |color: egui::Color32| egui::TextFormat {
        font_id: metrics.text_font.clone(),
        color,
        valign: egui::Align::Center,
        line_height: Some(metrics.row_height),
        ..Default::default()
    };
    let icon_format = egui::TextFormat {
        font_id: metrics.icon_font.clone(),
        color: shorthand_icon_color(ui, state),
        valign: egui::Align::Center,
        line_height: Some(metrics.row_height),
        ..Default::default()
    };

    let mark = file.status.chars().next().unwrap_or('?');
    let status = match mark {
        'A' => added_count_color(ui),
        'D' => removed_count_color(ui),
        'M' => ui.visuals().warn_fg_color,
        _ => egui::Color32::PLACEHOLDER,
    };
    job.append(&format!("{mark}  "), 0., text_format(status));
    // Preserve rename arrows. For ordinary paths, keep the filename at a
    // fixed left edge and move the compacted directory behind it.
    let mut color = egui::Color32::PLACEHOLDER;
    if file.old_path.is_none()
        && let Some(PathPart::Text(last)) = fitted.parts.last_mut()
        && let Some((dir, name)) = last.rsplit_once('/')
    {
        job.append(name, 0., text_format(color));
        job.append(" ", 0., text_format(color));
        last.truncate(dir.len());
        color = shorthand_icon_color(ui, state);
    }
    for part in &fitted.parts {
        match part {
            PathPart::Text(text) => job.append(text, 0., text_format(color)),
            PathPart::Shorthand => job.append(&metrics.icon_glyph, 0., icon_format.clone()),
        }
    }
    if let Some(badge) = badge {
        let color = ui.visuals().hyperlink_color;
        job.append(
            &badge.icon.to_string(),
            gap + 6.,
            egui::TextFormat {
                font_id: badge.font,
                ..text_format(color)
            },
        );
        job.append(&badge.number, 0., text_format(color));
        gap = 0.;
    }
    match file.stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => {
            job.append(
                &format!("  {added}"),
                gap,
                text_format(added_count_color(ui)),
            );
            job.append(
                &format!(" {removed}"),
                removed_pad,
                text_format(removed_count_color(ui)),
            );
        }
        Some(FileListMark::Marker(marker)) => {
            job.append(
                &format!("  {marker}"),
                gap,
                text_format(ui.visuals().weak_text_color()),
            );
        }
        None => {}
    }
    (job, fitted.shortened)
}

fn shorthand_icon_color(ui: &egui::Ui, state: RowState) -> egui::Color32 {
    if matches!(state, RowState::Selected) {
        let fg = ui.visuals().selection.stroke.color;
        let bg = ui.visuals().selection.bg_fill;
        let blend = |a: u8, b: u8| u8::try_from((u16::from(a) * 3 + u16::from(b)) / 4).unwrap_or(a);
        egui::Color32::from_rgb(
            blend(fg.r(), bg.r()),
            blend(fg.g(), bg.g()),
            blend(fg.b(), bg.b()),
        )
    } else if ui.visuals().dark_mode {
        egui::Color32::from_rgb(120, 130, 140)
    } else {
        egui::Color32::from_rgb(115, 125, 135)
    }
}

pub(in crate::ui) fn added_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(126, 231, 135)
    } else {
        egui::Color32::from_rgb(15, 122, 55)
    }
}

pub(in crate::ui) fn removed_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(255, 123, 114)
    } else {
        egui::Color32::from_rgb(207, 34, 46)
    }
}

#[cfg(test)]
mod tests {
    use super::ChangeRowMetrics;

    use super::Measure;
    use super::PathPart;
    use super::RowState;
    use super::SHORTHAND_ICON_NAME;
    use super::change_job;
    use super::fit_change_parts;
    use super::fit_path;
    use super::fit_rename_path;
    use super::parts_width;
    use super::shorthand_icon_color;
    use crate::git::ChangedFile;
    use crate::git::FileStat;

    fn unit_measure(icon_width: f32) -> Measure<impl FnMut(&str) -> f32> {
        Measure {
            text: |text: &str| crate::count_f32(text.chars().count()),
            icon_width,
        }
    }

    fn render(parts: &[PathPart]) -> String {
        let mut out = String::new();
        for part in parts {
            match part {
                PathPart::Text(text) => out.push_str(text),
                PathPart::Shorthand => out.push('~'),
            }
        }
        out
    }

    #[test]
    fn fits_full_path_when_space_allows() {
        let mut measure = unit_measure(1.5);
        let fitted = fit_path("beanhub/models/access_token.py", 40.0, &mut measure);
        assert!(!fitted.shortened);
        assert_eq!(render(&fitted.parts), "beanhub/models/access_token.py");
    }

    #[test]
    fn shortens_parent_folders_outermost_first_to_one_char_plus_icon() {
        let mut measure = unit_measure(1.5);
        // Full path is 30 chars.
        // Shortening only `beanhub` -> `b~/models/access_token.py` = 25.5.
        let one = fit_path("beanhub/models/access_token.py", 26.0, &mut measure);
        assert!(one.shortened);
        assert_eq!(render(&one.parts), "b~/models/access_token.py");

        // Shortening both parents -> `b~/m~/access_token.py` = 22.0.
        let both = fit_path("beanhub/models/access_token.py", 23.0, &mut measure);
        assert!(both.shortened);
        assert_eq!(render(&both.parts), "b~/m~/access_token.py");
    }

    #[test]
    fn skips_shortening_parent_folders_that_would_not_shrink() {
        let mut measure = unit_measure(1.5);
        // `ui` is 2.0 wide while `u~` would be 2.5 wide, so `ui` stays intact.
        // `beanhub/ui/sidebar.rs` (21) -> `b~/ui/sidebar.rs` (16.5).
        let fitted = fit_path("beanhub/ui/sidebar.rs", 17.0, &mut measure);
        assert!(fitted.shortened);
        assert_eq!(render(&fitted.parts), "b~/ui/sidebar.rs");
    }

    #[test]
    fn collapses_parents_then_shortens_filename_when_very_narrow() {
        let mut measure = unit_measure(1.5);
        let path = "beanhub/views/web/account/access_token/routes.py";
        // `~/a~/routes.py` = 1.5 + 1 + 2.5 + 1 + 9 = 15.0.
        let collapsed = fit_path(path, 15.5, &mut measure);
        assert!(collapsed.shortened);
        assert_eq!(render(&collapsed.parts), "~/a~/routes.py");

        // `~/routes.py` = 11.5.
        let all_parents_collapsed = fit_path(path, 12.0, &mut measure);
        assert!(all_parents_collapsed.shortened);
        assert_eq!(render(&all_parents_collapsed.parts), "~/routes.py");

        // Just `routes.py` = 9.0 fits when `~/routes.py` does not.
        let bare = fit_path(path, 9.5, &mut measure);
        assert!(bare.shortened);
        assert_eq!(render(&bare.parts), "routes.py");

        // Long migration filename shortens in the middle while keeping extension.
        let migration =
            "migrations/versions/2026-12-02_d6e7f8a9b0c1_hash_access_tokens_and_auth_sessions.py";
        let shortened = fit_path(migration, 26.0, &mut measure);
        assert!(shortened.shortened);
        assert!(parts_width(&shortened.parts, &mut measure) <= 26.0);
        let text = render(&shortened.parts);
        assert!(text.starts_with("2026-12-02_"), "{text}");
        assert_eq!(
            std::path::Path::new(&text)
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("py"),
            "{text}"
        );
        assert!(text.contains('~'), "{text}");
    }

    #[test]
    fn reserves_status_and_line_counts_over_long_paths() {
        let file = ChangedFile {
            hunk_count: 0,
            status: "A".to_owned(),
            path: "migrations/versions/2026-12-02_d6e7f8a9b0c1_hash_access_tokens_and_auth_sessions.py".to_owned(),
            old_path: None,
            stat: FileStat::Lines {
                added: 119,
                removed: 0,
            },
        };
        let mut measure = unit_measure(1.5);
        // Prefix `A  ` (3) + stat `  +119 −0` (9) = 12, leaving 24 for path.
        let fitted = fit_change_parts(&file, 36.0, &mut measure);
        assert!(fitted.shortened);
        assert!(parts_width(&fitted.parts, &mut measure) <= 24.0);
        let rendered = render(&fitted.parts);
        assert_eq!(
            std::path::Path::new(&rendered)
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("py"),
            "{rendered}"
        );
    }

    #[test]
    fn rename_compacts_old_path_before_new_filename() {
        let mut measure = unit_measure(1.5);
        let old = "src/ui/history_buttons.rs";
        let new = "src/ui/tab_bar.rs";

        // Full fits when wide.
        let wide = fit_rename_path(old, new, 60.0, &mut measure);
        assert!(!wide.shortened);
        assert_eq!(
            render(&wide.parts),
            "src/ui/history_buttons.rs -> src/ui/tab_bar.rs"
        );

        // Drops old path down to `~ -> tab_bar.rs` (15.5) when narrow.
        let narrow = fit_rename_path(old, new, 20.0, &mut measure);
        assert!(narrow.shortened);
        assert_eq!(render(&narrow.parts), "~ -> tab_bar.rs");

        // Drops rename arrow too when only new filename fits.
        let tighter = fit_rename_path(old, new, 11.0, &mut measure);
        assert!(tighter.shortened);
        assert_eq!(render(&tighter.parts), "tab_bar.rs");
    }

    #[test]
    fn handles_unicode_and_tiny_budgets_without_panicking() {
        let mut measure = unit_measure(1.5);
        let path = "文档/模块/访问令牌_非常长的文件名.py";
        for budget in [0.0, 0.5, 1.5, 3.0, 6.0, 12.0, 30.0] {
            let fitted = fit_path(path, budget, &mut measure);
            assert!(
                parts_width(&fitted.parts, &mut measure) <= budget + 0.01,
                "budget {budget}: {:?}",
                fitted.parts
            );
        }
    }

    #[test]
    fn shorthand_icon_exists_in_phosphor_and_never_wraps_in_egui() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        assert!(
            crate::ui::kit::phosphor_icon(SHORTHAND_ICON_NAME).is_some(),
            "missing phosphor icon {SHORTHAND_ICON_NAME}"
        );
        let files = [
            ChangedFile {
                hunk_count: 0,
                status: "M".to_owned(),
                path: "beanhub/models/access_token.py".to_owned(),
                old_path: None,
                stat: FileStat::Lines {
                    added: 12,
                    removed: 3,
                },
            },
            ChangedFile {
                hunk_count: 0,
                status: "M".to_owned(),
                path: "tests/integration/web/account/test_access_token.py".to_owned(),
                old_path: None,
                stat: FileStat::Lines {
                    added: 99,
                    removed: 8,
                },
            },
            ChangedFile {
                hunk_count: 0,
                status: "A".to_owned(),
                path: "migrations/versions/2026-12-02_d6e7f8a9b0c1_hash_access_tokens_and_auth_sessions.py".to_owned(),
                old_path: None,
                stat: FileStat::Lines {
                    added: 119,
                    removed: 0,
                },
            },
            ChangedFile {
                hunk_count: 0,
                status: "R".to_owned(),
                path: "src/ui/tab_bar.rs".to_owned(),
                old_path: Some("src/ui/history_buttons.rs".to_owned()),
                stat: FileStat::Renamed,
            },
        ];

        for dark in [true, false] {
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let metrics = ChangeRowMetrics::new(ui, &files);
                assert!(metrics.icon_width > 0.0);
                // Verify shorthand icon color clears both normal and selected row backgrounds.
                let idle_icon = shorthand_icon_color(ui, RowState::Idle);
                let idle_fill = ui.visuals().panel_fill;
                assert!(contrast(idle_icon, idle_fill) >= 3.0);
                let selected_icon = shorthand_icon_color(ui, RowState::Selected);
                let selected_fill = ui.visuals().selection.bg_fill;
                assert!(contrast(selected_icon, selected_fill) >= 3.0);

                for width in [180.0_f32, 240.0, 280.0, 360.0] {
                    let budget = width - 2.0 * ui.spacing().button_padding.x;
                    for (file, count) in files.iter().flat_map(|file| [(file, 0), (file, 12)]) {
                        let (job, _) =
                            change_job(ui, file, budget, RowState::Idle, &metrics, count);
                        assert_eq!(job.text.contains(" 12"), count > 0);
                        if width > 350. && file.path.starts_with("beanhub/") {
                            assert!(job.text.starts_with("M  access_token.py"));
                        }
                        let galley = egui::WidgetText::from(job).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Body,
                        );
                        assert_eq!(
                            galley.rows.len(),
                            1,
                            "wrapped at width {width} for {}",
                            file.path
                        );
                        assert!(
                            galley.size().x <= budget + 0.01,
                            "overflowed at width {width} ({} > {budget}) for {}",
                            galley.size().x,
                            file.path
                        );
                    }
                }
            });
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn clicking_a_shortened_change_row_reports_the_full_path() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let changes = crate::ui::fixtures::long_changes();
        let target = changes[3].path.clone();
        let tree = crate::ui::fixtures::tree(&[]);
        let branches = vec!["feature/narrow".to_owned(), "master".to_owned()];
        let selection = super::CommitSelection::None;
        let props = super::SidebarProps {
            marks: crate::ui::marks::View::default(),
            review: false,
            pulls: &crate::ui::pulls::State::default(),
            tab: super::SideTab::Git,
            git_split_ratio: 0.5,
            repo: Some(super::SidebarRepo {
                branches: &branches,
                remote_tips: &[],
                checked_out: Some("feature/narrow"),
                review: "feature/narrow",
                base: "master",
                changes: &changes,
                tree: &tree,
                commits: &[],
                commit_index: None,
                branch_diff_range: None,
                commits_tail: super::HistoryTail::Complete,
                commit_selection: &selection,
                hunks: None,
                selected: None,
            }),
            search: super::GlobalSearchProps { repo: None },
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 560.0));
        let mut target_pos = None;
        // First pass: lay out the sidebar and locate the 4th row (index 3, long migration path).
        let first = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                super::show(ui, &props);
            },
        );
        for shape in &first.shapes {
            if let egui::Shape::Text(text) = &shape.shape
                && text.galley.text().contains("+119")
            {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    rect.right() <= screen.right() + 0.5,
                    "row painted past sidebar right edge: {} > {}",
                    rect.right(),
                    screen.right()
                );
                assert_eq!(text.galley.rows.len(), 1, "changed file row must not wrap");
                target_pos = Some(rect.center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = target_pos.expect("migration row should be painted");

        // Second & third pass: press and release on the shortened row.
        let mut clicked_event = None;
        for pressed in [true, false] {
            let input = egui::RawInput {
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
            };
            let output = ctx.run_ui(input, |ui| {
                if let Some(event) = super::show(ui, &props).event {
                    clicked_event = Some(event);
                }
            });
            output.drop_without_applying_deltas();
        }
        assert_eq!(
            clicked_event,
            Some(super::SidebarEvent::Change {
                path: target,
                command: false,
            })
        );
    }

    #[test]
    fn sidebar_tabs_paint_icons_before_labels_and_fit_at_min_width() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);

        let expected: Vec<(super::SideTab, char, &str)> = [
            super::SideTab::Pulls,
            super::SideTab::Git,
            super::SideTab::Files,
            super::SideTab::Search,
        ]
        .into_iter()
        .map(|tab| {
            let (glyph, _) = crate::ui::kit::phosphor_icon(tab.icon_name())
                .unwrap_or_else(|| panic!("missing phosphor icon {}", tab.icon_name()));
            // The GitHub setup guide directs users to the PRs tab.
            let title = if tab == super::SideTab::Pulls {
                "PRs"
            } else {
                tab.title()
            };
            (tab, glyph, title)
        })
        .collect();

        let props = super::SidebarProps {
            marks: crate::ui::marks::View::default(),
            review: false,
            pulls: &crate::ui::pulls::State::default(),
            tab: super::SideTab::Git,
            git_split_ratio: 0.5,
            repo: None,
            search: super::GlobalSearchProps { repo: None },
        };

        let mut search_pos = None;
        for width in [180.0_f32, 280.0] {
            let found = paint_sidebar_tabs_at_width(&ctx, &props, &expected, width);
            if (width - 280.0).abs() < 0.1 {
                search_pos = found
                    .iter()
                    .find(|(tab, _)| *tab == super::SideTab::Search)
                    .map(|(_, rect)| rect.center());
            }
        }

        let pos = search_pos.expect("Search tab position at 280px");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 320.0));
        let mut clicked = None;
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
                    if let Some(event) = super::show(ui, &props).event {
                        clicked = Some(event);
                    }
                },
            );
            output.drop_without_applying_deltas();
        }
        assert_eq!(
            clicked,
            Some(super::SidebarEvent::Tab(super::SideTab::Search))
        );

        ctx.global_style_mut(|style| {
            for font in style.text_styles.values_mut() {
                font.size = 22.;
            }
        });
        paint_sidebar_tabs_at_width(&ctx, &props, &expected, 180.);
    }

    fn paint_sidebar_tabs_at_width(
        ctx: &egui::Context,
        props: &super::SidebarProps<'_>,
        expected: &[(super::SideTab, char, &str)],
        width: f32,
    ) -> Vec<(super::SideTab, egui::Rect)> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 320.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, props);
            },
        );
        let shapes = output.shapes.clone();
        output.drop_without_applying_deltas();

        let mut found = Vec::new();
        for clipped in &shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                let rendered = text.galley.text();
                for &(tab, glyph, title) in expected {
                    if (width < 200.
                        && (rendered == title
                            || (tab != super::SideTab::Pulls && rendered == glyph.to_string())))
                        || (rendered.ends_with(title) && rendered.starts_with(glyph))
                    {
                        let rect = text.galley.rect.translate(text.pos.to_vec2());
                        assert_eq!(text.galley.rows.len(), 1, "tab {title} wrapped at {width}");
                        assert!(
                            rect.left() >= screen.left() + 4.0,
                            "tab {title} jammed against left edge at {width}: {rect:?}"
                        );
                        assert!(
                            rect.right() <= screen.right() - 4.0,
                            "tab {title} overflowed right edge at {width}: {} > {}",
                            rect.right(),
                            screen.right() - 4.0
                        );
                        found.push((tab, rect));
                    }
                }
            }
        }
        assert_eq!(
            found.len(),
            expected.len(),
            "all sidebar tabs should paint at {width}, found {found:?}"
        );
        assert!(
            found
                .windows(2)
                .all(|pair| pair[0].1.right() < pair[1].1.left()
                    && (pair[0].1.center().y - pair[1].1.center().y).abs() < 2.),
            "tabs should sit side by side without overlapping at {width}: {found:?}"
        );
        found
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
}
