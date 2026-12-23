//! Git sidebar view: searchable branch switcher, virtualized commit history,
//! a three-lane commit graph, branch-diff and commit-pair range highlighting,
//! and an adjustable changed-files split.

use std::collections::HashMap;

use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::git::EMPTY_TREE_SHA1;
use crate::git::FileListMark;
use crate::git::short_oid;

/// Minimum height of each stacked pane in the Git sidebar.
const GIT_PANE_MIN: f32 = 88.0;
/// Height of the draggable horizontal divider between commits and changed files.
const GIT_SPLIT_GAP: f32 = 12.0;
const GIT_DIVIDER_ID: &str = "git-split-divider";
/// Trigger background pagination when the viewport gets within this many rows of the end.
const AUTOLOAD_LOOKAHEAD: usize = 30;

/// Pagination state at the bottom of the commit list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum HistoryTail {
    #[default]
    Complete,
    HasMore,
    Loading,
}

/// Modifier mode when clicking a commit row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CommitClick {
    /// Plain click: inspect this commit only.
    Single,
    /// Ctrl/Cmd+click: toggle this commit in a two-commit comparison.
    ToggleCompare,
    /// Shift+click: compare from the anchor commit to this commit.
    RangeCompare,
}

/// Active commit selection in the Git sidebar tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum CommitSelection {
    /// Default: comparing the selected branch against the default/base branch.
    #[default]
    None,
    /// One commit selected; shows the diff of that commit alone (`parent..oid` or root vs empty tree).
    One { oid: String },
    /// Two commits selected; the diff compares `base_oid..review_oid`.
    Pair {
        anchor_oid: String,
        base_oid: String,
        review_oid: String,
    },
}

impl CommitSelection {
    /// Update the selection after clicking `oid` with `click` modifiers in `commits` (newest first).
    pub(in crate::ui) fn select(
        self,
        oid: &str,
        click: CommitClick,
        commits: &[CommitSummary],
        index_by_oid: Option<&HashMap<String, usize>>,
    ) -> Self {
        match click {
            CommitClick::Single => Self::One {
                oid: oid.to_owned(),
            },
            CommitClick::ToggleCompare => match self {
                Self::None => Self::One {
                    oid: oid.to_owned(),
                },
                Self::One { oid: first } => {
                    if first == oid {
                        Self::None
                    } else {
                        let (base_oid, review_oid) =
                            order_older_to_newer(&first, oid, commits, index_by_oid);
                        Self::Pair {
                            anchor_oid: first,
                            base_oid,
                            review_oid,
                        }
                    }
                }
                Self::Pair {
                    anchor_oid,
                    base_oid,
                    review_oid,
                } => {
                    if base_oid == oid {
                        Self::One { oid: review_oid }
                    } else if review_oid == oid {
                        Self::One { oid: base_oid }
                    } else {
                        let (next_base, next_review) =
                            order_older_to_newer(&anchor_oid, oid, commits, index_by_oid);
                        Self::Pair {
                            anchor_oid,
                            base_oid: next_base,
                            review_oid: next_review,
                        }
                    }
                }
            },
            CommitClick::RangeCompare => match self {
                Self::None => Self::One {
                    oid: oid.to_owned(),
                },
                Self::One { oid: first } => {
                    if first == oid {
                        Self::One { oid: first }
                    } else {
                        let (base_oid, review_oid) =
                            order_older_to_newer(&first, oid, commits, index_by_oid);
                        Self::Pair {
                            anchor_oid: first,
                            base_oid,
                            review_oid,
                        }
                    }
                }
                Self::Pair { anchor_oid, .. } => {
                    if anchor_oid == oid {
                        Self::One { oid: anchor_oid }
                    } else {
                        let (next_base, next_review) =
                            order_older_to_newer(&anchor_oid, oid, commits, index_by_oid);
                        Self::Pair {
                            anchor_oid,
                            base_oid: next_base,
                            review_oid: next_review,
                        }
                    }
                }
            },
        }
    }

    /// Swap the base and review sides of a selected commit pair.
    pub(in crate::ui) fn swap(self) -> Self {
        match self {
            Self::Pair {
                anchor_oid,
                base_oid,
                review_oid,
            } => Self::Pair {
                anchor_oid,
                base_oid: review_oid,
                review_oid: base_oid,
            },
            other => other,
        }
    }

    pub(in crate::ui) fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Commit endpoints `(base_oid, review_oid)` to diff, if a commit selection is active.
    ///
    /// A single commit with no parents diffs against Git's empty tree so root
    /// commits still show every added file.
    pub(in crate::ui) fn diff_pair<'a>(
        &'a self,
        commits: &'a [CommitSummary],
        index_by_oid: Option<&HashMap<String, usize>>,
    ) -> Option<(&'a str, &'a str)> {
        match self {
            Self::None => None,
            Self::One { oid } => {
                let commit = lookup_commit_index(oid, commits, index_by_oid)
                    .and_then(|idx| commits.get(idx));
                let base = commit
                    .and_then(|entry| entry.parents.first())
                    .map_or(EMPTY_TREE_SHA1, String::as_str);
                Some((base, oid.as_str()))
            }
            Self::Pair {
                base_oid,
                review_oid,
                ..
            } => Some((base_oid.as_str(), review_oid.as_str())),
        }
    }
}

fn lookup_commit_index(
    oid: &str,
    commits: &[CommitSummary],
    index_by_oid: Option<&HashMap<String, usize>>,
) -> Option<usize> {
    if let Some(map) = index_by_oid {
        return map.get(oid).copied();
    }
    commits.iter().position(|commit| commit.oid == oid)
}

fn order_older_to_newer(
    first: &str,
    second: &str,
    commits: &[CommitSummary],
    index_by_oid: Option<&HashMap<String, usize>>,
) -> (String, String) {
    let first_idx = lookup_commit_index(first, commits, index_by_oid);
    let second_idx = lookup_commit_index(second, commits, index_by_oid);
    match (first_idx, second_idx) {
        // Commits are newest-first, so a larger index is older (the diff base).
        (Some(a), Some(b)) if a < b => (second.to_owned(), first.to_owned()),
        _ => (first.to_owned(), second.to_owned()),
    }
}

pub(in crate::ui) struct CommitsProps<'a> {
    pub marks: super::marks::View<'a>,
    pub branches: &'a [String],
    /// Remote-tracking names with the fetch host used to pick the branch icon.
    pub remote_tips: &'a [crate::git::RemoteTip],
    pub current_branch: &'a str,
    pub base_branch: &'a str,
    pub checked_out: Option<&'a str>,
    pub commits: &'a [CommitSummary],
    /// Optional O(1) oid-to-index map so large histories never scan linearly per frame.
    pub commit_index: Option<&'a HashMap<String, usize>>,
    /// `(merge_base_oid, review_oid)` highlighted in the commit log when viewing Branch diff.
    pub branch_diff_range: Option<(&'a str, &'a str)>,
    pub tail: HistoryTail,
    pub selection: &'a CommitSelection,
    pub changes: &'a [ChangedFile],
    pub selected_path: Option<&'a str>,
    /// Current (one-based) hunk and total for the loaded diff.
    pub hunks: Option<(usize, usize)>,
    /// Share of the Git sidebar height given to the upper commits pane (`0.5` by default).
    pub split_ratio: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum CommitsEvent {
    Mark(crate::ui::marks::Action),
    StepHunk(super::nav::NavKey),
    SelectBranch(String),
    Refresh,
    Pull,
    Fetch,
    ClickCommit { oid: String, click: CommitClick },
    SwapSelection,
    ClearSelection,
    LoadMore,
    Change { path: String, command: bool },
    SplitRatio(f32),
}

/// Upper pane height for `ratio` of `total`, keeping [`GIT_PANE_MIN`] for each pane.
fn split_upper_height(total: f32, ratio: f32) -> f32 {
    let total = total.max(0.0);
    if total < 2.0 * GIT_PANE_MIN {
        return total * 0.5;
    }
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    (total * ratio).clamp(GIT_PANE_MIN, total - GIT_PANE_MIN)
}

/// Upper commits pane, horizontal divider, and lower changed-files pane.
pub(in crate::ui) fn split_rects(area: egui::Rect, ratio: f32) -> [egui::Rect; 3] {
    let height = area.height().max(0.0);
    let gap = height.min(GIT_SPLIT_GAP);
    let split = area.top() + split_upper_height(height - gap, ratio);
    let upper = egui::Rect::from_min_max(area.left_top(), egui::pos2(area.right(), split));
    let divider = egui::Rect::from_min_max(
        egui::pos2(area.left(), split),
        egui::pos2(area.right(), split + gap),
    );
    let lower = egui::Rect::from_min_max(
        egui::pos2(area.left(), split + gap),
        egui::pos2(area.right(), area.bottom().max(split + gap)),
    );
    [upper, divider, lower]
}

/// Updated upper-pane share after dragging the divider to `pointer_y`.
fn dragged_split_ratio(area: egui::Rect, pointer_y: f32, current: f32) -> f32 {
    let total = area.height() - GIT_SPLIT_GAP;
    if total < 2.0 * GIT_PANE_MIN {
        return current;
    }
    let wanted = (pointer_y - GIT_SPLIT_GAP * 0.5 - area.top()) / total;
    split_upper_height(total, wanted) / total
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &CommitsProps<'_>) -> Option<CommitsEvent> {
    let mut event = None;
    let area = ui.available_rect_before_wrap();
    let [upper, divider, lower] = split_rects(area, props.split_ratio);

    super::kit::column_ui(ui, upper, "git-upper", |ui| {
        show_branch_header(ui, props, &mut event);
        ui.add_space(4.0);
        show_branch_diff_row(ui, props, &mut event);
        show_hint_line(ui);
        ui.add_space(2.0);
        show_commit_list(ui, props, &mut event);
    });

    if let Some(ratio) = split_handle(ui, area, divider, props.split_ratio) {
        event = Some(CommitsEvent::SplitRatio(ratio));
    }
    super::kit::column_ui(ui, lower, "git-lower", |ui| {
        egui::Frame::NONE
            .inner_margin(6)
            .show(ui, |ui| show_changes_pane(ui, props, &mut event));
    });
    ui.advance_cursor_after_rect(area);
    event
}

pub(super) fn split_handle(
    ui: &mut egui::Ui,
    area: egui::Rect,
    divider: egui::Rect,
    ratio: f32,
) -> Option<f32> {
    let divider_hovered = ui.rect_contains_pointer(divider);
    let stroke = if divider_hovered {
        ui.visuals().widgets.hovered.bg_stroke
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    ui.painter()
        .hline(divider.x_range(), divider.center().y, stroke);
    let grip_half = (divider.width() * 0.12).clamp(10.0, 22.0);
    let grip_y = divider.center().y;
    let grip_x = divider.center().x;
    let grip_color = if divider_hovered {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color().gamma_multiply(0.6)
    };
    ui.painter().line_segment(
        [
            egui::pos2(grip_x - grip_half, grip_y),
            egui::pos2(grip_x + grip_half, grip_y),
        ],
        egui::Stroke::new(2.0, grip_color),
    );
    if let Some(pos) = super::kit::drag_handle(
        ui,
        GIT_DIVIDER_ID,
        divider,
        egui::CursorIcon::ResizeVertical,
    ) {
        return Some(dragged_split_ratio(area, pos.y, ratio));
    }
    None
}

fn show_branch_header(
    ui: &mut egui::Ui,
    props: &CommitsProps<'_>,
    event: &mut Option<CommitsEvent>,
) {
    ui.horizontal(|ui| {
        let icon_w = if let Some((glyph, mut font)) = super::kit::phosphor_icon("git-branch") {
            font.size = 14.0;
            ui.label(egui::RichText::new(glyph.to_string()).font(font).weak())
                .on_hover_text("Current branch")
                .rect
                .width()
        } else {
            0.0
        };
        let button = 22.0;
        let spacing = ui.spacing().item_spacing.x;
        let reserved = button * 3.0 + spacing * 2.0;
        let picker_w = (ui.available_width() - reserved - spacing)
            .max(60.0)
            .min((ui.max_rect().width() - icon_w - reserved - 2.0 * spacing).max(60.0));
        let picker_props = super::branch_picker::BranchPickerProps {
            id_salt: "git-branch-picker",
            branches: props.branches,
            remote_tips: props.remote_tips,
            selected: props.current_branch,
            checked_out: props.checked_out,
            width: picker_w,
            hint: "Filter branches...",
        };
        if let Some(branch) = super::branch_picker::show(ui, &picker_props) {
            *event = Some(CommitsEvent::SelectBranch(branch));
        }
        if compact_icon_button(
            ui,
            "arrow-down",
            "Pull. Fast-forward the checked-out branch from its upstream.",
        )
        .clicked()
        {
            *event = Some(CommitsEvent::Pull);
        }
        if compact_icon_button(
            ui,
            "cloud-arrow-down",
            "Fetch remote branches. Does not change local branches or files.",
        )
        .clicked()
        {
            *event = Some(CommitsEvent::Fetch);
        }
        if compact_icon_button(ui, "arrow-clockwise", "Refresh repository").clicked() {
            *event = Some(CommitsEvent::Refresh);
        }
    });
}

fn show_branch_diff_row(
    ui: &mut egui::Ui,
    props: &CommitsProps<'_>,
    event: &mut Option<CommitsEvent>,
) {
    let selected = !props.selection.is_active();
    let label = if props.current_branch == props.base_branch {
        format!("Branch diff · {}", props.current_branch)
    } else {
        format!(
            "Branch diff · {} vs {}",
            props.current_branch, props.base_branch
        )
    };
    let tip = format!(
        "Compare {} against {} (default branch diff)",
        props.current_branch, props.base_branch
    );
    let font = egui::TextStyle::Small.resolve(ui.style());
    let row_h = ui
        .ctx()
        .fonts_mut(|fonts| fonts.row_height(&font))
        .max(14.0)
        + 8.0;
    let width = ui.available_width().max(0.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, row_h));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id("git-branch-diff-row"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect,
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        } else {
            let idle_fill = if ui.visuals().dark_mode {
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 10)
            } else {
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 10)
            };
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, idle_fill);
        }
        let dot_color = if selected {
            review_badge_color(ui)
        } else {
            ui.visuals().weak_text_color()
        };
        let dot_center = egui::pos2(rect.left() + 10.0, rect.center().y);
        ui.painter().circle_filled(dot_center, 3.2, dot_color);

        let text_left = rect.left() + 20.0;
        let text_budget = (rect.right() - 6.0 - text_left).max(0.0);
        let fitted = truncate_single_line(ui, &label, &font, text_budget);
        let galley = ui
            .ctx()
            .fonts_mut(|fonts| fonts.layout_no_wrap(fitted, font, visuals.text_color()));
        let clip = rect.intersect(ui.clip_rect());
        ui.painter_at(clip).galley(
            egui::pos2(text_left, rect.center().y - galley.size().y * 0.5),
            galley,
            visuals.text_color(),
        );
    }
    if response.clicked() && props.selection.is_active() {
        *event = Some(CommitsEvent::ClearSelection);
    }
}

fn show_hint_line(ui: &mut egui::Ui) {
    let hint = match super::shortcut::CommandKey::current(ui.ctx()) {
        super::shortcut::CommandKey::Cmd => "Click: commit · Cmd/Shift+click: compare",
        super::shortcut::CommandKey::Ctrl => "Click: commit · Ctrl/Shift+click: compare",
    };
    let font = egui::TextStyle::Small.resolve(ui.style());
    let row_h = ui.ctx().fonts_mut(|fonts| fonts.row_height(&font));
    let width = ui.available_width().max(0.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, row_h + 2.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let fitted = truncate_single_line(ui, hint, &font, (width - 4.0).max(0.0));
    let color = ui.visuals().weak_text_color();
    let galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(fitted, font, color));
    let clip = rect.intersect(ui.clip_rect());
    ui.painter_at(clip).galley(
        egui::pos2(rect.left() + 2.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

#[derive(Clone, Copy)]
pub(super) struct Progress {
    pub current: usize,
    pub total: usize,
    pub previous: bool,
    pub next: bool,
}

impl Progress {
    fn git(
        changes: &[ChangedFile],
        selected: Option<&str>,
        loaded: Option<(usize, usize)>,
    ) -> Self {
        let mut total = 0;
        let mut current = 0;
        for file in changes {
            if Some(file.path.as_str()) == selected {
                // The displayed diff may be truncated. Prefer its actual navigation stops.
                let (position, stops) =
                    loaded.unwrap_or((usize::from(file.hunk_count > 0), file.hunk_count));
                current = total + position;
                total += stops;
            } else {
                total += file.hunk_count;
            }
        }
        // Local navigation can also step through files without text changes.
        Self {
            current,
            total,
            previous: !changes.is_empty(),
            next: !changes.is_empty(),
        }
    }
}

fn count(n: usize) -> f32 {
    super::kit::narrow_f32(f64::from(u32::try_from(n).unwrap_or(u32::MAX)))
}

pub(super) enum HunkEvent {
    Step(super::nav::NavKey),
    Mark(crate::ui::marks::Action),
}

fn hunk_counter(
    ui: &mut egui::Ui,
    middle: f32,
    current: usize,
    total: usize,
    counter_font: egui::FontId,
    files: Option<&super::marks::Files>,
) {
    let color = ui.visuals().strong_text_color();
    let fraction = count(current) / count(total.max(1));
    let (rect, response) = ui.allocate_exact_size(egui::vec2(middle, 26.), egui::Sense::hover());
    let label = format!("{current} / {total}");
    let galley = ui.painter().layout_no_wrap(label, counter_font, color);
    let center = rect.center_top() + egui::vec2(0., 8.);
    ui.painter()
        .galley(center - galley.size() * 0.5, galley, color);
    let track = egui::Rect::from_center_size(
        rect.center_bottom() - egui::vec2(0., 4.),
        egui::vec2(middle, 4.),
    );
    ui.painter().rect_filled(
        track,
        2.,
        ui.visuals().widgets.noninteractive.bg_stroke.color,
    );
    if current > 0 {
        let mut filled = track;
        filled.set_width(middle * fraction);
        ui.painter()
            .rect_filled(filled, 2., ui.visuals().hyperlink_color);
    }
    response.on_hover_ui(|ui| {
        ui.label(format!("Hunk {current} of {total}"));
        if let Some(files) = files {
            let [good, questions, bad] = files.totals();
            ui.label(format!("{good} good · {questions} questions · {bad} bad"));
        }
    });
}

pub(super) fn hunk_buttons(
    ui: &mut egui::Ui,
    progress: Progress,
    marks: super::marks::View<'_>,
) -> Option<HunkEvent> {
    use super::nav::NavKey;
    let mut step = None;
    let Progress {
        current,
        total,
        previous,
        next,
    } = progress;
    ui.horizontal(|ui| {
        let gap = if ui.available_width() < 230. { 3. } else { 6. };
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().button_padding.x = 2.;
        let width = ui.available_width();
        // Reserve the widest count up front so buttons stay put at digit boundaries.
        let counter_font = egui::FontId::monospace(12.);
        let color = ui.visuals().strong_text_color();
        let reserve = ui
            .painter()
            .layout_no_wrap(format!("{total} / {total}"), counter_font.clone(), color)
            .size()
            .x
            .max(38.);
        let button = ((width - reserve - 2. * gap) * 0.5).clamp(25., 94.);
        let compact = button < 49.;
        let mut font = egui::TextStyle::Button.resolve(ui.style());
        font.size = font.size.min(if button < 56. {
            10.
        } else if button < 80. {
            11.
        } else {
            13.
        });
        let make = |label: &str, icon: &str, side: egui::Align| {
            let mut job = egui::text::LayoutJob::default();
            let format = |font| egui::TextFormat::simple(font, egui::Color32::PLACEHOLDER);
            let arrow = super::kit::phosphor_icon(icon).filter(|_| button >= 80. || compact);
            if side == egui::Align::Min
                && let Some((glyph, mut face)) = arrow.clone()
            {
                face.size = font.size;
                job.append(&glyph.to_string(), 0., format(face));
            }
            if !compact || arrow.is_none() {
                job.append(
                    label,
                    if job.text.is_empty() { 0. } else { 4. },
                    format(font.clone()),
                );
            }
            if side == egui::Align::Max
                && let Some((glyph, mut face)) = arrow
            {
                face.size = font.size;
                job.append(
                    &glyph.to_string(),
                    if compact { 0. } else { 4. },
                    format(face),
                );
            }
            egui::Button::new(job)
                .min_size(egui::vec2(button, 26.))
                .truncate()
        };
        if ui
            .add_enabled(previous, make("Prev hunk", "caret-up", egui::Align::Min))
            .on_hover_text("Prev hunk")
            .clicked()
        {
            step = Some(HunkEvent::Step(NavKey::K));
        }
        let middle = (width - 2. * button - 2. * gap).max(1.);
        hunk_counter(ui, middle, current, total, counter_font, marks.files);
        if ui
            .add_enabled(next, make("Next hunk", "caret-down", egui::Align::Max))
            .on_hover_text("Next hunk")
            .clicked()
        {
            step = Some(HunkEvent::Step(NavKey::J));
        }
    });
    if total > 0
        && let Some(r) = super::marks::buttons(ui, marks.current)
    {
        step = Some(HunkEvent::Mark(super::marks::Action::Toggle(r)));
    }
    step
}

fn show_changes_pane(
    ui: &mut egui::Ui,
    props: &CommitsProps<'_>,
    event: &mut Option<CommitsEvent>,
) {
    let subtitle = match props.selection {
        CommitSelection::None => format!("{} vs {}", props.current_branch, props.base_branch),
        CommitSelection::One { oid } => format!("Commit {}", short_oid(oid)),
        CommitSelection::Pair {
            base_oid,
            review_oid,
            ..
        } => format!("{}..{}", short_oid(base_oid), short_oid(review_oid)),
    };

    ui.horizontal(|ui| {
        let mut right_w = 0.0_f32;
        let show_clear = props.selection.is_active();
        let show_swap = matches!(props.selection, CommitSelection::Pair { .. });
        if show_clear {
            right_w += 22.0;
        }
        if show_swap {
            right_w += 22.0;
        }
        let left_budget = (ui.available_width() - right_w - 4.0).max(0.0);
        let font = egui::TextStyle::Button.resolve(ui.style());
        let row_h = ui
            .ctx()
            .fonts_mut(|fonts| fonts.row_height(&font))
            .max(18.0);
        let (_, rect) = ui.allocate_space(egui::vec2(left_budget, row_h));
        paint_changes_heading(ui, rect, props.changes, &font);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if show_clear && compact_icon_button(ui, "x", "Return to branch diff").clicked() {
                *event = Some(CommitsEvent::ClearSelection);
            }
            if show_swap
                && compact_icon_button(ui, "arrows-left-right", "Swap base and review commits")
                    .clicked()
            {
                *event = Some(CommitsEvent::SwapSelection);
            }
        });
    });

    paint_single_line_weak(ui, &subtitle);
    if let Some(key) = hunk_buttons(
        ui,
        Progress::git(props.changes, props.selected_path, props.hunks),
        props.marks,
    ) {
        *event = Some(match key {
            HunkEvent::Step(key) => CommitsEvent::StepHunk(key),
            HunkEvent::Mark(a) => CommitsEvent::Mark(a),
        });
    }
    ui.add_space(2.0);

    egui::ScrollArea::vertical()
        .id_salt("sidebar-changes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if props.changes.is_empty() {
                let empty = match props.selection {
                    CommitSelection::None => "No changed files.",
                    CommitSelection::One { .. } => "No changed files in this commit.",
                    CommitSelection::Pair { .. } => "No changed files between these commits.",
                };
                paint_single_line_weak(ui, empty);
            } else if let Some(choice) = super::sidebar::show_change_rows(
                ui,
                "change",
                props.marks.files,
                props.changes,
                props.selected_path,
                None,
                |_| {},
            ) {
                *event = Some(match choice {
                    super::sidebar::Choice::Open(i, command) => CommitsEvent::Change {
                        path: props.changes[i].path.clone(),
                        command,
                    },
                    super::sidebar::Choice::Mark(a) => CommitsEvent::Mark(a),
                });
            }
        });
}

/// Label and line-count mark for the changed-files heading.
///
/// The mark sums the files currently listed. An empty list, or one made only
/// of renames, copies, and unknown stats, omits the mark so the heading does
/// not invent `+0 −0`. A text file whose own stat is zero lines still shows
/// `+0 −0`. A binary-only list keeps the `binary` marker.
fn changes_heading(files: &[ChangedFile]) -> (String, Option<FileListMark>) {
    let label = format!("Changed files ({})", files.len());
    let stat = crate::git::sum_file_stats(files);
    let counted_lines = files
        .iter()
        .any(|file| matches!(file.stat, crate::git::FileStat::Lines { .. }));
    let mark = if matches!(
        stat,
        crate::git::FileStat::Lines {
            added: 0,
            removed: 0
        }
    ) && !counted_lines
    {
        None
    } else {
        stat.list_mark()
    };
    (label, mark)
}

fn append_changes_stat(
    job: &mut egui::text::LayoutJob,
    mark: &FileListMark,
    font: &egui::FontId,
    ui: &egui::Ui,
) {
    let format = |color: egui::Color32| egui::TextFormat::simple(font.clone(), color);
    match mark {
        FileListMark::Counts { added, removed } => {
            job.append(
                &format!("  {added}"),
                0.0,
                format(super::sidebar::added_count_color(ui)),
            );
            job.append(
                &format!(" {removed}"),
                0.0,
                format(super::sidebar::removed_count_color(ui)),
            );
        }
        FileListMark::Marker(marker) => {
            job.append(
                &format!("  {marker}"),
                0.0,
                format(ui.visuals().weak_text_color()),
            );
        }
    }
}

/// Paints `Changed files (N)` plus the total `+added −removed` for those files.
///
/// The counts stay visible when the pane is narrow: the label ellipsizes first.
pub(super) fn paint_changes_heading(
    ui: &egui::Ui,
    rect: egui::Rect,
    changes: &[ChangedFile],
    font: &egui::FontId,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let (label, mark) = changes_heading(changes);
    let stat_width = mark.as_ref().map_or(0.0, |mark| {
        let mut job = egui::text::LayoutJob::default();
        append_changes_stat(&mut job, mark, font, ui);
        ui.painter().layout_job(job).size().x
    });
    let label_budget = (rect.width() - stat_width).max(0.0);
    let label = if (54.0..100.0).contains(&label_budget) {
        format!("Files ({})", changes.len())
    } else {
        label
    };
    let fitted = truncate_single_line(ui, &label, font, label_budget);
    let mut job = egui::text::LayoutJob::default();
    if !fitted.is_empty() {
        job.append(
            &fitted,
            0.0,
            egui::TextFormat::simple(font.clone(), ui.visuals().strong_text_color()),
        );
    }
    if let Some(mark) = &mark {
        let gap = (label_budget
            - ui.painter().layout_job(job.clone()).size().x
            - ui.spacing().button_padding.x)
            .max(0.);
        let first_stat = job.sections.len();
        append_changes_stat(&mut job, mark, font, ui);
        job.sections[first_stat].leading_space = gap;
    }
    let galley = ui.painter().layout_job(job);
    let clip = rect.intersect(ui.clip_rect());
    ui.painter_at(clip).galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
        galley,
        ui.visuals().strong_text_color(),
    );
}

fn paint_single_line_weak(ui: &mut egui::Ui, text: &str) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let row_h = ui.ctx().fonts_mut(|fonts| fonts.row_height(&font));
    let width = ui.available_width().max(0.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, row_h));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let fitted = truncate_single_line(ui, text, &font, width);
    let color = ui.visuals().weak_text_color();
    let galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(fitted, font, color));
    let clip = rect.intersect(ui.clip_rect());
    ui.painter_at(clip).galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

fn compact_icon_button(ui: &mut egui::Ui, icon: &str, tip: &str) -> egui::Response {
    let response = match super::kit::phosphor_icon(icon) {
        Some((glyph, mut font)) => {
            font.size = 13.0;
            ui.add(
                egui::Button::new(egui::RichText::new(glyph.to_string()).font(font))
                    .frame(false)
                    .min_size(egui::vec2(18.0, 18.0)),
            )
        }
        None => ui.small_button(icon),
    };
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommitRowRole {
    Idle,
    InRange,
    Single,
    Base,
    Review,
    BranchHead,
}

impl CommitRowRole {
    fn badge(self) -> Option<&'static str> {
        match self {
            Self::Base => Some("Base"),
            Self::Review => Some("Review"),
            Self::BranchHead => Some("Head"),
            Self::Single => Some("Commit"),
            Self::Idle | Self::InRange => None,
        }
    }

    fn is_endpoint(self) -> bool {
        matches!(
            self,
            Self::Base | Self::Review | Self::BranchHead | Self::Single
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RangeKind {
    BranchDiff,
    CommitPair,
}

#[derive(Clone, Copy)]
struct ActiveRange<'a> {
    kind: RangeKind,
    base_oid: &'a str,
    review_oid: &'a str,
    /// Smallest loaded index in the highlighted range.
    top: usize,
    /// Largest loaded index in the highlighted range, or `None` when the base
    /// commit lies past the currently loaded history.
    bottom: Option<usize>,
}

impl<'a> ActiveRange<'a> {
    fn resolve(
        selection: &'a CommitSelection,
        branch_diff_range: Option<(&'a str, &'a str)>,
        commits: &[CommitSummary],
        index_by_oid: Option<&HashMap<String, usize>>,
        tail: HistoryTail,
    ) -> Option<Self> {
        let (kind, base_oid, review_oid) = match selection {
            CommitSelection::Pair {
                base_oid,
                review_oid,
                ..
            } => (
                RangeKind::CommitPair,
                base_oid.as_str(),
                review_oid.as_str(),
            ),
            CommitSelection::None => {
                let (base_oid, review_oid) = branch_diff_range?;
                if base_oid.is_empty() || review_oid.is_empty() || base_oid == review_oid {
                    return None;
                }
                (RangeKind::BranchDiff, base_oid, review_oid)
            }
            CommitSelection::One { .. } => return None,
        };
        let base_idx = lookup_commit_index(base_oid, commits, index_by_oid);
        let review_idx = lookup_commit_index(review_oid, commits, index_by_oid);
        match (review_idx, base_idx) {
            (Some(r), Some(b)) => Some(Self {
                kind,
                base_oid,
                review_oid,
                top: r.min(b),
                bottom: Some(r.max(b)),
            }),
            (Some(r), None) if tail != HistoryTail::Complete => Some(Self {
                kind,
                base_oid,
                review_oid,
                top: r,
                bottom: None,
            }),
            _ => None,
        }
    }

    fn has_active_up(self, index: usize) -> bool {
        if index == 0 {
            return false;
        }
        match self.bottom {
            Some(hi) => index > self.top && index <= hi,
            None => index > self.top,
        }
    }

    fn has_active_down(self, index: usize, total: usize, tail: HistoryTail) -> bool {
        if index + 1 >= total {
            return tail != HistoryTail::Complete && self.bottom.is_none() && index >= self.top;
        }
        match self.bottom {
            Some(hi) => index >= self.top && index < hi,
            None => index >= self.top,
        }
    }
}

#[derive(Clone, Copy)]
struct RailAccent {
    up: RailTone,
    down: RailTone,
    below: TailStroke,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RailTone {
    Muted,
    Active,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TailStroke {
    Continue,
    End,
}

struct RowPaint<'a> {
    graph_row: &'a super::commit_graph::GraphRow,
    accent: RailAccent,
    text_inset: f32,
    row_width: f32,
    metrics: &'a CommitRowMetrics,
    remote_tips: &'a [crate::git::RemoteTip],
}

struct CommitRowMetrics {
    title_font: egui::FontId,
    meta_font: egui::FontId,
    mono_font: egui::FontId,
    badge_font: egui::FontId,
    title_h: f32,
    meta_h: f32,
    row_h: f32,
}

impl CommitRowMetrics {
    fn new(ui: &egui::Ui) -> Self {
        let body_size = egui::TextStyle::Body.resolve(ui.style()).size;
        let small_size = egui::TextStyle::Small.resolve(ui.style()).size;
        let title_font = egui::FontId::proportional(body_size);
        let meta_font = egui::FontId::proportional(small_size);
        let mono_font = egui::FontId::monospace(small_size);
        let badge_font = egui::FontId::proportional((small_size - 0.5).max(9.0));
        let (title_h, meta_h) = ui
            .ctx()
            .fonts_mut(|fonts| (fonts.row_height(&title_font), fonts.row_height(&meta_font)));
        let row_h = title_h + meta_h + 10.0;
        Self {
            title_font,
            meta_font,
            mono_font,
            badge_font,
            title_h,
            meta_h,
            row_h,
        }
    }
}

fn row_role(
    index: usize,
    oid: &str,
    selection: &CommitSelection,
    range: Option<ActiveRange<'_>>,
) -> CommitRowRole {
    if let CommitSelection::One { oid: picked } = selection {
        return if picked == oid {
            CommitRowRole::Single
        } else {
            CommitRowRole::Idle
        };
    }
    let Some(range) = range else {
        return CommitRowRole::Idle;
    };
    if oid == range.base_oid {
        CommitRowRole::Base
    } else if oid == range.review_oid {
        match range.kind {
            RangeKind::BranchDiff => CommitRowRole::BranchHead,
            RangeKind::CommitPair => CommitRowRole::Review,
        }
    } else {
        let in_between = match range.bottom {
            Some(hi) => range.top < index && index < hi,
            None => index > range.top,
        };
        if in_between {
            CommitRowRole::InRange
        } else {
            CommitRowRole::Idle
        }
    }
}

fn rail_accent(
    range: Option<ActiveRange<'_>>,
    index: usize,
    total: usize,
    tail: HistoryTail,
) -> RailAccent {
    let up = if range.is_some_and(|active| active.has_active_up(index)) {
        RailTone::Active
    } else {
        RailTone::Muted
    };
    let down = if range.is_some_and(|active| active.has_active_down(index, total, tail)) {
        RailTone::Active
    } else {
        RailTone::Muted
    };
    let below = if index + 1 < total || tail != HistoryTail::Complete {
        TailStroke::Continue
    } else {
        TailStroke::End
    };
    RailAccent { up, down, below }
}

pub(in crate::ui) fn commit_click_mode(ui: &egui::Ui) -> CommitClick {
    if super::text_view::ctrl_or_cmd(ui) {
        CommitClick::ToggleCompare
    } else if ui.input(|input| input.modifiers.shift) {
        CommitClick::RangeCompare
    } else {
        CommitClick::Single
    }
}

fn show_commit_list(ui: &mut egui::Ui, props: &CommitsProps<'_>, event: &mut Option<CommitsEvent>) {
    if props.commits.is_empty() {
        let msg = if props.tail == HistoryTail::Loading {
            "Loading commits…"
        } else {
            "No commits on this branch."
        };
        paint_single_line_weak(ui, msg);
        return;
    }
    let metrics = CommitRowMetrics::new(ui);
    let range = ActiveRange::resolve(
        props.selection,
        props.branch_diff_range,
        props.commits,
        props.commit_index,
        props.tail,
    );
    let commit_count = props.commits.len();
    let has_footer = props.tail != HistoryTail::Complete;
    let total_rows = commit_count + usize::from(has_footer);
    let graph = super::commit_graph::layout(props.commits);
    let text_inset = super::commit_graph::text_inset(graph.width);

    egui::ScrollArea::vertical()
        .id_salt("sidebar-commits")
        .auto_shrink([false, false])
        .show_rows(ui, metrics.row_h, total_rows, |ui, row_range| {
            // Keep zero inter-row gap inside `show_rows` so lane strokes meet
            // and the row height matches `metrics.row_h` exactly.
            ui.spacing_mut().item_spacing.y = 0.0;
            let row_width = ui.available_width().max(0.0);
            for index in row_range.clone() {
                if let Some(commit) = props.commits.get(index) {
                    let role = row_role(index, &commit.oid, props.selection, range);
                    let paint = RowPaint {
                        graph_row: &graph.rows[index],
                        accent: rail_accent(range, index, commit_count, props.tail),
                        text_inset,
                        row_width,
                        metrics: &metrics,
                        remote_tips: props.remote_tips,
                    };
                    let response = show_commit_row(ui, index, commit, role, &paint)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            ui.label(commit_tooltip(
                                commit,
                                props.selection,
                                role,
                                super::shortcut::CommandKey::current(ui.ctx()),
                            ));
                        });
                    if response.clicked() {
                        *event = Some(CommitsEvent::ClickCommit {
                            oid: commit.oid.clone(),
                            click: commit_click_mode(ui),
                        });
                    }
                } else {
                    show_tail_row(ui, props.tail, row_width, metrics.row_h, text_inset, event);
                }
            }
            if props.tail == HistoryTail::HasMore
                && event.is_none()
                && row_range.start > 0
                && row_range.end.saturating_add(AUTOLOAD_LOOKAHEAD) >= commit_count
            {
                *event = Some(CommitsEvent::LoadMore);
            }
        });
}

fn show_tail_row(
    ui: &mut egui::Ui,
    tail: HistoryTail,
    row_width: f32,
    row_h: f32,
    text_inset: f32,
    event: &mut Option<CommitsEvent>,
) {
    ui.allocate_ui_with_layout(
        egui::vec2(row_width, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add_space(text_inset);
            match tail {
                HistoryTail::HasMore => {
                    if ui
                        .button("Load more commits")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *event = Some(CommitsEvent::LoadMore);
                    }
                }
                HistoryTail::Loading => {
                    paint_single_line_weak(ui, "Loading more commits…");
                }
                HistoryTail::Complete => {}
            }
        },
    );
}

fn commit_tooltip(
    commit: &CommitSummary,
    selection: &CommitSelection,
    role: CommitRowRole,
    key: super::shortcut::CommandKey,
) -> String {
    let date = format_commit_date(commit.time_secs);
    let mut lines = vec![commit.subject.clone(), commit.oid.clone()];
    if commit.author.is_empty() {
        lines.push(date);
    } else {
        lines.push(format!("{} · {date}", commit.author));
    }
    if !commit.branches.is_empty() {
        lines.push(format!("Branches: {}", commit.branches.join(", ")));
    }
    let mod_key = key.name();
    let hint = match selection {
        CommitSelection::None => match role {
            CommitRowRole::BranchHead => format!(
                "Branch diff head · click to inspect this commit alone · {mod_key}/Shift+click to compare"
            ),
            CommitRowRole::Base => format!(
                "Branch diff merge base · click to inspect this commit alone · {mod_key}/Shift+click to compare"
            ),
            CommitRowRole::InRange => format!(
                "Included in branch diff · click to inspect this commit alone · {mod_key}/Shift+click to compare"
            ),
            _ => format!(
                "Click to show this commit's diff · {mod_key}/Shift+click to compare two commits"
            ),
        },
        CommitSelection::One { oid } if oid == &commit.oid => {
            format!("Showing this commit · {mod_key}+click to clear")
        }
        CommitSelection::One { oid } => {
            format!(
                "Click to show this commit · {mod_key}/Shift+click to compare against {}",
                short_oid(oid)
            )
        }
        CommitSelection::Pair {
            base_oid,
            review_oid,
            ..
        } if base_oid == &commit.oid || review_oid == &commit.oid => {
            format!("Click to show this commit only · {mod_key}+click to unselect")
        }
        CommitSelection::Pair { .. } => {
            format!("Click to show this commit only · {mod_key}/Shift+click to update comparison")
        }
    };
    lines.push(hint);
    lines.join("\n")
}

fn show_commit_row(
    ui: &mut egui::Ui,
    index: usize,
    commit: &CommitSummary,
    role: CommitRowRole,
    paint: &RowPaint<'_>,
) -> egui::Response {
    let width = paint.row_width.min(ui.available_width()).max(0.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, paint.metrics.row_h));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("commit", index, commit.oid.as_str())),
        egui::Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }

    paint_row_bg(ui, rect, &response, role);
    let dot_y = rect.top() + 4.0 + paint.metrics.title_h * 0.5;
    paint_graph(ui, rect, dot_y, role, paint.graph_row, paint.accent);

    let clip = rect.intersect(ui.clip_rect());
    let painter = ui.painter_at(clip);
    let text_left = rect.left() + paint.text_inset;
    let text_right = (rect.right() - 6.0).max(text_left);
    let text_budget = (text_right - text_left).max(0.0);

    paint_title_line(
        ui,
        &painter,
        egui::pos2(text_left, rect.top() + 4.0),
        text_budget,
        commit,
        role,
        &response,
        paint.metrics,
    );
    paint_meta_line(
        ui,
        &painter,
        egui::pos2(text_left, rect.top() + 4.0 + paint.metrics.title_h + 2.0),
        text_budget,
        commit,
        paint.metrics,
        paint.remote_tips,
    );
    response
}

fn paint_row_bg(ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, role: CommitRowRole) {
    let visuals = ui.style().interact_selectable(response, role.is_endpoint());
    if role.is_endpoint() {
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
    } else if role == CommitRowRole::InRange {
        let range_fill = if ui.visuals().dark_mode {
            egui::Color32::from_rgba_unmultiplied(70, 120, 190, 34)
        } else {
            egui::Color32::from_rgba_unmultiplied(35, 100, 200, 24)
        };
        let fill = if response.hovered() {
            visuals.bg_fill
        } else {
            range_fill
        };
        ui.painter().rect_filled(rect, visuals.corner_radius, fill);
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
}

fn paint_graph(
    ui: &egui::Ui,
    rect: egui::Rect,
    dot_y: f32,
    role: CommitRowRole,
    row: &super::commit_graph::GraphRow,
    accent: RailAccent,
) {
    let muted = ui.visuals().weak_text_color().gamma_multiply(0.65);
    let active = range_accent_color(ui);
    let painter = ui.painter();
    let x_of = |lane: usize| super::commit_graph::lane_center_x(rect.left(), lane);
    for lane in 0..row.line_above.len() {
        let x = x_of(lane);
        if row.line_above.get(lane).copied().unwrap_or(false) {
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, dot_y)],
                lane_stroke(column_tone(row, lane, accent.up), muted, active),
            );
        }
        if accent.below == TailStroke::Continue
            && row.stroke_below.get(lane).copied().unwrap_or(false)
        {
            let tone = column_tone(row, lane, accent.down);
            painter.line_segment(
                [egui::pos2(x, dot_y), egui::pos2(x, rect.bottom())],
                lane_stroke(tone, muted, active),
            );
        }
    }
    for edge in &row.edges {
        let from = egui::pos2(x_of(edge.from_lane), dot_y);
        let end_y = if edge.stops {
            dot_y + (rect.bottom() - dot_y) * 0.55
        } else {
            rect.bottom()
        };
        painter.add(egui::Shape::line(
            curve_points(from, egui::pos2(x_of(edge.to_lane), end_y)),
            egui::Stroke::new(1.5, muted),
        ));
    }
    if row.overlaid {
        return;
    }
    let center = egui::pos2(x_of(row.lane), dot_y);
    match role {
        CommitRowRole::Base => {
            painter.circle_filled(center, 4.0, base_badge_color(ui));
        }
        CommitRowRole::Review | CommitRowRole::BranchHead | CommitRowRole::Single => {
            painter.circle_filled(center, 4.0, review_badge_color(ui));
        }
        CommitRowRole::InRange => {
            painter.circle_filled(center, 3.0, active);
        }
        CommitRowRole::Idle if row.is_merge => {
            painter.circle(
                center,
                3.2,
                ui.visuals().panel_fill,
                egui::Stroke::new(1.5, muted),
            );
        }
        CommitRowRole::Idle => {
            painter.circle_filled(center, 2.8, muted);
        }
    }
}

fn column_tone(row: &super::commit_graph::GraphRow, lane: usize, own: RailTone) -> RailTone {
    // An overlaid commit is assigned the last lane, which already belongs
    // to another commit. Coloring it would paint the range onto that rail.
    if row.overlaid || lane != row.lane {
        RailTone::Muted
    } else {
        own
    }
}

fn lane_stroke(tone: RailTone, muted: egui::Color32, active: egui::Color32) -> egui::Stroke {
    match tone {
        RailTone::Active => egui::Stroke::new(2.0, active),
        RailTone::Muted => egui::Stroke::new(1.5, muted),
    }
}

fn curve_points(from: egui::Pos2, to: egui::Pos2) -> Vec<egui::Pos2> {
    let mid_y = f32::midpoint(from.y, to.y);
    let control_1 = egui::pos2(from.x, mid_y);
    let control_2 = egui::pos2(to.x, mid_y);
    let mut points = Vec::with_capacity(9);
    points.push(from);
    for step in 1u8..=8 {
        points.push(cubic_point(
            from,
            control_1,
            control_2,
            to,
            f32::from(step) / 8.0,
        ));
    }
    points
}

fn cubic_point(
    from: egui::Pos2,
    control_1: egui::Pos2,
    control_2: egui::Pos2,
    to: egui::Pos2,
    t: f32,
) -> egui::Pos2 {
    let u = 1.0 - t;
    let uu = u * u;
    let tt = t * t;
    egui::pos2(
        uu * u * from.x + 3.0 * uu * t * control_1.x + 3.0 * u * tt * control_2.x + tt * t * to.x,
        uu * u * from.y + 3.0 * uu * t * control_1.y + 3.0 * u * tt * control_2.y + tt * t * to.y,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints one title row directly from precomputed layout metrics"
)]
fn paint_title_line(
    ui: &egui::Ui,
    painter: &egui::Painter,
    origin: egui::Pos2,
    budget: f32,
    commit: &CommitSummary,
    role: CommitRowRole,
    response: &egui::Response,
    metrics: &CommitRowMetrics,
) {
    let mut x = origin.x;
    let mut remaining = budget;
    if let Some(badge) = role.badge() {
        let bg = match role {
            CommitRowRole::Base => base_badge_color(ui),
            CommitRowRole::Review | CommitRowRole::BranchHead | CommitRowRole::Single => {
                review_badge_color(ui)
            }
            CommitRowRole::Idle | CommitRowRole::InRange => ui.visuals().weak_text_color(),
        };
        let galley = ui.ctx().fonts_mut(|fonts| {
            fonts.layout_no_wrap(
                badge.to_owned(),
                metrics.badge_font.clone(),
                badge_text_color(ui),
            )
        });
        let pill_w = galley.size().x + 8.0;
        let pill_h = (metrics.title_h - 1.0).max(galley.size().y + 2.0);
        if pill_w < remaining {
            let pill = egui::Rect::from_min_size(
                egui::pos2(x, origin.y + (metrics.title_h - pill_h) * 0.5),
                egui::vec2(pill_w, pill_h),
            );
            painter.rect_filled(pill, 3.0, bg);
            painter.galley(
                egui::pos2(pill.left() + 4.0, pill.center().y - galley.size().y * 0.5),
                galley,
                badge_text_color(ui),
            );
            x += pill_w + 5.0;
            remaining = (remaining - pill_w - 5.0).max(0.0);
        }
    }
    let subject = if commit.subject.is_empty() {
        "(no message)"
    } else {
        commit.subject.as_str()
    };
    let fitted = truncate_single_line(ui, subject, &metrics.title_font, remaining);
    let visuals = ui.style().interact_selectable(response, role.is_endpoint());
    let galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_no_wrap(fitted, metrics.title_font.clone(), visuals.text_color())
    });
    painter.galley(
        egui::pos2(x, origin.y + (metrics.title_h - galley.size().y) * 0.5),
        galley,
        visuals.text_color(),
    );
}

fn paint_meta_line(
    ui: &egui::Ui,
    painter: &egui::Painter,
    origin: egui::Pos2,
    budget: f32,
    commit: &CommitSummary,
    metrics: &CommitRowMetrics,
    remote_tips: &[crate::git::RemoteTip],
) {
    let mut x = origin.x;
    let mut remaining = budget;
    let sha_color = sha_text_color(ui);
    let sha_text = truncate_single_line(ui, &commit.short_oid, &metrics.mono_font, remaining);
    let sha_galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(sha_text, metrics.mono_font.clone(), sha_color));
    let sha_w = sha_galley.size().x;
    painter.galley(
        egui::pos2(x, origin.y + (metrics.meta_h - sha_galley.size().y) * 0.5),
        sha_galley,
        sha_color,
    );
    x += sha_w + 6.0;
    remaining = (remaining - sha_w - 6.0).max(0.0);

    for branch in commit.branches.iter().take(2) {
        if remaining < 28.0 {
            break;
        }
        let mark = super::branch_mark::BranchMark::of(branch, remote_tips);
        let icon = super::branch_mark::branch_icon(mark, metrics.badge_font.size);
        let icon_gap = 3.0;
        let icon_w = icon.as_ref().map_or(0.0, |(glyph, font)| {
            ui.ctx().fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(glyph.to_string(), font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            }) + icon_gap
        });
        let text_budget = (remaining - 10.0 - icon_w).max(0.0);
        let branch_text = truncate_single_line(ui, branch, &metrics.badge_font, text_budget);
        if branch_text.is_empty() {
            continue;
        }
        let fg = branch_pill_fg(ui);
        let galley = ui
            .ctx()
            .fonts_mut(|fonts| fonts.layout_no_wrap(branch_text, metrics.badge_font.clone(), fg));
        let pill_w = galley.size().x + 8.0 + icon_w;
        if pill_w > remaining {
            break;
        }
        let pill_h = (metrics.meta_h - 1.0).max(galley.size().y + 1.0);
        let pill = egui::Rect::from_min_size(
            egui::pos2(x, origin.y + (metrics.meta_h - pill_h) * 0.5),
            egui::vec2(pill_w, pill_h),
        );
        painter.rect_filled(pill, 3.0, branch_pill_bg(ui));
        let mut text_x = pill.left() + 4.0;
        if let Some((glyph, font)) = icon {
            let icon_galley = ui
                .ctx()
                .fonts_mut(|fonts| fonts.layout_no_wrap(glyph.to_string(), font, fg));
            painter.galley(
                egui::pos2(text_x, pill.center().y - icon_galley.size().y * 0.5),
                icon_galley,
                fg,
            );
            text_x += icon_w;
        }
        painter.galley(
            egui::pos2(text_x, pill.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
        x += pill_w + 5.0;
        remaining = (remaining - pill_w - 5.0).max(0.0);
    }

    if remaining <= 4.0 {
        return;
    }
    let date = format_commit_date(commit.time_secs);
    let tail = if commit.author.is_empty() {
        date
    } else {
        format!("{} · {date}", commit.author)
    };
    let fitted = truncate_single_line(ui, &tail, &metrics.meta_font, remaining);
    if fitted.is_empty() {
        return;
    }
    let weak = ui.visuals().weak_text_color();
    let galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(fitted, metrics.meta_font.clone(), weak));
    painter.galley(
        egui::pos2(x, origin.y + (metrics.meta_h - galley.size().y) * 0.5),
        galley,
        weak,
    );
}

pub(in crate::ui) fn truncate_single_line(
    ui: &egui::Ui,
    text: &str,
    font: &egui::FontId,
    max_width: f32,
) -> String {
    if max_width <= 0.0 || text.is_empty() {
        return String::new();
    }
    ui.ctx().fonts_mut(|fonts| {
        let full = fonts
            .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x;
        if full <= max_width {
            return text.to_owned();
        }
        let ellipsis = "\u{2026}";
        let ellipsis_w = fonts
            .layout_no_wrap(
                ellipsis.to_owned(),
                font.clone(),
                egui::Color32::PLACEHOLDER,
            )
            .size()
            .x;
        if ellipsis_w > max_width {
            return String::new();
        }
        let budget = max_width - ellipsis_w;
        let mut out = String::new();
        for ch in text.chars() {
            let mut next = out.clone();
            next.push(ch);
            let width = fonts
                .layout_no_wrap(next.clone(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x;
            if width > budget {
                break;
            }
            out = next;
        }
        out.push_str(ellipsis);
        out
    })
}

fn base_badge_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(214, 154, 42)
    } else {
        egui::Color32::from_rgb(176, 110, 12)
    }
}

fn review_badge_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(63, 185, 80)
    } else {
        egui::Color32::from_rgb(26, 127, 55)
    }
}

fn range_accent_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(110, 175, 245)
    } else {
        egui::Color32::from_rgb(30, 105, 210)
    }
}

fn badge_text_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(18, 22, 26)
    } else {
        egui::Color32::WHITE
    }
}

fn sha_text_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(130, 180, 235)
    } else {
        egui::Color32::from_rgb(20, 88, 178)
    }
}

fn branch_pill_bg(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgba_unmultiplied(110, 175, 245, 42)
    } else {
        egui::Color32::from_rgba_unmultiplied(30, 105, 210, 28)
    }
}

fn branch_pill_fg(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(165, 210, 255)
    } else {
        egui::Color32::from_rgb(18, 76, 156)
    }
}

/// Format a Unix timestamp in UTC as `YYYY-MM-DD`.
pub(in crate::ui) fn format_commit_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    // Howard Hinnant's civil-from-days algorithm relative to 0000-03-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::ActiveRange;
    use super::CommitClick;
    use super::CommitRowRole;
    use super::CommitSelection;
    use super::CommitsEvent;
    use super::CommitsProps;
    use super::HistoryTail;
    use super::format_commit_date;
    use super::row_role;
    use super::split_rects;
    use crate::git::CommitSummary;
    use crate::git::EMPTY_TREE_SHA1;

    fn sample_commits() -> Vec<CommitSummary> {
        vec![
            CommitSummary {
                oid: "dddddddddddddddddddddddddddddddddddddddd".to_owned(),
                short_oid: "ddddddd".to_owned(),
                subject: "Add commits sidebar view with branch picker and diff range".to_owned(),
                author: "Ada Lovelace".to_owned(),
                time_secs: 1_797_107_158,
                parents: vec!["cccccccccccccccccccccccccccccccccccccccc".to_owned()],
                branches: vec!["feature/commits".to_owned()],
            },
            CommitSummary {
                oid: "cccccccccccccccccccccccccccccccccccccccc".to_owned(),
                short_oid: "ccccccc".to_owned(),
                subject: "Wire commit comparison in session".to_owned(),
                author: "Grace Hopper".to_owned(),
                time_secs: 1_797_020_758,
                parents: vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()],
                branches: Vec::new(),
            },
            CommitSummary {
                oid: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
                short_oid: "bbbbbbb".to_owned(),
                subject: "Merge branch 'main'".to_owned(),
                author: "Linus".to_owned(),
                time_secs: 1_796_934_358,
                parents: vec![
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "1111111111111111111111111111111111111111".to_owned(),
                ],
                branches: vec!["main".to_owned()],
            },
            CommitSummary {
                oid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                short_oid: "aaaaaaa".to_owned(),
                subject: "Initial commit".to_owned(),
                author: "Linus".to_owned(),
                time_secs: 1_796_847_958,
                parents: Vec::new(),
                branches: Vec::new(),
            },
        ]
    }

    #[test]
    fn branch_diff_marks_head_in_range_and_merge_base_including_when_base_is_unloaded() {
        let commits = sample_commits();
        let d = commits[0].oid.as_str();
        let c = commits[1].oid.as_str();
        let b = commits[2].oid.as_str();
        let a = commits[3].oid.as_str();

        // Merge base (`b`) is loaded -> `d` is Head, `c` is InRange, `b` is Base, `a` is Idle.
        let range = ActiveRange::resolve(
            &CommitSelection::None,
            Some((b, d)),
            &commits,
            None,
            HistoryTail::Complete,
        );
        assert_eq!(
            row_role(0, d, &CommitSelection::None, range),
            CommitRowRole::BranchHead
        );
        assert_eq!(
            row_role(1, c, &CommitSelection::None, range),
            CommitRowRole::InRange
        );
        assert_eq!(
            row_role(2, b, &CommitSelection::None, range),
            CommitRowRole::Base
        );
        assert_eq!(
            row_role(3, a, &CommitSelection::None, range),
            CommitRowRole::Idle
        );

        // Merge base not yet loaded (`HasMore`) -> `d` is Head and all loaded rows below stay InRange.
        let open_range = ActiveRange::resolve(
            &CommitSelection::None,
            Some(("0000000000000000000000000000000000000000", d)),
            &commits,
            None,
            HistoryTail::HasMore,
        );
        assert_eq!(
            row_role(0, d, &CommitSelection::None, open_range),
            CommitRowRole::BranchHead
        );
        assert_eq!(
            row_role(1, c, &CommitSelection::None, open_range),
            CommitRowRole::InRange
        );
        assert_eq!(
            row_role(3, a, &CommitSelection::None, open_range),
            CommitRowRole::InRange
        );
        assert!(open_range.expect("open range").has_active_down(
            3,
            commits.len(),
            HistoryTail::HasMore
        ));
    }

    #[test]
    fn single_ctrl_and_shift_click_selection_transitions() {
        let commits = sample_commits();
        let d = &commits[0].oid;
        let c = &commits[1].oid;
        let b = &commits[2].oid;
        let a = &commits[3].oid;

        // Plain click selects one commit and diffs against its parent.
        let one = CommitSelection::None.select(d, CommitClick::Single, &commits, None);
        assert_eq!(one, CommitSelection::One { oid: d.clone() });
        assert_eq!(
            one.diff_pair(&commits, None),
            Some((c.as_str(), d.as_str()))
        );

        // Another plain click switches straight to that single commit (not a pair).
        let switched = one.clone().select(b, CommitClick::Single, &commits, None);
        assert_eq!(switched, CommitSelection::One { oid: b.clone() });
        assert_eq!(
            switched.diff_pair(&commits, None),
            Some((a.as_str(), b.as_str()))
        );

        // Ctrl/Cmd+click on a second commit creates an older->newer pair.
        let pair = one.select(b, CommitClick::ToggleCompare, &commits, None);
        assert_eq!(
            pair,
            CommitSelection::Pair {
                anchor_oid: d.clone(),
                base_oid: b.clone(),
                review_oid: d.clone(),
            }
        );

        // Shift+click extends from the anchor commit (`d`) to `a`.
        let extended = pair
            .clone()
            .select(a, CommitClick::RangeCompare, &commits, None);
        assert_eq!(
            extended,
            CommitSelection::Pair {
                anchor_oid: d.clone(),
                base_oid: a.clone(),
                review_oid: d.clone(),
            }
        );

        // Swap reverses base and review while keeping anchor.
        let swapped = pair.clone().swap();
        assert_eq!(
            swapped,
            CommitSelection::Pair {
                anchor_oid: d.clone(),
                base_oid: d.clone(),
                review_oid: b.clone(),
            }
        );

        // Ctrl/Cmd+click on one endpoint of a pair leaves the other selected.
        assert_eq!(
            pair.clone()
                .select(b, CommitClick::ToggleCompare, &commits, None),
            CommitSelection::One { oid: d.clone() }
        );
        assert_eq!(
            pair.clone()
                .select(d, CommitClick::ToggleCompare, &commits, None),
            CommitSelection::One { oid: b.clone() }
        );

        // Plain click from a pair returns to inspecting that single commit only.
        assert_eq!(
            pair.select(c, CommitClick::Single, &commits, None),
            CommitSelection::One { oid: c.clone() }
        );

        // Ctrl/Cmd+click on the sole selected commit clears back to branch diff.
        assert_eq!(
            CommitSelection::One { oid: a.clone() }.select(
                a,
                CommitClick::ToggleCompare,
                &commits,
                None
            ),
            CommitSelection::None
        );

        // Root commit diffs against Git's empty tree.
        assert_eq!(
            CommitSelection::One { oid: a.clone() }.diff_pair(&commits, None),
            Some((EMPTY_TREE_SHA1, a.as_str()))
        );
    }

    #[test]
    fn very_long_history_virtualizes_rows_so_only_visible_commits_paint() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let mut commits = Vec::with_capacity(20_000);
        let mut index_by_oid = HashMap::with_capacity(20_000);
        for i in 0..20_000usize {
            let oid = format!("{i:040x}");
            let short_oid = oid[..7].to_owned();
            index_by_oid.insert(oid.clone(), i);
            commits.push(CommitSummary {
                oid,
                short_oid,
                subject: format!("Commit number {i}"),
                author: "Author".to_owned(),
                time_secs: 1_797_107_158 - i64::try_from(i).unwrap_or(0) * 60,
                parents: Vec::new(),
                branches: Vec::new(),
            });
        }
        let branches = vec!["main".to_owned()];
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &[],
            current_branch: "main",
            base_branch: "main",
            checked_out: Some("main"),
            commits: &commits,
            commit_index: Some(&index_by_oid),
            branch_diff_range: None,
            tail: HistoryTail::HasMore,
            selection: &selection,
            changes: &[],
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: None,
            split_ratio: 0.5,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        let painted_commit_titles = output
            .shapes
            .iter()
            .filter(|clipped| {
                matches!(
                    &clipped.shape,
                    egui::Shape::Text(text) if text.galley.text().starts_with("Commit number ")
                )
            })
            .count();
        output.drop_without_applying_deltas();
        assert!(
            (1..=40).contains(&painted_commit_titles),
            "expected virtualized viewport to paint only visible rows, painted {painted_commit_titles}"
        );
    }

    #[test]
    fn format_commit_date_handles_epoch_leap_years_and_recent_dates() {
        assert_eq!(format_commit_date(0), "1970-01-01");
        assert_eq!(format_commit_date(1_709_164_800), "2024-02-29");
        assert_eq!(format_commit_date(1_709_251_200), "2024-03-01");
        assert_eq!(format_commit_date(1_797_107_158), "2026-12-12");
    }

    #[test]
    fn split_defaults_to_half_and_dragging_divider_emits_updated_ratio() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::None;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0));

        let [upper, divider, lower] = split_rects(screen, 0.5);
        assert!((upper.height() - lower.height()).abs() < 0.01);

        let mut ratio = 0.5_f32;
        let grab = divider.center();
        let target = egui::pos2(grab.x, 420.0);

        for events in [
            vec![egui::Event::PointerMoved(grab)],
            vec![
                egui::Event::PointerMoved(grab),
                egui::Event::PointerButton {
                    pos: grab,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(target)],
            vec![
                egui::Event::PointerMoved(target),
                egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        ] {
            let props = CommitsProps {
                branches: &branches,
                remote_tips: &[],
                current_branch: "feature/commits",
                base_branch: "main",
                checked_out: Some("feature/commits"),
                commits: &commits,
                commit_index: None,
                branch_diff_range: Some((commits[2].oid.as_str(), commits[0].oid.as_str())),
                tail: HistoryTail::Complete,
                selection: &selection,
                changes: &changes,
                marks: crate::ui::marks::View::default(),
                hunks: None,
                selected_path: None,
                split_ratio: ratio,
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if let Some(CommitsEvent::SplitRatio(next)) = super::show(ui, &props) {
                        ratio = next;
                    }
                },
            );
            output.drop_without_applying_deltas();
        }
        assert!(
            ratio > 0.65,
            "expected divider drag to grow upper pane, got {ratio}"
        );
    }

    #[test]
    fn commit_rows_fit_within_narrow_widths_in_dark_and_light_modes() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::Pair {
            anchor_oid: commits[0].oid.clone(),
            base_oid: commits[2].oid.clone(),
            review_oid: commits[0].oid.clone(),
        };
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &[],
            current_branch: "feature/commits",
            base_branch: "main",
            checked_out: Some("feature/commits"),
            commits: &commits,
            commit_index: None,
            branch_diff_range: Some((commits[2].oid.as_str(), commits[0].oid.as_str())),
            tail: HistoryTail::HasMore,
            selection: &selection,
            changes: &changes,
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: Some("src/ui/sidebar.rs"),
            split_ratio: 0.5,
        };

        for dark in [true, false] {
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            for width in [180.0_f32, 240.0, 320.0] {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0));
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        let _ = super::show(ui, &props);
                    },
                );
                for clipped in &output.shapes {
                    if let egui::Shape::Text(text) = &clipped.shape {
                        assert_eq!(
                            text.galley.rows.len(),
                            1,
                            "commit UI line wrapped at width {width}: {}",
                            text.galley.text()
                        );
                        let rect = text.galley.rect.translate(text.pos.to_vec2());
                        assert!(
                            rect.right() <= screen.right() + 1.0,
                            "commit UI painted past right edge at width {width}: {} > {} ({})",
                            rect.right(),
                            screen.right(),
                            text.galley.text()
                        );
                    }
                }
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn clicking_a_commit_row_reports_plain_ctrl_and_shift_modifiers() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &[],
            current_branch: "feature/commits",
            base_branch: "main",
            checked_out: Some("feature/commits"),
            commits: &commits,
            commit_index: None,
            branch_diff_range: Some((commits[2].oid.as_str(), commits[0].oid.as_str())),
            tail: HistoryTail::Complete,
            selection: &selection,
            changes: &changes,
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: None,
            split_ratio: 0.5,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0));
        let mut target_pos = None;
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
                && text.galley.text().contains("ccccccc")
            {
                target_pos = Some(text.galley.rect.translate(text.pos.to_vec2()).center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = target_pos.expect("second commit sha should be painted");

        for (modifiers, expected_click) in [
            (egui::Modifiers::NONE, CommitClick::Single),
            (egui::Modifiers::CTRL, CommitClick::ToggleCompare),
            (egui::Modifiers::SHIFT, CommitClick::RangeCompare),
        ] {
            let mut clicked = None;
            for pressed in [true, false] {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![
                            egui::Event::ModifiersChanged(modifiers),
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| {
                        if let Some(event) = super::show(ui, &props) {
                            clicked = Some(event);
                        }
                    },
                );
                output.drop_without_applying_deltas();
            }
            assert_eq!(
                clicked,
                Some(CommitsEvent::ClickCommit {
                    oid: commits[1].oid.clone(),
                    click: expected_click,
                })
            );
        }
    }

    #[test]
    fn loaded_history_draws_a_merge_stub_in_two_lanes() {
        let commits = sample_commits();
        let graph = super::super::commit_graph::layout(&commits);
        assert_eq!(
            graph.width, 2,
            "the unloaded second parent is a stub, not a third lane"
        );
        let merge = &graph.rows[2];
        assert!(merge.is_merge, "the merge commit is marked as a merge");
        assert!(
            merge.edges.iter().any(|edge| edge.stops),
            "the unloaded parent ends inside the row"
        );
        assert!(!merge.overlaid, "the merge still gets its own dot");
    }

    #[test]
    fn merge_row_paints_a_curve_off_the_main_lane() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &[],
            current_branch: "feature/commits",
            base_branch: "main",
            checked_out: Some("feature/commits"),
            commits: &commits,
            commit_index: None,
            branch_diff_range: None,
            tail: HistoryTail::Complete,
            selection: &selection,
            changes: &changes,
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: None,
            split_ratio: 0.5,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 600.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|clipped| path_leaves_its_lane(&clipped.shape)),
            "the unloaded merge parent should paint a curve"
        );
        output.drop_without_applying_deltas();
    }

    fn path_leaves_its_lane(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Vec(children) => children.iter().any(path_leaves_its_lane),
            egui::Shape::Path(path) => path
                .points
                .windows(2)
                .any(|pair| (pair[0].x - pair[1].x).abs() > 2.0),
            _ => false,
        }
    }

    #[test]
    fn overlaid_commit_does_not_color_the_live_rail() {
        let overlaid = super::super::commit_graph::GraphRow {
            lane: 2,
            is_merge: false,
            line_above: vec![true, true, true],
            line_below: vec![true, true, true],
            stroke_below: vec![true, true, true],
            edges: Vec::new(),
            hidden_parents: 1,
            overlaid: true,
        };
        assert_eq!(
            super::column_tone(&overlaid, 2, super::RailTone::Active),
            super::RailTone::Muted
        );
        let placed = super::super::commit_graph::GraphRow {
            overlaid: false,
            ..overlaid
        };
        assert_eq!(
            super::column_tone(&placed, 2, super::RailTone::Active),
            super::RailTone::Active
        );
        assert_eq!(
            super::column_tone(&placed, 0, super::RailTone::Active),
            super::RailTone::Muted
        );
    }

    #[test]
    fn git_progress_counts_hunks_across_files() {
        let mut changes = crate::ui::fixtures::changes();
        changes.truncate(2);
        changes[0].hunk_count = 30;
        changes[1].hunk_count = 2;
        let start = super::Progress::git(&changes, None, None);
        assert_eq!((start.current, start.total), (0, 32));
        let second = super::Progress::git(&changes, Some(&changes[1].path), Some((1, 2)));
        assert_eq!((second.current, second.total), (31, 32));
    }

    #[test]
    fn changed_files_heading_shows_the_listed_line_totals() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &[],
            current_branch: "feature/commits",
            base_branch: "main",
            checked_out: Some("feature/commits"),
            commits: &commits,
            commit_index: None,
            branch_diff_range: None,
            tail: HistoryTail::Complete,
            selection: &selection,
            changes: &changes,
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: None,
            split_ratio: 0.45,
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 720.0));
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        let heading = painted_text(&output)
            .into_iter()
            .find(|text| text.contains("Changed files"))
            .expect("changed-files heading should be painted");
        assert!(
            heading.contains("Changed files (8)"),
            "file count: {heading}"
        );
        assert!(heading.contains("+1500"), "added lines: {heading}");
        assert!(heading.contains("\u{2212}1166"), "removed lines: {heading}");
        output.drop_without_applying_deltas();
    }

    #[test]
    fn narrow_heading_ellipsizes_the_label_and_keeps_the_totals() {
        let changes = crate::ui::fixtures::changes();
        let width = 100.0;
        let (text, galley_width) = paint_heading(&changes, width);
        assert!(
            text.contains('\u{2026}'),
            "the label should ellipsize before the totals: {text}"
        );
        assert!(text.contains("+1500"), "{text}");
        assert!(text.contains("\u{2212}1166"), "{text}");
        assert!(
            galley_width <= width + 0.5,
            "heading galley {galley_width} is wider than the {width}px pane"
        );
    }

    #[test]
    fn heading_omits_a_zero_total_when_no_file_counted_lines() {
        let (empty_label, empty_mark) = super::changes_heading(&[]);
        assert_eq!(empty_label, "Changed files (0)");
        assert_eq!(empty_mark, None);

        let renamed = vec![changed_file(
            "src/ui/tab_bar.rs",
            crate::git::FileStat::Renamed,
        )];
        let (rename_label, rename_mark) = super::changes_heading(&renamed);
        assert_eq!(rename_label, "Changed files (1)");
        assert_eq!(rename_mark, None);

        let zero = vec![changed_file(
            "src/lib.rs",
            crate::git::FileStat::Lines {
                added: 0,
                removed: 0,
            },
        )];
        let (_, zero_mark) = super::changes_heading(&zero);
        assert_eq!(
            zero_mark,
            Some(crate::git::FileListMark::Counts {
                added: "+0".to_owned(),
                removed: "\u{2212}0".to_owned(),
            })
        );
    }

    fn changed_file(path: &str, stat: crate::git::FileStat) -> crate::git::ChangedFile {
        crate::git::ChangedFile {
            hunk_count: 0,
            status: "M".to_owned(),
            path: path.to_owned(),
            old_path: None,
            stat,
        }
    }

    #[test]
    fn binary_only_heading_uses_the_binary_marker() {
        let changes = vec![crate::git::ChangedFile {
            hunk_count: 0,
            status: "M".to_owned(),
            path: "assets/icon.png".to_owned(),
            old_path: None,
            stat: crate::git::FileStat::Binary,
        }];
        let (text, _) = paint_heading(&changes, 320.0);
        assert!(text.contains("Changed files (1)"), "{text}");
        assert!(text.contains("binary"), "{text}");
        assert!(!text.contains('+'), "{text}");
    }

    fn paint_heading(changes: &[crate::git::ChangedFile], width: f32) -> (String, f32) {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 40.0));
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 24.0));
        let mut found = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let font = egui::TextStyle::Small.resolve(ui.style());
                super::paint_changes_heading(ui, rect, changes, &font);
            },
        );
        for clipped in &output.shapes {
            if let Some((text, galley_width)) = heading_shape(&clipped.shape) {
                found = Some((text, galley_width));
            }
        }
        output.drop_without_applying_deltas();
        found.expect("changed-files heading should be painted")
    }

    fn heading_shape(shape: &egui::Shape) -> Option<(String, f32)> {
        match shape {
            egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.galley.size().x)),
            egui::Shape::Vec(children) => children.iter().find_map(heading_shape),
            _ => None,
        }
    }

    fn painted_text(output: &egui::FullOutput) -> Vec<String> {
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        texts
    }

    fn collect_text(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
            egui::Shape::Vec(children) => {
                for child in children {
                    collect_text(child, texts);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn a_commit_branch_label_keeps_its_host_icon_against_the_name() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = vec![CommitSummary {
            oid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            short_oid: "aaaaaaa".to_owned(),
            subject: "Record the remote".to_owned(),
            author: "Ada".to_owned(),
            time_secs: 1_797_107_158,
            parents: Vec::new(),
            branches: vec!["feature".to_owned(), "origin/main".to_owned()],
        }];
        let branches = vec![
            "feature".to_owned(),
            "origin/main".to_owned(),
            "upstream/topic".to_owned(),
        ];
        let tips = vec![
            crate::git::RemoteTip {
                name: "origin/main".to_owned(),
                host: "github.com".to_owned(),
            },
            crate::git::RemoteTip {
                name: "upstream/topic".to_owned(),
                host: "gitlab.com".to_owned(),
            },
        ];
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            remote_tips: &tips,
            current_branch: "feature",
            base_branch: "feature",
            checked_out: Some("feature"),
            commits: &commits,
            commit_index: None,
            branch_diff_range: None,
            tail: HistoryTail::Complete,
            selection: &selection,
            changes: &[],
            marks: crate::ui::marks::View::default(),
            hunks: None,
            selected_path: None,
            split_ratio: 0.62,
        };
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(420.0, 360.0),
                )),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        let mut rects = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                rects.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                ));
            }
        }
        output.drop_without_applying_deltas();
        let name = rects
            .iter()
            .find(|(text, _)| text == "origin/main")
            .map(|(_, rect)| *rect)
            .expect("commit label paints the remote branch");
        let (github, _) = crate::ui::kit::phosphor_icon("github-logo").expect("github icon");
        let icon = rects
            .iter()
            .find(|(text, rect)| {
                text == &github.to_string() && (rect.center().y - name.center().y).abs() < 6.0
            })
            .map(|(_, rect)| *rect)
            .expect("GitHub icon sits on the commit label");
        assert!(name.left() > icon.left());
        assert!(
            (name.left() - icon.right()).abs() < 8.0,
            "branch text stays left, against the icon: name {name:?} icon {icon:?}"
        );
        assert!(
            rects.iter().any(|(text, _)| text == "feature"),
            "a local branch label has no host icon and still paints"
        );
    }

    #[test]
    fn a_narrow_commit_label_skips_a_host_icon_that_has_no_room_for_a_name() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commit = CommitSummary {
            oid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            short_oid: "aaaaaaa".to_owned(),
            subject: "Narrow".to_owned(),
            author: "Ada".to_owned(),
            time_secs: 1_797_107_158,
            parents: Vec::new(),
            branches: vec!["origin/main".to_owned(), "zz".to_owned()],
        };
        let tips = vec![crate::git::RemoteTip {
            name: "origin/main".to_owned(),
            host: "github.com".to_owned(),
        }];
        let (github, _) = crate::ui::kit::phosphor_icon("github-logo").expect("github icon");
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 80.0),
                )),
                ..Default::default()
            },
            |ui| {
                let metrics = super::CommitRowMetrics::new(ui);
                let sha_w = text_width(ui, &commit.short_oid, &metrics.mono_font);
                let icon_font = crate::ui::branch_mark::branch_icon(
                    crate::ui::branch_mark::BranchMark::GitHub,
                    metrics.badge_font.size,
                )
                .expect("github icon")
                .1;
                let icon_w = text_width(ui, &github.to_string(), &icon_font) + 3.0;
                let ellipsis_w = text_width(ui, "\u{2026}", &metrics.badge_font);
                let remaining = 10.0 + icon_w + ellipsis_w - 0.5;
                assert!(
                    remaining >= 28.0,
                    "the 28px floor must still enter the loop, got {remaining}"
                );
                let painter = ui.painter();
                super::paint_meta_line(
                    ui,
                    painter,
                    egui::Pos2::ZERO,
                    sha_w + 6.0 + remaining,
                    &commit,
                    &metrics,
                    &tips,
                );
            },
        );
        let texts = painted_text(&output);
        output.drop_without_applying_deltas();
        assert!(
            !texts.iter().any(|text| text == &github.to_string()),
            "a host icon is not painted when the branch name does not fit: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "zz"),
            "a later local label that fits is still painted: {texts:?}"
        );
    }

    fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
        ui.ctx().fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
        })
    }
}
