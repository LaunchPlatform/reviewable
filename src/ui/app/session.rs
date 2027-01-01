//! Opening a repository, choosing branches, and loading diffs and files.

use std::path::Path;
use std::sync::mpsc;

use crate::symbols::NameRole;
use crate::ui::CursorInfo;
use crate::ui::IndexWait;
use crate::ui::RepositorySession;
use crate::ui::SourceDocument;
use crate::ui::commits::CommitClick;
use crate::ui::commits::CommitSelection;
use crate::ui::inspection::InspectionSource;

/// Initial number of commits loaded for a branch in the Git sidebar tab.
const INITIAL_COMMITS_LIMIT: usize = 200;

/// Additional commits fetched per incremental scroll or Load more page.
const MORE_COMMITS_PAGE: usize = 250;

fn branch_diff_endpoints(
    root: &Path,
    base_oid: &str,
    head_oid: &str,
    base: &str,
    review: &str,
) -> (Option<String>, Option<String>) {
    if base == review || head_oid.is_empty() {
        return (None, None);
    }
    let merge_base = crate::git::merge_base_commit(root, base_oid, head_oid);
    (Some(head_oid.to_owned()), merge_base)
}

fn resolve_revision(root: &Path, rev: &str) -> Result<String, String> {
    if crate::git::is_empty_tree(rev) {
        return Ok(rev.to_owned());
    }
    crate::git::commit_id(root, rev).ok_or_else(|| format!("Could not resolve revision {rev}."))
}

pub(in crate::ui) enum ReloadCommits {
    No,
    Yes,
}

#[derive(Clone, Copy)]
pub(super) enum AutoOpenDiff {
    IfDiffOrNone,
    Always,
}

#[derive(Clone, Copy)]
pub(super) enum CenterState {
    Diff,
    File,
    Empty,
}

pub(in crate::ui) struct CompareJobRequest {
    pub(super) root: std::path::PathBuf,
    pub(super) compare_kind: crate::git::CompareKind,
    pub(super) requested_base: String,
    pub(super) requested_head: String,
    pub(super) review_branch: String,
    pub(super) base_branch: String,
    pub(super) selection: CommitSelection,
    pub(super) reload_commits: ReloadCommits,
    pub(super) previous_diff_path: Option<String>,
    pub(super) center_state: CenterState,
    pub(super) auto_open: AutoOpenDiff,
}

pub(in crate::ui) struct DiffJobRequest {
    pub(super) root: std::path::PathBuf,
    pub(super) before_oid: String,
    pub(super) after_oid: String,
    pub(super) changes: std::sync::Arc<[crate::git::ChangedFile]>,
    pub(super) path: String,
    pub(super) context: u32,
    pub(super) scroll_to: Option<u32>,
    pub(super) highlight_only: Option<u32>,
    pub(super) name: String,
    pub(super) jump_span: Option<(usize, usize)>,
}

pub(in crate::ui) struct FileJobRequest {
    pub(super) root: std::path::PathBuf,
    pub(super) path: String,
    pub(super) scroll_to: Option<u32>,
    pub(super) highlight_only: Option<u32>,
    pub(super) name: String,
    pub(super) jump_span: Option<(usize, usize)>,
}

pub(in crate::ui) struct RestoreCompareRequest {
    pub(in crate::ui) compare_kind: crate::git::CompareKind,
    pub(in crate::ui) requested_base: String,
    pub(in crate::ui) requested_head: String,
    pub(in crate::ui) review_branch: String,
    pub(in crate::ui) base_branch: String,
    pub(in crate::ui) selection: CommitSelection,
    pub(in crate::ui) reload_commits: ReloadCommits,
}

pub(in crate::ui) enum RestoreTarget {
    None,
    Diff {
        path: String,
        context: u32,
        scroll_to: Option<u32>,
        highlight_only: Option<u32>,
        name: String,
        jump_span: Option<(usize, usize)>,
    },
    File {
        path: String,
        scroll_to: Option<u32>,
        highlight_only: Option<u32>,
        name: String,
        jump_span: Option<(usize, usize)>,
    },
}

pub(in crate::ui) struct RestoreJobRequest {
    pub(in crate::ui) saved_endpoints: Option<crate::shell::DiffEndpoints>,
    pub(in crate::ui) root: std::path::PathBuf,
    pub(in crate::ui) compare: Option<RestoreCompareRequest>,
    pub(in crate::ui) current_before_oid: String,
    pub(in crate::ui) current_after_oid: String,
    pub(in crate::ui) current_changes: std::sync::Arc<[crate::git::ChangedFile]>,
    pub(in crate::ui) target: RestoreTarget,
    pub(in crate::ui) layout: crate::ui::RestoreLayout,
}

pub(in crate::ui) enum ViewJob {
    Compare(Box<CompareJobRequest>),
    #[cfg(test)]
    Diff(DiffJobRequest),
    File(FileJobRequest),
    Restore(Box<RestoreJobRequest>),
}

impl ViewJob {
    pub(super) const fn cancel_ui(&self) -> crate::ui::ViewCancelUi {
        match self {
            Self::Compare(_) => crate::ui::ViewCancelUi::ShowCancel,
            Self::Restore(req) if req.compare.is_some() => crate::ui::ViewCancelUi::ShowCancel,
            Self::Restore(_) | Self::File(_) => crate::ui::ViewCancelUi::AutoSuperseded,
            #[cfg(test)]
            Self::Diff(_) => crate::ui::ViewCancelUi::AutoSuperseded,
        }
    }
}

pub(super) enum ViewLoadOutcome {
    Ready(Box<crate::ui::PreparedView>),
    Error(String),
    Cancelled,
}

pub(in crate::ui) fn path_title(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

fn is_cancelled(cancel: &std::sync::atomic::AtomicBool) -> bool {
    cancel.load(std::sync::atomic::Ordering::Relaxed)
}

fn load_compare_data<F>(
    root: &Path,
    request: RestoreCompareRequest,
    cancel: &std::sync::atomic::AtomicBool,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    report: &mut F,
) -> Result<Option<crate::ui::PreparedCompareData>, String>
where
    F: FnMut(&'static str, f32),
{
    if is_cancelled(cancel) {
        return Ok(None);
    }
    report("Resolving commit ids…", 0.15);
    let head_oid = resolve_revision(root, &request.requested_head)?;
    let base_oid = if request.requested_base == request.requested_head {
        head_oid.clone()
    } else {
        resolve_revision(root, &request.requested_base)?
    };
    let commit_stream = match request.reload_commits {
        ReloadCommits::Yes => {
            let notify = repaint_ctx;
            Some(
                crate::git::CommitStream::open(root, &head_oid, INITIAL_COMMITS_LIMIT, move || {
                    super::jobs::wake_ui(&notify);
                })
                .map_err(|err| err.to_string()),
            )
        }
        ReloadCommits::No => None,
    };
    if is_cancelled(cancel) {
        return Ok(None);
    }
    let stage = match request.compare_kind {
        crate::git::CompareKind::Branches => "Comparing branches…",
        crate::git::CompareKind::Commits => "Comparing commits…",
    };
    report(stage, 0.25);
    let compared = match request.compare_kind {
        crate::git::CompareKind::Branches => crate::git::compare_branches(
            root,
            &base_oid,
            &head_oid,
            &request.requested_base,
            &request.requested_head,
        ),
        crate::git::CompareKind::Commits => crate::git::compare_commits(root, &base_oid, &head_oid),
    }
    .map_err(|err| err.to_string())?;
    if is_cancelled(cancel) {
        return Ok(None);
    }
    let branch_endpoints = (request.compare_kind == crate::git::CompareKind::Branches).then(|| {
        branch_diff_endpoints(
            root,
            &base_oid,
            &head_oid,
            &request.base_branch,
            &request.review_branch,
        )
    });
    if is_cancelled(cancel) {
        return Ok(None);
    }
    let (swift_package, swift_build_description) = swift_open_flags(root, &head_oid, cancel);
    if is_cancelled(cancel) {
        return Ok(None);
    }
    Ok(Some(crate::ui::PreparedCompareData {
        requested_base: request.requested_base,
        requested_head: request.requested_head,
        compare_kind: request.compare_kind,
        review_branch: request.review_branch,
        base_branch: request.base_branch,
        selection: request.selection,
        changes: compared.files.into(),
        three_dot: compared.three_dot,
        compare_note: compared.note,
        head_oid,
        base_oid,
        branch_endpoints,
        commit_stream,
        swift_package,
        swift_build_description,
    }))
}

impl crate::ui::PreparedCompareData {
    /// Diff readers always receive the two pinned trees. Never resolve a moving
    /// branch name or reselect a merge base when restoring a jump.
    fn before_oid(&self) -> &str {
        if self.three_dot {
            self.branch_endpoints
                .as_ref()
                .and_then(|(_, before)| before.as_deref())
                .unwrap_or_default()
        } else {
            &self.base_oid
        }
    }
}

impl DiffJobRequest {
    fn paths(&self) -> crate::git::DiffPaths<'_> {
        self.changes
            .iter()
            .find(|change| change.path == self.path)
            .map_or(
                crate::git::DiffPaths {
                    before: &self.path,
                    current: &self.path,
                },
                crate::git::ChangedFile::diff_paths,
            )
    }

    /// A different review can pair a different old path with the same
    /// display path, even when its merge base has not changed.
    fn matches_target(&self, target: &crate::shell::ReferenceTarget, side: Option<u8>) -> bool {
        let crate::shell::ReferenceSource::Commit(oid) = &target.source else {
            return false;
        };
        match side {
            Some(0) => *oid == self.before_oid && target.source_path == self.paths().before,
            Some(1) => *oid == self.after_oid && target.source_path == self.path,
            _ => false,
        }
    }
}

fn load_diff_view<F>(
    req: DiffJobRequest,
    cancel: &std::sync::atomic::AtomicBool,
    report: &mut F,
) -> Result<Option<crate::ui::LoadedDiffView>, String>
where
    F: FnMut(&'static str, f32),
{
    if is_cancelled(cancel) {
        return Ok(None);
    }
    report("Loading diff…", 0.35);
    let local = if req.context == crate::git::FULL_FILE_CONTEXT {
        crate::git::document::load(
            &req.root,
            &req.before_oid,
            &req.after_oid,
            req.paths(),
            req.changes.iter().find(|file| file.path == req.path),
            crate::git::review::Retention::Persistent,
            cancel,
        )
        .ok()
        .flatten()
    } else {
        None
    };
    if is_cancelled(cancel) {
        return Ok(None);
    }
    let (parsed, fallback) = if let Some(diff) = local {
        (diff, false)
    } else {
        let loaded = crate::git::file_diff_with_context(
            &req.root,
            &req.before_oid,
            &req.after_oid,
            req.paths(),
            crate::git::DiffRange::TwoDot,
            req.context,
        )
        .map_err(|err| err.to_string())?;
        if is_cancelled(cancel) {
            return Ok(None);
        }
        report("Parsing diff…", 0.85);
        (
            crate::diff::parse_unified_cancellable(&loaded.text, cancel),
            loaded.used_binary,
        )
    };
    if is_cancelled(cancel) {
        return Ok(None);
    }
    Ok(Some(crate::ui::LoadedDiffView {
        center: SourceDocument::prepare_diff(
            req.path,
            parsed,
            if fallback {
                crate::ui::DiffOrigin::GitBinary
            } else {
                crate::ui::DiffOrigin::Gitoxide
            },
            cancel,
        ),
        scroll_to: req.scroll_to,
        highlight_only: req.highlight_only,
        name: req.name,
        jump_span: req.jump_span,
    }))
}

fn load_file_view<F>(
    req: FileJobRequest,
    expected_blob: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    report: &mut F,
) -> Result<Option<crate::ui::LoadedFileView>, String>
where
    F: FnMut(&'static str, f32),
{
    if is_cancelled(cancel) {
        return Ok(None);
    }
    report("Reading file…", 0.45);
    let loaded = match crate::worktree::read_worktree_file_cancellable(
        &req.root,
        &req.path,
        expected_blob,
        cancel,
    ) {
        Ok(crate::worktree::ReadFileOutcome::Ready(loaded)) => loaded,
        Ok(crate::worktree::ReadFileOutcome::Cancelled) => return Ok(None),
        Err(err) => return Err(err.to_string()),
    };
    if is_cancelled(cancel) {
        return Ok(None);
    }
    let extent = if loaded.truncated {
        crate::ui::FileExtent::Truncated
    } else {
        crate::ui::FileExtent::Full
    };
    let mut center = SourceDocument::prepare_file(req.path, loaded.lines, extent, cancel);
    if let SourceDocument::File { blob, markdown, .. } = &mut center {
        *blob = Some(loaded.blob);
        *markdown = loaded.markdown;
    }
    Ok(Some(crate::ui::LoadedFileView {
        center,
        scroll_to: req.scroll_to,
        highlight_only: req.highlight_only,
        name: req.name,
        jump_span: req.jump_span,
    }))
}

/// Runs a comparison, diff load, worktree file load, or tab/history restore off the UI thread.
pub(super) fn run_view_job_with_progress<F>(
    job: ViewJob,
    cancel: &std::sync::atomic::AtomicBool,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    mut report: F,
) -> ViewLoadOutcome
where
    F: FnMut(&'static str, f32),
{
    if is_cancelled(cancel) {
        return ViewLoadOutcome::Cancelled;
    }
    match job {
        ViewJob::Compare(req) => run_compare_job(*req, cancel, repaint_ctx, &mut report),
        #[cfg(test)]
        ViewJob::Diff(req) => {
            let root = req.root.clone();
            match load_diff_view(req, cancel, &mut report) {
                Ok(Some(diff)) => {
                    ViewLoadOutcome::Ready(Box::new(crate::ui::PreparedView::Diff { root, diff }))
                }
                Ok(None) => ViewLoadOutcome::Cancelled,
                Err(err) => ViewLoadOutcome::Error(err),
            }
        }
        ViewJob::File(req) => {
            let root = req.root.clone();
            match load_file_view(req, None, cancel, &mut report) {
                Ok(Some(file)) => {
                    ViewLoadOutcome::Ready(Box::new(crate::ui::PreparedView::File { root, file }))
                }
                Ok(None) => ViewLoadOutcome::Cancelled,
                Err(err) => ViewLoadOutcome::Error(err),
            }
        }
        ViewJob::Restore(req) => run_restore_job(*req, cancel, repaint_ctx, &mut report),
    }
}

fn run_compare_job<F>(
    req: CompareJobRequest,
    cancel: &std::sync::atomic::AtomicBool,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    report: &mut F,
) -> ViewLoadOutcome
where
    F: FnMut(&'static str, f32),
{
    let compare_req = RestoreCompareRequest {
        compare_kind: req.compare_kind,
        requested_base: req.requested_base,
        requested_head: req.requested_head,
        review_branch: req.review_branch,
        base_branch: req.base_branch,
        selection: req.selection,
        reload_commits: req.reload_commits,
    };
    let compare = match load_compare_data(&req.root, compare_req, cancel, repaint_ctx, report) {
        Ok(Some(data)) => data,
        Ok(None) => return ViewLoadOutcome::Cancelled,
        Err(err) => return ViewLoadOutcome::Error(err),
    };
    let should_update_center = match req.auto_open {
        AutoOpenDiff::Always => true,
        AutoOpenDiff::IfDiffOrNone => {
            matches!(req.center_state, CenterState::Diff | CenterState::Empty)
        }
    };
    let center = if should_update_center {
        let keep = req
            .previous_diff_path
            .as_ref()
            .filter(|path| compare.changes.iter().any(|file| &file.path == *path))
            .cloned();
        let first = compare.changes.first().map(|file| file.path.clone());
        if let Some(path) = keep.or(first) {
            let diff_req = DiffJobRequest {
                root: req.root.clone(),
                before_oid: compare.before_oid().to_owned(),
                after_oid: compare.head_oid.clone(),
                changes: std::sync::Arc::clone(&compare.changes),
                path,
                context: crate::git::FULL_FILE_CONTEXT,
                scroll_to: None,
                highlight_only: None,
                name: String::new(),
                jump_span: None,
            };
            match load_diff_view(diff_req, cancel, report) {
                Ok(Some(diff)) => crate::ui::CompareCenterResult::Diff(Ok(diff)),
                Ok(None) => return ViewLoadOutcome::Cancelled,
                Err(err) => crate::ui::CompareCenterResult::Diff(Err(err)),
            }
        } else {
            crate::ui::CompareCenterResult::ClearIfDiff
        }
    } else {
        crate::ui::CompareCenterResult::Keep
    };
    if is_cancelled(cancel) {
        return ViewLoadOutcome::Cancelled;
    }
    ViewLoadOutcome::Ready(Box::new(crate::ui::PreparedView::Compare(
        crate::ui::PreparedCompare {
            root: req.root,
            compare,
            center,
        },
    )))
}

fn stale_reference() -> ViewLoadOutcome {
    ViewLoadOutcome::Error(
        "The reference no longer matches this revision. Refresh the reference list.".to_owned(),
    )
}

impl crate::ui::RestoreLayout {
    fn expected_blob(&self, path: &str) -> Result<Option<&str>, ()> {
        let Some(target) = &self.reference else {
            return Ok(None);
        };
        match &target.source {
            crate::shell::ReferenceSource::Worktree(blob) if target.source_path == path => {
                Ok(Some(blob))
            }
            _ => Err(()),
        }
    }

    fn matches_selection(&self, center: &crate::ui::RestoredDocument) -> bool {
        let Some(target) = &self.reference else {
            return true;
        };
        let Some(line_index) = self.line.checked_sub(1) else {
            return false;
        };
        let text = match center {
            crate::ui::RestoredDocument::Diff(crate::ui::LoadedDiffView {
                center: SourceDocument::Diff { parsed, .. },
                ..
            }) => parsed
                .rows
                .iter()
                .find_map(|row| match self.highlight_side {
                    Some(0) if row.left_no == Some(self.line) => row.left_text.as_deref(),
                    Some(1) if row.right_no == Some(self.line) => row.right_text.as_deref(),
                    _ => None,
                }),
            crate::ui::RestoredDocument::File(crate::ui::LoadedFileView {
                center: SourceDocument::File { lines, .. },
                ..
            }) => lines.get(crate::idx(line_index)).map(String::as_str),
            _ => None,
        };
        text.is_some_and(|text| target.matches_text(text))
    }
}

fn run_restore_job<F>(
    req: RestoreJobRequest,
    cancel: &std::sync::atomic::AtomicBool,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    report: &mut F,
) -> ViewLoadOutcome
where
    F: FnMut(&'static str, f32),
{
    let compare = if let Some(compare_req) = req.compare {
        match load_compare_data(&req.root, compare_req, cancel, repaint_ctx, report) {
            Ok(Some(data)) => Some(data),
            Ok(None) => return ViewLoadOutcome::Cancelled,
            Err(err) => return ViewLoadOutcome::Error(err),
        }
    } else {
        None
    };
    let (before_oid, after_oid) = match &compare {
        Some(data) => (data.before_oid().to_owned(), data.head_oid.clone()),
        None => (req.current_before_oid, req.current_after_oid),
    };
    if let Some(saved) = req.saved_endpoints
        && (saved.before_oid != before_oid || saved.after_oid != after_oid)
    {
        return ViewLoadOutcome::Error(
            "The saved comparison changed. Reopen the diff to view the new revisions.".to_owned(),
        );
    }
    let center = match req.target {
        RestoreTarget::None => crate::ui::RestoredDocument::None,
        RestoreTarget::Diff {
            path,
            context,
            scroll_to,
            highlight_only,
            name,
            jump_span,
        } => {
            let diff_req = DiffJobRequest {
                root: req.root.clone(),
                before_oid,
                after_oid,
                changes: compare.as_ref().map_or(req.current_changes, |data| {
                    std::sync::Arc::clone(&data.changes)
                }),
                path,
                context,
                scroll_to,
                highlight_only,
                name,
                jump_span,
            };
            if let Some(target) = &req.layout.reference
                && !diff_req.matches_target(target, req.layout.highlight_side)
            {
                return stale_reference();
            }
            match load_diff_view(diff_req, cancel, report) {
                Ok(Some(diff)) => crate::ui::RestoredDocument::Diff(diff),
                Ok(None) => return ViewLoadOutcome::Cancelled,
                Err(err) => return ViewLoadOutcome::Error(err),
            }
        }
        RestoreTarget::File {
            path,
            scroll_to,
            highlight_only,
            name,
            jump_span,
        } => {
            let file_req = FileJobRequest {
                root: req.root.clone(),
                path,
                scroll_to,
                highlight_only,
                name,
                jump_span,
            };
            let Ok(blob) = req.layout.expected_blob(&file_req.path) else {
                return stale_reference();
            };
            match load_file_view(file_req, blob, cancel, report) {
                Ok(Some(file)) => crate::ui::RestoredDocument::File(file),
                Ok(None) => return ViewLoadOutcome::Cancelled,
                Err(err) => return ViewLoadOutcome::Error(err),
            }
        }
    };
    if is_cancelled(cancel) {
        return ViewLoadOutcome::Cancelled;
    }
    if !req.layout.matches_selection(&center) {
        return stale_reference();
    }
    ViewLoadOutcome::Ready(Box::new(crate::ui::PreparedView::Restore(
        crate::ui::PreparedRestore {
            root: req.root,
            compare,
            center,
            layout: req.layout,
        },
    )))
}

/// Path open in the center pane, if any.
pub(in crate::ui) fn selected_path(session: &RepositorySession) -> Option<&str> {
    match &session.center {
        SourceDocument::Diff { path, .. } | SourceDocument::File { path, .. } => {
            Some(path.as_str())
        }
        SourceDocument::None => None,
    }
}

#[derive(Clone, Copy)]
pub(super) enum IndexStatus {
    Ready,
    Pending,
}

pub(super) fn empty_cursor(name: &str, file: &str, status: IndexStatus) -> CursorInfo {
    CursorInfo {
        query: name.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: file.to_owned(),
        pending_index: matches!(status, IndexStatus::Pending),
    }
}

pub(super) enum LoadRepoOutcome {
    Ready(Box<crate::ui::PreparedRepo>),
    Error(String),
    Cancelled,
}

pub(super) fn swift_open_flags(
    root: &Path,
    review: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> (
    crate::ui::trust::SwiftPackage,
    crate::ui::trust::SwiftBuildDescription,
) {
    use crate::sourcekit::SwiftBuild;
    use crate::ui::trust::{SwiftBuildDescription, SwiftPackage};
    let checkout = crate::sourcekit::checkout_build(root, cancel);
    if checkout == SwiftBuild::Package {
        return (SwiftPackage::Present, SwiftBuildDescription::Present);
    }
    let revision = crate::sourcekit::revision_build(root, review, cancel);
    let package = if revision == SwiftBuild::Package {
        SwiftPackage::Present
    } else {
        SwiftPackage::Absent
    };
    let build = if checkout == SwiftBuild::Other {
        SwiftBuildDescription::Present
    } else if revision != SwiftBuild::Absent {
        SwiftBuildDescription::ReviewOnly
    } else {
        SwiftBuildDescription::Absent
    };
    (package, build)
}

fn load_initial_diff(
    root: &Path,
    before: &str,
    review: &str,
    first: &crate::git::ChangedFile,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<SourceDocument, String> {
    if let Ok(Some(parsed)) = crate::git::document::load(
        root,
        before,
        review,
        first.diff_paths(),
        Some(first),
        crate::git::review::Retention::Persistent,
        cancel,
    ) {
        return Ok(SourceDocument::prepare_diff(
            first.path.clone(),
            parsed,
            crate::ui::DiffOrigin::Gitoxide,
            cancel,
        ));
    }
    crate::git::file_diff_with_context(
        root,
        before,
        review,
        first.diff_paths(),
        crate::git::DiffRange::TwoDot,
        crate::git::FULL_FILE_CONTEXT,
    )
    .map(|loaded| {
        SourceDocument::prepare_diff(
            first.path.clone(),
            crate::diff::parse_unified_cancellable(&loaded.text, cancel),
            if loaded.used_binary {
                crate::ui::DiffOrigin::GitBinary
            } else {
                crate::ui::DiffOrigin::Gitoxide
            },
            cancel,
        )
    })
    .map_err(|err| err.to_string())
}

/// Loads repository metadata, initial comparison, first page of commits, trust state,
/// and the first changed file's diff while reporting stage progress and checking `cancel`.
pub(super) fn load_repo_bundle_with_progress<F>(
    path: &Path,
    kind: crate::ui::OpenKind,
    cancel: &std::sync::atomic::AtomicBool,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    mut report: F,
) -> LoadRepoOutcome
where
    F: FnMut(&'static str, f32),
{
    let is_cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    if kind == crate::ui::OpenKind::DroppedFolder {
        report("Checking folder…", 0.08);
        if let Err(err) = crate::ui::drop_overlay::validate_dropped_folder(path) {
            return LoadRepoOutcome::Error(err);
        }
    }
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    report("Scanning repository…", 0.20);
    let repo = match crate::git::open_repo(path) {
        Ok(repo) => repo,
        Err(err) => return LoadRepoOutcome::Error(err.to_string()),
    };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let root = repo.root.clone();
    let base = repo.default_branch.clone();
    let review = repo.review_branch.clone();
    let head_oid = crate::git::commit_id(&root, &review).unwrap_or_default();
    let base_oid = if base == review {
        head_oid.clone()
    } else {
        crate::git::commit_id(&root, &base).unwrap_or_default()
    };
    report("Comparing branches…", 0.45);
    let (changes, three_dot, compare_note, compare_error) =
        match crate::git::compare_branches(&root, &base_oid, &head_oid, &base, &review) {
            Ok(compared) => (compared.files, compared.three_dot, compared.note, None),
            Err(err) => (Vec::new(), false, String::new(), Some(err.to_string())),
        };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    report("Loading commit history…", 0.70);
    let history = match crate::git::CommitStream::open_blocking(
        &root,
        &head_oid,
        INITIAL_COMMITS_LIMIT,
        cancel,
        move || {
            super::jobs::wake_ui(&repaint_ctx);
        },
    ) {
        Ok(Some((page, stream))) => crate::ui::CommitHistory::from_page(page, stream),
        Ok(None) => return LoadRepoOutcome::Cancelled,
        Err(_) => crate::ui::CommitHistory::default(),
    };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let (branch_head_oid, branch_merge_base_oid) =
        branch_diff_endpoints(&root, &base_oid, &head_oid, &base, &review);
    let trust = crate::analysis::load_trust(&root);
    let (swift_package, swift_build_description) = swift_open_flags(&root, &head_oid, cancel);
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let initial_diff = changes.first().map(|first| {
        report("Loading initial diff…", 0.90);
        let before = if three_dot {
            branch_merge_base_oid
                .as_deref()
                .ok_or_else(|| "Missing merge base for the initial diff.".to_owned())?
        } else {
            &base_oid
        };
        load_initial_diff(&root, before, &head_oid, first, cancel)
    });
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let catalog = super::command_panel::catalog(&repo.tree, cancel);
    LoadRepoOutcome::Ready(Box::new(crate::ui::PreparedRepo {
        catalog,
        repo,
        changes: changes.into(),
        three_dot,
        compare_note,
        compare_error,
        history,
        head_oid,
        base_oid,
        branch_head_oid,
        branch_merge_base_oid,
        trust,
        swift_package,
        swift_build_description,
        initial_diff,
    }))
}

#[cfg(test)]
pub(super) fn load_repo_bundle(
    path: &Path,
    kind: crate::ui::OpenKind,
) -> Result<crate::ui::PreparedRepo, String> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let repaint_ctx = std::sync::Arc::new(std::sync::OnceLock::new());
    match load_repo_bundle_with_progress(path, kind, &cancel, repaint_ctx, |_, _| {}) {
        LoadRepoOutcome::Ready(prepared) => Ok(*prepared),
        LoadRepoOutcome::Error(err) => Err(err),
        LoadRepoOutcome::Cancelled => Err("Repository load cancelled.".to_owned()),
    }
}

fn build_session(
    prepared: crate::ui::PreparedRepo,
) -> (RepositorySession, Option<String>, Option<String>) {
    let crate::ui::PreparedRepo {
        catalog,
        repo,
        changes,
        three_dot,
        compare_note,
        compare_error,
        history,
        head_oid,
        base_oid,
        branch_head_oid,
        branch_merge_base_oid,
        trust,
        swift_package,
        swift_build_description,
        initial_diff,
    } = prepared;
    let review = repo.review_branch;
    let base = repo.default_branch.clone();
    let mut diff_error = None;
    let mut center = SourceDocument::None;
    let mut split_file = None;
    if let Some(loaded) = initial_diff {
        match loaded {
            Ok(diff) => {
                if let SourceDocument::Diff { path, .. } = &diff {
                    split_file = Some(path.clone());
                }
                center = diff;
            }
            Err(err) => diff_error = Some(err),
        }
    }
    let mut branch_stats = std::collections::HashMap::new();
    branch_stats.insert(
        base.clone(),
        crate::git::FileStat::Lines {
            added: 0,
            removed: 0,
        },
    );
    if compare_error.is_none() {
        branch_stats.insert(review.clone(), crate::git::sum_file_stats(&changes));
    }
    let session = RepositorySession {
        root: repo.root,
        branches: repo.branches,
        remote_tips: repo.remote_tips,
        branch_stats,
        checked_out_branch: repo.checked_out_branch,
        default_branch: repo.default_branch,
        review_branch: review.clone(),
        base_branch: base.clone(),
        requested_head: review,
        requested_base: base,
        head_oid,
        base_oid,
        branch_head_oid,
        branch_merge_base_oid,
        three_dot,
        compare_note,
        catalog,
        changes,
        history,
        tree: repo.tree,
        tree_truncated: repo.tree_truncated,
        index: std::sync::Arc::default(),
        syntax_index: None,
        before_index: None,
        suspended_revision: None,
        index_ready: false,
        trust,
        swift_package,
        swift_build_description,
        center,
        inspections: crate::ui::inspection::InspectionPanes::default(),
        highlights: None,
        scope_cache: None,
        highlight_line: None,
        highlight_side: None,
        scroll_line: None,
        scroll_row: None,
        scroll_policy: crate::ui::ScrollPolicy::IfOffscreen,
        scroll_motion: crate::ui::ScrollMotion::Ease,
        scroll_name: String::new(),
        land_name: String::new(),
    };
    (session, split_file, compare_error.or(diff_error))
}

impl crate::ui::ReviewApp {
    #[cfg(test)]
    pub(super) fn open_input_sync(&mut self) {
        let text = self.path_input.trim().to_owned();
        if text.is_empty() {
            self.error = Some("Enter a path to a repository.".to_owned());
            return;
        }
        match load_repo_bundle(Path::new(&text), crate::ui::OpenKind::AnyPath) {
            Ok(prepared) => self.install_prepared(prepared),
            Err(err) => self.error = Some(err),
        }
    }

    pub(super) fn open_input(&mut self) {
        let text = self.path_input.trim().to_owned();
        if text.is_empty() {
            self.error = Some("Enter a path to a repository.".to_owned());
            return;
        }
        self.start_open_repo(std::path::PathBuf::from(text), crate::ui::OpenKind::AnyPath);
    }

    fn start_indexer(&mut self, root: &Path) -> Option<String> {
        self.cancel_index();
        let sources = self.session.as_ref()?.sources();
        let generation = self.index_generation;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let index_root = root.to_path_buf();
        let notify = std::sync::Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-index".to_owned())
            .spawn(move || {
                use crate::symbols::IndexOutcome;
                use crate::ui::IndexUpdate;
                let send = |update| {
                    let _ = tx.send(update);
                    super::jobs::wake_ui(&notify);
                };
                let progress = |value| send(IndexUpdate::Progress(value));
                let mut batch = crate::symbols::IndexBatch::new(&index_root, &worker_cancel);
                let result = match batch.build(sources.current.as_deref(), progress) {
                    Ok(IndexOutcome::Ready(index)) => {
                        let update = if let Some(before) = sources.before {
                            send(IndexUpdate::Current(index));
                            match batch.build(Some(&before), progress) {
                                Ok(IndexOutcome::Ready(old)) => IndexUpdate::Before(old),
                                Ok(IndexOutcome::Cancelled) => IndexUpdate::Cancelled,
                                Err(message) => IndexUpdate::Failed(message),
                            }
                        } else {
                            IndexUpdate::Done(index)
                        };
                        batch.finish();
                        update
                    }
                    Ok(IndexOutcome::Cancelled) => IndexUpdate::Cancelled,
                    Err(message) => IndexUpdate::Failed(message),
                };
                send(result);
            }) {
            Ok(_) => {
                self.index_wait = Some(IndexWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: "Scanning files…".to_owned(),
                    fraction: None,
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
                None
            }
            Err(err) => {
                self.index_wait = None;
                Some(format!("Could not start the indexer: {err}"))
            }
        }
    }

    pub(super) fn install_prepared(&mut self, prepared: crate::ui::PreparedRepo) {
        self.cancel_index();
        self.cancel_analysis();
        self.cancel_document_jobs();
        self.cancel_project_search();
        self.cancel_view_load();
        let (mut session, split_file, load_error) = build_session(prepared);
        let root = session.root.clone();
        if let Some(choice) = self.trust_restrictions.get(&root) {
            session.trust = *choice;
        }
        self.preferences.remember_project(&root);
        self.path_input = root.display().to_string();
        self.close_picker();
        let same_root = self
            .session
            .as_ref()
            .is_some_and(|existing| existing.root == root);
        if !same_root {
            self.git_status = None;
            self.local_inline_drafts = super::LocalInlineDrafts::default();
            self.pins.clear();
            self.open_deletion = None;
            self.deletion_popup = None;
            self.project_search.clear_results();
        }
        self.hover = None;
        self.edge_cursor = None;
        self.before_edge = None;
        self.pulls.reset_project();
        self.session = Some(session);
        let index_error = self.start_indexer(&root);
        if same_root && !self.project_search.query.is_empty() {
            self.start_project_search();
        }
        self.tabs = crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank());
        self.selections = vec![None];
        self.gutter = None;
        self.occurrence = None;
        self.hunk_at = 0;
        self.hunk_index = None;
        self.jump = None;
        self.jump_span = None;
        self.draft = None;
        self.inline_draft_flags.draft_scroll = false;
        self.inline_draft_flags.draft_focus = false;
        self.nav = crate::ui::nav::NavState::new();
        self.nav.sync_diff_layout(self.diff_mode);
        self.nav_notice = None;
        self.error = load_error.or(index_error);
        if let Some(path) = split_file {
            self.note_split_file(&path);
            self.start_highlight();
        }
        self.start_branch_stats();
        self.sync_minimap();
        self.sync_tab();
    }

    fn active_or_pending_selection(&self) -> Option<CommitSelection> {
        if let Some(pending) = self
            .view_wait
            .as_ref()
            .and_then(|wait| wait.pending_selection.as_ref())
        {
            return Some(pending.clone());
        }
        self.session
            .as_ref()
            .map(|session| session.history.selection.clone())
    }

    pub(super) fn select_branch(&mut self, branch: String) {
        let Some((
            root,
            default_branch,
            review_branch,
            base_branch,
            previous,
            center_state,
            selection_active,
        )) = self.session.as_ref().map(|session| {
            let previous = match &session.center {
                SourceDocument::Diff { path, .. } => Some(path.clone()),
                _ => None,
            };
            let center_state = match &session.center {
                SourceDocument::Diff { .. } => CenterState::Diff,
                SourceDocument::File { .. } => CenterState::File,
                SourceDocument::None => CenterState::Empty,
            };
            (
                session.root.clone(),
                session.default_branch.clone(),
                session.review_branch.clone(),
                session.base_branch.clone(),
                previous,
                center_state,
                session.history.selection.is_active(),
            )
        })
        else {
            return;
        };
        let same_as_settled =
            review_branch == branch && base_branch == default_branch && !selection_active;
        if same_as_settled {
            if self.view_wait.is_some() {
                self.cancel_view_load();
            }
            return;
        }
        let reload_commits = if review_branch == branch {
            ReloadCommits::No
        } else {
            ReloadCommits::Yes
        };
        let title = format!("Switching to {branch}");
        let job = ViewJob::Compare(Box::new(CompareJobRequest {
            root,
            compare_kind: crate::git::CompareKind::Branches,
            requested_base: default_branch.clone(),
            requested_head: branch.clone(),
            review_branch: branch,
            base_branch: default_branch,
            selection: CommitSelection::None,
            reload_commits,
            previous_diff_path: previous,
            center_state,
            auto_open: AutoOpenDiff::Always,
        }));
        self.start_view_load(
            title,
            super::jobs::ViewLoadMode::Direct,
            Some(CommitSelection::None),
            job,
        );
    }

    pub(super) fn click_commit(&mut self, oid: &str, click: CommitClick) {
        let Some(current_selection) = self.active_or_pending_selection() else {
            return;
        };
        let Some(next) = self.session.as_ref().map(|session| {
            current_selection.select(
                oid,
                click,
                &session.history.commits,
                Some(&session.history.index_by_oid),
            )
        }) else {
            return;
        };
        self.start_commit_selection_compare(next, AutoOpenDiff::Always);
    }

    pub(super) fn select_commit_range(&mut self, anchor_oid: &str, target_oid: &str) {
        let Some(next) = self.session.as_ref().map(|session| {
            let seeded = CommitSelection::One {
                oid: anchor_oid.to_owned(),
            };
            seeded.select(
                target_oid,
                CommitClick::RangeCompare,
                &session.history.commits,
                Some(&session.history.index_by_oid),
            )
        }) else {
            return;
        };
        self.start_commit_selection_compare(next, AutoOpenDiff::Always);
    }

    pub(super) fn swap_commit_selection(&mut self) {
        let Some(current_selection) = self.active_or_pending_selection() else {
            return;
        };
        let next = current_selection.swap();
        self.start_commit_selection_compare(next, AutoOpenDiff::Always);
    }

    pub(super) fn clear_commit_selection(&mut self) {
        let active = self
            .active_or_pending_selection()
            .is_some_and(|selection| selection.is_active());
        if !active {
            return;
        }
        self.start_commit_selection_compare(CommitSelection::None, AutoOpenDiff::IfDiffOrNone);
    }

    fn start_commit_selection_compare(&mut self, next: CommitSelection, auto_open: AutoOpenDiff) {
        let Some((
            root,
            review_branch,
            base_branch,
            compare_kind,
            requested_base,
            requested_head,
            previous,
            center_state,
        )) = self.session.as_ref().map(|session| {
            let previous = match &session.center {
                SourceDocument::Diff { path, .. } => Some(path.clone()),
                _ => None,
            };
            let center_state = match &session.center {
                SourceDocument::Diff { .. } => CenterState::Diff,
                SourceDocument::File { .. } => CenterState::File,
                SourceDocument::None => CenterState::Empty,
            };
            let (compare_kind, requested_base, requested_head) = match next.diff_pair(
                &session.history.commits,
                Some(&session.history.index_by_oid),
            ) {
                Some((base_oid, head_oid)) => (
                    crate::git::CompareKind::Commits,
                    base_oid.to_owned(),
                    head_oid.to_owned(),
                ),
                None => (
                    crate::git::CompareKind::Branches,
                    session.base_branch.clone(),
                    session.review_branch.clone(),
                ),
            };
            (
                session.root.clone(),
                session.review_branch.clone(),
                session.base_branch.clone(),
                compare_kind,
                requested_base,
                requested_head,
                previous,
                center_state,
            )
        })
        else {
            return;
        };
        let title = match &next {
            CommitSelection::None => format!("Comparing {review_branch} vs {base_branch}"),
            CommitSelection::One { oid } => {
                format!("Comparing commit {}", crate::git::short_oid(oid))
            }
            CommitSelection::Pair {
                base_oid, head_oid, ..
            } => format!(
                "Comparing {}..{}",
                crate::git::short_oid(base_oid),
                crate::git::short_oid(head_oid)
            ),
        };
        let job = ViewJob::Compare(Box::new(CompareJobRequest {
            root,
            compare_kind,
            requested_base,
            requested_head,
            review_branch,
            base_branch,
            selection: next.clone(),
            reload_commits: ReloadCommits::No,
            previous_diff_path: previous,
            center_state,
            auto_open,
        }));
        self.start_view_load(title, super::jobs::ViewLoadMode::Direct, Some(next), job);
    }

    pub(super) fn load_more_commits(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.history.tail != crate::ui::commits::HistoryTail::HasMore {
            return;
        }
        let sent = session
            .history
            .stream
            .as_ref()
            .is_some_and(|stream| stream.request_more(MORE_COMMITS_PAGE));
        if sent {
            session.history.tail = crate::ui::commits::HistoryTail::Loading;
        } else {
            session.history.tail = crate::ui::commits::HistoryTail::Complete;
            session.history.stream = None;
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn reload_commits(&mut self) {
        let (root, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (session.root.clone(), session.review_branch.clone())
        };
        let notify = std::sync::Arc::clone(&self.repaint_ctx);
        match crate::git::CommitStream::open(&root, &review, INITIAL_COMMITS_LIMIT, move || {
            super::jobs::wake_ui(&notify);
        }) {
            Ok(stream) => {
                if let Some(session) = &mut self.session {
                    let selection = std::mem::take(&mut session.history.selection);
                    session.history = crate::ui::CommitHistory::loading(stream, selection);
                }
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    let selection = std::mem::take(&mut session.history.selection);
                    session.history = crate::ui::CommitHistory {
                        selection,
                        ..crate::ui::CommitHistory::default()
                    };
                }
            }
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn show_diff(&mut self, path: &str) {
        self.open_diff(path, None, "", crate::git::FULL_FILE_CONTEXT);
    }

    #[cfg(test)]
    pub(in crate::ui) fn show_diff_at(&mut self, path: &str, line: u32, name: &str, context: u32) {
        self.open_diff(path, Some(line), name, context);
    }

    #[cfg(test)]
    pub(super) fn open_diff(
        &mut self,
        path: &str,
        scroll_to: Option<u32>,
        name: &str,
        context: u32,
    ) {
        let Some(session) = &self.session else {
            return;
        };
        let title = format!("Loading {}", path_title(path));
        let job = ViewJob::Diff(DiffJobRequest {
            root: session.root.clone(),
            before_oid: session.before_oid().unwrap_or_default().to_owned(),
            after_oid: session.head_oid.clone(),
            changes: std::sync::Arc::clone(&session.changes),
            path: path.to_owned(),
            context,
            scroll_to,
            highlight_only: None,
            name: name.to_owned(),
            jump_span: None,
        });
        self.start_view_load(title, super::jobs::ViewLoadMode::Direct, None, job);
    }

    pub(super) fn note_split_file(&mut self, path: &str) {
        if self.split_path != path {
            path.clone_into(&mut self.split_path);
            if !self.restoring {
                self.code.divider_drag = false;
                self.code.split_dividers.clear();
                self.code.split_track = None;
            }
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn show_file(&mut self, rel: &str, scroll_to: Option<u32>, name: &str) {
        self.show_file_with_span(rel, scroll_to, name, None);
    }

    pub(in crate::ui) fn show_file_with_span(
        &mut self,
        rel: &str,
        scroll_to: Option<u32>,
        name: &str,
        jump_span: Option<(usize, usize)>,
    ) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        let title = format!("Loading {}", path_title(rel));
        let job = ViewJob::File(FileJobRequest {
            root,
            path: rel.to_owned(),
            scroll_to,
            highlight_only: None,
            name: name.to_owned(),
            jump_span,
        });
        self.start_view_load(title, super::jobs::ViewLoadMode::Direct, None, job);
    }

    fn clear_open_diff(&mut self) {
        let cleared = self.session.as_mut().is_some_and(|session| {
            if !matches!(session.center, SourceDocument::Diff { .. }) {
                return false;
            }
            session.center = SourceDocument::None;
            session.highlights = None;
            true
        });
        if !cleared {
            return;
        }
        self.cancel_document_jobs();
    }

    pub(super) fn install_prepared_view(&mut self, prepared: crate::ui::PreparedView) {
        let target_root = match &prepared {
            crate::ui::PreparedView::Compare(item) => &item.root,
            #[cfg(test)]
            crate::ui::PreparedView::Diff { root, .. } => root,
            crate::ui::PreparedView::File { root, .. } => root,
            crate::ui::PreparedView::Restore(item) => &item.root,
        };
        if self
            .session
            .as_ref()
            .is_none_or(|session| &session.root != target_root)
        {
            self.pending_tabs_rollback = None;
            self.nav.clear_list_cursors();
            return;
        }
        let previous = self.session.as_ref().map(RepositorySession::sources);
        if let Some(session) = &mut self.session {
            session.suspended_revision = None;
        }
        match prepared {
            crate::ui::PreparedView::Compare(prepared) => {
                self.pending_tabs_rollback = None;
                let stream_error = self.apply_compare_data(prepared.compare);
                let mut diff_error = None;
                match prepared.center {
                    crate::ui::CompareCenterResult::Keep => {}
                    crate::ui::CompareCenterResult::ClearIfDiff => self.clear_open_diff(),
                    crate::ui::CompareCenterResult::Diff(Ok(diff)) => {
                        self.apply_loaded_diff(diff);
                    }
                    crate::ui::CompareCenterResult::Diff(Err(err)) => {
                        self.clear_open_diff();
                        diff_error = Some(err);
                    }
                }
                self.error = stream_error.or(diff_error);
                self.sync_tab();
            }
            #[cfg(test)]
            crate::ui::PreparedView::Diff { diff, .. } => {
                self.pending_tabs_rollback = None;
                self.error = None;
                self.apply_loaded_diff(diff);
                self.sync_tab();
            }
            crate::ui::PreparedView::File { file, .. } => {
                self.pending_tabs_rollback = None;
                self.error = None;
                self.apply_loaded_file(file);
                self.sync_tab();
            }
            crate::ui::PreparedView::Restore(prepared) => {
                self.pending_tabs_rollback = None;
                self.restoring = true;
                self.tab_sync = None;
                self.apply_restore_layout(&prepared.layout);
                let stream_error = prepared
                    .compare
                    .and_then(|compare| self.apply_compare_data(compare));
                match prepared.center {
                    crate::ui::RestoredDocument::None => {
                        if let Some(session) = &mut self.session {
                            session.center = SourceDocument::None;
                            session.highlight_line = None;
                            session.highlight_side = None;
                            session.scroll_line = None;
                            session.scroll_row = None;
                            session.land_name.clear();
                            session.scroll_name.clear();
                            session.highlights = None;
                        }
                        self.cancel_document_jobs();
                        self.jump = None;
                        self.jump_span = None;
                    }
                    crate::ui::RestoredDocument::Diff(diff) => {
                        self.apply_loaded_diff(diff);
                        if let Some(session) = &mut self.session {
                            session.highlight_side = prepared.layout.highlight_side;
                        }
                    }
                    crate::ui::RestoredDocument::File(file) => self.apply_loaded_file(file),
                }
                self.code.selection = prepared.layout.selection;
                self.code.focused = prepared.layout.selection.is_some();
                if let Some(session) = &self.session {
                    self.code.view_key = crate::ui::text_view::view_key(session, self.diff_mode);
                }
                self.error = stream_error;
                self.restoring = false;
            }
        }
        self.sync_loaded_nav_level();
        self.refresh_sources(previous.as_ref());
    }

    fn refresh_sources(&mut self, previous: Option<&super::revision::IndexRevisions>) {
        if previous
            != self
                .session
                .as_ref()
                .map(RepositorySession::sources)
                .as_ref()
            || self.session.as_ref().is_some_and(|s| {
                if s.index_ready {
                    s.worktree_changed(&s.index)
                } else {
                    self.index_wait.is_none() && matches!(s.center, SourceDocument::File { .. })
                }
            })
        {
            self.restart_index();
        }
    }

    pub(in crate::ui) fn restart_index(&mut self) {
        self.clear_revision_index();
        if let Some(session) = &self.session {
            let root = session.root.clone();
            if let Some(error) = self.start_indexer(&root) {
                self.error = Some(error);
            }
        }
    }

    pub(in crate::ui) fn clear_revision_index(&mut self) {
        if let Some(session) = &mut self.session {
            session.index = std::sync::Arc::default();
            session.syntax_index = None;
            session.index_ready = false;
            session.before_index = None;
            session.inspections = crate::ui::inspection::InspectionPanes::default();
            self.hover = None;
            self.occurrence = None;
            self.edge_cursor = None;
            self.before_edge = None;
            self.tab_sync = None;
            self.cancel_analysis();
        }
    }

    fn apply_compare_data(&mut self, data: crate::ui::PreparedCompareData) -> Option<String> {
        let session = self.session.as_mut()?;
        let stream_error = Self::apply_compare_data_in(session, data);
        let review_branch = session.review_branch.clone();
        self.nav.settle_branch_preview(&review_branch);
        let loaded_commit =
            self.session
                .as_ref()
                .and_then(|session| match &session.history.selection {
                    crate::ui::commits::CommitSelection::None => None,
                    crate::ui::commits::CommitSelection::One { oid } => Some(oid.clone()),
                    crate::ui::commits::CommitSelection::Pair { head_oid, .. } => {
                        Some(head_oid.clone())
                    }
                });
        self.nav.settle_commit_preview(loaded_commit.as_deref());
        if let Some(path) = self.session.as_ref().and_then(selected_path) {
            self.nav.settle_file_preview(path);
        }
        stream_error
    }

    fn apply_compare_data_in(
        session: &mut crate::ui::RepositorySession,
        data: crate::ui::PreparedCompareData,
    ) -> Option<String> {
        session.requested_base = data.requested_base;
        session.requested_head = data.requested_head;
        session.changes = data.changes;
        session.three_dot = data.three_dot;
        session.compare_note = data.compare_note;
        session.head_oid = data.head_oid;
        session.base_oid = data.base_oid;
        session.swift_package = data.swift_package;
        session.swift_build_description = data.swift_build_description;
        if data.compare_kind == crate::git::CompareKind::Branches {
            session.review_branch = data.review_branch;
            session.base_branch = data.base_branch;
            if let Some((br, mb)) = data.branch_endpoints {
                session.branch_head_oid = br;
                session.branch_merge_base_oid = mb;
            }
            if session.requested_base == session.base_branch {
                session.branch_stats.insert(
                    session.requested_head.clone(),
                    crate::git::sum_file_stats(&session.changes),
                );
            }
        }
        session.history.selection = data.selection;
        let mut stream_error = None;
        if let Some(stream_result) = data.commit_stream {
            let selection = std::mem::take(&mut session.history.selection);
            match stream_result {
                Ok(stream) => {
                    session.history = crate::ui::CommitHistory::loading(stream, selection);
                }
                Err(err) => {
                    stream_error = Some(err);
                    session.history = crate::ui::CommitHistory {
                        selection,
                        ..crate::ui::CommitHistory::default()
                    };
                }
            }
        }
        stream_error
    }

    fn apply_loaded_diff(&mut self, diff: crate::ui::LoadedDiffView) {
        let SourceDocument::Diff { path, .. } = &diff.center else {
            return;
        };
        let path = path.clone();
        self.note_split_file(&path);
        if let Some(session) = &mut self.session {
            session.center = diff.center;
            session.highlight_line = diff.scroll_to.or(diff.highlight_only);
            session.highlight_side = None;
            session.scroll_line = diff.scroll_to;
            session.scroll_row = None;
            let landed = if diff.scroll_to.is_some() || diff.highlight_only.is_some() {
                diff.name
            } else {
                String::new()
            };
            session.land_name.clone_from(&landed);
            session.scroll_name = if diff.scroll_to.is_some() {
                landed
            } else {
                String::new()
            };
        }
        self.jump = None;
        self.nav_line_pulse = None;
        self.line_border_fade = None;
        self.jump_span = diff.jump_span;
        if diff.scroll_to.is_some() && !self.restoring {
            self.nav.sync_diff_layout_for_side(self.diff_mode, None);
        }
        if diff.scroll_to.is_none() && !self.restoring {
            self.hunk_at = 0;
            self.hunk_index = None;
        }
        self.start_highlight();
        self.sync_minimap();
        self.nav.settle_file_preview(&path);
    }

    fn apply_loaded_file(&mut self, file: crate::ui::LoadedFileView) {
        let SourceDocument::File { path, .. } = &file.center else {
            return;
        };
        let path = path.clone();
        self.note_split_file(&path);
        if let Some(session) = &mut self.session {
            session.center = file.center;
            session.highlight_line = file.scroll_to.or(file.highlight_only);
            session.highlight_side = None;
            session.scroll_line = file.scroll_to;
            session.scroll_row = None;
            let landed = if file.scroll_to.is_some() || file.highlight_only.is_some() {
                file.name
            } else {
                String::new()
            };
            session.land_name.clone_from(&landed);
            session.scroll_name = if file.scroll_to.is_some() {
                landed
            } else {
                String::new()
            };
        }
        self.jump = None;
        self.nav_line_pulse = None;
        self.line_border_fade = None;
        self.jump_span = file.jump_span;
        if file.scroll_to.is_none() && !self.restoring {
            self.hunk_index = None;
        }
        self.start_highlight();
        self.sync_minimap();
        self.nav.settle_file_preview(&path);
    }

    pub(super) fn cursor_from(
        &self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        pane: Option<InspectionSource>,
    ) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, file, IndexStatus::Ready);
        };
        let pane = pane.unwrap_or(InspectionSource::After);
        let Some(index) = session.index_for(pane) else {
            return empty_cursor(name, file, IndexStatus::Pending);
        };
        let file = session.source_path(pane, file);
        CursorInfo::resolve(index, name, file, line, column, role)
    }

    pub(super) fn cursor_pinned(
        &self,
        name: &str,
        path: &str,
        line: u32,
        pane: Option<InspectionSource>,
    ) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, path, IndexStatus::Ready);
        };
        let side = pane.unwrap_or(InspectionSource::After);
        let Some(index) = session.index_for(side) else {
            return empty_cursor(name, path, IndexStatus::Pending);
        };
        let display_path = path;
        let path = session.source_path(side, display_path);
        let Some(resolved) = index.pin(name, path, line) else {
            return self.cursor_from(name, display_path, Some(line), None, NameRole::Value, pane);
        };
        let enclosing = index.enclosing_function(path, line).cloned();
        CursorInfo {
            query: name.to_owned(),
            best: Some(resolved.best.clone()),
            alternatives: resolved.alternatives.into_iter().cloned().collect(),
            enclosing,
            from_file: path.to_owned(),
            pending_index: false,
        }
    }
}

impl CursorInfo {
    pub(in crate::ui) fn resolve(
        index: &crate::symbols::SymbolIndex,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Self {
        let resolved = index.resolve_at_column(name, file, line, column, role);
        let (best, alternatives) = match resolved {
            Some(item) if item.unique => (
                Some(item.best.clone()),
                item.alternatives.into_iter().cloned().collect(),
            ),
            Some(item) => {
                let mut all = vec![item.best.clone()];
                all.extend(item.alternatives.into_iter().cloned());
                (None, all)
            }
            None => (None, Vec::new()),
        };
        let enclosing = line.and_then(|line| index.enclosing_function(file, line).cloned());
        Self {
            query: name.to_owned(),
            best,
            alternatives,
            enclosing,
            from_file: file.to_owned(),
            pending_index: false,
        }
    }
}
#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::time::Instant;

    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::Cmd;
    use crate::ui::LoadedFileView;
    use crate::ui::PreparedView;
    use crate::ui::ReviewApp;
    use crate::ui::SourceDocument;
    use crate::ui::ViewUpdate;
    use crate::ui::ViewWait;
    use crate::ui::commits::CommitClick;
    use crate::ui::commits::CommitSelection;
    use crate::ui::commits::HistoryTail;

    #[test]
    #[ignore = "manual performance baseline"]
    fn perf_open_and_index() {
        let dir = repo_with_branches_and_commits();
        for i in 0..500 {
            dir.write(
                &format!("src/item_{i}.rs"),
                &format!("pub fn item_{i}() {{}}\n"),
            );
        }
        git(&dir, &["add", "src"]);
        git(&dir, &["commit", "-m", "benchmark"]);
        crate::test_support::measure(
            "load_bundle_500",
            || super::load_repo_bundle(&dir, crate::ui::OpenKind::AnyPath).unwrap(),
            |repo| {
                assert!(matches!(repo.initial_diff, Some(Ok(_))));
                assert_eq!(repo.changes.len(), 501);
                assert_eq!(repo.catalog.len(), 502);
            },
        );
        // Keep the debug-profile smoke run practical. Index a separate, smaller fixture.
        let dir = TempDir::new("benchmark-sources");
        for i in 0..50 {
            dir.write(
                &format!("src/item_{i}.rs"),
                &format!("pub fn item_{i}() {{}}\n"),
            );
        }
        let archives = TempDir::new("benchmark-cache");
        let mut pass = 0;
        crate::test_support::measure(
            "cold_index_50",
            || {
                pass += 1;
                let cache = reviewable_model::Cache::open(archives.join(pass.to_string()));
                crate::symbols::index_repo_cached(&dir, Some(&cache))
            },
            |index| assert!(index.symbols.len() >= 50),
        );
        let cache = reviewable_model::Cache::open(archives.join(pass.to_string()));
        let hash = reviewable_model::ObjectHash::Sha1;
        for i in 0..50 {
            let source = fs::read(dir.join(format!("src/item_{i}.rs"))).unwrap();
            let id = reviewable_model::blob_id(&source, hash);
            assert!(cache.load_blob("rust", &id).unwrap().is_some());
        }
        crate::test_support::measure(
            "warm_index_50",
            || crate::symbols::index_repo_cached(&dir, Some(&cache)),
            |index| assert!(index.symbols.len() >= 50),
        );
    }

    fn repo_with_branches_and_commits() -> TempDir {
        let temp = TempDir::new("commits-session");
        git(&temp, &["init", "-b", "main"]);
        git(&temp, &["config", "user.email", "test@example.com"]);
        git(&temp, &["config", "user.name", "Test"]);
        fs::write(temp.join("app.rs"), "fn v1() {}\n").unwrap();
        git(&temp, &["add", "app.rs"]);
        git(&temp, &["commit", "-m", "c1: initial"]);
        fs::write(temp.join("app.rs"), "fn v1() {}\nfn v2() {}\n").unwrap();
        git(&temp, &["add", "app.rs"]);
        git(&temp, &["commit", "-m", "c2: add v2"]);
        git(&temp, &["switch", "-c", "feature"]);
        fs::write(temp.join("feat.rs"), "fn feature_fn() {}\n").unwrap();
        git(&temp, &["add", "feat.rs"]);
        git(&temp, &["commit", "-m", "c3: add feature"]);
        temp
    }

    #[test]
    fn refresh_cannot_restore_a_revoked_trust_grant() {
        use crate::analysis::TrustChoice;

        let dir = repo_with_branches_and_commits();
        let mut prepared = super::load_repo_bundle(&dir, crate::ui::OpenKind::AnyPath).unwrap();
        prepared.trust = TrustChoice::Trusted;
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            prepared.repo.root.clone(),
            crate::symbols::SymbolIndex::default(),
            "app.rs",
            "fn v1() {}\n",
        );
        session.trust = TrustChoice::Trusted;
        app.session = Some(session);
        app.choose_trust_in(TrustChoice::Syntax, Some(dir.join("trust")));
        // Simulate completion of an open that read trust before the change.
        app.install_prepared(prepared);
        assert_eq!(app.session.as_ref().unwrap().trust, TrustChoice::Syntax);
        app.cancel_index();
    }

    fn wait_for_view(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.view_wait.is_some() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for background view job"
            );
            app.poll_background(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_commits(app: &mut ReviewApp, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app
            .session
            .as_ref()
            .is_some_and(|session| session.history.tail == HistoryTail::Loading)
        {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for background commit stream"
            );
            app.poll_background(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_for_view_and_commits(app: &mut ReviewApp, ctx: &egui::Context) {
        wait_for_view(app, ctx);
        wait_for_commits(app, ctx);
    }

    #[test]
    fn cli_page_supersedes_a_pending_file_and_restores_the_previous_diff() {
        use crate::shell::InternalPage;
        use crate::ui::tabs::TabTarget;
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.sync_tab();
        let diff = app.tabs.active().view.clone();
        assert_eq!(diff.kind, crate::shell::ViewKind::Diff);
        app.apply(Cmd::File {
            path: "app.rs".into(),
            new_tab: false,
        });
        let cancel = Arc::clone(&app.view_wait.as_ref().expect("file load").cancel);
        app.apply(Cmd::OpenPage(
            InternalPage::ShellCommand,
            TabTarget::Current,
        ));
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.view_wait.is_none());
        assert!(app.pending_tabs_rollback.is_none());
        assert_eq!(app.internal_page(), Some(InternalPage::ShellCommand));
        app.apply(Cmd::Back);
        wait_for_view(&mut app, &ctx);
        app.sync_tab();
        assert_eq!(app.tabs.active().view, diff);
        app.apply(Cmd::Forward);
        assert_eq!(app.internal_page(), Some(InternalPage::ShellCommand));
    }

    #[test]
    fn local_diff_reuses_analysis_after_opening_a_dependency() {
        use crate::analysis::hover::{Source, Target, fixture};
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.cancel_index();
        let session = app.session.as_mut().unwrap();
        session.index_ready = true;
        session.trust = crate::analysis::TrustChoice::Trusted;
        let (client, _reply) = fixture();
        Arc::make_mut(&mut session.index).rust_hover = Some(Arc::clone(&client));
        let generation = app.index_generation;
        app.apply(Cmd::TypeDefinition(Target {
            name: "Context".into(),
            line: 1,
            external: Some(Arc::new(Source {
                label: "egui/src/context.rs".into(),
                lines: vec!["pub struct Context;".into()],
                syntax: None,
            })),
            ..Default::default()
        }));
        assert_eq!(app.tabs.active_index(), 1);
        app.select_tab(0);
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.index_generation, generation, "reindexed the same diff");
        let session = app.session.as_ref().unwrap();
        assert!(matches!(
            session.center,
            crate::ui::SourceDocument::Diff { .. }
        ));
        assert!(Arc::ptr_eq(
            session.index.rust_hover.as_ref().unwrap(),
            &client
        ));
    }

    #[test]
    fn github_history_round_trip_restores_the_diff_without_scanning_settings() {
        use crate::shell::InternalPage;
        use crate::ui::tabs::TabTarget;
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.apply(Cmd::Change {
            path: "feat.rs".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        app.sync_tab();
        let diff = app.tabs.active().view.clone();
        assert_eq!(diff.kind, crate::shell::ViewKind::Diff);
        app.apply(Cmd::OpenPage(InternalPage::GitHub, TabTarget::Current));
        app.sync_tab();
        assert!(
            app.index_wait.is_none(),
            "settings triggered a worktree index"
        );
        assert!(app.view_wait.is_none());
        assert_eq!(
            app.tabs.active().view.address,
            "reviewable://settings/github"
        );
        app.apply(Cmd::Back);
        wait_for_view(&mut app, &ctx);
        app.sync_tab();
        assert_eq!(app.tabs.active().view, diff);
        app.apply(Cmd::Forward);
        assert_eq!(app.internal_page(), Some(InternalPage::GitHub));
        app.apply(Cmd::File {
            path: "app.rs".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        app.sync_tab();
        assert_eq!(app.tabs.active().view.path, "app.rs");
        app.apply(Cmd::Back);
        assert_eq!(app.internal_page(), Some(InternalPage::GitHub));
    }

    #[test]
    fn switching_branches_and_comparing_commits_updates_diff_and_changes() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        let session = app.session.as_ref().expect("session opened");
        assert_eq!(session.review_branch, "feature");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.commits.len(), 3);
        let c3 = session.history.commits[0].oid.clone();
        let c2 = session.history.commits[1].oid.clone();
        let c1 = session.history.commits[2].oid.clone();
        assert_eq!(session.branch_head_oid.as_deref(), Some(c3.as_str()));
        assert_eq!(session.branch_merge_base_oid.as_deref(), Some(c2.as_str()));

        // Switch current branch to main: runs asynchronously and reloads commits via stream.
        app.apply(Cmd::SelectBranch("main".to_owned()));
        assert!(
            app.view_wait.is_some(),
            "SelectBranch must offload comparison to a background worker"
        );
        wait_for_view_and_commits(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.review_branch, "main");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.commits.len(), 2);
        assert!(session.changes.is_empty());
        assert_eq!(session.branch_head_oid, None);
        assert_eq!(session.branch_merge_base_oid, None);

        // Switch back to feature: defaults to feature HEAD vs default branch (main -> feat.rs).
        app.apply(Cmd::SelectBranch("feature".to_owned()));
        wait_for_view_and_commits(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.review_branch, "feature");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.selection, CommitSelection::None);
        assert_eq!(session.branch_head_oid.as_deref(), Some(c3.as_str()));
        assert_eq!(session.branch_merge_base_oid.as_deref(), Some(c2.as_str()));
        assert_eq!(session.changes.len(), 1);
        assert_eq!(session.changes[0].path, "feat.rs");

        // Plain single click on c2 shows only c2's diff (app.rs).
        app.apply(Cmd::ClickCommit {
            oid: c2.clone(),
            click: CommitClick::Single,
        });
        assert!(app.view_wait.is_some());
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.history.selection, CommitSelection::One { oid: c2 });
        assert_eq!(session.changes[0].path, "app.rs");

        // Plain single click on root commit c1 shows root commit diff (added app.rs).
        app.apply(Cmd::ClickCommit {
            oid: c1.clone(),
            click: CommitClick::Single,
        });
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(
            session.history.selection,
            CommitSelection::One { oid: c1.clone() }
        );
        assert_eq!(session.changes[0].status, "A");

        // Back-to-back plain click c3 + ToggleCompare c1 composes before the first job completes.
        app.apply(Cmd::ClickCommit {
            oid: c3.clone(),
            click: CommitClick::Single,
        });
        app.apply(Cmd::ClickCommit {
            oid: c1.clone(),
            click: CommitClick::ToggleCompare,
        });
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(
            session.history.selection,
            CommitSelection::Pair {
                anchor_oid: c3.clone(),
                base_oid: c1,
                head_oid: c3,
            }
        );
        assert!(!session.three_dot);
        let paths: Vec<&str> = session.changes.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["app.rs", "feat.rs"]);
        assert!(matches!(session.center, SourceDocument::Diff { .. }));

        // Swapping reverses the two-dot diff so feat.rs becomes a deletion.
        app.apply(Cmd::SwapCommitSelection);
        assert!(app.view_wait.is_some());
        wait_for_view(&mut app, &ctx);
        let feat = app
            .session
            .as_ref()
            .unwrap()
            .changes
            .iter()
            .find(|f| f.path == "feat.rs")
            .expect("feat.rs in swapped diff");
        assert_eq!(feat.status, "D");

        // Clearing returns to default branch comparison (feature vs main -> only feat.rs).
        app.apply(Cmd::ClearCommitSelection);
        assert!(app.view_wait.is_some());
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.history.selection, CommitSelection::None);
        let paths: Vec<&str> = session.changes.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["feat.rs"]);
    }

    #[test]
    fn reload_commits_is_non_blocking_streams_via_poll_and_cancels_superseded_stream() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());

        app.reload_commits();
        let first_cancel = {
            let session = app.session.as_ref().expect("session");
            assert_eq!(
                session.history.tail,
                HistoryTail::Loading,
                "reload_commits must return immediately in Loading state without blocking"
            );
            assert!(
                session.history.commits.is_empty(),
                "first page must be delivered asynchronously via poll_commits"
            );
            session
                .history
                .stream
                .as_ref()
                .expect("stream opened")
                .cancel_flag()
        };

        // Superseding reload_commits cancels the previous stream cooperatively.
        app.reload_commits();
        assert!(
            first_cancel.load(Ordering::Relaxed),
            "superseding reload_commits must cancel the previous stream"
        );

        wait_for_commits(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.history.commits.len(), 3);
        assert_eq!(session.history.tail, HistoryTail::Complete);
    }

    #[test]
    fn async_compare_cancel_preserves_session_and_drops_stale_generations() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());

        let initial_branch = app.session.as_ref().unwrap().review_branch.clone();
        let initial_changes = std::sync::Arc::clone(&app.session.as_ref().unwrap().changes);

        // Start a branch switch, then cancel immediately before polling.
        app.apply(Cmd::SelectBranch("main".to_owned()));
        let cancel_flag = Arc::clone(&app.view_wait.as_ref().expect("job in flight").cancel);
        app.apply(Cmd::CancelViewLoad);
        assert!(app.view_wait.is_none());
        assert!(
            cancel_flag.load(Ordering::Relaxed),
            "CancelViewLoad must signal cooperative cancellation"
        );
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.review_branch, initial_branch);
        assert_eq!(session.changes, initial_changes);

        // Rapidly superseding SelectBranch cancels the first job and applies only the latest.
        app.apply(Cmd::SelectBranch("main".to_owned()));
        let first_flag = Arc::clone(&app.view_wait.as_ref().expect("first job").cancel);
        app.apply(Cmd::SelectBranch("feature".to_owned()));
        assert!(
            first_flag.load(Ordering::Relaxed),
            "superseding compare job must cancel the earlier worker"
        );
        wait_for_view_and_commits(&mut app, &ctx);
        assert_eq!(app.session.as_ref().unwrap().review_branch, "feature");

        // A late result arriving with a stale generation is dropped by poll_view.
        let stale_generation = app.view_generation;
        app.view_generation = app.view_generation.saturating_add(1);
        let (tx, rx) = mpsc::channel();
        let root = app.session.as_ref().unwrap().root.clone();
        tx.send(ViewUpdate::Done(Ok(Box::new(PreparedView::File {
            root,
            file: LoadedFileView {
                center: crate::ui::SourceDocument::file(
                    "stale.rs".to_owned(),
                    vec!["// stale".to_owned()],
                    crate::ui::FileExtent::Full,
                ),
                scroll_to: None,
                highlight_only: None,
                name: String::new(),
                jump_span: None,
            },
        }))))
        .unwrap();
        app.view_wait = Some(ViewWait {
            generation: stale_generation,
            started_at: Instant::now(),
            title: "Stale".to_owned(),
            stage: "",
            fraction: None,
            cancel_ui: crate::ui::ViewCancelUi::AutoSuperseded,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            pending_selection: None,
            pending_file_landing: None,
        });
        app.poll_background(&ctx);
        assert!(app.view_wait.is_none());
        assert!(
            !matches!(
                &app.session.as_ref().unwrap().center,
                SourceDocument::File { path, .. } if path == "stale.rs"
            ),
            "stale generation result must never overwrite the active view"
        );
    }

    #[test]
    fn restored_reference_rejects_a_different_rename_at_the_same_base() {
        let request = |old_path: &str| super::DiffJobRequest {
            root: std::path::PathBuf::new(),
            before_oid: "base".to_owned(),
            after_oid: "review".to_owned(),
            changes: Arc::from([crate::git::ChangedFile {
                hunk_count: 0,
                path: "moved.rs".to_owned(),
                old_path: Some(old_path.to_owned()),
                status: "R".to_owned(),
                stat: crate::git::FileStat::Renamed,
            }]),
            path: "moved.rs".to_owned(),
            context: crate::git::FULL_FILE_CONTEXT,
            scroll_to: Some(1),
            highlight_only: None,
            name: "call".to_owned(),
            jump_span: Some((0, 4)),
        };
        let target = crate::shell::ReferenceTarget {
            source: crate::shell::ReferenceSource::Commit("base".to_owned()),
            source_path: "old.rs".to_owned(),
            span: (0, 4),
            token: "call".to_owned(),
        };
        assert!(request("old.rs").matches_target(&target, Some(0)));
        assert!(!request("other.rs").matches_target(&target, Some(0)));
        assert!(!request("old.rs").matches_target(&target, Some(1)));
    }

    #[test]
    fn selecting_an_added_markdown_file_keeps_the_reviewed_blob() {
        let dir = repo_with_branches_and_commits();
        dir.write("notes.md", "# Notes\n");
        git(&dir, &["add", "notes.md"]);
        git(&dir, &["commit", "-m", "document"]);
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        dir.write("notes.md", "uncommitted\n");
        app.show_diff("notes.md");
        wait_for_view(&mut app, &egui::Context::default());
        let center = &app.session.as_ref().unwrap().center;
        assert!(crate::ui::pulls::file_preview::Preview::supported(center));
        let SourceDocument::Diff { parsed, .. } = center else {
            panic!("expected diff")
        };
        assert_eq!(
            parsed.sources.as_ref().unwrap().new.as_ref().unwrap().text,
            "# Notes\n"
        );
    }

    #[test]
    fn opening_another_diff_after_a_branch_move_keeps_the_pinned_comparison() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        dir.write("app.rs", "fn different_revision() {}\n");
        git(&dir, &["commit", "-qam", "advance review"]);
        app.show_diff_at("app.rs", 2, "v2", crate::git::FULL_FILE_CONTEXT);
        wait_for_view(&mut app, &ctx);
        let SourceDocument::Diff { parsed, .. } = &app.session.as_ref().unwrap().center else {
            panic!("expected a diff");
        };
        assert!(parsed.lines.iter().any(|line| line.new_no == Some(2)
            && line.old_no == Some(2)
            && line.text == "fn v2() {}"));
    }

    #[test]
    fn async_diff_and_file_loads_complete_via_poll_and_preserve_view_on_cancel() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());

        // Async worktree file load via show_file.
        app.show_file("app.rs", None, "");
        assert!(app.view_wait.is_some());
        assert!(
            !matches!(
                &app.session.as_ref().unwrap().center,
                SourceDocument::File { path, .. } if path == "app.rs"
            ),
            "show_file must not synchronously load the file on the UI thread"
        );
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, lines, .. } if path == "app.rs" && lines.len() == 2
        ));

        // Async diff load via show_diff_at (including unchanged files and scroll target).
        app.show_diff_at("feat.rs", 1, "feature_fn", crate::git::FULL_FILE_CONTEXT);
        assert!(app.view_wait.is_some());
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().expect("session");
        assert!(matches!(
            &session.center,
            SourceDocument::Diff { path, .. } if path == "feat.rs"
        ));
        assert_eq!(session.scroll_line, Some(1));
        assert_eq!(session.scroll_name, "feature_fn");

        // Cancelling a subsequent show_diff preserves the active diff view intact.
        app.show_diff("app.rs");
        assert!(app.view_wait.is_some());
        app.apply(Cmd::CancelViewLoad);
        assert!(app.view_wait.is_none());
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::Diff { path, .. } if path == "feat.rs"
        ));

        // Cancelling a subsequent show_file preserves the active view intact.
        app.show_file("app.rs", None, "");
        assert!(app.view_wait.is_some());
        app.apply(Cmd::CancelViewLoad);
        assert!(app.view_wait.is_none());
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::Diff { path, .. } if path == "feat.rs"
        ));
    }

    #[test]
    fn markdown_mode_follows_hunks_across_files() {
        use crate::ui::{DiffMode, nav::NavKey, project_menu::MarkdownView};

        let dir = repo_with_branches_and_commits();
        dir.write("a.md", "# First\n");
        dir.write("b.md", "# Second\n");
        git(&dir, &["add", "a.md", "b.md"]);
        git(&dir, &["commit", "-m", "Add guides"]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.toggle_zen_without_ctx();
        app.apply(Cmd::Change {
            path: "a.md".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        app.poll_background(&ctx);
        assert!(matches!(
            app.menu_document().unwrap().preview,
            Some(MarkdownView::Rendered)
        ));

        for (key, target, preview, layout) in [
            (NavKey::J, "b.md", MarkdownView::Linked, DiffMode::Unified),
            (NavKey::K, "a.md", MarkdownView::Source, DiffMode::Split),
            (NavKey::J, "b.md", MarkdownView::Source, DiffMode::Unified),
            (NavKey::K, "a.md", MarkdownView::Rendered, DiffMode::Unified),
        ] {
            app.apply_nav_key(NavKey::Tab, 1.);
            app.apply_nav_key(key, 2.);
            app.flush_deferred_nav_load();
            wait_for_view(&mut app, &ctx);
            assert!(
                matches!(&app.session.as_ref().unwrap().center, SourceDocument::Diff { path, .. } if path == target)
            );
            let doc = app.menu_document().unwrap();
            assert!(
                doc.preview == Some(preview),
                "lost Markdown mode on {target}"
            );
            assert_eq!(doc.mode, Some(layout));
        }
    }

    fn markdown_and_code_review() -> (TempDir, egui::Context, ReviewApp) {
        let dir = repo_with_branches_and_commits();
        dir.write("a.md", "# First\n");
        git(&dir, &["add", "a.md"]);
        git(&dir, &["commit", "-m", "Add guide"]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.toggle_zen_without_ctx();
        app.poll_background(&ctx);
        (dir, ctx, app)
    }

    #[test]
    fn markdown_layout_is_restored_before_landing_from_code() {
        use crate::ui::{
            DiffMode,
            nav::{NavKey, ZenDiffView},
        };
        let (_dir, ctx, mut app) = markdown_and_code_review();
        app.apply_nav_key(NavKey::Tab, 1.);
        app.apply_nav_key(NavKey::Tab, 2.);
        assert_eq!(app.diff_mode, DiffMode::Split);
        app.apply(Cmd::Change {
            path: "feat.rs".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        app.project_event(
            &ctx,
            crate::ui::project_menu::Event::View(crate::ui::project_menu::View::Layout(
                DiffMode::Unified,
            )),
            &mut Vec::new(),
        );
        assert_eq!(app.diff_mode, DiffMode::Unified);
        app.apply_nav_key(NavKey::K, 3.);
        app.flush_deferred_nav_load();
        wait_for_view(&mut app, &ctx);
        let session = app.session.as_ref().unwrap();
        assert!(matches!(&session.center, SourceDocument::Diff { path, .. } if path == "a.md"));
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(app.nav.file_view(), ZenDiffView::SplitAfter);
        assert_eq!(session.scroll_row, Some((1, 1)));
    }

    #[test]
    fn markdown_hunk_highlight_survives_a_tab_round_trip_in_linked_view() {
        use crate::ui::{nav::NavKey, project_menu::MarkdownView};
        let (_dir, ctx, mut app) = markdown_and_code_review();
        app.apply_nav_key(NavKey::Tab, 1.);
        app.step_changed_hunk(NavKey::J);
        assert_eq!(app.hunk_index, Some(0));
        app.apply(Cmd::Change {
            path: "feat.rs".into(),
            new_tab: true,
        });
        wait_for_view(&mut app, &ctx);
        app.apply(Cmd::SelectTab(0));
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            app.menu_document().unwrap().preview,
            Some(MarkdownView::Linked)
        ));
    }

    #[test]
    fn zen_tracks_the_loaded_document_when_switching_between_files_and_diffs() {
        use crate::ui::nav::NavLevel;
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        app.toggle_zen_without_ctx();
        app.apply(Cmd::File {
            path: "app.rs".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.nav.level(), NavLevel::File);
        app.apply(Cmd::Change {
            path: "feat.rs".into(),
            new_tab: false,
        });
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
    }

    #[test]
    fn async_tab_navigation_and_history_restore_handles_supersede_and_cancel_rollback() {
        let dir = repo_with_branches_and_commits();
        let ctx = egui::Context::default();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());

        // Initial view is Diff("feat.rs"). Open File("app.rs") in same tab to build history.
        app.apply(Cmd::File {
            path: "app.rs".to_owned(),
            new_tab: false,
        });
        assert!(app.view_wait.is_some());
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "app.rs"
        ));
        assert!(app.tabs.can_back());

        // Open File("feat.rs") in a second tab.
        app.apply(Cmd::File {
            path: "feat.rs".to_owned(),
            new_tab: true,
        });
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.tabs.active_index(), 1);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "feat.rs"
        ));

        // Cancelling a tab switch rolls back the tab strip and preserves the active view.
        app.apply(Cmd::SelectTab(0));
        assert!(app.view_wait.is_some());
        assert!(app.pending_tabs_rollback.is_some());
        app.apply(Cmd::CancelViewLoad);
        assert!(app.view_wait.is_none());
        assert!(app.pending_tabs_rollback.is_none());
        assert_eq!(app.tabs.active_index(), 1);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "feat.rs"
        ));

        // Switch to tab 0, then test Back, Forward, SelectEarlier, and SelectLater asynchronously.
        app.apply(Cmd::SelectTab(0));
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.tabs.active_index(), 0);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "app.rs"
        ));

        // Rapidly superseding Back -> Forward finishes on Forward ("app.rs").
        app.apply(Cmd::Back);
        let back_cancel = Arc::clone(&app.view_wait.as_ref().expect("back job").cancel);
        app.apply(Cmd::Forward);
        assert!(back_cancel.load(Ordering::Relaxed));
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "app.rs"
        ));

        // SelectEarlier jumps back to Diff("feat.rs"); SelectLater jumps forward to File("app.rs").
        app.apply(Cmd::SelectEarlier(0));
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::Diff { path, .. } if path == "feat.rs"
        ));
        app.apply(Cmd::SelectLater(0));
        wait_for_view(&mut app, &ctx);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "app.rs"
        ));

        // Cancelling CloseTab rolls back the closed tab and keeps both tabs open.
        app.apply(Cmd::CloseTab(0));
        assert!(app.view_wait.is_some());
        app.apply(Cmd::CancelViewLoad);
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.tabs.active_index(), 0);

        // Completing CloseTab(0) activates the remaining tab ("feat.rs").
        app.apply(Cmd::CloseTab(0));
        wait_for_view(&mut app, &ctx);
        assert_eq!(app.tabs.tabs().len(), 1);
        assert!(matches!(
            &app.session.as_ref().unwrap().center,
            SourceDocument::File { path, .. } if path == "feat.rs"
        ));
    }
}
