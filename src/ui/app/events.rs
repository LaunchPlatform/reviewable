//! Component events to `Cmd`. Components report what the user did; this is the
//! only place that turns those reports into review-window commands.

use std::path::PathBuf;

use crate::diff::HunkMark;
use crate::diff::ParsedDiff;
use crate::diff::ScanScope;
use crate::diff::SourceSide;
use crate::diff::UnifiedModel;
use crate::shell::file_click_opens_new_tab;
use crate::ui::Cmd;
use crate::ui::Hover;
use crate::ui::PickerState;
use crate::ui::PickerWait;
use crate::ui::ProjectSearchCmd;
use crate::ui::RepositorySession;
use crate::ui::SourceDocument;
use crate::ui::about::AboutEvent;
use crate::ui::about::AboutProps;
use crate::ui::about::VersionBadgeEvent;
use crate::ui::cli_install::CliInstallEvent;
use crate::ui::cli_install::CliInstallProps;
use crate::ui::cli_install::CliProgressView;
use crate::ui::drop_overlay::DropOverlayProps;
use crate::ui::drop_overlay::DropPreview;
use crate::ui::folder_picker::FolderPickerEvent;
use crate::ui::folder_picker::FolderPickerFolder;
use crate::ui::folder_picker::FolderPickerLoading;
use crate::ui::folder_picker::FolderPickerProps;
use crate::ui::hover_toolbar::HoverToolbarEvent;
use crate::ui::hover_toolbar::HoverToolbarProps;
use crate::ui::inspection::InspectionEvent;
use crate::ui::inspection::InspectionProps;
use crate::ui::inspection::InspectionRepo;
use crate::ui::minimap::MinimapEvent;
use crate::ui::minimap::MinimapProps;
use crate::ui::minimap::MinimapTextureCache;
use crate::ui::nav::NavHover;
use crate::ui::nav::NavMapEvent;
use crate::ui::nav::ZenDiffView;
use crate::ui::project_search::ActiveHitRef;
use crate::ui::project_search::ProjectSearchEvent;
use crate::ui::project_search::ProjectSearchProps;
use crate::ui::project_search::ProjectSearchRepo;
use crate::ui::project_search::SearchProgressView;
use crate::ui::tool_dock::ToolDockState;

use crate::ui::sidebar::SidebarEvent;
use crate::ui::sidebar::SidebarProps;
use crate::ui::sidebar::SidebarRepo;
use crate::ui::tab_bar::TabBarEvent;
use crate::ui::tab_bar::TabBarLabels;

fn minimap_edge(ui: &egui::Ui) -> egui::Id {
    egui::Id::unique(("document-minimap-left", ui.ctx().viewport_id()))
}

/// Consume the rail measured this pass, including during the split animation.
/// Views without a minimap use the full document width.
pub(super) fn overlay_bounds(ui: &egui::Ui, mut document: egui::Rect) -> egui::Rect {
    let id = minimap_edge(ui);
    if let Some(left) = ui.data_mut(|data| data.remove_temp::<f32>(id)) {
        document.max.x = left;
    }
    document
}

/// Draws the code mini-map rail and queues the jump, scroll, scrub, or cancel command.
pub(in crate::ui) fn minimap(
    ui: &mut egui::Ui,
    props: &MinimapProps<'_>,
    cache: &mut MinimapTextureCache,
    cmds: &mut Vec<Cmd>,
) {
    let id = minimap_edge(ui);
    let left = ui.max_rect().left();
    ui.data_mut(|data| data.insert_temp(id, left));
    let Some(event) = crate::ui::minimap::show(ui, props, cache) else {
        return;
    };
    cmds.push(match event {
        MinimapEvent::JumpToHunk {
            index,
            line,
            row,
            nav,
        } => Cmd::RevealHunk {
            line,
            row,
            end_row: row,
            nav,
            side: None,
            index: Some(index),
        },
        MinimapEvent::JumpToAnnotation { row, key } => Cmd::ScrollToAnnotation { row, key },
        MinimapEvent::ScrollToRow(row) => Cmd::ScrollToRow(row),
        MinimapEvent::ScrubFraction(fraction) => Cmd::ScrubMinimap(fraction),
        MinimapEvent::Cancel => Cmd::CancelMinimap,
    });
}

/// Route navigation commands and return the report for local hover state.
pub(in crate::ui) fn hover_toolbar(
    ui: &egui::Ui,
    hover: Option<&Hover>,
    signature: Option<crate::ui::hover_toolbar::Header<'_>>,
    cmds: &mut Vec<Cmd>,
) -> Option<crate::ui::hover_toolbar::HoverToolbarReport> {
    let hover = hover?;
    let props = HoverToolbarProps {
        token: hover.token,
        previous: hover.bar,
        offer: hover.offer,
    };
    let report = crate::ui::hover_toolbar::show(ui, &props, signature);
    match report.event {
        Some(HoverToolbarEvent::TypeDefinition(i)) => {
            if let Some(target) = signature.and_then(|s| s.info()?.targets.get(i)) {
                cmds.push(Cmd::TypeDefinition(target.clone()));
            }
        }
        Some(HoverToolbarEvent::Explain(target)) => {
            crate::ui::ai::explain(ui.ctx(), hover, target);
        }
        Some(HoverToolbarEvent::CallPath) => cmds.push(Cmd::CallPath {
            name: hover.name.clone(),
            file: hover.file.clone(),
            line: hover.line,
            column: hover.column,
            role: hover.role,
            inspection_source: hover.inspection_source,
        }),
        Some(HoverToolbarEvent::References) => cmds.push(Cmd::References {
            name: hover.name.clone(),
            file: hover.file.clone(),
            line: hover.line,
            column: hover.column,
            role: hover.role,
            inspection_source: hover.inspection_source,
        }),
        Some(HoverToolbarEvent::Definition) => cmds.push(Cmd::Goto {
            name: hover.name.clone(),
            file: hover.file.clone(),
            line: hover.line,
            column: hover.column,
            from_diff: hover.inspection_source.is_some(),
            new_tab: false,
            role: hover.role,
            inspection_source: hover.inspection_source,
        }),
        Some(HoverToolbarEvent::Retry | HoverToolbarEvent::Dependencies(_)) | None => {}
    }
    Some(report)
}

pub(super) fn dependency_action(
    ctx: &egui::Context,
    event: Option<HoverToolbarEvent>,
    pending: &mut super::super::type_hover::Pending,
    cmds: &mut Vec<Cmd>,
) {
    use super::super::hover_toolbar::DependencyAction;
    match event {
        Some(HoverToolbarEvent::Retry) => pending.retry(),
        Some(HoverToolbarEvent::Dependencies(action)) => match action {
            DependencyAction::Ask => pending.confirm = true,
            DependencyAction::Cancel => pending.confirm = false,
            DependencyAction::Copy => {
                ctx.copy_text(crate::analysis::recovery::FETCH_COMMAND.into());
            }
            DependencyAction::Allow | DependencyAction::Reload => {
                pending.confirm = false;
                let mode = if action == DependencyAction::Allow {
                    crate::analysis::recovery::Mode::Fetch
                } else {
                    crate::analysis::recovery::Mode::Reload
                };
                if let Some(request) = pending.recovery(mode) {
                    cmds.push(Cmd::RecoverDependencies(request));
                }
            }
        },
        _ => return,
    }
    ctx.request_repaint();
}

/// Draws the open folder picker. Its listing is loaded on a background thread.
pub(in crate::ui) fn folder_picker(
    ui: &egui::Ui,
    picker: Option<&mut PickerState>,
    wait: Option<&PickerWait>,
    delay: std::time::Duration,
    cmds: &mut Vec<Cmd>,
) {
    let Some(picker) = picker else {
        return;
    };
    let props = FolderPickerProps {
        folder: picker.browse.as_ref().map(|browse| FolderPickerFolder {
            current: &browse.dir,
            repositories: &browse.repositories,
            places: &browse.places,
            listing: &browse.listing,
        }),
        pending_label: &picker.pending_label,
        loading: wait
            .filter(|wait| wait.started_at.elapsed() >= delay)
            .map(|wait| FolderPickerLoading {
                title: wait.title,
                detail: &wait.detail,
            }),
    };
    let Some(event) = crate::ui::folder_picker::show(ui, &props, &mut picker.input) else {
        return;
    };
    cmds.push(Cmd::Picker(match event {
        FolderPickerEvent::Up => crate::ui::PickerAction::Up,
        FolderPickerEvent::Enter(dir) => crate::ui::PickerAction::Enter(dir),
        FolderPickerEvent::Choose => crate::ui::PickerAction::Choose,
        FolderPickerEvent::Cancel => crate::ui::PickerAction::Cancel,
        FolderPickerEvent::Close => crate::ui::PickerAction::Close,
    }));
}

/// Draws the bottom-bar version button and returns [`Cmd::ToggleAbout`] when clicked.
pub(in crate::ui) fn version_badge(ui: &mut egui::Ui, preview: Option<&str>) -> Option<Cmd> {
    let props = AboutProps::current();
    (crate::ui::about::show_version_button(ui, props.version, preview)
        == Some(VersionBadgeEvent::Clicked))
    .then_some(Cmd::ToggleAbout)
}

/// Draws the "About Reviewable" dialog window.
pub(in crate::ui) fn about_window(ui: &egui::Ui, cmds: &mut Vec<Cmd>) {
    let props = AboutProps::current();
    if crate::ui::about::show(ui, &props) == Some(AboutEvent::Close) {
        cmds.push(Cmd::CloseAbout);
    }
}

/// Draws the settings page in the editor tab and turns each change into a command.
pub(in crate::ui) fn settings_page(
    ui: &mut egui::Ui,
    preferences: &super::Preferences,
    cmds: &mut Vec<Cmd>,
) {
    for event in preferences.page(ui) {
        cmds.push(Cmd::Settings(event));
    }
}

fn cli_install(ui: &mut egui::Ui, app: &crate::ui::ReviewApp, cmds: &mut Vec<Cmd>) {
    let path_hint = app
        .cli
        .status
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .and_then(|status| match status {
            crate::cli::CliStatus::NotInstalled { install_path, .. }
            | crate::cli::CliStatus::Installed { install_path, .. }
            | crate::cli::CliStatus::Outdated { install_path, .. } => {
                crate::cli::path_export_hint(install_path)
            }
            _ => None,
        });
    let props = CliInstallProps {
        status: app.cli.status.as_ref(),
        feedback: app.cli.feedback.as_ref(),
        path_hint: path_hint.as_deref(),
        busy: app.cli_wait.as_ref().map(|active| CliProgressView {
            visible: active.progress_visible(app.progress_show_delay()),
            title: active.title,
            detail: active.detail,
            fraction: active.fraction,
        }),
    };
    let Some(event) = crate::ui::cli_install::show(ui, &props) else {
        return;
    };
    cmds.push(Cmd::Cli(match event {
        CliInstallEvent::Install => crate::ui::CliAction::Install,
        CliInstallEvent::Uninstall => crate::ui::CliAction::Uninstall,
        CliInstallEvent::Refresh => crate::ui::CliAction::Refresh,
        CliInstallEvent::Cancel => crate::ui::CliAction::Cancel,
    }));
}

pub(super) fn document_modes(
    ui: &egui::Ui,
    area: egui::Rect,
    app: &crate::ui::ReviewApp,
    cmds: &mut Vec<Cmd>,
) {
    use crate::ui::document_modes::{self, Event, Props};
    let props = Props {
        nav: app.nav_mode,
        has_repository: app.session.is_some(),
        fullscreen_since: app.is_fullscreen().then_some(app.fullscreen_started_at),
        preview: app.preview.as_deref(),
    };
    if let Some(event) = document_modes::show(ui, area, &props) {
        cmds.push(match event {
            Event::Zen => Cmd::ToggleZen,
            Event::Fullscreen => Cmd::ToggleFullscreen,
            Event::About => Cmd::ToggleAbout,
        });
    }
}

/// Draw the tab strip. History belongs to the document below it.
pub(in crate::ui) fn tab_bar(
    ui: &mut egui::Ui,
    tabs: &crate::shell::TabStrip,
    cmds: &mut Vec<Cmd>,
) {
    let labels = TabBarLabels::of(tabs);
    let props = labels.props(tabs);
    tab_event(crate::ui::tab_bar::show(ui, &props), cmds);
}

pub(super) fn tab_event(event: Option<TabBarEvent>, cmds: &mut Vec<Cmd>) {
    let Some(event) = event else {
        return;
    };
    cmds.push(match event {
        TabBarEvent::Back => Cmd::Back,
        TabBarEvent::Forward => Cmd::Forward,
        TabBarEvent::Earlier(index) => Cmd::SelectEarlier(index),
        TabBarEvent::Later(index) => Cmd::SelectLater(index),
        TabBarEvent::Move(id, target) => Cmd::MoveTab(id, target),
        TabBarEvent::Select(index) => Cmd::SelectTab(index),
        TabBarEvent::Close(index) => Cmd::CloseTab(index),
        TabBarEvent::Menu(id, action) => Cmd::TabMenu(id, action),
    });
}

/// Focus state reported by the left sidebar on this frame.
pub(in crate::ui) struct SidebarFocus {
    pub(in crate::ui) took_search_focus: bool,
    pub(in crate::ui) search_input_focused: bool,
}

/// Draws the Git view (branch switcher, commit history, changed files), file tree, or project search.
pub(in crate::ui) fn sidebar(
    ui: &mut egui::Ui,
    app: &crate::ui::ReviewApp,
    cmds: &mut Vec<Cmd>,
) -> SidebarFocus {
    let session = app.session.as_ref();
    let search = &app.project_search;
    let props = SidebarProps {
        pulls: &app.pulls,
        review: app.in_review(),
        tab: app.sidebar_tab,
        sidebar_upper_height_share: app.sidebar_upper_height_share,
        repo: session.map(|session| SidebarRepo {
            branches: &session.branches,
            remote_tips: &session.remote_tips,
            checked_out: session.checked_out_branch.as_deref(),
            review: &session.review_branch,
            base: &session.base_branch,
            changes: &session.changes,
            tree: &session.tree,
            commits: &session.history.commits,
            commit_index: Some(&session.history.index_by_oid),
            branch_diff_range: session
                .branch_merge_base_oid
                .as_deref()
                .zip(session.branch_head_oid.as_deref())
                .filter(|(base, review)| base != review),
            commits_tail: session.history.tail,
            commit_selection: &session.history.selection,
            selected: super::selected_path(session),
            hunks: match &session.center {
                SourceDocument::Diff { cache, .. } => Some((
                    cache
                        .active_hunk_index(app.hunk_index, app.hunk_at)
                        .map_or(0, |i| i + 1),
                    cache.hunk_marks.len(),
                )),
                _ => None,
            },
        }),
        search: ProjectSearchProps {
            repo: session.map(|_| ProjectSearchRepo {
                query: &search.query,
                case: search.case,
                word: search.word,
                filters: search.filters,
                include: &search.include,
                exclude: &search.exclude,
                results: &search.results,
                searched_query: &search.searched_query,
                collapsed: &search.collapsed,
                active_hit: search.active_hit.as_ref().map(|hit| ActiveHitRef {
                    path: &hit.path,
                    line: hit.line,
                    start: hit.start,
                }),
                searching: search
                    .wait
                    .as_ref()
                    .filter(|wait| wait.progress_visible())
                    .map(|wait| SearchProgressView {
                        detail: &wait.detail,
                        fraction: wait.fraction,
                    }),
                focus: search.focus,
            }),
        },
    };
    let report = crate::ui::sidebar::show(ui, &props);
    if let Some(event) = report.event {
        cmds.push(sidebar_event_to_cmd(event));
    }
    for search_event in report.search.events {
        cmds.push(Cmd::ProjectSearch(project_search_event_to_cmd(
            search_event,
        )));
    }
    SidebarFocus {
        took_search_focus: report.search.took_focus,
        search_input_focused: report.search.focused_input,
    }
}

pub(super) fn cleanup_status(
    ui: &mut egui::Ui,
    state: &crate::ui::pulls::State,
    number: u64,
) -> Option<Cmd> {
    crate::ui::pulls::cleanup_status(ui, state, number).map(Cmd::PullRequest)
}

pub(super) fn overlay_cleanup(
    ui: &egui::Ui,
    above: egui::Rect,
    state: &crate::ui::pulls::State,
    n: u64,
    cmds: &mut Vec<Cmd>,
) {
    egui::Area::new(egui::Id::unique("cleanup_status"))
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(above.right_bottom())
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width((above.width() - 24.).clamp(0., 680.));
                ui.horizontal(|ui| {
                    cmds.extend(cleanup_status(ui, state, n));
                });
            });
        });
}

pub(super) fn pull_status(
    ui: &mut egui::Ui,
    state: &crate::ui::pulls::State,
    n: u64,
) -> Option<Cmd> {
    crate::ui::pulls::status(ui, state, n).map(Cmd::PullRequest)
}

fn pull_page(
    ui: &mut egui::Ui,
    state: &crate::ui::pulls::State,
    history: &mut crate::ui::tab_bar::HistoryControls<'_>,
    cmds: &mut Vec<Cmd>,
) {
    match crate::ui::pulls::page_with_history(ui, state, history) {
        Some(crate::ui::pulls::Event::Settings) => cmds.push(Cmd::OpenSettings),
        Some(event) => cmds.push(Cmd::PullRequest(event)),
        None => {}
    }
}

fn sidebar_event_to_cmd(event: SidebarEvent) -> Cmd {
    match event {
        SidebarEvent::StepHunk(key) => Cmd::StepHunk(key),
        SidebarEvent::PullRequest(event) => Cmd::PullRequest(event),
        SidebarEvent::Tab(tab) => Cmd::SidebarTab(tab),
        SidebarEvent::Change { path, command } => {
            let modifiers = if command {
                crate::shell::ClickModifiers::CtrlOrCmd
            } else {
                crate::shell::ClickModifiers::None
            };
            Cmd::Change {
                path,
                new_tab: file_click_opens_new_tab(modifiers),
            }
        }
        SidebarEvent::File { path, command } => {
            let modifiers = if command {
                crate::shell::ClickModifiers::CtrlOrCmd
            } else {
                crate::shell::ClickModifiers::None
            };
            Cmd::File {
                path,
                new_tab: file_click_opens_new_tab(modifiers),
            }
        }
        SidebarEvent::SelectBranch(branch) => Cmd::SelectBranch(branch),
        SidebarEvent::Refresh => Cmd::Refresh,
        SidebarEvent::Pull => Cmd::GitRead(crate::ui::GitReadKind::Pull),
        SidebarEvent::Fetch => Cmd::GitRead(crate::ui::GitReadKind::Fetch),
        SidebarEvent::ClickCommit { oid, click } => Cmd::ClickCommit { oid, click },
        SidebarEvent::SwapCommitSelection => Cmd::SwapCommitSelection,
        SidebarEvent::ClearCommitSelection => Cmd::ClearCommitSelection,
        SidebarEvent::LoadMoreCommits => Cmd::LoadMoreCommits,
        SidebarEvent::SidebarUpperHeightShare(ratio) => Cmd::SidebarUpperHeightShare(ratio),
    }
}

fn project_search_event_to_cmd(event: ProjectSearchEvent) -> ProjectSearchCmd {
    match event {
        ProjectSearchEvent::QueryChanged(query) => ProjectSearchCmd::QueryChanged(query),
        ProjectSearchEvent::ToggleCase => ProjectSearchCmd::ToggleCase,
        ProjectSearchEvent::ToggleWord => ProjectSearchCmd::ToggleWord,
        ProjectSearchEvent::ToggleFilters => ProjectSearchCmd::ToggleFilters,
        ProjectSearchEvent::IncludeChanged(include) => ProjectSearchCmd::IncludeChanged(include),
        ProjectSearchEvent::ExcludeChanged(exclude) => ProjectSearchCmd::ExcludeChanged(exclude),
        ProjectSearchEvent::Submit => ProjectSearchCmd::Submit,
        ProjectSearchEvent::Clear => ProjectSearchCmd::Clear,
        ProjectSearchEvent::Cancel => ProjectSearchCmd::Cancel,
        ProjectSearchEvent::ToggleFileCollapsed(path) => {
            ProjectSearchCmd::ToggleFileCollapsed(path)
        }
        ProjectSearchEvent::CollapseAll => ProjectSearchCmd::CollapseAll,
        ProjectSearchEvent::ExpandAll => ProjectSearchCmd::ExpandAll,
        ProjectSearchEvent::OpenHit {
            path,
            line,
            start,
            end,
            command,
        } => {
            let modifiers = if command {
                crate::shell::ClickModifiers::CtrlOrCmd
            } else {
                crate::shell::ClickModifiers::None
            };
            ProjectSearchCmd::OpenHit {
                path,
                line,
                start,
                end,
                new_tab: file_click_opens_new_tab(modifiers),
            }
        }
    }
}

/// Draws the Inspection panel. Its own events apply to `state` at once, so the rest
/// of the frame lays out with them. Returns the graph node under the pointer.
pub(in crate::ui) fn show_tool_dock(
    ui: &mut egui::Ui,
    state: &mut ToolDockState,
    indexing: Option<&super::super::IndexWait>,
    processing_paths: crate::ui::kit::Toggle,
    session: Option<&RepositorySession>,
    editor_symbol: Option<&str>,
    cmds: &mut Vec<Cmd>,
) -> Option<String> {
    let props = InspectionProps {
        repo: session.map(|session| InspectionRepo {
            panes: &session.inspections,
            index: &session.index,
            index_ready: session.index_ready,
            before_index: session.before_index.as_deref(),
            indexing: indexing.is_some(),
            processing_paths: processing_paths.is_on(),
            diff: match &session.center {
                SourceDocument::Diff { path, parsed, .. } => {
                    Some((path.as_str(), parsed.lines.as_slice()))
                }
                _ => None,
            },
        }),
        editor_symbol,
    };
    let report = crate::ui::inspection::show(ui, *state, &props);
    if let Some(action) = report.dock_event {
        state.on_event(&action);
    }
    for event in report.events {
        if state.apply_inspection(&event) {
            continue;
        }
        match event {
            InspectionEvent::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            } => cmds.push(Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            }),
            InspectionEvent::RefreshPath => cmds.push(Cmd::RefreshCallPath),
            InspectionEvent::Retarget { address, pane } => {
                cmds.push(Cmd::RetargetCallPath { address, pane });
            }
            InspectionEvent::CycleEdge { from, to, pane } => {
                cmds.push(Cmd::CycleEdge { from, to, pane });
            }
            InspectionEvent::OpenReference {
                pane,
                path,
                line,
                name,
                start,
                end,
            } => cmds.push(Cmd::OpenReference {
                pane,
                path,
                line,
                name,
                start,
                end,
            }),
            InspectionEvent::AfterInspectionHeightShare(_) => {}
        }
    }
    report.node_hover
}

/// Draws the drop overlay covering `rect` while OS-dragged items hover over the window.
pub(in crate::ui) fn drop_overlay(ui: &egui::Ui, rect: egui::Rect, preview: &DropPreview) {
    crate::ui::drop_overlay::show(ui, &DropOverlayProps { rect, preview });
}

/// Identifies which background operation a visible Cancel control aborts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ProgressCancel {
    /// Quiet background enrichment (such as symbol indexing) without a Cancel button.
    None,
    /// Abort an in-flight repository open and keep the previous session.
    Open,
    /// Abort an in-flight branch/commit compare or view restore and keep the previous view.
    View,
    /// Abort in-flight `rust-analyzer` name resolution without demoting trust.
    Analysis,
    ReviewAnalysis,
    Dependencies,
    /// Abort an in-flight `revw` CLI installer operation.
    Cli,
    /// Abort an in-flight fetch or upstream read and keep the previous reading.
    Git,
}

impl ProgressCancel {
    fn label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Open
            | Self::View
            | Self::Analysis
            | Self::Dependencies
            | Self::ReviewAnalysis
            | Self::Cli
            | Self::Git => Some("Cancel"),
        }
    }

    fn cmd(self) -> Option<Cmd> {
        match self {
            Self::None => None,
            Self::Open => Some(Cmd::CancelOpen),
            Self::View => Some(Cmd::CancelViewLoad),
            Self::Analysis => Some(Cmd::CancelAnalysis),
            Self::ReviewAnalysis => Some(Cmd::CancelReviewAnalysis),
            Self::Dependencies => Some(Cmd::CancelDependencies),
            Self::Cli => Some(Cmd::Cli(crate::ui::CliAction::Cancel)),
            Self::Git => Some(Cmd::CancelGitRead),
        }
    }
}

/// Borrowed view of the active background task rendered in the status bar or Zen overlay.
pub(in crate::ui) struct BackgroundProgress<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    pub fraction: Option<f32>,
    pub cancel: ProgressCancel,
}

/// Draws compact inline progress inside the fixed-height bottom status bar.
pub(in crate::ui) fn status_progress(
    ui: &mut egui::Ui,
    progress: &BackgroundProgress<'_>,
    cmds: &mut Vec<Cmd>,
) {
    let props = crate::ui::progress::ProgressProps {
        title: progress.title,
        detail: progress.detail,
        fraction: progress.fraction,
        cancel_label: progress.cancel.label(),
    };
    if crate::ui::progress::show_status(ui, &props)
        == Some(crate::ui::progress::ProgressEvent::Cancel)
        && let Some(cmd) = progress.cancel.cmd()
    {
        cmds.push(cmd);
    }
}

/// Draws a non-reflowing floating progress pill anchored to `anchor` when the status bar is hidden.
pub(in crate::ui) fn overlay_progress(
    ui: &egui::Ui,
    anchor: egui::Rect,
    progress: &BackgroundProgress<'_>,
    cmds: &mut Vec<Cmd>,
) {
    let props = crate::ui::progress::ProgressProps {
        title: progress.title,
        detail: progress.detail,
        fraction: progress.fraction,
        cancel_label: progress.cancel.label(),
    };
    if crate::ui::progress::show_overlay(ui, anchor, &props)
        == Some(crate::ui::progress::ProgressEvent::Cancel)
        && let Some(cmd) = progress.cancel.cmd()
    {
        cmds.push(cmd);
    }
}

/// Maps paths released onto the window into the matching open or error command
/// without performing filesystem I/O on the UI thread.
pub(in crate::ui) fn dropped_files(paths: &[PathBuf], cmds: &mut Vec<Cmd>) {
    let Some(candidate) = crate::ui::drop_overlay::resolve_dropped_paths(paths) else {
        return;
    };
    let outcome = match candidate {
        crate::ui::drop_overlay::DroppedCandidate::Single(path) => {
            crate::ui::drop_overlay::DropOutcome::OpenFolder(path)
        }
        crate::ui::drop_overlay::DroppedCandidate::Rejected(message) => {
            crate::ui::drop_overlay::DropOutcome::Rejected(message)
        }
    };
    cmds.push(Cmd::Drop(outcome));
}

/// Draws the floating bottom-center navigation map and queues any clicked node keys.
pub(super) fn show_nav_map(
    ui: &mut egui::Ui,
    model: &crate::ui::nav::NavMapModel<'_>,
    cmds: &mut Vec<Cmd>,
) -> NavHover {
    let report = crate::ui::nav::show(ui, model);
    for event in report.events {
        match event {
            NavMapEvent::Key(key) => cmds.push(Cmd::NavKey(key)),
        }
    }
    if report.hovered {
        NavHover::Hovered
    } else {
        NavHover::Away
    }
}

/// Active-pane source line corresponding to `mark` under `file_view`, or `None` when the active
/// side has no lines in that hunk section (for example, `SplitBefore` on a newly added file or
/// `SplitAfter`/`Unified` on a deletion-only section).
pub(in crate::ui) fn hunk_line_for_view(
    parsed: &ParsedDiff,
    mark: &HunkMark,
    file_view: ZenDiffView,
    unified: Option<&UnifiedModel>,
) -> Option<u32> {
    match file_view {
        ZenDiffView::Unified => match unified {
            Some(model) => model.rows.get(mark.unified_row).and_then(|row| row.new_no),
            None => crate::diff::split_row_line_for_side(
                &parsed.rows,
                mark.split_row,
                SourceSide::After,
                ScanScope::HunkSection,
            ),
        },
        ZenDiffView::SplitAfter => crate::diff::split_row_line_for_side(
            &parsed.rows,
            mark.split_row,
            SourceSide::After,
            ScanScope::HunkSection,
        ),
        ZenDiffView::SplitBefore => crate::diff::split_row_line_for_side(
            &parsed.rows,
            mark.split_row,
            SourceSide::Before,
            ScanScope::HunkSection,
        ),
    }
}

/// Draws the command panel and turns an accepted row into a [`Cmd`].
pub(in crate::ui) fn command_panel(
    ui: &mut egui::Ui,
    state: &mut crate::ui::command_panel::CommandPanelState,
    props: &crate::ui::command_panel::CommandPanelProps<'_>,
    cmds: &mut Vec<Cmd>,
) {
    let report = crate::ui::command_panel::show(ui, props);
    for event in &report.events {
        let crate::ui::command_panel::CommandPanelEvent::Accept(choice) = event else {
            continue;
        };
        match choice {
            crate::ui::command_panel::PanelChoice::Zen(target) => {
                cmds.push(Cmd::ChooseZen(target.clone()));
            }
            crate::ui::command_panel::PanelChoice::File { path, placement } => {
                cmds.push(Cmd::File {
                    path: path.clone(),
                    new_tab: opens_new_tab(*placement),
                });
            }
            crate::ui::command_panel::PanelChoice::Diff { path, placement } => {
                cmds.push(Cmd::Change {
                    path: path.clone(),
                    new_tab: opens_new_tab(*placement),
                });
            }
            crate::ui::command_panel::PanelChoice::Command(
                crate::ui::command_panel::CommandId::Page(page),
                placement,
            ) => cmds.push(page_command(*page, *placement)),
            crate::ui::command_panel::PanelChoice::Command(id, _) => cmds.push(Cmd::Palette(*id)),
        }
    }
    let was_open = state.is_open();
    state.on_report(&report);
    // The panel and the file view already painted this frame. Ask for another
    // so a click or Enter does not leave the overlay up until the mouse moves.
    if was_open && !state.is_open() {
        ui.ctx().request_repaint();
    }
}

fn opens_new_tab(placement: crate::ui::command_panel::TabPlacement) -> bool {
    match placement {
        crate::ui::command_panel::TabPlacement::Current => false,
        crate::ui::command_panel::TabPlacement::NewTab => true,
    }
}

/// Scroll target for one hunk. `row` is a 1-based viewport row. `nav` and `side`
/// highlight the active pane's line for `file_view`.
pub(in crate::ui) fn hunk_reveal(
    parsed: &ParsedDiff,
    mark: &HunkMark,
    index: Option<usize>,
    file_view: ZenDiffView,
    unified: Option<&UnifiedModel>,
) -> Cmd {
    let layout = if file_view == ZenDiffView::Unified {
        crate::diff::DiffLayout::Unified
    } else {
        crate::diff::DiffLayout::Split
    };
    let nav = hunk_line_for_view(parsed, mark, file_view, unified);
    Cmd::RevealHunk {
        line: mark.anchor_line,
        row: crate::diff::hunk_scroll_row(mark, layout),
        end_row: crate::diff::hunk_scroll_end_row(mark, layout),
        nav,
        side: file_view.pulse_side(),
        index,
    }
}

pub(super) fn github_badge(ui: &mut egui::Ui, state: &crate::ui::github::View) -> Option<Cmd> {
    let title = state
        .login
        .as_ref()
        .map_or_else(|| "GitHub".to_owned(), |login| format!("@{login}"));
    let page = crate::shell::InternalPage::GitHub;
    let response = ui
        .add(page_button(ui, page, title).small())
        .on_hover_text("GitHub connection · Ctrl/Cmd-click or middle-click for a new tab");
    page_click(ui, &response, page)
}

impl crate::ui::ReviewApp {
    pub(super) fn project_event(
        &mut self,
        ctx: &egui::Context,
        event: crate::ui::project_menu::Event,
        cmds: &mut Vec<Cmd>,
    ) {
        use crate::ui::command_panel::CommandId;
        use crate::ui::project_menu::{Edit, Event, View};
        let choosing_view = matches!(
            event,
            Event::View(View::Layout(_) | View::Preview | View::Linked)
        );
        match event {
            Event::Browse => cmds.push(Cmd::Browse),
            Event::Reload => cmds.push(Cmd::Refresh),
            Event::Zen => cmds.push(Cmd::ToggleZen),
            Event::Fullscreen => cmds.push(Cmd::ToggleFullscreen),
            Event::Recent(root) => cmds.push(Cmd::OpenPath(root)),
            Event::Commands => {
                self.toggle_command_panel(ctx, crate::ui::command_panel::PanelMode::Commands);
            }
            Event::Exit => cmds.push(Cmd::Palette(CommandId::Exit)),
            Event::Search => cmds.push(Cmd::Palette(CommandId::SearchProject)),
            Event::Comment => cmds.push(Cmd::NavKey(crate::ui::nav::NavKey::Comment)),
            Event::Ask => cmds.push(Cmd::NavKey(crate::ui::nav::NavKey::Ask)),
            Event::Find => cmds.push(Cmd::Palette(CommandId::FindInFile)),
            Event::Edit(action, Some(editor)) => {
                self.pending_edit = Some((action, editor));
                ctx.request_repaint();
            }
            Event::View(View::Wrap) => cmds.push(Cmd::Palette(CommandId::WrapLines)),
            Event::View(View::Sidebar) => self.sidebar_hidden = !self.sidebar_hidden,
            Event::View(View::ToolPanels) => {
                if let Some(open) = self.menu_tool_panels() {
                    self.tool_dock.open = !open;
                }
            }
            Event::Next
            | Event::Previous
            | Event::View(View::Layout(_) | View::Preview | View::Linked)
            | Event::Edit(_, None)
                if self.in_review() =>
            {
                self.pulls.menu_action(ctx, &event);
            }
            Event::Next | Event::Previous => {
                self.search.menu_step(crate::ui::find::FindEvent::Step {
                    backward: matches!(event, Event::Previous),
                });
            }
            Event::View(View::Linked) => {
                if self
                    .menu_document()
                    .is_some_and(|d| d.mode.is_some() && d.preview.is_some())
                    && let Some(session) = &self.session
                {
                    self.code.preview.link(&session.center);
                    if self.diff_mode != crate::ui::DiffMode::Unified {
                        self.preserve_position_after_mode_button(crate::ui::DiffMode::Unified);
                    }
                }
            }
            Event::View(View::Preview) => {
                if self.menu_document().is_some_and(|d| d.preview.is_some())
                    && let Some(session) = &self.session
                {
                    if matches!(session.center, crate::ui::SourceDocument::Diff { .. }) {
                        self.code.preview.render(&session.center);
                    } else {
                        self.code.preview.toggle(&session.center);
                    }
                }
            }
            Event::View(View::Layout(mode)) => {
                if let Some(old) = self.menu_document().and_then(|d| d.mode) {
                    if let Some(session) = &self.session {
                        self.code.preview.source(&session.center);
                    }
                    if old != mode {
                        self.preserve_position_after_mode_button(mode);
                    }
                }
            }
            Event::Edit(Edit::Copy, None) => self.code.copy_menu = true,
            Event::Edit(Edit::SelectAll, None) => {
                if let Some(session) = &self.session {
                    self.code.select_all(
                        &session.center,
                        self.painted_diff_mode(),
                        self.nav_split_focus()
                            .unwrap_or_else(|| self.search.find.focused().side()),
                    );
                }
            }
            Event::Edit(_, None) => {}
            Event::GoTo => {
                self.toggle_command_panel(ctx, crate::ui::command_panel::PanelMode::Files);
            }
            Event::Page(page, target) => cmds.push(page_command(page, target)),
            Event::Theme(choice) => cmds.push(Cmd::Settings(
                crate::ui::settings::SettingsEvent::Theme(choice),
            )),
        }
        if choosing_view
            && let Some(mode) = self
                .menu_document()
                .and_then(crate::ui::project_menu::Document::markdown_mode)
        {
            crate::ui::pulls::file_preview::remember_mode(ctx, mode);
        }
    }
}

fn page_button(
    ui: &egui::Ui,
    page: crate::shell::InternalPage,
    title: impl Into<egui::WidgetText>,
) -> egui::Button<'static> {
    let button = egui::Button::new(title.into());
    if let Some(icon) = crate::ui::page_icon::PageIcon::internal(page) {
        button.left_text(icon.rich_text(ui, 16.))
    } else {
        button
    }
}

fn page_click(
    ui: &egui::Ui,
    response: &egui::Response,
    page: crate::shell::InternalPage,
) -> Option<Cmd> {
    let placement = if response.middle_clicked() {
        crate::ui::command_panel::TabPlacement::NewTab
    } else if response.clicked() {
        crate::ui::command_panel::pointer_placement(ui)
    } else {
        return None;
    };
    Some(page_command(page, placement))
}

pub(super) fn page_command(
    page: crate::shell::InternalPage,
    placement: crate::ui::command_panel::TabPlacement,
) -> Cmd {
    use crate::ui::tabs::TabTarget;
    Cmd::OpenPage(
        page,
        if opens_new_tab(placement) {
            TabTarget::NewTab
        } else {
            TabTarget::Current
        },
    )
}

pub(super) fn internal_page(
    ui: &mut egui::Ui,
    page: crate::shell::InternalPage,
    app: &crate::ui::ReviewApp,
    cmds: &mut Vec<Cmd>,
) {
    let mut history = crate::ui::tab_bar::HistoryControls::new(&app.tabs);
    if !matches!(page, crate::shell::InternalPage::PullRequest(n) if app.pulls.number() == Some(n))
    {
        history.page(ui);
    }
    match page {
        crate::shell::InternalPage::RustSource(id) => {
            crate::ui::type_hover::source_page(ui, id, &app.tabs.active().view);
        }
        crate::shell::InternalPage::ShellCommand => cli_install(ui, app, cmds),
        crate::shell::InternalPage::AiModels => crate::ui::ai::models::page(ui),
        crate::shell::InternalPage::Settings => settings_page(ui, &app.preferences, cmds),
        crate::shell::InternalPage::PullRequest(n) => {
            if app.pulls.number() == Some(n) {
                pull_page(ui, &app.pulls, &mut history, cmds);
            } else if app.pulls.loading_list() || app.pulls.writing() {
                if app.pulls.progress_visible() {
                    ui.spinner();
                }
            } else {
                ui.label(format!(
                    "Pull request #{n} is unavailable. Refresh the PRs list."
                ));
            }
        }
        crate::shell::InternalPage::GitHub => {
            if let Some(event) = crate::ui::github::show(ui, &app.github.view) {
                cmds.push(Cmd::Github(event));
            }
        }
    }
    tab_event(history.event, cmds);
}

pub(super) fn preview(ctx: &egui::Context, action: crate::ui::pulls::file_preview::Action) -> Cmd {
    use crate::ui::pulls::file_preview::Action;
    match action {
        Action::Trust(origin) => {
            Cmd::Settings(crate::ui::settings::SettingsEvent::TrustResource(origin))
        }
        Action::Settings => {
            crate::ui::settings::reveal_resources(ctx);
            Cmd::OpenSettings
        }
    }
}

impl crate::ui::ReviewApp {
    pub(super) fn menu_tool_panels(&self) -> Option<bool> {
        (!matches!(
            self.tool_dock.windows,
            crate::ui::tool_dock::DetachedTools::Both { .. }
        ) && (self.internal_page().is_none()
            || self.in_review() && self.pulls.has_review_source()))
        .then_some(self.tool_dock.open)
    }

    pub(super) fn menu_document(&self) -> Option<crate::ui::project_menu::Document> {
        if self.in_review() {
            return self.pulls.menu_document();
        }
        if self.internal_page().is_some() {
            return None;
        }
        let center = &self.session.as_ref()?.center;
        let mut doc = crate::ui::project_menu::Document::capture(
            center,
            self.diff_mode,
            &self.code,
            &self.search,
        )?;
        if self.nav_mode == crate::ui::NavMode::Zen
            && !self.pull_navigation()
            && !self.search.find.is_open()
        {
            let index = match center {
                SourceDocument::Diff { cache, .. } => {
                    cache.active_hunk_index(self.hunk_index, self.hunk_at)
                }
                _ => None,
            };
            doc.compose =
                super::nav::composer_target(center, index, &self.nav, self.draft.as_ref())
                    .is_some();
        }
        Some(doc)
    }

    pub(super) fn menu_shortcuts(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        use crate::ui::project_menu::{Edit, Event, View, take_key};
        use egui::{Key, Modifiers};
        if self.picker.is_some()
            || self.command_panel.is_open()
            || egui::Popup::is_any_open(ctx)
            || self.tool_dock.expanded
            || self.about != crate::ui::AboutState::Closed
        {
            return;
        }
        let document = self.menu_document();
        let preview = document.is_some_and(crate::ui::project_menu::Document::previewing);
        let event = if !preview && take_key(ctx, Modifiers::SHIFT, Key::F3) {
            Event::Previous
        } else if !preview && take_key(ctx, Modifiers::NONE, Key::F3) {
            Event::Next
        } else if ctx.text_edit_focused() {
            return;
        } else if !preview && document.is_some() && take_key(ctx, Modifiers::COMMAND, Key::A) {
            Event::Edit(Edit::SelectAll, None)
        } else if let Some(action) = View::shortcut(ctx)
            && (!self.is_fullscreen()
                || matches!(action, View::Layout(_) | View::Preview | View::Linked))
            && !(preview && action == View::Wrap)
        {
            Event::View(action)
        } else {
            return;
        };
        self.project_event(ctx, event, cmds);
        ctx.request_repaint();
    }
}
