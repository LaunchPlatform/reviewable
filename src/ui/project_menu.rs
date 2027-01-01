//! Project switching and window preferences. The host owns the session and history.
use std::path::{Path, PathBuf};

use super::command_panel::{TabPlacement, pointer_placement};
use super::kit::{self, AnnotationKind, accent, action_label};
use super::shortcut::CommandKey;
use crate::settings::ThemeChoice;
use crate::shell::InternalPage;
use egui::{Align, AtomExt, Button, Layout, RichText, Ui};

pub(super) struct Header<'a> {
    pub root: Option<&'a Path>,
    pub branch: Option<&'a str>,
    pub recent: &'a [PathBuf],
    pub theme: ThemeChoice,
    pub document: Option<Document>,
    pub wrap: bool,
    pub sidebar: bool,
    pub tool_panels: Option<bool>,
    pub review: bool,
    pub nav: super::NavMode,
}

pub(super) enum Event {
    Browse,
    Reload,
    Recent(PathBuf),
    GoTo,
    Commands,
    Exit,
    Find,
    Search,
    Next,
    Previous,
    Comment,
    Ask,
    Edit(Edit, Option<Editor>),
    View(View),
    Zen,
    Fullscreen,
    Page(InternalPage, TabPlacement),
    Theme(ThemeChoice),
}

pub(super) fn show(ui: &mut Ui, props: &Header<'_>, initial: Option<Menu>) -> Option<Event> {
    let mut event = None;
    let editor = Editor::before_menu(ui);

    egui::containers::menu::MenuBar::new().ui(ui, |ui| {
        ui.set_min_height(32.);
        ui.spacing_mut().button_padding.x = 6.;
        event = headings(ui, props, initial, editor);
        if let Some(root) = props.root {
            let room = ui.available_width() - 136.;
            if room > 60. {
                ui.separator();
                let name = root
                    .file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy();
                let label = action_label(ui, "git-branch", &name, accent(ui));
                ui.allocate_ui(egui::vec2(room, 24.), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(label).truncate())
                            .on_hover_text(root.display().to_string());
                        if let Some(branch) = props.branch
                            && ui.available_width() > 40.
                        {
                            ui.add(egui::Label::new(RichText::new(branch).weak()).truncate())
                                .on_hover_text(branch);
                        }
                    });
                });
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
            if let Some(choice) = theme_menu(ui, props.theme) {
                event = Some(Event::Theme(choice));
            }
            let zen = props.nav == super::NavMode::Zen;
            if ui
                .add_enabled_ui(props.root.is_some(), |ui| {
                    super::kit::icon_button(ui, "corners-out", "Enter fullscreen (F)")
                        .on_disabled_hover_text("Open a workspace first")
                })
                .inner
                .clicked()
            {
                event = Some(Event::Fullscreen);
            }
            let key = CommandKey::current(ui.ctx()).zen_toggle();
            let color = if zen {
                accent(ui)
            } else {
                ui.visuals().strong_text_color()
            };
            if kit::choice::toggle(ui, zen.into(), action_label(ui, "frame-corners", "", color))
                .accessible_name("Zen mode")
                .on_hover_text(format!("Zen mode ({key})"))
                .clicked()
            {
                event = Some(Event::Zen);
            }
        });
    });
    event
}

fn headings(
    ui: &mut Ui,
    props: &Header<'_>,
    initial: Option<Menu>,
    editor: Option<Editor>,
) -> Option<Event> {
    let mut event = None;
    let headings = [
        (Menu::Project, "Project"),
        (Menu::Edit, "Edit"),
        (Menu::View, "View"),
    ];
    let responses = headings.map(|(kind, title)| {
        let (response, shown) = egui::containers::menu::MenuButton::new(title).ui(ui, |ui| {
            let choice = match kind {
                Menu::Project => menu(ui, props),
                Menu::Edit => edit(ui, props, editor),
                Menu::View => view(ui, props),
            };
            if choice.is_some() {
                // egui reports keyboard activation as a click without consuming the
                // key. The command palette must not accept its first row too.
                ui.input_mut(|input| {
                    input.events.retain(|e| {
                        !matches!(
                            e,
                            egui::Event::Key {
                                pressed: true,
                                key: egui::Key::Enter | egui::Key::Space,
                                ..
                            }
                        ) && !matches!(e,egui::Event::Text(text) if text==" ")
                    });
                });

                ui.close();
                event = choice;
            }
        });
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if shown.is_some() {
            ui.painter().hline(
                response.rect.x_range(),
                response.rect.bottom(),
                egui::Stroke::new(2., accent(ui)),
            );
        }

        response
    });
    let target = initial
        .and_then(|kind| headings.iter().position(|(menu, _)| *menu == kind))
        .or_else(|| {
            let index = responses.iter().position(|r| {
                egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(r))
            })?;
            let id = egui::Popup::default_response_id(&responses[index]);
            if !egui::containers::menu::MenuState::is_deepest_open_sub_menu(ui.ctx(), id) {
                return None;
            }
            if take_key(ui.ctx(), egui::Modifiers::NONE, egui::Key::ArrowRight) {
                Some((index + 1) % headings.len())
            } else if take_key(ui.ctx(), egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                Some((index + headings.len() - 1) % headings.len())
            } else {
                None
            }
        });
    if let Some(index) = target {
        let response = &responses[index];
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
        response.request_focus();
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(response));
        ui.ctx().request_repaint();
    }
    event
}

fn theme_menu(ui: &mut Ui, current: ThemeChoice) -> Option<ThemeChoice> {
    let (icon, title) = appearance(current);
    let trigger = super::kit::icon_button(ui, icon, &format!("Theme · {title}"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    egui::Popup::menu(&trigger)
        .align(egui::RectAlign::BOTTOM_END)
        .show(|ui| theme_choices(ui, current))
        .and_then(|response| response.inner)
}

fn appearance(choice: ThemeChoice) -> (&'static str, &'static str) {
    use ThemeChoice::{Dark, Light, System};
    match choice {
        System => ("monitor", "Match system"),
        Light => ("sun", "Light"),
        Dark => ("moon", "Dark"),
    }
}

fn theme_choices(ui: &mut Ui, current: ThemeChoice) -> Option<ThemeChoice> {
    use ThemeChoice::{Dark, Light, System};
    let mut change = None;
    ui.set_min_width(162.);
    ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
    ui.spacing_mut().interact_size.y = 30.;
    for choice in [System, Light, Dark] {
        let (icon, title) = appearance(choice);
        let active = current == choice;
        let label = action_label(ui, icon, title, ui.visuals().strong_text_color());
        let mut button = kit::choice::button(ui, active.into(), label);
        if active {
            button = button.shortcut_text("✓");
        }
        if ui.add(button).clicked() {
            change = (!active).then_some(choice);
            ui.close();
        }
    }

    change
}

fn menu(ui: &mut Ui, props: &Header<'_>) -> Option<Event> {
    let key = CommandKey::current(ui.ctx());
    setup(ui);
    let open = item(ui, "folder-open", "Open project…", key.open_project());
    let reload = item(
        ui,
        "arrows-clockwise",
        "Reload project",
        key.reload_project(),
    );
    let goto = item(ui, "magnifying-glass", "Go to file…", key.palette());
    if ui.add(open).clicked() {
        return Some(Event::Browse);
    }
    if ui.add_enabled(props.root.is_some(), reload).clicked() {
        return Some(Event::Reload);
    }
    if props.recent.iter().any(|p| Some(p.as_path()) != props.root) {
        let label = action_label(
            ui,
            "clock-counter-clockwise",
            "Recent projects",
            ui.visuals().strong_text_color(),
        );
        if let Some(event) = ui
            .menu_button(label, |ui| recent_menu(ui, props))
            .inner
            .flatten()
        {
            return Some(event);
        }
    }
    ui.separator();
    if ui.add(goto).clicked() {
        return Some(Event::GoTo);
    }
    let commands = item(
        ui,
        "terminal-window",
        "Command palette…",
        match key {
            CommandKey::Ctrl => "Ctrl+Shift+P",
            CommandKey::Cmd => "Cmd+Shift+P",
        },
    );
    if ui.add(commands).clicked() {
        return Some(Event::Commands);
    }
    ui.separator();
    for (page, title, shortcut) in [
        (InternalPage::ShellCommand, "Manage CLI", ""),
        (InternalPage::AiModels, "AI models…", ""),
        (InternalPage::Settings, "Settings", key.settings()),
    ] {
        let response = ui.add(item(ui, super::kit::page_icon(page), title, shortcut));
        if response.middle_clicked() {
            return Some(Event::Page(page, TabPlacement::NewTab));
        }
        if response.clicked() {
            return Some(Event::Page(page, pointer_placement(ui)));
        }
    }
    ui.separator();
    ui.add(item(ui, "sign-out", "Exit", ""))
        .clicked()
        .then_some(Event::Exit)
}

fn recent_menu(ui: &mut Ui, props: &Header<'_>) -> Option<Event> {
    setup(ui);
    let recent = props
        .recent
        .iter()
        .filter(|p| Some(p.as_path()) != props.root)
        .take(6);
    for path in recent {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let parent = path.parent().unwrap_or(Path::new(""));
        // Reserve the icon first, then truncate each line independently.
        let line = |text: &str, size, color| {
            RichText::new(text)
                .size(size)
                .color(color)
                .atom_max_width(ui.available_width())
                .atom_align(egui::Align2::LEFT_CENTER)
        };
        let lines = egui::ContainerAtom::new((
            line(&name, 14., ui.visuals().strong_text_color()),
            line(&parent.to_string_lossy(), 12., ui.visuals().text_color()),
        ))
        .direction(egui::Direction::TopDown)
        .gap(0.);
        let icon = action_label(ui, "git-branch", "", accent(ui));
        let button = Button::new((icon, lines.atom_shrink(true))).min_size(egui::vec2(0., 44.));
        let response = ui.add(kit::animated(button));
        // Nested text atoms aren't included in egui's automatic button label.
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(name.as_ref());
            node.set_description(path.to_string_lossy().as_ref());
        });
        let width = response.rect.width();
        if response
            .on_hover_ui(|ui| {
                ui.set_max_width(width);
                ui.add(egui::Label::new(path.display().to_string()).wrap());
            })
            .clicked()
        {
            return Some(Event::Recent(path.clone()));
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MarkdownView {
    Source,
    Rendered,
    Linked,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Document {
    pub mode: Option<super::DiffMode>,
    pub preview: Option<MarkdownView>,
    pub compose: bool,
    pub selection: bool,
    pub matches: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    Project,
    Edit,
    View,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

pub(super) fn take_key(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> bool {
    // InputState::consume_key also accepts extra Shift/Alt modifiers.
    ctx.input_mut(|input| {
        let pressed = input.events.iter().position(|event| {
            matches!(event, egui::Event::Key {
                pressed: true, key: actual, modifiers: held, ..
            } if *actual == key && held.matches_exact(modifiers))
        });
        let Some(index) = pressed else {
            return false;
        };
        input.events.remove(index);
        true
    })
}

/// A menu click blurs the text input and egui then collapses its selection.
#[derive(Clone, Copy)]
pub(super) struct Editor {
    id: egui::Id,
    range: Option<egui::text::CCursorRange>,
}

impl Editor {
    fn before_menu(ui: &Ui) -> Option<Self> {
        let key = ui.scope_id().with("menu-editor");
        if egui::Popup::is_any_open(ui.ctx())
            || ui.input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            return ui.data(|data| data.get_temp(key));
        }
        let editor = ui.memory(egui::Memory::focused).and_then(|id| {
            let state = egui::text_edit::TextEditState::load(ui.ctx(), id)?;
            Some(Self {
                id,
                range: state.cursor.char_range(),
            })
        });
        ui.data_mut(|data| {
            data.remove::<Self>(key);
            if let Some(editor) = editor {
                data.insert_temp(key, editor);
            }
        });
        editor
    }
}

impl Edit {
    pub(super) fn send(self, ctx: &egui::Context, editor: Editor) {
        // Dispatch on a clean frame so the menu click cannot steal focus back.
        if ctx.read_response(editor.id).is_none() {
            return;
        }
        let Some(mut state) = egui::text_edit::TextEditState::load(ctx, editor.id) else {
            return;
        };
        state.cursor.set_char_range(editor.range);
        state.store(ctx, editor.id);
        ctx.memory_mut(|mem| mem.request_focus(editor.id));
        let key = match self {
            Self::Cut => return ctx.send_viewport_cmd(egui::ViewportCommand::RequestCut),
            Self::Copy => return ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy),
            Self::Paste => return ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            Self::Undo => egui::Key::Z,
            Self::Redo => egui::Key::Y,
            Self::SelectAll => egui::Key::A,
        };
        // The editor paints after the header. Let TextEdit apply its own undo history.
        ctx.input_mut(|i| {
            i.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            });
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View {
    Layout(super::DiffMode),
    Preview,
    Linked,
    Wrap,
    Sidebar,
    ToolPanels,
}

impl View {
    fn binding(self) -> (egui::Key, &'static str) {
        use super::DiffMode;
        use egui::Key;
        match self {
            Self::Layout(DiffMode::Unified) => (Key::Num1, "Alt+1"),
            Self::Layout(DiffMode::Split) => (Key::Num2, "Alt+2"),
            Self::Preview => (Key::Num3, "Alt+3"),
            Self::Linked => (Key::Num4, "Alt+4"),
            Self::Wrap => (Key::W, "Alt+W"),
            Self::Sidebar => (Key::S, "Alt+S"),
            Self::ToolPanels => (Key::C, "Alt+C"),
        }
    }

    pub(super) fn shortcut(ctx: &egui::Context) -> Option<Self> {
        use super::DiffMode;
        let options = [
            Self::Layout(DiffMode::Unified),
            Self::Layout(DiffMode::Split),
            Self::Preview,
            Self::Linked,
            Self::Wrap,
            Self::Sidebar,
            Self::ToolPanels,
        ];
        ctx.input_mut(|i| {
            let mut action = None;
            i.events.retain(|ev| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } = ev
                else {
                    return true;
                };
                if *modifiers != egui::Modifiers::ALT {
                    return true;
                }
                let Some(view) = options.into_iter().find(|v| v.binding().0 == *key) else {
                    return true;
                };
                if !repeat {
                    action = Some(view);
                }
                false
            });
            action
        })
    }
}

fn setup(ui: &mut Ui) {
    ui.set_width(282.);
    ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
    ui.spacing_mut().interact_size.y = 30.;
}

fn item<H: egui::IntoAtoms<'static>>(
    ui: &Ui,
    icon: &str,
    label: &str,
    hint: H,
) -> impl egui::Widget + use<H> {
    kit::animated(
        Button::new(action_label(
            ui,
            icon,
            label,
            ui.visuals().strong_text_color(),
        ))
        .shortcut_text(hint),
    )
}

fn edit(ui: &mut Ui, props: &Header<'_>, editor: Option<Editor>) -> Option<Event> {
    setup(ui);
    let key = CommandKey::current(ui.ctx());
    let selected = editor
        .and_then(|e| e.range)
        .is_some_and(|range| !range.is_empty());
    let editing = editor.is_some();
    let code = props.document;
    let source = code.is_some_and(|d| !d.previewing());
    for (action, icon, title, hint, enabled) in [
        (Edit::Undo, "arrow-u-up-left", "Undo", "Z", editing),
        (Edit::Redo, "arrow-u-up-right", "Redo", "Y", editing),
        (Edit::Cut, "scissors", "Cut", "X", selected),
        (
            Edit::Copy,
            "copy",
            "Copy",
            "C",
            if editing {
                selected
            } else {
                code.is_some_and(|d| d.selection)
            },
        ),
        (Edit::Paste, "clipboard", "Paste", "V", editing),
        (
            Edit::SelectAll,
            "selection-all",
            "Select all",
            "A",
            editing || source,
        ),
    ] {
        if action == Edit::Cut {
            ui.separator();
        }
        let button = item(ui, icon, title, format!("{}+{hint}", key.name()));
        if ui.add_enabled(enabled, button).clicked() {
            return Some(Event::Edit(action, editor));
        }
    }
    ui.separator();
    let find = if props.nav == super::NavMode::Zen && key == CommandKey::Ctrl {
        ""
    } else {
        key.find()
    };
    for (event, icon, title, hint, enabled) in [
        (
            Event::Find,
            "magnifying-glass",
            "Find in file…",
            find,
            code.is_some(),
        ),
        (
            Event::Search,
            "list-magnifying-glass",
            "Search in project…",
            key.project_search(),
            props.root.is_some() || props.review,
        ),
        (
            Event::Next,
            "arrow-down",
            "Find next",
            "F3",
            code.is_some_and(|d| d.matches),
        ),
        (
            Event::Previous,
            "arrow-up",
            "Find previous",
            "Shift+F3",
            code.is_some_and(|d| d.matches),
        ),
    ] {
        if ui
            .add_enabled(enabled, item(ui, icon, title, hint))
            .clicked()
        {
            return Some(event);
        }
    }
    if props.nav == super::NavMode::Zen {
        ui.separator();
        let compose = source && code.is_some_and(|d| d.compose);
        for (kind, title, shortcut, event) in [
            (AnnotationKind::Review, "Comment…", "C", Event::Comment),
            (AnnotationKind::Ai, "Ask AI…", "A", Event::Ask),
        ] {
            let button = Button::new(kind.marker(ui, title)).shortcut_text(shortcut);
            if ui.add_enabled(compose, kit::animated(button)).clicked() {
                return Some(event);
            }
        }
    }
    None
}

fn view(ui: &mut Ui, props: &Header<'_>) -> Option<Event> {
    use super::DiffMode;
    setup(ui);
    let label = |ui: &Ui, icon: &str, title: &str, checked: bool| {
        let mark = RichText::new("✓").color(if checked {
            accent(ui)
        } else {
            egui::Color32::TRANSPARENT
        });
        (
            mark,
            action_label(ui, icon, title, ui.visuals().strong_text_color()),
        )
    };
    let mode = props.document.and_then(|d| d.mode);
    let preview = props.document.and_then(|d| d.preview);
    let source = !props.document.is_some_and(Document::previewing);
    let linked = preview == Some(MarkdownView::Linked);
    let zen = props.nav == super::NavMode::Zen;
    for (action, icon, title, active, enabled) in [
        (
            View::Layout(DiffMode::Unified),
            "rows",
            "Unified diff",
            source && mode == Some(DiffMode::Unified),
            mode.is_some(),
        ),
        (
            View::Layout(DiffMode::Split),
            "columns",
            "Split diff",
            source && mode == Some(DiffMode::Split),
            mode.is_some(),
        ),
        (
            View::Preview,
            "eye",
            "Preview",
            preview == Some(MarkdownView::Rendered),
            preview.is_some(),
        ),
        (
            View::Linked,
            "code",
            "Source + Preview",
            linked,
            mode.is_some() && preview.is_some(),
        ),
        (
            View::Wrap,
            "arrow-bend-down-left",
            "Word wrap",
            props.wrap,
            source,
        ),
        (
            View::Sidebar,
            "sidebar-simple",
            "Show sidebar",
            props.sidebar,
            true,
        ),
        (
            View::ToolPanels,
            "sidebar",
            "Show tool panels",
            props.tool_panels == Some(true),
            props.tool_panels.is_some(),
        ),
    ] {
        if action == View::Linked && !enabled {
            continue;
        }
        if action == View::Wrap {
            ui.separator();
        }
        let button = Button::new(label(ui, icon, title, active)).shortcut_text(action.binding().1);
        if ui.add_enabled(enabled, kit::animated(button)).clicked() {
            return Some(Event::View(action));
        }
    }
    ui.separator();
    if ui
        .add(kit::animated(
            Button::new(label(ui, "frame-corners", "Zen mode", zen)).shortcut_text("Alt+Z"),
        ))
        .clicked()
    {
        return Some(Event::Zen);
    }
    if ui
        .add_enabled(
            props.root.is_some(),
            kit::animated(
                Button::new(label(ui, "corners-out", "Fullscreen", false)).shortcut_text("F"),
            ),
        )
        .clicked()
    {
        return Some(Event::Fullscreen);
    }
    ui.separator();
    ui.menu_button(label(ui, "monitor", "Theme", false), |ui| {
        theme_choices(ui, props.theme)
    })
    .inner
    .flatten()
    .map(Event::Theme)
}
impl Document {
    pub(super) fn markdown_mode(self) -> Option<crate::settings::MarkdownMode> {
        use crate::settings::MarkdownMode;
        let mode = self.mode?;
        Some(match self.preview? {
            MarkdownView::Rendered => MarkdownMode::Preview,
            MarkdownView::Linked => MarkdownMode::Linked,
            MarkdownView::Source if mode == super::DiffMode::Split => MarkdownMode::Split,
            MarkdownView::Source => MarkdownMode::Unified,
        })
    }

    pub(super) fn previewing(self) -> bool {
        matches!(
            self.preview,
            Some(MarkdownView::Linked | MarkdownView::Rendered)
        )
    }

    pub(super) fn capture(
        center: &super::SourceDocument,
        mode: super::DiffMode,
        code: &super::CodeState,
        search: &super::app::find_bar::DocumentFind,
    ) -> Option<Self> {
        if matches!(center, super::SourceDocument::None)
            || matches!(center,super::SourceDocument::Diff{parsed,..} if parsed.lines.is_empty())
        {
            return None;
        }
        let active = code.preview.active(center);
        Some(Self {
            preview: super::pulls::file_preview::Preview::supported(center).then_some(if !active {
                MarkdownView::Source
            } else if code.preview.linked {
                MarkdownView::Linked
            } else {
                MarkdownView::Rendered
            }),
            compose: false,
            mode: matches!(center, super::SourceDocument::Diff { .. }).then_some(mode),
            selection: !active && code.selection.is_some_and(|s| s.anchor != s.head),
            matches: !active
                && search.find.is_open()
                && search
                    .find_cache
                    .as_ref()
                    .is_some_and(|c| !c.matches.hits.is_empty()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_recent_paths_keep_the_same_menu_size() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let measure = |path: PathBuf, long_name, long_parent| {
            let mut size = egui::Vec2::ZERO;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    recent_menu(
                        ui,
                        &Header {
                            root: None,
                            branch: None,
                            recent: std::slice::from_ref(&path),
                            theme: ThemeChoice::System,
                            document: None,
                            wrap: false,
                            sidebar: true,
                            tool_panels: None,
                            review: false,
                            nav: crate::ui::NavMode::Off,
                        },
                    );
                    size = ui.min_size();
                });
            });
            let check_line = |label: &str, elided: bool| {
                assert!(
                    output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Text(text)
                        if text.galley.text() == label && text.galley.rows.len() == 1
                            && text.galley.elided == elided
                    )),
                    "expected one line for {label} (elided={elided})"
                );
            };
            check_line(
                &path.file_name().expect("project").to_string_lossy(),
                long_name,
            );
            check_line(
                &path.parent().expect("parent").to_string_lossy(),
                long_parent,
            );
            output.drop_without_applying_deltas();
            size
        };
        let expected = measure("work/cli".into(), false, false);
        let parent = Path::new(r"\\wsl.localhost\NixOS\home\ada\workspace\projects\beanhub");
        assert_eq!(measure(parent.join("beanhub-cli"), false, true), expected);
        assert_eq!(
            measure(Path::new("work").join("project".repeat(12)), true, false),
            expected
        );
    }
}
