//! One hover generation per code view. The ticket owns its reply slot, so
//! a late response can never update a newer token or a replacement index.
use super::{Hover, hover_toolbar::Header, inspection::InspectionSource};
use crate::analysis::hover::{Client, Ticket, client_for, hover_position};
use crate::symbols::SymbolIndex;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const DELAY: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Hidden,
    Unavailable,
    Loading,
    Signature,
    Linked,
}

pub(super) struct Pending {
    client: Weak<Client>,
    pub(super) confirm: bool,
    generation: u64,
    file: String,
    pub(super) line: u32,
    column: u32,
    since: Instant,
    ticket: Option<Ticket>,
    visible: Stage,
    jump: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Preparing,
    Indexing,
    Analyzing(crate::analysis::AnalyzerKind),
    SyntaxOnly,
}

impl Phase {
    pub(super) fn title(self) -> &'static str {
        use crate::analysis::AnalyzerKind;
        match self {
            Self::Preparing => "Preparing project",
            Self::Indexing => "Indexing symbols",
            Self::Analyzing(AnalyzerKind::Rust) => "Analyzing Rust types",
            Self::Analyzing(_) => "Resolving names",
            Self::SyntaxOnly => "Syntax only",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    pub index: Option<&'a SymbolIndex>,
    pub interactive: Option<&'a Arc<Client>>,
    pub phase: Option<Phase>,
}

impl Source<'_> {
    pub(super) fn header(self, hover: Option<&Hover>) -> Option<Header<'static>> {
        if !hover.is_some_and(|h| {
            h.inspection_source != Some(InspectionSource::Before)
                && crate::analysis::hover::shows_project_phase(&h.file)
        }) || hover.is_some_and(|h| client_for(self.index, self.interactive, &h.file).is_some())
        {
            return None;
        }
        self.phase.map(Header::Project)
    }
}

pub(super) fn update<'a>(
    pending: &'a mut Option<Pending>,
    ctx: &egui::Context,
    index: Option<&SymbolIndex>,
    interactive: Option<&Arc<Client>>,
    hover: Option<&Hover>,
) -> Option<(Header<'a>, bool)> {
    // An explicit click survives pointer motion. A new click, a changed
    // analyzer or restoring a different document cancels it.
    if let Some(p) = pending.as_ref().filter(|p| p.jump && p.ticket.is_some()) {
        let same = client_for(index, interactive, &p.file)
            .is_some_and(|client| Weak::ptr_eq(&p.client, &Arc::downgrade(client)));
        if same && !ctx.input(|i| i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape)) {
            return pending.as_mut()?.reply(ctx, hover);
        }
        *pending = None;
    }
    let target = (|| {
        let hover = hover?;
        let index = index?;
        let client = client_for(Some(index), interactive, &hover.file)?;
        if hover.inspection_source == Some(InspectionSource::Before) {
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
            confirm: false,
            generation: client.generation(),
            file: hover.file.clone(),
            line,
            column,
            since: Instant::now(),
            ticket: None,
            visible: Stage::Hidden,
            jump: false,
        });
    }
    let state = pending.as_mut()?;
    let generation = client.generation();
    if state.generation != generation {
        state.generation = generation;
        state.retry();
    }
    if ctx.input(|i| {
        super::text_view::jump_modifiers(i.modifiers)
            && i.modifiers.shift
            && i.pointer.primary_clicked()
            && i.pointer.interact_pos().is_some_and(|p| {
                hover.token.contains(p) && !hover.bar.is_some_and(|bar| bar.contains(p))
            })
    }) {
        state.jump = true;
    }
    if state.ticket.is_none()
        && !state.jump
        && let Some(delay) = DELAY.checked_sub(state.since.elapsed())
    {
        ctx.request_repaint_after(delay);
        return None;
    }
    if state.ticket.is_none() {
        let (row, character) = hover_position(index, &hover.file, &hover.name, line, column)?;
        let wake = ctx.clone();
        let preview = ctx.clone();
        state.ticket = client.request_with_preview(
            &hover.file,
            row,
            character,
            move || preview.request_repaint(),
            move || {
                wake.request_repaint();
            },
        );
        if state.ticket.is_none() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    state.reply(ctx, Some(hover))
}

impl Pending {
    pub(super) fn recovery(
        &self,
        mode: crate::analysis::recovery::Mode,
    ) -> Option<crate::analysis::recovery::Request> {
        crate::analysis::recovery::Request::new(&self.client, self.generation, mode)
    }

    pub(super) fn retry(&mut self) {
        self.confirm = false;
        self.ticket = None;
        self.visible = Stage::Loading;
    }

    fn reply(&mut self, ctx: &egui::Context, hover: Option<&Hover>) -> Option<(Header<'_>, bool)> {
        let ticket = self.ticket.as_ref()?;
        if self.jump {
            if ticket.complete() {
                self.jump = false;
            }
            return ticket.info().map(|info| (Header::Ready(info), true));
        }
        // An in-flight click must keep its original hit target through release.
        let over_bar = hover?.bar.is_some_and(|bar| {
            ctx.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|pos| bar.contains(pos))
            })
        });
        if !over_bar || !ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
            self.visible = if ticket.info().is_some() {
                Stage::Linked
            } else if ticket.preview().is_some() {
                Stage::Signature
            } else if ticket.complete() {
                Stage::Unavailable
            } else {
                Stage::Loading
            };
        }
        let offer = self
            .client
            .upgrade()
            .and_then(|client| client.dependency_offer());
        let retry = offer == Some(crate::analysis::recovery::Offer::RetryNavigation);
        let info = match self.visible {
            Stage::Hidden => return None,
            Stage::Unavailable => {
                let header = match offer {
                    _ if retry => Header::RetryNavigation(None),
                    Some(offer) => Header::Dependencies {
                        confirm: self.confirm,
                        offer,
                    },
                    None => Header::Unavailable,
                };
                return Some((header, false));
            }
            Stage::Loading => return Some((Header::Loading, false)),
            Stage::Signature => ticket.preview()?,
            Stage::Linked => ticket.info()?,
        };
        Some((
            if retry {
                Header::RetryNavigation(Some(info))
            } else {
                Header::Ready(info)
            },
            false,
        ))
    }
}
pub(super) fn shortcut(ui: &egui::Ui, hit: &super::IdentHit, client: Option<&Arc<Client>>) -> bool {
    hit.actions.kind.supports_type()
        && hit.inspection_source != Some(InspectionSource::Before)
        && client.is_some()
        && ui.input(|i| {
            super::text_view::jump_modifiers(i.modifiers)
                && i.modifiers.shift
                && i.pointer.primary_clicked()
        })
}

pub(super) fn source_page(ui: &mut egui::Ui, id: u64, view: &crate::shell::ViewSnapshot) {
    let Some(source) = &view.source else {
        return;
    };
    let metrics = super::appearance::code_metrics(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.strong(&view.name);
        ui.monospace(&source.label);
        ui.weak("Read only");
    });
    ui.separator();
    let row = crate::idx(view.line.saturating_sub(1));
    let key = ("dependency", id);
    let mut scroll = egui::ScrollArea::both()
        .id_salt(key)
        .auto_shrink([false, false]);
    if egui::scroll_area::State::load(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(key)))
        .is_none()
    {
        scroll = scroll.vertical_scroll_offset(
            crate::count_f32(row.saturating_sub(5)) * (metrics.row_h + ui.spacing().item_spacing.y),
        );
    }
    scroll.show_rows(ui, metrics.row_h, source.lines.len(), |ui, rows| {
        for i in rows {
            let line = &source.lines[i];
            let spans = source
                .syntax
                .as_ref()
                .and_then(|s| s.lines.get(i))
                .map_or(&[][..], Vec::as_slice);
            let job = super::text_view::code_job(
                line,
                spans,
                ui.visuals().text_color(),
                super::text_view::CodeWrap::Scroll,
                &metrics.font,
                super::appearance::Shade::current(ui),
            );
            ui.horizontal(|ui| {
                ui.set_height(metrics.row_h);
                if i == row {
                    ui.painter().rect_filled(
                        ui.available_rect_before_wrap(),
                        0.,
                        ui.visuals().selection.bg_fill,
                    );
                }
                ui.label(
                    egui::RichText::new(format!("{:>5}", i + 1))
                        .font(metrics.font.clone())
                        .weak(),
                );
                ui.add(egui::Label::new(job).extend().selectable(true));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::hover::fixture;
    use crate::symbols::{NameRole, index_repo};
    use crate::test_support::TempDir;

    #[test]
    fn clients_are_isolated_by_language_and_share_script_sessions() {
        use crate::analysis::AnalyzerKind;
        let mut index = SymbolIndex::default();
        let rust = fixture().0;
        let web = fixture().0;
        index.set_hover(AnalyzerKind::Script, Some(Arc::clone(&web)));
        let client = |file| client_for(Some(&index), Some(&rust), file);
        for file in ["a.ts", "b.js", "c.tsx", "d.jsx"] {
            assert!(Arc::ptr_eq(client(file).unwrap(), &web));
        }
        assert!(Arc::ptr_eq(client("a.rs").unwrap(), &rust));
        assert!(client("a.go").is_none());
        index.set_hover(AnalyzerKind::Script, None);
        assert!(index.hover_client("a.ts").is_none());
    }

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
            since: None,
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
            inspection_source: None,
        };
        let read = |pending: &mut Option<Pending>, index: &SymbolIndex, hover: &Hover| {
            update(pending, &ctx, Some(index), None, Some(hover))
                .and_then(|(s, _)| Some(s.info()?.text.clone()))
        };
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.as_ref().unwrap().ticket.is_none());
        pending.as_mut().unwrap().since -= DELAY;
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(matches!(
            update(&mut pending, &ctx, Some(&index), None, Some(&hover)),
            Some((Header::Loading, false))
        ));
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
        hover.inspection_source = Some(InspectionSource::Before);
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.is_none());
        hover.inspection_source = None;
        index.rust_hover = None;
        assert_eq!(read(&mut pending, &index, &hover), None);
        assert!(pending.is_none());
        let mut source = Source {
            interactive: None,
            index: Some(&index),
            phase: Some(Phase::Indexing),
        };
        assert!(matches!(
            source.header(Some(&hover)),
            Some(Header::Project(Phase::Indexing))
        ));
        hover.inspection_source = Some(InspectionSource::Before);
        assert!(source.header(Some(&hover)).is_none());
        hover.inspection_source = None;
        source.phase = None;
        assert!(source.header(Some(&hover)).is_none());
    }

    #[test]
    fn shortcut_skips_debounce_and_fires_once() {
        let ctx = egui::Context::default();
        let dir = TempDir::with_files("hover-shortcut", &[("main.rs", "fn main() {}")]);
        let mut index = index_repo(&dir);
        let (client, reply) = fixture();
        index.rust_hover = Some(client);
        let mut pending = None;
        let pos = egui::pos2(80., 80.);
        let hover = Hover {
            since: None,
            file: "main.rs".into(),
            name: "main".into(),
            line: Some(1),
            column: Some(3),
            start: 3,
            end: 7,
            side: 0,
            token: egui::Rect::from_center_size(pos, egui::vec2(40., 18.)),
            bar: None,
            offer: crate::ui::hover_toolbar::ToolbarOffer::default(),
            role: NameRole::Value,
            inspection_source: None,
        };
        let modifiers = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        for pressed in [true, false] {
            let events = vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ];
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    assert!(
                        update(&mut pending, ui.ctx(), Some(&index), None, Some(&hover)).is_none()
                    );
                },
            )
            .drop_without_applying_deltas();
        }
        reply("fn main()");
        for jump in [true, false] {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(
                    update(
                        &mut pending,
                        ui.ctx(),
                        Some(&index),
                        None,
                        (!jump).then_some(&hover)
                    )
                    .map(|(_, jump)| jump),
                    Some(jump)
                );
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn dependency_scroll_starts_at_definition_then_preserves_user_offset() {
        let ctx = egui::Context::default();
        let mut view = crate::shell::ViewSnapshot::blank();
        view.source = Some(Arc::new(crate::analysis::hover::Source {
            label: "dep.rs".into(),
            lines: vec!["struct A;".into(); 300],
            syntax: None,
        }));
        view.line = 160;
        for first in [true, false] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 500.),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                source_page(ui, 42, &view);
                let key = ui.make_persistent_id(egui::IdSalt::new(("dependency", 42u64)));
                let state = egui::scroll_area::State::load(ui.ctx(), key).unwrap();
                if first {
                    assert!(state.clamped_offset().y > 1000.);
                    egui::scroll_area::State::default().store(ui.ctx(), key);
                } else {
                    assert!((state.clamped_offset().y).abs() < 1.);
                }
            })
            .drop_without_applying_deltas();
        }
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
            since: None,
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
                kind: crate::analysis::interaction::Kind::Identifier,
                definition: true,
                ..ToolbarOffer::default()
            },
            role: NameRole::Value,
            inspection_source: None,
        };
        let mut cmds = Vec::new();
        let mut paint = |hover: &mut Hover, pending: &mut Option<Pending>, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let signature = update(pending, ui.ctx(), Some(&index), None, Some(hover));
                    hover.bar = events::hover_toolbar(
                        ui,
                        Some(hover),
                        signature.map(|(s, _)| s),
                        &mut cmds,
                    )
                    .map(|report| report.rect);
                },
            )
            .drop_without_applying_deltas();
        };
        paint(&mut hover, &mut pending, vec![]);
        pending.as_mut().unwrap().since -= DELAY;
        paint(&mut hover, &mut pending, vec![]);
        let original = hover.bar.unwrap();
        // Click the action below the progress row.
        let pos = original.left_bottom() + egui::vec2(28., -17.);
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
