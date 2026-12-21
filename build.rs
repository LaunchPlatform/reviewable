//! Embed the source revision when building from a checkout.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=REVIEWABLE_FAST");
    println!("cargo:rerun-if-env-changed=REVIEWABLE_REVISION");
    // Keep the fast alias independent of Git metadata, including in worktrees.
    if std::env::var("REVIEWABLE_FAST").as_deref() == Ok("1")
        && std::env::var_os("REVIEWABLE_REVISION").is_none()
    {
        println!("cargo:rustc-env=REVIEWABLE_BUILD_REVISION=local");
        return;
    }
    let revision = std::env::var("REVIEWABLE_REVISION").ok().or_else(|| {
        println!("cargo:rerun-if-changed=.git/HEAD");
        println!("cargo:rerun-if-changed=.git/refs");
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
