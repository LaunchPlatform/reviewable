//! File preview controls without network requests.
use super::{Story, StoryState};
use crate::ui::{
    DiffMode,
    ai::widgets,
    pulls::file_preview::{Preview, Version},
};

fn linked_diff(
    path: &'static str,
    before: &'static str,
    source: &'static str,
) -> Box<dyn StoryState> {
    let mut fixture = Fixture {
        active: true,
        path,
        before: Some(before),
        source,
        ..Fixture::default()
    };
    fixture.preview.linked = true;
    Box::new(fixture)
}

fn long_document() -> Box<dyn StoryState> {
    static ARTICLE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        use std::fmt::Write as _;
        let mut text = String::from("# Release notes\n\n");
        for i in 1..=128 {
            writeln!(text, "**Change {i}.** Select part of this sentence and narrow the window. Check the line breaks, scroll to another paragraph and widen the window again.\n").expect("write to String");
        }
        text
    });
    Box::new(Fixture {
        active: true,
        source: &ARTICLE,
        ..Fixture::default()
    })
}

fn diagram_story() -> Story {
    Story {
        folder: "Integrations/Files",
        tags: &["markdown", "preview", "diff", "mermaid"],
        group: "Markdown",
        name: "Diagram under the version switch",
        make: || {
            Box::new(Fixture {
                active: true,
                before: Some("```mermaid\nflowchart LR\nBuild --> Deploy\n```"),
                source: "```mermaid\nflowchart LR\nBuild --> Test --> Deploy\n```",
                ..Fixture::default()
            })
        },
    }
}

fn terminology_story() -> Story {
    Story {
        folder: "Integrations/Files",
        tags: &["markdown", "preview", "diff", "table"],
        group: "Markdown",
        name: "Link destinations and glossary edits",
        make: || {
            linked_diff(
                "docs/ask-ai.md",
                r"1. **Save connections separately from models.** Store versioned user settings
   outside every checkout with an ordered writer and atomic replacement like
   [chat_store.rs](../src/ui/context/chat_store.rs). A connection has an opaque ID,
   revision, label, protocol, canonical API root or AWS profile/region, and auth mode.

## Glossary

| Term | Meaning |
| --- | --- |
| **Model provider** | Integration that makes models available. A **direct API provider** uses a configured endpoint or Bedrock. A **CLI provider** uses an approved executable. |",
                r"1. **Save connections separately from models.** Store versioned user settings
   outside every checkout with an ordered writer and atomic replacement like
   [chat_store.rs](../src/ui/ai/chat_store.rs). A connection has an opaque ID,
   revision, label, protocol, canonical API root or AWS profile/region, and auth mode.

## Glossary

| Term | Meaning |
| --- | --- |
| **Model provider** | An integration that makes AI models available (`ModelProvider`). An **API provider** uses a configured endpoint or Bedrock. A **CLI provider** uses an approved executable. |",
            )
        },
    }
}

fn link_hover_story() -> Story {
    Story {
        folder: "Integrations/Files",
        tags: &["markdown", "preview", "diff"],
        group: "Markdown",
        name: "Changed link on hover",
        make: || {
            linked_diff(
                "README.md",
                "Read the [provider guide](https://example.org/docs/vendors) today.\n\n| File | Source |\n| --- | --- |\n| Chat | [store](ui/context/store.rs) |",
                "Read the [provider guide](https://example.org/docs/providers) tomorrow.\n\n| File | Source |\n| --- | --- |\n| Chat | [store](ui/ai/store.rs) |",
            )
        },
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Files",
            tags: &["markdown", "preview"],
            group: "Markdown",
            name: "Preview version",
            make: || Box::new(Version::default()),
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "loading"],
            group: "Markdown",
            name: "Loading preview",
            make: || Box::new(Loading(std::time::Instant::now())),
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "layout"],
            group: "Markdown",
            name: "Resize a long document",
            make: long_document,
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "table"],
            group: "Markdown",
            name: "Review rendered changes",
            make: || Box::new(Fixture::review()),
        },
        diagram_story(),
        terminology_story(),
        link_hover_story(),
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "diff"],
            group: "Markdown",
            name: "Inserted sentence with link and code",
            make: || {
                linked_diff(
                    "README.md",
                    r"Check the protocol requirements and billing restrictions in [CLI provider support](docs/cli-providers.md).
The adapters have only been tested offline. Try a synthetic question before sharing code.",
                    r"Check the protocol requirements and billing restrictions in [CLI provider support](docs/cli-providers.md).
For missing models or protocol errors, [capture one Codex session](docs/diagnostics.md#capture-one-run-for-sharing)
with `--codex-log FILE` and review the file before sharing.
The adapters have only been tested offline. Try a synthetic question before sharing code.",
                )
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "diff"],
            group: "Markdown",
            name: "Replacements and shifted paragraphs",
            make: || {
                linked_diff(
                    "docs/diagnostics.md",
                    r"Tracing is off by default. It writes to stderr on the protocol worker. Time is
relative to the first traced client in the process. Outbound lines mark attempted sends. Inbound
lines report the decision at dispatch. A response can pass dispatch and still fail later checks.

## Follow-ups

Direct chat starts with the question. Read [the guide](https://example.org) for details.",
                    r"For stderr only, use `REVIEWABLE_CODEX_TRACE=1 target/debug/reviewable`.
Only share lines beginning with `codex +`. Both forms of tracing are off by default.
Time is
relative to the first traced client in the process. Outbound lines mark attempted sends. Inbound
lines report the decision at dispatch. A response can pass dispatch and still fail later checks.

## Follow-ups

Queue a message while the answer is streaming.

Direct chat starts with a question. Read [the guide](https://example.org) for details.",
                )
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview"],
            group: "Markdown",
            name: "Tables, quotes and code",
            make: || {
                Box::new(Fixture {
                    active: true,
                    source: r#"# Release checklist

> [!NOTE]
> Run these checks **before tagging** the release.

| Check | What to verify | Passed |
| :--- | :--- | ---: |
| Build | Compile the library and the command-line tools on all platforms. | 12 |
| Tests | Run `cargo test` with default features. | 8 |
| Docs | Check links and examples. | 3 |

## Example

```rust
fn main() {
    // Check the release channel.
    let channel = "stable";
    println!("{channel}");
}
```

---

1. Prepare the release
   - [x] Check versions
   - [ ] Publish notes
2. Verify the download"#,
                    ..Fixture::default()
                })
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview"],
            group: "Markdown",
            name: "File preview with blocked images",
            make: || {
                Box::new(Fixture {
                    active: true,
                    ..Fixture::default()
                })
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "layout"],
            group: "Markdown",
            name: "README reading width",
            make: || {
                Box::new(Fixture {
                    active: true,
                    path: "README.md",
                    source: include_str!("../../../README.md"),
                    ..Fixture::default()
                })
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview"],
            group: "Markdown",
            name: "Source with Preview button",
            make: || Box::new(Fixture::default()),
        },
    ]
}

struct Loading(std::time::Instant);

impl StoryState for Loading {
    fn ui(&mut self, ui: &mut egui::Ui) {
        widgets::style(ui);
        crate::ui::pulls::file_preview::loading_preview(ui, self.0.elapsed());
    }
}

impl StoryState for Version {
    fn ui(&mut self, ui: &mut egui::Ui) {
        widgets::style(ui);
        let bounds = ui.available_rect_before_wrap();
        if let Some(version) = self.picker(ui, bounds) {
            *self = version;
        }
    }
}

struct Fixture {
    path: &'static str,
    source: &'static str,
    active: bool,
    navigate: bool,
    before: Option<&'static str>,
    mode: DiffMode,
    preview: Preview,
}

const SOURCE: &str = "# Review checklist\n\nCheck the **release build** before merging.\n\n- [x] Run tests\n- [ ] Inspect the diagram\n\n![Architecture](https://images.example.org/chart.png)";

impl Default for Fixture {
    fn default() -> Self {
        Self {
            path: "docs/release.md",
            source: SOURCE,
            active: false,
            navigate: false,
            before: None,
            mode: DiffMode::Unified,
            preview: Preview::default(),
        }
    }
}

impl Fixture {
    fn review() -> Self {
        Self {
            active: true,
            navigate: true,
            before: Some(Preview::SAMPLE_BEFORE),
            source: Preview::SAMPLE_AFTER,
            ..Self::default()
        }
    }
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if let Some(before) = self.before {
            self.preview.sample_diff(ctx, before, self.source);
        } else if self.active {
            self.preview.sample(ctx, self.path, self.source);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        widgets::style(ui);
        if self.navigate && ui.button("Next file").clicked() {
            use crate::settings::MarkdownMode;
            let mode = crate::ui::pulls::file_preview::opening_mode(
                ui.ctx(),
                crate::settings::MarkdownViews::default(),
            );
            *self = if self.path == "docs/release.md" {
                Self {
                    path: "README.md",
                    before: Some("# Installation"),
                    source: "# Getting started",
                    ..Self::review()
                }
            } else {
                Self::review()
            };
            self.preview.linked = mode == MarkdownMode::Linked;
            self.active = matches!(mode, MarkdownMode::Linked | MarkdownMode::Preview);
            self.mode = if mode == MarkdownMode::Split {
                DiffMode::Split
            } else {
                DiffMode::Unified
            };
            ui.ctx().request_repaint();
        }
        widgets::document_toolbar(
            ui,
            &widgets::Title {
                path: self.path,
                notice: "",
                change: None,
            },
            &mut crate::ui::tab_bar::HistoryControls::default(),
            self.before.is_some().then_some(&mut self.mode),
            Some((&mut self.active, &mut self.preview.linked)),
        );
        ui.separator();
        if self.active {
            self.preview.show(ui, self.preview.layout(), None);
        } else if self.before.is_some() {
            self.preview.sample_source(ui, self.mode);
        } else {
            self.preview = Preview::default();
            ui.monospace(self.source);
        }
    }
}
