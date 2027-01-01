//! Load before the first frame and drain the writer after the event loop exits.
mod preferences;
use super::{AtomicBool, Book, Context, Status, render, with};
use std::sync::{Arc, atomic::Ordering};
use std::{io, path::PathBuf, sync::mpsc, thread};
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
fn clear_unavailable(book: &mut Book, saved: &super::models::Registry) {
    let missing = |id| id >= super::MODELS.len() && !saved.items.iter().any(|m| m.id == id);
    let clear_input = |input: &mut super::ComposerDraft| {
        if let Some(super::ModelSelection::Api(id)) = input.model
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
                message.model = super::MODELS.len();
            }
        }
    }
}
fn load(path: &std::path::Path) -> io::Result<Book> {
    let mut book: Book = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Book::default(),
        Err(e) => return Err(e),
    };
    book.models.validate()?;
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
                    if m.thinking.is_empty() {
                        let (thinking, answer) = super::split_thinking(&m.answer);
                        if answer.len() != m.answer.len() {
                            m.thinking = thinking;
                            m.answer = answer.to_owned();
                        }
                    }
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
            .join("context-v2.json");
        Self::at(path)
    }
    fn at(path: PathBuf) -> io::Result<Self> {
        // Atomic replacement changes the JSON inode, so lock a stable sibling.
        std::fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        // Serialize the original model import as well as file creation. A second
        // window must not seed empty preferences while the first reads v2.
        let model_path = path.with_file_name("ai-models.json");
        let startup = preferences::lock(&model_path)?;
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        let lock = match lock.try_lock() {
            Ok(()) => Some(lock),
            Err(std::fs::TryLockError::WouldBlock) if path.ends_with("context-v2.json") => None,
            Err(e) => return Err(e.into()),
        };
        if lock.is_some()
            && path.file_name() == Some(std::ffi::OsStr::new("context-v2.json"))
            && !path.try_exists()?
        {
            let previous = path.with_file_name("context-v1.json");
            let guard = std::fs::File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(previous.with_extension("lock"))?;
            guard.try_lock()?;
            let mut legacy = load(&previous)?;
            legacy.models = super::models::Registry::default();
            clear_unavailable(&mut legacy, &super::models::Registry::default());
            write(&path, &legacy)?;
        }
        let mut book = if lock.is_some() {
            load(&path)?
        } else {
            Book::default()
        };
        let mut preferences = preferences::Preferences::open(model_path, &mut book.models)?;
        drop(startup);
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
    use super::{Book, Context, History, load, with, write};
    use crate::ui::context::{ComposerDraft, ModelSelection, Status};

    #[test]
    fn cli_draft_has_one_stable_model_identity_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let ctx = Context::default();
        let mut history = History::at(path.clone()).unwrap();
        history.install(&ctx);
        with(&ctx, |s| {
            let model = s.book.models.connect("Codex CLI", "large");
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
                "draft": "", "model": {"provider":"Codex CLI","model":"large"}
            })
        );
    }
    #[test]
    fn disconnected_draft_recovers_without_retargeting_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let ctx = Context::default();
        let mut first = History::at(path.clone()).unwrap();
        first.install(&ctx);
        with(&ctx, |s| {
            let model = s.book.models.connect("Codex CLI", "large");
            s.book.models.remember(model);
            s.book.submit(
                None,
                ComposerDraft {
                    model: s.book.models.selection(model),
                    ..ComposerDraft::default()
                },
            );
            s.book.models.connected.clear();
        });
        first.finish(&ctx);
        let mut restored = History::at(path).unwrap();
        let book = &mut restored.book;
        book.models.connect("Grok Build", "large");
        let id = book.models.connect("Codex CLI", "large");
        assert_eq!(book.models.model_id(book.model().as_ref()), id);
        assert!(
            book.models
                .find(book.sessions.chats[0].messages[0].model)
                .is_none()
        );
    }

    #[test]
    fn fresh_annotation_follows_unsent_pick_without_changing_the_chat() {
        let mut book = Book::default();
        let chat = book.models.connect("Codex CLI", "large");
        let picked = book.models.connect("Codex CLI", "small");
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
        assert_eq!(book.models.model_id(book.model().as_ref()), chat);
    }
    #[test]
    fn picking_an_api_model_without_sending_persists_independently_of_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let mut owner = History::at(path.clone()).unwrap();
        let mut window = History::at(path.clone()).unwrap();
        let ctx = Context::default();
        window.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        let (mut models, id) = crate::ui::context::models::Registry::example();
        let mut other = models.items[0].clone();
        other.model = "other".into();
        other.name = "Other".into();
        models.insert(other, None);
        models.items.swap(0, 1);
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
        assert_eq!(restored.book.model(), Some(ModelSelection::Api(id)));
    }
    #[test]
    fn picked_cli_model_survives_restart_and_registration_order_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let ctx = Context::default();
        let mut first = History::at(path.clone()).unwrap();
        first.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            s.book.sessions.create();
            s.book.models.connect("Codex CLI", "example-large");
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
        book.models.connect("Grok Build", "example-large");
        book.models.connect("Codex CLI", "example-small");
        assert!(
            book.models
                .find(book.models.model_id(book.model().as_ref()))
                .is_none()
        );
        let correct = book.models.connect("Codex CLI", "example-large");
        assert_eq!(book.models.model_id(book.model().as_ref()), correct);
        book.sessions.close(0);
        assert_eq!(book.models.model_id(book.model().as_ref()), correct);
    }
    #[test]
    fn model_preferences_survive_a_second_project_window_without_sharing_chat_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let (mut models, id) = crate::ui::context::models::Registry::example();
        models.default = id;
        write(
            &path,
            &Book {
                models,
                ..Book::default()
            },
        )
        .unwrap();
        let ctx = Context::default();
        let mut primary = History::at(path.clone()).unwrap();
        let mut secondary =
            History::at(path.clone()).expect("model preferences must remain available");
        let other = Context::default();
        secondary.install(&other);
        with(&other, |s| {
            assert_eq!(s.book.models.label(s.book.models.default), "Local");
            s.book.models.items[0].name = "Shared name".into();
            s.book.sessions.create();
        });
        secondary.finish(&other);
        primary.install(&ctx);
        with(&ctx, |s| {
            // A connection and a conflicting edit must not prevent a chat save.
            let id = s.book.models.connect("Codex", "fast");
            s.book.models.items[0].name = "Stale edit".into();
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
            restored.book.models.label(restored.book.models.default),
            "Shared name"
        );
        assert_eq!(restored.book.sessions.chats.len(), 1);
        let m = &restored.book.sessions.chats[0].messages[0];
        assert_eq!(m.question, "Keep my question");
        assert!(restored.book.models.find(m.model).is_none());
    }
    #[test]
    fn legacy_thinking_stays_separate_after_saving_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.json");
        let mut book = Book::default();
        let id = book.submit(
            None,
            ComposerDraft {
                quotes: vec![],
                text: "why?".into(),
                model: Some(ModelSelection::Api(1)),
            },
        );
        let message = book.message(id).unwrap();
        message.status = Status::Complete;
        message.answer = "<think>details</think>\nAnswer".into();
        for _ in 0..2 {
            write(&path, &book).unwrap();
            book = load(&path).unwrap();
            let message = book.message(id).unwrap();
            assert_eq!(message.thinking, "details");
            assert_eq!(message.answer, "Answer");
        }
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
                    model: Some(ModelSelection::Api(1)),
                },
            );
            s.book.sessions.chats[0].input.text = "resume".into();
        });
        assert!(
            History::at(path.clone()).is_err(),
            "two writers would replace each other’s history"
        );
        writer.finish(&ctx);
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
}

#[cfg(test)]
mod migration {
    use super::{Book, History, load, write};
    use crate::ui::context::{ComposerDraft, ModelSelection};
    #[test]
    fn old_picker_indices_never_become_real_targets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let original = dir.path().join("context-v1.json");
        let mut book = Book::default();
        book.submit(
            None,
            ComposerDraft {
                quotes: vec![],
                text: "saved question".into(),
                model: Some(ModelSelection::Api(4)),
            },
        );
        write(&original, &book).unwrap();
        // Simulate the v1 process holding its lock without writing v2 data.
        let prior = super::preferences::lock(&original).unwrap();
        assert!(
            History::at(path.clone()).is_err(),
            "v1 must be locked during import"
        );
        let ctx = egui::Context::default();
        drop(prior);
        let mut imported = History::at(path.clone()).unwrap();
        assert_eq!(imported.book.sessions.chats[0].input.model, None);
        assert_eq!(
            load(&original).unwrap().sessions.chats[0].input.model,
            Some(ModelSelection::Api(4))
        );
        imported.install(&ctx);
        imported.finish(&ctx);
        std::fs::write(&path, b"broken").unwrap();
        assert!(
            History::at(path).is_err(),
            "corrupt v2 must not reload outdated history"
        );
    }
}
