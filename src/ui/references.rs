//! Uses of one symbol, listed in Context.
//!
//! Files are a tree. The uses sit under the file. A read or a write is an
//! icon, and the source line is drawn in that file's syntax colors. Opening
//! the list does not move the editor. A row click jumps to that use and
//! selects the name. A binding, a field, or a const can hide reads or writes.

use crate::symbols::ReferenceAccess;
use crate::symbols::ReferenceList;
use crate::symbols::ReferenceLookup;
use crate::symbols::ReferenceSite;
use crate::ui::context::panel::ContextPane;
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

/// The target symbol, its definition link, the read and write totals, and one row per use.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &ReferenceProps<'_>) -> ReferenceReport {
    let list = props.list;
    let mut report = ReferenceReport::default();
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(list.name.as_str()).monospace().strong());
        ui.label("defined at");
        if ui.link(format!("{}:{}", list.path, list.line)).clicked() {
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
    let shown = show_file_tree(ui, list, mode, &mut report);
    if list.sites.is_empty() {
        ui.label("No references found.");
    } else if shown == 0 {
        ui.label("No uses shown.");
    }
    report
}

fn show_file_tree(
    ui: &mut egui::Ui,
    list: &ReferenceList,
    mode: AccessMode,
    report: &mut ReferenceReport,
) -> usize {
    let mut shown = 0usize;
    let mut path = "";
    let mut batch: Vec<(usize, &ReferenceSite)> = Vec::new();
    for (index, site) in list.sites.iter().enumerate() {
        if !include_site(site.access, mode) {
            continue;
        }
        if site.path != path && !batch.is_empty() {
            shown += show_file(ui, list, path, &batch, report);
            batch.clear();
        }
        path = site.path.as_str();
        batch.push((index, site));
    }
    if !batch.is_empty() {
        shown += show_file(ui, list, path, &batch, report);
    }
    shown
}

fn show_file(
    ui: &mut egui::Ui,
    list: &ReferenceList,
    path: &str,
    sites: &[(usize, &ReferenceSite)],
    report: &mut ReferenceReport,
) -> usize {
    let icon = super::file_icons::file_icon(path, super::file_icons::EntryKind::File);
    let header = super::file_icons::icon_label(ui, icon, path);
    egui::CollapsingHeader::new(header)
        .id_salt((list.address.as_str(), path))
        .default_open(true)
        .show(ui, |ui| {
            for (index, site) in sites {
                if show_use(ui, list, *index, site).clicked() {
                    report.events.push(ReferenceEvent::OpenSite {
                        path: site.path.clone(),
                        line: site.line,
                        name: list.name.clone(),
                        start: site.start,
                        end: site.end,
                    });
                }
            }
        });
    sites.len()
}

fn show_use(
    ui: &mut egui::Ui,
    list: &ReferenceList,
    index: usize,
    site: &ReferenceSite,
) -> egui::Response {
    let job = use_job(ui, site);
    let available = ui.available_rect_before_wrap();
    let galley = egui::WidgetText::from(job).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let pad = ui.spacing().button_padding;
    let height = (galley.size().y + 2.0 * pad.y).max(ui.spacing().interact_size.y);
    let (_, rect) = ui.allocate_space(egui::vec2(available.width().max(1.0), height));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id((list.address.as_str(), index)),
            egui::Sense::click(),
        )
        .on_hover_text(site.access.label())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, false);
        if response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pos = egui::pos2(rect.left() + pad.x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, visuals.text_color());
    }
    response
}

fn use_job(ui: &egui::Ui, site: &ReferenceSite) -> egui::text::LayoutJob {
    let text_size = egui::TextStyle::Body.resolve(ui.style()).size;
    let code_font = egui::FontId::monospace(text_size);
    let weak = ui.visuals().weak_text_color();
    let mut job = egui::text::LayoutJob::default();
    if let Some((glyph, mut font)) = super::kit::phosphor_icon(access_icon(site.access)) {
        font.size = text_size;
        job.append(
            &glyph.to_string(),
            0.0,
            egui::TextFormat {
                font_id: font,
                color: access_color(site.access, crate::ui::appearance::Shade::current(ui)),
                valign: egui::Align::Center,
                ..Default::default()
            },
        );
    }
    job.append(
        &format!("  {}", site.line),
        ui.spacing().icon_spacing,
        egui::TextFormat::simple(code_font.clone(), weak),
    );
    if !site.enclosing.is_empty() {
        job.append(
            &format!("  {}", site.enclosing),
            0.0,
            egui::TextFormat::simple(egui::FontId::proportional(text_size), weak),
        );
    }
    job.append("  ", 0.0, egui::TextFormat::simple(code_font.clone(), weak));
    append_preview(
        &mut job,
        site,
        &code_font,
        ui.visuals().text_color(),
        crate::ui::appearance::Shade::current(ui),
    );
    job
}

fn append_preview(
    job: &mut egui::text::LayoutJob,
    site: &ReferenceSite,
    font: &egui::FontId,
    fallback: egui::Color32,
    shade: crate::ui::appearance::Shade,
) {
    let text = site.preview.as_str();
    if text.is_empty() {
        return;
    }
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    let mut cursor = 0usize;
    for token in &site.colors {
        let start = crate::idx(token.start).min(text.len());
        let end = crate::idx(token.end).min(text.len());
        if end <= cursor
            || start >= text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            continue;
        }
        let start = start.max(cursor);
        if !text.is_char_boundary(start) {
            continue;
        }
        if start > cursor {
            job.append(&text[cursor..start], 0.0, format(fallback));
        }
        job.append(
            &text[start..end],
            0.0,
            format(super::text_view::token_color(token.kind, shade)),
        );
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        job.append(&text[cursor..], 0.0, format(fallback));
    }
}

fn access_icon(access: ReferenceAccess) -> &'static str {
    match access {
        ReferenceAccess::Read => "eye",
        ReferenceAccess::Write => "pencil-simple",
        ReferenceAccess::Call => "arrow-right",
        ReferenceAccess::Value => "arrow-bend-up-right",
        ReferenceAccess::Type => "tag",
        ReferenceAccess::Import => "package",
    }
}

fn access_color(access: ReferenceAccess, shade: crate::ui::appearance::Shade) -> egui::Color32 {
    match shade {
        crate::ui::appearance::Shade::Dark => dark_access_color(access),
        crate::ui::appearance::Shade::Light => light_access_color(access),
    }
}

fn dark_access_color(access: ReferenceAccess) -> egui::Color32 {
    match access {
        ReferenceAccess::Read => egui::Color32::from_rgb(130, 190, 255),
        ReferenceAccess::Write => egui::Color32::from_rgb(255, 170, 110),
        ReferenceAccess::Call => egui::Color32::from_rgb(198, 160, 246),
        ReferenceAccess::Value | ReferenceAccess::Type => egui::Color32::from_rgb(120, 210, 190),
        ReferenceAccess::Import => egui::Color32::from_rgb(230, 190, 120),
    }
}

fn light_access_color(access: ReferenceAccess) -> egui::Color32 {
    match access {
        ReferenceAccess::Read => egui::Color32::from_rgb(0, 99, 177),
        ReferenceAccess::Write => egui::Color32::from_rgb(168, 78, 12),
        ReferenceAccess::Call => egui::Color32::from_rgb(121, 80, 190),
        ReferenceAccess::Value | ReferenceAccess::Type => egui::Color32::from_rgb(0, 122, 110),
        ReferenceAccess::Import => egui::Color32::from_rgb(152, 96, 16),
    }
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
        access_mark(ui, ReferenceAccess::Read);
        if ui.checkbox(&mut show_reads, "Reads").changed() {
            ui.data_mut(|data| data.insert_temp(reads_id, show_reads));
        }
        access_mark(ui, ReferenceAccess::Write);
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

fn access_mark(ui: &mut egui::Ui, access: ReferenceAccess) {
    let Some((glyph, font)) = super::kit::phosphor_icon(access_icon(access)) else {
        return;
    };
    ui.label(
        egui::RichText::new(glyph.to_string())
            .font(font)
            .color(access_color(
                access,
                crate::ui::appearance::Shade::current(ui),
            )),
    );
}

impl super::ReviewApp {
    /// Fill the context pane for this name. The editor stays where it is.
    pub(super) fn store_references(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        context_pane: Option<super::context::panel::ContextPane>,
    ) {
        let pane = context_pane.unwrap_or(ContextPane::Current);
        let outcome = self.session.as_ref().map(|session| {
            let Some(index) = session.index_for(pane) else {
                return Err(
                    "The index for this revision is unavailable or still running.".to_owned(),
                );
            };
            let from_file = if file.is_empty() {
                super::call_path::open_path(session)
            } else {
                file.to_owned()
            };
            match index.references_at(
                name,
                session.source_path(pane, &from_file),
                line,
                column,
                role,
            ) {
                ReferenceLookup::Ready(list) => Ok(list),
                ReferenceLookup::Ambiguous => Err("Several symbols share that name.".to_owned()),
                ReferenceLookup::Missing => Err("No symbol resolved for that name.".to_owned()),
            }
        });
        match outcome {
            Some(Ok(list)) => {
                if let Some(session) = &mut self.session {
                    super::context::panel::place_references(&mut session.context, pane, list);
                }
                self.context_ui.open = true;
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
        pane: ContextPane,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let site = super::context::panel::refs_in(&session.context, pane)
            .filter(|list| list.name == name)
            .and_then(|list| {
                list.sites.iter().find(|site| {
                    site.path == path && site.line == line && site.start == start && site.end == end
                })
            });
        let Some(target) = site.and_then(|site| {
            reference_target(session, pane, &site.path, site.line, (site.start, site.end))
        }) else {
            self.error = Some("This reference is stale. Refresh the reference list.".to_owned());
            return;
        };
        let source = if matches!(session.center, super::Center::Diff { .. }) {
            JumpSource::Diff
        } else {
            JumpSource::File
        };
        let mut dest = self.jumped_view_on(path, line, name, source, pane);
        dest.reference = Some(target);
        self.navigate(&dest, TabTarget::Current);
    }
}

pub(super) fn reference_target(
    session: &super::Session,
    pane: ContextPane,
    path: &str,
    line: u32,
    span: (usize, usize),
) -> Option<crate::shell::ReferenceTarget> {
    let index = session.index_for(pane)?;
    let line = index.line_text(path, line)?;
    let len = span.1.checked_sub(span.0)?;
    let token: String = line.chars().skip(span.0).take(len).collect();
    if token.is_empty() || token.chars().count() != len {
        return None;
    }
    let mut target = line_target(session, pane, path)?;
    target.span = span;
    target.token = token;
    Some(target)
}

/// A caret at column zero, guarded by the same source check as a token.
pub(super) fn line_target(
    session: &super::Session,
    pane: ContextPane,
    path: &str,
) -> Option<crate::shell::ReferenceTarget> {
    let source = match session.center {
        super::Center::Diff { .. } => {
            let oid = match pane {
                ContextPane::Before => session.before_oid()?,
                ContextPane::Current => &session.review_oid,
            };
            crate::shell::ReferenceSource::Commit(oid.to_owned())
        }
        super::Center::File { .. } => crate::shell::ReferenceSource::Worktree(
            session.index_for(pane)?.source_blob_id(path)?.to_owned(),
        ),
        super::Center::None => return None,
    };
    Some(crate::shell::ReferenceTarget {
        source_path: path.to_owned(),
        source,
        span: (0, 0),
        token: String::new(),
    })
}

impl crate::shell::ReferenceTarget {
    pub(super) fn matches_text(&self, text: &str) -> bool {
        let (start, end) = self.span;
        text.chars()
            .skip(start)
            .take(end - start)
            .eq(self.token.chars())
    }
}

#[cfg(test)]
mod tests {
    use super::AccessMode;
    use super::include_site;
    use super::usage_summary;
    use crate::symbols::ReferenceAccess;

    #[test]
    fn empty_list_still_identifies_the_target() {
        let list = super::ReferenceList {
            name: "previous".into(),
            kind: "binding".into(),
            path: "src/thread.rs".into(),
            line: 130,
            address: "reviewable://worktree/src/thread.rs#sym/binding:previous@42".into(),
            sites: Vec::new(),
            omitted: 0,
        };
        let output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            let _ = super::show(ui, &super::ReferenceProps { list: &list });
        });
        let visible = |label: &str| {
            output.shapes.iter().any(|item| {
                matches!(&item.shape, egui::Shape::Text(text) if text.galley.text() == label)
            })
        };
        assert!(visible("previous"));
        assert!(visible("src/thread.rs:130"));
        output.drop_without_applying_deltas();
    }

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
            context_pane: None,
        });
        assert_eq!(app.tabs.active().view.path, view.path);
        assert_eq!(app.tabs.active().view.line, view.line);
        assert_eq!(app.tabs.active().view.name, view.name);
        assert_eq!(app.tabs.earlier().len(), earlier);
        let (path, line, name, start, end, saw_read) = {
            let panes = &app.session.as_ref().unwrap().context;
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
        assert!(app.session.as_ref().unwrap().context.current_path.is_none());
        assert!(app.error.is_none());

        app.apply(super::super::Cmd::OpenReference {
            pane: super::ContextPane::Current,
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
            column: None,
            role: crate::symbols::NameRole::Value,
            context_pane: None,
        });
        let panes = &app.session.as_ref().unwrap().context;
        assert!(panes.current_refs.is_some());
        assert!(panes.current_path.is_some());
    }
}
