//! Offline component examples, integrated views and design foundations.
//!
//! A [`Story`] names one fixture and builds its state. [`all`] is the registry the
//! `storybook` binary lists and the test below paints. Add a story by writing a
//! [`StoryState`] next to the component's other stories and listing it in [`all`].

mod about;
mod actions;
mod ai;
mod annotations;
mod call_path;
mod choices;
mod cli_install;
mod code_navigation;
mod colors;
mod command_panel;
mod commits;
mod controls;
mod drop_overlay;
mod find;
mod folder_picker;
mod github;
mod hover_toolbar;
mod hunk_actions;
mod inspection;
mod markdown;
mod mermaid;
mod minimap;
mod nav;
mod progress;
mod project_menu;
mod project_search;
mod pulls;
mod references;
mod rows;
mod settings;
mod sidebar;
mod sticky_scope;
mod syntax;
mod tab_bar;
mod tags;
mod tree;
mod trust;
mod units;

const COPY_STORY: Story = Story {
    folder: "",
    tags: &["clipboard", "selection"],
    group: "Foundations",
    name: "Copy selected text",
    make: || Box::new(CopyStory("Please review the updated summary.".into())),
};

struct CopyStory(String);

impl StoryState for CopyStory {
    fn logic(&mut self, ctx: &egui::Context) {
        super::ai::poll(
            ctx,
            &crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank()),
        );
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Select a few words and right-click to copy them.");
        ui.label("Select different words in the same line and copy again, then try both lines.");
        ui.add_space(12.);
        ui.text_edit_multiline(&mut self.0);
        if super::ai::quotes::chat_open(ui.ctx()) {
            ui.separator();
            super::ai::header(
                ui,
                super::tool_dock::ToolDockState::default(),
                None,
                &mut Vec::new(),
            );
        }
    }
}

/// What a story keeps between frames. `ui` draws the component and any story controls.
pub trait StoryState {
    /// Starts or polls any background work for the selected preview.
    fn logic(&mut self, _ctx: &egui::Context) {}

    /// Paints one frame of the story inside `ui`.
    fn ui(&mut self, ui: &mut egui::Ui);
}

/// One entry in the storybook. `make` builds fresh state, so a story can be reset.
#[derive(Clone, Copy)]
pub struct Story {
    /// Slash-separated parent folders. The group is the final folder.
    pub folder: &'static str,
    /// Searchable purposes and states of this particular example.
    pub tags: &'static [&'static str],
    /// Section heading that groups related stories in the sidebar.
    pub group: &'static str,
    /// Display name of this story within its group.
    pub name: &'static str,
    /// Factory that constructs a fresh [`StoryState`] instance.
    pub make: fn() -> Box<dyn StoryState>,
}

impl Story {
    /// Full path to the group, in display order.
    pub fn path(&self) -> impl Iterator<Item = &'static str> {
        self.folder
            .split_terminator('/')
            .chain(std::iter::once(self.group))
    }

    // Keep existing component shortcuts useful after splitting large sections.
    fn category(&self) -> &'static str {
        match self.group {
            "Type hover" => "Hover toolbar",
            "Diff annotations" | "Annotation diagrams" => "Code annotations",
            "Mermaid sequences" => self.group,
            group if group.starts_with("Mermaid ") => "Mermaid diagrams",
            group if group.starts_with("PR ") => "Pull requests",
            _ => self.group,
        }
    }

    /// Match a sidebar heading or its original category for CLI selection and listing.
    pub fn matches_component(&self, name: &str) -> bool {
        self.group.eq_ignore_ascii_case(name)
            || self.category().eq_ignore_ascii_case(name)
            || self
                .path()
                .map(str::to_ascii_lowercase)
                .eq(name.split('/').map(str::to_ascii_lowercase))
    }
}

impl std::fmt::Debug for Story {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Story")
            .field("group", &self.group)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Every story in CLI order. The tree preserves this order within each group.
pub fn all() -> Vec<Story> {
    [
        units::stories(),
        controls::stories(),
        actions::stories(),
        choices::stories(),
        rows::stories(),
        sidebar::stories(),
        project_menu::stories(),
        pulls::stories(),
        markdown::stories(),
        mermaid::sequences(),
        mermaid::diagrams(),
        vec![mermaid::missing_header()],
        commits::stories(),
        project_search::stories(),
        tab_bar::stories(),
        hunk_actions::stories(),
        minimap::stories(),
        command_panel::stories(),
        find::stories(),
        nav::stories(),
        hover_toolbar::stories(),
        code_navigation::stories(),
        sticky_scope::stories(),
        vec![syntax::STORY],
        inspection::stories(),
        call_path::stories(),
        references::stories(),
        annotations::stories(),
        annotations::tool_dock::stories(),
        folder_picker::stories(),
        drop_overlay::stories(),
        progress::stories(),
        cli_install::stories(),
        about::stories(),
        github::stories(),
        settings::stories(),
        ai::stories(),
        trust::stories(),
        vec![colors::STORY, COPY_STORY, tags::STORY],
    ]
    .concat()
}

/// Normal previews follow the window. Narrow fixtures start with a fixed width.
fn preview_width(ui: &mut egui::Ui, width: &mut Option<f32>, last: &str) -> f32 {
    let available = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        ui.label("Width");
        if ui.selectable_label(width.is_none(), "Fit").clicked() {
            *width = None;
        }
        if ui.selectable_label(width.is_some(), "Fixed").clicked() {
            width.get_or_insert(300.);
        }
        if let Some(value) = width {
            ui.add(egui::Slider::new(value, 180.0..=520.0).suffix(" pt"));
        }
        ui.separator();
        ui.add(
            egui::Label::new(egui::RichText::new(format!("Last event: {last}")).weak()).truncate(),
        );
    });
    ui.separator();
    width.unwrap_or(available).min(available)
}

/// Draws one story the way the browser does: the title, then the component.
pub fn stage(ui: &mut egui::Ui, story: &Story, state: &mut dyn StoryState) {
    stage_with_tags(ui, story, state);
}

fn stage_with_tags(
    ui: &mut egui::Ui,
    story: &Story,
    state: &mut dyn StoryState,
) -> Option<&'static str> {
    let mut clicked = None;
    ui.label(story.path().collect::<Vec<_>>().join("  /  "));
    ui.horizontal_wrapped(|ui| {
        ui.heading(egui::RichText::new(story.name).strong());
        for tag in story.tags {
            if tags::badge(ui, tag).clicked() {
                clicked = Some(*tag);
            }
        }
    });
    ui.add_space(8.0);
    ui.push_id((story.folder, story.group, story.name), |ui| {
        // Floating story windows must stay inside the stage, clear of the story list.
        ui.shrink_clip_rect(ui.available_rect_before_wrap());
        state.ui(ui);
    });
    clicked
}

/// Paints `story` headless for `frames` frames on a fresh context with the app fonts.
/// A panic in the component fails the caller.
pub fn run_story(story: &Story, frames: usize) {
    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    super::kit::install_fonts(&ctx);
    let mut state = (story.make)();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 780.0));
    for frame in 0..frames {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(f64::from(u32::try_from(frame).unwrap_or(u32::MAX)) / 60.0),
            ..Default::default()
        };
        state.logic(&ctx);
        let output = ctx.run_ui(input, |ui| stage(ui, story, state.as_mut()));
        output.drop_without_applying_deltas();
    }
}

fn group_icon(group: &str) -> &'static str {
    match group {
        "Buttons" => "hand-pointing",
        "Resize handle" => "arrows-out-line-horizontal",
        "Primary button" => "paper-plane-tilt",
        "Choices" => "toggle-left",
        "Branch picker" => "git-fork",
        "Comment composer" => "pencil-simple",
        "Review thread" => "chats",
        "Chat bubble" => "chat-teardrop",
        "Quote pills" => "quotes",
        "File icons" => "files",
        "Sidebar" => "sidebar",
        "Document modes" => "frame-corners",
        "Project menu" => "list",
        "Pull requests" => "git-pull-request",
        "Markdown" => "markdown-logo",
        "Mermaid sequences" => "arrows-left-right",
        "PR stack" => "stack-simple",
        "PR stack pages" => "browsers",
        "PR changes" => "git-diff",
        "PR actions" => "git-merge",
        "Selectable row" => "rows",
        "PR checks" => "list-checks",
        "PR review" => "chat-circle-text",
        "PR review status" => "checks",
        "Mermaid flows" => "flow-arrow",
        "Mermaid models" => "tree-structure",
        "Mermaid planning" => "calendar-blank",
        "Mermaid charts" => "chart-bar",
        "Mermaid maps" => "graph",
        "Action label" => "tag",
        "Type hover" => "text-t",
        "Diff annotations" => "chat-centered-dots",
        "Annotation diagrams" => "shapes",
        "Git view" => "git-branch",
        "Project search" => "globe",
        "Tab bar" => "tabs",
        "Mini-map" => "map-trifold",
        "Command panel" => "command",
        "Find bar" => "magnifying-glass",
        "Navigation map" => "compass",
        "Code navigation" => "crosshair",
        "Hover actions" => "cursor-click",
        "Hover toolbar" => "cursor",
        "Hunk actions" => "selection-plus",
        "Sticky scopes" => "push-pin",
        "Syntax highlighting" => "code",
        "Symbol inspection" => "brackets-curly",
        "Call path" => "path",
        "References" => "link",
        "Code annotations" => "chat-text",
        "Tool dock" => "stack",
        "Inspection and AI" => "sparkle",
        "Folder picker" => "folder-open",
        "Drop overlay" => "download-simple",
        "Progress" => "spinner-gap",
        "CLI installer" => "terminal-window",
        "About" => "info",
        "GitHub" => "github-logo",
        "Settings" => "gear",
        "Model removal" => "trash",
        "Trust" => "shield-check",
        "Foundations" => "palette",
        _ => "squares-four",
    }
}

struct Review {
    indices: Vec<usize>,
    position: usize,
    collapsed: bool,
}

impl Review {
    fn controls(&mut self, ui: &mut egui::Ui, stories: &[Story], selected: usize) -> Option<usize> {
        let count = self.indices.len();
        let previous = self.position;
        let was_collapsed = self.collapsed;
        let mut picked = false;
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.heading("Review");
            ui.weak(format!("{} of {count}", self.position + 1));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(if self.collapsed {
                        "Show list"
                    } else {
                        "Hide list"
                    })
                    .clicked()
                {
                    self.collapsed = !self.collapsed;
                }
                if selected != self.indices[self.position] {
                    picked = ui.small_button("Resume").clicked();
                }
            });
        });
        ui.add_space(4.);
        ui.columns_const(|[back, next]| {
            if back
                .add_enabled(
                    self.position > 0,
                    egui::Button::new("Previous").min_size(egui::vec2(back.available_width(), 28.)),
                )
                .clicked()
            {
                self.position -= 1;
            }
            if next
                .add_enabled(
                    self.position + 1 < count,
                    egui::Button::new("Next").min_size(egui::vec2(next.available_width(), 28.)),
                )
                .clicked()
            {
                self.position += 1;
            }
        });
        picked |= previous != self.position;
        if !self.collapsed {
            egui::ScrollArea::vertical()
                .id_salt("review-list")
                .max_height((ui.available_height() * 0.33).min(200.))
                .show(ui, |ui| {
                    for (i, &index) in self.indices.iter().enumerate() {
                        let story = &stories[index];
                        let label = format!("{}. {}\n{}", i + 1, story.group, story.name);
                        let row = ui.add(
                            egui::Button::selectable(
                                i == self.position && (picked || index == selected),
                                label,
                            )
                            .wrap()
                            .min_size(egui::vec2(ui.available_width(), 44.)),
                        );
                        if row.clicked() {
                            self.position = i;
                            picked = true;
                        }
                        if (picked || was_collapsed) && i == self.position {
                            row.scroll_to_me(None);
                        }
                    }
                });
        }
        ui.separator();
        picked.then(|| self.indices[self.position])
    }
}

/// The storybook window: a story list on the left, the selected story on the right.
pub struct Browser {
    review: Option<Review>,
    stories: Vec<Story>,
    tree: tree::Folder,
    filtered_tree: Option<tree::Folder>,
    tags: Vec<&'static str>,
    reset_scroll: bool,
    query: String,
    pills: Vec<&'static str>,
    visible: Vec<usize>,
    selected: usize,
    reveal_selection: bool,
    state: Box<dyn StoryState>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("story_count", &self.stories.len())
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

impl Default for Browser {
    fn default() -> Self {
        let stories = all();
        let state = (stories[0].make)();
        let visible: Vec<_> = (0..stories.len()).collect();
        let tags = tags::catalog(&stories);
        Self {
            review: None,
            tree: tree::Folder::build(&stories, &visible),
            filtered_tree: None,
            tags,
            reset_scroll: false,
            query: String::new(),
            pills: Vec::new(),
            visible,
            stories,
            selected: 0,
            reveal_selection: true,
            state,
        }
    }
}

impl Browser {
    /// Select a story by its sidebar labels and reveal it in the component list.
    /// Omitting the story opens the first entry in the component.
    ///
    /// # Errors
    /// Returns an error if the labels are unknown or the story name is ambiguous.
    pub fn select_story(
        &mut self,
        component: Option<&str>,
        name: Option<&str>,
    ) -> Result<(), String> {
        let index = self.resolve(component, name)?;
        self.review = None;
        if !self.query.is_empty() || !self.pills.is_empty() {
            self.query.clear();
            self.pills.clear();
            self.filter();
        }
        self.select(index);
        self.reveal_selection = true;
        Ok(())
    }

    /// Start a review in command-line order. A component alone opens its first story.
    ///
    /// # Errors
    /// Rejects an empty list or any unknown or ambiguous target before changing the preview.
    pub fn start_review<'a>(
        &mut self,
        targets: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    ) -> Result<(), String> {
        let indices = targets
            .into_iter()
            .map(|(group, name)| self.resolve(Some(group), name))
            .collect::<Result<Vec<_>, _>>()?;
        let &first = indices
            .first()
            .ok_or("Review needs at least one component.")?;
        self.select(first);
        self.review = Some(Review {
            indices,
            position: 0,
            collapsed: false,
        });
        Ok(())
    }

    fn resolve(&self, component: Option<&str>, name: Option<&str>) -> Result<usize, String> {
        let mut matches = self.stories.iter().enumerate().filter(|(_, story)| {
            component.is_none_or(|group| story.matches_component(group))
                && name.is_none_or(|title| story.name.eq_ignore_ascii_case(title))
        });
        let Some((index, story)) = matches.next() else {
            return Err(format!(
                "No match for {} / {}. Use --list to see the available stories.",
                component.unwrap_or("*"),
                name.unwrap_or("*")
            ));
        };
        if let Some(title) = name
            && let Some((_, other)) = matches.next()
        {
            return Err(format!(
                "Story '{title}' is ambiguous. Specify --component, for example '{}' or '{}'.",
                story.group, other.group
            ));
        }
        Ok(index)
    }

    fn filter(&mut self) {
        use super::command_panel::rank_label;
        let query = self.query.trim();
        self.visible.clear();
        for (index, story) in self.stories.iter().enumerate() {
            if !self.pills.iter().all(|tag| story.tags.contains(tag)) {
                continue;
            }
            if query.split_whitespace().all(|word| {
                if let Some(tag) = word.strip_prefix('#') {
                    return story.tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
                }
                story
                    .path()
                    .chain(story.tags.iter().copied())
                    .any(|part| rank_label(part, word).is_some())
                    || rank_label(story.name, word).is_some()
                    || (story.category() != story.group
                        && rank_label(story.category(), word).is_some())
            }) {
                self.visible.push(index);
            }
        }
        self.filtered_tree = (!query.is_empty() || !self.pills.is_empty()).then(|| {
            let mut tree = tree::Folder::build(&self.stories, &self.visible);
            tree.set_descendants(tree::Action::Expand);
            tree
        });
        self.reveal_selection = self.filtered_tree.is_none();
    }

    fn toggle_tag(&mut self, tag: &'static str) {
        tags::toggle(&mut self.query, &mut self.pills, tag);
        self.filter();
        self.reset_scroll = true;
    }

    fn search(&mut self, ui: &mut egui::Ui) -> bool {
        // Reserve the actual icon width before letting the field fill the row.
        // Even a small overflow grows the resizable sidebar on every frame.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 28.),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().interact_size.y = 28.;
                let clear = ui
                    .add_enabled_ui(!self.query.is_empty() || !self.pills.is_empty(), |ui| {
                        super::kit::icon_button(ui, "x", "Clear search and tags").clicked()
                    })
                    .inner;
                if clear {
                    self.query.clear();
                    self.pills.clear();
                }
                tags::input(ui, &mut self.query, &mut self.pills, &self.tags) || clear
            },
        )
        .inner
    }

    fn catalog(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut picked = None;
        let mut scroll = egui::ScrollArea::vertical();
        if self
            .filtered_tree
            .as_mut()
            .unwrap_or(&mut self.tree)
            .toolbar(ui)
        {
            self.reveal_selection = false;
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let edited = self.search(ui);
        ui.separator();
        if edited {
            self.filter();
        }
        if std::mem::take(&mut self.reset_scroll) || edited {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut tag = None;
        scroll.show(ui, |ui| {
            if self.visible.is_empty() {
                ui.weak("No matching stories");
            }
            let path: Vec<_> = self.stories[self.selected].path().collect();
            let mut view = tree::View {
                stories: &self.stories,
                selected: self.selected,
                filtered: self.filtered_tree.is_some(),
                reveal: self.reveal_selection,
                picked: None,
                tag: None,
            };
            self.filtered_tree
                .as_mut()
                .unwrap_or(&mut self.tree)
                .show(ui, &mut view, &path);
            self.reveal_selection = view.reveal;
            picked = view.picked;
            tag = view.tag;
        });
        if let Some(tag) = tag {
            self.toggle_tag(tag);
        }
        picked
    }

    fn select(&mut self, index: usize) {
        if index != self.selected {
            self.selected = index;
            self.state = (self.stories[index].make)();
        }
    }
}

impl eframe::App for Browser {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.state.logic(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("storybook-theme")
            .exact_size(36.)
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.heading("Storybook");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        use egui::ThemePreference::{Dark, Light, System};
                        let current = ui.ctx().options(|o| o.theme_preference);
                        for (theme, label) in [(Dark, "Dark"), (Light, "Light"), (System, "System")]
                        {
                            if ui.selectable_label(current == theme, label).clicked() {
                                ui.ctx().set_theme(theme);
                            }
                        }
                        ui.weak("Theme");
                    });
                });
            });
        let mut picked = None;
        egui::Panel::left("storybook-components")
            .default_size(340.)
            .size_range(300.0..=480.0)
            .resizable(true)
            .show(ui, |ui| {
                if let Some(review) = &mut self.review
                    && let Some(index) = review.controls(ui, &self.stories, self.selected)
                {
                    self.select(index);
                    self.reveal_selection = self.visible.contains(&index);
                }
                picked = self.catalog(ui);
            });
        if let Some(index) = picked {
            self.select(index);
        }
        let story = self.stories[self.selected];
        let tag = egui::CentralPanel::default_margins()
            .frame(egui::Frame::central_panel(ui.style()).inner_margin(16))
            .show(ui, |ui| stage_with_tags(ui, &story, self.state.as_mut()))
            .inner;
        if let Some(tag) = tag {
            self.toggle_tag(tag);
        }
        super::copy_menu::show(ui.ctx());
        if story.name == COPY_STORY.name {
            super::ai::quotes::finish(ui.ctx());
        } else {
            super::ai::quotes::discard(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    fn click(ctx: &egui::Context, browser: &mut super::Browser, label: &str) {
        click_with(ctx, browser, label, egui::PointerButton::Primary);
    }

    fn click_with(
        ctx: &egui::Context,
        browser: &mut super::Browser,
        label: &str,
        button: egui::PointerButton,
    ) {
        click_modified(ctx, browser, label, button, egui::Modifiers::NONE);
    }

    fn click_modified(
        ctx: &egui::Context,
        browser: &mut super::Browser,
        label: &str,
        button: egui::PointerButton,
        modifiers: egui::Modifiers,
    ) {
        click_in(ctx, browser, label, button, modifiers, |pos| {
            pos.x < 340. || pos.y < 36.
        });
    }

    fn click_in(
        ctx: &egui::Context,
        browser: &mut super::Browser,
        label: &str,
        button: egui::PointerButton,
        modifiers: egui::Modifiers,
        in_region: impl Fn(egui::Pos2) -> bool,
    ) {
        use eframe::App as _;
        let mut frame = eframe::Frame::_new_kittest();
        let mut pos = egui::Pos2::ZERO;
        for step in 0..6 {
            let events = match step {
                3 => vec![egui::Event::PointerMoved(pos)],

                4 | 5 => vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: step == 4,
                        modifiers,
                    },
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                ],
                _ => vec![],
            };
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 780.),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| browser.ui(ui, &mut frame));
            if step == 2 {
                pos = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.galley.text().ends_with(label) && in_region(t.pos) =>
                        {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing Storybook control: {label}"));
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn folder_actions_are_recursive_and_keep_the_preview() {
        use eframe::App as _;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser {
            query: "#stack".into(),
            ..Default::default()
        };
        browser.filter();
        let icon = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
        let visible = |browser: &mut super::Browser| {
            let mut frame = eframe::Frame::_new_kittest();
            let out = ctx.run_ui(egui::RawInput::default(), |ui| browser.ui(ui, &mut frame));
            let labels = ["Open dependencies", "Merged PR stack"].map(|name| {
                out.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(t)
                        if t.galley.text() == name && t.pos.x < 340.)
                })
            });
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            for (label, shown) in ["PR stack", "PR stack pages"].into_iter().zip(labels) {
                if let Some((_, node)) = nodes.iter().find(|(_, node)| node.label() == Some(label))
                {
                    assert_eq!(node.is_expanded(), Some(shown));
                }
            }
            out.drop_without_applying_deltas();
            labels
        };
        click(&ctx, &mut browser, &icon("arrows-in-line-vertical"));
        assert_eq!(visible(&mut browser), [false, false]);
        click(&ctx, &mut browser, "Components");
        assert_eq!(visible(&mut browser), [false, false]);
        click_with(
            &ctx,
            &mut browser,
            "Components",
            egui::PointerButton::Secondary,
        );
        click(&ctx, &mut browser, "Expand folder and subfolders");
        assert_eq!(visible(&mut browser), [true, false]);
        click(&ctx, &mut browser, &icon("arrows-out-line-vertical"));
        assert_eq!(visible(&mut browser), [true, true]);
        click_with(
            &ctx,
            &mut browser,
            "Integrations",
            egui::PointerButton::Secondary,
        );
        click(&ctx, &mut browser, "Collapse folder and subfolders");
        assert_eq!(visible(&mut browser), [true, false]);
        assert_eq!(browser.selected, 0);
        assert_eq!(browser.query, "#stack");
        click_modified(
            &ctx,
            &mut browser,
            "Integrations",
            egui::PointerButton::Primary,
            egui::Modifiers::CTRL,
        );
        assert_eq!(visible(&mut browser), [true, true]);
        click(&ctx, &mut browser, &icon("arrows-in-line-vertical"));
        click(&ctx, &mut browser, "Components");
        click_modified(
            &ctx,
            &mut browser,
            "Components",
            egui::PointerButton::Primary,
            egui::Modifiers::CTRL,
        );
        assert_eq!(visible(&mut browser), [true, false]);
        browser.query = "components #stack ".into();
        browser.filter();
        click(&ctx, &mut browser, "#stack");
        assert_eq!(browser.query.trim(), "components");
        assert_eq!(browser.selected, 0);
    }

    #[test]
    fn every_component_group_has_a_distinct_phosphor_glyph() {
        let mut groups = std::collections::HashSet::new();
        let mut glyphs = std::collections::HashSet::new();
        for story in super::all() {
            if groups.insert(story.group) {
                let icon = super::group_icon(story.group);
                assert_ne!(icon, "squares-four", "Missing icon for {}", story.group);
                let (glyph, _) = crate::ui::kit::phosphor_icon(icon)
                    .unwrap_or_else(|| panic!("Unknown icon {icon} for {}", story.group));
                assert!(glyphs.insert(glyph), "Repeated icon for {}", story.group);
            }
        }
    }

    fn send(ctx: &egui::Context, browser: &mut super::Browser, key: egui::Key, text: &str) {
        use eframe::App as _;
        let mut events = vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        if !text.is_empty() {
            events.push(egui::Event::Text(text.into()));
        }
        let mut frame = eframe::Frame::_new_kittest();
        let output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                browser.ui(ui, &mut frame);
                assert!(!ui.input(|input| input.key_pressed(key)));
            },
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn escape_clears_tag_search_without_suppressing_future_suggestions() {
        let ctx = egui::Context::default();
        let mut browser = super::Browser::default();
        crate::ui::kit::install_fonts(&ctx);
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(&ctx, &mut browser, egui::Key::A, "#");
        send(&ctx, &mut browser, egui::Key::Escape, "");
        assert_eq!(browser.query, "");
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(&ctx, &mut browser, egui::Key::A, "#");
        send(&ctx, &mut browser, egui::Key::ArrowDown, "");
        send(&ctx, &mut browser, egui::Key::Tab, "");
        assert_eq!(browser.pills, [browser.tags[1]]);
    }

    #[test]
    fn complete_tags_by_keyboard_and_pointer() {
        for accept in [Some(egui::Key::Tab), Some(egui::Key::Enter), None] {
            let ctx = egui::Context::default();
            let mut browser = super::Browser::default();
            crate::ui::kit::install_fonts(&ctx);
            click(&ctx, &mut browser, "Search stories, folders and tags");
            send(&ctx, &mut browser, egui::Key::A, "merged #sta");
            if let Some(key) = accept {
                send(&ctx, &mut browser, key, "");
            } else {
                click(&ctx, &mut browser, "#stack");
            }
            assert_eq!(browser.pills, ["stack"], "{accept:?}");
            assert_eq!(browser.query, "merged ", "{accept:?}");
            assert_ne!(browser.visible, Vec::<usize>::new());
            send(&ctx, &mut browser, egui::Key::P, "pr");
            assert_eq!(browser.query, "merged pr", "{accept:?}");
        }
    }

    #[test]
    fn typing_chat_without_a_separator_shows_a_removable_pill() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser
            .select_story(Some("Tool dock"), Some("Reference filters"))
            .unwrap();
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(&ctx, &mut browser, egui::Key::A, "#cha");
        assert_eq!(browser.query, "#cha");
        send(&ctx, &mut browser, egui::Key::T, "t");
        assert_eq!(browser.pills, ["chat"]);
        assert_eq!(browser.query, "");
        assert!(
            browser
                .visible
                .iter()
                .any(|&i| browser.stories[i].name == "Wrapping a question")
        );
        click(&ctx, &mut browser, "#chat  ×");
        assert_eq!(browser.visible.len(), browser.stories.len());
        assert_eq!(browser.stories[browser.selected].name, "Reference filters");
    }

    #[test]
    fn removing_a_pill_also_clears_a_duplicate_at_the_caret() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(
            &ctx,
            &mut browser,
            egui::Key::A,
            "#search #keyboard #SEARCH",
        );
        click(&ctx, &mut browser, "#search  ×");
        assert_eq!(browser.pills, ["keyboard"]);
        assert_eq!(browser.query, "");
    }

    #[test]
    fn completed_tags_wrap_and_can_be_removed_without_losing_focus() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(
            &ctx,
            &mut browser,
            egui::Key::A,
            "#KEYBOARD #search #keyboard #pull-requests #navigation ",
        );
        assert_eq!(
            browser.pills,
            ["keyboard", "search", "pull-requests", "navigation"]
        );
        click(&ctx, &mut browser, "#navigation  ×");
        assert_eq!(browser.pills, ["keyboard", "search", "pull-requests"]);
        send(&ctx, &mut browser, egui::Key::Backspace, "");
        assert_eq!(browser.pills, ["keyboard", "search"]);
        send(&ctx, &mut browser, egui::Key::A, "bar");
        assert_eq!(browser.query, "bar");
        assert_ne!(browser.visible, Vec::<usize>::new());
        send(&ctx, &mut browser, egui::Key::Escape, "");
        assert_eq!(browser.visible.len(), browser.stories.len());
    }

    #[test]
    fn fuzzy_search_filters_groups_and_titles_without_replacing_the_preview() {
        let mut browser = super::Browser::default();
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(&ctx, &mut browser, egui::Key::M, "mrgdpr stk PLLRQ");
        assert_eq!(browser.visible.len(), 1);
        assert_eq!(browser.selected, 0);
        click(&ctx, &mut browser, "Merged PR stack");
        assert_eq!(browser.stories[browser.selected].name, "Merged PR stack");
        click(&ctx, &mut browser, "mrgdpr stk PLLRQ");
        send(&ctx, &mut browser, egui::Key::Z, "zzzzzzzz");
        assert_eq!(browser.visible, Vec::<usize>::new());
        send(&ctx, &mut browser, egui::Key::Escape, "");
        assert_eq!(browser.visible.len(), browser.stories.len());
        assert_eq!(browser.stories[browser.selected].name, "Merged PR stack");
    }

    #[test]
    fn tag_filter_combines_with_folder_search_and_keeps_preview() {
        let mut browser = super::Browser::default();
        browser
            .select_story(
                Some("Components/GitHub/PR stack"),
                Some("Merged dependency"),
            )
            .unwrap();
        let selected = browser.selected;
        browser.query = "integrations merged #stack".into();
        browser.filter();
        let results: Vec<_> = browser
            .visible
            .iter()
            .map(|&i| browser.stories[i].name)
            .collect();
        assert!(results.contains(&"Merged PR stack"));
        assert!(!results.contains(&"Merged pull request"));
        assert!(!results.contains(&"Merged dependency"));
        assert_eq!(browser.selected, selected);
        browser
            .select_story(Some("components/github/pr stack"), None)
            .unwrap();
        assert_eq!(browser.visible.len(), browser.stories.len());
    }

    #[test]
    fn search_preserves_mixed_text_and_matches_each_badge_color() {
        use eframe::App as _;
        use egui::Shape;
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut browser = super::Browser::default();
            browser.select_story(Some("Branch picker"), None).unwrap();
            browser.query = "café  #SEARCH #keyboard ".into();
            browser.filter();
            let mut frame = eframe::Frame::_new_kittest();
            let input = egui::RawInput {
                system_theme: Some(theme),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| browser.ui(ui, &mut frame));
            let text = |label: &str| {
                out.shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(t) if t.galley.text() == label => Some(&t.galley.job.sections),
                        _ => None,
                    })
                    .unwrap()
            };
            let query = text(&browser.query);
            let colors = |i: usize| (query[i].format.color, query[i].format.background);
            assert_eq!(colors(0).1, egui::Color32::TRANSPARENT);
            assert_eq!(colors(0), colors(2));
            assert_ne!(colors(1), colors(3));
            for (index, label) in [(1, "#search"), (3, "#keyboard")] {
                assert_eq!(colors(index).0, text(label)[0].format.color);
                assert_ne!(colors(index).1, egui::Color32::TRANSPARENT);
            }
            out.drop_without_applying_deltas();
        }
    }

    #[test]
    fn search_controls_do_not_push_the_preview_sideways_over_time() {
        use eframe::App as _;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut preview_x = || {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 780.),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| browser.ui(ui, &mut frame));
            let x = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t)
                        if t.galley.text() == "Switch branches" && t.pos.x > 340. =>
                    {
                        Some(t.pos.x)
                    }
                    _ => None,
                })
                .unwrap();
            output.drop_without_applying_deltas();
            x
        };
        let first = preview_x();
        for _ in 0..10 {
            let next = preview_x();
            assert!(
                (next - first).abs() < 1.,
                "preview moved from {first} to {next}"
            );
        }
    }

    #[test]
    fn badge_clicks_narrow_results_without_selecting_a_story_and_clear_together() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser {
            query: "wrapping".into(),
            ..Default::default()
        };
        browser.filter();
        click(&ctx, &mut browser, "#chat");
        assert_eq!(browser.pills, ["chat"]);
        assert_eq!(browser.selected, 0);
        assert_ne!(browser.visible, Vec::<usize>::new());
        assert!(
            browser
                .visible
                .iter()
                .all(|&i| browser.stories[i].tags.contains(&"chat"))
        );
        click(&ctx, &mut browser, "#layout");
        assert_eq!(browser.pills, ["chat", "layout"]);
        click(&ctx, &mut browser, "#chat  ×");
        assert_eq!(browser.pills, ["layout"]);
        assert_eq!(browser.query, "wrapping");
        assert!(
            browser
                .visible
                .iter()
                .all(|&i| browser.stories[i].tags.contains(&"layout"))
        );
        click(&ctx, &mut browser, "Wrapping a question");
        assert_eq!(browser.stories[browser.selected].group, "Chat bubble");
        let clear = crate::ui::kit::phosphor_icon("x").unwrap().0.to_string();
        click(&ctx, &mut browser, &clear);
        assert_eq!(browser.query, "");
        assert_eq!(browser.visible.len(), browser.stories.len());
    }

    #[test]
    fn preview_badge_removes_only_its_exact_tag_even_with_no_catalog_results() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser.select_story(Some("Branch picker"), None).unwrap();
        browser.query = "#GIT #chat".into();
        browser.filter();
        assert_eq!(browser.visible, Vec::<usize>::new());
        click_in(
            &ctx,
            &mut browser,
            "#git",
            egui::PointerButton::Primary,
            egui::Modifiers::NONE,
            |pos| pos.x > 340.,
        );
        assert_eq!(browser.query.trim(), "#chat");
        assert_ne!(browser.visible, Vec::<usize>::new());
        assert_eq!(browser.stories[browser.selected].group, "Branch picker");
    }

    #[test]
    fn review_status_pages_are_only_in_integrations() {
        let mut browser = super::Browser::default();
        browser
            .select_story(
                Some("Integrations/GitHub/PR review status"),
                Some("Review status · Approval"),
            )
            .unwrap();
        assert!(
            browser
                .select_story(
                    Some("Components/GitHub/PR review status"),
                    Some("Review status · Approval")
                )
                .is_err()
        );
    }

    #[test]
    fn exact_status_tag_distinguishes_widget_from_pages() {
        let mut browser = super::Browser {
            query: "#STATUS components".into(),
            ..Default::default()
        };
        browser.filter();
        let names: Vec<_> = browser
            .visible
            .iter()
            .map(|&i| browser.stories[i].name)
            .collect();
        assert!(names.contains(&"Badge and reviewer decisions"));
        assert!(!names.contains(&"Review status · Approval"));
        assert!(!names.contains(&"Status bar version"));
    }

    #[test]
    fn stack_component_opens_without_the_surrounding_pr_page() {
        let mut browser = super::Browser::default();
        browser
            .select_story(Some("PR stack"), Some("Merged dependency"))
            .unwrap();
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            browser.state.ui(ui);
        });
        let has = |label: &str| {
            output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == label),
            )
        };
        assert!(has("#247") && has("Merged") && has("1 to merge"));
        assert!(!has("Overview") && !has("Ready to merge"));
        output.drop_without_applying_deltas();
        browser
            .select_story(Some("Pull requests"), Some("Stacked pull requests"))
            .unwrap();
        assert_eq!(browser.stories[browser.selected].group, "PR stack pages");
    }

    #[test]
    fn theme_controls_keep_the_selected_story() {
        use egui::ThemePreference::{Dark, Light, System};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser
            .select_story(None, Some("Overview and changed files"))
            .unwrap();
        let index = browser.selected;
        for (label, theme) in [("Light", Light), ("Dark", Dark), ("System", System)] {
            click(&ctx, &mut browser, label);
            assert_eq!(ctx.options(|o| o.theme_preference), theme);
            assert_eq!(browser.selected, index);
        }
    }

    #[test]
    fn every_story_allows_switching_back_with_one_click() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        // Open the first story’s ancestors before swapping in each preview.
        let label = browser.stories[0].name;
        click(&ctx, &mut browser, label);
        for index in 1..browser.stories.len() {
            browser.select(index);
            click(&ctx, &mut browser, label);
            let story = browser.stories[index];
            assert_eq!(
                browser.selected, 0,
                "{} / {} captured the component list click",
                story.group, story.name
            );
        }
    }

    #[test]
    fn review_and_catalog_keep_independent_positions_and_filters() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser
            .start_review([
                ("PR stack", Some("Open dependencies")),
                ("Project search", Some("No repository")),
            ])
            .unwrap();
        click(&ctx, &mut browser, "Search stories, folders and tags");
        send(&ctx, &mut browser, egui::Key::M, "mrgdpr stk PLLRQ");
        click(&ctx, &mut browser, "Merged PR stack");
        assert_eq!(browser.stories[browser.selected].name, "Merged PR stack");
        click(&ctx, &mut browser, "Open dependencies");
        assert_eq!(browser.stories[browser.selected].name, "Open dependencies");
        click(&ctx, &mut browser, "Next");
        assert_eq!(browser.stories[browser.selected].group, "Project search");
        assert_eq!(browser.query, "mrgdpr stk PLLRQ");
        click(&ctx, &mut browser, "Merged PR stack");
        click(&ctx, &mut browser, "Previous");
        assert_eq!(browser.stories[browser.selected].name, "Open dependencies");
    }

    #[test]
    fn resume_returns_to_the_saved_review_item_with_the_list_hidden() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser
            .start_review([
                ("PR stack", Some("Open dependencies")),
                ("PR stack", Some("Merged dependency")),
            ])
            .unwrap();
        click(&ctx, &mut browser, "Next");
        click(&ctx, &mut browser, "Hide list");
        click(&ctx, &mut browser, "After merge");
        assert_eq!(browser.stories[browser.selected].name, "After merge");
        click(&ctx, &mut browser, "Resume");
        assert_eq!(browser.stories[browser.selected].name, "Merged dependency");
        click(&ctx, &mut browser, "Show list");
        click(&ctx, &mut browser, "Previous");
        assert_eq!(browser.stories[browser.selected].name, "Open dependencies");
    }

    #[test]
    fn review_follows_requested_order_and_stops_at_both_ends() {
        let ctx = egui::Context::default();
        let mut browser = super::Browser::default();
        browser
            .start_review([
                ("Git view", Some("Two commits compared")),
                ("Project search", Some("No repository")),
                ("Pull requests", None),
            ])
            .unwrap();
        click(&ctx, &mut browser, "Previous");
        assert_eq!(
            browser.stories[browser.selected].name,
            "Two commits compared"
        );
        click(&ctx, &mut browser, "Next");
        assert_eq!(browser.stories[browser.selected].group, "Project search");
        click(&ctx, &mut browser, "Connect GitHub");
        assert_eq!(browser.stories[browser.selected].name, "Connect GitHub");
        click(&ctx, &mut browser, "Next");
        assert_eq!(browser.stories[browser.selected].name, "Connect GitHub");
        click(&ctx, &mut browser, "Previous");
        assert_eq!(browser.stories[browser.selected].name, "No repository");
    }

    #[test]
    fn invalid_later_target_keeps_the_current_preview() {
        let mut browser = super::Browser::default();
        browser
            .select_story(None, Some("Two commits compared"))
            .unwrap();
        assert!(
            browser
                .start_review([("Project search", None), ("Missing", None)])
                .is_err()
        );
        assert_eq!(
            browser.stories[browser.selected].name,
            "Two commits compared"
        );
        assert!(browser.review.is_none());
    }

    #[test]
    fn startup_accepts_groups_and_unique_stories_and_reports_ambiguity() {
        let mut browser = super::Browser::default();
        browser.select_story(Some("Hover toolbar"), None).unwrap();
        assert_eq!(browser.stories[browser.selected].group, "Hover toolbar");
        browser
            .select_story(Some("Hover toolbar"), Some("Type unavailable"))
            .unwrap();
        assert_eq!(browser.stories[browser.selected].group, "Type hover");
        browser.select_story(Some("pull requests"), None).unwrap();
        assert_eq!(browser.stories[browser.selected].name, "Connect GitHub");
        browser
            .select_story(None, Some("Two commits compared"))
            .unwrap();
        assert_eq!(browser.stories[browser.selected].group, "Git view");
        assert!(
            browser
                .select_story(None, Some("No repository"))
                .unwrap_err()
                .contains("--component")
        );
        browser
            .select_story(Some("Project search"), Some("No repository"))
            .unwrap();
        assert_eq!(browser.stories[browser.selected].group, "Project search");
        assert!(browser.select_story(Some("bad label"), None).is_err());
    }

    fn comparison(size: egui::Vec2, theme: egui::Theme) -> Vec<egui::epaint::ClippedShape> {
        use eframe::App as _;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut browser = super::Browser::default();
        browser.select(
            browser
                .stories
                .iter()
                .position(|story| story.name == "Two commits compared")
                .unwrap(),
        );
        let input = egui::RawInput {
            system_theme: Some(theme),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(input, |ui| browser.ui(ui, &mut frame));
        out.textures_delta.clear();
        out.shapes
    }

    #[test]
    fn preview_paints_a_matching_opaque_background_even_on_light_desktops() {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let shapes = comparison(egui::vec2(960., 780.), theme);
            let expected = match theme {
                egui::Theme::Light => egui::Visuals::light(),
                egui::Theme::Dark => egui::Visuals::dark(),
            };
            let painted = shapes.iter().any(|shape| {
                let egui::Shape::Rect(rect) = &shape.shape else {
                    return false;
                };
                rect.fill == expected.panel_fill
                    && rect.fill.a() == 255
                    && rect.rect.contains(egui::pos2(900., 730.))
            });
            assert!(painted, "missing {theme:?} preview background");
        }
    }

    #[test]
    fn compared_commits_divider_spans_the_preview_at_both_window_sizes() {
        for size in [egui::vec2(960., 780.), egui::vec2(2048., 1120.)] {
            let shapes = comparison(size, egui::Theme::Dark);
            let span = shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points: [a, b], .. }
                        if a.y > size.y * 0.4
                            && a.y < size.y * 0.7
                            && (a.y - b.y).abs() < f32::EPSILON =>
                    {
                        Some(b.x - a.x)
                    }
                    _ => None,
                })
                .fold(0.0, f32::max);
            assert!(
                span > size.x - 420.,
                "divider spans only {span} points at {size:?}"
            );
        }
    }
    #[test]
    fn sequence_stories_reach_the_diagram_view_after_loading() {
        use eframe::App as _;
        use std::time::{Duration, Instant};

        let mut browser = super::Browser::default();
        let mut frame = eframe::Frame::_new_kittest();
        for title in [
            "Sign in",
            "Cache hit or miss",
            "Replicate a review",
            "Wide labels and nested frames",
        ] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            browser
                .select_story(Some("Mermaid sequences"), Some(title))
                .unwrap();
            let start = Instant::now();
            loop {
                browser.logic(&ctx, &mut frame);
                let out = ctx.run_ui(egui::RawInput::default(), |ui| browser.ui(ui, &mut frame));
                let visible = out
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Sequence diagram"));
                out.drop_without_applying_deltas();
                if visible {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "no sequence diagram for {title}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn diagram_stories_paint_their_prepared_textures() {
        use std::time::{Duration, Instant};

        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let code = crate::ui::kit::phosphor_icon("code").unwrap().0.to_string();
        let stories = super::mermaid::diagrams();
        assert!(!stories.is_empty(), "the diagram gallery is missing");
        for story in stories {
            let mut state = (story.make)();
            let start = Instant::now();
            loop {
                state.logic(&ctx);
                let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    super::stage(ui, &story, state.as_mut());
                });
                let painted = out.shapes.iter().any(|shape| {
                    shape.shape.texture_id() != egui::TextureId::default()
                        && shape
                            .clip_rect
                            .intersects(shape.shape.visual_bounding_rect())
                });
                let toolbar = out
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == code));
                out.drop_without_applying_deltas();
                if painted {
                    assert!(!toolbar, "idle diagram shows controls");
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "{} did not draw a diagram",
                    story.name
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn every_story_paints_a_few_frames() {
        let stories = super::all();
        assert!(!stories.is_empty());
        let mut seen = std::collections::HashSet::new();
        for story in &stories {
            assert!(
                seen.insert((story.group, story.name)),
                "ambiguous CLI story {story:?}"
            );
            assert!(
                !story.tags.is_empty() && story.tags.iter().all(|tag| !tag.is_empty()),
                "missing tags for {story:?}"
            );
            assert!(
                story.path().all(|part| !part.trim().is_empty()),
                "empty folder in {story:?}"
            );
            super::run_story(story, 4);
        }
    }
}
