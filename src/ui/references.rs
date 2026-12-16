//! Uses of one symbol, listed in Explain.
//!
//! Opening the list does not move the editor. A row click jumps to that use
//! and selects the name. A binding, a field, or a const can hide reads or writes.

use crate::symbols::ReferenceAccess;
use crate::symbols::ReferenceList;
use crate::symbols::ReferenceLookup;
use crate::symbols::ReferenceSite;
use crate::ui::tabs::JumpSource;
use crate::ui::tabs::TabTarget;

/// Which labeled uses stay on screen. Other kinds always stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccessMode {
    /// A function, type, or import. There is no read or write to hide.
    Plain,
    /// A binding, field, or const.
    Labeled { show_reads: bool, show_writes: bool },
}

pub(in crate::ui) struct ReferenceProps<'a> {
    pub list: &'a ReferenceList,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ReferenceEvent {
    OpenDefinition {
        path: String,
        line: u32,
        name: String,
        address: String,
    },
    OpenSite {
        path: String,
        line: u32,
        name: String,
        start: usize,
        end: usize,
    },
}

#[derive(Default)]
pub(in crate::ui) struct ReferenceReport {
    pub events: Vec<ReferenceEvent>,
}

/// The symbol, the read and write totals, and one row per use.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &ReferenceProps<'_>) -> ReferenceReport {
    let list = props.list;
    let mut report = ReferenceReport::default();
    ui.label(egui::RichText::new(format!("{} {}", list.kind, list.name)).strong());
    ui.horizontal(|ui| {
        ui.label(format!("{}:{}", list.path, list.line));
        if ui.button("Open definition").clicked() {
            report.events.push(ReferenceEvent::OpenDefinition {
                path: list.path.clone(),
                line: list.line,
                name: list.name.clone(),
                address: list.address.clone(),
            });
        }
    });
    let mode = access_mode(ui, list);
    if list.tracks_access() {
        let (reads, writes) = access_counts(&list.sites);
        ui.label(usage_summary(reads, writes));
    }
    if list.omitted > 0 {
        ui.label(format!("{} more uses are not listed.", list.omitted));
    }
    let mut shown = 0usize;
    let mut previous = "";
    for (index, site) in list.sites.iter().enumerate() {
        if !include_site(site.access, mode) {
            continue;
        }
        shown += 1;
        if site.path != previous {
            ui.label(egui::RichText::new(&site.path).strong());
            previous = site.path.as_str();
        }
        let label = row_label(site);
        if ui.push_id(index, |ui| ui.button(label)).inner.clicked() {
            report.events.push(ReferenceEvent::OpenSite {
                path: site.path.clone(),
                line: site.line,
                name: list.name.clone(),
                start: site.start,
                end: site.end,
            });
        }
    }
    if list.sites.is_empty() {
        ui.label("No references found.");
    } else if shown == 0 {
        ui.label("No uses shown.");
    }
    report
}

fn access_mode(ui: &mut egui::Ui, list: &ReferenceList) -> AccessMode {
    if !list.tracks_access() {
        return AccessMode::Plain;
    }
    let reads_id = ui.make_persistent_id(("reference-reads", list.address.as_str()));
    let writes_id = ui.make_persistent_id(("reference-writes", list.address.as_str()));
    let mut show_reads = ui.data(|data| data.get_temp(reads_id)).unwrap_or(true);
    let mut show_writes = ui.data(|data| data.get_temp(writes_id)).unwrap_or(true);
    ui.horizontal(|ui| {
        if ui.checkbox(&mut show_reads, "Reads").changed() {
            ui.data_mut(|data| data.insert_temp(reads_id, show_reads));
        }
        if ui.checkbox(&mut show_writes, "Writes").changed() {
            ui.data_mut(|data| data.insert_temp(writes_id, show_writes));
        }
    });
    AccessMode::Labeled {
        show_reads,
        show_writes,
    }
}

fn include_site(access: ReferenceAccess, mode: AccessMode) -> bool {
    match mode {
        AccessMode::Plain => true,
        AccessMode::Labeled {
            show_reads,
            show_writes,
        } => match access {
            ReferenceAccess::Read => show_reads,
            ReferenceAccess::Write => show_writes,
            ReferenceAccess::Call
            | ReferenceAccess::Value
            | ReferenceAccess::Type
            | ReferenceAccess::Import => true,
        },
    }
}

fn access_counts(sites: &[ReferenceSite]) -> (usize, usize) {
    let reads = sites
        .iter()
        .filter(|site| site.access == ReferenceAccess::Read)
        .count();
    let writes = sites
        .iter()
        .filter(|site| site.access == ReferenceAccess::Write)
        .count();
    (reads, writes)
}

fn usage_summary(reads: usize, writes: usize) -> String {
    format!(
        "{}, {}",
        count_word(reads, "read", "reads"),
        count_word(writes, "write", "writes")
    )
}

fn count_word(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

fn row_label(site: &ReferenceSite) -> String {
    if site.enclosing.is_empty() {
        format!("{}  {}  {}", site.access.label(), site.line, site.preview)
    } else {
        format!(
            "{}  {}  {}  {}",
            site.access.label(),
            site.line,
            site.enclosing,
            site.preview
        )
    }
}

impl super::ReviewApp {
    /// Fill the explain pane for this name. The editor stays where it is.
    pub(super) fn store_references(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        explain: Option<super::explain::ExplainPane>,
    ) {
        let outcome = self.session.as_ref().map(|session| {
            if !session.index_ready {
                return Err("The index is still running.".to_owned());
            }
            let from_file = if file.is_empty() {
                super::call_path::open_path(session)
            } else {
                file.to_owned()
            };
            match session
                .index
                .references_at(name, &from_file, line, column, role)
            {
                ReferenceLookup::Ready(list) => Ok(list),
                ReferenceLookup::Ambiguous => Err("Several symbols share that name.".to_owned()),
                ReferenceLookup::Missing => Err("No symbol resolved for that name.".to_owned()),
            }
        });
        match outcome {
            Some(Ok(list)) => {
                let pane = explain.unwrap_or(super::explain::ExplainPane::Current);
                if let Some(session) = &mut self.session {
                    super::explain::place_references(&mut session.explain, pane, list);
                }
                self.explain_ui.open = true;
                self.error = None;
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
    }

    /// Jump to one use and select its name.
    pub(super) fn open_reference(
        &mut self,
        path: &str,
        line: u32,
        name: &str,
        start: usize,
        end: usize,
    ) {
        let source = if self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, super::Center::Diff { .. }))
        {
            JumpSource::Diff
        } else {
            JumpSource::File
        };
        let dest = self.jumped_view(path, line, name, source);
        self.navigate_with_span(&dest, TabTarget::Current, Some((start, end)));
    }
}

#[cfg(test)]
mod tests {
    use super::AccessMode;
    use super::include_site;
    use super::usage_summary;
    use crate::symbols::ReferenceAccess;

    #[test]
    fn labeled_uses_can_hide_reads_or_writes() {
        let both = AccessMode::Labeled {
            show_reads: true,
            show_writes: true,
        };
        let reads = AccessMode::Labeled {
            show_reads: true,
            show_writes: false,
        };
        assert!(include_site(ReferenceAccess::Read, both));
        assert!(include_site(ReferenceAccess::Write, both));
        assert!(!include_site(ReferenceAccess::Write, reads));
        assert!(include_site(ReferenceAccess::Read, reads));
        assert!(include_site(ReferenceAccess::Call, reads));
        assert!(include_site(ReferenceAccess::Read, AccessMode::Plain));
        assert_eq!(usage_summary(1, 2), "1 read, 2 writes");
        assert_eq!(usage_summary(0, 1), "0 reads, 1 write");
    }

    #[test]
    fn opening_the_list_does_not_move_the_editor() {
        let temp = crate::test_support::TempDir::new("refs-ui");
        let source = "\
struct Nav { deferred_nav: u8 }
fn read(nav: &Nav) -> u8 { nav.deferred_nav }
fn target() {}
";
        std::fs::write(temp.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&temp);
        let field = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "deferred_nav")
            .expect("field")
            .clone();
        let mut app = super::super::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            temp.to_path_buf(),
            index,
            &field.path,
            source,
        ));
        let view = app.tabs.active().view.clone();
        let earlier = app.tabs.earlier().len();
        let text = app
            .session
            .as_ref()
            .unwrap()
            .index
            .line_text(&field.path, field.start_line)
            .unwrap();
        let column = u32::try_from(text.find("deferred_nav").unwrap()).unwrap();
        app.apply(super::super::Cmd::References {
            name: "deferred_nav".to_owned(),
            file: field.path.clone(),
            line: Some(field.start_line),
            column: Some(column),
            role: crate::symbols::NameRole::Field,
            explain: None,
        });
        assert_eq!(app.tabs.active().view.path, view.path);
        assert_eq!(app.tabs.active().view.line, view.line);
        assert_eq!(app.tabs.active().view.name, view.name);
        assert_eq!(app.tabs.earlier().len(), earlier);
        let (path, line, name, start, end, saw_read) = {
            let panes = &app.session.as_ref().unwrap().explain;
            let list = panes.current_refs.as_ref().expect("references");
            let site = &list.sites[0];
            (
                site.path.clone(),
                site.line,
                list.name.clone(),
                site.start,
                site.end,
                list.sites
                    .iter()
                    .any(|site| site.access == ReferenceAccess::Read),
            )
        };
        assert!(saw_read);
        assert!(app.session.as_ref().unwrap().explain.current_path.is_none());
        assert!(app.error.is_none());

        app.apply(super::super::Cmd::OpenReference {
            path: path.clone(),
            line,
            name: name.clone(),
            start,
            end,
        });
        assert_eq!(app.tabs.active().view.path, path);
        assert_eq!(app.tabs.active().view.line, line);
        assert_eq!(app.tabs.active().view.name, name);
        assert!(app.tabs.earlier().len() > earlier);

        app.apply(super::super::Cmd::CallPath {
            name: "target".to_owned(),
            file: field.path.clone(),
            line: Some(3),
            explain: None,
        });
        let panes = &app.session.as_ref().unwrap().explain;
        assert!(panes.current_refs.is_none());
        assert!(panes.current_path.is_some());
    }
}
