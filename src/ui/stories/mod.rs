//! Component stories: each public widget drawn alone, with no repository and no review shell.
//!
//! A [`Story`] names one fixture and builds its state. [`all`] is the registry the
//! `storybook` binary lists and the test below paints. Add a story by writing a
//! [`StoryState`] next to the component's other stories and listing it in [`all`].

mod about;
mod ai;
mod annotations;
mod call_path;
mod cli_install;
mod colors;
mod command_panel;
mod commits;
mod context;
mod drop_overlay;
mod find;
mod folder_picker;
mod github;
mod global_search;
mod hover_toolbar;
mod markdown;
mod mermaid;
mod minimap;
mod nav;

mod progress;
mod project_menu;
mod pulls;
mod references;
mod settings;
mod sidebar;
mod sticky_scope;
mod tab_bar;
mod trust;

const COPY_STORY: Story = Story {
    group: "Foundations",
    name: "Copy selected text",
    make: || Box::new(CopyStory("Please review the updated summary.".into())),
};

struct CopyStory(String);

impl StoryState for CopyStory {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Select a few words and right-click to copy them.");
        ui.label("Select different words in the same line and copy again, then try both lines.");
        ui.add_space(12.);
        ui.text_edit_multiline(&mut self.0);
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
    /// Section heading that groups related stories in the sidebar.
    pub group: &'static str,
    /// Display name of this story within its group.
    pub name: &'static str,
    /// Factory that constructs a fresh [`StoryState`] instance.
    pub make: fn() -> Box<dyn StoryState>,
}

impl Story {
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
        self.group.eq_ignore_ascii_case(name) || self.category().eq_ignore_ascii_case(name)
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

/// Every story, in the order the browser lists them. Groups stay contiguous.
pub fn all() -> Vec<Story> {
    [
        sidebar::stories(),
        project_menu::stories(),
        pulls::stories(),
        markdown::stories(),
        mermaid::sequences(),
        mermaid::diagrams(),
        commits::stories(),
        global_search::stories(),
        tab_bar::stories(),
        minimap::stories(),
        command_panel::stories(),
        find::stories(),
        nav::stories(),
        hover_toolbar::stories(),
        sticky_scope::stories(),
        context::stories(),
        call_path::stories(),
        references::stories(),
        annotations::stories(),
        annotations::context::stories(),
        folder_picker::stories(),
        drop_overlay::stories(),
        progress::stories(),
        cli_install::stories(),
        about::stories(),
        github::stories(),
        settings::stories(),
        ai::stories(),
        trust::stories(),
        vec![colors::STORY, COPY_STORY],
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
    ui.heading(story.name);
    ui.add_space(12.0);
    ui.push_id((story.group, story.name), |ui| {
        // Floating story windows must stay inside the stage, clear of the story list.
        ui.shrink_clip_rect(ui.available_rect_before_wrap());
        state.ui(ui);
    });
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
        "Sidebar" => "sidebar",
        "Project menu" => "list",
        "Pull requests" => "git-pull-request",
        "Markdown" => "markdown-logo",
        "Mermaid sequences" => "arrows-left-right",
        "PR stack" => "stack-simple",
        "PR stack pages" => "browsers",
        "PR changes" => "git-diff",
        "PR actions" => "git-merge",
        "PR review" => "chat-circle-text",
        "PR review status" => "checks",
        "Mermaid flows" => "flow-arrow",
        "Mermaid models" => "tree-structure",
        "Mermaid planning" => "calendar-blank",
        "Mermaid charts" => "chart-bar",
        "Mermaid maps" => "graph",
        "Type hover" => "text-t",
        "Diff annotations" => "chat-centered-dots",
        "Annotation diagrams" => "shapes",
        "Git view" => "git-branch",
        "Global search" => "globe",
        "Tab bar" => "tabs",
        "Mini-map" => "map-trifold",
        "Command panel" => "command",
        "Find bar" => "magnifying-glass",
        "Navigation map" => "compass",
        "Hover toolbar" => "cursor",
        "Sticky scopes" => "push-pin",
        "Symbol inspection" => "brackets-curly",
        "Call path" => "path",
        "References" => "link",
        "Code annotations" => "chat-text",
        "Context" => "stack",
        "Folder picker" => "folder-open",
        "Drop overlay" => "download-simple",
        "Progress" => "spinner-gap",
        "CLI installer" => "terminal-window",
        "About" => "info",
        "GitHub" => "github-logo",
        "Settings" => "gear",
        "Trust" => "shield-check",
        "Foundations" => "palette",
        _ => "squares-four",
    }
}

/// The storybook window: a story list on the left, the selected story on the right.
pub struct Browser {
    stories: Vec<Story>,
    query: String,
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
        Self {
            query: String::new(),
            visible: (0..stories.len()).collect(),
            stories,
            selected: 0,
            reveal_selection: false,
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
        self.select(index);
        self.reveal_selection = true;
        Ok(())
    }

    fn filter(&mut self) {
        use super::command_panel::rank_label;
        let query = self.query.trim();
        self.visible.clear();
        for (index, story) in self.stories.iter().enumerate() {
            // Each word can match either label, but never straddles the boundary.
            if query.split_whitespace().all(|word| {
                rank_label(story.group, word).is_some()
                    || rank_label(story.name, word).is_some()
                    || (story.category() != story.group
                        && rank_label(story.category(), word).is_some())
            }) {
                self.visible.push(index);
            }
        }
        self.reveal_selection = query.is_empty();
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
            .exact_size(240.0)
            .resizable(false)
            .show(ui, |ui| {
                ui.heading("Components");
                let mut scroll = egui::ScrollArea::vertical();
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Search components and stories")
                        .desired_width(f32::INFINITY),
                );
                let escape = search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
                // Preview shortcuts also read raw key presses, even when a text edit has focus.
                if search.has_focus() || search.lost_focus() {
                    ui.input_mut(|input| {
                        input.events.retain(|event| {
                            !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_))
                        });
                    });
                }
                if escape {
                    self.query.clear();
                }
                if search.changed() || escape {
                    self.filter();
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                scroll.show(ui, |ui| {
                    if self.visible.is_empty() {
                        ui.weak("No matching stories");
                    }
                    let mut group = "";
                    for &index in &self.visible {
                        let story = self.stories[index];
                        if story.group != group {
                            group = story.group;
                            ui.add_space(8.0);
                            ui.label(super::review::thread::icon_label(
                                ui,
                                group_icon(group),
                                group,
                                ui.visuals().strong_text_color(),
                            ));
                            ui.add_space(4.0);
                        }
                        let response = ui.selectable_label(self.selected == index, story.name);
                        if self.reveal_selection && self.selected == index {
                            response
                                .scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                            self.reveal_selection = false;
                        }
                        if response.clicked() {
                            picked = Some(index);
                        }
                    }
                });
            });
        if let Some(index) = picked {
            self.select(index);
        }
        let story = self.stories[self.selected];
        egui::CentralPanel::default_margins()
            .frame(egui::Frame::central_panel(ui.style()).inner_margin(16))
            .show(ui, |ui| stage(ui, &story, self.state.as_mut()));
        super::copy_menu::show(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    fn click(ctx: &egui::Context, browser: &mut super::Browser, label: &str) {
        use eframe::App as _;
        let mut frame = eframe::Frame::_new_kittest();
        let mut pos = egui::Pos2::ZERO;
        for step in 0..6 {
            let events = match step {
                3 => vec![egui::Event::PointerMoved(pos)],
                4 | 5 => vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 4,
                    modifiers: egui::Modifiers::NONE,
                }],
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
                            if t.galley.text() == label && (t.pos.x < 240. || t.pos.y < 36.) =>
                        {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .expect("visible Storybook control");
            }
            output.drop_without_applying_deltas();
        }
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

    #[test]
    fn fuzzy_search_filters_groups_and_titles_without_replacing_the_preview() {
        use eframe::App as _;
        let mut browser = super::Browser::default();
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let send = |browser: &mut super::Browser, key, text: &str| {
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
        };
        click(&ctx, &mut browser, "Search components and stories");
        send(&mut browser, egui::Key::M, "mrgdpr stk PLLRQ");
        assert_eq!(browser.visible.len(), 1);
        assert_eq!(browser.selected, 0);
        click(&ctx, &mut browser, "Merged PR stack");
        assert_eq!(browser.stories[browser.selected].name, "Merged PR stack");
        click(&ctx, &mut browser, "mrgdpr stk PLLRQ");
        send(&mut browser, egui::Key::Z, "zzzzzzzz");
        assert_eq!(browser.visible, Vec::<usize>::new());
        send(&mut browser, egui::Key::Escape, "");
        assert_eq!(browser.visible.len(), browser.stories.len());
        assert_eq!(browser.stories[browser.selected].name, "Merged PR stack");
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
        for index in 1..browser.stories.len() {
            browser.select(index);
            let label = browser.stories[0].name;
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
            .select_story(Some("Global search"), Some("No repository"))
            .unwrap();
        assert_eq!(browser.stories[browser.selected].group, "Global search");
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
                span > size.x - 320.,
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
        let mut seen: Vec<&str> = Vec::new();
        for story in &stories {
            if seen.last() != Some(&story.group) {
                assert!(
                    !seen.contains(&story.group),
                    "{} stories are split in the list",
                    story.group
                );
                seen.push(story.group);
            }
            super::run_story(story, 4);
        }
    }
}
