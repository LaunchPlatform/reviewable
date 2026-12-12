//! Git commits sidebar view: branch switcher, commit history, and two-commit diff picker.

use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::git::short_oid;

/// Active commit selection in the Commits sidebar tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum CommitSelection {
    /// Comparing the Review and Base branches.
    #[default]
    None,
    /// One commit selected. When it has a parent, the diff shows `parent..oid`.
    One { oid: String },
    /// Two commits selected; the diff compares `base_oid..review_oid`.
    Pair {
        base_oid: String,
        review_oid: String,
    },
}

impl CommitSelection {
    /// Update the selection after clicking `oid` in `commits` (ordered newest first).
    pub(in crate::ui) fn toggle(self, oid: &str, commits: &[CommitSummary]) -> Self {
        match self {
            Self::None => Self::One {
                oid: oid.to_owned(),
            },
            Self::One { oid: first } => {
                if first == oid {
                    Self::None
                } else {
                    let (base_oid, review_oid) = order_older_to_newer(&first, oid, commits);
                    Self::Pair {
                        base_oid,
                        review_oid,
                    }
                }
            }
            Self::Pair {
                base_oid,
                review_oid,
            } => {
                if base_oid == oid {
                    Self::One { oid: review_oid }
                } else if review_oid == oid {
                    Self::One { oid: base_oid }
                } else {
                    Self::One {
                        oid: oid.to_owned(),
                    }
                }
            }
        }
    }

    /// Swap the base and review sides of a selected commit pair.
    pub(in crate::ui) fn swap(self) -> Self {
        match self {
            Self::Pair {
                base_oid,
                review_oid,
            } => Self::Pair {
                base_oid: review_oid,
                review_oid: base_oid,
            },
            other => other,
        }
    }

    pub(in crate::ui) fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Commit endpoints `(base_oid, review_oid)` to diff, if this selection can be diffed.
    pub(in crate::ui) fn diff_pair<'a>(
        &'a self,
        commits: &'a [CommitSummary],
    ) -> Option<(&'a str, &'a str)> {
        match self {
            Self::None => None,
            Self::One { oid } => commits
                .iter()
                .find(|commit| commit.oid == *oid)
                .and_then(|commit| commit.parents.first())
                .map(|parent| (parent.as_str(), oid.as_str())),
            Self::Pair {
                base_oid,
                review_oid,
            } => Some((base_oid.as_str(), review_oid.as_str())),
        }
    }
}

fn order_older_to_newer(first: &str, second: &str, commits: &[CommitSummary]) -> (String, String) {
    let first_idx = commits.iter().position(|commit| commit.oid == first);
    let second_idx = commits.iter().position(|commit| commit.oid == second);
    match (first_idx, second_idx) {
        // Commits are newest-first, so a larger index is older (the diff base).
        (Some(a), Some(b)) if a < b => (second.to_owned(), first.to_owned()),
        _ => (first.to_owned(), second.to_owned()),
    }
}

pub(in crate::ui) struct CommitsProps<'a> {
    pub branches: &'a [String],
    pub current_branch: &'a str,
    pub checked_out: Option<&'a str>,
    pub commits: &'a [CommitSummary],
    pub has_more: bool,
    pub selection: &'a CommitSelection,
    pub changes: &'a [ChangedFile],
    pub selected_path: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CommitsEvent {
    SelectBranch(String),
    ClickCommit(String),
    SwapSelection,
    ClearSelection,
    LoadMore,
    Change { path: String, command: bool },
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &CommitsProps<'_>) -> Option<CommitsEvent> {
    let mut event = None;
    show_branch_picker(ui, props, &mut event);
    ui.add_space(4.0);
    show_selection_bar(ui, props, &mut event);
    ui.add_space(4.0);

    let show_inline_changes = props.selection.diff_pair(props.commits).is_some();
    if show_inline_changes {
        let remaining = ui.available_height().max(0.0);
        let changes_h = (remaining * 0.36)
            .clamp(88.0, 220.0)
            .min((remaining - 90.0).max(0.0));
        let commits_h = (remaining - changes_h - 32.0).max(60.0);
        egui::ScrollArea::vertical()
            .id_salt("sidebar-commits")
            .max_height(commits_h)
            .auto_shrink([false, false])
            .show(ui, |ui| show_commit_list(ui, props, &mut event));
        ui.separator();
        ui.label(
            egui::RichText::new(format!("Changed files ({})", props.changes.len()))
                .small()
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("sidebar-commit-changes")
            .max_height(changes_h.max(40.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if props.changes.is_empty() {
                    ui.label(
                        egui::RichText::new("No changed files between these commits.")
                            .small()
                            .weak(),
                    );
                } else if let Some((path, command)) = super::sidebar::show_change_rows(
                    ui,
                    "commit-change",
                    props.changes,
                    props.selected_path,
                ) {
                    event = Some(CommitsEvent::Change { path, command });
                }
            });
    } else {
        egui::ScrollArea::vertical()
            .id_salt("sidebar-commits")
            .auto_shrink([false, false])
            .show(ui, |ui| show_commit_list(ui, props, &mut event));
    }

    event
}

fn show_branch_picker(
    ui: &mut egui::Ui,
    props: &CommitsProps<'_>,
    event: &mut Option<CommitsEvent>,
) {
    let mut selected = props.current_branch.to_owned();
    ui.horizontal(|ui| {
        if let Some((glyph, mut font)) = super::kit::phosphor_icon("git-branch") {
            font.size = 14.0;
            ui.label(egui::RichText::new(glyph.to_string()).font(font).weak())
                .on_hover_text("Current branch");
        }
        let width = (ui.available_width() - 4.0).max(80.0);
        egui::ComboBox::from_id_salt("commits-branch")
            .selected_text(selected.as_str())
            .width(width)
            .show_ui(ui, |ui| {
                for branch in props.branches {
                    let label = if props.checked_out == Some(branch.as_str()) {
                        format!("{branch} (HEAD)")
                    } else {
                        branch.clone()
                    };
                    ui.selectable_value(&mut selected, branch.clone(), label);
                }
            });
    });
    if selected != props.current_branch {
        *event = Some(CommitsEvent::SelectBranch(selected));
    }
}

fn show_selection_bar(
    ui: &mut egui::Ui,
    props: &CommitsProps<'_>,
    event: &mut Option<CommitsEvent>,
) {
    match props.selection {
        CommitSelection::None => {
            ui.label(
                egui::RichText::new("Click two commits to compare")
                    .small()
                    .weak(),
            )
            .on_hover_text(
                "Click a commit to inspect it, then click a second commit to diff them.",
            );
        }
        CommitSelection::One { oid } => {
            let has_parent = props.selection.diff_pair(props.commits).is_some();
            selection_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(short_oid(oid)).monospace().strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if compact_icon_button(ui, "x", "Clear commit selection").clicked() {
                            *event = Some(CommitsEvent::ClearSelection);
                        }
                    });
                });
                let hint = if has_parent {
                    "Commit vs parent · click 2nd commit to compare"
                } else {
                    "Root commit · click 2nd commit to compare"
                };
                ui.label(egui::RichText::new(hint).small().weak());
            });
        }
        CommitSelection::Pair {
            base_oid,
            review_oid,
        } => {
            selection_frame(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}..{}",
                            short_oid(base_oid),
                            short_oid(review_oid)
                        ))
                        .monospace()
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if compact_icon_button(ui, "x", "Return to branch diff").clicked() {
                            *event = Some(CommitsEvent::ClearSelection);
                        }
                        if compact_icon_button(
                            ui,
                            "arrows-left-right",
                            "Swap base and review commits",
                        )
                        .clicked()
                        {
                            *event = Some(CommitsEvent::SwapSelection);
                        }
                    });
                });
                let count = props.changes.len();
                let noun = if count == 1 { "file" } else { "files" };
                ui.label(
                    egui::RichText::new(format!("{count} changed {noun}"))
                        .small()
                        .weak(),
                );
            });
        }
    }
}

fn selection_frame(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let fill = if ui.visuals().dark_mode {
        egui::Color32::from_rgba_unmultiplied(70, 110, 165, 38)
    } else {
        egui::Color32::from_rgba_unmultiplied(35, 100, 200, 24)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(0.0));
            body(ui);
        });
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommitRowRole {
    Idle,
    InRange,
    Single,
    Base,
    Review,
}

impl CommitRowRole {
    fn badge(self) -> Option<&'static str> {
        match self {
            Self::Base => Some("Base"),
            Self::Review => Some("Review"),
            Self::Single => Some("1st"),
            Self::Idle | Self::InRange => None,
        }
    }

    fn is_endpoint(self) -> bool {
        matches!(self, Self::Base | Self::Review | Self::Single)
    }
}

#[derive(Clone, Copy)]
struct RailLinks {
    up: RailLink,
    down: RailLink,
}

#[derive(Clone, Copy)]
enum RailLink {
    None,
    Muted,
    Active,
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

fn range_bounds(selection: &CommitSelection, commits: &[CommitSummary]) -> Option<(usize, usize)> {
    let CommitSelection::Pair {
        base_oid,
        review_oid,
    } = selection
    else {
        return None;
    };
    let a = commits.iter().position(|commit| commit.oid == *base_oid)?;
    let b = commits
        .iter()
        .position(|commit| commit.oid == *review_oid)?;
    Some((a.min(b), a.max(b)))
}

fn row_role(
    index: usize,
    oid: &str,
    selection: &CommitSelection,
    bounds: Option<(usize, usize)>,
) -> CommitRowRole {
    match selection {
        CommitSelection::One { oid: picked } if picked == oid => CommitRowRole::Single,
        CommitSelection::Pair { base_oid, .. } if base_oid == oid => CommitRowRole::Base,
        CommitSelection::Pair { review_oid, .. } if review_oid == oid => CommitRowRole::Review,
        CommitSelection::Pair { .. } => match bounds {
            Some((lo, hi)) if lo < index && index < hi => CommitRowRole::InRange,
            _ => CommitRowRole::Idle,
        },
        CommitSelection::None | CommitSelection::One { .. } => CommitRowRole::Idle,
    }
}

fn rail_links(index: usize, total: usize, bounds: Option<(usize, usize)>) -> RailLinks {
    let up = if index == 0 {
        RailLink::None
    } else if bounds.is_some_and(|(lo, hi)| index > lo && index <= hi) {
        RailLink::Active
    } else {
        RailLink::Muted
    };
    let down = if index + 1 >= total {
        RailLink::None
    } else if bounds.is_some_and(|(lo, hi)| index >= lo && index < hi) {
        RailLink::Active
    } else {
        RailLink::Muted
    };
    RailLinks { up, down }
}

fn show_commit_list(ui: &mut egui::Ui, props: &CommitsProps<'_>, event: &mut Option<CommitsEvent>) {
    if props.commits.is_empty() {
        ui.label("No commits on this branch.");
        return;
    }
    let row_width = ui.available_width().max(0.0);
    let metrics = CommitRowMetrics::new(ui);
    let bounds = range_bounds(props.selection, props.commits);
    let total = props.commits.len();
    for (index, commit) in props.commits.iter().enumerate() {
        let role = row_role(index, &commit.oid, props.selection, bounds);
        let links = rail_links(index, total, bounds);
        let response = show_commit_row(ui, index, commit, role, links, row_width, &metrics)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(commit_tooltip(commit, props.selection));
        if response.clicked() {
            *event = Some(CommitsEvent::ClickCommit(commit.oid.clone()));
        }
    }
    if props.has_more {
        ui.add_space(4.0);
        if ui
            .button("Load more commits")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *event = Some(CommitsEvent::LoadMore);
        }
    }
}

fn commit_tooltip(commit: &CommitSummary, selection: &CommitSelection) -> String {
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
    let hint = match selection {
        CommitSelection::None => "Click to inspect commit or start a two-commit diff".to_owned(),
        CommitSelection::One { oid } if oid == &commit.oid => "Click to clear selection".to_owned(),
        CommitSelection::One { oid } => {
            format!("Click to diff against {}", short_oid(oid))
        }
        CommitSelection::Pair {
            base_oid,
            review_oid,
        } if base_oid == &commit.oid || review_oid == &commit.oid => {
            "Click to unselect this commit".to_owned()
        }
        CommitSelection::Pair { .. } => "Click to start a new commit comparison".to_owned(),
    };
    lines.push(hint);
    lines.join("\n")
}

fn show_commit_row(
    ui: &mut egui::Ui,
    index: usize,
    commit: &CommitSummary,
    role: CommitRowRole,
    links: RailLinks,
    row_width: f32,
    metrics: &CommitRowMetrics,
) -> egui::Response {
    let width = row_width.min(ui.available_width()).max(0.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, metrics.row_h));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("commit", index, commit.oid.as_str())),
        egui::Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }

    paint_row_bg(ui, rect, &response, role);
    let dot_y = rect.top() + 4.0 + metrics.title_h * 0.5;
    paint_rail(ui, rect, dot_y, role, links, commit.parents.len());

    let clip = rect.intersect(ui.clip_rect());
    let painter = ui.painter_at(clip);
    let text_left = rect.left() + 20.0;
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
        metrics,
    );
    paint_meta_line(
        ui,
        &painter,
        egui::pos2(text_left, rect.top() + 4.0 + metrics.title_h + 2.0),
        text_budget,
        commit,
        metrics,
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

fn paint_rail(
    ui: &egui::Ui,
    rect: egui::Rect,
    dot_y: f32,
    role: CommitRowRole,
    links: RailLinks,
    parent_count: usize,
) {
    let rail_x = rect.left() + 10.0;
    let muted = ui.visuals().weak_text_color().gamma_multiply(0.5);
    let active = range_accent_color(ui);
    let painter = ui.painter();
    match links.up {
        RailLink::None => {}
        RailLink::Muted => {
            painter.line_segment(
                [egui::pos2(rail_x, rect.top()), egui::pos2(rail_x, dot_y)],
                egui::Stroke::new(1.5, muted),
            );
        }
        RailLink::Active => {
            painter.line_segment(
                [egui::pos2(rail_x, rect.top()), egui::pos2(rail_x, dot_y)],
                egui::Stroke::new(2.0, active),
            );
        }
    }
    match links.down {
        RailLink::None => {}
        RailLink::Muted => {
            painter.line_segment(
                [egui::pos2(rail_x, dot_y), egui::pos2(rail_x, rect.bottom())],
                egui::Stroke::new(1.5, muted),
            );
        }
        RailLink::Active => {
            painter.line_segment(
                [egui::pos2(rail_x, dot_y), egui::pos2(rail_x, rect.bottom())],
                egui::Stroke::new(2.0, active),
            );
        }
    }
    let center = egui::pos2(rail_x, dot_y);
    match role {
        CommitRowRole::Base => {
            painter.circle_filled(center, 4.0, base_badge_color(ui));
        }
        CommitRowRole::Review | CommitRowRole::Single => {
            painter.circle_filled(center, 4.0, review_badge_color(ui));
        }
        CommitRowRole::InRange => {
            painter.circle_filled(center, 3.0, active);
        }
        CommitRowRole::Idle if parent_count > 1 => {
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
            CommitRowRole::Review | CommitRowRole::Single => review_badge_color(ui),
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
        let branch_text =
            truncate_single_line(ui, branch, &metrics.badge_font, (remaining - 10.0).max(0.0));
        let galley = ui.ctx().fonts_mut(|fonts| {
            fonts.layout_no_wrap(branch_text, metrics.badge_font.clone(), branch_pill_fg(ui))
        });
        let pill_w = galley.size().x + 8.0;
        if pill_w > remaining {
            break;
        }
        let pill_h = (metrics.meta_h - 1.0).max(galley.size().y + 1.0);
        let pill = egui::Rect::from_min_size(
            egui::pos2(x, origin.y + (metrics.meta_h - pill_h) * 0.5),
            egui::vec2(pill_w, pill_h),
        );
        painter.rect_filled(pill, 3.0, branch_pill_bg(ui));
        painter.galley(
            egui::pos2(pill.left() + 4.0, pill.center().y - galley.size().y * 0.5),
            galley,
            branch_pill_fg(ui),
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

fn truncate_single_line(ui: &egui::Ui, text: &str, font: &egui::FontId, max_width: f32) -> String {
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
    use super::CommitSelection;
    use super::CommitsEvent;
    use super::CommitsProps;
    use super::format_commit_date;
    use crate::git::CommitSummary;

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
    fn toggle_selects_orders_unselects_and_restarts_commit_pairs() {
        let commits = sample_commits();
        let d = &commits[0].oid;
        let c = &commits[1].oid;
        let b = &commits[2].oid;
        let a = &commits[3].oid;

        // First click picks one commit and diffs against its parent.
        let one = CommitSelection::None.toggle(d, &commits);
        assert_eq!(one, CommitSelection::One { oid: d.clone() });
        assert_eq!(one.diff_pair(&commits), Some((c.as_str(), d.as_str())));

        // Clicking an older commit second orders older -> newer (base = b, review = d).
        let pair = one.toggle(b, &commits);
        assert_eq!(
            pair,
            CommitSelection::Pair {
                base_oid: b.clone(),
                review_oid: d.clone(),
            }
        );

        // Clicking older first, then newer second produces the exact same older -> newer order.
        let same_pair = CommitSelection::None
            .toggle(b, &commits)
            .toggle(d, &commits);
        assert_eq!(same_pair, pair);

        // Swap reverses base and review.
        let swapped = pair.clone().swap();
        assert_eq!(
            swapped,
            CommitSelection::Pair {
                base_oid: d.clone(),
                review_oid: b.clone(),
            }
        );

        // Clicking one endpoint of a pair keeps the other endpoint selected.
        assert_eq!(
            pair.clone().toggle(b, &commits),
            CommitSelection::One { oid: d.clone() }
        );
        assert_eq!(
            pair.clone().toggle(d, &commits),
            CommitSelection::One { oid: b.clone() }
        );

        // Clicking a third commit starts a fresh single selection.
        assert_eq!(
            pair.toggle(c, &commits),
            CommitSelection::One { oid: c.clone() }
        );

        // Clicking the only selected commit clears back to branch diff.
        assert_eq!(
            CommitSelection::One { oid: a.clone() }.toggle(a, &commits),
            CommitSelection::None
        );

        // Root commit has no parent diff pair on its own.
        assert_eq!(
            CommitSelection::One { oid: a.clone() }.diff_pair(&commits),
            None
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
    fn commit_rows_fit_within_narrow_widths_in_dark_and_light_modes() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::Pair {
            base_oid: commits[2].oid.clone(),
            review_oid: commits[0].oid.clone(),
        };
        let props = CommitsProps {
            branches: &branches,
            current_branch: "feature/commits",
            checked_out: Some("feature/commits"),
            commits: &commits,
            has_more: true,
            selection: &selection,
            changes: &changes,
            selected_path: Some("src/ui/sidebar.rs"),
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
    fn clicking_a_commit_row_emits_click_commit() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let commits = sample_commits();
        let branches = vec!["feature/commits".to_owned(), "main".to_owned()];
        let changes = crate::ui::fixtures::changes();
        let selection = CommitSelection::None;
        let props = CommitsProps {
            branches: &branches,
            current_branch: "feature/commits",
            checked_out: Some("feature/commits"),
            commits: &commits,
            has_more: false,
            selection: &selection,
            changes: &changes,
            selected_path: None,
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
                    if let Some(event) = super::show(ui, &props) {
                        clicked = Some(event);
                    }
                },
            );
            output.drop_without_applying_deltas();
        }
        assert_eq!(
            clicked,
            Some(CommitsEvent::ClickCommit(commits[1].oid.clone()))
        );
    }
}
