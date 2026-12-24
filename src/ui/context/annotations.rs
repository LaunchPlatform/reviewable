//! The model can propose text. The host alone supplies paths, revisions and offsets.
use super::{Location, Range, State, Status, motion};
use crate::ui::kit;
use crate::ui::kit::AnnotationKind;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    quote: String,
    note: String,
}

/// Some models return only the annotation object or repeat it after labeled prose.
/// Extract display text only. Proposals still require a validated reviewable block.
pub(super) fn annotation_answer(text: &str) -> Option<String> {
    let text = text.trim();
    let (labels, json) = if let Some(fenced) = text.strip_suffix("```") {
        let (labels, block) = fenced.rsplit_once("```")?;
        let (language, json) = block.split_once('\n')?;
        if !language.trim().is_empty() && !language.trim().eq_ignore_ascii_case("json") {
            return None;
        }
        (labels, json)
    } else if text.starts_with('{') {
        ("", text)
    } else {
        text.split_at(text.rfind("\n{")?)
    };
    // Serde also accepts a positional array for a struct. Keep array examples intact.
    if !json.trim_start().starts_with('{') {
        return None;
    }
    let Call { quote, note } = serde_json::from_str(json).ok()?;
    if quote.trim().is_empty() || note.trim().is_empty() {
        return None;
    }
    if !labels.is_empty() {
        let rest = labels
            .strip_prefix("quote:")?
            .trim_start()
            .strip_prefix(&quote)?
            .trim_start()
            .strip_prefix("note:")?;
        if rest.trim() != note {
            return None;
        }
    }
    Some(format!("{quote}\n\n{note}"))
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub(super) struct Proposal {
    pub(super) lines: Range,
    column: usize,
    quote: String,
    pub(super) note: String,
}

impl Proposal {
    pub(super) fn matches_selection(&self, text: &str, column: usize) -> bool {
        self.column == column && self.quote == text
    }
    fn resolve(call: Call, selected: &str, scope: &Range, column: usize) -> Option<Self> {
        let Call { quote, note } = call;
        if quote.trim().is_empty() || quote.len() > 512 || !valid_note(&note) {
            return None;
        }
        let index = selected.find(&quote)?;
        // Start one character later so overlapping occurrences also count.
        if selected[selected.ceil_char_boundary(index + 1)..].contains(&quote) {
            return None;
        }
        let prefix = &selected[..index];
        let start = scope
            .start
            .checked_add(u32::try_from(prefix.matches('\n').count()).ok()?)?;
        let end = start.checked_add(u32::try_from(quote.matches('\n').count()).ok()?)?;
        if start == 0 || end > scope.end {
            return None;
        }
        let column = prefix.rsplit_once('\n').map_or_else(
            || column + prefix.chars().count(),
            |(_, last)| last.chars().count(),
        );
        Some(Self {
            lines: Range {
                base: scope.base,
                start,
                end,
            },
            column,
            quote,
            note,
        })
    }

    pub(super) fn excerpt(&self) -> crate::shell::Excerpt {
        let end = self.quote.rsplit_once('\n').map_or_else(
            || self.column.saturating_add(self.quote.chars().count()),
            |(_, last)| last.chars().count(),
        );
        crate::shell::Excerpt {
            start: self.column,
            end,
        }
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        let side = if self.lines.base {
            "Original"
        } else {
            "Reviewed"
        };
        ui.weak(format!(
            "{side} · Line {} · Column {}",
            self.lines.start,
            self.column.saturating_add(1)
        ));
        ui.monospace(&self.quote);
        ui.label(&self.note);
    }
    pub(super) fn card(&self, ui: &mut egui::Ui) -> bool {
        AnnotationKind::Ai
            .frame(ui)
            .show(ui, |ui| {
                AnnotationKind::Ai.heading(ui, "Proposed note");
                self.show(ui);
                ui.add(kit::button("Show inline"))
                    .on_hover_text("Keep this note locally on the matching source")
                    .clicked()
            })
            .inner
    }
}

/// Parse only a complete final tool block. Invalid output remains readable Markdown.
pub(super) fn parse<'a>(
    text: &'a str,
    selected: &str,
    scope: &Range,
    column: usize,
) -> Option<(&'a str, Vec<Proposal>)> {
    let (summary, block) = tool_block(text)?;
    let mut proposals = Vec::new();
    for line in block.lines() {
        if proposals.len() >= 6 || line.len() > 8192 {
            return None;
        }
        let call = serde_json::from_str(line).ok()?;
        let proposal = Proposal::resolve(call, selected, scope, column)?;
        if proposals.contains(&proposal) {
            return None;
        }
        proposals.push(proposal);
    }
    (!proposals.is_empty()).then_some((summary, proposals))
}

// Only the host determines the note key and base version. Old requests never
// acquire permission to edit another note, even if its quote is identical.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Revision {
    pub(super) version: usize,
    pub(super) replacement: Option<String>,
    applied: bool,
}

impl Revision {
    pub(super) fn new(version: usize) -> Self {
        Self {
            version,
            replacement: None,
            applied: false,
        }
    }
    pub(super) fn card(&self, ui: &mut egui::Ui) -> bool {
        let Some(text) = &self.replacement else {
            return false;
        };
        AnnotationKind::Ai
            .frame(ui)
            .show(ui, |ui| {
                AnnotationKind::Ai.heading(
                    ui,
                    &format!(
                        "Proposed revision of version {}",
                        self.version.saturating_add(1)
                    ),
                );
                ui.label(text);
                if self.applied {
                    ui.weak("Applied");
                    false
                } else {
                    ui.add(kit::button("Replace note"))
                        .on_hover_text("Keep the previous wording in version history")
                        .clicked()
                }
            })
            .inner
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceCall {
    replace: String,
}
fn valid_note(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 1024 && !text.chars().any(char::is_control)
}
pub(super) fn replacement<'a>(text: &'a str, current: &str) -> Option<(&'a str, String)> {
    let (summary, block) = tool_block(text)?;
    if block.len() > 8192 || block.contains('\n') {
        return None;
    }
    let call: ReplaceCall = serde_json::from_str(block).ok()?;
    (valid_note(&call.replace) && call.replace != current).then_some((summary, call.replace))
}

fn tool_block(text: &str) -> Option<(&str, &str)> {
    let (summary, block) = text
        .trim_end()
        .strip_suffix("\n```")?
        .split_once("```reviewable\n")?;
    (summary.is_empty() || summary.ends_with('\n')).then_some((summary.trim_end(), block))
}

impl super::Note {
    pub(super) fn revision_option(&mut self, ui: &mut egui::Ui) {
        if self.annotation.is_none() || self.input.model < super::MODELS.len() {
            self.revision_target = None;
            return;
        }
        let mut enabled = self.revision_target == Some(self.input.model);
        ui.checkbox(&mut enabled, "Revise this note · share current text")
            .on_hover_text("Ask for replacement wording. You choose whether to apply it.");
        self.revision_target = enabled.then_some(self.input.model);
    }

    fn change_text(&mut self, text: String) -> bool {
        let Some(p) = &mut self.annotation else {
            return false;
        };
        if p.note == text || !valid_note(&text) {
            return false;
        }
        self.versions.push(std::mem::replace(&mut p.note, text));
        self.revision_target = None;
        true
    }
    pub(super) fn restore_version(&mut self, index: usize) -> bool {
        let Some(text) = self.versions.get(index).cloned() else {
            return false;
        };
        self.change_text(text)
    }

    pub(super) fn show_annotation(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(p) = &self.annotation else {
            return false;
        };
        p.show(ui);
        if self.versions.is_empty() {
            return false;
        }
        let mut restore = None;
        egui::CollapsingHeader::new(format!(
            "Version history · current v{}",
            self.versions.len() + 1
        ))
        .id_salt(("note-history", self.key))
        .show(ui, |ui| {
            for (i, old) in self.versions.iter().enumerate().rev() {
                ui.push_id(i, |ui| {
                    ui.separator();
                    ui.weak(format!("Version {}", i + 1));
                    ui.label(old);
                    if old != &p.note && ui.add(kit::small_button("Restore")).clicked() {
                        restore = Some(i);
                    }
                });
            }
        });
        restore.is_some_and(|i| self.restore_version(i))
    }
}

impl State {
    pub(super) fn replace_annotation(&mut self, id: u64) {
        let Some(m) = self.book.message(id) else {
            return;
        };
        let (Some(thread), Some(r)) = (m.thread, &m.revision) else {
            return;
        };
        let Some(text) = r.replacement.clone() else {
            return;
        };
        if r.applied || m.status != Status::Complete {
            return;
        }
        let version = r.version;
        let model = m.model;
        let Some(n) = self.book.notes.iter_mut().find(|n| n.key == thread) else {
            return;
        };
        let doc = &n.location.document;
        let notice = if n.versions.len() != version {
            Some("This note has changed. Request a revision of the current version.")
        } else if self.book.models.find(model).is_none()
            || n.dismissed
            || !self
                .document
                .as_ref()
                .is_some_and(|d| d.matches(doc) && d.before_path == doc.before_path)
        {
            Some("Reopen the original source and restore the note with the model enabled.")
        } else if n.change_text(text) {
            self.dirty = true;
            n.collapsed = false;
            self.reveal_code = Some(thread);
            self.jump = Some(n.location.clone());
            None
        } else {
            return;
        };
        if let Some(m) = self.book.message(id) {
            m.annotation_notice = notice;
            if let Some(r) = &mut m.revision {
                r.applied = notice.is_none();
            }
        }
    }
}

impl State {
    pub(super) fn pin(&mut self, id: u64, index: usize) {
        let Some(m) = self.book.message(id) else {
            return;
        };
        let (Some(thread), Some(proposal)) = (m.thread, m.proposals.get(index).cloned()) else {
            return;
        };
        let model = m.model;
        if m.status != Status::Complete {
            return;
        }
        let Some(parent) = self.book.notes.iter().find(|n| n.key == thread) else {
            return;
        };
        let doc = &parent.location.document;
        if self.book.models.find(model).is_none()
            || !self
                .document
                .as_ref()
                .is_some_and(|d| d.matches(doc) && d.before_path == doc.before_path)
        {
            if let Some(m) = self.book.message(id) {
                m.annotation_notice =
                    Some("Return to the original source with the model enabled to show this note.");
            }
            return;
        }
        let location = Location {
            document: doc.clone(),
            lines: Some(proposal.lines.clone()),
        };
        let existing = self
            .book
            .notes
            .iter()
            .find(|n| {
                n.annotation.as_ref().is_some_and(|p| {
                    p.lines == proposal.lines
                        && p.matches_selection(&proposal.quote, proposal.column)
                        // The card belongs to the initial wording, even after two notes converge.
                        && n.versions.first().unwrap_or(&p.note) == &proposal.note
                }) && n.location.document.matches(doc)
                    && n.location.document.before_path == doc.before_path
            })
            .map(|n| n.key);
        let key = existing.unwrap_or_else(|| self.book.note(location.clone()));
        if let Some(n) = self.book.notes.iter_mut().find(|n| n.key == key) {
            if n.annotation.is_none() {
                n.editing = false;
                n.input.model = model;
                n.annotation = Some(proposal);
            }
            n.collapsed = false;
            n.dismissed = false;
        }
        if let Some(m) = self.book.message(id) {
            m.annotation_notice = None;
        }
        self.entry = Some((key, motion::Entry::Restored));
        self.reveal_code = Some(key);
        self.jump = Some(location);
        self.dirty = true;
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn example(
    ui: &mut egui::Ui,
    source: impl FnOnce(&mut egui::Ui) -> egui::UiBuilder,
) {
    let p=Proposal{lines:Range{base:false,start:8,end:8},column:10,quote:"cache.take()".into(),note:"Takes the current value and leaves the slot empty. Check what the next read should return.".into()};
    let id = ui.make_persistent_id("pinned");
    if p.card(ui) && ui.data(|d| d.get_temp::<super::Note>(id).is_none()) {
        let mut book = super::Book::default();
        book.note(Location {
            document: super::Document {
                repo: "example".into(),
                view: crate::ui::fixtures::view("cache.rs", super::ViewKind::File, 8, "cache"),
                blob: None,
                before_path: None,
            },
            lines: Some(p.lines.clone()),
        });
        let mut note = book.notes.remove(0);
        note.annotation = Some(p);
        note.input.model = 4;
        ui.data_mut(|d| d.insert_temp(id, note));
    }
    if let Some(mut note) = ui.data(|d| d.get_temp::<super::Note>(id)) {
        ui.separator();
        let column = source(ui);
        ui.scope_builder(column, |ui| {
            AnnotationKind::Ai.show(ui, |ui| {
                AnnotationKind::Ai.heading(ui, "Agent note");
                note.show_annotation(ui);
                if note.versions.is_empty() {
                    note.revision_option(ui);
                    let mut revision = Revision::new(0);
                    revision.replacement = Some(
                        "Moves the value out of the cache. The next read sees an empty slot."
                            .into(),
                    );
                    if note.revision_target.is_some()
                        && revision.card(ui)
                        && let Some(text) = revision.replacement
                    {
                        note.change_text(text);
                    }
                }
            });
        });
        ui.data_mut(|d| d.insert_temp(id, note));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_accepts_only_one_text_change_without_target_fields() {
        for block in [
            r#"{"replace":"old"}"#,
            r#"{"replace":" "}"#,
            r#"{"replace":"new","id":42}"#,
            r#"{"replace":"a","replace":"b"}"#,
            "{\"replace\":\"a\"}\n{\"replace\":\"b\"}",
        ] {
            let text = format!("```reviewable\n{block}\n```");
            assert!(replacement(&text, "old").is_none());
        }
        let text = "```reviewable\n{\"replace\":\"new\"}\n```";
        assert!(parse(text, "new", &SCOPE, 0).is_none());
        assert!(replacement(&format!("{text}\nunfinished"), "old").is_none());
    }
    #[test]
    fn only_matching_json_echoes_are_unwrapped() {
        let labels = "quote: 東京 note: Calls `x()`.";
        let data = r#"{"note":"Calls `x()`.","quote":"東京"}"#;
        for suffix in [data.to_owned(), format!("```JSON\r\n{data}\r\n```")] {
            let text = format!("{labels}\r\n{suffix}");
            assert_eq!(
                super::annotation_answer(&text).as_deref(),
                Some("東京\n\nCalls `x()`.")
            );
        }
        for suffix in [
            "```json\n[\"東京\",\"Calls `x()`.\"]\n```".to_owned(),
            format!("```reviewable\n{data}\n```"),
            format!("{data}\nMore details."),
            format!("{data}\n{data}"),
        ] {
            assert!(super::annotation_answer(&suffix).is_none());
            assert!(super::annotation_answer(&format!("{labels}\n{suffix}")).is_none());
        }
    }

    const SCOPE: Range = Range {
        base: true,
        start: 25,
        end: 27,
    };
    #[test]
    fn unique_quotes_use_original_unicode_columns_and_line_boundaries() {
        let text = "Explanation\n\n```reviewable\n{\"quote\":\"x()\",\"note\":\"First call\"}\n{\"quote\":\"y(\\n  2)\",\"note\":\"Another call\"}\n```\n";
        let (summary, p) = parse(text, "東京 x()\n  y(\n  2)", &SCOPE, 4).unwrap();
        assert_eq!(summary, "Explanation");
        assert_eq!(p[0].column, 7);
        assert_eq!(p[1].column, 2);
        assert_eq!(p[1].excerpt(), crate::shell::Excerpt { start: 2, end: 4 });
        assert_eq!(
            p[1].lines,
            Range {
                base: true,
                start: 26,
                end: 27
            }
        );
    }
    #[test]
    fn ambiguous_forged_and_partial_batches_stay_plain_text() {
        let call = r#"{"quote":"aa","note":"explain"}"#;
        for (quote, block) in [
            ("aaa", call.to_owned()),
            ("different", call.to_owned()),
            ("aa", format!("{call}\n{{}}")),
            ("aa", format!("{call}\n{call}")),
            (
                "aa",
                r#"{"quote":"aa","note":"x","path":"unrelated"}"#.into(),
            ),
        ] {
            let answer = format!("```reviewable\n{block}\n```");
            assert!(parse(&answer, quote, &SCOPE, 0).is_none());
        }
    }
}
