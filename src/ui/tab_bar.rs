//! Back and Forward split buttons, then one tab per open file.
//!
//! The active tab uses the page color and has no bottom edge, so it reads as
//! the page itself. Inactive tabs stay in the strip above that edge.

use super::kit::{interaction, menu_button, menu_item};
use super::page_icon::PageIcon;
use crate::shell::ViewSnapshot;

/// What the strip shows. History rows are formatted when their menu opens.
pub(in crate::ui) struct TabBarProps<'a> {
    pub entries: &'a [crate::shell::TabState],
    pub tabs: &'a [String],
    pub icons: &'a [Option<PageIcon>],
    pub active: usize,
    pub can_back: bool,
    pub can_forward: bool,
    /// Earlier views in this tab, newest first, for the Back menu.
    pub earlier: &'a [ViewSnapshot],
    /// Later views in this tab, for the Forward menu.
    pub later: &'a [ViewSnapshot],
}

/// Tab labels and history snapshots for a strip, owned so the props can borrow them.
pub(in crate::ui) struct TabBarLabels {
    tabs: Vec<String>,
    icons: Vec<Option<PageIcon>>,
    earlier: Vec<ViewSnapshot>,
    later: Vec<ViewSnapshot>,
}

impl TabBarLabels {
    pub(in crate::ui) fn of(strip: &crate::shell::TabStrip) -> Self {
        Self {
            icons: strip
                .tabs()
                .iter()
                .map(|tab| PageIcon::of(&tab.view))
                .collect(),
            tabs: strip
                .tabs()
                .iter()
                .map(|tab| crate::shell::tab_label(&tab.view))
                .collect(),
            earlier: strip.earlier(),
            later: strip.later(),
        }
    }

    pub(in crate::ui) fn props<'a>(&'a self, strip: &'a crate::shell::TabStrip) -> TabBarProps<'a> {
        TabBarProps {
            entries: strip.tabs(),
            tabs: &self.tabs,
            icons: &self.icons,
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
    Move(u64, u64),
    Select(usize),
    Close(usize),
    Menu(u64, TabAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TabAction {
    OpenPull,
    OpenPullNewTab,
    Duplicate,
    Close,
    CloseOthers,
    CloseRight,
}

fn tab_menu(
    ui: &mut egui::Ui,
    entries: &[crate::shell::TabState],
    index: usize,
) -> Option<TabAction> {
    use crate::shell::{InternalPage, ViewKind};
    let view = &entries.get(index)?.view;
    if let Some(InternalPage::PullRequest(n)) = view.kind.workspace()
        && !matches!(view.kind, ViewKind::Internal(_))
    {
        let open = menu_button(ui, "git-pull-request", &format!("Open PR #{n}"));
        if open.middle_clicked() || open.clicked() && ui.input(|i| i.modifiers.command) {
            ui.close();
            return Some(TabAction::OpenPullNewTab);
        }
        if open.clicked() {
            ui.close();
            return Some(TabAction::OpenPull);
        }
    }
    if !view.path.is_empty() && menu_item(ui, "copy", "Copy relative path") {
        ui.ctx().copy_text(view.path.clone());
    }
    if view.pull.is_some()
        && !view.review.is_empty()
        && menu_item(ui, "git-commit", "Copy revision")
    {
        ui.ctx().copy_text(view.review.clone());
    }
    if menu_item(ui, "tabs", "Duplicate tab") {
        return Some(TabAction::Duplicate);
    }
    ui.separator();
    ui.add_enabled_ui(entries.len() > 1, |ui| {
        if menu_item(ui, "x", "Close tab") {
            return Some(TabAction::Close);
        }
        if menu_item(ui, "x-circle", "Close other tabs") {
            return Some(TabAction::CloseOthers);
        }
        ui.add_enabled_ui(index + 1 < entries.len(), |ui| {
            menu_item(ui, "arrow-line-right", "Close tabs to the right")
        })
        .inner
        .then_some(TabAction::CloseRight)
    })
    .inner
}

const ICON_SPACE: f32 = 26.;
const MIN_TEXT_WITH_ICON: f32 = 12.;
const TAB_H: f32 = 46.0;
const TAB_GAP: f32 = 4.0;
const TAB_PAD_X: f32 = 14.0;
const CLOSE_W: f32 = 22.0;
const CLOSE_GAP: f32 = 8.0;
const CLOSE_INSET: f32 = 8.0;
const STRIP_PAD_X: f32 = 10.0;
const TAB_RADIUS: u8 = 10;
const HISTORY_H: f32 = 30.;

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &TabBarProps<'_>) -> Option<TabBarEvent> {
    let mut event = None;
    let width = ui.available_width();
    let (strip, _) = ui.allocate_exact_size(egui::vec2(width, TAB_H), egui::Sense::hover());
    // The next row is the open file. Cancelling the gap lets the active tab sit on that page.
    ui.add_space(-ui.spacing().item_spacing.y);
    ui.painter().rect_filled(strip, 0.0, strip_fill(ui));

    let history_top = strip.center().y - HISTORY_H * 0.5;
    let history_rect = egui::Rect::from_min_max(
        egui::pos2(strip.left() + STRIP_PAD_X, history_top),
        egui::pos2(strip.right(), history_top + HISTORY_H),
    );
    let history_right = show_history(ui, history_rect, props, &mut event);
    let mut font = tab_font(ui);
    font.size = font.size.max(14.);
    let text_widths = measure_tabs(ui, props, &font);
    let close_button = if props.tabs.len() > 1 {
        CloseButton::Shown
    } else {
        CloseButton::Hidden
    };
    let slots = place_tabs(strip, history_right, &text_widths, close_button);
    let hits = collect_tab_hits(ui, &slots, props.entries, &mut event);

    for (index, slot) in slots.iter().enumerate() {
        if index != props.active && slot.rect.width() >= 1.0 {
            paint_inactive_tab(ui, slot.rect, hits[index].tab.hover);
        }
    }
    let stroke = seam_stroke(ui);
    ui.painter()
        .hline(strip.x_range(), strip.bottom() - stroke.width * 0.5, stroke);
    if props.active < slots.len() && slots[props.active].rect.width() >= 1.0 {
        paint_active_tab(ui, slots[props.active].rect);
    }
    for (index, (label, slot)) in props.tabs.iter().zip(&slots).enumerate() {
        if slot.rect.width() < 1.0 {
            continue;
        }
        let label_color = |hover| {
            if index == props.active {
                ui.visuals().strong_text_color()
            } else {
                ui.visuals()
                    .weak_text_color()
                    .lerp_to_gamma(ui.visuals().text_color(), 0.65 + 0.35 * hover)
            }
        };
        let color = label_color(hits[index].tab.hover);
        paint_tab_label(
            ui,
            slot,
            label,
            props.icons.get(index).and_then(Option::as_ref),
            &font,
            color,
        );
        if slot.rect.width() >= 20. && active_review(props.entries, props.active, index) {
            let dot = slot.rect.left_top() + egui::vec2(6., 7.);
            ui.painter()
                .circle_filled(dot, 2.5, ui.visuals().hyperlink_color);
        }
        if let Some(close) = slot.close {
            let hover = hits[index].close.hover;
            let color = label_color(hover);
            if hover > 0. {
                ui.painter()
                    .rect_filled(close, 4., color.gamma_multiply(0.14 * hover));
            }
            paint_mark(ui, close, "x", "×", 14.0, color);
        }
    }
    if let Some(from) = hits.iter().position(|hit| hit.dragging || hit.dropped) {
        let (to, marker) = drop_target(ui, strip, &slots, from)?;
        if hits[from].dropped {
            return Some(TabBarEvent::Move(
                props.entries.get(from)?.id,
                props.entries.get(to)?.id,
            ));
        }
        let accent = ui.visuals().hyperlink_color;
        ui.painter()
            .vline(marker, strip.y_range().shrink(5.), (3., accent));
    }
    for (index, hit) in hits.iter().enumerate() {
        if hit.close.clicked {
            event = Some(TabBarEvent::Close(index));
        } else if hit.tab.clicked {
            event = Some(TabBarEvent::Select(index));
        }
    }
    event
}

/// Keep targets stationary until release. Crossing a neighbor's midpoint
/// inserts on its far side, including when dragging across unequal widths.
fn drop_target(
    ui: &egui::Ui,
    strip: egui::Rect,
    slots: &[TabSlot],
    from: usize,
) -> Option<(usize, f32)> {
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let source = slots[from].rect;
    ui.painter().rect_filled(
        source,
        tab_radius(source),
        ui.visuals().hyperlink_color.gamma_multiply(0.14),
    );
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if !strip.contains(pos) || pos.x < slots[0].rect.left() - TAB_GAP {
        return None;
    }
    let boundary = slots.partition_point(|s| s.rect.center().x < pos.x);
    if boundary < from {
        Some((boundary, slots[boundary].rect.left() - TAB_GAP * 0.5))
    } else if boundary > from + 1 {
        let to = boundary - 1;
        Some((to, slots[to].rect.right() + TAB_GAP * 0.5))
    } else {
        None
    }
}

fn measure_tabs(ui: &egui::Ui, props: &TabBarProps<'_>, font: &egui::FontId) -> Vec<f32> {
    props
        .tabs
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let width = ui
                .painter()
                .layout_no_wrap(label.clone(), font.clone(), egui::Color32::WHITE)
                .rect
                .width();
            if props.icons.get(index).is_some_and(Option::is_some) {
                ICON_SPACE + width.max(MIN_TEXT_WITH_ICON)
            } else {
                width
            }
        })
        .collect()
}

fn show_history(
    ui: &mut egui::Ui,
    history_rect: egui::Rect,
    props: &TabBarProps<'_>,
    event: &mut Option<TabBarEvent>,
) -> f32 {
    let mut history_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("tab-history")
            .max_rect(history_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    history_ui.set_clip_rect(history_rect.intersect(history_ui.clip_rect()));
    history_controls(&mut history_ui, props, event);

    history_ui.min_rect().right()
}

fn active_review(entries: &[crate::shell::TabState], active: usize, index: usize) -> bool {
    let review = |i: usize| {
        let view = &entries.get(i)?.view;
        let crate::shell::InternalPage::PullRequest(n) = view.kind.workspace()? else {
            return None;
        };
        Some((n, view.pull.as_ref().map(|p| p.repository.as_str())))
    };
    review(active).is_some_and(|key| review(index) == Some(key))
}

fn collect_tab_hits(
    ui: &mut egui::Ui,
    slots: &[TabSlot],
    entries: &[crate::shell::TabState],
    event: &mut Option<TabBarEvent>,
) -> Vec<TabHit> {
    let mut hits = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        let entry = entries.get(index);
        let tab = ui
            .interact(
                slot.rect,
                ui.make_persistent_id(("tab", entry.map(|e| e.id).ok_or(index))),
                if slots.len() > 1 {
                    egui::Sense::click_and_drag()
                } else {
                    egui::Sense::click()
                },
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let tab = if let Some(entry) = entry {
            tab.context_menu(|ui| {
                if let Some(action) = tab_menu(ui, entries, index) {
                    *event = Some(TabBarEvent::Menu(entry.id, action));
                }
            });
            tab.on_hover_ui(|ui| {
                let view = &entry.view;
                if let (Some(crate::shell::InternalPage::PullRequest(n)), Some(pull)) =
                    (view.kind.workspace(), &view.pull)
                {
                    ui.strong(format!("PR #{n} · {}", pull.title));
                    ui.label(format!("{} · {}", pull.repository, pull.branch));
                    if !view.review.is_empty() {
                        ui.monospace(&view.review);
                    }
                }
                if view.path.is_empty() || view.pull.is_none() {
                    ui.label(crate::shell::tab_label(view));
                }
                if !view.path.is_empty() {
                    ui.monospace(&view.path);
                }
            })
        } else {
            tab
        };
        let close = slot.close.map(|rect| {
            ui.interact(rect, tab.id.with("close"), egui::Sense::click())
                .on_hover_text(format!(
                    "Close tab ({})",
                    super::shortcut::CommandKey::current(ui.ctx()).close_tab()
                ))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        });
        hits.push(TabHit {
            dragging: tab.dragged_by(egui::PointerButton::Primary),
            dropped: tab.drag_stopped_by(egui::PointerButton::Primary),
            tab: ButtonHit {
                hover: interaction(
                    ui,
                    tab.id,
                    (tab.hovered()
                        || tab.has_focus()
                        || close.as_ref().is_some_and(egui::Response::hovered))
                    .into(),
                ),
                clicked: tab.clicked(),
            },
            close: ButtonHit {
                hover: close.as_ref().map_or(0., |r| {
                    interaction(ui, r.id, (r.hovered() || r.has_focus()).into())
                }),
                clicked: (slots.len() > 1 && tab.middle_clicked())
                    || close
                        .as_ref()
                        .is_some_and(|button| button.clicked() || button.middle_clicked()),
            },
        });
    }
    hits
}

struct ButtonHit {
    hover: f32,
    clicked: bool,
}

struct TabHit {
    dragging: bool,
    dropped: bool,
    tab: ButtonHit,
    close: ButtonHit,
}

#[derive(Clone, Copy)]
enum CloseButton {
    Hidden,
    Shown,
}

#[derive(Clone, Copy)]
enum SegmentSide {
    Left,
    Right,
}

#[derive(Clone, Copy)]
enum ControlState {
    Disabled,
    Enabled,
}

struct TabSlot {
    rect: egui::Rect,
    close: Option<egui::Rect>,
    label: egui::Rangef,
}

fn tab_font(ui: &egui::Ui) -> egui::FontId {
    ui.style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .cloned()
        .unwrap_or_else(|| egui::FontId::proportional(13.0))
}

fn strip_fill(ui: &egui::Ui) -> egui::Color32 {
    ui.visuals().extreme_bg_color
}

fn page_fill(ui: &egui::Ui) -> egui::Color32 {
    ui.visuals().panel_fill
}

fn seam_stroke(ui: &egui::Ui) -> egui::Stroke {
    ui.visuals().widgets.noninteractive.bg_stroke
}

fn chrome_fill(ui: &egui::Ui) -> egui::Color32 {
    let strip = strip_fill(ui);
    let page = page_fill(ui);
    egui::Color32::from_rgb(
        u8::midpoint(strip.r(), page.r()),
        u8::midpoint(strip.g(), page.g()),
        u8::midpoint(strip.b(), page.b()),
    )
}

fn tab_radius(rect: egui::Rect) -> egui::CornerRadius {
    let limit = super::kit::clamped_u8((rect.width() * 0.5).min(f32::from(TAB_RADIUS)).floor());
    egui::CornerRadius {
        nw: limit,
        ne: limit,
        sw: 0,
        se: 0,
    }
}

/// Tabs are inset at the top and share the strip’s bottom edge.
///
/// Widths stay at the label size when the row has room. A narrow row shrinks them
/// together so the last tab still ends inside the strip.
fn place_tabs(
    strip: egui::Rect,
    after_x: f32,
    text_widths: &[f32],
    close_button: CloseButton,
) -> Vec<TabSlot> {
    let show_close = matches!(close_button, CloseButton::Shown);
    let count = text_widths.len();
    if count == 0 {
        return Vec::new();
    }
    let right_limit = strip.right() - STRIP_PAD_X;
    let left = (after_x + 12.).min(right_limit);
    let available = (right_limit - left).max(0.0);
    let close_extra = if show_close { CLOSE_GAP + CLOSE_W } else { 0.0 };
    let preferred: Vec<f32> = text_widths
        .iter()
        .map(|width| TAB_PAD_X + width + close_extra + TAB_PAD_X)
        .collect();
    let count_f = crate::count_f32(count);
    let gaps = TAB_GAP * crate::count_f32(count.saturating_sub(1));
    let preferred_sum = preferred.iter().copied().sum::<f32>() + gaps;
    let min_w = (TAB_PAD_X + close_extra + 24.0).max(48.0);
    let widths = if preferred_sum <= available {
        preferred
    } else {
        let min_sum = min_w * count_f + gaps;
        if available >= min_sum {
            let extra = available - min_sum;
            let flex = preferred
                .iter()
                .map(|width| (width - min_w).max(0.0))
                .sum::<f32>();
            preferred
                .iter()
                .map(|width| {
                    let room = (width - min_w).max(0.0);
                    let grow = if flex > 0.0 { room / flex * extra } else { 0.0 };
                    min_w + grow
                })
                .collect()
        } else {
            let each = ((available - gaps) / count_f).max(0.0);
            vec![each; count]
        }
    };
    let mut x = left;
    let mut slots = Vec::with_capacity(count);
    for width in widths {
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, strip.top() + 7.),
            egui::vec2(width, strip.height() - 7.),
        );
        // Preserve space for a recognizable label before offering a close target.
        let min_label = ICON_SPACE + MIN_TEXT_WITH_ICON;
        let close = (show_close && width >= TAB_PAD_X + min_label + close_extra + CLOSE_INSET)
            .then(|| {
                egui::Rect::from_center_size(
                    egui::pos2(rect.right() - CLOSE_INSET - CLOSE_W * 0.5, rect.center().y),
                    egui::vec2(CLOSE_W, CLOSE_W),
                )
            });
        let padding = if show_close && close.is_none() {
            6.
        } else {
            TAB_PAD_X
        };
        let label = egui::Rangef::new(
            rect.left() + padding,
            close.map_or(rect.right() - padding, |close| close.left() - CLOSE_GAP),
        );
        slots.push(TabSlot { rect, close, label });
        x += width + TAB_GAP;
    }
    slots
}

fn paint_inactive_tab(ui: &egui::Ui, rect: egui::Rect, hover: f32) {
    let radius = tab_radius(rect);
    ui.painter().rect_filled(rect, radius, chrome_fill(ui));
    if hover > 0. {
        ui.painter().rect_filled(
            rect,
            radius,
            ui.visuals()
                .widgets
                .hovered
                .weak_bg_fill
                .gamma_multiply(hover),
        );
    }
}

fn paint_active_tab(ui: &egui::Ui, rect: egui::Rect) {
    let radius = tab_radius(rect);
    let page = page_fill(ui);
    ui.painter().rect_filled(rect, radius, page);
    paint_open_rim(ui, rect);
    if rect.width() > 24. {
        let line =
            egui::Rect::from_x_y_ranges(rect.x_range().shrink(10.), rect.top()..=rect.top() + 2.);
        ui.painter()
            .rect_filled(line, 1., ui.visuals().hyperlink_color);
    }
    let inset = seam_stroke(ui).width;
    // The lip covers the strip's bottom rule and continues one pixel into the page.
    let lip = egui::Rect::from_min_max(
        egui::pos2(rect.left() + inset, rect.bottom() - inset),
        egui::pos2(rect.right() - inset, rect.bottom() + 1.0),
    );
    ui.painter().rect_filled(lip, 0.0, page);
}

fn paint_open_rim(ui: &egui::Ui, rect: egui::Rect) {
    let stroke = seam_stroke(ui);
    let clip = egui::Rect::from_min_max(
        rect.min - egui::vec2(1.0, 1.0),
        egui::pos2(rect.right() + 1.0, rect.bottom() - stroke.width),
    );
    ui.painter()
        .with_clip_rect(clip.intersect(ui.clip_rect()))
        .rect_stroke(rect, tab_radius(rect), stroke, egui::StrokeKind::Inside);
}

fn paint_tab_label(
    ui: &egui::Ui,
    slot: &TabSlot,
    text: &str,
    icon: Option<&PageIcon>,
    font: &egui::FontId,
    color: egui::Color32,
) {
    let mut x = slot.label.min;
    let mut width = slot.label.span().max(0.);
    if let Some(icon) = icon {
        let compact = width < ICON_SPACE + MIN_TEXT_WITH_ICON;
        let right = slot.close.map_or(slot.rect.right(), |r| r.left());
        let size = 20_f32.min((right - slot.rect.left() - 4.).max(0.));
        if size < 8. {
            return;
        }
        let center = if compact {
            f32::midpoint(slot.rect.left(), right)
        } else {
            x + size * 0.5
        };
        let (glyph, icon_font, tint) = icon.glyph(ui, size, ui.visuals().hyperlink_color);
        ui.painter().text(
            egui::pos2(center, slot.rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph.to_string(),
            icon_font,
            tint,
        );
        if compact {
            return;
        }
        x += ICON_SPACE;
        width -= ICON_SPACE;
    }
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: width.max(0.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        },
        ..Default::default()
    };
    job.append(
        text,
        0.0,
        egui::TextFormat::simple(font.clone(), egui::Color32::PLACEHOLDER),
    );
    let galley = ui.painter().layout_job(job);
    let y = slot.rect.center().y - galley.size().y * 0.5;
    ui.painter().galley(egui::pos2(x, y), galley, color);
}

/// Back and Forward, each painted as one split button. The gap is only between the two groups.
fn history_controls(ui: &mut egui::Ui, props: &TabBarProps<'_>, event: &mut Option<TabBarEvent>) {
    let height = HISTORY_H;
    let radius = 9;
    let gap = 6.;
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
    let (icon, fallback, step_tip, menu_tip, step_enabled, views) = match side {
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
    let menu_enabled = !views.is_empty();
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
                for (index, view) in views.iter().enumerate() {
                    let (row, label) = history_row(ui, view);
                    if ui
                        .add(crate::ui::kit::button(row))
                        .accessible_name(label)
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

fn history_row(ui: &egui::Ui, view: &ViewSnapshot) -> (egui::WidgetText, String) {
    let label = crate::shell::history_label(view);
    let row = PageIcon::of(view).map_or_else(
        || label.as_str().into(),
        |icon| icon.label(ui, &label).into(),
    );
    (row, label)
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
    let step = height + 3.0;
    let menu = (height * 0.68).min(step * 0.6);
    (step, menu)
}

fn split_pair(origin: egui::Pos2, height: f32, outer_radius: u8) -> HistorySplit {
    let (step_w, menu_w) = segment_widths(height);
    let step = egui::Rect::from_min_size(origin, egui::vec2(step_w, height));
    let menu =
        egui::Rect::from_min_size(egui::pos2(step.max.x, origin.y), egui::vec2(menu_w, height));
    let limit = super::kit::clamped_u8((height / 2.0).min(menu_w / 2.0).floor());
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

fn segment_corners(split: HistorySplit, side: SegmentSide) -> egui::CornerRadius {
    match side {
        SegmentSide::Left => egui::CornerRadius {
            nw: split.outer_radius,
            ne: split.inner_radius,
            sw: split.outer_radius,
            se: split.inner_radius,
        },
        SegmentSide::Right => egui::CornerRadius {
            nw: split.inner_radius,
            ne: split.outer_radius,
            sw: split.inner_radius,
            se: split.outer_radius,
        },
    }
}

fn mark_color(ui: &egui::Ui, response: &egui::Response, state: ControlState) -> egui::Color32 {
    match state {
        ControlState::Enabled => ui.style().interact(response).fg_stroke.color,
        ControlState::Disabled => ui.visuals().text_color().gamma_multiply(0.45),
    }
}

fn split_stroke(ui: &egui::Ui, hover: f32) -> egui::Stroke {
    let widgets = &ui.visuals().widgets;
    let quiet = widgets.noninteractive.bg_stroke.color;
    egui::Stroke::new(
        1.0,
        quiet.lerp_to_gamma(widgets.hovered.bg_stroke.color, hover),
    )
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
        page_fill(ui),
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    let mut hover = 0.0_f32;
    for (enabled, response, rect, side) in [
        (step_enabled, step, split.step, SegmentSide::Left),
        (menu_enabled, menu, split.menu, SegmentSide::Right),
    ] {
        if !enabled {
            continue;
        }
        let t = interaction(
            ui,
            response.id,
            (response.hovered() || response.has_focus()).into(),
        );
        let widgets = &ui.visuals().widgets;
        let (amount, fill) = if response.is_pointer_button_down_on() || response.has_focus() {
            (1., widgets.active.weak_bg_fill)
        } else {
            (t, widgets.hovered.weak_bg_fill)
        };
        if amount > 0. {
            painter.rect_filled(
                rect,
                segment_corners(split, side),
                fill.gamma_multiply(amount),
            );
            hover = hover.max(amount);
        }
    }
    let stroke = split_stroke(ui, hover);
    let seam = split.step.max.x;
    let inset = 7.;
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
    let step_state = if step_enabled {
        ControlState::Enabled
    } else {
        ControlState::Disabled
    };
    let menu_state = if menu_enabled {
        ControlState::Enabled
    } else {
        ControlState::Disabled
    };
    paint_mark(
        ui,
        split.step,
        icon,
        fallback,
        19.0,
        mark_color(ui, step, step_state),
    );
    paint_mark(
        ui,
        split.menu,
        "caret-down",
        "",
        13.0,
        mark_color(ui, menu, menu_state),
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
    fn compact_settings_tab_keeps_its_gear() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let icon = crate::ui::kit::page_icon(crate::shell::InternalPage::Settings);
        let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let slot = super::TabSlot {
                rect: egui::Rect::from_min_size(egui::pos2(0., 0.), egui::vec2(60., 28.)),
                close: None,
                label: egui::Rangef::new(18., 42.),
            };
            super::paint_tab_label(
                ui,
                &slot,
                "User Settings",
                super::PageIcon::internal(crate::shell::InternalPage::Settings).as_ref(),
                &super::tab_font(ui),
                ui.visuals().text_color(),
            );
        });
        out.textures_delta.clear();
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==glyph))
        );
    }

    #[test]
    fn history_rows_use_page_icons_and_keep_the_full_label() {
        use crate::shell::{InternalPage, ViewKind, ViewSnapshot};
        use crate::ui::file_icons::{FileIcon, icon_glyph_and_color};
        use crate::ui::fixtures::view;

        let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            for (snapshot, icon, label) in [
                (
                    view("src/lib.rs", ViewKind::Diff, 42, "run"),
                    FileIcon::Rust,
                    "run · src/lib.rs:42 diff",
                ),
                (
                    view("app.py", ViewKind::File, 7, ""),
                    FileIcon::Python,
                    "app.py:7",
                ),
                (
                    view("LICENSE", ViewKind::File, 0, ""),
                    FileIcon::File,
                    "LICENSE",
                ),
            ] {
                let (glyph, _) = icon_glyph_and_color(ui, icon);
                let (row, accessible_name) = super::history_row(ui, &snapshot);
                assert_eq!(row.text(), format!("{glyph}{label}"));
                assert_eq!(accessible_name, label);
            }
            assert_eq!(
                super::history_row(ui, &ViewSnapshot::blank()).0.text(),
                "New tab"
            );
            for (page, name) in [
                (InternalPage::GitHub, "github-logo"),
                (InternalPage::Settings, "gear"),
                (InternalPage::Cli, "terminal"),
            ] {
                let (glyph, _) = crate::ui::kit::phosphor_icon(name).expect("page icon");
                let (row, accessible_name) = super::history_row(ui, &page.snapshot());
                assert_eq!(row.text(), format!("{glyph}{}", page.title()));
                assert_eq!(accessible_name, page.title());
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn tabs_and_history_share_page_icons() {
        use super::PageIcon;
        use crate::shell::{InternalPage, TabStrip, ViewKind, ViewSnapshot};
        use crate::ui::file_icons::FileIcon;
        use crate::ui::fixtures::view;

        let mut strip = TabStrip::new(ViewSnapshot::blank());
        strip.open_new(view("lib.rs", ViewKind::File, 0, ""));
        strip.open_new(view("app.py", ViewKind::Diff, 3, "run"));
        strip.open_new(InternalPage::GitHub.snapshot());
        let labels = super::TabBarLabels::of(&strip);
        let (glyph, font) = crate::ui::kit::phosphor_icon("github-logo").expect("GitHub logo");
        assert_eq!(
            labels.props(&strip).icons,
            &[
                None,
                Some(PageIcon::File(FileIcon::Rust)),
                Some(PageIcon::File(FileIcon::Python)),
                Some(PageIcon::Phosphor(glyph, font.family)),
            ]
        );
    }

    #[test]
    fn tab_clicks_respect_the_target_and_keep_the_last_tab_open() {
        use super::{TabAction, TabBarEvent, TabBarLabels};
        use crate::shell::{TabStrip, ViewKind};
        use crate::ui::fixtures::view;
        let mut strip = TabStrip::new(view("src/view.rs", ViewKind::PullDiff(152), 0, ""));
        let id = strip.active().id;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let frame = |strip: &TabStrip, events| {
            let labels = TabBarLabels::of(strip);
            let mut event = None;
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| event = super::show(ui, &labels.props(strip)),
            );
            let mut text = Vec::new();
            for shape in &out.shapes {
                visit_tab_shapes(&shape.shape, &mut |s| {
                    if let egui::Shape::Text(t) = s {
                        text.push((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5));
                    }
                });
            }
            out.drop_without_applying_deltas();
            (event, text)
        };
        let click = |strip: &TabStrip, pos, button| {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                strip,
                vec![egui::Event::PointerMoved(pos), press(true), press(false)],
            )
            .0
        };
        let find = |strip: &TabStrip, label: &str| {
            frame(strip, vec![])
                .1
                .into_iter()
                .find(|(t, _)| t.contains(label))
                .unwrap_or_else(|| panic!("missing {label}"))
                .1
        };
        let middle = egui::PointerButton::Middle;
        assert_eq!(click(&strip, find(&strip, "#152"), middle), None);

        strip.open_new(view("src/view.rs", ViewKind::PullDiff(159), 0, ""));
        assert_eq!(
            click(&strip, find(&strip, "#159"), middle),
            Some(TabBarEvent::Close(1))
        );

        let pos = find(&strip, "#152");
        let end = find(&strip, "#159") + egui::vec2(5., 0.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let drag = |start, stop| {
            frame(
                &strip,
                vec![egui::Event::PointerMoved(start), button(start, true)],
            );
            assert_eq!(frame(&strip, vec![egui::Event::PointerMoved(stop)]).0, None);
            frame(&strip, vec![button(stop, false)]).0
        };
        let other = strip.active().id;
        assert_eq!(drag(pos, end), Some(TabBarEvent::Move(id, other)));
        assert_eq!(
            drag(end, pos - egui::vec2(15., 0.)),
            Some(TabBarEvent::Move(other, id))
        );
        assert_eq!(drag(pos, end + egui::vec2(0., 100.)), None);
        assert_eq!(click(&strip, pos, middle), Some(TabBarEvent::Close(0)));
        let close = crate::ui::kit::phosphor_icon("x").unwrap().0.to_string();
        assert_eq!(
            click(&strip, find(&strip, &close), middle),
            Some(TabBarEvent::Close(0))
        );
        assert_eq!(click(&strip, pos, egui::PointerButton::Secondary), None);
        frame(&strip, vec![]);
        let open = find(&strip, "Open PR #152");
        assert_eq!(
            click(&strip, open, egui::PointerButton::Primary),
            Some(TabBarEvent::Menu(id, TabAction::OpenPull))
        );
    }

    #[test]
    fn short_file_tab_paints_its_icon_and_name() {
        use crate::shell::{TabStrip, ViewKind};
        use crate::ui::file_icons::{FileIcon, icon_glyph_and_color};

        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let strip = TabStrip::new(crate::ui::fixtures::view("a", ViewKind::File, 0, ""));
        let labels = super::TabBarLabels::of(&strip);
        let mut icon = String::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            icon = icon_glyph_and_color(ui, FileIcon::File).0.to_string();
            let _ = super::show(ui, &labels.props(&strip));
        });
        output.textures_delta.clear();
        let mut painted = Vec::new();
        for clipped in &output.shapes {
            visit_tab_shapes(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    painted.push(text.galley.text().to_owned());
                }
            });
        }
        assert!(painted.iter().any(|text| text == "a"), "missing filename");
        assert!(painted.contains(&icon), "missing file icon in {painted:?}");
    }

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
            let left = super::segment_corners(split, super::SegmentSide::Left);
            let right = super::segment_corners(split, super::SegmentSide::Right);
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

    #[test]
    fn crowded_tabs_keep_middle_clicks_inside_the_target_tab() {
        let strip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., super::TAB_H));
        let slots = super::place_tabs(strip, 120., &[90.; 40], super::CloseButton::Shown);
        let pos = slots[0].rect.center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Middle,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let mut closed = Vec::new();
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(pos), press(true), press(false)],
        ] {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    closed = super::collect_tab_hits(ui, &slots, &[], &mut None)
                        .iter()
                        .enumerate()
                        .filter_map(|(i, hit)| hit.close.clicked.then_some(i))
                        .collect();
                },
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(closed, [0]);
    }

    #[test]
    fn tabs_share_the_strip_bottom_and_the_close_stays_inside() {
        let strip =
            egui::Rect::from_min_size(egui::pos2(0.0, 10.0), egui::vec2(800.0, super::TAB_H));
        let slots = super::place_tabs(strip, 120.0, &[90.0, 70.0], super::CloseButton::Shown);
        assert_eq!(slots.len(), 2);
        assert!(slots[0].rect.right() < slots[1].rect.left());
        for slot in &slots {
            assert!((slot.rect.bottom() - strip.bottom()).abs() < 0.1);
            let close = slot.close.expect("a row of tabs can close one");
            assert!(close.left() >= slot.rect.left());
            assert!(close.right() <= slot.rect.right() + 0.1);
            assert!(close.top() >= slot.rect.top());
            assert!(close.bottom() <= slot.rect.bottom() + 0.1);
        }
        let tight =
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(220.0, super::TAB_H));
        let shrunk = super::place_tabs(tight, 80.0, &[200.0, 200.0], super::CloseButton::Shown);
        assert!(shrunk.last().unwrap().rect.right() <= tight.right() + 0.1);
        let one = super::place_tabs(strip, 0.0, &[40.0], super::CloseButton::Hidden);
        assert!(one[0].close.is_none());
        assert!((one[0].rect.bottom() - strip.bottom()).abs() < 0.1);
    }

    #[test]
    fn active_tab_bottom_opens_onto_the_page() {
        let ctx = egui::Context::default();
        let tabs = vec!["context.rs diff".to_owned(), "notes.rs diff".to_owned()];
        let props = super::TabBarProps {
            entries: &[],
            tabs: &tabs,
            icons: &[],
            active: 1,
            can_back: false,
            can_forward: false,
            earlier: &[],
            later: &[],
        };
        let mut cursor_gap = 0.0;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.ctx().set_visuals(egui::Visuals::dark());
                ui.spacing_mut().item_spacing.y = 8.0;
                let top = ui.cursor().min.y;
                let _ = super::show(ui, &props);
                cursor_gap = ui.cursor().min.y - top;
            },
        );
        let page = egui::Visuals::dark().panel_fill;
        let strip_color = egui::Visuals::dark().extreme_bg_color;
        let selection = egui::Visuals::dark().selection.bg_fill;
        let mut strip_bottom = None;
        let mut active: Option<egui::Rect> = None;
        let mut active_radius = None;
        let mut saw_selection = false;
        for clipped in &output.shapes {
            visit_tab_shapes(&clipped.shape, &mut |shape| match shape {
                egui::Shape::Rect(rect)
                    if rect.fill == strip_color && rect.rect.width() > 400.0 =>
                {
                    let bottom = rect.rect.bottom();
                    strip_bottom =
                        Some(strip_bottom.map_or(bottom, |prior: f32| prior.max(bottom)));
                }
                egui::Shape::Rect(rect) if rect.fill == page && rect.rect.height() > 16.0 => {
                    active = Some(rect.rect);
                    active_radius = Some(rect.corner_radius);
                }
                egui::Shape::Rect(rect) if rect.fill == selection => saw_selection = true,
                _ => {}
            });
        }
        output.drop_without_applying_deltas();
        let strip_bottom = strip_bottom.expect("the tab strip has a background");
        let active = active.expect("the active tab is filled with the page color");
        let radius = active_radius.expect("the active tab records its corners");
        assert!(
            (cursor_gap - super::TAB_H).abs() < 1.0,
            "the page starts at the tab bottom, got {cursor_gap}"
        );
        assert!(
            active.bottom() >= strip_bottom - 0.5,
            "the active tab reaches the page, bottom {} vs strip {strip_bottom}",
            active.bottom()
        );
        assert!(radius.nw > 0 && radius.ne > 0);
        assert_eq!(radius.sw, 0, "the bottom left corner stays open");
        assert_eq!(radius.se, 0, "the bottom right corner stays open");
        assert!(
            active.width() < 500.0,
            "the active tab is a tab, not the whole strip, got {}",
            active.width()
        );
        assert!(!saw_selection, "the active tab is not a selected button");
    }

    fn visit_tab_shapes(shape: &egui::epaint::Shape, visit: &mut impl FnMut(&egui::epaint::Shape)) {
        match shape {
            egui::Shape::Vec(list) => {
                for shape in list {
                    visit_tab_shapes(shape, visit);
                }
            }
            other => visit(other),
        }
    }
}

#[test]
fn active_review_tracks_matching_tabs_only() {
    use crate::shell::{TabStrip, ViewKind, ViewSnapshot};
    let mut strip = TabStrip::new(ViewSnapshot::blank());
    for n in [152, 159, 152] {
        strip.open_new(crate::ui::fixtures::view(
            "view.rs",
            ViewKind::PullDiff(n),
            0,
            "",
        ));
    }
    for (active, expected) in [(0, vec![]), (1, vec![1, 3]), (2, vec![2])] {
        assert_eq!(
            (0..4)
                .filter(|&i| active_review(strip.tabs(), active, i))
                .collect::<Vec<_>>(),
            expected
        );
    }
}
