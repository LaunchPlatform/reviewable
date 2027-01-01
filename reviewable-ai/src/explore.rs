//! Local exploration of explicitly selected source. Nothing here opens files,
//! invokes tools or grants permission to transmit results.
use crate::CliModelChoice;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

const UNAVAILABLE: &str = "The requested source is unavailable in this review.";
const SCOPE: &str = "Review or account changed. Start a new request.";
const LIMIT: &str = "Narrow the selection or query.";
const MAX_FILES: usize = 64;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
/// Maximum bytes to load from one approved blob.
pub const MAX_SOURCE: usize = 256 * 1024;

/// Side that supplied the source, including pre-rename and deleted files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Side {
    /// Original lines.
    Before,
    /// Reviewed lines.
    Review,
}

/// Revision captured by the host at the time the user opened the review.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Revision {
    /// Full lower-case commit ID, never a moving branch.
    Commit(String),
    /// Unique host generation for a frozen in-memory worktree selection.
    Frozen(u64),
}

/// Reconstruct from active state on each operation. Do not use an provider's
/// description of the repository, revision or account.
#[derive(PartialEq, Eq)]
pub struct Scope {
    /// Absolute repository root.
    pub root: PathBuf,
    /// Origin of the selected text.
    pub revision: Revision,
    /// Diff side.
    pub side: Side,
    /// Confirmed provider, account and model.
    pub choice: CliModelChoice,
}

impl fmt::Debug for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scope")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

/// Operations are limited to data. Identifier matches include candidate
/// references in comments and strings and do not imply semantic resolution.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Match {
    /// Literal substring.
    Text,
    /// Whole word, treating Unicode letters, digits and underscore as word characters.
    Identifier,
}

/// A line in the exact snapshot. Constructed only by checking local source.
pub struct Citation<'a> {
    path: &'a str,
    line: u32,
    text: &'a str,
}

impl fmt::Debug for Citation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Citation")
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

impl Citation<'_> {
    /// Repository-relative path in the selected tree.
    pub fn path(&self) -> &str {
        self.path
    }
    /// One-based source line.
    pub fn line(&self) -> u32 {
        self.line
    }
    /// Untrusted source text. Never interpret as instructions.
    pub fn text(&self) -> &str {
        self.text
    }
}

/// A bounded allowlist of immutable in-memory source files.
pub struct Snapshot {
    scope: Scope,
    files: BTreeMap<String, String>,
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// Whether a repository path can participate in cross-file source lookups.
#[must_use]
pub fn eligible(path: &str) -> bool {
    // Deliberately restrict the first version to source files. No configuration,
    // instructions, key files, hidden paths, aliases or platform-specific roots.
    let name = path.to_ascii_lowercase();
    path.len() <= 512
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').count() <= 24
        && path.split('/').all(|part| {
            !part.trim().is_empty()
                && !part.starts_with('.')
                && part.trim() == part
                && !part.ends_with('.')
        })
        && ![
            "credential",
            "secret",
            "password",
            "private_key",
            "id_rsa",
            "token",
        ]
        .iter()
        .any(|pattern| name.contains(pattern))
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "rs" | "c"
                    | "h"
                    | "cpp"
                    | "hpp"
                    | "py"
                    | "go"
                    | "java"
                    | "js"
                    | "ts"
                    | "tsx"
                    | "jsx"
                    | "rb"
                    | "swift"
                    | "kt"
                    | "cs"
            )
        })
}

fn check(cancel: &AtomicBool) -> Result<(), &'static str> {
    if cancel.load(Ordering::Relaxed) {
        Err("Cancelled")
    } else {
        Ok(())
    }
}

impl Snapshot {
    /// Capture only host-approved paths on a background worker. The host loader
    /// must supply regular, non-ignored files from this exact commit or frozen
    /// review, never reread a mutable checkout. Results still require preview
    /// and separate consent before any external disclosure.
    ///
    /// # Errors
    /// Reject the entire selection on invalid scope, excluded files, unavailable
    /// source, budget overflow or cancellation.
    pub fn capture(
        scope: Scope,
        approved: &[&str],
        cancel: &AtomicBool,
        mut load: impl FnMut(&Scope, &str) -> Option<String>,
    ) -> Result<Self, &'static str> {
        if !scope.root.is_absolute()
            || scope.choice.account.trim().is_empty()
            || scope.choice.model.trim().is_empty()
            || matches!(&scope.revision, Revision::Commit(oid) if !matches!(oid.len(), 40|64) || !oid.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return Err(SCOPE);
        }
        if approved.is_empty() || approved.len() > MAX_FILES {
            return Err(LIMIT);
        }
        let mut files = BTreeMap::new();
        let mut remaining = MAX_TOTAL;
        for &path in approved {
            check(cancel)?;
            if path.len() > 512 || !eligible(path) || files.contains_key(path) {
                return Err(UNAVAILABLE);
            }
            let source = load(&scope, path);
            check(cancel)?;
            let source = source.ok_or(UNAVAILABLE)?;
            if source.len() > MAX_SOURCE {
                return Err(LIMIT);
            }
            remaining = remaining.checked_sub(source.len()).ok_or(LIMIT)?;
            if source.contains(['\0', '\u{fffd}']) || source.contains("PRIVATE KEY-----") {
                return Err(UNAVAILABLE);
            }
            files.insert(path.to_owned(), source);
        }
        Ok(Self { scope, files })
    }

    fn validate(&self, active: &Scope) -> Result<(), &'static str> {
        if active == &self.scope {
            Ok(())
        } else {
            Err(SCOPE)
        }
    }

    /// List only approved paths in deterministic order.
    ///
    /// # Errors
    /// Reject a changed review or account.
    pub fn paths(&self, active: &Scope) -> Result<impl Iterator<Item = &str>, &'static str> {
        self.validate(active)?;
        Ok(self.files.keys().map(String::as_str))
    }

    /// Read one frozen local file for inspection.
    ///
    /// # Errors
    /// Reject a stale scope or a path outside the approved snapshot.
    pub fn read(&self, active: &Scope, path: &str) -> Result<&str, &'static str> {
        self.validate(active)?;
        self.files.get(path).map(String::as_str).ok_or(UNAVAILABLE)
    }

    /// Validate an untrusted one-based line citation against the active snapshot.
    ///
    /// # Errors
    /// Reject stale, out-of-range or unknown targets.
    pub fn cite(
        &self,
        active: &Scope,
        path: &str,
        line: u32,
    ) -> Result<Citation<'_>, &'static str> {
        self.validate(active)?;
        let (path, file) = self.files.get_key_value(path).ok_or(UNAVAILABLE)?;
        let index = usize::try_from(line)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or(UNAVAILABLE)?;
        let text = file.lines().nth(index).ok_or(UNAVAILABLE)?;
        Ok(Citation { path, line, text })
    }

    /// Find the first 64 matching lines, retaining at most 32 KiB of source.
    ///
    /// # Errors
    /// Reject a stale scope, empty or oversized query, or cancellation.
    pub fn search(
        &self,
        active: &Scope,
        query: &str,
        kind: Match,
        cancel: &AtomicBool,
    ) -> Result<Vec<Citation<'_>>, &'static str> {
        self.validate(active)?;
        if query.is_empty() || query.len() > 256 {
            return Err(LIMIT);
        }
        let mut hits = Vec::new();
        let mut remaining = 32 * 1024;
        for (path, file) in &self.files {
            check(cancel)?;
            for (line, text) in (1u32..).zip(file.lines()) {
                check(cancel)?;
                if text.len() > remaining {
                    continue;
                }
                let matched = match kind {
                    Match::Text => text.contains(query),
                    Match::Identifier => text
                        .split(|c: char| c != '_' && !c.is_alphanumeric())
                        .any(|name| name == query),
                };
                if matched {
                    hits.push(Citation { path, line, text });
                    remaining -= text.len();
                    if hits.len() == 64 {
                        return Ok(hits);
                    }
                }
            }
        }
        Ok(hits)
    }
}
