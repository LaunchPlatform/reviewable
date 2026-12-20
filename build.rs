//! Embed the source revision when building from a checkout.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs");
    println!("cargo:rerun-if-env-changed=REVIEWABLE_REVISION");
    let revision = std::env::var("REVIEWABLE_REVISION").ok().or_else(|| {
        let output = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    });
    let id = revision
        .as_deref()
        .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or("unknown", |id| &id[..12]);
    println!("cargo:rustc-env=REVIEWABLE_BUILD_REVISION={id}");
}
