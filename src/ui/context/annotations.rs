//! The model can propose text. The host alone supplies paths, revisions and offsets.
use super::{Location, Range, RequestStatus, State, motion};
use crate::ui::kit;
use crate::ui::kit::AnnotationKind;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    quote: String,
    note: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub(super) struct Proposal {
    pub(super) lines: Range,
    start_scalar_offset: usize,
    quote: String,
    pub(super) note: String,
}

impl Proposal {
    pub(super) fn matches_selection(&self, text: &str, start_scalar_offset: usize) -> bool {
        self.start_scalar_offset == start_scalar_offset && self.quote == text
    }
    fn resolve(
        call: Call,
        selected: &str,
        scope: &Range,
        start_scalar_offset: usize,
    ) -> Option<Self> {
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
        let start_scalar_offset = prefix.rsplit_once('\n').map_or_else(
            || start_scalar_offset + prefix.chars().count(),
            |(_, last)| last.chars().count(),
        );
        Some(Self {
            lines: Range {
                source_side: scope.source_side,
                start,
                end,
            },
            start_scalar_offset,
            quote,
            note,
        })
    }

    pub(super) fn excerpt(&self) -> crate::shell::Excerpt {
        let end = self.quote.rsplit_once('\n').map_or_else(
            || {
                self.start_scalar_offset
                    .saturating_add(self.quote.chars().count())
            },
            |(_, last)| last.chars().count(),
        );
        crate::shell::Excerpt {
            start: self.start_scalar_offset,
            end,
        }
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        let side = match self.lines.source_side {
            Some(crate::diff::SourceSide::Before) => "Before · ",
            Some(crate::diff::SourceSide::After) => "After · ",
            None => "",
        };
        ui.weak(format!(
            "{side}Line {} · Column {}",
            self.lines.start,
            self.start_scalar_offset.saturating_add(1)
        ));
        ui.monospace(&self.quote);
        crate::ui::inline_annotations::thread::body_text(ui, &self.note);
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

/// Resolve validated native arguments against the exact selection.
pub(super) fn proposals(
    args: &serde_json::Value,
    selected: &str,
    scope: &Range,
    start_scalar_offset: usize,
) -> Option<Vec<Proposal>> {
    let notes = args["notes"].as_array()?;
    if !(1..=6).contains(&notes.len()) {
        return None;
    }
    let mut proposals = Vec::new();
    for note in notes {
        if !note.is_object() {
            return None;
        }
        let call = serde_json::from_value(note.clone()).ok()?;
        let proposal = Proposal::resolve(call, selected, scope, start_scalar_offset)?;
        if proposals.contains(&proposal) {
            return None;
        }
        proposals.push(proposal);
    }
    Some(proposals)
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

fn valid_note(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 1024 && !text.chars().any(char::is_control)
}
pub(super) fn replacement(args: &serde_json::Value, current: &str) -> Option<String> {
    let text = args["replace"].as_str()?;
    (args.as_object()?.len() == 1 && valid_note(text) && text != current).then(|| text.to_owned())
}

impl super::LocalNote {
    pub(super) fn revision_option(&mut self, ui: &mut egui::Ui) {
        if self.annotation.is_none() || self.input.model.is_none() {
            self.revision_target = None;
            return;
        }
        let mut enabled = self.revision_target == self.input.model;
        ui.checkbox(&mut enabled, "Revise this note · share current text")
            .on_hover_text("Ask for replacement wording. You choose whether to apply it.");
        self.revision_target = if enabled {
            self.input.model.clone()
        } else {
            None
        };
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
        let Some(m) = self.chat_and_notes.turn(id) else {
            return;
        };
        let (Some(note_key), Some(r)) = (m.note_key, &m.revision) else {
            return;
        };
        let Some(text) = r.replacement.clone() else {
            return;
        };
        if r.applied || m.status != RequestStatus::Complete {
            return;
        }
        let version = r.version;
        let model = m.model;
        let Some(n) = self
            .chat_and_notes
            .notes
            .iter_mut()
            .find(|n| n.key == note_key)
        else {
            return;
        };
        let doc = &n.location.document;
        let notice = if n.versions.len() != version {
            Some("This note has changed. Request a revision of the current version.")
        } else if self.chat_and_notes.models.find(model).is_none()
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
            self.reveal_code = Some(note_key);
            self.jump = Some(n.location.clone());
            None
        } else {
            return;
        };
        if let Some(m) = self.chat_and_notes.turn(id) {
            m.annotation_notice = notice;
            if let Some(r) = &mut m.revision {
                r.applied = notice.is_none();
            }
        }
    }
}

impl State {
    pub(super) fn pin(&mut self, id: u64, index: usize) {
        let Some(m) = self.chat_and_notes.turn(id) else {
            return;
        };
        let (Some(note_key), Some(proposal)) = (m.note_key, m.proposals.get(index).cloned()) else {
            return;
        };
        let model = m.model;
        if m.status != RequestStatus::Complete {
            return;
        }
        let Some(parent) = self.chat_and_notes.notes.iter().find(|n| n.key == note_key) else {
            return;
        };
        let doc = &parent.location.document;
        if self.chat_and_notes.models.find(model).is_none()
            || !self
                .document
                .as_ref()
                .is_some_and(|d| d.matches(doc) && d.before_path == doc.before_path)
        {
            if let Some(m) = self.chat_and_notes.turn(id) {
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
            .chat_and_notes
            .notes
            .iter()
            .find(|n| {
                n.annotation.as_ref().is_some_and(|p| {
                    p.lines == proposal.lines
                        && p.matches_selection(&proposal.quote, proposal.start_scalar_offset)
                        // The card belongs to the initial wording, even after two notes converge.
                        && n.versions.first().unwrap_or(&p.note) == &proposal.note
                }) && n.location.document.matches(doc)
                    && n.location.document.before_path == doc.before_path
            })
            .map(|n| n.key);
        let key = existing.unwrap_or_else(|| self.chat_and_notes.note(location.clone()));
        if let Some(n) = self.chat_and_notes.notes.iter_mut().find(|n| n.key == key) {
            if n.annotation.is_none() {
                n.editing = false;
                n.input.model = self.chat_and_notes.models.selection(model);
                n.created = Some(jiff::Timestamp::now());
                n.annotation = Some(proposal);
            }
            n.collapsed = false;
            n.dismissed = false;
        }
        if let Some(m) = self.chat_and_notes.turn(id) {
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
    source: impl FnOnce(&mut egui::Ui) -> (egui::Rect, egui::UiBuilder),
) {
    let p=Proposal{lines:Range{source_side:Some(crate::diff::SourceSide::After),start:8,end:8},start_scalar_offset:10,quote:"cache.take()".into(),note:"Takes the current value and leaves the slot empty. Check what the next read should return.".into()};
    let id = ui.make_persistent_id("pinned");
    if p.card(ui) && ui.data(|d| d.get_temp::<super::LocalNote>(id).is_none()) {
        let mut chat_and_notes = super::ChatAndNoteState::default();
        chat_and_notes.note(Location {
            document: super::Document {
                repo: "example".into(),
                view: crate::ui::fixtures::view("cache.rs", super::ViewKind::File, 8, "cache"),
                blob: None,
                before_path: None,
                before_oid: None,
            },
            lines: Some(p.lines.clone()),
        });
        let mut note = chat_and_notes.notes.remove(0);
        note.created = Some(jiff::Timestamp::now());
        note.annotation = Some(p);
        note.input.model = Some(super::ModelSelection::Api {
            config_id: super::models::ModelRegistry::example().1,
        });
        ui.data_mut(|d| d.insert_temp(id, note));
    }
    if let Some(mut note) = ui.data(|d| d.get_temp::<super::LocalNote>(id)) {
        ui.separator();
        let (line, column) = source(ui);
        ui.scope_builder(column, |ui| {
            AnnotationKind::Ai.show(ui, |ui| {
                use crate::ui::inline_annotations::thread;
                let actions = kit::HoverActions::for_card(ui);
                AnnotationKind::Ai.heading(ui, "Local note");
                note.show_annotation(ui);
                thread::ai_footer(
                    ui,
                    actions,
                    note.created,
                    |_| {},
                    |ui| {
                        if thread::Anchor::After.link(ui, 8, 8) {
                            ui.scroll_to_rect(line, Some(egui::Align::Center));
                        }
                    },
                );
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
        use serde_json::json;
        for args in [
            json!({"replace":"old"}),
            json!({"replace":" "}),
            json!({"replace":"new","id":42}),
            json!(["new"]),
        ] {
            assert!(replacement(&args, "old").is_none());
        }
        assert!(proposals(&json!({"replace":"new"}), "new", &SCOPE, 0).is_none());
    }
    const SCOPE: Range = Range {
        source_side: Some(crate::diff::SourceSide::Before),
        start: 25,
        end: 27,
    };
    #[test]
    fn unique_quotes_use_original_unicode_columns_and_line_boundaries() {
        let args = serde_json::json!({"notes":[{"quote":"x()","note":"First call"},{"quote":"y(\n  2)","note":"Another call"}]});
        let p = proposals(&args, "東京 x()\n  y(\n  2)", &SCOPE, 4).unwrap();
        assert_eq!(p[0].start_scalar_offset, 7);
        assert_eq!(p[1].start_scalar_offset, 2);
        assert_eq!(p[1].excerpt(), crate::shell::Excerpt { start: 2, end: 4 });
        assert_eq!(
            p[1].lines,
            Range {
                source_side: Some(crate::diff::SourceSide::Before),
                start: 26,
                end: 27
            }
        );
    }
    #[test]
    fn ambiguous_forged_and_partial_batches_are_rejected() {
        use serde_json::json;
        let call = json!({"quote":"aa","note":"explain"});
        for (quote, notes) in [
            ("aaa", json!([call])),
            ("different", json!([call])),
            ("aa", json!([call, {}])),
            ("aa", json!([call, call])),
            ("aa", json!([{"quote":"aa","note":"x","path":"unrelated"}])),
        ] {
            assert!(proposals(&json!({"notes":notes}), quote, &SCOPE, 0).is_none());
        }
    }
}
