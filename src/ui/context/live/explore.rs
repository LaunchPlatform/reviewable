//! Request-local reads of the displayed document and its immutable revision.
use super::{AtomicBool, Ordering, Result, Source, SourceSide, parts};
use crate::ui::pulls::tree::Tree;
use std::fmt::Write as _;
use std::sync::Arc;

pub(in crate::ui::context) struct ReviewFiles {
    pub scope: String,
    pub source: Source,
    pub tree: Option<Arc<Tree>>,
    pub commit: Option<(std::path::PathBuf, String)>,
    pub local: std::sync::OnceLock<Option<Tree>>,
    pub side: SourceSide,
    pub path: String,
    pub line: u32,
}

impl ReviewFiles {
    pub(super) fn capture(
        doc: super::super::Document,
        source: Source,
        tree: Option<Arc<Tree>>,
        range: Option<&super::Range>,
    ) -> Self {
        let side = range.map_or_else(
            || source.whole_side(),
            |r| r.source_side.unwrap_or(SourceSide::After),
        );
        let comparison = doc.view.comparison_side(side);
        let path = if side == SourceSide::Before {
            doc.before_path.unwrap_or(doc.view.path)
        } else {
            doc.view.path
        };
        let commit = doc
            .view
            .endpoints
            .as_ref()
            .filter(|_| doc.view.kind == crate::shell::ViewKind::Diff)
            .map(|ends| {
                (
                    std::path::PathBuf::from(&doc.repo),
                    if side == SourceSide::Before {
                        ends.before_oid.clone()
                    } else {
                        ends.after_oid.clone()
                    },
                )
            });
        let repo = doc
            .view
            .pull
            .as_ref()
            .map_or(doc.repo.as_str(), |p| &p.repository);
        let scope = match comparison {
            Some(source_side) => {
                let (label, revision) = match source_side {
                    SourceSide::Before => ("Before", doc.before_oid.as_deref().unwrap_or_default()),
                    SourceSide::After => ("After", doc.view.requested_head.as_str()),
                };
                let oid = commit.as_ref().map_or(revision, |(_, oid)| oid.as_str());
                format!("{repo} · {label} {oid}")
            }
            None if doc.view.pull.is_some() => {
                format!("{repo} · PR snapshot {}", doc.view.requested_head)
            }
            None => format!("{repo} · working tree"),
        };
        Self {
            scope,
            commit,
            local: std::sync::OnceLock::new(),
            source,
            tree,
            side,
            path,
            line: range.map_or(1, |r| r.start),
        }
    }

    fn snapshot(&self, cancel: &AtomicBool) -> Option<&Tree> {
        // PR trees always belong to the After tree. Local diffs use the exact endpoint below.
        if self.side == SourceSide::After
            && let Some(tree) = self.tree.as_deref()
        {
            return Some(tree);
        }
        let (root, oid) = self.commit.as_ref()?;
        self.local
            .get_or_init(|| crate::ui::pulls::tree::load(oid, root, cancel).ok())
            .as_ref()
    }

    pub(in crate::ui::context) fn read(
        &self,
        path: &str,
        start: u64,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let text;
        let value = if path == "@diff" {
            let Source::Diff(diff) = &self.source else {
                return Ok("No diff in this view.".into());
            };
            text = parts::patch(diff, cancel)?;
            &text
        } else if path == "@file" || path == self.path {
            text = self.source.extract(None, self.side, cancel)?;
            &text
        } else if let Some(file) = self
            .snapshot(cancel)
            .and_then(|tree| tree.sources.get(path))
            .filter(|text| {
                reviewable_ai::explore::eligible(path) && !text.contains("PRIVATE KEY-----")
            })
        {
            file
        } else {
            return Ok("File unavailable in the selected revision.".into());
        };
        let mut out = String::new();
        for (line, n) in value
            .lines()
            .zip(1_u64..)
            .filter(|(_, n)| *n >= start)
            .take(120)
        {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled");
            }
            let _ = writeln!(out, "{n}: {line}");
            if out.len() >= 8192 {
                break;
            }
        }
        Ok(out)
    }

    pub(in crate::ui::context) fn search(
        &self,
        query: &str,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let mut out = String::new();
        let active = self.source.extract(None, self.side, cancel).ok();
        let files = active.as_ref().map(|s| (&self.path, s)).into_iter().chain(
            self.snapshot(cancel)
                .into_iter()
                .flat_map(|t| &t.sources)
                .filter(|(p, text)| {
                    **p != self.path
                        && reviewable_ai::explore::eligible(p)
                        && !text.contains("PRIVATE KEY-----")
                }),
        );
        let mut matches = 0;
        for (path, text) in files {
            for (line, n) in text.lines().zip(1_u64..) {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled");
                }
                if line.contains(query) {
                    let _ = writeln!(out, "{path}:{n}: {line}");
                    matches += 1;
                    if matches == 20 || out.len() >= 8192 {
                        return Ok(out);
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_access_names_the_displayed_file_source() {
        let scope = |doc| ReviewFiles::capture(doc, Source::File(Arc::default()), None, None).scope;
        let mut doc = crate::ui::context::tests::document();
        doc.view.kind = crate::shell::ViewKind::File;
        doc.view.endpoints = None;
        doc.view.requested_head = "unrelated-review-branch".into();
        assert_eq!(scope(doc.clone()), "/repo · working tree");

        doc.view = crate::ui::pulls::State::sample().snapshot().unwrap();
        doc.view.kind = crate::shell::ViewKind::PullDiff(248);
        doc.view.requested_head = "a".repeat(40);
        let pull = doc.view.pull.as_mut().unwrap();
        pull.file = Some(crate::shell::PullFile {
            path: "cache.rs".into(),
            line: 1,
            span: None,
        });
        let expected = format!(
            "{} · PR snapshot {}",
            pull.repository, doc.view.requested_head
        );
        assert_eq!(scope(doc), expected);
    }
}
