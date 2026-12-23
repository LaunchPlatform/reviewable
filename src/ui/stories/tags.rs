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
        })
    },
};

struct Badges {
    tags: Vec<&'static str>,
    query: String,
}

impl StoryState for Badges {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Click badges to try a search here. Click again to remove a tag.");
        ui.add(egui::TextEdit::singleline(&mut self.query).layouter(&mut layout_query));
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &tag in &self.tags {
                    if badge(ui, tag).clicked() {
                        toggle(&mut self.query, tag);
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

pub(super) fn suggestion(tag: &str, shade: Shade) -> egui::RichText {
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

pub(super) fn layout_query(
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

pub(super) fn toggle(query: &mut String, tag: &str) {
    let token = format!("#{tag}");
    let mut terms: Vec<_> = query.split_whitespace().collect();
    let count = terms.len();
    terms.retain(|term| !term.eq_ignore_ascii_case(&token));
    if terms.len() == count {
        terms.push(&token);
    }
    *query = terms.join(" ");
    if !query.is_empty() {
        query.push(' ');
    }
}
