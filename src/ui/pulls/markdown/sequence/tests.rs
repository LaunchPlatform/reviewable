//! Exercise the painter through Markdown so changes to worker layout and drawing stay in sync.
use crate::shell::markdown::Markdown;
use egui::{Context, Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Shape, vec2};

fn context() -> Context {
    let ctx = Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx
}

fn position(out: &FullOutput, label: &str) -> Option<Pos2> {
    out.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == label => {
            Some(t.pos + t.galley.rect.center().to_vec2())
        }
        _ => None,
    })
}

// Swapping the start and end of dashed replies, or drawing every self-call with a
// filled arrowhead, would leave the labels intact while changing the protocol.
#[test]
fn arrows_point_at_receivers_and_dashed_replies_are_distinct() {
    let doc = Markdown::parse(
        "```mermaid\nsequenceDiagram\nAlice->>Bob: Request\nBob-->>Alice: Reply\nAlice->Alice: Local\nBob<<->>Alice: Duplex\n```",
    );
    let ctx = context();
    let mut out = ctx.run_ui(RawInput::default(), |ui| doc.show_body(ui));
    out.textures_delta.clear();
    let a = position(&out, "Alice").unwrap();
    let b = position(&out, "Bob").unwrap();
    let mut tips = Vec::new();
    for shape in &out.shapes {
        if let Shape::Path(path) = &shape.shape
            && let [x, y, z] = path.points.as_slice()
            && path.fill != egui::Color32::TRANSPARENT
        {
            for (tip, base, other) in [(x, y, z), (y, z, x), (z, x, y)] {
                if (base.x - other.x).abs() < 0.1 {
                    tips.push((*tip, tip.x - base.x));
                }
            }
        }
    }
    tips.sort_by(|(p, _), (q, _)| p.y.total_cmp(&q.y).then(p.x.total_cmp(&q.x)));
    assert_eq!(
        tips.len(),
        4,
        "request, reply and two duplex ends, no local head"
    );
    for ((tip, direction), (receiver, sign)) in
        tips.iter().zip([(b, 1.), (a, -1.), (a, -1.), (b, 1.)])
    {
        assert!(
            (tip.x - receiver.x).abs() < 3. && sign * direction > 0.,
            "wrong receiver or arrow direction: {tip:?}"
        );
    }
    let pieces = |y: f32| {
        out.shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, Shape::LineSegment { points: [start, end], .. }
                if (start.y - y).abs() < 0.1 && (end.y - y).abs() < 0.1)
            })
            .count()
    };
    assert!(
        pieces(tips[1].0.y) > pieces(tips[0].0.y) + 2,
        "reply should be dashed"
    );
}

// A tall document must not enqueue every lifeline dash or shape invisible labels.
#[test]
fn short_viewport_only_paints_visible_sequence_rows() {
    let doc = Markdown::parse(&format!(
        "```mermaid\nsequenceDiagram\nA->>B: Start\n{}A->>B: Finish\n```",
        "B-->>A: Wait\n".repeat(80)
    ));
    let mut out = context().run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360., 270.))),
            ..Default::default()
        },
        |ui| doc.show_body(ui),
    );
    out.textures_delta.clear();
    assert!(
        position(&out, "Start").is_some() && position(&out, "Finish").is_none(),
        "drawn rows should follow the viewport"
    );
    for shape in &out.shapes {
        if let Shape::LineSegment { points: [a, b], .. } = &shape.shape {
            assert!(a.y.min(b.y) < 290., "dash below visible rows: {a:?}");
        }
    }
}

// A full-canvas copy action can accidentally swallow clicks intended for the
// participant menu. Opening the menu must not itself open external URLs.
#[test]
fn participant_links_require_an_explicit_click() {
    let doc = Markdown::parse(
        "```mermaid\nsequenceDiagram\nparticipant App\nlink App: Status @ https://example.org/status\nApp->>DB: Query\n```",
    );
    let ctx = context();
    let frame = |events| {
        let mut out = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| doc.show_body(ui),
        );
        out.textures_delta.clear();
        out
    };
    let click = |pos| {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(pos), button(true), button(false)])
    };
    let icon = crate::ui::kit::phosphor_icon("link").unwrap().0.to_string();
    let before = frame(vec![]);
    let opened = click(position(&before, &icon).unwrap());
    assert!(
        !opened
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))),
        "menu should not follow links"
    );
    let menu = frame(vec![]);
    let followed = click(position(&menu, "Status").unwrap());
    assert!(
        followed.platform_output.commands.iter().any(|c| {
            matches!(c, egui::OutputCommand::OpenUrl(link) if link.url == "https://example.org/status")
        }),
        "explicit link click should navigate"
    );
}

// Dark group fills can turn the backing behind every message into a black tag.
// It should mask the lifeline without erasing the participant group's color.
#[test]
fn label_over_an_intermediate_lifeline_preserves_its_group_color() {
    let doc = Markdown::parse(
        "```mermaid\nsequenceDiagram\nbox rgb(203, 226, 255) Desktop\nparticipant A\nparticipant B\nparticipant C\nend\nA->>C: Over B\n```",
    );
    let mut out = context().run_ui(RawInput::default(), |ui| doc.show_body(ui));
    out.textures_delta.clear();
    let center = position(&out, "Over B").unwrap();
    let group = position(&out, "Desktop").unwrap();
    let mut backing = None;
    let mut tint = None;
    for s in &out.shapes {
        if let Shape::Rect(rect) = &s.shape
            && rect.fill.is_opaque()
            && rect.rect.contains(center)
        {
            if rect.rect.contains(group) {
                tint = Some(rect.fill);
            } else {
                backing = Some(rect.fill);
            }
        }
    }
    assert_eq!(
        backing.unwrap(),
        tint.unwrap(),
        "the group should continue behind the label"
    );
}
