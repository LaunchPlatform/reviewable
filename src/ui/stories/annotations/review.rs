//! Review fixtures. Replies share the root comment's thread, as on GitHub.
use super::{
    REVIEW, Readiness, Side, Target, accent, card, collapse_button, composer, green, icon_label,
    kit, primary,
};
use egui::{Align, Align2, FontId, Layout, Rect, Ui, vec2};
use std::collections::HashMap;

const ORIGINAL: Target = Target {
    side: Side::Deleted,
    line: 42,
};
const INSERT: Target = Target {
    side: Side::Added,
    line: 46,
};

#[derive(Clone, Copy)]
struct Author {
    handle: &'static str,
    profile: Option<&'static str>,
}

const OCTO: Author = Author {
    handle: "@octocat",
    profile: Some("https://github.com/octocat"),
};
const HUBOT: Author = Author {
    handle: "@hubot",
    profile: Some("https://github.com/hubot"),
};
const SAM: Author = Author {
    handle: "@sam",
    profile: None,
};

impl Author {
    fn show(self, ui: &mut Ui) {
        if let Some(link) = self.profile {
            ui.hyperlink_to(self.handle, link);
        } else {
            ui.strong(self.handle);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Provider {
    GitHub,
    GitLab,
}

struct Thread {
    target: Target,
    provider: Provider,
    author: Author,
    body: &'static str,
    replies: &'static [(Author, &'static str)],
    draft: String,
    collapsed: bool,
    resolved: bool,
}

impl Thread {
    fn new(target: Target, provider: Provider, author: Author, body: &'static str) -> Self {
        Self {
            target,
            provider,
            author,
            body,
            replies: &[],
            draft: String::new(),
            collapsed: false,
            resolved: false,
        }
    }

    fn show(&mut self, ui: &mut Ui, posts: &mut Vec<Post>) {
        card(ui).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.horizontal(|ui| {
                collapse_button(ui, &mut self.collapsed);
                let (logo, name) = match self.provider {
                    Provider::GitHub => ("github-logo", "GitHub"),
                    Provider::GitLab => ("gitlab-logo", "GitLab"),
                };
                ui.label(icon_label(ui, logo, name, ui.visuals().strong_text_color()));
                self.author.show(ui);
                ui.label(anchor(self.target));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (icon, label) = if self.resolved {
                        ("arrow-counter-clockwise", "Reopen")
                    } else {
                        ("check-circle", "Resolve")
                    };
                    if ui
                        .button(icon_label(
                            ui,
                            icon,
                            label,
                            ui.visuals().strong_text_color(),
                        ))
                        .clicked()
                    {
                        self.resolved = !self.resolved;
                        self.collapsed = self.resolved;
                    }
                });
            });
            if self.collapsed {
                return;
            }
            ui.label(self.body);
            ui.indent("thread", |ui| {
                for (author, body) in self.replies {
                    author.show(ui);
                    ui.label(*body);
                }
                for post in posts
                    .iter()
                    .filter(|p| p.kind == Kind::Reply && p.target == self.target)
                {
                    post.show(ui);
                }
                if !self.resolved {
                    let action = editor(ui, &mut self.draft, self.provider, Kind::Reply);
                    if let Some(status) = action {
                        posts.push(Post {
                            target: self.target,
                            kind: Kind::Reply,
                            body: std::mem::take(&mut self.draft),
                            status,
                        });
                    }
                }
            });
        });
    }
}

fn anchor(target: Target) -> String {
    let side = match target.side {
        Side::Deleted => "Original",
        Side::Added => "Review",
    };
    format!("{side} · Line {}", target.line)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Comment,
    Reply,
}
#[derive(Clone, Copy, PartialEq)]
enum Status {
    Pending,
    Submitted,
}

struct Post {
    target: Target,
    kind: Kind,
    body: String,
    status: Status,
}

impl Post {
    fn show(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong("You");
            if self.kind == Kind::Comment {
                ui.label(anchor(self.target));
            }
            match self.status {
                Status::Pending => ui.colored_label(accent(ui), "Pending"),
                Status::Submitted => ui.colored_label(green(ui), "Submitted locally"),
            };
        });
        ui.label(&self.body);
    }
}

fn editor(ui: &mut Ui, draft: &mut String, provider: Provider, kind: Kind) -> Option<Status> {
    let (hint, single) = match kind {
        Kind::Comment => ("Leave a review comment…", "Comment now"),
        Kind::Reply => ("Reply to this thread…", "Reply now"),
    };
    composer(ui, draft, hint, |ui, ready| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if provider == Provider::GitHub && primary(ui, "plus", "Add to review", ready) {
                return Some(Status::Pending);
            }
            if ui
                .add_enabled(matches!(ready, Readiness::Ready), egui::Button::new(single))
                .clicked()
            {
                return Some(Status::Submitted);
            }
            None
        })
        .inner
    })
}

pub(super) struct Review {
    threads: Vec<Thread>,
    drafts: HashMap<Target, String>,
    posts: Vec<Post>,
    preview: bool,
}

impl Default for Review {
    fn default() -> Self {
        let mut thread = Thread::new(
            REVIEW,
            Provider::GitHub,
            OCTO,
            "Is this a deep copy? What does cloning cost on large files?",
        );
        thread.replies = &[
            (
                HUBOT,
                "Tree holds a shared root, so cloning only increments a reference count.",
            ),
            (
                OCTO,
                "Thanks. Can we document that assumption next to the lookup?",
            ),
        ];
        Self {
            threads: vec![
                Thread::new(
                    ORIGINAL,
                    Provider::GitHub,
                    HUBOT,
                    "Does removing the entry mean every second lookup has to parse the same file again?",
                ),
                thread,
                Thread::new(
                    INSERT,
                    Provider::GitLab,
                    SAM,
                    "Could we share the parsed tree instead of cloning it again on insert?",
                ),
            ],
            drafts: HashMap::new(),
            posts: vec![],
            preview: false,
        }
    }
}

impl Review {
    pub(super) fn pending_example() -> Self {
        let mut review = Self::default();
        review
            .threads
            .retain(|thread| thread.provider == Provider::GitHub);
        review.posts = vec![
            Post {
                target: REVIEW,
                kind: Kind::Reply,
                body: "I’ll add a note about the shared root.".into(),
                status: Status::Pending,
            },
            Post {
                target: INSERT,
                kind: Kind::Comment,
                body: "Could we test that a second lookup skips parsing?".into(),
                status: Status::Pending,
            },
        ];
        review.preview = true;
        review
    }

    fn pending(&self) -> usize {
        self.posts
            .iter()
            .filter(|p| p.status == Status::Pending)
            .count()
    }

    fn submit(&mut self) {
        for post in &mut self.posts {
            post.status = Status::Submitted;
        }
        self.preview = false;
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui) {
        let count = self.pending();
        ui.horizontal_wrapped(|ui| {
            ui.label(icon_label(
                ui,
                "github-logo",
                "GitHub review",
                ui.visuals().strong_text_color(),
            ));
            ui.label("Click a line to comment");
            if count > 0
                && ui
                    .selectable_label(self.preview, format!("Pending ({count})"))
                    .clicked()
            {
                self.preview = !self.preview;
            }
        });
        if count == 0 || !self.preview {
            return;
        }
        card(ui).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Pending review");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary(
                        ui,
                        "paper-plane-tilt",
                        &format!("Submit review ({count})"),
                        Readiness::Ready,
                    ) {
                        self.submit();
                    }
                });
            });
            self.posts.retain(|post| {
                if post.status != Status::Pending {
                    return true;
                }
                let mut keep = true;
                ui.separator();
                ui.horizontal(|ui| {
                    ui.colored_label(accent(ui), anchor(post.target));
                    ui.label(if post.kind == Kind::Reply {
                        "Reply"
                    } else {
                        "Comment"
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        keep = !kit::icon_button(ui, "trash", "Discard pending comment").clicked();
                    });
                });
                ui.label(&post.body);
                keep
            });
        });
    }

    pub(super) fn line(&mut self, ui: &mut Ui, row: Rect, target: Target) {
        let response = ui
            .interact(row, ui.scope_id().with(target), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Add GitHub review comment");
        if response.hovered() {
            ui.painter()
                .rect_filled(row, 3, accent(ui).gamma_multiply(0.12));
            ui.painter().text(
                row.right_center() - vec2(10., 0.),
                Align2::CENTER_CENTER,
                "+",
                FontId::monospace(16.),
                accent(ui),
            );
        }
        if response.clicked() {
            self.drafts.entry(target).or_default();
        }
    }

    pub(super) fn show_line(&mut self, ui: &mut Ui, target: Target) {
        ui.push_id(target, |ui| {
            for thread in self.threads.iter_mut().filter(|t| t.target == target) {
                ui.push_id("upstream", |ui| thread.show(ui, &mut self.posts));
            }
            for post in self
                .posts
                .iter()
                .filter(|p| p.kind == Kind::Comment && p.target == target)
            {
                card(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    post.show(ui);
                });
            }
            if let Some(draft) = self.drafts.get_mut(&target) {
                let mut close = false;
                card(ui).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("GitHub");
                        ui.label(anchor(target));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = kit::icon_button(ui, "x", "Cancel comment").clicked();
                        });
                    });
                    if let Some(status) = editor(ui, draft, Provider::GitHub, Kind::Comment) {
                        self.posts.push(Post {
                            target,
                            kind: Kind::Comment,
                            body: std::mem::take(draft),
                            status,
                        });
                        close = true;
                    }
                });
                if close {
                    self.drafts.remove(&target);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Example, Format, Side, Target, tests::click};
    use super::{REVIEW, Status};

    #[test]
    fn batch_includes_replies_and_line_comments_but_leaves_drafts_alone() {
        let mut example = Example::new(Format::Upstream);
        click(&mut example, "fn load(&mut self, id: Id) -> Tree {");
        let line = Target {
            side: Side::Added,
            line: 41,
        };
        example
            .review
            .drafts
            .get_mut(&line)
            .unwrap()
            .push_str("Document the ID.");
        click(&mut example, "Add to review");
        assert_eq!(example.review.pending(), 1);
        let root = example
            .review
            .threads
            .iter_mut()
            .find(|t| t.target == REVIEW)
            .unwrap();
        root.draft = "Good point.".into();
        click(&mut example, "Add to review");
        assert_eq!(example.review.pending(), 2);
        example.review.drafts.insert(line, "Unfinished".into());
        click(&mut example, "Pending (2)");
        click(&mut example, "Submit review (2)");
        assert_eq!(example.review.pending(), 0);
        assert_eq!(example.review.posts.len(), 2);
        assert!(
            example
                .review
                .posts
                .iter()
                .all(|p| p.status == Status::Submitted),
            "both items submitted"
        );
        assert_eq!(example.review.drafts[&line], "Unfinished");
    }
}
