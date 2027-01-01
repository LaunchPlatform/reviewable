//! Exercise the production gutter with an unequal replacement and a single addition.
use super::{Story, StoryState};
use crate::ui::{
    DiffOrigin, SourceDocument,
    text_view::{PatchState, ReviewAccess},
};

pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        folder: "Components/Code",
        tags: &["diff", "comments", "ai"],
        group: "Hunk actions",
        name: "Hover or drag line numbers",
        make: || Box::new(Example::new()),
    }]
}

struct Example {
    viewer: PatchState,
    center: SourceDocument,
}

impl Example {
    fn new() -> Self {
        let mut viewer = PatchState::default();
        viewer.access = ReviewAccess::PendingOrImmediate;
        viewer.zen = crate::ui::NavMode::Zen;
        let patch = "@@ -1,9 +1,12 @@
 /// Calculate the total for this order.
 /// Items that are out of stock are excluded.
 #[must_use]
 fn total(items: &[Item]) -> u64 {
-    let prices = items.iter().map(Item::price);
-    prices.sum()
+    items.iter()
+        .filter(|item| item.in_stock())
+        .map(Item::price)
+        .sum()
 }
 // Inventory
+#[derive(Debug)]
 struct Item;";
        Self {
            viewer,
            center: SourceDocument::diff(
                "src/cart.rs".into(),
                crate::diff::parse_unified(patch),
                DiffOrigin::GitHub,
            ),
        }
    }
}

impl StoryState for Example {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Click line number 6 to ask about one line. Drag across 5–8 for a range, or hover for hunk actions. Try removed lines in Split.");
        if !crate::ui::context::has_available_model(ui.ctx()) {
            crate::ui::context::select_fixture_model(ui.ctx());
        }
        self.viewer.sync_navigation();
        self.viewer.poll(ui.ctx());
        self.viewer
            .show(ui, &self.center, None, None, ("base", "head"), &|_| None);
    }
}
