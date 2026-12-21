//! Load before the first frame and drain the writer after the event loop exits.
use super::{AtomicBool, Book, Context, Status, render, with};
use std::{io, path::PathBuf, sync::mpsc, thread};
/// A local conversation store with a single ordered writer.
pub struct History {
    book: Book,
    writer: Option<thread::JoinHandle<()>>,
    store: Option<Store>,
}
pub(super) struct Store(mpsc::Sender<Option<Book>>);
impl Store {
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
    let cancel = AtomicBool::new(false);
    for c in &mut book.sessions.chats {
        for m in &mut c.messages {
            match m.status {
                Status::Pending => m.status = Status::Cancelled,
                Status::Complete => m.rendered = Some(render(&m.answer, &cancel)),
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
            .join("context-v1.json");
        Self::at(path)
    }
    fn at(path: PathBuf) -> io::Result<Self> {
        let book = load(&path)?;
        let (tx, rx) = mpsc::channel();
        let writer = thread::Builder::new()
            .name("chat-history".into())
            .spawn(move || {
                while let Ok(Some(snapshot)) = rx.recv() {
                    if write(&path, &snapshot).is_err() {
                        crate::diagnostics::event(
                            crate::diagnostics::Level::Error,
                            "context",
                            "save_failed",
                        );
                    }
                }
            })?;
        Ok(Self {
            book,
            writer: Some(writer),
            store: Some(Store(tx)),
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
