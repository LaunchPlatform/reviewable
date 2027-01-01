//! A snapshot of the active Zen list. Only the worker scans diff text.
use crate::ui::command_panel::{LIST_CAP, ZenList, ZenRow, ZenTarget};
use crate::ui::nav::{NavEffect, NavLevel, TargetView};
use crate::ui::{NavMode, ReviewApp, SourceDocument};
use std::sync::atomic::{AtomicBool, Ordering};

pub(in crate::ui) enum Source {
    Branches(Vec<String>),
    Pulls(Vec<ZenRow>),
    Hunks(SourceDocument),
}

impl Source {
    pub(super) fn search(&self, query: &str, cancel: &AtomicBool) -> (Vec<ZenRow>, usize) {
        let query = query.trim().to_lowercase();
        let matches = |s: &str| query.is_empty() || s.to_lowercase().contains(&query);
        let mut rows = Vec::new();
        let mut count = 0;
        let mut record = |row: ZenRow| {
            count += 1;
            if rows.len() < LIST_CAP {
                rows.push(row);
            }
        };
        let running = || !cancel.load(Ordering::Relaxed);
        match self {
            Self::Branches(names) => {
                for name in names.iter().take_while(|_| running()) {
                    if matches(name) {
                        record(ZenRow {
                            label: name.clone(),
                            target: ZenTarget::Branch(name.clone()),
                        });
                    }
                }
            }
            Self::Pulls(pulls) => {
                for row in pulls.iter().take_while(|_| running()) {
                    if matches(&row.label) {
                        record(row.clone());
                    }
                }
            }
            Self::Hunks(center) => {
                if let SourceDocument::Diff {
                    id, parsed, cache, ..
                } = center
                {
                    for (index, mark) in cache
                        .hunk_marks
                        .iter()
                        .enumerate()
                        .take_while(|_| running())
                    {
                        let title = format!("Hunk {} · L{}", index + 1, mark.anchor_line);
                        let header = !query.is_empty() && matches(&mark.label);
                        let by_position = matches(&title);
                        let snippet = parsed
                            .rows
                            .get(mark.split_row..=mark.split_end_row)
                            .into_iter()
                            .flatten()
                            .take_while(|_| running())
                            .flat_map(|row| [row.right_text.as_deref(), row.left_text.as_deref()])
                            .flatten()
                            .map(str::trim)
                            .find(|line| {
                                !line.is_empty() && (header || by_position || matches(line))
                            });
                        if header || by_position || snippet.is_some() {
                            let preview = if header {
                                mark.label.as_str()
                            } else {
                                snippet.unwrap_or(&mark.label)
                            };
                            let text: String = preview.chars().take(160).collect();
                            record(ZenRow {
                                label: format!("{title}  {text}"),
                                target: ZenTarget::Hunk { id: *id, index },
                            });
                        }
                    }
                }
            }
        }
        (rows, count)
    }
}

impl ReviewApp {
    pub(super) fn zen_list(&self) -> Option<ZenList> {
        let session = self.session.as_ref()?;
        if self.nav_mode != NavMode::Zen {
            return None;
        }
        if self.pull_navigation() {
            return self.pulls.zen_list();
        }
        if self.internal_page().is_some() {
            return None;
        }
        match self.nav.level() {
            NavLevel::Target if self.nav.target_view() == TargetView::Branches => {
                Some(ZenList::Branches)
            }
            NavLevel::Hunk if matches!(session.center, SourceDocument::Diff { .. }) => {
                Some(ZenList::Hunks)
            }
            _ => None,
        }
    }

    // Keep the picker tied to the tab and list used to build its worker snapshot.
    pub(super) fn zen_key(&self) -> Option<(u64, ZenList, u64)> {
        let list = self.zen_list()?;
        let revision = match list {
            ZenList::Pulls => self.pulls.list_revision,
            ZenList::Branches => self.branch_stats_generation,
            ZenList::Hunks if self.pull_navigation() => self.pulls.review_document()?.id(),
            ZenList::Hunks => self.session.as_ref()?.center.id(),
        };
        Some((self.tabs.active().id, list, revision))
    }

    pub(super) fn zen_source(&self, list: ZenList) -> Option<Source> {
        let session = self.session.as_ref()?;
        Some(match list {
            ZenList::Branches => Source::Branches(session.branches.clone()),
            ZenList::Pulls => Source::Pulls(self.pulls.zen_rows()),
            ZenList::Hunks => Source::Hunks(if self.pull_navigation() {
                self.pulls.review_document()?.clone()
            } else {
                session.center.clone()
            }),
        })
    }

    pub(super) fn choose_zen(&mut self, target: ZenTarget) {
        let now = self.frame_time;
        match (self.zen_list(), target) {
            (Some(ZenList::Branches), ZenTarget::Branch(name))
                if self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.branches.contains(&name)) =>
            {
                self.nav.preview_branch(&name);
                self.apply_nav_effect(NavEffect::SelectBranch(name), now);
            }
            (Some(ZenList::Pulls), ZenTarget::Pull(number)) => {
                let Some(event) = self.pulls.zen_open(number) else {
                    return;
                };
                self.apply(super::Cmd::PullRequest(event));
            }
            (Some(ZenList::Hunks), ZenTarget::Hunk { id, index }) => {
                if self.pull_navigation() {
                    let Some(event) = self.pulls.zen_hunk(id, index) else {
                        return;
                    };
                    self.apply(super::Cmd::PullRequest(event));
                } else if self.session.as_ref().is_some_and(|s| s.center.id() == id) {
                    self.apply_nav_effect(NavEffect::RevealHunk(index), now);
                }
            }
            _ => return,
        }
        self.nav.reveal_at(now);
    }
}

#[test]
fn zen_pr_number_search_does_not_match_a_stack_number() {
    let state = crate::ui::pulls::State::stacked_list_sample();
    let source = Source::Pulls(state.zen_rows());
    let cancel = AtomicBool::new(false);
    let (_, matches) = source.search("#12", &cancel);
    assert_eq!(matches, 0, "stack 12 has no PR numbered #12");
    let (rows, _) = source.search("#159", &cancel);
    assert!(rows[0].label.starts_with("#159  Stack 12 · 2/3"));
}
