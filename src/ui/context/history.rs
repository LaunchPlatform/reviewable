//! Load before the first frame and drain the writer after the event loop exits.
use super::{AtomicBool, Book, Context, Status, render, with};
use std::sync::{Arc, atomic::Ordering};
use std::{io, path::PathBuf, sync::mpsc, thread};
/// A local conversation store with a single ordered writer.
pub struct History {
    book: Book,
    writer: Option<thread::JoinHandle<()>>,
    store: Option<Store>,
}
pub(super) struct Store(mpsc::Sender<Option<Book>>, Arc<AtomicBool>);
impl Store {
    pub(super) fn failed(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
    pub(super) fn save(&self, book: &Book) {
        let _ = self.0.send(Some(book.clone()));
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
                Status::Pending => m.status = Status::Cancelled,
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
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.try_lock()?;
        if path.file_name() == Some(std::ffi::OsStr::new("context-v2.json"))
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
            let migrate = |id: &mut usize| {
                if *id >= super::MODELS.len() {
                    *id = super::MODELS.len();
                }
            };
            for note in &mut legacy.notes {
                migrate(&mut note.input.model);
            }
            for chat in &mut legacy.sessions.chats {
                migrate(&mut chat.input.model);
                for message in &mut chat.messages {
                    migrate(&mut message.model);
                }
            }
            write(&path, &legacy)?;
        }
        let book = load(&path)?;
        let mut committed = book.models.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let error = Arc::clone(&failed);
        let (tx, rx) = mpsc::channel();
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
                    let lost = write(&path, &snapshot).is_err();
                    error.store(lost, Ordering::Relaxed);
                    if lost {
                        crate::diagnostics::event(
                            crate::diagnostics::Level::Error,
                            "context",
                            "save_failed",
                        );
                    }
                    if !lost {
                        // Never delete the last usable key until the replacement is durable.
                        for prior in &committed.items {
                            if let Some(id) = &prior.credential
                                && !snapshot
                                    .models
                                    .items
                                    .iter()
                                    .any(|m| m.credential.as_ref() == Some(id))
                            {
                                let _ = prior.delete_key();
                            }
                        }
                        committed = snapshot.models;
                    }
                    if finish {
                        break;
                    }
                }
            })?;
        Ok(Self {
            book,
            writer: Some(writer),
            store: Some(Store(tx, failed)),
        })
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
    use crate::ui::context::{Input, Status};
    #[test]
    fn legacy_thinking_stays_separate_after_saving_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.json");
        let mut book = Book::default();
        let id = book.submit(
            None,
            Input {
                quotes: vec![],
                draft: "why?".into(),
                model: 1,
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
                Input {
                    quotes: vec![],
                    draft: "pending".into(),
                    model: 1,
                },
            );
            s.book.sessions.chats[0].input.draft = "resume".into();
        });
        assert!(
            History::at(path.clone()).is_err(),
            "two writers would replace each other’s history"
        );
        writer.finish(&ctx);
        let restored = load(&path).unwrap();
        let chat = &restored.sessions.chats[0];
        assert_eq!(chat.input.draft, "resume");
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
    use crate::ui::context::Input;
    #[test]
    fn old_picker_indices_never_become_real_targets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context-v2.json");
        let original = dir.path().join("context-v1.json");
        let mut book = Book::default();
        book.submit(
            None,
            Input {
                quotes: vec![],
                draft: "saved question".into(),
                model: 4,
            },
        );
        write(&original, &book).unwrap();
        let mut prior = History::at(original.clone()).unwrap();
        assert!(
            History::at(path.clone()).is_err(),
            "v1 must be locked during import"
        );
        let ctx = egui::Context::default();
        prior.install(&ctx);
        prior.finish(&ctx);
        let imported = History::at(path.clone()).unwrap();
        assert_eq!(imported.book.sessions.chats[0].input.model, 3);
        assert_eq!(load(&original).unwrap().sessions.chats[0].input.model, 4);
        drop(imported);
        std::fs::write(&path, b"broken").unwrap();
        assert!(
            History::at(path).is_err(),
            "corrupt v2 must not reload outdated history"
        );
    }
}
