//! Helpers shared by unit tests.

use std::fs;
use std::ops::Deref;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// A fresh directory under the system temp directory, removed on drop.
///
/// The name carries the process id and a per-process counter, so tests that
/// run in parallel never share a directory.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let serial = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "reviewable-{label}-{}-{serial}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A new directory holding each `(relative path, contents)` pair.
    pub(crate) fn with_files(label: &str, files: &[(&str, &str)]) -> Self {
        let dir = Self::new(label);
        for (rel, contents) in files {
            dir.write(rel, contents);
        }
        dir
    }

    /// Write `contents` at `rel`, creating parent directories.
    pub(crate) fn write(&self, rel: &str, contents: &str) {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Run the `git` binary in `dir` and fail the test when it exits non-zero.
///
/// Commits carry an identity in the environment. A clone does not copy
/// `user.name`, and CI has no global git identity.
pub(crate) fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Collect comparable samples without timing fixture construction or validation.
pub(crate) fn measure<T>(name: &str, mut work: impl FnMut() -> T, check: impl Fn(&T)) {
    use std::io::Write as _;
    let mut samples = [0u128; 7];
    for sample in &mut samples {
        let start = std::time::Instant::now();
        let result = std::hint::black_box(work());
        *sample = start.elapsed().as_micros();
        check(&result);
    }
    samples.sort_unstable();
    writeln!(
        std::io::stdout().lock(),
        "{name} min_us={} median_us={} max_us={}",
        samples[0],
        samples[3],
        samples[6]
    )
    .unwrap();
}
