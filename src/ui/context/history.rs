//! Load before the first frame and drain the writer after the event loop exits.
mod preferences;
use super::{AtomicBool, Book, Context, NO_MODEL, Status, render, with};
use std::sync::{Arc, atomic::Ordering};
use std::{io, path::PathBuf, sync::mpsc, thread};

const HISTORY_FILE: &str = "chat-and-notes-provider.json";

/// A local conversation store with a single ordered writer.
pub struct History {
    book: Book,
    writer: Option<thread::JoinHandle<()>>,
    store: Option<Store>,
}
pub(super) struct Store(mpsc::Sender<Option<Book>>, Arc<AtomicBool>, bool);
impl Store {
    pub(super) fn failed(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
    pub(super) fn save(&self, book: &Book) {
        let _ = self.0.send(Some(book.clone()));
    }
}
// A transient CLI or failed concurrent edit may reuse a numeric ID in a
// later window. Keep the historical label, but never route a retry by that ID.
fn clear_unavailable(book: &mut Book, saved: &super::models::ModelRegistry) {
    let missing = |id| id != NO_MODEL && !saved.api_models.iter().any(|m| m.id == id);
    let clear_input = |input: &mut super::ComposerDraft| {
        if let Some(super::ModelSelection::Api { config_id: id }) = input.model
            && missing(id)
        {
            input.model = None;
        }
    };
    for note in &mut book.notes {
        clear_input(&mut note.input);
    }
    for chat in &mut book.sessions.chats {
        clear_input(&mut chat.input);
        for message in &mut chat.messages {
            if missing(message.model) {
                message.model = NO_MODEL;
            }
        }
    }
}
fn read_book(path: &std::path::Path) -> io::Result<Book> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Book::default()),
        Err(e) => Err(e),
    }
}

// A window without the chat lock can be first to create the registry.
// Inspect the atomic on-disk snapshot even when this window has no chats.
fn last_saved_api_id(path: &std::path::Path) -> io::Result<usize> {
    let book = read_book(path)?;
    let draft_id = |input: &super::ComposerDraft| match input.model {
        Some(super::ModelSelection::Api { config_id }) => config_id,
        _ => NO_MODEL,
    };
    let mut last = NO_MODEL;
    for note in &book.notes {
        last = last.max(draft_id(&note.input));
    }
    for chat in &book.sessions.chats {
        last = last.max(draft_id(&chat.input));
        for turn in &chat.messages {
            last = last.max(turn.model);
        }
    }
    Ok(last)
}

fn load(path: &std::path::Path) -> io::Result<Book> {
    let mut book = read_book(path)?;
    let sessions = &book.sessions;
    if sessions
        .active
        .is_some_and(|i| !sessions.chats.get(i).is_some_and(|c| c.open))
        || matches!(sessions.selected,super::Tab::Chat(i) if sessions.active!=Some(i))
        || !(super::FIRST..u64::MAX - 1).contains(&book.next)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut ids = std::collections::HashSet::new();
    for id in book.notes.iter().map(|n| n.key).chain(
        sessions
            .chats
            .iter()
            .flat_map(|c| c.messages.iter().map(|m| m.id)),
    ) {
        if !(super::FIRST..book.next).contains(&id) || !ids.insert(id) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let cancel = AtomicBool::new(false);
    for c in &mut book.sessions.chats {
        for m in &mut c.messages {
            match m.status {
                Status::Queued | Status::Pending => m.status = Status::Cancelled,
                Status::Complete => {
                    m.rendered = Some(render(&m.answer, &cancel));
                }
                _ => {}
            }
        }
    }
    Ok(book)
}
fn write(path: &std::path::Path, book: &Book) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, book)?;
    temp.persist(path)?;
    Ok(())
}
impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").finish_non_exhaustive()
    }
}
impl History {
    /// Opens the user’s local history before the GUI starts.
    ///
    /// # Errors
    /// Returns an error for inaccessible or invalid history or worker startup failure.
    pub fn start() -> io::Result<Self> {
        let path = directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
            .ok_or(io::ErrorKind::NotFound)?
            .data_local_dir()
            .join(HISTORY_FILE);
        Self::at(path)
    }
    fn at(path: PathBuf) -> io::Result<Self> {
        // Atomic replacement changes the JSON inode, so lock a stable sibling.
        std::fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        let lock = match lock.try_lock() {
            Ok(()) => Some(lock),
            Err(std::fs::TryLockError::WouldBlock) => None,
            Err(e) => return Err(e.into()),
        };
        let mut book = if lock.is_some() {
            load(&path)?
        } else {
            Book::default()
        };
        let mut preferences = preferences::ModelPreferencesStore::open(&path)?;
        clear_unavailable(&mut book, preferences.saved());
        book.models.clone_from(preferences.saved());
        let save_chats = lock.is_some();
        let failed = Arc::new(AtomicBool::new(false));
        let error = Arc::clone(&failed);
        let (tx, rx) = mpsc::channel::<Option<Book>>();
        let writer = thread::Builder::new()
            .name("chat-history".into())
            .spawn(move || {
                let _guard = lock;
                while let Ok(Some(mut snapshot)) = rx.recv() {
                    let mut finish = false;
                    while let Ok(newer) = rx.try_recv() {
                        if let Some(next) = newer {
                            snapshot = next;
                        } else {
                            finish = true;
                            break;
                        }
                    }
                    let settings_failed = preferences
                        .save(std::mem::take(&mut snapshot.models))
                        .is_err();
                    if save_chats {
                        clear_unavailable(&mut snapshot, preferences.saved());
                    }
                    let chats_failed = save_chats && write(&path, &snapshot).is_err();
                    let lost = settings_failed || chats_failed;
                    error.store(lost, Ordering::Relaxed);
                    if lost {
                        crate::diagnostics::event(
                            crate::diagnostics::Level::Error,
                            "context",
                            "save_failed",
                        );
                    }
                    if finish {
                        break;
                    }
                }
            })?;
        Ok(Self {
            book,
            writer: Some(writer),
            store: Some(Store(tx, failed, save_chats)),
        })
    }
    /// Whether this window owns the persistent chat log.
    #[must_use]
    pub fn saves_chats(&self) -> bool {
        self.store.as_ref().is_some_and(|s| s.2)
    }
    /// Attach the loaded state to this window.
    pub fn install(&mut self, ctx: &Context) {
        with(ctx, |s| {
            s.book = std::mem::take(&mut self.book);
            s.store = self.store.take();
        });
    }
    /// Flush queued writes after the event loop returns.
    pub fn finish(mut self, ctx: &Context) {
        with(ctx, |s| {
            if let Some(store) = s.store.take() {
                store.save(&s.book);
                let _ = store.0.send(None);
            }
        });
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{Book, Context, HISTORY_FILE, History, load, with, write};
    use crate::ui::context::{ComposerDraft, ModelSelection, Status};

    #[test]
    fn cli_draft_has_one_stable_model_identity_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let ctx = Context::default();
        let mut history = History::at(path.clone()).unwrap();
        history.install(&ctx);
        with(&ctx, |s| {
            let model = s
                .book
                .models
                .connect(reviewable_ai::CliProvider::Codex, "large");
            s.book.models.remember(model);
            s.book.note(super::super::Location {
                document: super::super::tests::document(),
                lines: None,
            });
        });
        history.finish(&ctx);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            saved["notes"][0]["input"],
            serde_json::json!({
                "draft": "", "model": {"kind":"cli","provider_id":"codex","model_id":"large"}
            })
        );
    }
    #[test]
    fn disconnected_draft_recovers_without_retargeting_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let ctx = Context::default();
        let mut first = History::at(path.clone()).unwrap();
        first.install(&ctx);
        with(&ctx, |s| {
            let model = s
                .book
                .models
                .connect(reviewable_ai::CliProvider::Codex, "large");
            s.book.models.remember(model);
            s.book.submit(
                None,
                ComposerDraft {
                    model: s.book.models.selection(model),
                    ..ComposerDraft::default()
                },
            );
            s.book.models.connected_cli_models.clear();
        });
        first.finish(&ctx);
        let mut restored = History::at(path).unwrap();
        let book = &mut restored.book;
        book.models
            .connect(reviewable_ai::CliProvider::GrokBuild, "large");
        let id = book
            .models
            .connect(reviewable_ai::CliProvider::Codex, "large");
        assert_eq!(book.models.resolve_registry_id(book.model().as_ref()), id);
        assert!(
            book.models
                .find(book.sessions.chats[0].messages[0].model)
                .is_none()
        );
    }

    #[test]
    fn fresh_annotation_follows_unsent_pick_without_changing_the_chat() {
        let mut book = Book::default();
        let chat = book
            .models
            .connect(reviewable_ai::CliProvider::Codex, "large");
        let picked = book
            .models
            .connect(reviewable_ai::CliProvider::Codex, "small");
        book.submit(
            None,
            ComposerDraft {
                model: book.models.selection(chat),
                ..ComposerDraft::default()
            },
        );
        book.models.remember(picked);
        book.note(super::super::Location {
            document: super::super::tests::document(),
            lines: None,
        });
        assert_eq!(book.notes[0].input.model, book.models.selection(picked));
        assert_eq!(book.models.resolve_registry_id(book.model().as_ref()), chat);
    }
    #[test]
    fn picking_an_api_model_without_sending_persists_independently_of_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut owner = History::at(path.clone()).unwrap();
        let mut window = History::at(path.clone()).unwrap();
        let ctx = Context::default();
        window.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        let (mut models, id) = crate::ui::context::models::ModelRegistry::example();
        let mut other = models.api_models[0].clone();
        other.provider_model_id = "other".into();
        other.display_name = "Other".into();
        models.insert(other, None);
        models.api_models.swap(0, 1);
        with(&ctx, |s| {
            s.book.sessions.create();
            s.book.models = models.clone();
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("ai-registry"), std::sync::Arc::new(models))
            });
        });
        super::super::tests::click(&ctx, "Select model");
        super::super::tests::click(&ctx, "Local");
        window.finish(&ctx);
        owner.install(&ctx);
        owner.finish(&ctx);
        let restored = History::at(path).unwrap();
        assert!(restored.book.sessions.chats.is_empty());
        assert_eq!(
            restored.book.model(),
            Some(ModelSelection::Api { config_id: id })
        );
    }
    #[test]
    fn disconnected_cli_draft_distinguishes_an_unavailable_model_from_no_choice() {
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            let index = s.book.sessions.create();
            s.book.sessions.chats[index].input.model = Some(ModelSelection::Cli {
                provider_id: reviewable_ai::CliProvider::Codex,
                model_id: "example-large".into(),
            });
        });
        super::super::tests::click(&ctx, "Unavailable · select model");
    }
    #[test]
    fn picked_cli_model_survives_restart_and_registration_order_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let ctx = Context::default();
        let mut first = History::at(path.clone()).unwrap();
        first.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            s.book.sessions.create();
            s.book
                .models
                .connect(reviewable_ai::CliProvider::Codex, "example-large");
            ctx.data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("ai-registry"),
                    std::sync::Arc::new(s.book.models.clone()),
                )
            });
        });
        super::super::tests::click(&ctx, "Select model");
        super::super::tests::click(&ctx, "Example Large");
        with(&ctx, |s| {
            assert_eq!(
                s.book.sessions.chats[0].input.model,
                s.book.models.selection(usize::MAX)
            );
            s.book.sessions.close(0);
            assert_eq!(s.book.model(), s.book.models.selection(usize::MAX));
            s.book.sessions.select(super::super::Tab::Chat(0));
        });
        first.finish(&ctx);

        let mut second = History::at(path).unwrap();
        let book = &mut second.book;
        book.models
            .connect(reviewable_ai::CliProvider::GrokBuild, "example-large");
        book.models
            .connect(reviewable_ai::CliProvider::Codex, "example-small");
        assert!(
            book.models
                .find(book.models.resolve_registry_id(book.model().as_ref()))
                .is_none()
        );
        let correct = book
            .models
            .connect(reviewable_ai::CliProvider::Codex, "example-large");
        assert_eq!(
            book.models.resolve_registry_id(book.model().as_ref()),
            correct
        );
        book.sessions.close(0);
        assert_eq!(
            book.models.resolve_registry_id(book.model().as_ref()),
            correct
        );
    }
    #[test]
    fn model_preferences_survive_a_second_project_window_without_sharing_chat_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let (mut models, id) = crate::ui::context::models::ModelRegistry::example();
        models.default_api_model_id = id;
        std::fs::write(
            dir.path().join("model-registry.json"),
            serde_json::to_vec(&models).unwrap(),
        )
        .unwrap();
        let ctx = Context::default();
        let mut primary = History::at(path.clone()).unwrap();
        let mut secondary =
            History::at(path.clone()).expect("model preferences must remain available");
        let other = Context::default();
        secondary.install(&other);
        with(&other, |s| {
            assert_eq!(
                s.book.models.label(s.book.models.default_api_model_id),
                "Local"
            );
            s.book.models.api_models[0].display_name = "Shared name".into();
            s.book.sessions.create();
        });
        secondary.finish(&other);
        primary.install(&ctx);
        with(&ctx, |s| {
            // A connection and a conflicting edit must not prevent a chat save.
            let id = s
                .book
                .models
                .connect(reviewable_ai::CliProvider::Codex, "fast");
            s.book.models.api_models[0].display_name = "Stale edit".into();
            s.book.submit(
                None,
                ComposerDraft {
                    model: s.book.models.selection(id),
                    text: "Keep my question".into(),
                    quotes: vec![],
                },
            );
        });
        primary.finish(&ctx);
        let restored = History::at(path).unwrap();
        assert_eq!(
            restored
                .book
                .models
                .label(restored.book.models.default_api_model_id),
            "Shared name"
        );
        assert_eq!(restored.book.sessions.chats.len(), 1);
        let m = &restored.book.sessions.chats[0].messages[0];
        assert_eq!(m.question, "Keep my question");
        assert_eq!(m.model_display_name, "Fast");
        let mut models = restored.book.models.clone();
        models.connect(reviewable_ai::CliProvider::Codex, "different");
        assert!(models.find(m.model).is_none());
    }
    #[test]
    fn missing_registry_prevents_reuse_of_api_ids_for_drafts_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let (models, id) = crate::ui::context::models::ModelRegistry::example();
        let mut book = Book {
            models,
            ..Book::default()
        };
        book.models.remember(id);
        book.note(super::super::Location {
            document: super::super::tests::document(),
            lines: None,
        });
        let turn = book.submit(
            None,
            ComposerDraft {
                text: "Keep this local".into(),
                model: book.models.selection(id),
                ..ComposerDraft::default()
            },
        );
        assert_eq!(book.message(turn).unwrap().model, id);
        write(&path, &book).unwrap();

        // A second window can persist a new endpoint while the chat owner
        // is still open. Simulate the owner exiting before its cleanup writes.
        let mut owner = History::at(path.clone()).unwrap();
        let mut secondary = History::at(path.clone()).unwrap();
        assert!(!secondary.saves_chats());
        secondary.book.models.insert(
            reviewable_ai::provider::ApiModelConfig {
                display_name: "Other".into(),
                provider_model_id: "unrelated".into(),
                api_root: "https://other.test".into(),
                ..Default::default()
            },
            None,
        );
        let ctx = Context::default();
        secondary.install(&ctx);
        secondary.finish(&ctx);
        drop(owner.store.take());
        owner.writer.take().unwrap().join().unwrap();
        let mut restored = History::at(path).unwrap();
        let book = &mut restored.book;
        assert_eq!(book.models.api_models[0].api_root, "https://other.test");
        assert!(book.model().is_none());
        assert!(book.notes[0].input.model.is_none());
        let retry = book.message(turn).unwrap().model;
        assert!(book.models.selection(retry).is_none());
    }
    #[test]
    fn restoring_a_completed_answer_preserves_literal_thinking_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.json");
        let mut book = Book::default();
        let id = book.submit(
            None,
            ComposerDraft {
                quotes: vec![],
                text: "why?".into(),
                model: Some(ModelSelection::Api { config_id: 1 }),
            },
        );
        let message = book.message(id).unwrap();
        message.status = Status::Complete;
        message.answer = "<think>details</think>\nAnswer".into();
        message.model_display_name = "Local · Work · Reviewed side".into();
        write(&path, &book).unwrap();
        let mut restored = load(&path).unwrap();
        let message = restored.message(id).unwrap();
        assert_eq!(message.thinking, "");
        assert_eq!(message.answer, "<think>details</think>\nAnswer");
        assert_eq!(message.model_display_name, "Local · Work · Reviewed side");
    }

    #[test]
    fn a_second_window_cannot_overwrite_the_first_windows_chats() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.json");
        let mut writer = History::at(path.clone()).unwrap();
        let ctx = Context::default();
        writer.install(&ctx);
        with(&ctx, |s| {
            s.book.submit(
                None,
                ComposerDraft {
                    quotes: vec![],
                    text: "pending".into(),
                    model: Some(ModelSelection::Api { config_id: 1 }),
                },
            );
            s.book.sessions.chats[0].input.text = "resume".into();
        });
        let mut other = History::at(path.clone()).unwrap();
        assert!(!other.saves_chats());
        let secondary = Context::default();
        other.install(&secondary);
        writer.finish(&ctx);
        other.finish(&secondary);
        let restored = load(&path).unwrap();
        let chat = &restored.sessions.chats[0];
        assert_eq!(chat.input.text, "resume");
        assert_eq!(chat.messages[0].status, Status::Cancelled);
    }
    #[test]
    fn invalid_chat_indices_are_rejected_before_paint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let mut book = Book::default();
        book.sessions.active = Some(8);
        write(&path, &book).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn startup_ignores_previous_histories_and_rejects_corrupt_current_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let prior_files = ["context-v3.json", "ai-models.json", "ai-selection.json"];
        for name in prior_files {
            std::fs::write(dir.path().join(name), b"broken").unwrap();
        }
        let mut history = History::at(path.clone()).unwrap();
        assert!(history.book.sessions.chats.is_empty());
        assert!(history.book.models.api_models.is_empty());
        assert!(history.book.models.last_selected.is_none());
        for name in prior_files {
            assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"broken");
        }
        let ctx = Context::default();
        history.install(&ctx);
        history.finish(&ctx);
        std::fs::write(&path, b"broken").unwrap();
        assert!(History::at(path).is_err());
    }
}
