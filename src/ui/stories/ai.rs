use super::{Story, StoryState};
use crate::ui::ai::models::{ModelRegistry, Removal, Settings};
use crate::ui::ai::reviews::Sample;

#[derive(Default)]
pub(super) struct Example(Settings, ModelRegistry);
impl StoryState for Example {
    fn ui(&mut self, ui: &mut egui::Ui) {
        Settings::example(ui, &mut self.1, &mut self.0);
    }
}
use crate::ui::ai::console::Console;
struct ConsoleExample {
    console: Console,
    open: bool,
}
impl StoryState for ConsoleExample {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if ui.button("Toggle AI request console").clicked() {
            self.open = !self.open;
        }
        self.console.example(ui, &mut self.open);
    }
}
#[derive(Default)]
struct Continuation {
    continued: bool,
}
impl StoryState for Continuation {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.strong("Partial AI review · parts 1–8");
        if crate::ui::ai::continue_ai_review(ui) {
            self.continued = true;
        }
        if self.continued {
            ui.label("Simulated AI review resumed at part 9.");
        }
    }
}
#[derive(Default)]
struct RemovalExample {
    result: &'static str,
}

impl StoryState for RemovalExample {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Local");
            if Removal::Model(1, "Local").confirm(ui) {
                self.result = "Model removal confirmed";
            }
        });
        ui.horizontal(|ui| {
            ui.strong("Codex CLI");
            if Removal::Provider("Codex CLI").confirm(ui) {
                self.result = "Provider removal confirmed";
            }
        });
        ui.label(self.result);
    }
}

struct ToolPermissions {
    access: reviewable_ai::provider::Access,
    width: f32,
}

impl ToolPermissions {
    fn new(width: f32) -> Self {
        Self {
            access: crate::ui::ai::models::new_access(),
            width,
        }
    }
}

impl StoryState for ToolPermissions {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(ui.available_width().min(self.width));
        crate::ui::ai::models::permissions(ui, &mut self.access);
    }
}

pub(super) fn stories() -> Vec<Story> {
    let mut stories = vec![
        Story {
            folder: "Integrations/Review",
            tags: &["ai", "review", "approval"],
            group: "Tool dock",
            name: "Linked review proposal",
            make: || Box::new(LinkedProposal::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "review", "approval"],
            group: "Review proposal",
            name: "New comment",
            make: || Box::new(ReviewProposal(None, Sample::default())),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "review", "approval"],
            group: "Review proposal",
            name: "Reply",
            make: || Box::new(ReviewProposal(Some(317), Sample::default())),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "markdown", "chat"],
            group: "Code annotations",
            name: "Long path in chat",
            make: || Box::new(ChatPath::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "chat", "queue"],
            group: "Code annotations",
            name: "Queued questions in an AI annotation",
            make: || Box::new(super::annotations::tool_dock::AiAnnotationQueue::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "markdown"],
            group: "Code annotations",
            name: "Quoted handoff",
            make: || Box::new(Handoff::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "markdown"],
            group: "Code annotations",
            name: "GitHub citations",
            make: || Box::new(Citations::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "markdown"],
            group: "Code annotations",
            name: "Streaming table",
            make: || Box::new(Streaming::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "permissions"],
            group: "Code annotations",
            name: "Web approval",
            make: || Box::new(Lookup::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "models", "remove"],
            group: "Model removal",
            name: "Confirmation",
            make: || Box::new(RemovalExample::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "access"],
            group: "Settings",
            name: "Tool permissions",
            make: || Box::new(ToolPermissions::new(680.)),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "access", "narrow"],
            group: "Settings",
            name: "Tool permissions narrow",
            make: || Box::new(ToolPermissions::new(310.)),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "diff"],
            group: "Code annotations",
            name: "Continue AI review",
            make: || Box::new(Continuation::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "chat"],
            group: "Quote pills",
            name: "Multiple sources",
            make: || {
                Box::new(QuoteExample {
                    quotes: crate::ui::ai::quotes::samples(),
                    draft: String::new(),
                })
            },
        },
    ];
    stories.extend(request_and_model_stories());
    stories
}

fn request_and_model_stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "diagnostics", "clipboard", "export"],
            group: "Settings",
            name: "AI request console",
            make: || {
                Box::new(ConsoleExample {
                    console: Console::default(),
                    open: true,
                })
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &[
                "configuration",
                "ai",
                "default model",
                "providers",
                "sign-in",
                "path",
                "cli approval",
                "custom path",
            ],
            group: "Settings",
            name: "AI models",
            make: || Box::new(Example::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai", "providers"],
            group: "Settings",
            name: "Add model",
            make: || {
                Box::new(Example(
                    Settings::chooser_example(),
                    ModelRegistry::default(),
                ))
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "codex", "windows", "custom path", "no checkout"],
            group: "Settings",
            name: "CLI setup without a repository",
            make: || {
                Box::new(Example(
                    Settings::cli_setup_example(),
                    ModelRegistry::default(),
                ))
            },
        },
        #[cfg(feature = "bedrock")]
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "Bedrock review tools",
            make: || {
                Box::new(Example(
                    Settings::bedrock_example(),
                    ModelRegistry::default(),
                ))
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai", "scrolling"],
            group: "Settings",
            name: "Saved CLI models",
            make: || {
                Box::new(Example(
                    Settings::saved_cli_example(),
                    ModelRegistry::default(),
                ))
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "Remembered Codex models",
            make: || {
                Box::new(Example(
                    Settings::remembered_cli_example(),
                    ModelRegistry::default(),
                ))
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "CLI models",
            make: || Box::new(Example(Settings::cli_example(0), ModelRegistry::default())),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "Grok models",
            make: || Box::new(Example(Settings::cli_example(1), ModelRegistry::default())),
        },
    ]
}

struct QuoteExample {
    quotes: Vec<crate::ui::ai::quotes::Quote>,
    draft: String,
}

impl StoryState for QuoteExample {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::{ai::quotes, inline_annotations::thread};
        ui.set_max_width(440.);
        if ui.button("Restore quotes").clicked() {
            self.quotes = quotes::samples();
        }
        ui.add_space(12.);
        thread::composer_with_header(
            ui,
            &mut self.draft,
            thread::InputMode::Ai("Ask about these quotes…"),
            |ui| {
                quotes::pills(ui, &mut self.quotes);
            },
            |ui, _| {
                ui.weak("Offline preview");
            },
        );
    }
}

#[derive(Default)]
struct Lookup {
    call: std::sync::OnceLock<crate::ui::ai::ToolCall>,
}

impl StoryState for Lookup {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::ai::{Approval, RequestStatus, ToolCall, widgets};
        use std::sync::OnceLock;
        ui.set_max_width(360.);
        ui.weak("Offline example · No network request");
        let call = self.call.get_or_init(|| ToolCall {
            review: OnceLock::new(),
            name: "fetch_url",
            status: OnceLock::new(),
            approval: OnceLock::from(Approval {
                detail:
                    "Visit this URL and share the response with the model?\nhttps://docs.rs/egui/"
                        .into(),
                decision: OnceLock::new(),
            }),
        });
        if let Some(allowed) = call.approval.get().and_then(|a| a.decision.get()) {
            ui.label(if *allowed { "Allowed once" } else { "Denied" });
            if ui.button("Try again").clicked() {
                self.call.take();
            }
        } else {
            widgets::thinking(
                ui,
                "",
                std::slice::from_ref(&self.call),
                RequestStatus::Pending,
            );
        }
    }
}

type Blocks = Vec<std::sync::Arc<crate::shell::markdown::Markdown>>;
#[derive(Default)]
struct Streaming {
    job: Option<crate::ui::worker::Worker<Blocks>>,
    blocks: Blocks,
    step: usize,
}
impl StoryState for Streaming {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::worker::Worker;
        if let Some(Ok(result)) = Worker::poll(&mut self.job) {
            self.blocks = result;
        }
        if self.job.is_none() && self.blocks.is_empty() {
            self.job = Worker::start("markdown-story", ui.ctx().clone(), |cancel| {
                let mut preview = crate::ui::ai::live::stream::Preview::default();
                let chunks = [
                    "**Background work**\n\n| Task | State |\n|---|---|\n| Fetch |",
                    " Ready |\n| Index | Running |\n\nMore",
                ];
                chunks
                    .into_iter()
                    .filter_map(|chunk| preview.push(chunk, cancel))
                    .collect()
            })
            .ok();
        }
        ui.set_max_width(480.);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.step, 0, "Receiving table");
            ui.selectable_value(&mut self.step, 1, "Table complete");
        });
        ui.separator();
        if let Some(blocks) = self.blocks.get(self.step) {
            let _ = blocks.show_answer(ui, None);
        }
        crate::ui::ai::widgets::pending_reply(ui);
    }
}

type ExampleReply = (String, std::sync::Arc<crate::shell::markdown::Markdown>);
#[derive(Default)]
struct Citations {
    destination: Option<String>,
    job: Option<crate::ui::worker::Worker<ExampleReply>>,
    answer: Option<ExampleReply>,
}
impl StoryState for Citations {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::worker::Worker;
        if let Some(Ok(reply)) = Worker::poll(&mut self.job) {
            self.answer = Some(reply);
        }
        ui.set_max_width(480.);
        ui.weak("Click a citation to preview its destination. Right-click for GitHub.");
        if let Some((text, body)) = &self.answer {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let _ = body.show_answer(ui, None);
                crate::ui::ai::widgets::inline_copy(ui, text, Some(body));
            });
            preview_destination(ui, &mut self.destination);
        } else if self.job.is_none() {
            self.job = Worker::start("citation-story", ui.ctx().clone(), |cancel| {
                crate::ui::ai::live::links::example(cancel)
            })
            .ok();
        }
    }
}

#[derive(Default)]
struct Handoff {
    job: Option<crate::ui::worker::Worker<ExampleReply>>,
    answer: Option<ExampleReply>,
}

impl StoryState for Handoff {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::worker::Worker;
        if let Some(Ok(reply)) = Worker::poll(&mut self.job) {
            self.answer = Some(reply);
        }
        if let Some((text, body)) = &self.answer {
            ui.set_max_width(ui.available_width().min(620.));
            ui.spacing_mut().item_spacing.y = 8.;
            let _ = body.show_answer(ui, None);
            crate::ui::ai::widgets::inline_copy(ui, text, Some(body));
        } else if self.job.is_none() {
            self.job = Worker::start("handoff-story", ui.ctx().clone(), |cancel| {
                let text = "### Handoff prompt

> Review [PR #42](https://github.com/example/project/pull/42), particularly `src/cache.rs`.
>
> **Find a simpler way to refresh the cache.**
>
> The current implementation calls `refresh()` after every update. Check the following.
>
> - Which updates actually change the cached data?
> - Can we skip duplicate work when updates arrive together?
> - What happens if a refresh is already running?
>
> **Preserve existing behavior.** Include a regression test.

> Separate note for the reviewer.";
                (
                    text.to_owned(),
                    std::sync::Arc::new(crate::shell::markdown::Markdown::ai_reply(
                        text,
                        cancel,
                        |_| None,
                    )),
                )
            })
            .ok();
        }
    }
}

fn preview_destination(ui: &mut egui::Ui, destination: &mut Option<String>) {
    if let Some((url, _)) = crate::ui::ai::take_github(ui.ctx()) {
        *destination = Some(url);
    }
    if let Some(url) = destination.as_deref() {
        ui.label("Reviewable destination");
        ui.monospace(url);
    }
}

#[derive(Default)]
struct ChatPath {
    destination: Option<String>,
    job: Option<crate::ui::worker::Worker<crate::shell::markdown::Markdown>>,
    answer: Option<crate::shell::markdown::Markdown>,
}

impl StoryState for ChatPath {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::{ai::widgets, worker::Worker};
        if let Some(Ok(reply)) = Worker::poll(&mut self.job) {
            self.answer = Some(reply);
        }
        if let Some(body) = &self.answer {
            widgets::style(ui);
            ui.set_max_width(ui.available_width().min(348.));
            widgets::ChatAnnotation {
                question: "?",
                source: "reviewable-ai/src/installation.rs:44–48",
                collapsible: false,
            }
            .show(ui, |ui, _| {
                let mut rows = widgets::Rows::default();
                let _ = body.show_answer(ui, Some((&mut rows, widgets::Reflow::Measure)));
            });
            preview_destination(ui, &mut self.destination);
        } else if self.job.is_none() {
            self.job = Worker::start("chat-path-story", ui.ctx().clone(), |cancel| {
                crate::shell::markdown::Markdown::ai_reply(
                    r"In [PR #385](https://github.com/LaunchPlatform/reviewable/pull/385), `fallback_dirs()` builds a list of extra places to look for command-line tools when `PATH` is incomplete. On Windows, it adds `%APPDATA%\npm` if the user’s data directory is available. On Unix, it adds standard executable directories instead. The `#[cfg(...)]` attributes select which code gets compiled. These paths are later searched for executables, including Codex, without running them (`reviewable-ai/src/installation.rs:44–50,67–105`).",
                    cancel,
                    |_| None,
                )
            }).ok();
        }
    }
}

struct ReviewProposal(Option<u64>, Sample);
impl StoryState for ReviewProposal {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(
            ui.available_width()
                .min(if self.0.is_some() { 320. } else { 520. }),
        );
        self.1.example(ui, self.0);
    }
}

#[derive(Default)]
struct LinkedProposal(Sample, Option<crate::shell::InlineDraft>);
impl StoryState for LinkedProposal {
    fn ui(&mut self, ui: &mut egui::Ui) {
        crate::ui::ai::reviews::linked_example(ui, &mut self.0, &mut self.1);
    }
}
