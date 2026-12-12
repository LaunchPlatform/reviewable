//! Component events to `Cmd`. Components report what the user did; this is the
//! only place that turns those reports into review-window commands.

use crate::diff::DiffLine;
use crate::diff::HunkMark;
use crate::diff::UnifiedModel;
use crate::shell::file_click_opens_new_tab;
use crate::ui::Center;
use crate::ui::Cmd;
use crate::ui::Hover;
use crate::ui::Session;
use crate::ui::app::FolderBrowse;
use crate::ui::explain::ExplainEvent;
use crate::ui::explain::ExplainProps;
use crate::ui::explain::ExplainRepo;
use crate::ui::explain::ExplainUiState;
use crate::ui::folder_picker::FolderPickerEvent;
use crate::ui::folder_picker::FolderPickerProps;
use crate::ui::hover_toolbar::HoverToolbarEvent;
use crate::ui::hover_toolbar::HoverToolbarProps;
use crate::ui::hunk_bar::HunkBarProps;
use crate::ui::notes::NotesEvent;
use crate::ui::sidebar::BranchEvent;
use crate::ui::sidebar::BranchProps;
use crate::ui::sidebar::SideTab;
use crate::ui::sidebar::SidebarEvent;
use crate::ui::sidebar::SidebarProps;
use crate::ui::sidebar::SidebarRepo;
use crate::ui::tab_bar::TabBarEvent;
use crate::ui::tab_bar::TabBarLabels;

/// Draws the hunk bar for `lines` and queues the reveal it asks for.
pub(in crate::ui) fn hunk_bar(
    ui: &mut egui::Ui,
    lines: &[DiffLine],
    current: u32,
    layout: crate::diff::DiffLayout,
    cmds: &mut Vec<Cmd>,
) {
    let marks = crate::diff::hunk_marks(lines);
    let Some(props) = HunkBarProps::new(&marks, current) else {
        return;
    };
    let Some(event) = crate::ui::hunk_bar::show(ui, &props) else {
        return;
    };
    if let Some(mark) = event.target(&marks, current) {
        let unified =
            (layout == crate::diff::DiffLayout::Unified).then(|| crate::diff::unified_model(lines));
        cmds.push(hunk_reveal(mark, layout, unified.as_ref()));
    }
}

/// Draws the toolbar for an open hover and returns its rect for the next frame.
pub(in crate::ui) fn hover_toolbar(
    ui: &egui::Ui,
    hover: Option<&Hover>,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    let hover = hover?;
    let props = HoverToolbarProps {
        token: hover.token,
        previous: hover.bar,
        actions: hover.toolbar,
    };
    let report = crate::ui::hover_toolbar::show(ui, &props);
    match report.event {
        Some(HoverToolbarEvent::CallPath) => cmds.push(Cmd::CallPath {
            name: hover.name.clone(),
            file: hover.file.clone(),
            line: hover.line,
            explain: hover.explain,
        }),
        Some(HoverToolbarEvent::References) => cmds.push(Cmd::References {
            name: hover.name.clone(),
            file: hover.file.clone(),
            line: hover.line,
            column: hover.column,
            role: hover.role,
            explain: hover.explain,
        }),
        None => {}
    }
    Some(report.rect)
}

/// Draws the open folder picker. Its listing was read when the folder changed.
pub(in crate::ui) fn folder_picker(
    ui: &egui::Ui,
    browse: Option<&FolderBrowse>,
    cmds: &mut Vec<Cmd>,
) {
    let Some(browse) = browse else {
        return;
    };
    let props = FolderPickerProps {
        current: &browse.dir,
        listing: &browse.listing,
    };
    let Some(event) = crate::ui::folder_picker::show(ui, &props) else {
        return;
    };
    cmds.push(match event {
        FolderPickerEvent::Up => Cmd::PickerUp,
        FolderPickerEvent::Enter(dir) => Cmd::PickerEnter(dir),
        FolderPickerEvent::Choose => Cmd::PickerChoose,
        FolderPickerEvent::Close => Cmd::PickerClose,
    });
}

/// Draws the history buttons and tabs. The strip itself decides where each step goes.
pub(in crate::ui) fn tab_bar(
    ui: &mut egui::Ui,
    tabs: &crate::shell::TabStrip,
    cmds: &mut Vec<Cmd>,
) {
    let labels = TabBarLabels::of(tabs);
    let props = labels.props(tabs);
    let Some(event) = crate::ui::tab_bar::show(ui, &props) else {
        return;
    };
    cmds.push(match event {
        TabBarEvent::Back => Cmd::Back,
        TabBarEvent::Forward => Cmd::Forward,
        TabBarEvent::Earlier(index) => Cmd::SelectEarlier(index),
        TabBarEvent::Later(index) => Cmd::SelectLater(index),
        TabBarEvent::Select(index) => Cmd::SelectTab(index),
        TabBarEvent::Close(index) => Cmd::CloseTab(index),
    });
}

/// Draws the changed-file list or the file tree for the open repository.
pub(in crate::ui) fn sidebar(
    ui: &mut egui::Ui,
    tab: SideTab,
    session: Option<&Session>,
    cmds: &mut Vec<Cmd>,
) {
    let props = SidebarProps {
        tab,
        repo: session.map(|session| SidebarRepo {
            review: &session.review_branch,
            base: &session.base_branch,
            changes: &session.changes,
            tree: &session.tree,
            selected: super::selected_path(session),
        }),
    };
    let Some(event) = crate::ui::sidebar::show(ui, &props) else {
        return;
    };
    cmds.push(match event {
        SidebarEvent::Tab(tab) => Cmd::SideTab(tab),
        SidebarEvent::Change { path, command } => {
            let modifiers = if command {
                crate::shell::ClickModifiers::CtrlOrCmd
            } else {
                crate::shell::ClickModifiers::None
            };
            Cmd::Change {
                path,
                new_tab: file_click_opens_new_tab(modifiers),
            }
        }
        SidebarEvent::File { path, command } => {
            let modifiers = if command {
                crate::shell::ClickModifiers::CtrlOrCmd
            } else {
                crate::shell::ClickModifiers::None
            };
            Cmd::File {
                path,
                new_tab: file_click_opens_new_tab(modifiers),
            }
        }
    });
}

/// Draws the Review and Base pickers in the top bar.
pub(in crate::ui) fn branches(ui: &mut egui::Ui, session: &Session, cmds: &mut Vec<Cmd>) {
    let props = BranchProps {
        branches: &session.branches,
        review: &session.review_branch,
        base: &session.base_branch,
        default: &session.default_branch,
    };
    for event in crate::ui::sidebar::show_branches(ui, &props) {
        cmds.push(match event {
            BranchEvent::Review(branch) => Cmd::Review(branch),
            BranchEvent::Base(branch) => Cmd::Base(branch),
        });
    }
}

/// Draws the Explain panel. Its own events apply to `state` at once, so the rest
/// of the frame lays out with them. Returns the graph node under the pointer.
pub(in crate::ui) fn explain(
    ui: &mut egui::Ui,
    state: &mut ExplainUiState,
    session: Option<&Session>,
    editor_symbol: Option<&str>,
    cmds: &mut Vec<Cmd>,
) -> Option<String> {
    let props = ExplainProps {
        repo: session.map(|session| ExplainRepo {
            panes: &session.explain,
            index: &session.index,
            index_ready: session.index_ready,
            diff: match &session.center {
                Center::Diff { path, parsed, .. } => Some((path.as_str(), parsed.lines.as_slice())),
                _ => None,
            },
        }),
        editor_symbol,
    };
    let report = crate::ui::explain::show(ui, *state, &props);
    for event in report.events {
        if state.on_event(&event) {
            continue;
        }
        match event {
            ExplainEvent::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            } => cmds.push(Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            }),
            ExplainEvent::OpenReference {
                path,
                line,
                start_col,
                end_col,
                name,
                address,
                pane: _,
            } => cmds.push(Cmd::OpenReference {
                path,
                line,
                start_col,
                end_col,
                name,
                address,
            }),
            ExplainEvent::ShowReferences {
                name,
                file,
                line,
                pane,
            } => cmds.push(Cmd::References {
                name,
                file,
                line,
                column: None,
                role: crate::symbols::NameRole::Value,
                explain: Some(pane),
            }),
            ExplainEvent::ShowCallPath {
                name,
                file,
                line,
                pane,
            } => cmds.push(Cmd::CallPath {
                name,
                file,
                line,
                explain: Some(pane),
            }),
            ExplainEvent::CycleEdge { from, to, pane } => {
                cmds.push(Cmd::CycleEdge { from, to, pane });
            }
            ExplainEvent::Hide
            | ExplainEvent::Expand
            | ExplainEvent::Restore
            | ExplainEvent::StackRatio(_) => {}
        }
    }
    report.node_hover
}

/// Draws the open notes list.
pub(in crate::ui) fn notes_window(
    ui: &egui::Ui,
    notes: &[crate::shell::Note],
    cmds: &mut Vec<Cmd>,
) {
    for event in crate::ui::notes::notes_window(ui, notes) {
        cmds.push(match event {
            NotesEvent::MarkSubmitted(index) => Cmd::MarkSubmitted(index),
            NotesEvent::Close => Cmd::CloseNotes,
        });
    }
}

/// Scroll target for one hunk. `row` is a 1-based viewport row. The source
/// line is only the button identity and, in split, the pulsed gutter number.
pub(in crate::ui) fn hunk_reveal(
    mark: &HunkMark,
    layout: crate::diff::DiffLayout,
    unified: Option<&UnifiedModel<'_>>,
) -> Cmd {
    let nav = if layout == crate::diff::DiffLayout::Split {
        Some(mark.line)
    } else {
        unified
            .and_then(|model| model.rows.get(mark.unified_row))
            .and_then(|row| row.new_no)
    };
    Cmd::RevealHunk {
        line: mark.line,
        row: crate::diff::hunk_scroll_row(mark, layout),
        nav,
    }
}
