//! Provider dispatch and checkout validation. The servers read the local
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
    pub(super) files: Vec<(String, String)>,
    pub(super) queries: Vec<AnalysisQuery>,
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
            Self::Clang => matches!(
                name,
                "compile_commands.json"
                    | "compile_flags.txt"
                    | ".clangd"
                    | "CMakeLists.txt"
                    | "Makefile"
            ),
            Self::CSharp => {
                matches!(name, "global.json" | "NuGet.Config" | "packages.lock.json")
                    || matches!(
                        Path::new(name).extension().and_then(|s| s.to_str()),
                        Some("csproj" | "props" | "targets" | "sln" | "slnx")
                    )
            }
            Self::Ruby => {
                matches!(
                    name,
                    "Gemfile"
                        | "Gemfile.lock"
                        | ".ruby-version"
                        | ".ruby-lsp.yml"
                        | ".bundle-config"
                ) || path.ends_with(".bundle/config")
            }
            Self::Kotlin => {
                matches!(
                    name,
                    "build.gradle"
                        | "settings.gradle"
                        | "gradle.properties"
                        | "pom.xml"
                        | "libs.versions.toml"
                ) || matches!(
                    Path::new(name).extension().and_then(|s| s.to_str()),
                    Some("java")
                )
            }
            Self::Python => {
                matches!(
                    name,
                    "pyproject.toml" | "pyrightconfig.json" | "setup.cfg" | "requirements.txt"
                ) || Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pyi"))
            }
            Self::Go => matches!(name, "go.mod" | "go.sum" | "go.work" | "go.work.sum"),
            Self::Java => {
                matches!(
                    name,
                    "pom.xml"
                        | "build.gradle"
                        | "build.gradle.kts"
                        | "settings.gradle"
                        | "settings.gradle.kts"
                        | ".project"
                        | ".classpath"
                ) || path.contains(".settings/")
            }
            Self::Script => {
                matches!(name, "package.json" | "jsconfig.json" | "tsconfig.json")
                    || Path::new(name).extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("mts") || ext.eq_ignore_ascii_case("cts")
                    })
                    || (name.starts_with("tsconfig.")
                        && Path::new(name)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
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

    pub(super) fn source(self, path: &str) -> bool {
        Self::for_file(path) == Some(self)
    }

    pub(crate) fn for_file(path: &str) -> Option<Self> {
        let lang = reviewable_model::for_path(Path::new(path))?;
        Self::for_grammar(lang.id())
    }

    pub(crate) fn for_grammar(grammar: &str) -> Option<Self> {
        Self::SERVERS
            .iter()
            .find_map(|&(kind, _, grammars)| grammars.contains(&grammar).then_some(kind))
    }

    // Source selection, eligibility, executable lookup and progress labels
    // must agree about which grammars share a connection.
    const SERVERS: &'static [(Self, &'static str, &'static [&'static str])] = &[
        (Self::Rust, "rust-analyzer", &["rust"]),
        (Self::Swift, "sourcekit-lsp", &["swift"]),
        (Self::Python, "pyright-langserver", &["python"]),
        (Self::Go, "gopls", &["go"]),
        (Self::Java, "jdtls", &["java"]),
        (
            Self::Script,
            "typescript-language-server",
            &["typescript", "tsx", "javascript"],
        ),
        (Self::Clang, "clangd", &["c", "cpp"]),
        (Self::CSharp, "csharp-ls", &["csharp"]),
        (Self::Kotlin, "kotlin-language-server", &["kotlin"]),
        (Self::Ruby, "ruby-lsp", &["ruby"]),
    ];

    fn standard() -> impl Iterator<Item = Self> {
        Self::SERVERS
            .iter()
            .map(|entry| entry.0)
            .filter(|kind| !matches!(kind, Self::Rust | Self::Swift))
    }

    pub(crate) fn server(self) -> &'static str {
        Self::SERVERS
            .iter()
            .find(|entry| entry.0 == self)
            .expect("server registration")
            .1
    }
}

impl Provider {
    /// Cheap eligibility check for the status bar. Materialize the provider
    /// inputs only on the worker, after a successful trust check.
    pub(crate) fn first(
        index: &SymbolIndex,
        swift_build: SwiftBuildDescription,
    ) -> Option<AnalyzerKind> {
        if index.has_rust_sources() {
            Some(AnalyzerKind::Rust)
        } else if swift_build == SwiftBuildDescription::Present && index.has_swift_sources() {
            Some(AnalyzerKind::Swift)
        } else {
            AnalyzerKind::standard().find(|kind| index.has_provider(*kind))
        }
    }

    pub(super) fn rust(index: &SymbolIndex) -> Self {
        Self {
            kind: AnalyzerKind::Rust,
            files: index.rust_sources(),
            queries: index.semantic_queries().to_vec(),
        }
    }

    pub(crate) fn available(index: &SymbolIndex, swift_build: SwiftBuildDescription) -> Vec<Self> {
        let mut jobs = Vec::new();
        if index.has_rust_sources() {
            jobs.push(Self::rust(index));
        }
        if swift_build == SwiftBuildDescription::Present && index.has_swift_sources() {
            jobs.push(Self {
                kind: AnalyzerKind::Swift,
                files: index.swift_sources(),
                queries: index.swift_queries().to_vec(),
            });
        }
        for kind in AnalyzerKind::standard() {
            if index.has_provider(kind) {
                jobs.push(Self {
                    kind,
                    files: index.provider_sources(kind),
                    queries: index.provider_queries(kind),
                });
            }
        }
        jobs
    }

    pub(crate) fn run(
        &self,
        workspace: Workspace<'_>,
        cancel: &AtomicBool,
        report: impl FnMut(AnalysisProgress),
    ) -> (AnalysisOutcome, Option<Arc<super::hover::Client>>) {
        self.run_interactive(workspace, cancel, report, |_| {}, None)
    }

    pub(crate) fn run_interactive(
        &self,
        workspace: Workspace<'_>,
        cancel: &AtomicBool,
        mut report: impl FnMut(AnalysisProgress),
        ready: impl FnOnce(Arc<super::hover::Client>),
        mut sweep: Option<super::schedule::Sweep<'_>>,
    ) -> (AnalysisOutcome, Option<Arc<super::hover::Client>>) {
        let (root, oid) = match &workspace {
            Workspace::Checkout(root, oid) => (*root, *oid),
            Workspace::PullRequest(dir) => (dir.path(), None),
        };
        let pull_request = matches!(workspace, Workspace::PullRequest(_));
        let inbox = (pull_request || (self.kind == AnalyzerKind::Rust && sweep.is_some()))
            .then(|| super::hover::Inbox::new(self.files.clone()));
        let mut publish = inbox.as_ref().map(|i| (ready, Arc::clone(&i.client)));
        let mut connection = None;
        let outcome = self.checked_with(root, oid, cancel, |valid, config, head| match self.kind {
            AnalyzerKind::Rust => {
                let active = sweep.is_some();
                let mut forward = |mut links: Vec<crate::symbols::SemanticLink>| {
                    if !valid() {
                        return Err(());
                    }
                    links.retain(|link| self.kind.source(&link.target_file));
                    if let Some(active) = &mut sweep {
                        (active.publish)(links)?;
                    }
                    Ok(())
                };
                super::index_with_rust_analyzer_with_progress(
                    root,
                    &self.files,
                    &self.queries,
                    cancel,
                    super::Launch {
                        inbox,
                        pull_request,
                        toolchain: None,
                        sweep: active.then_some(super::schedule::Sweep {
                            publish: &mut forward,
                        }),
                    },
                    |progress| {
                        if progress.stage == super::AnalysisStage::Querying
                            && let Some((ready, client)) = publish.take()
                            && valid()
                        {
                            ready(client);
                        }
                        report(progress);
                    },
                    |mut conn| {
                        conn.rust.config.clone_from(config);
                        conn.rust.head = head.map(str::to_owned);
                        connection = Some(conn);
                    },
                )
            }
            AnalyzerKind::Swift => crate::sourcekit::index_with_hover(
                root,
                &self.files,
                &self.queries,
                cancel,
                report,
                &mut connection,
            ),
            kind => super::services::index(
                kind,
                root,
                &self.files,
                &self.queries,
                cancel,
                report,
                &mut connection,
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

    #[cfg(test)]
    fn checked(
        &self,
        root: &Path,
        oid: Option<&str>,
        cancel: &AtomicBool,
        run: impl FnOnce() -> AnalysisOutcome,
    ) -> AnalysisOutcome {
        self.checked_with(root, oid, cancel, |_, _, _| run())
    }

    fn checked_with(
        &self,
        root: &Path,
        oid: Option<&str>,
        cancel: &AtomicBool,
        run: impl FnOnce(&dyn Fn() -> bool, &super::recovery::Config, Option<&str>) -> AnalysisOutcome,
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
        // Once we observe a mismatch, even reverting the file cannot make
        // answers collected across two different workspaces safe to install.
        let invalid = std::cell::Cell::new(false);
        let valid = || {
            let matches = !invalid.get()
                && !cancel.load(Ordering::Relaxed)
                && self.matches_checkout(root, cancel, &before, head.as_deref());
            invalid.set(!matches);
            matches
        };
        let mut result = run(&valid, &before, head.as_deref());
        if invalid.get() {
            return incompatible();
        }
        if let AnalysisOutcome::Ready(links) = &mut result {
            if !valid() {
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

    pub(super) fn matches_checkout(
        &self,
        root: &Path,
        cancel: &AtomicBool,
        config: &super::recovery::Config,
        head: Option<&str>,
    ) -> bool {
        self.checkout(root, cancel).as_ref() == Some(config)
            && crate::git::commit_id(root, "HEAD").as_deref() == head
    }

    // Check indexed directories, including newly added files that could change
    // resolution in a byte-identical caller. Never follow checkout symlinks.
    pub(super) fn checkout(
        &self,
        root: &Path,
        cancel: &AtomicBool,
    ) -> Option<BTreeMap<String, String>> {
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
    fn reverting_a_detected_checkout_change_cannot_validate_mixed_links() {
        let source = "fn demo() {}\n";
        let dir = TempDir::with_files("reverted", &[("lib.rs", source)]);
        let jobs = Provider::available(
            &crate::symbols::index_repo(&dir),
            SwiftBuildDescription::Absent,
        );
        let outcome = jobs[0].checked_with(&dir, None, &AtomicBool::default(), |valid, _, _| {
            dir.write("lib.rs", "fn changed() {}");
            assert!(!valid());
            dir.write("lib.rs", source);
            ready()
        });
        assert!(matches!(outcome, AnalysisOutcome::Failed(_)));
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

#[cfg(test)]
mod language_tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn mixed_project_groups_scripts_and_keeps_other_providers_independent() {
        let dir = TempDir::with_files(
            "languages",
            &[
                ("a.ts", "export function run() {}"),
                ("b.tsx", "run()"),
                ("c.js", "run()"),
                ("a.py", "run()"),
                ("A.java", "class A { void f(){run();} }"),
                ("a.go", "package a\nfunc f(){run()}"),
            ],
        );
        let index = crate::symbols::index_repo_cached(&dir, None);
        let jobs = Provider::available(&index, SwiftBuildDescription::Absent);
        assert_eq!(jobs.len(), 4);
        let scripts = jobs
            .iter()
            .find(|p| p.kind.server() == "typescript-language-server")
            .unwrap();
        assert_eq!(scripts.files.len(), 3);
        assert!(
            scripts
                .queries
                .iter()
                .any(|q| q.file == "c.js" && q.name == "run")
        );
        let cancel = AtomicBool::default();
        dir.write("c.js", "other()");
        for job in jobs {
            let result = job.checked(&dir, None, &cancel, || AnalysisOutcome::Ready(vec![]));
            assert_eq!(
                matches!(result, AnalysisOutcome::Failed(_)),
                job.kind.server() == "typescript-language-server"
            );
        }
    }

    #[test]
    fn review_regression_script_inputs_changed_during_indexing() {
        let dir = TempDir::with_files("module-inputs", &[("main.ts", "import './types.mjs'")]);
        let index = crate::symbols::index_repo_cached(&dir, None);
        let provider = Provider::available(&index, SwiftBuildDescription::Absent)
            .pop()
            .unwrap();
        for file in ["types.mts", "types.cts", "types.d.mts", "types.d.cts"] {
            dir.write(file, "export type Id = number");
            let outcome = provider.checked(&dir, None, &AtomicBool::default(), || {
                dir.write(file, "export type Id = string");
                AnalysisOutcome::Ready(vec![])
            });
            assert!(matches!(outcome, AnalysisOutcome::Failed(_)), "{file}");
        }
    }

    fn live_source(lang: &str) -> (&'static str, &'static str) {
        match lang {
            "c" => (
                "main.c",
                "int ping(void){return 1;}\nint main(void){ /* 🐝 */ return ping(); }\n",
            ),
            "cpp" => (
                "main.cpp",
                "int ping(){return 1;}\nint main(){ /* 🐝 */ return ping(); }\n",
            ),
            "csharp" => (
                "Probe.cs",
                "class Probe { static int ping(){return 1;}\nint Read(){ /* 🐝 */ return ping(); } }\n",
            ),
            "kotlin" => (
                "Probe.kt",
                "fun ping(): Int = 1\nfun read(): Int { /* 🐝 */ return ping() }\n",
            ),
            "ruby" => (
                "probe.rb",
                "class Probe\ndef ping\n  1\nend\ndef read\n  '🐝'; ping()\nend\nend\n",
            ),
            "python" => (
                "main.py",
                "def ping():\n    return 1\nprint('🐝', ping())\n",
            ),
            "go" => (
                "main.go",
                "package main\nfunc ping() int {return 1}\nfunc main(){println(\"🐝\", ping())}\n",
            ),
            "java" => (
                "src/Probe.java",
                "class Probe {\nstatic int ping(){return 1;}\nint read(){ String s=\"🐝\"; return ping(); }\n}\n",
            ),
            "typescript" => (
                "main.ts",
                "function ping(): number {return 1;}\nconsole.log('🐝', ping());\n",
            ),
            "javascript" => (
                "main.js",
                "function ping() {return 1;}\nconsole.log('🐝', ping());\n",
            ),
            "swift" => (
                "Sources/Probe/main.swift",
                "func ping() -> Int { 1 }\nprint(\"🐝\", ping())\n",
            ),
            _ => panic!("unknown language"),
        }
    }

    #[test]
    #[ignore = "requires a local server for REVIEWABLE_TEST_LANGUAGE"]
    fn live_language_navigation() {
        let lang = std::env::var("REVIEWABLE_TEST_LANGUAGE").unwrap();
        let (path, src) = live_source(&lang);
        let dir = TempDir::with_files("lsp-live", &[(path, src)]);
        if lang == "csharp" {
            dir.write("Probe.csproj",r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#);
        }
        if lang == "go" {
            dir.write("go.mod", "module example.org/probe\n\ngo 1.22\n");
        }
        if lang == "swift" {
            dir.write("Package.swift","// swift-tools-version: 6.1\nimport PackageDescription\nlet package = Package(name: \"Probe\", targets: [.executableTarget(name: \"Probe\")])\n");
        }
        let mut index = crate::symbols::index_repo_cached(&dir, None);
        let provider = Provider::available(&index, SwiftBuildDescription::Present)
            .pop()
            .expect("language provider");
        let cancel = AtomicBool::default();
        let (result, client) = provider.run(Workspace::Checkout(&dir, None), &cancel, |_| {});
        let AnalysisOutcome::Ready(links) = result else {
            panic!("{result:?}")
        };
        let start = u32::try_from(src.rfind("ping").unwrap()).unwrap();
        let (line, col) = super::super::lsp_position(src, start);
        let client = client.expect("hover worker");
        let (tx, rx) = std::sync::mpsc::channel();
        let ticket = client
            .request(path, line, col, move || {
                let _ = tx.send(());
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(40)).unwrap();
        assert!(
            ticket.text().is_some_and(|text| text.contains("ping")),
            "{:?}",
            ticket.text()
        );
        assert!(
            links.iter().any(|l| l.file == path
                && l.start == start
                && l.target_file == path
                && l.target_line
                    == if matches!(lang.as_str(), "java" | "go" | "ruby") {
                        2
                    } else {
                        1
                    }),
            "{links:?}"
        );
        Arc::try_unwrap(client)
            .expect("sole test client")
            .finish_benchmark();
        index.replace_semantic(provider.kind, links);
        if lang == "ruby" {
            assert!(!dir.join(".ruby-lsp").exists());
        }
        let line_no = line + 1;
        let byte_col = u32::try_from(
            src.lines()
                .nth(crate::idx(line))
                .unwrap()
                .find("ping")
                .unwrap(),
        )
        .unwrap();
        let hit = index
            .resolve_at_byte("ping", path, line_no, byte_col)
            .unwrap();
        assert!(hit.unique && hit.best.is_function());
        assert!(
            index
                .references_for_address(&hit.best.address)
                .unwrap()
                .sites
                .iter()
                .any(|s| s.path == path && s.line == line_no)
        );
    }
}

#[cfg(test)]
mod extended_services {
    use super::*;
    #[test]
    fn each_added_grammar_selects_a_server_and_wire_language() {
        for (grammar, server) in [
            ("c", "clangd"),
            ("cpp", "clangd"),
            ("csharp", "csharp-ls"),
            ("kotlin", "kotlin-language-server"),
            ("ruby", "ruby-lsp"),
        ] {
            let provider = AnalyzerKind::for_grammar(grammar).expect("registered language server");
            assert_eq!(provider.server(), server);
            assert!(AnalyzerKind::standard().any(|kind| kind == provider));
        }
    }
}
