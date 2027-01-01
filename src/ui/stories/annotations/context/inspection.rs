//! Route the real navigation controls to small, local source excerpts.
use super::{CallPathView, code_line, fixtures};
use crate::symbols::{ReferenceList, SymbolIndex};
use crate::ui::{
    call_path::{self, CallPathEvent, CallPathProps},
    references::{self, ReferenceEvent, ReferenceProps},
    stories::references::{field_list, function_list},
};
use egui::Ui;

pub(super) struct Inspection {
    view: CallPathView,
    fields: ReferenceList,
    functions: ReferenceList,
    functions_selected: bool,
    pub(super) location: Option<(String, u32)>,
    pub(super) pending: bool,
}

impl Inspection {
    pub(super) fn new() -> Self {
        let mut path = fixtures::shared_edge_view().path;
        let mut test = path.chains[2].clone();
        let caller = &mut test[0];
        caller.name = "smoke".into();
        caller.line = 50;
        caller.address = caller.address.replace("side", "smoke");
        caller.test = true;
        path.chains.push(test);
        Self {
            view: CallPathView::new(path, &SymbolIndex::default()),
            fields: field_list(),
            functions: function_list(),
            functions_selected: false,
            location: None,
            pending: false,
        }
    }

    pub(super) fn references(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::ComboBox::from_id_salt("example")
                .selected_text(if self.functions_selected {
                    "Calls and values"
                } else {
                    "Reads and writes"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.functions_selected, false, "Reads and writes");
                    ui.selectable_value(&mut self.functions_selected, true, "Calls and values");
                });
            let list = if self.functions_selected {
                &self.functions
            } else {
                &self.fields
            };
            for event in references::show(ui, &ReferenceProps { list }).events {
                let (ReferenceEvent::OpenSite { path, line, .. }
                | ReferenceEvent::OpenDefinition { path, line, .. }) = event;
                self.location = Some((path, line));
                self.pending = true;
            }
        });
    }

    pub(super) fn paths(&mut self, ui: &mut Ui) {
        let props = CallPathProps {
            view: &self.view,
            editor_symbol: None,
        };
        for event in call_path::show(ui, &props, crate::ui::kit::Toggle::Off).events {
            self.location = Some(match event {
                CallPathEvent::Retarget(_) => continue,
                CallPathEvent::Open { path, line, .. } => (path, line),
                CallPathEvent::CycleEdge { from, .. } => {
                    let line = match crate::shell::symbol_name_from_node(&from) {
                        "main" => 2,
                        "other" => 21,
                        "side" => 31,
                        "smoke" => 51,
                        "helper" if self.location.as_ref().is_some_and(|(_, line)| *line == 11) => {
                            12
                        }
                        _ => 11,
                    };
                    ("src/lib.rs".into(), line)
                }
            });
            self.pending = true;
        }
    }

    pub(super) fn source(&self, ui: &mut Ui) -> bool {
        let Some((path, line)) = &self.location else {
            return false;
        };
        let rows: &[(u8, &str)] = match path.as_str() {
            "src/lib.rs" => &[
                (1, "fn main() {"),
                (2, "    helper();"),
                (3, "}"),
                (10, "fn helper() {"),
                (11, "    target();"),
                (12, "    if retry() { target(); }"),
                (13, "}"),
                (20, "fn other() {"),
                (21, "    helper();"),
                (22, "}"),
                (30, "fn side() {"),
                (31, "    target();"),
                (32, "}"),
                (40, "fn target() { run(); }"),
                (49, "#[test]"),
                (50, "fn smoke() {"),
                (51, "    target();"),
                (52, "}"),
            ],
            "src/nav.rs" => &[
                (11, "struct Navigation {"),
                (12, "    deferred_nav: usize,"),
                (13, "}"),
                (39, "fn read_field(nav: &Navigation) -> usize {"),
                (40, "    nav.deferred_nav"),
                (41, "}"),
                (43, "fn write_field(nav: &mut Navigation) {"),
                (44, "    nav.deferred_nav = 1;"),
                (45, "}"),
            ],
            "src/other.rs" => &[
                (1, "#[test]"),
                (2, "fn peek() { let nav = Navigation::default();"),
                (3, "    let _ = nav.deferred_nav;"),
                (4, "}"),
            ],
            "src/main.rs" => &[(11, "fn main() {"), (12, "    render();"), (13, "}")],
            _ => &[
                (39, "fn draw() {"),
                (40, "    map(render)"),
                (41, "}"),
                (80, "fn render() { paint(); }"),
            ],
        };
        for &(n, text) in rows {
            let color = (u32::from(n) == *line).then(|| super::accent(ui));
            code_line(ui, n, text, color);
        }
        true
    }
}
