//! The open folder picker and the background listing it waits for.

use super::{FolderBrowse, PickerOutcome, PickerTarget, load_folder_listing_with_progress};
use crate::ui::app::jobs::wake_ui;
use crate::ui::folder_picker::{FolderPickerFolder, FolderPickerLoading, FolderPickerProps, Input};
use crate::ui::worker::{Reporter, StreamWorker};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

type LoadWorker = StreamWorker<String, PickerOutcome>;

/// Owns the folder picker window state and its single background listing.
///
/// A listing belongs to the open picker, so closing the picker or starting
/// another listing cancels it and discards its result.
pub(in crate::ui) struct FolderPicker {
    open: Option<OpenPicker>,
    notify: Arc<OnceLock<egui::Context>>,
}

#[derive(Default)]
struct OpenPicker {
    input: Input,
    browse: Option<FolderBrowse>,
    pending_label: String,
    load: Option<Load>,
}

struct Load {
    started_at: Instant,
    title: &'static str,
    detail: String,
    worker: LoadWorker,
}

impl FolderPicker {
    pub(in crate::ui) fn new(notify: Arc<OnceLock<egui::Context>>) -> Self {
        Self { open: None, notify }
    }

    pub(in crate::ui) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Opens the picker at the folder named by `input`, or the home folder.
    ///
    /// # Errors
    /// Returns a message for the user when the listing thread cannot start.
    pub(in crate::ui) fn open(&mut self, input: String) -> Result<(), String> {
        let pending_label = if input.is_empty() {
            "Locating home folder…".to_owned()
        } else {
            input.clone()
        };
        self.open.get_or_insert_default().pending_label = pending_label;
        self.load(PickerTarget::FromInput(input))
    }

    /// Lists `dir`, keeping the current folder visible until it arrives.
    ///
    /// # Errors
    /// Returns a message for the user when the listing thread cannot start.
    pub(in crate::ui) fn enter(&mut self, dir: PathBuf) -> Result<(), String> {
        self.open.get_or_insert_with(|| OpenPicker {
            pending_label: dir.display().to_string(),
            ..OpenPicker::default()
        });
        self.load(PickerTarget::Directory(dir))
    }

    /// Lists the parent of the current folder.
    ///
    /// # Errors
    /// Returns a message for the user when the listing thread cannot start.
    pub(in crate::ui) fn up(&mut self) -> Result<(), String> {
        let parent = self
            .open
            .as_ref()
            .and_then(|open| open.browse.as_ref())
            .and_then(|browse| browse.dir.parent())
            .map(std::path::Path::to_path_buf);
        match parent {
            Some(parent) => self.enter(parent),
            None => Ok(()),
        }
    }

    /// The selected child folder, or the current folder when none is selected.
    pub(in crate::ui) fn chosen(&self) -> Option<PathBuf> {
        let open = self.open.as_ref()?;
        let browse = open.browse.as_ref()?;
        Some(
            open.input
                .selected
                .clone()
                .unwrap_or_else(|| browse.dir.clone()),
        )
    }

    /// Stops the listing. The picker closes when it has no folder to keep.
    pub(in crate::ui) fn cancel_load(&mut self) {
        if let Some(open) = &mut self.open {
            open.load = None;
            if open.browse.is_none() {
                self.open = None;
            }
        }
    }

    pub(in crate::ui) fn close(&mut self) {
        self.open = None;
    }

    /// When the running listing started, for the delayed progress reveal.
    pub(in crate::ui) fn load_started_at(&self) -> Option<Instant> {
        Some(self.open.as_ref()?.load.as_ref()?.started_at)
    }

    /// Borrowed inputs for `folder_picker::show` while the picker is open.
    pub(in crate::ui) fn view(
        &mut self,
        delay: Duration,
    ) -> Option<(FolderPickerProps<'_>, &mut Input)> {
        let open = self.open.as_mut()?;
        let props = FolderPickerProps {
            folder: open.browse.as_ref().map(|browse| FolderPickerFolder {
                current: &browse.dir,
                repositories: &browse.repositories,
                places: &browse.places,
                listing: &browse.listing,
            }),
            pending_label: &open.pending_label,
            loading: open
                .load
                .as_ref()
                .filter(|load| load.started_at.elapsed() >= delay)
                .map(|load| FolderPickerLoading {
                    title: load.title,
                    detail: &load.detail,
                }),
        };
        Some((props, &mut open.input))
    }

    /// Applies progress and results from the running listing without blocking.
    ///
    /// # Errors
    /// Returns a message for the user when the listing stopped unexpectedly.
    pub(in crate::ui) fn poll(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let Some(load) = &mut open.load else {
            return Ok(());
        };
        let batch = load.worker.poll();
        if let Some(detail) = batch.updates.into_iter().next_back() {
            load.detail = detail;
        }
        let Some(outcome) = batch.outcome else {
            return Ok(());
        };
        open.load = None;
        ctx.request_repaint();
        match outcome {
            Ok(PickerOutcome::Ready(browse)) => {
                open.input = Input::default();
                open.browse = Some(browse);
                Ok(())
            }
            Ok(PickerOutcome::Cancelled) => Ok(()),
            Err(_) => {
                self.cancel_load();
                Err("Folder browser stopped unexpectedly.".to_owned())
            }
        }
    }

    fn load(&mut self, target: PickerTarget) -> Result<(), String> {
        let (title, detail) = match &target {
            PickerTarget::FromInput(_) => ("Opening folder", "Finding folder…"),
            PickerTarget::Directory(_) => ("Loading folder", "Reading folders…"),
        };
        self.start(title, detail, move |reporter| {
            load_folder_listing_with_progress(&target, reporter.cancel_flag(), |detail| {
                reporter.report(detail);
            })
        })
    }

    fn start(
        &mut self,
        title: &'static str,
        detail: &str,
        work: impl FnOnce(&Reporter<'_, String>) -> PickerOutcome + Send + 'static,
    ) -> Result<(), String> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        open.load = None;
        let notify = Arc::clone(&self.notify);
        match LoadWorker::spawn("reviewable-picker", move || wake_ui(&notify), work) {
            Ok(worker) => {
                open.load = Some(Load {
                    started_at: Instant::now(),
                    title,
                    detail: detail.to_owned(),
                    worker,
                });
                Ok(())
            }
            Err(err) => {
                self.cancel_load();
                Err(format!("Could not start folder browser: {err}"))
            }
        }
    }
}

#[cfg(test)]
impl FolderPicker {
    /// Shows the picker without starting a listing.
    pub(in crate::ui) fn show_fixture(&mut self, dir: Option<PathBuf>) {
        self.open = Some(OpenPicker {
            browse: dir.map(FolderBrowse::at),
            ..OpenPicker::default()
        });
    }

    pub(in crate::ui) fn listing(&self) -> Option<&FolderBrowse> {
        self.open.as_ref()?.browse.as_ref()
    }

    pub(in crate::ui) fn is_loading(&self) -> bool {
        self.load_started_at().is_some()
    }

    /// Replaces any listing with one the test controls, started at `started_at`.
    pub(in crate::ui) fn hold_load(&mut self, started_at: Instant) -> HeldLoad {
        let (worker, fixture) = LoadWorker::fixture();
        self.open.get_or_insert_default().load = Some(Load {
            started_at,
            title: "Loading folder",
            detail: "Reading folders…".to_owned(),
            worker,
        });
        HeldLoad(fixture)
    }
}

/// A listing that stays pending until the test finishes or drops it.
#[cfg(test)]
pub(in crate::ui) struct HeldLoad(crate::ui::worker::Fixture<String, PickerOutcome>);

#[cfg(test)]
impl HeldLoad {
    pub(in crate::ui) fn finish(&self, dir: PathBuf) {
        self.0.finish(PickerOutcome::Ready(FolderBrowse::at(dir)));
    }

    pub(in crate::ui) fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    fn report(&self, detail: String) {
        self.0.report(detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::path::Path;
    use std::sync::mpsc;

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn shown(picker: &FolderPicker) -> Option<&Path> {
        picker.listing().map(|browse| browse.dir.as_path())
    }

    /// Polls until the listing ends and returns its error, if any.
    fn settle(picker: &mut FolderPicker) -> Option<String> {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + TIMEOUT;
        while picker.is_loading() {
            assert!(Instant::now() < deadline, "listing never finished");
            if let Err(message) = picker.poll(&ctx) {
                return Some(message);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }

    fn showing(dir: &str) -> FolderPicker {
        let mut picker = FolderPicker::new(Arc::default());
        picker.hold_load(Instant::now()).finish(PathBuf::from(dir));
        picker.poll(&egui::Context::default()).unwrap();
        picker
    }

    #[test]
    fn progress_shows_the_latest_detail_after_the_delay() {
        let mut picker = FolderPicker::new(Arc::default());
        let load = picker.hold_load(Instant::now());
        load.report("Finding folder…".to_owned());
        load.report("Found 50 folders…".to_owned());
        picker.poll(&egui::Context::default()).unwrap();

        let (props, _) = picker.view(Duration::from_secs(3600)).unwrap();
        assert!(props.loading.is_none(), "progress waits for the delay");
        let (props, _) = picker.view(Duration::ZERO).unwrap();
        assert_eq!(props.loading.unwrap().detail, "Found 50 folders…");
    }

    #[test]
    fn a_new_listing_clears_the_previous_selection() {
        let mut picker = showing("/repo");
        picker.view(Duration::ZERO).unwrap().1.selected = Some(PathBuf::from("/repo/src"));
        assert_eq!(picker.chosen(), Some(PathBuf::from("/repo/src")));

        picker
            .hold_load(Instant::now())
            .finish(PathBuf::from("/other"));
        picker.poll(&egui::Context::default()).unwrap();
        assert_eq!(picker.chosen(), Some(PathBuf::from("/other")));
    }

    #[test]
    fn entering_another_folder_discards_the_superseded_listing() {
        let temp = TempDir::with_files("picker-supersede", &[("next/keep", "")]);
        let next = temp.join("next");
        let mut picker = showing("/repo");
        let stale = picker.hold_load(Instant::now());
        stale.finish(PathBuf::from("/stale"));

        picker.enter(next.clone()).unwrap();
        assert!(stale.is_cancelled(), "the superseded listing is cancelled");
        assert_eq!(shown(&picker), Some(Path::new("/repo")));
        assert_eq!(settle(&mut picker), None);
        assert_eq!(shown(&picker), Some(next.as_path()));
    }

    #[test]
    fn cancelling_keeps_the_current_folder_and_ignores_a_queued_result() {
        let mut picker = showing("/repo");
        let load = picker.hold_load(Instant::now());
        load.finish(PathBuf::from("/late"));

        picker.cancel_load();
        picker.poll(&egui::Context::default()).unwrap();
        assert!(load.is_cancelled());
        assert!(!picker.is_loading());
        assert_eq!(shown(&picker), Some(Path::new("/repo")));
    }

    #[test]
    fn cancelling_the_first_listing_or_closing_stops_the_running_job() {
        let stops: [fn(&mut FolderPicker); 2] = [FolderPicker::cancel_load, FolderPicker::close];
        for stop in stops {
            let mut picker = FolderPicker::new(Arc::default());
            picker.show_fixture(None);
            let (seen, observed) = mpsc::channel();
            picker
                .start("Opening folder", "Finding folder…", move |reporter| {
                    let deadline = Instant::now() + TIMEOUT;
                    while !reporter
                        .cancel_flag()
                        .load(std::sync::atomic::Ordering::Relaxed)
                        && Instant::now() < deadline
                    {
                        std::thread::yield_now();
                    }
                    let _ = seen.send(
                        reporter
                            .cancel_flag()
                            .load(std::sync::atomic::Ordering::Relaxed),
                    );
                    PickerOutcome::Cancelled
                })
                .unwrap();

            stop(&mut picker);
            assert!(!picker.is_open());
            assert_eq!(observed.recv_timeout(TIMEOUT), Ok(true));
        }
    }

    #[test]
    fn a_panicking_listing_reports_an_error_and_falls_back() {
        let fail = |_: &Reporter<'_, String>| -> PickerOutcome { panic!("simulated failure") };

        let mut first = FolderPicker::new(Arc::default());
        first.show_fixture(None);
        first
            .start("Opening folder", "Finding folder…", fail)
            .unwrap();
        assert_eq!(
            settle(&mut first),
            Some("Folder browser stopped unexpectedly.".to_owned())
        );
        assert!(!first.is_open(), "nothing to fall back to");

        let mut later = showing("/repo");
        later
            .start("Loading folder", "Reading folders…", fail)
            .unwrap();
        assert!(settle(&mut later).is_some());
        assert_eq!(shown(&later), Some(Path::new("/repo")));
    }
}
