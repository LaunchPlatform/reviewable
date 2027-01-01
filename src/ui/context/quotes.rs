//! A quote owns the selected text. Only its human-readable citation goes to a model.
use super::{ComposerDraft, Context, Intent, Location, Range, State, ToolTab, ViewKind, with};
use crate::ui::kit;
use egui::{Id, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
pub(in crate::ui) enum Action {
    Explain,
    Add,
}

#[derive(Clone, Serialize, Deserialize)]
pub(in crate::ui) struct Quote {
    pub(super) text: String,
    pub(super) source: String,
    // Dependency source buffers exist only for the lifetime of the process.
    #[serde(skip_serializing_if = "session_only")]
    pub(super) target: Option<Box<Location>>,
    preview: Option<f32>,
}

#[expect(
    clippy::ref_option,
    reason = "Serde passes the full field by reference to skip_serializing_if."
)]
fn session_only(target: &Option<Box<Location>>) -> bool {
    target
        .as_ref()
        .is_some_and(|t| t.document.view.source.is_some())
}

pub(super) fn citation(location: &Location, columns: Option<crate::shell::Excerpt>) -> String {
    let view = &location.document.view;
    let mut label = if location.lines.is_some() {
        location.source_label(columns)
    } else if !view.path.is_empty() {
        view.path.clone()
    } else {
        crate::shell::history_label(view)
    };
    if let Some(side) = location.lines.as_ref().and_then(|r| r.source_side) {
        label.push_str(if side.is_before() {
            " (before)"
        } else {
            " (after)"
        });
    }
    if let Some(pull) = &view.pull {
        if let Some(crate::shell::InternalPage::PullRequest(number)) = view.kind.workspace()
            && !view.path.is_empty()
        {
            label = format!("PR #{number} · {label}");
        }
        label = format!("{} · {label}", pull.repository);
    }
    label
}

impl Quote {
    fn new(text: String, target: Option<Location>, preview: Option<f32>) -> Self {
        let mut source = target
            .as_ref()
            .map_or_else(|| "Selected text".into(), |loc| citation(loc, None));
        if preview.is_some() {
            source.push_str(" · Markdown preview");
        }
        Self {
            text,
            source,
            target: target.map(Box::new),
            preview,
        }
    }
}

pub(in crate::ui) fn actions(ui: &mut Ui) -> Option<Action> {
    let result = if ui
        .add(kit::button(kit::AnnotationKind::Ai.marker(ui, "Explain")))
        .accessible_name("Explain")
        .clicked()
    {
        Action::Explain
    } else if kit::menu_button(ui, "chat-text", "Add to chat").clicked() {
        Action::Add
    } else {
        return None;
    };
    ui.close();
    Some(result)
}

// Markdown can be painted inside an answer while the context state is locked.
// Deliver menu actions after all columns finish painting.
#[derive(Clone, Copy, Default)]
pub(in crate::ui) enum Origin {
    Page,
    Sidebar,
    ContextPanel,
    #[default]
    Interface,
}

pub(in crate::ui) fn page_bounds(ui: &Ui, mut rect: egui::Rect, right: Option<f32>) {
    if let Some(end) = right {
        rect.set_right(end);
    }
    ui.data_mut(|d| d.insert_temp(Id::unique("quote-page"), rect));
}

impl Origin {
    pub(in crate::ui) fn at(ctx: &Context, response: &egui::Response) -> Self {
        use super::dock::Tool;
        if [Tool::Context.viewport(), Tool::Ai.viewport()].contains(&ctx.viewport_id()) {
            return Self::ContextPanel;
        }
        let pos = response.interact_rect.center();
        match ctx.data(|d| d.get_temp::<egui::Rect>(Id::unique("quote-page"))) {
            Some(r) if r.contains(pos) => Self::Page,
            Some(r) if pos.x < r.left() => Self::Sidebar,
            Some(r) if pos.x > r.right() => Self::ContextPanel,
            _ => Self::Interface,
        }
    }
}

#[derive(Clone)]
struct Pending {
    text: String,
    action: Action,
    origin: Origin,
}

pub(in crate::ui) fn menu(ui: &mut Ui, text: &str, origin: Origin) {
    if !text.is_empty()
        && let Some(action) = actions(ui)
    {
        let pending = Pending {
            text: text.to_owned(),
            action,
            origin,
        };
        ui.data_mut(|d| d.insert_temp(Id::unique("quote-selection"), Some(pending)));
        ui.ctx().request_repaint();
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn discard(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Option<Pending>>(Id::unique("quote-selection")));
}

pub(in crate::ui) fn finish(ctx: &Context) {
    if let Some(pending) = ctx.data_mut(|d| {
        d.remove_temp::<Option<Pending>>(Id::unique("quote-selection"))
            .flatten()
    }) {
        with(ctx, |s| {
            let page = matches!(pending.origin, Origin::Page);
            let target = page
                .then(|| s.page.clone().or_else(|| s.document.clone()))
                .flatten()
                .map(|document| Location {
                    document,
                    lines: None,
                });
            let preview = page.then_some(s.preview_y).flatten();
            let mut quote = Quote::new(pending.text, target, preview);
            if quote.target.is_none() {
                quote.source = match pending.origin {
                    Origin::Sidebar => "Sidebar",
                    Origin::ContextPanel => "Context panel",
                    Origin::Page => "Reviewable page",
                    Origin::Interface => "Reviewable",
                }
                .into();
            }
            s.add_quote(ctx, quote, pending.action);
        });
    }
}

pub(in crate::ui) fn code(
    ctx: &Context,
    text: String,
    action: Action,
    lines: Option<(bool, u32, u32)>,
) {
    if text.is_empty() {
        return;
    }
    with(ctx, |s| {
        let target = s.document.clone().map(|document| Location {
            lines: lines.map(|(before, start, end)| Range {
                source_side: document.view.comparison_side(if before {
                    crate::diff::SourceSide::Before
                } else {
                    crate::diff::SourceSide::After
                }),
                start,
                end,
            }),
            document,
        });
        s.add_quote(ctx, Quote::new(text, target, None), action);
    });
}

impl State {
    fn add_quote(&mut self, ctx: &Context, quote: Quote, action: Action) {
        let model = self.chat_and_notes.model();
        match action {
            Action::Explain => self.send_with_excerpt(
                ctx,
                None,
                ComposerDraft {
                    text: "Explain this selection.".into(),
                    model,
                    quotes: vec![quote],
                },
                None,
                Intent::Explain(super::HoverContext { definition: None }),
            ),
            Action::Add => {
                let tool_tabs = &mut self.chat_and_notes.tool_tabs;
                let i = tool_tabs
                    .active_chat_index
                    .unwrap_or_else(|| tool_tabs.create());
                tool_tabs.select(ToolTab::Chat(i));
                let input = &mut tool_tabs.chats[i].input;
                input.model = model;
                input.quotes.push(quote);
                self.focus_chat = Some(i);
                self.open = true;
                self.dirty = true;
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn visit_quote(&mut self, quote: Quote) {
        if let Some(target) = quote.target {
            self.restore_preview = matches!(
                target.document.view.kind,
                ViewKind::File | ViewKind::Diff | ViewKind::PullDiff(_)
            )
            .then(|| (target.document.clone(), quote.preview));
            self.jump = Some(*target);
        }
    }
}

pub(in crate::ui) fn chat_open(ctx: &Context) -> bool {
    with(ctx, |s| {
        s.chat_and_notes.tool_tabs.active_chat_index.is_some()
    })
}

pub(in crate::ui) fn preview_position(ctx: &Context, y: f32) {
    with(ctx, |s| s.preview_y = Some(y));
}

#[derive(Debug, PartialEq)]
pub(in crate::ui) struct Restore {
    pub y: Option<f32>,
}

pub(in crate::ui) fn take_preview(ctx: &Context) -> Option<Restore> {
    with(ctx, |s| {
        let (doc, _) = s.restore_preview.as_ref()?;
        if !s.document.as_ref()?.matches(doc) {
            return None;
        }
        s.restore_preview.take().map(|(_, y)| Restore { y })
    })
}

/// The quoted text is a separate widget, never part of the editable buffer.
pub(in crate::ui) fn pills(ui: &mut Ui, quotes: &mut Vec<Quote>) -> bool {
    if quotes.is_empty() {
        return false;
    }
    let mut remove = None;
    egui::ScrollArea::vertical()
        .id_salt("quotes")
        .max_height(108.)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            for (i, q) in quotes.iter().enumerate() {
                ui.push_id(i, |ui| {
                    egui::Frame::new()
                        .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.27))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let width = (ui.available_width() - 28.).max(24.);
                                let sample: String = q.text.chars().take(80).collect();
                                ui.allocate_ui_with_layout(
                                    egui::vec2(width, 20.),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&q.source).small().strong(),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(sample.replace('\n', " ")).truncate(),
                                        );
                                    },
                                )
                                .response
                                .on_hover_text(&q.text);
                                if ui
                                    .add(egui::Button::new("×").frame(false))
                                    .accessible_name("Remove quote")
                                    .on_hover_text("Remove quote")
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                            });
                        });
                });
            }
        });
    if let Some(i) = remove {
        quotes.remove(i);
    }
    remove.is_some()
}

impl Quote {
    fn show(&self, ui: &mut Ui) -> bool {
        let clicked = if self.target.is_some() {
            ui.link(&self.source)
                .on_hover_text("Go to source")
                .clicked()
        } else {
            ui.weak(&self.source);
            false
        };
        ui.add(egui::Label::new(&self.text).wrap());
        clicked
    }
}

pub(in crate::ui) fn explain_block(ui: &mut Ui, question: &str, quote: &Quote) -> bool {
    use egui::{Align, Layout};
    let mut clicked = false;
    ui.with_layout(Layout::top_down(Align::Max), |ui| {
        super::widgets::question_frame(ui).show(ui, |ui| {
            let width = ui.available_width().min(480.);
            ui.allocate_ui_with_layout(egui::vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 5.;
                ui.label(kit::AnnotationKind::Ai.marker(ui, question))
                    .accessible_name(question);
                clicked = quote.show(ui);
            });
        });
    });
    clicked
}

pub(super) fn sent(ui: &mut Ui, turn: &super::ChatTurn) -> Option<Quote> {
    if turn.hover.is_some()
        && let [quote] = turn.quotes.as_slice()
    {
        return explain_block(ui, &turn.question, quote).then(|| quote.clone());
    }

    let mut jump = None;
    for quote in &turn.quotes {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            if quote.show(ui) {
                jump = Some(quote.clone());
            }
        });
    }
    super::widgets::bubble(ui, &turn.question);
    jump
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn sample_selection() -> Quote {
    let view = crate::ui::pulls::State::sample()
        .snapshot()
        .expect("sample pull request");
    let document = super::Document {
        repo: view
            .pull
            .as_ref()
            .expect("sample repository")
            .repository
            .clone(),
        view,
        blob: None,
        before_path: None,
        before_oid: None,
    };
    Quote::new(
        "Choose Call path to here → File map.".into(),
        Some(Location {
            document,
            lines: None,
        }),
        None,
    )
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn samples() -> Vec<Quote> {
    [
        (
            "example/review · PR #42",
            "Keep the previous entry until the new one is ready.",
        ),
        (
            "README.md · Markdown preview",
            "A cache hit returns immediately.",
        ),
    ]
    .into_iter()
    .map(|(source, text)| Quote {
        source: source.into(),
        text: text.into(),
        target: None,
        preview: None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "storybook")]
    #[test]
    fn another_story_cannot_submit_the_preview_selection() {
        use eframe::App as _;
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = crate::ui::stories::Browser::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut paint = |group, name| {
            browser.select_story(Some(group), Some(name)).unwrap();
            ctx.run_ui(egui::RawInput::default(), |ui| browser.ui(ui, &mut frame))
                .drop_without_applying_deltas();
        };
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("quote-selection"),
                Some(Pending {
                    text: "Check the release build".into(),
                    action: Action::Add,
                    origin: Origin::Page,
                }),
            );
        });
        paint("Markdown", "File preview with blocked images");
        paint("Foundations", "Copy selected text");
        assert!(!chat_open(&ctx));
    }

    #[test]
    fn quote_returns_to_settings_without_an_open_repository() {
        use crate::shell::InternalPage;
        let ctx = Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        app.tabs.active_mut().view = InternalPage::Settings.snapshot();
        app.prepare_context(&ctx);
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("quote-selection"),
                Some(Pending {
                    text: "Theme".into(),
                    action: Action::Add,
                    origin: Origin::Page,
                }),
            )
        });
        finish(&ctx);
        app.tabs.active_mut().view = InternalPage::ShellCommand.snapshot();
        app.prepare_context(&ctx);
        with(&ctx, |s| {
            let q = s.chat_and_notes.tool_tabs.chats[0].input.quotes[0].clone();
            assert_eq!(q.source, "User Settings");
            s.visit_quote(q);
        });
        app.finish_context(&ctx);
        assert_eq!(app.internal_page(), Some(InternalPage::Settings));
    }

    #[test]
    fn dependency_quote_keeps_its_label_but_only_links_in_the_original_session() {
        let ctx = Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        let mut view = crate::shell::InternalPage::RustSource(9).snapshot();
        view.source = Some(std::sync::Arc::new(crate::analysis::hover::Source {
            label: "cache/lib.rs".into(),
            lines: vec!["fn get() {}".into()],
            syntax: None,
        }));
        view.name = "get".into();
        view.line = 1;
        app.tabs.active_mut().view = view;
        app.prepare_context(&ctx);
        with(&ctx, |s| {
            let target = Location {
                document: s.page.clone().unwrap(),
                lines: None,
            };
            let quote = Quote::new("get".into(), Some(target), None);
            let saved: Quote =
                serde_json::from_str(&serde_json::to_string(&quote).unwrap()).unwrap();
            assert!(saved.source.contains("cache/lib.rs"));
            assert!(saved.target.is_none());
            s.visit_quote(quote);
            assert!(s.jump.as_ref().unwrap().document.view.source.is_some());
        });
    }

    #[test]
    fn pr_overview_quote_can_reopen_the_pr_after_leaving_it() {
        let ctx = Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        app.pulls = crate::ui::pulls::State::sample();
        let overview = app.pulls.snapshot().unwrap();
        app.tabs.active_mut().view = overview.clone();
        app.prepare_context(&ctx);
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("quote-selection"),
                Some(Pending {
                    text: "Move between changes".into(),
                    action: Action::Add,
                    origin: Origin::Page,
                }),
            )
        });
        finish(&ctx);
        app.tabs.active_mut().view = crate::shell::InternalPage::Settings.snapshot();
        app.prepare_context(&ctx);
        with(&ctx, |s| {
            let q = s.chat_and_notes.tool_tabs.chats[0].input.quotes[0].clone();
            assert!(
                q.source.contains("acme/reviewable") && q.source.contains("#248"),
                "{}",
                q.source
            );
            s.visit_quote(q);
        });
        app.finish_context(&ctx);
        assert_eq!(app.tabs.active().view.address, overview.address);
    }

    #[test]
    fn markdown_quote_restores_only_the_matching_preview() {
        let ctx = Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "README.md",
            "## Cache",
        ));
        app.prepare_context(&ctx);
        preview_position(&ctx, 144.);
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("quote-selection"),
                Some(Pending {
                    text: "Cache".into(),
                    action: Action::Explain,
                    origin: Origin::Page,
                }),
            )
        });
        finish(&ctx);
        with(&ctx, |s| {
            let q = s.chat_and_notes.tool_tabs.chats[0].turns[0].quotes[0].clone();
            assert_eq!(q.source, "README.md · Markdown preview");
            s.visit_quote(q);
            s.document.as_mut().unwrap().view.path = "other.md".into();
        });
        assert_eq!(take_preview(&ctx), None);
        app.prepare_context(&ctx);
        assert_eq!(take_preview(&ctx), Some(Restore { y: Some(144.) }));
        assert_eq!(take_preview(&ctx), None);
    }
}
