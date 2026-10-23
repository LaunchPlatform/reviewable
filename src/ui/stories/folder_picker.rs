//! Folder picker stories. The listing comes from a fixed folder tree, not the disk.

use std::path::Path;
use std::path::PathBuf;

use super::Story;
use super::StoryState;
use crate::ui::folder_picker::FolderPickerEvent;
use crate::ui::folder_picker::FolderPickerProps;

const GROUP: &str = "Folder picker";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Home folder",
            make: || Box::new(Fixture::at("/home/ada")),
        },
        Story {
            group: GROUP,
            name: "Empty folder",
            make: || Box::new(Fixture::at("/home/ada/music")),
        },
        Story {
            group: GROUP,
            name: "Unreadable folder",
            make: || Box::new(Fixture::at("/root")),
        },
        Story {
            group: GROUP,
            name: "Long listing",
            make: || Box::new(Fixture::at("/home/ada/code")),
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
    dir: PathBuf,
    listing: Result<Vec<PathBuf>, String>,
    last: String,
}

impl Fixture {
    fn at(dir: &str) -> Self {
        let dir = PathBuf::from(dir);
        Self {
            listing: listing(&dir),
            dir,
            last: "none".to_owned(),
        }
    }

    fn go(&mut self, dir: PathBuf) {
        self.listing = listing(&dir);
        self.dir = dir;
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let props = FolderPickerProps {
            current: &self.dir,
            listing: &self.listing,
        };
        let Some(event) = crate::ui::folder_picker::show(ui, &props) else {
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
            FolderPickerEvent::Choose | FolderPickerEvent::Close => {}
        }
    }
}
