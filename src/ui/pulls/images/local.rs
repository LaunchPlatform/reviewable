//! Relative media never needs an origin remote or a network fallback.
use super::MAX_IMAGE_BYTES;
use cap_std::fs::Dir;
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::ui::pulls) struct Local {
    root: Arc<Path>,
    revision: Option<gix::ObjectId>,
    path: String,
}

impl Local {
    pub(in crate::ui::pulls) fn new(
        root: &Arc<Path>,
        revision: Option<&str>,
        url: &url::Url,
    ) -> Option<Self> {
        // Decode once, after URL resolution. Encoded separators must not
        // reinterpret URL segments as parent paths, UNC paths or drive names.
        let mut path = String::new();
        for segment in url.path_segments()? {
            let name = percent_encoding::percent_decode_str(segment)
                .decode_utf8()
                .ok()?;
            if name.is_empty()
                || name.contains(['/', '\\', ':'])
                || name.chars().any(char::is_control)
                || name.trim_end_matches(['.', ' ']).is_empty()
                || name
                    .trim_end_matches(['.', ' '])
                    .eq_ignore_ascii_case(".git")
            {
                return None;
            }
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(&name);
        }
        let revision = revision
            .map(|oid| gix::ObjectId::from_hex(oid.as_bytes()))
            .transpose()
            .ok()?;
        Some(Self {
            root: Arc::clone(root),
            revision,
            path,
        })
    }

    pub(super) fn read(&self, cancel: &AtomicBool) -> Option<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let data = if let Some(revision) = self.revision {
            let repo = gix::open(self.root.as_ref()).ok()?;
            let tree = repo.find_commit(revision).ok()?.tree().ok()?;
            let entry = tree.lookup_entry_by_path(&self.path).ok()??;
            if !entry.mode().is_blob()
                || repo.find_header(entry.id()).ok()?.size() > MAX_IMAGE_BYTES
                || cancel.load(Ordering::Relaxed)
            {
                return None;
            }
            std::mem::take(&mut repo.find_blob(entry.id()).ok()?.data)
        } else {
            // Confine the open itself, even if a directory is replaced by a
            // symlink between checking metadata and reading the file.
            let root = Dir::open_ambient_dir(&self.root, cap_std::ambient_authority()).ok()?;
            let meta = root.metadata(&self.path).ok()?;
            if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
                return None;
            }
            let mut reader = root.open(&self.path).ok()?.take(MAX_IMAGE_BYTES + 1);
            let mut bytes = Vec::new();
            let mut chunk = [0; 8192];
            while !cancel.load(Ordering::Relaxed) {
                let count = reader.read(&mut chunk).ok()?;
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            bytes
        };
        (u64::try_from(data.len()).ok()? <= MAX_IMAGE_BYTES && !cancel.load(Ordering::Relaxed))
            .then_some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, git};

    #[test]
    fn preview_reads_the_selected_commit_even_when_the_checkout_has_changed() {
        let root = TempDir::with_files("assets", &[("a b.png", "old")]);
        git(&root, &["init"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "first"]);
        let oid = crate::git::commit_id(&root, "HEAD").unwrap();
        root.write("a b.png", "new");
        let dir = Arc::from(&*root);
        let url = url::Url::parse("https://repo.invalid/a%20b.png?raw=true").unwrap();
        let read = |revision| {
            Local::new(&dir, revision, &url)
                .unwrap()
                .read(&AtomicBool::default())
                .unwrap()
        };
        assert_eq!(read(Some(&oid)), b"old");
        assert_eq!(read(None), b"new");
    }

    #[test]
    fn encoded_separators_and_git_metadata_are_rejected() {
        for path in ["..%2fsecret", "%5C%5Cserver", "C%3A/x", "%2egit/config"] {
            let url = url::Url::parse(&format!("https://repo.invalid/{path}")).unwrap();
            assert!(
                Local::new(&Arc::from(Path::new(".")), None, &url).is_none(),
                "{path}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn worktree_symlinks_cannot_escape_the_repository() {
        let dir = TempDir::with_files("links", &[("outside", "private"), ("repo/doc.md", "")]);
        let root = dir.join("repo");
        std::os::unix::fs::symlink("../outside", root.join("image.png")).unwrap();
        let url = url::Url::parse("https://repo.invalid/image.png").unwrap();
        let local = Local::new(&Arc::from(root), None, &url).unwrap();
        assert!(local.read(&AtomicBool::default()).is_none());
    }
}
