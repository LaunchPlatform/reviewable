use super::{Details, Event, Failure, LineKind, Pull, State, Tab};
use crate::ui::sidebar::{self, SideTab, SidebarEvent};
use crate::ui::{commits, kit};
use egui::{Color32, Frame, RichText, ScrollArea, Ui};

fn prompt(ui: &mut Ui, s: &State) -> Option<SidebarEvent> {
    let mut event = None;
    ui.add_space(12.);
    ui.heading("Pull requests");
    match &s.error {
        Some(Failure::NoRemote) => {
            ui.label("No GitHub remote found. Add a github.com remote and refresh.");
        }
        Some(Failure::SignIn) => {
            ui.label("Connect GitHub to review pull requests here.");
            if ui.button("Connect GitHub").clicked() {
                event = Some(SidebarEvent::PullRequest(Event::Connect));
            }
            if s.connect {
                ui.hyperlink_to("Install GitHub CLI", "https://cli.github.com/");
                ui.label("Run this in a terminal, then refresh.");
                ui.code("gh auth login --hostname github.com --web");
            }
        }
        Some(Failure::Access(name)) => {
            ui.label(format!(
                "Could not access {name}. Check repository selection and network access."
            ));
            ui.hyperlink_to(
                "Manage repository selection",
                "https://github.com/settings/installations",
            );
            ui.hyperlink_to(
                "GitHub CLI permissions",
                "https://github.com/settings/applications",
            );
        }
        Some(Failure::Message(msg)) => {
            ui.label(msg);
        }
        None => {
            if s.progress_visible() {
                ui.weak("Checking GitHub access…");
            }
        }
    }
    if s.worker.is_none() && ui.button("Refresh").clicked() {
        event = Some(SidebarEvent::PullRequest(Event::Refresh));
    }
    ui.separator();
    ui.label("Local Git access is supported. We recommend connecting GitHub for the best review experience.");
    if ui.button("Switch to Git view").clicked() {
        event = Some(SidebarEvent::Tab(SideTab::Git));
    }
    event
}

fn commit_rows(ui: &mut Ui, p: &Pull, index: usize) -> Option<Event> {
    let mut event = None;
    for (i, (oid, subject)) in p.commits.iter().enumerate() {
        let label = format!("{}  {subject}", crate::git::short_oid(oid));
        if ui
            .add(egui::Button::new(label).truncate().frame(false))
            .on_hover_text(subject)
            .clicked()
        {
            event = Some(Event::Commit(index, i));
        }
    }
    event
}

fn list(ui: &mut Ui, s: &State) -> Option<Event> {
    let mut event = None;
    ui.horizontal(|ui| {
        if kit::icon_button(ui, "arrows-clockwise", "Refresh pull requests").clicked() {
            event = Some(Event::Refresh);
        }
        ui.strong(format!("Open ({})", s.list.len()));
        ui.add(egui::Label::new(RichText::new(&s.repo).weak()).truncate());
    });
    ScrollArea::vertical().id_salt("pull-list").show(ui, |ui| {
        if s.list.is_empty() {
            ui.weak("No open pull requests.");
        }
        for (i, p) in s.list.iter().enumerate() {
            let expanded = s.expanded.contains(&p.number);
            ui.horizontal_top(|ui| {
                if kit::icon_button(
                    ui,
                    if expanded {
                        "caret-down"
                    } else {
                        "caret-right"
                    },
                    "Toggle commits",
                )
                .clicked()
                {
                    event = Some(Event::Expand(p.number));
                }
                let mut label = egui::text::LayoutJob::default();
                let status = if p.draft {
                    ui.visuals().weak_text_color()
                } else {
                    sidebar::added_count_color(ui)
                };
                if let Some((icon, font)) = kit::phosphor_icon("git-pull-request") {
                    label.append(
                        &format!("{icon}  "),
                        0.,
                        egui::TextFormat {
                            font_id: font,
                            color: status,
                            ..Default::default()
                        },
                    );
                }
                RichText::new(&p.title).strong().append_to(
                    &mut label,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                RichText::new(format!(
                    "\n#{} · {}{}",
                    p.number,
                    p.author,
                    if p.draft { " · Draft" } else { "" }
                ))
                .small()
                .weak()
                .append_to(
                    &mut label,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                let selected = s.selected == Some(i);
                let response = ui.add(
                    egui::Button::selectable(selected, label)
                        .wrap()
                        .min_size(egui::vec2(ui.available_width(), 42.)),
                );
                if selected
                    && ui.data_mut(|data| data.get_temp::<u64>(response.id) != Some(s.generation))
                {
                    ui.data_mut(|data| data.insert_temp(response.id, s.generation));
                    response.scroll_to_me(None);
                }
                if response.middle_clicked()
                    || response.clicked() && ui.input(|input| input.modifiers.command)
                {
                    event = Some(Event::OpenTab(i));
                } else if response.clicked() {
                    event = Some(Event::Open(i));
                }
            });
            if expanded {
                ui.indent(p.number, |ui| {
                    if let Some(action) = commit_rows(ui, p, i) {
                        event = Some(action);
                    }
                });
            }
        }
        if s.list.len() == 100 {
            ui.weak("Showing the first 100 open pull requests.");
        }
    });
    event
}

fn changed(ui: &mut Ui, s: &State) -> Option<Event> {
    let mut action = None;
    let c = s.changes()?;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), 22.));
    commits::paint_changes_heading(ui, rect, &c.files, &font);
    if let Some((idx, _)) = s.commit.as_ref()
        && let Some(p) = s.current()
    {
        ui.weak(format!(
            "Commit {}",
            crate::git::short_oid(&p.commits[*idx].0)
        ));
    }
    // A binary or rename-only file sits between hunks. Stepping back
    // should still reach the last hunk of the preceding file.
    let before = s
        .file
        .map_or(0, |file| c.hunks.partition_point(|&(i, _)| i < file));
    let count = commits::Progress::Pull {
        current: s.hunk.map_or(before, |i| i + 1),
        total: c.hunks.len(),
        previous: s.hunk.unwrap_or(before) > 0,
    };
    if let Some(key) = commits::hunk_buttons(ui, &c.files, count) {
        action = Some(Event::Step(key));
    }
    ScrollArea::vertical().id_salt("pull-files").show(ui, |ui| {
        let selected = s.file.and_then(|i| c.files.get(i)).map(|f| f.path.as_str());
        if let Some((path, _)) = sidebar::show_change_rows(ui, "pull", &c.files, selected)
            && let Some(i) = c.files.iter().position(|f| f.path == path)
        {
            action = Some(Event::File(i));
        }
        if c.files.is_empty() && s.worker.is_none() {
            ui.weak("No changed files.");
        }
    });
    action
}

pub(in crate::ui) fn column(ui: &mut Ui, s: &State, ratio: f32) -> Option<SidebarEvent> {
    if s.unavailable() {
        return ScrollArea::vertical().show(ui, |ui| prompt(ui, s)).inner;
    }
    let area = ui.available_rect_before_wrap();
    let [upper, divider, lower] = commits::split_rects(area, ratio);
    let mut event = None;
    kit::column_ui(ui, upper, "pull-upper", |ui| {
        event = list(ui, s).map(SidebarEvent::PullRequest);
    });
    if let Some(ratio) = commits::split_handle(ui, area, divider, ratio) {
        event = Some(SidebarEvent::GitSplitRatio(ratio));
    }
    kit::column_ui(ui, lower, "pull-lower", |ui| {
        if let Some(action) = changed(ui, s) {
            event = Some(SidebarEvent::PullRequest(action));
        }
    });
    ui.advance_cursor_after_rect(area);
    event
}

fn patch(ui: &mut Ui, s: &State, i: usize) {
    let Some(c) = s.changes() else {
        return;
    };
    ui.strong(&c.files[i].path);
    let lines = &c.patches[i];
    if lines.is_empty() {
        ui.weak("GitHub provided no text patch for this file.");
        return;
    }
    let height = ui.text_style_height(&egui::TextStyle::Monospace);
    let pitch = height + ui.spacing().item_spacing.y;
    let mut scroll = ScrollArea::both().id_salt(("pull-patch", s.generation, i));
    if let Some(row) = s.scroll.take() {
        scroll = scroll.vertical_scroll_offset(
            pitch
                * crate::ui::kit::narrow_f32(f64::from(
                    u32::try_from(row.saturating_sub(4)).unwrap_or(u32::MAX),
                )),
        );
    }
    let active = s.hunk.and_then(|h| c.hunks.get(h)).map(|&(_, row)| row);
    scroll.show_rows(ui, height, lines.len(), |ui, range| {
        for row in range {
            let l = &lines[row];
            let (mark, bg) = match l.kind {
                LineKind::Added => ("+", Color32::from_rgba_unmultiplied(30, 180, 80, 45)),
                LineKind::Removed => ("-", Color32::from_rgba_unmultiplied(230, 65, 80, 45)),
                LineKind::Hunk => ("@", ui.visuals().faint_bg_color),
                LineKind::Context => (" ", Color32::TRANSPARENT),
            };
            let number = l
                .new_no
                .or(l.old_no)
                .map(|n| n.to_string())
                .unwrap_or_default();
            let text = RichText::new(format!("{number:>6} {mark} {}", l.text))
                .monospace()
                .background_color(bg);
            let response = ui.add(egui::Label::new(text).extend());
            if active == Some(row) {
                ui.painter().hline(
                    ui.clip_rect().x_range(),
                    response.rect.top(),
                    ui.visuals().selection.stroke,
                );
            }
        }
    });
}

fn author(ui: &mut Ui, user: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(24.), egui::Sense::hover());
        let colors = [
            Color32::from_rgb(36, 99, 151),
            Color32::from_rgb(119, 72, 154),
            Color32::from_rgb(19, 117, 98),
            Color32::from_rgb(157, 73, 54),
        ];
        let initial = user.chars().next().unwrap_or('?').to_ascii_uppercase();
        ui.painter().circle_filled(
            rect.center(),
            12.,
            colors[usize::from(user.bytes().next().unwrap_or_default()) % colors.len()],
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(14.),
            Color32::WHITE,
        );
        ui.strong(user);
    });
}

fn discussion(ui: &mut Ui, s: &State, d: &Details, event: &mut Option<Event>) {
    ui.horizontal(|ui| {
        kit::icon(ui, "chat-circle", 18.);
        ui.heading(format!("Discussion ({})", d.comments.len()));
    });
    for (user, text) in &d.comments {
        Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            author(ui, user);
            ui.separator();
            text.show(ui);
        });
    }
    let mut draft = s.draft.clone();
    if ui
        .add(
            egui::TextEdit::multiline(&mut draft)
                .desired_width(f32::INFINITY)
                .hint_text("Write a comment…"),
        )
        .changed()
    {
        *event = Some(Event::Edit(draft));
    }
    if ui
        .add_enabled(
            !s.draft.trim().is_empty(),
            egui::Button::new("Comment on GitHub"),
        )
        .clicked()
    {
        *event = Some(Event::Comment);
    }
}

fn merge(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let passed = d.checks.iter().filter(|(_, v)| v == "SUCCESS").count();
        let summary = if d.checks.is_empty() {
            "No checks reported".to_owned()
        } else {
            format!("Checks   {passed}/{} passed", d.checks.len())
        };
        if d.checks.is_empty() {
            ui.weak(summary);
        } else {
            egui::CollapsingHeader::new(summary)
                .id_salt(("checks", p.number))
                .show(ui, |ui| {
                    for (name, status) in &d.checks {
                        ui.label(format!("{name} · {status}"));
                    }
                });
        }
        ui.separator();
        ui.strong("Reviewers");
        if d.reviews.is_empty() {
            ui.weak("No reviews yet");
        }
        for (name, state) in &d.reviews {
            ui.label(format!("{name} · {state}"));
        }
        ui.separator();
        if p.draft {
            ui.weak("Draft pull request");
        } else if d.conflict {
            ui.weak("Resolve conflicts before merging.");
        } else if s.confirm {
            ui.label(format!(
                "Merge {}#{} into {} on GitHub?",
                s.repo, p.number, p.base
            ));
            if ui.button("Confirm merge").clicked() {
                *event = Some(Event::Merge);
            }
            if ui.button("Cancel").clicked() {
                *event = Some(Event::Cancel);
            }
        } else if ui
            .add_sized(
                egui::vec2(ui.available_width(), 30.),
                egui::Button::new(RichText::new("Merge pull request").color(Color32::WHITE))
                    .fill(Color32::from_rgb(31, 125, 79)),
            )
            .clicked()
        {
            *event = Some(Event::Confirm);
        }
    });
}

fn overview(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    let description = |ui: &mut Ui| {
        Frame::group(ui.style()).inner_margin(14).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            author(ui, &p.author);
            ui.separator();
            d.body.show(ui);
        });
    };
    if ui.available_width() > 600. {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width() - 225., 0.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    description(ui);
                    ui.add_space(12.);
                    discussion(ui, s, d, event);
                },
            );
            ui.vertical(|ui| merge(ui, s, p, d, event));
        });
    } else {
        description(ui);
        merge(ui, s, p, d, event);
        ui.add_space(12.);
        discussion(ui, s, d, event);
    }
}

pub(in crate::ui) fn page(ui: &mut Ui, s: &State) -> Option<Event> {
    let p = s.current()?;
    let mut event = None;
    ui.add_enabled_ui(!s.writing, |ui| {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(s.file.is_none(), format!("#{} Overview", p.number))
                .clicked()
            {
                event = Some(Event::Tab(Tab::Overview));
            }

            if s.progress_visible() {
                ui.spinner();
            }
            ui.hyperlink_to(
                "View on GitHub",
                format!("https://github.com/{}/pull/{}", s.repo, p.number),
            );
        });
        ui.separator();
        if let Some(Failure::Message(message)) = &s.error {
            ui.colored_label(ui.visuals().error_fg_color, message);
        }
        if let Some(i) = s.file {
            patch(ui, s, i);
            return;
        }
        ScrollArea::vertical()
            .id_salt(("pull-page", s.generation))
            .show(ui, |ui| {
                Frame::NONE.inner_margin(16).show(ui, |ui| {
                    ui.heading(format!("{}  #{}", p.title, p.number));
                    ui.add_space(5.);
                    ui.horizontal_wrapped(|ui| {
                        if p.draft {
                            ui.weak("Draft");
                        } else {
                            ui.colored_label(sidebar::added_count_color(ui), "Open");
                        }
                        let commits = if p.commits.len() == 1 {
                            "commit"
                        } else {
                            "commits"
                        };
                        ui.label(format!("{} · {} {commits} into", p.author, p.commits.len()));
                        ui.code(&p.base);
                        ui.label("from");
                        ui.code(&p.branch);
                    });
                    ui.add_space(10.);
                    ui.horizontal_wrapped(|ui| {
                        for (tab, label) in [(Tab::Overview, "Overview"), (Tab::Commits, "Commits")]
                        {
                            if ui.selectable_label(s.tab == tab, label).clicked() {
                                event = Some(Event::Tab(tab));
                            }
                        }
                    });
                    ui.separator();
                    if s.tab == Tab::Commits {
                        event = commit_rows(ui, p, s.selected.unwrap_or_default()).or(event.take());
                        return;
                    }
                    let Some(d) = s.details.as_ref() else {
                        return;
                    };
                    overview(ui, s, p, d, &mut event);
                });
            });
    });
    event
}

#[cfg(test)]
mod tests {
    use super::{State, column, page};

    fn labels(width: f32, paint: impl Fn(&mut egui::Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 1000.),
                )),
                ..Default::default()
            },
            |ui| paint(ui),
        );
        output.textures_delta.clear();
        let mut labels = Vec::new();
        let mut prev = None;
        for shape in &output.shapes {
            if let egui::Shape::Text(t) = &shape.shape {
                let right = t.pos.x + t.galley.size().x;
                if t.galley.text().contains("Prev hunk") {
                    prev = Some(t.pos.y);
                }
                if t.galley.text().contains("Next hunk") {
                    assert_eq!(prev, Some(t.pos.y));
                    assert!(right > width - 20.);
                }
                assert!(
                    right <= width + 1.,
                    "{} overflows {width} at {right}",
                    t.galley.text()
                );
                labels.push(t.galley.text().to_owned());
            }
        }
        output.drop_without_applying_deltas();
        labels
    }

    #[test]
    fn overview_fits_both_column_layouts_and_renders_markdown() {
        let state = State::sample();
        for width in [360., 700., 960.] {
            let texts = labels(width, |ui| {
                page(ui, &state);
            });
            for label in ["Summary", "Merge pull request", "Discussion (1)", "Leo"] {
                assert!(
                    texts.iter().any(|s| s == label),
                    "{label} missing at {width}: {texts:?}"
                );
            }
            assert!(!texts.iter().any(|s| s == "Discussion" || s == "Checks"));
            assert!(texts.iter().any(|s| s.contains("Move between changes")));
        }
    }

    #[test]
    fn narrow_sidebar_offers_git_or_both_hunk_directions() {
        let state = State::sample();
        let out = State::signed_out();
        for width in [180., 285.] {
            let texts = labels(width, |ui| {
                column(ui, &state, 0.5);
            });
            assert!(texts.iter().any(|s| s.contains("Next hunk")));
            assert!(texts.iter().any(|s| s.contains("Prev hunk")));
            let texts = labels(width, |ui| {
                column(ui, &out, 0.5);
            });
            assert!(texts.iter().any(|s| s == "Switch to Git view"));
            assert!(texts.iter().any(|s| s == "Connect GitHub"));
        }
    }
}
