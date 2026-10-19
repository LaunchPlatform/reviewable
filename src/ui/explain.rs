//! Explain panel. Tree-sitter structure only.

use super::Cmd;
use super::CursorInfo;

pub(super) fn show_cursor(ui: &mut egui::Ui, cursor: &CursorInfo, cmds: &mut Vec<Cmd>) {
    ui.label(egui::RichText::new(&cursor.query).monospace().strong());
    if let Some(best) = &cursor.best {
        ui.label(format!("{} {}", best.kind, best.name));
        ui.label(format!(
            "{}:{}-{}",
            best.path, best.start_line, best.end_line
        ));
        ui.label(format!(
            "signature lines {}-{}",
            best.start_line, best.signature_end_line
        ));
        if !best.signature.is_empty() {
            ui.monospace(&best.signature);
        }
        if let Some(enclosing) = &best.enclosing {
            ui.label(format!("enclosing: {enclosing}"));
        }
        if !best.address.is_empty() {
            ui.monospace(&best.address);
        }
        if ui.button("Open definition").clicked() {
            cmds.push(Cmd::OpenSymbol {
                path: best.path.clone(),
                line: best.start_line,
                name: best.name.clone(),
                address: best.address.clone(),
            });
        }
    } else {
        ui.label(format!(
            "No definition named {} in the working tree index (looked up from {}).",
            cursor.query, cursor.from_file
        ));
    }
    if let Some(enclosing) = &cursor.enclosing {
        let same = cursor
            .best
            .as_ref()
            .is_some_and(|best| best.name == enclosing.name);
        if !same {
            ui.label(format!(
                "Enclosing function: {} ({}:{})",
                enclosing.name, enclosing.path, enclosing.start_line
            ));
            if ui.button("Open enclosing function").clicked() {
                cmds.push(Cmd::OpenSymbol {
                    path: enclosing.path.clone(),
                    line: enclosing.start_line,
                    name: enclosing.name.clone(),
                    address: enclosing.address.clone(),
                });
            }
        }
    }
    if !cursor.alternatives.is_empty() {
        ui.label(
            "Other definitions with this name. A jump follows the address in scope, and it does not guess when several remain.",
        );
        for alt in &cursor.alternatives {
            let label = format!(
                "{} {} ({}:{})",
                alt.kind, alt.name, alt.path, alt.start_line
            );
            if ui.button(label).clicked() {
                cmds.push(Cmd::OpenSymbol {
                    path: alt.path.clone(),
                    line: alt.start_line,
                    name: alt.name.clone(),
                    address: alt.address.clone(),
                });
            }
        }
    }
}

pub(super) fn show_cursor_line(ui: &mut egui::Ui, cursor: &CursorInfo) {
    let detail = cursor.best.as_ref().map_or_else(
        || cursor.query.clone(),
        |best| {
            format!(
                "{} {}  {}:{}",
                best.kind, best.name, best.path, best.start_line
            )
        },
    );
    ui.label(egui::RichText::new(format!("Under cursor: {detail}")).small());
}

/// Headings Explain draws. The symbol list is not one of them.
pub(super) fn explain_section_titles(has_call_path: bool) -> &'static [&'static str] {
    if has_call_path {
        &[]
    } else {
        &["Under cursor"]
    }
}

impl super::ReviewApp {
    pub(super) fn explain(
        &mut self,
        ui: &mut egui::Ui,
        cmds: &mut Vec<Cmd>,
        editor_symbol: Option<&str>,
    ) -> Option<String> {
        let show_path = self
            .session
            .as_ref()
            .is_some_and(|session| session.call_path.is_some());
        let mut node_hover = None;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Explain").strong());
            if self.explain_expanded {
                if super::app::icon_button(ui, "corners-in", "Restore the three columns")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.explain_expanded = false;
                }
            } else if super::app::icon_button(ui, "corners-out", "Cover the window with Explain")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.explain_expanded = true;
            }
            if ui.button("Hide").clicked() {
                self.explain_open = false;
                self.explain_expanded = false;
            }
        });
        ui.label("Local structure from Tree-sitter. Not an LLM.");
        if show_path {
            // The diagram is outside the symbol scroll, so a long file cannot push it off screen.
            if let Some(session) = &self.session
                && let Some(path) = &session.call_path
            {
                node_hover =
                    super::call_path::show_call_path(ui, path, &session.index, cmds, editor_symbol);
                match &session.cursor {
                    Some(cursor) => show_cursor_line(ui, cursor),
                    None => {
                        ui.label(egui::RichText::new("Under cursor").small().weak());
                    }
                }
            }
        }
        if show_path {
            ui.separator();
        }
        egui::ScrollArea::vertical()
            .id_salt("explain-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(session) = &self.session else {
                    ui.label("Open a repository to see structure.");
                    return;
                };
                if !show_path {
                    if session.index_ready {
                        let mut status = format!(
                            "Indexed {} files, {} symbols.",
                            session.index.files_indexed,
                            session.index.symbols.len()
                        );
                        if session.index.truncated {
                            status
                                .push_str(" Scan stopped early so a large tree stays responsive.");
                        }
                        if session.index.files_skipped > 0 {
                            status.push_str(&format!(
                                " Skipped {} files.",
                                session.index.files_skipped
                            ));
                        }
                        ui.label(status);
                    } else {
                        ui.label("Indexing the working tree…");
                    }
                    ui.separator();
                }
                for title in explain_section_titles(show_path) {
                    ui.label(egui::RichText::new(*title).strong());
                    if *title == "Under cursor" {
                        match &session.cursor {
                            None => {
                                ui.label(
                                    "Hover an identifier. Hold Ctrl or Cmd to underline the symbol under the pointer, then click to jump.",
                                );
                            }
                            Some(cursor) if cursor.pending_index => {
                                ui.label("Indexing the working tree…");
                            }
                            Some(cursor) => show_cursor(ui, cursor, cmds),
                        }
                    }
                }
            });
        node_hover
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn explain_has_no_symbols_in_this_file_section() {
        for has_path in [false, true] {
            let titles = super::explain_section_titles(has_path);
            assert!(titles.iter().all(|title| *title != "Symbols in this file"));
        }
    }
}
