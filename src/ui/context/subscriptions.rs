//! Subscription setup stays separate from API keys and saved HTTP endpoints.
use super::{Worker, models::Registry};
use egui::Ui;
use reviewable_ai::connection::Connection;
use reviewable_ai::installation::{self, Installation};
use reviewable_ai::{Agent, Billing, Capabilities, Choice};
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
enum Check {
    Locate(Option<PathBuf>),
    Remember,
    Forget,
    Protocol,
    Account,
}

impl Check {
    fn run(
        self,
        agent: Agent,
        cli: Option<Installation>,
        root: Option<PathBuf>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Outcome {
        let Some(root) = root else {
            return Outcome::Located(Err("Open a checkout to check this installation."), false);
        };
        let input = cli.ok_or("Check the installation again.");
        match self {
            Self::Locate(custom) => {
                let result = installation::discover(agent, custom, &root, cancel);
                Outcome::Located(result.candidate.map(Candidate::Real), result.preferred)
            }
            Self::Remember => Outcome::Preference(
                input
                    .and_then(|cli| installation::remember(&cli, &root, cancel))
                    .map(|_| true),
            ),
            Self::Forget => Outcome::Preference(installation::forget(agent, &root).map(|()| false)),
            Self::Account => {
                Outcome::Connected(input.and_then(|cli| installation::sign_in(&cli, &root, cancel)))
            }
            Self::Protocol => {
                Outcome::Checked(input.and_then(|cli| installation::probe(&cli, &root, cancel)))
            }
        }
    }
}

enum Candidate {
    Real(Installation),
    Example { path: PathBuf, approved: bool },
}

impl Candidate {
    fn approve(&mut self) {
        match self {
            Self::Real(cli) => cli.approve(),
            Self::Example { approved, .. } => *approved = true,
        }
    }

    fn display(&self, ui: &mut Ui) -> bool {
        let (path, target, approved) = match self {
            Self::Real(cli) => (cli.entry(), cli.target(), cli.approved()),
            Self::Example { path, approved } => (path.as_path(), path.as_path(), *approved),
        };
        ui.label(path.display().to_string());
        if path != target {
            ui.label(format!("Resolves to {}", target.display()));
        }
        approved
    }
}

enum Outcome {
    Located(Result<Candidate, &'static str>, bool),
    Preference(Result<bool, &'static str>),
    Connected(Result<Connection, &'static str>),
    Checked(Result<String, &'static str>),
}

#[derive(Default)]
struct Setup {
    fixture: bool,
    example_preference: Option<PathBuf>,
    preferred: bool,
    connection: Option<Connection>,
    registered: Option<usize>,
    checking: Option<Worker<Outcome>>,
    // A disk change may have committed before the UI receives its result.
    // Retain it when the settings tab closes and serialize further choices.
    preference: Option<Worker<Outcome>>,
    status: String,
    candidate: Option<Candidate>,
    custom: Option<String>,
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
    Edit,
    Approve,
    Run(Check),
    Cancel,
    Select(String),
    Disconnect,
}

fn panel(
    ui: &mut Ui,
    preset: &Preset,
    setup: &mut Setup,
    repository: Option<&Path>,
) -> Option<Action> {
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
            ui.label("Ask AI sends your question and attached code directly to the provider on Send or Retry.");
        }
    } else {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    cfg!(unix) && !setup.busy(),
                    crate::ui::kit::button("Check installation"),
                )
                .clicked()
            {
                action = Some(Action::Run(Check::Locate(None)));
            }
            if ui
                .add_enabled(
                    cfg!(unix) && !setup.busy(),
                    crate::ui::kit::button("Custom path…"),
                )
                .clicked()
            {
                action = Some(Action::Edit);
            }
            ui.hyperlink_to("Installation guide ↗", preset.guide);
        });
        if let Some(path) = &mut setup.custom {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(path).hint_text("Absolute path to the CLI"));
                if ui
                    .add_enabled(!path.is_empty(), crate::ui::kit::button("Check path"))
                    .clicked()
                {
                    action = Some(Action::Run(Check::Locate(Some(PathBuf::from(
                        path.as_str(),
                    )))));
                }
            });
        }
        if let Some(candidate) = &setup.candidate {
            if !candidate.display(ui) {
                if setup.preferred {
                    ui.label(
                        "The saved executable changed. Review the new file before approving it.",
                    );
                }
                ui.label("This CLI runs as you and handles sign-in and shared code. Approve only a file you trust.");
                ui.add_enabled_ui(!setup.busy(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(crate::ui::kit::button("Approve for this window")).clicked() {
                            action = Some(Action::Approve);
                        }
                        if ui.add(crate::ui::kit::button("Approve and remember"))
                            .on_hover_text("Use this file first for this provider across app restarts. Changes require fresh approval.").clicked() {
                            action = Some(Action::Run(Check::Remember));
                        }
                    });
                });
            } else if repository.is_none() && !setup.fixture {
                ui.label("Open a checkout to test this installation.");
            } else if !setup.busy() {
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
        if setup.preferred && !setup.busy()
            && ui.add(crate::ui::kit::button("Forget saved CLI")).on_hover_text("Clear this provider’s saved path and approval. Check installation to search PATH again.").clicked() {
            action = Some(Action::Run(Check::Forget));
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
    fn busy(&self) -> bool {
        self.checking.is_some() || self.preference.is_some()
    }

    fn finish(&mut self, result: Outcome) {
        match result {
            Outcome::Connected(Ok(connection)) => {
                self.account = Some(connection.capabilities().clone());
                self.connection = Some(connection);
            }
            Outcome::Connected(Err(reason)) => self.status = reason.into(),
            Outcome::Preference(Ok(remember)) => {
                self.preferred = remember;
                self.ready = false;
                if remember {
                    if let Some(cli) = &mut self.candidate {
                        cli.approve();
                    }
                } else {
                    self.candidate = None;
                    self.status = "Saved CLI forgotten. Check installation to search PATH.".into();
                }
            }
            Outcome::Preference(Err(error)) => self.status = error.into(),
            Outcome::Located(result, preferred) => {
                self.preferred = preferred;
                self.ready = false;
                self.status = result.as_ref().err().copied().unwrap_or_default().into();
                self.candidate = result.ok();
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
        if let Some(result) =
            Worker::poll(&mut self.preference).or_else(|| Worker::poll(&mut self.checking))
        {
            match result {
                Ok(result) => self.finish(result),
                Err(_) => self.status = "Connection check stopped.".into(),
            }
        }
    }

    fn example_check(&mut self, check: Check, preset: &Preset) {
        let result = match check {
            Check::Account => {
                self.account = Some(Capabilities {
                    agent: preset.agent,
                    account: "example".into(),
                    billing: Billing::Subscription,
                    models: vec!["example-fast".into(), "example-large".into()],
                });
                self.status.clear();
                return;
            }
            Check::Protocol => Outcome::Checked(Ok("Example protocol responded.".into())),
            Check::Locate(custom) => {
                let path = custom
                    .or_else(|| self.example_preference.clone())
                    .unwrap_or_else(|| {
                        Path::new("/home/demo/.nix-profile/bin").join(preset.binary)
                    });
                let approved = self.example_preference.as_ref() == Some(&path);
                Outcome::Located(Ok(Candidate::Example { approved, path }), approved)
            }
            Check::Remember => {
                if let Some(Candidate::Example { path, .. }) = &self.candidate {
                    self.example_preference = Some(path.clone());
                }
                Outcome::Preference(Ok(true))
            }
            Check::Forget => {
                self.example_preference = None;
                Outcome::Preference(Ok(false))
            }
        };
        self.finish(result);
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
                Some(Action::Approve) => {
                    if let Some(cli) = &mut self.candidate {
                        cli.approve();
                    }
                }
                Some(Action::Edit) => {
                    self.preferred = false;
                    self.custom = Some(String::new());
                    self.ready = false;
                    self.candidate = None;
                    self.status.clear();
                }
                Some(Action::Run(check)) => {
                    if matches!(check, Check::Locate(_)) {
                        self.preferred = false;
                        self.ready = false;
                        self.candidate = None;
                        self.custom = None;
                    }
                    let agent = preset.agent;
                    if self.fixture {
                        self.example_check(check, preset);
                        return;
                    }
                    let cli = match &self.candidate {
                        Some(Candidate::Real(cli)) => Some(cli.clone()),
                        _ => None,
                    };
                    let root = repository.map(Path::to_owned);
                    self.status.clear();
                    let slot = if matches!(check, Check::Remember | Check::Forget) {
                        &mut self.preference
                    } else {
                        &mut self.checking
                    };
                    *slot = Worker::start("subscription-check", ui.ctx().clone(), move |cancel| {
                        check.run(agent, cli, root, cancel)
                    })
                    .ok();
                    if slot.is_none() {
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
            ui.label(
                "Sign in for this window with a trusted CLI. Select a model to add it to Ask AI.",
            );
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
    fn leaving_settings_does_not_drop_pending_forget() {
        let mut settings = Subscriptions::default();
        settings.codex.finish(Outcome::Located(
            Ok(Candidate::Example {
                path: "/home/demo/tools/codex".into(),
                approved: true,
            }),
            true,
        ));
        settings.codex.finish(Outcome::Checked(Ok(String::new())));
        let (send, receive) = std::sync::mpsc::channel();
        settings.codex.preference = Some(Worker::fixture(std::sync::Arc::default(), receive));
        settings.leave();
        assert!(settings.codex.busy());
        assert!(send.send(Outcome::Preference(Ok(false))).is_ok());
        settings.poll();
        assert!(!settings.codex.preferred && !settings.codex.ready && !settings.codex.busy());
        assert!(settings.codex.candidate.is_none());
    }

    #[test]
    fn checking_again_revokes_sign_in_and_never_enables_sends() {
        let mut setup = Setup::default();
        setup.finish(Outcome::Located(
            Ok(Candidate::Example {
                path: "/usr/bin/codex".into(),
                approved: true,
            }),
            false,
        ));
        setup.finish(Outcome::Checked(Ok(String::new())));
        assert!(setup.ready);
        setup.finish(Outcome::Connected(Err("Login expired.")));
        assert!(setup.account.is_none() && setup.selected.is_none());
        setup.finish(Outcome::Checked(Err("Changed version")));
        assert!(!setup.ready);
        setup.finish(Outcome::Located(Err("Missing"), false));
        assert!(setup.candidate.is_none() && !setup.ready);
    }
}
