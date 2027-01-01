//! Open pull requests. Keep the original list indices through filtering.
use super::{Event, Failure, Pull, PullStatus, State, commit_rows, kit, pull_badge};
use egui::{
    Align, Align2, Color32, FontId, Layout, Rect, Response, Sense, Stroke, Ui, UiBuilder, vec2,
};

fn muted(ui: &Ui) -> Color32 {
    ui.visuals()
        .text_color()
        .lerp_to_gamma(ui.visuals().strong_text_color(), 0.55)
}

fn font(ui: &Ui) -> FontId {
    egui::TextStyle::Body.resolve(ui.style())
}

fn icon(ui: &Ui, name: &str, rect: Rect, color: Color32) {
    if let Some((c, mut face)) = kit::phosphor_icon(name) {
        face.size = rect.width();
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, c, face, color);
    }
}

fn focus_on_slash(ui: &Ui, id: egui::Id) {
    if ui.is_enabled()
        // The row menu paints after the filter, so check popup memory too.
        && !egui::Popup::is_any_open(ui.ctx())
        && !ui.ctx().any_popup_open()
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Slash))
    {
        ui.input_mut(|i| {
            i.events
                .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
        });
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }
}

fn search(ui: &mut Ui, s: &State, count: usize, hits: usize) -> Option<Event> {
    let id = ui.make_persistent_id("pull-filter");
    let mut query = s.filter.clone();
    let mut face = font(ui);
    let unit = face.size / 13.;
    face.size = 12. * unit;
    let shortcut = s.viewer.borrow().zen == crate::ui::NavMode::Off;
    if shortcut {
        focus_on_slash(ui, id);
    }
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    // egui releases focus before widgets see Escape.
    if (focused || ui.ctx().memory(|m| m.had_focus_last_frame(id)))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        query.clear();
        ui.ctx().memory_mut(|m| m.surrender_focus(id));
    }
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28. * unit), Sense::hover());
    if focused && !ui.ctx().memory(|m| m.had_focus_last_frame(id)) {
        ui.scroll_to_rect(outer, Some(Align::Min));
    }
    let rect = outer.shrink2(vec2(8., 0.));
    let color = muted(ui);
    let border = if focused {
        ui.visuals().hyperlink_color
    } else {
        ui.visuals()
            .widgets
            .inactive
            .fg_stroke
            .color
            .gamma_multiply(0.5)
    };
    ui.painter().rect(
        rect,
        5.,
        ui.visuals().faint_bg_color,
        Stroke::new(1., border),
        egui::StrokeKind::Inside,
    );
    icon(
        ui,
        "magnifying-glass",
        Rect::from_center_size(
            rect.left_center() + vec2(14. * unit, 0.),
            vec2(14., 14.) * unit,
        ),
        color,
    );
    let mut field = rect.shrink2(vec2(25. * unit, 0.));
    let end = rect.right_center() - vec2(13. * unit, 0.);
    if query.is_empty() {
        if shortcut {
            ui.painter()
                .text(end, Align2::CENTER_CENTER, "/", face.clone(), color);
        }
    } else {
        let clear = Rect::from_center_size(end, vec2(21., 21.) * unit);
        icon(ui, "x", clear.shrink(4. * unit), color);
        if ui
            .interact(clear, id.with("clear"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Clear filter")
            .clicked()
        {
            query.clear();
            ui.ctx().memory_mut(|m| m.request_focus(id));
        }
        if field.width() > 110. * unit {
            let bounds = ui.painter().text(
                field.right_center(),
                Align2::RIGHT_CENTER,
                format!("{hits} of {count}"),
                face.clone(),
                color,
            );
            field.max.x = bounds.left() - 5.;
        }
    }
    let hint = if field.width() > 200. * unit {
        "Title, branch, #number or @author"
    } else {
        "Filter PRs"
    };
    ui.place(
        field,
        egui::TextEdit::singleline(&mut query)
            .id(id)
            .align(Align2::LEFT_CENTER)
            .font(face)
            .frame(egui::Frame::NONE)
            .hint_text(hint)
            .char_limit(256),
    );
    (query != s.filter).then_some(Event::Filter(query))
}

fn title(ui: &Ui, p: &Pull, query: &str, area: Rect) {
    let mut job = egui::text::LayoutJob::default();
    let color = ui.visuals().strong_text_color();
    let mut face = font(ui);
    face.size *= 1.04;
    let normal = egui::TextFormat::simple(face, color);
    let highlighted = egui::TextFormat {
        background: ui.visuals().selection.bg_fill,
        ..normal.clone()
    };
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    // Map lowercase matches back to original character boundaries, including
    // Unicode characters whose lowercase form has a different byte length.
    let lower = p.title.to_lowercase();
    let mut offset = 0;
    let mut end = 0;
    let mut start = 0;
    let mut marked = false;
    for (i, ch) in p.title.char_indices() {
        if let Some(rest) = lower.get(offset..) {
            for term in &terms {
                if rest.starts_with(term) {
                    end = end.max(offset + term.len());
                }
            }
        }
        if marked != (offset < end) {
            job.append(
                &p.title[start..i],
                0.,
                if marked {
                    highlighted.clone()
                } else {
                    normal.clone()
                },
            );
            start = i;
            marked = !marked;
        }
        offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    job.append(
        &p.title[start..],
        0.,
        if marked { highlighted } else { normal },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(area.width());
    let galley = ui.painter().layout_job(job);
    if galley.elided {
        ui.interact(
            area,
            ui.make_persistent_id(("title", p.number)),
            Sense::hover(),
        )
        .on_hover_text(&p.title);
    }
    ui.painter().galley(
        area.left_center() - vec2(0., galley.size().y / 2.),
        galley,
        color,
    );
}

fn metadata_label(ui: &mut Ui, text: &str, face: &FontId, color: Color32) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).font(face.clone()).color(color))
            .truncate()
            .selectable(false)
            .sense(Sense::hover()),
    );
}

fn controls(ui: &mut Ui, p: &Pull, face: &FontId, s: &State) -> (Response, Option<Response>) {
    let expanded = s.expanded.contains(&p.number);
    let unit = face.size / 12.;
    let color = muted(ui);
    let count = p.commit_total.max(p.commits.len()).to_string();
    let size = ui.painter().layout_no_wrap(count, face.clone(), color);
    let (area, toggle) =
        ui.allocate_exact_size(vec2(size.size().x + 36. * unit, 21. * unit), Sense::click());
    toggle.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            expanded,
            format!("Toggle commits for #{}", p.number),
        )
    });
    if toggle.hovered() || toggle.has_focus() {
        ui.painter()
            .rect_filled(area, 4., ui.visuals().widgets.hovered.bg_fill);
    }
    let square =
        |x| Rect::from_center_size(area.left_center() + vec2(x, 0.), vec2(14., 14.) * unit);
    icon(ui, "git-commit", square(9. * unit), color);
    icon(
        ui,
        if expanded {
            "caret-down"
        } else {
            "caret-right"
        },
        square(area.width() - 8. * unit).shrink(1.),
        color,
    );
    ui.painter().galley(
        area.left_center() + vec2(19. * unit, -size.size().y / 2.),
        size,
        color,
    );
    if let Some(entry) = p.stack {
        let color = if ui.visuals().dark_mode {
            ui.visuals().hyperlink_color
        } else {
            ui.visuals()
                .hyperlink_color
                .lerp_to_gamma(ui.visuals().strong_text_color(), 0.55)
        };
        let text = ui.painter().layout_no_wrap(
            format!("{}/{}", entry.position, entry.size),
            face.clone(),
            color,
        );
        let (area, response) =
            ui.allocate_exact_size(vec2(text.size().x + 20. * unit, 21. * unit), Sense::hover());
        icon(
            ui,
            "stack",
            Rect::from_center_size(
                area.left_center() + vec2(7. * unit, 0.),
                vec2(15., 15.) * unit,
            ),
            color,
        );
        ui.painter().galley(
            area.left_center() + vec2(17. * unit, -text.size().y / 2.),
            text,
            color,
        );
        response.on_hover_text(format!(
            "GitHub stack #{} · PR {} of {} from the base branch",
            entry.number, entry.position, entry.size
        ));
    }
    let pending = (p.pending_count > 0).then(|| {
        let (fill, ink) = if ui.visuals().dark_mode {
            (
                Color32::from_rgb(69, 52, 28),
                Color32::from_rgb(255, 218, 136),
            )
        } else {
            (
                Color32::from_rgb(255, 234, 186),
                Color32::from_rgb(104, 60, 0),
            )
        };
        let n = ui
            .painter()
            .layout_no_wrap(p.pending_count.to_string(), face.clone(), ink);
        let (badge, r) =
            ui.allocate_exact_size(vec2(n.size().x + 24. * unit, 18. * unit), Sense::click());
        ui.painter().rect(
            badge,
            4.,
            fill,
            Stroke::new(0.8, Color32::from_rgb(133, 97, 45)),
            egui::StrokeKind::Inside,
        );
        icon(
            ui,
            "chat",
            Rect::from_center_size(
                badge.left_center() + vec2(10. * unit, 0.),
                vec2(13., 13.) * unit,
            ),
            ink,
        );
        ui.painter().galley(
            badge.left_center() + vec2(19. * unit, -n.size().y / 2.),
            n,
            ink,
        );
        let label = format!("Open review · {} pending", p.pending_count);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
    });
    let toggle = toggle
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if expanded {
            "Hide commits"
        } else {
            "Show commits"
        });
    (toggle, pending)
}

// Measure before filtering so typing never shifts the avatar column.
fn number_width(ui: &Ui, s: &State) -> f32 {
    let mut face = font(ui);
    face.size *= 12. / 13.;
    let digits = s
        .open_pulls()
        .map(|(_, p)| p.number)
        .max()
        .unwrap_or_default()
        .to_string()
        .len()
        .max(3);
    ui.ctx().fonts_mut(|fonts| {
        let digit = ('0'..='9')
            .map(|c| fonts.glyph_width(&face, c))
            .fold(0., f32::max);
        (0..digits)
            .fold(fonts.glyph_width(&face, '#'), |width, _| width + digit)
            .ceil()
    })
}

fn operation_status(line: &mut Ui, s: &State, p: &Pull, face: &FontId, color: Color32) -> bool {
    if let Some(job) = s.operation(p.number).filter(|job| job.visible()) {
        crate::ui::progress::paint_spinner(line, 14. * face.size / 12.);
        metadata_label(
            line,
            &format!("#{} {}", p.number, job.row_progress()),
            face,
            color,
        );
        return true;
    }
    if let Some(wait) = s
        .choices
        .get(&p.number)
        .and_then(|choice| choice.merge_wait)
    {
        let label = match wait {
            super::super::github::MergeWait::Queued => "Queued",
            super::super::github::MergeWait::Unknown => "Check merge status",
        };
        metadata_label(line, &format!("#{} {label}", p.number), face, color);
        return true;
    }
    if let Some((title, message)) = s
        .choices
        .get(&p.number)
        .and_then(|choice| choice.operation_error.as_ref())
    {
        let error = line.visuals().error_fg_color;
        metadata_label(line, &format!("#{} {title}", p.number), face, error);
        line.response().on_hover_text(message);
        return true;
    }
    false
}

fn metadata(
    ui: &mut Ui,
    s: &State,
    p: &Pull,
    rect: Rect,
    number_width: f32,
) -> (Response, Option<Response>) {
    let mut face = font(ui);
    let unit = face.size / 13.;
    face.size = 12. * unit;
    let separate = rect.height() > 25. * unit;
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.with_min_y(rect.bottom() - 21. * unit))
            .layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 5. * unit;
    let toggle = controls(&mut right, p, &face, s);
    let mut left = rect.with_max_y(rect.top() + 21. * unit);
    if !separate {
        left.max.x = right.min_rect().left() - 3.;
    }
    let mut line = ui.new_child(
        UiBuilder::new()
            .max_rect(left)
            .layout(Layout::left_to_right(Align::Center)),
    );
    line.set_clip_rect(left.intersect(ui.clip_rect()));
    line.spacing_mut().item_spacing.x = 4. * unit;
    let draft = (p.status == PullStatus::Draft).then(|| {
        ui.painter()
            .layout_no_wrap("Draft".into(), face.clone(), muted(ui))
    });
    if let Some(label) = &draft {
        line.set_max_width((left.width() - label.size().x - 14. * unit).max(0.));
    }
    let (glyph, status, mut color) = pull_badge(ui, p.status);
    if p.status == PullStatus::Draft {
        color = muted(ui);
    }
    if operation_status(&mut line, s, p, &face, color) {
        return toggle;
    }
    let (r, resp) = line.allocate_exact_size(vec2(14., 14.) * unit, Sense::hover());
    icon(&line, glyph, r, color);
    resp.on_hover_text(status);
    let number = format!("#{}", p.number);
    let avatar_x = line.cursor().left() + number_width + line.spacing().item_spacing.x;
    metadata_label(&mut line, &number, &face, color);
    line.add_space((avatar_x - line.cursor().left()).max(0.));
    if line.available_width() > 23. * unit {
        let (avatar, _) = line.allocate_exact_size(vec2(17., 17.) * unit, Sense::hover());
        if let Some(tex) = p.avatar_url.as_ref().and_then(|url| {
            s.authors
                .textures
                .get(url)
                .or_else(|| s.pictures.textures.get(url))
        }) {
            egui::Image::new((tex.id(), avatar.size()))
                .corner_radius(255.)
                .paint_at(&line, avatar);
        } else {
            line.painter().circle_filled(
                avatar.center(),
                avatar.width() / 2.,
                Color32::from_rgb(47, 96, 125),
            );
            line.painter().text(
                avatar.center(),
                Align2::CENTER_CENTER,
                p.author.chars().next().unwrap_or('?').to_ascii_uppercase(),
                face.clone(),
                Color32::WHITE,
            );
        }
        metadata_label(&mut line, &p.author, &face, muted(ui));
    }
    if let Some(label) = draft {
        let size = label.size() + vec2(10., 4.) * unit;
        let badge = Rect::from_min_size(
            egui::pos2(line.cursor().left(), left.center().y - size.y / 2.),
            size,
        );
        line.painter()
            .rect_filled(badge, 4., muted(ui).gamma_multiply(0.13));
        line.painter()
            .galley(badge.min + vec2(5., 2.) * unit, label, muted(ui));
    }
    toggle
}

fn row_menu(ui: &mut Ui, s: &State, i: usize, p: &Pull) -> Option<Event> {
    if kit::menu_item(ui, "tabs", "Open in new tab") {
        return Some(Event::OpenTab(i));
    }
    let url = super::pull_url(s, p);
    if kit::menu_item(ui, "arrow-square-out", "Open PR on GitHub") {
        ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
    }
    if let Some(profile) = super::profile_url(&p.author)
        && kit::menu_item(ui, "arrow-square-out", "Open author on GitHub")
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(profile));
    }
    ui.separator();
    if !p.head_branch.is_empty() && kit::menu_item(ui, "git-branch", "Copy branch name") {
        ui.ctx().copy_text(p.head_branch.clone());
    }
    if kit::menu_item(ui, "copy", "Copy PR link") {
        ui.ctx().copy_text(url);
    }
    if kit::menu_item(ui, "copy", "Copy PR title") {
        ui.ctx().copy_text(p.title.clone());
    }
    None
}

fn allocate_row(ui: &mut Ui, p: &Pull, unit: f32, fraction: f32) -> (Rect, Response) {
    // Move counts below the author when the handle would be reduced to an ellipsis.
    let minimum = 192.
        + if p.stack.is_some() { 54. } else { 0. }
        + if p.pending_count > 0 { 40. } else { 0. }
        + if p.status == PullStatus::Draft {
            44.
        } else {
            0.
        };
    let height = if ui.available_width() < minimum * unit {
        81.
    } else {
        60.
    };
    let (slot, r) = ui.allocate_exact_size(
        vec2(ui.available_width(), height * unit * fraction),
        if p.status.is_open() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let rect = slot.with_max_y(slot.top() + height * unit);
    if !p.status.is_open() {
        ui.shrink_clip_rect(slot);
        ui.multiply_opacity(fraction);
        ui.ctx().request_repaint();
    }
    (rect, r)
}

fn row(
    ui: &mut Ui,
    s: &State,
    i: usize,
    p: &Pull,
    number_width: f32,
    fraction: f32,
) -> Option<Event> {
    let unit = font(ui).size / 13.;
    let selected = s.selected == Some(i);
    let (rect, r) = allocate_row(ui, p, unit, fraction);
    r.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            p.stack.map_or_else(
                || format!("#{} {}", p.number, p.title),
                |entry| format!("#{} {} · {}", p.number, p.title, entry.label()),
            ),
        )
    });
    let reveal = ui.make_persistent_id("reveal-pull");
    if selected && ui.data_mut(|d| d.get_temp::<u64>(reveal) != Some(s.selection_generation)) {
        ui.data_mut(|d| d.insert_temp(reveal, s.selection_generation));
        r.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) {
        return None;
    }
    if selected {
        let tint = if ui.visuals().dark_mode {
            Color32::from_rgb(19, 45, 64)
        } else {
            ui.visuals().selection.bg_fill
        };
        ui.painter().rect_filled(rect, 0., tint);
        ui.painter().rect_filled(
            rect.with_max_x(rect.left() + 2.5),
            0.,
            ui.visuals().hyperlink_color,
        );
    } else if r.contains_pointer() {
        ui.painter()
            .rect_filled(rect, 0., ui.visuals().widgets.hovered.weak_bg_fill);
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            0.,
            Stroke::new(1., ui.visuals().hyperlink_color),
            egui::StrokeKind::Inside,
        );
    }
    let inner = rect.shrink2(vec2(12., 6. * unit));
    title(ui, p, &s.filter, inner.with_max_y(inner.top() + 22. * unit));
    if !p.status.is_open() {
        ui.painter().text(
            inner.left_bottom(),
            Align2::LEFT_BOTTOM,
            format!("#{} {}", p.number, super::pull_badge(ui, p.status).1),
            font(ui),
            muted(ui),
        );
        return None;
    }
    let (toggle, pending) = metadata(
        ui,
        s,
        p,
        inner.with_min_y(inner.top() + 27. * unit),
        number_width,
    );
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    // Include both child buttons for right-clicks only. Keep the popup tied
    // to this PR even if a refresh changes its position in the list.
    let mut target = r.union(toggle.clone());
    if let Some(button) = &pending {
        target |= button.clone();
    }
    if let Some(action) = egui::Popup::context_menu(&target)
        .id(ui.make_persistent_id(("pull-menu", &s.repo, p.number)))
        .show(|ui| row_menu(ui, s, i, p))
        .and_then(|menu| menu.inner)
    {
        return Some(action);
    }
    if let Some(button) = pending
        && (button.clicked() || button.middle_clicked())
    {
        Some(Event::OpenReview(
            i,
            button.middle_clicked() || ui.input(|input| input.modifiers.command),
        ))
    } else if toggle.clicked() {
        Some(Event::Expand(p.number))
    } else if r.middle_clicked() || r.clicked() && ui.input(|i| i.modifiers.command) {
        Some(Event::OpenTab(i))
    } else {
        r.clicked().then_some(Event::Open(i))
    }
}

fn header(ui: &mut Ui, s: &State, count: usize, hits: usize) -> Option<Event> {
    let mut event = None;
    ui.horizontal(|ui| {
        ui.set_height(30.);
        ui.add_space(9.);
        ui.strong(format!("Open ({count})"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(start) = s.refresh.checking_access {
                let delay = crate::ui::app::PROGRESS_SHOW_DELAY.saturating_sub(start.elapsed());
                if delay.is_zero() {
                    crate::ui::progress::paint_spinner(ui, 14.);
                    ui.add(egui::Label::new("Checking access…").truncate());
                    return;
                }
                ui.ctx().request_repaint_after(delay);
            }
            let visible = s.refresh.visible();
            let (glyph, tip, action) = if visible {
                ("x", "Cancel refresh", Event::CancelRefresh)
            } else {
                ("arrows-clockwise", "Refresh pull requests", Event::Refresh)
            };
            if kit::icon_button(ui, glyph, tip).clicked() {
                event = Some(action);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (label, color) = if visible {
                    crate::ui::progress::paint_spinner(ui, 14.);
                    ("Refreshing…", muted(ui))
                } else if matches!(s.refresh.error, Some(Failure::Network)) {
                    ("Network error", ui.visuals().warn_fg_color)
                } else if s.refresh.error.is_some() {
                    ("Refresh failed", ui.visuals().error_fg_color)
                } else {
                    (s.repo.as_str(), muted(ui))
                };
                let response = ui.add(
                    egui::Label::new(
                        egui::RichText::new(label)
                            .color(color)
                            .size(font(ui).size * 0.91),
                    )
                    .truncate(),
                );
                match &s.refresh.error {
                    Some(Failure::Network) => {
                        response.on_hover_text(crate::github::Error::Network.to_string());
                    }
                    Some(Failure::Message(message)) => {
                        response.on_hover_text(format!("{message}\nRefresh to retry."));
                    }
                    _ => {}
                }
            });
        });
    });
    event = search(ui, s, count, hits).or(event);
    ui.add_space(6.);
    event
}

pub(super) fn list(ui: &mut Ui, s: &State) -> Option<Event> {
    let count = s.open_pulls().count();
    let now = ui.input(|i| i.time);
    // Finished rows only participate in layout, never keyboard navigation or hit counts.
    let rows: Vec<_> = s
        .list
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let fraction = if p.status.is_open() {
                1.
            } else {
                let start = s.choices.get(&p.number)?.finished_at?;
                let remaining = 1. - kit::narrow_f32((now - start).max(0.) / 0.22);
                if remaining <= 0. {
                    return None;
                }
                remaining * remaining * (3. - 2. * remaining)
            };
            p.matches(&s.filter).then_some((i, p, fraction))
        })
        .collect();
    let hits = rows.iter().filter(|(_, p, _)| p.status.is_open()).count();
    let width = number_width(ui, s);
    let mut event = None;
    // In a short split pane the header must scroll too, or it can cover
    // the entire viewport at large interface font sizes.
    let compact = ui.available_height() < font(ui).size * 11.;
    if !compact {
        event = header(ui, s, count, hits);
    }
    egui::ScrollArea::vertical()
        .min_scrolled_height(0.)
        .id_salt("pull-list")
        .show(ui, |ui| {
            if compact {
                event = header(ui, s, count, hits);
            }
            if count == 0 && rows.is_empty() {
                ui.weak("No open pull requests.");
            } else if rows.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.label("No matching pull requests");
                    if ui.link("Clear search").clicked() {
                        event = Some(Event::Filter(String::new()));
                    }
                });
            }
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, p, fraction) in rows {
                ui.push_id(p.number, |ui| {
                    event = row(ui, s, i, p, width, fraction).or(event.take());
                    if p.status.is_open() && s.expanded.contains(&p.number) {
                        ui.indent(p.number, |ui| {
                            event = commit_rows(ui, s, p, i).or(event.take());
                        });
                    }
                });
            }
            if count == 100 {
                ui.weak("Showing the first 100 open pull requests.");
            }
        });
    event
}
#[cfg(test)]
mod tests {
    use super::{Event, State, list};
    use crate::ui::nav::NavKey;
    use egui::{Context, Key, Modifiers, OutputCommand, Pos2, Rect, pos2, vec2};

    #[test]
    fn refresh_preserves_scroll_away_from_selection() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = State::list_sample();
        state.one_time_access = true;
        state.selected = Some(state.list.len() - 1);
        let frame = |state: &State, step: u32| {
            let mut y = 0.;
            ctx.run_ui(
                egui::RawInput {
                    time: Some(f64::from(step)),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320., 240.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let id = ui.make_persistent_id(egui::IdSalt::new("pull-list"));
                    list(ui, state);
                    y = egui::scroll_area::State::load(ui.ctx(), id)
                        .unwrap()
                        .clamped_offset()
                        .y;
                    // Scroll back to the top after the initial selection has settled.
                    if step == 1 {
                        egui::scroll_area::State::default().store(ui.ctx(), id);
                    }
                },
            )
            .drop_without_applying_deltas();
            y
        };
        frame(&state, 0);
        assert!(frame(&state, 1) > 100.);
        assert!(frame(&state, 2) < 1.);
        state.apply_response(
            &ctx,
            &[],
            Ok(crate::ui::pulls::Response::List(
                state.repo.clone(),
                State::list_sample().list,
            )),
        );
        frame(&state, 3);
        assert!(frame(&state, 4) < 1.);
    }

    #[test]
    fn branch_search_matches_partial_names_and_respects_qualifiers() {
        let pull = super::Pull {
            number: 145,
            title: "Link GitHub review timestamps and show per-file comment counts".into(),
            author: "fangpenlin".into(),
            head_branch: "codex/review-timestamps".into(),
            base_branch: "release/2026".into(),
            ..Default::default()
        };
        let other = super::Pull {
            number: 146,
            head_branch: "codex/review-comments".into(),
            base_branch: "release/2026".into(),
            ..Default::default()
        };
        let mut state = State {
            list: vec![other, pull],
            ..Default::default()
        };
        let mut results = |query: &str| {
            state.set_filter(query.into());
            state
                .filtered_pulls()
                .map(|(index, pr)| (index, pr.number))
                .collect::<Vec<_>>()
        };
        assert_eq!(results("review-timestamps"), [(1, 145)]);
        assert_eq!(results("CODEX/review-timestamps @fang #145"), [(1, 145)]);
        assert_eq!(results("release/2026"), [(0, 146), (1, 145)]);
        assert_eq!(results("release/2026 review-timestamps"), [(1, 145)]);
        assert_eq!(results("@codex"), []);
        assert_eq!(results("#2026"), []);
        assert_eq!(results("review-timestamps missing"), []);
    }

    #[test]
    fn filter_keeps_original_indices_and_review_selection() {
        let mut s = State::list_sample();
        s.list[0].status = super::PullStatus::Merged;
        s.set_filter("  @Fang comment REVIEW  ".into());
        assert_eq!(
            s.filtered_pulls().map(|(i, _)| i).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(s.zen(NavKey::J), Some(Event::Open(2)));
        s.set_filter("#158".into());
        assert_eq!(s.zen(NavKey::Top), Some(Event::Open(2)));
        assert_eq!(s.number(), Some(159));
        s.set_filter("review #160".into());
        assert_eq!(s.filtered_pulls().count(), 0);
        s.set_filter(String::new());
        assert_eq!(s.filtered_pulls().count(), 7);
    }

    fn paint(
        ctx: &Context,
        s: &State,
        events: Vec<egui::Event>,
    ) -> (Option<Event>, egui::FullOutput) {
        let mut event = None;
        let out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(328., 600.))),
                ..Default::default()
            },
            |ui| {
                event = list(ui, s);
            },
        );
        (event, out)
    }

    fn frame(
        ctx: &Context,
        s: &State,
        events: Vec<egui::Event>,
    ) -> (Option<Event>, Vec<OutputCommand>) {
        let (event, mut out) = paint(ctx, s, events);
        let commands = std::mem::take(&mut out.platform_output.commands);
        out.drop_without_applying_deltas();
        (event, commands)
    }

    fn click(
        ctx: &Context,
        s: &State,
        pos: Pos2,
        button: egui::PointerButton,
    ) -> (Option<Event>, Vec<OutputCommand>) {
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(
            frame(ctx, s, vec![egui::Event::PointerMoved(pos), pointer(true)]),
            (None, vec![])
        );
        frame(ctx, s, vec![pointer(false)])
    }

    #[test]
    fn filtered_stack_badge_keeps_position_and_opens_the_correct_row() {
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut s = State::stacked_list_sample();
        assert_eq!(s.number(), Some(159));
        s.set_filter("#160".into());
        let (_, out) = paint(&ctx, &s, vec![]);
        let badge = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "3/3" => {
                    Some(t.pos + t.galley.size() / 2.)
                }
                _ => None,
            })
            .expect("original stack position after filtering");
        out.drop_without_applying_deltas();
        assert_eq!(
            click(&ctx, &s, badge, egui::PointerButton::Primary).0,
            Some(Event::Open(2))
        );
    }

    #[test]
    fn menu_targets_the_filtered_pull_without_selecting_it() {
        use egui::PointerButton::{Primary, Secondary};
        let mut s = State::list_sample();
        s.set_filter("#158".into());
        s.list[2].pending_count = 3;
        s.list[2].author = "octo-cat".into();
        s.list[2].head_branch = "fix/shortcuts".into();
        for (pos, label, event, commands) in [
            (
                pos2(120., 86.),
                "Copy branch name",
                None,
                vec![OutputCommand::CopyText("fix/shortcuts".into())],
            ),
            (
                pos2(300., 110.),
                "Open PR on GitHub",
                None,
                vec![OutputCommand::OpenUrl(egui::OpenUrl::new_tab(
                    "https://github.com/LaunchPlatform/reviewable/pull/158",
                ))],
            ),
            (
                pos2(97., 110.),
                "Open author on GitHub",
                None,
                vec![OutputCommand::OpenUrl(egui::OpenUrl::new_tab(
                    "https://github.com/octo-cat",
                ))],
            ),
            (
                pos2(247., 110.),
                "Copy PR link",
                None,
                vec![OutputCommand::CopyText(
                    "https://github.com/LaunchPlatform/reviewable/pull/158".into(),
                )],
            ),
            (
                pos2(120., 86.),
                "Copy PR title",
                None,
                vec![OutputCommand::CopyText(
                    "Show clickable review comments on the minimap".into(),
                )],
            ),
            (
                pos2(36., 110.),
                "Open in new tab",
                Some(Event::OpenTab(2)),
                vec![],
            ),
        ] {
            let ctx = Context::default();
            super::kit::install_fonts(&ctx);
            frame(&ctx, &s, vec![]);
            assert_eq!(click(&ctx, &s, pos, Secondary), (None, vec![]));
            assert!(egui::Popup::is_any_open(&ctx));
            let (_, out) = paint(&ctx, &s, vec![]);
            let item = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect(label);
            out.drop_without_applying_deltas();
            assert_eq!(click(&ctx, &s, item, Primary), (event, commands), "{label}");
            assert!(!egui::Popup::is_any_open(&ctx));
        }
    }

    fn key(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn middle_click_still_opens_the_row_with_its_menu_visible() {
        let ctx = Context::default();
        super::kit::install_fonts(&ctx);
        let s = State::list_sample();
        frame(&ctx, &s, vec![]);
        click(&ctx, &s, pos2(120., 86.), egui::PointerButton::Secondary);
        assert!(egui::Popup::is_any_open(&ctx));
        assert_eq!(
            click(&ctx, &s, pos2(36., 110.), egui::PointerButton::Middle).0,
            Some(Event::OpenTab(0))
        );
    }

    #[test]
    fn slash_does_not_focus_filter_behind_row_menu() {
        let ctx = Context::default();
        super::kit::install_fonts(&ctx);
        let s = State::list_sample();
        frame(&ctx, &s, vec![]);
        click(&ctx, &s, pos2(120., 86.), egui::PointerButton::Secondary);
        assert!(egui::Popup::is_any_open(&ctx));
        frame(
            &ctx,
            &s,
            vec![key(Key::Slash), egui::Event::Text("/".into())],
        );
        assert_eq!(frame(&ctx, &s, vec![egui::Event::Text("x".into())]).0, None);
    }

    #[test]
    fn slash_focuses_filter_and_escape_clears_it() {
        let ctx = Context::default();
        super::kit::install_fonts(&ctx);
        let mut s = State::list_sample();
        frame(&ctx, &s, vec![]);
        assert_eq!(
            frame(
                &ctx,
                &s,
                vec![key(Key::Slash), egui::Event::Text("/".into())]
            )
            .0,
            None
        );
        assert_eq!(
            frame(&ctx, &s, vec![egui::Event::Text("review".into())]).0,
            Some(Event::Filter("review".into()))
        );
        s.set_filter("review".into());
        assert_eq!(
            frame(&ctx, &s, vec![key(Key::Escape)]).0,
            Some(Event::Filter(String::new()))
        );
    }

    #[test]
    fn merged_row_collapses_without_changing_the_next_click_target() {
        let ctx = Context::default();
        super::kit::install_fonts(&ctx);
        let mut state = State::list_sample();
        state.mock_merge(160);
        let (tx, rx) = std::sync::mpsc::channel();
        state.operations[0].worker = Some(crate::ui::worker::Worker::fixture(
            std::sync::Arc::default(),
            rx,
        ));
        let next_row = |s: &State, time| {
            let out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(328., 600.))),
                    ..Default::default()
                },
                |ui| {
                    list(ui, s);
                },
            );
            let y = out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "#159" => Some(t.pos.y),
                _ => None,
            });
            out.drop_without_applying_deltas();
            y.unwrap()
        };
        let before = next_row(&state, 1.);
        assert!(
            tx.send(Ok(crate::ui::pulls::Response::Merged(None)))
                .is_ok()
        );
        state.poll(&ctx, &[]);
        let midway = next_row(&state, 1.1);
        let after = next_row(&state, 1.4);
        assert!(before > midway && midway > after);
        assert_eq!(
            click(
                &ctx,
                &state,
                pos2(36., after + 3.),
                egui::PointerButton::Primary
            )
            .0,
            Some(Event::Open(1))
        );
    }

    #[test]
    fn number_and_author_open_the_row_and_commit_toggle_expands_it() {
        let ctx = Context::default();
        super::kit::install_fonts(&ctx);
        let s = State::list_sample();
        frame(&ctx, &s, vec![]);
        for pos in [pos2(36., 110.), pos2(97., 110.)] {
            assert_eq!(
                click(&ctx, &s, pos, egui::PointerButton::Primary),
                (Some(Event::Open(0)), vec![])
            );
            assert_eq!(
                click(&ctx, &s, pos, egui::PointerButton::Middle),
                (Some(Event::OpenTab(0)), vec![])
            );
        }
        assert_eq!(
            click(&ctx, &s, pos2(300., 110.), egui::PointerButton::Primary),
            (Some(Event::Expand(160)), vec![])
        );
        assert_eq!(
            click(&ctx, &s, pos2(120., 86.), egui::PointerButton::Primary),
            (Some(Event::Open(0)), vec![])
        );
    }
}
