//! Load before the first frame and drain the writer after the event loop exits.
use super::model_preferences;
use super::{AtomicBool, ChatAndNoteState, Context, NO_MODEL, RequestStatus, render, with};
use std::sync::{Arc, atomic::Ordering};
use std::{io, path::PathBuf, sync::mpsc, thread};

const HISTORY_FILE: &str = "chat-and-notes.json";

/// A local chat and note store with a single ordered writer.
pub struct ChatAndNoteStore {
    chat_and_notes: ChatAndNoteState,
    writer: Option<thread::JoinHandle<()>>,
    store: Option<ChatAndNoteWriter>,
}
pub(super) struct ChatAndNoteWriter {
    updates: mpsc::Sender<Option<ChatAndNoteState>>,
    failed: Arc<AtomicBool>,
    saves_chats_and_notes: bool,
}
impl ChatAndNoteWriter {
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
    pub(super) fn save(&self, chat_and_notes: &ChatAndNoteState) {
        let _ = self.updates.send(Some(chat_and_notes.clone()));
    }
}
// A transient CLI or failed concurrent edit may reuse a numeric ID in a
// later window. Keep the historical label, but never route a retry by that ID.
fn clear_unavailable(chat_and_notes: &mut ChatAndNoteState, saved: &super::models::ModelRegistry) {
    let missing = |id| id != NO_MODEL && !saved.api_models.iter().any(|m| m.id == id);
    let clear_input = |input: &mut super::ComposerDraft| {
        if let Some(super::ModelSelection::Api { config_id: id }) = input.model
            && missing(id)
        {
            input.model = None;
        }
    };
    for note in &mut chat_and_notes.notes {
        clear_input(&mut note.input);
    }
    for chat in &mut chat_and_notes.tool_tabs.chats {
        clear_input(&mut chat.input);
        for turn in &mut chat.turns {
            if missing(turn.model) {
                turn.model = NO_MODEL;
            }
        }
    }
}
fn read_chat_and_notes(path: &std::path::Path) -> io::Result<ChatAndNoteState> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ChatAndNoteState::default()),
        Err(e) => Err(e),
    }
}

// A window without the chat lock can be first to create the registry.
// Inspect the atomic on-disk snapshot even when this window has no chats.
pub(super) fn last_saved_api_id(path: &std::path::Path) -> io::Result<usize> {
    let chat_and_notes = read_chat_and_notes(path)?;
    let draft_id = |input: &super::ComposerDraft| match input.model {
        Some(super::ModelSelection::Api { config_id }) => config_id,
        _ => NO_MODEL,
    };
    let mut last = NO_MODEL;
    for note in &chat_and_notes.notes {
        last = last.max(draft_id(&note.input));
    }
    for chat in &chat_and_notes.tool_tabs.chats {
        last = last.max(draft_id(&chat.input));
        for turn in &chat.turns {
            last = last.max(turn.model);
        }
    }
    Ok(last)
}

fn load(path: &std::path::Path) -> io::Result<ChatAndNoteState> {
    let mut chat_and_notes = read_chat_and_notes(path)?;
    let tool_tabs = &chat_and_notes.tool_tabs;
    if tool_tabs
        .active_chat_index
        .is_some_and(|i| !tool_tabs.chats.get(i).is_some_and(|c| c.open))
        || matches!(tool_tabs.selected_tool_tab, super::ToolTab::Chat(i) if tool_tabs.active_chat_index != Some(i))
        || !(super::FIRST..u64::MAX - 1).contains(&chat_and_notes.next)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut ids = std::collections::HashSet::new();
    for id in chat_and_notes.notes.iter().map(|n| n.key).chain(
        tool_tabs
            .chats
            .iter()
            .flat_map(|c| c.turns.iter().map(|m| m.id)),
    ) {
        if !(super::FIRST..chat_and_notes.next).contains(&id) || !ids.insert(id) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let cancel = AtomicBool::new(false);
    for c in &mut chat_and_notes.tool_tabs.chats {
        let mut earlier = std::collections::HashMap::new();
        for m in &mut c.turns {
            if let Some(id) = m.reply_to
                && (m.note_key.is_none()
                    || earlier.get(&id) != Some(&(m.note_key, m.repo.as_deref())))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if m.conversational
                && m.status == RequestStatus::Complete
                && !m.answer.trim().is_empty()
            {
                earlier.insert(m.id, (m.note_key, m.repo.as_deref()));
            }
            match m.status {
                RequestStatus::Queued | RequestStatus::Pending => {
                    m.status = RequestStatus::Cancelled;
                }
                RequestStatus::Complete => {
                    m.rendered = Some(render(&m.answer, &cancel));
                }
                _ => {}
            }
        }
    }
    Ok(chat_and_notes)
}
fn write(path: &std::path::Path, chat_and_notes: &ChatAndNoteState) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, chat_and_notes)?;
    temp.persist(path)?;
    Ok(())
}
impl std::fmt::Debug for ChatAndNoteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatAndNoteStore").finish_non_exhaustive()
    }
}
impl ChatAndNoteStore {
    /// Opens the user’s chat and note history before the GUI starts.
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
        let mut chat_and_notes = if lock.is_some() {
            load(&path)?
        } else {
            ChatAndNoteState::default()
        };
        let mut preferences = model_preferences::ModelPreferencesStore::open(&path)?;
        clear_unavailable(&mut chat_and_notes, preferences.saved());
        chat_and_notes.models.clone_from(preferences.saved());
        let save_chats_and_notes = lock.is_some();
        let failed = Arc::new(AtomicBool::new(false));
        let error = Arc::clone(&failed);
        let (tx, rx) = mpsc::channel::<Option<ChatAndNoteState>>();
        let writer = thread::Builder::new()
            .name("chat-and-notes".into())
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
                    if save_chats_and_notes {
                        clear_unavailable(&mut snapshot, preferences.saved());
                    }
                    let chats_failed = save_chats_and_notes && write(&path, &snapshot).is_err();
                    let lost = settings_failed || chats_failed;
                    error.store(lost, Ordering::Relaxed);
                    if lost {
                        crate::diagnostics::event(
                            crate::diagnostics::Level::Error,
                            "chat_and_notes",
                            "save_failed",
                        );
                    }
                    if finish {
                        break;
                    }
                }
            })?;
        Ok(Self {
            chat_and_notes,
            writer: Some(writer),
            store: Some(ChatAndNoteWriter {
                updates: tx,
                failed,
                saves_chats_and_notes: save_chats_and_notes,
            }),
        })
    }
    /// Whether this window owns the persistent chat and note store.
    #[must_use]
    pub fn saves_chats_and_notes(&self) -> bool {
        self.store.as_ref().is_some_and(|s| s.saves_chats_and_notes)
    }
    /// Attach the loaded state to this window.
    pub fn install(&mut self, ctx: &Context) {
        with(ctx, |s| {
            s.chat_and_notes = std::mem::take(&mut self.chat_and_notes);
            s.store = self.store.take();
        });
    }
    /// Flush queued writes after the event loop returns.
    pub fn finish(mut self, ctx: &Context) {
        with(ctx, |s| {
            if let Some(store) = s.store.take() {
                store.save(&s.chat_and_notes);
                let _ = store.updates.send(None);
            }
        });
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{ChatAndNoteState, ChatAndNoteStore, Context, HISTORY_FILE, load, with, write};
    use crate::ui::ai::{ComposerDraft, ModelSelection, RequestStatus};

    #[test]
    fn cli_draft_has_one_stable_model_identity_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let ctx = Context::default();
        let mut history = ChatAndNoteStore::at(path.clone()).unwrap();
        history.install(&ctx);
        with(&ctx, |s| {
            let model = s
                .chat_and_notes
                .models
                .register_cli_model(reviewable_ai::CliProvider::Codex, "large");
            s.chat_and_notes.models.remember(model);
            s.chat_and_notes.note(super::super::Location {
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
                "text": "", "model": {"kind":"cli","provider_id":"codex","model_id":"large"}
            })
        );
    }
    #[test]
    fn disconnected_draft_recovers_without_retargeting_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let ctx = Context::default();
        let mut first = ChatAndNoteStore::at(path.clone()).unwrap();
        first.install(&ctx);
        with(&ctx, |s| {
            let model = s
                .chat_and_notes
                .models
                .register_cli_model(reviewable_ai::CliProvider::Codex, "large");
            s.chat_and_notes.models.remember(model);
            s.chat_and_notes.submit(
                None,
                ComposerDraft {
                    model: s.chat_and_notes.models.selection(model),
                    ..ComposerDraft::default()
                },
            );
            s.chat_and_notes.models.registered_cli_models.clear();
        });
        first.finish(&ctx);
        let mut restored = ChatAndNoteStore::at(path).unwrap();
        let chat_and_notes = &mut restored.chat_and_notes;
        chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::GrokBuild, "large");
        let id = chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "large");
        assert_eq!(
            chat_and_notes
                .models
                .resolve_registry_id(chat_and_notes.model().as_ref()),
            id
        );
        assert!(
            chat_and_notes
                .models
                .find(chat_and_notes.tool_tabs.chats[0].turns[0].model)
                .is_none()
        );
    }

    #[test]
    fn fresh_annotation_follows_unsent_pick_without_changing_the_chat() {
        let mut chat_and_notes = ChatAndNoteState::default();
        let chat = chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "large");
        let picked = chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "small");
        chat_and_notes.submit(
            None,
            ComposerDraft {
                model: chat_and_notes.models.selection(chat),
                ..ComposerDraft::default()
            },
        );
        chat_and_notes.models.remember(picked);
        chat_and_notes.note(super::super::Location {
            document: super::super::tests::document(),
            lines: None,
        });
        assert_eq!(
            chat_and_notes.notes[0].input.model,
            chat_and_notes.models.selection(picked)
        );
        assert_eq!(
            chat_and_notes
                .models
                .resolve_registry_id(chat_and_notes.model().as_ref()),
            chat
        );
    }
    #[test]
    fn picking_an_api_model_without_sending_persists_independently_of_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut owner = ChatAndNoteStore::at(path.clone()).unwrap();
        let mut window = ChatAndNoteStore::at(path.clone()).unwrap();
        let ctx = Context::default();
        window.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        let (mut models, id) = crate::ui::ai::models::ModelRegistry::example();
        let mut other = models.api_models[0].clone();
        other.provider_model_id = "other".into();
        other.display_name = "Other".into();
        models.insert(other, None);
        models.api_models.swap(0, 1);
        with(&ctx, |s| {
            s.chat_and_notes.tool_tabs.create();
            s.chat_and_notes.models = models.clone();
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("ai-registry"), std::sync::Arc::new(models))
            });
        });
        super::super::tests::click(&ctx, "Select model");
        super::super::tests::click(&ctx, "Local");
        window.finish(&ctx);
        owner.install(&ctx);
        owner.finish(&ctx);
        let restored = ChatAndNoteStore::at(path).unwrap();
        assert!(restored.chat_and_notes.tool_tabs.chats.is_empty());
        assert_eq!(
            restored.chat_and_notes.model(),
            Some(ModelSelection::Api { config_id: id })
        );
    }
    #[test]
    fn disconnected_cli_draft_distinguishes_an_unavailable_model_from_no_choice() {
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            let index = s.chat_and_notes.tool_tabs.create();
            s.chat_and_notes.tool_tabs.chats[index].input.model = Some(ModelSelection::Cli {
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
        let mut first = ChatAndNoteStore::at(path.clone()).unwrap();
        first.install(&ctx);
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            s.chat_and_notes.tool_tabs.create();
            s.chat_and_notes
                .models
                .register_cli_model(reviewable_ai::CliProvider::Codex, "example-large");
            ctx.data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("ai-registry"),
                    std::sync::Arc::new(s.chat_and_notes.models.clone()),
                )
            });
        });
        super::super::tests::click(&ctx, "Select model");
        super::super::tests::click(&ctx, "Example Large");
        with(&ctx, |s| {
            assert_eq!(
                s.chat_and_notes.tool_tabs.chats[0].input.model,
                s.chat_and_notes.models.selection(usize::MAX)
            );
            s.chat_and_notes.tool_tabs.close(0);
            assert_eq!(
                s.chat_and_notes.model(),
                s.chat_and_notes.models.selection(usize::MAX)
            );
            s.chat_and_notes
                .tool_tabs
                .select(super::super::ToolTab::Chat(0));
        });
        first.finish(&ctx);

        let mut second = ChatAndNoteStore::at(path).unwrap();
        let chat_and_notes = &mut second.chat_and_notes;
        chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::GrokBuild, "example-large");
        chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "example-small");
        assert!(
            chat_and_notes
                .models
                .find(
                    chat_and_notes
                        .models
                        .resolve_registry_id(chat_and_notes.model().as_ref())
                )
                .is_none()
        );
        let correct = chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "example-large");
        assert_eq!(
            chat_and_notes
                .models
                .resolve_registry_id(chat_and_notes.model().as_ref()),
            correct
        );
        chat_and_notes.tool_tabs.close(0);
        assert_eq!(
            chat_and_notes
                .models
                .resolve_registry_id(chat_and_notes.model().as_ref()),
            correct
        );
    }
    #[test]
    fn model_preferences_survive_a_second_project_window_without_sharing_chat_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let (mut models, id) = crate::ui::ai::models::ModelRegistry::example();
        models.default_api_model_id = id;
        std::fs::write(
            dir.path().join("model-registry.json"),
            serde_json::to_vec(&models).unwrap(),
        )
        .unwrap();
        let ctx = Context::default();
        let mut primary = ChatAndNoteStore::at(path.clone()).unwrap();
        let mut secondary =
            ChatAndNoteStore::at(path.clone()).expect("model preferences must remain available");
        let other = Context::default();
        secondary.install(&other);
        with(&other, |s| {
            assert_eq!(
                s.chat_and_notes
                    .models
                    .label(s.chat_and_notes.models.default_api_model_id),
                "Local"
            );
            s.chat_and_notes.models.api_models[0].display_name = "Shared name".into();
            s.chat_and_notes.tool_tabs.create();
        });
        secondary.finish(&other);
        primary.install(&ctx);
        with(&ctx, |s| {
            // A connection and a conflicting edit must not prevent a chat save.
            let id = s
                .chat_and_notes
                .models
                .register_cli_model(reviewable_ai::CliProvider::Codex, "fast");
            s.chat_and_notes.models.api_models[0].display_name = "Stale edit".into();
            s.chat_and_notes.submit(
                None,
                ComposerDraft {
                    model: s.chat_and_notes.models.selection(id),
                    text: "Keep my question".into(),
                    quotes: vec![],
                },
            );
        });
        primary.finish(&ctx);
        let restored = ChatAndNoteStore::at(path).unwrap();
        assert_eq!(
            restored
                .chat_and_notes
                .models
                .label(restored.chat_and_notes.models.default_api_model_id),
            "Shared name"
        );
        assert_eq!(restored.chat_and_notes.tool_tabs.chats.len(), 1);
        let m = &restored.chat_and_notes.tool_tabs.chats[0].turns[0];
        assert_eq!(m.question.as_ref(), "Keep my question");
        assert_eq!(m.model_display_name, "Fast");
        let mut models = restored.chat_and_notes.models.clone();
        models.register_cli_model(reviewable_ai::CliProvider::Codex, "different");
        assert!(models.find(m.model).is_none());
    }
    #[test]
    fn missing_registry_prevents_reuse_of_api_ids_for_drafts_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let (models, id) = crate::ui::ai::models::ModelRegistry::example();
        let mut chat_and_notes = ChatAndNoteState {
            models,
            ..ChatAndNoteState::default()
        };
        chat_and_notes.models.remember(id);
        chat_and_notes.note(super::super::Location {
            document: super::super::tests::document(),
            lines: None,
        });
        let turn = chat_and_notes.submit(
            None,
            ComposerDraft {
                text: "Keep this local".into(),
                model: chat_and_notes.models.selection(id),
                ..ComposerDraft::default()
            },
        );
        assert_eq!(chat_and_notes.turn(turn).unwrap().model, id);
        write(&path, &chat_and_notes).unwrap();

        // A second window can persist a new endpoint while the chat owner
        // is still open. Simulate the owner exiting before its cleanup writes.
        let mut owner = ChatAndNoteStore::at(path.clone()).unwrap();
        let mut secondary = ChatAndNoteStore::at(path.clone()).unwrap();
        assert!(!secondary.saves_chats_and_notes());
        secondary.chat_and_notes.models.insert(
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
        let mut restored = ChatAndNoteStore::at(path).unwrap();
        let chat_and_notes = &mut restored.chat_and_notes;
        assert_eq!(
            chat_and_notes.models.api_models[0].api_root,
            "https://other.test"
        );
        assert!(chat_and_notes.model().is_none());
        assert!(chat_and_notes.notes[0].input.model.is_none());
        let retry = chat_and_notes.turn(turn).unwrap().model;
        assert!(chat_and_notes.models.selection(retry).is_none());
    }
    #[test]
    fn restoring_a_completed_answer_preserves_literal_thinking_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut chat_and_notes = ChatAndNoteState::default();
        let id = chat_and_notes.submit(
            None,
            ComposerDraft {
                quotes: vec![],
                text: "why?".into(),
                model: Some(ModelSelection::Api { config_id: 1 }),
            },
        );
        let turn = chat_and_notes.turn(id).unwrap();
        turn.status = RequestStatus::Complete;
        turn.answer = "<think>details</think>\nAnswer".into();
        turn.model_display_name = "Local · Work · Reviewed side".into();
        write(&path, &chat_and_notes).unwrap();
        let mut restored = load(&path).unwrap();
        let turn = restored.turn(id).unwrap();
        assert_eq!(turn.thinking, "");
        assert_eq!(turn.answer.as_ref(), "<think>details</think>\nAnswer");
        assert_eq!(turn.model_display_name, "Local · Work · Reviewed side");
    }

    #[test]
    fn restored_reply_requires_a_preceding_answer_for_the_same_note_and_repository() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut book = ChatAndNoteState::default();
        let first = book.submit(Some(7), ComposerDraft::default());
        let t = book.turn(first).unwrap();
        t.status = RequestStatus::Complete;
        t.answer = "Homebrew".into();
        let reply = book.submit(Some(7), ComposerDraft::default());
        book.turn(reply).unwrap().reply_to = Some(first);
        write(&path, &book).unwrap();
        assert_eq!(
            load(&path).unwrap().turn(reply).unwrap().reply_to,
            Some(first)
        );
        book.turn(first).unwrap().repo = Some("other".into());
        write(&path, &book).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn a_second_window_cannot_overwrite_the_first_windows_chats() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut writer = ChatAndNoteStore::at(path.clone()).unwrap();
        let ctx = Context::default();
        writer.install(&ctx);
        with(&ctx, |s| {
            s.chat_and_notes.submit(
                None,
                ComposerDraft {
                    quotes: vec![],
                    text: "pending".into(),
                    model: Some(ModelSelection::Api { config_id: 1 }),
                },
            );
            s.chat_and_notes.tool_tabs.chats[0].input.text = "resume".into();
        });
        let mut other = ChatAndNoteStore::at(path.clone()).unwrap();
        assert!(!other.saves_chats_and_notes());
        let secondary = Context::default();
        other.install(&secondary);
        writer.finish(&ctx);
        other.finish(&secondary);
        let restored = load(&path).unwrap();
        let chat = &restored.tool_tabs.chats[0];
        assert_eq!(chat.input.text, "resume");
        assert_eq!(chat.turns[0].status, RequestStatus::Cancelled);
    }
    #[test]
    fn invalid_chat_indices_are_rejected_before_paint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut chat_and_notes = ChatAndNoteState::default();
        chat_and_notes.tool_tabs.active_chat_index = Some(8);
        write(&path, &chat_and_notes).unwrap();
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
        let mut history = ChatAndNoteStore::at(path.clone()).unwrap();
        assert!(history.chat_and_notes.tool_tabs.chats.is_empty());
        assert!(history.chat_and_notes.notes.is_empty());
        assert!(history.chat_and_notes.models.api_models.is_empty());
        assert!(history.chat_and_notes.models.last_selected.is_none());
        for name in prior_files {
            assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"broken");
        }
        let ctx = Context::default();
        history.install(&ctx);
        history.finish(&ctx);
        std::fs::write(&path, b"broken").unwrap();
        assert!(ChatAndNoteStore::at(path).is_err());
    }

    #[test]
    fn reopened_chat_keeps_its_local_note_and_draft_while_references_has_focus() {
        use crate::ui::ai::{Location, ToolTab};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HISTORY_FILE);
        let mut state = ChatAndNoteState::default();
        let key = state.note(Location {
            document: super::super::tests::document(),
            lines: None,
        });
        state.submit(
            Some(key),
            ComposerDraft {
                text: "Why?".into(),
                ..ComposerDraft::default()
            },
        );
        state.tool_tabs.chats[0].input.text = "Follow up".into();
        state.tool_tabs.select(ToolTab::References);
        write(&path, &state).unwrap();

        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let tabs = &json["tool_tabs"];
        assert_eq!(tabs["selected_tool_tab"], "references");
        assert_eq!(tabs["active_chat_index"], 0);
        assert!(tabs.get("inspection").is_none());
        let chat = &tabs["chats"][0];
        assert_eq!(chat["input"]["text"], "Follow up");
        assert_eq!(chat["turns"][0]["note_key"], key);

        let mut restored = load(&path).unwrap();
        restored.submit(
            None,
            ComposerDraft {
                text: "A second question".into(),
                ..ComposerDraft::default()
            },
        );
        assert_eq!(restored.tool_tabs.chats.len(), 1);
        let chat = &restored.tool_tabs.chats[0];
        assert_eq!(chat.input.text, "Follow up");
        assert_eq!(chat.turns.len(), 2);
        assert_eq!(chat.turns[0].note_key, Some(restored.notes[0].key));
        assert_eq!(chat.turns[1].note_key, None);
    }
}
