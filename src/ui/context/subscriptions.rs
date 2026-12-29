//! Subscription setup stays separate from API keys and saved HTTP endpoints.
use super::{Worker, models::Registry};
use egui::Ui;
use reviewable_ai::connection::Connection;
use reviewable_ai::installation;
use reviewable_ai::{Agent, Billing, Capabilities, Choice};
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
enum Check {
    Protocol,
    Account,
}

enum Outcome {
    Located(Option<PathBuf>),
    Connected(Result<Connection, &'static str>),
    Checked(Result<String, &'static str>),
}

#[derive(Default)]
struct Setup {
    fixture: bool,
    connection: Option<Connection>,
    registered: Option<usize>,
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
    Disconnect,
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
            if ui.add(crate::ui::kit::button("Disconnect")).clicked() {
                action = Some(Action::Disconnect);
            }
        });
        if setup.selected.is_some() {
            ui.label("Available in Ask AI for this window.");
        }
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
                    if setup.ready && ui.add(crate::ui::kit::button("Sign in with browser")).on_hover_text("Sign in for this window. Closing Reviewable or disconnecting ends the session.").clicked() {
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
            Outcome::Connected(Ok(connection)) => {
                self.account = Some(connection.capabilities().clone());
                self.connection = Some(connection);
            }
            Outcome::Connected(Err(reason)) => self.status = reason.into(),
            Outcome::Located(path) => {
                self.ready = false;
                self.status = if path.is_none() {
                    "No executable found in system locations or on PATH.".into()
                } else {
                    String::new()
                };
                self.path = path;
            }
            Outcome::Checked(result) => {
                self.ready = result.is_ok();
                self.status = result.unwrap_or_else(String::from);
            }
        }
    }

    fn disconnect(&mut self, reason: &str) {
        self.connection = None;
        self.account = None;
        self.selected = None;
        self.used = None;
        self.status = reason.into();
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
                Some(Action::Disconnect) => {
                    self.disconnect("Disconnected.");
                }
                Some(Action::Cancel) => {
                    self.checking = None;
                    self.status = "Check cancelled.".into();
                }
                Some(action @ (Action::Locate | Action::Run(_))) => {
                    let agent = preset.agent;
                    if self.fixture {
                        if matches!(action, Action::Run(Check::Account)) {
                            self.account = Some(Capabilities {
                                agent,
                                account: "example".into(),
                                billing: Billing::Subscription,
                                models: vec!["example-fast".into(), "example-large".into()],
                            });
                            self.status.clear();
                            return;
                        }
                        let result = match action {
                            Action::Run(_) => {
                                Outcome::Checked(Ok("Example protocol responded.".into()))
                            }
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
                                if check == Check::Account {
                                    return Outcome::Connected(
                                        path.zip(root)
                                            .ok_or("Check the installation again.")
                                            .and_then(|(path, root)| {
                                                installation::sign_in(agent, &path, &root, cancel)
                                            }),
                                    );
                                }
                                let result = path
                                    .zip(root)
                                    .ok_or("Check the installation again.")
                                    .and_then(|(path, root)| {
                                        installation::probe(agent, &path, &root, cancel)
                                    });
                                Outcome::Checked(result)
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
    pub(super) fn retire(
        &mut self,
        registry: &mut Registry,
        active: impl Fn(usize) -> bool,
    ) -> bool {
        let mut changed = false;
        for setup in [&mut self.codex, &mut self.grok] {
            if setup.connection.as_ref().is_some_and(Connection::closed)
                && !setup.registered.is_some_and(&active)
            {
                setup.disconnect("CLI session ended. Sign in again.");
                changed = true;
            }
        }
        changed && self.sync_models(registry)
    }

    pub(super) fn leave(&mut self) {
        for setup in [&mut self.codex, &mut self.grok] {
            setup.checking = None;
        }
    }

    pub(super) fn connection(&self, id: usize) -> Option<Connection> {
        [&self.codex, &self.grok]
            .into_iter()
            .find(|s| s.registered == Some(id))?
            .connection
            .clone()
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        repository: Option<&Path>,
        registry: &mut Registry,
    ) -> bool {
        ui.collapsing("Coding subscriptions", |ui| {
            ui.label("Sign in for this window with a trusted CLI. Select a model to add it to Ask AI. Review each request before sharing code.");
            self.codex.show(ui, &CODEX, repository);
            ui.separator();
            self.grok.show(ui, &GROK, repository);
        });
        self.sync_models(registry)
    }

    fn sync_models(&mut self, registry: &mut Registry) -> bool {
        let mut dirty = false;
        for (setup, preset) in [(&mut self.codex, CODEX), (&mut self.grok, GROK)] {
            if let Some(id) = setup.registered {
                if registry
                    .find(id)
                    .is_some_and(|t| setup.selected.as_ref().is_some_and(|c| c.model == t.model))
                {
                    continue;
                }
                registry.connected.retain(|t| t.id != id);
                setup.registered = None;
                dirty = true;
            }
            if let Some(choice) = &setup.selected {
                setup.registered = Some(registry.connect(preset.title, &choice.model));
                dirty = true;
            }
        }
        dirty
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(&mut self, ui: &mut Ui) {
        self.use_fixtures();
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
    fn model_switch_and_disconnect_revoke_the_old_picker_id() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        let choice = |model: &str| Choice {
            agent: Agent::Codex,
            model: model.into(),
            account: "private".into(),
        };
        settings.codex.selected = Some(choice("first"));
        assert!(settings.sync_models(&mut registry));
        let first = settings.codex.registered.expect("id");
        settings.leave();
        assert!(registry.agent(first));
        assert!(!settings.sync_models(&mut registry));
        let saved = serde_json::to_string(&registry).expect("serialize");
        assert!(!saved.contains("first") && !saved.contains("private"));
        settings.codex.selected = Some(choice("second"));
        assert!(settings.sync_models(&mut registry));
        assert!(registry.find(first).is_none());
        let second = settings.codex.registered.expect("replacement");
        assert_ne!(first, second);
        settings.codex.disconnect("Session ended.");
        settings.sync_models(&mut registry);
        assert!(registry.find(second).is_none());
    }

    #[test]
    fn checking_again_revokes_sign_in_and_never_enables_sends() {
        let mut setup = Setup::default();
        setup.finish(Outcome::Located(Some("/usr/bin/codex".into())));
        setup.finish(Outcome::Checked(Ok(String::new())));
        assert!(setup.ready);
        setup.finish(Outcome::Connected(Err("Login expired.")));
        assert!(setup.account.is_none() && setup.selected.is_none());
        setup.finish(Outcome::Checked(Err("Changed version")));
        assert!(!setup.ready);
        setup.finish(Outcome::Located(None));
        assert!(setup.path.is_none() && !setup.ready);
    }
}
