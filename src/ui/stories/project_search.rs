//! Project search sidebar stories.

use std::collections::HashSet;

use super::Story;
use super::StoryState;
use crate::search::MatchCase;
use crate::search::MatchWord;
use crate::search::ProjectSearchResults;
use crate::ui::fixtures;
use crate::ui::project_search::ActiveHitRef;
use crate::ui::project_search::FilterVisibility;
use crate::ui::project_search::FocusRequest;
use crate::ui::project_search::ProjectSearchEvent;
use crate::ui::project_search::ProjectSearchProps;
use crate::ui::project_search::ProjectSearchRepo;
use crate::ui::project_search::SearchProgressView;

const GROUP: &str = "Project search";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files", "empty"],
            group: GROUP,
            name: "No repository",
            make: || Box::new(Fixture::no_repo()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files", "empty"],
            group: GROUP,
            name: "Empty query",
            make: || Box::new(Fixture::empty()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files"],
            group: GROUP,
            name: "Matches across files",
            make: || Box::new(Fixture::with_results()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files", "loading"],
            group: GROUP,
            name: "Searching in progress",
            make: || Box::new(Fixture::searching()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files", "empty"],
            group: GROUP,
            name: "No results found",
            make: || Box::new(Fixture::no_results()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files"],
            group: GROUP,
            name: "With include and exclude filters",
            make: || Box::new(Fixture::with_filters()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "files"],
            group: GROUP,
            name: "Capped results",
            make: || Box::new(Fixture::capped()),
        },
    ]
}

struct Fixture {
    has_repo: bool,
    query: String,
    case: MatchCase,
    word: MatchWord,
    filters: FilterVisibility,
    include: String,
    exclude: String,
    results: ProjectSearchResults,
    searched_query: String,
    collapsed: HashSet<String>,
    active: Option<(String, u32, usize)>,
    searching: Option<String>,
    width: Option<f32>,
    last: String,
}

impl Fixture {
    fn no_repo() -> Self {
        Self {
            has_repo: false,
            query: String::new(),
            case: MatchCase::Insensitive,
            word: MatchWord::Any,
            filters: FilterVisibility::Hidden,
            include: String::new(),
            exclude: String::new(),
            results: ProjectSearchResults::default(),
            searched_query: String::new(),
            collapsed: HashSet::new(),
            active: None,
            searching: None,
            width: None,
            last: "none".to_owned(),
        }
    }

    fn empty() -> Self {
        Self {
            has_repo: true,
            ..Self::no_repo()
        }
    }

    fn with_results() -> Self {
        let results = fixtures::search_results();
        let active = results.files.first().and_then(|file| {
            file.matches
                .first()
                .map(|hit| (file.path.clone(), hit.line, hit.start))
        });
        Self {
            has_repo: true,
            query: "SidebarTab".to_owned(),
            results,
            searched_query: "SidebarTab".to_owned(),
            active,
            ..Self::no_repo()
        }
    }

    fn searching() -> Self {
        Self {
            has_repo: true,
            query: "render".to_owned(),
            searching: Some("48 / 150 files · 12 matches".to_owned()),
            ..Self::no_repo()
        }
    }

    fn no_results() -> Self {
        Self {
            has_repo: true,
            query: "definitely_not_in_repo".to_owned(),
            searched_query: "definitely_not_in_repo".to_owned(),
            ..Self::no_repo()
        }
    }

    fn with_filters() -> Self {
        Self {
            filters: FilterVisibility::Shown,
            include: "src/ui/**/*.rs".to_owned(),
            exclude: "**/tests.rs".to_owned(),
            ..Self::with_results()
        }
    }

    fn capped() -> Self {
        let mut fixture = Self::with_results();
        fixture.results.truncated = true;
        fixture
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        let props = ProjectSearchProps {
            repo: self.has_repo.then(|| ProjectSearchRepo {
                query: &self.query,
                case: self.case,
                word: self.word,
                filters: self.filters,
                include: &self.include,
                exclude: &self.exclude,
                results: &self.results,
                searched_query: &self.searched_query,
                collapsed: &self.collapsed,
                active_hit: self
                    .active
                    .as_ref()
                    .map(|(path, line, start)| ActiveHitRef {
                        path,
                        line: *line,
                        start: *start,
                    }),
                searching: self.searching.as_deref().map(|detail| SearchProgressView {
                    detail,
                    fraction: Some(0.32),
                }),
                focus: FocusRequest::None,
            }),
        };
        let report = ui
            .allocate_ui(egui::vec2(width, ui.available_height()), |ui| {
                crate::ui::project_search::show(ui, &props)
            })
            .inner;
        for event in report.events {
            self.last = format!("{event:?}");
            match event {
                ProjectSearchEvent::QueryChanged(query) => self.query = query,
                ProjectSearchEvent::ToggleCase => self.case = self.case.toggled(),
                ProjectSearchEvent::ToggleWord => self.word = self.word.toggled(),
                ProjectSearchEvent::ToggleFilters => self.filters = self.filters.toggled(),
                ProjectSearchEvent::IncludeChanged(include) => self.include = include,
                ProjectSearchEvent::ExcludeChanged(exclude) => self.exclude = exclude,
                ProjectSearchEvent::Submit => self.searched_query.clone_from(&self.query),
                ProjectSearchEvent::Clear => {
                    self.query.clear();
                    self.searched_query.clear();
                    self.results = ProjectSearchResults::default();
                    self.active = None;
                }
                ProjectSearchEvent::Cancel => self.searching = None,
                ProjectSearchEvent::ToggleFileCollapsed(path) => {
                    if !self.collapsed.remove(&path) {
                        self.collapsed.insert(path);
                    }
                }
                ProjectSearchEvent::CollapseAll => {
                    for file in &self.results.files {
                        self.collapsed.insert(file.path.clone());
                    }
                }
                ProjectSearchEvent::ExpandAll => self.collapsed.clear(),
                ProjectSearchEvent::OpenHit {
                    path, line, start, ..
                } => {
                    self.active = Some((path, line, start));
                }
            }
        }
    }
}
