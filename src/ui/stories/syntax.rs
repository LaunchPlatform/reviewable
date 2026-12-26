//! Preview the production syntax colors on a small Nix module.
use super::{Story, StoryState};
use crate::highlight::{Highlighted, highlight_indexed};
use crate::ui::{appearance, text_view, worker::Worker};
use std::sync::atomic::Ordering;

pub(super) const STORY: Story = Story {
    folder: "Components/Code",
    tags: &["theme", "highlighting"],
    group: "Syntax highlighting",
    name: "Nix",
    make: || Box::new(Nix::default()),
};

const SOURCE: &str = r#"{ pkgs, ... }:
let
  version = 3;
  name = "demo-${toString version}";
in {
  # Build a local package
  package = pkgs.stdenv.mkDerivation {
    inherit name;
    src = ./src;
    doCheck = true;
    buildPhase = ''
      echo "Building ${name}"
    '';
  };
}"#;

#[derive(Default)]
enum Nix {
    #[default]
    Start,
    Loading(Option<Worker<Option<Highlighted>>>),
    Ready(Option<Highlighted>),
}

impl StoryState for Nix {
    fn logic(&mut self, ctx: &egui::Context) {
        match self {
            Self::Start => {
                let worker = Worker::start("nix-preview", ctx.clone(), |cancel| {
                    highlight_indexed("default.nix", SOURCE, None, &mut || {
                        !cancel.load(Ordering::Relaxed)
                    })
                });
                *self = worker.map_or(Self::Ready(None), |job| Self::Loading(Some(job)));
            }
            Self::Loading(job) => {
                if let Some(result) = Worker::poll(job) {
                    *self = Self::Ready(result.ok().flatten());
                }
            }
            Self::Ready(_) => {}
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let metrics = appearance::code_metrics(ui.ctx());
        let shade = appearance::Shade::current(ui);
        ui.spacing_mut().item_spacing.y = 0.;
        for (index, line) in SOURCE.lines().enumerate() {
            let spans = match self {
                Self::Ready(Some(colors)) => colors.lines.get(index).map_or(&[][..], Vec::as_slice),
                _ => &[],
            };
            ui.label(text_view::code_job(
                line,
                spans,
                ui.visuals().text_color(),
                text_view::CodeWrap::Scroll,
                &metrics.font,
                shade,
            ));
        }
    }
}
