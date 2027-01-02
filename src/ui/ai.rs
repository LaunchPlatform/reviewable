//! Local conversations and notes shared by the AI panel and document hosts.
mod actions;
pub(super) mod annotations;
mod chat_store;
pub(super) mod cli_providers;
pub(super) mod console;
use super::{inspection as panel, tool_dock as dock};
pub(super) mod live;
mod model_preferences;
pub(super) mod models;
pub(super) mod motion;

pub(super) mod quotes;
mod surface;
pub(super) mod widgets;
use super::worker::Worker;
use crate::shell::{ViewKind, ViewSnapshot, markdown::Markdown};
pub use chat_store::ChatAndNoteStore;
use egui::Context;
use models::ModelSelection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use widgets::{ToolTab, ToolTabs};

// The default input has no selected destination.
const NO_MODEL: usize = 0;
pub(super) const FIRST: u64 = 1 << 62;

#[derive(Serialize, Deserialize, Clone, Default)]
struct ComposerDraft {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    quotes: Vec<quotes::Quote>,
    text: String,
    model: Option<ModelSelection>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Document {
    repo: String,
    view: ViewSnapshot,
    blob: Option<String>,
    before_path: Option<String>,
    before_oid: Option<String>,
}
impl Document {
    fn matches(&self, other: &Self) -> bool {
        let (a, b) = (&self.view, &other.view);
        self.repo == other.repo
            && a.kind == b.kind
            && a.path == b.path
            && self.blob == other.blob
            && match a.kind {
                ViewKind::File => true,
                ViewKind::Diff => a.endpoints == b.endpoints,
                _ => {
                    a.requested_head == b.requested_head
                        && a.requested_base == b.requested_base
                        && a.pull.as_ref().is_some_and(|p| p.file.is_some())
                            == b.pull.as_ref().is_some_and(|p| p.file.is_some())
                }
            }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Range {
    source_side: Option<crate::diff::SourceSide>,
    start: u32,
    end: u32,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Location {
    document: Document,
    lines: Option<Range>,
}
impl Range {
    fn is_before(&self) -> bool {
        self.source_side == Some(crate::diff::SourceSide::Before)
    }
}

impl Location {
    fn source_label(&self, excerpt: Option<crate::shell::Excerpt>) -> String {
        let Some(lines) = &self.lines else {
            return format!("{} · Whole file", self.document.view.path);
        };
        let path = if lines.is_before() {
            self.document
                .before_path
                .as_ref()
                .unwrap_or(&self.document.view.path)
        } else {
            &self.document.view.path
        };
        let (start, end) = (lines.start, lines.end);
        match excerpt.filter(|c| c.end > 0) {
            // Scalar offsets are half-open. Show one-based inclusive columns.
            Some(cols) if start == end => format!(
                "{path}:{start}:{}–{}",
                cols.start.saturating_add(1),
                cols.end
            ),
            Some(cols) => format!(
                "{path}:{start}:{}–{end}:{}",
                cols.start.saturating_add(1),
                cols.end
            ),
            None if start == end => format!("{path}:{start}"),
            None => format!("{path}:{start}–{end}"),
        }
    }
    fn destination(&self) -> ViewSnapshot {
        let mut v = self.document.view.clone();
        v.reference = None;
        v.name.clear();
        v.hunk_index = None;
        v.hunk_at = 0;
        v.line = self.lines.as_ref().map_or(0, |r| r.start);
        v.highlight_source = self.lines.as_ref().and_then(|r| r.source_side);
        if v.highlight_source == Some(crate::diff::SourceSide::Before) {
            v.split = true;
        }
        let end = self.lines.as_ref().map_or(0, |r| r.end);
        if v.pull.is_none() {
            let base = v.highlight_source == Some(crate::diff::SourceSide::Before);
            let oid = v.endpoints.as_ref().map(|e| {
                if base {
                    e.before_oid.as_str()
                } else {
                    e.after_oid.as_str()
                }
            });
            let path = if base {
                self.document.before_path.as_ref().unwrap_or(&v.path)
            } else {
                &v.path
            };
            v.address = crate::symbols::line_note_address(oid, path, v.line, end);
        } else {
            v.address
                .truncate(v.address.find('#').unwrap_or(v.address.len()));
            if v.line > 0 {
                use std::fmt::Write;
                let _ = write!(v.address, "#L{}", v.line);
            }
        }
        if let Some(p) = &mut v.pull {
            p.comment_id = None;
            p.diff_span = None;
            if let Some(f) = &mut p.file {
                f.line = v.line;
                f.span = None;
            }
        }
        v
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub(in crate::ui) enum RequestStatus {
    Queued,
    Pending,
    Complete,
    Cancelled,
    Failed,
}
pub(in crate::ui) struct Approval {
    pub detail: String,
    pub decision: std::sync::OnceLock<bool>,
}
pub(in crate::ui) struct ToolCall {
    pub approval: std::sync::OnceLock<Approval>,
    pub name: &'static str,
    pub status: std::sync::OnceLock<&'static str>,
}

/// Save coordinates only. Retries must obtain source from the matching document.
#[derive(Serialize, Deserialize, Clone, Copy)]
struct HoverContext {
    definition: Option<(u32, u32)>,
}

#[derive(Clone, Copy)]
enum Intent {
    Question,
    Revise(usize),
    Explain(HoverContext),
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum SourceScope {
    QuestionOnly,
    VisiblePatchOnly,
    Side(crate::diff::SourceSide),
}

#[derive(Serialize, Deserialize, Clone)]
struct ChatTurn {
    // Preserve the exact prefix in memory without persisting extra source.
    #[serde(skip)]
    prompt: Option<Arc<str>>,
    conversational: bool,
    #[serde(skip)]
    edit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry_of: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    quotes: Vec<quotes::Quote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<live::Cursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resume: Option<live::Cursor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hover: Option<HoverContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<annotations::Revision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    proposals: Vec<annotations::Proposal>,
    #[serde(skip)]
    annotation_notice: Option<&'static str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    excerpt: Option<crate::shell::Excerpt>,
    id: u64,
    note_key: Option<u64>,
    question: Arc<str>,
    model_display_name: String,
    source_scope: Option<SourceScope>,
    repo: Option<String>,
    error: String,
    #[serde(skip)]
    retry_notice: Option<&'static str>,
    model: usize,
    status: RequestStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    thinking: String,
    #[serde(skip)]
    activity: Option<actions::Activity>,
    #[serde(skip)]
    streaming: Option<Arc<Markdown>>,
    answer: Arc<str>,
    #[serde(skip)]
    rendered: Option<Arc<Markdown>>,
}
#[derive(Serialize, Deserialize, Clone)]
struct LocalNote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<jiff::Timestamp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    versions: Vec<String>,
    #[serde(skip)]
    revision_target: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    annotation: Option<annotations::Proposal>,
    key: u64,
    location: Location,
    dismissed: bool,
    collapsed: bool,
    #[serde(skip)]
    unread_reply: Option<u64>,
    input: ComposerDraft,
    #[serde(skip)]
    editing: bool,
}
#[derive(Serialize, Deserialize, Clone)]
struct ChatAndNoteState {
    tool_tabs: ToolTabs<ComposerDraft, ChatTurn>,
    notes: Vec<LocalNote>,
    #[serde(skip)]
    models: models::ModelRegistry,
    next: u64,
}
impl Default for ChatAndNoteState {
    fn default() -> Self {
        Self {
            tool_tabs: ToolTabs {
                selected_tool_tab: ToolTab::CallPaths,
                inspection: ToolTab::CallPaths,
                active_chat_index: None,
                chats: vec![],
            },
            notes: vec![],
            models: models::ModelRegistry::default(),
            next: FIRST,
        }
    }
}
impl ChatAndNoteState {
    fn note(&mut self, location: Location) -> u64 {
        let key = self.next;
        self.next += 1;
        self.notes.push(LocalNote {
            created: None,
            versions: vec![],
            revision_target: None,
            annotation: None,
            key,
            location,
            dismissed: false,
            collapsed: false,
            unread_reply: None,
            input: ComposerDraft {
                model: self.annotation_model(),
                ..ComposerDraft::default()
            },
            editing: true,
        });
        key
    }
    fn has_turns(&self, key: u64) -> bool {
        self.tool_tabs
            .chats
            .iter()
            .any(|c| c.turns.iter().any(|m| m.note_key == Some(key)))
    }
    fn annotation_model(&self) -> Option<ModelSelection> {
        self.models.last_selected.clone().or_else(|| self.model())
    }
    fn model(&self) -> Option<ModelSelection> {
        self.tool_tabs.active_chat_index.map_or_else(
            || self.models.new_chat_model(),
            |i| self.tool_tabs.chats[i].input.model.clone(),
        )
    }
    fn turn(&mut self, id: u64) -> Option<&mut ChatTurn> {
        self.tool_tabs
            .chats
            .iter_mut()
            .flat_map(|c| &mut c.turns)
            .find(|m| m.id == id)
    }
    fn submit(&mut self, note_key: Option<u64>, input: ComposerDraft) -> u64 {
        // Only the first turn sets the creation time for a local note.
        if let Some(key) = note_key
            && !self.has_turns(key)
            && let Some(note) = self.notes.iter_mut().find(|n| n.key == key)
            && note.annotation.is_none()
        {
            note.created = Some(jiff::Timestamp::now());
        }
        let id = self.next;
        self.next += 1;
        let model = self.models.resolve_registry_id(input.model.as_ref());
        self.tool_tabs.submit(ChatTurn {
            prompt: None,
            conversational: true,
            edit: None,
            retry_of: None,
            reply_to: None,
            next: None,
            resume: None,
            hover: None,
            revision: None,
            proposals: vec![],
            annotation_notice: None,
            excerpt: None,
            id,
            note_key,
            question: input.text.into(),
            quotes: input.quotes,
            repo: None,
            error: String::new(),
            retry_notice: None,
            model_display_name: self.models.label(model).to_owned(),
            source_scope: None,
            model,
            status: RequestStatus::Pending,
            thinking: String::new(),
            activity: None,
            streaming: None,
            answer: Arc::default(),
            rendered: None,
        });
        if let Some(i) = self.tool_tabs.active_chat_index {
            self.tool_tabs.chats[i].input.model = input.model;
        }
        id
    }
}

// Only consume leading blocks. A later tag may be part of a code sample.
fn split_thinking(mut answer: &str) -> (String, &str) {
    let mut thinking = String::new();
    while let Some(rest) = answer.trim_start().strip_prefix("<think>") {
        let (details, body) = rest.split_once("</think>").unwrap_or((rest, ""));
        if !thinking.is_empty() {
            thinking.push_str("\n\n");
        }
        thinking.push_str(details.trim());
        answer = body.trim_start_matches(['\r', '\n']);
    }
    (thinking, answer)
}

fn render(text: &str, cancel: &AtomicBool) -> Arc<Markdown> {
    Arc::new(Markdown::ai_reply(text, cancel, |_| None))
}
type Reply = Option<(String, Arc<Markdown>)>;
#[derive(Clone)]
pub(super) struct SourceFlash {
    github: bool,
    lines: Range,
    excerpt: Option<crate::shell::Excerpt>,
    until: Option<f64>,
}

impl SourceFlash {
    pub(super) fn start(&self, side: u8) -> Option<(u32, usize)> {
        let column = self.excerpt?.start;
        (side == u8::from(!self.lines.is_before())).then_some((self.lines.start, column))
    }

    pub(super) fn columns(
        &self,
        line: u32,
        side: u8,
        len: usize,
    ) -> Option<std::ops::Range<usize>> {
        let r = &self.lines;
        if side != u8::from(!r.is_before()) || !(r.start..=r.end).contains(&line) {
            return None;
        }
        let mut cols = 0..len;
        if let Some(excerpt) = self.excerpt {
            if line == r.start {
                cols.start = excerpt.start;
            }
            if line == r.end {
                cols.end = excerpt.end;
            }
        }
        (cols.start <= cols.end && cols.end <= len).then_some(cols)
    }
}

#[derive(Default)]
struct State {
    page: Option<Document>,
    preview_y: Option<f32>,
    restore_preview: Option<(Document, Option<f32>)>,
    transcript: widgets::Transcript,
    chat_and_notes: ChatAndNoteState,
    settings: models::Settings,
    live: live::Live,
    console: console::Console,
    document: Option<Document>,
    reveal_chat: Option<u64>,
    reveal_code: Option<u64>,
    entry: Option<(u64, motion::Entry)>,
    highlight: Option<(u64, f64)>,
    focus: Option<u64>,
    focus_chat: Option<usize>,
    open: bool,
    jump: Option<Location>,
    source_flash: Option<(Document, SourceFlash)>,
    dirty: bool,
    store: Option<chat_store::ChatAndNoteWriter>,
}
impl State {
    fn send(&mut self, ctx: &Context, note_key: Option<u64>, input: ComposerDraft) {
        let note =
            note_key.and_then(|key| self.chat_and_notes.notes.iter_mut().find(|n| n.key == key));
        let excerpt = note
            .as_deref()
            .and_then(|n| n.annotation.as_ref())
            .map(annotations::Proposal::excerpt);
        let version = note.and_then(|n| {
            (n.revision_target.take() == input.model && excerpt.is_some() && input.model.is_some())
                .then_some(n.versions.len())
        });
        self.send_with_excerpt(
            ctx,
            note_key,
            input,
            excerpt,
            version.map_or(Intent::Question, Intent::Revise),
        );
    }

    fn send_with_excerpt(
        &mut self,
        ctx: &Context,
        note_key: Option<u64>,
        input: ComposerDraft,
        excerpt: Option<crate::shell::Excerpt>,
        intent: Intent,
    ) {
        self.send_at(ctx, note_key, input, excerpt, intent, None);
    }
    fn send_at(
        &mut self,
        ctx: &Context,
        note_key: Option<u64>,
        input: ComposerDraft,
        excerpt: Option<crate::shell::Excerpt>,
        intent: Intent,
        retry: Option<(u64, Option<live::Cursor>)>,
    ) {
        let id = self.chat_and_notes.submit(note_key, input);
        if let Some(turn) = self.chat_and_notes.turn(id) {
            if let Some((original, resume)) = retry {
                turn.retry_of = Some(original);
                turn.resume = resume;
            }
            turn.excerpt = excerpt;
            match intent {
                Intent::Question => {}
                Intent::Revise(version) => {
                    turn.revision = Some(annotations::Revision::new(version));
                }
                Intent::Explain(hover) => turn.hover = Some(hover),
            }
        }
        self.open = true;
        self.dirty = true;
        self.enqueue(ctx, id);
    }
    fn complete(&mut self, id: u64, result: Reply) {
        if let Some(m) = self.chat_and_notes.turn(id)
            && m.status == RequestStatus::Pending
        {
            m.streaming = None;
            if let Some((text, body)) = result {
                m.answer = text.into();
                m.rendered = Some(body);
                m.status = RequestStatus::Complete;
                if let Some(key) = m.note_key
                    && let Some(note) = self.chat_and_notes.notes.iter_mut().find(|n| n.key == key)
                    && note.collapsed
                {
                    note.unread_reply = Some(id);
                }
            } else {
                m.status = RequestStatus::Failed;
            }
            self.dirty = true;
        }
    }
    fn cancel(&mut self, id: u64) {
        self.console.finish(id, RequestStatus::Cancelled, "");
        self.live.cancel(id);
        if let Some(m) = self.chat_and_notes.turn(id)
            && m.status == RequestStatus::Pending
        {
            m.streaming = None;
            m.status = RequestStatus::Cancelled;
            self.dirty = true;
        }
    }
}
// Only the UI accesses this window-local handle. Workers receive immutable request data.
fn with<R>(ctx: &Context, f: impl FnOnce(&mut State) -> R) -> R {
    let handle = ctx.data_mut(|d| {
        Arc::clone(d.get_temp_mut_or_default::<Arc<Mutex<State>>>(egui::Id::unique("ai-state")))
    });
    let mut state = handle
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut state)
}

pub(super) fn has_available_model(ctx: &Context) -> bool {
    with(ctx, |s| {
        let models = &s.chat_and_notes.models;
        !models.registered_cli_models.is_empty()
            || models
                .api_models
                .iter()
                .any(models::ApiModelConfig::available)
    })
}

#[cfg(any(test, feature = "storybook"))]
pub(super) fn select_fixture_model(ctx: &Context) {
    with(ctx, |s| {
        let id = s
            .chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "fixture");
        s.chat_and_notes.models.remember(id);
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::unique("ai-registry"),
                Arc::new(s.chat_and_notes.models.clone()),
            )
        });
    });
}
#[cfg(feature = "storybook")]
pub(super) fn ai_annotation_queue(
    ctx: &Context,
    model_display_name: &str,
    pending: Option<&str>,
    questions: &[&str],
) -> (u64, u64) {
    with(ctx, |s| {
        s.chat_and_notes.tool_tabs.create();
        let document = Document {
            repo: "/repo".into(),
            view: super::fixtures::view("cache.rs", ViewKind::File, 43, "load"),
            blob: None,
            before_path: None,
            before_oid: None,
        };
        s.document = Some(document.clone());
        let key = s.chat_and_notes.note(Location {
            document,
            lines: Some(Range {
                source_side: None,
                start: 43,
                end: 43,
            }),
        });
        if let Some(note) = s.chat_and_notes.notes.last_mut() {
            note.editing = false;
            note.collapsed = pending.is_some();
        }
        // A synthetic pending turn holds the queue without starting a provider.
        // Only link it to the annotation in the thinking example.
        let active = s
            .chat_and_notes
            .submit(pending.map(|_| key), ComposerDraft::default());
        if let Some(question) = pending
            && let Some(turn) = s.chat_and_notes.turn(active)
        {
            turn.question = question.into();
            model_display_name.clone_into(&mut turn.model_display_name);
        }
        for question in questions {
            let id = s.chat_and_notes.submit(
                Some(key),
                ComposerDraft {
                    text: (*question).into(),
                    ..ComposerDraft::default()
                },
            );
            if let Some(turn) = s.chat_and_notes.turn(id) {
                model_display_name.clone_into(&mut turn.model_display_name);
            }
            s.enqueue(ctx, id);
        }
        (key, active)
    })
}

#[cfg(feature = "storybook")]
pub(super) fn finish_annotation_reply(ctx: &Context, id: u64, answer: &str) {
    use crate::shell::markdown::{Block, Cell, Span, Style};
    let body = Markdown(vec![Block::Line(Cell {
        spans: vec![Span {
            text: answer.into(),
            style: Style::Text {
                strong: false,
                emphasis: false,
                heading: None,
                strike: false,
            },
            link: None,
            revision: None,
            edits: None,
        }],
        ..Cell::default()
    })]);
    with(ctx, |s| {
        s.complete(id, Some((answer.into(), Arc::new(body))));
    });
}

#[cfg(feature = "storybook")]
pub(super) fn ai_annotation_queue_visible(ctx: &Context, key: u64) -> bool {
    with(ctx, |s| {
        s.attachments("cache.rs")
            .iter()
            .any(|block| block.key == key)
    })
}

/// After the event loop stops, release CLI handles and finish credential cleanup.
pub fn shutdown_cli_providers(ctx: &Context) {
    let cli_providers = with(ctx, |s| {
        s.live = live::Live::default();
        std::mem::take(&mut s.settings.cli_providers)
    });
    cli_providers.shutdown();
    reviewable_ai::worker::wait_for_cleanup();
}

// Only the application drives real CLI connections. Storybook also polls
// context state, but must never access the user's saved sign-in.
pub(super) fn providers(ctx: &Context, repository: Option<&std::path::Path>) {
    with(ctx, |s| {
        s.settings.cli_providers.startup(
            ctx,
            repository,
            reviewable_ai::installation::SavedLogin::find,
        );
    });
}

pub(super) fn poll(ctx: &Context, tabs: &crate::shell::TabStrip) {
    with(ctx, |s| {
        if !tabs
            .tabs()
            .iter()
            .any(|tab| tab.view.kind == ViewKind::Internal(crate::shell::InternalPage::AiModels))
        {
            s.settings.leave();
        }
        s.dirty |= s.settings.poll(&mut s.chat_and_notes.models);
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::unique("ai-registry"),
                Arc::new(s.chat_and_notes.models.clone()),
            )
        });
        s.poll_live();
        s.advance_queue(ctx);
        s.dirty |= s
            .settings
            .cli_providers
            .retire(&mut s.chat_and_notes.models, |id| s.live.active_model(id));
        s.console.poll_export(ctx);
        if s.dirty
            && let Some(store) = &s.store
        {
            store.save(&s.chat_and_notes);
            s.dirty = false;
        }
    });
}
pub(super) use surface::{ask, blocks, header, inline, whole};
#[cfg(feature = "storybook")]
pub(super) use surface::{continue_ai_review, model_actions};
fn quoted(text: &str) -> String {
    format!("> {}", text.replace('\n', "\n> "))
}

pub(super) fn follow_github(ctx: &Context, url: &str, target: super::tabs::TabTarget) {
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("ai-github"),
            Some((url.to_owned(), target)),
        )
    });
}

pub(super) fn take_github(ctx: &Context) -> Option<(String, super::tabs::TabTarget)> {
    ctx.data_mut(|data| data.remove_temp(egui::Id::unique("ai-github")))
        .flatten()
}

pub(super) fn take_settings(ctx: &Context) -> Option<super::command_panel::TabPlacement> {
    ctx.data_mut(|d| d.remove_temp(egui::Id::unique("manage-ai")).flatten())
}
pub(super) fn is_note(key: u64) -> bool {
    (FIRST..crate::ui::viewer::DRAFT_KEY).contains(&key)
}
impl super::ReviewApp {
    pub(super) fn prepare_ai(&self, ctx: &Context) {
        let page = self
            .internal_page()
            .and_then(|page| {
                if let crate::shell::InternalPage::PullRequest(n) = page {
                    self.pulls.snapshot().filter(|view| {
                        view.kind.workspace() == Some(crate::shell::InternalPage::PullRequest(n))
                    })
                } else {
                    Some(self.tabs.active().view.clone())
                }
            })
            .map(|view| Document {
                repo: view
                    .pull
                    .as_ref()
                    .map(|p| p.repository.clone())
                    .unwrap_or_default(),
                view,
                blob: None,
                before_oid: self.pulls.before_oid().map(str::to_owned),
                before_path: self.pulls.before_path().map(str::to_owned),
            });
        let document = if self.internal_page().is_some() {
            page.clone()
                .filter(|d| matches!(d.view.kind, ViewKind::PullDiff(_)))
        } else {
            self.session.as_ref().map(|session| {
                let blob = match &session.center {
                    super::SourceDocument::File {
                        blob:
                            Some(
                                crate::worktree::LoadedBlob::Source { sha256, .. }
                                | crate::worktree::LoadedBlob::DisplayOnly(sha256)
                                | crate::worktree::LoadedBlob::NonText(sha256),
                            ),
                        ..
                    } => Some(sha256.clone()),
                    super::SourceDocument::File { id, .. } => {
                        Some(format!("unindexed-{}-{id}", std::process::id()))
                    }
                    _ => None,
                };
                Document {
                    repo: session.root.to_string_lossy().into_owned(),
                    view: self.capture(),
                    // The editor normally supplies this while painting. Expanded
                    // An expanded tool panel hides the document area but must keep the same citation scope.
                    before_oid: None,
                    before_path: if self.tool_dock.expanded {
                        super::text_view::before_path(session).map(str::to_owned)
                    } else {
                        None
                    },
                    blob,
                }
            })
        };
        with(ctx, |s| {
            // PR navigation promotes a tree file to its diff once the comparison
            // arrives. Only GitHub line links follow that change in presentation.
            if let Some((target, flash)) = &mut s.source_flash
                && flash.github
                && !flash.lines.is_before()
                && let Some(pull) = target.view.pull.as_mut()
                && pull.file.is_some()
                && document
                    .as_ref()
                    .is_some_and(|d| d.view.pull.as_ref().is_some_and(|p| p.file.is_none()))
            {
                pull.file = None;
            }
            // A cancelled or failed restore must not light up a later visit.
            if self.view_wait.is_none()
                && let Some((target, _)) = &s.source_flash
                && !document.as_ref().is_some_and(|doc| doc.matches(target))
            {
                s.source_flash = None;
            }
            // An expanded tool panel can skip painting the editor entirely.
            s.live.source = document.as_ref().and_then(|doc| {
                let center = if matches!(doc.view.kind, ViewKind::PullDiff(_)) {
                    self.pulls.review_document()?
                } else {
                    &self.session.as_ref()?.center
                };
                live::Source::capture(center, &doc.view.path)
            });
            s.live.tree = document
                .as_ref()
                .filter(|d| {
                    matches!(d.view.kind, ViewKind::PullDiff(_))
                        && self.pulls.snapshot_oid() == Some(d.view.requested_head.as_str())
                })
                .and_then(|_| self.pulls.snapshot_tree().cloned());
            s.page = page.filter(|p| !matches!(p.view.kind, ViewKind::PullDiff(_)));
            s.preview_y = None;
            s.document = document;
        });
    }
    pub(super) fn finish_ai(&mut self, ctx: &Context) {
        live::finish_request(ctx);
        if let Some((url, target)) = take_github(ctx) {
            if let Some((view, end)) = self.pulls.github_citation(&url) {
                self.tool_dock.expanded = false;
                with(ctx, |s| {
                    s.reveal_code = None;
                    s.source_flash = (end > 0).then(|| {
                        let doc = Document {
                            repo: self.pulls.repository().to_owned(),
                            view: view.clone(),
                            blob: None,
                            before_path: None,
                            before_oid: None,
                        };
                        let lines = Range {
                            source_side: view.highlight_source,
                            start: view.line,
                            end,
                        };
                        (
                            doc,
                            SourceFlash {
                                github: true,
                                lines,
                                excerpt: None,
                                until: None,
                            },
                        )
                    });
                });
                self.navigate(&view, target);
                ctx.request_repaint();
            } else {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
        }
        let (open, jump) = with(ctx, |s| (std::mem::take(&mut s.open), s.jump.take()));
        if open {
            if self.tool_dock.windows.contains(dock::DockTool::Ai) {
                dock::DockTool::Ai.focus(ctx);
            } else {
                self.tool_dock.open = true;
            }
            ctx.request_repaint();
        }
        if let Some(location) = jump {
            self.tool_dock.expanded = false;
            let mut dest = if location.lines.is_none() {
                location.document.view.clone()
            } else {
                location.destination()
            };
            if let Some(view) = with(ctx, |s| {
                s.document
                    .as_ref()
                    .filter(|doc| doc.matches(&location.document))
                    .map(|doc| doc.view.clone())
            }) {
                dest.split =
                    dest.highlight_source == Some(crate::diff::SourceSide::Before) || view.split;
                dest.before_pane_width_share = view.before_pane_width_share;
            } else if let Some(endpoints) = &dest.endpoints {
                // A saved branch may now point elsewhere. Restore the immutable comparison.
                dest.compare = crate::git::CompareKind::Commits;
                dest.requested_base.clone_from(&endpoints.before_oid);
                dest.requested_head.clone_from(&endpoints.after_oid);
            }
            let same_repo = if let Some(pull) = &dest.pull {
                pull.repository == self.pulls.repository()
            } else if matches!(dest.kind, ViewKind::Internal(_)) {
                true
            } else {
                self.session
                    .as_ref()
                    .is_some_and(|session| session.root.to_string_lossy() == location.document.repo)
            };
            if same_repo {
                self.navigate(&dest, super::tabs::TabTarget::Current);
            } else {
                with(ctx, |s| {
                    s.reveal_code = None;
                    s.source_flash = None;
                    s.restore_preview = None;
                });
                self.error = Some("Open the original repository to visit this annotation.".into());
            }
            ctx.request_repaint();
        }
    }
}

pub(super) fn source_path(ctx: &Context, path: Option<&str>, center: &super::SourceDocument) {
    with(ctx, |s| {
        s.live.source = s
            .document
            .as_ref()
            .and_then(|doc| live::Source::capture(center, &doc.view.path));
    });
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        with(ctx, |s| {
            if let Some(doc) = &mut s.document {
                doc.before_path = Some(path.to_owned());
            }
        });
    }
}

pub(super) fn explain(
    ctx: &Context,
    hover: &super::Hover,
    target: super::hover_toolbar::ExplainTarget,
) {
    let Some(line) = hover.line else { return };
    with(ctx, |s| {
        let Some(document) = s.document.clone().filter(|d| d.view.path == hover.file) else {
            return;
        };
        let lines = Some(Range {
            source_side: document.view.comparison_side(
                if hover.inspection_source == Some(panel::InspectionSource::Before) {
                    crate::diff::SourceSide::Before
                } else {
                    crate::diff::SourceSide::After
                },
            ),
            start: line,
            end: line,
        });
        let model = s.chat_and_notes.model();
        let key = s.chat_and_notes.note(Location { document, lines });
        s.entry = Some((key, motion::Entry::Submitted));
        if let Some(note) = s.chat_and_notes.notes.last_mut() {
            note.editing = false;
            note.input.model.clone_from(&model);
        }
        s.send_with_excerpt(
            ctx,
            Some(key),
            ComposerDraft {
                quotes: vec![],
                model,
                text: format!("Explain the {} `{}` here.", target.kind, hover.name),
            },
            Some(crate::shell::Excerpt {
                start: hover.start,
                end: hover.end,
            }),
            Intent::Explain(HoverContext {
                definition: target.definition,
            }),
        );
    });
}

pub(super) fn deleted(ctx: &Context, start: u32, end: u32) {
    with(ctx, |s| {
        s.compose(Some(Range {
            source_side: Some(crate::diff::SourceSide::Before),
            start,
            end,
        }));
    });
    ctx.request_repaint();
}

#[cfg(test)]
mod tests;

pub(super) fn selected_tool(
    ctx: &Context,
    state: crate::ui::tool_dock::ToolDockState,
    requested: impl FnOnce() -> Option<ToolTab>,
) -> dock::DockTool {
    use dock::DockTool;
    with(ctx, |s| {
        if (state.open || state.windows.contains(DockTool::Inspection))
            && let Some(tab) = requested()
        {
            s.chat_and_notes.tool_tabs.select(tab);
            if state.windows.contains(DockTool::Inspection) {
                DockTool::Inspection.focus(ctx);
            }
        }
        s.chat_and_notes.tool_tabs.tool()
    })
}

pub(super) fn apply_tool_selection(ctx: &Context, event: &crate::ui::tool_dock::ToolDockEvent) {
    with(ctx, |s| {
        let tool_tabs = &mut s.chat_and_notes.tool_tabs;
        let first = tool_tabs.chats.len();
        tool_tabs.dock_event(event);
        if let Some(chat) = tool_tabs.chats.get_mut(first) {
            chat.input.model = s.chat_and_notes.models.new_chat_model();
        }
        s.dirty = true;
    });
}

#[cfg(test)]
mod dock_tests;
