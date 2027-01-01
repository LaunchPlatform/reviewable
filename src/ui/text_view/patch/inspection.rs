//! Route shared editor interactions to the two comparison blobs only.
use super::{ComparisonIndexes, PatchNavigation, PatchState};
use crate::symbols::{ReferenceLookup, SymbolIndex, SymbolMark};
use crate::ui::ai::widgets::ToolTab;
use crate::ui::{
    Cmd, CursorInfo, EdgeCursor, Hover, IdentHit, SourceDocument, SymbolPin, app, call_path,
    inspection::{self as panel, InspectionEvent, InspectionSource},
    text_view::DragState,
    tool_dock::ToolDockState,
};

#[derive(Default)]
pub(super) struct Interactions {
    pub(super) hover: Option<Hover>,
    pub(super) pins: Vec<SymbolPin>,
    pub(super) occurrence: Option<String>,
    pub(super) editor_symbol: Option<String>,
    edges: [Option<EdgeCursor>; 2],
    reveal_panel: bool,
    reference_jump: Option<crate::shell::PullFile>,
}

impl ComparisonIndexes {
    pub(super) fn source<'a>(
        &'a self,
        pane: InspectionSource,
        path: &'a str,
    ) -> (&'a SymbolIndex, &'a str) {
        match pane {
            InspectionSource::After | InspectionSource::File => (&self.after, path),
            InspectionSource::Before => (&self.before, &self.before_path),
        }
    }
}

impl Interactions {
    pub(super) fn marks(&self, indexes: &ComparisonIndexes) -> Vec<SymbolMark> {
        let Some(h) = &self.hover else {
            return Vec::new();
        };
        let (Some(line), Some(column)) = (h.line, h.column) else {
            return Vec::new();
        };
        let (index, file) = indexes.source(
            h.inspection_source.unwrap_or(InspectionSource::After),
            &h.file,
        );
        index.occurrence_marks(file, line, column, &h.name)
    }
}

impl PatchState {
    // One action per frame. A new tab must leave the source untouched,
    // even if the editor and Context both emitted a jump during this paint.
    pub(in crate::ui) fn request_navigation(&mut self, request: PatchNavigation) -> bool {
        if self
            .navigation
            .as_ref()
            .is_some_and(|pending| pending.priority() > request.priority())
        {
            return false;
        }
        self.cancel_navigation();
        self.navigation = Some(request);
        true
    }

    pub(in crate::ui) fn cancel_navigation(&mut self) {
        match self.navigation.take() {
            Some(PatchNavigation::InPlace { .. }) => self.jump = None,
            Some(PatchNavigation::File { .. }) => self.interactions.reference_jump = None,
            _ => {}
        }
    }

    pub(super) fn definition(
        &mut self,
        current: &str,
        pane: InspectionSource,
        symbol: &crate::symbols::Symbol,
        target: crate::ui::tabs::TabTarget,
        from: Option<u32>,
    ) {
        let (index, _) = self.indexes.source(pane, current);
        let line = index
            .definition_mark(&symbol.address)
            .map_or(symbol.start_line, |mark| mark.line);
        let path = symbol.path.as_str();
        if matches!(target, crate::ui::tabs::TabTarget::NewTab) {
            self.request_navigation(PatchNavigation::DefinitionTab(
                pane,
                crate::shell::PullFile {
                    path: path.into(),
                    line,
                    span: None,
                },
            ));
        } else {
            self.go_to(current, pane, path, line, None, from);
        }
    }
    pub(super) fn go_to(
        &mut self,
        current: &str,
        pane: InspectionSource,
        path: &str,
        line: u32,
        span: Option<(usize, usize)>,
        from: Option<u32>,
    ) {
        if pane != InspectionSource::Before && current != path {
            self.request_navigation(PatchNavigation::File {
                from,
                file: crate::shell::PullFile {
                    path: path.into(),
                    line,
                    span,
                },
            });
        } else {
            self.jump_locally(super::Jump { pane, line, span }, from);
        }
    }

    pub(super) fn jump_locally(&mut self, jump: super::Jump, from: Option<u32>) {
        if self.request_navigation(PatchNavigation::InPlace { jump, from }) {
            self.jump = Some(jump);
        }
    }

    pub(in crate::ui) fn take_inspection_request(&mut self) -> bool {
        std::mem::take(&mut self.interactions.reveal_panel)
    }

    pub(super) fn interact(
        &mut self,
        ui: &egui::Ui,
        center: &SourceDocument,
        path: &str,
        hit: Option<IdentHit>,
        cmds: &mut Vec<Cmd>,
    ) {
        let actions = &mut self.interactions;
        app::place_hover(&self.code, &mut actions.hover, Some(path));
        let drag = if self.code.selection.as_ref().is_some_and(|s| s.dragging) {
            DragState::Dragging
        } else {
            DragState::Idle
        };
        let hover_hit = hit.as_ref().map(|h| {
            let (index, file) = self
                .indexes
                .source(h.inspection_source.unwrap_or(InspectionSource::After), path);
            app::hover_hit(h, app::toolbar_offers(index, file, h))
        });
        actions.editor_symbol = hit.as_ref().and_then(|h| {
            let (index, file) = self
                .indexes
                .source(h.inspection_source.unwrap_or(InspectionSource::After), path);
            index.symbol_address(file, h.line?, h.column?, &h.name)
        });
        let interactive = self.interactive.upgrade();
        let client = hit.as_ref().and_then(|h| {
            crate::ui::type_hover::client_for(
                Some(&self.indexes.after),
                interactive.as_ref(),
                &h.file,
            )
        });
        app::update_hover_toolbar(
            ui,
            &mut self.code,
            &mut actions.hover,
            crate::ui::type_hover::Source {
                index: Some(&self.indexes.after),
                phase: self.phase,
                interactive: interactive.as_ref(),
            },
            hover_hit,
            drag,
            cmds,
        );
        app::apply_menu(&mut self.code, &mut actions.pins, Some(center), cmds);
        self.inspect(
            ui,
            path,
            hit.filter(|h| !crate::ui::type_hover::shortcut(ui, h, client)),
        );
        for cmd in cmds.iter() {
            if self.symbol_action(cmd, path) {
                ui.ctx().request_repaint();
            }
        }
    }

    fn symbol_action(&mut self, cmd: &Cmd, path: &str) -> bool {
        if let Cmd::TypeDefinition(target) = cmd {
            if let Some(view) = crate::shell::ViewSnapshot::dependency(target) {
                self.request_navigation(PatchNavigation::Dependency(Box::new(view)));
            } else {
                let from = self.code.type_hover.as_ref().map(|pending| pending.line);
                self.go_to(
                    path,
                    InspectionSource::After,
                    &target.path,
                    target.line,
                    None,
                    from,
                );
            }
            return true;
        }
        let pane = match cmd {
            Cmd::CallPath {
                inspection_source, ..
            }
            | Cmd::References {
                inspection_source, ..
            }
            | Cmd::Goto {
                inspection_source, ..
            } => inspection_source.unwrap_or(InspectionSource::After),
            _ => return false,
        };
        let (index, file) = self.indexes.source(pane, path);
        match cmd {
            Cmd::CallPath {
                name,
                line,
                column,
                role,
                ..
            } => {
                let Ok(symbol) =
                    call_path::resolve_call_path(index, name, file, *line, *column, *role)
                else {
                    return false;
                };
                let view =
                    call_path::CallPathView::new(index.call_path_for(&symbol.address), index);
                let target = (symbol.path.clone(), symbol.start_line);
                panel::place_indexed_path(&mut self.panes, pane, view, &self.indexes.after);
                self.go_to(path, pane, &target.0, target.1, None, *line);
            }
            Cmd::References {
                name,
                line,
                column,
                role,
                ..
            } => {
                let ReferenceLookup::Ready(list) =
                    index.references_at(name, file, *line, *column, *role)
                else {
                    return false;
                };
                panel::place_references(&mut self.panes, pane, list);
            }
            Cmd::Goto {
                new_tab,
                name,
                line,
                column,
                role,
                ..
            } => {
                let info = CursorInfo::resolve(index, name, file, *line, *column, *role);
                if let Some(symbol) = &info.best {
                    self.definition(path, pane, symbol, (*new_tab).into(), *line);
                }
                panel::place_inspection_click(&mut self.panes, pane, info);
                return true;
            }
            _ => return false,
        }
        self.interactions.reveal_panel = true;
        true
    }

    pub(in crate::ui) fn has_project_inspection(&self) -> bool {
        self.panes.primary_refs.is_some() || self.panes.primary_path.is_some()
    }

    // The After path belongs to the comparison. Keep the exact
    // graph, its in-flight refresh and the next call site together.
    fn take_path_inspections(&mut self) -> (panel::InspectionPanes, Option<EdgeCursor>) {
        let mut panes = panel::InspectionPanes::default();
        let mut edge = None;
        if let Some(path) = self.panes.primary_path.take() {
            panes.primary_path = Some(path);
            panes.refresh = self.panes.refresh.take();
            panes.refreshing_path = self.panes.refreshing_path.take();
            edge = self.interactions.edges[0].take();
        }
        (panes, edge)
    }

    pub(in crate::ui) fn switch_file(&mut self) {
        let (panes, edge) = self.take_path_inspections();
        self.clear_document();
        self.restore_jump_inspections(panes, edge);
    }

    pub(in crate::ui) fn take_jump_inspections(
        &mut self,
        view: &crate::shell::ViewSnapshot,
    ) -> Option<(panel::InspectionPanes, Option<EdgeCursor>)> {
        let (mut panes, edge) = self.take_path_inspections();
        // References only follow their own link. The before side is file-local.
        if let Some(target) = self.interactions.reference_jump.take()
            && let Some(visit) = &view.pull
            && match &visit.file {
                Some(file) => *file == target,
                None => {
                    view.highlight_source == Some(crate::diff::SourceSide::After)
                        && view.path == target.path
                        && view.line == target.line
                        && visit.diff_span == target.span
                }
            }
        {
            panes.primary_refs = self.panes.primary_refs.take();
        }
        (panes.primary_path.is_some() || panes.primary_refs.is_some()).then_some((panes, edge))
    }

    pub(in crate::ui) fn restore_jump_inspections(
        &mut self,
        panes: panel::InspectionPanes,
        edge: Option<EdgeCursor>,
    ) {
        self.panes = panes;
        self.interactions.edges[0] = edge;
    }

    pub(super) fn follow_link(
        &mut self,
        event: &InspectionEvent,
        tab: ToolTab,
        state: &mut ToolDockState,
        current: &str,
    ) -> bool {
        let (pane, path, line, span) = match event {
            InspectionEvent::OpenReference {
                path,
                pane,
                line,
                start,
                end,
                ..
            } => (*pane, path.clone(), *line, Some((*start, *end))),
            InspectionEvent::OpenSymbol {
                pane: pane @ (InspectionSource::After | InspectionSource::File),
                path,
                line,
                address,
                ..
            } if current != path
                && match tab {
                    ToolTab::CallPaths => self.panes.primary_path.is_some(),
                    ToolTab::References => self
                        .panes
                        .primary_refs
                        .as_ref()
                        .is_some_and(|list| &list.address == address),
                    ToolTab::Chat(_) => false,
                } =>
            {
                (*pane, path.clone(), *line, None)
            }
            InspectionEvent::CycleEdge { pane, .. } | InspectionEvent::Retarget { pane, .. } => {
                let index = match pane {
                    InspectionSource::After | InspectionSource::File => {
                        self.project.as_deref().unwrap_or(&self.indexes.after)
                    }
                    InspectionSource::Before => &self.indexes.before,
                };
                let InspectionEvent::CycleEdge { from, to, .. } = event else {
                    if let InspectionEvent::Retarget { address, .. } = event
                        && let Some(view) = call_path::CallPathView::retarget(index, address)
                    {
                        panel::place_indexed_path(
                            &mut self.panes,
                            *pane,
                            view,
                            self.project.as_ref().unwrap_or(&self.indexes.after),
                        );
                    }
                    return true;
                };
                let sites =
                    crate::symbols::sites_for_edge(self.panes.edge_index(*pane, index), from, to);
                let cursor =
                    &mut self.interactions.edges[usize::from(*pane == InspectionSource::Before)];
                let Some(site) = call_path::advance_edge(cursor, from, to, &sites) else {
                    return false;
                };
                (
                    *pane,
                    site.path.clone(),
                    site.line,
                    Some((site.start_col, site.end_col)),
                )
            }
            _ => return false,
        };
        self.go_to(current, pane, &path, line, span, None);
        if pane != InspectionSource::Before
            && current != path
            && tab == ToolTab::References
            && let Some(PatchNavigation::File { file, .. }) = &self.navigation
        {
            self.interactions.reference_jump = Some(file.clone());
        }
        state.expanded = false;
        true
    }
}

#[test]
fn pr_definition_flashes_the_identifier_in_a_multiline_declaration() {
    let path = "src/settings.rs";
    let parsed = crate::diff::parse_unified(
        "@@ -0,0 +1,3 @@\n+pub struct\n+    MarkdownViews;\n+fn open(views: MarkdownViews) {}",
    );
    let (_, indexes) = super::review_document(
        path.into(),
        path.into(),
        "base",
        "head",
        &parsed,
        &std::sync::atomic::AtomicBool::new(false),
    );
    let mut viewer = PatchState {
        indexes,
        ..Default::default()
    };
    let cmd = Cmd::Goto {
        name: "MarkdownViews".into(),
        file: path.into(),
        line: Some(3),
        column: Some(15),
        from_diff: true,
        new_tab: false,
        role: crate::symbols::NameRole::Value,
        inspection_source: Some(InspectionSource::After),
    };
    viewer.symbol_action(&cmd, path);
    assert_eq!(viewer.jump.expect("resolved type").line, 2);
}
