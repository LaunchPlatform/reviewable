//! Window-local CLI connections and the models exposed in Ask AI.
mod choices;
use super::{Worker, models::Registry};
use crate::ui::kit;
use egui::Ui;
use reviewable_ai::connection::Connection;
use reviewable_ai::installation::{self, Checkout, Installation, SavedLogin};
use reviewable_ai::{Agent, Billing, Capabilities};
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
enum Check {
    Locate(Option<PathBuf>),
    Remember,
    Forget,
    Protocol,
    Account,
    RememberAccount,
}

impl Check {
    fn run(
        self,
        agent: Agent,
        cli: Option<Installation>,
        root: &Checkout,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Outcome {
        let input = cli.ok_or("Check the installation again.");
        match self {
            Self::Locate(custom) => {
                let result = installation::discover(agent, custom, root, cancel);
                Outcome::Located(result.candidate.map(Candidate::Real), result.preferred)
            }
            Self::Remember => Outcome::Preference(
                input
                    .and_then(|cli| installation::remember(&cli, root, cancel))
                    .map(|_| true),
            ),
            Self::Forget => Outcome::Preference(installation::forget(agent, root).map(|()| false)),
            Self::RememberAccount => Outcome::Connected(
                input.and_then(|cli| installation::sign_in_remembered(&cli, root, cancel)),
            ),
            Self::Account => {
                Outcome::Connected(input.and_then(|cli| installation::sign_in(&cli, root, cancel)))
            }
            Self::Protocol => {
                Outcome::Checked(input.and_then(|cli| installation::probe(&cli, root, cancel)))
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
    Restored(Option<(SavedLogin, Result<Connection, &'static str>)>),
    SignedOut(Result<(), &'static str>),
    Located(Result<Candidate, &'static str>, bool),
    Preference(Result<bool, &'static str>),
    Connected(Result<Connection, &'static str>),
    Checked(Result<String, &'static str>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Verification {
    #[default]
    Pending,
    Verified,
    Configured,
}

#[derive(Default)]
struct Setup {
    checkout: Checkout,
    validating: Option<Worker<()>>,
    restoring: Option<Worker<Outcome>>,
    login_checked: bool,
    saved_login: Option<SavedLogin>,
    fixture: bool,
    example_preference: Option<PathBuf>,
    preferred: bool,
    connection: Option<Connection>,
    registered: Vec<usize>,
    // Preserve open composer destinations only for this exact login.
    inactive: std::collections::HashMap<String, usize>,
    pending: Option<Check>,
    draft: Option<Preferences>,
    checking: Option<Worker<Outcome>>,
    // A disk change may have committed before the UI receives its result.
    // Retain it when the settings tab closes and serialize further choices.
    preference: Option<Worker<Outcome>>,
    status: String,
    candidate: Option<Candidate>,
    custom: Option<String>,
    verification: Verification,
    account: Option<Capabilities>,

    used: Option<u8>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(super) struct Preferences {
    // Model IDs for offline editing only. Live targets require a fresh account.
    #[serde(default)]
    pub(super) catalog: Vec<String>,
    pub(super) selected: Vec<String>,
    pub(super) aliases: std::collections::BTreeMap<String, String>,
    access: reviewable_ai::provider::Access,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            catalog: Vec::new(),
            selected: Vec::new(),
            aliases: std::collections::BTreeMap::new(),
            access: super::models::new_access(),
        }
    }
}

impl Preferences {
    fn deselect(&mut self, model: &str) {
        self.selected.retain(|id| id != model);
        self.aliases.remove(model);
    }

    fn edit(&mut self, ui: &mut Ui, live: Option<&[String]>) {
        let catalog = live.map_or(
            choices::Catalog::Saved(&self.catalog),
            choices::Catalog::Live,
        );
        match choices::show(ui, catalog, &self.selected, &mut self.aliases) {
            Some(choices::Action::Select(model)) => self.selected.push(model),
            Some(choices::Action::Remove(model)) => {
                // Older settings only stored the selected IDs.
                if live.is_none() && !self.catalog.contains(&model) {
                    self.catalog.push(model.clone());
                }
                self.deselect(&model);
            }
            None => {}
        }
    }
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
    title: "Codex CLI",
    binary: "codex",
    guide: "https://developers.openai.com/codex/cli/",
};

pub(super) const CLI: [&str; 2] = [CODEX.title, GROK.title];

pub(super) fn short_name(id: &str) -> String {
    let mut words = id.split(['-', '_']).filter(|w| !w.is_empty());
    let Some(first) = words.next() else {
        return id.to_owned();
    };
    let mut name = if first.eq_ignore_ascii_case("gpt") {
        "GPT".to_owned()
    } else {
        title(first)
    };
    for word in words {
        name.push(
            if name == "GPT" && word.starts_with(|c: char| c.is_ascii_digit()) {
                '-'
            } else {
                ' '
            },
        );
        name.push_str(&title(word));
    }
    name
}

fn title(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first.to_uppercase().chain(chars).collect()
}

enum Action {
    Edit,
    Approve,
    Run(Check),
    Cancel,
    Refresh,
}

fn refresh_controls(ui: &mut Ui, setup: &Setup) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if setup.checking.is_some() {
            ui.spinner();
            ui.label("Refreshing models…");
        } else if super::models::action(ui, "arrow-clockwise", "Refresh models") {
            action = Some(Action::Refresh);
        }
        if !setup.status.is_empty() {
            ui.weak(&setup.status);
        }
    });
    if setup.keyring_failed() {
        ui.weak(
            "Could not save sign-in. Check your keyring. This connection lasts for this window.",
        );
    }
    action
}

fn panel(ui: &mut Ui, prefs: &Preferences, preset: &Preset, setup: &mut Setup) -> Option<Action> {
    let mut action = None;
    let account = setup
        .account
        .as_ref()
        .filter(|a| a.agent == preset.agent && a.billing == Billing::Subscription);
    let stage = if setup.ready() {
        2
    } else {
        usize::from(setup.candidate.is_some())
    };
    ui.horizontal_wrapped(|ui| {
        super::models::vendors::mark(ui, preset.title);
        ui.strong(preset.title);
        if let Some(used) = setup.used {
            ui.weak(format!("{used}% of quota used"));
        }
    });
    if let Some(account) = account {
        let draft = setup.draft.get_or_insert_with(|| prefs.clone());
        draft.edit(ui, Some(&account.models));
        let action = refresh_controls(ui, setup);
        if let Some(draft) = &mut setup.draft {
            super::models::permissions(ui, &mut draft.access);
        }
        return action;
    }
    ui.horizontal_wrapped(|ui| {
        for (i, title) in ["Find CLI", "Verify", "Sign in", "Models"]
            .iter()
            .enumerate()
        {
            if i > 0 {
                kit::icon(ui, "caret-right", 12.);
            }
            match i.cmp(&stage) {
                std::cmp::Ordering::Less => {
                    kit::icon(ui, "check", 14.);
                    ui.weak(*title);
                }
                std::cmp::Ordering::Equal => {
                    ui.colored_label(kit::accent(ui), format!("{}  {title}", i + 1));
                }
                std::cmp::Ordering::Greater => {
                    ui.weak(format!("{}  {title}", i + 1));
                }
            }
        }
    });
    ui.add_space(4.);
    if !cfg!(any(unix, windows)) {
        ui.weak("CLI sign-in is unavailable on this platform.");
        return None;
    }
    if setup.restoring.is_some() {
        ui.label("Checking saved Codex sign-in…");
        return None;
    }
    if setup.busy() || setup.pending.is_some() {
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            ui.label(if setup.ready() {
                "Finish signing in in your browser…"
            } else if setup.candidate.is_some() {
                "Verifying installation…"
            } else {
                "Looking for the CLI…"
            });
            if setup.checking.is_some() && ui.add(kit::button("Cancel")).clicked() {
                action = Some(Action::Cancel);
            }
        });
        return action;
    }
    if !setup.status.is_empty() {
        ui.label(&setup.status);
    }
    if let Some(candidate) = &setup.candidate {
        let approved = candidate.display(ui);
        if !approved {
            if setup.preferred {
                ui.label("The saved executable changed. Review the new file before approving it.");
            }
            ui.label(
                "Only approve a CLI you trust. It runs as you and handles sign-in and shared code.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            if !approved {
                if kit::primary(ui, "shield-check", "Approve once", kit::Readiness::Ready) {
                    action = Some(Action::Approve);
                }
                if super::models::action(ui, "floppy-disk", "Approve and remember") {
                    action = Some(Action::Run(Check::Remember));
                }
            } else if setup.ready() {
                if kit::primary(
                    ui,
                    "arrow-square-out",
                    "Sign in with browser",
                    kit::Readiness::Ready,
                ) {
                    action = Some(Action::Run(
                        if preset.agent == Agent::Codex && setup.preferred {
                            Check::RememberAccount
                        } else {
                            Check::Account
                        },
                    ));
                }
            } else if super::models::action(ui, "arrow-clockwise", "Verify CLI") {
                action = Some(Action::Run(Check::Protocol));
            }
            if ui.link("Change path").clicked() {
                action = Some(Action::Edit);
            }
        });
    } else {
        if let Some(path) = &mut setup.custom {
            ui.add(egui::TextEdit::singleline(path).hint_text("Absolute path to the CLI"));
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(path) = &setup.custom
                && !path.is_empty()
                && super::models::action(ui, "magnifying-glass", "Check path")
            {
                action = Some(Action::Run(Check::Locate(Some(PathBuf::from(path)))));
            }
            if kit::primary(
                ui,
                "magnifying-glass",
                &format!("Find {}", preset.binary),
                kit::Readiness::Ready,
            ) {
                action = Some(Action::Run(Check::Locate(None)));
            }
            if setup.custom.is_none() && ui.link("Custom path…").clicked() {
                action = Some(Action::Edit);
            }
            ui.hyperlink_to("Install ↗", preset.guide);
        });
    }
    if setup.preferred && ui.link("Forget saved CLI").clicked() {
        action = Some(Action::Run(Check::Forget));
    }
    action
}
impl Setup {
    fn keyring_failed(&self) -> bool {
        self.preferred
            && self
                .connection
                .as_ref()
                .is_some_and(|c| c.capabilities().agent == Agent::Codex && !c.saved_login())
    }

    fn ready(&self) -> bool {
        self.verification != Verification::Pending
    }
    fn busy(&self) -> bool {
        self.checking.is_some() || self.preference.is_some()
    }

    fn finish(&mut self, result: Outcome) {
        match result {
            Outcome::Restored(None) => self.login_checked = true,
            Outcome::Restored(Some((login, result))) => {
                self.login_checked = true;
                self.preferred = true;
                self.saved_login = Some(login);
                self.finish(Outcome::Connected(result));
            }
            Outcome::SignedOut(result) => {
                if result.is_ok() {
                    self.saved_login = None;
                }
                self.status = result.err().unwrap_or_default().into();
            }
            Outcome::Connected(Ok(connection)) => {
                self.status = if self.account.is_some() {
                    "Model list refreshed.".into()
                } else {
                    String::new()
                };
                if let Some(login) = connection.login_reference() {
                    self.saved_login = Some(login);
                }
                self.verification = Verification::Verified;
                self.account = Some(connection.capabilities().clone());
                self.connection = Some(connection);
            }
            Outcome::Connected(Err(reason)) => self.status = reason.into(),
            Outcome::Preference(Ok(remember)) => {
                self.saved_login = None;
                self.preferred = remember;
                self.verification = Verification::Pending;
                if remember {
                    if let Some(cli) = &mut self.candidate {
                        cli.approve();
                        self.pending = Some(Check::Protocol);
                    }
                } else {
                    self.candidate = None;
                    self.status = "Saved CLI forgotten. Check installation to search PATH.".into();
                }
            }
            Outcome::Preference(Err(error)) => self.status = error.into(),
            Outcome::Located(result, preferred) => {
                self.preferred = preferred;
                self.verification = Verification::Pending;
                self.status = result.as_ref().err().copied().unwrap_or_default().into();
                self.candidate = result.ok();
                self.pending =
                    (matches!(&self.candidate, Some(Candidate::Real(cli)) if cli.approved())
                        || matches!(
                            &self.candidate,
                            Some(Candidate::Example { approved: true, .. })
                        ))
                    .then_some(Check::Protocol);
            }
            Outcome::Checked(result) => {
                self.verification = if result.is_ok() {
                    Verification::Verified
                } else {
                    Verification::Pending
                };
                self.status = result.unwrap_or_else(String::from);
            }
        }
    }

    fn sign_out(&mut self, ctx: &egui::Context) {
        self.disconnect("");
        if let Some(login) = self.saved_login.clone() {
            let root = self.checkout.clone();
            self.status = "Removing saved sign-in…".into();
            self.preference = Worker::start("codex-sign-out", ctx.clone(), move |_| {
                Outcome::SignedOut(login.sign_out(&root))
            })
            .ok();
            if self.preference.is_none() {
                self.status = "Could not remove saved sign-in. Try Remove again.".into();
            }
        }
    }

    fn disconnect(&mut self, reason: &str) {
        // A refresh failure can end the session while the editor is still open.
        self.checking = None;
        self.inactive.clear();
        self.validating = None;
        self.connection = None;
        self.account = None;
        if self.verification == Verification::Configured {
            self.verification = Verification::Verified;
        }
        self.used = None;
        self.status = reason.into();
    }

    fn poll(&mut self) {
        if let Some(result) = Worker::poll(&mut self.restoring)
            .or_else(|| Worker::poll(&mut self.preference))
            .or_else(|| Worker::poll(&mut self.checking))
        {
            match result {
                Ok(result) => self.finish(result),
                Err(_) => self.status = "Connection check stopped.".into(),
            }
        }
    }

    fn example_check(&mut self, check: Check, preset: &Preset) {
        let result = match check {
            Check::Account | Check::RememberAccount => {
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
                        if cfg!(windows) {
                            Path::new(r"C:\Users\demo\bin")
                                .join(preset.binary)
                                .with_extension("exe")
                        } else {
                            Path::new("/home/demo/.nix-profile/bin").join(preset.binary)
                        }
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

    fn show(&mut self, ui: &mut Ui, preset: &Preset, prefs: &Preferences) {
        ui.push_id(preset.binary, |ui| {
            let event = panel(ui, prefs, preset, self);
            let action = if let Some(check) = self.pending.take() {
                Some(Action::Run(check))
            } else {
                event
            };
            if action.is_some() {
                ui.ctx().request_repaint();
            }
            match action {
                Some(Action::Cancel) => {
                    self.checking = None;
                    self.status = "Check cancelled.".into();
                }
                Some(Action::Approve) => {
                    if let Some(cli) = &mut self.candidate {
                        cli.approve();
                        self.preferred = false;
                        self.pending = Some(Check::Protocol);
                    }
                }
                Some(Action::Edit) => {
                    self.preferred = false;
                    self.custom = Some(String::new());
                    self.verification = Verification::Pending;
                    self.candidate = None;
                    self.status.clear();
                }
                Some(Action::Run(check)) => {
                    if matches!(check, Check::Locate(_)) {
                        self.preferred = false;
                        self.verification = Verification::Pending;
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
                    let root = self.checkout.clone();
                    self.status.clear();
                    let slot = if matches!(check, Check::Remember | Check::Forget) {
                        &mut self.preference
                    } else {
                        &mut self.checking
                    };
                    *slot = Worker::start("subscription-check", ui.ctx().clone(), move |cancel| {
                        check.run(agent, cli, &root, cancel)
                    })
                    .ok();
                    if slot.is_none() {
                        self.status = "Unable to start connection check.".into();
                    }
                }
                Some(Action::Refresh) => {
                    if let Some(connection) = self.connection.clone() {
                        self.status.clear();
                        self.checking =
                            Worker::start("refresh-models", ui.ctx().clone(), move |cancel| {
                                Outcome::Connected(connection.refresh(cancel))
                            })
                            .ok();
                        if self.checking.is_none() {
                            self.status = "Could not refresh models.".into();
                        }
                    } else if self.fixture {
                        self.status = "Model list refreshed.".into();
                    }
                }
                None => (),
            }
        });
    }
}

#[derive(Default)]
pub(in crate::ui) struct Subscriptions {
    started: bool,
    codex: Setup,
    grok: Setup,
    logged_models: Option<crate::diagnostics::capture::Models>,
}

impl Subscriptions {
    pub(super) fn shutdown(mut self) {
        // Closing the editor can cancel discovery, but removal must
        // finish even when the user immediately quits the application.
        let mut pending = self.codex.preference.take();
        drop(self);
        // A locked desktop keyring can leave the OS prompt unanswered.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while pending.is_some()
            && std::time::Instant::now() < deadline
            && Worker::poll(&mut pending).is_none()
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    pub(super) fn startup(
        &mut self,
        ctx: &egui::Context,
        repository: Option<&Path>,
        lookup: impl FnOnce(&Checkout) -> Option<SavedLogin> + Send + 'static,
    ) {
        for setup in [&mut self.codex, &mut self.grok] {
            setup.checkout.update(repository);
            let _ = Worker::poll(&mut setup.validating);
            if setup.validating.is_none()
                && let Some(connection) = &setup.connection
                && connection.needs_check()
            {
                let session = connection.clone();
                setup.validating = Worker::start("check-cli-paths", ctx.clone(), move |cancel| {
                    if !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        session.check_checkout();
                    }
                })
                .ok();
            }
        }
        if self.started || self.codex.fixture || !cfg!(any(unix, windows)) {
            return;
        }
        self.started = true;
        let setup = &mut self.codex;
        let root = setup.checkout.clone();
        setup.restoring = Worker::start("restore-codex", ctx.clone(), move |cancel| {
            Outcome::Restored(lookup(&root).map(|login| {
                let result = login.resume(&root, cancel);
                (login, result)
            }))
        })
        .ok();
    }

    pub(super) fn status(&self, index: usize) -> Option<&str> {
        let setup = [&self.codex, &self.grok][index];
        if setup.restoring.is_some() {
            Some("Checking saved sign-in…")
        } else if setup.account.is_none()
            && !setup.status.is_empty()
            && (setup.saved_login.is_some() || (index == 0 && !setup.login_checked))
        {
            Some(&setup.status)
        } else if setup.keyring_failed() {
            Some("Connected for this window only. Check your keyring.")
        } else {
            None
        }
    }

    pub(super) fn configured(&self, index: usize, prefs: &Preferences) -> bool {
        let setup = [&self.codex, &self.grok][index];
        setup.saved_login.is_some()
            || setup.account.is_some()
            || !prefs.catalog.is_empty()
            || !prefs.selected.is_empty()
    }

    pub(super) fn restoring(&self, index: usize) -> bool {
        let setup = [&self.codex, &self.grok][index];
        setup.restoring.is_some() || setup.preference.is_some()
    }

    #[cfg(any(test, feature = "storybook"))]
    pub(super) fn use_fixtures(&mut self) {
        self.codex.fixture = true;
        self.grok.fixture = true;
    }

    pub(super) fn poll(&mut self, registry: &mut Registry) -> bool {
        let mut changed = false;
        let mut cached = false;
        for (setup, prefs) in [&mut self.codex, &mut self.grok]
            .into_iter()
            .zip(&mut registry.cli)
        {
            setup.poll();
            if let Some(account) = &setup.account
                && setup.verification == Verification::Verified
            {
                if prefs.catalog != account.models {
                    prefs.catalog.clone_from(&account.models);
                    cached = true;
                }
                setup.verification = Verification::Configured;
                changed = true;
            }
        }
        (changed && self.sync_models(registry)) || cached
    }
    pub(super) fn retire(
        &mut self,
        registry: &mut Registry,
        active: impl Fn(usize) -> bool,
    ) -> bool {
        let mut changed = false;
        for setup in [&mut self.codex, &mut self.grok] {
            if setup.connection.as_ref().is_some_and(Connection::closed)
                && !setup.registered.iter().copied().any(&active)
            {
                setup.disconnect("CLI session ended. Sign in again.");
                changed = true;
            }
        }
        let dirty = changed && self.sync_models(registry);
        if crate::diagnostics::capture::enabled() {
            let current = crate::diagnostics::capture::Models {
                signed_in: self.codex.account.is_some(),
                saved: registry.cli[0].selected.len(),
                active: self.codex.registered.len(),
            };
            if self.logged_models != Some(current) {
                self.logged_models = Some(current);
                current.record();
            }
        }
        dirty
    }

    pub(super) fn leave(&mut self) {
        for setup in [&mut self.codex, &mut self.grok] {
            setup.draft = None;
            setup.pending = None;
            // Discovery and login belong to the editor. A catalog refresh
            // belongs to the connected session, like the model picker.
            if setup.account.is_none() {
                setup.checking = None;
            }
        }
    }

    pub(super) fn connection(&self, id: usize) -> Option<Connection> {
        [&self.codex, &self.grok]
            .into_iter()
            .find(|s| s.registered.contains(&id))?
            .connection
            .clone()
    }

    fn setup(&mut self, index: usize) -> (&mut Setup, Preset) {
        [(&mut self.codex, CODEX), (&mut self.grok, GROK)]
            .into_iter()
            .nth(index)
            .expect("known CLI")
    }

    pub(super) fn signed_in(&self, index: usize) -> bool {
        [&self.codex, &self.grok][index].account.is_some()
    }

    pub(super) fn begin_setup(&mut self, index: usize) {
        // Even unused slots in older registries have serialized permissions.
        self.setup(index).0.draft = Some(Preferences::default());
    }

    pub(super) fn remove_provider(
        &mut self,
        ctx: &egui::Context,
        registry: &mut Registry,
        index: usize,
    ) {
        let (setup, preset) = self.setup(index);
        setup.draft = None;
        // An empty saved_login is conclusive only after the startup lookup.
        if cfg!(any(unix, windows))
            && preset.agent == Agent::Codex
            && !setup.fixture
            && !setup.login_checked
            && setup.account.is_none()
        {
            setup.status = "Check for a saved Codex sign-in before removing this provider.".into();
            return;
        }
        setup.sign_out(ctx);
        registry.cli[index] = Preferences::default();
        self.sync_models(registry);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, prefs: &Preferences, index: usize) {
        let (setup, preset) = self.setup(index);
        setup.show(ui, &preset, prefs);
    }

    pub(super) fn edit_saved(&mut self, ui: &mut Ui, prefs: &Preferences, index: usize) {
        let draft = self
            .setup(index)
            .0
            .draft
            .get_or_insert_with(|| prefs.clone());
        draft.edit(ui, None);
        super::models::permissions(ui, &mut draft.access);
    }

    pub(super) fn save(&mut self, registry: &mut Registry, index: usize) {
        let setup = self.setup(index).0;
        if let Some(mut draft) = setup.draft.take() {
            // A refresh or reconnect may have replaced the catalog during editing.
            if let Some(account) = &setup.account {
                draft.catalog.clone_from(&account.models);
            }
            registry.cli[index] = draft;
            self.sync_models(registry);
        }
    }

    fn sync_models(&mut self, registry: &mut Registry) -> bool {
        let mut dirty = false;
        for (index, (setup, preset)) in [(&mut self.codex, CODEX), (&mut self.grok, GROK)]
            .into_iter()
            .enumerate()
        {
            let prefs = &registry.cli[index];
            let available = |model: &String| {
                setup
                    .account
                    .as_ref()
                    .is_some_and(|a| a.models.contains(model))
            };
            let models = prefs
                .selected
                .iter()
                .filter(|model| available(model))
                .cloned()
                .collect::<Vec<_>>();
            setup.registered.retain(|id| {
                if let Some(target) = registry.find(*id) {
                    if models.contains(&target.model) {
                        return true;
                    }
                    if setup.account.is_some() {
                        setup.inactive.insert(target.model.clone(), *id);
                    }
                }
                registry.connected.retain(|t| t.id != *id);
                registry.efforts.remove(id);
                dirty = true;
                false
            });
            for model in &models {
                if setup
                    .registered
                    .iter()
                    .any(|id| registry.find(*id).is_some_and(|t| t.model == *model))
                {
                    continue;
                }
                let id = if let Some(id) = setup.inactive.remove(model) {
                    registry.register(id, preset.title, model);
                    id
                } else {
                    registry.connect(preset.title, model)
                };
                setup.registered.push(id);
                dirty = true;
            }
            for target in &mut registry.connected {
                if !setup.registered.contains(&target.id) {
                    continue;
                }
                let options = if setup.fixture && preset.agent == Agent::Codex {
                    Some(&reviewable_ai::connection::ReasoningEfforts {
                        levels: vec!["low".into(), "medium".into(), "high".into()],
                        default: Some("medium".into()),
                    })
                } else {
                    setup
                        .connection
                        .as_ref()
                        .and_then(|c| c.reasoning_efforts(&target.model))
                };
                if let Some(options) = options {
                    if registry.efforts.get(&target.id) != Some(options) {
                        registry.efforts.insert(target.id, options.clone());
                        dirty = true;
                    }
                } else {
                    dirty |= registry.efforts.remove(&target.id).is_some();
                }
                let prefs = &registry.cli[index];
                let name = prefs
                    .aliases
                    .get(&target.model)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| short_name(&target.model), str::to_owned);
                if target.access != prefs.access || target.name != name {
                    target.name = name;
                    target.access = prefs.access;
                    dirty = true;
                }
            }
        }
        dirty
    }

    #[cfg(feature = "storybook")]
    pub(super) fn example_login(&mut self, index: usize) {
        let (setup, preset) = self.setup(index);
        setup.example_check(Check::Account, &preset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(unix, windows))]
    #[test]
    fn startup_without_checkout_restores_once_across_repository_changes() {
        let ctx = egui::Context::default();
        let mut settings = Subscriptions::default();
        let (tx, rx) = std::sync::mpsc::channel();
        settings.startup(&ctx, None, move |_| {
            tx.send(()).unwrap();
            None
        });
        assert!(settings.restoring(0));
        rx.recv_timeout(std::time::Duration::from_secs(3))
            .expect("startup lookup");
        let (tx, rx) = std::sync::mpsc::channel();
        settings.codex.restoring = Some(Worker::fixture(std::sync::Arc::default(), rx));
        for root in [Some(Path::new("/first")), Some(Path::new("/second")), None] {
            settings.startup(&ctx, root, |_| None);
        }
        assert!(tx.send(Outcome::Restored(None)).is_ok());
        settings.poll(&mut Registry::default());
        settings.startup(&ctx, Some(Path::new("/third")), |_| None);
        assert!(!settings.restoring(0));
    }

    #[test]
    fn composer_uses_provider_effort_until_overridden() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        settings.codex.fixture = true;
        settings.codex.example_check(Check::Account, &CODEX);
        registry.cli[0].selected.push("example-large".into());
        settings.sync_models(&mut registry);
        let id = registry.connected[0].id;
        let ctx = egui::Context::default();
        let selected = || super::super::surface::effort(&ctx, id, &registry);
        assert_eq!(selected().as_deref(), Some("medium"));
        let key = egui::Id::unique(("ai-effort", id));
        ctx.data_mut(|d| d.insert_temp(key, "high".to_owned()));
        assert_eq!(selected().as_deref(), Some("high"));
        ctx.data_mut(|d| d.insert_temp(key, "obsolete".to_owned()));
        assert_eq!(selected().as_deref(), Some("medium"));
    }

    #[test]
    fn restoration_survives_closed_settings_and_keeps_signed_out_models_offline() {
        let mut settings = Subscriptions::default();
        let (tx, rx) = std::sync::mpsc::channel();
        settings.codex.restoring = Some(Worker::fixture(std::sync::Arc::default(), rx));
        let mut registry = Registry::default();
        registry.cli[0].selected.push("example".into());
        settings.leave();
        assert!(tx.send(Outcome::Restored(None)).is_ok());
        settings.poll(&mut registry);
        assert!(!settings.restoring(0));
        assert!(registry.connected.is_empty());
        assert_eq!(registry.cli[0].selected, ["example"]);
        assert!(settings.configured(0, &registry.cli[0]));
    }

    #[test]
    fn leaving_the_editor_keeps_refresh_but_disconnect_cancels_it() {
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        let (send, receive) = std::sync::mpsc::channel();
        settings.codex.checking = Some(Worker::fixture(std::sync::Arc::default(), receive));
        let (login, pending) = std::sync::mpsc::channel();
        settings.grok.checking = Some(Worker::fixture(std::sync::Arc::default(), pending));
        settings.leave();
        assert!(login.send(Outcome::Connected(Err("Login"))).is_err());
        assert!(
            send.send(Outcome::Connected(Err("Busy"))).is_ok(),
            "refresh result lost"
        );
        let mut registry = Registry::default();
        settings.poll(&mut registry);
        assert_eq!(settings.codex.status, "Busy");
        let (late, receive) = std::sync::mpsc::channel();
        settings.codex.checking = Some(Worker::fixture(std::sync::Arc::default(), receive));
        settings.remove_provider(&egui::Context::default(), &mut registry, 0);
        assert!(late.send(Outcome::Connected(Err("Late"))).is_err());
    }

    #[test]
    fn login_caches_unselected_models_without_saving_account_or_connection() {
        let mut settings = Subscriptions::default();
        let mut registry = Registry::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.account.as_mut().unwrap().account = "private-account".into();
        settings.codex.verification = Verification::Verified;
        assert!(settings.poll(&mut registry));
        let json = serde_json::to_string(&registry).unwrap();
        assert!(!json.contains("private-account"));
        let restored: Registry = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.cli[0].catalog, ["example-fast", "example-large"]);
        assert!(restored.connected.is_empty());
        assert_eq!(restored.cli[0].selected, Vec::<String>::new());
    }

    #[test]
    fn two_models_share_one_provider_row() {
        use crate::ui::context::{models, with};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            s.book.models.cli[0].selected = vec!["gpt-6.3-astra".into(), "gpt-6.2-sol".into()];
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), models::page);
        output.textures_delta.clear();
        let labels = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels.iter().filter(|t| t.contains("Codex CLI")).count(),
            1,
            "{labels:?}"
        );
        assert_eq!(labels.iter().filter(|t| t.ends_with("Edit")).count(), 1);
    }

    fn setup_remove(settings: &mut Subscriptions, registry: &mut Registry, model: &str) {
        let mut draft = registry.cli[0].clone();
        draft.deselect(model);
        settings.codex.draft = Some(draft);
        settings.save(registry, 0);
    }

    #[test]
    fn removing_and_readding_astra_preserves_the_catalog_and_current_chat() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        let model = "gpt-6.3-astra";
        let setup = &mut settings.codex;
        setup.fixture = true;
        setup.example_check(Check::Account, &CODEX);
        setup.account.as_mut().unwrap().models = vec![model.into(), "gpt-6.2-sol".into()];
        registry.cli[0].selected.push(model.into());
        registry.cli[0]
            .aliases
            .insert(model.into(), "Old name".into());
        assert!(settings.sync_models(&mut registry));
        let chat = registry.connected[0].id;
        setup_remove(&mut settings, &mut registry, model);
        assert!(registry.find(chat).is_none());
        assert_eq!(registry.cli[0].selected, Vec::<String>::new());
        assert!(
            settings.signed_in(0),
            "removing the last model discarded the signed-in catalog"
        );
        let setup = &mut settings.codex;
        assert_eq!(
            setup.account.as_ref().unwrap().models,
            [model, "gpt-6.2-sol"]
        );
        let mut draft = registry.cli[0].clone();
        draft.selected.push(model.into());
        setup.draft = Some(draft);
        settings.save(&mut registry, 0);
        assert_eq!(registry.label(chat), "GPT-6.3 Astra");
        assert!(registry.efforts.contains_key(&chat));
        assert_eq!(registry.connected.len(), 1);
        settings.remove_provider(&egui::Context::default(), &mut registry, 0);
        assert!(registry.find(chat).is_none());
        assert!(registry.cli[0].selected.is_empty() && registry.cli[0].catalog.is_empty());
        assert!(!settings.signed_in(0));
        settings.codex.example_check(Check::Account, &CODEX);
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push(model.into());
        registry.cli[0].selected.push(model.into());
        settings.sync_models(&mut registry);
        assert!(
            registry.find(chat).is_none(),
            "new login reused a previous destination"
        );
    }

    #[test]
    fn saved_models_distinguish_a_missing_model_from_a_signed_out_account() {
        use crate::ui::context::{models, with};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let labels = || {
            let mut output = ctx.run_ui(egui::RawInput::default(), models::page);
            output.textures_delta.clear();
            output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        with(&ctx, |s| {
            s.book.models.cli[0].selected = vec!["gone".into()];
        });
        let offline = labels();
        assert!(offline.contains("Sign in to use"));
        assert!(
            !offline.contains("Changes and credentials are session only"),
            "CLI sign-in storage is independent of model settings"
        );
        with(&ctx, |s| {
            let setup = &mut s.settings.subscriptions.codex;
            setup.example_check(Check::Account, &CODEX);
        });
        let connected = labels();
        with(&ctx, |s| s.book.models.cli[0].selected.clear());
        let empty = labels();
        assert!(
            connected.contains("Unavailable for this account")
                && !connected.contains("Sign in to use"),
            "{connected}"
        );
        assert!(
            empty.contains("Codex CLI")
                && empty.contains("Remove")
                && !empty.contains("Disconnect"),
            "{empty}"
        );
    }

    #[test]
    fn removing_a_saved_model_updates_the_picker_and_preserves_other_models() {
        let mut r = Registry::default();
        let mut settings = Subscriptions::default();
        let setup = &mut settings.codex;
        setup.fixture = true;
        setup.example_check(Check::Account, &CODEX);
        r.cli[0].selected = vec!["example-fast".into(), "example-large".into()];
        r.cli[0]
            .aliases
            .insert("example-fast".into(), "Fast".into());
        settings.sync_models(&mut r);
        let sibling = r.connected[1].id;
        setup_remove(&mut settings, &mut r, "example-fast");
        assert_eq!(r.connected.len(), 1);
        assert_eq!(r.connected[0].id, sibling);
        assert!(r.cli[0].aliases.is_empty());
        assert_eq!(r.cli[0].selected, ["example-large"]);
        settings.codex.disconnect("");
        settings.sync_models(&mut r);
        setup_remove(&mut settings, &mut r, "example-large");
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut r);
        assert!(r.connected.is_empty());
    }

    #[test]
    fn restoring_cli_preferences_requires_sign_in_and_filters_unavailable_models() {
        let mut prefs = Preferences {
            selected: vec!["example-fast".into(), "gone".into()],
            ..Default::default()
        };
        prefs.aliases.insert("example-fast".into(), "Fast".into());
        prefs.access.web = reviewable_ai::provider::Permission::Off;
        let mut registry = Registry::default();
        registry.cli[0] = prefs;
        let json = serde_json::to_string(&registry).unwrap();
        let mut registry: Registry = serde_json::from_str(&json).unwrap();
        let mut settings = Subscriptions::default();
        assert!(!settings.sync_models(&mut registry));
        settings.codex.example_check(Check::Account, &CODEX);
        assert!(settings.sync_models(&mut registry));
        assert_eq!(registry.connected.len(), 1);
        assert_eq!(registry.connected[0].name, "Fast");
        assert_eq!(
            serde_json::to_string(&registry).unwrap(),
            json,
            "connection changed saved settings"
        );
        assert_eq!(
            registry.connected[0].access.web,
            reviewable_ai::provider::Permission::Off
        );
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn removal_before_login_lookup_keeps_codex_visible_but_can_remove_grok() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        registry.cli[0].selected.push("codex-model".into());
        registry.cli[1].selected.push("grok-model".into());
        let ctx = egui::Context::default();
        settings.remove_provider(&ctx, &mut registry, 0);
        assert_eq!(registry.cli[0].selected, ["codex-model"]);
        assert!(
            settings
                .status(0)
                .is_some_and(|s| s.contains("saved Codex sign-in"))
        );
        settings.remove_provider(&ctx, &mut registry, 1);
        assert!(!settings.configured(1, &registry.cli[1]));

        settings.startup(&ctx, None, |_| None);
        settings.remove_provider(&ctx, &mut registry, 0);
        assert_eq!(registry.cli[0].selected, ["codex-model"]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while settings.restoring(0) {
            assert!(std::time::Instant::now() < deadline);
            settings.poll(&mut registry);
            std::thread::yield_now();
        }
        settings.remove_provider(&ctx, &mut registry, 0);
        assert!(!settings.configured(0, &registry.cli[0]));
    }

    #[test]
    fn connection_loss_preserves_pending_changes_until_update() {
        use reviewable_ai::provider::Permission;
        let mut registry = Registry::default();
        registry.cli[0].selected.push("example-fast".into());
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut registry);
        let mut draft = registry.cli[0].clone();
        draft.selected = vec!["example-large".into()];
        draft.aliases.insert("example-large".into(), "Large".into());
        draft.access.web = Permission::Off;
        settings.codex.draft = Some(draft);

        settings.codex.disconnect("CLI session ended.");
        settings.sync_models(&mut registry);
        assert!(registry.connected.is_empty());
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut registry);
        assert_eq!(registry.connected[0].model, "example-fast");
        assert_eq!(registry.connected[0].access.web, Permission::Allow);
        settings.save(&mut registry, 0);
        assert_eq!(registry.connected[0].model, "example-large");
        assert_eq!(registry.connected[0].name, "Large");
        assert_eq!(registry.connected[0].access.web, Permission::Off);
    }

    #[test]
    fn refreshing_does_not_publish_or_discard_pending_edits() {
        let mut registry = Registry::default();
        registry.cli[0].selected.push("example-fast".into());
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        let mut draft = registry.cli[0].clone();
        draft.selected.clear();
        draft.selected.push("example-large".into());
        settings.codex.draft = Some(draft);
        settings.codex.verification = Verification::Verified;
        settings.poll(&mut registry);
        assert_eq!(registry.connected[0].model, "example-fast");
        settings.save(&mut registry, 0);
        assert_eq!(registry.connected[0].model, "example-large");
        assert_eq!(registry.cli[0].catalog.len(), 2);
    }

    #[test]
    fn reduced_catalog_preserves_unavailable_choices() {
        let mut registry = Registry::default();
        registry.cli[0].selected.push("gone".into());
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.draft = Some(registry.cli[0].clone());
        settings.save(&mut registry, 0);
        assert!(registry.connected.is_empty());
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push("gone".into());
        settings.sync_models(&mut registry);
        assert_eq!(registry.connected[0].model, "gone");
    }

    #[test]
    fn cli_names_are_short_and_never_change_wire_ids() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push("gpt-6.3-astra".into());
        registry.cli[0].selected.push("gpt-6.3-astra".into());
        settings.sync_models(&mut registry);
        let id = settings.codex.registered[0];
        assert_eq!(registry.label(id), "GPT-6.3 Astra");
        registry.cli[0]
            .aliases
            .insert("gpt-6.3-astra".into(), "  Review  ".into());
        assert!(settings.sync_models(&mut registry));
        assert_eq!(registry.label(id), "Review");
        assert_eq!(registry.find(id).unwrap().model, "gpt-6.3-astra");
    }
    #[test]
    fn hiding_one_model_preserves_siblings_until_disconnect() {
        let mut registry = Registry::default();
        let mut settings = Subscriptions::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.account.as_mut().unwrap().models = vec!["first".into(), "second".into()];
        registry.cli[0].selected.push("first".into());
        assert!(settings.sync_models(&mut registry));
        let first = settings.codex.registered[0];
        settings.leave();
        assert!(registry.agent(first));
        assert!(!settings.sync_models(&mut registry));
        let saved = serde_json::to_string(&registry).expect("serialize");
        assert!(!saved.contains("connected") && !saved.contains("private"));
        registry.cli[0].selected.push("second".into());
        assert!(settings.sync_models(&mut registry));
        assert!(registry.find(first).is_some());
        let second = settings.codex.registered[1];
        registry.cli[0].selected.remove(0);
        assert!(settings.sync_models(&mut registry));
        assert!(registry.find(first).is_none());
        assert_eq!(settings.codex.registered, [second]);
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
        settings.poll(&mut Registry::default());
        assert!(
            !settings.codex.preferred
                && settings.codex.verification == Verification::Pending
                && !settings.codex.busy()
        );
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
        assert!(setup.ready());
        setup.finish(Outcome::Connected(Err("Login expired.")));
        assert!(setup.account.is_none() && setup.draft.is_none());
        setup.finish(Outcome::Checked(Err("Changed version")));
        assert!(setup.verification == Verification::Pending);
        setup.finish(Outcome::Located(Err("Missing"), false));
        assert!(setup.candidate.is_none() && setup.verification == Verification::Pending);
    }
}
