use super::Cell;
use crate::ui::{
    appearance::Shade,
    kit,
    text_view::{CodeWrap, line_job},
};
use egui::{Align, Layout, Ui, UiBuilder};

pub(super) fn show(ui: &mut Ui, cell: &Cell, selection: Option<&super::menu::Selection>) {
    if cell.language.eq_ignore_ascii_case("mermaid") {
        let warning =
            "Could not render Mermaid diagram. Check syntax, diagram type, or rendering limits.";
        if let Some((glyph, font)) = kit::phosphor_icon("warning-circle") {
            ui.label(kit::icon_label(
                ui,
                glyph,
                font,
                ui.visuals().warn_fg_color,
                warning,
            ));
        } else {
            ui.label(warning);
        }
    }
    let source = &cell.spans[0].text;
    let id = ui.auto_id_with("copy-code");
    let frame = egui::Frame::NONE
        .fill(ui.visuals().code_bg_color)
        .corner_radius(6)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let body = source
                .strip_suffix("\r\n")
                .or_else(|| source.strip_suffix('\n'))
                .unwrap_or(source);
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            // Keep the code clear of Copy even beside the collapsed switch. Use
            // only horizontal clearance so scrolling and hover never rewrap text.
            let extra = kit::HoverActions::copy_overlay(ui).map_or(0., |pill| {
                let circle_left = pill.right() - pill.height();
                (ui.max_rect().right() + 12. - circle_left).max(0.)
            });
            let width = (ui.available_width() - 28. - extra).max(1.);
            let edits = cell.spans[0]
                .edits
                .as_deref()
                .filter(|_| matches!(super::Markup::current(ui), super::Markup::Diff));
            let mut job = line_job(
                edits.map(|e| e.kind),
                body,
                &cell.highlight,
                ui.visuals().text_color(),
                CodeWrap::Pane {
                    width,
                    pitch: font.size * 1.45,
                },
                &font,
                Shade::current(ui),
            );
            if let Some(edits) = edits {
                super::edits::highlight(ui.style(), &mut job, 0, 0, edits.kind, &edits.bytes);
            }
            job.wrap.break_anywhere = false;
            ui.set_min_height(22.);
            ui.allocate_ui_with_layout(egui::vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
                super::menu::label(ui, egui::Label::new(job).wrap());
            });
        })
        .response;
    frame.container_context_menu(|ui| {
        if let Some(selected) = selection {
            selected.copy_item(ui);
        }
        if kit::menu_button(ui, "code", "Copy code").clicked() {
            ui.ctx().copy_text(source.clone());
            ui.close();
        }
    });
    let frame = frame.rect;
    {
        let mut overlay = ui.new_child(
            UiBuilder::new()
                .id_salt(id)
                .max_rect(frame.shrink(6.))
                .layout(Layout::right_to_left(Align::Min)),
        );
        let actions = kit::HoverActions::for_rect(&overlay, frame);
        kit::HoverActions::copy_row(&mut overlay, |ui| actions.copy(ui, source, "Copy code"));
    }
}
