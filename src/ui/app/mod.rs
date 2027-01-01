//! The eframe app: construction, the per-frame layout, and the top and status bars.

use super::Cmd;
use super::CodeState;
use super::DiffMode;
use super::JUMP_SECS;
use super::JumpMotion;
use super::MenuPick;
use super::SidebarTab;
use super::SourceDocument;
use crate::ui::hover_toolbar::ToolbarOffer;
use crate::ui::kit;
use crate::ui::kit::column_ui;
use crate::ui::type_hover::Phase;
use layout::DOCUMENT_MIN;
use layout::SIDEBAR_MAX;
use layout::SIDEBAR_MIN;
use layout::TOOL_DOCK_MIN;
use layout::clamp_width;
use layout::handle_rect;
use layout::jump_pulse;
use layout::workspace_drag;
use layout::workspace_rects;
use layout::workspace_widths;

#[cfg(test)]
mod benchmark;
pub(super) mod command_panel;
mod commands;
mod document;
pub(super) mod events;
pub(super) mod find_bar;
pub(super) mod github;
mod jobs;
mod zen_search;
pub(in crate::ui) use jobs::format_analysis_progress;
mod layout;
mod local_inline_drafts;
mod metrics;
pub(super) mod nav;
mod picker;
mod project_search;
mod revision;
#[cfg(test)]
mod revision_tests;
mod session;
mod settings;

pub(in crate::ui) use settings::Preferences;

pub(super) use jobs::ViewLoadMode;
pub(super) use local_inline_drafts::LocalInlineDrafts;
pub(super) use nav::DeferredNavLoad;
pub(super) use picker::FolderBrowse;
pub(super) use session::ReloadCommits;
pub(super) use session::RestoreCompareRequest;
pub(super) use session::RestoreJobRequest;
pub(super) use session::RestoreTarget;
pub(super) use session::ViewJob;
pub(super) use session::path_title;
pub(super) use session::selected_path;

/// Wait briefly after the last keystroke before starting a project search.
pub(in crate::ui) const SEARCH_DEBOUNCE: std::time::Duration =
    std::time::Duration::from_millis(200);

/// Only show inline search progress if a scan takes longer than this threshold.
pub(in crate::ui) const SEARCH_PROGRESS_DELAY: std::time::Duration =
    std::time::Duration::from_millis(150);

/// Grace period before surfacing background progress in the status bar or floating overlay,
/// so fast operations finish without flashing.
pub(in crate::ui) const PROGRESS_SHOW_DELAY: std::time::Duration =
    std::time::Duration::from_millis(180);

/// Fixed height of the bottom status bar so showing or hiding inline progress never shifts layout.
const STATUS_BAR_HEIGHT: f32 = 28.0;

/// Only show the inline mini-map loading indicator if generation exceeds this threshold.
pub(in crate::ui) const MINIMAP_PROGRESS_DELAY: std::time::Duration =
    std::time::Duration::from_millis(150);

impl super::ReviewApp {
    /// Creates a new [`Self`], starting a non-blocking repository open for `path` if provided.
    pub fn new(path: Option<String>) -> Self {
        Self::build(path, None)
    }

    /// Creates a new [`Self`] with an [`egui::Context`] so background startup work can
    /// immediately wake the UI on progress and completion.
    pub fn new_with_context(path: Option<String>, ctx: egui::Context) -> Self {
        Self::build(path, Some(ctx))
    }

    #[cfg(test)]
    pub(in crate::ui) fn open_sync_for_test(path: impl Into<String>) -> Self {
        let mut app = Self::new(None);
        app.path_input = path.into();
        app.open_input_sync();
        app
    }

    fn build(path: Option<String>, repaint_ctx: Option<egui::Context>) -> Self {
        let path_input = path.unwrap_or_default();
        let repaint_lock = std::sync::Arc::new(std::sync::OnceLock::new());
        if let Some(ctx) = repaint_ctx {
            let _ = repaint_lock.set(ctx);
        }
        let mut app = Self {
            pending_preview_target: None,
            preview: std::env::var("REVIEWABLE_PREVIEW")
                .ok()
                .filter(|label| !label.trim().is_empty() && !label.contains(char::is_control)),
            path_input,
            session: None,
            error: None,
            sidebar_tab: SidebarTab::Pulls,
            pulls: super::pulls::State::default(),
            diff_mode: DiffMode::Unified,
            tool_dock: super::tool_dock::ToolDockState::default(),
            jump: None,
            picker: None,
            picker_wait: None,
            picker_generation: 0,
            about: super::AboutState::Closed,
            github: github::Connection::default(),
            cli: super::CliState::default(),
            cli_wait: None,
            cli_generation: 0,
            git_wait: None,
            git_generation: 0,
            git_status: None,
            cli_added_path_dir: None,
            hover: None,
            code: CodeState::default(),
            index_wait: None,
            highlight_wait: None,
            scope_wait: None,
            index_generation: 0,
            analysis_generation: 0,
            highlight_generation: 0,
            scope_generation: 0,
            column_shade: super::appearance::Shade::Dark,
            preferences: Preferences::new(std::sync::Arc::clone(&repaint_lock)),
            #[cfg(test)]
            zen_map_frames: 0,
            pending_edit: None,
            sidebar_hidden: false,
            console_open: false,
            sidebar_width: 280.0,
            sidebar_upper_height_share: 0.5,
            tool_dock_width: 360.0,
            before_pane_width_share: 0.5,
            deferred_layout_scroll: None,
            split_path: String::new(),
            left_handle_x: f32::NAN,
            dock_boundary_x: None,
            jump_span: None,
            edge_cursor: None,
            before_edge: None,
            tabs: crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank()),
            tab_sync: None,
            #[cfg(test)]
            tab_sync_recomputes: 0,
            selections: vec![None],
            restoring: false,
            hunk_at: 0,
            hunk_index: None,
            local_inline_drafts: LocalInlineDrafts::default(),
            #[cfg(test)]
            comments: Vec::new(),
            draft: None,
            inline_draft_flags: super::InlineDraftFlags::default(),
            gutter: None,
            open_deletion: None,
            deletion_popup: None,
            occurrence: None,
            inline_editor_id: None,
            search: find_bar::DocumentFind::default(),
            ranking: command_panel::Ranking::default(),
            command_panel: super::command_panel::CommandPanelState::default(),
            project_search: super::ProjectSearchState::default(),
            analysis_wait: None,
            analysis_note: String::new(),
            pins: Vec::new(),
            hover_drop: None,
            hover_probe: None,
            hover_probe_generation: 0,
            open_wait: None,
            open_generation: 0,
            view_wait: None,
            view_generation: 0,
            deferred_nav: None,
            pending_tabs_rollback: None,
            trust_worker: None,
            trust_generation: 0,
            trust_pending: None,
            trust_restrictions: std::collections::HashMap::new(),
            #[cfg(test)]
            trust_dir_override: None,
            progress_show_delay: PROGRESS_SHOW_DELAY,
            branch_stats_wait: None,
            branch_stats_generation: 0,
            repaint_ctx: repaint_lock,
            nav_mode: super::NavMode::Off,
            pan_keys: super::text_view::PanKeys::default(),
            fullscreen: super::Fullscreen::Off,
            line_wrap: super::text_view::LineWrap::Scroll,
            os_fullscreen: super::OsFullscreenSync::Idle,
            nav: super::nav::NavState::new(),
            nav_notice: None,
            nav_line_pulse: None,
            line_border_fade: None,
            frame_time: 0.0,
        };
        if !app.path_input.is_empty() {
            app.open_input();
            if app.preview.is_some() {
                app.pending_preview_target = std::env::var("REVIEWABLE_PREVIEW_TARGET").ok();
            }
        }
        app
    }

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let props = super::project_menu::Header {
            root: self.session.as_ref().map(|s| s.root.as_path()),
            branch: self
                .session
                .as_ref()
                .and_then(|s| s.checked_out_branch.as_deref()),
            recent: &self.preferences.settings().recent_projects,
            theme: self.preferences.settings().theme,
            document: self.menu_document(),
            wrap: self.line_wrap == super::text_view::LineWrap::Wrap,
            sidebar: !self.sidebar_hidden,
            tool_panels: self.menu_tool_panels(),
            review: self.in_review(),
            nav: self.nav_mode,
        };
        let initial = (self.picker.is_none()
            && !self.command_panel.is_open()
            && self.about == super::AboutState::Closed
            && !egui::Popup::is_any_open(ui.ctx())
            && super::project_menu::take_key(ui.ctx(), egui::Modifiers::NONE, egui::Key::F10))
        .then_some(super::project_menu::Menu::Project);
        if let Some(event) = super::project_menu::show(ui, &props, initial) {
            self.project_event(ui.ctx(), event, cmds);
        }
    }

    pub(in crate::ui) fn progress_show_delay(&self) -> std::time::Duration {
        self.progress_show_delay
    }

    fn active_background_progress(&self) -> Option<events::BackgroundProgress<'_>> {
        let delay = self.progress_show_delay();
        if let Some(wait) = &self.open_wait
            && wait.progress_visible(delay)
        {
            return Some(events::BackgroundProgress {
                title: &wait.title,
                detail: wait.stage,
                fraction: wait.fraction,
                cancel: if wait.reconciling {
                    events::ProgressCancel::None
                } else {
                    events::ProgressCancel::Open
                },
            });
        }
        if let Some(wait) = &self.view_wait
            && wait.progress_visible(delay)
        {
            let cancel = match wait.cancel_ui {
                super::ViewCancelUi::ShowCancel => events::ProgressCancel::View,
                super::ViewCancelUi::AutoSuperseded => events::ProgressCancel::None,
            };
            return Some(events::BackgroundProgress {
                title: &wait.title,
                detail: wait.stage,
                fraction: wait.fraction,
                cancel,
            });
        }
        if let Some(wait) = &self.git_wait
            && wait.progress_visible(delay)
        {
            return Some(events::BackgroundProgress {
                title: wait.title,
                detail: &wait.detail,
                fraction: None,
                cancel: if wait
                    .update_claimed
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    events::ProgressCancel::None
                } else {
                    events::ProgressCancel::Git
                },
            });
        }
        if self.internal_page() != Some(crate::shell::InternalPage::ShellCommand)
            && let Some(wait) = &self.cli_wait
            && wait.progress_visible(delay)
        {
            return Some(events::BackgroundProgress {
                title: wait.title,
                detail: wait.detail,
                fraction: wait.fraction,
                cancel: events::ProgressCancel::Cli,
            });
        }
        if self.in_review() {
            let phase = self.pulls.project_phase(delay)?;
            let cancel = match phase {
                Phase::Preparing | Phase::Indexing => events::ProgressCancel::None,
                Phase::Analyzing(_) => events::ProgressCancel::ReviewAnalysis,
                Phase::SyntaxOnly => return None,
            };
            let (detail, fraction) = self.pulls.analysis_progress(phase);
            return Some(events::BackgroundProgress {
                title: phase.title(),
                detail,
                fraction,
                cancel,
            });
        }
        if let Some(wait) = &self.analysis_wait
            && wait.progress_visible(delay)
        {
            return Some(events::BackgroundProgress {
                title: Phase::Analyzing(wait.analyzer).title(),
                detail: &wait.detail,
                fraction: wait.fraction,
                cancel: events::ProgressCancel::Analysis,
            });
        }
        if let Some(wait) = &self.index_wait
            && wait.progress_visible(delay)
        {
            return Some(events::BackgroundProgress {
                title: Phase::Indexing.title(),
                detail: &wait.detail,
                fraction: wait.fraction,
                cancel: events::ProgressCancel::None,
            });
        }
        None
    }

    fn schedule_pending_progress_repaints(&self, ctx: &egui::Context) {
        let delay = self.progress_show_delay();
        let started_times = [
            self.open_wait.as_ref().map(|wait| wait.started_at),
            self.picker_wait.as_ref().map(|wait| wait.started_at),
            self.view_wait.as_ref().map(|wait| wait.started_at),
            self.git_wait.as_ref().map(|wait| wait.started_at),
            self.cli_wait.as_ref().map(|wait| wait.started_at),
            self.analysis_wait.as_ref().map(|wait| wait.started_at),
            self.index_wait.as_ref().map(|wait| wait.started_at),
        ];
        for started_at in started_times.into_iter().flatten() {
            let remaining = delay.saturating_sub(started_at.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
            }
        }
    }

    fn comparison_label(ui: &mut egui::Ui, note: &str) {
        // Leave room for the trust action beside long branch names.
        let reserve = ui.text_style_height(&egui::TextStyle::Body) * 19.;
        let width = (ui.available_width() - reserve).max(0.);
        if width > 0. {
            // Cap long labels without centering short ones in the available space.
            ui.allocate_ui(egui::vec2(width, ui.spacing().interact_size.y), |ui| {
                ui.add(egui::Label::new(note).truncate())
                    .on_hover_text(note);
            });
        }
    }

    fn paint_status_bar(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let frame =
            egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 3));
        egui::Panel::bottom("status")
            .exact_size(STATUS_BAR_HEIGHT)
            .frame(frame)
            .show(ui, |ui| self.status_bar(ui, cmds));
    }

    fn status_buttons(&self, ui: &mut egui::Ui, right_cmds: &mut Vec<Cmd>) {
        if let Some(cmd) = events::version_badge(ui, self.preview.as_deref()) {
            right_cmds.push(cmd);
        }
        if let Some(cmd) = events::github_badge(ui, &self.github.view) {
            right_cmds.push(cmd);
        }
        if ui
            .add(kit::choice::button(ui, self.console_open.into(), "AI request console").small())
            .on_hover_text("Inspect Ask AI and send raw requests")
            .clicked()
        {
            right_cmds.push(Cmd::Palette(
                super::command_panel::CommandId::ToggleAiRequestConsole,
            ));
        }
    }

    pub(super) fn status_bar(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let active_progress = self.active_background_progress();
        let analysis_running = self.analysis_wait.is_some();
        let opening = self.open_wait.is_some();
        let mut right_cmds = Vec::new();
        let (left_cmd, ()) = egui::Sides::new().shrink_left().show(
            ui,
            |ui| {
                // Sides limits layout width, but overflowing widgets can still intercept hover.
                ui.shrink_clip_rect(ui.max_rect());
                let mut cmd = None;
                if let Some(crate::shell::InternalPage::PullRequest(n)) = self.internal_page() {
                    cmd = events::pull_status(ui, &self.pulls, n);
                } else if self.error.is_none()
                    && let Some(session) = &self.session
                {
                    if let Some(status) = &self.git_status {
                        ui.add(egui::Label::new(status).truncate());
                    }
                    let trust = session.trust;
                    let truncated = session.tree_truncated;
                    Self::comparison_label(ui, &session.compare_note);
                    if truncated {
                        ui.label("Some folders are not listed.");
                    }
                    match trust {
                        crate::analysis::TrustChoice::Ask => {
                            ui.label("Choose whether to trust this project.");
                        }
                        crate::analysis::TrustChoice::Syntax => {
                            super::trust::show_status(ui, trust);
                            if ui
                                .add(kit::small_button(super::trust::TRUST_PROJECT))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Switch to trusted analysis.")
                                .clicked()
                            {
                                cmd = Some(Cmd::TrustProject);
                            }
                        }
                        crate::analysis::TrustChoice::Trusted => {
                            if ui
                                .add(kit::small_button(super::trust::USE_SYNTAX_ONLY))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Switch to syntax only. The language server stops.")
                                .clicked()
                            {
                                cmd = Some(Cmd::SyntaxOnly);
                            }
                            super::trust::show_status(ui, trust);
                            if !analysis_running && !self.analysis_note.is_empty() {
                                ui.add(egui::Label::new(&self.analysis_note).truncate());
                            } else if !analysis_running && session.index_ready {
                                let swift_files = session.index.has_swift_sources();
                                if swift_files
                                    && session.swift_build_description
                                        == super::trust::SwiftBuildDescription::Absent
                                {
                                    ui.label(super::trust::NO_SWIFT_BUILD)
                                        .on_hover_text(super::trust::NO_SWIFT_BUILD_DETAIL);
                                } else if (swift_files
                                    || session.swift_package == super::trust::SwiftPackage::Present)
                                    && session.swift_build_description
                                        == super::trust::SwiftBuildDescription::ReviewOnly
                                {
                                    ui.label(super::trust::SWIFT_BUILD_NOT_CHECKED_OUT)
                                        .on_hover_text(
                                            super::trust::SWIFT_BUILD_NOT_CHECKED_OUT_DETAIL,
                                        );
                                } else if swift_files && !session.index.has_swift_links() {
                                    ui.label(super::trust::NO_SWIFT_LINKS);
                                }
                            }
                        }
                    }
                } else if !opening && self.error.is_none() {
                    ui.label("No repository open.");
                }
                if let Some(error) = &self.error {
                    let message = egui::RichText::new(error).color(ui.visuals().error_fg_color);
                    ui.add(egui::Label::new(message).truncate());
                }
                cmd
            },
            |ui| {
                self.status_buttons(ui, &mut right_cmds);
                if let Some(progress) = &active_progress {
                    ui.separator();
                    events::status_progress(ui, progress, &mut right_cmds);
                }
            },
        );
        if let Some(cmd) = left_cmd {
            cmds.push(cmd);
        }
        cmds.extend(right_cmds);
    }

    /// The same hover record the frame stores after a pointer hit in the code view.
    fn hover_hit_for(&self, hit: &super::IdentHit) -> super::text_view::HoverHit {
        hover_hit(hit, self.toolbar_offers(hit))
    }

    fn toolbar_offers(&self, hit: &super::IdentHit) -> ToolbarOffer {
        let Some(session) = &self.session else {
            return ToolbarOffer::default();
        };
        let pane = hit
            .inspection_source
            .unwrap_or(super::inspection::InspectionSource::After);
        let Some(index) = session.index_for(pane) else {
            return ToolbarOffer::default();
        };
        let file = session.source_path(pane, &hit.file);
        toolbar_offers(index, file, hit)
    }

    /// Occurrences of the settled hover, in the open file.
    ///
    /// The line on screen has to be that indexed line.
    fn symbol_occurrence_marks(&self) -> Vec<crate::symbols::SymbolMark> {
        let Some(hover) = &self.hover else {
            return Vec::new();
        };
        let Some(line) = hover.line else {
            return Vec::new();
        };
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let pane = hover
            .inspection_source
            .unwrap_or(super::inspection::InspectionSource::After);
        let Some(index) = session.index_for(pane) else {
            return Vec::new();
        };
        let file = session.source_path(pane, &hover.file);
        let Some(shown) = shown_hover_line(session, hover, self.diff_mode) else {
            return Vec::new();
        };
        let Some(indexed) = index.line_text(file, line) else {
            return Vec::new();
        };
        if shown != indexed {
            return Vec::new();
        }
        let byte = super::text_view::column_byte(indexed, hover.start);
        index.occurrence_marks(file, line, byte, &hover.name)
    }

    /// Kept marks for the file that is open. Another file in the same repository keeps its pins.
    fn pin_washes(&self) -> Vec<super::PinWash> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let Some(path) = session::selected_path(session) else {
            return Vec::new();
        };
        pin_washes(&self.pins, path, |pane| {
            Some((session.index_for(pane)?, session.source_path(pane, path)))
        })
    }

    fn apply_menu(&mut self, cmds: &mut Vec<Cmd>) {
        apply_menu(
            &mut self.code,
            &mut self.pins,
            self.session.as_ref().map(|s| &s.center),
            cmds,
        );
    }
}

/// Move the hover to the symbol's current row, or drop it when that row
/// has scrolled out of the pane. The stored screen rect is not reused.
pub(super) fn place_hover(
    code: &CodeState,
    current: &mut Option<super::Hover>,
    path: Option<&str>,
) {
    let Some((line, anchor, same_file)) = current.as_ref().map(|hover| {
        (
            hover.line,
            super::text_view::HoverAnchor {
                line: hover.line.unwrap_or(0),
                side: hover.side,
                start: hover.start,
                end: hover.end,
            },
            path.is_some_and(|path| path == hover.file),
        )
    }) else {
        return;
    };
    let next = if same_file && line.is_some() {
        code.viewport
            .and_then(|viewport| super::text_view::relocated_token(anchor, &code.geoms, viewport))
    } else {
        None
    };
    if let Some(token) = next {
        if let Some(hover) = current {
            hover.token = token;
        }
    } else {
        *current = None;
    }
}

pub(super) fn hover_hit(hit: &super::IdentHit, offer: ToolbarOffer) -> super::text_view::HoverHit {
    super::text_view::HoverHit {
        name: hit.name.clone(),
        file: hit.file.clone(),
        line: hit.line,
        start: hit.start,
        end: hit.end,
        side: hit.side,
        token: hit.token,
        offer: ToolbarOffer {
            explain: hit.explain,
            ..offer
        },
        column: hit.column,
        role: hit.role,
        inspection_source: hit.inspection_source,
    }
}

pub(super) fn toolbar_offers(
    index: &crate::symbols::SymbolIndex,
    file: &str,
    hit: &super::IdentHit,
) -> ToolbarOffer {
    if let Some(text) = &hit.removed_line
        && hit
            .line
            .is_none_or(|line| index.line_text(file, line) != Some(text.as_str()))
    {
        return ToolbarOffer::default();
    }
    ToolbarOffer {
        explain: None,
        calls: index.shows_toolbar(&hit.name, file, hit.line, hit.column, hit.role),
        references: index.offers_references(&hit.name, file, hit.line, hit.column, hit.role),
        definition: hit.definition == crate::shell::LocalDefinition::Present,
    }
}

fn toolbar_ready(ui: &egui::Ui, hover: &mut super::Hover) -> bool {
    if hover.bar.is_some() {
        return true;
    }
    let (now, modifiers) = ui.input(|i| (i.time, i.modifiers));
    let since = *hover.since.get_or_insert(now);
    let delay = super::appearance::code_metrics(ui.ctx()).symbol_hover_delay_ms;
    let remaining = f64::from(delay) / 1000. - (now - since);
    if remaining <= 0. || super::text_view::jump_modifiers(modifiers) {
        return true;
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
    false
}

pub(super) fn update_hover_toolbar(
    ui: &egui::Ui,
    code: &mut CodeState,
    current: &mut Option<super::Hover>,
    source: super::type_hover::Source<'_>,
    hover_hit: Option<super::text_view::HoverHit>,
    drag: super::text_view::DragState,
    cmds: &mut Vec<Cmd>,
) {
    // A scroll with no pointer move still follows the symbol. A different
    // name inside the gap does not replace it. Leaving the region closes
    // the toolbar only once the pane has settled. A binding offers References.
    // The hover still stays while the pointer is on that name, so its other
    // occurrences stay marked.
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let scroll = if code.frame.scrolled {
        super::text_view::ScrollActivity::Scrolled
    } else {
        super::text_view::ScrollActivity::Steady
    };
    *current = if nav::symbol_hover_paused(ui.ctx()) {
        None
    } else {
        super::text_view::settle_hover(current.take(), pointer, hover_hit, drag, scroll)
    };
    let ready = current
        .as_mut()
        .is_some_and(|hover| toolbar_ready(ui, hover));
    let signature = super::type_hover::update(
        &mut code.type_hover,
        ui.ctx(),
        source.index,
        source.interactive,
        current.as_ref(),
    );
    if let Some((super::hover_toolbar::Header::Ready(info), true)) = signature {
        if let Some(target) = info.targets.first().filter(|t| t.primary) {
            cmds.push(Cmd::TypeDefinition(target.clone()));
        }
        *current = None;
        return;
    }
    let signature = signature
        .map(|(info, _)| info)
        .or_else(|| source.header(current.as_ref()));
    let toolbar = if !ready
        || matches!(drag, super::text_view::DragState::Dragging)
        || (signature.is_none()
            && current
                .as_ref()
                .is_some_and(|hover| !hover.offer.has_navigation()))
    {
        None
    } else {
        events::hover_toolbar(ui, current.as_ref(), signature, cmds)
    };
    if toolbar
        .as_ref()
        .is_some_and(|r| r.event == Some(super::hover_toolbar::HoverToolbarEvent::Retry))
        && let Some(pending) = &mut code.type_hover
    {
        pending.retry();
        ui.ctx().request_repaint();
    }
    *current =
        super::text_view::finish_hover(current.take(), pointer, toolbar.map(|r| r.rect), scroll);
    if let Some(hover) = current.as_ref() {
        let state = if !hover.offer.has_navigation() || hover.bar.is_none() {
            super::text_view::ToolbarState::Closed
        } else {
            super::text_view::ToolbarState::Open
        };
        if super::text_view::toolbar_underline_name(Some(&hover.name), state).is_some() {
            let segment = super::text_view::anchored_underline(hover.token);
            ui.painter().line_segment(
                segment,
                egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
            );
        }
    }
}

pub(super) fn pin_washes<'a>(
    pins: &[super::SymbolPin],
    path: &str,
    source: impl Fn(
        super::inspection::InspectionSource,
    ) -> Option<(&'a crate::symbols::SymbolIndex, &'a str)>,
) -> Vec<super::PinWash> {
    use super::inspection::InspectionSource;
    let mut washes = Vec::new();
    for pane in [InspectionSource::After, InspectionSource::Before] {
        let Some((index, file)) = source(pane) else {
            continue;
        };
        for pin in pins {
            if pin.file != path && pin.file != file {
                continue;
            }
            let marks = index.marks_for_address(file, &pin.address);
            if !marks.is_empty() {
                washes.push(super::PinWash {
                    pane,
                    color: pin.color,
                    marks,
                });
            }
        }
    }
    washes
}

fn pin_symbol(
    pins: &mut Vec<super::SymbolPin>,
    file: String,
    address: String,
    color: super::PinColor,
) {
    if file.is_empty() || address.is_empty() {
        return;
    }
    if let Some(pin) = pins
        .iter_mut()
        .find(|pin| pin.file == file && pin.address == address)
    {
        pin.color = color;
        return;
    }
    pins.push(super::SymbolPin {
        file,
        address,
        color,
    });
}

fn clear_symbol_pin(pins: &mut Vec<super::SymbolPin>, file: &str, address: &str) {
    pins.retain(|pin| pin.file != file || pin.address != address);
}

pub(super) fn apply_menu(
    code: &mut CodeState,
    pins: &mut Vec<super::SymbolPin>,
    center: Option<&SourceDocument>,
    cmds: &mut Vec<Cmd>,
) {
    let Some(pick) = code.menu_pick.take() else {
        return;
    };
    match pick {
        MenuPick::CallPath {
            name,
            file,
            line,
            column,
            role,
            inspection_source,
        } => {
            cmds.push(Cmd::CallPath {
                name,
                file,
                line,
                column,
                role,
                inspection_source,
            });
        }
        MenuPick::References {
            name,
            file,
            line,
            column,
            role,
            inspection_source,
        } => {
            cmds.push(Cmd::References {
                name,
                file,
                line,
                column,
                role,
                inspection_source,
            });
        }
        MenuPick::Open {
            name,
            file,
            line,
            column,
            new_tab,
            role,
            inspection_source,
        } => {
            let from_diff = matches!(center, Some(SourceDocument::Diff { .. }));
            cmds.push(Cmd::Goto {
                name,
                file,
                line,
                column,
                from_diff,
                new_tab,
                role,
                inspection_source,
            });
        }
        MenuPick::Pin {
            file,
            address,
            color,
        } => pin_symbol(pins, file, address, color),
        MenuPick::ClearPin { file, address } => clear_symbol_pin(pins, &file, &address),
        MenuPick::ClearPins => pins.clear(),
    }
}

fn shown_hover_line<'a>(
    session: &'a super::RepositorySession,
    hover: &super::Hover,
    mode: super::DiffMode,
) -> Option<&'a str> {
    let line = hover.line?;
    match &session.center {
        super::SourceDocument::File { path, lines, .. } if path == &hover.file => lines
            .get(usize::try_from(line.saturating_sub(1)).ok()?)
            .map(String::as_str),
        super::SourceDocument::Diff { path, parsed, .. } if path == &hover.file => {
            let want_old = mode == super::DiffMode::Split && hover.side == 0;
            parsed.lines.iter().find_map(|row| {
                let hit = if want_old {
                    row.old_no == Some(line)
                } else {
                    row.new_no == Some(line)
                };
                hit.then_some(row.text.as_str())
            })
        }
        _ => None,
    }
}

struct TakenJump {
    rows: Option<(u32, u32)>,
    line: Option<u32>,
    side: Option<u8>,
    policy: super::ScrollPolicy,
    name: String,
}

impl super::ReviewApp {
    fn paints_split(&self) -> bool {
        self.code.painted_mode(self.diff_mode) == DiffMode::Split
    }

    /// Layout whose rows are on screen, including while the left pane is closing.
    pub(super) fn painted_diff_mode(&self) -> DiffMode {
        if self.paints_split() {
            DiffMode::Split
        } else {
            DiffMode::Unified
        }
    }

    fn layouts_differ(&self) -> bool {
        self.paints_split() != (self.diff_mode == DiffMode::Split)
    }

    /// While the left pane is shrinking, the rows on screen are still the split
    /// rows. An instant land waits for the unified rows. An ease already uses
    /// the painted rows; its matching land replaces the one saved at the switch
    /// so the unified view opens where the user moved, not where the switch started.
    fn scroll_for_open_layout(
        &mut self,
        scroll: Option<super::ScrollRequest>,
    ) -> Option<super::ScrollRequest> {
        if self.layouts_differ() {
            match scroll {
                Some(request) if request.motion.instant() => Some(request),
                Some(request) => {
                    self.note_painted_ease(request);
                    Some(request)
                }
                None => None,
            }
        } else if scroll.is_some() {
            self.deferred_layout_scroll = None;
            scroll
        } else {
            self.deferred_layout_scroll.take()
        }
    }

    /// Remember a painted-row ease as a land in the layout the switch is opening.
    fn note_painted_ease(&mut self, request: super::ScrollRequest) {
        let Some((line, side)) = self.line_on_painted_row(request.line) else {
            return;
        };
        let target = self.row_in_mode(line, self.diff_mode, side);
        if self
            .deferred_layout_scroll
            .is_some_and(|pending| pending.motion.instant() && pending.line == target)
        {
            return;
        }
        self.deferred_layout_scroll = Some(
            super::ScrollRequest::range(target, target, request.policy)
                .with_motion(super::ScrollMotion::Land { from_top: None }),
        );
    }

    fn row_in_mode(&self, line: u32, mode: DiffMode, side: Option<u8>) -> u32 {
        let Some(session) = &self.session else {
            return line.max(1);
        };
        let SourceDocument::Diff { parsed, cache, .. } = &session.center else {
            return line.max(1);
        };
        super::text_view::diff_row_for_side_line(parsed, &cache.unified, line, mode, side)
            .unwrap_or(1)
    }

    /// Source line under a 1-based row of the layout currently painted.
    fn line_on_painted_row(&self, row_1based: u32) -> Option<(u32, Option<u8>)> {
        let session = self.session.as_ref()?;
        let SourceDocument::Diff { parsed, cache, .. } = &session.center else {
            return Some((row_1based, None));
        };
        let index = crate::idx(row_1based.saturating_sub(1));
        if self.paints_split() {
            let row = parsed.rows.get(index)?;
            if let Some(side) = session.highlight_side {
                let line = if side == 0 { row.left_no } else { row.right_no };
                if let Some(line) = line {
                    return Some((line, Some(side)));
                }
            }
            if let Some(line) = row.right_no {
                return Some((line, Some(1)));
            }
            return row.left_no.map(|line| (line, Some(0)));
        }
        let row = cache.unified.rows.get(index)?;
        if let Some(line) = row.new_no {
            Some((line, Some(1)))
        } else {
            row.old_no.map(|line| (line, Some(0)))
        }
    }

    /// Painted hunk span when `target_row` is the open hunk in the target layout.
    fn painted_span_for_target_row(&self, target_row: u32) -> Option<(u32, u32)> {
        let session = self.session.as_ref()?;
        let SourceDocument::Diff { cache, .. } = &session.center else {
            return None;
        };
        let mark = cache.hunk_marks.get(self.hunk_index?)?;
        let target_layout = if self.diff_mode == DiffMode::Split {
            crate::diff::DiffLayout::Split
        } else {
            crate::diff::DiffLayout::Unified
        };
        if crate::diff::hunk_scroll_row(mark, target_layout) != target_row {
            return None;
        }
        let painted_layout = if self.paints_split() {
            crate::diff::DiffLayout::Split
        } else {
            crate::diff::DiffLayout::Unified
        };
        Some((
            crate::diff::hunk_scroll_row(mark, painted_layout),
            crate::diff::hunk_scroll_end_row(mark, painted_layout),
        ))
    }

    fn hold_scroll() -> super::ScrollRequest {
        super::ScrollRequest::range(1, 1, super::ScrollPolicy::IfOffscreen)
            .with_motion(super::ScrollMotion::Hold)
    }

    fn prepare_frame_jump(&mut self, ctx: &egui::Context) -> (Option<super::ScrollRequest>, f32) {
        if self.internal_page().is_some() {
            return (None, 0.);
        }
        let mut motion = super::ScrollMotion::Ease;
        let taken = self.session.as_mut().and_then(|session| {
            let side = session.highlight_side;
            let name = std::mem::take(&mut session.scroll_name);
            let policy = std::mem::take(&mut session.scroll_policy);
            motion = std::mem::take(&mut session.scroll_motion);
            let rows = session.scroll_row.take();
            let line = if rows.is_some() {
                session.scroll_line = None;
                None
            } else {
                session.scroll_line.take()
            };
            (rows.is_some() || line.is_some()).then_some(TakenJump {
                rows,
                line,
                side,
                policy,
                name,
            })
        });
        let request = self.screen_scroll(taken.as_ref(), motion);
        let jump_key = self
            .session
            .as_ref()
            .map(|session| super::text_view::view_key(session, self.painted_diff_mode()));
        self.begin_frame_selection(ctx);
        // A view switch is already on the line. Do not ease, and do not flash
        // the jump highlight that rides along with an eased scroll.
        if motion.instant() {
            self.jump = None;
        } else if let Some(request) = request {
            let now = ctx.input(|input| input.time);
            let side = taken.as_ref().and_then(|jump| jump.side);
            let name = taken.map_or_else(String::new, |jump| jump.name);
            // Zen already paints its own cursor. Only explicit text destinations
            // should place a selection when the scroll finishes.
            let place_caret = self.nav_mode != super::NavMode::Zen
                || !name.is_empty()
                || self.jump_span.is_some();
            // Symbol, reference and search destinations all arrive here.
            // Use the displayed number, which may differ from the source line.
            if (!name.is_empty() || self.jump_span.is_some())
                && let Some((line, pane)) = self.line_on_painted_row(request.line)
            {
                self.nav_line_pulse = Some(super::NavLinePulse::jump(pane, line, now));
            }
            self.jump = Some(JumpMotion {
                side,
                view_key: jump_key.unwrap_or_default(),
                line: request.line,
                name,
                started: now,
                duration: JUMP_SECS,
                place_caret,
                span: self.jump_span.take(),
            });
        }
        self.settle_jump(ctx);
        let now = ctx.input(|input| input.time);
        (request, jump_pulse(self.jump.as_ref(), now))
    }

    /// Scroll request for the rows on screen.
    ///
    /// A row index belongs to one layout. While the left pane is still closing,
    /// an instant land is saved for the unified rows and the split scroller
    /// holds. An ease moves the split rows, and the saved land follows it.
    fn screen_scroll(
        &mut self,
        taken: Option<&TakenJump>,
        motion: super::ScrollMotion,
    ) -> Option<super::ScrollRequest> {
        let Some(taken) = taken else {
            if motion.instant() {
                let hold = Self::hold_scroll();
                if self.layouts_differ() {
                    self.deferred_layout_scroll = Some(hold);
                }
                return Some(hold);
            }
            return None;
        };
        let paint_mode = self.painted_diff_mode();
        let target_mode = self.diff_mode;
        if !self.layouts_differ() {
            let (row, end) = taken.rows.unwrap_or_else(|| {
                let line = taken.line.unwrap_or(1);
                let row = self.row_in_mode(line, target_mode, taken.side);
                (row, row)
            });
            return Some(super::ScrollRequest::range(row, end, taken.policy).with_motion(motion));
        }
        if motion.instant() {
            let (row, end) = if let Some(rows) = taken.rows {
                rows
            } else {
                let line = taken.line.unwrap_or(1);
                let row = self.row_in_mode(line, target_mode, taken.side);
                (row, row)
            };
            self.deferred_layout_scroll =
                Some(super::ScrollRequest::range(row, end, taken.policy).with_motion(motion));
            return Some(Self::hold_scroll());
        }
        if let Some(line) = taken.line {
            let painted = self.row_in_mode(line, paint_mode, taken.side);
            let target = self.row_in_mode(line, target_mode, taken.side);
            self.deferred_layout_scroll = Some(
                super::ScrollRequest::range(target, target, taken.policy)
                    .with_motion(super::ScrollMotion::Land { from_top: None }),
            );
            return Some(super::ScrollRequest::row(painted, taken.policy));
        }
        let (row, end) = taken.rows?;
        self.deferred_layout_scroll = Some(
            super::ScrollRequest::range(row, end, taken.policy)
                .with_motion(super::ScrollMotion::Land { from_top: None }),
        );
        Some(
            self.painted_span_for_target_row(row)
                .map_or_else(Self::hold_scroll, |(prow, pend)| {
                    super::ScrollRequest::range(prow, pend, taken.policy)
                }),
        )
    }

    fn gutter_span_for(&self, open_path: Option<&str>) -> Option<(u8, u32, u32)> {
        self.gutter
            .as_ref()
            .map(|drag| {
                let (start, end) = crate::shell::ordered_lines(drag.anchor, drag.head);
                (drag.side, start, end)
            })
            .or_else(|| self.nav_visual_span())
            .or_else(|| {
                self.draft.as_ref().and_then(|draft| {
                    let mode = if self
                        .session
                        .as_ref()
                        .is_some_and(|s| matches!(s.center, SourceDocument::Diff { .. }))
                    {
                        self.painted_diff_mode()
                    } else {
                        DiffMode::Unified
                    };
                    (open_path == Some(draft.path.as_str())).then_some((
                        crate::ui::CodePane::for_source(mode, draft.source_side).index(),
                        draft.start_line,
                        draft.end_line,
                    ))
                })
            })
    }

    fn tool_dock_mode(&self) -> layout::ToolDockMode {
        if self.tool_dock.open && self.tool_dock.expanded {
            layout::ToolDockMode::Expanded
        } else if self.tool_dock.open {
            layout::ToolDockMode::Open
        } else {
            layout::ToolDockMode::Collapsed
        }
    }

    /// Code column while Fullscreen is active. The exit chip anchors to its
    /// lower-right, and the progress pill sits just above that chip, so neither covers
    /// the tool dock or the floating scope headers at the top of the code.
    /// When a tool panel is expanded it covers the window, and the anchor is the whole area.
    fn fullscreen_anchor(&self, area: egui::Rect) -> egui::Rect {
        if let Some(dock_x) = self.dock_boundary_x
            && dock_x - area.left() > 8.0
        {
            return egui::Rect::from_min_max(area.left_top(), egui::pos2(dock_x, area.bottom()));
        }
        let widths =
            layout::fullscreen_widths(area.width(), self.tool_dock_width, self.tool_dock_mode());
        let center = workspace_rects(area, &widths).document;
        if center.width() > 8.0 { center } else { area }
    }

    fn paint_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        cmds: &mut Vec<Cmd>,
        metrics: &mut metrics::Pass,
    ) {
        let start = metrics.clock();
        column_ui(ui, rect, "col-files", |ui| {
            let focus = events::sidebar(ui, self, cmds);
            if focus.took_search_focus {
                self.project_search.focus = super::project_search::FocusRequest::None;
            }
            self.project_search.input_focused = focus.search_input_focused;
        });
        metrics.sidebar = start.elapsed();
    }

    fn paint_workspace(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        jump: (Option<super::ScrollRequest>, f32),
        metrics: &mut metrics::Pass,
        open_path: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) -> Option<super::IdentHit> {
        let (scroll, pulse) = jump;
        let page = self.internal_page();
        let reviewing_file = matches!(
            self.tabs.active().view.kind,
            crate::shell::ViewKind::PullDiff(n) if self.pulls.number() == Some(n)
        ) && self.pulls.has_review_source();
        if reviewing_file && self.pulls.take_inspection_request() {
            self.tool_dock
                .reveal(crate::ui::tool_dock::DockTool::Inspection);
        }
        let page_only = page.is_some()
            && !reviewing_file
            && self.tool_dock.windows == super::tool_dock::DetachedTools::None
            && !super::ai::quotes::chat_open(ui.ctx());
        let tool_dock_mode = if page_only {
            layout::ToolDockMode::Collapsed
        } else {
            self.tool_dock_mode()
        };
        let hide_sidebar = self.is_fullscreen() || self.sidebar_hidden;
        let widths = if hide_sidebar {
            layout::fullscreen_widths(area.width(), self.tool_dock_width, tool_dock_mode)
        } else {
            workspace_widths(
                area.width(),
                self.sidebar_width,
                self.tool_dock_width,
                tool_dock_mode,
            )
        };
        let rects = workspace_rects(area, &widths);
        super::ai::quotes::page_bounds(ui, rects.document, page_only.then_some(area.right()));
        self.left_handle_x = if hide_sidebar {
            area.left()
        } else {
            rects.sidebar.right()
        };
        self.dock_boundary_x =
            (self.tool_dock.open && !self.tool_dock.expanded).then_some(rects.tool_dock.left());
        self.project_search.input_focused = false;
        if !hide_sidebar {
            self.paint_sidebar(ui, rects.sidebar, cmds, metrics);
        }
        let start = metrics.clock();
        let (hit, editor_symbol) = if let Some(page) = page {
            let mut content = rects.document;
            if page_only {
                self.dock_boundary_x = None;
                content.set_right(area.right());
                if !hide_sidebar {
                    ui.painter().vline(
                        rects.sidebar.right(),
                        area.y_range(),
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                    if let Some(x) = workspace_drag(
                        ui,
                        "sidebar-boundary",
                        handle_rect(rects.sidebar.right(), area),
                    ) {
                        self.sidebar_width = (x - area.left()).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
                    }
                }
            }
            column_ui(ui, content, "col-center", |ui| {
                events::tab_bar(ui, &self.tabs, cmds);
                ui.push_id(self.tabs.active().id, |ui| {
                    events::internal_page(ui, page, self, cmds);
                });
            });
            if page_only {
                metrics.document = start.elapsed();
                ui.advance_cursor_after_rect(area);
                return None;
            }
            (None, None)
        } else {
            self.paint_document_area(ui, rects.document, scroll, pulse, open_path, cmds)
        };
        metrics.document = start.elapsed();
        let start = metrics.clock();
        let mut node_hover = None;
        column_ui(ui, rects.tool_dock, "tool-dock", |ui| {
            if reviewing_file {
                self.pulls.show_tool_dock(ui, &mut self.tool_dock);
            } else {
                node_hover = events::show_tool_dock(
                    ui,
                    &mut self.tool_dock,
                    self.index_wait.as_ref(),
                    self.analysis_wait
                        .as_ref()
                        .is_some_and(|wait| wait.progress_visible(self.progress_show_delay))
                        .into(),
                    self.session.as_ref().filter(|_| page.is_none()),
                    editor_symbol.as_deref(),
                    cmds,
                );
            }
        });
        metrics.tool_dock = start.elapsed();
        self.occurrence = node_hover
            .as_deref()
            .map(crate::shell::symbol_name_from_node)
            .map(str::to_owned);
        self.paint_workspace_dividers(ui, area, &rects);
        hit
    }

    fn paint_document_area(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        scroll: Option<super::ScrollRequest>,
        pulse: f32,
        open_path: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) -> (Option<super::IdentHit>, Option<String>) {
        let mut mode = self.diff_mode;
        let mut hit = None;
        let ratio = self.before_pane_width_share;
        let occurrence = self.occurrence.clone();
        let symbol_marks = self.symbol_occurrence_marks();
        let pin_washes = self.pin_washes();
        let pins = self.pins.clone();
        let gutter_span = self.gutter_span_for(open_path);
        let tab_id = self.tabs.active().id;
        let hunk_at = self.hunk_at;
        let hunk_index = self.hunk_index;
        let (find_active, find_scroll) = self.search.show(
            ui,
            self.session.as_ref().map(|s| &s.center),
            self.painted_diff_mode(),
            &self.code,
        );
        if let Some(error) = self.search.error.take() {
            self.error = Some(error);
        }
        let scroll = scroll.or(find_scroll);
        let scroll = self.scroll_for_open_layout(scroll);
        let nav_line_pulse = self.active_nav_line_pulse(ui.ctx());
        let pulse = pulse.max(self.line_border_arrival(ui.ctx()));
        let nav_split_focus = self.nav_split_focus();
        let chrome = self.center_chrome();
        let scroll_input = self.code_scroll_input(ui);
        column_ui(ui, rect, "col-center", |ui| {
            if chrome == super::text_view::DocumentChrome::Full {
                events::tab_bar(ui, &self.tabs, cmds);
            }
            let mut history = super::tab_bar::HistoryControls::new(&self.tabs);
            hit = super::text_view::paint_center(
                ui,
                &mut history,
                super::text_view::DocumentPaint {
                    session: self.session.as_ref(),
                    mode: &mut mode,
                    scroll,
                    pulse,
                    nav_line_pulse,
                    nav_split_focus,
                    zen_cursor: self.nav.cursor(),
                    zen_level: (self.nav_mode == super::NavMode::Zen).then(|| self.nav.level()),
                    code: &mut self.code,
                    before_pane_width_share: ratio,
                    cmds,
                    tab_id,
                    occurrence: occurrence.as_deref(),
                    mark_pane: self
                        .hover
                        .as_ref()
                        .and_then(|hover| hover.inspection_source),
                    symbol_marks: &symbol_marks,
                    pin_washes: &pin_washes,
                    pins: &pins,
                    gutter_span,
                    hunk_at,
                    hunk_index,
                    search: &mut self.search,
                    find_active,
                    open_deletion: &mut self.open_deletion,
                    deletion_popup: &mut self.deletion_popup,
                    annotations: super::inline_annotations::InlineAnnotationUi {
                        threads: &mut crate::ui::inline_annotations::Threads::default(),
                        mapped: self
                            .session
                            .as_ref()
                            .and_then(|session| match &session.center {
                                SourceDocument::Diff { cache, .. } => Some(&cache.mapped_unified),
                                _ => None,
                            }),
                        avatar: &|_| None,
                        comments: &[],
                        draft: &mut self.draft,
                        edit_id: &mut self.inline_editor_id,
                        draft_scroll: &mut self.inline_draft_flags.draft_scroll,
                        draft_focus: &mut self.inline_draft_flags.draft_focus,
                    },
                    hover_bar: self.hover.as_ref().and_then(|hover| hover.bar),
                    chrome,
                    line_wrap: self.line_wrap,
                },
            );
            events::tab_event(history.event, cmds);
        });
        if scroll.is_none()
            && mode == self.diff_mode
            && scroll_input.is_some_and(|input| input.moved(ui, &self.code))
        {
            self.deferred_layout_scroll = None;
            self.sync_code_position(None);
        }
        if self.diff_mode != mode {
            self.preserve_position_after_mode_button(mode);
            ui.ctx().request_repaint();
        }
        let editor_symbol = hit.as_ref().and_then(|hit| self.editor_symbol(hit));
        (hit, editor_symbol)
    }

    fn editor_symbol(&self, hit: &super::IdentHit) -> Option<String> {
        let session = self.session.as_ref()?;
        let pane = hit
            .inspection_source
            .unwrap_or(super::inspection::InspectionSource::After);
        super::inspection::call_path_in(&session.inspections, pane)?;
        let index = session.index_for(pane)?;
        let file = session.source_path(pane, &hit.file);
        index.symbol_address(file, hit.line?, hit.column?, &hit.name)
    }

    /// Fullscreen is the code rows alone. Every other layout keeps the tabs and diff header.
    fn center_chrome(&self) -> super::text_view::DocumentChrome {
        if self.is_fullscreen() {
            super::text_view::DocumentChrome::Code
        } else {
            super::text_view::DocumentChrome::Full
        }
    }

    fn paint_workspace_dividers(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        rects: &layout::WorkspaceRects,
    ) {
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        let hide_sidebar = self.is_fullscreen() || self.sidebar_hidden;
        if !self.tool_dock.expanded {
            if !hide_sidebar {
                ui.painter()
                    .vline(rects.sidebar.right(), area.y_range(), stroke);
            }
            ui.painter()
                .vline(rects.tool_dock.left(), area.y_range(), stroke);
        }
        if !hide_sidebar
            && !self.tool_dock.expanded
            && let Some(x) = workspace_drag(
                ui,
                "sidebar-boundary",
                handle_rect(rects.sidebar.right(), area),
            )
        {
            self.sidebar_width = (x - area.left()).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        }
        if self.tool_dock.open
            && !self.tool_dock.expanded
            && let Some(x) = workspace_drag(
                ui,
                "dock-boundary",
                handle_rect(rects.tool_dock.left(), area),
            )
        {
            let side = if hide_sidebar { 0.0 } else { SIDEBAR_MIN };
            let max_tool_dock = (area.width() - side - DOCUMENT_MIN).max(TOOL_DOCK_MIN);
            self.tool_dock_width = clamp_width(area.right() - x, TOOL_DOCK_MIN, max_tool_dock);
        }
        ui.advance_cursor_after_rect(area);
    }

    fn finish_frame_interactions(
        &mut self,
        ui: &mut egui::Ui,
        hit: Option<&super::IdentHit>,
        open_path: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) {
        if self.internal_page().is_none() {
            self.finish_code_interactions(ui, hit, open_path, cmds);
        }
        events::folder_picker(
            ui,
            self.picker.as_mut(),
            self.picker_wait.as_ref(),
            self.progress_show_delay,
            cmds,
        );
        if self.about == super::AboutState::Open {
            events::about_window(ui, cmds);
        }

        self.handle_drag_and_drop(ui, cmds);
        self.apply_menu(cmds);
        self.handle_history_shortcuts(ui.ctx(), cmds);
        if self.jump.is_some() || !cmds.is_empty() {
            ui.ctx().request_repaint();
        }
    }

    fn hover_phase(&self) -> Option<Phase> {
        let session = self.session.as_ref()?;
        if session.trust != crate::analysis::TrustChoice::Trusted {
            return Some(Phase::SyntaxOnly);
        }
        if let Some(wait) = &self.analysis_wait {
            return wait
                .progress_visible(self.progress_show_delay)
                .then_some(Phase::Analyzing(wait.analyzer));
        }
        // The before-side index may still be running after current-side analysis stops.
        if !session.index_ready
            && let Some(wait) = &self.index_wait
        {
            return wait
                .progress_visible(self.progress_show_delay)
                .then_some(Phase::Indexing);
        }
        Some(Phase::SyntaxOnly)
    }

    fn finish_code_interactions(
        &mut self,
        ui: &mut egui::Ui,
        hit: Option<&super::IdentHit>,
        open_path: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) {
        self.finish_frame_selection(ui.ctx());
        place_hover(&self.code, &mut self.hover, open_path);
        let dragging = self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging);
        if let Some(hit) = hit
            && !super::type_hover::shortcut(
                ui,
                hit,
                self.session
                    .as_ref()
                    .and_then(|s| s.index_for(super::inspection::InspectionSource::After))
                    .and_then(|idx| idx.hover_client(&hit.file)),
            )
        {
            if hit.jump || hit.new_tab {
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, SourceDocument::Diff { .. }));
                cmds.push(Cmd::Goto {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                    column: hit.column,
                    from_diff,
                    new_tab: hit.new_tab,
                    role: hit.role,
                    inspection_source: hit.inspection_source,
                });
            } else if ui.input(|i| i.pointer.primary_clicked()) {
                cmds.push(Cmd::Focus {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                    column: hit.column,
                    role: hit.role,
                    inspection_source: hit.inspection_source,
                });
            }
        }
        let drag = if dragging {
            super::text_view::DragState::Dragging
        } else {
            super::text_view::DragState::Idle
        };
        let hover_hit = hit.map(|hit| self.hover_hit_for(hit));
        let phase = self.hover_phase();
        update_hover_toolbar(
            ui,
            &mut self.code,
            &mut self.hover,
            super::type_hover::Source {
                interactive: None,
                index: self
                    .session
                    .as_ref()
                    .and_then(|s| s.index_for(super::inspection::InspectionSource::After)),
                phase,
            },
            hover_hit,
            drag,
            cmds,
        );
        self.copy_selection(ui.ctx());
        if dragging {
            ui.ctx().request_repaint();
        }
    }

    fn handle_history_shortcuts(&self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        let typing = ctx.text_edit_focused()
            || self.project_search.input_focused
            || ctx.memory(|mem| self.inline_editor_id.is_some_and(|id| mem.has_focus(id)));
        let (mouse_back, mouse_forward, alt_left, alt_right) = ctx.input(|input| {
            (
                input.pointer.button_pressed(egui::PointerButton::Extra1),
                input.pointer.button_pressed(egui::PointerButton::Extra2),
                input.modifiers.alt && input.key_pressed(egui::Key::ArrowLeft),
                input.modifiers.alt && input.key_pressed(egui::Key::ArrowRight),
            )
        });
        if mouse_back || (alt_left && !typing) {
            cmds.push(Cmd::Back);
        }
        if mouse_forward || (alt_right && !typing) {
            cmds.push(Cmd::Forward);
        }
    }

    fn handle_drag_and_drop(&mut self, ui: &egui::Ui, cmds: &mut Vec<Cmd>) {
        let (hovered_files, dropped_paths) = ui.ctx().input(|input| {
            let hovered = input.raw.hovered_files.clone();
            let dropped: Vec<std::path::PathBuf> = input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect();
            (hovered, dropped)
        });

        if !dropped_paths.is_empty() {
            self.hover_drop = None;
            self.hover_probe = None;
            events::dropped_files(&dropped_paths, cmds);
            return;
        }

        if hovered_files.is_empty() {
            self.hover_drop = None;
            self.hover_probe = None;
            return;
        }

        let raw_paths: Vec<Option<std::path::PathBuf>> =
            hovered_files.iter().map(|file| file.path.clone()).collect();
        let needs_refresh = self
            .hover_drop
            .as_ref()
            .is_none_or(|cache| cache.raw_paths != raw_paths);
        if needs_refresh {
            self.hover_probe = None;
            self.hover_drop =
                super::drop_overlay::classify_hovered_paths(&hovered_files).map(|candidate| {
                    let preview = match candidate {
                        super::drop_overlay::HoveredCandidate::Single(path) => {
                            self.start_hover_probe(path.clone());
                            super::drop_overlay::DropPreview::Folder(path)
                        }
                        super::drop_overlay::HoveredCandidate::Unknown => {
                            super::drop_overlay::DropPreview::Unknown
                        }
                        super::drop_overlay::HoveredCandidate::Multiple(count) => {
                            super::drop_overlay::DropPreview::Multiple(count)
                        }
                    };
                    super::HoverDropCache { raw_paths, preview }
                });
        }
        if let Some(cache) = &self.hover_drop {
            events::drop_overlay(ui, ui.ctx().viewport_rect(), &cache.preview);
        }
    }

    pub(super) fn poll_background(&mut self, ctx: &egui::Context) {
        if self.ranking.poll().is_err() {
            self.error = Some("Command panel worker stopped unexpectedly.".into());
        }
        self.poll_find();
        let _ = self.repaint_ctx.set(ctx.clone());
        self.poll_deferred_nav_load(ctx);
        self.poll_open(ctx);
        // Bind preview mode to the newly installed document before its first paint.
        let pending = self.poll_view(ctx);
        let previous_mode = self.diff_mode;
        let local = self
            .session
            .as_ref()
            .filter(|_| self.internal_page().is_none());
        let settings = self.preferences.settings();
        let mut action =
            self.code
                .preview
                .local(ctx, local, settings, &mut self.diff_mode, self.hunk_index);
        // Hunk rows and pane focus depend on the newly opened Markdown layout.
        if let Some(landing) = pending {
            self.apply_pending_file_landing(landing);
        } else if self.diff_mode != previous_mode {
            self.nav
                .sync_diff_layout_for_side(self.diff_mode, local.and_then(|s| s.highlight_side));
        }
        let settings = self.preferences.settings();
        if let Some(session) = &self.session {
            let page = self.internal_page();
            let active = self.sidebar_tab == SidebarTab::Pulls
                || matches!(page, Some(crate::shell::InternalPage::PullRequest(_)));
            if active || self.pulls.started() {
                self.pulls.sync_github(&self.github, ctx, &session.root);
                self.pulls
                    .poll(ctx, &self.preferences.settings().trusted_pr_authors);
                self.pulls.sync_pull_settings(self.preferences.settings());
                self.pulls.set_view(self.line_wrap, self.nav_mode);
            }
            self.pulls.sync_parked(&self.tabs, session.trust);
            if let Some(crate::shell::InternalPage::PullRequest(n)) = page {
                let tab = self.tabs.active_mut();
                self.pulls.restore(tab.id, n, &tab.view, ctx, &session.root);
                self.pulls.update_visit(tab.id, &mut tab.view);
                self.pulls
                    .poll_images(ctx, n, &self.preferences.settings().image_repos);
                // PR source polling can install a file from the review tree.
                self.pulls
                    .poll_source_index(ctx, &session.root, session.trust);
                action = self.pulls.poll_file_preview(ctx, tab.id, n, settings);
            } else if self.pulls.visible() {
                // Preserve tab positions, but never route Zen keys to a hidden patch.
                self.pulls
                    .handle(super::pulls::Event::Close, ctx, &session.root);
            }
        }
        // Consume even a miss so a later refresh cannot interrupt another review.
        if !self.pulls.unavailable()
            && let Some(target) = self.pending_preview_target.take()
            && let Some(event) = self.pulls.preview_open(&target)
        {
            self.apply(Cmd::PullRequest(event));
        }
        if let Some(event) = action {
            self.apply(events::preview(ctx, event));
            ctx.request_repaint();
        }
        if let Some(checkout) = self.pulls.checkout.take()
            && let Some(session) = &mut self.session
        {
            session.checked_out_branch = Some(checkout.branch);
            session.tree = checkout.tree;
            session.tree_truncated = checkout.truncated;
        }
        if let Some(catalog) = self.pulls.refreshed_branches.take()
            && let Some(session) = &mut self.session
        {
            session.branches = catalog.names;
            session.remote_tips = catalog.remote_tips;
            session
                .branch_stats
                .retain(|name, _| session.branches.binary_search(name).is_ok());
            self.start_branch_stats();
        }
        if self.in_review()
            && let Some(request) = self.pulls.take_navigation(self.tabs.active().id)
        {
            self.navigate_patch(request);
        }
        self.poll_picker(ctx);
        self.poll_trust(ctx);
        self.poll_search(ctx);
        self.poll_hover_probe(ctx);
        self.poll_index(ctx);
        self.poll_analysis(ctx);
        self.poll_highlight(ctx);
        self.poll_scopes(ctx);
        self.poll_minimap(ctx);
        self.poll_git(ctx);
        self.poll_cli(ctx);
        self.poll_commits(ctx);
        self.poll_branch_stats(ctx);
    }

    fn apply_navigation_shortcuts(&mut self, ctx: &egui::Context) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        // Capture Zen navigation keys (including Tab/Shift+Tab and Ctrl+F)
        // before in-file Find and before any widget paints so egui's Tab focus traversal
        // never moves focus into inputs while Zen mode is active.
        self.take_nav_shortcuts(ctx, &mut cmds);
        if self.internal_page().is_some() {
            // Open the PR editor before paint so it receives the first typed
            // character. Apply any preceding motions in order.
            if matches!(
                cmds.last(),
                Some(Cmd::NavKey(
                    crate::ui::nav::NavKey::Comment | crate::ui::nav::NavKey::Ask
                ))
            ) {
                for cmd in cmds {
                    self.apply(cmd);
                }
                return Vec::new();
            }
            return cmds;
        }
        // Apply the key before the composer and the map paint, so Tab changes both this frame.
        let mut later = Vec::new();
        for cmd in cmds {
            if matches!(cmd, Cmd::NavKey(_)) {
                self.apply(cmd);
            } else {
                later.push(cmd);
            }
        }
        self.sync_zen_composer();
        if !self.command_panel.is_open() {
            self.take_find_shortcut(ctx);
        }
        later
    }

    fn handle_panel_and_tab_shortcuts(&mut self, ctx: &egui::Context) {
        self.take_command_panel_shortcut(ctx);
        // Before widgets paint. A click in this frame then names a tab in the
        // strip that remains. egui uses Ctrl+W to delete the previous word.
        if self.take_close_tab_shortcut(ctx) {
            self.close_tab(self.tabs.active_index());
        }
        if self.command_panel.is_open() {
            // A PR page handles Find later, when its document paints.
            find_bar::DocumentFind::consume_shortcut(ctx);
            // Tab switches lists inside the panel. Do not let it walk toolbar focus.
            ctx.memory_mut(|mem| {
                mem.move_focus(egui::FocusDirection::None);
            });
        } else {
            self.take_project_search_shortcut(ctx);
        }
    }

    fn paint_trust_banner(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let ask = self
            .session
            .as_ref()
            .is_some_and(|session| session.trust == crate::analysis::TrustChoice::Ask);
        if ask {
            let package = self
                .session
                .as_ref()
                .map_or(super::trust::SwiftPackage::Absent, |session| {
                    session.swift_package
                });
            egui::Panel::top("trust").show(ui, |ui| match super::trust::show(ui, package) {
                super::trust::TrustBannerEvent::Trust => cmds.push(Cmd::TrustProject),
                super::trust::TrustBannerEvent::Syntax => cmds.push(Cmd::SyntaxOnly),
                super::trust::TrustBannerEvent::None => {}
            });
        }
    }

    pub(super) fn paint_ui(&mut self, ui: &mut egui::Ui) {
        let mut metrics = self.preferences.metrics.begin();
        let _ = self.repaint_ctx.set(ui.ctx().clone());
        self.sync_appearance(ui.ctx());
        // egui constructed the root Ui before we applied the current preferences.
        ui.set_style(ui.ctx().global_style());
        self.column_shade = super::appearance::Shade::current(ui);
        self.frame_time = ui.ctx().input(|input| input.time);
        self.observe_fullscreen_viewport(ui.ctx());
        self.code.begin_layout(ui.ctx(), self.diff_mode);
        self.sync_find_view();
        self.sync_minimap();
        self.pulls.set_zen(self.nav_mode);
        self.handle_panel_and_tab_shortcuts(ui.ctx());
        self.sync_local_inline_drafts();
        let mut cmds = self.apply_navigation_shortcuts(ui.ctx());
        self.project_shortcuts(ui.ctx(), &mut cmds);
        self.menu_shortcuts(ui.ctx(), &mut cmds);
        if let Some((action, editor)) = self.pending_edit.take() {
            action.send(ui.ctx(), editor);
        }
        let jump = self.prepare_frame_jump(ui.ctx());
        let fullscreen = self.is_fullscreen();
        if !fullscreen && !self.tool_dock.expanded {
            let start = metrics.clock();
            egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &mut cmds));
            metrics.top = start.elapsed();
            self.paint_trust_banner(ui, &mut cmds);
            let start = metrics.clock();
            self.paint_status_bar(ui, &mut cmds);
            metrics.status = start.elapsed();
        }
        if !self.tool_dock.expanded {
            super::ai::console::drawer(ui, &mut self.console_open);
        }
        let area = ui.available_rect_before_wrap();
        super::appearance::paint_column_ground(ui, area);
        let open_path = self
            .session
            .as_ref()
            .and_then(session::selected_path)
            .map(str::to_owned);
        let composer_was_zen = self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.source == crate::shell::DraftSource::Zen);
        self.prepare_ai(ui.ctx());
        let hit = self.paint_workspace(
            ui,
            area,
            jump,
            &mut metrics,
            open_path.as_deref(),
            &mut cmds,
        );
        self.finish_ai(ui.ctx());
        if let Some(placement) = super::ai::take_settings(ui.ctx()) {
            cmds.push(events::page_command(
                crate::shell::InternalPage::AiModels,
                placement,
            ));
        }
        self.finish_frame_interactions(ui, hit.as_ref(), open_path.as_deref(), &mut cmds);
        if fullscreen {
            let anchor = self.fullscreen_anchor(area);
            let chip = self.paint_fullscreen_chip(ui, anchor, &mut cmds);
            if let Some(progress) = self.active_background_progress() {
                let above = Self::anchor_above_chip(anchor, chip);
                events::overlay_progress(ui, above, &progress, &mut cmds);
            } else if let Some(crate::shell::InternalPage::PullRequest(n)) = self.internal_page()
                && self.pulls.has_cleanup_notice(n)
            {
                let above = Self::anchor_above_chip(anchor, chip);
                events::overlay_cleanup(ui, above, &self.pulls, n, &mut cmds);
            }
        }
        self.mirror_composer_mode_to_nav();
        if composer_was_zen
            && self
                .draft
                .as_ref()
                .is_none_or(|draft| draft.source != crate::shell::DraftSource::Zen)
        {
            self.nav.finish_composing();
        }
        self.paint_nav_map(ui, area, &mut cmds);
        self.paint_command_panel(ui, &mut cmds);
        self.apply_frame_commands(ui, cmds);
        self.schedule_pending_progress_repaints(ui.ctx());
        self.sync_fullscreen_viewport(ui.ctx());
        self.sync_tab();
        self.github.sync_pages(&self.tabs);
        metrics.finish(ui.ctx(), &self.preferences.metrics);
    }

    fn project_shortcuts(&self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        if self.picker.is_none() && !self.command_panel.is_open() {
            Self::take_settings_shortcut(ctx, cmds);
            if !ctx.any_popup_open() {
                ctx.input_mut(|input| {
                    if input.consume_key(egui::Modifiers::COMMAND, egui::Key::O) {
                        cmds.push(Cmd::Browse);
                    }
                    if self.session.is_some()
                        && input.consume_key(egui::Modifiers::COMMAND, egui::Key::R)
                    {
                        cmds.push(Cmd::Refresh);
                    }
                });
            }
        }
    }

    fn apply_frame_commands(&mut self, ui: &egui::Ui, cmds: Vec<Cmd>) {
        for cmd in cmds {
            match cmd {
                Cmd::ToggleZen => self.toggle_zen_mode(ui.ctx()),
                Cmd::Palette(
                    super::command_panel::CommandId::EnterZen
                    | super::command_panel::CommandId::ExitZen,
                ) => {
                    self.toggle_zen_mode(ui.ctx());
                }
                Cmd::Palette(super::command_panel::CommandId::Exit) => {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Cmd::Palette(id) => self.apply_palette(id),
                other => self.apply(other),
            }
        }
    }
}

impl eframe::App for super::ReviewApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        super::ai::poll(ctx, &self.tabs);
        self.github.sync_pages(&self.tabs);
        self.github.poll(ctx);
        self.poll_background(ctx);
        super::ai::providers(ctx, self.session.as_ref().map(|s| s.root.as_path()));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.paint_ui(ui);
        super::copy_menu::show(ui.ctx());
        super::ai::quotes::finish(ui.ctx());
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if visuals.dark_mode {
            // eframe's default clear. Dark mode leaves it showing between the
            // panels, so a different color would change the editor ground.
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        } else {
            egui::Color32::WHITE.to_normalized_gamma_f32()
        }
    }
}

#[cfg(test)]
mod occurrence_hover_tests {
    use super::paint_washes;

    const PATH: &str = "src/resolve.rs";

    #[test]
    fn markdown_prose_does_not_open_a_hover_toolbar() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = crate::ui::ReviewApp::new(None);
        let text = "A cache hit returns the saved value.";
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "README.md",
            text,
        ));
        let paint = |app: &mut crate::ui::ReviewApp, time, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1120., 740.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| app.paint_ui(ui),
            )
            .drop_without_applying_deltas();
        };
        paint(&mut app, 0., vec![]);
        let pointer = identifier_point(&app, 1, text, "cache");
        paint(&mut app, 0.1, vec![egui::Event::PointerMoved(pointer)]);
        paint(&mut app, 1., vec![]);
        let hover = app.hover.as_ref().expect("pointer over the Markdown word");
        assert_eq!(hover.name, "cache");
        assert!(hover.bar.is_none(), "ordinary prose opened a toolbar");
    }

    #[test]
    fn toolbar_waits_on_each_symbol_unless_ctrl_is_pressed() {
        use crate::ui::{CodeState, NameRole, hover_toolbar::ToolbarOffer, text_view, type_hover};
        let ctx = egui::Context::default();
        let mut current = None;
        let mut code = CodeState::default();
        let mut frame = |time, x, modifiers| {
            let pointer = egui::pos2(x, 250.);
            let token = egui::Rect::from_min_size(
                egui::pos2(if x < 160. { 100. } else { 160. }, 240.),
                egui::vec2(60., 20.),
            );
            let input = egui::RawInput {
                time: Some(time),
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pointer),
                ],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let start = usize::from(x >= 160.) * 6;
                let hit = text_view::HoverHit {
                    name: "value".into(),
                    file: "main.rs".into(),
                    line: Some(1),
                    start,
                    end: start + 5,
                    side: 0,
                    token,
                    column: Some(0),
                    offer: ToolbarOffer {
                        references: true,
                        ..Default::default()
                    },
                    role: NameRole::Value,
                    inspection_source: None,
                };
                super::update_hover_toolbar(
                    ui,
                    &mut code,
                    &mut current,
                    type_hover::Source {
                        index: None,
                        interactive: None,
                        phase: None,
                    },
                    token.contains(pointer).then_some(hit),
                    text_view::DragState::Idle,
                    &mut Vec::new(),
                );
            })
            .drop_without_applying_deltas();
            current.as_ref().and_then(|h| h.bar).is_some()
        };
        let plain = egui::Modifiers::NONE;
        assert!(!frame(0., 110., plain));
        assert!(!frame(0.25, 170., plain));
        assert!(!frame(0.4, 180., plain));
        assert!(frame(0.61, 180., plain));
        assert!(!frame(0.7, 110., plain));
        assert!(frame(0.71, 110., egui::Modifiers::CTRL));
        assert!(frame(0.72, 110., plain));
        assert!(!frame(0.73, 300., plain));
        assert!(frame(0.74, 170., egui::Modifiers::CTRL));
        let settings = crate::settings::UserSettings {
            symbol_hover_delay_ms: 100,
            ..Default::default()
        };
        crate::ui::appearance::apply_style(&ctx, &settings, &[]);
        assert!(!frame(1., 110., plain));
        assert!(!frame(1.08, 300., plain));
        assert!(!frame(1.09, 110., plain));
        assert!(!frame(1.12, 110., plain));
        assert!(frame(1.2, 110., plain));
    }

    #[test]
    fn hovering_the_name_parameter_washes_both_body_uses_in_the_diff() {
        let (mut app, source, _dir) = open_name_diff();
        let param_line = line_no(&source, "        name: &str,");
        let call_line = line_no(&source, "        self.resolve_at_column(name)");
        let closure_line = line_no(&source, "toolbar_symbol(name, resolved.best)");
        let string_line = line_no(&source, "let _ = \"name\"");
        let comment_line = line_no(&source, "// name in a comment");
        let other_line = line_no(&source, "pub fn other");
        let other_use = line_no(&source, "name.is_empty()");

        let ctx = egui::Context::default();
        let _ = paint_washes(&mut app, &ctx, 0.1, None, &[]);
        let pointer = identifier_point(&app, param_line, "        name: &str,", "name");
        let (hit, _) = paint_washes(&mut app, &ctx, 0.2, Some(pointer), &[]);
        let hit = hit.expect("the pointer is on the parameter in the diff");
        assert_eq!(hit.name, "name");
        assert_eq!(hit.line, Some(param_line));
        let hover_hit = app.hover_hit_for(&hit);
        assert_eq!(hover_hit.offer.explain.unwrap().kind, "variable");
        assert!(
            !hover_hit.offer.calls,
            "a parameter does not open the call-path toolbar"
        );
        assert!(
            hover_hit.offer.references,
            "a parameter lists the places it is read or written"
        );
        app.hover = super::super::text_view::settle_hover(
            None,
            Some(pointer),
            Some(hover_hit),
            super::super::text_view::DragState::Idle,
            super::super::text_view::ScrollActivity::Steady,
        );
        app.hover = super::super::text_view::finish_hover(
            app.hover.take(),
            Some(pointer),
            None,
            super::super::text_view::ScrollActivity::Steady,
        );
        assert!(
            app.hover
                .as_ref()
                .is_some_and(|hover| hover.offer.references && !hover.offer.calls),
            "the parameter hover lists references and does not offer call path"
        );

        let marks = app.symbol_occurrence_marks();
        let got = marked(&source, &marks);
        assert!(
            got.contains(&(param_line, "name".to_owned())),
            "the parameter itself, got {got:?}"
        );
        assert!(
            got.contains(&(call_line, "name".to_owned())),
            "the call argument, got {got:?}"
        );
        assert!(
            got.contains(&(closure_line, "name".to_owned())),
            "the use inside the closure, got {got:?}"
        );
        assert_eq!(got.len(), 3, "only that binding, got {got:?}");
        let absent = [string_line, comment_line, other_line, other_use];
        assert!(
            got.iter().all(|(line, _)| !absent.contains(line)),
            "a string, a comment, and the other function stay out, got {got:?}"
        );

        let (_, washes) = paint_washes(&mut app, &ctx, 0.3, None, &marks);
        assert_washed_binding(
            &washes,
            &[param_line, call_line, closure_line],
            &[string_line, comment_line, other_line, other_use],
        );
    }

    fn assert_washed_binding(
        washes: &[(u32, egui::Color32, f32)],
        included: &[u32],
        excluded: &[u32],
    ) {
        let mut wash_color = None;
        for &line in included {
            let painted: Vec<_> = washes
                .iter()
                .filter(|(found, _, _)| *found == line)
                .collect();
            assert_eq!(painted.len(), 1, "line {line} is washed, got {washes:?}");
            let (color, height) = (painted[0].1, painted[0].2);
            assert!(
                color.a() >= 90 && color.a() < 140,
                "visible wash, still quieter than a selection, got {color:?}"
            );
            assert!(color.b() > color.r(), "hyperlink tint, got {color:?}");
            assert!(height < crate::ui::text_view::ROW_H - 1.0);
            assert_eq!(wash_color.get_or_insert(color), &color);
        }
        for &line in excluded {
            assert!(
                washes.iter().all(|(found, _, _)| *found != line),
                "line {line} is not washed, got {washes:?}"
            );
        }
    }

    #[test]
    fn a_pinned_parameter_stays_marked_after_the_pointer_leaves() {
        let (mut app, source, _dir) = open_name_diff();
        let param_text = "        name: &str,";
        let param_line = line_no(&source, param_text);
        let call_line = line_no(&source, "        self.resolve_at_column(name)");
        let closure_line = line_no(&source, "toolbar_symbol(name, resolved.best)");
        let string_text = "        let _ = \"name\";";
        let string_line = line_no(&source, string_text);
        let comment_text = "        // name in a comment";
        let comment_line = line_no(&source, comment_text);
        let other_text = "    pub fn other(&self, name: &str) -> bool {";
        let other_line = line_no(&source, other_text);
        let other_use = line_no(&source, "name.is_empty()");

        let param = address_at(&app, param_line, param_text).expect("the parameter resolves");
        let other = address_at(&app, other_line, other_text).expect("the other parameter resolves");
        assert_ne!(
            param, other,
            "two parameters that share a spelling stay distinct"
        );
        assert!(
            address_at(&app, string_line, string_text).is_none(),
            "a string is not a symbol that can be kept marked"
        );
        assert!(
            address_at(&app, comment_line, comment_text).is_none(),
            "a plain comment is not a symbol that can be kept marked"
        );

        app.hover = None;
        pick_color(&mut app, &param, super::super::PinColor::Amber);
        assert_eq!(app.pins.len(), 1);
        pick_color(&mut app, &param, super::super::PinColor::Green);
        assert_eq!(
            app.pins.len(),
            1,
            "choosing another color replaces the first"
        );
        pick_color(&mut app, &other, super::super::PinColor::Violet);

        let ctx = egui::Context::default();
        let (_, kept) = paint_washes(&mut app, &ctx, 0.4, None, &[]);
        assert_kept(&kept, param_line, super::super::PinColor::Green);
        assert_kept(&kept, call_line, super::super::PinColor::Green);
        assert_kept(&kept, closure_line, super::super::PinColor::Green);
        assert_kept(&kept, other_line, super::super::PinColor::Violet);
        assert_kept(&kept, other_use, super::super::PinColor::Violet);
        assert_unmarked(&kept, string_line);
        assert_unmarked(&kept, comment_line);

        let byte =
            super::super::text_view::column_byte(param_text, param_text.find("name").unwrap());
        let hover_marks = app
            .session
            .as_ref()
            .expect("session")
            .index
            .occurrence_marks(PATH, param_line, byte, "name");
        let (_, hovered) = paint_washes(&mut app, &ctx, 0.5, None, &hover_marks);
        assert_kept(&hovered, param_line, super::super::PinColor::Green);
        assert_kept(&hovered, call_line, super::super::PinColor::Green);
        assert_kept(&hovered, closure_line, super::super::PinColor::Green);

        app.code.menu_pick = Some(super::super::MenuPick::ClearPin {
            file: PATH.to_owned(),
            address: param,
        });
        app.apply_menu(&mut Vec::new());
        let (_, one_left) = paint_washes(&mut app, &ctx, 0.6, None, &[]);
        assert_unmarked(&one_left, param_line);
        assert_unmarked(&one_left, call_line);
        assert_unmarked(&one_left, closure_line);
        assert_kept(&one_left, other_line, super::super::PinColor::Violet);
        assert_kept(&one_left, other_use, super::super::PinColor::Violet);

        app.code.menu_pick = Some(super::super::MenuPick::ClearPins);
        app.apply_menu(&mut Vec::new());
        assert!(app.pins.is_empty());
        let (_, none) = paint_washes(&mut app, &ctx, 0.7, None, &[]);
        assert!(
            none.is_empty(),
            "clearing highlights removes every kept mark, got {none:?}"
        );
    }

    #[test]
    fn rust_match_arm_hover_offers_references_in_a_diff() {
        let lines = [
            "fn draw(input: MinimapInput) {",
            "    match input {",
            "        MinimapInput::Diff {",
            "            layout,",
            "            after_highlights,",
            "            before_highlights,",
            "        } => render(layout, after_highlights, before_highlights),",
            "        _ => (),",
            "    }",
            "}",
        ];
        let (mut app, source, _dir) = open_diff(&lines, 3, "            layout: mode,");
        let ctx = egui::Context::default();
        let _ = paint_washes(&mut app, &ctx, 0.1, None, &[]);
        for (row, name) in [
            (3, "layout"),
            (4, "after_highlights"),
            (5, "before_highlights"),
        ] {
            let line = line_no(&source, lines[row]);
            let pointer = identifier_point(&app, line, lines[row], name);
            let (hit, _) = paint_washes(&mut app, &ctx, 0.2, Some(pointer), &[]);
            let hit = hit.expect("pointer on match binding");
            assert_eq!(hit.name, name);
            let hover = app.hover_hit_for(&hit);
            assert!(
                hover.offer.definition && hover.offer.references && !hover.offer.calls,
                "{name}"
            );
        }
    }

    fn open_name_diff() -> (crate::ui::ReviewApp, String, crate::test_support::TempDir) {
        let lines = [
            "impl Index {",
            "    pub fn shows_toolbar(",
            "        &self,",
            "        name: &str,",
            "    ) -> bool {",
            "        let _ = \"name\";",
            "        // name in a comment",
            "        self.resolve_at_column(name)",
            "            .is_some_and(|resolved| toolbar_symbol(name, resolved.best))",
            "    }",
            "",
            "    pub fn other(&self, name: &str) -> bool {",
            "        name.is_empty()",
            "    }",
            "}",
        ];
        let changed = lines
            .iter()
            .position(|line| line.contains("toolbar_symbol"))
            .expect("changed body line");
        open_diff(
            &lines,
            changed,
            "            .is_some_and(|resolved| resolved.unique)",
        )
    }

    fn open_diff(
        lines: &[&str],
        changed: usize,
        old_line: &str,
    ) -> (crate::ui::ReviewApp, String, crate::test_support::TempDir) {
        let source = format!("{}\n", lines.join("\n"));
        let diff = unified_diff(lines, changed, old_line);
        let dir = crate::test_support::TempDir::with_files("occ-pin", &[(PATH, source.as_str())]);
        let index = crate::symbols::index_repo(&dir);
        let mut app = crate::ui::ReviewApp::new(None);
        app.diff_mode = crate::ui::DiffMode::Unified;
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            PATH,
            &source,
        ));
        app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
            PATH.to_owned(),
            crate::diff::parse_unified(&diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        (app, source, dir)
    }

    fn address_at(app: &crate::ui::ReviewApp, line: u32, text: &str) -> Option<String> {
        let start = text.find("name").expect("name");
        let byte = super::super::text_view::column_byte(text, start);
        app.session
            .as_ref()
            .expect("session")
            .index
            .symbol_address(PATH, line, byte, "name")
    }

    fn pick_color(app: &mut crate::ui::ReviewApp, address: &str, color: super::super::PinColor) {
        app.code.menu_pick = Some(super::super::MenuPick::Pin {
            file: PATH.to_owned(),
            address: address.to_owned(),
            color,
        });
        app.apply_menu(&mut Vec::new());
    }

    fn assert_kept(washes: &[(u32, egui::Color32, f32)], line: u32, color: super::super::PinColor) {
        let painted: Vec<_> = washes
            .iter()
            .filter(|(found, _, _)| *found == line)
            .collect();
        assert_eq!(
            painted.len(),
            1,
            "line {line} keeps one mark, got {washes:?}"
        );
        assert_eq!(
            painted[0].1,
            color.fill(),
            "line {line} uses the color that was kept"
        );
        assert!(painted[0].2 < crate::ui::text_view::ROW_H - 1.0);
    }

    fn assert_unmarked(washes: &[(u32, egui::Color32, f32)], line: u32) {
        assert!(
            washes.iter().all(|(found, _, _)| *found != line),
            "line {line} is not marked, got {washes:?}"
        );
    }

    fn identifier_point(
        app: &crate::ui::ReviewApp,
        line: u32,
        text: &str,
        name: &str,
    ) -> egui::Pos2 {
        let geom = app
            .code
            .geoms
            .iter()
            .find(|geom| geom.line_no == Some(line))
            .expect("the identifier row is on screen");
        let start = text.find(name).expect("identifier");
        let end = start + name.len();
        let start_pos = geom.galley.pos_from_cursor(egui::text::CCursor::new(start));
        let end_pos = geom.galley.pos_from_cursor(egui::text::CCursor::new(end));
        egui::pos2(
            geom.origin.x + start_pos.min.x.midpoint(end_pos.min.x),
            geom.origin.y + start_pos.min.y.midpoint(start_pos.max.y),
        )
    }

    fn line_no(source: &str, line: &str) -> u32 {
        let at = source.find(line).expect(line);
        u32::try_from(source[..at].bytes().filter(|byte| *byte == b'\n').count()).unwrap() + 1
    }

    fn marked(source: &str, marks: &[crate::symbols::SymbolMark]) -> Vec<(u32, String)> {
        marks
            .iter()
            .map(|mark| {
                let line = source
                    .lines()
                    .nth(crate::idx(mark.line).saturating_sub(1))
                    .unwrap_or("");
                let slice: String = line
                    .chars()
                    .skip(mark.start)
                    .take(mark.end.saturating_sub(mark.start))
                    .collect();
                (mark.line, slice)
            })
            .collect()
    }

    fn unified_diff(lines: &[&str], changed: usize, old_line: &str) -> String {
        let count = lines.len();
        let mut diff = format!(
            "diff --git a/{PATH} b/{PATH}\n--- a/{PATH}\n+++ b/{PATH}\n@@ -1,{count} +1,{count} @@\n"
        );
        for (index, line) in lines.iter().enumerate() {
            if index == changed {
                diff.push('-');
                diff.push_str(old_line);
                diff.push('\n');
                diff.push('+');
            } else {
                diff.push(' ');
            }
            diff.push_str(line);
            diff.push('\n');
        }
        diff
    }
}

#[cfg(test)]
fn paint_washes(
    app: &mut super::ReviewApp,
    ctx: &egui::Context,
    time: f64,
    pointer: Option<egui::Pos2>,
    marks: &[crate::symbols::SymbolMark],
) -> (Option<super::IdentHit>, Vec<(u32, egui::Color32, f32)>) {
    let mut events = Vec::new();
    if let Some(pos) = pointer {
        events.push(egui::Event::PointerMoved(pos));
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 800.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    };
    let pin_washes = app.pin_washes();
    let pins = app.pins.clone();
    let mut hit = None;
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        app.begin_frame_selection(ui.ctx());
        let mut mode = app.diff_mode;
        let mut cmds = Vec::new();

        hit = super::text_view::paint_center(
            ui,
            &mut crate::ui::tab_bar::HistoryControls::default(),
            super::text_view::DocumentPaint {
                session: app.session.as_ref(),
                mode: &mut mode,
                scroll: None,
                pulse: 0.0,
                nav_line_pulse: None,
                nav_split_focus: None,
                zen_cursor: None,
                zen_level: None,
                code: &mut app.code,
                before_pane_width_share: app.before_pane_width_share,
                cmds: &mut cmds,
                tab_id: app.tabs.active().id,
                occurrence: None,
                mark_pane: None,
                symbol_marks: marks,
                pin_washes: &pin_washes,
                pins: &pins,
                gutter_span: None,
                hunk_at: 0,
                hunk_index: None,
                search: &mut app.search,
                find_active: None,
                open_deletion: &mut app.open_deletion,
                deletion_popup: &mut app.deletion_popup,
                annotations: super::inline_annotations::InlineAnnotationUi {
                    threads: &mut crate::ui::inline_annotations::Threads::default(),
                    mapped: None,
                    avatar: &|_| None,
                    comments: &app.comments,
                    draft: &mut app.draft,
                    edit_id: &mut app.inline_editor_id,
                    draft_scroll: &mut app.inline_draft_flags.draft_scroll,
                    draft_focus: &mut app.inline_draft_flags.draft_focus,
                },
                hover_bar: None,
                chrome: super::text_view::DocumentChrome::Full,
                line_wrap: app.line_wrap,
            },
        );
        app.diff_mode = mode;
        app.finish_frame_selection(ui.ctx());
    });
    let mut washes = Vec::new();
    for clipped in &output.shapes {
        push_washes(&clipped.shape, &app.code.geoms, &mut washes);
    }
    output.drop_without_applying_deltas();
    (hit, washes)
}

#[cfg(test)]
fn push_washes(
    shape: &egui::Shape,
    geoms: &[super::RowGeom],
    out: &mut Vec<(u32, egui::Color32, f32)>,
) {
    match shape {
        egui::Shape::Rect(rect) if rect.fill.a() >= 90 && rect.fill.a() < 140 => {
            let center = rect.rect.center();
            if let Some(line) = geoms
                .iter()
                .find(|geom| geom.rect.contains(center))
                .and_then(|geom| geom.line_no)
            {
                out.push((line, rect.fill, rect.rect.height()));
            }
        }
        egui::Shape::Vec(list) => {
            for shape in list {
                push_washes(shape, geoms, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod status_bar_about_tests {
    use crate::ui::AboutState;
    use crate::ui::ReviewApp;
    use crate::ui::about::AboutProps;
    use crate::ui::about::version_label;

    const WIDTH: f32 = 960.0;
    const HEIGHT: f32 = 600.0;

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                out.push((text.galley.text().to_owned(), rect));
            }
            egui::Shape::Vec(list) => {
                for item in list {
                    collect_texts(item, out);
                }
            }
            _ => {}
        }
    }

    fn run_frame(
        ctx: &egui::Context,
        app: &mut ReviewApp,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, HEIGHT),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut cmds = Vec::new();
        let output = ctx.run_ui(input, |ui| {
            egui::Panel::bottom("status").show(ui, |ui| app.status_bar(ui, &mut cmds));
            crate::ui::ai::console::drawer(ui, &mut app.console_open);
            if app.about == AboutState::Open {
                super::events::about_window(ui, &mut cmds);
            }
        });
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        for cmd in cmds {
            app.apply(cmd);
        }
        texts
    }

    fn click_at(ctx: &egui::Context, app: &mut ReviewApp, pos: egui::Pos2, base_time: f64) {
        let _ = run_frame(
            ctx,
            app,
            base_time,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run_frame(
            ctx,
            app,
            base_time + 0.05,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }

    #[test]
    fn expanding_a_tool_hides_the_console_until_restore() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.console_open = true;
        let mut console_visible = |expanded| {
            app.tool_dock.expanded = expanded;
            let mut texts = Vec::new();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280., 900.),
                    )),
                    ..Default::default()
                },
                |ui| app.paint_ui(ui),
            );
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
            texts.iter().any(|(t, _)| t == "Send raw request")
        };
        console_visible(false);
        assert!(console_visible(false));
        assert!(!console_visible(true));
        assert!(console_visible(false));
    }

    #[test]
    fn status_button_opens_console_above_it_and_close_hides_it() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        run_frame(&ctx, &mut app, 0., vec![]);
        let texts = run_frame(&ctx, &mut app, 0.2, vec![]);
        let button = texts
            .iter()
            .find(|(t, _)| t == "AI request console")
            .unwrap()
            .1;
        click_at(&ctx, &mut app, button.center(), 0.3);
        assert!(app.console_open);
        run_frame(&ctx, &mut app, 0.4, vec![]);
        let texts = run_frame(&ctx, &mut app, 1., vec![]);
        let close = texts.iter().find(|(t, _)| t == "Close").unwrap().1;
        assert!(close.top() > 100. && close.bottom() < button.top());
        assert!(texts.iter().any(|(t, _)| t == "Send raw request"));
        click_at(&ctx, &mut app, close.center(), 1.1);
        assert!(!app.console_open);
    }

    #[test]
    fn github_status_pairs_the_handle_with_the_service_logo() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.github.view.login = Some("octocat".into());
        let texts = run_frame(&ctx, &mut app, 0., Vec::new());
        let logo = crate::ui::kit::phosphor_icon("github-logo")
            .unwrap()
            .0
            .to_string();
        let handle = texts.iter().find(|(t, _)| t == "@octocat").unwrap().1;
        assert!(texts.iter().any(|(t, r)| t == &logo
            && r.right() <= handle.left()
            && (r.center().y - handle.center().y).abs() < 5.));
    }

    #[test]
    fn preview_version_handles_a_long_error() {
        let mut app = ReviewApp::new(None);
        app.error = Some("Repository error: ".repeat(12));
        assert_preview_interaction(app);
    }

    #[test]
    fn preview_version_handles_a_long_analysis_note() {
        let dir = crate::test_support::TempDir::with_files("preview-note", &[("lib.rs", "")]);
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "",
        );
        session.trust = crate::analysis::TrustChoice::Trusted;
        app.session = Some(session);
        app.analysis_note = "Could not resolve names: ".repeat(12);
        assert_preview_interaction(app);
    }

    fn assert_preview_interaction(mut app: ReviewApp) {
        let ctx = egui::Context::default();
        app.preview = Some("PR #123 · feature · abc1234".to_owned());
        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let label = format!("v{} · Preview", env!("CARGO_PKG_VERSION"));
        let (_, rect) = texts
            .iter()
            .find(|(text, _)| text == &label)
            .expect("the version button marks a preview build");
        assert!(rect.right() > WIDTH - 32.0 && rect.right() <= WIDTH);
        assert!(!texts.iter().any(|(text, _)| text.contains("PR #123")));

        let pointer = egui::Event::PointerMoved(rect.center());
        let _ = run_frame(&ctx, &mut app, 0.1, vec![pointer]);
        for step in 2..=12 {
            let _ = run_frame(&ctx, &mut app, f64::from(step) * 0.1, Vec::new());
        }
        let hovered = run_frame(&ctx, &mut app, 1.3, Vec::new());
        assert!(
            hovered
                .iter()
                .any(|(text, _)| text.contains("PR #123 · feature · abc1234"))
        );

        click_at(&ctx, &mut app, rect.center(), 1.4);
        assert_eq!(app.about, AboutState::Open);
    }

    #[test]
    fn version_badge_sits_at_rightmost_edge_of_status_bar() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let version = version_label(env!("CARGO_PKG_VERSION"));

        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let left_rect = texts
            .iter()
            .find(|(text, _)| text == "No repository open.")
            .map(|(_, rect)| *rect)
            .expect("left status label is painted");
        let version_rect = texts
            .iter()
            .find(|(text, _)| text == &version)
            .map(|(_, rect)| *rect)
            .expect("version badge is painted in the bottom bar");

        assert!(
            left_rect.left() < 40.0,
            "status text sits on the left, got {left_rect:?}"
        );
        assert!(
            version_rect.right() > WIDTH - 32.0 && version_rect.right() <= WIDTH,
            "version badge sits at the rightmost edge, got {version_rect:?}"
        );
        assert!(
            version_rect.left() > left_rect.right(),
            "version badge stays to the right of status text"
        );

        app.error = Some("Repository error: ".repeat(12));
        let error_texts = run_frame(&ctx, &mut app, 0.1, Vec::new());
        let version_after_error = error_texts
            .iter()
            .find(|(text, _)| text == &version)
            .map(|(_, rect)| *rect)
            .expect("version badge remains painted with a long error");
        assert!(
            version_after_error.right() > WIDTH - 32.0 && version_after_error.right() <= WIDTH,
            "version badge stays pinned to the far right even with a long error, got {version_after_error:?}"
        );
    }

    #[test]
    fn review_status_does_not_describe_the_checkout() {
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "",
        );
        session.compare_note = "Local branch".into();
        app.session = Some(session);
        app.pulls = crate::ui::pulls::State::sample();
        let ctx = egui::Context::default();
        app.repaint_ctx.set(ctx.clone()).ok();
        app.tabs.active_mut().view = app.pulls.snapshot().unwrap();
        app.apply(crate::ui::Cmd::PullRequest(crate::ui::pulls::Event::File(
            0,
        )));
        let file = app.tabs.active().view.clone();
        assert_ne!(file.path, "");
        let texts = run_frame(&ctx, &mut app, 0., Vec::new());
        assert!(!texts.iter().any(|(s, _)| s == "Local branch"));
        let rect = |label: &str| texts.iter().find(|(s, _)| s == label).expect(label).1;
        assert!(rect("Context:").left() < rect("PR #248").left());
        assert!(rect("PR #248").right() < rect("Worktree").left());
        click_at(&ctx, &mut app, rect("PR #248").center(), 0.1);
        let overview = app.tabs.active().view.clone();
        assert!(overview.address.ends_with("/pull/248"));
        click_at(&ctx, &mut app, rect("Worktree").center(), 0.3);
        assert!(app.tabs.active().view.pull.is_none());
        app.apply(crate::ui::Cmd::Back);
        assert!(app.tabs.active().view.same_place(&overview));
        app.apply(crate::ui::Cmd::Back);
        assert!(app.tabs.active().view.same_place(&file));
    }

    #[test]
    fn cleanup_action_and_error_share_the_bottom_status_bar() {
        let mut app = ReviewApp::new(None);
        let ctx = egui::Context::default();
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "",
        ));
        app.pulls = crate::ui::pulls::State::cleanup_sample();
        app.tabs.active_mut().view = app.pulls.snapshot().unwrap();
        let texts = run_frame(&ctx, &mut app, 0., Vec::new());
        let action = texts
            .iter()
            .find(|(s, _)| s.contains("Switch to default"))
            .unwrap()
            .1;
        let message = texts
            .iter()
            .find(|(s, _)| s.contains("checked out here"))
            .unwrap()
            .1;
        assert!(
            action.top() >= HEIGHT - super::STATUS_BAR_HEIGHT && action.right() <= message.left()
        );
        assert!((action.center().y - message.center().y).abs() < 5.);
        click_at(&ctx, &mut app, action.center(), 0.1);
        assert!(app.pulls.writing());
    }

    #[test]
    fn comparison_starts_at_the_left_with_the_trust_action_beside_it() {
        let dir = crate::test_support::TempDir::new("ui-comparison");
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "",
        );
        let note = "Changes on codex/connect-prs since the merge base with master.";
        session.compare_note = note.into();
        session.trust = crate::analysis::TrustChoice::Trusted;
        let mut app = ReviewApp::new(None);
        app.session = Some(session);
        let texts = run_frame(&egui::Context::default(), &mut app, 0., Vec::new());
        let rect = |label: &str| texts.iter().find(|(text, _)| text == label).unwrap().1;
        let comparison = rect(note);
        let action = rect(crate::ui::trust::USE_SYNTAX_ONLY);
        assert!(
            comparison.left() < 40.,
            "comparison is offset: {comparison:?}"
        );
        let gap = action.left() - comparison.right();
        assert!(
            (0.0..30.0).contains(&gap),
            "unexpected trust action gap: {gap}"
        );
    }

    #[test]
    fn status_bar_shows_the_current_trust_mode_apart_from_the_switch_button() {
        let dir = crate::test_support::TempDir::with_files(
            "ui-trust-mode",
            &[("src/lib.rs", "pub fn alpha() {}\n")],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            crate::symbols::SymbolIndex::default(),
            "src/lib.rs",
            "pub fn alpha() {}\n",
        ));

        app.session.as_mut().expect("session").trust = crate::analysis::TrustChoice::Syntax;
        app.session.as_mut().unwrap().compare_note = "Long comparison branch ".repeat(20);
        let syntax = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let right = syntax
            .iter()
            .find(|(label, _)| label == "GitHub")
            .unwrap()
            .1;
        let trust = syntax
            .iter()
            .find(|(label, _)| label == "Trust project")
            .unwrap()
            .1;
        assert!(
            trust.right() < right.left(),
            "trust action overlaps account"
        );
        let glyph = |name| {
            crate::ui::kit::phosphor_icon(name)
                .expect("trust icon")
                .0
                .to_string()
        };
        assert!(syntax.iter().any(|(text, _)| text == &glyph("shield")));
        assert!(
            syntax
                .iter()
                .any(|(text, _)| text == "Trust status: Syntax only")
        );
        assert!(!syntax.iter().any(|(text, _)| text == "Use syntax only"));

        app.session.as_mut().expect("session").trust = crate::analysis::TrustChoice::Trusted;
        let trusted = run_frame(&ctx, &mut app, 0.1, Vec::new());
        assert!(
            trusted
                .iter()
                .any(|(text, _)| text == &glyph("shield-check"))
        );
        let switch = trusted
            .iter()
            .find(|(text, _)| text == "Use syntax only")
            .map(|(_, rect)| *rect)
            .expect("Use syntax only is painted");
        let status = trusted
            .iter()
            .find(|(text, _)| text == "Trust status: Trusted")
            .map(|(_, rect)| *rect)
            .expect("trusted status is painted");
        assert!(
            switch.right() <= status.left(),
            "Use syntax only sits before the trusted status, switch {switch:?} status {status:?}"
        );
        assert!(
            !trusted
                .iter()
                .any(|(text, _)| text == "Trust status: Syntax only" || text == "Names only")
        );
    }

    #[test]
    fn trusted_swift_without_a_build_description_names_the_missing_files() {
        let dir = crate::test_support::TempDir::with_files(
            "ui-swift-no-build",
            &[("main.swift", "func ping() {}\n")],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "main.swift",
            "func ping() {}\n",
        );
        session.trust = crate::analysis::TrustChoice::Trusted;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Absent;
        app.session = Some(session);
        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let painted: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
        assert!(
            painted.contains(&crate::ui::trust::TRUSTED_STATUS),
            "{painted:?}"
        );
        assert!(
            painted.contains(&crate::ui::trust::NO_SWIFT_BUILD),
            "{painted:?}"
        );
        assert!(
            painted
                .iter()
                .all(|text| !text.contains("sourcekit-lsp was not found")),
            "{painted:?}"
        );
    }

    #[test]
    fn review_branch_with_package_swift_is_not_reported_as_missing() {
        let dir = crate::test_support::TempDir::new("ui-swift-review-package");
        crate::test_support::git(&dir, &["init", "-b", "main"]);
        std::fs::write(dir.join("README.md"), "demo\n").unwrap();
        crate::test_support::git(&dir, &["add", "."]);
        crate::test_support::git(&dir, &["commit", "-m", "base"]);
        crate::test_support::git(&dir, &["checkout", "-b", "feature"]);
        std::fs::write(dir.join("Package.swift"), "// swift-tools-version: 6.1\n").unwrap();
        crate::test_support::git(&dir, &["add", "Package.swift"]);
        crate::test_support::git(&dir, &["commit", "-m", "package"]);
        crate::test_support::git(&dir, &["checkout", "main"]);

        let opened = super::session::load_repo_bundle(&dir, crate::ui::OpenKind::AnyPath)
            .expect("repository opens");
        assert_eq!(
            opened.swift_build_description,
            crate::ui::trust::SwiftBuildDescription::Absent
        );
        let (package, review) = super::session::swift_open_flags(
            &dir,
            "feature",
            &std::sync::atomic::AtomicBool::new(false),
        );
        assert_eq!(review, crate::ui::trust::SwiftBuildDescription::ReviewOnly);

        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session =
            crate::ui::fixtures::file_session(dir.to_path_buf(), index, "README.md", "demo\n");
        session.trust = crate::analysis::TrustChoice::Trusted;
        session.index_ready = true;
        session.swift_package = package;
        session.swift_build_description = review;
        app.session = Some(session);
        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let painted: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
        assert!(
            painted.contains(&crate::ui::trust::SWIFT_BUILD_NOT_CHECKED_OUT),
            "{painted:?}"
        );
        assert!(
            !painted.contains(&crate::ui::trust::NO_SWIFT_BUILD),
            "{painted:?}"
        );
    }

    #[test]
    fn trusted_swift_package_says_when_sourcekit_did_not_resolve_names() {
        let dir = crate::test_support::TempDir::with_files(
            "ui-swift-no-links",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func ping() {}\n"),
            ],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "Sources/Demo/main.swift",
            "func ping() {}\n",
        );
        session.trust = crate::analysis::TrustChoice::Trusted;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Present;
        app.session = Some(session);
        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let painted: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
        assert!(
            painted.contains(&crate::ui::trust::NO_SWIFT_LINKS),
            "{painted:?}"
        );

        "sourcekit-lsp was not found. File names still work.".clone_into(&mut app.analysis_note);
        let failed = run_frame(&ctx, &mut app, 0.1, Vec::new());
        let failed_texts: Vec<&str> = failed.iter().map(|(text, _)| text.as_str()).collect();
        assert!(
            failed_texts
                .iter()
                .any(|text| text.contains("sourcekit-lsp was not found")),
            "{failed_texts:?}"
        );
        assert!(
            !failed_texts.contains(&crate::ui::trust::NO_SWIFT_LINKS),
            "{failed_texts:?}"
        );
    }

    #[test]
    fn pull_connect_opens_existing_github_page() {
        let mut app = ReviewApp::new(None);
        app.apply(crate::ui::Cmd::PullRequest(
            crate::ui::pulls::Event::Connect,
        ));
        assert_eq!(
            app.tabs.active().view.address,
            "reviewable://settings/github"
        );
        assert!(app.tabs.can_back());
    }

    #[test]
    fn clicking_github_paints_the_connection_in_the_tab_strip_and_content_area() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let texts = run_frame(&ctx, &mut app, 0.0, vec![]);
        let badge = texts
            .iter()
            .find(|(text, _)| text == "GitHub")
            .expect("GitHub badge");
        click_at(&ctx, &mut app, badge.1.center(), 0.1);
        assert_eq!(app.tabs.tabs().len(), 1);
        assert!(app.tabs.can_back());
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(WIDTH, HEIGHT),
                )),
                time: Some(0.2),
                ..Default::default()
            },
            |ui| app.paint_ui(ui),
        );
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect_texts(&shape.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        assert_eq!(
            app.tabs.active().view.address,
            "reviewable://settings/github"
        );
        assert!(
            texts
                .iter()
                .all(|(label, _)| !label.contains("reviewable://")),
            "internal route leaked into the page"
        );
        for expected in ["GitHub connection", "Not connected", "Continue with GitHub"] {
            let (_, rect) = texts
                .iter()
                .find(|(label, _)| label == expected)
                .unwrap_or_else(|| panic!("missing {expected} in {texts:?}"));
            assert!(
                rect.right() <= WIDTH && rect.bottom() <= HEIGHT,
                "{expected} outside the viewport"
            );
        }
    }

    #[test]
    fn clicking_version_badge_opens_about_dialog_and_close_dismisses_it() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let props = AboutProps::current();
        let version = version_label(props.version);

        assert_eq!(app.about, AboutState::Closed);
        let texts = run_frame(&ctx, &mut app, 0.0, Vec::new());
        let badge_rect = texts
            .iter()
            .find(|(text, _)| text == &version)
            .map(|(_, rect)| *rect)
            .expect("version badge is painted");

        click_at(&ctx, &mut app, badge_rect.center(), 0.1);
        assert_eq!(
            app.about,
            AboutState::Open,
            "clicking the version badge opens the About dialog"
        );

        // Paint two frames so the newly opened window finishes laying out its contents.
        let _ = run_frame(&ctx, &mut app, 0.2, Vec::new());
        let about_texts = run_frame(&ctx, &mut app, 0.25, Vec::new());
        let combined: String = about_texts
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(
            combined.contains("About Reviewable"),
            "window title missing"
        );
        assert!(combined.contains(&version), "version missing");
        assert!(combined.contains(props.author), "author missing");
        assert!(combined.contains(props.copyright), "copyright missing");
        assert!(combined.contains(props.license), "license missing");
        assert!(combined.contains(props.repository), "git repo URL missing");
        assert!(
            combined.contains("code review"),
            "app overview explaining what Reviewable is about missing"
        );
        assert!(combined.contains(props.stack), "tech stack info missing");

        let close_rect = about_texts
            .iter()
            .find(|(text, _)| text == "Close")
            .map(|(_, rect)| *rect)
            .expect("Close button is painted in the About dialog");
        click_at(&ctx, &mut app, close_rect.center(), 0.3);
        assert_eq!(
            app.about,
            AboutState::Closed,
            "clicking Close dismisses the About dialog"
        );
    }
}

#[cfg(test)]
mod drag_and_drop_tests {
    use std::path::Path;
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::ReviewApp;
    use crate::ui::SourceDocument;
    use crate::ui::app::FolderBrowse;

    #[derive(Debug)]
    struct TestDroppedFile(PathBuf);

    impl egui::DroppedFile for TestDroppedFile {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("unused in test".to_owned())
        }
    }

    fn make_repo(label: &str) -> TempDir {
        let dir = TempDir::with_files(label, &[("src/lib.rs", "pub fn old() {}\n")]);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "Test"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "base"]);
        git(&dir, &["switch", "-qc", "feature"]);
        dir.write("src/lib.rs", "pub fn updated() {}\n");
        git(&dir, &["commit", "-qam", "feature change"]);
        dir
    }

    fn run_frame(
        app: &mut ReviewApp,
        ctx: &egui::Context,
        hovered_files: Vec<egui::HoveredFile>,
        dropped_paths: Vec<PathBuf>,
    ) -> Vec<String> {
        let dropped_files = dropped_paths
            .into_iter()
            .map(|path| -> egui::DroppedFileHandle { Arc::new(TestDroppedFile(path)) })
            .collect();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            hovered_files,
            dropped_files,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    fn canonical(path: &Path) -> PathBuf {
        crate::paths::strip_verbatim_prefix(
            &path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
        )
    }

    fn wait_for_open(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.open_wait.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background repository open"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn wait_for_hover_probe(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.hover_probe.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background hover probe"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn wait_for_index(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.index_wait.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background symbol index"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn hovering_a_folder_or_file_updates_drop_overlay_without_blocking_and_cancelling_clears_it() {
        let repo = make_repo("dnd-hover");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);

        let hovered = vec![egui::HoveredFile {
            path: Some(repo.to_path_buf()),
            ..Default::default()
        }];
        let _ = run_frame(&mut app, &ctx, hovered.clone(), Vec::new());
        wait_for_hover_probe(&mut app, &ctx);
        let texts = run_frame(&mut app, &ctx, hovered, Vec::new());
        assert!(
            texts
                .iter()
                .any(|text| text.contains("Drop folder to open for review")),
            "hovering a folder should paint the drop overlay, got {texts:?}"
        );
        assert!(app.session.is_none(), "hovering alone must not open a repo");
        assert!(app.hover_drop.is_some());

        // Hovering a regular file classifies it off the UI thread and updates the overlay.
        let hovered_file = vec![egui::HoveredFile {
            path: Some(repo.join("src/lib.rs")),
            ..Default::default()
        }];
        let _ = run_frame(&mut app, &ctx, hovered_file.clone(), Vec::new());
        wait_for_hover_probe(&mut app, &ctx);
        let file_texts = run_frame(&mut app, &ctx, hovered_file, Vec::new());
        assert!(
            file_texts
                .iter()
                .any(|text| text.contains("is not a folder")),
            "hovering a regular file should show the not-a-folder overlay, got {file_texts:?}"
        );

        let after_cancel = run_frame(&mut app, &ctx, Vec::new(), Vec::new());
        assert!(
            !after_cancel
                .iter()
                .any(|text| text.contains("Drop folder to open for review")),
            "clearing hovered_files must hide the drop overlay"
        );
        assert!(app.hover_drop.is_none());
        assert!(app.hover_probe.is_none());
        assert!(app.session.is_none());
    }

    #[test]
    fn dropping_a_repo_folder_or_subfolder_opens_asynchronously_without_blocking_ui() {
        let repo = make_repo("dnd-open");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.picker = Some(crate::ui::PickerState {
            input: crate::ui::folder_picker::Input::default(),
            browse: Some(FolderBrowse::at(repo.to_path_buf())),
            pending_label: String::new(),
        });

        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![repo.to_path_buf()]);
        assert!(
            app.open_wait.is_some(),
            "dropping a folder must defer repo loading to a background thread"
        );
        assert!(
            app.session.is_none(),
            "the UI frame must return before the background open completes"
        );
        assert!(app.picker.is_none(), "drop should close the folder picker");
        app.progress_show_delay = std::time::Duration::ZERO;
        let loading_texts = run_frame(&mut app, &ctx, Vec::new(), Vec::new());
        assert!(
            loading_texts.iter().any(|text| text.contains("Opening ")),
            "status bar should show loading feedback while opening, got {loading_texts:?}"
        );
        assert!(
            loading_texts.iter().any(|text| text == "Cancel"),
            "status bar should show a Cancel button while opening, got {loading_texts:?}"
        );

        wait_for_open(&mut app, &ctx);
        let expected_root = canonical(&repo);
        let session = app.session.as_ref().expect("dropped repo should open");
        assert_eq!(session.root, expected_root);
        assert_eq!(app.path_input, expected_root.display().to_string());
        assert!(app.error.is_none(), "unexpected error: {:?}", app.error);
        assert!(
            matches!(&session.center, SourceDocument::Diff { path, .. } if path == "src/lib.rs"),
            "first changed file diff should open automatically"
        );

        // Dropping a subfolder of a second repo switches to that second repo's root.
        let repo_two = make_repo("dnd-subfolder");
        let subfolder = repo_two.join("src");
        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![subfolder]);
        wait_for_open(&mut app, &ctx);
        let expected_two = canonical(&repo_two);
        let session = app.session.as_ref().expect("second repo should open");
        assert_eq!(session.root, expected_two);
        assert_eq!(
            app.preferences.settings().recent_projects,
            [expected_two.clone(), expected_root]
        );
        assert_eq!(app.path_input, expected_two.display().to_string());
        assert!(app.error.is_none(), "unexpected error: {:?}", app.error);
    }

    #[test]
    fn dropping_a_second_folder_supersedes_an_in_flight_open() {
        let repo_one = make_repo("dnd-first");
        let repo_two = make_repo("dnd-second-wins");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);

        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![repo_one.to_path_buf()]);
        let first_gen = app.open_generation;
        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![repo_two.to_path_buf()]);
        assert!(app.open_generation > first_gen);
        wait_for_open(&mut app, &ctx);

        let expected_two = canonical(&repo_two);
        let session = app
            .session
            .as_ref()
            .expect("second dropped repo should win");
        assert_eq!(session.root, expected_two);
        assert_eq!(app.path_input, expected_two.display().to_string());
    }

    #[test]
    fn cancelling_an_in_flight_open_stops_the_worker_and_preserves_the_open_repo() {
        let repo_one = make_repo("dnd-cancel-keep");
        let repo_two = make_repo("dnd-cancel-target");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo_one.display().to_string());
        wait_for_index(&mut app, &ctx);
        let expected_one = canonical(&repo_one);

        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![repo_two.to_path_buf()]);
        let cancel_flag = std::sync::Arc::clone(
            &app.open_wait
                .as_ref()
                .expect("drop should start background open")
                .cancel,
        );
        app.apply(super::Cmd::CancelOpen);
        assert!(
            cancel_flag.load(std::sync::atomic::Ordering::Relaxed),
            "cancelling must signal cooperative cancellation to the worker"
        );
        assert!(
            app.open_wait.is_none(),
            "progress banner state must dismiss immediately on cancel"
        );

        let after_cancel = run_frame(&mut app, &ctx, Vec::new(), Vec::new());
        assert!(
            !after_cancel.iter().any(|text| text == "Cancel"),
            "progress banner must no longer paint after cancel"
        );
        app.poll_background(&ctx);
        assert_eq!(
            app.session.as_ref().expect("original repo stays open").root,
            expected_one
        );
        assert_eq!(app.path_input, expected_one.display().to_string());
        assert!(app.error.is_none(), "cancel is not an error");
    }

    #[test]
    fn dropping_invalid_items_reports_an_error_without_closing_the_open_repo() {
        let repo = make_repo("dnd-keep");
        let non_repo = TempDir::with_files("dnd-plain", &[("notes.txt", "hello\n")]);
        let second_repo = make_repo("dnd-second");

        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        let expected_root = canonical(&repo);
        assert_eq!(app.session.as_ref().expect("open").root, expected_root);

        // Regular file drop is validated off the UI thread and rejected.
        let file_path = repo.join("src/lib.rs");
        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![file_path]);
        wait_for_open(&mut app, &ctx);
        assert!(
            app.error
                .as_deref()
                .is_some_and(|err| err.contains("not a folder")),
            "dropping a file should report a folder error, got {:?}",
            app.error
        );
        assert_eq!(
            app.session.as_ref().expect("still open").root,
            expected_root
        );
        assert_eq!(app.path_input, expected_root.display().to_string());

        assert_eq!(
            app.preferences.settings().recent_projects,
            std::slice::from_ref(&expected_root)
        );
        // Multiple folder drop is rejected immediately without disk I/O.
        let _ = run_frame(
            &mut app,
            &ctx,
            Vec::new(),
            vec![repo.to_path_buf(), second_repo.to_path_buf()],
        );
        assert!(app.open_wait.is_none());
        assert!(
            app.error
                .as_deref()
                .is_some_and(|err| err.contains("one folder")),
            "dropping multiple items should report a single-folder error, got {:?}",
            app.error
        );
        assert_eq!(
            app.session.as_ref().expect("still open").root,
            expected_root
        );

        // Non-Git folder drop surfaces git error and keeps existing repo open.
        let _ = run_frame(&mut app, &ctx, Vec::new(), vec![non_repo.to_path_buf()]);
        wait_for_open(&mut app, &ctx);
        assert!(
            app.error
                .as_deref()
                .is_some_and(|err| err.contains("not a Git repository")),
            "dropping a non-git folder should report git error, got {:?}",
            app.error
        );
        assert_eq!(
            app.session.as_ref().expect("still open").root,
            expected_root
        );
        assert_eq!(app.path_input, expected_root.display().to_string());
    }
}

#[cfg(test)]
mod project_search_tests {
    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::Cmd;
    use crate::ui::ProjectSearchCmd;
    use crate::ui::ReviewApp;
    use crate::ui::SidebarTab;
    use crate::ui::SourceDocument;

    fn make_repo(label: &str) -> TempDir {
        let dir = TempDir::with_files(
            label,
            &[
                (
                    "src/alpha.rs",
                    "pub fn shared_token() -> i32 {\n    42\n}\n",
                ),
                (
                    "src/beta.rs",
                    "fn helper() {\n    let value = shared_token();\n    let _ = value;\n}\n",
                ),
                ("README.md", "# Project\n\nMentions shared_token once.\n"),
            ],
        );
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "Test"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "initial"]);
        dir
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn run_frame(
        app: &mut ReviewApp,
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    fn wait_for_search(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.project_search.wait.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background project search"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn wait_for_index(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.index_wait.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background symbol index"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn wait_for_view(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.view_wait.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for background view load"
            );
            app.poll_background(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn pending_pull_search_never_reads_the_checkout() {
        let repo = make_repo("pending-pull-search");
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        app.pulls = crate::ui::pulls::State::pr_access_sample();
        app.tabs.active_mut().view = app.pulls.snapshot().unwrap();
        app.project_search.query = "checkout".into();
        app.start_project_search();
        assert!(
            app.project_search.wait.is_none(),
            "unapproved PR started a worktree search"
        );
    }

    #[test]
    fn ctrl_shift_f_and_cmd_shift_f_open_sidebar_search_without_opening_in_file_find() {
        let repo = make_repo("global-shortcut");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        app.sidebar_tab = SidebarTab::Git;
        let _ = run_frame(
            &mut app,
            &ctx,
            0.,
            vec![key_event(egui::Key::S, egui::Modifiers::ALT)],
        );
        assert!(app.sidebar_hidden);
        app.tool_dock.expanded = true;

        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let _ = run_frame(
            &mut app,
            &ctx,
            0.0,
            vec![key_event(egui::Key::F, ctrl_shift)],
        );
        assert_eq!(app.sidebar_tab, SidebarTab::Search);
        assert!(!app.sidebar_hidden);
        assert!(
            !app.tool_dock.expanded,
            "Ctrl+Shift+F must restore the sidebar if a tool panel was expanded"
        );
        assert!(
            !app.search.find.is_open(),
            "Ctrl+Shift+F must not open the in-file find bar"
        );
        assert!(
            app.project_search.input_focused,
            "Ctrl+Shift+F must focus the sidebar search input"
        );

        // Plain Ctrl+F still opens in-file find and leaves the sidebar tab alone.
        app.sidebar_tab = SidebarTab::Files;
        let ctrl_only = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let _ = run_frame(
            &mut app,
            &ctx,
            0.1,
            vec![key_event(egui::Key::F, ctrl_only)],
        );
        assert_eq!(app.sidebar_tab, SidebarTab::Files);
        assert!(
            app.search.find.is_open(),
            "Ctrl+F must still open in-file find"
        );

        // Cmd+Shift+F on macOS also switches to Search without toggling in-file find.
        let cmd_shift = egui::Modifiers {
            mac_cmd: true,
            command: true,
            shift: true,
            ..Default::default()
        };
        let _ = run_frame(
            &mut app,
            &ctx,
            0.2,
            vec![key_event(egui::Key::F, cmd_shift)],
        );
        assert_eq!(app.sidebar_tab, SidebarTab::Search);
    }

    #[test]
    fn typing_debounces_search_and_delays_inline_progress_without_top_banner() {
        let repo = make_repo("project-search-debounce");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        wait_for_index(&mut app, &ctx);
        app.sidebar_tab = SidebarTab::Search;

        // Rapid typing schedules a debounced search instead of spawning a worker per keystroke.
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "s".to_owned(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "sh".to_owned(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "shared_token".to_owned(),
        )));
        assert!(
            app.project_search.wait.is_none(),
            "typing must debounce before starting a background search"
        );
        assert!(
            app.project_search.debounce.is_some(),
            "typing should schedule a debounce deadline"
        );

        let typing_texts = run_frame(&mut app, &ctx, 0.0, Vec::new());
        assert!(
            !typing_texts.iter().any(|text| text == "Searching project"),
            "typing must never pop up a top-level progress banner"
        );
        assert!(
            !typing_texts.iter().any(|text| text == "Cancel"),
            "no progress UI should flash during typing debounce"
        );

        // Once the debounce deadline elapses, one background search runs and populates results.
        app.project_search.debounce = Some(
            std::time::Instant::now()
                .checked_sub(std::time::Duration::from_millis(1))
                .expect("instant subtraction"),
        );
        app.poll_background(&ctx);
        assert!(
            app.project_search.debounce.is_none(),
            "debounce deadline should clear when search starts"
        );
        wait_for_search(&mut app, &ctx);
        assert_eq!(app.project_search.results.total_matches, 3);

        // Hold an in-flight channel deterministically to verify fast-vs-slow progress visibility.
        let (_tx, rx) = std::sync::mpsc::channel();
        app.project_search.wait = Some(crate::ui::SearchWait {
            generation: app.project_search.generation.saturating_add(1),
            started_at: std::time::Instant::now(),
            detail: "42 / 200 files · 5 matches".to_owned(),
            fraction: Some(0.21),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx,
        });

        // Below SEARCH_PROGRESS_DELAY, fast searches do not flash any progress indicator.
        let fast_texts = run_frame(&mut app, &ctx, 0.05, Vec::new());
        assert!(
            !fast_texts.iter().any(|text| text == "Searching project"),
            "must never show a top-level Searching project banner"
        );
        assert!(
            !fast_texts.iter().any(|text| text == "Cancel"),
            "fast searches must not flash inline progress before the visibility delay"
        );

        // Past SEARCH_PROGRESS_DELAY, inline sidebar progress + Cancel appear (still no top banner).
        if let Some(wait) = &mut app.project_search.wait {
            wait.started_at = std::time::Instant::now()
                .checked_sub(super::SEARCH_PROGRESS_DELAY + std::time::Duration::from_millis(50))
                .expect("instant subtraction");
        }
        let slow_texts = run_frame(&mut app, &ctx, 0.25, Vec::new());
        assert!(
            !slow_texts.iter().any(|text| text == "Searching project"),
            "slow search progress stays inline in the sidebar instead of a top banner"
        );
        assert!(
            slow_texts
                .iter()
                .any(|text| text == "42 / 200 files · 5 matches"),
            "slow search should show inline progress detail, got {slow_texts:?}"
        );
        assert!(
            slow_texts.iter().any(|text| text == "Cancel"),
            "slow search should show an inline Cancel button, got {slow_texts:?}"
        );
    }

    #[test]
    fn completed_search_lists_grouped_results_and_opens_clicked_match() {
        let repo = make_repo("project-search-e2e");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        app.sidebar_tab = SidebarTab::Search;

        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "shared_token".to_owned(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Submit));
        wait_for_search(&mut app, &ctx);

        assert_eq!(app.project_search.results.total_matches, 3);
        let paths: Vec<&str> = app
            .project_search
            .results
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["README.md", "src/alpha.rs", "src/beta.rs"]);

        let rendered = run_frame(&mut app, &ctx, 0.3, Vec::new());
        assert!(
            rendered
                .iter()
                .any(|text| text.contains("3 results in 3 files")),
            "summary should display match and file counts, got {rendered:?}"
        );

        // Clicking a search hit opens that file asynchronously, scrolls to its line, and selects the span.
        let beta_hit = &app.project_search.results.files[2].matches[0];
        let hit_line = beta_hit.line;
        let hit_start = beta_hit.start;
        let hit_end = beta_hit.end;
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::OpenHit {
            path: "src/beta.rs".to_owned(),
            line: hit_line,
            start: hit_start,
            end: hit_end,
            new_tab: false,
        }));
        assert!(
            app.view_wait.is_some(),
            "opening a search hit must run on the background view worker"
        );
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session open");
        assert!(
            matches!(&session.center, SourceDocument::File { path, .. } if path == "src/beta.rs"),
            "clicking a search hit should open the matching file"
        );
        assert_eq!(session.scroll_line, Some(2));
        assert_eq!(session.highlight_line, Some(2));
        assert_eq!(app.jump_span, Some((hit_start, hit_end)));

        // Ctrl/Cmd+click opens the hit in a new tab asynchronously.
        let tab_count_before = app.tabs.tabs().len();
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::OpenHit {
            path: "src/alpha.rs".to_owned(),
            line: 1,
            start: 7,
            end: 19,
            new_tab: true,
        }));
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.tabs.tabs().len(), tab_count_before + 1);
        let session = app.session.as_ref().expect("session open");
        assert!(
            matches!(&session.center, SourceDocument::File { path, .. } if path == "src/alpha.rs")
        );
    }

    #[test]
    fn replacing_search_results_clears_selection_only_after_completion() {
        let repo = make_repo("project-search-replace");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        app.project_search.searched_query = "shared_token".into();
        app.project_search.active_hit = Some(crate::ui::ActiveSearchHit {
            path: "src/alpha.rs".into(),
            line: 1,
            start: 7,
        });
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "shared".into(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Cancel));
        assert!(app.project_search.active_hit.is_some());
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Submit));
        wait_for_search(&mut app, &ctx);
        assert_eq!(app.project_search.searched_query, "shared");
        assert!(app.project_search.active_hit.is_none());
    }

    fn inject_view_wait(
        app: &mut ReviewApp,
        title: &str,
        stage: &'static str,
        cancel_ui: crate::ui::ViewCancelUi,
        started_at: std::time::Instant,
    ) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_tx, rx) = std::sync::mpsc::channel();
        app.view_generation = app.view_generation.saturating_add(1);
        app.view_wait = Some(crate::ui::ViewWait {
            generation: app.view_generation,
            started_at,
            title: title.to_owned(),
            stage,
            fraction: Some(0.5),
            cancel_ui,
            cancel: std::sync::Arc::clone(&cancel),
            rx,
            pending_selection: None,
            pending_file_landing: None,
        });
        cancel
    }

    #[test]
    fn view_progress_waits_for_grace_period_and_stays_in_fixed_status_bar_without_reflow() {
        let repo = make_repo("view-progress-normal");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        wait_for_index(&mut app, &ctx);
        app.show_file("src/alpha.rs", None, "");
        wait_for_view(&mut app, &ctx);

        let _ = run_frame(&mut app, &ctx, 0.1, Vec::new());
        let baseline_viewport = app.code.viewport.expect("code viewport painted");

        // Inside PROGRESS_SHOW_DELAY: fast file load must not flash progress or shift viewport.
        let _ = inject_view_wait(
            &mut app,
            "Loading src/beta.rs",
            "Reading file…",
            crate::ui::ViewCancelUi::AutoSuperseded,
            std::time::Instant::now(),
        );
        let early_texts = run_frame(&mut app, &ctx, 0.2, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(baseline_viewport),
            "starting a view load must not shift the center viewport"
        );
        assert!(
            !early_texts.iter().any(|text| text == "Loading src/beta.rs"),
            "fast view loads must not flash progress before the grace period"
        );

        // Past PROGRESS_SHOW_DELAY (auto-superseded): shows in fixed status bar without Cancel.
        let past_grace = std::time::Instant::now()
            .checked_sub(super::PROGRESS_SHOW_DELAY + std::time::Duration::from_millis(50))
            .expect("instant subtraction");
        app.view_wait.as_mut().expect("wait").started_at = past_grace;
        let auto_texts = run_frame(&mut app, &ctx, 0.4, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(baseline_viewport),
            "showing status-bar view progress must not shift the center viewport"
        );
        assert!(
            auto_texts.iter().any(|text| text == "Loading src/beta.rs"),
            "status bar should show view title after grace period, got {auto_texts:?}"
        );
        assert!(
            auto_texts.iter().any(|text| text == "Reading file…"),
            "status bar should show view stage after grace period, got {auto_texts:?}"
        );
        assert!(
            !auto_texts.iter().any(|text| text == "Cancel"),
            "auto-superseded file/diff loads must omit the Cancel button"
        );

        // Past PROGRESS_SHOW_DELAY (heavier compare): shows inline Cancel without shifting viewport.
        let cancel = inject_view_wait(
            &mut app,
            "Comparing main vs feature",
            "Comparing branches…",
            crate::ui::ViewCancelUi::ShowCancel,
            past_grace,
        );
        let compare_texts = run_frame(&mut app, &ctx, 0.6, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(baseline_viewport),
            "showing Cancel in the fixed-height status bar must not shift the center viewport"
        );
        assert!(
            compare_texts
                .iter()
                .any(|text| text == "Comparing main vs feature"),
            "status bar should show compare title, got {compare_texts:?}"
        );
        assert!(
            compare_texts.iter().any(|text| text == "Cancel"),
            "compare loads should expose an inline Cancel button, got {compare_texts:?}"
        );

        app.apply(Cmd::CancelViewLoad);
        assert!(app.view_wait.is_none());
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        let after_texts = run_frame(&mut app, &ctx, 0.8, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(baseline_viewport),
            "cancelling view progress must not shift the center viewport"
        );
        assert!(
            !after_texts
                .iter()
                .any(|text| text == "Comparing main vs feature"),
            "progress must disappear immediately after cancel"
        );
    }

    #[test]
    fn fullscreen_view_progress_uses_non_reflowing_overlay_after_grace_period() {
        let repo = make_repo("view-progress-zen");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        wait_for_index(&mut app, &ctx);
        app.show_file("src/alpha.rs", None, "");
        wait_for_view(&mut app, &ctx);
        app.nav_mode = crate::ui::NavMode::Zen;
        app.fullscreen = crate::ui::Fullscreen::Active;

        let _ = run_frame(&mut app, &ctx, 0.1, Vec::new());
        let zen_viewport = app.code.viewport.expect("zen code viewport painted");

        // Inside grace period: no overlay text and zero viewport movement.
        let _ = inject_view_wait(
            &mut app,
            "Loading src/beta.rs",
            "Reading file…",
            crate::ui::ViewCancelUi::AutoSuperseded,
            std::time::Instant::now(),
        );
        let early_texts = run_frame(&mut app, &ctx, 0.2, Vec::new());
        assert_eq!(app.code.viewport, Some(zen_viewport));
        assert!(
            !early_texts.iter().any(|text| text == "Loading src/beta.rs"),
            "Zen overlay must stay hidden during grace period"
        );

        // Past grace period (auto-superseded): floating pill appears via progress::show_overlay.
        let past_grace = std::time::Instant::now()
            .checked_sub(super::PROGRESS_SHOW_DELAY + std::time::Duration::from_millis(50))
            .expect("instant subtraction");
        app.view_wait.as_mut().expect("wait").started_at = past_grace;
        let _ = run_frame(&mut app, &ctx, 0.4, Vec::new());
        let auto_texts = run_frame(&mut app, &ctx, 0.45, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(zen_viewport),
            "Zen floating progress pill must never shift the center viewport"
        );
        assert!(
            auto_texts.iter().any(|text| text == "Loading src/beta.rs"),
            "Zen overlay should render progress title after grace period, got {auto_texts:?}"
        );
        assert!(
            auto_texts.iter().any(|text| text == "Reading file…"),
            "Zen overlay should render progress detail after grace period, got {auto_texts:?}"
        );
        assert!(!auto_texts.iter().any(|text| text == "Cancel"));

        // Past grace period (compare): floating pill includes Cancel, still with zero reflow.
        let _ = inject_view_wait(
            &mut app,
            "Comparing main vs feature",
            "Comparing branches…",
            crate::ui::ViewCancelUi::ShowCancel,
            past_grace,
        );
        let _ = run_frame(&mut app, &ctx, 0.6, Vec::new());
        let compare_texts = run_frame(&mut app, &ctx, 0.65, Vec::new());
        assert_eq!(app.code.viewport, Some(zen_viewport));
        assert!(compare_texts.iter().any(|text| text == "Cancel"));

        app.apply(Cmd::CancelViewLoad);
        let after_texts = run_frame(&mut app, &ctx, 0.8, Vec::new());
        assert_eq!(app.code.viewport, Some(zen_viewport));
        assert!(
            !after_texts
                .iter()
                .any(|text| text == "Comparing main vs feature")
        );
    }

    #[test]
    fn cancelling_an_in_flight_search_dismisses_progress_and_preserves_previous_results() {
        let repo = make_repo("project-search-cancel-ui");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(repo.display().to_string());
        wait_for_index(&mut app, &ctx);
        app.sidebar_tab = SidebarTab::Search;

        // First search completes via explicit Submit (runs immediately without debounce).
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "shared_token".to_owned(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Submit));
        assert!(
            app.project_search.wait.is_some(),
            "explicit submit should bypass debounce and start immediately"
        );
        wait_for_search(&mut app, &ctx);
        assert_eq!(app.project_search.results.total_matches, 3);

        // Start a second search, advance past the progress delay, then cancel it.
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::QueryChanged(
            "helper".to_owned(),
        )));
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Submit));
        if let Some(wait) = &mut app.project_search.wait {
            wait.started_at = std::time::Instant::now()
                .checked_sub(super::SEARCH_PROGRESS_DELAY + std::time::Duration::from_millis(50))
                .expect("instant subtraction");
        }
        let cancel_flag = std::sync::Arc::clone(
            &app.project_search
                .wait
                .as_ref()
                .expect("second search should start")
                .cancel,
        );
        app.apply(Cmd::ProjectSearch(ProjectSearchCmd::Cancel));
        assert!(
            cancel_flag.load(std::sync::atomic::Ordering::Relaxed),
            "cancel must signal cooperative cancellation"
        );
        assert!(
            app.project_search.wait.is_none(),
            "cancel must dismiss the progress UI immediately"
        );
        assert!(
            app.project_search.debounce.is_none(),
            "cancel must clear any pending debounce timer"
        );

        let after_cancel = run_frame(&mut app, &ctx, 0.2, Vec::new());
        assert!(
            !after_cancel.iter().any(|text| text == "Cancel"),
            "inline progress Cancel button must not paint after cancel"
        );
        assert_eq!(
            app.project_search.results.total_matches, 3,
            "previous results must stay intact when a subsequent search is cancelled"
        );
        assert!(app.session.is_some());
    }
}

#[cfg(test)]
mod async_picker_tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::time::Instant;

    use crate::test_support::TempDir;
    use crate::ui::Cmd;
    use crate::ui::PickerAction;
    use crate::ui::PickerUpdate;
    use crate::ui::PickerWait;
    use crate::ui::ReviewApp;
    use crate::ui::app::FolderBrowse;

    fn run_frame(app: &mut ReviewApp, ctx: &egui::Context, time: f64) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    fn wait_for_picker(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.picker_wait.is_some() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for background folder listing"
            );
            app.poll_background(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn browse_up_and_enter_load_listings_asynchronously_without_blocking_ui() {
        let temp = TempDir::with_files(
            "async-picker-nav",
            &[
                ("alpha/nested/keep.txt", ""),
                ("beta/keep.txt", ""),
                ("plain.txt", ""),
            ],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.path_input = temp.display().to_string();
        app.progress_show_delay = std::time::Duration::ZERO;

        // Browse opens the picker immediately with a background worker and no loaded listing yet.
        app.apply(Cmd::Browse);
        assert!(app.picker.is_some(), "picker window opens immediately");
        assert!(
            app.picker_wait.is_some(),
            "folder resolution and listing run on a background worker"
        );
        assert!(
            app.picker
                .as_ref()
                .is_some_and(|state| state.browse.is_none()),
            "UI thread must not block to populate browse synchronously"
        );
        // Paint two frames so the newly opened egui::Window finishes laying out its contents.
        let _ = run_frame(&mut app, &ctx, 0.05);
        let loading_texts = run_frame(&mut app, &ctx, 0.1);
        assert!(
            loading_texts.iter().any(|text| text == "Opening folder"),
            "picker should show loading feedback while reading folders, got {loading_texts:?}"
        );
        assert!(
            loading_texts.iter().any(|text| text == "Cancel"),
            "picker should show a Cancel button while loading, got {loading_texts:?}"
        );

        wait_for_picker(&mut app, &ctx);
        let browse = app
            .picker
            .as_ref()
            .and_then(|state| state.browse.as_ref())
            .expect("listing should populate after worker completes");
        assert_eq!(browse.dir, temp.to_path_buf());
        let names: Vec<String> = browse
            .listing
            .as_ref()
            .expect("directory readable")
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["alpha", "beta"]);

        // Entering a child folder keeps the previous listing intact until the worker finishes.
        let alpha = temp.join("alpha");
        app.apply(Cmd::Picker(PickerAction::Enter(alpha.clone())));
        assert!(app.picker_wait.is_some());
        assert_eq!(
            app.picker
                .as_ref()
                .and_then(|state| state.browse.as_ref())
                .map(|b| b.dir.clone()),
            Some(temp.to_path_buf()),
            "previous directory stays visible while the next directory loads"
        );
        wait_for_picker(&mut app, &ctx);
        let alpha_browse = app
            .picker
            .as_ref()
            .and_then(|state| state.browse.as_ref())
            .expect("alpha loaded");
        assert_eq!(alpha_browse.dir, alpha);
        assert_eq!(
            alpha_browse.listing.as_ref().unwrap(),
            &[alpha.join("nested")]
        );

        // Up navigates asynchronously back to the parent directory.
        app.apply(Cmd::Picker(PickerAction::Up));
        assert!(app.picker_wait.is_some());
        wait_for_picker(&mut app, &ctx);
        assert_eq!(
            app.picker
                .as_ref()
                .and_then(|state| state.browse.as_ref())
                .map(|b| b.dir.clone()),
            Some(temp.to_path_buf())
        );

        // Choose closes the picker and starts a non-blocking repository open.
        app.apply(Cmd::Picker(PickerAction::Choose));
        assert!(app.picker.is_none());
        assert!(app.picker_wait.is_none());
        assert!(app.open_wait.is_some());
        app.apply(Cmd::CancelOpen);
    }

    #[test]
    fn superseding_navigation_cancels_previous_worker_and_drops_stale_generations() {
        let temp = TempDir::with_files(
            "async-picker-gen",
            &[("first/one/keep", ""), ("second/two/keep", "")],
        );
        let first = temp.join("first");
        let second = temp.join("second");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.path_input = temp.display().to_string();

        app.apply(Cmd::Browse);
        wait_for_picker(&mut app, &ctx);

        app.apply(Cmd::Picker(PickerAction::Enter(first.clone())));
        let first_gen = app.picker_generation;
        let first_cancel = Arc::clone(
            &app.picker_wait
                .as_ref()
                .expect("first navigation starts worker")
                .cancel,
        );
        app.apply(Cmd::Picker(PickerAction::Enter(second.clone())));
        assert!(
            first_cancel.load(Ordering::Relaxed),
            "superseding navigation must cancel the previous worker"
        );
        assert!(app.picker_generation > first_gen);
        wait_for_picker(&mut app, &ctx);
        assert_eq!(
            app.picker
                .as_ref()
                .and_then(|state| state.browse.as_ref())
                .map(|b| b.dir.clone()),
            Some(second.clone()),
            "latest navigation must win"
        );

        // A stale result carrying an older generation is dropped instead of overwriting state.
        let (tx, rx) = mpsc::channel();
        let stale_gen = app.picker_generation.saturating_sub(1);
        tx.send(PickerUpdate::Done(FolderBrowse {
            dir: first,
            listing: Ok(Vec::new()),
            repositories: std::collections::HashMap::new(),
            places: Vec::new(),
        }))
        .unwrap();
        app.picker_wait = Some(PickerWait {
            started_at: std::time::Instant::now(),
            generation: stale_gen,
            title: "Loading folder",
            detail: "Reading folders…".to_owned(),
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        app.poll_background(&ctx);
        assert!(app.picker_wait.is_none());
        assert_eq!(
            app.picker
                .as_ref()
                .and_then(|state| state.browse.as_ref())
                .map(|b| b.dir.clone()),
            Some(second),
            "stale generation result must be ignored"
        );
    }

    #[test]
    fn cancelling_picker_load_dismisses_initial_open_or_keeps_previous_directory() {
        let temp = TempDir::with_files(
            "async-picker-cancel",
            &[("stay/keep", ""), ("target/sub/keep", "")],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.path_input = temp.display().to_string();

        // Cancelling the initial Browse dismisses the picker cleanly.
        app.apply(Cmd::Browse);
        let initial_cancel = Arc::clone(&app.picker_wait.as_ref().expect("loading").cancel);
        app.apply(Cmd::Picker(PickerAction::Cancel));
        assert!(initial_cancel.load(Ordering::Relaxed));
        assert!(app.picker_wait.is_none());
        assert!(
            app.picker.is_none(),
            "cancelling initial open with no prior directory dismisses the picker"
        );

        // Open and wait for `temp`, then start entering `target` and cancel mid-flight.
        app.apply(Cmd::Browse);
        wait_for_picker(&mut app, &ctx);
        let expected_before: Vec<PathBuf> = app
            .picker
            .as_ref()
            .and_then(|state| state.browse.as_ref())
            .expect("loaded")
            .listing
            .as_ref()
            .unwrap()
            .clone();

        // Hold an in-flight channel deterministically to test mid-flight cancellation.
        let (_tx, rx) = mpsc::channel();
        let nav_cancel = Arc::new(AtomicBool::new(false));
        app.picker_generation = app.picker_generation.saturating_add(1);
        app.picker_wait = Some(PickerWait {
            started_at: std::time::Instant::now()
                .checked_sub(super::PROGRESS_SHOW_DELAY)
                .expect("progress delay fits"),
            generation: app.picker_generation,
            title: "Loading folder",
            detail: "Reading folders…".to_owned(),
            cancel: Arc::clone(&nav_cancel),
            rx,
        });

        // Paint two frames so the newly opened egui::Window finishes laying out its contents.
        let _ = run_frame(&mut app, &ctx, 0.15);
        let during_load = run_frame(&mut app, &ctx, 0.2);
        assert!(
            during_load.iter().any(|text| text == "Cancel")
                && during_load.iter().any(|text| text == "Loading folder"),
            "picker should paint Cancel while loading, got {during_load:?}"
        );

        app.apply(Cmd::Picker(PickerAction::Cancel));
        assert!(
            nav_cancel.load(Ordering::Relaxed),
            "cancel must signal cooperative cancellation to the worker"
        );
        assert!(
            app.picker_wait.is_none(),
            "cancel must dismiss picker progress immediately"
        );
        let browse = app
            .picker
            .as_ref()
            .and_then(|state| state.browse.as_ref())
            .expect("previous directory remains open after cancelling navigation");
        assert_eq!(browse.dir, temp.to_path_buf());
        assert_eq!(browse.listing.as_ref().unwrap(), &expected_before);

        let after_cancel = run_frame(&mut app, &ctx, 0.3);
        assert!(
            !after_cancel.iter().any(|text| text == "Loading folder")
                && after_cancel
                    .iter()
                    .any(|text| text.contains("Open project")),
            "cancelling navigation should restore the picker footer"
        );
    }
}

#[cfg(test)]
mod non_blocking_startup_tests {
    use std::path::Path;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use std::time::Instant;

    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::Cmd;
    use crate::ui::ReviewApp;
    use crate::ui::SourceDocument;

    fn make_repo(label: &str) -> TempDir {
        let dir = TempDir::with_files(label, &[("src/lib.rs", "pub fn old() {}\n")]);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "Test"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "base"]);
        git(&dir, &["switch", "-qc", "feature"]);
        dir.write("src/lib.rs", "pub fn updated() {}\n");
        git(&dir, &["commit", "-qam", "feature change"]);
        dir
    }

    fn canonical(path: &Path) -> PathBuf {
        crate::paths::strip_verbatim_prefix(
            &path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
        )
    }

    fn collect_text(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text(child, out);
                }
            }
            _ => {}
        }
    }

    fn run_frame(app: &mut ReviewApp, ctx: &egui::Context, time: f64) -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    fn wait_for_open(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.open_wait.is_some() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for non-blocking startup open"
            );
            app.poll_background(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn cli_startup_open_is_non_blocking_shows_progress_and_installs_session() {
        let repo = make_repo("startup-async");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new_with_context(Some(repo.display().to_string()), ctx.clone());

        assert!(
            app.repaint_ctx.get().is_some(),
            "new_with_context must store egui::Context before spawning the startup worker"
        );
        assert!(
            app.open_wait.is_some(),
            "CLI startup open must run on a background thread"
        );
        assert!(
            app.session.is_none(),
            "constructor must return before the repository finishes loading"
        );

        let first_frame = run_frame(&mut app, &ctx, 0.0);
        assert!(
            !first_frame.iter().any(|text| text.contains("Opening ")),
            "immediate frame within the grace period must not flash progress, got {first_frame:?}"
        );

        app.progress_show_delay = Duration::ZERO;
        let revealed_frame = run_frame(&mut app, &ctx, 0.2);
        assert!(
            revealed_frame.iter().any(|text| text.contains("Opening ")),
            "frame past the grace period should show status-bar progress, got {revealed_frame:?}"
        );
        assert!(
            revealed_frame.iter().any(|text| text == "Cancel"),
            "frame past the grace period should include a Cancel button, got {revealed_frame:?}"
        );

        wait_for_open(&mut app, &ctx);
        let expected_root = canonical(&repo);
        let session = app.session.as_ref().expect("startup repo should open");
        assert_eq!(session.root, expected_root);
        assert!(
            matches!(&session.center, SourceDocument::Diff { path, .. } if path == "src/lib.rs"),
            "initial diff should open once startup load finishes"
        );
        assert!(app.error.is_none(), "unexpected error: {:?}", app.error);
    }

    #[test]
    fn cancelling_non_blocking_startup_open_dismisses_progress_cleanly() {
        let repo = make_repo("startup-cancel");
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(Some(repo.display().to_string()));

        assert!(app.open_wait.is_some());
        assert!(app.session.is_none());
        let cancel_flag = Arc::clone(&app.open_wait.as_ref().expect("open in flight").cancel);

        app.apply(Cmd::CancelOpen);
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.open_wait.is_none());

        app.poll_background(&ctx);
        let texts = run_frame(&mut app, &ctx, 0.1);
        assert!(!texts.iter().any(|text| text == "Cancel"));
        assert!(app.session.is_none());
        assert!(app.error.is_none());
    }
}

#[cfg(test)]
mod background_trust_persistence_tests {
    use std::sync::mpsc;
    use std::time::Duration;
    use std::time::Instant;

    use crate::analysis::TrustChoice;
    use crate::analysis::load_trust_from;
    use crate::symbols::SymbolIndex;
    use crate::test_support::TempDir;
    use crate::ui::Cmd;
    use crate::ui::ReviewApp;
    use crate::ui::TrustPersistDone;
    use crate::ui::TrustPersistWorker;

    fn app_with_session(root: &TempDir, trust_dir: std::path::PathBuf) -> ReviewApp {
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            root.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "pub fn demo() {}\n",
        );
        session.index_ready = false;
        session.trust = TrustChoice::Ask;
        app.session = Some(session);
        app.trust_dir_override = Some(trust_dir);
        app
    }

    fn wait_for_trust(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.trust_pending.is_some() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for background trust persistence"
            );
            app.poll_background(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn rapid_trust_toggles_update_memory_immediately_and_persist_final_choice_in_order() {
        let root = TempDir::with_files("trust-async-root", &[("src/lib.rs", "pub fn demo() {}\n")]);
        let trust_dir = TempDir::new("trust-async-dir");
        let ctx = egui::Context::default();
        let mut app = app_with_session(&root, trust_dir.to_path_buf());

        app.apply(Cmd::TrustProject);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Trusted);
        app.apply(Cmd::SyntaxOnly);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Syntax);
        app.apply(Cmd::TrustProject);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Trusted);
        app.apply(Cmd::SyntaxOnly);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Syntax);
        assert_eq!(app.trust_pending, Some(app.trust_generation));

        wait_for_trust(&mut app, &ctx);
        assert!(app.error.is_none(), "unexpected error: {:?}", app.error);
        assert_eq!(
            load_trust_from(&trust_dir, &root),
            TrustChoice::Syntax,
            "final trust toggle must win on disk without out-of-order overwrites"
        );

        app.apply(Cmd::TrustProject);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Trusted);
        wait_for_trust(&mut app, &ctx);
        assert!(app.error.is_none(), "unexpected error: {:?}", app.error);
        assert_eq!(load_trust_from(&trust_dir, &root), TrustChoice::Trusted);
    }

    #[test]
    fn trust_write_errors_surface_non_blockingly_and_stale_errors_are_dropped() {
        let root = TempDir::with_files("trust-err-repo", &[("src/lib.rs", "pub fn demo() {}\n")]);
        let blocked = TempDir::with_files("trust-err-dir", &[("not-a-dir", "blocker")]);
        let ctx = egui::Context::default();
        let mut app = app_with_session(&root, blocked.join("not-a-dir"));

        app.apply(Cmd::TrustProject);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Trusted);
        assert!(
            app.error.is_none(),
            "write error must be surfaced via background polling, not synchronously in apply"
        );

        wait_for_trust(&mut app, &ctx);
        assert!(
            app.error
                .as_deref()
                .is_some_and(|err| err.contains("Could not save project trust choice")),
            "expected trust write error to surface after poll, got {:?}",
            app.error
        );

        // Stale completion messages with an older generation must be dropped.
        app.error = None;
        let (req_tx, _req_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        app.trust_generation = 10;
        app.trust_pending = Some(10);
        app.trust_worker = Some(TrustPersistWorker {
            tx: req_tx,
            rx: done_rx,
        });
        done_tx
            .send(TrustPersistDone {
                generation: 9,
                result: Err("stale write error".to_owned()),
            })
            .unwrap();
        app.poll_background(&ctx);
        assert!(
            app.error.is_none(),
            "stale generation error must not surface"
        );
        assert_eq!(
            app.trust_pending,
            Some(10),
            "stale generation must not clear pending status for the newer generation"
        );

        done_tx
            .send(TrustPersistDone {
                generation: 10,
                result: Ok(()),
            })
            .unwrap();
        app.poll_background(&ctx);
        assert!(app.trust_pending.is_none());
        assert!(app.error.is_none());
    }
}

#[cfg(test)]
mod worker_progress_and_repaint_tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::time::Instant;

    use super::*;
    use crate::analysis::TrustChoice;
    use crate::cli::CliStatus;
    use crate::cli::PathMembership;
    use crate::symbols::SymbolIndex;
    use crate::test_support::TempDir;
    use crate::ui::AnalysisWait;
    use crate::ui::CliAction;
    use crate::ui::CliState;
    use crate::ui::CliWait;
    use crate::ui::Fullscreen;
    use crate::ui::HighlightWait;
    use crate::ui::HoverProbeWait;
    use crate::ui::IndexWait;
    use crate::ui::NavMode;
    use crate::ui::OpenWait;
    use crate::ui::ReviewApp;
    use crate::ui::about::version_label;
    use crate::ui::cli_install::CliFeedback;

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect)> {
        fn visit(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    out.push((text.galley.job.text.clone(), rect));
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        visit(item, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in shapes {
            visit(&clipped.shape, &mut out);
        }
        out
    }

    fn run_frame_with_events(
        app: &mut ReviewApp,
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
    ) -> (Vec<(String, egui::Rect)>, Duration) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.paint_ui(ui);
        });
        output.textures_delta.clear();
        let repaint_delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |viewport| viewport.repaint_delay);
        (collect_text_rects(&output.shapes), repaint_delay)
    }

    fn run_frame_with_output(
        app: &mut ReviewApp,
        ctx: &egui::Context,
        time: f64,
    ) -> (Vec<String>, Duration) {
        let (items, delay) = run_frame_with_events(app, ctx, time, Vec::new());
        (items.into_iter().map(|(text, _)| text).collect(), delay)
    }

    fn settle_minimap(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.code.minimap.wait.is_some() && Instant::now() < deadline {
            app.poll_minimap(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = run_frame_with_output(app, ctx, 0.45);
    }

    fn app_with_file_session(tag: &str) -> (TempDir, ReviewApp) {
        let dir = TempDir::with_files(tag, &[("src/lib.rs", "pub fn alpha() -> i32 { 1 }\n")]);
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "pub fn alpha() -> i32 { 1 }\n",
        ));
        (dir, app)
    }

    #[test]
    fn index_progress_renders_quietly_in_status_bar_and_cooperative_cancel_keeps_session() {
        use crate::ui::type_hover::Phase;
        let (_dir, mut app) = app_with_file_session("ui-index-progress");
        // A minimap completion requests an immediate repaint unrelated to progress animation.
        app.cancel_minimap_by_user();
        app.progress_show_delay = Duration::ZERO;
        let ctx = egui::Context::default();
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.index_wait = Some(IndexWait {
            generation: 1,
            started_at: Instant::now(),
            detail: "12 / 40 files".to_owned(),
            fraction: Some(0.3),
            cancel: Arc::clone(&cancel),
            rx,
        });

        let session = app.session.as_mut().unwrap();
        session.trust = TrustChoice::Trusted;
        session.index_ready = false;
        assert_eq!(app.hover_phase(), Some(Phase::Indexing));
        app.session.as_mut().unwrap().index_ready = true;
        assert_eq!(app.hover_phase(), Some(Phase::SyntaxOnly));

        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        let (texts, repaint_delay) = run_frame_with_output(&mut app, &ctx, 0.4);
        assert!(
            texts.iter().any(|t| t == "Indexing symbols"),
            "index progress title must paint in status bar, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "12 / 40 files"),
            "index progress detail must paint in status bar, got {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == "Cancel"),
            "quiet symbol indexing must not clutter the status bar with a Cancel button, got {texts:?}"
        );
        assert!(
            repaint_delay > Duration::ZERO,
            "visible index progress must not tight-loop at 0ms, got {repaint_delay:?}"
        );

        app.cancel_index();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.index_wait.is_none());
        assert!(app.session.is_some());

        let (after, _) = run_frame_with_output(&mut app, &ctx, 0.5);
        assert!(
            !after.iter().any(|t| t == "Indexing symbols"),
            "index progress must dismiss immediately after cooperative cancel"
        );
    }

    #[test]
    fn analysis_progress_status_bar_cancel_is_non_destructive_and_preserves_trust() {
        use crate::ui::type_hover::Phase;
        let (_dir, mut app) = app_with_file_session("ui-ra-progress");
        // A minimap completion requests an immediate repaint unrelated to progress animation.
        app.cancel_minimap_by_user();
        app.progress_show_delay = Duration::ZERO;
        app.session.as_mut().expect("session").trust = TrustChoice::Trusted;
        let ctx = egui::Context::default();
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.analysis_wait = Some(AnalysisWait {
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: 1,
            started_at: Instant::now(),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::clone(&cancel),
            rx,
        });

        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        let (texts, repaint_delay) = run_frame_with_output(&mut app, &ctx, 0.4);
        assert!(
            texts.iter().any(|t| t == "Analyzing Rust types"),
            "analysis progress title must paint in status bar, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "Loading workspace…"),
            "analysis progress detail must paint in status bar, got {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "Cancel"),
            "analysis progress must expose a compact Cancel button, got {texts:?}"
        );
        assert!(
            repaint_delay > Duration::ZERO,
            "visible analysis progress must not tight-loop at 0ms, got {repaint_delay:?}"
        );

        assert_eq!(
            app.hover_phase(),
            Some(Phase::Analyzing(crate::analysis::AnalyzerKind::Rust))
        );
        app.apply(Cmd::CancelAnalysis);
        assert_eq!(app.hover_phase(), Some(Phase::SyntaxOnly));
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.analysis_wait.is_none());
        assert_eq!(
            app.session.as_ref().expect("session").trust,
            TrustChoice::Trusted,
            "cancelling rust-analyzer must not overwrite TrustChoice::Trusted"
        );

        let (after, _) = run_frame_with_output(&mut app, &ctx, 0.5);
        assert!(
            !after.iter().any(|t| t == "Analyzing Rust types"),
            "analysis progress must dismiss immediately after Cancel"
        );
    }

    #[test]
    fn menu_keyboard_moves_between_headings_and_opens_the_palette_without_accepting() {
        use egui::Key;
        let mut app = ReviewApp::new(None);
        let ctx = egui::Context::default();
        let mut time = 0.;
        let mut press = |app: &mut ReviewApp, key| {
            let mut labels = Vec::new();
            for pressed in [true, false] {
                time += 0.1;
                run_frame_with_events(
                    app,
                    &ctx,
                    time,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                        repeat: false,
                    }],
                );
                time += 0.1;
                labels = run_frame_with_output(app, &ctx, time).0;
            }
            labels
        };
        let _ = run_frame_with_output(&mut app, &ctx, 0.);
        assert!(
            press(&mut app, Key::F10)
                .iter()
                .any(|s| s.ends_with("Command palette…"))
        );
        assert!(
            press(&mut app, Key::ArrowRight)
                .iter()
                .any(|s| s.ends_with("Select all"))
        );
        assert!(
            press(&mut app, Key::ArrowLeft)
                .iter()
                .any(|s| s.ends_with("Command palette…"))
        );
        for _ in 0..3 {
            press(&mut app, Key::ArrowDown);
        }
        press(&mut app, Key::Enter);
        assert!(app.command_panel.is_open());
        assert_eq!(
            app.command_panel.mode(),
            crate::ui::command_panel::PanelMode::Commands
        );
    }

    fn click_menu(
        app: &mut ReviewApp,
        ctx: &egui::Context,
        time: &mut f64,
        title: &str,
        click: egui::PointerButton,
    ) {
        run_frame_with_events(app, ctx, *time, vec![]);
        *time += 0.1;
        let (items, _) = run_frame_with_events(app, ctx, *time, vec![]);
        let pos = items
            .iter()
            .find(|(text, _)| text.ends_with(title))
            .unwrap_or_else(|| panic!("missing {title}: {items:?}"))
            .1
            .center();
        for pressed in [true, false] {
            *time += 0.1;
            run_frame_with_events(
                app,
                ctx,
                *time,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: click,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        *time += 0.1;
    }

    #[test]
    fn markdown_first_frame_opens_in_preview_after_file_load() {
        let (dir, mut app) = app_with_file_session("markdown-first-frame");
        std::fs::write(dir.join("README.md"), "# Release checklist\n").unwrap();
        let ctx = egui::Context::default();
        app.show_file("README.md", None, "");
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.view_wait.is_some() {
            assert!(Instant::now() < deadline, "file did not load");
            app.poll_background(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }

        // Paint immediately, before a second background poll can hide a source frame.
        let (texts, _) = run_frame_with_output(&mut app, &ctx, 0.);
        assert!(texts.iter().any(|text| text == "Source"), "{texts:?}");
        assert!(
            !texts
                .iter()
                .any(|text| text.contains("# Release checklist"))
        );
    }

    #[test]
    fn menu_preview_shortcut_and_find_follow_the_current_file() {
        let (_dir, mut app) = app_with_file_session("preview-shortcut");
        let ctx = egui::Context::default();
        let shortcut = |pressed| egui::Event::Key {
            key: egui::Key::Num3,
            physical_key: None,
            modifiers: egui::Modifiers::ALT,
            pressed,
            repeat: false,
        };
        run_frame_with_events(&mut app, &ctx, 0., vec![shortcut(true), shortcut(false)]);
        assert!(
            !app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
        app.session.as_mut().unwrap().center = SourceDocument::file(
            "README.md".into(),
            vec!["# Title".into()],
            crate::ui::FileExtent::Full,
        );
        app.poll_background(&ctx);
        run_frame_with_events(&mut app, &ctx, 0.1, vec![]);
        assert!(
            app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
        run_frame_with_events(&mut app, &ctx, 0.12, vec![shortcut(true), shortcut(false)]);
        assert!(
            !app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
        run_frame_with_events(&mut app, &ctx, 0.14, vec![shortcut(true), shortcut(false)]);
        assert!(
            app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
        let mut time = 0.2;
        for title in ["Edit", "Find in file…"] {
            click_menu(
                &mut app,
                &ctx,
                &mut time,
                title,
                egui::PointerButton::Primary,
            );
        }
        assert!(
            !app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
        assert!(app.search.find.is_open());
    }

    #[test]
    fn zen_menu_composes_on_the_original_line() {
        use crate::diff::SourceSide;
        use crate::shell::ComposerMode;
        use crate::ui::nav::NavKey;
        for (title, mode) in [
            ("Comment…", ComposerMode::ReviewComment),
            ("Ask AI…", ComposerMode::AskAi),
        ] {
            let (_dir, mut app) = app_with_file_session("menu-zen");
            let ctx = egui::Context::default();
            app.nav_mode = NavMode::Zen;
            app.session.as_mut().unwrap().center = SourceDocument::diff(
                "src/lib.rs".into(),
                crate::diff::parse_unified("@@ -10,3 +20,3 @@\n before\n-old\n+new\n after\n"),
                crate::ui::DiffOrigin::Gitoxide,
            );
            for key in [NavKey::L, NavKey::ShiftTab, NavKey::L] {
                app.apply_nav_key(key, 1.);
            }
            let mut time = 1.1;
            for label in ["Edit", title] {
                click_menu(
                    &mut app,
                    &ctx,
                    &mut time,
                    label,
                    egui::PointerButton::Primary,
                );
            }
            let draft = app.draft.expect("opened a draft");
            assert_eq!(draft.mode, mode);
            assert_eq!(draft.source_side, SourceSide::Before);
            assert_eq!((draft.start_line, draft.end_line), (11, 11));
        }
    }

    #[test]
    fn unified_menu_shows_markdown_source() {
        let (_dir, mut app) = app_with_file_session("menu-markdown");
        let ctx = egui::Context::default();
        let session = app.session.as_mut().unwrap();
        let mut parsed = crate::diff::parse_unified("@@ -1 +0,0 @@\n-# Title\n");
        parsed.sources = Some(crate::diff::RevisionText {
            old: Some(crate::highlight::Blob::new(
                "docs/a.md",
                "# Title".into(),
                crate::git::review::Retention::Session,
            )),
            new: None,
        });
        session.center =
            SourceDocument::diff("docs/a.md".into(), parsed, crate::ui::DiffOrigin::Gitoxide);
        app.code.preview.toggle(&session.center);
        let mut time = 0.;
        for title in ["View", "Unified diff"] {
            click_menu(
                &mut app,
                &ctx,
                &mut time,
                title,
                egui::PointerButton::Primary,
            );
        }
        assert!(
            !app.code
                .preview
                .active(&app.session.as_ref().unwrap().center)
        );
    }

    #[test]
    fn edit_select_all_replaces_the_search_query_instead_of_selecting_source() {
        let (_dir, mut app) = app_with_file_session("menu-editor");
        let ctx = egui::Context::default();
        app.open_project_search();
        run_frame_with_events(&mut app, &ctx, 0., vec![]);
        run_frame_with_events(&mut app, &ctx, 0.1, vec![egui::Event::Text("first".into())]);
        assert_eq!(app.project_search.query, "first");
        let mut time = 0.2;
        for title in ["Edit", "Select all"] {
            click_menu(
                &mut app,
                &ctx,
                &mut time,
                title,
                egui::PointerButton::Primary,
            );
        }
        run_frame_with_events(&mut app, &ctx, time, vec![]);
        run_frame_with_events(
            &mut app,
            &ctx,
            time + 0.1,
            vec![egui::Event::Text("second".into())],
        );
        assert_eq!(app.project_search.query, "second");
        assert!(app.code.selection.is_none());
    }

    #[test]
    fn project_menu_opens_management_pages_in_the_current_or_a_new_tab() {
        use crate::shell::InternalPage;
        use egui::PointerButton::{Middle, Primary};
        for (item, page, content) in [
            (
                "Manage CLI",
                InternalPage::ShellCommand,
                "launch Reviewable from a terminal",
            ),
            ("AI models…", InternalPage::AiModels, "Add model"),
        ] {
            for (button, count) in [(Primary, 1), (Middle, 2)] {
                let mut app = ReviewApp::new(None);
                let ctx = egui::Context::default();
                let mut time = 0.;
                click_menu(&mut app, &ctx, &mut time, "Project", Primary);
                click_menu(&mut app, &ctx, &mut time, item, button);
                assert_eq!(app.tabs.tabs().len(), count);
                assert_eq!(app.internal_page(), Some(page));
                assert_eq!(app.tabs.can_back(), button == Primary);
                let (texts, _) = run_frame_with_output(&mut app, &ctx, time);
                assert!(
                    texts.iter().any(|text| text.contains(content)),
                    "missing {content} after opening {item}"
                );
            }
        }
    }

    #[test]
    fn cli_page_restores_the_result_of_an_install_completed_while_away() {
        use crate::ui::{CliJobDone, CliPathDirUpdate, CliUpdate};
        let mut app = ReviewApp::new(None);
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        app.cli_wait = Some(CliWait {
            generation: app.cli_generation,
            started_at: Instant::now(),
            title: "Installing 'revw'",
            detail: "Writing launcher…",
            fraction: Some(0.25),
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::ShellCommand,
            crate::ui::tabs::TabTarget::Current,
        ));
        app.apply(Cmd::Back);
        let message = "Could not write the launcher";
        tx.send(CliUpdate::Done(CliJobDone {
            status: Ok(CliStatus::NotInstalled {
                install_path: PathBuf::from("/usr/local/bin/revw"),
                path_membership: PathMembership::OnPath,
            }),
            feedback: Some(CliFeedback::Error(message.into())),
            path_dir_update: CliPathDirUpdate::Keep,
        }))
        .unwrap();
        app.poll_cli(&ctx);
        app.apply(Cmd::Forward);
        let (texts, _) = run_frame_with_output(&mut app, &ctx, 0.1);
        assert!(texts.iter().any(|text| text == message));
        app.apply(Cmd::Cli(CliAction::Refresh));
        assert!(app.cli.feedback.is_none());
        assert!(app.cli_wait.is_some());
    }

    #[test]
    fn cli_progress_paints_in_page_or_status_bar_fallback_and_cancel_preserves_state() {
        let mut app = ReviewApp::new(None);
        app.progress_show_delay = Duration::ZERO;
        let ctx = egui::Context::default();
        let original_status = CliStatus::NotInstalled {
            install_path: PathBuf::from("/usr/local/bin/revw"),
            path_membership: PathMembership::OnPath,
        };
        let original_feedback = CliFeedback::Success("Ready".to_owned());
        app.cli = CliState {
            status: Some(Ok(original_status.clone())),
            feedback: Some(original_feedback.clone()),
        };
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.cli_wait = Some(CliWait {
            generation: 1,
            started_at: Instant::now(),
            title: "Installing 'revw'",
            detail: "Writing launcher…",
            fraction: Some(0.25),
            cancel: Arc::clone(&cancel),
            rx,
        });

        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::ShellCommand,
            crate::ui::tabs::TabTarget::Current,
        ));
        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        let (page_texts, _) = run_frame_with_output(&mut app, &ctx, 0.4);
        assert_eq!(
            page_texts
                .iter()
                .filter(|t| t.as_str() == "Installing 'revw'")
                .count(),
            1,
            "CLI progress should appear once on the active page, got {page_texts:?}"
        );
        assert!(
            page_texts.iter().any(|t| t == "Cancel"),
            "CLI page progress must expose Cancel"
        );

        app.apply(Cmd::Back);
        let _ = run_frame_with_output(&mut app, &ctx, 0.5);
        let (status_texts, _) = run_frame_with_output(&mut app, &ctx, 0.6);
        assert!(
            status_texts.iter().any(|t| t == "Installing 'revw'"),
            "status-bar fallback CLI progress must paint when the page is inactive, got {status_texts:?}"
        );
        assert!(
            status_texts.iter().any(|t| t == "Cancel"),
            "status-bar fallback CLI progress must expose Cancel"
        );

        app.apply(Cmd::Forward);
        assert_eq!(
            app.internal_page(),
            Some(crate::shell::InternalPage::ShellCommand)
        );
        app.apply(Cmd::Cli(CliAction::Cancel));
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.cli_wait.is_none());
        assert_eq!(app.cli.status, Some(Ok(original_status)));
        assert_eq!(app.cli.feedback, Some(original_feedback));
    }

    #[test]
    fn background_progress_never_shifts_viewport_in_normal_or_zen_mode() {
        let (_dir, mut app) = app_with_file_session("ui-zero-jitter");
        app.progress_show_delay = Duration::ZERO;
        let ctx = egui::Context::default();

        // Warm up layout in normal mode.
        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        let normal_idle_viewport = app
            .code
            .viewport
            .expect("normal idle frame populates code viewport");

        let (_open_tx, open_rx) = mpsc::channel();
        app.open_wait = Some(OpenWait {
            reconciling: false,
            generation: 1,
            started_at: Instant::now(),
            title: "Opening reviewable".to_owned(),
            stage: "Comparing branches…",
            fraction: Some(0.45),
            cancel: Arc::new(AtomicBool::new(false)),
            rx: open_rx,
        });
        let _ = run_frame_with_output(&mut app, &ctx, 0.4);
        assert_eq!(
            app.code.viewport,
            Some(normal_idle_viewport),
            "open_wait progress in status bar must not shift code viewport"
        );
        app.open_wait = None;

        let (_idx_tx, idx_rx) = mpsc::channel();
        app.index_wait = Some(IndexWait {
            generation: 1,
            started_at: Instant::now(),
            detail: "5 / 20 files".to_owned(),
            fraction: Some(0.25),
            cancel: Arc::new(AtomicBool::new(false)),
            rx: idx_rx,
        });
        let _ = run_frame_with_output(&mut app, &ctx, 0.5);
        assert_eq!(
            app.code.viewport,
            Some(normal_idle_viewport),
            "index_wait progress in status bar must not shift code viewport"
        );
        app.index_wait = None;

        let (_ra_tx, ra_rx) = mpsc::channel();
        app.analysis_wait = Some(AnalysisWait {
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: 1,
            started_at: Instant::now(),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx: ra_rx,
        });
        let _ = run_frame_with_output(&mut app, &ctx, 0.6);
        assert_eq!(
            app.code.viewport,
            Some(normal_idle_viewport),
            "analysis_wait progress in status bar must not shift code viewport"
        );
        app.analysis_wait = None;

        let _ = run_frame_with_output(&mut app, &ctx, 0.7);
        assert_eq!(
            app.code.viewport,
            Some(normal_idle_viewport),
            "clearing progress must leave code viewport identical"
        );

        // Regular Zen mode (status bar visible): zero jitter.
        app.nav_mode = NavMode::Zen;
        app.fullscreen = Fullscreen::Off;
        let _ = run_frame_with_output(&mut app, &ctx, 0.8);
        let zen_idle_viewport = app
            .code
            .viewport
            .expect("zen idle frame populates code viewport");

        let (_ra_tx2, ra_rx2) = mpsc::channel();
        app.analysis_wait = Some(AnalysisWait {
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: 2,
            started_at: Instant::now(),
            detail: "Resolving references…".to_owned(),
            fraction: Some(0.5),
            cancel: Arc::new(AtomicBool::new(false)),
            rx: ra_rx2,
        });
        let _ = run_frame_with_output(&mut app, &ctx, 0.9);
        assert_eq!(
            app.code.viewport,
            Some(zen_idle_viewport),
            "progress in Zen mode must not shift code viewport"
        );
    }

    #[test]
    fn fullscreen_shows_floating_progress_overlay_without_shifting_viewport() {
        let (_dir, mut app) = app_with_file_session("ui-zen-fs-overlay");
        app.preview = Some("PR #123 · abc12345".to_owned());
        app.progress_show_delay = Duration::ZERO;
        app.nav_mode = NavMode::Zen;
        app.fullscreen = Fullscreen::Active;
        let ctx = egui::Context::default();

        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        let (fs_idle_texts, _) = run_frame_with_output(&mut app, &ctx, 0.4);
        let preview = format!("{} · Preview", version_label(env!("CARGO_PKG_VERSION")));
        assert_eq!(fs_idle_texts.iter().filter(|t| *t == &preview).count(), 1);
        assert!(
            !fs_idle_texts.iter().any(|t| t == "GitHub"),
            "Fullscreen hides the bottom status bar"
        );
        let fs_idle_viewport = app
            .code
            .viewport
            .expect("Fullscreen idle frame populates code viewport");

        let (_ra_tx, ra_rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.analysis_wait = Some(AnalysisWait {
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: 1,
            started_at: Instant::now(),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::clone(&cancel_flag),
            rx: ra_rx,
        });
        // Two frames so the floating Area settles its RIGHT_BOTTOM pivot rect.
        let _ = run_frame_with_output(&mut app, &ctx, 0.5);
        let (overlay_items, _) = run_frame_with_events(&mut app, &ctx, 0.6, Vec::new());
        assert_eq!(
            app.code.viewport,
            Some(fs_idle_viewport),
            "floating progress overlay in Fullscreen must not shift code viewport"
        );
        assert!(
            overlay_items
                .iter()
                .any(|(text, _)| text == "Analyzing Rust types"),
            "Fullscreen must render floating progress overlay, got {overlay_items:?}"
        );
        let cancel_rect = overlay_items
            .iter()
            .find(|(text, _)| text == "Cancel")
            .map(|(_, rect)| *rect)
            .expect("Fullscreen analysis overlay must expose Cancel");
        let (_, badge) = overlay_items
            .iter()
            .find(|(text, _)| text == &preview)
            .expect("Fullscreen keeps the preview visible");
        assert!(badge.top() > cancel_rect.bottom());

        // Clicking Cancel in the floating overlay aborts analysis and keeps viewport steady.
        let click_events = vec![
            egui::Event::PointerMoved(cancel_rect.center()),
            egui::Event::PointerButton {
                pos: cancel_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: cancel_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let _ = run_frame_with_events(&mut app, &ctx, 0.7, click_events);
        assert!(
            cancel_flag.load(Ordering::Relaxed),
            "clicking Cancel in Fullscreen overlay must signal worker cancellation"
        );
        assert!(app.analysis_wait.is_none());
        let (after_cancel, _) = run_frame_with_output(&mut app, &ctx, 0.8);
        assert!(!after_cancel.iter().any(|t| t == "Analyzing Rust types"));
        assert_eq!(
            app.code.viewport,
            Some(fs_idle_viewport),
            "dismissing Fullscreen overlay must not shift code viewport"
        );
    }

    #[test]
    fn fast_jobs_inside_grace_period_do_not_flash_and_slow_jobs_reveal_after_delay() {
        let (_dir, mut app) = app_with_file_session("ui-grace-period");
        assert_eq!(app.progress_show_delay, PROGRESS_SHOW_DELAY);
        let ctx = egui::Context::default();

        // Warm up initial layout frames so one-time repaints settle, including the
        // file mini-map worker that a code view starts on the first paint.
        for step in 0..4 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        settle_minimap(&mut app, &ctx);

        // Fresh job started right now stays hidden inside PROGRESS_SHOW_DELAY, while polling
        // schedules a single wake-up timer for the remaining grace period.
        let (tx, rx) = mpsc::channel();
        app.index_wait = Some(IndexWait {
            generation: app.index_generation,
            started_at: Instant::now(),
            detail: "Scanning files…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        app.poll_background(&ctx);
        let (early_texts, early_delay) = run_frame_with_output(&mut app, &ctx, 1.0);
        assert!(
            !early_texts.iter().any(|t| t == "Indexing symbols"),
            "progress must not flash before PROGRESS_SHOW_DELAY elapses, got {early_texts:?}"
        );
        assert!(
            early_delay > Duration::ZERO && early_delay <= PROGRESS_SHOW_DELAY,
            "grace-period wait should schedule a repaint for the remaining delay, got {early_delay:?}"
        );

        // Fast completion before the grace period means progress is never shown at all.
        tx.send(crate::ui::IndexUpdate::Done(Box::default()))
            .unwrap();
        app.poll_background(&ctx);
        let (fast_done_texts, _) = run_frame_with_output(&mut app, &ctx, 1.05);
        assert!(app.index_wait.is_none());
        assert!(!fast_done_texts.iter().any(|t| t == "Indexing symbols"));

        // A slow job past PROGRESS_SHOW_DELAY reveals cleanly in the status bar.
        let (_slow_tx, slow_rx) = mpsc::channel();
        app.session.as_mut().expect("session").trust = TrustChoice::Trusted;
        app.analysis_wait = Some(AnalysisWait {
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: app.analysis_generation,
            started_at: Instant::now()
                .checked_sub(PROGRESS_SHOW_DELAY + Duration::from_millis(25))
                .unwrap_or_else(Instant::now),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx: slow_rx,
        });
        // If system uptime were somehow shorter than 205ms, ensure threshold is met deterministically.
        if !app
            .analysis_wait
            .as_ref()
            .expect("analysis_wait")
            .progress_visible(app.progress_show_delay)
        {
            app.progress_show_delay = Duration::ZERO;
        }
        app.poll_background(&ctx);
        // Settle egui::Sides width caching after the status-bar slot appears.
        for step in 0..3 {
            let _ = run_frame_with_output(&mut app, &ctx, 1.2 + f64::from(step) * 0.1);
        }
        let (slow_texts, slow_delay) = run_frame_with_output(&mut app, &ctx, 1.5);
        assert!(
            slow_texts.iter().any(|t| t == "Analyzing Rust types"),
            "slow job past grace period must reveal in status bar, got {slow_texts:?}"
        );
        assert!(
            slow_texts.iter().any(|t| t == "Cancel"),
            "slow analysis job must expose compact Cancel in status bar"
        );
        assert!(
            slow_delay > Duration::ZERO,
            "revealed progress must not tight-loop at 0ms, got {slow_delay:?}"
        );
    }

    /// Force identical frames to isolate the cost of repainting a settled view.
    #[test]
    #[ignore = "manual UI profiling fixture"]
    fn settled_file_frames() {
        let (_dir, mut app) = app_with_file_session("ui-repaint");
        let ctx = egui::Context::default();
        for step in 0..4 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        settle_minimap(&mut app, &ctx);
        for sidebar_hidden in [false, true] {
            app.sidebar_hidden = sidebar_hidden;
            let mut immediate = 0;
            for step in 0..180 {
                let (_, delay) = run_frame_with_output(
                    &mut app,
                    &ctx,
                    1.0 + f64::from(step) / 60.0 + if sidebar_hidden { 3.0 } else { 0.0 },
                );
                immediate += usize::from(delay.is_zero());
                std::thread::sleep(Duration::from_millis(16));
            }
            eprintln!("sidebar_hidden={sidebar_hidden} immediate requests={immediate}/180");
        }
    }

    #[test]
    fn invisible_background_waits_do_not_spin_the_ui_repaint_loop() {
        let (_dir, mut app) = app_with_file_session("ui-no-spin");
        let ctx = egui::Context::default();

        // Warm up initial frames so one-time layout/font repaints settle, including the
        // file mini-map worker that a code view starts on the first paint.
        for step in 0..4 {
            let _ = run_frame_with_output(&mut app, &ctx, f64::from(step) * 0.1);
        }
        settle_minimap(&mut app, &ctx);

        // Attach invisible highlight_wait, hover_probe, and trust_pending states that have not completed yet.
        let (_hl_tx, hl_rx) = mpsc::channel();
        app.highlight_wait = Some(HighlightWait::fixture(
            Arc::new(AtomicBool::new(false)),
            hl_rx,
        ));
        let (_probe_tx, probe_rx) = mpsc::channel();
        app.hover_probe = Some(HoverProbeWait {
            generation: 1,
            path: PathBuf::from("/tmp/example"),
            rx: probe_rx,
        });
        app.trust_pending = Some(1);

        let (_texts, repaint_delay) = run_frame_with_output(&mut app, &ctx, 1.0);
        assert_eq!(
            repaint_delay,
            Duration::MAX,
            "invisible background waits must not spin the UI loop, got {repaint_delay:?}"
        );
    }
}
