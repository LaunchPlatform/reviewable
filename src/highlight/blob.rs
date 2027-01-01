//! Bounded reuse of immutable Git blobs. Only worker threads may initialize
//! entries. The UI only inspects already-published spans with `OnceLock::get`.
use super::{Highlighted, Publisher, highlight_with};
use crate::scope_headers::{Family, Scope, family_for_path};
use reviewable_model::{Cache, Language, ObjectHash, blob_id, for_highlight};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug)]
pub(crate) struct Blob {
    pub(crate) text: String,
    pub(crate) id: String,
    pub(crate) retention: crate::git::review::Retention,
    grammar: Option<&'static str>,
    family: Family,
    tree: OnceLock<tree_sitter::Tree>,
    parse: Mutex<()>,
    colors: OnceLock<Option<Arc<Highlighted>>>,
    scopes: OnceLock<Vec<Scope>>,
}
impl PartialEq for Blob {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.grammar == other.grammar
            && self.family == other.family
            && self.retention == other.retention
    }
}
impl Eq for Blob {}

static RECENT: Mutex<VecDeque<Arc<Blob>>> = Mutex::new(VecDeque::new());

impl Blob {
    pub(crate) fn new(
        path: &str,
        text: String,
        retention: crate::git::review::Retention,
    ) -> Arc<Self> {
        Self::with_hash(path, text, retention, ObjectHash::Sha1)
    }
    pub(crate) fn with_hash(
        path: &str,
        text: String,
        retention: crate::git::review::Retention,
        hash: ObjectHash,
    ) -> Arc<Self> {
        let id = blob_id(text.as_bytes(), hash);
        let grammar = for_highlight(Path::new(path)).map(Language::id);
        let family = family_for_path(path);
        let entry = Arc::new(Self {
            text,
            id,
            retention,
            grammar,
            family,
            tree: OnceLock::new(),
            parse: Mutex::new(()),
            colors: OnceLock::new(),
            scopes: OnceLock::new(),
        });
        if retention == crate::git::review::Retention::Session {
            return entry;
        }
        let mut recent = RECENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let blob = recent
            .iter()
            .position(|b| b == &entry)
            .and_then(|i| recent.remove(i))
            .unwrap_or(entry);
        recent.push_front(Arc::clone(&blob));
        let evicted = if recent.len() > 12 {
            recent.pop_back()
        } else {
            None
        };
        drop(recent);
        drop(evicted);
        blob
    }

    pub(crate) fn existing(id: &str, grammar: &str) -> Option<Arc<Self>> {
        RECENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|b| b.id == id && b.grammar == Some(grammar))
            .cloned()
    }

    pub(crate) fn tree(&self, lang: &dyn Language) -> Option<&tree_sitter::Tree> {
        self.parse_tree(lang, &AtomicBool::default())
    }

    pub(crate) fn parse_tree(
        &self,
        lang: &dyn Language,
        cancel: &AtomicBool,
    ) -> Option<&tree_sitter::Tree> {
        self.parse_from(lang, cancel, None)
    }

    fn parse_from(
        &self,
        lang: &dyn Language,
        cancel: &AtomicBool,
        head: Option<&Self>,
    ) -> Option<&tree_sitter::Tree> {
        if Some(lang.id()) != self.grammar {
            return None;
        }
        if let Some(tree) = self.tree.get() {
            return Some(tree);
        }
        // Only the base depends on the head. Resolve the seed before taking
        // this blob's parse lock, even when concurrent reviews reverse the pair.
        let prepare = std::time::Instant::now();
        let seed = head
            .filter(|b| b != &self && self.grammar == Some("rust") && b.grammar == self.grammar)
            .and_then(|b| {
                super::revision::seed(&b.text, &self.text, || {
                    if b.ready().is_some() && b.tree.get().is_none() {
                        return None;
                    }
                    b.parse_tree(lang, cancel).cloned()
                })
            });
        if head.is_some() {
            crate::timing::record("revision-prepare", prepare);
        }
        let _guard = self
            .parse
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tree) = self.tree.get() {
            return Some(tree);
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        self.build_tree(lang, cancel, seed.as_ref())
    }

    fn build_tree(
        &self,
        lang: &dyn Language,
        cancel: &AtomicBool,
        seed: Option<&tree_sitter::Tree>,
    ) -> Option<&tree_sitter::Tree> {
        let _timer = crate::timing::Stage::worker(if seed.is_some() {
            "parse-incremental"
        } else {
            "parse"
        });
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang.grammar()).ok()?;
        let mut stop = |_: &tree_sitter::ParseState| {
            if cancel.load(Ordering::Relaxed) {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        };
        let options = tree_sitter::ParseOptions::new().progress_callback(&mut stop);
        let tree = parser.parse_with_options(
            &mut |i, _| self.text.as_bytes().get(i..).unwrap_or_default(),
            seed,
            Some(options),
        )?;
        Some(self.tree.get_or_init(|| tree))
    }

    pub(crate) fn ready(&self) -> Option<Arc<Highlighted>> {
        self.colors.get().cloned().flatten()
    }

    pub(crate) fn colors(&self, path: &str) -> Option<Arc<Highlighted>> {
        self.paint(path, &AtomicBool::default(), None, None)
    }

    pub(crate) fn paint(
        &self,
        path: &str,
        cancel: &AtomicBool,
        publisher: Option<Publisher>,
        head: Option<&Self>,
    ) -> Option<Arc<Highlighted>> {
        self.compute(path, cancel, publisher, |lang| {
            self.parse_from(lang, cancel, head)
        })
    }

    // Speculation may race a visible parse but cannot hold its parse lock.
    pub(crate) fn prefetch(&self, path: &str, cancel: &AtomicBool) {
        let _ = self.compute(path, cancel, None, |lang| {
            self.tree
                .get()
                .or_else(|| self.build_tree(lang, cancel, None))
        });
    }

    fn compute<'a>(
        &'a self,
        path: &str,
        cancel: &AtomicBool,
        mut publisher: Option<Publisher>,
        parse: impl FnOnce(&dyn Language) -> Option<&'a tree_sitter::Tree>,
    ) -> Option<Arc<Highlighted>> {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let _timer = crate::timing::Stage::worker(if self.colors.get().is_some() {
            "colors-hit"
        } else {
            "colors"
        });
        if let Some(hit) = self.ready() {
            return Some(hit);
        }
        let lang = for_highlight(Path::new(path))?;
        if Some(lang.id()) != self.grammar {
            return None;
        }
        let disk = (self.retention == crate::git::review::Retention::Persistent)
            .then(Cache::project)
            .flatten()
            .map(|c| cache_path(&c, lang.id(), &self.id));
        if let Some(hit) = disk.as_deref().and_then(|p| read(p, &self.text)) {
            let _hit = crate::timing::Stage::worker("colors-disk-hit");
            return self.colors.get_or_init(|| Some(Arc::new(hit))).clone();
        }
        let tree = parse(lang)?;
        let _query = crate::timing::Stage::worker("queries-and-spans");
        let mut progress = || {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if lang.id() == "rust"
                && let Some(p) = publisher.as_mut()
            {
                p.update(lang, &self.text, tree);
            }
            true
        };
        let result = Arc::new(highlight_with(lang, &self.text, tree, &mut progress)?);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if self.colors.set(Some(Arc::clone(&result))).is_ok()
            && let Some(p) = disk
        {
            queue_write(p, result);
        }
        self.ready()
    }

    pub(crate) fn scopes(&self, cancel: &AtomicBool) -> Option<Vec<Scope>> {
        if let Some(scopes) = self.scopes.get() {
            return Some(scopes.clone());
        }
        let scopes = crate::scope_headers::scan_scopes_with(&self.text, self.family, cancel)?;
        let _ = self.scopes.set(scopes.clone());
        Some(scopes)
    }
}

// Token kinds, never theme colors. Bump the namespace for query or format changes.
fn cache_path(cache: &Cache, grammar: &str, id: &str) -> PathBuf {
    cache
        .root()
        .join("code")
        .join(reviewable_model::cache::FORMAT_VERSION)
        .join("highlights/v1")
        .join(grammar)
        .join(&id[..2])
        .join(format!("{id}.json"))
}
fn read(path: &Path, text: &str) -> Option<Highlighted> {
    let _lookup = crate::timing::Stage::worker("colors-disk-lookup");
    if std::fs::metadata(path).ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let _decode = crate::timing::Stage::worker("colors-decode-validate");
    let colors: Highlighted = serde_json::from_slice(&bytes).ok()?;
    let mut lines = text.split_terminator('\n');
    if colors.source_lines.is_some() {
        return None;
    }
    for spans in &colors.lines {
        let line = lines.next()?;
        let mut previous = 0;
        for span in spans {
            if span.start < previous
                || span.start >= span.end
                || line
                    .get(usize::try_from(span.start).ok()?..usize::try_from(span.end).ok()?)
                    .is_none()
            {
                return None;
            }
            previous = span.end;
        }
    }
    lines.next().is_none().then_some(colors)
}
fn write(path: &Path, colors: &Highlighted) -> std::io::Result<()> {
    use std::io::Write as _;
    let dir = path.parent().expect("cache path has directory");
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec(colors)?)?;
    tmp.persist(path)?;
    Ok(())
}

// Backpressure drops speculative disk writes instead of blocking visible colors.
fn queue_write(path: PathBuf, colors: Arc<Highlighted>) {
    use std::sync::mpsc::{SyncSender, sync_channel};
    type Item = (PathBuf, Arc<Highlighted>);
    static WRITER: OnceLock<Option<SyncSender<Item>>> = OnceLock::new();
    if let Some(tx) = WRITER.get_or_init(|| {
        let (tx, rx) = sync_channel::<Item>(8);
        std::thread::Builder::new()
            .name("highlight-cache".into())
            .spawn(move || {
                let budget = std::env::var("REVIEWABLE_CACHE_BYTES")
                    .ok()
                    .and_then(|s| s.parse().ok());
                for (path, colors) in rx {
                    if write(&path, &colors).is_ok()
                        && let Some(limit) = budget
                        && let Some(cache) = Cache::project()
                    {
                        let _ = cache.with_budget(limit).evict(&[]);
                    }
                }
            })
            .ok()?;
        Some(tx)
    }) {
        let _ = tx.try_send((path, colors));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::review::Retention::{Persistent, Session};

    #[test]
    fn spans_follow_git_identity_and_language_but_review_once_is_private() {
        let text = "fn read_shared_blob() { let a = 42; }\r\n";
        let first = Blob::new("old.rs", text.into(), Persistent);
        let renamed = Blob::new("new.rs", text.into(), Persistent);
        assert!(Arc::ptr_eq(&first, &renamed));
        assert!(!Arc::ptr_eq(
            &first,
            &Blob::new("new.go", text.into(), Persistent)
        ));
        let once = Blob::new("new.rs", text.into(), Session);
        assert!(!Arc::ptr_eq(&first, &once));
        assert_ne!(
            first.id,
            Blob::new("old.rs", text.trim().into(), Session).id
        );
        let colors = once.colors("new.rs").unwrap();
        assert!(Arc::ptr_eq(&colors, &once.ready().unwrap()));
        let tree = once.tree.get().unwrap().root_node().id();
        let index = crate::symbols::SymbolIndex::from_source_file(
            "new.rs",
            &once,
            "abc",
            &AtomicBool::default(),
        );
        assert!(index.symbol_at("new.rs", 1, "read_shared_blob").is_some());
        assert_eq!(tree, once.tree.get().unwrap().root_node().id());
    }

    #[test]
    fn disk_spans_validate_ranges_and_respect_budget() {
        let temp = tempfile::tempdir().unwrap();
        let cache = Cache::open(temp.path()).with_budget(0);
        let blob = Blob::new("a.rs", "fn café() {}\n".into(), Session);
        let path = cache_path(&cache, "rust", &blob.id);
        let colors = blob.colors("a.rs").unwrap();
        write(&path, &colors).unwrap();
        assert_eq!(read(&path, &blob.text).as_ref(), Some(colors.as_ref()));
        assert!(read(&path, "a").is_none());
        std::fs::write(&path, b"truncated").unwrap();
        assert!(read(&path, &blob.text).is_none());
        cache.evict(&[]).unwrap();
        assert!(!path.exists());
    }

    #[test]
    #[ignore = "release performance probe, run with --ignored --nocapture"]
    fn rust_highlight_latency() {
        use std::time::Instant;
        for size in [100_000, 500_000] {
            let line = "pub fn work(a: usize) -> usize { let b = a + 1; b * 2 }\n";
            let text = line.repeat(size / line.len());
            let mut cold = Vec::new();
            let mut warm = Vec::new();
            for _ in 0..20 {
                let blob = Blob::new("probe.rs", text.clone(), Session);
                let start = Instant::now();
                let colors = blob.colors("probe.rs").unwrap();
                cold.push(start.elapsed());
                let start = Instant::now();
                let cached = blob.ready().unwrap();
                warm.push(start.elapsed());
                assert!(Arc::ptr_eq(&colors, &cached));
            }
            cold.sort();
            warm.sort();
            println!(
                "{} bytes, single-side cold p50 {:?} p95 {:?}, in-memory lookup p95 {:?}",
                text.len(),
                cold[9],
                cold[18],
                warm[18]
            );
        }
    }
}

#[test]
fn cancelled_small_parse_leaves_tree_uninitialized() {
    let blob = Blob::new(
        "a.rs",
        "fn f() {}".into(),
        crate::git::review::Retention::Session,
    );
    let lang = for_highlight(Path::new("a.rs")).unwrap();
    assert!(blob.parse_tree(lang, &AtomicBool::new(true)).is_none());
    assert!(blob.tree.get().is_none());
}

#[test]
fn speculative_lookup_cannot_publish_another_grammar() {
    let blob = Blob::new(
        "file.rs",
        "fn a() {}\n".into(),
        crate::git::review::Retention::Session,
    );
    blob.prefetch("file.py", &AtomicBool::default());
    assert!(blob.ready().is_none());
    assert!(blob.tree.get().is_none());
}
