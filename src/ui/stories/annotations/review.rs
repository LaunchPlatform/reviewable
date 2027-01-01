//! Review fixtures. Replies share the root comment's thread, as on GitHub.
mod avatar;
use crate::ui::inline_annotations::thread::{self, Part};

use super::{
    AFTER_LINE, AnnotationKind, AnnotationLocation, AnnotationSource, Readiness, SourceSide, View,
    accent, action_label, composer, green, kit, primary,
};
use avatar::Portrait;
use egui::{Align, Align2, FontId, Layout, Rect, Ui, vec2};
use std::collections::HashMap;

const BEFORE_COMMENT: AnnotationLocation = AnnotationLocation {
    side: SourceSide::Before,
    line: 42,
};
const AFTER_COMMENT: AnnotationLocation = AnnotationLocation {
    side: SourceSide::After,
    line: 46,
};

#[derive(Clone, Copy)]
struct Author {
    handle: &'static str,
    profile: Option<&'static str>,
    portrait: Option<Portrait>,
}

const OCTO: Author = Author {
    handle: "@octocat",
    portrait: Some(Portrait::Cat),
    profile: Some("https://github.com/octocat"),
};
const HUBOT: Author = Author {
    handle: "@hubot",
    portrait: Some(Portrait::Robot),
    profile: Some("https://github.com/hubot"),
};
const SAM: Author = Author {
    handle: "@sam",
    portrait: None,
    profile: None,
};

impl Author {
    fn current(provider: AnnotationSource) -> Self {
        Self {
            handle: "You",
            profile: None,
            portrait: (provider == AnnotationSource::GitHub).then_some(Portrait::Reader),
        }
    }

    fn identity(self, ui: &mut Ui) {
        let texture = self.portrait.unwrap_or(Portrait::Placeholder).texture(ui);
        thread::author(ui, self.handle, self.profile, Some(texture.id()));
    }

    fn timestamp(self) -> Option<crate::shell::ReviewTime> {
        self.profile.map(|_| crate::shell::ReviewTime {
            created: jiff::Timestamp::now() - std::time::Duration::from_secs(7200),
            url: "https://github.com/acme/reviewable/pull/248#discussion_r1".into(),
        })
    }
}

struct Thread {
    target: AnnotationLocation,
    provider: AnnotationSource,
    author: Author,
    body: &'static str,
    replies: &'static [(Author, &'static str)],
    draft: Option<String>,
    paused: String,
    collapsed: bool,
    resolved: bool,
}

impl Thread {
    fn new(
        target: AnnotationLocation,
        provider: AnnotationSource,
        author: Author,
        body: &'static str,
    ) -> Self {
        Self {
            target,
            provider,
            author,
            body,
            replies: &[],
            draft: None,
            paused: String::new(),
            collapsed: false,
            resolved: false,
        }
    }

    fn show(&mut self, ui: &mut Ui, posts: &mut Vec<Post>, view: &mut View) {
        let mut controls = thread::Controls {
            collapsed: self.collapsed,
            resolved: self.resolved,
            action: if self.draft.is_some() {
                thread::Action::Hidden
            } else {
                thread::Action::Available
            },
            indent_replies: !self.replies.is_empty()
                || posts
                    .iter()
                    .any(|p| p.kind == Kind::Reply && p.target == self.target),
        };
        let mut focus_reply = false;
        let response = thread::show(ui, &mut controls, |ui, part| match part {
            Part::Header => {
                View::provider(ui, self.provider);
                self.author.identity(ui);
            }
            Part::Details(_) => {}
            Part::Body { comment, thread } => {
                thread::review_text(ui, self.body);
                thread::footer(
                    ui,
                    comment,
                    self.author.timestamp().as_ref(),
                    |ui| {
                        let button =
                            thread::ReplyButton::for_thread(self.draft.as_deref(), &self.paused);
                        if !self.resolved && button.show(ui, thread).clicked() {
                            if let Some(text) = self.draft.take() {
                                self.paused = text;
                            } else {
                                self.draft = Some(std::mem::take(&mut self.paused));
                                focus_reply = true;
                            }
                        }
                    },
                    |ui| {
                        view.line_label(ui, self.target, self.target.line);
                    },
                );
            }
            Part::Replies => {
                for (author, body) in self.replies {
                    ui.scope(|ui| {
                        let actions = kit::HoverActions::for_card(ui);
                        ui.horizontal(|ui| author.identity(ui));
                        thread::review_text(ui, body);
                        if let Some(time) = author.timestamp() {
                            thread::footer(ui, actions, Some(&time), |_| {}, |_| {});
                        }
                    });
                }
                for post in posts
                    .iter()
                    .filter(|p| p.kind == Kind::Reply && p.target == self.target)
                {
                    post.show(ui, view, self.provider);
                }
                if self.resolved {
                    return;
                }
                let mode = if self.draft.is_some() {
                    thread::ReplyRow::Editor
                } else {
                    thread::ReplyRow::Closed
                };
                thread::reply_row(ui, mode, |ui| {
                    if let Some(draft) = &mut self.draft
                        && let Some(status) = editor(
                            ui,
                            draft,
                            self.provider,
                            Kind::Reply,
                            focus_reply.then_some(()),
                        )
                    {
                        posts.push(Post {
                            target: self.target,
                            kind: Kind::Reply,
                            body: std::mem::take(draft),
                            status,
                        });
                        self.draft = None;
                    }
                });
            }
        });
        self.collapsed = controls.collapsed;
        if response.toggle {
            self.resolved = !self.resolved;
            self.collapsed = self.resolved;
        }
    }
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
    target: AnnotationLocation,
    kind: Kind,
    body: String,
    status: Status,
}

impl Post {
    fn show(&self, ui: &mut Ui, view: &mut View, provider: AnnotationSource) {
        let actions = kit::HoverActions::for_card(ui);
        ui.horizontal_wrapped(|ui| {
            if self.kind == Kind::Comment {
                View::provider(ui, provider);
            }
            Author::current(provider).identity(ui);
            match self.status {
                Status::Pending => ui.colored_label(accent(ui), "Pending"),
                Status::Submitted => ui.colored_label(green(ui), "Submitted locally"),
            };
        });
        thread::review_text(ui, &self.body);
        if self.kind == Kind::Comment {
            thread::footer(
                ui,
                actions,
                None,
                |_| {},
                |ui| {
                    view.line_label(ui, self.target, self.target.line);
                },
            );
        }
    }
}

fn editor(
    ui: &mut Ui,
    draft: &mut String,
    provider: AnnotationSource,
    kind: Kind,
    focus: Option<()>,
) -> Option<Status> {
    let (hint, single) = match kind {
        Kind::Comment => ("Leave a review comment…", "Comment now"),
        Kind::Reply => ("Reply to this thread…", "Reply now"),
    };
    ui.horizontal_top(|ui| {
        let me = Author::current(provider);
        thread::avatar(
            ui,
            me.handle,
            Some(
                me.portrait
                    .unwrap_or(Portrait::Placeholder)
                    .texture(ui)
                    .id(),
            ),
        );
        ui.vertical(|ui| {
            let (edit, status) = composer(ui, draft, thread::InputMode::New(hint), |ui, ready| {
                if provider == AnnotationSource::GitHub {
                    return match thread::actions(
                        ui,
                        single,
                        ready,
                        crate::ui::inline_annotations::Posting::PendingOrImmediate,
                    ) {
                        Some(crate::ui::inline_annotations::Action::AddToPendingReview) => {
                            Some(Status::Pending)
                        }
                        Some(crate::ui::inline_annotations::Action::PublishNow) => {
                            Some(Status::Submitted)
                        }
                        _ => None,
                    };
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled(matches!(ready, Readiness::Ready), egui::Button::new(single))
                        .clicked()
                        .then_some(Status::Submitted)
                })
                .inner
            });
            if focus.is_some() {
                edit.request_focus();
            }
            status
        })
        .inner
    })
    .inner
}

pub(super) struct ReviewExample {
    threads: Vec<Thread>,
    drafts: HashMap<AnnotationLocation, String>,
    posts: Vec<Post>,
    preview: bool,
}

impl Default for ReviewExample {
    fn default() -> Self {
        let mut thread = Thread::new(
            AFTER_LINE,
            AnnotationSource::GitHub,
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
                    BEFORE_COMMENT,
                    AnnotationSource::GitHub,
                    HUBOT,
                    "Does removing the entry mean every second lookup has to parse the same file again?",
                ),
                thread,
                Thread::new(
                    AFTER_COMMENT,
                    AnnotationSource::GitLab,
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

impl ReviewExample {
    pub(super) fn pending_example() -> Self {
        let mut review = Self::default();
        review
            .threads
            .retain(|thread| thread.provider == AnnotationSource::GitHub);
        review.posts = vec![
            Post {
                target: AFTER_LINE,
                kind: Kind::Reply,
                body: "I’ll add a note about the shared root.".into(),
                status: Status::Pending,
            },
            Post {
                target: AFTER_COMMENT,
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

    pub(super) fn toolbar(&mut self, ui: &mut Ui, view: &mut View) {
        let count = self.pending();
        ui.horizontal_wrapped(|ui| {
            ui.label(action_label(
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
        ui.scope_builder(super::at_code_start(ui), |ui| {
            thread::annotation(ui, |ui| {
                ui.horizontal(|ui| {
                    AnnotationKind::Review.heading(ui, "Pending GitHub review");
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
                let mut row = 0;
                self.posts.retain(|post| {
                    if post.status != Status::Pending {
                        return true;
                    }
                    ui.separator();
                    row += 1;
                    ui.push_id(("pending", row), |ui| {
                        let mut keep = true;
                        let actions = kit::HoverActions::for_card(ui);
                        ui.horizontal(|ui| {
                            Author::current(AnnotationSource::GitHub).identity(ui);
                            view.line_label(ui, post.target, post.target.line);
                            ui.label(if post.kind == Kind::Reply {
                                "Reply"
                            } else {
                                "Comment"
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                keep = !actions.discard(ui, "Discard pending comment");
                            });
                        });
                        ui.label(&post.body);
                        keep
                    })
                    .inner
                });
            });
        });
    }

    pub(super) fn line(&mut self, ui: &mut Ui, row: Rect, target: AnnotationLocation) {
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

    pub(super) fn show_line(&mut self, ui: &mut Ui, target: AnnotationLocation, view: &mut View) {
        ui.scope_builder(super::at_code_start(ui).id_salt(target), |ui| {
            for thread in self.threads.iter_mut().filter(|t| t.target == target) {
                ui.push_id("upstream", |ui| thread.show(ui, &mut self.posts, view));
            }
            for post in self
                .posts
                .iter()
                .filter(|p| p.kind == Kind::Comment && p.target == target)
            {
                thread::annotation(ui, |ui| {
                    post.show(ui, view, AnnotationSource::GitHub);
                });
            }
            if let Some(draft) = self.drafts.get_mut(&target) {
                let mut close = false;
                thread::annotation(ui, |ui| {
                    ui.horizontal(|ui| {
                        thread::provider(ui, AnnotationKind::Review, "Review");
                        view.line_label(ui, target, target.line);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = kit::icon_button(ui, "x", "Cancel comment").clicked();
                        });
                    });
                    if let Some(status) =
                        editor(ui, draft, AnnotationSource::GitHub, Kind::Comment, None)
                    {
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
    use super::super::{
        AnnotationLocation, Example, Format, SourceSide,
        tests::{click, click_after_hover, icon},
    };
    use super::{AFTER_LINE, BEFORE_COMMENT, Status};

    #[test]
    fn new_annotations_remember_the_mode_only_in_this_window() {
        use super::super::tests::click_in;
        use crate::shell::ComposerMode;
        let ctx = egui::Context::default();
        let mut story = Example::new(Format::Combined);
        let open = |ctx, story: &mut Example| {
            click_in(ctx, story, "New annotation", "New annotation");
            story.input.as_ref().unwrap().mode
        };
        assert_eq!(open(&ctx, &mut story), ComposerMode::AskAi);
        click_in(&ctx, &mut story, "Review comment", "Review comment");
        click_in(&ctx, &mut story, "Ask AI", &icon("x"));
        assert_eq!(open(&ctx, &mut story), ComposerMode::ReviewComment);
        assert_eq!(
            open(
                &egui::Context::default(),
                &mut Example::new(Format::Combined)
            ),
            ComposerMode::AskAi
        );
    }

    #[test]
    fn switching_initial_input_shares_the_draft() {
        use super::super::{StoryState, tests::click_in};
        let close = |story: &mut Example| click_after_hover(story, "Ask AI", &icon("x"));
        let mut story = Example::new(Format::Combined);
        click(&mut story, "New annotation");
        let ctx = egui::Context::default();
        let type_text = |story: &mut Example, text: &str| {
            ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Text(text.into())],
                    ..Default::default()
                },
                |ui| story.ui(ui),
            )
            .drop_without_applying_deltas();
        };
        click_in(&ctx, &mut story, "Ask AI", "Ask AI");
        type_text(&mut story, "Why clone?");
        click_in(&ctx, &mut story, "Review comment", "Review comment");
        let draft = story.input.as_ref().unwrap();
        assert_eq!(draft.mode, crate::shell::ComposerMode::ReviewComment);
        assert_eq!(draft.body, "Why clone?");
        type_text(&mut story, " Document the cost.");
        click_in(&ctx, &mut story, "Ask AI", "Ask AI");
        let draft = story.input.as_ref().unwrap();
        assert_eq!(draft.mode, crate::shell::ComposerMode::AskAi);
        assert_eq!(draft.body, "Why clone? Document the cost.");
        close(&mut story);
        click(&mut story, "Keep editing");
        assert_eq!(
            story.input.as_ref().unwrap().body,
            "Why clone? Document the cost."
        );
        close(&mut story);
        click(&mut story, "Discard changes");
        assert!(story.input.is_none());
        let mut blank = Example::new(Format::Combined);
        click(&mut blank, "New annotation");
        close(&mut blank);
        assert!(blank.input.is_none());
    }

    #[test]
    fn review_avatars_keep_the_same_circle_for_missing_images_and_drafts() {
        use super::super::StoryState;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut story = Example::new(Format::Upstream);
        story.review.drafts.insert(AFTER_LINE, "New comment".into());
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(720., 1600.),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| story.ui(ui));
        output.textures_delta.clear();
        let avatars: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect),
                _ => None,
            })
            .collect();
        // Three authors, two nested replies, and one line draft.
        assert_eq!(avatars.len(), 6);
        let diameter = avatars[0].rect.width();
        assert!(diameter > 0., "avatars must be visible");
        for rect in &avatars {
            assert_eq!(rect.rect.size(), egui::Vec2::splat(diameter));
            assert_eq!(rect.corner_radius, egui::CornerRadius::from(diameter / 2.));
        }
        let textures: std::collections::HashSet<_> = avatars
            .iter()
            .map(|rect| rect.brush.as_ref().unwrap().fill_texture_id)
            .collect();
        assert_eq!(
            textures.len(),
            4,
            "two reviewers, the current user and a shared placeholder"
        );
    }

    #[test]
    fn batch_includes_replies_and_line_comments_but_leaves_drafts_alone() {
        let mut example = Example::new(Format::Upstream);
        click(&mut example, "fn load(&mut self, id: Id) -> Tree {");
        let line = AnnotationLocation {
            side: SourceSide::After,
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
        click_after_hover(&mut example, "@hubot", &icon("arrow-bend-up-left"));
        let root = example
            .review
            .threads
            .iter_mut()
            .find(|t| t.target == BEFORE_COMMENT)
            .unwrap();
        root.draft.as_mut().unwrap().push_str("Good point.");
        click_after_hover(&mut example, "@hubot", &icon("x-circle"));
        assert!(
            example
                .review
                .threads
                .iter()
                .all(|thread| thread.draft.is_none())
        );
        click_after_hover(&mut example, "@hubot", &icon("arrow-bend-up-left"));
        click(&mut example, "Add to review");
        assert_eq!(example.review.pending(), 2);
        assert_eq!(example.review.posts[1].body, "Good point.");
        assert_eq!(example.review.posts[1].target, BEFORE_COMMENT);
        click_after_hover(&mut example, "@hubot", "Deleted line 42");
        assert_eq!(example.view.highlighted, Some(BEFORE_COMMENT));
        click(&mut example, "Unified");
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
