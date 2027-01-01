mod copy_labels;
use super::github::Check;
use super::{CommitSelection, Details, Event, Failure, PrTab, Pull, PullStatus, State};
use crate::github::MergeMethod;
use crate::ui::sidebar::{self, SidebarEvent, SidebarTab};
use crate::ui::tab_bar::HistoryControls;
use crate::ui::text_view::ReviewAccess;
use crate::ui::{commits, kit};
pub(in crate::ui) use copy_labels::CopyLabels;
use egui::{Color32, Frame, RichText, ScrollArea, Ui};

fn loading(ui: &mut Ui, state: &State) {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    ui.add_space(((ui.available_height() - size) * 0.5).max(0.));
    ui.vertical_centered(|ui| {
        ui.weak("Checking GitHub access…");
        if state.progress_visible() {
            crate::ui::progress::paint_spinner(ui, size);
        }
    });
}

fn prompt(ui: &mut Ui, error: &Failure) -> Option<SidebarEvent> {
    let height = ui.available_height();
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Measure only this column. Requesting another whole-window pass
            // would also replay input handling in the adjacent diff viewer.
            let content = |ui: &mut Ui| {
                ui.set_max_width((ui.available_width() - 32.).clamp(120., 360.));
                prompt_body(ui, error)
            };
            let mut measure =
                ui.new_child(egui::UiBuilder::new().id_salt("measure-prompt").invisible());
            let measured = measure.vertical_centered(content).response.rect.height();
            ui.add_space(((height - measured) * 0.5).max(12.));
            ui.vertical_centered(content).inner
        })
        .inner
}

fn prompt_heading(ui: &mut Ui, error: &Failure) {
    // Seti's circular GitHub mark occupies about 62% of its em square.
    let family = egui::FontFamily::Name(crate::ui::file_icons::SETI_FAMILY.into());
    ui.label(
        RichText::new("\u{e037}")
            .font(egui::FontId::new(72., family))
            .line_height(Some(50.))
            .color(ui.visuals().strong_text_color()),
    );
    ui.add_space(9.);
    let title = match error {
        Failure::Network => "Network error",
        Failure::SignIn => "Connect GitHub",
        Failure::Access(_) => "Select this repository",
        _ => "PRs",
    };
    ui.label(RichText::new(title).heading().strong());
    ui.add_space(8.);
}

fn prompt_body(ui: &mut Ui, error: &Failure) -> Option<SidebarEvent> {
    let mut event = None;
    let network = matches!(error, Failure::Network);
    let line_height = egui::TextStyle::Body.resolve(ui.style()).size * 1.5;
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let muted = ui
        .visuals()
        .text_color()
        .lerp_to_gamma(ui.visuals().strong_text_color(), 0.4);
    ui.spacing_mut().item_spacing.y = 5.;
    ui.spacing_mut().button_padding = egui::vec2(8., 6.);
    prompt_heading(ui, error);
    match error {
        Failure::NoRemote => {
            ui.label("No GitHub remote found. Add a github.com remote and refresh.");
        }
        Failure::SignIn | Failure::Network => {
            let (hint, icon, label, action) = if network {
                (
                    "Could not reach GitHub. Check your internet connection and try again.",
                    "arrows-clockwise",
                    "Retry",
                    Event::Refresh,
                )
            } else {
                (
                    "Connect your account to review pull requests, checks and comments in Reviewable.",
                    "plugs-connected",
                    "Connect GitHub",
                    Event::Connect,
                )
            };
            ui.label(
                RichText::new(hint)
                    .color(muted)
                    .line_height(Some(line_height)),
            );
            ui.add_space(14.);
            if ui
                .add_sized(
                    [ui.available_width(), 34.],
                    egui::Button::new(icon_label(ui, icon, label))
                        .stroke(border)
                        .corner_radius(6.),
                )
                .clicked()
            {
                event = Some(SidebarEvent::PullRequest(action));
            }
        }
        Failure::Access(name) => {
            ui.colored_label(
                muted,
                format!("Select {name} in your GitHub App installation to review pull requests."),
            );
            ui.add_space(14.);
            if ui.add(kit::button("Manage repository selection")).clicked() {
                event = Some(SidebarEvent::PullRequest(Event::Connect));
            }
        }
        Failure::Message(msg) => {
            ui.label(msg);
        }
    }
    if !matches!(error, Failure::SignIn | Failure::Network)
        && ui.add(kit::button("Refresh")).clicked()
    {
        event = Some(SidebarEvent::PullRequest(Event::Refresh));
    }
    ui.add_space(18.);
    ui.separator();
    ui.add_space(10.);
    ui.label(
        RichText::new(if network { "You can still review local changes offline." } else { "We recommend connecting GitHub for the best review experience, but local Git access is also supported." })
            .color(muted)
            .line_height(Some(line_height)),
    );
    ui.add_space(15.);
    let label = icon_label(ui, "git-branch", "Switch to Git view");
    if ui
        .add(
            egui::Button::new(label)
                .min_size(egui::vec2(0., 34.))
                .stroke(border)
                .corner_radius(6.),
        )
        .clicked()
    {
        event = Some(SidebarEvent::Tab(SidebarTab::Git));
    }
    event
}

fn icon_label(ui: &Ui, icon: &str, text: &str) -> egui::text::LayoutJob {
    kit::action_label(ui, icon, text, Color32::PLACEHOLDER)
}

fn commit_rows(ui: &mut Ui, s: &State, p: &Pull, index: usize) -> Option<Event> {
    let mut event = None;
    if p.commit_total > p.commits.len() {
        ui.weak(format!(
            "Showing the first {} of {} commits",
            p.commits.len(),
            p.commit_total
        ));
    }
    let active = s.selected == Some(index);
    let selection = s.commit.as_ref().filter(|_| active).map(|(pick, _)| pick);
    let range = match selection {
        Some(CommitSelection::Pair {
            base_oid, head_oid, ..
        }) => {
            let locate = |id: &str| p.commits.iter().position(|(oid, _)| oid == id);
            locate(base_oid).zip(locate(head_oid))
        }
        _ if active => s.anchor.map(|a| (a.min(s.cursor), a.max(s.cursor))),
        _ => None,
    };
    for (i, (oid, subject)) in p.commits.iter().enumerate() {
        let cursor = active && s.tab == PrTab::Commits && s.cursor == i;
        let selected = cursor || range.is_some_and(|(a, b)| (a..=b).contains(&i));
        let prefix = match range {
            Some((a, _)) if a == i => "Base · ",
            Some((_, b)) if b == i => "Head · ",
            _ => "",
        };
        let label = format!("{prefix}{}  {subject}", crate::git::short_oid(oid));
        let response = ui
            .add(
                egui::Button::selectable(
                    selected,
                    (icon_label(ui, "git-commit", &label), egui::Atom::grow()),
                )
                .truncate()
                .min_size(egui::vec2(ui.available_width(), 22.)),
            )
            .on_hover_text(format!(
                "{subject}\nShift-click to compare · Ctrl/Cmd-click to toggle"
            ))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if cursor
            && ui.data_mut(|d| {
                d.get_temp::<(usize, u64)>(ui.scope_id().with("cursor"))
                    != Some((i, s.selection_generation))
            })
        {
            ui.data_mut(|d| {
                d.insert_temp(ui.scope_id().with("cursor"), (i, s.selection_generation))
            });
            response.scroll_to_me(None);
        }
        if response.clicked() {
            event = Some(Event::Commit(index, i, commits::commit_click_mode(ui)));
        }
    }
    event
}

fn pull_badge(ui: &Ui, status: PullStatus) -> (&'static str, &'static str, Color32) {
    let muted = ui.visuals().weak_text_color();
    match status {
        PullStatus::Open => ("git-pull-request", "Open", sidebar::added_count_color(ui)),
        PullStatus::Draft => ("git-pull-request", "Draft", muted),
        PullStatus::Closed => ("git-pull-request", "Closed", muted),
        PullStatus::Unavailable => ("git-pull-request", "Unavailable", muted),
        PullStatus::Merged => {
            let purple = if ui.visuals().dark_mode {
                Color32::from_rgb(192, 146, 255)
            } else {
                Color32::from_rgb(114, 46, 184)
            };
            ("git-merge", "Merged", purple)
        }
    }
}

mod actions;
#[cfg(feature = "storybook")]
pub(in crate::ui) use actions::action_colors;
mod list;
mod review_status;
mod stack;
use list::list;

fn changes_rect(lower: egui::Rect) -> egui::Rect {
    // Keep room for both hunk labels at the narrowest sidebar width.
    let horizontal = ((lower.width() - 176.) * 0.5).clamp(2., 6.);
    lower.shrink2(egui::vec2(horizontal, 4.))
}

fn loading_changes(ui: &mut Ui, s: &State) -> Option<Event> {
    use crate::timing::Phase;
    let label = match s.phase {
        Phase::Starting => "Loading changed files…",
        Phase::Metadata => "Loading PR details…",
        Phase::Setup => "Opening Git store…",
        Phase::Checking => "Checking revisions…",
        Phase::Fetch => "Fetching Git objects…",
        Phase::MergeBase => "Finding base commit…",
        Phase::Objects => "Checking Git objects…",
        Phase::Changes => "Computing changes…",
    };
    let area = ui.available_rect_before_wrap();
    let center = area.center();
    let width = (area.width() - 16.).clamp(0., 200.);
    let bar = egui::Rect::from_center_size(center, egui::vec2(width, 6.));
    crate::ui::progress::paint_bar_in_rect(ui, bar, None);
    let offset = (area.height() * 0.25).min(22.);
    let row = |dy, width| {
        egui::Rect::from_center_size(center + egui::vec2(0., dy), egui::vec2(width, offset))
    };
    ui.put(
        row(-offset, area.width()),
        egui::Label::new(RichText::new(label).weak()).truncate(),
    );
    ui.put(row(offset, area.width().min(80.)), kit::button("Cancel"))
        .clicked()
        .then_some(Event::CancelChanges(s.generation))
}

fn predict_row(ui: &Ui, s: &State, hovered: Option<usize>) -> Option<Event> {
    type Dwell = (usize, Option<f64>);
    const DWELL: f64 = 0.080;
    let id = ui.make_persistent_id(("predict-file", s.generation));
    let now = ui.input(|i| i.time);
    let Some(row) = hovered else {
        ui.data_mut(|data| data.remove::<Dwell>(id));
        return None;
    };
    let since = ui.data_mut(|data| {
        if let Some((_, start)) = data.get_temp::<Dwell>(id).filter(|&(i, _)| i == row) {
            return start;
        }
        data.insert_temp(id, (row, Some(now)));
        Some(now)
    })?;
    let remaining = DWELL - (now - since);
    if remaining > 0.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
        return None;
    }
    // Fire once per dwell so keyboard navigation can reclaim the window.
    ui.data_mut(|data| data.insert_temp(id, (row, None::<f64>)));
    (s.predicted != Some(row)).then_some(Event::Predict(row))
}

fn changed(ui: &mut Ui, s: &State) -> Option<Event> {
    if s.loading_changes() {
        return loading_changes(ui, s);
    }
    if s.needs_changes() && matches!(s.error, Some(Failure::Message(_))) {
        let area = ui.available_rect_before_wrap();
        let rect =
            egui::Rect::from_center_size(area.center(), egui::vec2(area.width().min(160.), 24.));
        return ui
            .put(rect, kit::button("Retry loading files"))
            .clicked()
            .then_some(Event::RetryReview);
    }
    let c = s.changes()?;
    let mut action = None;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 22.));
    if s.preview.changes.is_some() {
        ui.put(
            rect,
            egui::Label::new("Cached files · Refreshing…").truncate(),
        );
    } else {
        commits::paint_changes_heading(ui, rect, &c.files, &font);
    }
    if let Some((selection, _)) = &s.commit {
        use crate::git::short_oid;
        match selection {
            CommitSelection::One { oid } => {
                ui.weak(format!("Commit {}", short_oid(oid)));
            }
            CommitSelection::Pair {
                base_oid, head_oid, ..
            } => {
                ui.weak(format!("{} → {}", short_oid(base_oid), short_oid(head_oid)));
            }
            CommitSelection::None => {}
        }
    }
    // A binary or rename-only file sits between hunks. Stepping back
    // should still reach the last hunk of the preceding file.
    let before = s
        .file
        .map_or(0, |file| c.hunks.partition_point(|&(i, _)| i < file));
    let current = s.hunk.map_or(before, |i| i + 1);
    let count = commits::Progress {
        current,
        total: c.hunks.len(),
        previous: s.hunk.unwrap_or(before) > 0,
        next: current < c.hunks.len(),
    };
    if let Some(key) = commits::hunk_buttons(ui, count) {
        action = Some(Event::Step(key));
    }
    ScrollArea::vertical().id_salt("pull-files").show(ui, |ui| {
        let selected = s.file.and_then(|i| c.files.get(i)).map(|f| f.path.as_str());
        let mut hovered = None;
        if let Some((path, new_tab)) = sidebar::show_change_rows(
            ui,
            "pull",
            &c.files,
            selected,
            s.details
                .as_ref()
                .filter(|_| s.commit.is_none())
                .map(|d| &d.comment_index.counts),
            |i| hovered = Some(i),
        ) && let Some(i) = c.files.iter().position(|f| f.path == path)
        {
            action = Some(if new_tab {
                Event::FileTab(i)
            } else {
                Event::File(i)
            });
        }
        if action.is_none() {
            action = predict_row(ui, s, hovered);
        }
        if c.files.is_empty() {
            ui.weak("No changed files.");
        }
    });
    action
}

pub(in crate::ui) fn status(ui: &mut Ui, s: &State, n: u64) -> Option<Event> {
    if s.has_cleanup_notice(n) {
        return cleanup_status(ui, s, n);
    }
    let mut event = None;
    let active = s.number() == Some(n);
    ui.label("Context:");
    if ui
        .add_enabled(
            active && !s.write_blocks(&Event::SelectPrTab(PrTab::Overview)),
            kit::small_button(format!("PR #{n}")),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Return to the pull request overview")
        .clicked()
    {
        event = Some(Event::SelectPrTab(PrTab::Overview));
    }
    if ui
        .add_enabled(!s.writing, kit::small_button("Worktree"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Leave this review and return to local files")
        .clicked()
    {
        event = Some(Event::LeaveReview);
    }
    if active && let Some(oid) = s.snapshot_oid().filter(|id| !id.is_empty()) {
        let (mode, detail) = s.analysis_status();
        ui.add(egui::Label::new(format!("{} · {mode}", crate::git::short_oid(oid))).truncate())
            .on_hover_text(format!("{oid}\n{detail}"));
    }
    event
}

pub(in crate::ui) fn review_header(ui: &mut Ui, s: &State) -> Option<SidebarEvent> {
    let p = s.current()?;
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("PR #{}", p.number))
            .on_hover_text(&p.title);
        if let Some(id) = s.snapshot_oid() {
            ui.monospace(crate::git::short_oid(id)).on_hover_text(id);
        }
        ui.add(kit::small_button("Working tree"))
            .on_hover_text("Leave this review and return to local files")
            .clicked()
            .then_some(SidebarEvent::PullRequest(Event::LeaveReview))
    })
    .inner
}

pub(in crate::ui) fn review_git(ui: &mut Ui, s: &State, ratio: f32) -> Option<SidebarEvent> {
    let p = s.current()?;
    let area = ui.available_rect_before_wrap();
    let [upper, divider, lower] = commits::split_rects(area, ratio);
    let mut event = None;
    kit::column_ui(ui, upper, "review-commits", |ui| {
        if kit::choice::toggle(
            ui,
            s.commit.is_none().into(),
            format!("{} → {}", p.head_branch, p.base_branch),
        )
        .on_hover_text("Show all PR changes")
        .clicked()
        {
            event = Some(SidebarEvent::PullRequest(Event::SelectPrTab(
                PrTab::Overview,
            )));
        }
        ScrollArea::vertical().id_salt("review-log").show(ui, |ui| {
            if let Some(i) = s.selected
                && let Some(action) = commit_rows(ui, s, p, i)
            {
                event = Some(SidebarEvent::PullRequest(action));
            }
        });
    });
    if let Some(ratio) = commits::split_handle(ui, area, divider, ratio) {
        event = Some(SidebarEvent::SidebarUpperHeightShare(ratio));
    }
    kit::column_ui(ui, changes_rect(lower), "review-changes", |ui| {
        if let Some(action) = changed(ui, s)
            && (event.is_none() || !matches!(action, Event::Predict(_)))
        {
            event = Some(SidebarEvent::PullRequest(action));
        }
    });
    ui.advance_cursor_after_rect(area);
    event
}

pub(in crate::ui) fn review_files(ui: &mut Ui, s: &State) -> Option<SidebarEvent> {
    if s.request_awaiting_trust.is_some() {
        ui.weak("Choose Review once or trust the PR author to browse these files.");
        return None;
    }
    if let Some(error) = s.source_index.error {
        ui.weak(error);
        return ui
            .add(kit::button("Retry"))
            .clicked()
            .then_some(SidebarEvent::PullRequest(Event::RetryTree));
    }
    if s.snapshot_tree().is_none()
        && s.source_index
            .started
            .is_some_and(|t| t.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY)
    {
        ui.horizontal(|ui| {
            crate::ui::progress::paint_spinner(ui, 14.);
            ui.weak("Reading reviewed files…");
        });
    }
    None
}

pub(in crate::ui) fn pr_sidebar(ui: &mut Ui, s: &State, ratio: f32) -> Option<SidebarEvent> {
    if s.unavailable() {
        if let Some(error) = &s.error
            && !s.loading_list()
        {
            return prompt(ui, error);
        }
        loading(ui, s);
        return None;
    }
    let area = ui.available_rect_before_wrap();
    let [upper, divider, lower] = commits::split_rects(area, ratio);
    let mut event = None;
    kit::column_ui(ui, upper, "pull-upper", |ui| {
        event = list(ui, s).map(SidebarEvent::PullRequest);
    });
    if let Some(ratio) = commits::split_handle(ui, area, divider, ratio) {
        event = Some(SidebarEvent::SidebarUpperHeightShare(ratio));
    }
    kit::column_ui(ui, changes_rect(lower), "pull-lower", |ui| {
        if let Some(action) = changed(ui, s)
            && (event.is_none() || !matches!(action, Event::Predict(_)))
        {
            event = Some(SidebarEvent::PullRequest(action));
        }
    });
    ui.advance_cursor_after_rect(area);
    event
}

fn profile(ui: &mut Ui, s: &State, login: &str) {
    avatar(ui, s, login);
    profile_link(ui, login);
}

fn profile_url(login: &str) -> Option<String> {
    // Live data uses GitHub logins. Offline stories may only have a display name.
    (!login.is_empty()
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| format!("https://github.com/{login}"))
}

fn profile_link(ui: &mut Ui, login: &str) {
    if login.is_empty() {
        ui.weak("Unknown user");
    } else if let Some(url) = profile_url(login) {
        let label = RichText::new(format!("@{login}"));
        ui.hyperlink_to(label.strong(), url);
    } else {
        ui.strong(login);
    }
}

fn avatar(ui: &mut Ui, s: &State, user: &str) {
    let size = egui::Vec2::splat(23.);
    let url = s
        .details
        .as_ref()
        .and_then(|d| d.avatars.get(user))
        .or_else(|| {
            s.current()
                .filter(|p| p.author == user)?
                .avatar_url
                .as_ref()
        });
    if let Some(url) = url
        && let Some(texture) = s.pictures.textures.get(url)
    {
        ui.add(egui::Image::new((texture.id(), size)).corner_radius(12.));
        return;
    }
    // A small landscape keeps the offline story and missing profiles recognizable.
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let [sky, hills, valley] = if user.bytes().next().is_some_and(|b| b % 2 == 1) {
        [
            Color32::from_rgb(255, 207, 136),
            Color32::from_rgb(227, 114, 98),
            Color32::from_rgb(107, 53, 81),
        ]
    } else {
        [
            Color32::from_rgb(141, 230, 252),
            Color32::from_rgb(45, 130, 175),
            Color32::from_rgb(21, 54, 95),
        ]
    };
    let c = rect.center();
    let canvas = ui.painter();
    canvas.circle_filled(c, 11.5, sky);
    canvas.circle_filled(
        c + egui::vec2(4., -4.),
        3.5,
        Color32::from_rgb(255, 245, 219),
    );
    let point = |x, y| c + egui::vec2(x, y);
    for (x, color) in [(-5., hills), (5., valley)] {
        let sign = f32::signum(x);
        let mut points = vec![
            point(x, -6.),
            point(11. * sign, 0.),
            point(10. * sign, 5.),
            point(7. * sign, 9.),
            point(3. * sign, 11.),
            point(0., 11.),
            point(-5. * sign, 9.),
        ];
        if sign < 0. {
            points.reverse();
        }
        canvas.add(egui::Shape::convex_polygon(
            points,
            color,
            egui::Stroke::NONE,
        ));
    }
}

fn badge(ui: &mut Ui, text: &str, color: Color32) {
    Frame::NONE
        .fill(color.gamma_multiply(0.13))
        .corner_radius(6.)
        .inner_margin(egui::Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(color).size(14.));
        });
}

fn card(ui: &Ui) -> Frame {
    Frame::NONE
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(8.)
}

fn message_card(
    ui: &mut Ui,
    s: &State,
    user: &str,
    when: Option<&crate::shell::ReviewTime>,
    role: Option<&str>,
    body: &super::Markdown,
) {
    card(ui).show(ui, |ui| {
        let fill = ui.visuals().code_bg_color;
        Frame::NONE
            .fill(fill)
            .corner_radius(egui::CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin::symmetric(15, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    profile(ui, s, user);
                    if let Some(time) = when {
                        crate::ui::inline_annotations::timestamp(ui, time);
                    }
                    if let Some(role) = role {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            badge(ui, role, ui.visuals().text_color());
                        });
                    }
                });
            });
        Frame::NONE.inner_margin(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body.show(ui, &s.images);
        });
    });
}

fn discussion(ui: &mut Ui, s: &State, d: &Details, event: &mut Option<Event>) {
    ui.add_space(10.);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Discussion")
                .strong()
                .size(kit::section_size(ui)),
        );
        badge(ui, &d.comments.len().to_string(), ui.visuals().text_color());
    });
    for (user, when, text) in &d.comments {
        message_card(ui, s, user, when.as_ref(), None, text);
    }
    ui.add_space(6.);
    if let Some(message) = &d.discussion_error {
        ui.colored_label(ui.visuals().error_fg_color, message);
    }
    ui.add_enabled_ui(!s.sending(super::reviews::Kind::Discussion), |ui| {
        let mut draft = s.draft.clone();
        if ui
            .add(
                egui::TextEdit::multiline(&mut draft)
                    .desired_rows(3)
                    .margin(10)
                    .desired_width(f32::INFINITY)
                    .hint_text("Write a comment…"),
            )
            .changed()
        {
            *event = Some(Event::Edit(draft));
        }
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!s.draft.trim().is_empty(), kit::button("Comment on GitHub"))
                    .clicked()
                {
                    *event = Some(Event::Comment);
                }
            });
        });
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Passed,
    Pending,
    Failed,
}

fn status_icon(ui: &mut Ui, status: Status) {
    let (name, color) = match status {
        Status::Passed => ("check-circle", sidebar::added_count_color(ui)),
        Status::Pending => ("minus-circle", ui.visuals().weak_text_color()),
        Status::Failed => ("x-circle", sidebar::removed_count_color(ui)),
    };
    if let Some((glyph, font)) = kit::phosphor_icon(name) {
        ui.label(RichText::new(glyph.to_string()).font(font).color(color));
    }
}

fn check_status(value: &str) -> Status {
    match value {
        "SUCCESS" => Status::Passed,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        | "STALE" => Status::Failed,
        _ => Status::Pending,
    }
}

fn check_row(ui: &mut Ui, check: &Check) {
    let mut fallback;
    let label = match check.status.as_str() {
        "SUCCESS" => "Passed",
        "FAILURE" => "Failed",
        "IN_PROGRESS" => "Running",
        "ACTION_REQUIRED" => "Action required",
        "STARTUP_FAILURE" => "Startup failure",
        "TIMED_OUT" => "Timed out",
        other => {
            fallback = other.to_ascii_lowercase();
            if let Some(first) = fallback.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            &fallback
        }
    };
    ui.horizontal_top(|ui| {
        status_icon(ui, check_status(&check.status));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if let Some(url) = &check.url {
                ui.hyperlink_to(icon_label(ui, "arrow-square-out", label), url);
            } else {
                ui.weak(label);
            }
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.add(egui::Label::new(&check.name).wrap());
            });
        });
    });
}

fn check_rows(ui: &mut Ui, checks: &[Check]) {
    ui.spacing_mut().item_spacing.y = 4.;
    ui.separator();
    for group in [Status::Failed, Status::Pending, Status::Passed] {
        for check in checks
            .iter()
            .filter(|check| check_status(&check.status) == group)
        {
            check_row(ui, check);
        }
    }
    ui.separator();
}

fn checks(ui: &mut Ui, p: &Pull, d: &Details) {
    let passed = d
        .checks
        .iter()
        .filter(|check| check.status == "SUCCESS")
        .count();
    let total = d.checks.len();
    let partial = d.check_total > total;
    let summary = match (passed, total) {
        _ if partial => format!(
            "Checks {} · showing {total} of {}",
            d.check_state, d.check_total
        ),
        (_, 0) => "No checks reported".to_owned(),
        (1, 1) => "1 check passed".to_owned(),
        (n, t) if n == t => format!("All {t} checks passed"),
        _ => format!("{passed} of {total} checks passed"),
    };
    let id = ui.make_persistent_id(("pull-checks", p.number));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let row = ui.horizontal(|ui| {
        status_icon(
            ui,
            if total > 0 && passed == total && !partial {
                Status::Passed
            } else if d.check_state == "FAILURE"
                || d.checks
                    .iter()
                    .any(|check| check_status(&check.status) == Status::Failed)
            {
                Status::Failed
            } else {
                Status::Pending
            },
        );
        ui.label(summary);
        if total > 0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                kit::icon(
                    ui,
                    if state.is_open() {
                        "caret-down"
                    } else {
                        "caret-right"
                    },
                    14.,
                );
            });
        }
    });
    if total > 0
        && row
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        state.toggle(ui);
    }
    if total > 0 {
        state.show_body_unindented(ui, |ui| check_rows(ui, &d.checks));
    }
}

pub(in crate::ui) fn cleanup_status(ui: &mut Ui, state: &State, number: u64) -> Option<Event> {
    let notice = state.cleanup_notice(number)?;
    let mut event = None;
    if notice.switch
        && let Some(branch) = state.local_retry()
    {
        let label = if ui.available_width() < 350. {
            "Switch & retry"
        } else {
            "Switch to default branch and retry"
        };
        if ui
            .add_enabled(
                !state.writing,
                kit::animated(egui::Button::new(label).small().truncate()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "Switch this checkout to {} and retry deleting local branch {}.",
                branch.default, branch.name
            ))
            .clicked()
        {
            event = Some(Event::SwitchAndRetry(number));
        }
    }
    ui.add(
        egui::Label::new(RichText::new(&notice.message).color(ui.visuals().error_fg_color))
            .truncate(),
    )
    .on_hover_text(&notice.message);
    event
}

fn branch_cleanup(ui: &mut Ui, s: &State, d: &Details, event: &mut Option<Event>) {
    let retry = s.local_retry();
    if let Some(branch) = d.deletable.as_ref().or(retry) {
        if s.confirm.is_some() {
            if retry.is_some() {
                ui.label(format!(
                    "Delete local branch {} after verifying it is still gone on GitHub?",
                    branch.name
                ));
            } else {
                ui.label(format!(
                    "Delete branch {} from {} on GitHub?",
                    branch.name, s.repo
                ));
                local_notice(ui, s);
            }
            if ui.add(kit::button("Confirm deletion")).clicked() {
                *event = Some(Event::DeleteBranch);
            }
            if ui.add(kit::button("Cancel")).clicked() {
                *event = Some(Event::Cancel);
            }
        } else if ui
            .add(kit::button(if retry.is_some() {
                "Retry local cleanup"
            } else {
                "Delete branch"
            }))
            .clicked()
        {
            *event = Some(Event::Confirm);
        }
    }
}

#[cfg(feature = "storybook")]
impl State {
    pub(in crate::ui) fn preview_checks(&self, ui: &mut Ui) {
        if let (Some(p), Some(d)) = (self.current(), &self.details) {
            checks(ui, p, d);
        }
    }

    pub(in crate::ui) fn preview_actions(&mut self, ui: &mut Ui) {
        let mut event = None;
        if let (Some(p), Some(d)) = (self.current(), &self.details) {
            merge(ui, self, p, d, &mut event);
        }
        if let Some(event) = event {
            self.preview(event, ui.ctx());
        }
    }
}

fn merge(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    card(ui).inner_margin(14).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 7.;
        ui.label(
            RichText::new(if p.status == PullStatus::Merged {
                "Pull request merged"
            } else if p.status == PullStatus::Closed {
                "Pull request closed"
            } else if p.status == PullStatus::Draft {
                "Draft pull request"
            } else if d.conflict {
                "Resolve conflicts"
            } else if merge_blocker(s, p, d).is_none()
                && !d.review.stale
                && d.mergeable
                && d.merge_state == "CLEAN"
            {
                "Ready to merge"
            } else {
                "Merge status"
            })
            .strong()
            .size(17.),
        );
        checks(ui, p, d);
        if !d.review.stale {
            let approvals = d
                .reviews
                .iter()
                .filter(|(_, status)| status == "APPROVED")
                .count();
            ui.horizontal(|ui| {
                status_icon(
                    ui,
                    if approvals > 0 {
                        Status::Passed
                    } else {
                        Status::Pending
                    },
                );
                ui.label(if approvals == 1 {
                    "1 approving review".into()
                } else {
                    format!("{approvals} approving reviews")
                });
            });
        }
        if !p.status.is_open() {
            if p.status == PullStatus::Merged {
                stack::show(ui, s, p, d, event);
                branch_cleanup(ui, s, d, event);
            } else if p.status == PullStatus::Closed {
                actions::show(ui, s, p, d, event);
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            status_icon(
                ui,
                if d.mergeable {
                    Status::Passed
                } else if d.conflict {
                    Status::Failed
                } else {
                    Status::Pending
                },
            );
            ui.label(if d.conflict {
                format!("Conflicts with {}", p.base_branch)
            } else if d.mergeable {
                format!("No conflicts with {}", p.base_branch)
            } else {
                "Conflict status unknown".into()
            });
        });
        stack::show(ui, s, p, d, event);
        actions::show(ui, s, p, d, event);
    });
    labels(ui, d);
}

fn local_notice(ui: &mut Ui, s: &State) {
    if s.defaults.local {
        ui.label("Also delete the matching local branch once GitHub confirms removal.");
    }
}

fn method_label(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "Merge pull request",
        MergeMethod::Squash => "Squash and merge",
        MergeMethod::Rebase => "Rebase and merge",
    }
}

fn merge_blocker(s: &State, p: &Pull, d: &Details) -> Option<String> {
    use super::github::{MergePlan, MergeWait};
    let wait = s
        .choices
        .get(&p.number)
        .and_then(|choice| choice.merge_wait);
    match wait {
        Some(MergeWait::Unknown) => {
            Some("Merge status unknown. Check GitHub before retrying.".into())
        }
        Some(MergeWait::Queued) => Some("In GitHub’s merge queue.".into()),
        None if matches!(
            d.plan,
            MergePlan::Queued | MergePlan::History { queued: true, .. }
        ) =>
        {
            Some("In GitHub’s merge queue.".into())
        }
        None if !d.plan.ready() => Some("Couldn’t verify which PRs would merge.".into()),
        None => d
            .plan
            .included()
            .find(|pr| pr.status == PullStatus::Draft)
            .map(|pr| format!("Mark #{} ready for review before merging.", pr.number)),
    }
}

fn merge_controls(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    use super::github::MergePlan;
    if let Some(reason) = merge_blocker(s, p, d) {
        ui.label(reason);
        if ui.add(kit::button("Reload PR")).clicked() {
            *event = Some(Event::ReloadReview);
        }
        return;
    }
    if d.plan.included().any(|pr| s.operation(pr.number).is_some()) {
        ui.weak("Waiting for another operation in this stack.");
        return;
    }
    let Some(method) = s
        .merge_method(p, d)
        .or(d.queue_enabled.then_some(MergeMethod::Merge))
    else {
        ui.weak("No merge methods available.");
        return;
    };
    let action = if d.queue_enabled {
        "Add to merge queue"
    } else {
        method_label(method)
    };
    let mut delete = !d.queue_enabled && s.auto_delete(p, d);
    if s.confirm.is_some() {
        if let MergePlan::Stack { base, .. } = &d.plan {
            let count = d.plan.included().count();
            ui.label(format!(
                "{action} · {} {} into {}/{base}?",
                count,
                if count == 1 { "PR" } else { "PRs" },
                s.repo
            ));
        } else {
            ui.label(format!(
                "{} {}#{} into {} on GitHub?",
                action, s.repo, p.number, p.base_branch
            ));
            ui.label(&p.title);
        }
        if delete {
            ui.label(format!(
                "Delete {} on GitHub after merging if safe.",
                p.head_branch
            ));
            local_notice(ui, s);
        }
        confirm_merge(ui, s, d, event);
        if ui.add(kit::button("Cancel")).clicked() {
            *event = Some(Event::Cancel);
        }
        return;
    }
    merge_button(ui, d, method, action, event);
    if d.queue_enabled {
        return;
    }
    if ui
        .add_enabled(
            d.source.is_some(),
            egui::Checkbox::new(&mut delete, "Delete source branch after merge"),
        )
        .on_disabled_hover_text(
            "Requires a non-default branch in this repository and write access.",
        )
        .changed()
    {
        *event = Some(Event::AutoDelete(delete));
    }
}

fn confirm_merge(ui: &mut Ui, s: &State, d: &Details, event: &mut Option<Event>) {
    use crate::github::MergeRules;
    if d.rules.review_required {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Approval required by repository rules.",
        );
    }
    let mut bypass = s.confirm == Some(MergeRules::Bypass);
    if d.rules.can_bypass {
        if ui
            .checkbox(&mut bypass, "Bypass repository rules")
            .changed()
        {
            *event = Some(Event::SetMergeRules(if bypass {
                MergeRules::Bypass
            } else {
                MergeRules::Enforce
            }));
        }
        ui.label("Applies to all included PRs and may skip other required checks.");
    }
    let label = match (d.queue_enabled, bypass) {
        (true, true) => "Bypass rules and queue",
        (false, true) => "Bypass rules and merge",
        (true, false) => "Confirm queue request",
        (false, false) => "Confirm merge",
    };
    if ui.add(kit::button(label)).clicked() {
        *event = Some(Event::Merge);
    }
}

fn merge_button(
    ui: &mut Ui,
    d: &Details,
    method: MergeMethod,
    action: &str,
    event: &mut Option<Event>,
) {
    ui.horizontal(|ui| {
        let green = actions::MERGE;
        ui.spacing_mut().item_spacing.x = 1.;
        let split = !d.queue_enabled && d.methods.len() > 1;
        let width = ui.available_width() - if split { 35. } else { 0. };
        let mut radius = egui::CornerRadius::same(6);
        if split {
            radius.ne = 0;
            radius.se = 0;
        }
        if ui
            .add_sized(
                [width, 34.],
                kit::filled_button(
                    actions::button("git-merge", action, Color32::WHITE, 16.).corner_radius(radius),
                    green,
                ),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *event = Some(Event::Confirm);
        }
        if split {
            let menu = ui
                .add_sized(
                    [34., 34.],
                    kit::filled_button(
                        egui::Button::new(RichText::new("▼").color(Color32::WHITE)).corner_radius(
                            egui::CornerRadius {
                                nw: 0,
                                sw: 0,
                                ne: 6,
                                se: 6,
                            },
                        ),
                        green,
                    ),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Choose merge method");
            egui::Popup::menu(&menu).show(|ui| {
                for &option in &d.methods {
                    if kit::choice::toggle(
                        ui,
                        (method == option).into(),
                        if option == MergeMethod::Merge {
                            "Create a merge commit"
                        } else {
                            method_label(option)
                        },
                    )
                    .clicked()
                    {
                        *event = Some(Event::ChooseMethod(option));
                        ui.close();
                    }
                }
            });
        }
    });
}

fn labels(ui: &mut Ui, d: &Details) {
    if !d.labels.is_empty() {
        ui.add_space(9.);
        ui.separator();
        ui.label(RichText::new("Labels").strong().size(17.));
        ui.horizontal_wrapped(|ui| {
            for (i, label) in d.labels.iter().enumerate() {
                let color = if i % 2 == 1 {
                    ui.visuals().hyperlink_color
                } else if ui.visuals().dark_mode {
                    Color32::from_rgb(198, 165, 255)
                } else {
                    Color32::from_rgb(100, 55, 155)
                };
                badge(ui, label, color);
            }
        });
    }
}

fn pending_comments(
    ui: &mut Ui,
    s: &State,
    review: &super::reviews::PrReviewState,
    event: &mut Option<Event>,
) {
    use crate::ui::inline_annotations::{CommentEditor, EditAction};
    let mut editing = review.editors.borrow_mut();
    if !review.pending_comments.is_empty() {
        ScrollArea::vertical()
            .id_salt(("pending-review", s.number()))
            .max_height(220.)
            .show(ui, |ui| {
                for (index, comment) in review.pending_comments.iter().enumerate() {
                    let body = &comment.body;
                    ui.separator();
                    ui.push_id(&comment.id, |ui| {
                        ui.set_width(ui.available_width());
                        let actions = kit::HoverActions::for_card(ui);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(location) = s
                                .details
                                .as_ref()
                                .and_then(|d| d.comment_index.pending.get(&comment.id))
                            {
                                comment_link(ui, s, &comment.label, location, event);
                            } else {
                                ui.monospace(&comment.label);
                            }
                            if s.pending_busy(&comment.id) {
                                ui.spinner();
                                ui.label("Updating…");
                            } else if !editing.contains_key(&comment.id)
                                && !review.stale
                                && s.current()
                                    .is_some_and(|p| p.status != PullStatus::Unavailable)
                            {
                                if let Some(id) = review.edit_id(index)
                                    && let Some(editor) =
                                        CommentEditor::start(ui, actions, id, body)
                                {
                                    editing.insert(comment.id.clone(), editor);
                                }
                                if let Some(id) = review.delete_id(index)
                                    && crate::ui::inline_annotations::confirm_delete(
                                        ui, actions, id,
                                    )
                                {
                                    *event = Some(Event::DeletePending(index));
                                }
                            }
                        });
                        if let Some(message) = review.errors.get(&comment.id) {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                        }
                        if let Some(editor) = editing.get_mut(&comment.id) {
                            let action = ui
                                .add_enabled_ui(
                                    !s.pending_busy(&comment.id) && !review.stale,
                                    |ui| editor.show(ui),
                                )
                                .inner;
                            match action {
                                Some(EditAction::Save) => {
                                    *event = Some(Event::EditPending(index, editor.text.clone()));
                                }
                                Some(EditAction::Cancel) => {
                                    editing.remove(&comment.id);
                                }
                                None => {}
                            }
                        } else {
                            ui.label(body);
                        }
                    });
                }
            });
    }
}

fn comment_link(
    ui: &mut Ui,
    s: &State,
    label: &str,
    location: &super::reviews::CommentLocation,
    event: &mut Option<Event>,
) {
    let response = ui
        .link(
            RichText::new(label)
                .monospace()
                .color(ui.visuals().hyperlink_color),
        )
        .on_hover_text("Show in PR diff");
    if (response.clicked() || response.middle_clicked())
        && let Some(mut view) = s.snapshot_at(Some(location.file), None)
    {
        if let Some(pull) = &mut view.pull {
            pull.comment_id = Some(location.id.clone());
        }
        if location.line > 0 {
            view.line = location.line;
            view.highlight_source = Some(location.source_side);
            view.split |= location.source_side.is_before();
        }
        *event = Some(Event::ReviewComment(
            Box::new(view),
            response.middle_clicked() || ui.input(|i| i.modifiers.command),
        ));
    }
}

fn review_page(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    let width = ui.available_width();
    if d.review.stale {
        return;
    }
    if width >= 820. && !d.reviews.is_empty() {
        ui.horizontal_top(|ui| {
            let aside = (width * 0.32).clamp(274., 320.);
            ui.allocate_ui_with_layout(
                egui::vec2(width - aside - 22., ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| review_content(ui, s, p, d, event),
            );
            ui.add_space(14.);
            ui.vertical(|ui| review_status::details(ui, s, d));
        });
    } else {
        review_status::details(ui, s, d);
        review_content(ui, s, p, d, event);
    }
}

fn review_content(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    if p.status.is_open() {
        review_panel(ui, s, d, event);
    } else if !d.review.pending_comments.is_empty() {
        pending_comments(ui, s, &d.review, event);
    }
    ui.strong("Review comments");
    if d.comment_index.submitted.is_empty() {
        ui.weak("No submitted review comments.");
    }
    for (location, label, preview) in &d.comment_index.submitted {
        ui.separator();
        comment_link(ui, s, label, location, event);
        ui.label(preview);
    }
}

fn review_summary(
    ui: &mut Ui,
    s: &State,
    review: &super::reviews::PrReviewState,
    event: &mut Option<Event>,
) {
    let mut field = Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(8)
        .begin(ui);
    {
        let ui = &mut field.content_ui;
        let mut summary = review.summary.clone();
        let editor = egui::TextEdit::multiline(&mut summary)
            .id_salt(("verdict-body", s.number()))
            .frame(Frame::NONE)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .hint_text("Leave a review summary…");
        let input = ScrollArea::vertical()
            .id_salt(("verdict-scroll", s.number()))
            .max_height(120.)
            .show(ui, |ui| ui.add(editor))
            .inner;
        if input.changed() {
            *event = Some(Event::Summary(summary));
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let mut include = s.includes_attribution(review);
            if ui
                .checkbox(&mut include, "Reviewed with")
                .on_hover_text("Include a link to Reviewable in this review to help more people discover the app! You can change the default in Settings → Pull requests.")
                .changed()
            {
                *event = Some(Event::SetAttribution(include));
            }
            ui.hyperlink_to("Reviewable", env!("CARGO_PKG_REPOSITORY"));
        });
        if input.has_focus() {
            field.frame.stroke = ui.visuals().selection.stroke;
        }
    }
    field.end(ui);
}

fn review_panel(ui: &mut Ui, s: &State, d: &Details, event: &mut Option<Event>) {
    use super::reviews::{Kind, Verdict};
    let review = &d.review;
    let sending = s.sending(Kind::Verdict);
    card(ui).inner_margin(12).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.strong("Your review");
            badge(
                ui,
                &format!("{} pending", review.pending_comments.len()),
                kit::AnnotationKind::Review.color(ui),
            );
        });
        pending_comments(ui, s, review, event);
        ui.add_enabled_ui(!sending, |ui| {
            review_summary(ui, s, review, event);
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(18., 12.);
                ui.strong("Review type");
                for (choice, label, icon, color) in [
                    (
                        Verdict::Comment,
                        "Comment",
                        kit::AnnotationKind::Review.icon(),
                        kit::AnnotationKind::Review.color(ui),
                    ),
                    (
                        Verdict::Approve,
                        "Approve",
                        "check-circle",
                        sidebar::added_count_color(ui),
                    ),
                    (
                        Verdict::RequestChanges,
                        "Request changes",
                        "pencil-simple",
                        ui.visuals().warn_fg_color,
                    ),
                ] {
                    let enabled = !review.own_pr || choice == Verdict::Comment;
                    let label = kit::phosphor_icon(icon).map_or_else(
                        || egui::WidgetText::from(label),
                        |(glyph, font)| kit::icon_label(ui, glyph, font, color, label).into(),
                    );
                    let selected = review.verdict == choice;
                    let background = ui.painter().add(egui::Shape::Noop);
                    let option = ui.add_enabled(enabled, egui::RadioButton::new(selected, label));
                    if selected {
                        ui.painter().set(
                            background,
                            egui::epaint::RectShape::new(
                                option.rect.expand2(egui::vec2(6., 3.)),
                                6.,
                                color.gamma_multiply(0.14),
                                (1., color.gamma_multiply(0.65)),
                                egui::StrokeKind::Inside,
                            ),
                        );
                    }
                    if option.clicked() {
                        *event = Some(Event::SetVerdict(choice));
                    }
                }
            });
        });
        if review.own_pr {
            ui.weak("GitHub only allows comments on your own pull request.");
        }
        if let Some(message) = &review.error {
            ui.colored_label(ui.visuals().error_fg_color, message);
        }
        ui.horizontal_wrapped(|ui| {
            if sending {
                ui.spinner();
                ui.label("Submitting review to GitHub…");
            } else if ui
                .add_enabled(
                    review.can_submit() && !s.batch_busy(),
                    kit::choice::button(
                        ui,
                        kit::Toggle::On,
                        icon_label(ui, "paper-plane-tilt", "Submit review"),
                    ),
                )
                .clicked()
            {
                *event = Some(Event::SubmitReview);
            }
            if !review.can_submit() && review.verdict == Verdict::RequestChanges {
                ui.weak("Explain the requested changes above.");
            }
        });
    });
}

fn overview(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    if d.images_truncated() {
        ui.weak("Only the first 12 HTTPS images are eligible to load.");
    }
    if s.images.blocked(d) {
        card(ui).inner_margin(12).show(ui, |ui| {
            ui.strong("External images blocked");
            ui.weak(d.external_hosts(&s.images));
            ui.label("Image hosts can see your IP address and when you view this PR. This includes images in comments.");
            ui.horizontal_wrapped(|ui| {
                if ui.add(kit::button("Allow for this PR")).on_hover_text("Until you leave this PR").clicked() {
                    *event = Some(Event::AllowImages);
                }
                if let Some(repo) = s.image_repo() {
                    let button = egui::Button::new(format!("Always allow for {}", repo.name)).wrap();
                    let hint = "Applies to all PRs in this repository. Revoke in Settings.";
                    if ui.add(button).on_hover_text(hint).clicked() {
                        *event = Some(Event::AllowRepoImages);
                    }
                }
            });
        });
    }
    let description = |ui: &mut Ui| {
        message_card(
            ui,
            s,
            &p.author,
            d.created.as_ref(),
            Some("Author"),
            &d.body,
        );
    };
    let width = ui.available_width();
    if width >= 590. {
        ui.horizontal_top(|ui| {
            let aside = (width * 0.31).clamp(218., 295.);
            ui.allocate_ui_with_layout(
                egui::vec2(width - aside - 22., 0.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    description(ui);
                    discussion(ui, s, d, event);
                },
            );
            ui.add_space(14.);
            ui.vertical(|ui| merge(ui, s, p, d, event));
        });
    } else {
        description(ui);
        merge(ui, s, p, d, event);
        discussion(ui, s, d, event);
    }
}

fn page_column(ui: &mut Ui, limit: f32, paint: impl FnOnce(&mut Ui)) {
    let rect = ui.available_rect_before_wrap();
    let inset = ((rect.width() - limit) * 0.5).max(0.);
    let column = rect.shrink2(egui::vec2(inset, 0.));
    ui.scope_builder(egui::UiBuilder::new().max_rect(column), paint);
}

fn page_content(ui: &mut Ui, limit: f32, paint: impl FnOnce(&mut Ui)) {
    page_frame(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        page_column(ui, limit, paint);
    });
}

fn page_frame(ui: &mut Ui) -> Frame {
    let dark = ui.visuals().dark_mode;
    let margin = if ui.available_width() > 650. { 28 } else { 14 };
    let style = ui.style_mut();
    for font in style.text_styles.values_mut() {
        font.size += 2.;
    }
    style.spacing.item_spacing = egui::vec2(8., if margin == 14 { 7. } else { 10. });
    style.spacing.button_padding = egui::vec2(8., 5.);
    let v = &mut style.visuals;
    if dark {
        v.faint_bg_color = Color32::from_rgb(20, 24, 31);
        v.code_bg_color = Color32::from_rgb(26, 31, 40);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1., Color32::from_rgb(43, 50, 62));
        v.override_text_color = Some(Color32::from_rgb(203, 212, 225));
        v.hyperlink_color = Color32::from_rgb(110, 192, 255);
    } else {
        v.faint_bg_color = Color32::WHITE;
        v.code_bg_color = Color32::from_rgb(242, 246, 251);
    }
    Frame::NONE.inner_margin(margin)
}

fn pull_url(s: &State, p: &Pull) -> String {
    format!("https://github.com/{}/pull/{}", s.repo, p.number)
}

fn title_row(ui: &mut Ui, s: &State, p: &Pull, copy: &mut CopyLabels) {
    let font = egui::FontId::proportional(if ui.available_width() > 500. {
        25.
    } else {
        22.
    });
    let link = |ui: &mut Ui| {
        ui.hyperlink_to(
            icon_label(ui, "arrow-square-out", "View on GitHub"),
            pull_url(s, p),
        )
        .context_menu(|ui| {
            if kit::menu_item(ui, "copy", "Copy PR link") {
                ui.ctx().copy_text(pull_url(s, p));
            }
        });
        if s.current_operation().is_none() && s.progress_visible() {
            crate::ui::progress::paint_spinner(ui, 14.);
        } else {
            ui.allocate_space(egui::Vec2::splat(14.));
        }
    };
    if ui.available_width() < 360. {
        copy.title(ui, &p.title, p.number, font);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), link);
        });
    } else {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            link(ui);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                copy.title(ui, &p.title, p.number, font);
            });
        });
    }
}

fn status_badge(ui: &mut Ui, icon: &str, status: &str, color: Color32) {
    Frame::NONE
        .fill(color.gamma_multiply(0.14))
        .corner_radius(12.)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(kit::action_label(ui, icon, status, color));
        });
}

fn header(ui: &mut Ui, s: &State, p: &Pull, event: &mut Option<Event>) {
    let mut copy = CopyLabels::new(ui, (&s.repo, p.number));
    title_row(ui, s, p, &mut copy);
    ui.horizontal_wrapped(|ui| {
        let (icon, status, color) = pull_badge(ui, p.status);
        status_badge(ui, icon, status, color);
        if let Some(d) = &s.details
            && !d.review.stale
        {
            review_status::badge(ui, d);
        }
        profile(ui, s, &p.author);
        let commits = if p.commit_total.max(p.commits.len()) == 1 {
            "commit"
        } else {
            "commits"
        };
        let count = p.commit_total.max(p.commits.len());
        ui.label(if p.status == PullStatus::Merged {
            format!("· {count} {commits} merged into")
        } else if p.status == PullStatus::Closed {
            format!("· {count} {commits} proposed for")
        } else {
            format!("wants to merge {count} {commits} into")
        });
        copy.branch(ui, &p.base_branch);
        ui.label("from");
        copy.branch(ui, &p.head_branch);
    });
    ui.add_space(7.);
    copy.feedback(ui);
    page_tabs(ui, s, p, event);
}

fn page_tabs(ui: &mut Ui, s: &State, p: &Pull, event: &mut Option<Event>) {
    let row = ui.horizontal_wrapped(|ui| {
        let compact = ui.available_width() < 420.;
        ui.spacing_mut().item_spacing.x = if compact { 4. } else { 18. };
        if compact {
            ui.spacing_mut().button_padding.x = 3.;
        }
        for (tab, icon, text) in [
            (PrTab::Overview, "book-open", "Overview".to_owned()),
            (
                PrTab::Commits,
                "git-commit",
                format!("Commits  {}", p.commit_total.max(p.commits.len())),
            ),
            (PrTab::Review, "chat-circle", "Review".to_owned()),
        ] {
            let selected = s.tab == tab;
            let mut label = if compact {
                egui::text::LayoutJob::simple_singleline(
                    text,
                    egui::TextStyle::Button.resolve(ui.style()),
                    Color32::PLACEHOLDER,
                )
            } else {
                icon_label(ui, icon, &text)
            };
            let color = ui.visuals().hyperlink_color;
            if selected {
                for section in &mut label.sections {
                    section.format.color = color;
                }
            }
            if tab == PrTab::Review && p.pending_count > 0 {
                let color = kit::AnnotationKind::Review.color(ui);
                let count = if compact {
                    format!(" {} ", p.pending_count)
                } else {
                    format!(" {} pending ", p.pending_count)
                };
                label.append(
                    &count,
                    5.,
                    egui::TextFormat {
                        color,
                        background: color.gamma_multiply(0.18),
                        font_id: egui::TextStyle::Small.resolve(ui.style()),
                        valign: egui::Align::Center,
                        ..Default::default()
                    },
                );
            }
            let mut atoms = egui::Atoms::new(label);
            if tab == PrTab::Review
                && let Some(d) = &s.details
                && !d.review.stale
            {
                review_status::dots(&mut atoms, d);
            }
            let response = ui
                .add(
                    egui::Button::new(atoms)
                        .gap(4.)
                        .frame(false)
                        .min_size(egui::vec2(0., 34.)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if selected {
                ui.painter().hline(
                    response.rect.x_range(),
                    response.rect.bottom(),
                    egui::Stroke::new(2., color),
                );
            }
            if response.clicked() {
                *event = Some(Event::SelectPrTab(tab));
            }
        }
    });
    ui.painter().hline(
        ui.max_rect().x_range(),
        row.response.rect.bottom() + 1.,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    ui.add_space(10.);
}

fn pr_access_prompt(ui: &mut Ui, s: &State, p: &Pull) -> Option<Event> {
    let mut event = None;
    let width = ui.available_width().min(500.);
    ui.vertical_centered(|ui| {
        ui.add_space(32.);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 0.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let size = egui::TextStyle::Body.resolve(ui.style()).size;
                let question = if s.author_awaiting_trust().is_some() {
                    "Trust this PR author?"
                } else {
                    "Review this PR once?"
                };
                ui.heading(RichText::new(question).strong().size((size * 2.).max(24.)));
                ui.add_space(8.);
                let repo_url = format!("https://github.com/{}", s.repo);
                ui.horizontal_wrapped(|ui| {
                    profile_link(ui, &p.author);
                    ui.label("opened");
                    ui.hyperlink_to(format!("PR #{}", p.number), format!("{repo_url}/pull/{}", p.number));
                    ui.label("in");
                    ui.hyperlink_to(&s.repo, repo_url);
                });
                ui.add_space(12.);
                ui.label("Other contributors may have added code. Review once uses syntax only. Trusting this author enables language servers for their PRs when you also trust the local project.");
                ui.add_space(16.);
                ui.spacing_mut().button_padding = egui::vec2(10., 7.);
                ui.spacing_mut().item_spacing.y = 8.;
                if let Some(author) = s.author_awaiting_trust() {
                    let label = format!("Trust PRs from @{} in this repository", author.handle);
                    if ui.add(egui::Button::new(icon_label(ui, "shield-check", &label)).wrap()).clicked() {
                        event = Some(Event::TrustAuthor);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.add(kit::button(icon_label(ui, "eye", "Review once"))).clicked() {
                        event = Some(Event::ReviewOnce);
                    }
                    if ui.add(kit::button(icon_label(ui, "arrow-left", "Back"))).clicked() {
                        event = Some(Event::Back);
                    }
                });
                ui.add_space(10.);
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Revoke trust in Settings →");
                    if ui.link("Trusted PR authors").clicked() {
                        event = Some(Event::Settings);
                    }
                });
            },
        );
    });
    event
}

fn pending_file(
    ui: &mut Ui,
    history: &mut HistoryControls<'_>,
    path: &str,
    started: Option<std::time::Instant>,
) {
    history.placeholder(ui, |ui| {
        ui.monospace(path);
        ui.label("diff");
        if started.is_some_and(|t| t.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY) {
            crate::ui::progress::paint_spinner(ui, 14.);
        }
    });
}

fn reload_review(ui: &mut Ui, event: &mut Option<Event>) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Saved on GitHub. Reload to see the changes.");
        if ui.add(kit::button("Reload PR")).clicked() {
            *event = Some(Event::ReloadReview);
        }
    });
}

fn review_event(viewer: &mut crate::ui::text_view::PatchState) -> Option<Event> {
    if viewer.take_range_retry() {
        return Some(Event::RetryRanges);
    }
    if let Some((index, text)) = viewer.take_edit() {
        return Some(Event::EditInline(index, text));
    }
    if let Some(index) = viewer.take_delete() {
        return Some(Event::DeleteInline(index));
    }
    if let Some(index) = viewer.take_toggle() {
        return Some(Event::ToggleThread(index));
    }
    if viewer.outgoing().is_some() {
        return Some(Event::SendLine);
    }
    None
}

fn project_viewer(s: &State) -> std::cell::RefMut<'_, crate::ui::text_view::PatchState> {
    let mut viewer = s.viewer.borrow_mut();
    viewer.project = s.project_index();
    viewer.interactive = viewer
        .project
        .as_ref()
        .and(s.source_index.analysis.interactive.as_ref())
        .map(std::sync::Arc::downgrade)
        .unwrap_or_default();
    viewer
}

fn file_page(ui: &mut Ui, s: &State, i: usize, history: &mut HistoryControls<'_>) -> Option<Event> {
    let mut event = None;
    let stale = s.details.as_ref().is_some_and(|d| d.review.stale);
    if stale || matches!(s.error, Some(Failure::Message(_))) {
        egui::Area::new(egui::Id::unique("review-error"))
            // Leave the document toolbar accessible while the notice is visible.
            .fixed_pos(ui.cursor().min + egui::vec2(0., 40.))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    if stale {
                        ui.add_enabled_ui(!s.writing && s.current_operation().is_none(), |ui| {
                            reload_review(ui, &mut event);
                        });
                    } else if let Some(Failure::Message(message)) = &s.error {
                        ui.colored_label(ui.visuals().error_fg_color, message);
                    }
                });
            });
    }
    if let Some(changes) = s.changes()
        && let Some(center) = changes.patches.get(i)
    {
        if matches!(center, super::SourceDocument::None) {
            pending_file(
                ui,
                history,
                &changes.files[i].path,
                s.document.started_for(i),
            );
            if let Some(message) = &s.document.error {
                ui.weak(message);
                if ui.add(kit::button("Retry")).clicked() {
                    event = Some(Event::File(i));
                }
            }
            return event;
        }
        let local = s
            .hunk
            .and_then(|h| changes.hunks.get(h))
            .map(|&(_, index)| index);
        let mut viewer = project_viewer(s);
        viewer.pull = s.number().unwrap_or_default();
        viewer.diff_mode();
        viewer.access = match s.current().map(|p| p.status) {
            None | Some(PullStatus::Unavailable) => ReviewAccess::ReadOnly,
            _ if s.current_operation().is_some() => ReviewAccess::ReadOnly,
            _ if s.commit.is_some() || stale || s.details.is_none() => ReviewAccess::ReadOnly,
            Some(PullStatus::Merged | PullStatus::Closed) => ReviewAccess::ImmediateOnly,
            _ if s.sending(super::reviews::Kind::Verdict) => ReviewAccess::Submitting,
            _ => ReviewAccess::PendingOrImmediate,
        };

        if let Some(target) = viewer.show_with_history(
            ui,
            history,
            (center, Some(&changes.files[i])),
            local,
            (&changes.revisions.before_oid, &changes.revisions.after_oid),
            &|login| {
                let url = s.details.as_ref()?.avatars.get(login)?;
                Some(s.pictures.textures.get(url)?.id())
            },
        ) {
            let start = changes.hunks.partition_point(|&(file, _)| file < i);
            event = Some(Event::Hunk {
                from: s.hunk,
                to: start + target,
            });
        }
        viewer.review_suggestion(
            ui.ctx(),
            &changes.files[i].path,
            changes.files[i].old_path.as_deref(),
            |draft| {
                use crate::ui::inline_annotations::RangeStatus;
                if changes.review_ranges.get().is_none() {
                    if s.details
                        .as_ref()
                        .is_some_and(|d| d.ranges.worker.is_some())
                    {
                        (RangeStatus::Loading, None)
                    } else {
                        (RangeStatus::Unavailable, None)
                    }
                } else if !changes.outside_patch(i, draft) {
                    (RangeStatus::Inline, None)
                } else if s.file_comments == super::file_comment::Policy::RequireHunk {
                    (
                        RangeStatus::Outside,
                        changes.ranges_for(i).and_then(|r| r.suggestion(draft)),
                    )
                } else {
                    (RangeStatus::File, None)
                }
            },
        );
        event = review_event(&mut viewer).or(event);
    } else {
        history.page(ui);
    }
    event
}

fn operation_progress(ui: &Ui, page: egui::Rect, job: &super::operations::Job) -> Option<Event> {
    let mut event = None;
    egui::Area::new(ui.make_persistent_id("pr-operation-progress"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::CENTER_CENTER)
        .fixed_pos(page.center())
        .constrain_to(page)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(16).show(ui, |ui| {
                ui.set_width((page.width() - 36.).clamp(0., 200.));
                ui.vertical_centered(|ui| {
                    crate::ui::progress::paint_spinner(ui, 32.);
                    ui.add_space(6.);
                    if job.gate.available() {
                        ui.strong("Checking pull request…");
                        ui.add_space(6.);
                        if ui.add(kit::button("Cancel")).clicked() {
                            event = Some(Event::CancelOperation);
                        }
                    } else {
                        ui.strong(job.progress());
                    }
                });
            });
        });
    event
}

fn page_errors(ui: &mut Ui, s: &State, p: &Pull, limit: f32, event: &mut Option<Event>) {
    if let Some((title, message)) = s
        .choices
        .get(&p.number)
        .and_then(|choice| choice.operation_error.as_ref())
    {
        page_column(ui, limit, |ui| {
            ui.colored_label(ui.visuals().error_fg_color, format!("{title}. {message}"));
        });
    }
    if let Some(Failure::Message(message)) = &s.error {
        page_column(ui, limit, |ui| {
            ui.colored_label(ui.visuals().error_fg_color, message);
            if s.details.is_none() && ui.add(kit::button("Retry")).clicked() {
                *event = Some(Event::RetryReview);
            }
        });
    }
}

#[cfg(any(test, feature = "storybook"))]
pub(in crate::ui) fn page(ui: &mut Ui, s: &State) -> Option<Event> {
    page_with_history(ui, s, &mut HistoryControls::default())
}

pub(in crate::ui) fn page_with_history(
    ui: &mut Ui,
    s: &State,
    history: &mut HistoryControls<'_>,
) -> Option<Event> {
    let Some(p) = s.current() else {
        history.page(ui);
        return None;
    };
    if s.request_awaiting_trust.is_some() {
        history.page(ui);
        return ScrollArea::vertical()
            .show(ui, |ui| pr_access_prompt(ui, s, p))
            .inner;
    }
    if let Some(target) = &s.browser.target {
        if let Some(center) = &s.browser.center
            && let Some(oid) = s.snapshot_oid()
        {
            let mut viewer = project_viewer(s);
            viewer.pull = p.number;
            viewer.file_mode();

            let change = s
                .changes()
                .and_then(|changes| changes.files.iter().find(|file| file.path == target.path));
            viewer.show_with_history(ui, history, (center, change), None, (oid, oid), &|_| None);
        } else {
            history.placeholder(ui, |ui| {
                ui.monospace(&target.path);
            });
            if s.needs_changes()
                && let Some(Failure::Message(msg)) = &s.error
            {
                ui.weak(msg);
                return ui
                    .add(kit::button("Retry"))
                    .clicked()
                    .then_some(Event::RetryReview);
            }
            if let Some(error) = s.browser.error.or(s.source_index.error) {
                ui.weak(error);
            }
        }
        return None;
    }
    if let Some(view) = &s.visit.pending {
        pending_file(
            ui,
            history,
            &view.path,
            s.started.filter(|_| s.worker.is_some()),
        );
        if let Some(Failure::Message(msg)) = &s.error {
            ui.weak(msg);
            return ui
                .add(kit::button("Retry"))
                .clicked()
                .then_some(Event::RetryReview);
        }
        return None;
    }
    if let Some(i) = s.file {
        return file_page(ui, s, i, history);
    }
    history.page(ui);
    if s.commit.is_some() {
        let back = ui.add(kit::button("Back to commits")).clicked();
        if let Some(Failure::Message(msg)) = &s.error {
            ui.colored_label(ui.visuals().error_fg_color, msg);
            if ui.add(kit::button("Retry")).clicked() {
                return Some(Event::RetryReview);
            }
        } else if s.worker.is_some() {
            if s.progress_visible() {
                crate::ui::progress::paint_spinner(ui, 14.);
            }
        } else {
            ui.weak("No changed files.");
        }
        return back.then_some(Event::SelectPrTab(PrTab::Commits));
    }
    tab_page(ui, s, p)
}

fn tab_page(ui: &mut Ui, s: &State, p: &Pull) -> Option<Event> {
    use crate::settings::PrPageWidth;

    let mut event = None;
    let page = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    // Paint the viewport independently of the scrollable content's height.
    let background = if ui.visuals().dark_mode {
        Color32::from_rgb(15, 18, 23)
    } else {
        Color32::from_rgb(248, 250, 252)
    };
    ui.painter().rect_filled(page, 0., background);
    let limit = match s.page_width {
        PrPageWidth::Auto => (ui.available_width() * 0.75).clamp(1080., 1440.),
        PrPageWidth::Custom => f32::from(s.custom_page_width),
        PrPageWidth::Full => ui.available_width(),
    };
    ui.add_enabled_ui(
        s.current_operation().is_none() && (!s.writing || !s.writes.is_empty()),
        |ui| {
            page_errors(ui, s, p, limit, &mut event);
            ScrollArea::vertical()
                // The tab scopes this ID. Starting a worker must not reset the viewport.
                .id_salt(("pull-page", &s.repo, p.number, s.tab))
                .show(ui, |ui| {
                    page_content(ui, limit, |ui| {
                        header(ui, s, p, &mut event);
                        if s.details.as_ref().is_some_and(|d| d.review.stale) {
                            reload_review(ui, &mut event);
                        }
                        if s.tab == PrTab::Commits {
                            event = commit_rows(ui, s, p, s.selected.unwrap_or_default())
                                .or(event.take());
                            return;
                        }
                        let Some(d) = s.details.as_ref() else {
                            return;
                        };
                        if s.tab == PrTab::Review {
                            review_page(ui, s, p, d, &mut event);
                        } else {
                            overview(ui, s, p, d, &mut event);
                        }
                    });
                });
        },
    );
    if let Some(job) = s.current_operation()
        && job.visible()
    {
        return operation_progress(ui, page, job);
    }
    event
}

#[cfg(test)]
mod tests {
    use super::{State, page, pr_sidebar};
    #[test]
    fn review_git_shows_branch_comparison_commits_and_exit() {
        let s = State::sample();
        let rows = labels(560., |ui| {
            super::review_header(ui, &s);
            super::review_git(ui, &s, 0.5);
        });
        for text in [
            "PR #248",
            "Working tree",
            "diff-shortcuts → main",
            "Bind navigation keys",
        ] {
            assert!(
                rows.iter().any(|s| s.contains(text)),
                "{text} missing from {rows:?}"
            );
        }
    }
    #[test]
    fn trust_prompt_emphasizes_the_question_and_fits_narrow_pages() {
        let state = State::pr_access_sample();
        let rows = shapes(|ui| {
            page(ui, &state);
        });
        assert!(
            rows.iter()
                .any(|row| matches!(&row.shape, egui::Shape::Text(text)
            if text.galley.text().contains("Trust this PR author?")
                && text.galley.job.sections.iter().any(|part| part.format.font_id.size >= 24.)))
        );
        for width in [260., 820.] {
            let texts = labels(width, |ui| {
                page(ui, &state);
            });
            for label in ["@maya", "acme/reviewable", "PR #248", "Trusted PR authors"] {
                assert!(
                    texts.iter().any(|s| s == label),
                    "{label} missing in {texts:?}"
                );
            }
            for icon in ["shield-check", "eye", "arrow-left"] {
                let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0;
                assert!(texts.iter().any(|s| s.contains(glyph)), "missing {icon}");
            }
        }
    }

    #[test]
    fn pr_commit_wait_does_not_paint_the_pr_header() {
        let mut state = State::sample();
        state.handle(
            super::Event::Commit(0, 0, crate::ui::commits::CommitClick::Single),
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        let rows = labels(700., |ui| {
            page(ui, &state);
        });
        assert!(!rows.iter().any(|s| s.contains("Add keyboard shortcuts")));
        assert!(!rows.iter().any(|s| s.contains("Loading commit")));
    }

    #[test]
    fn pr_startup_shows_access_check() {
        let rows = labels(320., |ui| {
            pr_sidebar(ui, &State::default(), 0.5);
        });
        assert!(rows.iter().any(|s| s.contains("Checking GitHub access")));
        assert_eq!(rows, ["Checking GitHub access…"]);
    }

    #[test]
    fn pr_check_rows_show_each_status_icon() {
        for (status, icon) in [
            ("SUCCESS", "check-circle"),
            ("FAILURE", "x-circle"),
            ("PENDING", "minus-circle"),
        ] {
            let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0;
            let check = super::Check {
                name: "CI".into(),
                status: status.into(),
                url: None,
            };
            let rows = labels(320., |ui| super::check_row(ui, &check));
            assert!(rows.iter().any(|s| s.contains(glyph)), "{status}: {rows:?}");
        }
    }

    #[test]
    fn failed_check_precedes_success_and_opens_its_own_job() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let checks = [
            super::Check {
                name: "Format".into(),
                status: "SUCCESS".into(),
                url: None,
            },
            super::Check {
                name: "Test Windows".into(),
                status: "FAILURE".into(),
                url: Some("https://ci.example.com/job/7".parse().unwrap()),
            },
        ];
        let paint = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(188., 300.),
                    )),
                    ..Default::default()
                },
                |ui| super::check_rows(ui, &checks),
            );
            output.textures_delta.clear();
            output
        };
        let output = paint(vec![]);
        let position = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!(position("Test Windows").y < position("Format").y);
        let click = |pos| {
            paint(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            paint(vec![button(true)]);
            paint(vec![button(false)])
                .platform_output
                .commands
                .into_iter()
                .find_map(|cmd| match cmd {
                    egui::OutputCommand::OpenUrl(link) => Some(link.url),
                    _ => None,
                })
        };
        assert_eq!(
            click(position("Failed")).as_deref(),
            Some("https://ci.example.com/job/7")
        );
        assert_eq!(click(position("Passed")), None);
    }

    #[test]
    fn pr_commit_range_marks_its_endpoints() {
        use crate::ui::commits::CommitClick;
        let mut state = State::sample();
        let ctx = egui::Context::default();
        for (i, click) in [(0, CommitClick::Single), (2, CommitClick::RangeCompare)] {
            state.handle(
                super::Event::Commit(0, i, click),
                &ctx,
                std::path::Path::new("."),
            );
        }
        let rows = labels(650., |ui| {
            super::commit_rows(ui, &state, &state.list[0], 0);
        });
        assert!(rows.iter().any(|s| s.contains("Base · f0f0abc")));
        assert!(rows.iter().any(|s| s.contains("Head · 807a981")));
    }
    fn shapes(paint: impl Fn(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
        shapes_at(0., paint)
    }

    fn shapes_at(time: f64, paint: impl Fn(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
        shapes_at_width(345., time, paint)
    }

    fn shapes_at_width(
        width: f32,
        time: f64,
        paint: impl Fn(&mut egui::Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 800.),
                )),
                ..Default::default()
            },
            |ui| paint(ui),
        );
        let result = std::mem::take(&mut out.shapes);
        out.drop_without_applying_deltas();
        result
    }

    #[test]
    fn changed_files_cancel_stops_only_the_clicked_load_and_allows_retry() {
        use std::sync::{Arc, atomic::Ordering};
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let mut state = State::sample();
        state.details = None;
        state.generation = 7;
        let (progress, phases) = std::sync::mpsc::channel();
        state.phases = Some(phases);
        state.started = std::time::Instant::now().checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY);
        let (tx, rx) = std::sync::mpsc::channel();
        let flag = Arc::default();
        state.worker = Some(crate::ui::worker::Worker::fixture(Arc::clone(&flag), rx));
        progress.send(crate::timing::Phase::Checking).unwrap();
        progress.send(crate::timing::Phase::Fetch).unwrap();
        state.poll_review(&ctx, &[]);
        assert!(
            labels(200., |ui| {
                super::changed(ui, &state);
            })
            .iter()
            .any(|s| s == "Fetching Git objects…")
        );
        let frame = |events| {
            let mut event = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(200., 88.),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| event = super::changed(ui, &state))
                .drop_without_applying_deltas();
            event
        };
        assert_eq!(frame(vec![]), None);
        let pos = egui::pos2(100., 66.);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let cancel = frame(vec![
            egui::Event::PointerMoved(pos),
            click(true),
            click(false),
        ])
        .unwrap();
        assert_eq!(cancel, super::Event::CancelChanges(7));
        state.handle(super::Event::CancelChanges(6), &ctx, root);
        assert!(!flag.load(Ordering::Relaxed));
        state.handle(cancel.clone(), &ctx, root);
        assert!(flag.load(Ordering::Relaxed));
        assert!(tx.send(Err(super::Failure::SignIn)).is_err());
        assert!(progress.send(crate::timing::Phase::Changes).is_err());
        assert!(!state.progress_visible());
        assert!(
            labels(640., |ui| {
                page(ui, &state);
            })
            .iter()
            .any(|s| s == "Retry")
        );
        state.handle(super::Event::RetryReview, &ctx, root);
        state.handle(cancel, &ctx, root);
        assert!(state.worker.is_some() && state.error.is_none());
    }

    #[test]
    fn cancelled_comparison_retries_with_restored_browser_target() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let mut state = State::sample();
        state.load_commit(
            0,
            super::CommitSelection::One {
                oid: "f0f0abc".into(),
            },
            &ctx,
        );
        let file = crate::shell::PullFile {
            path: "README.md".into(),
            line: 4,
            span: None,
        };
        state.browse(file.clone());
        state.handle(super::Event::CancelChanges(state.generation), &ctx, root);
        assert!(
            labels(640., |ui| {
                page(ui, &state);
            })
            .iter()
            .any(|s| s == "Retry")
        );
        let rows = labels(200., |ui| {
            super::changed(ui, &state);
        });
        assert!(rows.iter().any(|s| s == "Retry loading files"));
        assert!(!rows.iter().any(|s| s == "No changed files."));
        state.handle(super::Event::RetryReview, &ctx, root);
        assert_eq!(state.browser.target.as_ref(), Some(&file));
        assert!(state.loading_changes());
    }

    #[test]
    fn changed_files_column_shows_progress_on_the_first_frame() {
        let mut state = State::sample();
        let details = state.details.take();
        let (_tx, rx) = std::sync::mpsc::channel();
        state.worker = Some(crate::ui::worker::Worker::fixture(
            std::sync::Arc::default(),
            rx,
        ));
        let paint = |s: &State| {
            shapes(|ui| {
                pr_sidebar(ui, s, 0.5);
            })
        };
        let loading = |row: &egui::epaint::ClippedShape| {
            matches!(&row.shape, egui::Shape::Text(t)
                if t.galley.text() == "Loading changed files…" && t.pos.y > 400.)
        };
        // Keep elapsed time at zero even if font setup takes a long time.
        state.started = std::time::Instant::now().checked_add(std::time::Duration::from_secs(60));
        assert!(!state.progress_due());
        let pending = paint(&state);
        assert!(
            pending.iter().any(loading),
            "missing changed files progress"
        );
        let cancel = pending
            .iter()
            .find_map(|row| match &row.shape {
                egui::Shape::Text(t) if t.galley.text() == "Cancel" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("cancel in lower pane");
        assert!((cancel.x - 172.5).abs() < 3. && (cancel.y - 625.).abs() < 12.);
        let bars = |time| {
            shapes_at(time, |ui| {
                pr_sidebar(ui, &state, 0.5);
            })
            .into_iter()
            .filter_map(|row| match row.shape {
                egui::Shape::Rect(r)
                    if r.rect.top() > 400. && (r.rect.height() - 6.).abs() < 0.01 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let early = bars(0.4);
        let late = bars(0.8);
        assert_eq!(early.len(), 2);
        assert_eq!(late.len(), 2);
        assert_eq!(early[0], late[0]);
        assert!((early[0].center().x - 172.5).abs() < 1.);
        assert!((early[0].center().y - 602.).abs() < 5.);
        assert!(early[1].left() < late[1].left());

        // A commit request starts with an empty placeholder.
        state.commit = Some((
            super::CommitSelection::One {
                oid: "f0f0abc".into(),
            },
            super::super::Changes::default(),
        ));
        assert!(paint(&state).iter().any(loading));
        state.commit = None;
        let worker = state.worker.take();
        assert!(!paint(&state).iter().any(loading));

        // Cached files stay usable even if a refresh is still running.
        state.worker = worker;
        state.details = details;
        let loaded = paint(&state);
        assert!(!loaded.iter().any(loading));
        assert!(loaded.iter().any(|row| matches!(&row.shape,
            egui::Shape::Text(t) if t.galley.text().starts_with("Changed files (2)") && t.pos.x >= 6.)),
            "missing inset changed files heading");

        // Posting a comment on a loaded, empty PR must not imply a file download.
        state.details = Some(Box::default());
        state.writing = true;
        let empty = paint(&state);
        assert!(!empty.iter().any(loading));
        assert!(empty.iter().any(|row| matches!(&row.shape,
            egui::Shape::Text(t) if t.galley.text() == "No changed files.")));
    }

    #[test]
    fn pr_authors_align_across_drafts_numbers_and_filters() {
        let mut s = State::list_sample();
        s.list[0].number = 12345;
        s.list[7].number = 7;
        let positions = |state: &State| {
            shapes(|ui| {
                super::list(ui, state);
            })
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) if matches!(t.galley.text(), "fangpenlin" | "Draft") => {
                    Some((
                        t.galley.text().to_owned(),
                        t.pos.x,
                        t.pos.x + t.galley.rect.width(),
                    ))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let rows = positions(&s);
        assert_eq!(rows.len(), 9);
        let x = rows[0].1;
        assert!(
            rows[..8]
                .iter()
                .all(|(name, left, _)| name == "fangpenlin" && (left - x).abs() < 1.),
            "{rows:?}"
        );
        assert_eq!(rows[8].0, "Draft");
        assert!(rows[8].1 > rows[7].2);
        s.set_filter("warm".into());
        let filtered = positions(&s);
        assert_eq!(filtered.len(), 2);
        assert!((filtered[0].1 - x).abs() < 1.);
    }

    #[test]
    fn pr_list_aligns_short_and_truncated_titles() {
        let mut s = State::sample();
        s.list[0].pending_count = 1;
        s.list[0].title = "Restore #110 — View-only review and isolated Rust analysis".into();
        s.list.push(super::Pull {
            number: 107,
            title: "Provide inline code annotations and follow-up conversations in Storybook"
                .into(),
            ..Default::default()
        });
        s.list.push(super::Pull {
            number: 51,
            title: "Release".into(),
            ..Default::default()
        });
        let rows = shapes(|ui| {
            super::list(ui, &s);
        });
        let starts: Vec<_> = rows
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t)
                    if ["Restore", "Provide", "Release"]
                        .iter()
                        .any(|title| t.galley.text().contains(title)) =>
                {
                    Some(t.pos.x)
                }
                _ => None,
            })
            .collect();
        assert_eq!(starts.len(), 3);
        assert!(
            starts.iter().all(|x| (x - starts[0]).abs() < 1.),
            "{starts:?}"
        );
    }

    #[test]
    fn reload_notice_leaves_file_history_accessible() {
        use crate::shell::{TabStrip, ViewKind};
        let mut state = State::sample();
        state.select_file(1);
        state.details.as_mut().unwrap().review.stale = true;
        let tabs = TabStrip::new(crate::ui::fixtures::view(
            "src/lib.rs",
            ViewKind::File,
            0,
            "",
        ));
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut top = 0.;
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                top = ui.cursor().top();
                let mut history = super::HistoryControls::new(&tabs);
                super::file_page(ui, &state, 1, &mut history);
            })
            .drop_without_applying_deltas();
        }
        let notice = ctx
            .memory(|m| m.area_rect(egui::Id::unique("review-error")))
            .unwrap();
        assert!(notice.top() >= top + 40., "{notice:?}");
    }

    #[test]
    fn changed_files_scroll_tracks_global_pull_hunk_without_revealing_it() {
        let mut s = State::sample();
        let changes = std::sync::Arc::get_mut(&mut s.details.as_mut().unwrap().changes).unwrap();
        changes.patches.pop();
        changes.hunks.retain(|&(file, _)| file == 0);
        let context = " kept\n".repeat(54);
        changes.add_patch(&format!(
            "@@ -1,111 +1,111 @@\n-old\n+first\n{context}-old\n+middle\n{context}-old\n+last\n"
        ));
        s.select_file(1);
        assert_eq!(s.hunk, Some(2));
        let ctx = egui::Context::default();
        for frame in 0..24 {
            if frame == 12 {
                assert_eq!(s.hunk, Some(3));
            }
            if frame == 13 {
                // Next wins over the remaining smooth wheel motion.
                s.step(crate::ui::nav::NavKey::J);
                assert_eq!(s.hunk, Some(4));
            }
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 720.),
                )),
                time: Some(f64::from(frame) * 0.05),
                ..Default::default()
            };
            if frame == 2 || frame == 12 {
                input
                    .events
                    .push(egui::Event::PointerMoved(egui::pos2(200., 300.)));
                input.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., if frame == 2 { -720. } else { 180. }),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            ctx.run_ui(input, |ui| {
                if let Some(event) = super::file_page(
                    ui,
                    &s,
                    1,
                    &mut crate::ui::tab_bar::HistoryControls::default(),
                ) {
                    s.handle(event, &ctx, std::path::Path::new("."));
                    assert!(!s.viewer.borrow().reveal);
                }
            })
            .drop_without_applying_deltas();
        }
        assert_eq!(s.hunk, Some(4));
    }

    #[test]
    fn queued_hunk_update_yields_to_navigation_across_files() {
        let mut s = State::sample();
        s.select_file(1);
        let delayed = super::Event::Hunk {
            from: s.hunk,
            to: 3,
        };
        s.step(crate::ui::nav::NavKey::K);
        s.handle(
            delayed,
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        assert_eq!((s.file, s.hunk), (Some(0), Some(1)));
    }

    #[test]
    fn selected_hunk_keeps_a_visible_border_after_the_flash() {
        let mut s = State::sample();
        s.step(crate::ui::nav::NavKey::J);
        for split in [false, true] {
            s.viewer.get_mut().split = split;
            s.viewer.get_mut().reveal = true;
            let border = |time| {
                let shapes = shapes_at(time, |ui| {
                    page(ui, &s);
                });
                let center = |line: &str| {
                    shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(t) if t.galley.text().trim() == line => {
                                Some(t.pos + t.galley.rect.center().to_vec2())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {line} in split={split}"))
                };
                let selected = center("new");
                let other = center("next");
                shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(r)
                            if !r.stroke.is_empty()
                                && r.rect.contains(selected)
                                && !r.rect.contains(other) =>
                        {
                            Some((r.rect, r.stroke))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        panic!("missing selected hunk border, split={split}, time={time}")
                    })
            };
            let (arrival, flash) = border(0.);
            let (resting, idle) = border(5.);
            // The split rail can change width while the same rows stay selected.
            assert_eq!(arrival.y_range(), resting.y_range());
            assert!(flash.width > idle.width && flash.color.a() > idle.color.a());
        }
    }
    #[test]
    fn pr_changes_use_the_standard_diff_controls() {
        let mut state = State::sample();
        state.step(crate::ui::nav::NavKey::J);
        let texts = labels(800., |ui| {
            page(ui, &state);
        });
        for label in ["src/nav.rs", "Unified", "Split", "new"] {
            assert!(
                texts.iter().any(|s| s == label),
                "{label} missing: {texts:?}"
            );
        }
    }

    #[test]
    fn split_patch_paints_both_sides_with_shared_note_controls() {
        let mut state = State::sample();
        state.select_file(0);
        state.viewer.get_mut().split = true;
        let texts = labels(800., |ui| {
            page(ui, &state);
        });
        assert!(
            !texts
                .iter()
                .any(|s| matches!(s.as_str(), "Previous hunk" | "Next hunk"))
        );
        for label in ["old", "new"] {
            assert!(
                texts.iter().any(|s| s == label),
                "{label} missing: {texts:?}"
            );
        }
        assert!(!texts.iter().any(|s| s.contains("Note on this file")));
    }

    fn labels(width: f32, paint: impl Fn(&mut egui::Ui)) -> Vec<String> {
        labels_at_size(width, 1000., paint)
    }

    fn labels_at_size(width: f32, height: f32, paint: impl Fn(&mut egui::Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, height),
                )),
                ..Default::default()
            },
            |ui| paint(ui),
        );
        output.textures_delta.clear();
        let mut labels = Vec::new();
        let mut prev = None;
        for shape in &output.shapes {
            if let egui::Shape::Text(t) = &shape.shape {
                let right = t.pos.x + t.galley.rect.right();
                if t.galley.text().contains("Prev hunk") {
                    prev = Some(t.pos.y);
                }
                if t.galley.text().contains("Next hunk") && prev.is_some() {
                    assert_eq!(prev, Some(t.pos.y));
                    assert!(right > width - 20.);
                }
                assert!(
                    right <= width + 1.,
                    "{} overflows {width} at {right}",
                    t.galley.text()
                );
                labels.push(t.galley.text().to_owned());
            }
        }
        output.drop_without_applying_deltas();
        labels
    }

    #[test]
    fn partial_check_results_do_not_claim_all_passed() {
        let mut state = State::sample();
        let d = state.details.as_mut().unwrap();
        d.check_total = 101;
        d.check_state = "FAILURE".into();
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(
            texts
                .iter()
                .any(|s| s.contains("FAILURE") && s.contains("4 of 101"))
        );
        assert!(!texts.iter().any(|s| s.contains("All 4 checks passed")));
    }

    #[test]
    fn copying_the_number_in_a_wrapped_title_confirms_then_dismisses() {
        use egui::{Event, OutputCommand, PointerButton, RawInput, Shape};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let state = State::sample();
        let frame = |state: &State, time, events| {
            let mut out = ctx.run_ui(
                RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(330., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    page(ui, state);
                },
            );
            out.textures_delta.clear();
            out
        };
        let find = |out: &egui::FullOutput, suffix: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().ends_with(suffix) => {
                    Some(t.galley.rows.last()?.rect().translate(t.pos.to_vec2()))
                }
                _ => None,
            })
        };
        let idle = frame(&state, 0., vec![]);
        let title = find(&idle, "#248").unwrap();
        let pointer = title.right_center() - egui::vec2(10., 0.);
        let hovered = frame(&state, 0.2, vec![Event::PointerMoved(pointer)]);
        let icon = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
        let pos = find(&hovered, &icon("copy"))
            .expect("copy PR number")
            .center();
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let clicked = frame(
            &state,
            0.3,
            vec![Event::PointerMoved(pos), click(true), click(false)],
        );
        assert!(
            clicked
                .platform_output
                .commands
                .iter()
                .any(|c| matches!(c, OutputCommand::CopyText(value) if value == "248"))
        );
        let confirmed = frame(&state, 0.55, vec![]);
        assert!(find(&confirmed, &icon("check")).is_some());
        assert!(find(&confirmed, "Copied #248").unwrap().center().y > 600.);
        assert_eq!(find(&confirmed, "#248").unwrap(), title);
        let mut other = State::sample();
        other.repo = "another/repo".into();
        let switched = frame(&other, 0.65, vec![]);
        assert!(find(&switched, "Copied #248").is_none());
        let done = frame(&state, 4., vec![Event::PointerGone]);
        assert!(find(&done, "Copied #248").is_none());
    }

    fn branch_alpha(out: &egui::FullOutput, name: &str) -> Vec<u8> {
        let row = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(&t.galley.rows[0]),
                _ => None,
            })
            .expect("branch label");
        row.visuals
            .mesh
            .vertices
            .iter()
            .map(|v| v.color.a())
            .collect()
    }

    #[test]
    fn branch_copy_appears_on_hover_and_copies_the_full_ref() {
        use egui::{Event, OutputCommand, PointerButton, RawInput, Shape};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let state = State::long_branch_sample();
        let long = &state.list[0].head_branch;
        let frame = |events| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(360., 1000.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    page(ui, &state);
                },
            );
            out.textures_delta.clear();
            out
        };
        let text_rect = |out: &egui::FullOutput, label: &str| {
            out.shapes.iter().find_map(|shape| match &shape.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            })
        };
        let icon = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
        for name in ["main", long.as_str()] {
            let idle = frame(vec![Event::PointerMoved(egui::Pos2::ZERO)]);
            assert!(text_rect(&idle, &icon).is_none());
            let branch = text_rect(&idle, name).unwrap();
            if name == long {
                assert!(idle.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == name && t.galley.elided)));
            }
            let pill = |out: &egui::FullOutput| {
                out.shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Rect(r) if r.rect.contains_rect(branch) => Some(r.rect),
                        _ => None,
                    })
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .expect("branch pill")
            };
            let alpha = |out| branch_alpha(out, name);
            let entering = frame(vec![Event::PointerMoved(branch.center())]);
            for _ in 0..8 {
                frame(vec![]);
            }
            let hovered = frame(vec![]);
            let faded = alpha(&hovered);
            assert!(faded.contains(&0) && faded.iter().any(|&a| a > 0 && a < 255));
            assert_ne!(alpha(&entering), alpha(&idle));
            assert_ne!(alpha(&entering), faded);
            let copy = text_rect(&hovered, &icon).expect("copy inside branch pill");
            assert_eq!(pill(&idle), pill(&hovered));
            assert!(pill(&idle).contains_rect(copy));
            assert!((pill(&idle).center().x - branch.center().x).abs() < 1.);
            assert!(copy.intersects(branch));
            let pos = copy.center();
            let over_button = frame(vec![Event::PointerMoved(pos)]);
            assert_eq!(text_rect(&over_button, &icon), Some(copy));
            assert_eq!(text_rect(&over_button, name), Some(branch));
            let click = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let clicked = frame(vec![click(true), click(false)]);
            assert!(
                clicked.platform_output.commands.iter().any(
                    |command| matches!(command, OutputCommand::CopyText(text) if text == name)
                )
            );
            let confirmed = frame(vec![]);
            assert!(text_rect(&confirmed, &format!("Copied {name}")).is_some());
            frame(vec![Event::PointerMoved(egui::Pos2::ZERO)]);
            for _ in 0..8 {
                frame(vec![]);
            }
            assert_eq!(alpha(&frame(vec![])), alpha(&idle));
        }
    }

    #[test]
    fn cancelled_merge_keeps_the_overview_scroll_position() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        let frame = |state: &State, scroll: f32| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640., 320.),
                    )),
                    events: vec![egui::Event::PointerMoved(egui::pos2(120., 120.))],
                    ..Default::default()
                },
                |ui| {
                    ui.input_mut(|i| i.smooth_scroll_delta.y = scroll);
                    page(ui, state);
                },
            );
            let top = out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text().contains("#248") => Some(t.pos.y),
                _ => None,
            });
            out.drop_without_applying_deltas();
            top.unwrap()
        };
        frame(&state, 0.);
        let initial = frame(&state, -12.);
        let scrolled = frame(&state, 0.);
        assert!(scrolled < initial);
        for action in [
            super::Event::Confirm,
            super::Event::Merge,
            super::Event::CancelOperation,
        ] {
            state.handle(action, &ctx, std::path::Path::new("."));
            assert_eq!(frame(&state, 0.), scrolled);
        }
    }

    #[test]
    fn merge_overlay_centers_on_the_page_and_only_offers_cancel_before_submission() {
        let ctx = egui::Context::default();
        let state = State::merging_sample();
        let frame = |events| {
            let mut event = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960., 640.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal_top(|ui| {
                        ui.add_space(240.);
                        ui.vertical(|ui| event = page(ui, &state));
                    });
                },
            );
            let position = |label: &str| {
                out.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
            };
            let result = (position("Cancel"), position("Merging pull request…"), event);
            out.drop_without_applying_deltas();
            result
        };
        frame(vec![]);
        let pos = frame(vec![]).0.expect("Cancel in the merge overlay");
        assert!(
            (pos.x - 600.).abs() < 10. && (pos.y - 320.).abs() < 60.,
            "{pos:?}"
        );
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let clicked = frame(vec![
            egui::Event::PointerMoved(pos),
            click(true),
            click(false),
        ]);
        assert_eq!(clicked.2, Some(super::Event::CancelOperation));
        assert!(state.current_operation().unwrap().gate.claim());
        let submitted = frame(vec![]);
        assert!(submitted.0.is_none() && submitted.1.is_some());
    }

    #[test]
    fn overview_has_one_title_and_an_external_link() {
        let state = State::sample();
        let (icon, _) = crate::ui::kit::phosphor_icon("arrow-square-out").unwrap();
        for width in [330., 960.] {
            let texts = labels(width, |ui| {
                page(ui, &state);
            });
            assert!(!texts.iter().any(|s| s.contains("#248 Overview")));
            assert!(
                texts
                    .iter()
                    .any(|s| s.contains(icon) && s.contains("View on GitHub"))
            );
            assert_eq!(texts.iter().filter(|s| s.contains("#248")).count(), 1);
        }
    }

    #[test]
    fn review_status_keeps_mixed_decisions_separate_from_pending_comments() {
        let mut state = State::review_sample();
        let reviews = &mut state.details.as_mut().unwrap().reviews;
        reviews.push(("sasha".into(), "CHANGES_REQUESTED".into()));
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().any(|s| s.ends_with("Changes requested")));
        assert!(texts.iter().any(|s| s.ends_with("Approved")));
        assert!(texts.iter().any(|s| s == "@sasha"));
        assert!(
            texts
                .iter()
                .any(|s| s.contains("Review") && s.contains("2 pending"))
        );
        state.tab = super::PrTab::Commits;
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().any(|s| s.ends_with("Changes requested")));
        assert!(
            !texts
                .iter()
                .any(|s| s == "@sasha" || s.ends_with("1 approval"))
        );
    }

    #[test]
    fn review_status_distinguishes_unloaded_empty_and_comment_only() {
        let mut state = State::sample();
        state.tab = super::PrTab::Review;
        let paint = |s: &State| {
            labels(700., |ui| {
                page(ui, s);
            })
        };
        assert!(paint(&state).iter().any(|s| s.ends_with("1 approval")));
        state.details.as_mut().unwrap().reviews[0].1 = "COMMENTED".into();
        let comments = paint(&state);
        assert!(comments.iter().any(|s| s.ends_with("Commented")));
        assert!(
            !comments
                .iter()
                .any(|s| s.ends_with("No reviews") || s.ends_with("1 approval"))
        );
        state.details.as_mut().unwrap().reviews.clear();
        let empty = paint(&state);
        assert!(empty.iter().any(|s| s.ends_with("No reviews")));
        assert!(!empty.iter().any(|s| s == "Review details"));
        state.details = None;
        assert!(!paint(&state).iter().any(|s| s.ends_with("No reviews")));
    }

    #[test]
    fn review_status_does_not_shrink_scroll_areas_in_wide_layout() {
        let mut state = State::review_sample();
        let review = &mut state.details.as_mut().unwrap().review;
        review.pending_comments[0].body = "Long comment line\n".repeat(30);
        review.summary = "Long summary line\n".repeat(30);
        for width in [819., 820., 960.] {
            let output = shapes_at_width(width, 0., |ui| {
                super::review_page(
                    ui,
                    &state,
                    &state.list[0],
                    state.details.as_ref().unwrap(),
                    &mut None,
                );
            });
            for (prefix, min_height) in [("Long comment", 200.), ("Long summary", 110.)] {
                let clip = output
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().starts_with(prefix) => {
                            Some(shape.clip_rect)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    clip.height() >= min_height,
                    "{prefix} clipped at {width}: {clip:?}"
                );
            }
        }
    }

    #[test]
    fn review_status_requires_reload_instead_of_showing_stale_approvals() {
        let mut state = State::sample();
        state.details.as_mut().unwrap().review.stale = true;
        for tab in [
            super::PrTab::Review,
            super::PrTab::Overview,
            super::PrTab::Commits,
        ] {
            state.tab = tab;
            let texts = labels(960., |ui| {
                page(ui, &state);
            });
            assert!(!texts.iter().any(|s| s.ends_with("1 approval")
                || s.ends_with("Approved")
                || s == "1 approving review"
                || s == "Ready to merge"
                || s == "Review details"));
            assert_eq!(texts.iter().filter(|s| *s == "Reload PR").count(), 1);
            let tabs = shapes(|ui| {
                super::page_tabs(ui, &state, &state.list[0], &mut None);
            });
            assert!(
                !tabs
                    .iter()
                    .any(|s| matches!(s.shape, egui::Shape::Circle(_)))
            );
        }
    }

    #[test]
    fn review_status_does_not_claim_approval_for_partial_results() {
        let mut state = State::sample();
        state.tab = super::PrTab::Review;
        state.details.as_mut().unwrap().review_total = 101;
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().any(|s| s.ends_with("101 reviews")));
        assert!(texts.iter().any(|s| s == "+100"));
        assert!(texts.iter().any(|s| s.contains("Showing 1 of 101 reviews")));
        assert!(!texts.iter().any(|s| s.ends_with("1 approval")));
    }

    #[test]
    fn short_pull_pages_fill_the_tab_below_the_content() {
        let mut state = State::sample();
        state.details.as_mut().unwrap().comments.clear();
        for tab in [
            super::PrTab::Overview,
            super::PrTab::Commits,
            super::PrTab::Review,
        ] {
            state.tab = tab;
            let output = shapes_at_width(1800., 0., |ui| {
                page(ui, &state);
            });
            assert!(
                output.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT
                        && r.rect.intersect(shape.clip_rect).contains_rect(egui::Rect::from_min_max(
                            egui::pos2(1., 1.), egui::pos2(1799., 799.)))
                )),
                "{tab:?} background ends before the bottom of the tab"
            );
        }
    }

    #[test]
    fn wide_pull_pages_center_the_header_and_stop_stretching() {
        let mut state = State::sample();
        state.sync_pull_settings(&crate::settings::UserSettings::default());
        for tab in [
            super::PrTab::Overview,
            super::PrTab::Commits,
            super::PrTab::Review,
        ] {
            state.tab = tab;
            let (left, right) = header_edges(&state, 1600.);
            let (wide_left, wide_right) = header_edges(&state, 1800.);
            assert!(
                right - left > 1150.,
                "{tab:?} still restricted to {left}..{right}"
            );
            assert!(wide_right - wide_left > right - left + 100.);
            assert!(wide_left > 180. && wide_right < 1620.);
            assert!((wide_left + wide_right - 1800.).abs() < 12.);
            let (ultra_left, ultra_right) = header_edges(&state, 3200.);
            assert!(ultra_right - ultra_left < 1500.);
            let (left, right) = header_edges(&state, 900.);
            assert!(left < 40. && right > 860.);
        }
    }

    #[test]
    fn pull_load_error_and_retry_align_with_the_limited_page() {
        let mut state = State::sample();
        state.details = None;
        state.error = Some(super::Failure::Message("Load failed".into()));
        let output = shapes_at_width(1800., 0., |ui| {
            page(ui, &state);
        });
        for label in ["Load failed", "Retry"] {
            assert!(
                output.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(t) if t.galley.text() == label && t.pos.x > 180.
                )),
                "{label} should stay in the reading column"
            );
        }
    }

    #[test]
    fn custom_pr_page_width_is_a_maximum_and_survives_mode_changes() {
        use crate::settings::{PrPageWidth, UserSettings};
        let mut state = State::sample();
        let mut settings = UserSettings {
            custom_pr_width: 1237,
            ..UserSettings::default()
        };
        for mode in [PrPageWidth::Full, PrPageWidth::Auto, PrPageWidth::Custom] {
            settings.pr_page_width = mode;
            state.sync_pull_settings(&settings);
        }
        for width in [1500., 2200.] {
            let (left, right) = header_edges(&state, width);
            assert!((right - left - 1237.).abs() < 5.);
            assert!((left + right - width).abs() < 5.);
        }
        let (left, right) = header_edges(&state, 900.);
        assert!(left < 40. && right > 860.);
    }

    #[test]
    fn full_width_preference_restores_the_whole_pull_page() {
        let mut state = State::sample();
        state.sync_pull_settings(&crate::settings::UserSettings {
            pr_page_width: crate::settings::PrPageWidth::Full,
            ..Default::default()
        });
        let (left, right) = header_edges(&state, 1800.);
        assert!(left < 40. && right > 1760.);
    }

    fn header_edges(state: &State, width: f32) -> (f32, f32) {
        let output = shapes_at_width(width, 0., |ui| {
            page(ui, state);
        });
        let bounds = |label: &str| {
            output
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .expect(label)
        };
        (bounds("Overview").left(), bounds("View on GitHub").right())
    }

    #[test]
    fn review_status_moves_beside_the_form_only_when_it_fits() {
        let state = State::sample();
        let positions = |width| {
            let output = shapes_at_width(width, 0., |ui| {
                super::review_page(
                    ui,
                    &state,
                    &state.list[0],
                    state.details.as_ref().unwrap(),
                    &mut None,
                );
            });
            let position = |label: &str| {
                output
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
                        _ => None,
                    })
                    .unwrap()
            };
            (position("Your review"), position("Review details"))
        };
        let (form, details) = positions(820.);
        assert!(details.x > form.x && (details.y - form.y).abs() < 10.);
        let (form, details) = positions(819.);
        assert!(details.y < form.y && (details.x - form.x).abs() < 2.);
    }

    #[test]
    fn review_status_only_draws_dots_for_submitted_reviews() {
        let mut state = State::sample();
        state.tab = super::PrTab::Review;
        let count_dots = |state: &State| {
            shapes(|ui| {
                super::page_tabs(ui, state, &state.list[0], &mut None);
            })
            .iter()
            .filter(|shape| matches!(shape.shape, egui::Shape::Circle(_)))
            .count()
        };
        state.details.as_mut().unwrap().reviews.clear();
        assert_eq!(count_dots(&state), 0);
        state
            .details
            .as_mut()
            .unwrap()
            .reviews
            .push(("maya".into(), "DISMISSED".into()));
        assert_eq!(count_dots(&state), 1);
    }

    #[test]
    fn review_status_caps_dots_without_losing_a_late_change_request() {
        let mut state = State::review_sample();
        let d = state.details.as_mut().unwrap();
        d.reviews = (0..5)
            .map(|i| (format!("reviewer{i}"), "APPROVED".into()))
            .collect();
        d.reviews.push(("sixth".into(), "CHANGES_REQUESTED".into()));
        let tabs = shapes(|ui| {
            super::page_tabs(ui, &state, &state.list[0], &mut None);
        });
        assert_eq!(
            tabs.iter()
                .filter(|s| matches!(s.shape, egui::Shape::Circle(_)))
                .count(),
            3
        );
        assert!(
            tabs.iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "+3"))
        );
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().any(|s| s == "@sixth"));
        assert!(texts.iter().any(|s| s.ends_with("Changes requested")));
        assert!(!texts.iter().any(|s| s.ends_with("5 approvals")));
    }

    #[test]
    fn profile_links_appear_on_their_respective_tabs() {
        let mut state = State::sample();
        state.list[0].author = "octocat".into();
        let details = state.details.as_mut().unwrap();
        details.comments[0].0 = "octo-comment".into();
        details.reviews[0].0 = "octo-review".into();
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        for (handle, count) in [("@octocat", 2), ("@octo-comment", 1), ("@octo-review", 0)] {
            assert_eq!(
                texts.iter().filter(|text| *text == handle).count(),
                count,
                "{handle}"
            );
        }
        state.tab = super::PrTab::Review;
        let review = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(review.iter().any(|s| s == "@octo-review"));
    }

    #[test]
    fn overview_shows_author_metadata_and_merge_summary() {
        let state = State::sample();
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        for expected in [
            "Maya Chen",
            "Author",
            "Ready to merge",
            "Leo Park",
            "Labels",
            "navigation",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "{expected} missing: {texts:?}"
            );
        }
        assert!(!texts.iter().any(|s| s == "M" || s == "L"));
    }

    #[test]
    fn merged_review_stays_on_page_only() {
        let mut state = State::merged_sample();
        let sidebar = |s: &State| {
            labels(285., |ui| {
                super::list(ui, s);
            })
        };
        let texts = sidebar(&state);
        assert!(
            texts.iter().any(|s| s == "No open pull requests."),
            "{texts:?}"
        );
        assert!(!texts.iter().any(|s| s.contains("#248")));
        assert_eq!(state.number(), Some(248));
        state.list.push(super::Pull {
            number: 249,
            title: "Next review".into(),
            ..Default::default()
        });
        let texts = sidebar(&state);
        assert!(texts.iter().any(|s| s == "Open (1)"));
        assert!(!texts.iter().any(|s| s.contains("#248")));
        assert!(texts.iter().any(|s| s.contains("#249")));
        assert!(matches!(
            state.zen(crate::ui::nav::NavKey::Top),
            Some(super::Event::Open(1))
        ));
    }

    #[test]
    fn status_controls_survive_conflict_refresh() {
        let mut state = State::sample();
        state.confirm = Some(crate::github::MergeRules::Enforce);
        let mut details = State::sample().details.unwrap();
        details.conflict = true;
        state.install_details(&egui::Context::default(), state.list[0].clone(), details);
        let texts = labels(960., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().any(|t| t == "Close PR"));
        assert!(texts.iter().any(|t| t == "Convert to draft"));
    }

    #[test]
    fn status_controls_update_sidebar_after_deselection() {
        let mut state = State::sample();
        state.selected = None;
        state.details = None;
        state.status_changed(
            &egui::Context::default(),
            248,
            super::PullStatus::Closed,
            vec![],
        );
        assert!(!state.has_pulls());
        assert!(state.worker.is_none());
    }

    #[test]
    fn status_controls_center_icons_and_labels_independently() {
        for (icon, label) in [
            ("paper-plane-tilt", "Ready for review"),
            ("arrow-counter-clockwise", "Reopen pull request"),
        ] {
            let center = std::cell::Cell::new(0.);
            let painted = shapes(|ui| {
                let button = super::actions::button(icon, label, egui::Color32::WHITE, 19.);
                center.set(ui.add_sized([250., 34.], button).rect.center().y);
            });
            let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string();
            for text in [glyph.as_str(), label] {
                let y = painted
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text() == text => {
                            Some(t.pos.y + t.galley.rect.center().y)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    (y - center.get()).abs() <= 1.,
                    "{text} at {y} vs {center:?}"
                );
            }
        }
    }

    #[test]
    fn status_controls_fit_the_narrow_merge_card_and_follow_pr_state() {
        use super::PullStatus;
        let mut state = State::sample();
        for (status, expected) in [
            (PullStatus::Open, &["Convert to draft", "Close PR"][..]),
            (PullStatus::Draft, &["Ready for review", "Close PR"][..]),
            (PullStatus::Closed, &["Reopen pull request"][..]),
            (PullStatus::Merged, &[][..]),
        ] {
            state.list[0].status = status;
            let texts = labels(218., |ui| {
                super::merge(
                    ui,
                    &state,
                    state.current().unwrap(),
                    state.details.as_ref().unwrap(),
                    &mut None,
                );
            });
            for name in [
                "Convert to draft",
                "Close PR",
                "Ready for review",
                "Reopen pull request",
            ] {
                assert_eq!(
                    texts.iter().any(|t| t == name),
                    expected.contains(&name),
                    "{name} in {texts:?}"
                );
            }
        }
    }

    #[test]
    fn merged_stack_shows_member_states_without_merge_actions() {
        let state = State::merged_stack_sample();
        let text = labels(960., |ui| {
            page(ui, &state);
        })
        .join(" ");
        let diagram = text.split_once("2 of 3 merged").expect("stack summary").1;
        assert!(diagram.contains("#249 Open"), "{text}");
        assert!(diagram.contains("#248 Current Merged"), "{text}");
        assert!(diagram.contains("#247 Merged"), "{text}");
        for action in [
            "Stays open",
            "Included",
            "Confirm merge",
            "Merge pull request",
        ] {
            assert!(!diagram.contains(action), "{text}");
        }
    }

    #[test]
    fn open_stack_shows_merged_dependencies_without_counting_them_again() {
        let mut state = State::partial_stack_sample();
        state.confirm = Some(crate::github::MergeRules::Enforce);
        let text = labels(960., |ui| {
            page(ui, &state);
        })
        .join(" ");
        let diagram = text.split_once("1 to merge").expect("open stack summary").1;
        assert!(diagram.contains("#249 Stays open"), "{text}");
        assert!(diagram.contains("#248 Current"), "{text}");
        assert!(diagram.contains("#247 Merged"), "{text}");
        assert!(diagram.contains("1 PR into acme/reviewable/main"), "{text}");
        assert!(!diagram.contains("Included"), "{text}");
    }

    #[test]
    fn stack_confirmation_separates_affected_prs_from_remaining_work() {
        let mut state = State::stack_sample();
        state.confirm = Some(crate::github::MergeRules::Enforce);
        let text = labels(960., |ui| {
            page(ui, &state);
        })
        .join(" ");
        // The upper PR must sit above the current PR, with its dependency below it.
        let diagram = text.split_once("2 of 3 included").expect("stack summary").1;
        let (above, through_current) = diagram.split_once("#248").expect("selected PR");
        let (current, below) = through_current.split_once("#247").expect("dependency");
        assert!(
            above.contains("#249") && above.contains("Stays open"),
            "{text}"
        );
        assert!(
            current.contains("Current") && current.contains("Add keyboard shortcuts"),
            "{text}"
        );
        assert!(
            below.contains("Included")
                && below.contains("Track the active hunk")
                && below.contains("2 PRs into acme/reviewable/main")
                && below.contains("Confirm merge"),
            "{text}"
        );
    }

    #[test]
    fn merge_confirmation_reflects_method_and_per_pr_cleanup() {
        use crate::ui::pulls::Event;
        let mut state = State::sample();
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let render = |s: &State| {
            labels(960., |ui| {
                page(ui, s);
            })
        };
        assert!(
            render(&state)
                .iter()
                .any(|text| text.contains("Delete source branch after merge"))
        );
        state.sync_pull_settings(&crate::settings::UserSettings {
            delete_branch_after_merge: true,
            delete_local_branch: true,
            ..Default::default()
        });
        state.handle(Event::ChooseMethod(super::MergeMethod::Squash), &ctx, root);
        state.handle(Event::Confirm, &ctx, root);
        let text = render(&state).join(" ");
        assert!(
            text.contains("Squash and merge")
                && text.contains("Delete diff-shortcuts")
                && text.contains("local branch"),
            "{text}"
        );
        state.handle(Event::Cancel, &ctx, root);
        state.handle(Event::AutoDelete(false), &ctx, root);
        state.handle(Event::Confirm, &ctx, root);
        let text = render(&state).join(" ");
        assert!(!text.contains("Delete diff-shortcuts") && !text.contains("local branch"));
    }

    #[test]
    fn checked_out_cleanup_uses_the_status_bar_only_for_the_matching_review() {
        let mut state = State::cleanup_sample();
        let status = |s: &State, number, width| {
            labels(width, |ui| {
                ui.horizontal(|ui| {
                    super::cleanup_status(ui, s, number);
                });
            })
            .join(" ")
        };
        assert_eq!(status(&state, 249, 900.), "");
        let text = status(&state, 248, 900.);
        assert!(
            text.contains("Switch to default branch and retry")
                && text.contains("checked out here")
        );
        assert!(status(&state, 248, 300.).contains("Switch & retry"));
        state
            .details
            .as_mut()
            .unwrap()
            .source
            .as_mut()
            .unwrap()
            .head = "changed".into();
        assert_eq!(status(&state, 248, 900.), "");
    }

    #[test]
    fn local_retry_confirms_only_the_original_local_branch() {
        let mut state = State::merged_sample();
        state.defaults.local = true;
        state.details.as_mut().unwrap().deletable = None;
        state.apply_cleanup(Some(super::super::github::CleanupReport::Warning(
            "Local branch kept.".into(),
        )));
        let render = |s: &State| {
            labels(960., |ui| {
                page(ui, s);
            })
            .join(" ")
        };
        assert!(!render(&state).contains("Local branch kept."));
        assert!(render(&state).contains("Retry local cleanup"));
        state.confirm = Some(crate::github::MergeRules::Enforce);
        let text = render(&state);
        assert!(
            text.contains("Delete local branch diff-shortcuts")
                && text.contains("Confirm deletion")
        );
        state
            .details
            .as_mut()
            .unwrap()
            .source
            .as_mut()
            .unwrap()
            .head = "other".into();
        assert!(!render(&state).contains("Confirm deletion"));
    }

    #[test]
    fn merged_overview_offers_only_confirmed_branch_cleanup() {
        let mut state = State::merged_sample();
        let render = |s: &State| {
            labels(960., |ui| {
                page(ui, s);
            })
        };
        let texts = render(&state);
        assert!(texts.iter().any(|s| s == "Delete branch"));
        assert!(texts.iter().any(|s| s.contains("Merged")));
        assert!(
            !texts
                .iter()
                .any(|s| s.contains("Merge pull request") || s.contains("wants to merge"))
        );
        state.confirm = Some(crate::github::MergeRules::Enforce);
        assert!(render(&state).iter().any(|s| s == "Confirm deletion"));
        state.details.as_mut().unwrap().deletable = None;
        assert!(
            !render(&state)
                .iter()
                .any(|s| s.contains("deletion") || s.contains("Delete branch"))
        );
    }

    #[test]
    fn pending_edit_replaces_body_and_cannot_submit_the_review() {
        let state = State::review_sample();
        let review = &state.details.as_ref().unwrap().review;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let pencil = crate::ui::kit::phosphor_icon("pencil-simple")
            .unwrap()
            .0
            .to_string();
        let frame = |events| {
            let mut event = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::pending_comments(ui, &state, review, &mut event);
                },
            );
            let position = out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == pencil => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            });
            out.drop_without_applying_deltas();
            (position, event)
        };
        assert!(frame(vec![]).0.is_none());
        let pos = frame(vec![egui::Event::PointerMoved(egui::pos2(20., 17.))])
            .0
            .unwrap();
        let click = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            egui::Event::PointerMoved(pos),
            click(true),
            click(false),
        ]);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(!review.can_submit());
        let key = |key, modifiers| egui::Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        };
        assert_eq!(
            frame(vec![key(egui::Key::Enter, egui::Modifiers::SHIFT)]).1,
            None
        );
        frame(vec![egui::Event::Text(" More".into())]);
        assert_eq!(
            frame(vec![key(egui::Key::Enter, egui::Modifiers::SHIFT)]).1,
            Some(super::Event::EditPending(
                0,
                "Should this also handle Shift+Tab? More".into()
            ))
        );
        frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
        assert!(review.can_submit());
    }

    #[test]
    fn changed_files_badge_counts_only_comments_on_that_file() {
        let mut state = State::sample();
        let pr = serde_json::json!({"reviewThreads":{"nodes":[{
            "id":"t", "path":"src/nav.rs", "line":2, "diffSide":"RIGHT",
            "comments":{"nodes":[{"id":"a","state":"SUBMITTED","body":"first"},
                                 {"id":"b","state":"PENDING","body":"reply"}]}
        }]}});
        state.details.as_mut().unwrap().load_comments(
            &pr,
            "acme/reviewable",
            &std::sync::atomic::AtomicBool::default(),
            &mut crate::shell::markdown::DiagramBudget::default(),
        );
        state.install_threads();
        let rows = labels(280., |ui| {
            super::changed(ui, &state);
        });
        let glyph = crate::ui::kit::phosphor_icon("chat-circle").unwrap().0;
        let nav = rows.iter().find(|row| row.contains("nav.rs")).unwrap();
        let diff = rows.iter().find(|row| row.contains("diff.rs")).unwrap();
        assert!(nav.contains(&format!("{glyph} 2")), "{nav}");
        assert!(!diff.contains(glyph), "{diff}");
    }

    fn click_text(
        paint: impl Fn(&mut egui::Ui) -> Option<super::Event>,
        text: &str,
    ) -> super::Event {
        click_text_with(
            paint,
            text,
            egui::PointerButton::Primary,
            egui::Modifiers::NONE,
        )
    }

    fn click_text_with(
        paint: impl Fn(&mut egui::Ui) -> Option<super::Event>,
        text: &str,
        button: egui::PointerButton,
        modifiers: egui::Modifiers,
    ) -> super::Event {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let frame = |events| {
            let mut action = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760., 900.),
                )),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| action = paint(ui));
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            });
            assert!(
                !output
                    .platform_output
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::OutputCommand::OpenUrl(_))),
                "unexpected external link on {text}"
            );
            output.drop_without_applying_deltas();
            (pos, action)
        };
        let pos = frame(vec![]).0.unwrap_or_else(|| panic!("missing {text}"));
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        frame(vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
            click(true),
            click(false),
        ])
        .1
        .unwrap_or_else(|| panic!("no action on {text}"))
    }

    #[test]
    fn modified_stack_clicks_open_an_unlisted_sibling_in_a_new_tab() {
        use crate::ui::{Cmd, ReviewApp};
        for (button, modifiers) in [
            (egui::PointerButton::Middle, egui::Modifiers::NONE),
            (egui::PointerButton::Primary, egui::Modifiers::COMMAND),
        ] {
            let mut app = ReviewApp::new(None);
            app.pulls = State::merged_stack_sample();
            let jump = click_text_with(|ui| page(ui, &app.pulls), "#247", button, modifiers);
            app.apply(Cmd::PullRequest(jump));
            assert_eq!(app.tabs.tabs().len(), 2);
            assert!(app.tabs.active().view.address.ends_with("/pull/247"));
        }
    }

    #[test]
    fn unlisted_merged_stack_member_opens_in_app_and_preserves_history() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::partial_stack_sample();
        app.pulls.generation = 1;
        app.apply(Cmd::PullRequest(super::Event::SelectPrTab(
            super::PrTab::Overview,
        )));
        let jump = click_text(|ui| page(ui, &app.pulls), "#247");
        app.apply(Cmd::PullRequest(jump));
        assert_eq!(
            app.tabs.active().view.address,
            "reviewable://github.com/acme/reviewable/pull/247"
        );
        app.poll_background(&ctx);
        assert_eq!(app.pulls.lookup, Some(247));
        app.apply(Cmd::Back);
        assert!(app.tabs.active().view.address.ends_with("/pull/248"));
    }

    #[test]
    fn pending_badge_opens_review_and_comment_jump_preserves_history() {
        use super::{Event, PrTab};
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::review_sample();
        app.pulls.generation = 1;
        app.pulls.tab = PrTab::Overview;
        let badge = click_text(|ui| super::list(ui, &app.pulls), "2");
        assert_eq!(badge, Event::OpenReview(0, false));
        app.apply(Cmd::PullRequest(badge));
        app.pulls.worker = None;
        assert_eq!(app.pulls.tab, PrTab::Review);
        assert!(app.tabs.active().view.address.ends_with("/pull/248/review"));
        let jump = click_text(
            |ui| page(ui, &app.pulls),
            "src/diff.rs · L3 · Reply · edited",
        );
        app.apply(Cmd::PullRequest(jump));
        app.poll_background(&ctx);
        assert_eq!(app.pulls.file, Some(1));
        assert_eq!(app.pulls.viewer.borrow().initial_line, Some((3, None)));
        app.apply(Cmd::Back);
        app.poll_background(&ctx);
        assert_eq!(app.pulls.file, None);
        assert_eq!(app.pulls.tab, PrTab::Review);
    }

    #[test]
    fn discussion_after_closure_keeps_reply_on_the_merged_diff() {
        let mut state = State::merged_sample();
        state.tab = super::PrTab::Review;
        let pr = serde_json::json!({"reviewThreads":{"nodes":[{
            "id":"t", "path":"src/nav.rs", "line":2, "diffSide":"RIGHT",
            "comments":{"nodes":[{"id":"a","fullDatabaseId":42,"viewerCanUpdate":true,"viewerCanDelete":true,"state":"SUBMITTED","body":"test"}]}
        }]}});
        state.details.as_mut().unwrap().load_comments(
            &pr,
            "acme/reviewable",
            &std::sync::atomic::AtomicBool::default(),
            &mut crate::shell::markdown::DiagramBudget::default(),
        );
        state.install_threads();
        let jump = click_text(|ui| page(ui, &state), "src/nav.rs · After L2");
        state.handle(jump, &egui::Context::default(), std::path::Path::new("."));
        let reply_visible = |state: &State| {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let frame = |events| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 1000.),
                    )),
                    events,
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    page(ui, state);
                });
                output.textures_delta.clear();
                output.shapes
            };
            let idle = frame(vec![]);
            let header = idle
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Review by" => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("merged diff review header");
            frame(vec![egui::Event::PointerMoved(header)]);
            frame(vec![]).iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == crate::ui::kit::phosphor_icon("arrow-bend-up-left").unwrap().0.to_string()),
            )
        };
        assert!(reply_visible(&state));
        state.details.as_mut().unwrap().review.stale = true;
        assert!(!reply_visible(&state));
    }

    #[test]
    fn review_link_expands_the_selected_resolved_thread() {
        for (subject, label) in [
            ("LINE", "src/nav.rs · After L2"),
            ("FILE", "src/nav.rs · File"),
        ] {
            let mut state = State::sample();
            state.tab = super::PrTab::Review;
            let pr = serde_json::json!({"reviewThreads":{"nodes":[{
                "id":"t", "path":"src/nav.rs", "subjectType":subject, "line":2, "diffSide":"RIGHT", "isResolved":true,
                "comments":{"nodes":[{"id":"a","state":"SUBMITTED","body":"original"},
                                     {"id":"b","state":"SUBMITTED","body":"expanded reply"}]}
            }]}});
            state.details.as_mut().unwrap().load_comments(
                &pr,
                "acme/reviewable",
                &std::sync::atomic::AtomicBool::default(),
                &mut crate::shell::markdown::DiagramBudget::default(),
            );
            state.install_threads();
            let jump = click_text(|ui| page(ui, &state), label);
            state.handle(jump, &egui::Context::default(), std::path::Path::new("."));
            let texts = labels(900., |ui| {
                page(ui, &state);
            });
            assert!(
                texts.iter().any(|s| s.contains("expanded reply")),
                "{texts:?}"
            );
        }
    }

    #[test]
    fn submitted_comment_targets_the_before_side() {
        let mut state = State::sample();
        state.tab = super::PrTab::Review;
        let pr = serde_json::json!({"reviewThreads":{"nodes":[{
            "id":"t", "path":"src/nav.rs", "line":1, "diffSide":"LEFT",
            "comments":{"nodes":[{"id":"a","state":"SUBMITTED","body":"original"}]}
        }]}});
        state.details.as_mut().unwrap().load_comments(
            &pr,
            "acme/reviewable",
            &std::sync::atomic::AtomicBool::default(),
            &mut crate::shell::markdown::DiagramBudget::default(),
        );
        state.install_threads();
        let super::Event::ReviewComment(view, false) =
            click_text(|ui| page(ui, &state), "src/nav.rs · Before L1")
        else {
            panic!("expected a comment jump");
        };
        assert!(view.split);
        assert_eq!(view.path, "src/nav.rs");
        assert_eq!(
            (view.highlight_source, view.line),
            (Some(crate::diff::SourceSide::Before), 1)
        );
    }

    #[test]
    fn review_footer_is_inside_the_summary_field() {
        use egui::Shape;
        let mut state = State::sample();
        state.tab = super::PrTab::Review;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let fill = egui::Color32::from_rgb(21, 43, 65);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.visuals_mut().text_edit_bg_color = Some(fill);
            page(ui, &state);
        });
        output.textures_delta.clear();
        let center = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let summary = center("Leave a review summary…");
        let footer = center("Reviewed with");
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Rect(r) if r.fill == fill && r.rect.contains(summary) && r.rect.contains(footer)
        )), "the summary and footer must share one input background");
        output.drop_without_applying_deltas();
    }

    #[test]
    fn review_footer_can_be_disabled_below_a_long_summary() {
        let mut state = State::sample();
        state.details.as_mut().unwrap().review.summary = "Feedback\n".repeat(100);
        state.tab = super::PrTab::Review;
        assert_eq!(
            click_text(|ui| page(ui, &state), "Reviewed with"),
            super::Event::SetAttribution(false)
        );
    }

    #[test]
    fn pending_review_is_on_its_own_tab() {
        let mut state = State::review_sample();
        state.tab = super::PrTab::Overview;
        let overview = labels(700., |ui| {
            page(ui, &state);
        });
        assert!(
            overview
                .iter()
                .any(|s| s.contains("Review") && s.contains("2 pending"))
        );
        assert!(!overview.iter().any(|s| s.contains("Submit review")));
        state.tab = super::PrTab::Review;
        let texts = labels(700., |ui| {
            page(ui, &state);
        });
        for label in [
            "src/nav.rs · L2",
            "Should this also handle Shift+Tab?",
            "Reply · edited",
            "The new test covers this case.",
            "Approve",
            "Request changes",
            "Submit review",
        ] {
            assert!(texts.iter().any(|s| s.contains(label)), "{label}");
        }
    }

    #[test]
    fn external_image_warning_names_the_host_and_consent_scopes() {
        let state = State::markdown_sample();
        let texts = labels(360., |ui| {
            page(ui, &state);
        });
        for label in [
            "External images blocked",
            "example.org",
            "Allow for this PR",
            "Always allow for acme/reviewable",
        ] {
            assert!(texts.iter().any(|s| s == label), "{texts:?}");
        }
    }

    #[test]
    fn zen_shortcuts_render_as_separate_table_cells() {
        let mut state = State::sample();
        state.details.as_mut().unwrap().body = crate::ui::pulls::Markdown::parse(
            "| Keys | At a hunk |\n| --- | --- |\n| J / K | Move through changes across files |\n| Ctrl+F / Ctrl+B | Jump to the first change of the next or previous file |\n| PageDown / PageUp | Page through hunks in the current file |\n| L / H | Enter line navigation or return to the PR, branch or commit list |\n| / | Open Find |\n",
        );
        for width in [360., 700., 960.] {
            let texts = labels(width, |ui| {
                page(ui, &state);
            });
            for cell in [
                "Keys",
                "At a hunk",
                "J / K",
                "Move through changes across files",
                "Ctrl+F / Ctrl+B",
                "Open Find",
            ] {
                assert!(
                    texts.iter().any(|s| s == cell),
                    "missing {cell} at {width}: {texts:?}"
                );
            }
            assert!(!texts.iter().any(|s| s.contains("| ---")));
        }
    }

    #[test]
    fn overview_fits_both_column_layouts_and_renders_markdown() {
        let state = State::sample();
        // In the single-column layout, the merge card pushes discussion below the fold.
        for width in [360., 700., 960.] {
            let texts = labels_at_size(width, 1600., |ui| {
                page(ui, &state);
            });
            for label in ["Summary", "Merge pull request", "Discussion", "Leo Park"] {
                assert!(
                    texts.iter().any(|s| s.contains(label)),
                    "{label} missing at {width}: {texts:?}"
                );
            }
            assert_eq!(texts.iter().filter(|s| *s == "Discussion").count(), 1);
            assert!(!texts.iter().any(|s| s == "Checks"));
            assert!(texts.iter().any(|s| s.contains("Move between changes")));
        }
    }

    #[test]
    fn commit_icons_and_cross_file_hunk_position_are_visible() {
        let mut state = State::sample();
        state.expanded.insert(248);
        let glyph = crate::ui::kit::phosphor_icon("git-commit").unwrap().0;
        let texts = labels(285., |ui| {
            pr_sidebar(ui, &state, 0.5);
        });
        assert!(
            texts
                .iter()
                .any(|s| s.contains(glyph) && s.contains("f0f0abc"))
        );
        state.tab = super::PrTab::Commits;
        let texts = labels(700., |ui| {
            page(ui, &state);
        });
        assert!(texts.iter().filter(|s| s.contains(glyph)).count() >= 2);
        for n in 1..=4 {
            state.step(crate::ui::nav::NavKey::J);
            for width in [180., 285.] {
                let texts = labels(width, |ui| {
                    pr_sidebar(ui, &state, 0.5);
                });
                assert!(texts.contains(&format!("{n} / 4")), "{texts:?}");
            }
        }
    }

    #[test]
    fn connect_prompt_is_centered_with_github_plugs_and_branch_icons() {
        let state = State::signed_out();
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300., 760.),
                )),
                ..Default::default()
            },
            |ui| {
                pr_sidebar(ui, &state, 0.5);
            },
        );
        out.textures_delta.clear();
        let github = '\u{e037}';
        let branch = crate::ui::kit::phosphor_icon("git-branch").unwrap().0;
        let mut rows = Vec::new();
        for shape in &out.shapes {
            if let egui::Shape::Text(t) = &shape.shape {
                let center = t.pos + t.galley.rect.center().to_vec2();
                assert!(
                    (center.x - 150.).abs() < 2.,
                    "{} at {center:?}",
                    t.galley.text()
                );
                rows.push((t.galley.text(), center.y));
            }
        }
        assert!(rows[0].0.contains(github));
        assert_eq!(rows[1].0, "Connect GitHub");
        let plugs = crate::ui::kit::phosphor_icon("plugs-connected").unwrap().0;
        assert_eq!(rows[3].0, format!("{plugs}Connect GitHub"));
        assert!(rows[4].0.starts_with("We recommend connecting GitHub"));
        assert!(rows[4].0.ends_with("local Git access is also supported."));
        let last = rows.last().unwrap();
        assert!(last.0.contains(branch) && last.0.contains("Switch to Git view"));
        assert!((f32::midpoint(rows[0].1, last.1) - 380.).abs() < 12.);
    }

    #[test]
    fn offline_list_request_identifies_the_network_problem_even_with_cached_rows() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("offline-list");
        git(&root, &["init"]);
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        let api = std::sync::Arc::new(crate::github::Repositories::fixture(
            |_: ureq::http::Request<ureq::SendBody<'_>>,
             _: ureq::middleware::MiddlewareNext<'_>| Err(ureq::Error::HostNotFound),
        ));
        let ctx = egui::Context::default();
        for make in [State::default, State::list_sample] {
            let mut state = make();
            let cached = state.has_pulls();
            state.repositories = Some(std::sync::Arc::clone(&api));
            state.refresh_list(&ctx, &root);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while state.error.is_none() && state.refresh.error.is_none() {
                assert!(std::time::Instant::now() < deadline);
                state.poll(&ctx, &[]);
                std::thread::yield_now();
            }
            assert_eq!(cached, state.has_pulls());
            let texts = labels(285., |ui| {
                pr_sidebar(ui, &state, 0.5);
            });
            assert!(texts.iter().any(|s| s == "Network error"), "{texts:?}");
            assert!(!texts.iter().any(|s| s.contains("connecting GitHub")));
        }
    }

    #[test]
    fn offline_retry_shows_slow_account_checks_above_cached_rows() {
        let mut state = State::list_sample();
        let mut connection = crate::ui::app::github::Connection::default();
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let api = std::sync::Arc::new(crate::github::Repositories::fixture(
            |_: ureq::http::Request<ureq::SendBody<'_>>,
             _: ureq::middleware::MiddlewareNext<'_>| Err(ureq::Error::HostNotFound),
        ));
        state.repositories = Some(std::sync::Arc::clone(&api));
        connection.repositories = Some(api);
        connection.view.error = Some(crate::github::Error::Network);
        state.sync_github(&connection, &ctx, root);
        connection.view.error = None;
        connection.view.busy =
            std::time::Instant::now().checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY);
        state.sync_github(&connection, &ctx, root);
        let texts = labels(285., |ui| {
            pr_sidebar(ui, &state, 0.5);
        });
        assert!(texts.iter().any(|s| s == "Checking access…"), "{texts:?}");
        assert!(!texts.iter().any(|s| s == "Network error"));
    }

    #[test]
    fn narrow_sidebar_offers_git_or_both_hunk_directions() {
        let state = State::sample();
        let out = State::signed_out();
        for width in [180., 285.] {
            let texts = labels(width, |ui| {
                pr_sidebar(ui, &state, 0.5);
            });
            assert!(texts.contains(&"0 / 4".to_owned()));
            assert!(texts.iter().any(|s| s.contains("Next hunk")));
            assert!(texts.iter().any(|s| s.contains("Prev hunk")));
            let texts = labels(width, |ui| {
                pr_sidebar(ui, &out, 0.5);
            });
            assert!(texts.iter().any(|s| s.contains("Switch to Git view")));
            assert!(texts.iter().any(|s| s == "Connect GitHub"));
        }
    }
}

#[test]
fn only_a_settled_row_predicts_a_file() {
    let ctx = egui::Context::default();
    let state = State::sample();
    let frame = |time, row| {
        let mut event = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| event = predict_row(ui, &state, row),
        );
        output.textures_delta.clear();
        event
    };
    assert_eq!(frame(0.0, Some(0)), None);
    assert_eq!(frame(0.06, Some(1)), None);
    assert_eq!(frame(0.10, Some(1)), None);
    assert_eq!(frame(0.15, Some(1)), Some(Event::Predict(1)));
    assert_eq!(frame(0.16, Some(1)), None);
    assert_eq!(frame(0.17, None), None);
    assert_eq!(frame(0.25, Some(1)), None);
}
