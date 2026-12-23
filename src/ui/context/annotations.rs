//! The model can propose text. The host alone supplies paths, revisions and offsets.
use super::{Location, Range, State, Status, motion};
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
    column: usize,
    quote: String,
    note: String,
}

impl Proposal {
    fn resolve(call: Call, selected: &str, scope: &Range, column: usize) -> Option<Self> {
        let Call { quote, note } = call;
        if quote.trim().is_empty()
            || quote.len() > 512
            || note.trim().is_empty()
            || note.len() > 1024
            || note.chars().any(char::is_control)
        {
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

    pub(super) fn append_history(&self, text: &mut String) {
        use std::fmt::Write;
        let _ = write!(text, "\nQuoted code: {}\nNote: {}", self.quote, self.note);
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
        egui::Frame::group(ui.style())
            .show(ui, |ui| {
                self.show(ui);
                ui.button("Show inline")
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
    let (summary, block) = text
        .trim_end()
        .strip_suffix("\n```")?
        .split_once("```reviewable\n")?;
    if !summary.is_empty() && !summary.ends_with('\n') {
        return None;
    }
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
    (!proposals.is_empty()).then_some((summary.trim_end(), proposals))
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
                n.annotation.as_ref() == Some(&proposal)
                    && n.location.document.matches(doc)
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
pub(in crate::ui) fn example(ui: &mut egui::Ui) {
    let p=Proposal{lines:Range{base:false,start:8,end:8},column:10,quote:"cache.take()".into(),note:"Takes the current value and leaves the slot empty. Check what the next read should return.".into()};
    let id = ui.make_persistent_id("pinned");
    if p.card(ui) {
        ui.data_mut(|d| d.insert_temp(id, true));
    }
    if ui.data(|d| d.get_temp::<bool>(id).unwrap_or_default()) {
        ui.separator();
        ui.monospace("let old = cache.take();");
        super::super::review::thread::Annotation::Agent.show(ui, |ui| p.show(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
