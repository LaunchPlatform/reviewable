//! Standalone controls otherwise embedded in larger views.
use super::{Story, StoryState};
use crate::ui::{
    branch_picker, file_icons,
    inline_annotations::{self, thread},
};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Git",
            group: "Branch picker",
            tags: &["git", "search", "keyboard"],
            name: "Switch branches",
            make: || {
                Box::new(Branches {
                    selected: "main".into(),
                    names: [
                        "main",
                        "feature/search",
                        "feature/search-history",
                        "fix/sidebar",
                        "release/next",
                    ]
                    .map(String::from)
                    .to_vec(),
                })
            },
        },
        Story {
            folder: "Components/Review",
            group: "Comment composer",
            tags: &["comments", "review"],
            name: "Immediate comment or pending GitHub review",
            make: || Box::new(Composer::default()),
        },
        Story {
            folder: "Components/Review",
            group: "Comment composer",
            tags: &["comments", "layout"],
            name: "Direct reply at narrow width",
            make: || {
                Box::new(Composer {
                    posting: inline_annotations::Posting::ImmediateOnly,
                    width: Some(260.),
                    draft: "Looks good to me.".into(),
                    ..Default::default()
                })
            },
        },
        Story {
            folder: "Components/Review",
            group: "Review thread",
            tags: &["review", "comments", "hover"],
            name: "Resolve and collapse replies",
            make: || {
                Box::new(Thread(thread::Controls {
                    collapsed: false,
                    resolved: false,
                    action: thread::Action::Available,
                    indent_replies: true,
                }))
            },
        },
        Story {
            folder: "Components/Files",
            group: "File icons",
            tags: &["files", "theme"],
            name: "Folders, languages and fallback",
            make: || Box::new(Icons),
        },
        Story {
            folder: "Components/Review",
            group: "Code annotations",
            tags: &["ai", "layout"],
            name: "Inline question",
            make: || {
                Box::new(InlineQuestion(
                    "What happens if the file changes while the previous review is still running?"
                        .into(),
                ))
            },
        },
        EXPLAIN_SELECTION,
        Story {
            folder: "Components/Review",
            group: "Chat bubble",
            tags: &["chat", "layout"],
            name: "Wrapping a question",
            make: || {
                Box::new(Question {
                    text:
                        "How does the cache handle edits while a previous review is still running?"
                            .into(),
                    source: None,
                    visited: false,
                })
            },
        },
        Story {
            folder: "Components/Review",
            group: "Chat bubble",
            tags: &["chat", "layout", "annotations"],
            name: "Ask from code",
            make: || {
                Box::new(Question {
                    text: "Why is this key missing?\n```json\n{\n  \"name\": \"&str\"\n}\n```"
                        .into(),
                    source: Some("src/cache.rs:43:5–12"),
                    visited: false,
                })
            },
        },
    ]
}

struct Branches {
    selected: String,
    names: Vec<String>,
}

impl StoryState for Branches {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let props = branch_picker::BranchPickerProps {
            id_salt: "branch",
            branches: &self.names,
            remote_tips: &[],
            selected: &self.selected,
            checked_out: Some("main"),
            width: 300.,
            hint: "Search branches",
        };
        if let Some(branch) = branch_picker::show(ui, &props) {
            self.selected = branch;
        }
    }
}

#[derive(Default)]
struct Composer {
    draft: String,
    posting: inline_annotations::Posting,
    last: String,
    width: Option<f32>,
}

impl StoryState for Composer {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        ui.scope(|ui| {
            ui.set_width(width);
            let (_, action) = thread::composer(
                ui,
                &mut self.draft,
                thread::InputMode::New("Write a comment"),
                |ui, ready| thread::actions(ui, "Comment", ready, self.posting),
            );
            if let Some(action) = action {
                self.last = format!("{action:?} (simulated)");
                self.draft.clear();
            }
        });
    }
}

struct Icons;
impl StoryState for Icons {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use file_icons::EntryKind::{Directory, File};
        ui.label(file_icons::icon_label(
            ui,
            file_icons::file_icon("src", Directory),
            "src",
        ));
        for name in [
            "lib.rs",
            "script.py",
            "app.js",
            "types.ts",
            "page.tsx",
            "main.go",
            "Main.java",
            "test.c",
            "widget.cpp",
            "View.cs",
            "Main.kt",
            "app.rb",
            "App.swift",
            "unknown.xyz",
        ] {
            ui.label(file_icons::icon_label(
                ui,
                file_icons::file_icon(name, File),
                name,
            ));
        }
    }
}

const EXPLAIN_SELECTION: Story = Story {
    folder: "Components/Review",
    group: "Chat bubble",
    tags: &["chat", "ai", "navigation"],
    name: "Explain selection",
    make: || {
        Box::new(ExplainSelection {
            quote: crate::ui::ai::quotes::sample_selection(),
            visited: false,
        })
    },
};

struct ExplainSelection {
    quote: crate::ui::ai::quotes::Quote,
    visited: bool,
}

impl StoryState for ExplainSelection {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(ui.available_width().min(340.));
        if crate::ui::ai::quotes::explain_block(ui, "Explain this selection.", &self.quote) {
            self.visited = true;
        }
        if self.visited {
            ui.label("Source link clicked");
        }
    }
}

struct InlineQuestion(String);

impl StoryState for InlineQuestion {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.text_edit_multiline(&mut self.0);
        ui.set_max_width(ui.available_width().min(340.));
        crate::ui::ai::widgets::user_question(ui, &self.0);
        ui.weak("Hover over the question or press Tab to reveal Copy.");
    }
}

struct Question {
    text: String,
    source: Option<&'static str>,
    visited: bool,
}
impl StoryState for Question {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.text_edit_multiline(&mut self.text);
        if let Some(source) = self.source {
            let card = crate::ui::ai::widgets::ChatAnnotation {
                question: &self.text,
                source,
                collapsible: true,
            };
            self.visited |= card
                .show(ui, |ui, disclosure| {
                    crate::ui::ai::widgets::answer(ui, disclosure, |ui| {
                        crate::ui::ai::widgets::thinking(
                            ui,
                            "Checked the fields on the key.",
                            &[],
                            crate::ui::ai::RequestStatus::Complete,
                        );
                        ui.label("The key is stored under name.");
                    });
                })
                .inner
                .is_some();
        } else {
            crate::ui::ai::widgets::user_question(ui, &self.text);
        }
        if self.visited {
            ui.monospace("cache.rs:43    let cache_id = key.name;");
        }
    }
}

struct Thread(thread::Controls);

impl StoryState for Thread {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use thread::Part;
        ui.weak("Hover over the thread to collapse it or change its resolution.");
        let response = thread::show(ui, &mut self.0, |ui, part| match part {
            Part::Header => {
                thread::provider(ui, crate::ui::kit::AnnotationKind::Review, "Review by");
                thread::author(ui, "maya", None, None);
            }
            Part::Body { .. } => {
                ui.label("Can we reuse the cached tree here?");
            }
            Part::Replies => {
                ui.horizontal(|ui| thread::author(ui, "alex", None, None));
                ui.label("Yes, the key already includes the revision.");
            }
            Part::Details(_) => {}
        });
        if response.toggle {
            self.0.resolved = !self.0.resolved;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn narrow_composer_keeps_its_action_within_the_preview() {
        let story = super::stories()
            .into_iter()
            .find(|story| story.name == "Direct reply at narrow width")
            .unwrap();
        let mut state = (story.make)();
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::super::stage(ui, &story, state.as_mut());
        });
        out.textures_delta.clear();
        let text_rect = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .expect("composer text")
        };
        let draft = text_rect("Looks good to me.");
        let action = text_rect("Comment");
        assert!(
            action.right() - draft.left() <= 260.,
            "action outside the narrow composer: {action:?}"
        );
    }
}
