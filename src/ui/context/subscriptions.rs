//! Subscription setup stays separate from API keys and saved HTTP endpoints.
use super::Worker;
use egui::Ui;
use reviewable_ai::{Agent, Billing, Capabilities, Choice};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct Setup {
    fixture: bool,
    checking: Option<Worker<&'static str>>,
    status: Option<&'static str>,
    account: Option<Capabilities>,
    selected: Option<Choice>,
    used: Option<u8>,
}

struct Preset {
    agent: Agent,
    title: &'static str,
    binary: &'static str,
    guide: &'static str,
}
const GROK: Preset = Preset {
    agent: Agent::GrokBuild,
    title: "Grok Build",
    binary: "grok",
    guide: "https://x.ai/cli",
};

const CODEX: Preset = Preset {
    agent: Agent::Codex,
    title: "ChatGPT via Codex",
    binary: "codex",
    guide: "https://developers.openai.com/codex/cli/",
};

// Presence is informational. Never execute a discovered binary or inspect token files.
fn installation(binary: &str, cancel: &AtomicBool) -> &'static str {
    for dir in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
        if cancel.load(Ordering::Relaxed) {
            return "Cancelled";
        }
        if Path::new(dir).join(binary).is_file() {
            return "Found in a standard location. Version and account unverified.";
        }
    }
    "Not found in standard locations."
}

enum Action {
    Check,
    Select(String),
}

fn panel(ui: &mut Ui, preset: &Preset, setup: &Setup) -> Option<Action> {
    let mut action = None;
    ui.strong(preset.title);
    if let Some(account) = setup
        .account
        .as_ref()
        .filter(|a| a.agent == preset.agent && a.billing == Billing::Subscription)
    {
        ui.horizontal_wrapped(|ui| {
            if let Some(used) = setup.used {
                ui.label(format!("{used}% of quota used"));
            }
            egui::ComboBox::from_id_salt(preset.binary)
                .selected_text(
                    setup
                        .selected
                        .as_ref()
                        .map_or("Select model", |c| c.model.as_str()),
                )
                .show_ui(ui, |ui| {
                    for model in &account.models {
                        if crate::ui::kit::choice::toggle(
                            ui,
                            setup
                                .selected
                                .as_ref()
                                .is_some_and(|c| &c.model == model)
                                .into(),
                            model,
                        )
                        .clicked()
                        {
                            action = Some(Action::Select(model.clone()));
                        }
                    }
                });
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    cfg!(unix) && setup.checking.is_none(),
                    crate::ui::kit::button("Check installation"),
                )
                .clicked()
            {
                action = Some(Action::Check);
            }
            ui.hyperlink_to("Installation guide ↗", preset.guide);
        });
        if let Some(status) = setup.status {
            ui.weak(status);
        }
    }
    action
}

impl Setup {
    pub(super) fn poll(&mut self) {
        if let Some(result) = Worker::poll(&mut self.checking) {
            self.status = Some(result.unwrap_or("Installation check stopped."));
        }
    }

    fn show(&mut self, ui: &mut Ui, preset: &Preset) {
        ui.push_id(preset.binary, |ui| match panel(ui, preset, self) {
            Some(Action::Check) => {
                if self.fixture {
                    self.status = Some("Example installation found. No program was run.");
                    return;
                }
                let binary = preset.binary;
                self.status = None;
                self.checking =
                    Worker::start("agent-installation", ui.ctx().clone(), move |cancel| {
                        installation(binary, cancel)
                    })
                    .ok();
                if self.checking.is_none() {
                    self.status = Some("Unable to start installation check.");
                }
            }
            Some(Action::Select(model)) => {
                if let Some(account) = &self.account {
                    self.selected = Some(Choice {
                        agent: preset.agent,
                        account: account.account.clone(),
                        model,
                    });
                }
            }
            None => (),
        });
    }
}

#[derive(Default)]
pub(in crate::ui) struct Subscriptions {
    codex: Setup,
    grok: Setup,
}

impl Subscriptions {
    #[cfg(feature = "storybook")]
    pub(super) fn use_fixtures(&mut self) {
        self.codex.fixture = true;
        self.grok.fixture = true;
    }

    pub(super) fn poll(&mut self) {
        self.codex.poll();
        self.grok.poll();
    }
    pub(super) fn show(&mut self, ui: &mut Ui) {
        ui.collapsing("Coding subscriptions", |ui| {
            ui.label("Installation checks run locally. Sign-in and sending are disabled until billing and tool access can be verified.");
            self.codex.show(ui, &CODEX);
            ui.separator();
            self.grok.show(ui, &GROK);
        });
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(&mut self, ui: &mut Ui) {
        ui.label("Offline example · No requests are sent.");
        self.codex.account.get_or_insert_with(|| Capabilities {
            agent: Agent::Codex,
            account: "fixture".into(),
            billing: Billing::Subscription,
            models: vec!["review-small".into(), "review-large".into()],
        });
        self.codex.used = Some(18);
        self.codex.show(ui, &CODEX);
        ui.separator();
        self.grok.account.get_or_insert_with(|| Capabilities {
            agent: Agent::GrokBuild,
            account: "fixture-grok".into(),
            billing: Billing::Subscription,
            models: vec!["example-fast".into(), "example-reasoning".into()],
        });
        self.grok.show(ui, &GROK);
    }
}
