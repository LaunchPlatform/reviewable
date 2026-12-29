//! Call path to here groups incoming calls by file.
mod camera;
pub(in crate::ui) mod map;
mod motion;
mod paint;
mod route;
mod scene;

use super::Center;
use super::EdgeCursor;
use crate::symbols::CallPath;
use crate::symbols::SymbolIndex;
use std::sync::Arc;

/// Precompute both file maps once when storing a caller walk.
#[derive(Clone, Debug)]
pub(in crate::ui) struct CallPathView {
    id: u64,
    pending: Option<Box<Self>>,
    // The active provider may have removed a visible edge since this map was drawn.
    pub(in crate::ui) source: Option<Arc<SymbolIndex>>,
    pub(in crate::ui) generation: u64,
    pub path: CallPath,
    production_truncated: bool,
    maps: Arc<scene::Scene>,
    production_maps: Arc<scene::Scene>,
}

impl CallPathView {
    pub(in crate::ui) fn new(path: CallPath, index: &SymbolIndex) -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let filtered = index.production_call_path(&path);
        let production = crate::graph::diagram(&filtered, index);
        let diagram = crate::graph::diagram(&path, index);
        let maps = Arc::new(scene::Scene::build(
            &diagram,
            index,
            TestVisibility::IncludeTests,
        ));
        // Test callers can first appear beyond the diagram's two hops.
        let production_maps = Arc::new(scene::Scene::build(
            &production,
            index,
            TestVisibility::ProductionOnly,
        ));
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            maps,
            production_maps,
            id,
            pending: None,
            source: None,
            generation: id,
            path,
            production_truncated: filtered.truncated,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TestVisibility {
    ProductionOnly,
    IncludeTests,
}

pub(super) fn remembered_show_tests(stored: Option<bool>) -> bool {
    stored.unwrap_or(false)
}

pub(in crate::ui) struct CallPathProps<'a> {
    pub view: &'a CallPathView,
    /// Symbol address under the pointer in the code view. Its box is outlined.
    pub editor_symbol: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CallPathEvent {
    Open {
        path: String,
        line: u32,
        name: String,
        address: String,
    },
    Retarget(String),
    /// Advance to the next indexed call site for a connector.
    CycleEdge {
        from: String,
        to: String,
    },
}

#[derive(Default)]
pub(in crate::ui) struct CallPathReport {
    pub refresh: bool,
    pub events: Vec<CallPathEvent>,
    /// Address of the box under the pointer.
    pub node_hover: Option<String>,
}

fn toolbar(
    ui: &mut egui::Ui,
    processing: super::kit::Toggle,
    view: &CallPathView,
) -> (TestVisibility, bool) {
    use super::kit;
    let updated = view.pending.is_some();
    let mut refresh = false;
    let tests_id = ui.make_persistent_id("call-path-show-tests");
    let mut show_tests = remembered_show_tests(ui.data(|data| data.get_temp(tests_id)));
    let limits = format!(
        "Up to {} layers and {} links. Analysis can miss callers.",
        scene::MAX_DEPTH,
        scene::MAX_EDGES
    );
    let details = format!(
        "{limits}\nThe map also limits callers per function. Indirect calls and dynamic dispatch can be hard to resolve."
    );
    ui.horizontal(|ui| {
        ui.set_min_height(30.);
        ui.spacing_mut().item_spacing.x = 6.;
        if ui.checkbox(&mut show_tests, "Show tests").changed() {
            ui.data_mut(|data| data.insert_temp(tests_id, show_tests));
        }
        ui.label(kit::icon_control("info", "ⓘ", 15.))
            .on_hover_text(details);
        let alpha = kit::selection(ui, ui.scope_id().with("refresh"), updated.into());
        let compact = ui.available_width() < 255.;
        if processing.is_on() {
            super::progress::paint_spinner(ui, 15.);
        }
        let label = if processing.is_on() {
            "Preview · Processing files…"
        } else if updated {
            "Preview · New data available"
        } else {
            &limits
        };
        // Reserve the action first so long labels never push it out of a narrow pane.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if alpha > 0. {
                ui.scope(|ui| {
                    ui.multiply_opacity(alpha);
                    if !updated {
                        ui.disable();
                    }
                    let tip = "Refresh the map with the latest call paths";
                    let button = if compact {
                        kit::compact_icon_button(ui, "arrow-clockwise", "↻", tip)
                    } else {
                        kit::menu_button(ui, "arrow-clockwise", "Refresh").on_hover_text(tip)
                    };
                    refresh = button.clicked();
                });
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(label).truncate())
                    .on_hover_text(label);
            });
        });
    });
    let visibility = if show_tests {
        TestVisibility::IncludeTests
    } else {
        TestVisibility::ProductionOnly
    };
    (visibility, refresh)
}

impl CallPathView {
    pub(in crate::ui) fn same_view(&self, other: &Self) -> bool {
        self.id == other.id
    }
    /// The same target in the same revision retains layout, zoom and pan.
    pub(in crate::ui) fn refresh(&mut self, index: &SymbolIndex) {
        let path = index.call_path_for(&self.path.address);
        let id = self.id;
        *self = Self::new(path, index);
        self.id = id;
    }
    pub(in crate::ui) fn bind_update(&mut self, index: &Arc<SymbolIndex>) {
        // Release the old index immediately if the displayed scene did not change.
        if let Some(next) = &mut self.pending {
            next.source = Some(Arc::clone(index));
        } else {
            self.source = Some(Arc::clone(index));
        }
    }

    pub(in crate::ui) fn discard_update(&mut self) {
        self.pending = None;
    }

    /// Compare both test filters and the full map, including deeper callers
    /// beyond the short textual walk. Run this on the inspection worker.
    pub(in crate::ui) fn prepare_update(&mut self, index: &SymbolIndex) {
        self.pending = None;
        let Some(mut next) = Self::retarget(index, &self.path.address) else {
            return;
        };
        if self.maps != next.maps
            || self.production_maps != next.production_maps
            || self.production_truncated != next.production_truncated
            || self.path.truncated != next.path.truncated
            || self.path.definitions != next.path.definitions
        {
            next.id = self.id;
            self.pending = Some(Box::new(next));
        }
    }

    pub(in crate::ui) fn apply_update(&mut self) {
        if let Some(next) = self.pending.take() {
            *self = *next;
        }
    }

    fn scene(&self, visibility: TestVisibility) -> &scene::Scene {
        match visibility {
            TestVisibility::IncludeTests => &self.maps,
            TestVisibility::ProductionOnly => &self.production_maps,
        }
    }
    pub(in crate::ui) fn retarget(index: &SymbolIndex, address: &str) -> Option<Self> {
        let symbol = index
            .symbol_by_address(address)
            .filter(|s| s.is_function())?;
        Some(Self::new(index.call_path_for(&symbol.address), index))
    }
}
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    props: &CallPathProps<'_>,
    processing: crate::ui::kit::Toggle,
) -> CallPathReport {
    let path = &props.view.path;
    let (visibility, refresh) = toolbar(ui, processing, props.view);
    let scene = props.view.scene(visibility);
    let truncated = match visibility {
        TestVisibility::IncludeTests => path.truncated,
        TestVisibility::ProductionOnly => props.view.production_truncated,
    };
    if path.definitions > 1 {
        ui.label(format!(
            "{} definitions share the name {}. Showing callers of the selected definition.",
            path.definitions, path.target
        ));
    }

    if scene.links.is_empty() {
        ui.label(if processing.is_on() || props.view.pending.is_some() {
            "No callers in this preview."
        } else {
            "No callers found."
        });
    }
    if truncated || scene.limited {
        ui.label("Some callers were omitted because the search reached a limit.");
    }
    let mut report = map::show(ui, props, visibility);
    report.refresh = refresh;
    report
}
pub(super) fn advance_edge<'a>(
    cursor: &mut Option<EdgeCursor>,
    from: &str,
    to: &str,
    sites: &'a [crate::symbols::LocatedCall],
) -> Option<&'a crate::symbols::LocatedCall> {
    if sites.is_empty() {
        return None;
    }
    let index = match cursor {
        Some(current) if current.from == from && current.to == to => current.next % sites.len(),
        _ => 0,
    };
    *cursor = Some(EdgeCursor {
        from: from.to_owned(),
        to: to.to_owned(),
        next: index + 1,
    });
    sites.get(index)
}

pub(super) fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len2 = abx * abx + aby * aby;
    if len2 <= f32::EPSILON {
        return ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0);
    let qx = ax + abx * t;
    let qy = ay + aby * t;
    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
}

pub(super) fn resolve_call_path<'a>(
    index: &'a crate::symbols::SymbolIndex,
    name: &str,
    from_file: &str,
    at: Option<u32>,
    column: Option<u32>,
    role: crate::symbols::NameRole,
) -> Result<&'a crate::symbols::Symbol, String> {
    if column.is_none()
        && let Some(line) = at
        && let Some(pinned) = index.pin(name, from_file, line)
        && pinned.best.is_function()
    {
        return Ok(pinned.best);
    }
    let resolved = index.resolve_at_column(name, from_file, at, column, role);
    match resolved {
        Some(resolved) if resolved.unique && resolved.best.is_function() => Ok(resolved.best),
        Some(resolved) if !resolved.unique => Err("Several symbols share that name.".to_owned()),
        _ => Err("No function resolved for that name.".to_owned()),
    }
}

impl super::ReviewApp {
    pub(super) fn cycle_edge(
        &mut self,
        from: &str,
        to: &str,
        pane: super::context::panel::ContextPane,
    ) {
        let sites = self
            .session
            .as_ref()
            .and_then(|session| {
                let index = session.index_for(pane)?;
                Some(session.context.edge_index(pane, index))
            })
            .map(|index| crate::symbols::sites_for_edge(index, from, to))
            .unwrap_or_default();
        let cursor = match pane {
            super::context::panel::ContextPane::Current => &mut self.edge_cursor,
            super::context::panel::ContextPane::Before => &mut self.before_edge,
        };
        let Some(site) = advance_edge(cursor, from, to, &sites) else {
            return;
        };
        let site = site.clone();
        let source = if self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, Center::Diff { .. }))
        {
            super::tabs::JumpSource::Diff
        } else {
            super::tabs::JumpSource::File
        };
        let span = (site.start_col, site.end_col);
        let Some(target) = self.session.as_ref().and_then(|session| {
            super::references::reference_target(session, pane, &site.path, site.line, span)
        }) else {
            self.error = Some("The indexed call site is unavailable.".to_owned());
            return;
        };
        let mut dest = self.jumped_view_on(&site.path, site.line, &site.callee, source, pane);
        dest.reference = Some(target);
        self.navigate(&dest, super::tabs::TabTarget::Current);
    }

    pub(super) fn retarget_call_path(
        &mut self,
        address: &str,
        pane: super::context::panel::ContextPane,
    ) {
        let Some(session) = &mut self.session else {
            return;
        };
        let Some(view) = session
            .index_for(pane)
            .and_then(|index| CallPathView::retarget(index, address))
        else {
            self.error = Some("The function is no longer available in this revision.".into());
            return;
        };
        super::context::panel::place_indexed_path(&mut session.context, pane, view, &session.index);
        self.error = None;
    }

    pub(super) fn store_call_path(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        context_pane: Option<super::context::panel::ContextPane>,
    ) {
        let pane = context_pane.unwrap_or(super::context::panel::ContextPane::Current);
        let outcome = self.session.as_ref().map(|session| {
            let Some(index) = session.index_for(pane) else {
                return Err("The index is still running.".to_owned());
            };
            let from_file = if file.is_empty() {
                open_path(session)
            } else {
                file.to_owned()
            };
            let from_file = session.source_path(pane, &from_file);
            let at = line.or(session.highlight_line);
            resolve_call_path(index, name, from_file, at, column, role)
                .map(|symbol| (index.call_path_for(&symbol.address), Some(symbol.clone())))
        });
        match outcome {
            Some(Ok((path, visit))) => {
                if let Some(symbol) = visit {
                    let Some(dest) = self.definition_view(&symbol.address, &symbol.name, pane)
                    else {
                        self.error = Some(
                            "The function is no longer available in this revision.".to_owned(),
                        );
                        return;
                    };
                    // Record the function before a later context click replaces the view.
                    self.remember_visit(&dest);
                }
                if let Some(session) = &mut self.session
                    && let Some(index) = session.index_for(pane)
                {
                    let view = CallPathView::new(path, index);
                    super::context::panel::place_indexed_path(
                        &mut session.context,
                        pane,
                        view,
                        &session.index,
                    );
                }
                self.context_ui
                    .reveal(crate::ui::context::dock::Tool::Context);
                self.error = None;
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
    }
}

pub(super) fn open_path(session: &super::Session) -> String {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => path.clone(),
        Center::None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enrichment_adds_a_caller_without_resetting_the_map() {
        use crate::symbols::SemanticLink;
        let source = "struct A; impl A { fn run(&self) {} }\nstruct B; impl B { fn run(&self) {} }\nfn caller(x: Unknown) { x.run(); }";
        let temp =
            crate::test_support::TempDir::with_files("progressive-path", &[("lib.rs", source)]);
        let mut index = crate::symbols::index_repo(&temp);
        let address = index
            .symbols
            .iter()
            .find(|s| s.name == "run" && s.start_line == 1)
            .unwrap()
            .address
            .clone();
        let mut view = super::CallPathView::new(index.call_path_for(&address), &index);
        let id = view.id;
        assert!(view.path.chains.is_empty());
        let start = u32::try_from(source.rfind("run").unwrap()).unwrap();
        index.replace_semantic(
            crate::analysis::AnalyzerKind::Rust,
            vec![SemanticLink {
                file: "lib.rs".into(),
                start,
                end: start + 3,
                target_file: "lib.rs".into(),
                target_utf16: None,
                target_line: 1,
                target_name: "run".into(),
            }],
        );
        view.refresh(&index);
        assert_eq!(view.id, id);
        assert_eq!(view.path.chains[0][0].name, "caller");
        let other = index
            .symbols
            .iter()
            .find(|s| s.name == "run" && s.start_line == 2)
            .unwrap();
        assert!(index.call_path_for(&other.address).chains.is_empty());
    }

    #[test]
    fn edge_and_arrow_share_one_cycle() {
        let sites = vec![
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 40,
                start_col: 4,
                end_col: 20,
                text: "self.show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
                address: String::new(),
            },
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 41,
                start_col: 4,
                end_col: 22,
                text: "Type::show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
                address: String::new(),
            },
        ];
        let mut cursor = None;
        let first = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let second = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let wrapped = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        assert_eq!(first, "self.show_cursor(");
        assert_eq!(second, "Type::show_cursor(");
        assert_eq!(wrapped, first);
        let line = "    self.show_cursor(name);";
        let selection = super::super::text_view::span_selection(line, 4, 21, 0, 0);
        assert_eq!(
            super::super::text_view::range_text(&[line], selection.anchor, selection.head),
            "self.show_cursor("
        );
        match super::super::tabs::jump_load(
            super::super::tabs::JumpSource::Diff,
            "src/ui.rs",
            40,
            "show_cursor",
        ) {
            super::super::JumpLoad::Diff { path, line, .. } => {
                assert_eq!(path, "src/ui.rs");
                assert_eq!(line, 40);
            }
            super::super::JumpLoad::File { .. } => {
                panic!("a call site opened from a diff stays a diff")
            }
        }
    }
    #[test]
    fn call_path_keeps_the_function_when_context_moves_on() {
        let temp = crate::test_support::TempDir::new("call-path-history");
        let root = temp.to_path_buf();
        let source = "fn caller() {\n    target();\n}\nfn target() {}\n";
        std::fs::write(root.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&root);
        let target = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "target" && symbol.kind == "function")
            .expect("target function")
            .clone();
        let caller = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "caller" && symbol.kind == "function")
            .expect("caller function")
            .clone();
        let mut app = super::super::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(root, index, &target.path, source);
        session.highlight_line = Some(target.start_line);
        app.session = Some(session);

        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            column: None,
            role: crate::symbols::NameRole::Value,
            context_pane: None,
        });
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
        let stacked = app.tabs.earlier().len();
        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: target.path.clone(),
            line: Some(target.start_line),
            column: None,
            role: crate::symbols::NameRole::Value,
            context_pane: None,
        });
        assert_eq!(app.tabs.earlier().len(), stacked);
        assert_eq!(app.tabs.active().view.name, "target");

        app.apply(super::super::Cmd::OpenSymbol {
            path: caller.path.clone(),
            line: caller.start_line,
            name: caller.name.clone(),
            address: caller.address,
            pane: super::super::context::panel::ContextPane::Current,
        });
        assert_eq!(app.tabs.active().view.name, "caller");
        let listed = app.tabs.earlier();
        assert_eq!(listed[0].name, "target");
        assert_eq!(listed[0].path, target.path);
        assert_eq!(listed[0].line, target.start_line);
        let label = crate::shell::history_label(&listed[0]);
        assert!(label.contains("target") && label.contains(&target.path));
        assert_eq!(
            listed.iter().filter(|view| view.name == "target").count(),
            1
        );

        app.go_back_tab();
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
    }

    #[test]
    fn ctrl_or_cmd_click_records_the_symbol_it_opens() {
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let command = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        let mac = egui::Modifiers {
            mac_cmd: true,
            ..Default::default()
        };
        assert!(super::super::text_view::jump_modifiers(ctrl));
        assert!(super::super::text_view::jump_modifiers(command));
        assert!(super::super::text_view::jump_modifiers(mac));
        let activation = crate::shell::symbol_activation(
            crate::shell::ClickModifiers::CtrlOrCmd,
            crate::shell::ClickCount::Single,
            crate::shell::LocalDefinition::Present,
        );
        assert_eq!(activation, crate::shell::SymbolActivation::LocalJump);
        let opens_here = activation == crate::shell::SymbolActivation::LocalJump
            && super::super::text_view::pointer_wants_jump(
                super::super::text_view::JumpModifier::Active,
                super::super::text_view::ClickKind::Single,
            );
        let new_tab = activation == crate::shell::SymbolActivation::NewTab;
        assert!(opens_here);
        assert!(!new_tab);

        let temp = crate::test_support::TempDir::new("symbol-click-history");
        let root = temp.to_path_buf();
        let source = "fn caller() {\n    target();\n}\nfn target() {}\nfn other() {}\n";
        std::fs::write(root.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&root);
        let symbol = |name: &str| {
            index
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.kind == "function")
                .unwrap_or_else(|| panic!("{name} function"))
                .clone()
        };
        let caller = symbol("caller");
        let target = symbol("target");
        let other = symbol("other");
        let call_line = u32::try_from(
            source
                .lines()
                .position(|line| line.contains("target();"))
                .expect("call site"),
        )
        .expect("line fits u32")
            + 1;
        let mut app = super::super::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(root, index, &caller.path, source);
        session.highlight_line = Some(caller.start_line);
        session.land_name = caller.name.clone();
        app.session = Some(session);

        let open_target = || super::super::Cmd::Goto {
            name: target.name.clone(),
            file: caller.path.clone(),
            line: Some(call_line),
            column: None,
            from_diff: false,
            new_tab,
            role: crate::symbols::NameRole::Method,
            context_pane: None,
        };
        app.apply(open_target());
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
        let stacked = app.tabs.earlier().len();
        assert_eq!(app.tabs.earlier()[0].name, "caller");
        app.apply(open_target());
        assert_eq!(app.tabs.earlier().len(), stacked);
        assert_eq!(app.tabs.active().view.name, "target");

        app.apply(super::super::Cmd::OpenSymbol {
            path: other.path.clone(),
            line: other.start_line,
            name: other.name.clone(),
            address: other.address,
            pane: super::super::context::panel::ContextPane::Current,
        });
        assert_eq!(app.tabs.active().view.name, "other");
        let listed = app.tabs.earlier();
        assert_eq!(listed[0].name, "target");
        assert_eq!(listed[0].path, target.path);
        assert_eq!(listed[0].line, target.start_line);
        assert_eq!(
            listed.iter().filter(|view| view.name == "target").count(),
            1
        );

        app.go_back_tab();
        assert_eq!(app.tabs.active().view.name, "target");
        assert_eq!(app.tabs.active().view.path, target.path);
        assert_eq!(app.tabs.active().view.line, target.start_line);
    }

    #[test]
    fn second_visit_of_a_function_opens_the_same_symbol() {
        let address = "reviewable://worktree/src/walk.rs#sym/fn:walk@b20";
        let outer = "reviewable://worktree/src/walk.rs#sym/fn:outer@b80";
        let mut index = crate::symbols::SymbolIndex::default();
        index.symbols.push(function("walk", 4, address));
        index.symbols.push(function("outer", 20, outer));
        let path = crate::symbols::CallPath {
            target: "walk".to_owned(),
            address: address.to_owned(),
            chains: vec![vec![
                call("walk", 4, address),
                call("outer", 20, outer),
                call("walk", 4, address),
            ]],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = crate::graph::diagram(&path, &index);
        let visits: Vec<usize> = drawn
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.name == "walk")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(visits.len(), 2, "a recursive visit stays a second box");
        let first = &drawn.nodes[visits[0]];
        let second = &drawn.nodes[visits[1]];
        assert!(!first.target);
        assert!(second.target);
        assert_eq!(first.id, address);
        assert_eq!(second.id, address);
        assert_eq!(first.path, second.path);
        assert!(first.line > 0 && second.line > 0);
    }
    fn function(name: &str, line: u32, address: &str) -> crate::symbols::Symbol {
        crate::symbols::Symbol {
            name: name.to_owned(),
            kind: "function".to_owned(),
            path: "src/walk.rs".to_owned(),
            start_line: line,
            end_line: line + 3,
            signature_end_line: line,
            signature: format!("fn {name}()"),
            enclosing: None,
            body: String::new(),
            body_start: 0,
            address: address.to_owned(),
        }
    }

    fn call(name: &str, line: u32, address: &str) -> crate::symbols::CallSite {
        crate::symbols::CallSite {
            name: name.to_owned(),
            path: "src/walk.rs".to_owned(),
            line,
            address: address.to_owned(),
            test: false,
        }
    }

    #[test]
    fn call_path_test_grandparents_do_not_hide_a_production_caller() {
        let temp = crate::test_support::TempDir::new("filtered-callers");
        temp.write(
            "lib.rs",
            "
fn leaf() {}
fn middle() { leaf(); }
#[test] fn a() { middle(); }
#[test] fn b() { middle(); }
#[test] fn c() { middle(); }
fn visible() { middle(); }",
        );
        let index = crate::symbols::index_repo(&temp);
        let path = index.textual_call_path("leaf");
        assert!(path.truncated);
        let view = super::CallPathView::new(path, &index);

        assert!(
            view.production_maps
                .panels
                .iter()
                .flat_map(|p| &p.nodes)
                .any(|n| n.name == "visible")
        );
        assert!(
            view.production_maps
                .panels
                .iter()
                .flat_map(|p| &p.nodes)
                .all(|n| !n.test)
        );
    }

    #[test]
    fn call_path_keeps_distinct_same_line_callers() {
        let temp = crate::test_support::TempDir::new("same-line");
        temp.write("src/lib.rs", "fn leaf(){} mod a {pub fn run(){crate::leaf();}} mod b {pub fn run(){crate::a::run();}}");
        let index = crate::symbols::index_repo(&temp);
        let path = index.textual_call_path("leaf");
        assert_eq!(path.chains.len(), 1);
        let chain = &path.chains[0];
        assert_eq!(chain.len(), 3);
        assert_ne!(chain[0].address, chain[1].address);
        let view = super::CallPathView::retarget(&index, &chain[1].address).unwrap();
        assert_eq!(view.path.address, chain[1].address);
        assert_eq!(view.path.chains[0][0].address, chain[0].address);
        assert!(super::CallPathView::retarget(&index, "missing").is_none());
    }

    #[test]
    fn test_callers_are_marked_and_hidden_until_requested() {
        let temp = crate::test_support::TempDir::new("test-callers");
        std::fs::write(
            temp.join("lib.rs"),
            "\
fn target() {}
fn production() { target(); }
#[cfg(test)]
fn helper() { target(); }
#[test]
fn checks_target() { target(); }
#[tokio::test]
async fn checks_tokio() { target(); }
#[async_std::test]
async fn checks_async_std() { target(); }
#[test]
fn checks_via_production() { production(); }
",
        )
        .unwrap();
        let index = crate::symbols::index_repo(&temp);
        let target = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "target" && symbol.is_function())
            .expect("target");
        let path = index.call_path_for(&target.address);
        let direct = |name: &str| {
            path.chains.iter().find_map(|chain| {
                let caller = chain.iter().rev().nth(1)?;
                (caller.name == name).then_some(caller)
            })
        };
        let checks = direct("checks_target").expect("test caller");
        assert!(checks.test, "a #[test] caller is not a normal caller");
        assert!(direct("checks_tokio").is_some_and(|site| site.test));
        assert!(direct("checks_async_std").is_some_and(|site| site.test));
        let helper = direct("helper").expect("cfg(test) helper");
        assert!(!helper.test);
        let production = direct("production").expect("production caller");
        assert!(!production.test);
        let view = super::CallPathView::new(path, &index);
        let default_visibility = if super::remembered_show_tests(None) {
            super::TestVisibility::IncludeTests
        } else {
            super::TestVisibility::ProductionOnly
        };

        let nodes = |visibility| view.scene(visibility).panels.iter().flat_map(|p| &p.nodes);
        assert!(nodes(default_visibility).all(|n| !n.test));
        for name in ["production", "helper"] {
            assert!(nodes(default_visibility).any(|n| n.name == name));
        }
        assert!(
            nodes(super::TestVisibility::IncludeTests).any(|n| n.name == "checks_target" && n.test)
        );
    }
}
