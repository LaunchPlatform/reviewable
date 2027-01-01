//! Project search over the working tree or an immutable review snapshot.
//!
//! Walks the repository root (skipping VCS and common build directories,
//! symlinks, binary files, and oversized files), supports case sensitivity,
//! whole-word matching, and comma-separated include/exclude globs, reports
//! live progress, and honors cooperative cancellation.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::worktree::rel_slash;
use crate::worktree::skip_dir;

/// Maximum bytes read per file during project search (1 MB, matching worktree loads).
const MAX_FILE_BYTES: u64 = 1_000_000;
/// Maximum candidate files collected per search.
const MAX_FILES: usize = 20_000;
/// Maximum total matches returned per search so huge queries stay responsive.
const MAX_MATCHES: usize = 10_000;
/// Maximum characters kept in a single match preview snippet.
const MAX_PREVIEW_CHARS: usize = 140;
/// Characters of context kept before the match when windowing a long line.
const PREVIEW_LEAD_CONTEXT: usize = 24;
/// Minimum files scanned between progress callbacks.
const PROGRESS_FILE_STRIDE: usize = 24;

/// Whether project search requires exact case or folds ASCII letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MatchCase {
    /// Fold ASCII uppercase and lowercase letters.
    #[default]
    Insensitive,
    /// Require exact character equality.
    Sensitive,
}

impl MatchCase {
    /// Toggles between case-insensitive and case-sensitive matching.
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::Insensitive => Self::Sensitive,
            Self::Sensitive => Self::Insensitive,
        }
    }
}

/// Whether project search matches substrings anywhere or only on word boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MatchWord {
    /// Match anywhere inside a line.
    #[default]
    Any,
    /// Match only at word boundaries (`alphanumeric` / `_`).
    WholeWord,
}

impl MatchWord {
    /// Toggles between substring and whole-word matching.
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::Any => Self::WholeWord,
            Self::WholeWord => Self::Any,
        }
    }
}

/// Parameters for one project-wide search run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SearchQuery {
    /// Literal query string to search for.
    pub(crate) text: String,
    /// Case sensitivity mode.
    pub(crate) case: MatchCase,
    /// Whole-word boundary mode.
    pub(crate) word: MatchWord,
    /// Comma-separated file/path globs to include (empty means all files).
    pub(crate) include: String,
    /// Comma-separated file/path globs to exclude.
    pub(crate) exclude: String,
}

/// One matched occurrence inside a file line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchMatch {
    /// 1-based line number in the file.
    pub(crate) line: u32,
    /// Inclusive start offset in Unicode scalar values within the full source line.
    pub(crate) start: usize,
    /// Exclusive end offset in Unicode scalar values within the full source line.
    pub(crate) end: usize,
    /// Trimmed or windowed line preview ready for sidebar display.
    pub(crate) preview: String,
    /// Inclusive byte offset of the match inside `preview`.
    preview_byte_start: usize,
    /// Exclusive byte offset of the match inside `preview`.
    preview_byte_end: usize,
}

impl SearchMatch {
    /// Builds a [`SearchMatch`] from a full source line and Unicode char span `[start, end)`.
    pub(crate) fn from_line(line: u32, line_text: &str, start: usize, end: usize) -> Self {
        let (preview, preview_byte_start, preview_byte_end) = build_preview(line_text, start, end);
        Self {
            line,
            start,
            end,
            preview,
            preview_byte_start,
            preview_byte_end,
        }
    }

    /// Splits `preview` into `(before, matched, after)` slices around the hit.
    pub(crate) fn preview_parts(&self) -> (&str, &str, &str) {
        let start = self.preview_byte_start.min(self.preview.len());
        let end = self.preview_byte_end.clamp(start, self.preview.len());
        let before = self.preview.get(..start).unwrap_or("");
        let matched = self.preview.get(start..end).unwrap_or("");
        let after = self.preview.get(end..).unwrap_or("");
        (before, matched, after)
    }
}

/// All matches found in one project file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileSearchResults {
    /// Repo-relative slash-separated path.
    pub(crate) path: String,
    /// Matches ordered by line number, then start column.
    pub(crate) matches: Vec<SearchMatch>,
}

/// Aggregated results of one project-wide search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectSearchResults {
    /// Files containing at least one match, sorted by relative path.
    pub(crate) files: Vec<FileSearchResults>,
    /// Total match count across all files.
    pub(crate) total_matches: usize,
    /// Number of candidate files scanned.
    pub(crate) files_scanned: usize,
    /// True when the file cap or match cap stopped the search early.
    pub(crate) truncated: bool,
}

/// Stage reported to the progress UI while a search is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchStage {
    /// Walking the repository tree to collect candidate files.
    Collecting,
    /// Reading and searching collected files.
    Scanning,
}

/// Progress snapshot emitted periodically from [`search_project_with_progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchProgress {
    /// Active phase of the search.
    pub(crate) stage: SearchStage,
    /// Files scanned so far (or collected during [`SearchStage::Collecting`]).
    pub(crate) scanned: usize,
    /// Total candidate files once collection completes.
    pub(crate) total: Option<usize>,
    /// Total matches found so far.
    pub(crate) matches: usize,
}

/// Outcome of a cancellable project search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchOutcome {
    /// Search finished (or reached its match/file cap).
    Ready(ProjectSearchResults),
    /// Search stopped early because the caller requested cancellation.
    Cancelled,
}

/// Runs a project-wide search over `root` while reporting progress and checking `cancel`.
pub(crate) fn search_project_with_progress<F>(
    root: &Path,
    query: &SearchQuery,
    cancel: &AtomicBool,
    mut report: F,
) -> SearchOutcome
where
    F: FnMut(SearchProgress),
{
    if query.text.is_empty() {
        return SearchOutcome::Ready(ProjectSearchResults::default());
    }
    if cancel.load(Ordering::Relaxed) {
        return SearchOutcome::Cancelled;
    }

    let filters = PathFilters::parse(&query.include, &query.exclude);
    let mut candidates = Vec::new();
    let mut truncated = false;

    report(SearchProgress {
        stage: SearchStage::Collecting,
        scanned: 0,
        total: None,
        matches: 0,
    });

    if !collect_files(
        root,
        root,
        &filters,
        cancel,
        &mut candidates,
        &mut truncated,
    ) {
        return SearchOutcome::Cancelled;
    }

    candidates.sort_by(|left, right| left.rel.cmp(&right.rel));
    let mut outcome = scan(
        candidates.iter().map(|c| (c.rel.as_str(), c.abs.as_path())),
        query,
        cancel,
        report,
        read_searchable_text,
    );
    if let SearchOutcome::Ready(results) = &mut outcome {
        results.truncated |= truncated;
    }
    outcome
}

pub(crate) fn search_review(
    sources: &std::collections::BTreeMap<String, String>,
    query: &SearchQuery,
    cancel: &AtomicBool,
    report: impl FnMut(SearchProgress),
) -> SearchOutcome {
    if query.text.is_empty() {
        return SearchOutcome::Ready(ProjectSearchResults::default());
    }
    let filters = PathFilters::parse(&query.include, &query.exclude);
    let mut candidates = Vec::new();
    for (path, source) in sources {
        if cancel.load(Ordering::Relaxed) {
            return SearchOutcome::Cancelled;
        }
        if filters.matches_file(path)
            && !path
                .match_indices('/')
                .any(|(i, _)| filters.excludes_dir(&path[..i]))
        {
            candidates.push((path.as_str(), source.as_str()));
        }
    }
    scan(candidates.into_iter(), query, cancel, report, Some)
}

fn scan<'a, T, S: AsRef<str>>(
    candidates: impl ExactSizeIterator<Item = (&'a str, T)>,
    query: &SearchQuery,
    cancel: &AtomicBool,
    mut report: impl FnMut(SearchProgress),
    read: impl Fn(T) -> Option<S>,
) -> SearchOutcome {
    let mut truncated = false;
    let total = candidates.len();
    let matcher = LineMatcher::new(&query.text, query.case, query.word);

    report(SearchProgress {
        stage: SearchStage::Scanning,
        scanned: 0,
        total: Some(total),
        matches: 0,
    });

    let mut files = Vec::new();
    let mut total_matches = 0usize;
    let mut files_scanned = 0usize;
    let mut last_report = Instant::now();

    for (path, candidate) in candidates {
        if cancel.load(Ordering::Relaxed) {
            return SearchOutcome::Cancelled;
        }
        files_scanned += 1;

        if let Some(text) = read(candidate) {
            let remaining = MAX_MATCHES.saturating_sub(total_matches);
            let (file_matches, hit_cap) = matcher.search_text(text.as_ref(), remaining);
            if !file_matches.is_empty() {
                total_matches += file_matches.len();
                files.push(FileSearchResults {
                    path: path.to_owned(),
                    matches: file_matches,
                });
            }
            if hit_cap || total_matches >= MAX_MATCHES {
                truncated = true;
                break;
            }
        }

        if files_scanned.is_multiple_of(PROGRESS_FILE_STRIDE)
            || last_report.elapsed().as_millis() >= 50
        {
            last_report = Instant::now();
            report(SearchProgress {
                stage: SearchStage::Scanning,
                scanned: files_scanned,
                total: Some(total),
                matches: total_matches,
            });
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return SearchOutcome::Cancelled;
    }

    SearchOutcome::Ready(ProjectSearchResults {
        files,
        total_matches,
        files_scanned,
        truncated,
    })
}

/// Runs a non-cancelled search synchronously (intended for tests).
#[cfg(test)]
pub(crate) fn search_project(root: &Path, query: &SearchQuery) -> ProjectSearchResults {
    let cancel = AtomicBool::new(false);
    match search_project_with_progress(root, query, &cancel, |_| {}) {
        SearchOutcome::Ready(results) => results,
        SearchOutcome::Cancelled => ProjectSearchResults::default(),
    }
}

struct CandidateFile {
    rel: String,
    abs: PathBuf,
}

/// Walks `dir`, collecting non-symlink files matching `filters`. Returns `false` if cancelled.
fn collect_files(
    root: &Path,
    dir: &Path,
    filters: &PathFilters,
    cancel: &AtomicBool,
    out: &mut Vec<CandidateFile>,
    truncated: &mut bool,
) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    if out.len() >= MAX_FILES {
        *truncated = true;
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if out.len() >= MAX_FILES {
            *truncated = true;
            return true;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rel) = rel_slash(root, &path) else {
            continue;
        };
        if meta.is_dir() {
            if skip_dir(&name) || filters.excludes_dir(&rel) {
                continue;
            }
            if !collect_files(root, &path, filters, cancel, out, truncated) {
                return false;
            }
        } else if meta.is_file() && filters.matches_file(&rel) {
            out.push(CandidateFile { rel, abs: path });
        }
    }
    true
}

/// Reads a text file under [`MAX_FILE_BYTES`], returning `None` for binary or oversized files.
fn read_searchable_text(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_FILE_BYTES) || bytes.contains(&0) {
        return None;
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}

struct LineMatcher {
    needle: String,
    needle_chars: Vec<char>,
    case: MatchCase,
    word: MatchWord,
    ascii: bool,
    first_is_word: bool,
    last_is_word: bool,
}

impl LineMatcher {
    fn new(query: &str, case: MatchCase, word: MatchWord) -> Self {
        let needle_chars: Vec<char> = query.chars().collect();
        let first_is_word = needle_chars.first().is_some_and(|ch| is_word_char(*ch));
        let last_is_word = needle_chars.last().is_some_and(|ch| is_word_char(*ch));
        Self {
            needle: query.to_owned(),
            needle_chars,
            case,
            word,
            ascii: query.is_ascii(),
            first_is_word,
            last_is_word,
        }
    }

    fn search_text(&self, text: &str, max_matches: usize) -> (Vec<SearchMatch>, bool) {
        if self.needle_chars.is_empty() || max_matches == 0 {
            return (Vec::new(), max_matches == 0);
        }
        // Fast whole-file skip for exact-case queries.
        if self.case == MatchCase::Sensitive && !text.contains(&self.needle) {
            return (Vec::new(), false);
        }
        if self.ascii && !ascii_contains(text.as_bytes(), self.needle.as_bytes(), self.case) {
            return (Vec::new(), false);
        }

        let mut matches = Vec::new();
        let mut hit_cap = false;

        for (index, raw_line) in text.split('\n').enumerate() {
            let line_text = raw_line.trim_end_matches('\r');
            if line_text.is_empty() {
                continue;
            }
            if !self.line_might_match(line_text) {
                continue;
            }
            let Ok(line_no) = u32::try_from(index).map(|n| n.saturating_add(1)) else {
                break;
            };
            let hits = self.find_in_line(line_text);
            for (start, end) in hits {
                if matches.len() >= max_matches {
                    hit_cap = true;
                    break;
                }
                matches.push(SearchMatch::from_line(line_no, line_text, start, end));
            }
            if hit_cap {
                break;
            }
        }

        (matches, hit_cap)
    }

    fn line_might_match(&self, line: &str) -> bool {
        if self.case == MatchCase::Sensitive {
            line.contains(&self.needle)
        } else if self.ascii {
            ascii_contains(line.as_bytes(), self.needle.as_bytes(), self.case)
        } else {
            true
        }
    }

    fn find_in_line(&self, text: &str) -> Vec<(usize, usize)> {
        let hay: Vec<char> = text.chars().collect();
        let needle_len = self.needle_chars.len();
        if needle_len == 0 || needle_len > hay.len() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        let mut index = 0usize;
        while index + needle_len <= hay.len() {
            let matched = hay[index..index + needle_len]
                .iter()
                .zip(&self.needle_chars)
                .all(|(left, right)| same_char(*left, *right, self.case));
            if matched {
                let end = index + needle_len;
                let word_ok = match self.word {
                    MatchWord::Any => true,
                    MatchWord::WholeWord => {
                        let left_ok =
                            !self.first_is_word || index == 0 || !is_word_char(hay[index - 1]);
                        let right_ok =
                            !self.last_is_word || end == hay.len() || !is_word_char(hay[end]);
                        left_ok && right_ok
                    }
                };
                if word_ok {
                    hits.push((index, end));
                    index = end;
                    continue;
                }
            }
            index += 1;
        }
        hits
    }
}

fn ascii_contains(hay: &[u8], needle: &[u8], case: MatchCase) -> bool {
    if needle.is_empty() || needle.len() > hay.len() {
        return false;
    }
    match case {
        MatchCase::Sensitive => hay.windows(needle.len()).any(|window| window == needle),
        MatchCase::Insensitive => {
            let first = needle[0];
            let mut idx = 0usize;
            let limit = hay.len() - needle.len();
            while idx <= limit {
                if hay[idx].eq_ignore_ascii_case(&first)
                    && hay[idx..idx + needle.len()].eq_ignore_ascii_case(needle)
                {
                    return true;
                }
                idx += 1;
            }
            false
        }
    }
}

fn same_char(left: char, right: char, case: MatchCase) -> bool {
    match case {
        MatchCase::Sensitive => left == right,
        MatchCase::Insensitive => left.eq_ignore_ascii_case(&right),
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Builds a trimmed/windowed single-line preview around char range `[start, end)`.
///
/// Returns `(preview, match_byte_start, match_byte_end)` where byte offsets are
/// guaranteed to lie on UTF-8 character boundaries inside `preview`.
fn build_preview(line: &str, start: usize, end: usize) -> (String, usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    let total = chars.len();
    let match_start = start.min(total);
    let match_end = end.clamp(match_start, total);

    // Strip leading whitespace unless it overlaps the match itself.
    let leading_ws = chars
        .iter()
        .take(match_start)
        .take_while(|ch| ch.is_whitespace())
        .count();

    let mut slice_start = leading_ws;
    let mut prefix_ellipsis = false;
    if match_start.saturating_sub(slice_start) > PREVIEW_LEAD_CONTEXT
        && total.saturating_sub(slice_start) > MAX_PREVIEW_CHARS
    {
        slice_start = match_start.saturating_sub(PREVIEW_LEAD_CONTEXT);
        prefix_ellipsis = slice_start > leading_ws;
    }

    let mut slice_end = (slice_start + MAX_PREVIEW_CHARS).min(total);
    if slice_end < match_end {
        slice_end = match_end.min(slice_start + MAX_PREVIEW_CHARS);
    }
    let suffix_ellipsis = slice_end < total;

    let mut preview = String::new();
    if prefix_ellipsis {
        preview.push('…');
    }

    let mut byte_start = preview.len();
    let mut byte_end = preview.len();
    for (offset, ch) in chars[slice_start..slice_end].iter().enumerate() {
        let abs = slice_start + offset;
        if abs == match_start {
            byte_start = preview.len();
        }
        if *ch == '\t' {
            preview.push(' ');
        } else {
            preview.push(*ch);
        }
        if abs + 1 == match_end {
            byte_end = preview.len();
        }
    }
    if match_start >= slice_end {
        byte_start = preview.len();
        byte_end = preview.len();
    } else if match_end >= slice_end {
        byte_end = preview.len();
    }

    if suffix_ellipsis {
        preview.push('…');
    }

    (preview, byte_start, byte_end)
}

#[derive(Debug, Default)]
struct PathFilters {
    include: Vec<GlobPattern>,
    exclude: Vec<GlobPattern>,
}

impl PathFilters {
    fn parse(include: &str, exclude: &str) -> Self {
        Self {
            include: parse_patterns(include),
            exclude: parse_patterns(exclude),
        }
    }

    fn matches_file(&self, rel: &str) -> bool {
        if !self.include.is_empty() && !self.include.iter().any(|pat| pat.matches_file(rel)) {
            return false;
        }
        !self.exclude.iter().any(|pat| pat.matches_file(rel))
    }

    fn excludes_dir(&self, rel: &str) -> bool {
        self.exclude.iter().any(|pat| pat.matches_dir(rel))
    }
}

#[derive(Debug)]
struct GlobPattern {
    raw: String,
    has_slash: bool,
    has_glob: bool,
}

fn parse_patterns(input: &str) -> Vec<GlobPattern> {
    input
        .split(',')
        .filter_map(|part| {
            let normalized = part
                .trim()
                .replace('\\', "/")
                .trim_start_matches("./")
                .trim_start_matches('/')
                .trim_end_matches('/')
                .to_owned();
            if normalized.is_empty() {
                return None;
            }
            let has_slash = normalized.contains('/');
            let has_glob = normalized.contains('*') || normalized.contains('?');
            Some(GlobPattern {
                raw: normalized,
                has_slash,
                has_glob,
            })
        })
        .collect()
}

impl GlobPattern {
    fn matches_file(&self, rel: &str) -> bool {
        if self.has_slash {
            if self.has_glob {
                return glob_match(&self.raw, rel);
            }
            return rel == self.raw
                || rel
                    .strip_prefix(&self.raw)
                    .is_some_and(|rest| rest.starts_with('/'));
        }

        let file_name = rel.rsplit('/').next().unwrap_or(rel);
        if self.has_glob {
            glob_match(&self.raw, file_name) || glob_match(&self.raw, rel)
        } else {
            file_name == self.raw
                || rel == self.raw
                || rel.split('/').any(|segment| segment == self.raw)
        }
    }

    fn matches_dir(&self, rel: &str) -> bool {
        if self.has_slash {
            if self.has_glob {
                let probe = format!("{rel}/_");
                return glob_match(&self.raw, rel) || glob_match(&self.raw, &probe);
            }
            return rel == self.raw
                || rel
                    .strip_prefix(&self.raw)
                    .is_some_and(|rest| rest.starts_with('/'));
        }
        let dir_name = rel.rsplit('/').next().unwrap_or(rel);
        if self.has_glob {
            glob_match(&self.raw, dir_name)
        } else {
            dir_name == self.raw
        }
    }
}

/// Glob matching supporting `*` (non-`/`), `**` (including `/`), and `?` (single non-`/`).
fn glob_match(pattern: &str, text: &str) -> bool {
    let pat_chars: Vec<char> = pattern.chars().collect();
    let target_chars: Vec<char> = text.chars().collect();
    glob_match_dp(&pat_chars, &target_chars)
}

fn glob_match_dp(pat: &[char], txt: &[char]) -> bool {
    let m = pat.len();
    let n = txt.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;

    let mut i = 0usize;
    while i < m {
        curr.fill(false);
        let is_double_star = pat[i] == '*' && i + 1 < m && pat[i + 1] == '*';
        if is_double_star {
            // `**/` can also match zero directory segments.
            let consumes_slash = i + 2 < m && pat[i + 2] == '/';
            curr[0] = prev[0];
            for j in 0..n {
                curr[j + 1] = prev[j + 1] || curr[j];
            }
            if consumes_slash {
                // Allow matching zero segments (skip `**/`) or consuming up to a `/`.
                let mut next_prev = prev.clone();
                for j in 0..n {
                    if txt[j] == '/' && curr[j] {
                        next_prev[j + 1] = true;
                    }
                }
                prev = next_prev;
                i += 3;
            } else {
                std::mem::swap(&mut prev, &mut curr);
                i += 2;
            }
            continue;
        }

        let ch = pat[i];
        if ch == '*' {
            curr[0] = prev[0];
            for j in 0..n {
                curr[j + 1] = prev[j + 1] || (txt[j] != '/' && curr[j]);
            }
        } else {
            for j in 0..n {
                let matched = if ch == '?' {
                    txt[j] != '/'
                } else {
                    txt[j] == ch
                };
                if matched {
                    curr[j + 1] = prev[j];
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
        i += 1;
    }

    prev[n]
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;

    use crate::test_support::TempDir;

    use super::MatchCase;
    use super::MatchWord;
    use super::SearchOutcome;
    use super::SearchQuery;
    use super::SearchStage;
    use super::build_preview;
    use super::glob_match;
    use super::search_project;
    use super::search_project_with_progress;

    #[test]
    fn searches_whole_project_groups_by_sorted_file_and_skips_build_and_binary_files() {
        let dir = TempDir::with_files(
            "project-search-basic",
            &[
                ("src/b.rs", "fn beta() {\n    let target = 1;\n}\n"),
                ("src/a.rs", "let TARGET = target + 2;\n"),
                ("README.md", "Project Target guide\n"),
                ("target/generated.rs", "let target = 99;\n"),
                ("node_modules/pkg/index.js", "const target = 1;\n"),
                (".git/config", "target = ignored\n"),
            ],
        );
        fs::write(dir.join("assets.bin"), b"prefix\0target\0suffix").unwrap();

        let query = SearchQuery {
            text: "target".to_owned(),
            ..SearchQuery::default()
        };
        let results = search_project(&dir, &query);
        let paths: Vec<&str> = results
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["README.md", "src/a.rs", "src/b.rs"]);
        assert_eq!(results.total_matches, 4);
        assert!(!results.truncated);

        let a_hits = &results.files[1].matches;
        assert_eq!(a_hits.len(), 2);
        assert_eq!((a_hits[0].line, a_hits[0].start, a_hits[0].end), (1, 4, 10));
        assert_eq!(
            a_hits[0].preview_parts(),
            ("let ", "TARGET", " = target + 2;")
        );
        assert_eq!(
            (a_hits[1].line, a_hits[1].start, a_hits[1].end),
            (1, 13, 19)
        );
        assert_eq!(
            a_hits[1].preview_parts(),
            ("let TARGET = ", "target", " + 2;")
        );
    }

    #[test]
    fn respects_case_sensitivity_and_whole_word_boundaries() {
        let dir = TempDir::with_files(
            "project-search-opts",
            &[(
                "src/lib.rs",
                "let foo = 1;\nlet Foo = 2;\nlet foobar = foo_bar + bar_foo;\nfn call(foo: i32) {}\n",
            )],
        );

        let sensitive = search_project(
            &dir,
            &SearchQuery {
                text: "Foo".to_owned(),
                case: MatchCase::Sensitive,
                word: MatchWord::Any,
                ..SearchQuery::default()
            },
        );
        assert_eq!(sensitive.total_matches, 1);
        assert_eq!(sensitive.files[0].matches[0].line, 2);

        let whole_word = search_project(
            &dir,
            &SearchQuery {
                text: "foo".to_owned(),
                case: MatchCase::Insensitive,
                word: MatchWord::WholeWord,
                ..SearchQuery::default()
            },
        );
        let lines: Vec<u32> = whole_word.files[0]
            .matches
            .iter()
            .map(|hit| hit.line)
            .collect();
        assert_eq!(lines, [1, 2, 4]);
    }

    #[test]
    fn supports_include_and_exclude_glob_filters() {
        let dir = TempDir::with_files(
            "project-search-globs",
            &[
                ("src/ui/sidebar.rs", "let needle = 1;\n"),
                ("src/search.rs", "let needle = 2;\n"),
                ("tests/integration.rs", "let needle = 3;\n"),
                ("docs/notes.md", "needle in docs\n"),
            ],
        );

        let rust_only = search_project(
            &dir,
            &SearchQuery {
                text: "needle".to_owned(),
                include: "*.rs".to_owned(),
                exclude: "tests".to_owned(),
                ..SearchQuery::default()
            },
        );
        let paths: Vec<&str> = rust_only
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["src/search.rs", "src/ui/sidebar.rs"]);

        let ui_only = search_project(
            &dir,
            &SearchQuery {
                text: "needle".to_owned(),
                include: "src/ui/**, docs/*.md".to_owned(),
                ..SearchQuery::default()
            },
        );
        let ui_paths: Vec<&str> = ui_only
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(ui_paths, ["docs/notes.md", "src/ui/sidebar.rs"]);

        assert!(glob_match("src/**/*.rs", "src/lib.rs"));
        assert!(glob_match("src/**/*.rs", "src/ui/sidebar.rs"));
        assert!(!glob_match("src/*.rs", "src/ui/sidebar.rs"));
        assert!(glob_match("src/?.rs", "src/a.rs"));
    }

    #[test]
    fn handles_unicode_offsets_and_long_line_previews() {
        let dir = TempDir::with_files(
            "project-search-unicode",
            &[("src/i18n.rs", "    let café = \"target\";\n")],
        );
        let results = search_project(
            &dir,
            &SearchQuery {
                text: "target".to_owned(),
                ..SearchQuery::default()
            },
        );
        let hit = &results.files[0].matches[0];
        // "    let café = \"" is 16 Unicode scalar values.
        assert_eq!((hit.start, hit.end), (16, 22));
        assert_eq!(hit.preview_parts(), ("let café = \"", "target", "\";"));

        let long = format!("{}FINDME{}", "x".repeat(200), "y".repeat(200));
        let (preview, byte_start, byte_end) = build_preview(&long, 200, 206);
        assert!(
            preview.starts_with('…'),
            "expected leading ellipsis: {preview}"
        );
        assert!(
            preview.ends_with('…'),
            "expected trailing ellipsis: {preview}"
        );
        assert_eq!(&preview[byte_start..byte_end], "FINDME");
    }

    #[test]
    fn reports_progress_and_stops_promptly_when_cancelled() {
        let dir = TempDir::with_files(
            "project-search-cancel",
            &[
                ("a.rs", "needle\n"),
                ("b.rs", "needle\n"),
                ("c.rs", "needle\n"),
            ],
        );
        let query = SearchQuery {
            text: "needle".to_owned(),
            ..SearchQuery::default()
        };

        let cancel = AtomicBool::new(false);
        let mut stages = Vec::new();
        let outcome = search_project_with_progress(&dir, &query, &cancel, |progress| {
            stages.push(progress.stage);
        });
        assert!(matches!(outcome, SearchOutcome::Ready(ref res) if res.total_matches == 3));
        assert!(stages.contains(&SearchStage::Collecting));
        assert!(stages.contains(&SearchStage::Scanning));

        let pre_cancelled = AtomicBool::new(true);
        let cancelled = search_project_with_progress(&dir, &query, &pre_cancelled, |_| {});
        assert_eq!(cancelled, SearchOutcome::Cancelled);

        // Cancelling mid-callback also aborts before returning Ready.
        let mid_cancel = AtomicBool::new(false);
        let mid_outcome = search_project_with_progress(&dir, &query, &mid_cancel, |progress| {
            if progress.stage == SearchStage::Scanning {
                mid_cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(mid_outcome, SearchOutcome::Cancelled);
    }
}
