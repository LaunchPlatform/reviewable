//! A preview belongs to one loaded document. Dropping it cancels both workers.
use super::{
    Center, Markdown, State, Worker, github,
    images::{Images, MAX_IMAGES, Source},
};
use crate::ui::{Session, worker::Priority};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use url::Url;

struct Repository {
    slug: String,
    revision: String,
    document: Url,
}

impl Repository {
    fn new(slug: String, revision: String, path: &str) -> Option<Self> {
        if revision.is_empty() || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        // Resolve within a virtual repository root so .. and / never replace
        // owner, repository or revision. Git paths are literal, URLs are encoded.
        let mut document = Url::parse("https://repo.invalid/").ok()?;
        document.path_segments_mut().ok()?.extend(path.split('/'));
        Some(Self {
            slug,
            revision,
            document,
        })
    }

    fn resolve(&self, target: &str) -> Option<String> {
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
        Some(format!(
            "https://raw.githubusercontent.com/{}/{}{}",
            self.slug,
            self.revision,
            &joined[url::Position::BeforePath..]
        ))
    }
}

enum Project {
    Local(PathBuf),
    GitHub(String),
}

fn parse(
    center: &Center,
    project: Project,
    base: String,
    head: String,
    cancel: &AtomicBool,
) -> Option<Markdown> {
    let lines;
    let (path, text, revision) = match center {
        Center::Diff { path, parsed, .. } => {
            let sides = parsed.sources.as_ref()?;
            if let Some(blob) = &sides.new {
                (path, blob.text.as_str(), head)
            } else {
                (path, sides.old.as_ref()?.text.as_str(), base)
            }
        }
        Center::File {
            path,
            lines: source,
            ..
        } => {
            lines = source.join("\n");
            (path, lines.as_str(), head)
        }
        Center::None => return None,
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let slug = match project {
        Project::Local(root) => github::repository(&root),
        Project::GitHub(repo) => Some(repo),
    };
    let repo = slug.and_then(|s| Repository::new(s, revision, path));
    let document = Markdown::resolve_images(
        text,
        cancel,
        &mut crate::shell::markdown::DiagramBudget::default(),
        |url| Source::parse(url).or_else(|| Source::parse(&repo.as_ref()?.resolve(url)?)),
    );
    document.fits_preview().then_some(document)
}

pub(in crate::ui) enum Action {
    Trust(String),
    Settings,
}

#[derive(Default)]
pub(in crate::ui) struct Preview {
    id: Option<u64>,
    started: Option<Instant>,
    pending: Option<Worker<Option<Markdown>>>,
    ready: Option<Markdown>,
    images: Images,
    action: Option<Action>,
}

impl Preview {
    pub(in crate::ui) fn supported(center: &Center) -> bool {
        let path = match center {
            Center::File {
                path,
                truncated: false,
                ..
            } => path,
            Center::Diff { path, parsed, .. } if !parsed.binary && parsed.sources.is_some() => path,
            _ => return false,
        };
        Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                ["md", "markdown", "mdown", "mkd", "mkdn"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            })
    }

    pub(in crate::ui) fn active(&self, center: &Center) -> bool {
        self.id == Some(center.id())
    }

    pub(in crate::ui) fn toggle(&mut self, center: &Center) {
        *self = Self {
            id: (!self.active(center)).then(|| center.id()),
            ..Self::default()
        };
    }

    pub(in crate::ui) fn local(
        &mut self,
        ctx: &egui::Context,
        session: Option<&Session>,
        rules: &[String],
    ) -> Option<Action> {
        let Some(s) = session.filter(|s| self.active(&s.center)) else {
            if self.id.is_some() {
                *self = Self::default();
            }
            return None;
        };
        self.poll(ctx, &s.center, rules, || {
            (
                Project::Local(s.root.clone()),
                s.before_oid().unwrap_or_default().into(),
                s.review_oid.clone(),
            )
        })
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
        center: &Center,
        rules: &[String],
        location: impl FnOnce() -> (Project, String, String),
    ) -> Option<Action> {
        if self.started.is_none() {
            self.started = Some(Instant::now());
            let (project, base, head) = location();
            let input = center.clone();
            self.pending = Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                parse(&input, project, base, head, cancel)
            })
            .ok();
            ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
        }
        if let Some(result) = Worker::poll(&mut self.pending) {
            self.ready = result.ok().flatten();
        }
        if let Some(doc) = &self.ready {
            self.images.set_rules(rules);
            self.images.poll(ctx, doc.sources.iter());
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
        rules: &[String],
    ) -> Option<Action> {
        let mut viewer = self.viewer.borrow_mut();
        if self.visit.tab != Some(tab) || self.number() != Some(number) {
            *viewer.preview() = Preview::default();
            return None;
        }
        let preview = viewer.preview();
        let Some(center) = self.review_document().filter(|c| preview.active(c)) else {
            if preview.id.is_some() {
                *preview = Preview::default();
            }
            return None;
        };
        preview.poll(ctx, center, rules, || {
            let repo = Project::GitHub(self.repo.clone());
            if self.browser.target.is_some() {
                let oid = self.reviewed_oid().unwrap_or_default().to_owned();
                (repo, oid.clone(), oid)
            } else {
                let revisions = &self.changes().expect("active patch").revisions;
                (repo, revisions.base.clone(), revisions.head.clone())
            }
        })
    }
}

impl Preview {
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn sample(&mut self, ctx: &egui::Context, source: &'static str) {
        if self.ready.is_none() && self.pending.is_none() {
            self.pending = Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                Some(Markdown::parse_cancelable(
                    source,
                    cancel,
                    &mut crate::shell::markdown::DiagramBudget::default(),
                ))
            })
            .ok();
        }
        if let Some(Ok(doc)) = Worker::poll(&mut self.pending) {
            self.ready = doc;
        }
        if let Some(Action::Trust(origin)) = self.action.take() {
            self.images.set_rules(&[origin]);
        }
    }

    pub(in crate::ui) fn show(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &self.ready else {
            if self
                .started
                .is_some_and(|t| t.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY)
            {
                if self.pending.is_some() {
                    ui.spinner();
                } else {
                    ui.weak("Preview unavailable. Switch to source to read this file.");
                }
            }
            return;
        };
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("markdown", self.id))
            .show(ui, |ui| {
                let size = egui::TextStyle::Body.resolve(ui.style()).size.max(16.);
                let width = (ui.available_width() - 32.).clamp(0., size * 46.);
                let gutter = (ui.available_width() - width) * 0.5;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    ui.add_space(gutter);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.add_space(18.);
                        ui.spacing_mut().item_spacing = egui::vec2(8., 12.);
                        let blocked = self.images.blocked_origins(&doc.sources);
                        if !blocked.is_empty() {
                            warning(ui, &blocked, &mut self.images, &mut self.action);
                        }
                        if doc.sources.len() > MAX_IMAGES {
                            ui.weak("Only the first 12 HTTPS images are eligible to load.");
                        }
                        doc.show_preview(ui, &self.images, size);
                        ui.add_space(24.);
                    });
                });
            });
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
                if ui.button("Add to allowlist").clicked() {
                    *action = Some(Action::Trust(origin.clone()));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Allow once")
                .on_hover_text("Load all listed sites for this preview only")
                .clicked() {
                images.once = true;
            }
            if ui.button("Open settings").clicked() {
                *action = Some(Action::Settings);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_previews_keep_readme_paragraphs_readable() {
        let ctx = egui::Context::default();
        let source =
            "Opening a changed file loads the full source at the reviewed revisions. ".repeat(5);
        let mut preview = Preview {
            ready: Some(Markdown::parse(&source)),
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
            |ui| preview.show(ui),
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
        let center = Center::diff("docs/a.md".into(), parsed, super::super::DiffOrigin::GitHub);
        let doc = parse(
            &center,
            Project::GitHub("org/project".into()),
            "abc123".into(),
            "def456".into(),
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
        let repo = Repository::new("a/b".into(), "deadbeef".into(), "docs/v 1/guide.md").unwrap();
        for (target, expected) in [
            ("./p%20x.png", "docs/v%201/p%20x.png"),
            ("../chart.png?raw=true#label", "docs/chart.png?raw=true"),
            ("/icons/x.png", "icons/x.png"),
            ("../../../outside.png", "outside.png"),
        ] {
            assert_eq!(
                repo.resolve(target).unwrap(),
                format!("https://raw.githubusercontent.com/a/b/deadbeef/{expected}")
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
