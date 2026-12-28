//! Perspective projection of parallel code planes. At reading distance the
//! lines stay horizontal. More distant callers move less when panning.
use super::scene::{Panel, Port, Scene};
use crate::count_f32;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

pub(super) const WIDTH: f32 = 610.;
pub(super) const HEADER: f32 = 48.;
pub(super) const LINE: f32 = 20.;
const GAP: f32 = 260.;
const MAX_ZOOM: f32 = 3.5;
const CARD: f32 = 400.;

#[derive(Clone, Copy, Debug)]
pub(super) struct Camera {
    pub center: Pos2,
    pub zoom: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Plane {
    pub bounds: Rect,
    compact: Rect,
    depth: f32,
}

// Cap perspective so even the outermost file can zoom to reading size.
fn perspective(depth: usize) -> f32 {
    count_f32(depth.min(6)) * 0.115
}

impl Plane {
    fn at(self, zoom: f32) -> Rect {
        let t = ((zoom - 0.40) / 0.48).clamp(0., 1.);
        let t = t * t * (3. - 2. * t);
        Rect::from_min_max(
            self.compact.min.lerp(self.bounds.min, t),
            self.compact.max.lerp(self.bounds.max, t),
        )
    }
}

pub(super) fn height(panel: &Panel) -> f32 {
    HEADER + LINE * count_f32(panel.rows.len()).max(6.) + 14.
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Layout {
    #[default]
    Layered,
    Radial,
}

impl Layout {
    pub(super) fn arrange(self, scene: &Scene, viewport: Vec2) -> Vec<Plane> {
        match self {
            Self::Layered => layered(scene),
            Self::Radial => radial(scene, viewport),
        }
    }
}

// A direct caller owns a sector. Place its callers in a fan on the
// outer ellipse, keeping angles stable when the second layer is hidden.
fn radial(scene: &Scene, viewport: Vec2) -> Vec<Plane> {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let count = scene.panels.iter().filter(|p| p.depth == 1).count();
    let aspect = (viewport.x / viewport.y).clamp(1.55, 2.15);
    let radii = vec2(650. * aspect, 650.);
    let step = TAU / count_f32(count.max(1));
    let start = if count.is_multiple_of(2) {
        0.
    } else {
        -FRAC_PI_2
    };
    let mut angles = Vec::<f32>::new();
    let mut planes = Vec::<Plane>::new();
    let parent = |i| {
        scene
            .links
            .iter()
            .find(|l| l.from.panel == i && l.to.panel < i)
            .map_or(0, |l| l.to.panel)
    };
    let mut direct = 0;
    for (i, panel) in scene.panels.iter().enumerate() {
        let angle = match panel.depth {
            0 => 0.,
            1 => {
                let angle = start + step * count_f32(direct);
                direct += 1;
                angle
            }
            _ => {
                let root = parent(i);
                let siblings = (0..scene.panels.len())
                    .filter(|&j| scene.panels[j].depth == panel.depth && parent(j) == root);
                let rank = siblings.clone().take_while(|&j| j < i).count();
                let n = count_f32(siblings.count());
                let spacing = (step / n).min(0.62);
                // Aim shared callers between their callees. For two opposite
                // rays, choose a perpendicular so neither edge crosses the hub.
                let sum = scene
                    .links
                    .iter()
                    .filter(|l| l.from.panel == i && l.to.panel < i)
                    .fold(Vec2::ZERO, |v, l| v + Vec2::angled(angles[l.to.panel]));
                let axis = if sum.length_sq() < 0.001 {
                    angles[root] - FRAC_PI_2
                } else {
                    sum.angle()
                };
                axis + (count_f32(rank) - (n - 1.) / 2.) * spacing
            }
        };
        angles.push(angle);
        let ray = Vec2::angled(angle) * radii;
        let mut radius = match panel.depth {
            0 => 0.,
            1 => 1.,
            _ => 1. + 0.74 * count_f32(panel.depth - 1),
        };
        let compact = loop {
            let card = Rect::from_center_size((ray * radius).to_pos2(), vec2(WIDTH, CARD));
            if planes
                .iter()
                .all(|p| !card.expand2(vec2(180., 100.)).intersects(p.compact))
            {
                break card;
            }
            radius += 0.12;
        };
        // Expand away from the horizontal axis for source view. Preserve
        // vertical ordering for any cards sharing screen columns.
        let h = height(panel);
        let mut center = compact.center();
        for other in &planes {
            if (other.compact.center().x - center.x).abs() < WIDTH + 180. {
                let gap = h.midpoint(other.bounds.height()) + 100.;
                if compact.center().y > other.compact.center().y {
                    center.y = center.y.max(other.bounds.center().y + gap);
                } else {
                    center.y = center.y.min(other.bounds.center().y - gap);
                }
            }
        }
        planes.push(Plane {
            compact,
            bounds: Rect::from_center_size(center, vec2(WIDTH, h)),
            depth: perspective(panel.depth),
        });
    }
    planes
}

fn layered(scene: &Scene) -> Vec<Plane> {
    // Put callers of each branch on the same side as their callee.
    const MID: usize = super::scene::MAX_DEPTH;
    let mut lanes = [0_usize; 2 * MID + 1];
    let mut columns = Vec::new();
    let mut planes = Vec::new();
    for (slot, panel) in scene.panels.iter().enumerate() {
        let column = match panel.depth {
            0 => MID,
            1 => {
                // Siblings reached from one outer file belong on the same
                // side. Otherwise its second edge crosses the target.
                let sibling = scene
                    .links
                    .iter()
                    .filter(|l| l.to.panel == slot && scene.panels[l.from.panel].depth == 2)
                    .find_map(|l| {
                        scene.links.iter().find(|other| {
                            other.from.panel == l.from.panel
                                && other.to.panel < slot
                                && scene.panels[other.to.panel].depth == 1
                        })
                    });
                sibling.map_or_else(
                    || {
                        if lanes[MID - 1] <= lanes[MID + 1] {
                            MID - 1
                        } else {
                            MID + 1
                        }
                    },
                    |l| columns[l.to.panel],
                )
            }
            _ => {
                let parent = scene
                    .links
                    .iter()
                    .find(|l| l.from.panel == slot && l.to.panel < slot);
                if parent.is_some_and(|l| columns[l.to.panel] > MID) {
                    MID + panel.depth
                } else {
                    MID - panel.depth
                }
            }
        };
        lanes[column] += 1;
        columns.push(column);
        planes.push(Plane {
            bounds: Rect::NOTHING,
            compact: Rect::NOTHING,
            depth: perspective(panel.depth),
        });
    }
    // Wide graphs have room to grow vertically. Keep enough height for
    // the hop badge and a short list of functions on distant cards.
    let span =
        columns.iter().max().copied().unwrap_or(MID) - columns.iter().min().copied().unwrap_or(MID);
    let stretch = (count_f32(span) / 6.).clamp(1., 1.45);
    // Order the outer lanes by the mean position of their callees.
    // Resolve the inner lanes first so both sides use the same ordering rule.
    for column in std::iter::once(MID).chain((1..=MID).flat_map(|d| [MID - d, MID + d])) {
        let count = lanes[column];
        let mut slots: Vec<_> = columns
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| (c == column).then_some(i))
            .collect();
        if column.abs_diff(MID) >= 2 {
            let mean = |slot: usize| {
                let mut sum = 0.;
                let mut weight = 0_f32;
                for link in scene.links.iter().filter(|l| {
                    l.from.panel == slot && scene.panels[l.to.panel].depth < column.abs_diff(MID)
                }) {
                    sum += planes[link.to.panel].compact.center().y;
                    weight += 1.;
                }
                sum / weight.max(1.)
            };
            slots.sort_by(|a, b| mean(*a).total_cmp(&mean(*b)));
        }
        let x = (count_f32(column) - count_f32(MID)) * (WIDTH + GAP);
        let mut y = -slots
            .iter()
            .copied()
            .map(|i| height(&scene.panels[i]) + 110.)
            .sum::<f32>()
            / 2.;
        for (rank, i) in slots.into_iter().enumerate() {
            let h = height(&scene.panels[i]);
            let cy = (count_f32(rank) - (count_f32(count) - 1.) / 2.) * (CARD + 110.) * stretch;
            planes[i].compact = Rect::from_center_size(pos2(x, cy), vec2(WIDTH, CARD * stretch));
            planes[i].bounds = Rect::from_center_size(pos2(x, y + 55. + h / 2.), vec2(WIDTH, h));
            y += h + 110.;
        }
    }
    planes
}

impl Camera {
    pub(super) fn fit(planes: &[Plane], size: Vec2) -> Self {
        let bounds = planes
            .iter()
            .fold(Rect::NOTHING, |r, p| r.union(p.compact))
            .expand2(vec2(132., 64.));
        Self {
            center: bounds.center(),
            zoom: (size / bounds.size()).min_elem().clamp(0.01, 0.4),
        }
    }

    pub(super) fn inverse_scale(self) -> Vec2 {
        Vec2::splat(self.zoom.recip())
    }

    pub(super) fn project(self, plane: Plane, origin: Pos2) -> Rect {
        let distance = self.inverse_scale() + Vec2::splat(plane.depth);
        let bounds = plane.at(self.zoom);
        Rect::from_min_size(
            origin + (bounds.min - self.center) / distance,
            bounds.size() / distance,
        )
    }

    pub(super) fn zoom_at(&mut self, offset: Vec2, factor: f32, planes: &[Plane]) {
        let next = (self.zoom * factor).clamp(0.01, MAX_ZOOM);
        // Depth cancels out of the difference of inverse scales.
        let old = self.inverse_scale();
        // Preserve the same source row as the compact file unfolds.
        for &plane in planes {
            let before = self.project(plane, Pos2::ZERO);
            if before.contains(offset.to_pos2()) {
                let y = (offset.y - body(before).top()) / body(before).height();
                let a = plane.at(self.zoom);
                let b = plane.at(next);
                let old_dist = self.zoom.recip() + plane.depth;
                let new_dist = next.recip() + plane.depth;
                let row = |bounds: Rect, distance: f32| {
                    let area = body(Rect::from_min_size(Pos2::ZERO, bounds.size() / distance));
                    bounds.top() + distance * (area.top() + y * area.height())
                };
                self.center.y += row(b, new_dist) - row(a, old_dist);
                break;
            }
        }
        self.zoom = next;
        self.center += offset * (old - self.inverse_scale());
    }

    pub(super) fn focus(plane: Plane, line: f32, width: f32) -> Self {
        let desired = (width / (WIDTH + 160.)).clamp(0.95, 1.4);
        let zoom = (desired.recip() - plane.depth)
            .max(MAX_ZOOM.recip())
            .recip()
            .min(MAX_ZOOM);
        let scale = (zoom.recip() + plane.depth).recip();
        let mut center = plane.bounds.center();
        center.y = plane.bounds.top() + line;
        // Start narrow viewports at the line numbers.
        center.x -= (WIDTH - width / scale).max(0.) * 0.5;
        Self { center, zoom }
    }
}

// Reserve a legible title even when several hundred lines share a card.
pub(super) fn body(rect: Rect) -> Rect {
    let header = (HEADER * rect.width() / WIDTH)
        .max(23.)
        .min(rect.height() * 0.4);
    let mut body = rect;
    body.min.y += header;
    body.max.y -= (14. * rect.width() / WIDTH).min(body.height() * 0.15);
    body
}

pub(super) fn screen_y(rect: Rect, panel: &Panel, line: f32) -> f32 {
    let body = body(rect);
    body.top() + (line - HEADER) * body.height() / (height(panel) - HEADER - 14.)
}

pub(super) fn source_y(rect: Rect, panel: &Panel, y: f32) -> f32 {
    let body = body(rect);
    HEADER + ((y - body.top()) / body.height()).clamp(0., 1.) * (height(panel) - HEADER - 14.)
}

pub(super) fn row_y(slot: usize) -> f32 {
    HEADER + (count_f32(slot) + 0.5) * LINE
}

pub(super) fn port_y(panel: &Panel, port: Port) -> f32 {
    row_y(
        panel
            .rows
            .iter()
            .position(|row| row.number == port.line)
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_graph_fits_both_sides_without_overlapping() {
        let mut scene = Scene::default();
        for depth in [0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2] {
            let rows = (0..(12 + scene.panels.len() * 11))
                .map(|_| super::super::scene::Row {
                    number: 1,
                    text: String::new(),
                    spans: vec![],
                })
                .collect();
            scene.panels.push(Panel {
                path: String::new(),
                depth,
                nodes: vec![],
                rows,
            });
        }
        let planes = layered(&scene);
        let size = vec2(1160., 525.);
        let camera = Camera::fit(&planes, size);
        let viewport = Rect::from_center_size(Pos2::ZERO, size);
        let rects: Vec<_> = planes
            .iter()
            .map(|&p| camera.project(p, Pos2::ZERO))
            .collect();
        assert!(rects[1].right() < rects[0].left());
        assert!(rects[2].left() > rects[0].right());
        for (i, &rect) in rects.iter().enumerate() {
            assert!(viewport.contains_rect(rect));
            assert!(rect.width() > 125.);
            assert!(rects[..i].iter().all(|&r| !r.intersects(rect)));
            let panel = &scene.panels[i];
            let y = screen_y(rect, panel, row_y(8));
            assert!((source_y(rect, panel, y) - row_y(8)).abs() < 0.01);
        }
    }

    fn branches() -> Scene {
        use super::super::scene::Link;
        let panels = [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2]
            .into_iter()
            .map(|depth| Panel {
                path: String::new(),
                depth,
                nodes: vec![],
                rows: vec![],
            })
            .collect();
        let port = |panel| Port {
            panel,
            node: 0,
            line: 1,
        };
        let links = [(6, 5), (7, 5), (8, 2), (9, 2), (10, 3)]
            .into_iter()
            .map(|(i, j)| Link {
                from: port(i),
                to: port(j),
                kind: crate::symbols::CallEdgeKind::Direct,
                depth: 2,
            })
            .collect();
        Scene {
            panels,
            links,
            ..Scene::default()
        }
    }

    #[test]
    fn outer_lanes_follow_their_callees_instead_of_input_order() {
        let planes = layered(&branches());
        assert!(planes[10].compact.center().y < planes[6].compact.center().y);
        assert!(planes[10].compact.center().x < planes[3].compact.center().x);
    }

    #[test]
    fn radial_preserves_direct_sectors_and_separates_siblings() {
        let mut scene = branches();
        for size in [vec2(1248., 529.), vec2(360., 660.)] {
            let planes = Layout::Radial.arrange(&scene, size);
            let fit = Camera::fit(&planes, size);
            let target = planes[0].compact.center();
            assert_eq!(target, Pos2::ZERO);
            for (i, plane) in planes.iter().enumerate() {
                let rect = fit.project(*plane, Pos2::ZERO);
                assert!(
                    planes[..i]
                        .iter()
                        .all(|p| !fit.project(*p, Pos2::ZERO).intersects(rect))
                );
            }
            for link in &scene.links {
                let outer = planes[link.from.panel].compact.center() - target;
                let inner = planes[link.to.panel].compact.center() - target;
                assert!(outer.dot(inner) > 0.);
            }
        }
        let size = vec2(1248., 529.);
        let both = radial(&scene, size);
        scene.links.clear();
        scene.panels.truncate(6);
        for (a, b) in radial(&scene, size).iter().zip(both) {
            assert_eq!(a.compact, b.compact);
        }
    }

    #[test]
    fn deepest_file_still_zooms_to_reading_size() {
        let mut scene = branches();
        scene.panels.last_mut().unwrap().depth = super::super::scene::MAX_DEPTH;
        for layout in [Layout::Layered, Layout::Radial] {
            let planes = layout.arrange(&scene, vec2(1120., 680.));
            let plane = *planes.last().unwrap();
            let camera = Camera::focus(plane, 50., 1120.);
            assert!(camera.project(plane, Pos2::ZERO).width() >= WIDTH);
        }
    }

    #[test]
    fn first_drag_after_focusing_a_sixth_hop_keeps_text_size() {
        let bounds = Rect::from_center_size(Pos2::ZERO, vec2(WIDTH, 900.));
        let plane = Plane {
            bounds,
            compact: bounds,
            depth: 0.69,
        };
        let mut camera = Camera::focus(plane, 450., 1120.);
        let before = camera.project(plane, Pos2::ZERO);
        camera.zoom_at(Vec2::ZERO, 1., &[plane]);
        assert_eq!(camera.project(plane, Pos2::ZERO), before);
    }

    #[test]
    fn pointer_zoom_preserves_the_mark_on_a_distant_panel() {
        let plane = Plane {
            bounds: Rect::from_min_size(pos2(-900., 20.), vec2(500., 200.)),
            compact: Rect::from_min_size(pos2(-900., 20.), vec2(500., 400.)),
            depth: 0.23,
        };
        let mut camera = Camera {
            center: pos2(-400., 50.),
            zoom: 0.5,
        };
        let origin = pos2(460., 300.);
        let before = body(camera.project(plane, origin)).center();
        camera.zoom_at(before - origin, 2., &[plane]);
        let after = camera.project(plane, origin);
        assert!(body(after).center().distance(before) < 0.01);
        assert!(after.width() > 350.);
    }
}
