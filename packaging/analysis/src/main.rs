#![forbid(unsafe_code)]
// The shared client reports progress to the GUI only.
#![allow(dead_code)]
use std::fmt::Write as _;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStderr;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

include!("wire.rs");
include!("client.rs");

fn exited_message(_: &str) -> String {
    "Analyzer stopped".into()
}

mod worktree {
    pub fn safe_rel(path: &str) -> bool {
        path.split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
    }
}

mod isolated {
    use super::*;
    use std::collections::HashSet;
    use std::io::Read;
    include!("snapshot.rs");
}

fn main() -> std::io::Result<()> {
    isolated::worker_main()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the Swift worker toolchain in a fresh scratch container"]
    fn swift_cross_file_definition() {
        let root = Path::new("/tmp/reviewable-source");
        let files = vec![
            ("Sources/Helper.swift".into(), "func hello() {}\n".into()),
            (
                "Sources/App.swift".into(),
                "func main() { hello() }\n".into(),
            ),
        ];
        let queries = [AnalysisQuery {
            macro_call: false,
            file: "Sources/App.swift".into(),
            start: 14,
            end: 19,
            name: "hello".into(),
        }];
        isolated::stage(root, &files).unwrap();
        let links = drive(
            Path::new("/usr/bin/sourcekit-lsp"),
            root,
            &files,
            &queries,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .ok()
        .expect("SourceKit-LSP");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_file, "Sources/Helper.swift");
        assert_eq!(links[0].target_line, 1);
    }
}
