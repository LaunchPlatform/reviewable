//! Fixture data shared by the stories and the UI tests. Compiled for tests and
//! the `storybook` feature only.

use crate::diff::ParsedDiff;
use crate::shell::ViewKind;
use crate::shell::ViewSnapshot;

/// One hunk with `regions` added lines, each after a kept line. Every added
/// line is its own hunk mark.
pub(in crate::ui) fn regions_diff(regions: usize) -> ParsedDiff {
    let mut diff = format!("@@ -1,{} +1,{} @@\n", regions * 2, regions * 3);
    for region in 1..=regions {
        diff.push_str(" kept\n");
        diff.push_str(&format!("+region {region}\n"));
    }
    crate::diff::parse_unified(&diff)
}

/// A tab view on `path`. A `line` of 0 has no place in the file yet.
pub(in crate::ui) fn view(path: &str, kind: ViewKind, line: u32, name: &str) -> ViewSnapshot {
    ViewSnapshot {
        path: path.to_owned(),
        kind,
        line,
        name: name.to_owned(),
        review: "feature/tabs".to_owned(),
        base: "main".to_owned(),
        ..ViewSnapshot::blank()
    }
}
