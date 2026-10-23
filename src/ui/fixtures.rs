//! Fixture data shared by the stories and the UI tests. Compiled for tests and
//! the `storybook` feature only.

use crate::diff::ParsedDiff;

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
