//! Fetch an approved PR into private refs. All subsequent reads use pinned IDs.
use super::cli;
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
pub(crate) struct Target {
    pub number: u64,
    pub branch: String,
    pub head: String,
    pub base: String,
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
        t: &Target,
        cancel: &AtomicBool,
    ) -> Result<(), &'static str> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        if [&t.base, &t.head]
            .iter()
            .any(|id| id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            || gix::validate::reference::name(format!("refs/heads/{}", t.branch).as_str().into())
                .is_err()
        {
            return Err("Invalid PR revision.");
        }
        let repo = gix::open(&self.root).map_err(|_| ACCESS)?;
        let available = |s: &str| super::commit_id(&self.root, s).as_deref() == Some(s);
        let prefix = format!("refs/reviewable/pulls/{}", t.number);
        let specs = [
            format!("+refs/pull/{}/head:{prefix}/head", t.number),
            format!("+refs/heads/{}:{prefix}/base", t.branch),
        ];
        let shallow = repo.is_shallow().map_err(|_| HISTORY)?;
        let complete = available(&t.head) && available(&t.base);
        if !complete
            || (shallow && super::merge_base_commit(&self.root, &t.base, &t.head).is_none())
        {
            let _timer = crate::timing::Stage::worker("fetch");
            if shallow || fetch_native(repo, url, &specs, cancel).is_err() {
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
                .zip([&t.head, &t.base])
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
    ) -> Result<(), &'static str> {
        let repo = gix::open(&self.root).map_err(|_| HISTORY)?;
        for id in ids {
            if super::is_empty_tree(id) {
                continue;
            }
            let mut missing = Vec::new();
            super::oxide::visit_revision_files(
                &self.root,
                id,
                |_| false,
                cancel,
                |_, oid| {
                    if !repo.has_object(oid) {
                        missing.push(oid.to_string());
                    }
                    true
                },
            )
            .map_err(|_| HISTORY)?;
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
        }
        Ok(())
    }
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
        Err(_) => super::cli::name_status(root, before, head, range).map(|(_, files)| files),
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
        let target = Target {
            number: 5,
            branch: "main".into(),
            base: base.clone(),
            head: head.clone(),
        };
        for retention in [Retention::Session, Retention::Persistent] {
            let store = Store::open(&local, retention).unwrap();
            assert!(store.ensure(url, &target, &AtomicBool::new(true)).is_err());
            let mut moved = target.clone();
            moved.head = "1".repeat(40);
            assert_eq!(store.ensure(url, &moved, &cancel), Err(MOVED));
            store.ensure(url, &target, &cancel).unwrap();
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
            store.ensure("unreachable", &target, &cancel).unwrap();
            assert_eq!(store.parent(&base).unwrap(), super::super::EMPTY_TREE_SHA1);
            assert_eq!(store.parent(&head).unwrap(), base);
        }
    }
}
