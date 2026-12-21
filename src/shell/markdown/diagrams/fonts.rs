//! Resolve generated SVG labels on the Markdown worker using Reviewable's fonts.
use crate::shell::markdown::mermaid::SYSTEM;
use egui::epaint::{
    mutex::Mutex,
    text::{FallbackRequest, FontInsert, FontProvider},
};
use egui::{FontDefinitions, FontFamily};
use resvg::usvg::{Font, FontData, FontKey, FontResolver, Group, Node, Tree};
use std::sync::Arc;

pub(super) struct Fonts(Mutex<ResolverState>);

struct ResolverState {
    // usvg keeps the indices as keys for the lifetime of this parse.
    faces: Vec<FontInsert>,
    bundled: usize,
    missing: bool,
}

impl Default for Fonts {
    fn default() -> Self {
        let faces = FontDefinitions::default().fonts_for_family(&FontFamily::Proportional);
        Self(Mutex::new(ResolverState {
            bundled: faces.len(),
            missing: faces.is_empty(),
            faces,
        }))
    }
}

impl Fonts {
    pub(super) fn complete(&self, tree: &Tree) -> bool {
        // Shaping can stop before exhausting fallbacks when ligatures change
        // the glyph count. Reject any remaining .notdef glyphs in the tree.
        fn resolved(group: &Group) -> bool {
            group.children().iter().all(|node| match node {
                Node::Group(g) => resolved(g),
                Node::Text(text) => text
                    .layouted()
                    .iter()
                    .flat_map(|s| &s.positioned_glyphs)
                    .all(|g| g.id.0 != 0),
                _ => true,
            })
        }
        !self.0.lock().missing && resolved(tree.root())
    }
}

impl FontResolver for Fonts {
    fn select_font(&self, _: &Font) -> Option<FontKey> {
        // Keep generated CSS family names independent of installed desktop fonts.
        (!self.0.lock().missing).then_some(FontKey(0))
    }

    fn select_fallback(&self, c: char, _: &Font, used: &[FontKey]) -> Option<FontKey> {
        let mut state = self.0.lock();
        let next = SYSTEM
            .font_for(&FallbackRequest {
                cluster: c.encode_utf8(&mut [0; 4]),
                family: &FontFamily::Proportional,
            })
            .and_then(|face| {
                let i = state
                    .faces
                    .iter()
                    .position(|f| f.name == face.name)
                    .unwrap_or_else(|| {
                        state.faces.push(face);
                        state.faces.len() - 1
                    });
                Some(FontKey(u64::try_from(i).ok()?))
            })
            .filter(|key| !used.contains(key))
            .or_else(|| {
                // Try egui's remaining bundled symbol faces last. Trying an
                // icon-only face first can disrupt shaping of mixed scripts.
                (1..state.bundled)
                    .filter_map(|i| u64::try_from(i).ok().map(FontKey))
                    .find(|key| !used.contains(key))
            });
        // usvg can otherwise return a successful tree containing missing glyphs.
        state.missing |= next.is_none();
        next
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let state = self.0.lock();
        let data = &state.faces.get(usize::try_from(key.0).ok()?)?.data;
        Some(FontData {
            data: Arc::clone(&data.font),
            index: data.index,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Fonts;
    use resvg::usvg::{Options, Resolvers, Tree};

    #[test]
    fn unresolved_text_invalidates_only_its_own_tree() {
        let render = |label: &str| {
            let fonts = Fonts::default();
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="30"><text y="20">{label}</text></svg>"#
            );
            let tree = Tree::from_str(
                &svg,
                &Options::default(),
                &Resolvers {
                    font: &fonts,
                    ..Resolvers::default()
                },
            )
            .unwrap();
            fonts.complete(&tree) && !tree.root().children().is_empty()
        };
        // U+10FFFF is permanently reserved as a Unicode noncharacter.
        assert!(
            !render("office \u{10ffff}"),
            "do not rasterize partial labels"
        );
        assert!(render("Cost €"), "a new tree should use the bundled face");
    }
}
