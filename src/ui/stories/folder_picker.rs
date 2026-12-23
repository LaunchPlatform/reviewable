//! Folder picker stories. The listing comes from a fixed folder tree, not the disk.

use std::path::Path;
use std::path::PathBuf;

use super::Story;
use super::StoryState;
use crate::ui::folder_picker::FolderPickerEvent;
use crate::ui::folder_picker::FolderPickerFolder;
use crate::ui::folder_picker::FolderPickerLoading;
use crate::ui::folder_picker::FolderPickerProps;

const GROUP: &str = "Folder picker";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Application",
            tags: &["files"],
            group: GROUP,
            name: "Home folder",
            make: || Box::new(Fixture::at("/home/ada")),
        },
        Story {
            folder: "Components/Application",
            tags: &["files", "empty"],
            group: GROUP,
            name: "Empty folder",
            make: || Box::new(Fixture::at("/home/ada/music")),
        },
        Story {
            folder: "Components/Application",
            tags: &["files", "error"],
            group: GROUP,
            name: "Unreadable folder",
            make: || Box::new(Fixture::at("/root")),
        },
        Story {
            folder: "Components/Application",
            tags: &["files", "layout"],
            group: GROUP,
            name: "Long listing",
            make: || Box::new(Fixture::at("/home/ada/code")),
        },
        Story {
            folder: "Components/Application",
            tags: &["files", "loading"],
            group: GROUP,
            name: "Loading folder",
            make: || Box::new(Fixture::loading("/home/ada")),
        },
    ]
}

/// Child folders under the story tree. `/root` cannot be read.
fn listing(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let names: Vec<String> = match dir.to_str() {
        Some("/") => vec!["home".into(), "root".into()],
        Some("/home") => vec!["ada".into()],
        Some("/home/ada") => vec!["code".into(), "docs".into(), "music".into()],
        Some("/home/ada/code") => (1..=60).map(|n| format!("project-{n:02}")).collect(),
        Some("/root") => return Err("Permission denied (os error 13)".to_owned()),
        _ => Vec::new(),
    };
    Ok(names.iter().map(|name| dir.join(name)).collect())
}

struct Fixture {
    input: crate::ui::folder_picker::Input,
    dir: PathBuf,
    listing: Result<Vec<PathBuf>, String>,
    loading: Option<(&'static str, &'static str)>,
    last: String,
}

impl Fixture {
    fn at(dir: &str) -> Self {
        let dir = PathBuf::from(dir);
        Self {
            input: crate::ui::folder_picker::Input::default(),
            listing: listing(&dir),
            dir,
            loading: None,
            last: "none".to_owned(),
        }
    }

    fn loading(dir: &str) -> Self {
        let mut fixture = Self::at(dir);
        fixture.loading = Some(("Loading folder", "Reading folders…"));
        fixture
    }

    fn go(&mut self, dir: PathBuf) {
        self.input = crate::ui::folder_picker::Input::default();
        self.listing = listing(&dir);
        self.dir = dir;
        self.loading = None;
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let props = FolderPickerProps {
            folder: Some(FolderPickerFolder {
                current: &self.dir,
                repositories: &std::collections::HashMap::new(),
                places: &[("Home".to_owned(), PathBuf::from("/home/ada"))],
                listing: &self.listing,
            }),
            pending_label: "",
            loading: self
                .loading
                .map(|(title, detail)| FolderPickerLoading { title, detail }),
        };
        let Some(event) = crate::ui::folder_picker::show(ui, &props, &mut self.input) else {
            return;
        };
        self.last = format!("{event:?}");
        match event {
            FolderPickerEvent::Up => {
                if let Some(parent) = self.dir.parent() {
                    self.go(parent.to_path_buf());
                }
            }
            FolderPickerEvent::Enter(dir) => self.go(dir),
            FolderPickerEvent::Cancel => self.loading = None,
            FolderPickerEvent::Choose | FolderPickerEvent::Close => {}
        }
    }
}
