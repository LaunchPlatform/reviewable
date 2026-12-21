//! One hover generation per code view. The ticket owns its reply slot, so
//! a late response can never update a newer token or a replacement index.
use super::{Hover, explain::ExplainPane};
use crate::analysis::hover::{Client, Ticket};
use crate::symbols::SymbolIndex;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const DELAY: Duration = Duration::from_millis(200);

pub(super) struct Pending {
    client: Weak<Client>,
    file: String,
    line: u32,
    column: u32,
    since: Instant,
    ticket: Option<Ticket>,
    visible: bool,
}

pub(super) fn update<'a>(
    pending: &'a mut Option<Pending>,
    ctx: &egui::Context,
    index: Option<&SymbolIndex>,
    hover: Option<&Hover>,
) -> Option<&'a str> {
    let target = (|| {
        let hover = hover?;
        let index = index?;
        let client = index.rust_hover.as_ref()?;
        if hover.explain == Some(ExplainPane::Before)
            || !std::path::Path::new(&hover.file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
        {
            return None;
        }
        Some((client, hover, hover.line?, hover.column?, index))
    })();
    let Some((client, hover, line, column, index)) = target else {
        *pending = None;
        return None;
    };
    if pending.as_ref().is_none_or(|p| {
        !Weak::ptr_eq(&p.client, &Arc::downgrade(client))
            || p.file != hover.file
            || p.line != line
            || p.column != column
    }) {
        *pending = Some(Pending {
            client: Arc::downgrade(client),
            file: hover.file.clone(),
            line,
            column,
            since: Instant::now(),
            ticket: None,
            visible: false,
        });
    }
    let state = pending.as_mut()?;
    if let Some(delay) = DELAY.checked_sub(state.since.elapsed()) {
        ctx.request_repaint_after(delay);
        return None;
    }
    if state.ticket.is_none() {
        let text = index.line_text(&hover.file, line)?;
        let byte = usize::try_from(column).ok()?;
        if !text.get(byte..)?.starts_with(&hover.name) {
            return None;
        }
        let character = u32::try_from(text.get(..byte)?.encode_utf16().count()).ok()?;
        let wake = ctx.clone();
        state.ticket = client.request(&hover.file, line.checked_sub(1)?, character, move || {
            wake.request_repaint();
        });
        if state.ticket.is_none() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    let text = state.ticket.as_ref()?.text()?;
    // Hold the original hit targets steady until the pointer leaves the bar.
    if !state.visible
        && hover.bar.is_some_and(|bar| {
            ctx.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|pos| bar.contains(pos))
            })
        })
    {
        return None;
    }
    state.visible = true;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::hover::fixture;
    use crate::symbols::{NameRole, index_repo};
    use crate::test_support::TempDir;

    #[test]
    fn hover_tracks_utf16_position_pane_and_index_generation() {
        let ctx = egui::Context::default();
        let prefix = "    /* 🦀 */ let ";
        let src = format!("fn main() {{\n{prefix}item = 1;\n}}");
        let dir = TempDir::with_files("hover-utf16", &[("main.rs", &src)]);
        let mut index = index_repo(&dir);
        let (client, reply) = fixture();
        index.rust_hover = Some(client);
        let mut pending = None;
        let mut hover = Hover {
            file: "main.rs".into(),
            name: "item".into(),
            line: Some(2),
            column: Some(u32::try_from(prefix.len()).unwrap()),
            start: prefix.chars().count(),
            end: prefix.chars().count() + 4,
            side: 0,
            token: egui::Rect::NOTHING,
            bar: None,
            offer: crate::ui::hover_toolbar::ToolbarOffer::default(),
            role: NameRole::Value,
            explain: None,
        };
        let read = |pending: &mut Option<Pending>, index: &SymbolIndex, hover: &Hover| {
            update(pending, &ctx, Some(index), Some(hover)).map(str::to_owned)
        };
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.as_ref().unwrap().ticket.is_none());
        pending.as_mut().unwrap().since -= DELAY;
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert_eq!(
            reply("let item: i32"),
            (
                "main.rs".to_owned(),
                1,
                u32::try_from(prefix.encode_utf16().count()).unwrap()
            )
        );
        assert_eq!(
            read(&mut pending, &index, &hover).as_deref(),
            Some("let item: i32")
        );
        index.rust_hover = Some(fixture().0);
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.as_ref().unwrap().ticket.is_none());
        hover.explain = Some(ExplainPane::Before);
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.is_none());
        hover.explain = None;
        index.rust_hover = None;
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.is_none());
    }

    #[test]
    fn arriving_type_does_not_move_definition_between_press_and_release() {
        use crate::ui::{Cmd, app::events, hover_toolbar::ToolbarOffer};
        let ctx = egui::Context::default();
        let dir = TempDir::with_files("hover-button", &[("main.rs", "fn main() {}")]);
        let mut index = index_repo(&dir);
        let (client, reply) = fixture();
        index.rust_hover = Some(client);
        let mut pending = None;
        let mut hover = Hover {
            file: "main.rs".into(),
            name: "main".into(),
            line: Some(1),
            column: Some(3),
            start: 3,
            end: 7,
            side: 0,
            token: egui::Rect::from_min_size(egui::pos2(120.0, 200.0), egui::vec2(40.0, 18.0)),
            bar: None,
            offer: ToolbarOffer {
                definition: true,
                ..ToolbarOffer::default()
            },
            role: NameRole::Value,
            explain: None,
        };
        let mut cmds = Vec::new();
        let mut paint = |hover: &mut Hover, pending: &mut Option<Pending>, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let signature = update(pending, ui.ctx(), Some(&index), Some(hover));
                    hover.bar = events::hover_toolbar(ui, Some(hover), signature, &mut cmds);
                },
            )
            .drop_without_applying_deltas();
        };
        paint(&mut hover, &mut pending, vec![]);
        pending.as_mut().unwrap().since -= DELAY;
        paint(&mut hover, &mut pending, vec![]);
        let original = hover.bar.unwrap();
        let pos = original.center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        paint(
            &mut hover,
            &mut pending,
            vec![egui::Event::PointerMoved(pos)],
        );
        paint(&mut hover, &mut pending, vec![button(true)]);
        reply("fn main()");
        paint(&mut hover, &mut pending, vec![button(false)]);
        assert_eq!(hover.bar, Some(original));
        assert!(matches!(cmds.as_slice(), [Cmd::Goto { .. }]));
    }
}
