//! Fetch an approved PR into private refs. All subsequent reads use pinned IDs.
use super::cli;
use crate::timing::{Phase, Progress};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Retention {
    #[default]
    Session,
    Persistent,
}

#[derive(Clone)]
pub(crate) struct PrFetchTarget {
    pub number: u64,
    pub base_branch: String,
    pub head_oid: String,
    pub base_oid: String,
}

pub(crate) struct Store {
    pub root: PathBuf,
    temporary: Option<tempfile::TempDir>,
}

const ACCESS: &str = "Could not fetch the PR. Check Git access to the repository and retry.";
const HISTORY: &str =
    "Incomplete review history. Fetch the missing history or deepen the clone and retry.";
pub(crate) const MOVED: &str = "PR changed during fetch. Refresh to retry.";

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(temp) = self.temporary.take() {
            // The last owner can be a tab closing on the UI thread.
            let _ = std::thread::Builder::new()
                .name("review-cleanup".into())
                .spawn(move || drop(temp));
        }
    }
}
impl Store {
    pub(crate) fn open(root: &Path, retention: Retention) -> Result<Self, &'static str> {
        if retention == Retention::Persistent {
            return Ok(Self {
                root: root.to_owned(),
                temporary: None,
            });
        }
        let dir = tempfile::tempdir().map_err(|_| ACCESS)?;
        gix::init_bare(dir.path()).map_err(|_| ACCESS)?;
        let repo = gix::open(root).map_err(|_| ACCESS)?;
        let objects = repo
            .common_dir()
            .join("objects")
            .canonicalize()
            .map_err(|_| ACCESS)?;
        if let Some(path) = objects.to_str().filter(|s| !s.contains(['\n', '\r'])) {
            std::fs::create_dir_all(dir.path().join("objects/info")).map_err(|_| ACCESS)?;
            std::fs::write(
                dir.path().join("objects/info/alternates"),
                format!("{path}\n"),
            )
            .map_err(|_| ACCESS)?;
        }
        Ok(Self {
            root: dir.path().to_owned(),
            temporary: Some(dir),
        })
    }
    pub(crate) fn retention(&self) -> Retention {
        if self.temporary.is_none() {
            Retention::Persistent
        } else {
            Retention::Session
        }
    }

    pub(crate) fn parent(&self, id: &str) -> Result<String, &'static str> {
        let repo = gix::open(&self.root).map_err(|_| HISTORY)?;
        let commit = repo
            .find_commit(gix::ObjectId::from_hex(id.as_bytes()).map_err(|_| HISTORY)?)
            .map_err(|_| HISTORY)?;
        Ok(commit
            .parent_ids()
            .next()
            .map_or_else(|| super::EMPTY_TREE_SHA1.into(), |id| id.to_string()))
    }

    pub(crate) fn ensure(
        &self,
        url: &str,
        t: &PrFetchTarget,
        cancel: &AtomicBool,
        progress: &Progress,
    ) -> Result<(), &'static str> {
        let check = progress.enter(Phase::Checking);
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        if [&t.base_oid, &t.head_oid]
            .iter()
            .any(|id| id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            || gix::validate::reference::name(
                format!("refs/heads/{}", t.base_branch).as_str().into(),
            )
            .is_err()
        {
            return Err("Invalid PR revision.");
        }
        let repo = gix::open(&self.root).map_err(|_| ACCESS)?;
        let available = |s: &str| super::commit_id(&self.root, s).as_deref() == Some(s);
        let prefix = format!("refs/reviewable/pulls/{}", t.number);
        let specs = [
            format!("+refs/pull/{}/head:{prefix}/head", t.number),
            format!("+refs/heads/{}:{prefix}/base", t.base_branch),
        ];
        let shallow = repo.is_shallow().map_err(|_| HISTORY)?;
        let complete = available(&t.head_oid) && available(&t.base_oid);
        if !complete
            || (shallow && super::merge_base_commit(&self.root, &t.base_oid, &t.head_oid).is_none())
        {
            drop(check);
            let _timer = progress.enter(Phase::Fetch);
            let _scope = crate::diagnostics::scope("git", "fetch_pr");
            if shallow || fetch_native(repo, url, &specs, cancel).is_err() {
                if !shallow && !cancel.load(Ordering::Relaxed) {
                    super::fallback();
                }
                let mut args = vec![
                    "fetch",
                    "--no-tags",
                    "--no-prune",
                    "--no-recurse-submodules",
                    "--no-write-fetch-head",
                    "--atomic",
                ];
                if shallow {
                    args.push("--deepen=256");
                }
                args.extend(["--end-of-options", url, &specs[0], &specs[1]]);
                cli::run_cancellable(&self.root, &args, cancel).map_err(|_| ACCESS)?;
            }
            if ["head", "base"]
                .into_iter()
                .zip([&t.head_oid, &t.base_oid])
                .any(|(name, id)| {
                    super::commit_id(&self.root, &format!("{prefix}/{name}")).as_ref() != Some(id)
                })
            {
                return Err(MOVED);
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        Ok(())
    }

    pub(crate) fn prepare_objects(
        &self,
        url: &str,
        ids: &[&str],
        cancel: &AtomicBool,
        progress: &Progress,
    ) -> Result<(), &'static str> {
        let repo = gix::open(&self.root).map_err(|_| HISTORY)?;
        let objects = progress.enter(Phase::Objects);
        let missing = missing_blobs(&repo, ids, cancel)?;
        drop(objects);
        let _fetch = (!missing.is_empty()).then(|| progress.enter(Phase::Fetch));
        for chunk in missing.chunks(128) {
            let mut args = vec![
                "fetch",
                "--no-tags",
                "--no-prune",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--end-of-options",
                url,
            ];
            args.extend(chunk.iter().map(String::as_str));
            cli::run_cancellable(&self.root, &args, cancel).map_err(|_| HISTORY)?;
        }
        Ok(())
    }
}

// Tree IDs describe complete subtrees. Shared directories only need checking
// once per comparison, even after a rename. Recheck on the next request in
// case a partial clone or alternate has lost objects in the meantime.
fn missing_blobs(
    repo: &gix::Repository,
    ids: &[&str],
    cancel: &AtomicBool,
) -> Result<Vec<String>, &'static str> {
    let mut trees = Vec::new();
    for id in ids {
        if !super::is_empty_tree(id) {
            let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(|_| HISTORY)?;
            let commit = repo.find_commit(oid).map_err(|_| HISTORY)?;
            trees.push(commit.tree_id().map_err(|_| HISTORY)?.detach());
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut missing = std::collections::BTreeSet::new();
    while let Some(id) = trees.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        if !seen.insert(id) {
            continue;
        }
        let tree = repo.find_tree(id).map_err(|_| HISTORY)?;
        for entry in tree.iter() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let entry = entry.map_err(|_| HISTORY)?;
            if entry.inner.mode.is_tree() {
                trees.push(entry.object_id());
            } else if entry.inner.mode.is_blob() && !repo.has_object(entry.object_id()) {
                missing.insert(entry.object_id().to_string());
            }
        }
    }
    Ok(missing.into_iter().collect())
}

pub(crate) fn changed_files(
    root: &Path,
    before: &str,
    head: &str,
    cancel: &AtomicBool,
) -> Result<Vec<super::ChangedFile>, super::GitError> {
    let range = super::DiffRange::TwoDot;
    match super::oxide::name_status_with(root, before, head, range, Some(cancel)) {
        Ok((_, files)) => Ok(files),
        Err(_) if cancel.load(Ordering::Relaxed) => Err(super::GitError::Cancelled),
        Err(_) => {
            super::fallback();
            super::cli::name_status(root, before, head, range).map(|(_, files)| files)
        }
    }
}
fn fetch_native(
    mut repo: gix::Repository,
    url: &str,
    specs: &[String; 2],
    cancel: &AtomicBool,
) -> Result<(), ()> {
    repo.committer_or_set_generic_fallback().map_err(|_| ())?;
    let mut remote = repo
        .remote_at_without_url_rewrite(url)
        .map_err(|_| ())?
        .with_fetch_tags(gix::remote::fetch::Tags::None);
    remote
        .replace_refspecs(
            specs.iter().map(String::as_str),
            gix::remote::Direction::Fetch,
        )
        .map_err(|_| ())?;
    let prepare = remote
        .connect(gix::remote::Direction::Fetch)
        .map_err(|_| ())?
        .prepare_fetch(
            gix::progress::Discard,
            gix::remote::ref_map::Options::default(),
        )
        .map_err(|_| ())?;
    prepare
        .receive(gix::progress::Discard, cancel)
        .map_err(|_| ())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, git};

    #[test]
    fn missing_objects_include_both_sides_and_shared_subtrees_once() {
        let dir = TempDir::with_files(
            "missing-review-objects",
            &[("shared/a", "common"), ("b", "before")],
        );
        git(&dir, &["init"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-m", "base"]);
        dir.write("b", "after");
        git(&dir, &["commit", "-am", "head"]);
        let head = crate::git::commit_id(&dir, "HEAD").unwrap();
        let base = crate::git::commit_id(&dir, "HEAD~1").unwrap();
        let repo = gix::open(&*dir).unwrap();
        let ids = [base.as_str(), head.as_str()];
        let cancel = AtomicBool::default();
        assert_eq!(
            missing_blobs(&repo, &ids, &cancel).unwrap(),
            Vec::<String>::new()
        );
        let mut expected = ["HEAD:shared/a", "HEAD~1:b", "HEAD:b"]
            .map(|path| repo.rev_parse_single(path).unwrap().to_string());
        drop(repo);
        expected.sort();
        for oid in &expected {
            let file = dir.join(".git/objects").join(&oid[..2]).join(&oid[2..]);
            std::fs::rename(file, dir.join(oid)).unwrap();
        }
        let repo = gix::open(&*dir).unwrap();
        assert_eq!(missing_blobs(&repo, &ids, &cancel).unwrap(), expected);
        assert!(missing_blobs(&repo, &ids, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn oversized_objects_skip_statistics_and_cancel_does_not_fall_back() {
        let dir = TempDir::new("pr-large");
        git(&dir, &["init"]);
        dir.write("generated.rs", &"a".repeat(1_000_001));
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-m", "generated"]);
        let head = crate::git::commit_id(&dir, "HEAD").unwrap();
        let list =
            |cancel: &AtomicBool| changed_files(&dir, crate::git::EMPTY_TREE_SHA1, &head, cancel);
        let files = list(&AtomicBool::default()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].stat, crate::git::FileStat::Unknown);
        assert_eq!(files[0].hunk_count, 0);
        assert!(matches!(
            list(&AtomicBool::new(true)),
            Err(crate::git::GitError::Cancelled)
        ));
    }

    #[test]
    fn fetch_pull_ref_and_review_offline_without_changing_checkout() {
        let remote = TempDir::with_files("pull-remote", &[("lib.rs", "fn original() {}\n")]);
        git(&remote, &["init", "-b", "main"]);
        git(&remote, &["add", "."]);
        git(&remote, &["commit", "-m", "initial"]);
        let base = crate::git::commit_id(&remote, "HEAD").unwrap();
        let local = TempDir::new("pull-clone");
        let url = remote.to_str().unwrap();
        git(&local, &["clone", url, "."]);
        local.write("lib.rs", "fn dirty() {}");
        remote.write("lib.rs", "fn reviewed() {}\n");
        git(&remote, &["commit", "-am", "edit"]);
        let head = crate::git::commit_id(&remote, "HEAD").unwrap();
        git(&remote, &["update-ref", "refs/pull/5/head", &head]);
        git(&remote, &["update-ref", "refs/heads/main", &base]);
        let cancel = AtomicBool::default();
        let target = PrFetchTarget {
            number: 5,
            base_branch: "main".into(),
            base_oid: base.clone(),
            head_oid: head.clone(),
        };
        for retention in [Retention::Session, Retention::Persistent] {
            let store = Store::open(&local, retention).unwrap();
            assert!(
                store
                    .ensure(url, &target, &AtomicBool::new(true), &Progress::default())
                    .is_err()
            );
            let mut moved = target.clone();
            moved.head_oid = "1".repeat(40);
            let (tx, rx) = std::sync::mpsc::channel();
            assert_eq!(
                store.ensure(url, &moved, &cancel, &Progress(Some(tx))),
                Err(MOVED)
            );
            assert_eq!(
                rx.try_iter().collect::<Vec<_>>(),
                [Phase::Checking, Phase::Fetch]
            );
            store
                .ensure(url, &target, &cancel, &Progress::default())
                .unwrap();
            assert_eq!(crate::git::commit_id(&local, "HEAD"), Some(base.clone()));
            assert_eq!(
                std::fs::read_to_string(local.join("lib.rs")).unwrap(),
                "fn dirty() {}"
            );
            assert_eq!(
                crate::git::show_blob(&store.root, &head, "lib.rs").as_deref(),
                Some("fn reviewed() {}\n")
            );
            assert_eq!(
                crate::git::commit_id(&local, "refs/reviewable/pulls/5/head").is_some(),
                retention == Retention::Persistent
            );
            store
                .ensure("unreachable", &target, &cancel, &Progress::default())
                .unwrap();
            assert_eq!(store.parent(&base).unwrap(), super::super::EMPTY_TREE_SHA1);
            assert_eq!(store.parent(&head).unwrap(), base);
        }
    }
}
