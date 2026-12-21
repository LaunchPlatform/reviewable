//! Delay headers until the last branch and all child frames have established
//! their extents. Only the innermost frame needs to track the current row.
use super::{
    Color32, Frame, Lane, Measure, Panel, Primitive, Rangef, Rect, Text, Vec2, pos2, vec2,
};

pub(super) struct OpenFrame {
    top: f32,
    panel: Panel,
    span: Rangef,
    captions: Vec<Caption>,
}

struct Caption {
    top: f32,
    tag: &'static str,
    tag_size: Vec2,
    label: String,
    size: Vec2,
}

impl OpenFrame {
    pub(super) fn new(
        y: &mut f32,
        kind: Frame,
        color: Option<Color32>,
        label: &str,
        measure: Measure<'_>,
    ) -> Self {
        let mut frame = Self {
            top: *y,
            panel: Panel::Frame,
            span: Rangef::NOTHING,
            captions: Vec::new(),
        };
        if kind == Frame::Rect {
            frame.panel = Panel::Highlight(color);
            *y += 10.;
        } else {
            frame.caption(y, kind.keyword(), label, measure);
        }
        frame
    }

    pub(super) fn caption(
        &mut self,
        y: &mut f32,
        tag: &'static str,
        label: &str,
        measure: Measure<'_>,
    ) {
        let tag_size = measure(tag);
        let size = measure(label);
        self.captions.push(Caption {
            top: *y,
            tag,
            tag_size,
            label: label.to_owned(),
            size,
        });
        *y += size.y.max(tag_size.y) + 18.;
    }

    pub(super) fn include(&mut self, span: Rangef) {
        self.span = self.span.union(span);
    }

    pub(super) fn finish(
        self,
        bottom: f32,
        lanes: &[Lane],
        items: &mut Vec<Primitive>,
        highlights: &mut Vec<Primitive>,
    ) -> Rangef {
        let span = if self.span == Rangef::NOTHING {
            Rangef::new(lanes[0].x, lanes[lanes.len() - 1].x)
        } else {
            self.span
        };
        let width = self
            .captions
            .iter()
            .map(|c| c.tag_size.x + c.size.x + 42.)
            .fold(span.span() + 24., f32::max);
        let mut x = Rangef::point(span.center()).expand(width / 2.);
        // Keep all branch tabs to the left of nearby lifelines and bars.
        let tag_width = self
            .captions
            .iter()
            .map(|c| c.tag_size.x + 16.)
            .fold(0., f32::max);
        if tag_width > 0. {
            for lane in lanes.iter().rev() {
                if (x.min - 10. ..=x.min + tag_width + 10.).contains(&lane.x) {
                    x.min = lane.x - tag_width - 10.;
                }
            }
        }
        let rect = Rect::from_x_y_ranges(x, self.top..=bottom);
        let panel = Primitive::Panel {
            rect,
            kind: self.panel,
        };
        if matches!(self.panel, Panel::Highlight(_)) {
            highlights.push(panel);
        } else {
            items.push(panel);
        }
        for (index, c) in self.captions.into_iter().enumerate() {
            if index > 0 {
                items.push(Primitive::Divider([pos2(x.min, c.top), pos2(x.max, c.top)]));
            }
            let tag = Rect::from_min_size(pos2(x.min, c.top), c.tag_size + vec2(16., 8.));
            items.push(Primitive::Panel {
                rect: tag,
                kind: Panel::Tag,
            });
            items.push(Primitive::text(tag.center(), c.tag_size, c.tag, Text::Tag));
            if !c.label.is_empty() {
                let label_x = x.center().max(tag.right() + 10. + c.size.x / 2.);
                items.push(Primitive::text(
                    pos2(label_x, c.top + 4. + c.size.y / 2.),
                    c.size,
                    &c.label,
                    Text::Label,
                ));
            }
        }
        x
    }
}
