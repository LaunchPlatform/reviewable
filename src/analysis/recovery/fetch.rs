//! One cancellable fetch with an independent hover reader.
use std::{
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

// Keep cancellation independent of the LSP reader. A hover may be waiting
// for rust-analyzer even after the user has cancelled the network operation.
pub(super) fn run(
    cmd: &mut Command,
    cancel: &AtomicBool,
    mut poll: impl FnMut(),
) -> std::io::Result<bool> {
    std::thread::scope(|scope| {
        let fetch = std::thread::Builder::new()
            .name("cargo-fetch".into())
            .spawn_scoped(scope, || run_fetch(cmd, cancel))?;
        while !fetch.is_finished() && !cancel.load(Ordering::Relaxed) {
            poll();
            std::thread::sleep(Duration::from_millis(20));
        }
        fetch
            .join()
            .map_err(|_| std::io::Error::other("Cargo worker stopped"))?
    })
}

// Git and credential helpers can inherit Cargo's pipes. Keep the entire
// operation cancellable and discard output that may contain private URLs.
fn run_fetch(cmd: &mut Command, cancel: &AtomicBool) -> std::io::Result<bool> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    #[cfg(windows)]
    let group = {
        let mut limits = win32job::ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        win32job::Job::create_with_limit_info(&limits).map_err(std::io::Error::other)?
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        if let Err(error) = group.assign_process(child.as_raw_handle().addr().cast_signed()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.into());
        }
    }
    loop {
        if cancel.load(Ordering::Relaxed) {
            #[cfg(unix)]
            if let Some(group) = i32::try_from(child.id())
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            #[cfg(windows)]
            drop(group);
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
fn stalled_hover_does_not_delay_fetch_cancellation() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    let root = tempfile::tempdir().unwrap();
    let mut cmd = std::process::Command::new("sh");
    cmd.current_dir(root.path()).args([
        "-c",
        "sh -c 'touch started; sleep 0.4; touch finished' & wait",
    ]);
    let cancel = AtomicBool::default();
    let result = run(&mut cmd, &cancel, || {
        if root.path().join("started").exists() {
            cancel.store(true, Ordering::Relaxed);
            // The server has not replied to the outstanding hover.
            std::thread::sleep(Duration::from_millis(700));
        }
    })
    .unwrap();
    assert!(!result);
    assert!(!root.path().join("finished").exists());
}
