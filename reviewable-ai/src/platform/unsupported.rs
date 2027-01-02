//! Fail closed on targets without native CLI isolation.
use crate::{
    CliProvider,
    worker::{LAUNCH, Result},
};
use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use tokio::process::{Child, Command};

pub(crate) type Identity = ();
pub(crate) struct ProcessGroup;

pub(crate) fn extend_fallback_dirs(_: &mut Vec<PathBuf>, _: Option<&Path>) {}
pub(crate) fn search_dirs(_: CliProvider, _: PathBuf) -> std::iter::Empty<PathBuf> {
    std::iter::empty()
}
#[expect(
    clippy::unnecessary_wraps,
    reason = "Unix can reject a package launcher without a native binary"
)]
pub(crate) fn packaged_binary(_: CliProvider, _: &Path) -> Result<Option<PathBuf>> {
    Ok(None)
}

pub(crate) fn executable(_: &Path) -> bool {
    false
}

pub(crate) fn identity(_: &Path) -> std::io::Result<Identity> {
    Err(std::io::ErrorKind::Unsupported.into())
}

// Keep intermediate symlinks visible to the checkout walk.
#[expect(
    clippy::unnecessary_wraps,
    reason = "Windows can reject reparse points during normalization"
)]
pub(crate) fn normalize_component(_: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn approval_directory(_: &Path) -> bool {
    false
}

pub(crate) fn open_approval(_: &Path, _: &Metadata) -> Option<File> {
    None
}

pub(crate) fn open_lock(_: &Path) -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(crate) fn check_binary(_: &Path, _: &Path) -> Result<()> {
    Err(LAUNCH)
}

pub(crate) fn home_root() -> Result<PathBuf> {
    Err(LAUNCH)
}

pub(crate) fn create_home(_: &Path) -> std::io::Result<tempfile::TempDir> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub(crate) fn spawn(
    _: Command,
    _: CliProvider,
    _: &Path,
    _: &Path,
    _: impl FnOnce(&mut Command) -> Result<Child>,
) -> Result<(Child, ProcessGroup)> {
    Err(LAUNCH)
}

pub(crate) fn stop_group(_: &mut ProcessGroup, _: &Child) {}
