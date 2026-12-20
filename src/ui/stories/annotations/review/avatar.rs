//! Small original pixel-art fixtures keep Storybook independent of profile services.
use egui::{Color32, ColorImage, TextureHandle, Ui, Vec2};

#[derive(Clone, Copy, Debug, Hash)]
pub(super) enum Portrait {
    Cat,
    Robot,
    Reader,
    Placeholder,
}

impl Portrait {
    fn image(self) -> ColorImage {
        let (background, foreground, detail, rows) = match self {
            Self::Cat => (
                Color32::from_rgb(255, 202, 122),
                Color32::from_rgb(57, 43, 72),
                Color32::from_rgb(255, 149, 143),
                [
                    b"............",
                    b"............",
                    b"..##....##..",
                    b"..########..",
                    b".##########.",
                    b".##ww##ww##.",
                    b".##w###w###.",
                    b".####++####.",
                    b"..########..",
                    b"....####....",
                    b"...######...",
                    b"..########..",
                ],
            ),
            Self::Robot => (
                Color32::from_rgb(124, 219, 208),
                Color32::from_rgb(28, 64, 85),
                Color32::from_rgb(86, 197, 196),
                [
                    b"............",
                    b".....##.....",
                    b".....##.....",
                    b"..wwwwwwww..",
                    b".ww######ww.",
                    b".w########w.",
                    b"#w##+##+##w#",
                    b"#w########w#",
                    b".ww######ww.",
                    b"..wwwwwwww..",
                    b"....####....",
                    b"...wwwwww...",
                ],
            ),
            Self::Reader => (
                Color32::from_rgb(184, 188, 255),
                Color32::from_rgb(52, 43, 73),
                Color32::from_rgb(250, 180, 131),
                [
                    b"............",
                    b"....####....",
                    b"...######...",
                    b"..########..",
                    b"..####++++..",
                    b"..##++++++..",
                    b"..##+#+##+..",
                    b"..+#++++++..",
                    b"...##++++...",
                    b"....#++#....",
                    b"..###ww###..",
                    b".####ww####.",
                ],
            ),
            Self::Placeholder => (
                Color32::from_rgb(213, 219, 229),
                Color32::from_rgb(82, 97, 121),
                Color32::TRANSPARENT,
                [
                    b"............",
                    b"............",
                    b"....####....",
                    b"...######...",
                    b"...######...",
                    b"....####....",
                    b"............",
                    b"....####....",
                    b"..########..",
                    b".##########.",
                    b".##########.",
                    b".##########.",
                ],
            ),
        };
        let pixels = rows
            .into_iter()
            .flatten()
            .map(|pixel| match pixel {
                b'#' => foreground,
                b'+' => detail,
                b'w' => Color32::WHITE,
                _ => background,
            })
            .collect();
        ColorImage::new([12, 12], pixels)
    }

    fn texture(self, ui: &Ui) -> TextureHandle {
        let key = egui::Id::unique(("review-avatar", self));
        if let Some(texture) = ui.ctx().data(|data| data.get_temp(key)) {
            return texture;
        }
        let texture =
            ui.ctx()
                .load_texture("Review avatar", self.image(), egui::TextureOptions::NEAREST);
        ui.ctx()
            .data_mut(|data| data.insert_temp(key, texture.clone()));
        texture
    }
}

pub(super) fn show(ui: &mut Ui, portrait: Option<Portrait>) -> egui::Response {
    const SIZE: f32 = 24.;
    let texture = portrait.unwrap_or(Portrait::Placeholder).texture(ui);
    ui.add(egui::Image::new((texture.id(), Vec2::splat(SIZE))).corner_radius(SIZE / 2.))
}
