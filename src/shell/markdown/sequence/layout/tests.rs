use super::*;
use crate::shell::markdown::sequence::parser;
use std::cell::Cell;

fn measure(s: &str) -> (f32, f32) {
    let width = s
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or_default();
    (
        f32::from(u16::try_from(width).unwrap()) * 7.,
        f32::from(u16::try_from(s.lines().count()).unwrap()) * 16.,
    )
}

fn scene(body: &str) -> Scene {
    let model = parser::parse(&format!("sequenceDiagram\n{body}"), &|| false).unwrap();
    prepare(model, &measure, &|| false).unwrap()
}

fn label(scene: &Scene, name: &str) -> Rect {
    scene
        .items
        .iter()
        .find_map(|p| match p {
            Primitive::Text { label, rect, .. } if label == name => Some(*rect),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing label {name}"))
}

#[test]
fn boundary_notes_and_nested_frame_titles_stay_in_view() {
    let diagram = scene(
        "participant A
participant B
Note left of A: outside left
loop retry
alt happy
A->>B: send
else this condition needs far more room than the request
B-->>A: retry later
end
end
Note right of B: outside right",
    );
    let canvas = Rect::from_min_size(Pos2::ZERO, diagram.size);
    for p in &diagram.items {
        assert!(canvas.contains_rect(p.bounds()), "{p:?} outside {canvas:?}");
    }
    let mut frames: Vec<_> = diagram
        .items
        .iter()
        .filter_map(|p| match p {
            Primitive::Panel {
                kind: Panel::Frame,
                rect,
            } => Some(*rect),
            _ => None,
        })
        .collect();
    frames.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let [outer, inner] = frames[..] else {
        panic!("expected nested frames")
    };
    assert!(outer.shrink(2.).contains_rect(inner));
    assert!(inner.contains_rect(label(
        &diagram,
        "this condition needs far more room than the request"
    )));
    let divider = diagram
        .items
        .iter()
        .find_map(|p| match p {
            Primitive::Divider([start, _]) => Some(start.y),
            _ => None,
        })
        .unwrap();
    assert!(
        label(&diagram, "send").bottom() < divider
            && divider < label(&diagram, "retry later").top()
    );
    assert!(label(&diagram, "outside left").right() < label(&diagram, "A").center().x);
    assert!(label(&diagram, "outside right").left() > label(&diagram, "B").center().x);
}

#[test]
fn nested_self_activation_moves_the_arrow_tip_and_ends_before_reply() {
    let diagram = scene("A->>+B: call\nB->>+B: inner\nB-->>-B: return\nB-->>-A: done");
    let arrows: Vec<_> = diagram
        .items
        .iter()
        .filter_map(|p| match p {
            Primitive::Message { points, .. } => Some(points),
            _ => None,
        })
        .collect();
    let [call, inner, ret, done] = arrows[..] else {
        panic!("missing message")
    };
    assert!(call[0].x < call[1].x && done[0].x > done[1].x);
    assert!(
        inner[3].x > inner[0].x,
        "inner activation starts on self-call"
    );
    assert!(inner[3].y < label(&diagram, "return").top());
    assert!(ret[3].y < label(&diagram, "done").top());
    let bars: Vec<_> = diagram
        .items
        .iter()
        .filter_map(|p| match p {
            Primitive::Panel {
                rect,
                kind: Panel::Activation,
            } => Some(*rect),
            _ => None,
        })
        .collect();
    let [outer, nested] = bars[..] else {
        panic!("both activation bars must be visible")
    };
    assert!(outer.left() < nested.left() && outer.intersects(nested));
    assert!(nested.top() >= inner[0].y && nested.bottom() <= done[0].y);
}

#[test]
fn created_lane_only_exists_between_messages() {
    let diagram = scene(
        "A->>A: start\ncreate participant B\nA->>B: start job\ndestroy B\nB-->>A: result\nA->>A: finish",
    );
    let b = label(&diagram, "B");
    assert!(b.top() > label(&diagram, "start").bottom());
    let life = diagram
        .items
        .iter()
        .find_map(|p| match p {
            Primitive::Lifeline([start, end]) if (start.x - b.center().x).abs() < 1. => {
                Some((*start, *end))
            }
            _ => None,
        })
        .unwrap();
    assert!(life.0.y >= b.bottom());
    assert!(life.1.y > life.0.y && life.1.y < label(&diagram, "finish").top());
}

#[test]
fn stop_measuring_on_cancellation_or_excessive_extent() {
    let source = format!("sequenceDiagram\n{}", "A->>B: request\n".repeat(80));
    let model = || parser::parse(&source, &|| false).unwrap();
    let calls = Cell::new(0);
    let counted = |s: &str| {
        calls.set(calls.get() + 1);
        measure(s)
    };
    assert!(prepare(model(), &counted, &|| calls.get() >= 5).is_none());
    assert!(calls.get() < 10, "cancelled layout continued measuring");
    assert!(prepare(model(), &|_| (10., 1_000.), &|| false).is_none());
}

#[test]
fn deep_activations_leave_room_for_a_numbered_inline_creation() {
    let diagram = scene(&format!(
        "participant A\nautonumber\n{}create participant B\nA<<->>B: start",
        "activate A\n".repeat(16)
    ));
    let start = label(&diagram, "start");
    let participant = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Panel {
                rect,
                kind: Panel::Participant(_),
            } if rect.contains(label(&diagram, "B").center()) => Some(*rect),
            _ => None,
        })
        .unwrap();
    let number = label(&diagram, "1");
    assert!(
        number.right() + 12. < participant.left(),
        "number must clear the receiving arrowhead"
    );
    assert!(!start.intersects(participant));
}

#[test]
fn deactivating_a_destroyed_actor_cannot_overpaint_its_footer() {
    let diagram = scene("actor B\nA->>+B: start\ndestroy B\nB-->>-A: finish");
    let footer = diagram
        .items
        .iter()
        .rev()
        .find_map(|item| match item {
            Primitive::Symbol { rect, .. } => Some(*rect),
            _ => None,
        })
        .unwrap();
    let bar = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Panel {
                rect,
                kind: Panel::Activation,
            } => Some(*rect),
            _ => None,
        })
        .unwrap();
    assert!(bar.bottom() <= footer.top() + 0.1);
}

#[test]
fn nested_tags_leave_activations_visible() {
    let diagram =
        scene("A->>+B: go\npar first\nB->>C: task\nand second\nB->>B: update\nend\nB-->>-A: reply");
    let bar = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Panel {
                rect,
                kind: Panel::Activation,
            } => Some(*rect),
            _ => None,
        })
        .unwrap();
    for item in &diagram.items {
        if let Primitive::Panel {
            rect,
            kind: Panel::Tag,
        } = item
        {
            assert!(rect.right() < bar.left());
        }
    }
}

#[test]
fn actor_creation_points_to_the_symbol() {
    let diagram = scene("A->>A: start\ncreate actor Guest\nA->>Guest: invite");
    let symbol = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Symbol { rect, .. } => Some(*rect),
            _ => None,
        })
        .unwrap();
    let arrow = diagram
        .items
        .iter()
        .rev()
        .find_map(|item| match item {
            Primitive::Message { points, .. } => points.last(),
            _ => None,
        })
        .unwrap();
    assert!(symbol.expand(6.).contains(*arrow));
}

#[test]
fn activation_on_a_destroyed_receiver_cannot_extend_past_its_last_row() {
    let model = parser::parse("sequenceDiagram\ndestroy B\nA->>+B: close", &|| false).unwrap();
    let prepared = prepare(model, &measure, &|| false);
    assert!(
        prepared.is_none(),
        "an activation starting inside the terminal participant box must fall back to source: {prepared:?}"
    );
}

#[test]
fn reverse_signal_starts_at_the_new_activation_border() {
    let diagram = scene("A/|-+B: start\nB->>-A: stop");
    let start = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Message { points, .. } => Some(points[0]),
            _ => None,
        })
        .unwrap();
    let bar = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Panel {
                kind: Panel::Activation,
                rect,
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert_eq!(start, bar.left_top());
}

#[test]
fn frames_enclose_both_existing_activation_stacks() {
    let diagram = scene(&format!(
        "participant A\nparticipant B\n{}loop\nA->>B: x\nend",
        "activate A\nactivate B\n".repeat(16)
    ));
    let frame = diagram
        .items
        .iter()
        .find_map(|item| match item {
            Primitive::Panel {
                kind: Panel::Frame,
                rect,
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    for item in &diagram.items {
        if let Primitive::Panel {
            kind: Panel::Activation,
            rect,
        } = item
        {
            assert!(
                frame.left() < rect.left() && frame.right() > rect.right(),
                "{rect:?} crosses {frame:?}"
            );
        }
    }
}
