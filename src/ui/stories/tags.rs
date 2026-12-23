//! Storybook tag badges and the exact search terms they toggle.
use super::{Story, StoryState};
use crate::ui::appearance::Shade;
use egui::Color32;

pub(super) const STORY: Story = Story {
    folder: "",
    tags: &["search", "tags"],
    group: "Foundations",
    name: "Tag badges",
    make: || {
        Box::new(Badges {
            tags: catalog(&super::all()),
            query: String::new(),
            pills: Vec::new(),
        })
    },
};

struct Badges {
    tags: Vec<&'static str>,
    query: String,
    pills: Vec<&'static str>,
}

impl StoryState for Badges {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Click badges to try a search here. Click again to remove a tag.");
        input(ui, &mut self.query, &mut self.pills, &self.tags);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &tag in &self.tags {
                    if badge(ui, tag).clicked() {
                        toggle(&mut self.query, &mut self.pills, tag);
                    }
                }
            });
        });
    }
}

pub(super) fn catalog(stories: &[Story]) -> Vec<&'static str> {
    let mut tags: Vec<_> = stories
        .iter()
        .flat_map(|s| s.tags.iter().copied())
        .collect();
    tags.sort_unstable();
    tags.dedup();
    tags
}

#[derive(Clone, Copy)]
pub(super) struct Tone {
    pub name: &'static str,
    pub ink: Color32,
    pub fill: Color32,
}

pub(super) fn palette(shade: Shade) -> [Tone; 8] {
    // Pair each hue with a quiet surface and contrasting text in both themes.
    let rgb = |hex: u32| {
        let [_, r, g, b] = hex.to_be_bytes();
        Color32::from_rgb(r, g, b)
    };
    let tone = |name, light_ink, light_fill, dark_ink, dark_fill| {
        let (ink, fill) = if shade == Shade::Dark {
            (dark_ink, dark_fill)
        } else {
            (light_ink, light_fill)
        };
        Tone {
            name,
            ink: rgb(ink),
            fill: rgb(fill),
        }
    };
    [
        tone("Iris", 0x51_43_a2, 0xed_ea_ff, 0xc0_b5_ff, 0x33_2e_50),
        tone("Ocean", 0x24_59_a0, 0xe3_ef_ff, 0x98_c7_ff, 0x20_37_50),
        tone("Apricot", 0x93_43_1d, 0xfc_eb_dd, 0xff_bd_94, 0x48_2f_25),
        tone("Rose", 0x9c_38_5a, 0xfc_e7_ef, 0xff_ac_c9, 0x49_29_3a),
        tone("Honey", 0x78_50_0d, 0xfb_f0_d2, 0xf4_ce_83, 0x43_35_1e),
        tone("Sage", 0x35_63_3c, 0xe4_f3_e4, 0xa5_dc_a4, 0x27_3e_2d),
        tone("Orchid", 0x80_41_96, 0xf6_e9_fb, 0xe2_af_f8, 0x41_2b_49),
        tone("Lagoon", 0x07_65_5d, 0xdc_f4_ef, 0x80_de_cc, 0x1b_3d_39),
    ]
}

// Match the catalog's case-insensitive exact filters, independent of registration order.
fn color(tag: &str, shade: Shade) -> Tone {
    let hash = tag.bytes().fold(0_usize, |h, b| {
        h.wrapping_mul(31)
            .wrapping_add(usize::from(b.to_ascii_lowercase()))
    });
    let colors = palette(shade);
    colors[hash % colors.len()]
}

fn suggestion(tag: &str, shade: Shade) -> egui::RichText {
    let tone = color(tag, shade);
    egui::RichText::new(format!("#{tag}"))
        .color(tone.ink)
        .background_color(tone.fill)
}

pub(super) fn badge(ui: &mut egui::Ui, tag: &str) -> egui::Response {
    let tone = color(tag, Shade::current(ui));
    let text = egui::RichText::new(format!("#{tag}"))
        .size(11.5)
        .color(tone.ink);
    ui.add(
        egui::Button::new(text)
            .fill(tone.fill)
            .corner_radius(6.)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(format!("Toggle #{tag} filter"))
}

fn layout_query(
    ui: &egui::Ui,
    text: &dyn egui::TextBuffer,
    _: f32,
) -> std::sync::Arc<egui::Galley> {
    let plain = egui::TextFormat::simple(
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    if !text.as_str().contains('#') {
        return ui
            .painter()
            .layout_no_wrap(text.as_str().to_owned(), plain.font_id, plain.color);
    }
    let mut job = egui::text::LayoutJob {
        break_on_newline: false,
        ..Default::default()
    };
    // Preserve the original text, including whitespace, so cursor offsets stay exact.
    for part in text.as_str().split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        if let Some(tag) = word.strip_prefix('#').filter(|t| !t.is_empty()) {
            let tone = color(tag, Shade::current(ui));
            job.append(
                word,
                0.,
                egui::TextFormat {
                    color: tone.ink,
                    background: tone.fill,
                    ..plain.clone()
                },
            );
            if word.len() < part.len() {
                job.append(&part[word.len()..], 0., plain.clone());
            }
        } else {
            job.append(part, 0., plain.clone());
        }
    }
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

pub(super) fn toggle(text: &mut String, pills: &mut Vec<&'static str>, tag: &'static str) {
    let token = format!("#{tag}");
    if text
        .split_whitespace()
        .any(|t| t.eq_ignore_ascii_case(&token))
    {
        *text = text
            .split_whitespace()
            .filter(|t| !t.eq_ignore_ascii_case(&token))
            .collect::<Vec<_>>()
            .join(" ");
        pills.retain(|t| *t != tag);
    } else if let Some(index) = pills.iter().position(|t| *t == tag) {
        pills.remove(index);
    } else {
        pills.push(tag);
    }
}

pub(super) fn input(
    ui: &mut egui::Ui,
    text: &mut String,
    pills: &mut Vec<&'static str>,
    tags: &[&'static str],
) -> bool {
    let id = ui.make_persistent_id("catalog-search");
    let focused = ui.memory(|m| m.had_focus_last_frame(id));
    let stroke = if focused {
        ui.visuals().selection.stroke.color
    } else {
        Color32::TRANSPARENT
    };
    egui::Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke((1., stroke))
        .corner_radius(6.)
        .inner_margin(egui::Margin::symmetric(5, 3))
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 20.;
            ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 20.),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    let mut remove = None;
                    if focused
                        && text.is_empty()
                        && !pills.is_empty()
                        && ui.input_mut(|i| {
                            i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
                        })
                    {
                        remove = pills.last().copied();
                    }
                    for &tag in pills.iter() {
                        if remove_pill(ui, tag) {
                            remove = Some(tag);
                        }
                    }
                    if ui.available_size_before_wrap().x < 64. {
                        ui.end_row();
                    }
                    let edited = edit(ui, id, text, pills, tags);
                    // Losing focus may commit a duplicate at the caret. Remove it last.
                    if let Some(tag) = remove {
                        pills.retain(|&pill| pill != tag);
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                    edited || remove.is_some()
                },
            )
            .inner
        })
        .inner
}

fn remove_pill(ui: &mut egui::Ui, tag: &str) -> bool {
    let tone = color(tag, Shade::current(ui));
    let label = egui::RichText::new(format!("#{tag}  ×"))
        .size(12.)
        .color(tone.ink);
    ui.add(
        egui::Button::new(label)
            .fill(tone.fill)
            .corner_radius(12.)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(format!("Remove #{tag}"))
    .clicked()
}

// Keep a shorter tag editable when it could still become a longer catalog tag.
fn has_longer_match(tags: &[&str], tag: &str) -> bool {
    tags.iter()
        .any(|other| other.len() > tag.len() && other.starts_with(tag))
}

// Move completed catalog tokens out of the editable text. Count cursor positions
// in characters, including when a pasted query contains Unicode before a tag.
fn commit(
    ui: &egui::Ui,
    id: egui::Id,
    text: &mut String,
    pills: &mut Vec<&'static str>,
    tags: &[&'static str],
    response: &egui::Response,
) -> bool {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let mut cursor = state.cursor.char_range().map_or(0, |r| r.primary.index.0);
    let mut remaining = String::new();
    let mut offset = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let count = part.chars().count();
        if let Some(name) = word.strip_prefix('#')
            && let Some(&tag) = tags.iter().find(|t| t.eq_ignore_ascii_case(name))
            && (word.len() < part.len() || response.lost_focus() || !has_longer_match(tags, tag))
        {
            if !pills.contains(&tag) {
                pills.push(tag);
            }
            cursor -= cursor.saturating_sub(offset).min(count);
        } else {
            remaining.push_str(part);
            offset += count;
        }
    }
    // A space typed just after an automatic match is a separator, not a search term.
    if !pills.is_empty() && remaining.trim().is_empty() {
        remaining.clear();
        cursor = 0;
    }
    if remaining.len() == text.len() {
        return false;
    }
    *text = remaining;
    state
        .cursor
        .set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
    state.store(ui.ctx(), id);
    ui.ctx().request_repaint();
    true
}

fn edit(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut String,
    pills: &mut Vec<&'static str>,
    tags: &[&'static str],
) -> bool {
    // Keep Escape as a one-step reset. Letting the popup consume it
    // suppresses that same prefix on the next search.
    let escape = ui.memory(|m| m.had_focus_last_frame(id))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escape {
        text.clear();
        pills.clear();
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    let shade = Shade::current(ui);
    let search = egui::CompletionPopup::new(id)
        .align(egui::emath::RectAlign::BOTTOM_START)
        .show(
            ui,
            egui::TextEdit::singleline(text)
                .layouter(&mut layout_query)
                .frame(egui::Frame::NONE)
                .hint_text(if pills.is_empty() {
                    "Search stories, folders and tags"
                } else {
                    ""
                })
                .margin(egui::Margin::symmetric(2, 1))
                .desired_width(ui.available_size_before_wrap().x),
            |query| {
                let Some(prefix) = query.word.strip_prefix('#') else {
                    return vec![];
                };
                // Only complete at a word boundary so we never insert into a tag's suffix.
                let next = query.text.chars().nth(query.word_range.end.0);
                if next.is_some_and(|c| !c.is_whitespace()) {
                    return vec![];
                }
                let prefix = prefix.to_ascii_lowercase();
                // An exact, unambiguous match becomes a pill in this pass.
                if tags.contains(&prefix.as_str()) && !has_longer_match(tags, &prefix) {
                    return vec![];
                }
                let suffix = if next.is_none() { " " } else { "" };
                tags.iter()
                    .filter(|tag| tag.starts_with(&prefix))
                    .map(|tag| {
                        egui::Suggestion::new(format!("#{tag}{suffix}"))
                            .content(suggestion(tag, shade))
                    })
                    .collect()
            },
        );
    // egui routes Tab before drawing the next frame. Lock it as soon as
    // suggestions appear, and release it immediately after acceptance.
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            id,
            egui::EventFilter {
                tab: search.is_open,
                escape: search.is_open,
                horizontal_arrows: true,
                vertical_arrows: search.is_open,
            },
        );
    });
    let response = search.text_edit.response;
    let edited = response.changed() || escape || search.accepted.is_some();
    // Preview shortcuts also read raw key presses while editing.
    if response.has_focus() || response.lost_focus() {
        ui.input_mut(|input| {
            input
                .events
                .retain(|event| !matches!(event, egui::Event::Key { .. } | egui::Event::Text(_)));
        });
    }
    let committed =
        (edited || response.lost_focus()) && commit(ui, id, text, pills, tags, &response);
    edited || committed
}
