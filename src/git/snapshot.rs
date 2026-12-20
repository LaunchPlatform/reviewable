//! A bounded listing of regular files at an immutable commit. Never consult
//! the checkout for a missing entry, even if it has the same path.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::GitError;
use super::cli;
use super::oxide;
use crate::worktree::safe_rel;
use crate::worktree::skip_dir;

enum Blob {
    Native(gix::ObjectId),
    Listed(u64),
}

pub(crate) struct RevisionSources<'a> {
    root: &'a Path,
    oid: &'a str,
    cancel: &'a AtomicBool,
    repo: Option<gix::Repository>,
    entries: BTreeMap<String, Blob>,
    pub(crate) truncated: bool,
}

impl RevisionSources<'_> {
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    pub(crate) fn read(&self, path: &str) -> Option<String> {
        self.read_bounded(path, reviewable_model::MAX_FILE_BYTES)
    }

    pub(crate) fn read_bounded(&self, path: &str, limit: u64) -> Option<String> {
        let entry = self.entries.get(path)?;
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let spec = format!("{}:{path}", self.oid);
        let size = match entry {
            Blob::Listed(size) => *size,
            Blob::Native(id) => {
                let repo = self.repo.as_ref()?;
                if let Ok(header) = repo.find_header(*id) {
                    if header.size() > limit {
                        return None;
                    }
                    if let Ok(mut blob) = repo.find_blob(*id) {
                        return super::raw_indexable_text(std::mem::take(&mut blob.data));
                    }
                    header.size()
                } else {
                    let bytes =
                        cli::run_cancellable(self.root, &["cat-file", "-s", &spec], self.cancel)
                            .ok()?;
                    std::str::from_utf8(&bytes)
                        .ok()?
                        .trim()
                        .parse::<u64>()
                        .ok()?
                }
            }
        };
        if size > limit {
            return None;
        }
        let bytes =
            cli::run_cancellable(self.root, &["cat-file", "blob", &spec], self.cancel).ok()?;
        super::raw_indexable_text(bytes)
    }

    // Gitoxide visits subtrees with a stack. Git CLI emits sorted paths.
    // Retain the lexicographically first matching paths for either order.
    fn add(&mut self, path: &str, entry: Blob, limit: usize) {
        if self.entries.len() >= limit {
            self.truncated = true;
            if self
                .entries
                .last_key_value()
                .is_none_or(|(last, _)| path >= last.as_str())
            {
                return;
            }
            self.entries.pop_last();
        }
        self.entries.insert(path.to_owned(), entry);
    }

    fn list_cli(
        &mut self,
        skip_dir: fn(&str) -> bool,
        eligible: impl Fn(&str) -> bool,
        limit: usize,
    ) -> Result<(), GitError> {
        self.entries.clear();
        self.truncated = false;
        let (root, oid, cancel) = (self.root, self.oid, self.cancel);
        cli::visit_revision_files(root, oid, skip_dir, cancel, |path, size| {
            if eligible(path) {
                self.add(path, Blob::Listed(size), limit);
            }
            true
        })
    }
}

pub(crate) fn revision_sources<'a>(
    root: &'a Path,
    oid: &'a str,
    include: impl Fn(&str) -> bool,
    limit: usize,
    cancel: &'a AtomicBool,
) -> Result<RevisionSources<'a>, GitError> {
    list_sources(root, oid, include, limit, cancel, skip_dir)
}

pub(crate) fn provider_sources<'a>(
    root: &'a Path,
    oid: &'a str,
    include: impl Fn(&str) -> bool,
    limit: usize,
    cancel: &'a AtomicBool,
) -> Result<RevisionSources<'a>, GitError> {
    list_sources(root, oid, include, limit, cancel, |_| false)
}

fn list_sources<'a>(
    root: &'a Path,
    oid: &'a str,
    include: impl Fn(&str) -> bool,
    limit: usize,
    cancel: &'a AtomicBool,
    skip_dir: fn(&str) -> bool,
) -> Result<RevisionSources<'a>, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    if !matches!(oid.len(), 40 | 64)
        || !oid
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(GitError::Message("Expected a full commit ID".to_owned()));
    }
    let mut files = RevisionSources {
        root,
        oid,
        cancel,
        repo: None,
        entries: BTreeMap::new(),
        truncated: false,
    };
    if super::is_empty_tree(oid) {
        return Ok(files);
    }
    let eligible = |path: &str| safe_rel(path) && include(path);
    match oxide::visit_revision_files(root, oid, skip_dir, cancel, |path, id| {
        if eligible(path) {
            files.add(path, Blob::Native(id), limit);
        }
        true
    }) {
        Ok(repo) => files.repo = Some(repo),
        Err(GitError::Cancelled) => return Err(GitError::Cancelled),
        Err(_) => files.list_cli(skip_dir, eligible, limit)?,
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::revision_sources;
    use crate::test_support::TempDir;
    use crate::test_support::git;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn native_and_fallback_read_only_regular_files_at_the_pinned_commit() {
        let dir = TempDir::with_files(
            "revision-sources",
            &[
                ("src/with space.rs", "fn first() {}\r\n"),
                ("build/ignored.rs", ""),
            ],
        );
        let oversized = usize::try_from(reviewable_model::MAX_FILE_BYTES).unwrap() + 1;
        dir.write("big.rs", &"x".repeat(oversized));
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "core.autocrlf", "false"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "sources"]);
        let oid = crate::git::commit_id(&dir, "HEAD").unwrap();
        dir.write("src/with space.rs", "fn dirty() {}");
        let cancel = AtomicBool::new(false);
        let mut files = revision_sources(&dir, &oid, |_| true, 2, &cancel).unwrap();
        assert!(!files.truncated);
        assert_eq!(
            files.paths().collect::<Vec<_>>(),
            ["big.rs", "src/with space.rs"]
        );
        for pass in 0..2 {
            if pass == 1 {
                files
                    .list_cli(crate::worktree::skip_dir, |_| true, 2)
                    .unwrap();
                assert_eq!(
                    files.paths().collect::<Vec<_>>(),
                    ["big.rs", "src/with space.rs"]
                );
            }
            assert_eq!(
                files.read("src/with space.rs").as_deref(),
                Some("fn first() {}\r\n")
            );
            assert!(files.read("big.rs").is_none());
            assert!(files.read("build/ignored.rs").is_none());
        }
        assert!(
            revision_sources(&dir, &oid, |_| true, 1, &cancel)
                .unwrap()
                .truncated
        );
    }

    #[test]
    fn both_walkers_keep_the_same_first_paths_when_truncated() {
        let dir = TempDir::with_files(
            "limited-tree",
            &[
                ("a/sub.rs", "a"),
                ("b.rs", "b"),
                ("z.rs", "z"),
                ("z/sub.rs", "z"),
            ],
        );
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "sources"]);
        let oid = crate::git::commit_id(&dir, "HEAD").unwrap();
        let cancel = AtomicBool::new(false);
        let mut files = revision_sources(&dir, &oid, |_| true, 2, &cancel).unwrap();
        assert!(files.truncated);
        assert_eq!(files.paths().collect::<Vec<_>>(), ["a/sub.rs", "b.rs"]);
        files
            .list_cli(crate::worktree::skip_dir, |_| true, 2)
            .unwrap();
        assert!(files.truncated);
        assert_eq!(files.paths().collect::<Vec<_>>(), ["a/sub.rs", "b.rs"]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(files.read("b.rs").is_none());
        assert!(matches!(
            files.list_cli(crate::worktree::skip_dir, |_| true, 2),
            Err(super::GitError::Cancelled)
        ));
    }
}
