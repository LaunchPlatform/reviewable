//! Provider dispatch and checkout validation. Both servers read the local
//! workspace, even when the editor opens a document from a Git revision.
//!
//! We compare indexed language sources and known build files, including
//! tracked inputs omitted by directory filters. Untracked files under skipped
//! build directories, external dependencies and generated inputs are outside
//! this check. A checkout scan cannot reproduce a complete build environment.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::AnalysisOutcome;
use super::AnalysisProgress;
use super::AnalysisQuery;
use super::AnalyzerKind;
use crate::symbols::SymbolIndex;

/// Whether SourceKit-LSP has a build description it can index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwiftBuildDescription {
    Absent,
    /// The revision being reviewed has a build description. The checked-out files do not.
    ReviewOnly,
    Present,
}

static PR_SNAPSHOTS: LazyLock<Arc<()>> = LazyLock::new(|| Arc::new(()));

#[derive(Debug)]
pub(crate) struct PrSnapshot {
    dir: tempfile::TempDir,
    // Fields drop in order. Publish completion only after directory cleanup.
    _pending: Arc<()>,
}

impl PrSnapshot {
    pub(crate) fn new(dir: tempfile::TempDir) -> Self {
        Self {
            dir,
            _pending: Arc::clone(&PR_SNAPSHOTS),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Give PR workers time to remove private sources after the native event loop exits.
/// Never call this from a frame or wait indefinitely on a busy analyzer.
pub fn wait_for_pr_cleanup() {
    let deadline = Instant::now() + Duration::from_millis(500);
    while Arc::strong_count(&PR_SNAPSHOTS) > 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) enum Workspace<'a> {
    Checkout(&'a Path, Option<&'a str>),
    PullRequest(PrSnapshot),
}

pub(crate) struct Provider {
    pub(crate) kind: AnalyzerKind,
    files: Vec<(String, String)>,
    queries: Vec<AnalysisQuery>,
}

impl AnalyzerKind {
    fn config(self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        match self {
            Self::Rust => {
                matches!(
                    name,
                    "Cargo.toml"
                        | "Cargo.lock"
                        | "rust-toolchain"
                        | "rust-toolchain.toml"
                        | "rust-project.json"
                ) || path.ends_with(".cargo/config.toml")
                    || path.ends_with(".cargo/config")
            }
            Self::Swift => matches!(
                name,
                "Package.swift"
                    | "Package.resolved"
                    | "buildServer.json"
                    | "compile_commands.json"
                    | ".sourcekit-lsp.json"
            ),
        }
    }

    fn source(self, path: &str) -> bool {
        let grammar = match self {
            Self::Rust => "rust",
            Self::Swift => "swift",
        };
        reviewable_model::for_path(Path::new(path)).is_some_and(|lang| lang.id() == grammar)
    }

    pub(crate) fn server(self) -> &'static str {
        match self {
            Self::Rust => "rust-analyzer",
            Self::Swift => "sourcekit-lsp",
        }
    }
}

impl Provider {
    pub(crate) fn eligible(
        kind: AnalyzerKind,
        index: &SymbolIndex,
        swift: SwiftBuildDescription,
    ) -> bool {
        match kind {
            AnalyzerKind::Rust => index.has_rust_sources(),
            AnalyzerKind::Swift => {
                swift == SwiftBuildDescription::Present && index.has_swift_sources()
            }
        }
    }

    pub(crate) fn new(kind: AnalyzerKind, index: &SymbolIndex) -> Self {
        let (files, queries) = match kind {
            AnalyzerKind::Rust => (index.rust_sources(), index.semantic_queries()),
            AnalyzerKind::Swift => (index.swift_sources(), index.swift_queries()),
        };
        Self {
            kind,
            files,
            queries: queries.to_vec(),
        }
    }

    #[cfg(test)]
    fn available(index: &SymbolIndex, swift: SwiftBuildDescription) -> Vec<Self> {
        [AnalyzerKind::Rust, AnalyzerKind::Swift]
            .into_iter()
            .filter(|&kind| Self::eligible(kind, index, swift))
            .map(|kind| Self::new(kind, index))
            .collect()
    }

    pub(crate) fn run_isolated(
        mut self,
        cancel: &AtomicBool,
        log: &dyn Fn(&str),
    ) -> AnalysisOutcome {
        if self.kind == AnalyzerKind::Swift {
            self.files
                .retain(|(path, _)| super::isolated::swift_source(path));
            self.queries
                .retain(|q| super::isolated::swift_source(&q.file));
        }
        super::isolated::run(&self.files, &self.queries, cancel, log)
    }

    pub(crate) fn run(
        &self,
        workspace: Workspace<'_>,
        cancel: &AtomicBool,
        report: impl FnMut(AnalysisProgress),
    ) -> (AnalysisOutcome, Option<Arc<super::hover::Client>>) {
        self.run_interactive(workspace, cancel, report, |_| {})
    }

    pub(crate) fn run_interactive(
        &self,
        workspace: Workspace<'_>,
        cancel: &AtomicBool,
        mut report: impl FnMut(AnalysisProgress),
        ready: impl FnOnce(Arc<super::hover::Client>),
    ) -> (AnalysisOutcome, Option<Arc<super::hover::Client>>) {
        let (root, oid) = match &workspace {
            Workspace::Checkout(root, oid) => (*root, *oid),
            Workspace::PullRequest(dir) => (dir.path(), None),
        };
        let inbox = matches!(workspace, Workspace::PullRequest(_))
            .then(|| super::hover::Inbox::new(self.files.clone()));
        let mut publish = inbox.as_ref().map(|i| (ready, Arc::clone(&i.client)));
        let mut connection = None;
        let outcome = self.checked(root, oid, cancel, || match self.kind {
            AnalyzerKind::Rust => super::index_with_rust_analyzer_with_progress(
                root,
                &self.files,
                &self.queries,
                cancel,
                inbox,
                |progress| {
                    if progress.stage == super::AnalysisStage::Querying
                        && let Some((ready, client)) = publish.take()
                    {
                        ready(client);
                    }
                    report(progress);
                },
                |conn| connection = Some(conn),
            ),
            AnalyzerKind::Swift => crate::sourcekit::index_with_sourcekit_with_progress(
                root,
                &self.files,
                &self.queries,
                cancel,
                report,
            ),
        });
        let root = super::analyzer_root(root);
        // rust-analyzer may reload Cargo metadata after reporting quiescence.
        // didOpen preserves editor text but cannot replace the manifest on disk.
        if let Workspace::PullRequest(dir) = workspace
            && let Some(conn) = &mut connection
        {
            conn.snapshot = Some(dir);
        }
        let hover = connection
            .filter(|_| matches!(outcome, AnalysisOutcome::Ready(_)))
            .and_then(|conn| super::hover::start(conn, root, &self.files));
        (outcome, hover)
    }

    fn checked(
        &self,
        root: &Path,
        oid: Option<&str>,
        cancel: &AtomicBool,
        run: impl FnOnce() -> AnalysisOutcome,
    ) -> AnalysisOutcome {
        let incompatible = || {
            if cancel.load(Ordering::Relaxed) {
                AnalysisOutcome::Cancelled
            } else {
                AnalysisOutcome::Failed(format!(
                    "Cannot verify the checkout for {}. Using syntax only for this language.",
                    self.kind.server()
                ))
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return AnalysisOutcome::Cancelled;
        }
        let head = crate::git::commit_id(root, "HEAD");
        if head.is_none() && root.join(".git").try_exists().unwrap_or(true) {
            return incompatible();
        }
        if let Some(checkout) = head.as_deref()
            && Some(checkout) != oid
            && !self.checked_skipped_inputs(root, checkout, cancel)
        {
            return incompatible();
        }
        let Some(before) = self.checkout(root, cancel) else {
            return incompatible();
        };
        if let Some(oid) = oid
            && self.config_at(root, oid, cancel).as_ref() != Some(&before)
        {
            return incompatible();
        }
        if cancel.load(Ordering::Relaxed) {
            return AnalysisOutcome::Cancelled;
        }
        let mut result = run();
        if let AnalysisOutcome::Ready(links) = &mut result {
            if self.checkout(root, cancel).as_ref() != Some(&before)
                || crate::git::commit_id(root, "HEAD") != head
            {
                return incompatible();
            }
            // Other languages were not covered by this workspace check.
            links.retain(|link| self.kind.source(&link.target_file));
        }
        result
    }

    // A provider can follow e.g. #[path = "build/m.rs"] even though the
    // indexer skips build directories. If HEAD differs from the review,
    // check both trees for such inputs. Lack of proof means syntax only.
    fn checked_skipped_inputs(&self, root: &Path, head: &str, cancel: &AtomicBool) -> bool {
        crate::git::provider_sources(
            root,
            head,
            |path| {
                path.rsplit_once('/')
                    .is_some_and(|(dir, _)| dir.split('/').any(crate::worktree::skip_dir))
                    && (self.kind.source(path) || self.kind.config(path))
            },
            1,
            cancel,
        )
        .is_ok_and(|tree| !tree.truncated && tree.paths().next().is_none())
    }

    fn config_at(
        &self,
        root: &Path,
        oid: &str,
        cancel: &AtomicBool,
    ) -> Option<BTreeMap<String, String>> {
        let tree = crate::git::provider_sources(
            root,
            oid,
            |p| self.kind.source(p) || self.kind.config(p),
            20_000,
            cancel,
        )
        .ok()?;
        if tree.truncated {
            return None;
        }
        // The syntax index has file and byte limits. If those omitted a
        // source, equivalence cannot be inferred from the remaining files.
        let mut sources = self
            .files
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let mut config = BTreeMap::new();
        for path in tree.paths() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if self.kind.source(path) && !sources.remove(path) {
                return None;
            }
            if self.kind.config(path) {
                config.insert(path.to_owned(), fingerprint(&tree.read(path)?));
            }
        }
        sources.is_empty().then_some(config)
    }

    // Check indexed directories, including newly added files that could change
    // resolution in a byte-identical caller. Never follow checkout symlinks.
    fn checkout(&self, root: &Path, cancel: &AtomicBool) -> Option<BTreeMap<String, String>> {
        let mut expected: BTreeMap<_, _> = self
            .files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let mut config = BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            for entry in fs::read_dir(dir).ok()? {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let entry = entry.ok()?;
                let kind = entry.file_type().ok()?;
                let path = entry.path();
                if kind.is_dir() {
                    if !crate::worktree::skip_dir(entry.file_name().to_str()?) {
                        pending.push(path);
                    }
                    continue;
                }
                let rel = crate::worktree::rel_slash(root, &path)?;
                let source = self.kind.source(&rel);
                let manifest = self.kind.config(&rel);
                if !source && !manifest {
                    continue;
                }
                if !kind.is_file()
                    || entry.metadata().ok()?.len() > reviewable_model::MAX_FILE_BYTES
                {
                    return None;
                }
                let text = fs::read_to_string(path).ok()?;
                if source && expected.remove(rel.as_str())? != text {
                    return None;
                }
                if manifest {
                    config.insert(rel, fingerprint(&text));
                }
            }
        }
        expected.is_empty().then_some(config)
    }
}

fn fingerprint(text: &str) -> String {
    reviewable_model::blob_id(text.as_bytes(), reviewable_model::ObjectHash::Sha256)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;

    use super::AnalysisOutcome;
    use super::AnalyzerKind;
    use super::Provider;
    use super::SwiftBuildDescription;
    use crate::test_support::TempDir;
    use crate::test_support::git;

    fn ready() -> AnalysisOutcome {
        AnalysisOutcome::Ready(Vec::new())
    }

    #[test]
    fn checkout_verification_is_per_provider_and_covers_manifests() {
        let dir = TempDir::with_files(
            "provider-workspace",
            &[
                ("Cargo.toml", "[package]\nname = \"demo\"\n"),
                ("src/lib.rs", "fn demo() {}\n"),
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/main.swift", "func run() {}\n"),
            ],
        );
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "snapshot"]);
        let oid = crate::git::commit_id(&dir, "HEAD").expect("snapshot commit");
        let index = crate::symbols::index_repo(&dir);
        let jobs = Provider::available(&index, SwiftBuildDescription::Present);
        let rust = jobs
            .iter()
            .find(|job| job.kind == AnalyzerKind::Rust)
            .expect("rust");
        let swift = jobs
            .iter()
            .find(|job| job.kind == AnalyzerKind::Swift)
            .expect("swift");
        let cancel = AtomicBool::new(false);
        for provider in &jobs {
            assert!(matches!(
                provider.checked(&dir, Some(&oid), &cancel, ready),
                AnalysisOutcome::Ready(_)
            ));
        }
        dir.write("Cargo.toml", "[lib]\npath = \"other.rs\"\n");
        assert!(matches!(
            rust.checked(&dir, Some(&oid), &cancel, || panic!("different manifest")),
            AnalysisOutcome::Failed(_)
        ));
        assert!(matches!(
            swift.checked(&dir, Some(&oid), &cancel, ready),
            AnalysisOutcome::Ready(_)
        ));
        dir.write("Sources/main.swift", "\nfunc run() {}\n");
        assert!(matches!(
            swift.checked(&dir, Some(&oid), &cancel, || panic!("different source")),
            AnalysisOutcome::Failed(_)
        ));
        dir.write("Sources/main.swift", "func run() {}\n");
        dir.write("Package.resolved", "{}\n");
        assert!(matches!(
            swift.checked(&dir, Some(&oid), &cancel, || panic!("new lockfile")),
            AnalysisOutcome::Failed(_)
        ));
    }

    #[test]
    fn skipped_tracked_inputs_on_either_side_prevent_checkout_analysis() {
        let dir = TempDir::with_files(
            "provider-skipped",
            &[("lib.rs", "#[path = \"build/m.rs\"] mod m;\n")],
        );
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "lib.rs"]);
        git(&dir, &["commit", "-qm", "without build input"]);
        let base = crate::git::commit_id(&dir, "HEAD").unwrap();
        dir.write("build/m.rs", "pub fn extra() {}\n");
        git(&dir, &["add", "-f", "build/m.rs"]);
        git(&dir, &["commit", "-qm", "tracked build input"]);
        let head = crate::git::commit_id(&dir, "HEAD").unwrap();
        let jobs = Provider::available(
            &crate::symbols::index_repo(&dir),
            SwiftBuildDescription::Absent,
        );
        let cancel = AtomicBool::new(false);
        let rejected = |oid| {
            assert!(matches!(
                jobs[0].checked(&dir, oid, &cancel, || panic!(
                    "skipped source reached server"
                )),
                AnalysisOutcome::Failed(_)
            ));
        };
        rejected(None);
        rejected(Some(&base));
        rejected(Some(&head));
        git(&dir, &["checkout", "-q", &base]);
        rejected(Some(&head));
        assert!(matches!(
            jobs[0].checked(&dir, Some(&base), &cancel, ready),
            AnalysisOutcome::Ready(_)
        ));
    }

    #[test]
    fn changed_workspace_invalidates_pending_results() {
        let dir = TempDir::with_files("provider-race", &[("lib.rs", "fn demo() {}\n")]);
        let jobs = Provider::available(
            &crate::symbols::index_repo(&dir),
            SwiftBuildDescription::Absent,
        );
        let cancel = AtomicBool::new(false);
        let outcome = jobs[0].checked(&dir, None, &cancel, || {
            dir.write("new.rs", "fn demo() {}\n");
            ready()
        });
        assert!(matches!(outcome, AnalysisOutcome::Failed(_)));
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            jobs[0].checked(&dir, None, &cancel, || panic!("cancelled")),
            AnalysisOutcome::Cancelled
        ));
    }

    #[test]
    fn swift_query_offsets_use_utf16_after_crlf() {
        let text = "func demo() {\r\n  let smile = \"😀\"; ping()\r\n}\r\n";
        let offset = u32::try_from(text.find("ping").expect("call")).expect("short fixture");
        assert_eq!(crate::analysis::lsp_position(text, offset), (1, 20));
    }
}
