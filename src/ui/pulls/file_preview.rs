//! A preview belongs to one loaded document. Dropping it cancels both workers.
mod diff;
mod picker;
use super::{
    Markdown, SourceDocument, State, Worker,
    images::{Images, Local, MAX_IMAGES, Source},
};
use crate::ui::kit;
use crate::ui::{RepositorySession, worker::Priority};
pub(in crate::ui) use diff::Layout;
use std::{
    path::Path,
    sync::Arc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use url::Url;

struct Repository {
    project: Project,
    revision: Option<String>,
    document: Url,
}

impl Repository {
    fn new(project: Project, revision: Option<String>, path: &str) -> Option<Self> {
        if revision
            .as_ref()
            .is_some_and(|rev| rev.is_empty() || !rev.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
        // Resolve within a virtual repository root so .. and / never replace
        // owner, repository or revision. Git paths are literal, URLs are encoded.
        let mut document = Url::parse("https://repo.invalid/").ok()?;
        document.path_segments_mut().ok()?.extend(path.split('/'));
        Some(Self {
            project,
            revision,
            document,
        })
    }

    fn resolve(&self, target: &str) -> Option<Source> {
        if target.is_empty()
            || target.starts_with(['#', '?'])
            || target.starts_with("//")
            || target.contains('\\')
            || target.trim() != target
            || target.chars().any(char::is_control)
            || target.split('/').next()?.contains(':')
        {
            return None;
        }
        let mut joined = self.document.join(target).ok()?;
        if joined.origin() != self.document.origin() {
            return None;
        }
        joined.set_fragment(None);
        match &self.project {
            Project::Local(root) => {
                Local::new(root, self.revision.as_deref(), &joined).map(Source::Local)
            }
            Project::GitHub(slug) => Source::parse(&format!(
                "https://raw.githubusercontent.com/{slug}/{}{}",
                self.revision.as_deref()?,
                &joined[url::Position::BeforePath..]
            )),
        }
    }
}

#[derive(Clone)]
enum Project {
    Local(Arc<Path>),
    GitHub(String),
}

struct Prepared {
    after: Markdown,
    comparison: Option<(Markdown, Vec<diff::Row>)>,
    sources: Vec<Source>,
}

impl Prepared {
    fn sources(&self, version: Version) -> &[Source] {
        match (&self.comparison, version) {
            (Some((before, _)), Version::Before) => &before.sources,
            (_, Version::After) => &self.after.sources,
            _ => &self.sources,
        }
    }
}

impl From<Markdown> for Prepared {
    fn from(after: Markdown) -> Self {
        Self {
            sources: after.sources.clone(),
            after,
            comparison: None,
        }
    }
}

fn parse(
    center: &SourceDocument,
    project: Project,
    base: String,
    head: String,
    old_path: Option<&str>,
    cancel: &AtomicBool,
) -> Option<Prepared> {
    let lines;
    let (path, text, revision) = match center {
        SourceDocument::Diff {
            path,
            parsed,
            cache,
            ..
        } => {
            let sides = parsed.sources.as_ref()?;
            let mut budget = crate::shell::markdown::DiagramBudget::default();
            let identical = base == head && sides.old == sides.new;
            let mut after = parse_document(
                project.clone(),
                Some(head),
                path,
                sides.new.as_ref().map_or("", |b| &b.text),
                cancel,
                &mut budget,
            )?;
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if identical {
                return Some(after.into());
            }
            let mut before = parse_document(
                project,
                Some(base),
                old_path.unwrap_or(path),
                sides.old.as_ref().map_or("", |b| &b.text),
                cancel,
                &mut budget,
            )?;
            let rows = diff::align(&mut before, &mut after, parsed, &cache.hunk_marks, cancel)?;
            let sources = after
                .sources
                .iter()
                .chain(&before.sources)
                .cloned()
                .collect();
            return Some(Prepared {
                after,
                comparison: Some((before, rows)),
                sources,
            });
        }
        SourceDocument::File {
            path,
            markdown: Some(source),
            ..
        } => (path, source.as_ref(), head),
        SourceDocument::File {
            path,
            lines: source,
            ..
        } => {
            lines = source.join("\n");
            (path, lines.as_str(), head)
        }
        SourceDocument::None => return None,
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // The Files tab shows the working tree. Diffs and GitHub files
    // always refer to a specific revision, even for deleted Markdown.
    let worktree =
        matches!(project, Project::Local(_)) && matches!(center, SourceDocument::File { .. });
    parse_document(
        project,
        (!worktree).then_some(revision),
        path,
        text,
        cancel,
        &mut crate::shell::markdown::DiagramBudget::default(),
    )
    .map(Into::into)
}

fn parse_document(
    project: Project,
    revision: Option<String>,
    path: &str,
    text: &str,
    cancel: &AtomicBool,
    budget: &mut crate::shell::markdown::DiagramBudget,
) -> Option<Markdown> {
    let repo = Repository::new(project, revision, path);
    let mut document = Markdown::resolve_images(text, cancel, budget, |url| {
        Source::parse(url).or_else(|| repo.as_ref()?.resolve(url))
    });
    if !document.fits_preview() {
        return None;
    }
    text.clone_into(&mut document.source);
    Some(document)
}

pub(in crate::ui) enum Action {
    Trust(String),
    Settings,
}

#[derive(Clone, Copy)]
enum DocumentKind {
    File,
    Diff,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum Version {
    #[default]
    Diff,
    Before,
    After,
}

#[derive(Default)]
pub(in crate::ui) struct Preview {
    pub(in crate::ui) restore_y: Option<f32>,
    id: Option<u64>,
    source: bool,
    automatic: bool,
    started: Option<Instant>,
    pending: Option<Worker<Option<Prepared>>>,
    ready: Option<Prepared>,
    pub(in crate::ui) linked: bool,
    last: Option<(Layout, Option<usize>)>,
    images: Images,
    action: Option<Action>,
    layout: super::markdown::Layout,
    version: Version,
    comparison_layout: diff::Measurements,
    selection: super::markdown::menu::Selection,
}

// Temporary egui data survives document and repository changes, but never an app restart.
const DIFF_MODE: &str = "markdown-diff-mode";

pub(in crate::ui) fn remember_mode(ctx: &egui::Context, mode: crate::settings::MarkdownMode) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(DIFF_MODE), mode));
}

pub(in crate::ui) fn opening_mode(
    ctx: &egui::Context,
    views: crate::settings::MarkdownViews,
) -> crate::settings::MarkdownMode {
    ctx.data(|data| data.get_temp(egui::Id::unique(DIFF_MODE)))
        .unwrap_or(views.order[0])
}

impl Preview {
    pub(in crate::ui) fn supported(center: &SourceDocument) -> bool {
        let path = match center {
            SourceDocument::File {
                path,
                truncated: false,
                ..
            } => path,
            SourceDocument::Diff { path, parsed, .. }
                if !parsed.binary && parsed.sources.is_some() =>
            {
                path
            }
            _ => return false,
        };
        crate::shell::markdown::supported(path)
    }

    pub(in crate::ui) fn active(&self, center: &SourceDocument) -> bool {
        self.id == Some(center.id()) && !self.source
    }

    fn bind(&mut self, center: &SourceDocument) {
        if self.id != Some(center.id()) {
            *self = Self {
                id: Some(center.id()),
                ..Self::default()
            };
        }
    }

    pub(in crate::ui) fn source(&mut self, center: &SourceDocument) {
        self.bind(center);
        self.source = true;
        self.linked = false;
        self.last = None;
    }

    pub(in crate::ui) fn render(&mut self, center: &SourceDocument) {
        self.bind(center);
        self.source = false;
        self.automatic = false;
        self.linked = false;
    }

    pub(in crate::ui) fn link(&mut self, center: &SourceDocument) {
        self.render(center);
        self.linked = true;
    }

    pub(in crate::ui) fn toggle(&mut self, center: &SourceDocument) {
        if self.active(center) {
            self.source(center);
        } else {
            self.render(center);
        }
    }

    // Bind once per document. Explicit source navigation must survive subsequent polls.
    fn open(
        &mut self,
        center: &SourceDocument,
        ctx: &egui::Context,
        views: crate::settings::MarkdownViews,
        kind: DocumentKind,
    ) -> Option<crate::ui::DiffMode> {
        use crate::{settings::MarkdownMode, ui::DiffMode};
        if self.id == Some(center.id()) {
            return None;
        }
        self.bind(center);
        if !Self::supported(center) {
            self.source = true;
            return None;
        }
        if matches!(kind, DocumentKind::File) {
            self.source = !views.preview_files;
            self.automatic = views.preview_files;
            return None;
        }
        match opening_mode(ctx, views) {
            MarkdownMode::Preview => {
                self.automatic = true;
                None
            }
            MarkdownMode::Linked => {
                self.link(center);
                self.automatic = true;
                Some(DiffMode::Unified)
            }
            mode => {
                self.source(center);
                Some(if mode == MarkdownMode::Split {
                    DiffMode::Split
                } else {
                    DiffMode::Unified
                })
            }
        }
    }

    pub(in crate::ui) fn local(
        &mut self,
        ctx: &egui::Context,
        session: Option<&RepositorySession>,
        settings: &crate::settings::UserSettings,
        mode: &mut crate::ui::DiffMode,
        hunk_index: Option<usize>,
    ) -> Option<Action> {
        let Some(s) = session else {
            if self.id.is_some() {
                *self = Self::default();
            }
            return None;
        };
        // A restored hunk can have a highlight without an explicit line jump.
        if self.id != Some(s.center.id())
            && s.highlight_line.is_some()
            && (hunk_index.is_none() || s.scroll_line.is_some())
        {
            self.source(&s.center);
        }
        if let Some(initial) = self.open(
            &s.center,
            ctx,
            settings.markdown_views,
            if matches!(s.center, SourceDocument::File { .. }) {
                DocumentKind::File
            } else {
                DocumentKind::Diff
            },
        ) {
            *mode = initial;
        }
        if !self.active(&s.center) {
            return None;
        }
        let rules = &settings.markdown_resources;
        self.poll(ctx, &s.center, rules, || {
            (
                Project::Local(Arc::from(s.root.as_path())),
                s.before_oid().unwrap_or_default().into(),
                s.head_oid.clone(),
                match &s.center {
                    SourceDocument::Diff { path, .. } => Some(
                        s.source_path(crate::ui::inspection::InspectionSource::Before, path)
                            .to_owned(),
                    ),
                    _ => None,
                },
            )
        })
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
        center: &SourceDocument,
        rules: &[String],
        location: impl FnOnce() -> (Project, String, String, Option<String>),
    ) -> Option<Action> {
        if self.started.is_none() {
            self.started = Some(Instant::now());
            let (project, base, head, old_path) = location();
            let input = center.clone();
            self.pending = Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                parse(&input, project, base, head, old_path.as_deref(), cancel)
            })
            .ok();
        }
        if let Some(result) = Worker::poll(&mut self.pending) {
            self.ready = result.ok().flatten();
        }
        if self.automatic && self.pending.is_none() && self.ready.is_none() {
            // A document over the rendering budget is still readable in source.
            self.source(center);
            return None;
        }
        self.layout.poll();
        self.comparison_layout.poll();
        if let Some(doc) = &self.ready {
            self.images.set_rules(rules);
            self.images.poll(ctx, doc.sources(self.version).iter());
        }
        self.action.take()
    }
}

impl State {
    pub(in crate::ui) fn poll_file_preview(
        &self,
        ctx: &egui::Context,
        tab: u64,
        number: u64,
        settings: &crate::settings::UserSettings,
    ) -> Option<Action> {
        let mut viewer = self.viewer.borrow_mut();
        let Some(center) = self
            .review_document()
            .filter(|_| self.visit.tab == Some(tab) && self.number() == Some(number))
        else {
            if viewer.preview().id.is_some() {
                *viewer.preview() = Preview::default();
            }
            return None;
        };
        if let Some(initial) = viewer.preview().open(
            center,
            ctx,
            settings.markdown_views,
            if self.browser.target.is_some() {
                DocumentKind::File
            } else {
                DocumentKind::Diff
            },
        ) {
            viewer.split = initial == crate::ui::DiffMode::Split;
        }
        let preview = viewer.preview();
        if !preview.active(center) {
            return None;
        }
        let rules = &settings.markdown_resources;
        preview.poll(ctx, center, rules, || {
            let repo = Project::GitHub(self.repo.clone());
            if self.browser.target.is_some() {
                let oid = self.snapshot_oid().unwrap_or_default().to_owned();
                (repo, oid.clone(), oid, None)
            } else {
                let revisions = &self.changes().expect("active patch").revisions;
                (
                    repo,
                    revisions.before_oid.clone(),
                    revisions.after_oid.clone(),
                    self.file
                        .and_then(|i| self.changes()?.files.get(i)?.old_path.clone()),
                )
            }
        })
    }
}

impl Preview {
    #[cfg(feature = "storybook")]
    pub(in crate::ui) const SAMPLE_AFTER: &'static str = "# Review checklist\n\nCheck the **release build** before merging. Wait 20 minutes for the smoke tests.\n\n| Component | Props in | Events out | Stories |\n| --- | --- | --- | --- |\n| Sidebar | `SidebarProps` | `SidebarReport` | No repository; Search tab |\n| Command panel | `CommandPanelProps` | `CommandPanelReport` | Files; Diffs; Commands; Zen mode HUD; No workspace |\n| Tab bar | `TabBarProps` | `TabBarEvent` | Many tabs; Narrow window |\n\n### Test machines\n\n| Platform | Display | Theme |\n| --- | --- | --- |\n| Linux | 1920 × 1080 | Dark |\n| Steam Deck | 1280 × 800 | Dark |\n| macOS | 2560 × 1600 | Light |\n| Windows | 1366 × 768 | Dark |\n\n### Release channels\n\n| Channel | Build | Lead | Wait | Region |\n| --- | --- | --- | --- | --- |\n| Canary | rc.3 | Sam | 10 min | US |\n| Preview | rc.2 | Jo | 15 min | UK |\n| Beta | rc.2 | Alex | 20 min | APAC |\n| Stable | rc.1 | Morgan | 1 day | Global |\n\n- [x] Run tests\n- [x] Inspect the diagram\n- [ ] Tag the release\n\n## Release\n\n```rust\nlet batch = 25;\n// Wait between batches.\nlet delay = 30;\n```";

    #[cfg(feature = "storybook")]
    pub(in crate::ui) const SAMPLE_BEFORE: &'static str = "# Review checklist\n\nCheck the **debug build** before merging. Wait 10 minutes for the smoke tests.\n\n| Component | Props in | Events out | Stories |\n| --- | --- | --- | --- |\n| Sidebar | `SidebarProps` | `SidebarReport` | No repository; Search tab |\n| Command panel | `CommandPanelProps` | `CommandPanelReport` | Files; Diffs; Commands; No workspace |\n| Tab bar | `TabBarProps` | `TabBarEvent` | Many tabs; Narrow window |\n\n### Test machines\n\n| Platform | Display | Theme |\n| --- | --- | --- |\n| Linux | 1920 × 1080 | Dark |\n| macOS | 2560 × 1600 | Light |\n| Windows | 1366 × 768 | Dark |\n| Linux VM | 1024 × 768 | Light |\n\n### Release channels\n\n| Channel | Owner | Wait | Region | Ticket |\n| --- | --- | --- | --- | --- |\n| Canary | Sam | 5 min | US | R1 |\n| Beta | Alex | 20 min | EU | R2 |\n| Pilot | Kim | 1 hour | EU | R3 |\n| Stable | Riley | 1 day | Global | R4 |\n\n- [x] Run tests\n- [ ] Inspect the diagram\n\n## Release\n\n```rust\nlet batch = 10;\n// Wait between batches.\nlet delay = 60;\n```";

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn sample_diff(
        &mut self,
        ctx: &egui::Context,
        before: &'static str,
        after: &'static str,
    ) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
            self.pending = Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                let patch = crate::git::full_file_diff(Some(before), Some(after)).ok()?;
                let mut parsed = crate::diff::parse_unified(&patch);
                let blob = |s: &str| {
                    Some(crate::highlight::Blob::new(
                        "release.md",
                        s.into(),
                        crate::git::review::Retention::Session,
                    ))
                };
                parsed.sources = Some(crate::diff::RevisionText {
                    old: blob(before),
                    new: blob(after),
                });
                let center =
                    SourceDocument::diff("release.md".into(), parsed, super::DiffOrigin::GitHub);
                parse(
                    &center,
                    Project::Local(Arc::from(Path::new("."))),
                    "a".into(),
                    "b".into(),
                    None,
                    cancel,
                )
            })
            .ok();
        }
        self.comparison_layout.poll();
        if let Some(Ok(doc)) = Worker::poll(&mut self.pending) {
            self.ready = doc;
        }
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn sample(
        &mut self,
        ctx: &egui::Context,
        path: &'static str,
        source: &'static str,
    ) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
            self.pending = Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                let root = std::env::current_dir().unwrap_or_else(|_| ".".into());
                parse_document(
                    Project::Local(Arc::from(root)),
                    None,
                    path,
                    source,
                    cancel,
                    &mut crate::shell::markdown::DiagramBudget::default(),
                )
                .map(Into::into)
            })
            .ok();
        }
        if let Some(Ok(doc)) = Worker::poll(&mut self.pending) {
            self.ready = doc;
        }
        if let Some(Action::Trust(origin)) = self.action.take() {
            self.images.set_rules(&[origin]);
        }
        self.layout.poll();
        if let Some(doc) = &self.ready {
            // Storybook exercises the real loader without issuing web requests.
            self.images.poll(
                ctx,
                doc.sources
                    .iter()
                    .take(MAX_IMAGES)
                    .filter(|src| matches!(src, Source::Local(_))),
            );
        }
    }

    pub(in crate::ui) fn show(&mut self, ui: &mut egui::Ui, layout: Layout, focus: Option<usize>) {
        let Some(doc) = &self.ready else {
            // A toolbar toggle can paint before the worker starts on the next poll.
            let elapsed = self.started.map_or(Duration::ZERO, |start| start.elapsed());
            if self.pending.is_some() || elapsed < crate::ui::app::PROGRESS_SHOW_DELAY {
                loading_preview(ui, elapsed);
            } else {
                ui.weak("Preview unavailable. Switch to source to read this file.");
            }
            return;
        };
        let jump = (self.restore_y.is_none() && self.last != Some((layout, focus)))
            .then_some(focus)
            .flatten();
        self.last = Some((layout, focus));
        let mut scroll = egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("markdown", self.id));
        if let Some(y) = self.restore_y.take() {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let switch = doc.comparison.as_ref().map(|_| picker::previous_width(ui));
        let scroll = scroll.show_viewport(ui, |ui, viewport| {
            let bounds = viewport.translate(ui.max_rect().min.to_vec2());
            let size = egui::TextStyle::Body.resolve(ui.style()).size.max(16.);
            let columns = if doc.comparison.is_some() && layout != Layout::Unified {
                2.
            } else {
                1.
            };
            let width = reading_width(ui.available_width(), size, columns);
            let gutter = (ui.available_width() - width) * 0.5;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                ui.add_space(gutter);
                let mut content =
                    egui::UiBuilder::new().layout(egui::Layout::top_down(egui::Align::Min));
                if let Some(width) = switch {
                    content = content.ui_stack_info(picker::overlay(ui, bounds, width));
                }
                ui.scope_builder(content, |ui| {
                    ui.set_width(width);
                    ui.add_space(18.);
                    ui.spacing_mut().item_spacing = egui::vec2(8., 12.);
                    let sources = doc.sources(self.version);
                    let blocked = self.images.blocked_origins(sources);
                    if !blocked.is_empty() {
                        warning(ui, &blocked, &mut self.images, &mut self.action);
                    }
                    if sources.len() > MAX_IMAGES {
                        ui.weak("Only the first 12 images are eligible to load.");
                    }
                    if let Some((before, rows)) = &doc.comparison {
                        Markdown::preview_style(ui, size);
                        diff::View {
                            before,
                            after: &doc.after,
                            images: &self.images,
                            selection: &self.selection,
                            layout,
                            focus,
                            version: self.version,
                            measurements: &mut self.comparison_layout,
                            gutter,
                        }
                        .show(ui, rows, jump);
                    } else {
                        doc.after.show_preview(
                            ui,
                            &self.images,
                            size,
                            &self.selection,
                            &mut self.layout,
                        );
                    }
                    ui.add_space(24.);
                });
            });
        });
        crate::ui::ai::quotes::preview_position(ui.ctx(), scroll.state.clamped_offset().y);
        self.selection.menu(
            ui,
            scroll.inner_rect,
            &doc.after.source,
            doc.comparison
                .as_ref()
                .map(|(before, _)| before.source.as_str()),
        );
        if switch.is_some()
            && let Some(version) = self.version.picker(ui, scroll.inner_rect)
        {
            // "Allow once" only covers the hosts listed for the visible revision.
            self.images.end_visit();
            self.version = version;
            // The same row can contain two blocks, one block or no blocks.
            self.comparison_layout = diff::Measurements::default();
            self.selection = super::markdown::menu::Selection::default();
            self.last = None;
            ui.ctx().request_repaint();
        }
    }
}

fn reading_width(available: f32, size: f32, columns: f32) -> f32 {
    (available - 32.).clamp(0., size * 46. * columns)
}

pub(in crate::ui) fn loading_preview(ui: &mut egui::Ui, elapsed: Duration) {
    let area = ui.available_rect_before_wrap();
    if !area.is_positive() || !ui.is_rect_visible(area) {
        return;
    }
    let size = egui::TextStyle::Body.resolve(ui.style()).size.max(16.);
    let width = reading_width(area.width(), size, 1.);
    let left = area.center().x - width * 0.5;
    let grace = crate::ui::app::PROGRESS_SHOW_DELAY;
    let pulse = if elapsed < grace {
        // An earlier repaint clears any previously scheduled wake-up.
        ui.ctx()
            .request_repaint_after(grace.saturating_sub(elapsed));
        0.
    } else if ui.style().animation_time > 0. {
        ui.ctx()
            .request_repaint_after(crate::ui::progress::PROGRESS_ANIMATION_INTERVAL);
        (elapsed.saturating_sub(grace).as_secs_f32() * 4.).sin()
    } else {
        0.
    };
    let fill = ui
        .visuals()
        .text_color()
        .gamma_multiply(0.17 + pulse * 0.05);
    let painter = ui.painter_at(area);
    let mut top = area.top() + 18. + size * 0.5;
    // Heading, paragraphs and a shorter section heading, in body text units.
    for (height, gap, lines) in [
        (1.55, 1.5, &[0.58][..]),
        (0.75, 1.1, &[0.97, 0.89, 0.67]),
        (0.75, 1.8, &[0.92, 1., 0.84, 0.48]),
        (1.1, 1.2, &[0.36]),
        (0.75, 1., &[0.98, 0.88, 0.57]),
    ] {
        for fraction in lines {
            let rect = egui::Rect::from_min_size(
                egui::pos2(left, top),
                egui::vec2(width * fraction, size * height),
            );
            painter.rect_filled(rect, 4., fill);
            top = rect.bottom() + size * 0.65;
        }
        top += size * gap;
    }
}

fn warning(
    ui: &mut egui::Ui,
    blocked: &std::collections::BTreeSet<String>,
    images: &mut Images,
    action: &mut Option<Action>,
) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.colored_label(ui.visuals().warn_fg_color, "External images blocked");
        ui.label("Loading images shares your IP address with these sites. Adding a site allows it across projects.");
        for origin in blocked {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(origin);
                if ui.add(kit::button("Add to allowlist")).clicked() {
                    *action = Some(Action::Trust(origin.clone()));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add(kit::button("Allow once"))
                .on_hover_text("Load all listed sites for this preview only")
                .clicked() {
                images.once = true;
            }
            if ui.add(kit::button("Open settings")).clicked() {
                *action = Some(Action::Settings);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview_controls(
        mut preview: Preview,
    ) -> impl FnMut(Layout, &str) -> Vec<(String, egui::Pos2)> {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut paint = move |layout, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 900.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| preview.show(ui, layout, None),
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some((
                        t.galley.text().to_owned(),
                        t.galley.rect.center() + t.pos.to_vec2(),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        move |layout, choice| {
            let labels = paint(
                layout,
                vec![egui::Event::PointerMoved(egui::pos2(1360., 30.))],
            );
            let pos = labels
                .iter()
                .find(|(text, _)| text == choice)
                .expect("version choice")
                .1;
            for pressed in [true, false] {
                paint(
                    layout,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            paint(layout, vec![])
        }
    }

    #[test]
    fn temporary_consent_does_not_allow_unlisted_hosts_on_the_other_side() {
        let mut doc = Prepared::from(Markdown::parse("![new](https://new.example.org/new.png)"));
        let old = Markdown::parse("![old](https://old.example.org/old.png)");
        doc.sources.extend(old.sources.iter().cloned());
        doc.comparison = Some((old, vec![]));
        let mut click = preview_controls(Preview {
            ready: Some(doc),
            ..Preview::default()
        });
        let after = click(Layout::Unified, "After");
        assert!(after.iter().any(|(s, _)| s.contains("new.example.org")));
        assert!(!after.iter().any(|(s, _)| s.contains("old.example.org")));
        click(Layout::Unified, "Allow once");
        let before = click(Layout::Unified, "Before");
        assert!(
            before.iter().any(|(s, _)| s.contains("old.example.org")),
            "missing warning for old host"
        );
    }

    #[test]
    fn switching_versions_preserves_original_table_cells_and_linked_source() {
        let old = "Intro\n\n| Color |\n| --- |\n| Red |\n\n```\nlet value = 1;\n```";
        let new = old.replace("Red", "Blue").replace("1;", "2;");
        let patch = crate::git::full_file_diff(Some(old), Some(&new)).unwrap();
        let mut parsed = crate::diff::parse_unified(&patch);
        let blob = |text: &str| {
            Some(crate::highlight::Blob::new(
                "guide.md",
                text.into(),
                crate::git::review::Retention::Session,
            ))
        };
        parsed.sources = Some(crate::diff::RevisionText {
            old: blob(old),
            new: blob(&new),
        });
        let center =
            SourceDocument::diff("guide.md".into(), parsed, super::super::DiffOrigin::GitHub);
        let preview = Preview {
            ready: parse(
                &center,
                Project::GitHub("org/project".into()),
                "a".into(),
                "b".into(),
                None,
                &AtomicBool::new(false),
            ),
            ..Preview::default()
        };
        let mut click = preview_controls(preview);
        for layout in [Layout::Unified, Layout::Linked] {
            for (choice, visible, hidden) in [
                ("Before", "Red", "Blue"),
                ("After", "Blue", "Red"),
                ("Diff", "Red Blue", ""),
            ] {
                let labels = click(layout, choice);
                let rendered: Vec<_> = labels
                    .iter()
                    .filter(|(_, pos)| layout == Layout::Unified || pos.x > 700.)
                    .map(|(text, _)| text.as_str())
                    .collect();
                assert!(
                    rendered.contains(&"Intro") && rendered.contains(&visible),
                    "{rendered:?}"
                );
                if !hidden.is_empty() {
                    assert!(!rendered.iter().any(|s| s.contains(hidden)), "{rendered:?}");
                }
                if layout == Layout::Linked {
                    for color in ["Red", "Blue"] {
                        assert!(
                            labels
                                .iter()
                                .any(|(text, pos)| pos.x < 700. && text.contains(color)),
                            "{labels:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn preview_shows_static_bars_immediately_then_pulses_after_the_grace_period() {
        let ctx = egui::Context::default();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut preview = Preview {
            pending: Some(Worker::fixture(Arc::default(), rx)),
            ..Preview::default()
        };
        let paint = |preview: &mut Preview| {
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                preview.show(ui, Layout::Unified, None);
            });
            let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            let bars = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(r) if r.rect.width() > 100. && r.rect.height() < 40. => {
                        Some(r.fill)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            output.drop_without_applying_deltas();
            (delay, bars)
        };
        ctx.request_repaint();
        for _ in 0..3 {
            paint(&mut preview);
        }
        let grace = crate::ui::app::PROGRESS_SHOW_DELAY;
        preview.started = Some(Instant::now());
        let (delay, bars) = paint(&mut preview);
        assert!(bars.len() > 1, "missing first-frame document placeholders");
        assert!(delay > crate::ui::progress::PROGRESS_ANIMATION_INTERVAL && delay <= grace);
        preview.started = Instant::now().checked_sub(grace / 2);
        let (remaining, midway) = paint(&mut preview);
        assert_eq!(midway, bars, "pulse started during the grace period");
        assert!(
            !remaining.is_zero() && remaining < delay,
            "missing wake-up: {remaining:?}"
        );

        preview.started = Instant::now().checked_sub(grace + std::time::Duration::from_millis(300));
        let (delay, animated) = paint(&mut preview);
        assert_eq!(animated.len(), bars.len());
        assert_ne!(animated, bars, "expected the pulse to change the fill");
        assert!(
            !delay.is_zero() && delay < grace,
            "missing pulse: {delay:?}"
        );
    }

    #[test]
    fn resizing_preview_does_not_shape_every_offscreen_paragraph() {
        use std::fmt::Write as _;
        fn count(fonts: &egui::epaint::FontsView<'_>) -> usize {
            fonts.num_galleys_in_cache()
        }
        let mut source = String::new();
        for i in 0..100 {
            writeln!(
                source,
                "Paragraph **{i}** with text that wraps onto another line at narrow widths.\n"
            )
            .unwrap();
        }
        let center =
            SourceDocument::file("notes.md".into(), vec![source], crate::ui::FileExtent::Full);
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        let start = Instant::now();
        let mut width = 480.;
        let mut attempts = 0;
        loop {
            preview.poll(&ctx, &center, &[], || {
                (
                    Project::GitHub("owner/repo".into()),
                    String::new(),
                    String::new(),
                    None,
                )
            });
            let frame = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 240.),
                )),
                ..Default::default()
            };
            ctx.run_ui(frame, |ui| preview.show(ui, Layout::Unified, None))
                .drop_without_applying_deltas();
            if preview.ready.is_some() {
                attempts += 1;
                width -= 3.;
                let layouts = ctx.fonts(count);
                if attempts > 2 && layouts < 40 {
                    break;
                }
                assert!(attempts < 30, "resize still shaped {layouts} layouts");
            }
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn markdown_opening_preferences_apply_once_per_document() {
        let ctx = egui::Context::default();
        let mut views = crate::settings::MarkdownViews::default();
        let mut preview = Preview::default();
        let file = SourceDocument::file(
            "notes.md".into(),
            vec!["# Title".into()],
            crate::ui::FileExtent::Full,
        );
        views.preview_files = false;
        preview.open(&file, &ctx, views, DocumentKind::File);
        assert!(!preview.active(&file));
        preview.toggle(&file);
        preview.open(&file, &ctx, views, DocumentKind::File);
        assert!(preview.active(&file));
        let mut parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new\n");
        parsed.sources = Some(crate::diff::RevisionText {
            old: None,
            new: None,
        });
        let diff =
            SourceDocument::diff("change.md".into(), parsed, super::super::DiffOrigin::GitHub);
        views.order.rotate_left(2);
        assert_eq!(
            preview.open(&diff, &ctx, views, DocumentKind::Diff),
            Some(crate::ui::DiffMode::Split)
        );
        assert!(!preview.active(&diff));
        preview.link(&diff);
        assert_eq!(preview.open(&diff, &ctx, views, DocumentKind::Diff), None);
        assert!(preview.linked && preview.active(&diff));

        // Another viewer in this app inherits the choice even after a source jump.
        super::remember_mode(&ctx, crate::settings::MarkdownMode::Linked);
        preview.source(&diff);
        let mut other = Preview::default();
        other.open(&diff, &ctx, views, DocumentKind::Diff);
        assert!(other.linked && other.active(&diff));
        other.open(&file, &ctx, views, DocumentKind::File);
        assert!(!other.active(&file));

        let fresh = egui::Context::default();
        assert_eq!(
            other.open(&diff, &fresh, views, DocumentKind::Diff),
            Some(crate::ui::DiffMode::Split)
        );
        assert!(!other.active(&diff));
    }

    #[test]
    fn wide_diff_uses_both_margins_and_preserves_the_reading_column() {
        let blob = |text: &str| {
            Some(crate::highlight::Blob::new(
                "guide.md",
                text.into(),
                crate::git::review::Retention::Session,
            ))
        };
        let mut parsed = crate::diff::parse_unified(
            "@@ -1,3 +1,3 @@\n Intro\n \n-Use **red** ink.\n+Use **blue** ink.\n",
        );
        parsed.sources = Some(crate::diff::RevisionText {
            old: blob("Intro\n\nUse **red** ink."),
            new: blob("Intro\n\nUse **blue** ink."),
        });
        let center =
            SourceDocument::diff("guide.md".into(), parsed, super::super::DiffOrigin::GitHub);
        let mut preview = Preview {
            ready: parse(
                &center,
                Project::GitHub("org/project".into()),
                "abc".into(),
                "def".into(),
                None,
                &AtomicBool::new(false),
            ),
            ..Preview::default()
        };
        let ctx = egui::Context::default();
        let paint = |preview: &mut Preview, width| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 420.),
                    )),
                    ..Default::default()
                },
                |ui| preview.show(ui, Layout::Unified, None),
            );
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos.x)),
                    _ => None,
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let wide = paint(&mut preview, 1600.);
        let start = wide["Intro"];
        assert!((start - wide["Use red blue ink."]).abs() < 1.);
        assert!(wide["3 → 3"] < start);
        assert!(wide["Change 1"] > 800.);
        let narrow = paint(&mut preview, 360.);
        assert!(narrow.contains_key("Use red blue ink."));
        assert!(!narrow.contains_key("3 → 3"));
    }

    #[test]
    fn warm_preview_only_lays_out_visible_text() {
        use std::fmt::Write as _;
        let mut source = String::from("First paragraph\n\n");
        for i in 0..500 {
            writeln!(source, "Paragraph **{i}** with some text to wrap.\n").unwrap();
        }
        source.push_str("| Key | Value |\n| --- | --- |\n");
        for i in 0..500 {
            writeln!(source, "| Item {i} | Value {i} |").unwrap();
        }
        let mut preview = Preview {
            ready: Some(Markdown::parse(&source).into()),
            ..Preview::default()
        };
        let ctx = egui::Context::default();
        let frame = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(480., 300.),
            )),
            ..Default::default()
        };
        let mut paint = || {
            let mut output = ctx.run_ui(frame(), |ui| preview.show(ui, Layout::Unified, None));
            output.textures_delta.clear();
            output
        };
        for _ in 0..3 {
            let _ = paint();
        }
        let output = paint();
        assert!(output.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text() == "First paragraph")));
        // egui evicts unused text layouts between frames. Both paragraphs
        // and table cells have unique text so repeated layout stays observable.
        ctx.fonts(|fonts| {
            let layouts = fonts.num_galleys_in_cache();
            assert!(
                layouts < 50,
                "retained {layouts} layouts for a small viewport"
            );
        });
    }

    #[test]
    fn worktree_images_do_not_require_a_github_remote_or_consent() {
        let root = tempfile::tempdir().unwrap();
        let center = SourceDocument::file(
            "docs/guide.md".into(),
            vec!["![demo](../a%20b.gif?raw=1) ![other](https://example.org/test.png)".into()],
            crate::ui::FileExtent::Full,
        );
        let doc = parse(
            &center,
            Project::Local(Arc::from(root.path())),
            String::new(),
            String::new(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(doc.sources.len(), 2, "the relative image was discarded");
        assert_eq!(
            Images::default()
                .blocked_origins(&doc.sources)
                .into_iter()
                .collect::<Vec<_>>(),
            ["https://example.org"]
        );
    }

    #[test]
    fn wide_previews_keep_readme_paragraphs_readable() {
        let ctx = egui::Context::default();
        let source =
            "Opening a changed file loads the full source at both comparison endpoints. ".repeat(5);
        let mut preview = Preview {
            ready: Some(Markdown::parse(&source).into()),
            ..Preview::default()
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1800., 900.),
                )),
                ..Default::default()
            },
            |ui| preview.show(ui, Layout::Unified, None),
        );
        output.textures_delta.clear();
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Opening a changed") => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(
            text.galley.size().x < 950.,
            "paragraph spans the entire monitor"
        );
        assert!(
            text.galley.job.sections[0].format.font_id.size >= 16.,
            "body text shrank to the toolbar font"
        );
    }

    #[test]
    fn closing_during_a_write_ends_file_consent() {
        let mut state = State::sample();
        state.writing = true;
        state.viewer.get_mut().preview().images.once = true;
        state.handle(
            super::super::Event::Close,
            &egui::Context::default(),
            Path::new("."),
        );
        assert!(!state.viewer.get_mut().preview().images.once);
    }

    #[test]
    fn deleted_markdown_resolves_images_from_the_old_revision() {
        let mut parsed = crate::diff::parse_unified("@@ -1 +0,0 @@\n-![old](../image.png)\n");
        parsed.sources = Some(crate::diff::RevisionText {
            old: Some(crate::highlight::Blob::new(
                "docs/a.md",
                "![old](../image.png)".into(),
                crate::git::review::Retention::Session,
            )),
            new: None,
        });
        let center =
            SourceDocument::diff("docs/a.md".into(), parsed, super::super::DiffOrigin::GitHub);
        let doc = parse(
            &center,
            Project::GitHub("org/project".into()),
            "abc123".into(),
            "def456".into(),
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            doc.sources,
            [
                Source::parse("https://raw.githubusercontent.com/org/project/abc123/image.png")
                    .unwrap()
            ]
        );
    }

    #[test]
    fn relative_images_stay_at_the_reviewed_revision() {
        let repo = Repository::new(
            Project::GitHub("a/b".into()),
            Some("deadbeef".into()),
            "docs/v 1/guide.md",
        )
        .unwrap();
        for (target, expected) in [
            ("./p%20x.png", "docs/v%201/p%20x.png"),
            ("../chart.png?raw=true#label", "docs/chart.png?raw=true"),
            ("/icons/x.png", "icons/x.png"),
            ("../../../outside.png", "outside.png"),
        ] {
            assert_eq!(
                repo.resolve(target).unwrap(),
                Source::parse(&format!(
                    "https://raw.githubusercontent.com/a/b/deadbeef/{expected}"
                ))
                .unwrap()
            );
        }
        for url in [
            "//elsewhere.test/x",
            "file:///etc/passwd",
            "data:text/plain,a",
            "https://evil.test/x",
            "\\\\evil.test",
            " #anchor",
        ] {
            assert_eq!(repo.resolve(url), None);
        }
    }

    #[test]
    fn removing_defaults_does_not_restore_them_on_restart() {
        let old = crate::settings::parse_settings("{}").unwrap();
        let mut images = Images::default();
        let doc = Markdown::parse(
            "![a](https://raw.githubusercontent.com/x) ![b](https://raw.githubusercontent.com.evil.test/x)",
        );
        images.set_rules(&old.markdown_resources);
        assert_eq!(
            images
                .blocked_origins(&doc.sources)
                .into_iter()
                .collect::<Vec<_>>(),
            ["https://raw.githubusercontent.com.evil.test"]
        );
        let empty = crate::settings::parse_settings(r#"{"markdown_resources":[]}"#).unwrap();
        images.set_rules(&empty.markdown_resources);
        assert_eq!(images.blocked_origins(&doc.sources).len(), 2);
    }
}
