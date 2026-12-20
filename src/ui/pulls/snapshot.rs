//! Resolve PR metadata to immutable local comparisons on the request worker.
use super::{Changes, Failure, Pull, Revisions, github};
use crate::git::{
    self,
    review::{Store, Target},
};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

impl From<&Pull> for Target {
    fn from(p: &Pull) -> Self {
        Self {
            number: p.number,
            branch: p.base.clone(),
            base: p.base_oid.clone(),
            head: p.head.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Checkout {
    pub root: PathBuf,
    pub retention: crate::git::review::Retention,
    pub target: Option<Target>,
    pub store: Option<Arc<Store>>,
}

fn error(s: &str) -> Failure {
    Failure::Message(s.to_owned())
}

impl Checkout {
    pub(super) fn changes(
        &self,
        repo: &str,
        target: &Target,
        selection: Option<(Option<&str>, &str)>,
        cancel: &AtomicBool,
    ) -> Result<Changes, Failure> {
        let url = github::fetch_url(&self.root, repo).ok_or(Failure::NoRemote)?;
        let store = match &self.store {
            Some(s) if s.retention() == self.retention => Arc::clone(s),
            _ => Arc::new(Store::open(&self.root, self.retention).map_err(error)?),
        };
        store.ensure(&url, target, cancel).map_err(error)?;
        let (base, head) = selection.unwrap_or((Some(&target.base), &target.head));
        compare(store, &url, base, head, cancel)
    }
}

pub(super) fn compare(
    store: Arc<Store>,
    url: &str,
    base: Option<&str>,
    head: &str,
    cancel: &AtomicBool,
) -> Result<Changes, Failure> {
    for oid in base.into_iter().chain([head]) {
        if oid.len() != 40 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(error("Invalid comparison revision."));
        }
    }
    let root = &store.root;
    let before = match base {
        Some(base) => git::merge_base_commit(root, base, head)
            .ok_or_else(|| error("No merge base available. Fetch more history and retry."))?,
        None => store.parent(head).map_err(error)?,
    };
    store
        .prepare_objects(url, &[&before, head], cancel)
        .map_err(error)?;
    let files = git::compare_commits(root, &before, head)
        .map_err(|e| error(&e.to_string()))?
        .files;
    let hunks = files
        .iter()
        .enumerate()
        .flat_map(|(i, f)| (0..f.hunk_count).map(move |h| (i, h)))
        .collect();
    Ok(Changes {
        revisions: Revisions {
            base: before,
            head: head.into(),
            store: Some(store),
        },
        patches: vec![super::Center::None; files.len()],
        files,
        hunks,
        ..Default::default()
    })
}

#[test]
fn local_target_prepares_and_paints_with_no_api_or_checkout_reads() {
    use crate::test_support::{TempDir, git};
    let dir = TempDir::with_files("pinned-pr", &[("lib.rs", "fn original() {}\n")]);
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "original"]);
    let base = git::commit_id(&dir, "HEAD").unwrap();
    dir.write("lib.rs", "fn reviewed() {}\n");
    git(&dir, &["commit", "-am", "head"]);
    let head = git::commit_id(&dir, "HEAD").unwrap();
    git(
        &dir,
        &["remote", "add", "origin", "git@github.com:org/main.git"],
    );
    dir.write("lib.rs", "fn dirty() {}\n");
    let target = Target {
        number: 3,
        branch: "main".into(),
        base,
        head,
    };
    for retention in [
        git::review::Retention::Persistent,
        git::review::Retention::Session,
    ] {
        let checkout = Checkout {
            root: dir.to_path_buf(),
            retention,
            ..Default::default()
        };
        let cancel = AtomicBool::default();
        let changes = checkout
            .changes("org/main", &target, None, &cancel)
            .unwrap();
        assert_eq!(changes.files.len(), 1);
        let (center, base) =
            super::document::document(changes.revisions, &changes.files[0], &cancel).unwrap();
        assert_eq!(base, target.base);
        let super::Center::Diff { parsed, .. } = center else {
            panic!("missing document")
        };
        let sources = parsed.sources.as_ref().unwrap();
        assert_eq!(sources.old.as_ref().unwrap().text, "fn original() {}\n");
        let after = sources.new.as_ref().unwrap();
        assert_eq!(after.text, "fn reviewed() {}\n");
        assert_eq!(after.retention, retention);
        assert!(after.colors("lib.rs").is_some());
    }
}
