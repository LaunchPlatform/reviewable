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
