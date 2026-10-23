//! Back and Forward split buttons, then one label per tab. Navigation is app code.

/// What the strip shows. Labels are already formatted by the host.
pub(in crate::ui) struct TabBarProps<'a> {
    pub tabs: &'a [String],
    pub active: usize,
    pub can_back: bool,
    pub can_forward: bool,
    /// Earlier views in this tab, newest first, for the Back menu.
    pub earlier: &'a [String],
    /// Later views in this tab, for the Forward menu.
    pub later: &'a [String],
}

/// Tab and history labels for a strip, owned so the props can borrow them.
pub(in crate::ui) struct TabBarLabels {
    tabs: Vec<String>,
    earlier: Vec<String>,
    later: Vec<String>,
}

impl TabBarLabels {
    pub(in crate::ui) fn of(strip: &crate::shell::TabStrip) -> Self {
        Self {
            tabs: strip
                .tabs()
                .iter()
                .map(|tab| crate::shell::tab_label(&tab.view))
                .collect(),
            earlier: strip
                .earlier()
                .iter()
                .map(crate::shell::history_label)
                .collect(),
            later: strip
                .later()
                .iter()
                .map(crate::shell::history_label)
                .collect(),
        }
    }

    pub(in crate::ui) fn props<'a>(&'a self, strip: &crate::shell::TabStrip) -> TabBarProps<'a> {
        TabBarProps {
            tabs: &self.tabs,
            active: strip.active_index(),
            can_back: strip.can_back(),
            can_forward: strip.can_forward(),
            earlier: &self.earlier,
            later: &self.later,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TabBarEvent {
    Back,
    Forward,
    Earlier(usize),
    Later(usize),
    Select(usize),
    Close(usize),
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &TabBarProps<'_>) -> Option<TabBarEvent> {
    let mut event = None;
    ui.horizontal_wrapped(|ui| {
        history_controls(ui, props, &mut event);
        let count = props.tabs.len();
        for (index, label) in props.tabs.iter().enumerate() {
            ui.push_id(index, |ui| {
                if ui
                    .selectable_label(index == props.active, label)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    event = Some(TabBarEvent::Select(index));
                }
                if count > 1 && ui.small_button("×").on_hover_text("Close tab").clicked() {
                    event = Some(TabBarEvent::Close(index));
                }
            });
        }
    });
    event
}

/// Back and Forward, each painted as one split button. The gap is only between the two groups.
fn history_controls(ui: &mut egui::Ui, props: &TabBarProps<'_>, event: &mut Option<TabBarEvent>) {
    let height = ui.spacing().interact_size.y;
    let radius = ui.visuals().widgets.inactive.corner_radius.nw;
    let gap = ui.spacing().item_spacing.x;
    let probe = history_splits(egui::Pos2::ZERO, height, radius, gap);
    let size = probe.back.bounds().union(probe.forward.bounds()).size();
    let (_, rect) = ui.allocate_space(size);
    let row = history_splits(rect.min, height, radius, gap);
    show_split(ui, props, event, HistorySide::Back, row.back);
    show_split(ui, props, event, HistorySide::Forward, row.forward);
}

fn show_split(
    ui: &mut egui::Ui,
    props: &TabBarProps<'_>,
    event: &mut Option<TabBarEvent>,
    side: HistorySide,
    split: HistorySplit,
) {
    let (icon, fallback, step_tip, menu_tip, step_enabled, labels) = match side {
        HistorySide::Back => (
            "arrow-left",
            "Back",
            "Back in this tab",
            "Earlier views",
            props.can_back,
            props.earlier,
        ),
        HistorySide::Forward => (
            "arrow-right",
            "Forward",
            "Forward in this tab",
            "Later views",
            props.can_forward,
            props.later,
        ),
    };
    let menu_enabled = !labels.is_empty();
    let step_sense = if step_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let menu_sense = if menu_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let key = side_key(side);
    let mut step = ui.interact(split.step, ui.make_persistent_id((key, "step")), step_sense);
    let mut menu = ui.interact(split.menu, ui.make_persistent_id((key, "menu")), menu_sense);
    if step_enabled {
        step = step.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if menu_enabled {
        menu = menu.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    step = step.on_hover_text(step_tip);
    menu = menu.on_hover_text(menu_tip);
    paint_split(
        ui,
        &SplitPaint {
            split,
            step: &step,
            menu: &menu,
            step_enabled,
            menu_enabled,
            icon,
            fallback,
        },
    );
    if step_enabled && step.clicked() {
        *event = Some(match side {
            HistorySide::Back => TabBarEvent::Back,
            HistorySide::Forward => TabBarEvent::Forward,
        });
    }
    egui::Popup::menu(&menu).show(|ui| {
        ui.set_min_width(220.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .show(ui, |ui| {
                for (index, label) in labels.iter().enumerate() {
                    if ui
                        .button(label)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *event = Some(match side {
                            HistorySide::Back => TabBarEvent::Earlier(index),
                            HistorySide::Forward => TabBarEvent::Later(index),
                        });
                    }
                }
            });
    });
}

#[derive(Clone, Copy)]
enum HistorySide {
    Back,
    Forward,
}

fn side_key(side: HistorySide) -> &'static str {
    match side {
        HistorySide::Back => "back",
        HistorySide::Forward => "forward",
    }
}

/// One history group: a wider step segment and a narrower menu segment that share an edge.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HistorySplit {
    step: egui::Rect,
    menu: egui::Rect,
    outer_radius: u8,
    inner_radius: u8,
}

impl HistorySplit {
    fn bounds(self) -> egui::Rect {
        self.step.union(self.menu)
    }
}

/// Back, then a gap, then Forward. Nothing is inserted inside either pair.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HistorySplitRow {
    back: HistorySplit,
    forward: HistorySplit,
    gap: f32,
}

fn segment_widths(height: f32) -> (f32, f32) {
    let step = height + 10.0;
    let menu = (height * 0.75).min(step * 0.6);
    (step, menu)
}

fn split_pair(origin: egui::Pos2, height: f32, outer_radius: u8) -> HistorySplit {
    let (step_w, menu_w) = segment_widths(height);
    let step = egui::Rect::from_min_size(origin, egui::vec2(step_w, height));
    let menu =
        egui::Rect::from_min_size(egui::pos2(step.max.x, origin.y), egui::vec2(menu_w, height));
    let limit = (height / 2.0).min(menu_w / 2.0).floor().max(0.0) as u8;
    HistorySplit {
        step,
        menu,
        outer_radius: outer_radius.min(limit),
        inner_radius: 0,
    }
}

fn history_splits(origin: egui::Pos2, height: f32, outer_radius: u8, gap: f32) -> HistorySplitRow {
    let back = split_pair(origin, height, outer_radius);
    let forward = split_pair(
        egui::pos2(back.menu.max.x + gap, origin.y),
        height,
        outer_radius,
    );
    HistorySplitRow { back, forward, gap }
}

fn segment_corners(split: HistorySplit, left: bool) -> egui::CornerRadius {
    if left {
        egui::CornerRadius {
            nw: split.outer_radius,
            ne: split.inner_radius,
            sw: split.outer_radius,
            se: split.inner_radius,
        }
    } else {
        egui::CornerRadius {
            nw: split.inner_radius,
            ne: split.outer_radius,
            sw: split.inner_radius,
            se: split.outer_radius,
        }
    }
}

fn segment_fill(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> egui::Color32 {
    if enabled {
        ui.style().interact(response).weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    }
}

fn mark_color(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> egui::Color32 {
    if enabled {
        ui.style().interact(response).fg_stroke.color
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    }
}

fn split_stroke(ui: &egui::Ui, hot: bool) -> egui::Stroke {
    let color = if hot {
        ui.visuals().widgets.hovered.bg_stroke.color
    } else {
        let fill = ui.visuals().widgets.inactive.weak_bg_fill;
        let quiet = ui.visuals().widgets.noninteractive.fg_stroke.color;
        egui::Color32::from_rgb(
            u16::midpoint(u16::from(fill.r()), u16::from(quiet.r())) as u8,
            u16::midpoint(u16::from(fill.g()), u16::from(quiet.g())) as u8,
            u16::midpoint(u16::from(fill.b()), u16::from(quiet.b())) as u8,
        )
    };
    egui::Stroke::new(1.0, color)
}

struct SplitPaint<'a> {
    split: HistorySplit,
    step: &'a egui::Response,
    menu: &'a egui::Response,
    step_enabled: bool,
    menu_enabled: bool,
    icon: &'a str,
    fallback: &'a str,
}

/// Stock buttons each own a rounded frame, so this pair is one rect with two click regions.
fn paint_split(ui: &egui::Ui, paint: &SplitPaint<'_>) {
    let split = paint.split;
    let step = paint.step;
    let menu = paint.menu;
    let step_enabled = paint.step_enabled;
    let menu_enabled = paint.menu_enabled;
    let icon = paint.icon;
    let fallback = paint.fallback;
    let painter = ui.painter();
    let bounds = split.bounds();
    let outline = egui::CornerRadius::same(split.outer_radius);
    painter.rect(
        bounds,
        outline,
        ui.visuals().widgets.inactive.weak_bg_fill,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    if step_enabled && (step.hovered() || step.is_pointer_button_down_on()) {
        painter.rect(
            split.step,
            segment_corners(split, true),
            segment_fill(ui, step, true),
            egui::Stroke::NONE,
            egui::StrokeKind::Inside,
        );
    }
    if menu_enabled && (menu.hovered() || menu.is_pointer_button_down_on()) {
        painter.rect(
            split.menu,
            segment_corners(split, false),
            segment_fill(ui, menu, true),
            egui::Stroke::NONE,
            egui::StrokeKind::Inside,
        );
    }
    let hot = (step_enabled && step.hovered()) || (menu_enabled && menu.hovered());
    let stroke = split_stroke(ui, hot);
    let seam = split.step.max.x;
    let inset = stroke.width;
    painter.line_segment(
        [
            egui::pos2(seam, bounds.min.y + inset),
            egui::pos2(seam, bounds.max.y - inset),
        ],
        stroke,
    );
    painter.rect(
        bounds,
        outline,
        egui::Color32::TRANSPARENT,
        stroke,
        egui::StrokeKind::Inside,
    );
    paint_mark(
        ui,
        split.step,
        icon,
        fallback,
        16.0,
        mark_color(ui, step, step_enabled),
    );
    paint_mark(
        ui,
        split.menu,
        "caret-down",
        "",
        11.0,
        mark_color(ui, menu, menu_enabled),
    );
}

fn paint_mark(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: &str,
    fallback: &str,
    size: f32,
    color: egui::Color32,
) {
    let painter = ui.painter();
    match crate::ui::kit::phosphor_icon(icon) {
        Some((glyph, mut font)) => {
            font.size = size;
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                font,
                color,
            );
        }
        None if icon == "caret-down" => {
            let tri = egui::Rect::from_center_size(rect.center(), egui::vec2(8.0, 5.0));
            painter.add(egui::Shape::rotated_triangle(tri, 0.0, color));
        }
        None => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                fallback,
                egui::FontId::proportional(size),
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn history_controls_are_two_split_groups() {
        let row = super::history_splits(egui::pos2(4.0, 8.0), 20.0, 6, 8.0);
        assert!(row.gap > 0.0);
        for split in [row.back, row.forward] {
            assert!(split.menu.width() < split.step.width());
            assert_eq!(split.step.height(), split.menu.height());
            assert_eq!(split.step.max.x, split.menu.min.x);
            assert_eq!(split.inner_radius, 0);
            assert!(split.outer_radius > 0);
            let left = super::segment_corners(split, true);
            let right = super::segment_corners(split, false);
            assert_eq!(left.ne, 0);
            assert_eq!(left.se, 0);
            assert_eq!(left.nw, split.outer_radius);
            assert_eq!(right.nw, 0);
            assert_eq!(right.sw, 0);
            assert_eq!(right.ne, split.outer_radius);
        }
        assert_eq!(row.forward.step.min.x - row.back.menu.max.x, row.gap);
        assert!(row.back.bounds().max.x < row.forward.bounds().min.x);
    }
}
