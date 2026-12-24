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
            // Leave room for the hover action without shifting the code.
            let width = (ui.available_width() - 28.).max(1.);
            let edits = cell.spans[0].edits.as_deref();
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
                super::edits::highlight(ui, &mut job, 0, 0, edits.kind, &edits.bytes);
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
        if ui.button("Copy code").clicked() {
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
        let now = ui.input(|i| i.time);
        let copied = ui.data(|data| data.get_temp::<f64>(id).is_some_and(|until| now < until));
        let actions = crate::ui::review::thread::HoverActions::for_rect(&overlay, frame);
        if actions
            .show(&mut overlay, |ui| {
                kit::icon_button(ui, if copied { "check" } else { "copy" }, "Copy code")
            })
            .clicked()
        {
            ui.ctx().copy_text(source.clone());
            ui.data_mut(|data| data.insert_temp(id, now + 1.5));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1500));
        }
    }
}
