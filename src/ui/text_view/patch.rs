//! Isolated input state for a diff that has no local checkout.
use crate::ui::worker::Priority;
mod composer;
mod inspection;
use super::{
    Cmd, CodeState, DiffMode, DocumentChrome, DocumentPaint, LineWrap, SourceDocument,
    paint_document,
};
use crate::symbols::SymbolIndex;
use crate::ui::{
    CursorInfo,
    inspection::{self as panel, InspectionEvent, InspectionSource},
};
use crate::ui::{FileHighlights, ScrollPolicy, ScrollRequest, worker::Worker};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct ComparisonIndexes {
    pub(super) after: Arc<SymbolIndex>,
    pub(super) scopes: crate::scope_headers::SideScopes,
    pub(super) before: SymbolIndex,
    pub(super) before_path: String,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct Jump {
    pub(in crate::ui) pane: InspectionSource,
    pub(in crate::ui) line: u32,
    pub(in crate::ui) span: Option<(usize, usize)>,
}

impl Jump {
    #[cfg(test)]
    fn definition(pane: InspectionSource, line: u32) -> Self {
        Self {
            pane,
            line,
            span: None,
        }
    }
}

pub(in crate::ui) enum PatchNavigation {
    Dependency(Box<crate::shell::ViewSnapshot>),
    DefinitionTab(InspectionSource, crate::shell::PullFile),
    File {
        file: crate::shell::PullFile,
        from: Option<u32>,
    },
    InPlace {
        jump: Jump,
        from: Option<u32>,
    },
}

impl PatchNavigation {
    fn priority(&self) -> u8 {
        match self {
            Self::Dependency(_) => 3,
            Self::DefinitionTab(..) => 2,
            Self::File { .. } => 1,
            Self::InPlace { .. } => 0,
        }
    }
}

struct CachedReview {
    pull: u64,
    id: u64,
    colors: FileHighlights,
    indexes: ComparisonIndexes,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum ReviewAccess {
    #[default]
    ReadOnly,
    Submitting,
    ImmediateOnly,
    PendingOrImmediate,
}

#[derive(Default)]
pub(in crate::ui) struct PatchState {
    pub(in crate::ui) initial_comment: Option<String>,
    pub(in crate::ui) initial_line: Option<(u32, Option<(usize, usize)>)>,
    pub(in crate::ui) initial_source: Option<InspectionSource>,
    pub(in crate::ui) recovery: Option<(
        std::sync::Weak<crate::analysis::hover::Client>,
        crate::analysis::recovery::Mode,
    )>,
    chrome: DocumentChrome,
    pub(in crate::ui) project: Option<Arc<SymbolIndex>>,
    pub(in crate::ui) interactive: std::sync::Weak<crate::analysis::hover::Client>,
    pub(in crate::ui) phase: Option<crate::ui::type_hover::Phase>,
    file_index: Option<Arc<SymbolIndex>>,
    code: CodeState,
    pub(in crate::ui) search: crate::ui::app::find_bar::DocumentFind,
    pub(in crate::ui) nav: crate::ui::nav::NavState,
    pub(in crate::ui) access: ReviewAccess,
    pub(in crate::ui) zen: crate::ui::NavMode,
    pub(in crate::ui) compose_selection:
        Option<(crate::shell::ComposerMode, Option<crate::shell::Excerpt>)>,
    nav_line: Option<u32>,
    last_reveal: Option<f64>,
    hunk_policy: Option<ScrollPolicy>,
    gutter: Option<crate::ui::GutterDrag>,
    pub(in crate::ui) pull: u64,
    active_comparison_key: Option<(u64, String, String)>,

    threads_by_comparison:
        std::collections::HashMap<(u64, String, String), composer::PrThreadState>,
    document: Option<u64>,
    first_text: Option<std::time::Instant>,
    first_color: Option<std::time::Instant>,
    complete: Option<std::time::Instant>,
    recent: std::collections::VecDeque<CachedReview>,
    job: Option<Worker<ComparisonIndexes>>,
    viewports: [Option<crate::highlight::Viewport>; 2],
    paint_jobs: [Option<Worker<Option<Arc<crate::highlight::Highlighted>>>>; 2],
    scope_job: Option<Worker<crate::scope_headers::SideScopes>>,
    indexes: ComparisonIndexes,
    panes: panel::InspectionPanes,
    interactions: inspection::Interactions,
    // Paint consumes the scroll independently of the shell consuming the visit.
    // Replaying history schedules only the scroll.
    jump: Option<Jump>,
    pub(in crate::ui) navigation: Option<PatchNavigation>,
    pulse: Option<crate::ui::NavLinePulse>,
    colors: Option<FileHighlights>,
    pub(in crate::ui) split: bool,
    pub(in crate::ui) reveal: bool,
    pub(in crate::ui) ratio: Option<f32>,
    deletion: Option<usize>,
    popup: Option<egui::Rect>,
    pub(in crate::ui) wrap: LineWrap,
}

impl PatchState {
    pub(in crate::ui) fn preview(&mut self) -> &mut crate::ui::pulls::file_preview::Preview {
        &mut self.code.preview
    }

    pub(in crate::ui) fn discard_semantic_inspection(&mut self) {
        self.panes.refresh = None;
        self.panes.primary_path = None;
        self.panes.primary_refs = None;
        self.panes.primary = None;
    }

    pub(in crate::ui) fn restore_syntax(&mut self) {
        self.interactive = std::sync::Weak::new();
        self.interactions.hover = None;
        self.code.type_hover = None;
        self.project = None;
        if let Some(file) = &self.file_index {
            self.indexes.after = Arc::clone(file);
        }
    }

    pub(in crate::ui) fn inspection_mut(&mut self) -> &mut panel::InspectionPanes {
        &mut self.panes
    }

    #[cfg(test)]
    pub(in crate::ui) fn visible_color(&self) -> bool {
        self.code.visible_tokens > 0
    }
    pub(in crate::ui) fn start_timing(&mut self, start: std::time::Instant) {
        self.first_text = Some(start);
        self.first_color = self.first_text;
        self.complete = self.first_text;
    }
    pub(in crate::ui) fn open_find(&mut self, center: &SourceDocument) {
        self.search
            .open(self.painted_mode(), Some(center), &mut self.code);
    }
    pub(in crate::ui) fn pan_code(&mut self, delta: super::PanDelta) {
        self.code.pan.pending = delta;
    }

    pub(in crate::ui) fn reset_navigation(&mut self) {
        self.nav
            .sync_to_hunk(self.mode(), self.nav.file_view().pulse_side());
        self.nav_line = None;
        self.compose_selection = None;
        self.nav.clear_list_cursors();
    }

    pub(in crate::ui) fn sync_navigation(&mut self) {
        if self.nav.level() == crate::ui::nav::NavLevel::File {
            self.reset_navigation();
        }
        self.nav.sync_diff_layout(self.mode());
    }

    pub(in crate::ui) fn page_lines(&self) -> u32 {
        let placed = self.code.viewer_layout.as_ref().map(|c| {
            (
                c.layout.as_ref(),
                self.code.scroll_offset.map_or(0., |o| o.y),
            )
        });
        super::visible_line_count(self.code.viewport, placed)
            .unwrap_or(crate::ui::nav::DEFAULT_PAGE_LINES)
    }

    pub(in crate::ui) fn focus_line(&mut self, line: u32) {
        self.nav.set_line_cursor(line);
        self.nav_line = Some(line);
        self.reveal = false;
    }

    fn navigation_scroll(
        &mut self,
        parsed: &crate::diff::ParsedDiff,
        cache: &crate::ui::DiffCache,
    ) -> Option<ScrollRequest> {
        let line = self.nav_line.take()?;
        let row = super::diff_row_for_side_line(
            parsed,
            &cache.unified,
            line,
            self.painted_mode(),
            self.nav.file_view().pulse_side(),
        )?;
        Some(ScrollRequest::range(
            row,
            row,
            ScrollPolicy::AvoidBottom(crate::ui::app::nav::ZEN_HUD_CLEARANCE),
        ))
    }

    pub(in crate::ui) fn poll(&mut self, ctx: &egui::Context) {
        self.code.minimap.poll_minimap(ctx);
        self.search.poll_find();
    }

    pub(in crate::ui) fn clear_cached_review(&mut self) {
        self.clear_document();
        self.recent.clear();
    }

    fn park_review(&mut self) {
        // The document cache outlives a PR visit and its analysis permissions.
        if let Some(file) = self.file_index.take() {
            self.indexes.after = file;
        }
        if self.job.is_some()
            || self.scope_job.is_some()
            || self.paint_jobs.iter().any(Option::is_some)
        {
            self.document = None;
            self.colors = None;
            self.job = None;
            self.scope_job = None;
            self.viewports = Default::default();
            self.paint_jobs = Default::default();
            return;
        }
        if let (Some(id), Some(colors)) = (self.document.take(), self.colors.take()) {
            self.recent.push_front(CachedReview {
                pull: self.pull,
                id,
                colors,
                indexes: std::mem::take(&mut self.indexes),
            });
            self.recent.truncate(3);
        }
    }

    pub(in crate::ui) fn clear_document(&mut self) {
        if let Some(start) = self.complete.take() {
            crate::timing::record("switch-superseded", start);
        }
        self.park_review();
        *self = Self {
            recent: std::mem::take(&mut self.recent),
            threads_by_comparison: std::mem::take(&mut self.threads_by_comparison),
            split: self.split,
            zen: self.zen,
            nav: std::mem::take(&mut self.nav),
            ratio: self.ratio,
            wrap: self.wrap,
            ..Self::default()
        };
        self.reset_navigation();
    }

    fn annotation_source<'a>(
        &self,
        path: &'a str,
        change: Option<&'a crate::git::ChangedFile>,
        before_oid: &'a str,
        after_oid: &'a str,
    ) -> composer::AnnotationSource<'a> {
        composer::AnnotationSource {
            path,
            before_path: change
                .filter(|_| self.chrome != DocumentChrome::ReviewFile)
                .and_then(|file| file.old_path.as_deref())
                .unwrap_or(path),
            before_oid,
            after_oid,
        }
    }

    #[cfg(any(test, feature = "storybook"))]
    pub(in crate::ui) fn show(
        &mut self,
        ui: &mut egui::Ui,
        center: &SourceDocument,
        index: Option<usize>,
        change: Option<&crate::git::ChangedFile>,
        (before_oid, after_oid): (&str, &str),
        avatar: &dyn Fn(&str) -> Option<egui::TextureId>,
    ) -> Option<usize> {
        self.show_with_history(
            ui,
            &mut crate::ui::tab_bar::HistoryControls::default(),
            (center, change),
            index,
            (before_oid, after_oid),
            avatar,
        )
    }

    pub(in crate::ui) fn show_with_history(
        &mut self,
        ui: &mut egui::Ui,
        history: &mut crate::ui::tab_bar::HistoryControls<'_>,
        (center, change): (&SourceDocument, Option<&crate::git::ChangedFile>),
        index: Option<usize>,
        (before_oid, after_oid): (&str, &str),
        avatar: &dyn Fn(&str) -> Option<egui::TextureId>,
    ) -> Option<usize> {
        let SourceDocument::Diff {
            id,
            parsed,
            cache,
            path,
            ..
        } = center
        else {
            return None;
        };
        if !self.has_rows(ui, history, parsed, path, change) {
            return None;
        }
        let source = self.annotation_source(path, change, before_oid, after_oid);
        let layout = self.complete.map(|_| std::time::Instant::now());
        let jump = self.prepare_document(ui, center, &source);
        let target = self.mode();
        let mode = self.painted_mode();
        let mut next_mode = target;
        let mark = index.and_then(|i| cache.hunk_marks.get(i));
        let (find_active, scroll) = self.prepare_scroll(ui, center, mode, mark, jump);
        let input = self.patch_scroll_input(ui, scroll);
        let mut cmds = Vec::new();
        let drag = self
            .pointer(ui)
            .map(|drag| (drag, crate::ui::inline_annotations::initial_mode(ui.ctx())));
        let key = (self.pull, before_oid.to_owned(), after_oid.to_owned());
        self.active_comparison_key = Some(key.clone());
        let thread_state = self.threads_by_comparison.entry(key).or_default();
        thread_state.reveal_comment(path, self.initial_comment.take().as_deref());
        let visual = thread_state.select_navigation(
            &mut self.nav,
            &mut self.compose_selection,
            drag,
            &source,
            mode,
            self.zen,
        );
        thread_state.set_delivery(self.access);
        let marks = self.interactions.marks(&self.indexes);
        let hover = self.interactions.hover.as_ref();
        let washes = crate::ui::app::pin_washes(&self.interactions.pins, path, |pane| {
            Some(self.indexes.source(pane, path))
        });
        let hit = paint_document(
            ui,
            history,
            center,
            self.colors.as_ref(),
            Some(&self.indexes),
            change,
            DocumentPaint {
                session: None,
                mode: &mut next_mode,
                scroll,
                pulse: 0.,
                nav_line_pulse: crate::ui::NavLinePulse::sample(&mut self.pulse, ui.ctx()),
                nav_split_focus: (self.zen == crate::ui::NavMode::Zen)
                    .then(|| self.nav.file_view().pulse_side())
                    .flatten(),
                zen_level: (self.zen == crate::ui::NavMode::Zen).then(|| self.nav.level()),
                zen_cursor: self.nav.cursor(),
                code: &mut self.code,
                before_pane_width_share: self.ratio.unwrap_or(0.5),
                cmds: &mut cmds,
                tab_id: *id,
                occurrence: self.interactions.occurrence.as_deref(),
                mark_pane: hover.and_then(|h| h.inspection_source),
                symbol_marks: &marks,
                pin_washes: &washes,
                pins: &self.interactions.pins,
                gutter_span: visual.or_else(|| thread_state.span(path, self.gutter.as_ref(), mode)),
                hunk_at: mark.map_or(0, |m| m.anchor_line),
                hunk_index: index,
                search: &mut self.search,
                find_active,
                open_deletion: &mut self.deletion,
                deletion_popup: &mut self.popup,
                annotations: thread_state.ui(&cache.mapped_unified, avatar),
                hover_bar: self.interactions.hover.as_ref().and_then(|h| h.bar),
                chrome: self.chrome,
                line_wrap: self.wrap,
            },
        );

        if let Some(action) = self.code.hunk_action.take() {
            thread_state.select_hunk(&mut self.nav, action, &source, mode, self.zen);
        }
        thread_state.finish_selection(&mut self.nav);
        if let Some(jump) = thread_state.annotation_jump() {
            self.jump_locally(jump, None);
            ui.ctx().request_repaint();
        }
        self.record_frames(mode, layout);
        self.interact(ui, center, path, hit, &mut cmds);
        self.finish(ui, center, mode);
        if target != next_mode {
            self.switch_header(ui.ctx(), parsed, next_mode);
        }
        self.hunk_after_paint(ui, cache, index, input, cmds)
    }

    fn request_visible(&self, mode: DiffMode) {
        for (i, slot) in self.viewports.iter().enumerate() {
            let Some(view) = slot else {
                continue;
            };
            let mut first = u32::MAX;
            let mut last = 0;
            for row in &self.code.geoms {
                let old = mode == DiffMode::Split && row.display_pane == crate::ui::CodePane::Left;
                if usize::from(old) == i
                    && row.rect.is_positive()
                    && let Some(n) = row.line_no
                {
                    first = first.min(n);
                    last = last.max(n);
                }
            }
            view.request(first, last);
        }
    }

    fn record_frames(&mut self, mode: DiffMode, layout: Option<std::time::Instant>) {
        if let Some(start) = layout {
            crate::timing::record("layout-paint", start);
        }
        self.request_visible(mode);
        if let Some(start) = self.first_text.take() {
            crate::timing::record("first-text-frame", start);
        }
        if self.paint_jobs.iter().all(Option::is_none)
            && let Some(start) = self.complete.take()
        {
            crate::timing::record("highlight-finished-frame", start);
        }
        if self.code.visible_tokens > 0
            && let Some(start) = self.first_color.take()
        {
            crate::timing::record("first-color-frame", start);
        }
    }

    fn has_rows(
        &mut self,
        ui: &mut egui::Ui,
        history: &mut crate::ui::tab_bar::HistoryControls<'_>,
        parsed: &crate::diff::ParsedDiff,
        path: &str,
        change: Option<&crate::git::ChangedFile>,
    ) -> bool {
        if !parsed.lines.is_empty() {
            return true;
        }
        if let Some(start) = self.complete.take() {
            crate::timing::record("no-rows", start);
        }
        if self.document.is_none() && self.has_project_inspection() {
            // The jump already reset the old document. There are no rows to
            // reveal, but the PR index can still navigate to other files.
            self.initial_line = None;
            self.initial_source = None;
        } else {
            self.clear_document();
        }
        if self.chrome != super::DocumentChrome::Code {
            history.placeholder(ui, |ui| {
                crate::ui::ai::widgets::title(
                    ui,
                    &crate::ui::ai::widgets::Title {
                        path,
                        notice: "",
                        change,
                    },
                );
            });
        }
        ui.weak(crate::diff::empty_diff_message(parsed).unwrap_or_default());
        false
    }

    fn prepare_document(
        &mut self,
        ui: &egui::Ui,
        center: &SourceDocument,
        source: &composer::AnnotationSource<'_>,
    ) -> Option<ScrollRequest> {
        let SourceDocument::Diff {
            id, parsed, cache, ..
        } = center
        else {
            return None;
        };
        if self.document != Some(*id) {
            self.code.split_reveal = super::SplitReveal::default();
        }
        let mode = self.code.begin_layout(ui.ctx(), self.mode());
        self.code
            .sync_input_view(center, mode, &mut self.deletion, &mut self.popup);
        self.sync_document(ui.ctx(), *id, source, parsed);
        self.apply_index_and_initial_jump();
        self.sync_navigation();
        self.navigation_scroll(parsed, cache)
            .or_else(|| self.jump_scroll(ui, center, parsed, cache))
    }

    fn prepare_scroll(
        &mut self,
        ui: &mut egui::Ui,
        center: &SourceDocument,
        mode: DiffMode,
        mark: Option<&crate::diff::HunkMark>,
        jump: Option<ScrollRequest>,
    ) -> (Option<usize>, Option<ScrollRequest>) {
        if self.reveal
            && let Some(mark) = mark
        {
            self.code
                .minimap
                .start_minimap_hunk_flash(mark.anchor_line, ui.input(|i| i.time));
        }
        self.search.sync_view(Some(center), mode);
        self.search
            .shortcut(ui.ctx(), mode, Some(center), &mut self.code);
        let (find_active, find_scroll) = self.search.show(ui, Some(center), mode, &self.code);
        let scroll = jump.or(self.hunk_scroll(mark)).or(find_scroll);
        (find_active, scroll)
    }

    fn patch_scroll_input(
        &mut self,
        ui: &egui::Ui,
        scroll: Option<ScrollRequest>,
    ) -> Option<super::ScrollInput> {
        if self.chrome != DocumentChrome::Patch {
            return None;
        }
        if scroll.is_some() {
            self.code.pending_minimap_scroll = None;
            self.last_reveal = Some(ui.input(|input| input.time));
        }
        // Discard residual wheel motion even on the frame that starts a reveal.
        self.code
            .scroll_input(ui, self.last_reveal)
            .filter(|_| scroll.is_none())
    }

    fn hunk_after_paint(
        &mut self,
        ui: &egui::Ui,
        cache: &crate::ui::DiffCache,
        index: Option<usize>,
        input: Option<super::ScrollInput>,
        cmds: Vec<Cmd>,
    ) -> Option<usize> {
        use crate::ui::PendingMinimapScroll;
        for cmd in cmds {
            match cmd {
                Cmd::RevealHunk {
                    index: Some(target),
                    ..
                } => {
                    self.reset_navigation();
                    self.hunk_policy = Some(ScrollPolicy::IfOffscreen);
                    self.reveal = true;
                    ui.ctx().request_repaint();
                    return Some(target);
                }
                Cmd::ScrollToRow(row)
                | Cmd::ScrollToAnnotation { row, .. }
                | Cmd::RevealScope { row, .. } => {
                    if let Cmd::RevealScope { side, line, .. } = cmd {
                        if !self.request_navigation(PatchNavigation::InPlace {
                            from: None,
                            jump: Jump {
                                pane: if side == Some(0) {
                                    InspectionSource::Before
                                } else {
                                    InspectionSource::After
                                },
                                line,
                                span: None,
                            },
                        }) {
                            continue;
                        }
                        self.pulse = Some(crate::ui::NavLinePulse::jump(
                            side,
                            line,
                            ui.input(|i| i.time),
                        ));
                    }
                    self.code.pending_minimap_scroll = Some(match cmd {
                        Cmd::ScrollToAnnotation { key, .. } => PendingMinimapScroll::Comment(key),
                        _ => PendingMinimapScroll::Row(row),
                    });
                    ui.ctx().request_repaint();
                    return self
                        .code
                        .visible_hunk(
                            &cache.hunk_marks,
                            self.painted_mode(),
                            Some(crate::idx(row.saturating_sub(1))),
                        )
                        .filter(|&i| Some(i) != index);
                }
                Cmd::ScrubMinimap(fraction) => {
                    self.code.pending_minimap_scroll =
                        Some(PendingMinimapScroll::Fraction(fraction.clamp(0., 1.)));
                    ui.ctx().request_repaint();
                }
                Cmd::CancelMinimap => self.code.minimap.cancel_by_user(),
                _ => {}
            }
        }
        if !input?.moved(ui, &self.code) {
            return None;
        }
        self.code
            .visible_hunk(&cache.hunk_marks, self.painted_mode(), None)
            .filter(|&i| Some(i) != index)
    }

    fn apply_index_and_initial_jump(&mut self) {
        if let Some(project) = &self.project {
            self.file_index
                .get_or_insert_with(|| Arc::clone(&self.indexes.after));
            self.indexes.after = Arc::clone(project);
        } else if let Some(file) = self.file_index.take() {
            self.indexes.after = file;
        }
        if let Some((line, span)) = self.initial_line.take()
            && line > 0
        {
            self.jump = Some(Jump {
                pane: self
                    .initial_source
                    .take()
                    .unwrap_or(InspectionSource::After),
                line,
                span,
            });
        }
    }

    fn inspect(&mut self, ui: &egui::Ui, path: &str, hit: Option<crate::ui::IdentHit>) {
        if let Some(hit) = hit
            && self.job.is_none()
        {
            let pane = hit.inspection_source.unwrap_or(InspectionSource::After);
            let (symbols, file) = match pane {
                InspectionSource::After | InspectionSource::File => {
                    (self.indexes.after.as_ref(), path)
                }
                InspectionSource::Before => {
                    (&self.indexes.before, self.indexes.before_path.as_str())
                }
            };
            let info =
                CursorInfo::resolve(symbols, &hit.name, file, hit.line, hit.column, hit.role);
            if (hit.jump || hit.new_tab)
                && let Some(symbol) = &info.best
            {
                self.definition(path, pane, symbol, hit.new_tab.into(), hit.line);
                ui.ctx().request_repaint();
            }
            if hit.jump || hit.new_tab || ui.input(|i| i.pointer.primary_clicked()) {
                panel::place_inspection_click(&mut self.panes, pane, info);
            }
        }
    }

    // Full-context unified rows map directly to head lines, even in split mode.
    pub(in crate::ui) fn initial_hunk(&self, center: &SourceDocument) -> Option<usize> {
        let (line, _) = self.initial_line?;
        if self.initial_source != Some(InspectionSource::After) {
            return None;
        }
        let SourceDocument::Diff { cache, .. } = center else {
            return None;
        };
        let row = crate::idx(line.checked_sub(1)?);
        super::scroll::hunk_near_row(&cache.hunk_marks, DiffMode::Unified, row)
    }

    pub(in crate::ui) fn file_mode(&mut self) {
        self.access = ReviewAccess::ReadOnly;
        self.chrome = DocumentChrome::ReviewFile;
    }

    pub(in crate::ui) fn diff_mode(&mut self) {
        self.chrome = DocumentChrome::Patch;
    }

    pub(in crate::ui) fn menu_selection(&self, center: &SourceDocument) -> Option<String> {
        super::selection_query(Some(center), self.painted_mode(), self.code.selection)
    }

    pub(in crate::ui) fn menu_document(
        &self,
        center: &SourceDocument,
    ) -> Option<crate::ui::project_menu::Document> {
        let mut doc = crate::ui::project_menu::Document::capture(
            center,
            self.mode(),
            &self.code,
            &self.search,
        )?;
        if self.chrome == DocumentChrome::ReviewFile {
            doc.mode = None;
        }
        Some(doc)
    }
    pub(in crate::ui) fn menu_action(
        &mut self,
        ctx: &egui::Context,
        center: &SourceDocument,
        event: &crate::ui::project_menu::Event,
    ) {
        use crate::ui::project_menu::{Edit, Event, View};
        match event {
            Event::Edit(Edit::Copy, None) => self.code.copy_menu = true,
            Event::Edit(Edit::SelectAll, None) => self.code.select_all(
                center,
                self.painted_mode(),
                if self.zen == crate::ui::NavMode::Zen {
                    self.nav.file_view().pulse_side().unwrap_or(0)
                } else {
                    self.search.find.focused().side()
                },
            ),
            Event::Next | Event::Previous => {
                self.search.menu_step(crate::ui::find::FindEvent::Step {
                    backward: matches!(event, Event::Previous),
                });
            }
            Event::View(View::Linked)
                if self.chrome != DocumentChrome::ReviewFile
                    && crate::ui::pulls::file_preview::Preview::supported(center) =>
            {
                if let SourceDocument::Diff { parsed, .. } = center {
                    self.code.preview.link(center);
                    if self.mode() != DiffMode::Unified {
                        self.switch_header(ctx, parsed, DiffMode::Unified);
                    }
                }
            }
            Event::View(View::Preview)
                if crate::ui::pulls::file_preview::Preview::supported(center) =>
            {
                if self.chrome == DocumentChrome::ReviewFile {
                    self.code.preview.toggle(center);
                } else {
                    self.code.preview.render(center);
                }
            }
            Event::View(View::Layout(mode)) if self.chrome != DocumentChrome::ReviewFile => {
                if let SourceDocument::Diff { parsed, .. } = center {
                    self.code.preview.source(center);
                    if *mode != self.mode() {
                        self.switch_header(ctx, parsed, *mode);
                    }
                }
            }
            _ => {}
        }
    }

    fn switch_header(
        &mut self,
        ctx: &egui::Context,
        parsed: &crate::diff::ParsedDiff,
        mode: DiffMode,
    ) {
        let from = self.nav.file_view();
        // A gutter number from the previous layout may identify another row.
        self.pulse = None;
        self.finish_mode(mode);
        self.sync_navigation();
        let to = self.nav.file_view();
        if matches!(
            self.nav.level(),
            crate::ui::nav::NavLevel::Line | crate::ui::nav::NavLevel::Selection
        ) && let Some(line) =
            crate::ui::app::nav::map_line_between_views(parsed, from, to, self.nav.line_cursor())
        {
            self.nav.set_line_cursor(line);
            self.pulse = Some(crate::ui::NavLinePulse::new(
                to.pulse_side(),
                line,
                ctx.input(|i| i.time),
            ));
        }
        ctx.request_repaint();
    }

    fn finish_mode(&mut self, mode: DiffMode) {
        if self.chrome != DocumentChrome::ReviewFile {
            self.split = mode == DiffMode::Split;
        }
    }

    fn painted_mode(&self) -> DiffMode {
        self.code.painted_mode(self.mode())
    }

    fn mode(&self) -> DiffMode {
        if self.split && self.chrome != DocumentChrome::ReviewFile {
            DiffMode::Split
        } else {
            DiffMode::Unified
        }
    }

    fn hunk_scroll(&mut self, mark: Option<&crate::diff::HunkMark>) -> Option<ScrollRequest> {
        let reveal = std::mem::take(&mut self.reveal);
        let policy = self.hunk_policy.take().unwrap_or(ScrollPolicy::Center);
        let mark = mark.filter(|_| reveal)?;
        let layout = if self.painted_mode() == DiffMode::Split {
            crate::diff::DiffLayout::Split
        } else {
            crate::diff::DiffLayout::Unified
        };
        Some(ScrollRequest::range(
            crate::diff::hunk_scroll_row(mark, layout),
            crate::diff::hunk_scroll_end_row(mark, layout),
            policy,
        ))
    }

    fn jump_scroll(
        &mut self,
        ui: &egui::Ui,
        center: &SourceDocument,
        parsed: &crate::diff::ParsedDiff,
        cache: &crate::ui::DiffCache,
    ) -> Option<ScrollRequest> {
        let Jump { pane, line, span } = self.jump.take()?;
        self.code.preview.source(center);
        let side = Some(u8::from(pane != InspectionSource::Before));
        let find = |mode| super::diff_row_for_side_line(parsed, &cache.unified, line, mode, side);
        if self.mode() == DiffMode::Unified && find(DiffMode::Unified).is_none() {
            // Only a removed definition should reverse a closing pane.
            find(DiffMode::Split)?;
            self.split = true;
        }
        let mode = self.painted_mode();
        let row = find(mode)?;
        // Unified context rows show the review number even for a Before jump.
        let display_line = match mode {
            DiffMode::Unified => cache.unified.rows.get(crate::idx(row - 1))?.new_no?,
            DiffMode::Split => line,
        };
        self.pulse = Some(crate::ui::NavLinePulse::jump(
            side,
            display_line,
            ui.input(|i| i.time),
        ));
        let key = super::document_key(center, mode);
        super::reset_code_for_view(&mut self.code, key, &mut self.deletion);
        self.code.selection = span.map(|range| {
            super::selection::jump_caret(
                parsed,
                &cache.unified,
                mode,
                crate::idx(row - 1),
                "",
                Some(range),
                side,
            )
        });
        Some(ScrollRequest::range(row, row, ScrollPolicy::Center))
    }

    pub(in crate::ui) fn show_tool_dock(
        &mut self,
        ui: &mut egui::Ui,
        center: Option<&SourceDocument>,
        state: &mut crate::ui::tool_dock::ToolDockState,
        processing_paths: crate::ui::kit::Toggle,
    ) {
        let (path, diff) = match center {
            Some(SourceDocument::Diff { path, parsed, .. }) if !parsed.lines.is_empty() => (
                path.as_str(),
                (self.chrome != DocumentChrome::ReviewFile)
                    .then_some((path.as_str(), parsed.lines.as_slice())),
            ),
            // Loading and empty diffs have no local scroll target. Route all
            // clicks through the same cross-file navigation as the first.
            _ => ("", None),
        };
        let props = panel::InspectionProps {
            repo: Some(panel::InspectionRepo {
                panes: &self.panes,
                index: &self.indexes.after,
                index_ready: self.job.is_none(),
                before_index: Some(&self.indexes.before),
                indexing: self.job.is_some(),
                processing_paths: processing_paths.is_on(),
                diff,
            }),
            editor_symbol: self.interactions.editor_symbol.as_deref(),
        };
        let report = panel::show(ui, *state, &props);
        self.interactions.occurrence = report
            .node_hover
            .as_deref()
            .map(crate::shell::symbol_name_from_node)
            .map(str::to_owned);
        if let Some(action) = report.dock_event {
            state.on_event(&action);
        }
        for event in report.events {
            if event == InspectionEvent::RefreshPath {
                self.panes.refresh_path();
                continue;
            }
            if self.follow_link(&event, report.tab, state, path) {
                ui.ctx().request_repaint();
                continue;
            }
            if !state.apply_inspection(&event)
                && let InspectionEvent::OpenSymbol {
                    pane,
                    line,
                    address,
                    ..
                } = event
            {
                let index = match pane {
                    InspectionSource::Before => &self.indexes.before,
                    InspectionSource::After | InspectionSource::File => &self.indexes.after,
                };
                if let Some(symbol) = index.symbol_by_address(&address) {
                    panel::activate_inspection_link(
                        &mut state.expanded,
                        &mut self.panes,
                        pane,
                        CursorInfo {
                            query: symbol.name.clone(),
                            from_file: symbol.path.clone(),
                            best: Some(symbol.clone()),
                            alternatives: Vec::new(),
                            enclosing: None,
                            pending_index: false,
                        },
                    );
                    let target = symbol.path.clone();
                    self.go_to(path, pane, &target, line, None, None);
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    fn sync_document(
        &mut self,
        ctx: &egui::Context,
        id: u64,
        source: &composer::AnnotationSource<'_>,
        parsed: &Arc<crate::diff::ParsedDiff>,
    ) {
        if self.document != Some(id) {
            // A fresh viewer may already hold the inspection that led to this document.
            if self.document.is_some() {
                self.panes = panel::InspectionPanes::default();
                self.interactions = inspection::Interactions::default();
            }
            self.park_review();
            self.gutter = None;
            self.code.geoms.clear();
            self.code.deletion_marks.clear();
            self.document = Some(id);
            self.colors = None;
            self.indexes = ComparisonIndexes::default();
            self.code.type_hover = None;
            self.jump = None;
            self.pulse = None;
            self.job = None;
            let (path, before_path) = (source.path, source.before_path);
            if let Some(i) = self
                .recent
                .iter()
                .position(|e| e.id == id && e.pull == self.pull)
                && let Some(entry) = self.recent.remove(i)
            {
                if let Some(start) = self.complete {
                    crate::timing::record("viewer-hit", start);
                }
                self.indexes = entry.indexes;
                self.colors = Some(entry.colors);
            } else {
                let input = Input {
                    path: path.into(),
                    before_path: before_path.into(),
                    before_oid: source.before_oid.into(),
                    after_oid: source.after_oid.into(),
                    parsed: Arc::clone(parsed),
                };
                self.start_colors(ctx, &input);
                let scopes = input.clone();
                self.scope_job = Worker::queued(Priority::Inspect, ctx.clone(), move |cancel| {
                    scopes.scopes(cancel)
                })
                .ok();
                self.job = Worker::queued(Priority::Inspect, ctx.clone(), move |cancel| {
                    input.index(cancel)
                })
                .ok();
            }
        }
        self.poll_analysis();
        if parsed
            .sources
            .as_ref()
            .is_some_and(|s| s.old.is_some() && s.old == s.new)
            && let Some(colors) = self.colors.as_mut()
        {
            colors.before_highlights = colors.after_highlights.clone();
        }
    }

    fn start_colors(&mut self, ctx: &egui::Context, input: &Input) {
        let mut colors = FileHighlights {
            path: input.path.clone(),
            after_highlights: None,
            before_highlights: None,
        };
        for (old, slot) in [
            (InspectionSource::After, &mut colors.after_highlights),
            (InspectionSource::Before, &mut colors.before_highlights),
        ] {
            if old == InspectionSource::Before
                && input
                    .parsed
                    .sources
                    .as_ref()
                    .is_some_and(|s| s.old.is_some() && s.old == s.new)
            {
                continue;
            }
            if let Some(blob) = input.blob(old) {
                *slot = blob.ready();
                if slot.is_some() {
                    if let Some(start) = self.complete {
                        crate::timing::record("colors-memory-hit", start);
                    }
                    continue;
                }
            } else if input.parsed.sources.is_some() {
                continue;
            }
            let side = input.clone();
            let unified = self.mode() == DiffMode::Unified;
            let index = usize::from(old == InspectionSource::Before);
            let (view, publisher) = crate::highlight::Viewport::pair(ctx.clone());
            self.viewports[index] = Some(view);
            self.paint_jobs[index] =
                Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                    if let Some(blob) = side.blob(old) {
                        let head = if unified && old == InspectionSource::Before {
                            side.blob(InspectionSource::After)
                        } else {
                            None
                        };
                        return blob.paint(side.path(old), cancel, Some(publisher), head);
                    }
                    side.paint(old, cancel)
                })
                .ok();
        }
        self.colors = Some(colors);
    }

    fn poll_analysis(&mut self) {
        if let Some(colors) = self.colors.as_mut() {
            for ((job, view), side) in self
                .paint_jobs
                .iter_mut()
                .zip(&mut self.viewports)
                .zip([&mut colors.after_highlights, &mut colors.before_highlights])
            {
                if let Some(result) = Worker::poll(job) {
                    *side = result.ok().flatten();
                }
                if job.is_none() {
                    *view = None;
                } else if let Some(partial) =
                    view.as_ref().and_then(crate::highlight::Viewport::poll)
                {
                    *side = Some(partial);
                }
            }
        }
        if let Some(Ok(scopes)) = Worker::poll(&mut self.scope_job) {
            self.indexes.scopes = scopes;
        }
        if let Some(Ok(mut indexes)) = Worker::poll(&mut self.job) {
            self.file_index = None;
            indexes.scopes = std::mem::take(&mut self.indexes.scopes);
            self.indexes = indexes;
        }
    }

    fn finish(&mut self, ui: &mut egui::Ui, center: &SourceDocument, mode: DiffMode) {
        self.code.quote_selection(ui.ctx(), center, mode);
        if (std::mem::take(&mut self.code.copy_menu)
            || !ui.ctx().egui_wants_keyboard_input()
                && ui.input(|i| i.events.contains(&egui::Event::Copy)))
            && let Some(sel) = self.code.selection
        {
            let lines = super::selection::center_lines(center, mode, sel.display_pane.index());
            let refs = lines.iter().map(String::as_str).collect::<Vec<_>>();
            ui.ctx()
                .copy_text(super::selection::range_text(&refs, sel.anchor, sel.head));
        }
    }
}

#[derive(Clone)]
struct Input {
    path: String,
    before_path: String,
    after_oid: String,
    before_oid: String,
    parsed: Arc<crate::diff::ParsedDiff>,
}

impl Input {
    fn blob(&self, old: InspectionSource) -> Option<&crate::highlight::Blob> {
        let sources = self.parsed.sources.as_ref()?;
        if old == InspectionSource::Before {
            sources.old.as_deref()
        } else {
            sources.new.as_deref()
        }
    }
    fn path(&self, old: InspectionSource) -> &str {
        if old == InspectionSource::Before {
            &self.before_path
        } else {
            &self.path
        }
    }

    // Story and partial-patch inputs can contain discontinuous line ranges.
    // Missing lines may close a scope or string, so never join across a gap.
    fn fragments(
        &self,
        old: InspectionSource,
        cancel: &AtomicBool,
    ) -> Vec<(u32, Arc<crate::highlight::Blob>)> {
        let mut chunks: Vec<(u32, String)> = Vec::new();
        let mut next = None;
        for line in &self.parsed.lines {
            if cancel.load(Ordering::Relaxed) {
                return Vec::new();
            }
            if let Some(n) = if old == InspectionSource::Before {
                line.old_no
            } else {
                line.new_no
            } {
                if next != Some(n) {
                    chunks.push((n, String::new()));
                }
                let text = &mut chunks.last_mut().expect("started fragment").1;
                text.push_str(&line.text);
                text.push('\n');
                next = n.checked_add(1);
            }
        }
        chunks
            .into_iter()
            .map(|(n, text)| {
                (
                    n,
                    crate::highlight::Blob::new(
                        self.path(old),
                        text,
                        crate::git::review::Retention::Session,
                    ),
                )
            })
            .collect()
    }
    fn paint(
        &self,
        old: InspectionSource,
        cancel: &AtomicBool,
    ) -> Option<Arc<crate::highlight::Highlighted>> {
        let path = self.path(old);
        if self.parsed.sources.is_some() {
            return self.blob(old)?.colors(path);
        }
        let mut lines = Vec::new();
        let mut numbers = Vec::new();
        for (first, blob) in self.fragments(old, cancel) {
            let colors = blob.colors(path)?;
            numbers.extend((first..).take(colors.lines.len()));
            lines.extend_from_slice(&colors.lines);
        }
        (!lines.is_empty()).then(|| {
            Arc::new(crate::highlight::Highlighted {
                lines,
                source_lines: Some(numbers),
            })
        })
    }

    fn scopes(&self, cancel: &AtomicBool) -> crate::scope_headers::SideScopes {
        let side = |old| {
            if self.parsed.sources.is_some() {
                return self
                    .blob(old)
                    .and_then(|b| b.scopes(cancel))
                    .unwrap_or_default();
            }
            let mut scopes = Vec::new();
            for (first, blob) in self.fragments(old, cancel) {
                let offset = first.saturating_sub(1);
                for mut scope in blob.scopes(cancel).unwrap_or_default() {
                    scope.start_line = scope.start_line.saturating_add(offset);
                    scope.header_end_line = scope.header_end_line.saturating_add(offset);
                    scope.end_line = scope.end_line.saturating_add(offset);
                    scopes.push(scope);
                }
            }
            scopes
        };
        crate::scope_headers::SideScopes {
            new: side(InspectionSource::After),
            old: side(InspectionSource::Before),
            ..Default::default()
        }
    }

    fn index(&self, cancel: &AtomicBool) -> ComparisonIndexes {
        let _timer = crate::timing::Stage::worker("file-index");
        let side = |old| {
            let path = self.path(old);
            let oid = if old == InspectionSource::Before {
                &self.before_oid
            } else {
                &self.after_oid
            };
            if !cancel.load(Ordering::Relaxed) {
                if let Some(blob) = self.blob(old) {
                    return SymbolIndex::from_source_file(path, blob, oid, cancel);
                }
                if self.parsed.sources.is_none()
                    && let [(1, blob)] = self.fragments(old, cancel).as_slice()
                {
                    return SymbolIndex::from_source_file(path, blob, oid, cancel);
                }
            }
            SymbolIndex::default()
        };
        ComparisonIndexes {
            after: Arc::new(side(InspectionSource::After)),
            before: side(InspectionSource::Before),
            before_path: self.before_path.clone(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
fn review_document(
    path: String,
    before_path: String,
    before_oid: &str,
    after_oid: &str,
    parsed: &crate::diff::ParsedDiff,
    cancel: &AtomicBool,
) -> (FileHighlights, ComparisonIndexes) {
    let input = Input {
        path: path.clone(),
        before_path,
        before_oid: before_oid.into(),
        after_oid: after_oid.into(),
        parsed: Arc::new(parsed.clone()),
    };
    let mut indexes = input.index(cancel);
    indexes.scopes = input.scopes(cancel);
    (
        FileHighlights {
            path,
            after_highlights: input.paint(InspectionSource::After, cancel),
            before_highlights: input.paint(InspectionSource::Before, cancel),
        },
        indexes,
    )
}

#[test]
fn patch_find_and_project_search_read_the_still_visible_split_pane() {
    let center = SourceDocument::diff(
        "a.rs".into(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-λ東é!\n+left\n"),
        crate::ui::DiffOrigin::GitHub,
    );
    let mut patch = PatchState::default();
    patch.code.split_reveal.advance(0.0, 1.0);
    patch.code.split_reveal.advance(0.1, 0.0);
    patch.code.selection = Some(super::span_selection(
        "λ東é!",
        1,
        3,
        0,
        crate::ui::CodePane::Single,
    ));
    patch.open_find(&center);
    let find = &patch.search.find;
    assert_eq!(find.query_on(find.bar_place()), "東é");
    assert_eq!(patch.menu_selection(&center).as_deref(), Some("東é"));
}

#[test]
fn remote_patch_colors_use_original_numbers_on_both_sides() {
    let parsed =
        crate::diff::parse_unified("@@ -200000,1 +300000,1 @@\n-fn before() {}\n+fn after() {}");
    let (colors, _) = review_document(
        "code.rs".into(),
        "code.rs".into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    for (side, n) in [
        (colors.before_highlights, 200_000),
        (colors.after_highlights, 300_000),
    ] {
        assert_eq!(side.as_ref().unwrap().lines.len(), 1);
        assert!(
            super::line_tokens(side.as_deref(), Some(n))
                .iter()
                .any(|t| t.kind == crate::highlight::TokenKind::Keyword)
        );
        assert_eq!(super::line_tokens(side.as_deref(), Some(1)), []);
    }
}

#[cfg(test)]
fn renamed(before: &str, after: &str) -> crate::git::ChangedFile {
    crate::git::ChangedFile {
        status: "R".into(),
        path: after.into(),
        old_path: Some(before.into()),
        hunk_count: 1,
        stat: crate::git::FileStat::Renamed,
    }
}

#[cfg(test)]
impl PatchState {
    pub(in crate::ui) fn open_before_reference(&mut self, path: &str, start: usize) {
        let event = InspectionEvent::OpenReference {
            pane: InspectionSource::Before,
            path: path.into(),
            line: 1,
            name: "go".into(),
            start,
            end: start + 2,
        };
        assert!(self.follow_link(
            &event,
            crate::ui::ai::widgets::ToolTab::References,
            &mut crate::ui::tool_dock::ToolDockState::default(),
            path
        ));
    }

    pub(in crate::ui) fn ctrl_click_in_diff(
        &mut self,
        center: &SourceDocument,
        side: u8,
        line: u32,
        col: usize,
    ) {
        let SourceDocument::Diff { path, parsed, .. } = center else {
            panic!("expected diff")
        };
        let (colors, indexes) = review_document(
            path.clone(),
            path.clone(),
            "abc",
            "def",
            parsed,
            &AtomicBool::new(false),
        );
        self.document = Some(center.id());
        self.indexes = indexes;
        self.colors = Some(colors);
        let ctx = egui::Context::default();
        hover_frame(&ctx, center, self, vec![]);
        let row = self
            .code
            .geoms
            .iter()
            .find(|g| g.display_pane.index() == side && g.line_no == Some(line))
            .unwrap();
        let pos = row.origin
            + row
                .galley
                .pos_from_cursor(egui::text::CCursor::new(col))
                .center()
                .to_vec2();
        for pressed in [true, false] {
            hover_frame(
                &ctx,
                center,
                self,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
            );
        }
        assert!(
            self.jump.is_some(),
            "Ctrl+click resolved a local definition"
        );
    }
}

#[test]
fn pr_inspection_distinguishes_both_sides_of_a_renamed_file() {
    let ctx = egui::Context::default();
    let parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-fn earlier() {}\n+fn later() {}");
    let (colors, indexes) = review_document(
        "after.rs".into(),
        "before.rs".into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    let center = SourceDocument::diff("after.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        split: true,
        document: Some(center.id()),
        indexes,
        colors: Some(colors),
        ..Default::default()
    };
    let frame = |viewer: &mut PatchState, events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 600.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.show(
                    ui,
                    &center,
                    Some(0),
                    Some(&renamed("before.rs", "after.rs")),
                    ("abc", "def"),
                    &|_| None,
                );
            },
        )
        .textures_delta
        .clear();
    };
    frame(&mut viewer, vec![]);
    for side in [0, 1] {
        let row = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.display_pane.index() == side && g.line_no == Some(1))
            .unwrap();
        let pos = row.origin + egui::vec2(36., 6.);
        frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
        if side == 0 {
            assert!(viewer.panes.before.is_none());
        } else {
            assert!(viewer.panes.primary.is_none());
        }
        for pressed in [true, false] {
            frame(
                &mut viewer,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
    viewer.split = false;
    viewer.jump = Some(Jump::definition(InspectionSource::Before, 1));
    frame(&mut viewer, vec![]);
    assert!(viewer.split, "a deleted line requires the before pane");
    let before = viewer.panes.before.as_ref().unwrap().best.as_ref().unwrap();
    let after = viewer
        .panes
        .primary
        .as_ref()
        .unwrap()
        .best
        .as_ref()
        .unwrap();
    assert_eq!((&*before.name, &*before.path), ("earlier", "before.rs"));
    assert_eq!((&*after.name, &*after.path), ("later", "after.rs"));
    viewer.code.menu_pick = Some(crate::ui::MenuPick::Open {
        name: "earlier".into(),
        file: "before.rs".into(),
        line: Some(1),
        column: Some(4),
        new_tab: true,
        role: crate::symbols::NameRole::Value,
        inspection_source: Some(InspectionSource::Before),
    });
    frame(&mut viewer, vec![]);
    let Some(PatchNavigation::DefinitionTab(pane, file)) = viewer.navigation.take() else {
        panic!("expected new definition tab")
    };
    assert_eq!(pane, InspectionSource::Before);
    assert_eq!((file.path.as_str(), file.line), ("before.rs", 1));
    assert!(viewer.jump.is_none());
}

#[cfg(test)]
fn hover_frame(
    ctx: &egui::Context,
    center: &SourceDocument,
    viewer: &mut PatchState,
    events: Vec<egui::Event>,
) -> std::collections::HashMap<String, egui::Pos2> {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000., 600.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            viewer.show(ui, center, Some(0), None, ("abc", "def"), &|_| None);
        },
    );
    output.textures_delta.clear();
    output
        .shapes
        .into_iter()
        .filter_map(|shape| match shape.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.visual_bounding_rect().center(),
            )),
            _ => None,
        })
        .collect::<std::collections::HashMap<_, _>>()
}

#[test]
fn reviewed_file_flashes_the_definition_when_it_first_comes_into_view() {
    let ctx = egui::Context::default();
    let text = format!(
        "{}pub(crate) struct MarkdownViews;\n",
        "// setting\n".repeat(75)
    );
    let diff = crate::git::full_file_diff(Some(&text), Some(&text)).unwrap();
    let center = SourceDocument::diff(
        "src/settings.rs".into(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::GitHub,
    );
    let mut viewer = PatchState::default();
    viewer.file_mode();
    viewer.initial_line = Some((76, None));
    let mut frame = |time| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 300.),
                )),
                ..Default::default()
            },
            |ui| {
                viewer.show(ui, &center, None, None, ("head", "head"), &|_| None);
            },
        );
        output.textures_delta.clear();
        let row = viewer.code.geoms.iter().find(|g| g.line_no == Some(76))?;
        Some(output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect == row.rect && r.stroke.width > 0.0 => {
                Some(r.stroke.color)
            }
            _ => None,
        }))
    };
    assert_eq!(frame(0.), None);
    // The scroll area's next pass advances the offset. A slow frame must
    // not spend the highlight before the destination can be painted.
    assert_eq!(frame(0.3), None);
    let peak = frame(2.0).expect("definition in viewport");
    assert_eq!(peak, Some(egui::Color32::from_rgb(132, 208, 255)));
    let fading = frame(2.7).unwrap().expect("still fading");
    assert!(fading.a() < 255);
    assert_eq!(frame(4.), Some(None));
}

#[test]
fn pr_definition_jump_flashes_only_the_definition_with_a_hunk_selected() {
    for (pane, line, split, zen) in [
        (InspectionSource::After, 2, false, false),
        (InspectionSource::Before, 1, false, false),
        (InspectionSource::After, 2, true, false),
        (InspectionSource::Before, 1, true, false),
        (InspectionSource::After, 2, true, true),
    ] {
        let ctx = egui::Context::default();
        let parsed = crate::diff::parse_unified(
            "@@ -1,2 +1,3 @@\n+// added\n fn functions() {}\n-fn old() { functions(); }\n+fn caller() { functions(); }",
        );
        let center = SourceDocument::diff("lib.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
        let mut viewer = PatchState {
            split,
            document: Some(center.id()),
            jump: Some(Jump::definition(pane, line)),
            ..Default::default()
        };
        if zen {
            viewer.zen = crate::ui::NavMode::Zen;
            viewer.nav.sync_to_scope_line(3);
        }
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
        });
        let flashed: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                let egui::Shape::Rect(rect) = &shape.shape else {
                    return None;
                };
                (rect.stroke.color == egui::Color32::from_rgb(132, 208, 255)).then_some(rect.rect)
            })
            .collect();
        let expected_side = u8::from(split && pane != InspectionSource::Before);
        let expected_line = if split { line } else { 2 };
        let definition = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.display_pane.index() == expected_side && g.line_no == Some(expected_line))
            .unwrap();
        let border = egui::Color32::from_rgba_unmultiplied(72, 148, 232, 176);
        let hunk_visible = output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(r)
                if r.stroke.color == border && r.rect.width() > 200.0)
        });
        output.drop_without_applying_deltas();
        assert_eq!(hunk_visible, !zen, "{pane:?}, split={split}");
        assert_eq!(flashed, [definition.rect], "{pane:?}, split={split}");
        if split && pane == InspectionSource::Before {
            let SourceDocument::Diff { parsed, .. } = &center else {
                unreachable!()
            };
            viewer.switch_header(&ctx, parsed, DiffMode::Unified);
            assert!(
                viewer.pulse.is_none_or(|pulse| pulse.line == 2),
                "the old gutter number would flash the added comment"
            );
        }
    }
}

#[cfg(test)]
fn immediate_hover_context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::ui::appearance::install_code_metrics(
        &ctx,
        crate::ui::appearance::CodeMetrics {
            symbol_hover_delay_ms: 0,
            ..Default::default()
        },
    );
    ctx
}

#[cfg(test)]
fn hover_patch(path: &str, diff: &str) -> (egui::Context, SourceDocument, PatchState) {
    let ctx = immediate_hover_context();
    let parsed = crate::diff::parse_unified(diff);
    let (colors, indexes) = review_document(
        path.into(),
        path.into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    let document = SourceDocument::diff(path.into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        document: Some(document.id()),
        indexes,
        colors: Some(colors),
        ..Default::default()
    };
    hover_frame(&ctx, &document, &mut viewer, vec![]);
    (ctx, document, viewer)
}

#[cfg(test)]
fn hover_position(viewer: &PatchState, line: u32, column: usize) -> egui::Pos2 {
    let row = viewer
        .code
        .geoms
        .iter()
        .find(|g| g.line_no == Some(line))
        .unwrap();
    row.origin
        + row
            .galley
            .pos_from_cursor(egui::text::CCursor::new(column))
            .center()
            .to_vec2()
}

#[cfg(test)]
fn click_hover(
    ctx: &egui::Context,
    document: &SourceDocument,
    viewer: &mut PatchState,
    pos: egui::Pos2,
    button: egui::PointerButton,
) {
    for pressed in [true, false] {
        hover_frame(
            ctx,
            document,
            viewer,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn pr_hover_distinguishes_bindings_from_keywords_and_non_code() {
    for (path, diff, line, column, expected) in [
        (
            "imports.py",
            "@@ -0,0 +1 @@\n+from pathlib import Path",
            1,
            0,
            None,
        ),
        (
            "story.js",
            "@@ -0,0 +1 @@\n+const view = new Definition();",
            1,
            13,
            None,
        ),
        (
            "story.rs",
            "@@ -0,0 +19 @@\n+    fn new() -> Self { Self }",
            19,
            7,
            Some("new"),
        ),
        ("tabs.rs", "@@ -0,0 +1 @@\n+// from", 1, 3, None),
        (
            "tabs.rs",
            "@@ -0,0 +1 @@\n+fn f() { drop(\"from\"); }",
            1,
            15,
            None,
        ),
        ("tabs.rs", "@@ -0,0 +457 @@\n+// from", 457, 3, None),
        (
            "src/ui/tabs.rs",
            "@@ -0,0 +457 @@\n+            PatchNavigation::File { file, from } => {",
            457,
            42,
            Some("from"),
        ),
    ] {
        let (ctx, document, mut viewer) = hover_patch(path, diff);
        let pos = hover_position(&viewer, line, column + 1);
        hover_frame(
            &ctx,
            &document,
            &mut viewer,
            vec![egui::Event::PointerMoved(pos)],
        );
        assert_eq!(
            viewer.interactions.hover.as_ref().map(|h| h.name.as_str()),
            expected,
            "{path}:{line} {diff}"
        );
    }
}

#[cfg(test)]
fn hover_actions(
    ctx: &egui::Context,
    document: &SourceDocument,
    viewer: &mut PatchState,
    line: u32,
    column: usize,
    expected: &str,
) -> std::collections::HashMap<String, egui::Pos2> {
    // Leave the previous toolbar before moving to a nearby token.
    let frame = |v: &mut PatchState, events| hover_frame(ctx, document, v, events);
    frame(
        viewer,
        vec![egui::Event::PointerMoved(egui::pos2(900., 400.))],
    );
    let pos = hover_position(viewer, line, column);
    frame(viewer, vec![egui::Event::PointerMoved(pos)]);
    let labels = frame(viewer, vec![]);
    assert_eq!(
        viewer.interactions.hover.as_ref().map(|h| h.name.as_str()),
        Some(expected),
        "line {line}"
    );
    labels
}

#[test]
fn self_field_navigation_in_a_diff_shows_references_and_jumps_on_ctrl_click() {
    let (ctx, document, mut viewer) = hover_patch(
        "src/lib.rs",
        "@@ -0,0 +1,7 @@
+struct Other { active: bool }
+struct View { active: bool }
+impl View {
+    fn open(&mut self) {
+        self.active = true;
+    }
+}",
    );
    let labels = hover_actions(&ctx, &document, &mut viewer, 5, 14, "active");
    assert!(labels.contains_key("References"), "{labels:?}");
    assert!(labels.contains_key("Definition"), "{labels:?}");
    viewer.ctrl_click_in_diff(&document, crate::ui::CodePane::Single.index(), 5, 14);
    let jump = viewer.jump.as_ref().unwrap();
    assert_eq!((jump.pane, jump.line), (InspectionSource::After, 2));
}

#[test]
fn pr_hover_offers_references_for_both_rust_match_bindings() {
    let (ctx, document, mut viewer) = hover_patch(
        "tabs.rs",
        "@@ -0,0 +1,6 @@
+enum PatchNavigation { File { file: String, from: Option<u32> } }
+fn navigate(request: PatchNavigation) {
+    match request {
+        PatchNavigation::File { file, from } => drop((file, from)),
+    }
+}",
    );
    for (column, expected) in [(33, "file"), (39, "from")] {
        let labels = hover_actions(&ctx, &document, &mut viewer, 4, column, expected);
        assert!(labels.contains_key("References"), "{expected}: {labels:?}");
    }
}

#[test]
fn pr_hover_keeps_rust_constructor_names_and_jumps_to_the_exact_definition() {
    let (ctx, document, mut viewer) = hover_patch(
        "story.rs",
        "@@ -0,0 +1,7 @@
+struct Definition;
+impl Definition {
+    fn new() -> Self { Self }
+    fn newΔ() -> Self { Self }
+}
+fn make() { Definition::new(); }
+fn other() { Definition::newΔ(); }",
    );
    for (line, column, expected) in [
        (3, 8, "new"),
        (4, 8, "newΔ"),
        (7, 26, "newΔ"),
        (6, 25, "new"),
    ] {
        let labels = hover_actions(&ctx, &document, &mut viewer, line, column, expected);
        for action in ["Call path to here", "References", "Definition"] {
            assert!(labels.contains_key(action), "line {line}: {labels:?}");
        }
        if line == 6 {
            click_hover(
                &ctx,
                &document,
                &mut viewer,
                labels["Definition"],
                egui::PointerButton::Primary,
            );
            let jump = viewer
                .jump
                .as_ref()
                .expect("Definition::new() jumps to fn new");
            assert_eq!((jump.pane, jump.line), (InspectionSource::After, 3));
        }
    }
}

#[test]
fn pr_rust_self_hover_requests_the_receiver_type() {
    let path = "src/shell/history.rs";
    let (ctx, document, mut viewer) = hover_patch(
        path,
        "@@ -0,0 +1,6 @@\n+impl ViewSnapshot {\n+    fn same_place(&self) {\n+        self.pull_span();\n+        // self.pull_span();\n+    }\n+}",
    );
    let (client, reply) = crate::analysis::hover::fixture();
    Arc::make_mut(&mut viewer.indexes.after).rust_hover = Some(client);
    let frame = |v: &mut PatchState, events| hover_frame(&ctx, &document, v, events);
    for (line, column) in [(4, 11), (3, 8), (2, 19)] {
        let pos = hover_position(&viewer, line, column + 1);
        frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
        if line == 4 {
            assert!(
                viewer.interactions.hover.is_none(),
                "comment became a hover target"
            );
            continue;
        }
        let hover = viewer
            .interactions
            .hover
            .as_ref()
            .expect("Rust receiver hover");
        assert_eq!(hover.name, "self");
        assert_eq!(hover.line, Some(line));
        std::thread::sleep(std::time::Duration::from_millis(210));
        frame(&mut viewer, vec![]);
        assert_eq!(
            reply("self: &ViewSnapshot"),
            (path.into(), line - 1, u32::try_from(column).unwrap())
        );
        frame(&mut viewer, vec![]);
        let labels = frame(&mut viewer, vec![]);
        assert!(labels.contains_key("ViewSnapshot"), "{labels:?}");
        assert!(!labels.contains_key("References"));
        // Leave the toolbar before moving to the signature directly above it.
        frame(
            &mut viewer,
            vec![egui::Event::PointerMoved(egui::pos2(900., 400.))],
        );
    }
}

#[test]
fn pr_type_hover_skips_strings_and_comments_in_rust_macros() {
    let path = "src/lib.rs";
    let (ctx, document, mut viewer) = hover_patch(
        path,
        r##"@@ -0,0 +1,5 @@
+fn check(input: &str) {
+    /* 🦀🦀 */ assert!(input.contains(r#"{"assistant":"[Reply target of the final user message]\nHomebrew on macOS"}"#));
+    assert!(input.contains("assistant"));
+    // assistant
+}"##,
    );
    let (client, reply) = crate::analysis::hover::fixture();
    Arc::make_mut(&mut viewer.indexes.after).rust_hover = Some(client);
    let frame = |v: &mut PatchState, events| hover_frame(&ctx, &document, v, events);
    // The symbol index can arrive before highlighting. A missing color is
    // insufficient evidence to send a language service request.
    let mut delayed_colors = viewer.colors.take();
    for (line, word) in [
        (2, "assistant"),
        (2, "assistant"),
        (3, "assistant"),
        (4, "assistant"),
        (2, "input"),
        (1, "str"),
    ] {
        let row = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.line_no == Some(line))
            .unwrap();
        let (prefix, _) = row.galley.text().split_once(word).unwrap();
        let pos = hover_position(&viewer, line, prefix.chars().count() + 1);
        frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
        std::thread::sleep(std::time::Duration::from_millis(210));
        frame(&mut viewer, vec![]);
        let labels = frame(&mut viewer, vec![]);
        if delayed_colors.is_some() {
            viewer.colors = delayed_colors.take();
        }
        if word == "input" {
            // The two emoji each occupy one scalar, two UTF-16 units and four bytes.
            assert_eq!(reply("input: &str"), (path.into(), 1, 23));
        } else if word == "str" {
            assert!(
                labels.contains_key("Inferring type…"),
                "missing primitive type hover"
            );
            assert_eq!(reply("str"), (path.into(), 0, 17));
        } else {
            assert!(
                !labels.contains_key("Inferring type…") && !labels.contains_key("Type unavailable"),
                "type lookup on line {line}"
            );
            assert!(
                viewer.code.type_hover.is_none(),
                "pending type hover on line {line}"
            );
        }
    }
}

#[test]
fn pr_closure_hover_requires_explicit_approval_before_fetch() {
    let ctx = immediate_hover_context();
    crate::ui::kit::install_fonts(&ctx);
    let path = "src/lib.rs";
    let parsed = crate::diff::parse_unified(
        "@@ -0,0 +1,3 @@\n+fn sample(ctx: &egui::Context) {\n+    ctx.input(|i| i.time);\n+}",
    );
    let (colors, mut indexes) = review_document(
        path.into(),
        path.into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    let (client, reply) = crate::analysis::hover::fixture();
    Arc::make_mut(&mut indexes.after).rust_hover = Some(Arc::clone(&client));
    client.recovery.missing_fixture(None);
    let document = SourceDocument::diff(path.into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        document: Some(document.id()),
        indexes,
        colors: Some(colors),
        ..Default::default()
    };
    let frame = |v: &mut PatchState, events| hover_frame(&ctx, &document, v, events);
    frame(&mut viewer, vec![]);
    let row = viewer
        .code
        .geoms
        .iter()
        .find(|g| g.line_no == Some(2))
        .unwrap();
    let pos = row.origin
        + row
            .galley
            .pos_from_cursor(egui::text::CCursor::new(15))
            .center()
            .to_vec2();
    frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
    std::thread::sleep(std::time::Duration::from_millis(210));
    frame(&mut viewer, vec![]);

    assert_eq!(reply(""), (path.into(), 1, 15));
    frame(&mut viewer, vec![]);
    let labels = frame(&mut viewer, vec![]);
    assert!(
        labels.keys().any(|text| text.contains("Cargo.lock")),
        "{labels:?}"
    );
    assert!(
        !labels
            .keys()
            .any(|text| text.contains("Download dependencies") || text.contains("Copy command"))
    );
    client.recovery.missing_fixture(Some("Cargo.lock"));
    let click = |viewer: &mut PatchState, name: &str| {
        for _ in 0..3 {
            frame(viewer, vec![]);
        }
        let labels = frame(viewer, vec![]);
        let pos = labels
            .iter()
            .find(|(label, _)| label.contains(name))
            .unwrap_or_else(|| panic!("{name} missing from {labels:?}"))
            .1;
        for pressed in [true, false] {
            frame(
                viewer,
                vec![
                    egui::Event::PointerMoved(*pos),
                    egui::Event::PointerButton {
                        pos: *pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    click(&mut viewer, "Download dependencies");
    assert!(viewer.recovery.is_none());
    click(&mut viewer, "Cancel");
    assert!(viewer.recovery.is_none());
    click(&mut viewer, "Copy command");
    assert!(viewer.recovery.is_none());
    click(&mut viewer, "Retry");
    let (server, download) = viewer.recovery.take().unwrap();
    assert!(
        download == crate::analysis::recovery::Mode::Reload
            && server.ptr_eq(&Arc::downgrade(&client))
    );
    click(&mut viewer, "Download dependencies");
    click(&mut viewer, "Allow once");
    let (server, download) = viewer.recovery.take().unwrap();
    assert!(
        download == crate::analysis::recovery::Mode::Fetch
            && server.ptr_eq(&Arc::downgrade(&client))
    );
}

#[test]
fn pr_file_binding_keeps_the_type_row_after_a_reply() {
    for response in ["let file: &String", ""] {
        let ctx = immediate_hover_context();
        let path = "src/analysis.rs";
        let parsed = crate::diff::parse_unified(
            "@@ -0,0 +1,3 @@\n+fn open_documents(files: &[(String, String)]) {\n+    for (file, text) in files { drop(file); }\n+}",
        );
        let (colors, mut indexes) = review_document(
            path.into(),
            path.into(),
            "abc",
            "def",
            &parsed,
            &AtomicBool::new(false),
        );
        let (client, reply) = crate::analysis::hover::fixture();
        Arc::make_mut(&mut indexes.after).rust_hover = Some(client);
        let center = SourceDocument::diff(path.into(), parsed, crate::ui::DiffOrigin::GitHub);
        let mut viewer = PatchState {
            document: Some(center.id()),
            indexes,
            colors: Some(colors),
            ..Default::default()
        };
        let frame = |v: &mut PatchState, events| hover_frame(&ctx, &center, v, events);
        frame(&mut viewer, vec![]);
        let row = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.line_no == Some(2))
            .unwrap();
        let pos = row.origin
            + row
                .galley
                .pos_from_cursor(egui::text::CCursor::new(10))
                .center()
                .to_vec2();
        frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
        std::thread::sleep(std::time::Duration::from_millis(210));
        frame(&mut viewer, vec![]);
        let loading = frame(&mut viewer, vec![]);
        assert!(loading.contains_key("Inferring type…"), "{loading:?}");
        assert_eq!(reply(response), (path.into(), 1, 9));
        for _ in 0..5 {
            let labels = frame(&mut viewer, vec![]);
            let expected = if response.is_empty() {
                "Type unavailable"
            } else {
                "String"
            };
            assert!(labels.contains_key(expected), "{labels:?}");
            assert!(labels.contains_key("References"));
        }
        if response.is_empty() {
            let retry = frame(&mut viewer, vec![])["Retry"];
            for pressed in [true, false] {
                frame(
                    &mut viewer,
                    vec![
                        egui::Event::PointerMoved(retry),
                        egui::Event::PointerButton {
                            pos: retry,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            for _ in 0..4 {
                let labels = frame(&mut viewer, vec![]);
                assert!(labels.contains_key("Inferring type…"), "{labels:?}");
            }
            assert_eq!(reply("let file: &String"), (path.into(), 1, 9));
            for _ in 0..4 {
                let labels = frame(&mut viewer, vec![]);
                assert!(labels.contains_key("String"), "{labels:?}");
            }
        }
    }
}

#[cfg(test)]
fn check_zen_symbol_hover(
    ctx: &egui::Context,
    center: &SourceDocument,
    viewer: &mut PatchState,
    pos: egui::Pos2,
) {
    let frame = |viewer: &mut PatchState, events| hover_frame(ctx, center, viewer, events);
    // A Zen motion dismisses the toolbar even when a symbol stays under the mouse.
    let mut app = crate::ui::ReviewApp::new(None);
    app.session = Some(crate::ui::fixtures::file_session(
        ".".into(),
        crate::symbols::SymbolIndex::default(),
        "lib.rs",
        "fn helper() {}",
    ));
    app.nav_mode = crate::ui::NavMode::Zen;
    // Painting the app installs its own hover delay. Restore the fixture's immediate hover.
    let metrics = crate::ui::appearance::code_metrics(ctx);
    ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::J,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| app.paint_ui(ui),
    )
    .drop_without_applying_deltas();
    crate::ui::appearance::install_code_metrics(ctx, metrics);
    for _ in 0..2 {
        assert!(!frame(viewer, vec![]).contains_key("References"));
    }
    frame(
        viewer,
        vec![egui::Event::PointerMoved(pos + egui::vec2(1., 0.))],
    );
    let labels = frame(viewer, vec![]);
    assert!(labels.contains_key("References"));
}

#[test]
fn pr_hover_offers_call_paths_references_and_definition() {
    let ctx = immediate_hover_context();
    let parsed = crate::diff::parse_unified(
        "@@ -0,0 +1,2 @@\n+fn helper(value: i32) -> i32 { value }\n+fn caller() { helper(1); missing(); }",
    );
    let (colors, indexes) = review_document(
        "lib.rs".into(),
        "lib.rs".into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    let center = SourceDocument::diff("lib.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        document: Some(center.id()),
        indexes,
        colors: Some(colors),
        ..Default::default()
    };
    let frame = |viewer: &mut PatchState, events| hover_frame(&ctx, &center, viewer, events);
    let away = || vec![egui::Event::PointerMoved(egui::pos2(900., 400.))];
    frame(&mut viewer, vec![]);
    let at = |line, column| {
        let row = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.line_no == Some(line))
            .unwrap();
        row.origin
            + row
                .galley
                .pos_from_cursor(egui::text::CCursor::new(column))
                .center()
                .to_vec2()
    };
    let pos = at(1, 4);
    let value = at(1, 12);
    let call = at(2, 16);
    let missing = at(2, 27);
    frame(&mut viewer, vec![egui::Event::PointerMoved(value)]);
    let variable = frame(&mut viewer, vec![]);
    assert!(variable.contains_key("References"));
    assert!(variable.contains_key("Definition"));
    assert!(!variable.contains_key("Call path to here"));
    assert_eq!(viewer.interactions.marks(&viewer.indexes).len(), 2);
    frame(&mut viewer, away());
    frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
    let labels = frame(&mut viewer, vec![]);
    assert!(labels.contains_key("Call path to here"), "{labels:?}");
    assert!(labels.contains_key("References"));
    check_zen_symbol_hover(&ctx, &center, &mut viewer, pos);
    let click = |viewer: &mut PatchState, pos, button| {
        for pressed in [true, false] {
            frame(
                viewer,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    for label in ["Call path to here", "References"] {
        click(&mut viewer, labels[label], egui::PointerButton::Primary);
        if label == "References" {
            assert!(viewer.panes.primary_refs.is_some());
        } else {
            assert!(viewer.panes.primary_path.is_some());
        }
    }
    frame(&mut viewer, away());
    frame(&mut viewer, vec![egui::Event::PointerMoved(call)]);
    assert!(frame(&mut viewer, vec![]).contains_key("Definition"));
    frame(&mut viewer, vec![egui::Event::PointerMoved(missing)]);
    let unknown = frame(&mut viewer, vec![]);
    assert_eq!(
        viewer.interactions.hover.as_ref().map(|h| h.name.as_str()),
        Some("missing")
    );
    assert!(!unknown.contains_key("Definition"));
    frame(&mut viewer, vec![egui::Event::PointerMoved(call)]);
    let actions = frame(&mut viewer, vec![]);
    let definition = actions["Definition"];
    click(&mut viewer, definition, egui::PointerButton::Primary);
    let jump = viewer
        .jump
        .as_ref()
        .expect("jump from helper(1) to fn helper");
    assert_eq!((jump.pane, jump.line), (InspectionSource::After, 1));
    frame(&mut viewer, away());
    click(&mut viewer, value, egui::PointerButton::Secondary);
    let menu = frame(&mut viewer, vec![]);
    assert!(menu.contains_key("Keep highlight"), "{menu:?}");
}

#[test]
fn pr_reference_selects_the_exact_occurrence_in_the_before_pane() {
    let parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-fn f() { go(); go(); }\n+fn f() {}");
    let center = SourceDocument::diff("lib.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        document: Some(center.id()),
        ..Default::default()
    };
    viewer.open_before_reference("lib.rs", 15);
    egui::Context::default()
        .run_ui(egui::RawInput::default(), |ui| {
            viewer.show(ui, &center, None, None, ("abc", "def"), &|_| None);
        })
        .textures_delta
        .clear();
    assert!(viewer.split);
    let selected = viewer.code.selection.unwrap();
    assert_eq!(
        (
            selected.display_pane.index(),
            selected.anchor.col,
            selected.head.col
        ),
        (0, 15, 17)
    );
}

#[test]
fn pr_gutter_opens_the_shared_review_composer() {
    use crate::shell::ComposerMode;
    use crate::ui::NavMode;
    check_pr_gutter(
        NavMode::Zen,
        DiffMode::Split,
        0,
        Some(ComposerMode::AskAi),
        2,
    );
    check_pr_gutter(
        NavMode::Off,
        DiffMode::Split,
        1,
        Some(ComposerMode::ReviewComment),
        2,
    );
    check_pr_gutter(NavMode::Off, DiffMode::Split, 0, None, 2);
    for last in [1, 2] {
        check_pr_gutter(NavMode::Zen, DiffMode::Split, 0, None, last);
        check_pr_gutter(NavMode::Zen, DiffMode::Split, 1, None, last);
        check_pr_gutter(NavMode::Zen, DiffMode::Unified, 0, None, last);
    }
}

#[cfg(test)]
fn check_pr_gutter(
    zen: crate::ui::NavMode,
    mode: DiffMode,
    side: u8,
    action: Option<crate::shell::ComposerMode>,
    last: u32,
) {
    let parsed = crate::diff::parse_unified(match mode {
        DiffMode::Unified => "@@ -0,0 +1,2 @@\n+three\n+four",
        DiffMode::Split => "@@ -1,2 +1,2 @@\n-one\n-two\n+three\n+four",
    });
    let base = "a".repeat(40);
    let head = "b".repeat(40);
    let center = SourceDocument::diff("new.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    let ctx = egui::Context::default();
    crate::ui::ai::select_fixture_model(&ctx);
    let mut viewer = PatchState {
        split: mode == DiffMode::Split,
        zen,
        access: ReviewAccess::PendingOrImmediate,
        ..Default::default()
    };
    let frame = |viewer: &mut PatchState, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100., 600.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.show(
                    ui,
                    &center,
                    Some(0),
                    Some(&renamed("old.rs", "new.rs")),
                    (&base, &head),
                    &|_| None,
                );
            },
        );
        out.textures_delta.clear();
        out.shapes.iter().any(
            |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("Review comment")),
        )
    };
    frame(&mut viewer, vec![]);
    let point = |line| {
        let g = viewer
            .code
            .geoms
            .iter()
            .find(|g| g.display_pane.index() == side && g.line_no == Some(line))
            .unwrap();
        egui::pos2(g.rect.left() + 12., g.rect.center().y)
    };
    let (start, end) = if side == 0 {
        (point(1), point(last))
    } else {
        (point(last), point(1))
    };
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut viewer, vec![egui::Event::PointerMoved(start)]);
    let (start, end) = if let Some(action) = action {
        frame(&mut viewer, vec![]);
        let bar = viewer.code.hunk_preview.unwrap().bar;
        let button = bar.left_center()
            + egui::vec2(
                if action == crate::shell::ComposerMode::AskAi {
                    32.
                } else {
                    120.
                },
                0.,
            );
        frame(&mut viewer, vec![egui::Event::PointerMoved(button)]);
        (button, button)
    } else {
        (start, end)
    };
    frame(&mut viewer, vec![press(start, true)]);
    frame(&mut viewer, vec![egui::Event::PointerMoved(end)]);
    frame(&mut viewer, vec![press(end, false)]);
    let review = frame(&mut viewer, vec![]);
    assert!(
        action.is_some() || review,
        "the PR gutter should open the annotation composer"
    );
    frame(&mut viewer, vec![egui::Event::Text("ready".into())]);
    let draft = viewer
        .threads_by_comparison
        .values()
        .next()
        .unwrap()
        .draft
        .as_ref()
        .unwrap();
    assert_eq!((draft.start_line, draft.end_line), (1, last));
    assert_eq!(
        draft.mode,
        action.unwrap_or(crate::shell::ComposerMode::AskAi)
    );
    assert_eq!(draft.body, "ready", "the review editor retains focus");
    let (oid, path) = if mode == DiffMode::Split && side == 0 {
        (base.as_str(), "old.rs")
    } else {
        (head.as_str(), "new.rs")
    };
    assert_eq!(
        draft.address,
        crate::symbols::line_note_address(Some(oid), path, 1, last)
    );
    viewer.clear_document();
    if action.is_none() {
        assert!(frame(&mut viewer, vec![]));
    }
}

#[test]
fn review_file_preserves_split_preference_and_routes_external_references() {
    let mut viewer = PatchState {
        split: true,
        ..Default::default()
    };
    viewer.file_mode();
    assert_eq!(viewer.mode(), DiffMode::Unified);
    let event = InspectionEvent::OpenReference {
        pane: InspectionSource::After,
        path: "other.rs".into(),
        line: 7,
        name: "test".into(),
        start: 3,
        end: 7,
    };
    assert!(viewer.follow_link(
        &event,
        crate::ui::ai::widgets::ToolTab::References,
        &mut crate::ui::tool_dock::ToolDockState::default(),
        "main.rs"
    ));
    assert!(
        matches!(&viewer.navigation, Some(PatchNavigation::File { file, .. }) if file.path == "other.rs")
    );
    viewer.diff_mode();
    assert_eq!(viewer.mode(), DiffMode::Split);
}

#[test]
fn pr_deletion_drag_uses_the_press_even_when_motion_arrives_in_the_same_frame() {
    use egui::{Event, OutputCommand, PointerButton};
    let ctx = egui::Context::default();
    let center = SourceDocument::diff(
        "lib.rs".into(),
        crate::diff::parse_unified(
            "@@ -1,3 +1 @@\n-    let previous_value = 123;\n-    let second_value = 456;\n-    print(value);\n+replacement();\n",
        ),
        crate::ui::DiffOrigin::GitHub,
    );
    let mut viewer = PatchState::default();
    viewer.diff_mode();
    let frame = |viewer: &mut PatchState, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 500.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
            },
        );
        out.textures_delta.clear();
        out
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = frame(&mut viewer, vec![]);
    let chip = viewer.code.deletion_marks[0].rect.center();
    let _ = frame(
        &mut viewer,
        vec![Event::PointerMoved(chip), button(chip, true)],
    );
    let _ = frame(&mut viewer, vec![button(chip, false)]);
    let out = frame(&mut viewer, vec![]);
    let at = |label: &str, col| {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(
                    t.pos
                        + t.galley
                            .pos_from_cursor(egui::text::CCursor::new(col))
                            .center()
                            .to_vec2(),
                ),
                _ => None,
            })
            .expect("deleted source")
    };
    let start = at("    let previous_value = 123;", 8);
    let end = at("    let second_value = 456;", 20);
    for (from, to, same_frame) in [(start, end, false), (end, start, false), (start, end, true)] {
        viewer.code.deletion_selection = None;
        let _ = frame(&mut viewer, vec![Event::PointerMoved(from)]);
        let mut events = vec![button(from, true), Event::PointerMoved(to)];
        if same_frame {
            events.push(button(to, false));
        }
        let _ = frame(&mut viewer, events);
        if !same_frame {
            let _ = frame(&mut viewer, vec![button(to, false)]);
        }
        let out = frame(&mut viewer, vec![Event::Copy]);
        let copied = out
            .platform_output
            .commands
            .iter()
            .find_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            });
        assert_eq!(copied, Some("previous_value = 123;\n    let second_value"));
    }
}

#[test]
fn github_diff_reserves_the_same_minimap_rail_as_a_commit() {
    let ctx = egui::Context::default();
    let center = SourceDocument::diff(
        "example.txt".into(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new"),
        crate::ui::DiffOrigin::GitHub,
    );
    for split in [false, true] {
        let mut viewer = PatchState {
            split,
            ..Default::default()
        };
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let right = ui.available_rect_before_wrap().right();
            viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
            let rail = right - viewer.code.viewport.unwrap().right();
            let expected = crate::ui::minimap::rail_width(f32::from(split));
            assert!(
                (rail - expected).abs() < 1.,
                "split={split}, rail={rail}, expected={expected}"
            );
        })
        .textures_delta
        .clear();
    }
}

#[test]
fn github_find_shortcut_focuses_search_in_the_diff() {
    let ctx = egui::Context::default();
    let center = SourceDocument::diff(
        "example.txt".into(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new"),
        crate::ui::DiffOrigin::GitHub,
    );
    let mut viewer = PatchState::default();
    for events in [
        vec![],
        vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
        vec![],
    ] {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
            },
        )
        .textures_delta
        .clear();
    }
    assert!(
        ctx.egui_wants_keyboard_input(),
        "Ctrl+F should focus the PR Find field"
    );
}

#[test]
fn github_minimap_builds_and_clicks_the_second_hunk_in_both_layouts() {
    use std::time::{Duration, Instant};
    let context = " context\n".repeat(20);
    let patch = format!("@@ -1,22 +1,22 @@\n-a\n+b\n{context}-c\n+d");
    let center = SourceDocument::diff(
        "sample.txt".into(),
        crate::diff::parse_unified(&patch),
        crate::ui::DiffOrigin::GitHub,
    );
    for split in [false, true] {
        let ctx = egui::Context::default();
        let mut viewer = PatchState {
            split,
            ..Default::default()
        };
        let mut frame = |events| {
            viewer.poll(&ctx);
            let mut target = None;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 480.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    target = viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
                },
            )
            .textures_delta
            .clear();
            let pos = viewer.code.minimap.data.as_ref().map(|data| {
                assert_eq!(data.bars.len(), if split { 2 } else { 1 });
                let hunk = &data.bars[0].hunks[1];
                assert_eq!(hunk.index, 1);
                let vp = viewer.code.viewport.unwrap();
                egui::pos2(
                    vp.right() + 18.,
                    vp.top() + 2. + f32::from(u16::try_from(hunk.start_row).unwrap()) * 3. + 1.,
                )
            });
            (pos, target)
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        let pos = loop {
            if let (Some(pos), _) = frame(vec![]) {
                break pos;
            }
            assert!(Instant::now() < deadline, "missing PR minimap");
            std::thread::sleep(Duration::from_millis(2));
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, target) = frame(vec![
            egui::Event::PointerMoved(pos),
            button(true),
            button(false),
        ]);
        assert_eq!(target, Some(1), "split={split}");
        assert!(viewer.reveal);
    }
}

#[test]
fn github_sticky_scopes_use_contiguous_source_on_each_side() {
    let parsed = crate::diff::parse_unified(
        "@@ -1,3 +1,3 @@\n-void old_name() {\n+void new_name() {\n     work();\n }",
    );
    let (_, indexes) = review_document(
        "new.cpp".into(),
        "old.cpp".into(),
        "a",
        "b",
        &parsed,
        &AtomicBool::new(false),
    );
    assert!(
        indexes
            .scopes
            .new
            .iter()
            .any(|s| s.label.contains("new_name"))
    );
    assert!(
        indexes
            .scopes
            .old
            .iter()
            .any(|s| s.label.contains("old_name"))
    );
}

#[cfg(test)]
mod transitions;

#[test]
fn a_cached_document_does_not_keep_the_previous_project_index() {
    let mut patch = PatchState::default();
    let file = Arc::clone(&patch.indexes.after);
    patch.project = Some(Arc::new(SymbolIndex::default()));
    patch.apply_index_and_initial_jump();
    assert!(!Arc::ptr_eq(&patch.indexes.after, &file));
    patch.park_review();
    assert!(Arc::ptr_eq(&patch.indexes.after, &file));
}

#[test]
fn pr_pins_offscreen_functions_in_unified_and_split_views() {
    let diff = format!(
        "@@ -1,83 +1,82 @@\n-// removed\n-fn before() {{\n+fn after() {{\n{} }}",
        "     work();\n".repeat(80)
    );
    let center = SourceDocument::diff(
        "code.rs".into(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::GitHub,
    );
    let SourceDocument::Diff { id, parsed, .. } = &center else {
        unreachable!()
    };
    for split in [false, true] {
        let ctx = egui::Context::default();
        let (colors, indexes) = review_document(
            "code.rs".into(),
            "code.rs".into(),
            "abc",
            "def",
            parsed,
            &AtomicBool::new(false),
        );
        let mut viewer = PatchState {
            document: Some(*id),
            colors: Some(colors),
            indexes,
            split,
            initial_line: Some((45, None)),
            ..Default::default()
        };
        let frame = |viewer: &mut PatchState, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 300.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    viewer.show(ui, &center, None, None, ("abc", "def"), &|_| None);
                },
            );
            output.textures_delta.clear();
        };
        for _ in 0..24 {
            frame(&mut viewer, vec![]);
        }
        assert!(viewer.code.geoms.iter().any(|g| g.line_no == Some(45)));
        assert!(!viewer.code.geoms.iter().any(|g| g.line_no == Some(1)));
        assert_eq!(viewer.code.sticky_rects.map(|r| r.is_some()), [true, split]);

        let pos = viewer.code.sticky_rects[0].unwrap().center();
        frame(&mut viewer, vec![egui::Event::PointerMoved(pos)]);
        if !split {
            // A deletion marker on the row behind the pin must not receive its click.
            viewer.code.deletion_marks.push(crate::ui::DeletionGeom {
                gutter_left: pos.x - 6.,
                id: egui::Id::unique("covered-marker"),
                index: 0,
                rect: egui::Rect::from_center_size(pos, egui::vec2(12., 12.)),
            });
        }
        for pressed in [true, false] {
            frame(
                &mut viewer,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        let pulse = viewer
            .pulse
            .as_ref()
            .expect("clicking a pin reveals its definition");
        assert_eq!(viewer.deletion, None);
        assert_eq!(pulse.line, if split { 2 } else { 1 });
        assert_eq!(pulse.side, Some(u8::from(!split)));
        for _ in 0..24 {
            frame(&mut viewer, vec![]);
        }
        assert!(viewer.code.geoms.iter().any(|g| g.line_no == Some(1)));
        assert_eq!(viewer.code.sticky_rects, [None, None]);
    }
}

#[test]
fn pr_scopes_follow_renames_and_stop_at_patch_gaps_without_highlighting() {
    let parsed = crate::diff::parse_unified(
        "@@ -20,2 +30,2 @@\n-def previous():\n-    work()\n+class First {\n+    work();\n@@ -200,0 +300,3 @@\n+class Second {\n+    work();\n+}",
    );
    let (colors, indexes) = review_document(
        "new.unknown".into(),
        "old.py".into(),
        "abc",
        "def",
        &parsed,
        &AtomicBool::new(false),
    );
    assert!(colors.after_highlights.is_none());
    let ranges = |scopes: &[crate::scope_headers::Scope]| {
        scopes
            .iter()
            .map(|s| (s.start_line, s.end_line))
            .collect::<Vec<_>>()
    };
    assert_eq!(ranges(&indexes.scopes.old), [(20, 21)]);
    assert_eq!(ranges(&indexes.scopes.new), [(30, 31), (300, 302)]);
}

#[test]
fn rust_colors_arrive_while_symbol_worker_is_blocked() {
    let mut viewer = PatchState::default();
    let ctx = egui::Context::default();
    let source = composer::AnnotationSource {
        path: "lib.rs",
        before_path: "lib.rs",
        before_oid: "abc",
        after_oid: "def",
    };
    let parsed = Arc::new(crate::diff::parse_unified(
        "@@ -1 +1 @@\n-fn old() {}\n+fn new() {}",
    ));
    viewer.sync_document(&ctx, 42, &source, &parsed);
    let (_tx, rx) = std::sync::mpsc::channel();
    viewer.job = Some(Worker::fixture(Arc::default(), rx));
    for _ in 0..200 {
        viewer.sync_document(&ctx, 42, &source, &parsed);
        if let Some(colors) = &viewer.colors
            && colors.after_highlights.is_some()
            && colors.before_highlights.is_some()
        {
            assert!(viewer.job.is_some());
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("both sides should be colored independently of indexing");
}

#[test]
#[ignore = "release latency probe for Git read through egui painting"]
fn rust_review_first_color() {
    use crate::git::{DiffPaths, document, review::Retention};
    use crate::test_support::{TempDir, git};
    use std::time::{Duration, Instant};
    let ctx = egui::Context::default();
    for size in [100_000, 500_000, 990_000] {
        let line = "pub fn work(a: usize) -> usize { let b = a + 1; b * 2 }\n";
        let text = line.repeat(size / line.len());
        let root = TempDir::with_files("review-latency", &[("probe.rs", &text)]);
        git(&root, &["init"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);
        let base = crate::git::commit_id(&root, "HEAD").unwrap();
        root.write("probe.rs", &text.replacen("work", "edit", 1));
        git(&root, &["commit", "-am", "head"]);
        let head = crate::git::commit_id(&root, "HEAD").unwrap();
        let mut cold = Vec::new();
        let mut warm = Vec::new();
        let mut full = Vec::new();
        let mut plain = Vec::new();
        for _ in 0..20 {
            let start = Instant::now();
            let parsed = document::load(
                &root,
                &base,
                &head,
                DiffPaths {
                    before: "probe.rs",
                    current: "probe.rs",
                },
                None,
                Retention::Session,
                &AtomicBool::default(),
            )
            .unwrap()
            .unwrap();
            let center =
                SourceDocument::diff("probe.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
            let frame = |viewer: &mut PatchState| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1200., 800.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        viewer.show(ui, &center, Some(0), None, (&base, &head), &|_| None);
                    },
                );
                output.textures_delta.clear();
            };
            let mut viewer = PatchState::default();
            frame(&mut viewer);
            plain.push(start.elapsed());
            loop {
                frame(&mut viewer);
                if viewer.code.visible_tokens > 0 {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
            }
            cold.push(start.elapsed());
            while viewer.paint_jobs.iter().any(Option::is_some) {
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(2));
                frame(&mut viewer);
            }
            full.push(start.elapsed());
            let mut prefetched = PatchState::default();
            let next = Instant::now();
            frame(&mut prefetched);
            warm.push(next.elapsed());
            assert!(
                prefetched
                    .colors
                    .as_ref()
                    .unwrap()
                    .after_highlights
                    .is_some()
            );
        }
        for (name, mut samples) in [
            ("text", plain),
            ("color", cold),
            ("full", full),
            ("prepared", warm),
        ] {
            samples.sort();
            println!(
                "{} bytes {name} p50 {:?} p95 {:?} max {:?}",
                text.len(),
                samples[9],
                samples[18],
                samples[19]
            );
        }
    }
}

#[test]
fn empty_document_finishes_without_cancellation() {
    let mut viewer = PatchState::default();
    viewer.start_timing(std::time::Instant::now());
    let parsed = crate::diff::parse_unified("");
    let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
        assert!(!viewer.has_rows(
            ui,
            &mut crate::ui::tab_bar::HistoryControls::default(),
            &parsed,
            "empty.rs",
            None
        ));
    });
    output.textures_delta.clear();
    assert!(viewer.complete.is_none());
}

#[test]
fn rust_viewports_route_unified_and_split_source_lines() {
    use crate::highlight::Viewport;
    let mut viewer = PatchState::default();
    let ctx = egui::Context::default();
    let parsed =
        crate::diff::parse_unified("@@ -1,2 +1,2 @@\n-fn old() {}\n+fn new() {}\n fn next() {}\n");
    let center = SourceDocument::diff("a.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    hover_frame(&ctx, &center, &mut viewer, vec![]);
    let mut left = viewer.code.geoms.pop().unwrap();
    left.display_pane = crate::ui::CodePane::Left;
    left.line_no = Some(120);
    let mut right = viewer.code.geoms.pop().unwrap();
    right.display_pane = crate::ui::CodePane::Right;
    right.line_no = Some(260);
    viewer.code.geoms = vec![left, right];
    let (new, _new_publisher) = Viewport::pair(ctx.clone());
    let (old, _old_publisher) = Viewport::pair(ctx);
    viewer.viewports = [Some(new), Some(old)];
    viewer.request_visible(DiffMode::Split);
    assert_eq!(
        viewer.viewports[0].as_ref().unwrap().requested(),
        (260, 260)
    );
    assert_eq!(
        viewer.viewports[1].as_ref().unwrap().requested(),
        (120, 120)
    );
    viewer.code.geoms.truncate(1);
    viewer.request_visible(DiffMode::Unified);
    assert_eq!(
        viewer.viewports[0].as_ref().unwrap().requested(),
        (120, 120)
    );
    assert_eq!(viewer.viewports[1].as_ref().unwrap().requested().1, 0);
}

#[test]
fn menu_select_all_tracks_the_zen_review_pane_without_a_pointer_click() {
    use crate::ui::project_menu::{Edit, Event};
    let parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-before\n+after");
    let center = SourceDocument::diff("lib.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    let mut viewer = PatchState {
        split: true,
        zen: crate::ui::NavMode::Zen,
        ..Default::default()
    };
    viewer
        .nav
        .sync_diff_layout_for_side(DiffMode::Split, Some(1));
    viewer.menu_action(
        &egui::Context::default(),
        &center,
        &Event::Edit(Edit::SelectAll, None),
    );
    let selection = viewer.code.selection.expect("selected the After side");
    assert_eq!(selection.display_pane.index(), 1);
    assert_eq!(selection.head.col, 5);
}

#[test]
fn intraline_washes_cover_only_replaced_columns_in_both_layouts() {
    use crate::diff::LineKind;
    use crate::ui::appearance::Shade;
    let parsed = crate::diff::parse_unified("@@ -42 +57 @@\n-π = old;\n+π = new;");
    let center = SourceDocument::diff("lib.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    for split in [false, true] {
        let ctx = egui::Context::default();
        let mut viewer = PatchState {
            split,
            document: Some(center.id()),
            ..Default::default()
        };
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
        });
        for (line, kind) in [(42, LineKind::Removed), (57, LineKind::Added)] {
            let fill = super::row::edit_color(kind, Shade::Dark);
            let washes: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                    _ => None,
                })
                .collect();
            if !split && line == 42 {
                assert!(washes.is_empty(), "the deletion is collapsed");
                continue;
            }
            let row = viewer
                .code
                .geoms
                .iter()
                .find(|g| g.line_no == Some(line))
                .unwrap();
            let x = |col| {
                row.origin.x
                    + row
                        .galley
                        .pos_from_cursor(egui::text::CCursor::new(col))
                        .left()
            };
            assert_eq!(washes.len(), 1, "{kind:?}, split={split}");
            assert_eq!((washes[0].left(), washes[0].right()), (x(4), x(7)));
        }
        output.drop_without_applying_deltas();
    }
}

#[test]
fn patch_hunk_header_is_not_a_function_definition() {
    let index = crate::symbols::SymbolIndex::default();
    let source = crate::analysis::interaction::SourceLine {
        file: "lib.rs",
        number: None,
        diff_kind: Some(crate::diff::LineKind::HunkHeader),
        text: "@@ -1 +1 @@ fn gone()",
        tokens: &[],
        index: Some(&index),
    };
    let hit = source.target(16);
    assert!(
        hit.is_none_or(|t| !t.actions.has_actions()),
        "patch hunk header offered symbol actions"
    );
}

#[test]
fn documentation_binding_can_be_pinned_without_code_actions() {
    let (labels, _) = binding_menu(1, 10);
    assert!(labels.contains_key("Keep highlight"), "{labels:?}");
    for name in [
        "Open definition",
        "References",
        "Call path to here",
        "Type unavailable",
    ] {
        assert!(!labels.keys().any(|s| s.ends_with(name)), "{labels:?}");
    }
}

#[test]
fn open_menu_rechecks_actions_when_the_index_changes() {
    let (before, after) = binding_menu(2, 4);
    // Menu labels include a leading icon. The hover toolbar may also be visible.
    for name in ["Open definition", "Call path to here", "References"] {
        let is_item = |label: &String| label != name && label.ends_with(name);
        assert!(before.keys().any(is_item), "{before:?}");
        assert!(!after.keys().any(is_item), "{after:?}");
    }
}

#[cfg(test)]
type MenuLabels = std::collections::HashMap<String, egui::Pos2>;

#[cfg(test)]
fn binding_menu(line: u32, column: usize) -> (MenuLabels, MenuLabels) {
    let (ctx, document, mut viewer) = hover_patch(
        "src/lib.rs",
        "@@ -0,0 +1,2 @@\n+/// The `split` parameter.\n+fn show(split: bool) { drop(split); }",
    );
    let pos = hover_position(&viewer, line, column);
    click_hover(
        &ctx,
        &document,
        &mut viewer,
        pos,
        egui::PointerButton::Secondary,
    );
    let frame = |v: &mut PatchState, events| hover_frame(&ctx, &document, v, events);
    frame(&mut viewer, vec![]);
    let labels = frame(&mut viewer, vec![]);
    viewer.indexes.after = Arc::default();
    let updated = frame(&mut viewer, vec![]);
    (labels, updated)
}
