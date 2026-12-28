//! Zoom-dependent source rendering and curved, directed links.
use super::camera::{LINE, WIDTH, body, port_y, row_y, screen_y};
use super::scene::{Link, Port, Row, Scene};
use crate::ui::{appearance::Shade, file_icons, text_view};
use egui::{
    Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2,
};

pub(super) struct Canvas<'a> {
    pub ui: &'a Ui,
    pub painter: Painter,
    pub scene: &'a Scene,
    pub rects: &'a [Rect],
    pub trace: std::collections::BTreeSet<usize>,
    pub selected: Option<usize>,
    pub through: Option<usize>,
    pub starts: std::collections::BTreeSet<usize>,
    pub editor: Option<&'a str>,
}

/// A selected definition or the caller at the start of the travelling pulse.
pub(super) struct FunctionHighlight {
    pub port: Port,
    scope: std::ops::RangeInclusive<u32>,
    strength: f32,
}

impl FunctionHighlight {
    pub(super) fn playing(scene: &Scene, slot: usize, progress: f32) -> Self {
        let port = scene.links[slot].from;
        // Quickly light up at departure, then fade as the pulse approaches the callee.
        let strength = (progress / 0.12).min((1. - progress) / 0.35).clamp(0., 1.);
        Self::new(scene, port, strength)
    }

    pub(super) fn new(scene: &Scene, port: Port, strength: f32) -> Self {
        Self {
            port,
            scope: scene.scope(port),
            strength,
        }
    }

    fn highlight(&self, ui: &Ui, painter: &Painter, band: Rect) {
        let ink = through_color(ui).gamma_multiply(self.strength);
        painter.rect_filled(band, 0., ink.gamma_multiply(0.22));
        painter.line_segment([band.left_top(), band.left_bottom()], (10., ink));
    }
}

pub(super) fn badge(rect: Rect) -> Rect {
    Rect::from_center_size(rect.right_top() + vec2(-13., -8.), vec2(34., 19.))
}
pub(super) fn through_color(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 194, 92)
    } else {
        Color32::from_rgb(154, 78, 0)
    }
}

pub(super) fn accent(ui: &Ui, depth: usize) -> Color32 {
    // One cool ramp for distance. Reserve green for the target and
    // warm ink for the selected call and travelling pulse.
    let rgb = if ui.visuals().dark_mode {
        [
            [66, 220, 166],
            [74, 211, 243],
            [96, 179, 255],
            [123, 156, 245],
            [146, 143, 222],
            [151, 145, 194],
            [149, 148, 173],
        ]
    } else {
        [
            [0, 113, 79],
            [0, 105, 132],
            [18, 89, 174],
            [65, 73, 168],
            [90, 67, 149],
            [100, 81, 130],
            [102, 95, 119],
        ]
    };
    let [r, g, b] = rgb[depth.min(rgb.len() - 1)];
    Color32::from_rgb(r, g, b)
}

pub(super) fn short_name(name: &str, width: f32) -> String {
    let mut out = String::new();
    let mut used = 0.;
    for c in name.chars() {
        used += 7.;
        if used > width {
            out.pop();
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

fn summary(rect: Rect, depth: usize) -> bool {
    depth > 0 && (rect.width() < 108. || depth >= 3 && rect.width() < 230.)
}

fn summary_row(rect: Rect, index: usize) -> f32 {
    body(rect).top() + 8. + crate::count_f32(index) * 14.
}

// Painting and hit testing must agree even when a panel is partly clipped.
// Leave a slot for the target if it comes after a crowded group of callers.
fn mini_label(rect: Rect, y: f32, last: &mut f32, line: u32, target: Option<u32>) -> bool {
    let center = y.max(*last + 15.).min(rect.bottom() - 9.);
    if center < *last + 15. || (target.is_some_and(|n| n > line) && center > rect.bottom() - 24.) {
        return false;
    }
    *last = center;
    true
}

impl Canvas<'_> {
    fn accent(&self, depth: usize) -> Color32 {
        accent(self.ui, depth)
    }

    // A caller's port is at the call site, which can be many lines below
    // its definition. Match the function itself in every level of detail.
    fn endpoint(&self, node: &crate::graph::CallNode) -> bool {
        self.selected.is_some_and(|slot| {
            let link = &self.scene.links[slot];
            [link.from, link.to]
                .iter()
                .any(|&port| self.scene.node(port).id == node.id)
        })
    }

    pub(super) fn function_at(&self, slot: usize, p: Pos2) -> Option<&crate::graph::CallNode> {
        let panel = &self.scene.panels[slot];
        let rect = self.rects[slot];
        if summary(rect, panel.depth) {
            return panel
                .nodes
                .iter()
                .enumerate()
                .find(|(i, _)| {
                    let y = summary_row(rect, *i);
                    y <= rect.bottom() - 19. && (y - p.y).abs() <= 7.
                })
                .map(|(_, n)| n);
        }
        let target = panel.nodes.iter().find(|n| n.target);
        let mut last = body(rect).top() - 7.;
        for (i, row) in panel.rows.iter().enumerate() {
            let Some(node) = panel.nodes.iter().find(|n| n.line == row.number) else {
                continue;
            };
            let y = screen_y(rect, panel, row_y(i));
            if rect.width() / WIDTH < 0.72 {
                if rect.width() / WIDTH > 0.1
                    && mini_label(rect, y, &mut last, row.number, target.map(|n| n.line))
                    && (last - p.y).abs() <= 7.5
                {
                    return Some(node);
                }
            } else if (super::camera::source_y(rect, panel, p.y) - row_y(i)).abs() <= LINE / 2.
                && body(rect).contains(p)
            {
                return Some(node);
            }
        }
        None
    }

    pub(super) fn badges(
        &self,
        slot: usize,
        count: usize,
        expanded: &std::collections::BTreeSet<String>,
    ) {
        let open = expanded.contains(&self.scene.panels[slot].path);
        let rect = self.rects[slot];
        let panel = &self.scene.panels[slot];
        let color = self.accent(panel.depth);
        let label = if panel.depth == 0 {
            "TARGET".to_owned()
        } else if panel.depth == 1 {
            "1 hop".to_owned()
        } else {
            format!("{} hops", panel.depth)
        };
        let left = Rect::from_min_size(rect.left_top() + vec2(0., -17.), vec2(49., 17.));
        let chip = |r: Rect, s: &str, ink: Color32| {
            self.painter
                .rect_filled(r, 4., self.ui.visuals().panel_fill);
            self.painter.rect_filled(r, 4., ink.gamma_multiply(0.18));
            self.painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                s,
                FontId::monospace(11.),
                ink,
            );
        };
        if panel.depth != 0
            && panel.nodes.iter().any(|n| {
                self.scene.entries.contains(&n.id)
                    && (self.trace.is_empty()
                        || self
                            .trace
                            .iter()
                            .any(|&i| self.scene.node(self.scene.links[i].from).id == n.id))
            })
        {
            chip(left, "ENTRY", color);
        } else if panel.depth != 0 && self.starts.contains(&slot) {
            chip(left, "START", color);
        } else if panel.depth == 0
            || (self.trace.is_empty()
                && (rect.width() > 84. || (rect.width() > 54. && !open && count == 0)))
        {
            chip(left, &label, color);
        }
        if open || count > 0 {
            let r = badge(rect);
            let text = if open {
                "−".to_string()
            } else {
                format!("+{count}")
            };
            chip(r, &text, self.ui.visuals().strong_text_color());
            self.painter
                .rect_stroke(r, 4., (1., color), egui::StrokeKind::Inside);
        }
    }

    fn panel_header(&self, slot: usize, p: &Painter) {
        let rect = self.rects[slot];
        let panel = &self.scene.panels[slot];
        let scale = rect.width() / WIDTH;
        let accent = self.accent(panel.depth);
        let h = body(rect).top() - rect.top();
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), h - 3. * scale));
        p.rect_filled(header, 4., accent.gamma_multiply(0.1));
        if rect.width() > 52. {
            let icon = file_icons::file_icon(&panel.path, file_icons::EntryKind::File);
            let (glyph, color) = file_icons::icon_glyph_and_color(self.ui, icon);
            let size = (16. * scale)
                .clamp(if rect.width() < 125. { 11. } else { 12. }, 21.)
                .round();
            let name = if scale < 0.62 {
                panel.path.rsplit('/').next().unwrap_or_default()
            } else {
                &panel.path
            };
            let name = if rect.width() < 108. {
                name.rsplit_once('.').map_or(name, |(base, _)| base)
            } else {
                name
            };
            let title = p.layout_no_wrap(
                short_name(name, (rect.width() - 9.) * 11. / size),
                FontId::monospace(size),
                self.ui.visuals().strong_text_color(),
            );
            let mut x = header.left() + 6.;
            if title.size().x + size * 2.4 + 5. <= header.width() {
                p.text(
                    header.left_center() + vec2(size * 1.15, 0.),
                    Align2::CENTER_CENTER,
                    glyph,
                    FontId::new(
                        size * 1.65,
                        FontFamily::Name(file_icons::SETI_FAMILY.into()),
                    ),
                    color,
                );
                x = header.left() + size * 2.4;
            }
            p.galley(
                pos2(x, header.center().y - title.size().y / 2.),
                title,
                self.ui.visuals().strong_text_color(),
            );
        } else if panel.depth > 0 && rect.width() >= 20. && rect.height() >= 18. {
            // At overview scale neither the filename nor its hop badge fits.
            let center = if rect.height() > 39. {
                header.center()
            } else {
                rect.center()
            };
            p.text(
                center,
                Align2::CENTER_CENTER,
                panel.depth,
                FontId::monospace(11.),
                accent,
            );
        }
    }

    pub(super) fn panel(
        &self,
        slot: usize,
        hovered: Option<usize>,
        caller: Option<&FunctionHighlight>,
    ) {
        let rect = self.rects[slot];
        if !rect.intersects(self.painter.clip_rect()) {
            return;
        }
        let panel = &self.scene.panels[slot];
        let v = self.ui.visuals();
        let accent = self.accent(panel.depth);
        let ground = v.panel_fill.lerp_to_gamma(v.text_color(), 0.035);
        let outline = if hovered == Some(slot) || panel.depth == 0 {
            accent
        } else {
            accent.gamma_multiply(0.55)
        };
        self.painter.rect_filled(
            rect.translate(vec2(2., 5.)),
            6.,
            Color32::from_black_alpha(32),
        );
        if panel.depth == 0 {
            for d in [3., 6., 9.] {
                self.painter.rect_stroke(
                    rect.expand(d),
                    8.,
                    (3., accent.gamma_multiply(0.32 / d)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.painter.rect_filled(rect, 6., ground);
        self.painter
            .rect_stroke(rect, 6., (1.4, outline), egui::StrokeKind::Inside);
        let p = self.painter.with_clip_rect(rect.shrink(2.));
        self.panel_header(slot, &p);
        if summary(rect, panel.depth) {
            for (i, n) in panel.nodes.iter().enumerate() {
                let y = summary_row(rect, i);
                if y > rect.bottom() - 19. {
                    break;
                }
                let band =
                    Rect::from_center_size(pos2(rect.center().x, y), vec2(rect.width(), 14.));
                if self.endpoint(n) {
                    p.rect_filled(band, 0., accent.gamma_multiply(0.36));
                }
                if let Some(caller) = caller.filter(|c| c.port.node == i) {
                    caller.highlight(self.ui, &p, band);
                }
                p.text(
                    pos2(rect.left() + 5., y),
                    Align2::LEFT_CENTER,
                    if self.scene.entries.contains(&n.id) {
                        short_name(&format!("▶ {}", n.name), rect.width() - 9.)
                    } else {
                        short_name(&n.name, rect.width() - 9.)
                    },
                    FontId::monospace(11.),
                    accent,
                );
            }
            // A pinned route can outlive the space for its function's label.
            let hidden = caller.filter(|c| summary_row(rect, c.port.node) > rect.bottom() - 19.);
            if rect.height() > 39. {
                let at = rect.left_bottom() + vec2(5., -8.);
                let links = self
                    .scene
                    .links
                    .iter()
                    .filter(|l| l.from.panel == slot || l.to.panel == slot)
                    .count();
                let word = if links == 1 { "link" } else { "links" };
                p.text(
                    at,
                    Align2::LEFT_CENTER,
                    format!("{links} {word}"),
                    FontId::proportional(10.),
                    v.weak_text_color()
                        .gamma_multiply(1. - hidden.map_or(0., |c| c.strength)),
                );
            }
            if let Some(function) = hidden {
                let band = body(rect);
                if rect.height() <= 39. {
                    function.highlight(self.ui, &p, band);
                }
                // The overview hop number occupies the center of the smallest cards.
                if band.height() >= 12. && (rect.width() > 52. || rect.height() > 39.) {
                    p.text(
                        rect.left_bottom() + vec2(5., -8.),
                        Align2::LEFT_CENTER,
                        short_name(&self.scene.node(function.port).name, rect.width() - 9.),
                        FontId::monospace(10.),
                        through_color(self.ui).gamma_multiply(function.strength),
                    );
                }
            }
        } else {
            self.rows(slot, &p, caller);
        }
        if !self.trace.is_empty()
            && panel.depth != 0
            && !self.trace.iter().any(|&i| {
                let l = &self.scene.links[i];
                l.from.panel == slot || l.to.panel == slot
            })
        {
            self.painter
                .rect_filled(rect, 6., v.extreme_bg_color.gamma_multiply(0.67));
        }
    }

    fn rows(&self, slot: usize, p: &Painter, caller: Option<&FunctionHighlight>) {
        let panel = &self.scene.panels[slot];
        let v = self.ui.visuals();
        let rect = self.rects[slot];
        let scale = rect.width() / WIDTH;
        let detail = ((scale - 0.53) / 0.19).clamp(0., 1.);
        let pitch = screen_y(rect, panel, 1.) - screen_y(rect, panel, 0.);
        let target = panel.nodes.iter().find(|n| n.target);
        let row_band = |i| {
            Rect::from_center_size(
                pos2(rect.center().x, screen_y(rect, panel, row_y(i))),
                vec2(rect.width(), LINE * pitch),
            )
        };
        // Mini labels can extend across several rows. Paint the entire scope
        // first so no later row tints the preceding function's label.
        if let Some(caller) = caller {
            for (i, row) in panel.rows.iter().enumerate() {
                if caller.scope.contains(&row.number) {
                    caller.highlight(self.ui, p, row_band(i));
                }
            }
        }
        let mut last_label = body(rect).top() - 7.;
        for (i, row) in panel.rows.iter().enumerate() {
            let band = row_band(i);
            let y = band.center().y;
            let node = panel.nodes.iter().find(|node| node.line == row.number);
            let label_visible = detail < 1.
                && node.is_some()
                && scale > 0.1
                && mini_label(rect, y, &mut last_label, row.number, target.map(|n| n.line));
            if !label_visible && !band.intersects(p.clip_rect()) {
                continue;
            }
            let call = self
                .scene
                .links
                .iter()
                .find(|link| link.from.panel == slot && link.from.line == row.number);
            let endpoint = node.is_some_and(|n| self.endpoint(n));
            let active = endpoint
                || node.is_some_and(|n| n.target)
                || self.trace.iter().copied().chain(self.selected).any(|id| {
                    let link = &self.scene.links[id];
                    [link.from, link.to]
                        .iter()
                        .any(|port| port.panel == slot && port.line == row.number)
                })
                || node.is_some_and(|n| self.editor == Some(n.id.as_str()));
            let ink = if node.is_some_and(|n| n.target) {
                self.accent(0)
            } else {
                self.accent(panel.depth.max(1))
            };
            if node.is_some() || call.is_some() {
                p.rect_filled(
                    band,
                    0.,
                    ink.gamma_multiply(if endpoint {
                        0.46
                    } else if active {
                        0.34
                    } else {
                        0.15
                    }),
                );
                p.line_segment([band.left_top(), band.left_bottom()], (6., ink));
            }
            if detail < 1. {
                let mut mini = p.clone();
                mini.multiply_opacity(1. - detail);
                if let Some(node) = node
                    && label_visible
                {
                    let label = pos2(rect.left() + if node.target { 23. } else { 8. }, last_label);
                    let ground = v.panel_fill.lerp_to_gamma(v.text_color(), 0.035);
                    let bg = Rect::from_center_size(
                        pos2(rect.center().x, last_label),
                        vec2(rect.width(), 15.),
                    );
                    mini.rect_filled(bg, 0., ground);
                    mini.rect_filled(
                        bg,
                        0.,
                        ink.gamma_multiply(if endpoint { 0.38 } else { 0.14 }),
                    );
                    if let Some(caller) = caller.filter(|c| self.scene.node(c.port).id == node.id) {
                        caller.highlight(self.ui, &mini, bg);
                    }
                    mini.text(
                        label,
                        Align2::LEFT_CENTER,
                        if self.scene.entries.contains(&node.id) {
                            format!("▶ {}", node.name)
                        } else {
                            node.name.clone()
                        },
                        FontId::monospace(if node.target && rect.width() < 105. {
                            10.
                        } else {
                            12.
                        }),
                        ink,
                    );
                } else if y - last_label > 8. {
                    self.mini_line(&mini, row, band, scale);
                }
            }
            if node.is_some_and(|n| n.target) {
                let at = pos2(
                    rect.left() + 12.,
                    if label_visible && detail < 0.5 {
                        last_label
                    } else {
                        y
                    },
                );
                p.circle_stroke(at, 4.5, (1.4, ink));
                for dir in [vec2(1., 0.), vec2(0., 1.)] {
                    p.line_segment([at - dir * 7., at + dir * 7.], (1., ink));
                }
            }
            if detail > 0. {
                let mut code = p.clone();
                code.multiply_opacity(detail);
                if row.number != 0 {
                    code.text(
                        pos2(rect.left() + 52. * scale, y),
                        Align2::RIGHT_CENTER,
                        row.number,
                        FontId::monospace((12. * scale).round()),
                        v.weak_text_color(),
                    );
                }
                let job = text_view::code_job(
                    &row.text,
                    &row.spans,
                    v.text_color(),
                    text_view::CodeWrap::Scroll,
                    &FontId::monospace((15. * scale).round()),
                    Shade::current(self.ui),
                );
                let galley = code.layout_job(job);
                code.galley(
                    pos2(rect.left() + 66. * scale, y - galley.size().y / 2.),
                    galley,
                    v.text_color(),
                );
            }
        }
    }

    fn mini_line(&self, p: &Painter, row: &Row, band: Rect, scale: f32) {
        let start = band.left_center() + vec2(48. * scale, 0.);
        let point = |byte: usize| start + vec2(crate::count_f32(byte) * 9. * scale, 0.);
        let width = (band.height() * 0.37).max(0.8);
        let indent = row.text.len() - row.text.trim_start().len();
        if indent == row.text.len() {
            return;
        }
        p.line_segment(
            [point(indent), point(row.text.len())],
            (width, self.ui.visuals().text_color().gamma_multiply(0.32)),
        );
        for span in &row.spans {
            let color = text_view::token_color(span.kind, Shade::current(self.ui));
            p.line_segment(
                [point(crate::idx(span.start)), point(crate::idx(span.end))],
                (width, color.gamma_multiply(0.74)),
            );
        }
    }

    pub(super) fn curve(&self, link: &Link) -> Vec<Pos2> {
        let a = self.rects[link.from.panel];
        let b = self.rects[link.to.panel];
        let same_column = a.left() <= b.right() && b.left() <= a.right();
        let direction = if same_column || a.center().x <= b.center().x {
            1.
        } else {
            -1.
        };
        let end_side = if same_column { 1. } else { -direction };
        let at = |r: Rect, port: Port, side: f32| {
            let panel = &self.scene.panels[port.panel];
            if summary(r, panel.depth) {
                return pos2(
                    r.center().x + side * r.width() / 2.,
                    summary_row(r, port.node).min(r.bottom() - 8.),
                );
            }
            let y = port_y(panel, port);
            pos2(
                r.center().x + side * r.width() / 2.,
                screen_y(r, &self.scene.panels[port.panel], y),
            )
        };
        let start = at(a, link.from, direction);
        let end = at(b, link.to, end_side);
        let reach = if same_column {
            (a.width() * 0.16).max(24.) + (start.x - end.x).abs()
        } else {
            (start.x - end.x).abs() * 0.53
        };
        let lift = if (end.y - start.y).abs() < 10. && same_column {
            38.
        } else {
            0.
        };
        // Merge paths arriving on the same side of a definition.
        let mut tail = end;
        if !same_column {
            let siblings = self
                .scene
                .links
                .iter()
                .filter(|other| {
                    other.to.panel == link.to.panel
                        && other.to.line == link.to.line
                        && (b.center().x - self.rects[other.from.panel].center().x) * direction > 0.
                })
                .count();
            if siblings > 1 {
                tail.x += end_side * reach * 0.70;
            }
        }
        let points = [
            start,
            start + vec2(direction * reach * 0.7, -lift),
            tail + vec2(end_side * reach * 0.65, lift),
            tail,
        ];
        let mut path = egui::epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            Stroke::NONE,
        )
        .flatten(Some(0.6));
        if tail != end {
            path.push(end);
        }
        avoid(path, self.rects, direction, end_side)
    }

    pub(super) fn link(&self, slot: usize, points: Vec<Pos2>) {
        let focused = self.selected == Some(slot);
        let active = focused || self.trace.contains(&slot);
        let color = self.accent(
            self.scene.panels[self.scene.links[slot].from.panel]
                .depth
                .max(1),
        );
        let color = if self.through == Some(slot) {
            through_color(self.ui)
        } else if focused {
            color.lerp_to_gamma(self.ui.visuals().strong_text_color(), 0.32)
        } else if (self.selected.is_none() && self.trace.is_empty()) || active {
            color
        } else {
            color.gamma_multiply(0.33)
        };
        let Some(&end) = points.last() else { return };
        let Some(&prev) = points.get(points.len().saturating_sub(2)) else {
            return;
        };
        let dir = (end - prev).normalized();
        let wing = vec2(-dir.y, dir.x) * 4.;
        self.painter
            .circle_filled(points[0], if active { 5. } else { 3.5 }, color);
        let stroke = (
            if self.through == Some(slot) {
                5.
            } else if focused {
                4.
            } else if active {
                3.5
            } else {
                1.8
            },
            color,
        );
        if self.scene.links[slot].kind == crate::symbols::CallEdgeKind::Value {
            self.painter
                .extend(Shape::dashed_line(&points, stroke, 6., 4.));
        } else {
            self.painter.add(Shape::line(points, stroke));
        }
        self.painter.add(Shape::convex_polygon(
            vec![end, end - dir * 9. + wing, end - dir * 9. - wing],
            color,
            Stroke::NONE,
        ));
    }
}
// Reserve the badge area even when a hover hides the distance label.
// The curve under the pointer must stay put.
pub(super) fn badge_band(file: Rect) -> Rect {
    let button = badge(file);
    Rect::from_min_max(
        pos2(file.left(), button.top()),
        pos2(button.right(), file.top()),
    )
}

// A segment intersects a rectangle iff their projections overlap on both
// axes and the rectangle straddles the line through the segment.
fn blocked(a: Pos2, b: Pos2, r: Rect) -> bool {
    if !Rect::from_two_pos(a, b).intersects(r) {
        return false;
    }
    let normal = (b - a).rot90();
    (r.center() - a).dot(normal).abs() <= r.size().dot(normal.abs()) * 0.5
}

/// Keep unobstructed Beziers. For a blocked link, find the shortest visible
/// chain of padded file corners between the two horizontal port stubs.
fn avoid(path: Vec<Pos2>, rects: &[Rect], out: f32, into: f32) -> Vec<Pos2> {
    if !path.windows(2).any(|pair| {
        rects.iter().any(|r| {
            blocked(pair[0], pair[1], r.shrink(0.5))
                || blocked(pair[0], pair[1], badge_band(*r).expand(3.))
        })
    }) {
        return path;
    }
    let obstacles: Vec<_> = rects.iter().flat_map(|&r| [r, badge_band(r)]).collect();
    let start = path[0];
    let end = path[path.len() - 1];
    for gap in [10., 4., 1.] {
        let a = start + vec2(out * gap, 0.);
        let b = end + vec2(into * gap, 0.);
        let walls: Vec<_> = obstacles.iter().map(|r| r.expand(gap - 0.5)).collect();
        let clear = |p, q| !walls.iter().any(|&r| blocked(p, q, r));
        if !clear(a, a) || !clear(b, b) {
            continue;
        }
        let mut points = vec![a, b];
        for r in &obstacles {
            let r = r.expand(gap);
            points.extend([
                r.left_top(),
                r.left_bottom(),
                r.right_top(),
                r.right_bottom(),
            ]);
        }
        let mut cost = vec![f32::INFINITY; points.len()];
        let mut via = vec![0; points.len()];
        let mut visited = vec![false; points.len()];
        cost[0] = 0.;
        loop {
            let estimate = |i: usize| cost[i] + points[i].distance(b);
            let Some(i) = (0..points.len())
                .filter(|&i| !visited[i] && cost[i].is_finite())
                .min_by(|&i, &j| estimate(i).total_cmp(&estimate(j)))
            else {
                break;
            };
            if i == 1 {
                let mut result = vec![end, b];
                let mut j = 1;
                while j != 0 {
                    j = via[j];
                    result.push(points[j]);
                }
                result.push(start);
                result.reverse();
                return round_detour(&result, &obstacles, gap);
            }
            visited[i] = true;
            for (j, &point) in points.iter().enumerate() {
                let distance = cost[i] + points[i].distance(point);
                if !visited[j] && distance < cost[j] && clear(points[i], point) {
                    cost[j] = distance;
                    via[j] = i;
                }
            }
        }
    }
    // During transitions the port itself can be inside another panel.
    path
}

// Round each turn independently. Limiting the cut to half of each leg
// keeps adjacent turns in order and leaves the port tangents horizontal.
fn round_detour(path: &[Pos2], obstacles: &[Rect], gap: f32) -> Vec<Pos2> {
    let clearance = (gap - 0.5).min(3.);
    let mut result = vec![path[0]];
    for &[prev, corner, next] in path.array_windows() {
        let before = prev - corner;
        let after = next - corner;
        let mut cut = (before.length().min(after.length()) * 0.5).min(72.);
        loop {
            if cut < 0.5 {
                result.push(corner);
                break;
            }
            let a = corner + before.normalized() * cut;
            let b = corner + after.normalized() * cut;
            let arc = egui::epaint::QuadraticBezierShape::from_points_stroke(
                [a, corner, b],
                false,
                Color32::TRANSPARENT,
                Stroke::NONE,
            )
            .flatten(Some(0.05));
            if arc.windows(2).all(|pair| {
                obstacles
                    .iter()
                    .all(|r| !blocked(pair[0], pair[1], r.expand(clearance)))
            }) {
                result.extend(arc);
                break;
            }
            // A wide arc can cut through a file or badge. Tighten just this turn.
            cut *= 0.5;
        }
    }
    result.push(path[path.len() - 1]);
    result.dedup();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caller_fades_and_hands_off_to_the_next_function_in_the_same_file() {
        use super::super::motion::Playback;
        let view = crate::ui::fixtures::shared_edge_view();
        let scene = &view.production_maps;
        let path = ["main", "helper"].map(|name| {
            scene
                .links
                .iter()
                .position(|link| scene.node(link.from).name == name)
                .unwrap()
        });
        let mut clock = Playback::default();
        let mut frame = |time| {
            clock
                .sample(Some(egui::Id::unique("route")), &path, time)
                .map(|(slot, t)| FunctionHighlight::playing(scene, slot, t))
        };
        let start = frame(0.).unwrap();
        let first = frame(0.4).unwrap();
        let fading = frame(0.8).unwrap();
        assert_eq!(first.scope, 1..=1);
        assert!(start.strength < fading.strength && fading.strength < first.strength);
        let second = frame(1.2).unwrap();
        assert_eq!(second.scope, 10..=10);
        assert!(second.strength > fading.strength);
        assert!(frame(1.9).is_none());
    }

    fn crowded_panel(size: egui::Vec2) -> egui::FullOutput {
        let view = crate::ui::fixtures::shared_edge_view();
        let (mut scene, _) = view
            .production_maps
            .visible(2, &std::collections::BTreeSet::new());
        let slot = scene
            .links
            .iter()
            .position(|link| scene.node(link.from).name == "helper")
            .unwrap();
        let panel = &mut scene.panels[scene.links[slot].from.panel];
        panel.depth = 1;
        panel.rows.retain(|r| matches!(r.number, 1 | 10));
        let caller = FunctionHighlight::playing(&scene, slot, 0.4);
        let rect = Rect::from_min_size(pos2(20., 20.), size);
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            Canvas {
                ui,
                painter: ui.painter().clone(),
                scene: &scene,
                rects: &[rect],
                trace: std::collections::BTreeSet::new(),
                starts: std::collections::BTreeSet::new(),
                selected: None,
                through: None,
                editor: None,
            }
            .panel(caller.port.panel, None, Some(&caller));
        });
        output.textures_delta.clear();
        output
    }

    #[test]
    fn overview_card_keeps_its_distance_when_the_filename_wont_fit() {
        let output = crowded_panel(vec2(32., 26.));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape,
            Shape::Text(t) if t.galley.text() == "1" && s.clip_rect.contains_rect(t.visual_bounding_rect())
        )));
    }

    #[test]
    fn compact_caller_does_not_paint_over_the_previous_label() {
        let output = crowded_panel(vec2(122., 64.));
        let mut main = None;
        for shape in &output.shapes {
            match &shape.shape {
                Shape::Text(t) if t.galley.text() == "main" => {
                    main = Some(t.visual_bounding_rect());
                }
                Shape::Rect(r) if r.fill.r() > r.fill.b() && r.fill.a() > 0 => {
                    assert!(
                        !main.is_some_and(|bounds| bounds.intersects(r.rect)),
                        "covered main at {:?}",
                        r.rect
                    );
                }
                _ => {}
            }
        }
        assert!(main.is_some());
    }

    #[test]
    fn tiny_summary_marks_the_function_when_no_rows_fit() {
        let output = crowded_panel(vec2(50., 33.));
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["1"], "keep the centered hop number clear");
        assert!(output.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(r) if r.fill.r() > r.fill.b() && r.rect.contains(pos2(45., 44.)))
        }), "the selected file should still have a warm highlight");
    }

    #[test]
    fn summary_still_identifies_a_caller_below_the_last_visible_row() {
        let output = crowded_panel(vec2(90., 59.));
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "helper"))
        );
    }

    #[test]
    fn detours_turn_gradually_and_keep_horizontal_ports() {
        let file = Rect::from_min_max(pos2(240., 70.), pos2(480., 240.));
        // Take the upper route going right and the lower route going left.
        for (start, end, side) in [
            (pos2(160., 130.), pos2(600., 130.), 1.),
            (pos2(600., 180.), pos2(160., 180.), -1.),
        ] {
            let path = avoid(vec![start, end], &[file], side, -side);
            assert_eq!(path[0], start);
            assert_eq!(path.last(), Some(&end));
            let directions: Vec<_> = path
                .windows(2)
                .map(|pair| {
                    assert!(!blocked(pair[0], pair[1], file.expand(3.)));
                    assert!(!blocked(pair[0], pair[1], badge_band(file).expand(3.)));
                    (pair[1] - pair[0]).normalized()
                })
                .collect();
            assert_eq!(directions[0], vec2(side, 0.));
            assert_eq!(directions.last(), Some(&vec2(side, 0.)));
            for turn in directions.windows(2) {
                assert!(turn[0].dot(turn[1]) > 0.94, "abrupt turn {turn:?}");
            }
        }
    }

    #[test]
    fn top_detour_clears_branch_controls() {
        let file = Rect::from_min_max(pos2(240., 70.), pos2(480., 240.));
        let path = avoid(vec![pos2(160., 130.), pos2(600., 130.)], &[file], 1., -1.);
        for pair in path.windows(2) {
            for i in 0..=200 {
                let point = pair[0].lerp(pair[1], crate::count_f32(i) / 200.);
                assert!(
                    !badge(file).expand(3.).contains(point),
                    "branch control obscures {point:?}"
                );
            }
        }
    }

    #[test]
    fn a_long_call_clears_the_intervening_file() {
        let mut path = crate::ui::fixtures::call_path("target", &[&["caller", "target"]]);
        path.chains[0][0].path = "caller.rs".into();
        path.address = path.chains[0][1].address.clone();
        let view = super::super::CallPathView::new(path, &crate::symbols::SymbolIndex::default());
        let scene = &view.production_maps;
        let link = scene
            .links
            .iter()
            .find(|l| l.from.panel != l.to.panel)
            .unwrap();
        let mut rects =
            vec![Rect::from_min_size(pos2(0., 400.), vec2(160., 110.)); scene.panels.len()];
        rects[link.from.panel] = Rect::from_min_size(pos2(0., 100.), vec2(160., 110.));
        rects[link.to.panel] = Rect::from_min_size(pos2(600., 100.), vec2(160., 110.));
        let obstacle = Rect::from_min_max(pos2(240., 70.), pos2(480., 240.));
        rects.push(obstacle);
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                let canvas = Canvas {
                    ui,
                    painter: ui.painter().clone(),
                    scene,
                    rects: &rects,
                    trace: std::collections::BTreeSet::new(),
                    selected: None,
                    through: None,
                    starts: std::collections::BTreeSet::new(),
                    editor: None,
                };
                let points = canvas.curve(link);
                assert_eq!(points.first().unwrap().x, 160.);
                assert_eq!(points.last().unwrap().x, 600.);
                for segment in points.windows(2) {
                    for i in 0..=200 {
                        let point = segment[0].lerp(segment[1], crate::count_f32(i) / 200.);
                        assert!(
                            !obstacle.expand(3.).contains(point),
                            "call hidden at {point:?}"
                        );
                    }
                }
            })
            .drop_without_applying_deltas();
    }

    #[test]
    fn crowded_minimap_reserves_a_distinct_target_label() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(122., 80.));
        let mut last = body(rect).top() - 7.;
        let mut labels = Vec::new();
        for i in 0..8 {
            if mini_label(
                rect,
                28. + crate::count_f32(i) * 6.,
                &mut last,
                u32::try_from(i).unwrap(),
                Some(7),
            ) {
                labels.push((i, last));
            }
        }
        assert!(labels.len() < 8);
        assert_eq!(labels.last().unwrap().0, 7);
        assert!(labels.windows(2).all(|pair| pair[1].1 - pair[0].1 >= 15.));
    }
}
