//! Subscription setup stays separate from API keys and saved HTTP endpoints.
use super::Worker;
use egui::Ui;
use reviewable_ai::installation::{self, Check};
use reviewable_ai::{Agent, Billing, Capabilities, Choice};
use std::path::{Path, PathBuf};

enum Outcome {
    Located(Option<PathBuf>),
    Checked(Check, Result<String, &'static str>),
}

#[derive(Default)]
struct Setup {
    fixture: bool,
    checking: Option<Worker<Outcome>>,
    status: String,
    path: Option<PathBuf>,
    ready: bool,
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

enum Action {
    Locate,
    Run(Check),
    Cancel,
    Select(String),
}

fn panel(ui: &mut Ui, preset: &Preset, setup: &Setup, repository: Option<&Path>) -> Option<Action> {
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
                action = Some(Action::Locate);
            }
            ui.hyperlink_to("Installation guide ↗", preset.guide);
        });
        if let Some(path) = &setup.path {
            ui.label(path.to_string_lossy().as_ref());
            if !installation::system_entry(path) {
                ui.label("Found on PATH. Only system installations can run here.");
            } else if repository.is_none() && !setup.fixture {
                ui.label("Open a checkout to test this installation.");
            } else if setup.checking.is_none() {
                ui.horizontal_wrapped(|ui| {
                    if ui.add(crate::ui::kit::button("Test protocol")).on_hover_text("Run the listed CLI in a temporary home. Only proceed if you trust this installation.").clicked() {
                        action = Some(Action::Run(Check::Protocol));
                    }
                    if setup.ready && ui.add(crate::ui::kit::button("Test browser sign-in")).on_hover_text("Start a fresh browser login and check usage. The temporary session ends after this check.").clicked() {
                        action = Some(Action::Run(Check::Account));
                    }
                });
            }
        }
        if setup.checking.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                if ui.add(crate::ui::kit::button("Cancel")).clicked() {
                    action = Some(Action::Cancel);
                }
            });
        }
        if !setup.status.is_empty() {
            ui.label(&setup.status);
        }
    }
    action
}

impl Setup {
    fn finish(&mut self, result: Outcome) {
        match result {
            Outcome::Located(path) => {
                self.ready = false;
                self.status = if path.is_none() {
                    "No executable found in system locations or on PATH.".into()
                } else {
                    String::new()
                };
                self.path = path;
            }
            Outcome::Checked(check, result) => {
                if check == Check::Protocol {
                    self.ready = result.is_ok();
                }
                self.status = result.unwrap_or_else(String::from);
            }
        }
    }

    fn poll(&mut self) {
        if let Some(result) = Worker::poll(&mut self.checking) {
            match result {
                Ok(result) => self.finish(result),
                Err(_) => self.status = "Connection check stopped.".into(),
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, preset: &Preset, repository: Option<&Path>) {
        ui.push_id(preset.binary, |ui| {
            match panel(ui, preset, self, repository) {
                Some(Action::Cancel) => {
                    self.checking = None;
                    self.status = "Check cancelled.".into();
                }
                Some(action @ (Action::Locate | Action::Run(_))) => {
                    let agent = preset.agent;
                    if self.fixture {
                        let result = match action {
                            Action::Run(check) => Outcome::Checked(
                                check,
                                Ok(match check {
                                    Check::Protocol => "Example protocol responded.".into(),
                                    _ => {
                                        "Example account checked. Temporary session closed.".into()
                                    }
                                }),
                            ),
                            _ => Outcome::Located(Some(
                                Path::new("/run/current-system/sw/bin").join(preset.binary),
                            )),
                        };
                        self.finish(result);
                        return;
                    }
                    let path = self.path.clone();
                    let root = repository.map(Path::to_owned);
                    self.status.clear();
                    self.checking =
                        Worker::start("subscription-check", ui.ctx().clone(), move |cancel| {
                            if let Action::Run(check) = action {
                                let result = path
                                    .zip(root)
                                    .ok_or("Check the installation again.")
                                    .and_then(|(path, root)| {
                                        installation::check(agent, &path, &root, check, cancel)
                                    });
                                Outcome::Checked(check, result)
                            } else {
                                Outcome::Located(installation::locate(agent, cancel))
                            }
                        })
                        .ok();
                    if self.checking.is_none() {
                        self.status = "Unable to start connection check.".into();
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
            }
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
    pub(super) fn show(&mut self, ui: &mut Ui, repository: Option<&Path>) {
        ui.collapsing("Coding subscriptions", |ui| {
            ui.label("Connection tests only. Run only trusted tools. Browser sign-in is temporary and sends no code. Ask AI via subscription is disabled.");
            self.codex.show(ui, &CODEX, repository);
            ui.separator();
            self.grok.show(ui, &GROK, repository);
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
        self.codex.show(ui, &CODEX, None);
        ui.separator();
        self.grok.account.get_or_insert_with(|| Capabilities {
            agent: Agent::GrokBuild,
            account: "fixture-grok".into(),
            billing: Billing::Subscription,
            models: vec!["example-fast".into(), "example-reasoning".into()],
        });
        self.grok.show(ui, &GROK, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checking_again_revokes_sign_in_and_never_enables_sends() {
        let mut setup = Setup::default();
        setup.finish(Outcome::Located(Some("/usr/bin/codex".into())));
        setup.finish(Outcome::Checked(Check::Protocol, Ok(String::new())));
        assert!(setup.ready);
        setup.finish(Outcome::Checked(Check::Account, Ok("Usage checked".into())));
        assert!(setup.account.is_none() && setup.selected.is_none());
        setup.finish(Outcome::Checked(Check::Protocol, Err("Changed version")));
        assert!(!setup.ready);
        setup.finish(Outcome::Located(None));
        assert!(setup.path.is_none() && !setup.ready);
    }
}
