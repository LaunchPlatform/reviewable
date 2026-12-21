//! Exercise the same Markdown path as review comments, including the source controls.
use super::{Story, StoryState};
use crate::shell::markdown::Markdown;
use crate::ui::worker::{Priority, Worker};

pub(super) fn stories() -> Vec<Story> {
    const GROUP: &str = "Mermaid sequences";
    vec![
        Story {
            group: GROUP,
            name: "Sign in",
            make: || {
                Box::new(Fixture::Start(include_str!(
                    "../../../docs/sequences/login.mmd"
                )))
            },
        },
        Story {
            group: GROUP,
            name: "Cache hit or miss",
            make: || {
                Box::new(Fixture::Start(include_str!(
                    "../../../docs/sequences/cache.mmd"
                )))
            },
        },
        Story {
            group: GROUP,
            name: "Replicate a review",
            make: || {
                Box::new(Fixture::Start(include_str!(
                    "../../../docs/sequences/replication.mmd"
                )))
            },
        },
        Story {
            group: GROUP,
            name: "Wide labels and nested frames",
            make: || {
                Box::new(Fixture::Start(include_str!(
                    "../../../docs/sequences/boundaries.mmd"
                )))
            },
        },
    ]
}

// Each selection owns one cancellable job. Switching stories drops the receiver
// and its cancellation token, so a previous result can't enter the next view.
enum Fixture {
    Start(&'static str),
    Loading(Option<Worker<Markdown>>),
    Ready(Markdown),
    Failed,
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if let Self::Start(source) = *self {
            *self = match Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                Markdown::parse_cancelable(&format!("```mermaid\n{source}```"), cancel)
            }) {
                Ok(worker) => Self::Loading(Some(worker)),
                Err(_) => Self::Failed,
            };
        }
        if let Self::Loading(worker) = self
            && let Some(result) = Worker::poll(worker)
        {
            *self = result.map_or(Self::Failed, Self::Ready);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        match self {
            Self::Start(_) => ui.ctx().request_repaint(),
            Self::Loading(_) => {}
            Self::Ready(doc) => {
                egui::ScrollArea::vertical().show(ui, |ui| doc.show_body(ui));
            }
            Self::Failed => {
                ui.weak("Could not prepare the example.");
            }
        }
    }
}
