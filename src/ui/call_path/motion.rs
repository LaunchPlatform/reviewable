//! Screen-space transitions between file-map projections. Cameras remain
//! independent, but a file shared by two views keeps its on-screen identity.
use super::paint::Canvas;
use super::scene::Scene;
use egui::{Id, Pos2, Rect, Ui};
use std::sync::Arc;

#[derive(Clone)]
struct Snapshot {
    id: Id,
    projection: Arc<(Scene, Vec<usize>)>,
    rects: Vec<Rect>,
    opacity: Vec<f32>,
    links: f32,
}

#[derive(Clone)]
pub(super) struct Motion {
    last: Snapshot,
    start: Option<Snapshot>,
    time: f64,
    elapsed: f32,
}

fn interpolate(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t))
}

/// Walk towards the target until reaching a file that exists at both
/// ends. A strict decrease in depth also handles recursive calls.
fn counterpart(scene: &Scene, mut slot: usize, other: &Snapshot) -> (Rect, Option<f32>) {
    let file = &scene.panels[slot];
    loop {
        let panel = &scene.panels[slot];
        if let Some(i) = other
            .projection
            .0
            .panels
            .iter()
            .position(|p| p.path == panel.path)
        {
            let r = other.rects[i];
            if file.path == panel.path {
                return (r, Some(other.opacity[i]));
            }
            return (Rect::from_center_size(r.center(), r.size() * 0.45), None);
        }
        let Some(link) = scene
            .links
            .iter()
            .find(|l| l.from.panel == slot && scene.panels[l.to.panel].depth < panel.depth)
        else {
            let r = other.rects.first().copied().unwrap_or(Rect::ZERO);
            return (Rect::from_center_size(r.center(), r.size() * 0.45), None);
        };
        slot = link.to.panel;
    }
}

pub(super) struct Frame {
    pub rects: Vec<Rect>,
    pub opacity: Vec<f32>,
    progress: f32,
    pub link_opacity: f32,
    previous: Option<Snapshot>,
}

impl Frame {
    pub(super) fn new(
        ui: &Ui,
        key: Id,
        id: Id,
        projection: &Arc<(Scene, Vec<usize>)>,
        rects: Vec<Rect>,
    ) -> Self {
        let key = key.with("motion");
        let (now, dt) = ui.input(|i| (i.time, i.stable_dt));
        let last = Snapshot {
            id,
            projection: Arc::clone(projection),
            opacity: vec![1.; rects.len()],
            links: 1.,
            rects,
        };
        let old = ui.data(|d| d.get_temp::<Motion>(key));
        let (start, elapsed) = match old {
            Some(m) if m.last.id != id => (Some(m.last), 0.),
            Some(m) if m.start.is_some() => (
                m.start,
                m.elapsed + if now > m.time { dt.min(0.08) } else { 0. },
            ),
            _ => (None, 0.),
        };
        let duration = 0.55;
        let mut state = Motion {
            last,
            start,
            time: now,
            elapsed,
        };
        if elapsed >= duration || ui.style().animation_time <= 0. {
            state.start = None;
        }

        let mut progress = 1.;
        if let Some(source) = &state.start {
            progress = egui::emath::easing::quadratic_in_out(elapsed / duration);
            let links = if Arc::ptr_eq(&source.projection, projection) {
                source.links
            } else {
                0.
            };
            state.last.links = links + (1. - links) * progress;
            for (slot, r) in state.last.rects.iter_mut().enumerate() {
                let (from, alpha) = counterpart(&projection.0, slot, source);
                *r = interpolate(from, *r, progress);
                let initial = alpha.unwrap_or_default();
                state.last.opacity[slot] = initial + (1. - initial) * progress;
            }
            ui.ctx().request_repaint();
        }
        let frame = Self {
            rects: state.last.rects.clone(),
            opacity: state.last.opacity.clone(),
            progress,
            link_opacity: state.last.links,
            previous: state.start.clone(),
        };
        ui.data_mut(|d| d.insert_temp(key, state));
        frame
    }

    pub(super) fn departing(&self, canvas: &Canvas<'_>, projection: &Arc<(Scene, Vec<usize>)>) {
        let Some(old) = &self.previous else { return };
        if Arc::ptr_eq(&old.projection, projection) {
            return;
        }
        let scene = &old.projection.0;
        let current = Snapshot {
            id: old.id,
            projection: Arc::clone(projection),
            rects: self.rects.clone(),
            opacity: self.opacity.clone(),
            links: self.link_opacity,
        };
        let mut gone = vec![];
        let rects = old
            .rects
            .iter()
            .enumerate()
            .map(|(i, &r)| {
                let (to, shared) = counterpart(scene, i, &current);
                if shared.is_some() {
                    to
                } else {
                    gone.push(i);
                    interpolate(r, to, self.progress)
                }
            })
            .collect::<Vec<_>>();
        let mut painter = canvas.painter.clone();
        painter.multiply_opacity(1. - self.progress);
        let mut old_canvas = Canvas {
            ui: canvas.ui,
            painter,
            scene,
            rects: &rects,
            trace: std::collections::BTreeSet::new(),
            selected: None,
            through: None,
            starts: std::collections::BTreeSet::new(),
            editor: canvas.editor,
        };
        let base = old_canvas.painter.clone();
        old_canvas.painter.multiply_opacity(old.links);
        for (i, link) in scene.links.iter().enumerate() {
            old_canvas.link(i, old_canvas.curve(link));
        }
        for i in gone {
            old_canvas.painter = base.clone();
            old_canvas.painter.multiply_opacity(old.opacity[i]);
            old_canvas.panel(i, None, None);
            old_canvas.badges(i, old.projection.1[i], &std::collections::BTreeSet::new());
        }
    }
}

/// Give each function a readable beat, even when its call is a tiny loop.
/// Only the chosen route contributes edges to the playback clock.
#[derive(Default, Clone, Copy)]
pub(super) struct Playback {
    route: Option<Id>,
    since: f64,
}

impl Playback {
    pub(super) fn sample(
        &mut self,
        route: Option<Id>,
        path: &[usize],
        now: f64,
    ) -> Option<(usize, f32)> {
        if self.route != route {
            self.route = route;
            self.since = now;
        }
        route?;
        let mut elapsed =
            (now - self.since).rem_euclid(f64::from(crate::count_f32(path.len())) * 0.85 + 0.5);
        for &slot in path {
            if elapsed < 0.85 {
                return Some((
                    slot,
                    <f32 as egui::emath::Numeric>::from_f64(elapsed / 0.85),
                ));
            }
            elapsed -= 0.85;
        }
        None
    }
}

pub(super) fn along(points: &[Pos2], fraction: f32) -> Option<Pos2> {
    let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let mut remaining = length * fraction;
    for pair in points.windows(2) {
        let len = pair[0].distance(pair[1]);
        if remaining < len {
            return Some(pair[0].lerp(pair[1], remaining / len));
        }
        remaining -= len;
    }
    points.last().copied()
}

#[cfg(test)]
mod tests {
    use super::super::scene::Panel;
    use super::*;
    use egui::{Context, RawInput, pos2, vec2};

    #[test]
    fn playback_follows_route_order_and_restarts_on_an_alternative() {
        let mut clock = Playback::default();
        let route = Some(Id::unique("main"));
        let path = [7, 2, 4];
        assert_eq!(clock.sample(route, &path, 10.), Some((7, 0.)));
        assert_eq!(clock.sample(route, &path, 11.).unwrap().0, 2);
        assert_eq!(clock.sample(route, &path, 12.).unwrap().0, 4);
        assert!(clock.sample(route, &path, 12.8).is_none());
        assert_eq!(
            clock.sample(Some(Id::unique("alternate")), &[9, 2, 4], 12.9),
            Some((9, 0.))
        );
        assert!(clock.sample(None, &path, 13.).is_none());
        assert_eq!(
            along(
                &[Pos2::ZERO, pos2(10., 0.), pos2(10., 0.), pos2(10., 110.)],
                0.5
            ),
            Some(pos2(10., 50.))
        );
    }

    #[test]
    fn switching_layout_preserves_entering_opacity() {
        let ctx = Context::default();
        let empty = Arc::new((Scene::default(), vec![]));
        let mut scene = Scene::default();
        scene.panels.push(Panel {
            path: "caller.rs".into(),
            depth: 1,
            nodes: vec![],
            rows: vec![],
        });
        let shown = Arc::new((scene, vec![0]));
        let frame = |tick: i32, view: i32| {
            let mut opacity = (0., 0.);
            let input = RawInput {
                time: Some(f64::from(tick) / 60.),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let projection = if view == 0 { &empty } else { &shown };
                let f = Frame::new(
                    ui,
                    Id::unique("map"),
                    Id::unique(view),
                    projection,
                    vec![Rect::ZERO; projection.0.panels.len()],
                );
                opacity = (
                    f.opacity.first().copied().unwrap_or_default(),
                    f.link_opacity,
                );
            })
            .drop_without_applying_deltas();
            opacity
        };
        frame(0, 0);
        frame(1, 1);
        let before = frame(2, 1);
        assert!(before.0 > 0. && before.0 < 1.);
        assert!(before.1 > 0. && before.1 < 1.);
        let after = frame(3, 2);
        assert!((after.0 - before.0).abs() < f32::EPSILON);
        assert!((after.1 - before.1).abs() < f32::EPSILON);
    }

    #[test]
    fn switching_mid_transition_preserves_the_current_position() {
        let ctx = Context::default();
        let mut scene = Scene::default();
        scene.panels.push(Panel {
            path: "kit.rs".into(),
            depth: 0,
            nodes: vec![],
            rows: vec![],
        });
        let projection = Arc::new((scene, vec![0]));
        let frame = |tick: i32, view: i32, x: f32| {
            let mut center = Pos2::ZERO;
            let input = RawInput {
                time: Some(f64::from(tick) / 60.),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let target = Rect::from_center_size(pos2(x, 0.), vec2(100., 70.));
                let f = Frame::new(
                    ui,
                    Id::unique("map"),
                    Id::unique(view),
                    &projection,
                    vec![target],
                );
                center = f.rects[0].center();
            })
            .drop_without_applying_deltas();
            center
        };
        assert_eq!(frame(0, 0, 0.), Pos2::ZERO);
        assert_eq!(frame(1, 1, 400.), Pos2::ZERO);
        let mut midway = Pos2::ZERO;
        for i in 2..16 {
            midway = frame(i, 1, 400.);
        }
        assert!(midway.x > 0. && midway.x < 400.);
        assert_eq!(frame(16, 2, 80.), midway);
        for i in 17..55 {
            frame(i, 2, 80.);
        }
        assert_eq!(frame(55, 2, 80.), pos2(80., 0.));
        ctx.global_style_mut(|s| s.animation_time = 0.);
        assert_eq!(frame(56, 0, 0.), Pos2::ZERO);
    }
}
