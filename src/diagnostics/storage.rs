use super::{AVAILABLE, Action, Command, DROPPED, Relaxed};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

const LIMIT: u64 = 1024 * 1024;
const KEEP: usize = 4;

fn windows_directory(local: &Path) -> PathBuf {
    // Explorer receives the raw argument and can fall back to Documents on mixed separators.
    local.join(r"Amendable\reviewable\logs")
}

fn directory() -> Option<PathBuf> {
    let dirs = directories::BaseDirs::new()?;
    if cfg!(target_os = "macos") {
        Some(dirs.home_dir().join("Library/Logs/Reviewable"))
    } else if cfg!(windows) {
        Some(windows_directory(dirs.data_local_dir()))
    } else {
        Some(
            dirs.state_dir()
                .unwrap_or(dirs.data_local_dir())
                .join("reviewable/logs"),
        )
    }
}

pub(super) fn run(rx: &Receiver<Command>) {
    if let Some(dir) = directory() {
        AVAILABLE.store(prepare(&dir).is_ok(), Relaxed);
        serve(rx, &dir);
    }
}

fn serve(rx: &Receiver<Command>, dir: &Path) {
    while let Ok(command) = rx.recv() {
        let result = match command {
            Command::Stop => break,
            Command::Manage(Action::Open, reply) => {
                let path = dir.to_owned();
                let _ = std::thread::Builder::new()
                    .name("open-logs".into())
                    .spawn(move || {
                        let tool = if cfg!(windows) {
                            "explorer.exe"
                        } else if cfg!(target_os = "macos") {
                            "open"
                        } else {
                            "xdg-open"
                        };
                        let result = prepare(&path)
                            .and_then(|()| std::process::Command::new(tool).arg(path).status())
                            .and_then(|status| {
                                if status.success() || cfg!(windows) && status.code() == Some(1) {
                                    Ok(())
                                } else {
                                    Err(io::Error::other("folder opener failed"))
                                }
                            });
                        reply.finish(&result);
                    });
                continue;
            }
            Command::Manage(Action::Clear, reply) => {
                reply.finish(&update(dir, None, LIMIT));
                continue;
            }
            Command::Write(record) => serde_json::to_vec(&record)
                .map_err(io::Error::other)
                .and_then(|mut line| {
                    line.push(b'\n');
                    update(dir, Some(&line), LIMIT)
                }),
        };
        AVAILABLE.store(result.is_ok(), Relaxed);
        if result.is_err() {
            DROPPED.fetch_add(1, Relaxed);
        }
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn prepare(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(dir)
}

// Serialize rotation across concurrent application windows/processes.
fn update(dir: &Path, line: Option<&[u8]>, limit: u64) -> io::Result<()> {
    prepare(dir)?;
    let lock = File::options()
        .create(true)
        .append(true)
        .read(true)
        .open(dir.join(".lock"))?;
    // Retry brief contention on the writer only. A stuck peer must not hold
    // up shutdown. Explicit unlock also covers a concurrent fork before exec.
    for attempt in 0.. {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if attempt < 5 => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(err) => return Err(err.into()),
        }
    }
    let result = update_locked(dir, line, limit);
    result.and(lock.unlock())
}

fn update_locked(dir: &Path, line: Option<&[u8]>, limit: u64) -> io::Result<()> {
    let path = |i| dir.join(format!("reviewable-{i}.jsonl"));
    let Some(line) = line else {
        for i in 0..KEEP {
            remove(&path(i))?;
        }
        return Ok(());
    };
    let size = u64::try_from(line.len()).map_err(io::Error::other)?;
    if size > limit {
        return Err(io::Error::other("record too large"));
    }
    let current = path(0);
    if let Ok(meta) = fs::symlink_metadata(&current) {
        if !meta.is_file() {
            return Err(io::Error::other("invalid log file"));
        }
        if meta.len().saturating_add(size) > limit {
            remove(&path(KEEP - 1))?;
            for i in (1..KEEP).rev() {
                if path(i - 1).try_exists()? {
                    fs::rename(path(i - 1), path(i))?;
                }
            }
        }
    }
    let mut options = File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .create(true)
        .append(true)
        .open(current)?
        .write_all(line)
}

#[cfg(test)]
mod tests {
    use super::{Command, KEEP, serve, update};
    use std::fs;

    #[test]
    fn explorer_receives_native_separators() {
        // Path equality on Windows treats both separators as equivalent.
        let suffix = super::windows_directory(std::path::Path::new(""));
        assert_eq!(suffix.as_os_str(), r"Amendable\reviewable\logs");

        #[cfg(windows)]
        assert_eq!(
            super::windows_directory(std::path::Path::new(r"C:\Users\Ada Lovelace\AppData\Local"))
                .as_os_str(),
            r"C:\Users\Ada Lovelace\AppData\Local\Amendable\reviewable\logs"
        );
    }

    #[test]
    fn rotation_and_clear_only_touch_owned_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::write(dir.join("other"), "keep").unwrap();
        for n in 0..9 {
            update(dir, Some(format!("{n}\n").as_bytes()), 2).unwrap();
        }
        for n in 0..KEEP {
            assert_eq!(
                fs::read_to_string(dir.join(format!("reviewable-{n}.jsonl"))).unwrap(),
                format!("{}\n", 8 - n)
            );
        }
        assert_eq!(fs::read_dir(dir).unwrap().count(), KEEP + 2);
        update(dir, None, 2).unwrap();
        assert_eq!(fs::read_to_string(dir.join("other")).unwrap(), "keep");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
        assert!(update(&dir.join("other"), Some(b"x"), 2).is_err());
    }

    #[test]
    fn clear_acknowledges_success_and_storage_failure() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        update(dir, Some(b"row"), 3).unwrap();
        for path in [dir, &dir.join(".lock")] {
            let (tx, rx) = std::sync::mpsc::sync_channel(2);
            let (done, receipt) = std::sync::mpsc::channel();
            tx.send(Command::Manage(
                super::Action::Clear,
                super::super::Reply {
                    tx: done,
                    notify: None,
                },
            ))
            .unwrap();
            tx.send(Command::Stop).unwrap();
            serve(&rx, path);
            assert_eq!(receipt.recv().unwrap(), path == dir);
            assert!(!dir.join("reviewable-0.jsonl").exists());
        }
    }

    #[test]
    fn bounded_queue_and_background_drain() {
        let temp = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let record = super::super::Record {
            unix_ms: 0,
            pid: 1,
            operation: 2,
            elapsed_ms: 0,
            level: super::super::Info,
            component: "app",
            event: "startup",
            build: None,
            github: None,
        };
        assert!(tx.try_send(Command::Write(Box::new(record))).is_ok());
        assert!(matches!(
            tx.try_send(Command::Stop),
            Err(std::sync::mpsc::TrySendError::Full(_))
        ));
        let dir = temp.path();
        std::thread::scope(|scope| {
            scope.spawn(move || serve(&rx, dir));
            tx.send(Command::Stop).unwrap();
        });
        let line = fs::read_to_string(dir.join("reviewable-0.jsonl")).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap()["event"],
            "startup"
        );
    }
}
