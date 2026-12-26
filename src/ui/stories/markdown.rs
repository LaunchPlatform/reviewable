//! File preview controls without network requests.
use super::{Story, StoryState};
use crate::ui::{DiffMode, context::widgets, pulls::file_preview::Preview};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "syntax"],
            group: "Markdown",
            name: "XML, HTML and CSS",
            make: || {
                Box::new(Fixture {
                    active: true,
                    path: "docs/card.md",
                    source: r#"# Product card

## XML

```xml
<product id="42">
  <name>Travel mug</name>
</product>
```

## HTML

```html
<article class="card">
  <img src="mug.png" alt="Travel mug">
  <h2>Travel mug</h2>
</article>
```

## CSS

```css
.card {
  color: #3685cf;
  padding: 12px;
}
```"#,
                    ..Fixture::default()
                })
            },
        },
        Story {
            folder: "Integrations/Files",
            tags: &["markdown", "preview", "layout"],
            group: "Markdown",
            name: "Resize a long document",
            make: || {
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

struct Fixture {
    path: &'static str,
    source: &'static str,
    active: bool,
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
            mode: DiffMode::Unified,
            preview: Preview::default(),
        }
    }
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if self.active {
            self.preview.sample(ctx, self.path, self.source);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        widgets::style(ui);
        widgets::document_toolbar(
            ui,
            &widgets::Title {
                path: self.path,
                notice: "",
                change: None,
            },
            &mut crate::ui::tab_bar::HistoryControls::default(),
            Some(&mut self.mode),
            Some(&mut self.active),
        );
        ui.separator();
        if self.active {
            self.preview.show(ui);
        } else {
            self.preview = Preview::default();
            ui.monospace(self.source);
        }
    }
}
