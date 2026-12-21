//! Only navigate to the analyzed blobs or locally installed Rust sources.
use crate::highlight::Highlighted;
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, PartialEq)]
pub(crate) struct Source {
    pub(crate) label: String,
    pub(crate) lines: Vec<String>,
    pub(crate) syntax: Option<Highlighted>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Target {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) external: Option<Arc<Source>>,
    pub(crate) primary: bool,
    pub(crate) uri: String,
    pub(crate) position: Value,
}

fn home(var: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(default)))
}

fn allowed(path: &Path, base: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    if !rel
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        || !path
            .canonicalize()
            .ok()?
            .starts_with(base.canonicalize().ok()?)
    {
        return None;
    }
    Some(rel.to_str()?.replace('\\', "/"))
}

fn dependency(path: &Path) -> Option<(String, String)> {
    if path.extension()? != "rs" || !path.is_absolute() {
        return None;
    }
    let label = home("CARGO_HOME", ".cargo")
        .and_then(|home| {
            let rel = allowed(path, &home.join("registry/src"))?;
            Some(rel.split_once('/')?.1.to_owned())
        })
        .or_else(|| {
            let root = home("RUSTUP_HOME", ".rustup")?.join("toolchains");
            let toolchain = path.strip_prefix(&root).ok()?.components().next()?;
            if !matches!(toolchain, std::path::Component::Normal(_)) {
                return None;
            }
            allowed(
                path,
                &root.join(toolchain).join("lib/rustlib/src/rust/library"),
            )
        })?;
    let meta = path.metadata().ok()?;
    let cap = reviewable_model::MAX_FILE_BYTES;
    if !meta.is_file() || meta.len() > cap {
        return None;
    }
    let mut src = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(cap + 1)
        .read_to_string(&mut src)
        .ok()?;
    (u64::try_from(src.len()).ok()? <= cap).then_some((label, src))
}

// The analyzer's lifetime bounds the cache. Common types like Option recur
// across many hovers and their source files can be expensive to highlight.
#[derive(Default)]
pub(super) struct Sources {
    files: std::collections::HashMap<String, String>,
    dependencies: std::collections::VecDeque<(PathBuf, Arc<Source>)>,
}

impl Sources {
    fn dependency(&mut self, path: &Path) -> Option<Arc<Source>> {
        if let Some((_, source)) = self.dependencies.iter().find(|(p, _)| p == path) {
            return Some(Arc::clone(source));
        }
        let (label, src) = dependency(path)?;
        let syntax = crate::highlight::highlight_source(&label, &src);
        let lines = src.lines().map(str::to_owned).collect();
        let source = Arc::new(Source {
            label,
            lines,
            syntax,
        });
        self.dependencies.truncate(7);
        self.dependencies
            .push_front((path.into(), Arc::clone(&source)));
        Some(source)
    }
    pub(super) fn new(files: Vec<(String, String)>) -> Self {
        Self {
            files: files.into_iter().collect(),
            ..Self::default()
        }
    }
}

fn target(root: &Path, sources: &mut Sources, loc: &Value, ordinal: usize) -> Option<Target> {
    let uri = loc.get("targetUri").unwrap_or(&loc["uri"]).as_str()?;
    if !uri.starts_with("file:///") {
        return None;
    }
    let path = super::super::uri_path(uri)?;
    let range = loc.get("targetSelectionRange").unwrap_or(&loc["range"]);
    let position = &range["start"];
    let row = u32::try_from(position["line"].as_u64()?).ok()?;
    if range["end"]["line"] != position["line"] {
        return None;
    }
    let start = usize::try_from(position["character"].as_u64()?).ok()?;
    let end = usize::try_from(range["end"]["character"].as_u64()?).ok()?;
    let index = usize::try_from(row).ok()?;
    let extract = |line: &str| {
        let units: Vec<_> = line.encode_utf16().collect();
        let name = String::from_utf16(units.get(start..end)?).ok()?;
        (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(name)
    };
    let (path, name, external) = if let Some(rel) = super::super::relative_to(root, &path) {
        let src = sources.files.get(&rel)?;
        (rel, extract(src.lines().nth(index)?)?, None)
    } else {
        let source = sources.dependency(&path)?;
        let name = extract(source.lines.get(index)?)?;
        (source.label.clone(), name, Some(source))
    };
    Some(Target {
        name,
        path,
        line: row.checked_add(1)?,
        external,
        primary: ordinal == 0,
        uri: uri.into(),
        position: position.clone(),
    })
}

pub(super) fn resolve(
    root: &Path,
    sources: &mut Sources,
    result: &Value,
    text: &str,
    cancel: &AtomicBool,
) -> Vec<Target> {
    let locations = result
        .as_array()
        .map_or_else(|| std::slice::from_ref(result), Vec::as_slice);
    // A partial list cannot establish uniqueness for names beyond the cap.
    if locations.len() > 8 {
        return Vec::new();
    }
    let mut targets: Vec<_> = locations
        .iter()
        .enumerate()
        .take_while(|_| !cancel.load(Ordering::Relaxed))
        .filter_map(|(i, loc)| target(root, sources, loc, i))
        .collect();
    let names: Vec<_> = targets.iter().map(|t| t.name.clone()).collect();
    targets.retain(|t| {
        names.iter().filter(|name| **name == t.name).count() == 1
            && text
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|word| *word == t.name)
                .count()
                == 1
    });
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn dependency_files_cannot_escape_the_source_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("registry");
        std::fs::create_dir(&root).unwrap();
        let outside = dir.path().join("outside.rs");
        std::fs::write(&outside, "struct Outside;").unwrap();
        let link = root.join("link.rs");
        std::os::unix::fs::symlink(outside, &link).unwrap();
        assert!(allowed(&link, &root).is_none());
        assert!(allowed(&root.join("../outside.rs"), &root).is_none());
    }
    #[test]
    fn nested_links_use_snapshot_utf16_ranges_and_skip_ambiguous_names() {
        let root = std::env::temp_dir();
        let uri = crate::analysis::file_uri(&root.join("sample.rs")).unwrap();
        let loc = |a: usize, b: usize| serde_json::json!({"targetUri":uri,"targetSelectionRange":{"start":{"line":0,"character":a},"end":{"line":0,"character":b}}});
        let files = vec![("sample.rs".into(), "/*🦀*/ User Err".into())];
        let result = serde_json::json!([null, loc(7, 11), loc(12, 15), loc(12, 15)]);
        let links = resolve(
            &root,
            &mut Sources::new(files),
            &result,
            "let out: Result<User, Err>",
            &AtomicBool::default(),
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].name, "User");
        assert!(!links[0].primary);
        let mut sources = Sources::new(vec![("sample.rs".into(), "/*🦀*/ User Err".into())]);
        let ambiguous = resolve(
            &root,
            &mut sources,
            &serde_json::json!([loc(7, 11), null]),
            "let pair: (a::User, b::User)",
            &AtomicBool::default(),
        );
        assert!(ambiguous.is_empty());
    }
}
