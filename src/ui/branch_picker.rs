//! Searchable branch selector: a single-line trigger button that opens a
//! keyboard-navigable, filterable branch list popup.

pub(in crate::ui) struct BranchPickerProps<'a> {
    pub id_salt: &'a str,
    pub branches: &'a [String],
    /// Remote-tracking names with the fetch host used to pick the icon.
    pub remote_tips: &'a [crate::git::RemoteTip],
    pub selected: &'a str,
    pub checked_out: Option<&'a str>,
    pub width: f32,
    pub hint: &'a str,
}

#[derive(Clone, Default)]
struct PickerState {
    query: String,
    highlight: usize,
    was_open: bool,
}

/// Filter and rank `branches` against a free-text `query`.
///
/// Every whitespace-separated token in `query` must appear case-insensitively
/// in the branch name. Exact matches rank first, followed by full prefixes,
/// path-segment prefixes (after `/`), and remaining substring matches, keeping
/// original order within each tier.
pub(in crate::ui) fn filter_branches<'a>(branches: &'a [String], query: &str) -> Vec<&'a str> {
    let trimmed = query.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return branches.iter().map(String::as_str).collect();
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let mut scored: Vec<(u8, usize, &'a str)> = branches
        .iter()
        .enumerate()
        .filter_map(|(index, branch)| {
            let lower = branch.to_ascii_lowercase();
            if !tokens.iter().all(|token| lower.contains(token)) {
                return None;
            }
            let tier = if lower == trimmed {
                0
            } else if lower.starts_with(&trimmed) {
                1
            } else if lower
                .split('/')
                .any(|segment| segment.starts_with(&trimmed))
            {
                2
            } else {
                3
            };
            Some((tier, index, branch.as_str()))
        })
        .collect();
    scored.sort_by_key(|(tier, index, _)| (*tier, *index));
    scored.into_iter().map(|(_, _, branch)| branch).collect()
}

/// Draw a searchable branch picker and return the chosen branch when one is picked.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &BranchPickerProps<'_>) -> Option<String> {
    let trigger = show_trigger(ui, props);
    let popup_id = trigger.id.with("popup");
    let state_id = trigger.id.with("state");

    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        ui.data_mut(|data| {
            let state = data.get_temp_mut_or_default::<PickerState>(state_id);
            state.was_open = false;
        });
    }

    let mut picked = None;
    egui::Popup::menu(&trigger)
        .id(popup_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picked = show_popup_body(ui, props, popup_id, state_id);
        });

    picked
}

fn show_popup_body(
    ui: &mut egui::Ui,
    props: &BranchPickerProps<'_>,
    popup_id: egui::Id,
    state_id: egui::Id,
) -> Option<String> {
    let mut state = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<PickerState>(state_id)
            .clone()
    });
    let just_opened = !state.was_open;
    if just_opened {
        state.query.clear();
        state.highlight = props
            .branches
            .iter()
            .position(|branch| branch == props.selected)
            .unwrap_or(0);
        state.was_open = true;
    }

    let popup_width = props.width.clamp(220.0, 360.0);
    ui.set_min_width(popup_width);
    ui.set_max_width(360.0);

    let (escape, enter, move_down, move_up) = ui.input_mut(|input| {
        let escape = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        let move_down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
        let move_up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
        (escape, enter, move_down, move_up)
    });

    if escape {
        state.was_open = false;
        ui.data_mut(|data| data.insert_temp(state_id, state));
        ui.close();
        return None;
    }

    let prev_query = state.query.clone();
    let search_response = ui.add(
        egui::TextEdit::singleline(&mut state.query)
            .id(popup_id.with("search"))
            .hint_text(props.hint)
            .desired_width(f32::INFINITY),
    );
    if just_opened {
        search_response.request_focus();
    }
    if state.query != prev_query {
        state.highlight = 0;
    }

    let matches = filter_branches(props.branches, &state.query);
    if matches.is_empty() {
        state.highlight = 0;
    } else {
        state.highlight = state.highlight.min(matches.len() - 1);
        if move_down {
            state.highlight = (state.highlight + 1) % matches.len();
        } else if move_up {
            state.highlight = if state.highlight == 0 {
                matches.len() - 1
            } else {
                state.highlight - 1
            };
        }
    }

    if enter && let Some(&branch) = matches.get(state.highlight) {
        state.was_open = false;
        ui.data_mut(|data| data.insert_temp(state_id, state));
        ui.close();
        return Some(branch.to_owned());
    }

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(2.0);

    let picked = show_branch_rows(ui, props, &matches, &mut state);
    if picked.is_some() {
        state.was_open = false;
        ui.close();
    }
    ui.data_mut(|data| data.insert_temp(state_id, state));
    picked
}

fn show_branch_rows(
    ui: &mut egui::Ui,
    props: &BranchPickerProps<'_>,
    matches: &[&str],
    state: &mut PickerState,
) -> Option<String> {
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt((props.id_salt, "branch-list"))
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if matches.is_empty() {
                ui.label(egui::RichText::new("No matching branches").small().weak());
                return;
            }
            let row_w = ui.available_width().max(120.0);
            for (idx, branch) in matches.iter().enumerate() {
                let response = paint_branch_row(ui, props, branch, idx, state.highlight, row_w);
                if response.hovered() {
                    state.highlight = idx;
                }
                if response.clicked() {
                    picked = Some((*branch).to_owned());
                }
            }
        });
    picked
}

/// One branch row. The mark, the name, and `(HEAD)` start at the left edge.
fn paint_branch_row(
    ui: &mut egui::Ui,
    props: &BranchPickerProps<'_>,
    branch: &str,
    index: usize,
    highlight: usize,
    width: f32,
) -> egui::Response {
    let highlighted = index == highlight;
    let height = ui.spacing().interact_size.y;
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let mark = super::branch_mark::BranchMark::of(branch, props.remote_tips);
    response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(hint) = mark.hover() {
        response = response.on_hover_text(format!("{branch}\n{hint}"));
    }
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let visuals = ui.style().interact_selectable(&response, highlighted);
    if highlighted || response.hovered() || response.has_focus() {
        ui.painter().rect(
            rect.expand(visuals.expansion),
            visuals.corner_radius,
            visuals.bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }

    let font = egui::TextStyle::Button.resolve(ui.style());
    let color = visuals.text_color();
    let pad = 8.0;
    let gap = 4.0;
    let current = branch == props.selected;
    let checked_out = props.checked_out == Some(branch);
    let check_w = if current {
        glyph_width(ui, "✓ ", &font)
    } else {
        0.0
    };
    let icon = super::branch_mark::branch_icon(mark, font.size);
    let icon_w = icon.as_ref().map_or(0.0, |(glyph, icon_font)| {
        glyph_width(ui, &glyph.to_string(), icon_font) + gap
    });
    let suffix = if checked_out { " (HEAD)" } else { "" };
    let suffix_w = if suffix.is_empty() {
        0.0
    } else {
        glyph_width(ui, suffix, &font)
    };
    let name_budget = (rect.width() - pad * 2.0 - check_w - icon_w - suffix_w).max(0.0);
    let name = super::commits::truncate_single_line(ui, branch, &font, name_budget);

    let clip = rect.intersect(ui.clip_rect());
    let painter = ui.painter_at(clip);
    let mut x = rect.left() + pad;
    if current {
        x += paint_text(ui, &painter, x, rect.center().y, "✓ ", &font, color);
    }
    if let Some((glyph, icon_font)) = icon {
        x += paint_text(
            ui,
            &painter,
            x,
            rect.center().y,
            &glyph.to_string(),
            &icon_font,
            color,
        );
        x += gap;
    }
    x += paint_text(ui, &painter, x, rect.center().y, &name, &font, color);
    if !suffix.is_empty() {
        paint_text(ui, &painter, x, rect.center().y, suffix, &font, color);
    }
    response
}

fn paint_text(
    ui: &egui::Ui,
    painter: &egui::Painter,
    x: f32,
    center_y: f32,
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(text.to_owned(), font.clone(), color));
    let width = galley.size().x;
    painter.galley(
        egui::pos2(x, center_y - galley.size().y * 0.5),
        galley,
        color,
    );
    width
}

fn glyph_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.ctx().fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
    })
}

fn show_trigger(ui: &mut egui::Ui, props: &BranchPickerProps<'_>) -> egui::Response {
    let width = props.width.min(ui.available_width()).max(40.0);
    let height = ui.spacing().interact_size.y;
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let response = ui
        .interact(
            rect,
            ui.make_persistent_id(props.id_salt),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = if props.selected.is_empty() {
        response
    } else if let Some(hint) =
        super::branch_mark::BranchMark::of(props.selected, props.remote_tips).hover()
    {
        response.on_hover_text(format!("{}\n{hint}", props.selected))
    } else {
        response.on_hover_text(props.selected)
    };
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );

    let pad_x = 6.0;
    let caret_w = 12.0;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mark = super::branch_mark::BranchMark::of(props.selected, props.remote_tips);
    let icon = super::branch_mark::branch_icon(mark, font.size);
    let icon_advance = icon.as_ref().map_or(0.0, |(glyph, icon_font)| {
        glyph_width(ui, &glyph.to_string(), icon_font) + 4.0
    });
    let text_left = rect.left() + pad_x + icon_advance;
    let text_right = (rect.right() - pad_x - caret_w - 4.0).max(text_left);
    let text_budget = (text_right - text_left).max(0.0);
    let fitted = super::commits::truncate_single_line(ui, props.selected, &font, text_budget);
    let galley = ui
        .ctx()
        .fonts_mut(|fonts| fonts.layout_no_wrap(fitted, font, visuals.text_color()));
    let clip = rect.intersect(ui.clip_rect());
    let painter = ui.painter_at(clip);
    if let Some((glyph, icon_font)) = icon {
        let icon_galley = ui.ctx().fonts_mut(|fonts| {
            fonts.layout_no_wrap(glyph.to_string(), icon_font, visuals.text_color())
        });
        painter.galley(
            egui::pos2(
                rect.left() + pad_x,
                rect.center().y - icon_galley.size().y * 0.5,
            ),
            icon_galley,
            visuals.text_color(),
        );
    }
    painter.galley(
        egui::pos2(text_left, rect.center().y - galley.size().y * 0.5),
        galley,
        visuals.text_color(),
    );

    let (caret_text, caret_font) = match super::kit::phosphor_icon("caret-down") {
        Some((glyph, mut icon_font)) => {
            icon_font.size = 12.0;
            (glyph.to_string(), icon_font)
        }
        None => ("▾".to_owned(), egui::TextStyle::Small.resolve(ui.style())),
    };
    let caret_galley = ui.ctx().fonts_mut(|fonts| {
        fonts.layout_no_wrap(caret_text, caret_font, ui.visuals().weak_text_color())
    });
    painter.galley(
        egui::pos2(
            rect.right() - pad_x - caret_galley.size().x,
            rect.center().y - caret_galley.size().y * 0.5,
        ),
        caret_galley,
        ui.visuals().weak_text_color(),
    );

    response
}

#[cfg(test)]
mod tests {
    use super::BranchPickerProps;
    use super::filter_branches;

    #[test]
    fn filter_branches_ranks_exact_prefix_segment_and_multi_term_matches() {
        let branches: Vec<String> = [
            "main",
            "feature/git-commits",
            "feature/commits-split",
            "fix/commits-overflow",
            "commits",
            "release/2026-12",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        assert_eq!(filter_branches(&branches, "").len(), branches.len());
        assert_eq!(
            filter_branches(&branches, "commits"),
            vec![
                "commits",
                "feature/commits-split",
                "fix/commits-overflow",
                "feature/git-commits",
            ]
        );
        assert_eq!(
            filter_branches(&branches, "FEAT split"),
            vec!["feature/commits-split"]
        );
        assert_eq!(filter_branches(&branches, "no-match"), Vec::<&str>::new());
    }

    #[test]
    fn typing_and_pressing_enter_selects_filtered_branch() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let branches: Vec<String> = ["main", "feature/alpha", "feature/beta", "fix/gamma"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let props = BranchPickerProps {
            id_salt: "test-branch-picker",
            branches: &branches,
            remote_tips: &[],
            selected: "main",
            checked_out: Some("main"),
            width: 200.0,
            hint: "Filter branches...",
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0));

        // Frame 1: paint closed trigger and locate it.
        let mut trigger_pos = None;
        let first = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        for clipped in &first.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "main"
            {
                trigger_pos = Some(text.galley.rect.translate(text.pos.to_vec2()).center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = trigger_pos.expect("branch trigger should paint");

        // Frames 2-3: click trigger to open popup.
        for pressed in [true, false] {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    let _ = super::show(ui, &props);
                },
            );
            output.drop_without_applying_deltas();
        }

        // Frame 4: popup opens and focuses the search input.
        let open_frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        open_frame.drop_without_applying_deltas();

        // Frame 5: type "beta" into the search input.
        let type_frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Text("beta".to_owned())],
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        type_frame.drop_without_applying_deltas();

        // Frame 6: press Enter to pick the filtered branch.
        let mut picked = None;
        let enter_frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                picked = super::show(ui, &props);
            },
        );
        enter_frame.drop_without_applying_deltas();
        assert_eq!(picked.as_deref(), Some("feature/beta"));
    }

    #[test]
    fn branch_rows_are_left_aligned_and_remote_rows_show_a_host_icon() {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        crate::ui::kit::install_fonts(&ctx);
        let branches: Vec<String> = [
            "ab",
            "feature/alpha-long-name",
            "origin/main",
            "upstream/topic",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let tips = vec![
            crate::git::RemoteTip {
                name: "origin/main".to_owned(),
                host: "github.com".to_owned(),
            },
            crate::git::RemoteTip {
                name: "upstream/topic".to_owned(),
                host: "gitlab.com".to_owned(),
            },
        ];
        let props = BranchPickerProps {
            id_salt: "align-branch-picker",
            branches: &branches,
            remote_tips: &tips,
            selected: "zz",
            checked_out: None,
            width: 280.0,
            hint: "Filter branches...",
        };
        let rects = open_branch_rows(&ctx, &props);
        let short = row_rect(&rects, "ab");
        let long = row_rect(&rects, "feature/alpha-long-name");
        assert!(
            (short.left() - long.left()).abs() < 1.0,
            "local names share a left edge, short {short:?} long {long:?}"
        );
        let (github, _) = crate::ui::kit::phosphor_icon("github-logo").expect("github icon");
        let (cloud, _) = crate::ui::kit::phosphor_icon("cloud").expect("cloud icon");
        let origin = row_rect(&rects, "origin/main");
        let github_icon = icon_on_row(&rects, &github.to_string(), origin.center().y);
        assert!(
            origin.left() > github_icon.left(),
            "name follows the GitHub icon"
        );
        assert!(
            (origin.left() - github_icon.right()).abs() < 8.0,
            "GitHub icon sits against the name, icon {github_icon:?} name {origin:?}"
        );
        let upstream = row_rect(&rects, "upstream/topic");
        let cloud_icon = icon_on_row(&rects, &cloud.to_string(), upstream.center().y);
        assert!(
            (upstream.left() - cloud_icon.right()).abs() < 8.0,
            "other remotes use the cloud icon, icon {cloud_icon:?} name {upstream:?}"
        );
    }

    fn open_branch_rows(
        ctx: &egui::Context,
        props: &BranchPickerProps<'_>,
    ) -> Vec<(String, egui::Rect)> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 480.0));
        let mut trigger = None;
        let first = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, props);
            },
        );
        for clipped in &first.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "zz"
            {
                trigger = Some(text.galley.rect.translate(text.pos.to_vec2()).center());
            }
        }
        first.drop_without_applying_deltas();
        let pos = trigger.expect("trigger paints the selected name");
        for pressed in [true, false] {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    let _ = super::show(ui, props);
                },
            )
            .drop_without_applying_deltas();
        }
        let open = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, props);
            },
        );
        let rects = text_rects(&open);
        open.drop_without_applying_deltas();
        rects
    }

    fn text_rects(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
        let mut rects = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                rects.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                ));
            }
        }
        rects
    }

    fn row_rect(rects: &[(String, egui::Rect)], label: &str) -> egui::Rect {
        let Some((_, rect)) = rects.iter().find(|(text, _)| text == label) else {
            panic!("{label} should be painted");
        };
        *rect
    }

    fn icon_on_row(rects: &[(String, egui::Rect)], glyph: &str, y: f32) -> egui::Rect {
        let Some((_, rect)) = rects
            .iter()
            .find(|(text, rect)| text == glyph && (rect.center().y - y).abs() < 6.0)
        else {
            panic!("icon {glyph:?} should sit on the row at y {y}");
        };
        *rect
    }
}
