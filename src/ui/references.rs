//! References list for any symbol: functions, variables, types, constants, and fields.
//!
//! Renders the target symbol heading, a link to its definition, an optional
//! `Show tests` toggle when test references exist, and clickable references
//! grouped by file with highlighted source snippets.

use crate::symbols::ReferenceKind;
use crate::symbols::ReferenceList;
use crate::symbols::SymbolReference;

const SNIPPET_MAX_CHARS: usize = 96;
const SNIPPET_SIZE: f32 = 12.0;

/// Stored references list for one Explain pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ReferencesView {
    pub list: ReferenceList,
}

impl ReferencesView {
    pub(in crate::ui) const fn new(list: ReferenceList) -> Self {
        Self { list }
    }
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct ReferencesProps<'a> {
    pub view: &'a ReferencesView,
}

/// User actions emitted by [`show`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ReferencesEvent {
    /// Jump to one reference occurrence and select its span.
    Reference {
        path: String,
        line: u32,
        start_col: usize,
        end_col: usize,
        name: String,
        address: String,
    },
    /// Jump to the target symbol's definition.
    Definition {
        path: String,
        line: u32,
        name: String,
        address: String,
    },
    /// Switch to the call path graph for this function.
    CallPath {
        path: String,
        line: u32,
        name: String,
    },
}

/// Output from one painted frame of [`show`].
#[derive(Default)]
pub(in crate::ui) struct ReferencesReport {
    pub events: Vec<ReferencesEvent>,
}

/// No stored choice means test references stay visible so locals and helpers
/// inside tests are never hidden by surprise.
pub(super) fn remembered_show_tests(stored: Option<bool>) -> bool {
    stored.unwrap_or(true)
}

/// Paints the references panel content. Widget ids are salted from `ui`,
/// so a host showing two panes wraps each in its own `push_id`.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &ReferencesProps<'_>) -> ReferencesReport {
    let list = &props.view.list;
    let mut report = ReferencesReport::default();

    paint_header(ui, list, &mut report.events);
    let show_tests = paint_test_toggle(ui, list);

    if list.definitions > 1 {
        ui.label(
            egui::RichText::new(format!(
                "{} definitions share the name {}. Only references to this definition are shown.",
                list.definitions, list.target
            ))
            .small()
            .weak(),
        );
    }

    let visible: Vec<&SymbolReference> = list
        .references
        .iter()
        .filter(|item| show_tests || !item.test)
        .collect();
    let hidden_tests = list.references.len().saturating_sub(visible.len());

    if visible.is_empty() {
        if hidden_tests > 0 {
            ui.label(format!("No non-test references ({hidden_tests} in tests)."));
        } else {
            ui.label("No references found.");
        }
        return report;
    }

    let file_count = ReferenceList::file_count(&visible);
    ui.label(
        egui::RichText::new(summary_text(visible.len(), file_count, hidden_tests))
            .small()
            .weak(),
    );
    ui.add_space(4.0);

    let mut current_file = "";
    for (row_index, item) in visible.iter().enumerate() {
        if item.path != current_file {
            if !current_file.is_empty() {
                ui.add_space(6.0);
            }
            current_file = item.path.as_str();
            let count = visible
                .iter()
                .filter(|entry| entry.path == current_file)
                .count();
            paint_file_header(ui, current_file, count);
        }
        if paint_reference_row(ui, row_index, item) {
            report.events.push(ReferencesEvent::Reference {
                path: item.path.clone(),
                line: item.line,
                start_col: item.start_col,
                end_col: item.end_col,
                name: list.target.clone(),
                address: item.address.clone(),
            });
        }
    }

    report
}

fn paint_header(ui: &mut egui::Ui, list: &ReferenceList, events: &mut Vec<ReferencesEvent>) {
    ui.label(egui::RichText::new(format!("References to {}", list.target)).strong());
    ui.horizontal_wrapped(|ui| {
        if !list.kind.is_empty() {
            ui.label(egui::RichText::new(&list.kind).small().weak());
        }
        if !list.path.is_empty() && list.line > 0 {
            let def_label = format!("{}:{}", list.path, list.line);
            if ui
                .small_button(def_label)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Open definition")
                .clicked()
            {
                events.push(ReferencesEvent::Definition {
                    path: list.path.clone(),
                    line: list.line,
                    name: list.target.clone(),
                    address: list.address.clone(),
                });
            }
        }
        if list.is_function
            && ui
                .small_button("Call path")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Show call path to this function")
                .clicked()
        {
            events.push(ReferencesEvent::CallPath {
                path: list.path.clone(),
                line: list.line,
                name: list.target.clone(),
            });
        }
    });
}

fn paint_test_toggle(ui: &mut egui::Ui, list: &ReferenceList) -> bool {
    if !list.has_tests() {
        return true;
    }
    let tests_id = ui.make_persistent_id("references-show-tests");
    let mut include = remembered_show_tests(ui.data(|data| data.get_temp(tests_id)));
    if ui.checkbox(&mut include, "Show tests").changed() {
        ui.data_mut(|data| data.insert_temp(tests_id, include));
    }
    include
}

fn summary_text(refs: usize, files: usize, hidden_tests: usize) -> String {
    let ref_word = if refs == 1 { "reference" } else { "references" };
    let file_part = if files > 1 {
        format!(" in {files} files")
    } else {
        String::new()
    };
    let hidden_part = if hidden_tests > 0 {
        format!(" ({hidden_tests} in tests hidden)")
    } else {
        String::new()
    };
    format!("{refs} {ref_word}{file_part}{hidden_part}")
}

fn paint_file_header(ui: &mut egui::Ui, path: &str, count: usize) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(path).strong().small());
        ui.label(egui::RichText::new(format!("({count})")).small().weak());
    });
}

fn paint_reference_row(ui: &mut egui::Ui, row_index: usize, item: &SymbolReference) -> bool {
    let id = ui.make_persistent_id(("ref-row", row_index, &item.path, item.line, item.start_col));
    let width = ui.available_width().max(1.0);
    let inner = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .corner_radius(4.0)
        .show(ui, |ui| {
            ui.set_width((width - 12.0).max(1.0));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new(format!(":{}", item.line))
                        .monospace()
                        .small()
                        .weak(),
                );
                ui.label(
                    egui::RichText::new(item.kind.label())
                        .small()
                        .color(kind_color(item.kind)),
                );
                if item.test {
                    ui.label(
                        egui::RichText::new("test")
                            .small()
                            .color(egui::Color32::from_rgb(176, 150, 224)),
                    );
                }
                if let Some(enclosing) = &item.enclosing {
                    ui.label(
                        egui::RichText::new(format!("in {enclosing}"))
                            .small()
                            .weak(),
                    );
                }
            });
            let snippet = snippet_window(&item.line_text, item.start_col, item.end_col);
            let job = snippet_job(ui, &snippet);
            ui.add(egui::Label::new(job).selectable(false).wrap());
        });

    let response = ui
        .interact(inner.response.rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter().rect_filled(
            inner.response.rect,
            4.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 16),
        );
    }
    response.clicked()
}

fn kind_color(kind: ReferenceKind) -> egui::Color32 {
    match kind {
        ReferenceKind::Write => egui::Color32::from_rgb(240, 178, 96),
        ReferenceKind::Call => egui::Color32::from_rgb(122, 194, 248),
        ReferenceKind::Value => egui::Color32::from_rgb(196, 170, 240),
        ReferenceKind::Type => egui::Color32::from_rgb(126, 214, 178),
        ReferenceKind::Import => egui::Color32::from_rgb(170, 184, 200),
        ReferenceKind::Read => egui::Color32::from_rgb(168, 176, 186),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snippet {
    before: String,
    matched: String,
    after: String,
}

fn snippet_window(line: &str, start_col: usize, end_col: usize) -> Snippet {
    let chars: Vec<char> = line.chars().collect();
    let trim_start = chars
        .iter()
        .position(|ch| !ch.is_whitespace())
        .unwrap_or(chars.len());
    let trim_end = chars
        .iter()
        .rposition(|ch| !ch.is_whitespace())
        .map_or(trim_start, |idx| idx + 1);
    let trimmed = &chars[trim_start..trim_end];
    if trimmed.is_empty() {
        return Snippet {
            before: String::new(),
            matched: String::new(),
            after: String::new(),
        };
    }

    let rel_start = start_col.saturating_sub(trim_start).min(trimmed.len());
    let rel_end = end_col
        .saturating_sub(trim_start)
        .clamp(rel_start, trimmed.len());

    let (win_start, win_end, lead, trail) = if trimmed.len() <= SNIPPET_MAX_CHARS {
        (0, trimmed.len(), false, false)
    } else {
        let match_len = rel_end.saturating_sub(rel_start);
        let budget = SNIPPET_MAX_CHARS.saturating_sub(match_len);
        let left = budget / 3;
        let win_start = rel_start.saturating_sub(left);
        let win_end = (win_start + SNIPPET_MAX_CHARS).min(trimmed.len());
        let win_start = win_end.saturating_sub(SNIPPET_MAX_CHARS);
        (win_start, win_end, win_start > 0, win_end < trimmed.len())
    };

    let mut before = String::new();
    if lead {
        before.push('…');
    }
    before.extend(&trimmed[win_start..rel_start.max(win_start)]);

    let matched: String = trimmed
        [rel_start.clamp(win_start, win_end)..rel_end.clamp(win_start, win_end)]
        .iter()
        .collect();

    let mut after: String = trimmed[rel_end.min(win_end)..win_end].iter().collect();
    if trail {
        after.push('…');
    }

    Snippet {
        before,
        matched,
        after,
    }
}

fn snippet_job(ui: &egui::Ui, snippet: &Snippet) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(SNIPPET_SIZE);
    let normal = egui::TextFormat::simple(font.clone(), ui.visuals().text_color());
    let accent = ui.visuals().hyperlink_color;
    let highlight = egui::TextFormat {
        font_id: font,
        color: accent,
        background: egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
        ..Default::default()
    };
    if !snippet.before.is_empty() {
        job.append(&snippet.before, 0.0, normal.clone());
    }
    if !snippet.matched.is_empty() {
        job.append(&snippet.matched, 0.0, highlight);
    }
    if !snippet.after.is_empty() {
        job.append(&snippet.after, 0.0, normal);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::ReferencesEvent;
    use super::ReferencesProps;
    use super::ReferencesView;
    use super::Snippet;
    use super::remembered_show_tests;
    use super::snippet_window;
    use crate::symbols::ReferenceKind;
    use crate::symbols::ReferenceList;
    use crate::symbols::SymbolReference;

    fn sample_view() -> ReferencesView {
        ReferencesView::new(ReferenceList {
            target: "total".to_owned(),
            kind: "binding".to_owned(),
            address: "reviewable://worktree/src/calc.rs#sym/var:total@b20".to_owned(),
            path: "src/calc.rs".to_owned(),
            line: 2,
            is_function: false,
            definitions: 1,
            references: vec![
                SymbolReference {
                    path: "src/calc.rs".to_owned(),
                    line: 3,
                    start_col: 4,
                    end_col: 9,
                    kind: ReferenceKind::Write,
                    enclosing: Some("sum".to_owned()),
                    test: false,
                    line_text: "    total += item;".to_owned(),
                    address: "reviewable://worktree/src/calc.rs#ref=b40..b45".to_owned(),
                },
                SymbolReference {
                    path: "src/calc.rs".to_owned(),
                    line: 5,
                    start_col: 4,
                    end_col: 9,
                    kind: ReferenceKind::Read,
                    enclosing: Some("sum".to_owned()),
                    test: false,
                    line_text: "    total".to_owned(),
                    address: "reviewable://worktree/src/calc.rs#ref=b60..b65".to_owned(),
                },
            ],
        })
    }

    #[test]
    fn snippet_trims_indent_and_preserves_highlighted_span() {
        let snippet = snippet_window("        total += item;", 8, 13);
        assert_eq!(
            snippet,
            Snippet {
                before: String::new(),
                matched: "total".to_owned(),
                after: " += item;".to_owned(),
            }
        );
    }

    #[test]
    fn snippet_windows_long_lines_around_match() {
        let line = format!("    {}target_var{}", "a".repeat(80), "b".repeat(80));
        let snippet = snippet_window(&line, 84, 94);
        assert_eq!(snippet.matched, "target_var");
        assert!(snippet.before.starts_with('…'));
        assert!(snippet.after.ends_with('…'));
    }

    #[test]
    fn show_tests_defaults_to_visible() {
        assert!(remembered_show_tests(None));
        assert!(!remembered_show_tests(Some(false)));
        assert!(remembered_show_tests(Some(true)));
    }

    #[test]
    fn clicking_a_reference_emits_open_reference_with_exact_span() {
        let ctx = egui::Context::default();
        let view = sample_view();
        let props = ReferencesProps { view: &view };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 480.0));
        let run = |time, events| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut report = None;
            let output = ctx.run_ui(input, |ui| {
                report = Some(super::show(ui, &props));
            });
            output.drop_without_applying_deltas();
            report.expect("painted")
        };

        let _ = run(0.0, Vec::new());
        // Click inside the first reference row below heading + subtitle + summary + file header.
        let mut clicked = None;
        for step in 0..20 {
            let y = 75.0 + f32::from(u8::try_from(step).unwrap_or(0)) * 8.0;
            let at = egui::pos2(120.0, y);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let t = f64::from(step) * 0.2 + 0.1;
            let _ = run(t, vec![egui::Event::PointerMoved(at)]);
            let _ = run(t + 0.05, vec![press(true)]);
            let report = run(t + 0.1, vec![press(false)]);
            if let Some(event) = report.events.into_iter().next() {
                clicked = Some(event);
                break;
            }
        }
        assert_eq!(
            clicked,
            Some(ReferencesEvent::Reference {
                path: "src/calc.rs".to_owned(),
                line: 3,
                start_col: 4,
                end_col: 9,
                name: "total".to_owned(),
                address: "reviewable://worktree/src/calc.rs#ref=b40..b45".to_owned(),
            })
        );
    }
}
