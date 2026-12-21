//! Parse, lay out and rasterize additional Mermaid families on the Markdown
//! worker. No SVG, CSS or untrusted URL reaches the UI or a browser.
mod contrast;
mod fonts;
mod labels;
mod limits;

use egui::{ColorImage, TextureHandle, Vec2, vec2};
use oxmaid::{DiagramKind, RenderOptions};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

#[derive(Debug)]
pub(crate) struct Chart {
    pub(crate) title: &'static str,
    pub(crate) light: Raster,
    pub(crate) dark: Raster,
}

pub(crate) struct Raster {
    pub(crate) size: Vec2,
    pub(crate) image: Arc<ColorImage>,
    pub(crate) labels: Vec<labels::Label>,
    pub(crate) texture: OnceLock<TextureHandle>,
}

impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Raster")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

// Count both themes. Bound total decoded storage even with eight large fences.
const DOCUMENT_PIXELS: usize = 8_000_000;
const MAX_PIXELS: usize = 2_000_000;
const MAX_SIDE: u32 = 2048;

#[derive(Default)]
pub(crate) struct Budget {
    group_pixels: usize,
    pixels: usize,
}

impl Budget {
    pub(super) fn begin_document(&mut self) {
        self.pixels = 0;
    }

    pub(super) fn prepare(&mut self, source: &str, cancelled: &impl Fn() -> bool) -> Option<Chart> {
        // A third-party parser assertion must not discard the rest of a PR.
        // Neither budget counter changes until both images are ready.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.build(source, cancelled)
        }))
        .ok()
        .flatten()
    }

    fn build(&mut self, source: &str, cancelled: &impl Fn() -> bool) -> Option<Chart> {
        let available = (DOCUMENT_PIXELS - self.pixels).min(16_000_000 - self.group_pixels);
        if available == 0 || source.len() > 8192 || cancelled() {
            return None;
        }
        let kind = oxmaid::detect(source).ok()?;
        let title = title(kind)?;
        if !limits::accepts(source, kind) {
            return None;
        }
        let fonts = fonts::Fonts::default();
        // Reserve the same pixel allowance for each theme before choosing
        // a scale. Otherwise a high-resolution light image can crowd out dark.
        let render = |theme| {
            let svg = render_svg(source, theme, kind, cancelled)?;
            let svg = labels::normalize(&svg)?;
            let svg = contrast::adjust(&svg, theme);
            let tree = read_svg(&svg, &fonts)?;
            if !fonts.complete(&tree) || cancelled() {
                return None;
            }
            let raster = rasterize(&tree, available / 2)?;
            (!cancelled()).then_some(raster)
        };
        let light = render("default")?;
        let dark = render("dark")?;
        let used = light.image.pixels.len() + dark.image.pixels.len();
        self.pixels += used;
        self.group_pixels += used;
        Some(Chart { title, light, dark })
    }
}

fn title(kind: DiagramKind) -> Option<&'static str> {
    Some(match kind {
        DiagramKind::Flowchart => "Flowchart",
        DiagramKind::Class => "Class diagram",
        DiagramKind::State => "State diagram",
        DiagramKind::Er => "Entity relationship",
        DiagramKind::C4 => "C4 diagram",
        DiagramKind::ZenUml => "ZenUML",
        DiagramKind::Wardley => "Wardley map",
        DiagramKind::Mindmap => "Mind map",
        DiagramKind::Agentflow => "Agent flow",
        DiagramKind::EventModeling => "Event modeling",
        DiagramKind::Block => "Block diagram",
        DiagramKind::Railroad => "Railroad diagram",
        DiagramKind::GitGraph => "Git graph",
        DiagramKind::UseCase => "Use case",
        DiagramKind::Cynefin => "Cynefin",
        DiagramKind::Architecture => "Architecture",
        DiagramKind::Ishikawa => "Fishbone diagram",
        DiagramKind::Treemap => "Treemap",
        DiagramKind::Requirement => "Requirements",
        DiagramKind::TreeView => "Tree view",
        DiagramKind::Sankey => "Sankey diagram",
        DiagramKind::Gantt => "Gantt chart",
        DiagramKind::Venn => "Venn diagram",
        DiagramKind::Timeline => "Timeline",
        DiagramKind::Journey => "User journey",
        DiagramKind::Kanban => "Kanban",
        DiagramKind::XYChart => "XY chart",
        DiagramKind::Radar => "Radar chart",
        DiagramKind::Quadrant => "Quadrant chart",
        DiagramKind::Packet => "Packet diagram",
        DiagramKind::Pie => "Pie chart",
        // Existing sequence grammar is authoritative, including source fallback.
        // Never display another renderer's version as GitHub's info result.
        _ => return None,
    })
}

fn render_svg(
    source: &str,
    theme: &str,
    kind: DiagramKind,
    cancelled: &impl Fn() -> bool,
) -> Option<String> {
    let mut options = RenderOptions {
        max_text_size: 8192,
        max_edges: 48,
        ..RenderOptions::default()
    };
    if theme == "dark" && kind == DiagramKind::Flowchart {
        options.theme = oxmaid::Theme {
            node_fill: "#313849".into(),
            node_stroke: "#a397dd".into(),
            line: "#bec8d6".into(),
            text: "#edf1f6".into(),
            edge_label_background: "#252932".into(),
            cluster_fill: "#212630".into(),
            cluster_stroke: "#878b99".into(),
        };
    }
    // Leave front matter at the start. oxmaid processes directives globally.
    // Use smaller type to keep long ER names inside default-width entities.
    let variables = if kind == DiagramKind::Er {
        r#","themeVariables":{"fontSize":"14px"}"#
    } else if kind == DiagramKind::Pie && theme == "dark" {
        // Set the source palette once for both the arcs and the legend.
        r##","themeVariables":{"pie1":"#3466a0","pie2":"#934566","pie3":"#236e65","pie4":"#865323","pie5":"#6648a0","pie6":"#596d34","pie7":"#894240","pie8":"#24667a","pie9":"#726425","pie10":"#834986","pie11":"#435692","pie12":"#475863"}"##
    } else {
        ""
    };
    let input = format!(
        "{source}\n%%{{init: {{\"theme\":\"{theme}\",\"look\":\"classic\",\"htmlLabels\":false{variables}}}}}%%\n"
    );
    let diagram = oxmaid::parse_with(&input, &options).ok()?;
    if diagram.kind() != kind || !limits::accepts_layout(&diagram) || cancelled() {
        return None;
    }
    let svg = diagram.to_svg(&options);
    if svg.len() > 1_048_576 || cancelled() {
        return None;
    }
    Some(svg)
}

fn read_svg(svg: &str, fonts: &fonts::Fonts) -> Option<usvg::Tree> {
    let resolvers = usvg::Resolvers {
        font: fonts,
        // usvg's defaults read arbitrary local paths and decode embedded images.
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let options = usvg::Options {
        max_depth: 64,
        ..usvg::Options::default()
    };
    usvg::Tree::from_str(svg, &options, &resolvers).ok()
}

fn rasterize(tree: &usvg::Tree, remaining: usize) -> Option<Raster> {
    let size = tree.size();
    let logical = vec2(size.width(), size.height());
    let (scale, extent, pixels) = [2., 1.5, 1., 0.75].into_iter().find_map(|scale| {
        let extent = size.scale_by(scale)?.to_int_size();
        if extent.width().max(extent.height()) > MAX_SIDE {
            return None;
        }
        let count = usize::try_from(extent.width() * extent.height()).ok()?;
        (count <= MAX_PIXELS.min(remaining)).then_some((scale, extent, count))
    })?;
    let mut pixmap = tiny_skia::Pixmap::new(extent.width(), extent.height())?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    if pixmap.pixels().iter().all(|p| p.alpha() == 0) {
        return None;
    }
    let width = usize::try_from(extent.width()).ok()?;
    let image = ColorImage::from_rgba_premultiplied([width, pixels / width], pixmap.data());
    Some(Raster {
        size: logical,
        image: Arc::new(image),
        labels: labels::collect(tree),
        texture: OnceLock::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_pie_uses_the_same_visible_blue_for_the_first_slice_and_key() {
        let svg = render_svg(
            include_str!("../../../docs/mermaid/pie.mmd"),
            "dark",
            DiagramKind::Pie,
            &|| false,
        )
        .unwrap();
        assert!(svg.contains("#3466a0") && svg.contains("rgb(52, 102, 160)"));
    }

    #[test]
    fn both_themes_fit_when_only_one_native_resolution_pair_remains() {
        // A 1.5x light raster alone fits, but would starve the dark theme.
        let mut budget = Budget {
            pixels: DOCUMENT_PIXELS - 800_000,
            ..Budget::default()
        };
        let chart = budget
            .prepare(include_str!("../../../docs/mermaid/xychart.mmd"), &|| false)
            .expect("room for two 700 by 500 rasters");
        assert_eq!(chart.light.image.size, [700, 500]);
        assert_eq!(chart.dark.image.size, chart.light.image.size);
        assert_eq!(budget.group_pixels, 700_000);
        assert_eq!(budget.pixels, DOCUMENT_PIXELS - 100_000);
    }

    #[test]
    fn wide_journeys_keep_their_layout_within_the_texture_limit() {
        let tree = read_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="2700" height="565"><rect width="100" height="20"/></svg>"#,
            &fonts::Fonts::default(),
        ).unwrap();
        let frame = rasterize(&tree, MAX_PIXELS).unwrap();
        assert_eq!(frame.size, vec2(2700., 565.));
        assert!(frame.image.width() <= 2048);
        assert!(rasterize(&tree, 1).is_none());
    }

    #[test]
    fn cancelled_or_failed_render_never_charges_the_document() {
        let mut budget = Budget::default();
        let calls = std::cell::Cell::new(0);
        let input = "classDiagram\nA --> B";
        assert!(
            budget
                .prepare(input, &|| {
                    calls.set(calls.get() + 1);
                    calls.get() >= 4
                })
                .is_none()
        );
        assert_eq!(calls.get(), 4);
        assert_eq!(budget.pixels, 0);
        budget.pixels = DOCUMENT_PIXELS - 1;
        assert!(budget.prepare(input, &|| false).is_none());
        assert_eq!(budget.pixels, DOCUMENT_PIXELS - 1);
    }
}
