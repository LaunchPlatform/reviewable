//! Window-local CLI connections and the models in the AI panel.
mod choices;
use super::{Worker, models::ModelRegistry};
use crate::ui::kit;
use egui::Ui;
use reviewable_ai::connection::{Connection, ReasoningEfforts};
use reviewable_ai::installation::{self, Checkout, Installation, SavedLogin};
use reviewable_ai::{Billing, Capabilities, CliProvider};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicBool};

// A slot belongs to one remembered login. Disconnect drops the UI's reference,
// so a late worker cannot publish a session into a subsequent login.
type PendingSession = Arc<Mutex<Option<Connection>>>;

pub(super) enum Session {
    Live(Connection),
    Remembered(SavedLogin, Checkout, PendingSession),
}

impl Session {
    /// Called only inside the request or refresh worker.
    pub(super) fn connect(self, cancel: &AtomicBool) -> Result<Connection, &'static str> {
        match self {
            Self::Live(connection) => Ok(connection),
            Self::Remembered(login, root, pending) => {
                let mut slot = pending
                    .try_lock()
                    .map_err(|_| "Codex is connecting. Try again.")?;
                if let Some(connection) = slot.as_ref() {
                    return Ok(connection.clone());
                }
                let connection = login.resume(&root, cancel)?;
                *slot = Some(connection.clone());
                Ok(connection)
            }
        }
    }
}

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
        provider: CliProvider,
        cli: Option<Installation>,
        root: &Checkout,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Outcome {
        let input = cli.ok_or("Check the installation again.");
        match self {
            Self::Locate(custom) => {
                let result = installation::discover(provider, custom, root, cancel);
                Outcome::Located(result.candidate.map(Candidate::Real), result.preferred)
            }
            Self::Remember => Outcome::Preference(
                input
                    .and_then(|cli| installation::remember(&cli, root, cancel))
                    .map(|_| true),
            ),
            Self::Forget => {
                Outcome::Preference(installation::forget(provider, root).map(|()| false))
            }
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
    Restored(Option<SavedLogin>),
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
    deferred: Option<PendingSession>,
    fixture: bool,
    example_preference: Option<PathBuf>,
    preferred: bool,
    connection: Option<Connection>,
    registered: Vec<usize>,
    // Preserve open composer destinations only for this exact login.
    inactive: std::collections::HashMap<String, usize>,
    pending: Option<Check>,
    draft: Option<CliProviderPreferences>,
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
pub(super) struct CliProviderPreferences {
    // Only selected models appear in the picker before verification.
    pub(super) catalog: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    catalog_efforts: BTreeMap<String, ReasoningEfforts>,
    pub(super) selected_model_ids: Vec<String>,
    pub(super) display_names: BTreeMap<String, String>,
    access: reviewable_ai::provider::Access,
}

impl Default for CliProviderPreferences {
    fn default() -> Self {
        Self {
            catalog: Vec::new(),
            catalog_efforts: BTreeMap::new(),
            selected_model_ids: Vec::new(),
            display_names: BTreeMap::new(),
            access: super::models::new_access(),
        }
    }
}

impl CliProviderPreferences {
    fn deselect(&mut self, model: &str) {
        self.selected_model_ids.retain(|id| id != model);
        self.display_names.remove(model);
    }

    fn edit(&mut self, ui: &mut Ui, live: Option<&[String]>) {
        let catalog = live.map_or(
            choices::Catalog::Saved(&self.catalog),
            choices::Catalog::Live,
        );
        match choices::show(
            ui,
            catalog,
            &self.selected_model_ids,
            &mut self.display_names,
        ) {
            Some(choices::Action::Select(model)) => self.selected_model_ids.push(model),
            Some(choices::Action::Remove(model)) => {
                // A refresh can drop a selected model. Keep it editable offline
                // without ever registering it on a live connection.
                if live.is_none() && !self.catalog.contains(&model) {
                    self.catalog.push(model.clone());
                }
                self.deselect(&model);
            }
            None => {}
        }
    }
}

pub(super) struct CliProviderPreset {
    pub(super) provider: CliProvider,
    pub(super) title: &'static str,
    binary: &'static str,
    guide: &'static str,
}
const GROK: CliProviderPreset = CliProviderPreset {
    provider: CliProvider::GrokBuild,
    title: "Grok Build",
    binary: "grok",
    guide: "https://x.ai/cli",
};

const CODEX: CliProviderPreset = CliProviderPreset {
    provider: CliProvider::Codex,
    title: "Codex CLI",
    binary: "codex",
    guide: "https://developers.openai.com/codex/cli/",
};

pub(super) const CLI: [CliProviderPreset; 2] = [CODEX, GROK];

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

const REFRESHED: &str = "Model list refreshed.";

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
    if setup.login_save_failed() {
        ui.weak(if cfg!(windows) {
            "Could not save sign-in. Check access to local app data. This connection lasts for this window."
        } else {
            "Could not save sign-in. Check your keyring. This connection lasts for this window."
        });
    }
    action
}

fn panel(
    ui: &mut Ui,
    prefs: &CliProviderPreferences,
    preset: &CliProviderPreset,
    setup: &mut Setup,
) -> Option<Action> {
    let mut action = None;
    let account = setup
        .account
        .as_ref()
        .filter(|a| a.provider == preset.provider && a.billing == Billing::Subscription);
    let stage = if setup.ready() {
        2
    } else {
        usize::from(setup.candidate.is_some())
    };
    ui.horizontal_wrapped(|ui| {
        super::models::provider_options::mark(ui, preset.title);
        ui.strong(preset.title);
        if let Some(used) = setup.used {
            ui.weak(format!("{used}% of quota used"));
        }
    });
    if account.is_some() || setup.deferred.is_some() {
        let draft = setup.draft.get_or_insert_with(|| prefs.clone());
        draft.edit(ui, account.map(|a| a.models.as_slice()));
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
    if !installation::SUPPORTED {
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
                        if preset.provider == CliProvider::Codex && setup.preferred {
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
    fn catalog_efforts(&self, account: &Capabilities) -> BTreeMap<String, ReasoningEfforts> {
        account
            .models
            .iter()
            .filter_map(|model| {
                let options = if self.fixture && account.provider == CliProvider::Codex {
                    ReasoningEfforts {
                        levels: vec!["low".into(), "medium".into(), "high".into()],
                        default: Some("medium".into()),
                    }
                } else {
                    self.connection.as_ref()?.reasoning_efforts(model)?.clone()
                };
                Some((model.clone(), options))
            })
            .collect()
    }

    fn login_save_failed(&self) -> bool {
        self.preferred
            && self.connection.as_ref().is_some_and(|c| {
                c.capabilities().provider == CliProvider::Codex && !c.saved_login()
            })
    }

    fn ready(&self) -> bool {
        self.verification != Verification::Pending
    }
    fn session(&self) -> Option<Session> {
        if let Some(connection) = &self.connection {
            return Some(Session::Live(connection.clone()));
        }
        Some(Session::Remembered(
            self.saved_login.clone()?,
            self.checkout.clone(),
            Arc::clone(self.deferred.as_ref()?),
        ))
    }

    fn busy(&self) -> bool {
        self.checking.is_some() || self.preference.is_some()
    }

    fn finish(&mut self, result: Outcome) {
        match result {
            Outcome::Restored(None) => self.login_checked = true,
            Outcome::Restored(Some(login)) => {
                self.login_checked = true;
                self.preferred = true;
                self.saved_login = Some(login);
                self.deferred = Some(PendingSession::default());
                self.status.clear();
            }
            Outcome::SignedOut(result) => {
                if result.is_ok() {
                    self.saved_login = None;
                }
                self.status = result.err().unwrap_or_default().into();
            }
            Outcome::Connected(Ok(connection)) => {
                self.status = if self.account.is_some() {
                    REFRESHED.into()
                } else {
                    String::new()
                };
                self.deferred = None;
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

    fn session_ended(&mut self, reference: Option<SavedLogin>) {
        // saved_login may still identify an older login for Remove.
        // Only the retiring session can authorize reconnecting its models.
        if let Some(login) = reference {
            self.saved_login = Some(login);
            self.validating = None;
            self.connection = None;
            self.account = None;
            self.deferred = Some(PendingSession::default());
            self.verification = Verification::Pending;
            self.used = None;
            if self.status == REFRESHED {
                self.status.clear();
            }
        } else {
            self.disconnect("CLI session ended. Sign in again.");
        }
    }

    fn disconnect(&mut self, reason: &str) {
        // A refresh failure can end the session while the editor is still open.
        self.checking = None;
        self.deferred = None;
        self.restoring = None;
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
        // A first Send can establish a connection without opening settings.
        let resumed = self
            .deferred
            .as_ref()
            .and_then(|slot| slot.try_lock().ok()?.clone());
        if self.checking.is_none()
            && let Some(connection) = resumed
        {
            self.finish(Outcome::Connected(Ok(connection)));
        }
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

    fn example_check(&mut self, check: Check, preset: &CliProviderPreset) {
        let result = match check {
            Check::Account | Check::RememberAccount => {
                self.account = Some(Capabilities {
                    provider: preset.provider,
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

    fn show(&mut self, ui: &mut Ui, preset: &CliProviderPreset, prefs: &CliProviderPreferences) {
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
                    let provider = preset.provider;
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
                    *slot = Worker::start("cli-provider-check", ui.ctx().clone(), move |cancel| {
                        check.run(provider, cli, &root, cancel)
                    })
                    .ok();
                    if slot.is_none() {
                        self.status = "Unable to start connection check.".into();
                    }
                }
                Some(Action::Refresh) => {
                    if let Some(session) = self.session() {
                        self.status.clear();
                        self.checking =
                            Worker::start("refresh-models", ui.ctx().clone(), move |cancel| {
                                Outcome::Connected(match session {
                                    Session::Live(connection) => connection.refresh(cancel),
                                    saved @ Session::Remembered(..) => saved.connect(cancel),
                                })
                            })
                            .ok();
                        if self.checking.is_none() {
                            self.status = "Could not refresh models.".into();
                        }
                    } else if self.fixture {
                        if self.deferred.take().is_some() {
                            self.example_check(Check::Account, preset);
                            self.verification = Verification::Verified;
                        }
                        self.status = REFRESHED.into();
                    }
                }
                None => (),
            }
        });
    }
}

#[derive(Default)]
pub(in crate::ui) struct CliProviders {
    started: bool,
    codex: Setup,
    grok: Setup,
    logged_models: Option<crate::diagnostics::capture::Models>,
}

impl CliProviders {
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
        if self.started || self.codex.fixture || !installation::SUPPORTED {
            return;
        }
        self.started = true;
        let setup = &mut self.codex;
        let root = setup.checkout.clone();
        setup.restoring = Worker::start("find-codex-login", ctx.clone(), move |_| {
            Outcome::Restored(lookup(&root))
        })
        .ok();
    }

    pub(super) fn status(&self, index: usize) -> Option<&str> {
        let setup = [&self.codex, &self.grok][index];
        if setup.restoring.is_some() {
            Some("Loading Codex models…")
        } else if setup.deferred.is_some() && setup.status.is_empty() {
            Some("Connects on first use")
        } else if setup.account.is_none()
            && !setup.status.is_empty()
            && (setup.saved_login.is_some() || (index == 0 && !setup.login_checked))
        {
            Some(&setup.status)
        } else if setup.login_save_failed() {
            Some(if cfg!(windows) {
                "Connected for this window only. Check access to local app data."
            } else {
                "Connected for this window only. Check your keyring."
            })
        } else {
            None
        }
    }

    pub(super) fn configured(&self, index: usize, prefs: &CliProviderPreferences) -> bool {
        let setup = [&self.codex, &self.grok][index];
        setup.saved_login.is_some()
            || setup.account.is_some()
            || !prefs.catalog.is_empty()
            || !prefs.selected_model_ids.is_empty()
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

    pub(super) fn poll(&mut self, registry: &mut ModelRegistry) -> bool {
        let mut changed = false;
        let mut cached = false;
        for (setup, prefs) in [&mut self.codex, &mut self.grok].into_iter().zip([
            &mut registry.cli_providers.codex,
            &mut registry.cli_providers.grok,
        ]) {
            let was_deferred = setup.deferred.is_some();
            setup.poll();
            changed |= !was_deferred && setup.deferred.is_some();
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
        registry: &mut ModelRegistry,
        active: impl Fn(usize) -> bool,
    ) -> bool {
        let mut changed = false;
        for setup in [&mut self.codex, &mut self.grok] {
            if let Some(connection) = &setup.connection
                && connection.closed()
                && !setup.registered.iter().copied().any(&active)
            {
                setup.session_ended(connection.login_reference());
                changed = true;
            }
        }
        let dirty = changed && self.sync_models(registry);
        if crate::diagnostics::capture::enabled() {
            let current = crate::diagnostics::capture::Models {
                signed_in: self.codex.account.is_some(),
                saved: registry.cli_providers.codex.selected_model_ids.len(),
                active: self.codex.registered.len(),
                login_saved: self
                    .codex
                    .connection
                    .as_ref()
                    .is_some_and(Connection::saved_login),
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
            if setup.account.is_none() && setup.deferred.is_none() {
                setup.checking = None;
            }
        }
    }

    pub(super) fn unavailable(&self, id: usize, registry: &ModelRegistry) -> bool {
        [&self.codex, &self.grok]
            .into_iter()
            .zip([&registry.cli_providers.codex, &registry.cli_providers.grok])
            .any(|(setup, prefs)| {
                setup.account.as_ref().is_some_and(|account| {
                    prefs.selected_model_ids.iter().any(|model| {
                        setup.inactive.get(model) == Some(&id) && !account.models.contains(model)
                    })
                })
            })
    }

    pub(super) fn connection(&self, id: usize) -> Option<Session> {
        [&self.codex, &self.grok]
            .into_iter()
            .find(|s| s.registered.contains(&id))?
            .session()
    }

    fn setup(&mut self, index: usize) -> (&mut Setup, CliProviderPreset) {
        [(&mut self.codex, CODEX), (&mut self.grok, GROK)]
            .into_iter()
            .nth(index)
            .expect("known CLI")
    }

    pub(super) fn deferred(&self, index: usize) -> bool {
        index == 0 && self.codex.deferred.is_some()
    }

    pub(super) fn resume_failed(&self, index: usize) -> bool {
        self.deferred(index) && !self.codex.status.is_empty() && !self.codex.busy()
    }

    pub(super) fn reconnect(&mut self, registry: &mut ModelRegistry, index: usize) {
        if self.deferred(index) {
            // Manual setup may replace the account. Retire the previous registrations
            // before accepting a new login, retaining the editor draft.
            self.codex.disconnect("");
            self.sync_models(registry);
        }
    }

    #[cfg(feature = "storybook")]
    pub(super) fn remembered_example(&mut self) {
        self.codex.deferred = Some(PendingSession::default());
    }

    pub(super) fn signed_in(&self, index: usize) -> bool {
        [&self.codex, &self.grok][index].account.is_some()
    }

    pub(super) fn remove_provider(
        &mut self,
        ctx: &egui::Context,
        registry: &mut ModelRegistry,
        index: usize,
    ) {
        let (setup, preset) = self.setup(index);
        setup.draft = None;
        // An empty saved_login is conclusive only after the startup lookup.
        if installation::SUPPORTED
            && preset.provider == CliProvider::Codex
            && !setup.fixture
            && !setup.login_checked
            && setup.account.is_none()
        {
            setup.status = "Check for a saved Codex sign-in before removing this provider.".into();
            return;
        }
        setup.sign_out(ctx);
        *registry.cli_providers.get_mut(index) = CliProviderPreferences::default();
        self.sync_models(registry);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, prefs: &CliProviderPreferences, index: usize) {
        let (setup, preset) = self.setup(index);
        setup.show(ui, &preset, prefs);
    }

    pub(super) fn edit_saved(&mut self, ui: &mut Ui, prefs: &CliProviderPreferences, index: usize) {
        let draft = self
            .setup(index)
            .0
            .draft
            .get_or_insert_with(|| prefs.clone());
        draft.edit(ui, None);
        super::models::permissions(ui, &mut draft.access);
    }

    pub(super) fn save(&mut self, registry: &mut ModelRegistry, index: usize) {
        let setup = self.setup(index).0;
        if let Some(mut draft) = setup.draft.take() {
            // A refresh or reconnect may have replaced the catalog during editing.
            if let Some(account) = &setup.account {
                draft.catalog.clone_from(&account.models);
            }
            let saved = registry.cli_providers.get_mut(index);
            draft.catalog_efforts = std::mem::take(&mut saved.catalog_efforts);
            *saved = draft;
            self.sync_models(registry);
        }
    }

    fn sync_models(&mut self, registry: &mut ModelRegistry) -> bool {
        let mut dirty = false;
        for (index, (setup, preset)) in [(&mut self.codex, CODEX), (&mut self.grok, GROK)]
            .into_iter()
            .enumerate()
        {
            // A verified catalog replaces the entire snapshot, even when only
            // defaults changed. Offline edits and failed connections retain it.
            if let Some(account) = &setup.account {
                let prefs = registry.cli_providers.get_mut(index);
                let efforts = setup.catalog_efforts(account);
                if prefs.catalog_efforts != efforts {
                    prefs.catalog_efforts = efforts;
                    dirty = true;
                }
            }
            let prefs = registry.cli_providers.get(index);
            let available = |model: &String| {
                setup.deferred.is_some()
                    || setup
                        .account
                        .as_ref()
                        .is_some_and(|a| a.models.contains(model))
            };
            let models = prefs
                .selected_model_ids
                .iter()
                .filter(|model| available(model))
                .cloned()
                .collect::<Vec<_>>();
            setup.registered.retain(|id| {
                if let Some(target) = registry.registered_cli_models.iter().find(|m| m.id == *id) {
                    if models.contains(&target.provider_model_id) {
                        return true;
                    }
                    if setup.account.is_some() || setup.deferred.is_some() {
                        setup.inactive.insert(target.provider_model_id.clone(), *id);
                    }
                }
                registry.registered_cli_models.retain(|t| t.id != *id);
                registry.efforts.remove(id);
                dirty = true;
                false
            });
            for model in &models {
                if setup.registered.iter().any(|id| {
                    registry
                        .registered_cli_models
                        .iter()
                        .find(|m| m.id == *id)
                        .is_some_and(|t| t.provider_model_id == *model)
                }) {
                    continue;
                }
                let id = if let Some(id) = setup.inactive.remove(model) {
                    registry.register(id, preset.provider, model);
                    id
                } else {
                    registry.register_cli_model(preset.provider, model)
                };
                setup.registered.push(id);
                dirty = true;
            }
            for target in &mut registry.registered_cli_models {
                if !setup.registered.contains(&target.id) {
                    continue;
                }
                if let Some(options) = registry
                    .cli_providers
                    .get(index)
                    .catalog_efforts
                    .get(&target.provider_model_id)
                {
                    if registry.efforts.get(&target.id) != Some(options) {
                        registry.efforts.insert(target.id, options.clone());
                        dirty = true;
                    }
                } else {
                    dirty |= registry.efforts.remove(&target.id).is_some();
                }
                let prefs = registry.cli_providers.get(index);
                let name = prefs
                    .display_names
                    .get(&target.provider_model_id)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| short_name(&target.provider_model_id), str::to_owned);
                if target.access != prefs.access || target.display_name != name {
                    target.display_name = name;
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
        let mut settings = CliProviders::default();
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
        settings.poll(&mut ModelRegistry::default());
        settings.startup(&ctx, Some(Path::new("/third")), |_| None);
        assert!(!settings.restoring(0));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn remembered_codex_never_retries_a_temporary_account_with_an_older_login() {
        let Some(root) = super::super::tests::saved_codex_checkout() else {
            return;
        };
        let mut setup = Setup::default();
        setup.finish(Outcome::Restored(SavedLogin::find(&root)));
        setup.disconnect("");
        setup.example_check(Check::Account, &CODEX);
        setup.session_ended(None);
        assert!(
            setup.saved_login.is_some(),
            "Remove must still know the old reference"
        );
        assert!(
            setup.deferred.is_none(),
            "temporary session fell back to the older login"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn remembered_codex_refresh_error_survives_worker_exit() {
        let Some(root) = super::super::tests::saved_codex_checkout() else {
            return;
        };
        let mut settings = CliProviders::default();
        let setup = &mut settings.codex;
        setup.saved_login = SavedLogin::find(&root);
        setup.example_check(Check::Account, &CODEX);
        setup.finish(Outcome::Connected(Err("Quota check failed.")));
        setup.session_ended(setup.saved_login.clone());
        assert_eq!(settings.status(0), Some("Quota check failed."));
        assert!(settings.resume_failed(0));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn remembered_codex_missing_model_fails_instead_of_cancelling() {
        use super::super::{ComposerDraft, RequestStatus, State, live::Response};
        let Some(root) = super::super::tests::saved_codex_checkout() else {
            return;
        };
        let mut state = State::default();
        let settings = &mut state.settings.cli_providers;
        settings.codex.checkout = root.clone();
        settings
            .codex
            .finish(Outcome::Restored(SavedLogin::find(&root)));
        state
            .chat_and_notes
            .models
            .cli_providers
            .codex
            .selected_model_ids
            .push("gone".into());
        settings.sync_models(&mut state.chat_and_notes.models);
        let model_id = state.chat_and_notes.models.registered_cli_models[0].id;
        let target = state.chat_and_notes.models.find(model_id).unwrap();
        let id = state.chat_and_notes.submit(
            None,
            ComposerDraft {
                model: state.chat_and_notes.models.selection(model_id),
                text: "why?".into(),
                quotes: vec![],
            },
        );
        state.launch(
            &egui::Context::default(),
            id,
            target,
            (String::new(), None),
            String::from("why?").into(),
            |_, _| Response::Raw,
        );
        // A successful discovery publishes a reduced catalog before poll_live.
        let settings = &mut state.settings.cli_providers;
        settings.codex.deferred = None;
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.verification = Verification::Verified;
        settings.poll(&mut state.chat_and_notes.models);
        state.poll_live();
        let turn = state.chat_and_notes.turn(id).unwrap();
        assert_eq!(turn.status, RequestStatus::Failed);
        assert!(turn.error.contains("unavailable"), "{}", turn.error);
    }

    #[test]
    fn remembered_codex_does_not_suggest_connect_when_only_refresh_is_available() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut setup = Setup {
            deferred: Some(PendingSession::default()),
            ..Default::default()
        };
        let prefs = CliProviderPreferences {
            catalog: vec!["example-large".into()],
            selected_model_ids: vec!["example-large".into()],
            ..Default::default()
        };
        let mut frame = || {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                panel(ui, &prefs, &CODEX, &mut setup);
            })
        };
        frame().textures_delta.clear();
        let labels = frame()
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            labels.contains("Refresh models") && labels.contains("Available"),
            "{labels}"
        );
        assert!(!labels.contains("Connect to discover"), "{labels}");
    }

    #[test]
    fn remembered_codex_restores_efforts_until_the_next_verified_catalog() {
        let mut settings = CliProviders::default();
        let mut registry = ModelRegistry::default();
        settings.codex.fixture = true;
        settings.codex.draft = Some(registry.cli_providers.codex.clone());
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.verification = Verification::Verified;
        assert!(settings.poll(&mut registry));
        settings
            .codex
            .draft
            .as_mut()
            .unwrap()
            .selected_model_ids
            .push("example-large".into());
        settings.save(&mut registry, 0);

        let json = serde_json::to_string(&registry).unwrap();
        let mut restored: ModelRegistry = serde_json::from_str(&json).unwrap();
        let mut offline = CliProviders::default();
        offline.codex.deferred = Some(PendingSession::default());
        offline.sync_models(&mut restored);
        let id = restored.registered_cli_models[0].id;
        let ctx = egui::Context::default();
        assert_eq!(
            super::super::surface::effort(&ctx, id, &restored).as_deref(),
            Some("medium")
        );
        assert_eq!(restored.efforts[&id].levels, ["low", "medium", "high"]);

        // Same model IDs, but the refreshed provider no longer offers effort.
        offline.codex.deferred = None;
        offline.codex.example_check(Check::Account, &CODEX);
        offline.codex.verification = Verification::Verified;
        assert!(offline.poll(&mut restored));
        assert!(!restored.efforts.contains_key(&id));
        offline.codex.account = None;
        offline.codex.deferred = Some(PendingSession::default());
        offline.sync_models(&mut restored);
        assert!(!restored.efforts.contains_key(&id));
    }

    #[test]
    fn composer_uses_provider_effort_until_overridden() {
        let mut registry = ModelRegistry::default();
        let mut settings = CliProviders::default();
        settings.codex.fixture = true;
        settings.codex.example_check(Check::Account, &CODEX);
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("example-large".into());
        settings.sync_models(&mut registry);
        let id = registry.registered_cli_models[0].id;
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
        let mut settings = CliProviders::default();
        let (tx, rx) = std::sync::mpsc::channel();
        settings.codex.restoring = Some(Worker::fixture(std::sync::Arc::default(), rx));
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("example".into());
        settings.leave();
        assert!(tx.send(Outcome::Restored(None)).is_ok());
        settings.poll(&mut registry);
        assert!(!settings.restoring(0));
        assert!(registry.registered_cli_models.is_empty());
        assert_eq!(registry.cli_providers.codex.selected_model_ids, ["example"]);
        assert!(settings.configured(0, &registry.cli_providers.codex));
    }

    #[test]
    fn leaving_the_editor_keeps_refresh_but_disconnect_cancels_it() {
        let mut settings = CliProviders::default();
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
        let mut registry = ModelRegistry::default();
        settings.poll(&mut registry);
        assert_eq!(settings.codex.status, "Busy");
        let (late, receive) = std::sync::mpsc::channel();
        settings.codex.checking = Some(Worker::fixture(std::sync::Arc::default(), receive));
        settings.remove_provider(&egui::Context::default(), &mut registry, 0);
        assert!(late.send(Outcome::Connected(Err("Late"))).is_err());
    }

    #[test]
    fn login_caches_unselected_models_without_saving_account_or_connection() {
        let mut settings = CliProviders::default();
        let mut registry = ModelRegistry::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.account.as_mut().unwrap().account = "private-account".into();
        settings.codex.verification = Verification::Verified;
        assert!(settings.poll(&mut registry));
        let json = serde_json::to_string(&registry).unwrap();
        assert!(!json.contains("private-account"));
        let restored: ModelRegistry = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.cli_providers.codex.catalog,
            ["example-fast", "example-large"]
        );
        assert!(restored.registered_cli_models.is_empty());
        assert_eq!(
            restored.cli_providers.codex.selected_model_ids,
            Vec::<String>::new()
        );
    }

    #[test]
    fn two_models_share_one_provider_row() {
        use crate::ui::ai::{models, with};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        with(&ctx, |s| {
            s.chat_and_notes
                .models
                .cli_providers
                .codex
                .selected_model_ids = vec!["gpt-6.3-astra".into(), "gpt-6.2-sol".into()];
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

    fn setup_remove(settings: &mut CliProviders, registry: &mut ModelRegistry, model: &str) {
        let mut draft = registry.cli_providers.codex.clone();
        draft.deselect(model);
        settings.codex.draft = Some(draft);
        settings.save(registry, 0);
    }

    #[test]
    fn removing_and_readding_astra_preserves_the_catalog_and_current_chat() {
        let mut registry = ModelRegistry::default();
        let mut settings = CliProviders::default();
        let model = "gpt-6.3-astra";
        let setup = &mut settings.codex;
        setup.fixture = true;
        setup.example_check(Check::Account, &CODEX);
        setup.account.as_mut().unwrap().models = vec![model.into(), "gpt-6.2-sol".into()];
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push(model.into());
        registry
            .cli_providers
            .codex
            .display_names
            .insert(model.into(), "Old name".into());
        assert!(settings.sync_models(&mut registry));
        let chat = registry.registered_cli_models[0].id;
        setup_remove(&mut settings, &mut registry, model);
        assert!(registry.find(chat).is_none());
        assert_eq!(
            registry.cli_providers.codex.selected_model_ids,
            Vec::<String>::new()
        );
        assert!(
            settings.signed_in(0),
            "removing the last model discarded the signed-in catalog"
        );
        let setup = &mut settings.codex;
        assert_eq!(
            setup.account.as_ref().unwrap().models,
            [model, "gpt-6.2-sol"]
        );
        let mut draft = registry.cli_providers.codex.clone();
        draft.selected_model_ids.push(model.into());
        setup.draft = Some(draft);
        settings.save(&mut registry, 0);
        assert_eq!(registry.label(chat), "GPT-6.3 Astra");
        assert!(registry.efforts.contains_key(&chat));
        assert_eq!(registry.registered_cli_models.len(), 1);
        settings.remove_provider(&egui::Context::default(), &mut registry, 0);
        assert!(registry.find(chat).is_none());
        assert!(
            registry.cli_providers.codex.selected_model_ids.is_empty()
                && registry.cli_providers.codex.catalog.is_empty()
        );
        assert!(!settings.signed_in(0));
        settings.codex.example_check(Check::Account, &CODEX);
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push(model.into());
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push(model.into());
        settings.sync_models(&mut registry);
        assert!(
            registry.find(chat).is_none(),
            "new login reused a previous destination"
        );
    }

    #[test]
    fn saved_models_distinguish_a_missing_model_from_a_signed_out_account() {
        use crate::ui::ai::{models, with};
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
            s.chat_and_notes
                .models
                .cli_providers
                .codex
                .selected_model_ids = vec!["gone".into()];
        });
        let offline = labels();
        assert!(offline.contains("Sign in to use"));
        assert!(
            !offline.contains("Changes and credentials are session only"),
            "CLI sign-in storage is independent of model settings"
        );
        with(&ctx, |s| {
            let setup = &mut s.settings.cli_providers.codex;
            setup.example_check(Check::Account, &CODEX);
        });
        let connected = labels();
        with(&ctx, |s| {
            s.chat_and_notes
                .models
                .cli_providers
                .codex
                .selected_model_ids
                .clear();
        });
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
        let mut r = ModelRegistry::default();
        let mut settings = CliProviders::default();
        let setup = &mut settings.codex;
        setup.fixture = true;
        setup.example_check(Check::Account, &CODEX);
        r.cli_providers.codex.selected_model_ids =
            vec!["example-fast".into(), "example-large".into()];
        r.cli_providers
            .codex
            .display_names
            .insert("example-fast".into(), "Fast".into());
        settings.sync_models(&mut r);
        let sibling = r.registered_cli_models[1].id;
        setup_remove(&mut settings, &mut r, "example-fast");
        assert_eq!(r.registered_cli_models.len(), 1);
        assert_eq!(r.registered_cli_models[0].id, sibling);
        assert!(r.cli_providers.codex.display_names.is_empty());
        assert_eq!(r.cli_providers.codex.selected_model_ids, ["example-large"]);
        settings.codex.disconnect("");
        settings.sync_models(&mut r);
        setup_remove(&mut settings, &mut r, "example-large");
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut r);
        assert!(r.registered_cli_models.is_empty());
    }

    #[test]
    fn restoring_cli_preferences_requires_sign_in_and_filters_unavailable_models() {
        let mut prefs = CliProviderPreferences {
            selected_model_ids: vec!["example-fast".into(), "gone".into()],
            ..Default::default()
        };
        prefs
            .display_names
            .insert("example-fast".into(), "Fast".into());
        prefs.access.web = reviewable_ai::provider::Permission::Off;
        let mut registry = ModelRegistry::default();
        registry.cli_providers.codex = prefs;
        let json = serde_json::to_string(&registry).unwrap();
        let mut registry: ModelRegistry = serde_json::from_str(&json).unwrap();
        let mut settings = CliProviders::default();
        assert!(!settings.sync_models(&mut registry));
        settings.codex.example_check(Check::Account, &CODEX);
        assert!(settings.sync_models(&mut registry));
        assert_eq!(registry.registered_cli_models.len(), 1);
        assert_eq!(registry.registered_cli_models[0].display_name, "Fast");
        assert_eq!(
            serde_json::to_string(&registry).unwrap(),
            json,
            "connection changed saved settings"
        );
        assert_eq!(
            registry.registered_cli_models[0].access.web,
            reviewable_ai::provider::Permission::Off
        );
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn removal_before_login_lookup_keeps_codex_visible_but_can_remove_grok() {
        let mut registry = ModelRegistry::default();
        let mut settings = CliProviders::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("codex-model".into());
        registry
            .cli_providers
            .grok
            .selected_model_ids
            .push("grok-model".into());
        let ctx = egui::Context::default();
        settings.remove_provider(&ctx, &mut registry, 0);
        assert_eq!(
            registry.cli_providers.codex.selected_model_ids,
            ["codex-model"]
        );
        assert!(
            settings
                .status(0)
                .is_some_and(|s| s.contains("saved Codex sign-in"))
        );
        settings.remove_provider(&ctx, &mut registry, 1);
        assert!(!settings.configured(1, &registry.cli_providers.grok));

        settings.startup(&ctx, None, |_| None);
        settings.remove_provider(&ctx, &mut registry, 0);
        assert_eq!(
            registry.cli_providers.codex.selected_model_ids,
            ["codex-model"]
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while settings.restoring(0) {
            assert!(std::time::Instant::now() < deadline);
            settings.poll(&mut registry);
            std::thread::yield_now();
        }
        settings.remove_provider(&ctx, &mut registry, 0);
        assert!(!settings.configured(0, &registry.cli_providers.codex));
    }

    #[test]
    fn connection_loss_preserves_pending_changes_until_update() {
        use reviewable_ai::provider::Permission;
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("example-fast".into());
        let mut settings = CliProviders::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut registry);
        let mut draft = registry.cli_providers.codex.clone();
        draft.selected_model_ids = vec!["example-large".into()];
        draft
            .display_names
            .insert("example-large".into(), "Large".into());
        draft.access.web = Permission::Off;
        settings.codex.draft = Some(draft);

        settings.codex.disconnect("CLI session ended.");
        settings.sync_models(&mut registry);
        assert!(registry.registered_cli_models.is_empty());
        settings.codex.example_check(Check::Account, &CODEX);
        settings.sync_models(&mut registry);
        assert_eq!(
            registry.registered_cli_models[0].provider_model_id,
            "example-fast"
        );
        assert_eq!(
            registry.registered_cli_models[0].access.web,
            Permission::Allow
        );
        settings.save(&mut registry, 0);
        assert_eq!(
            registry.registered_cli_models[0].provider_model_id,
            "example-large"
        );
        assert_eq!(registry.registered_cli_models[0].display_name, "Large");
        assert_eq!(
            registry.registered_cli_models[0].access.web,
            Permission::Off
        );
    }

    #[test]
    fn refreshing_does_not_publish_or_discard_pending_edits() {
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("example-fast".into());
        let mut settings = CliProviders::default();
        settings.codex.example_check(Check::Account, &CODEX);
        let mut draft = registry.cli_providers.codex.clone();
        draft.selected_model_ids.clear();
        draft.selected_model_ids.push("example-large".into());
        settings.codex.draft = Some(draft);
        settings.codex.verification = Verification::Verified;
        settings.poll(&mut registry);
        assert_eq!(
            registry.registered_cli_models[0].provider_model_id,
            "example-fast"
        );
        settings.save(&mut registry, 0);
        assert_eq!(
            registry.registered_cli_models[0].provider_model_id,
            "example-large"
        );
        assert_eq!(registry.cli_providers.codex.catalog.len(), 2);
    }

    #[test]
    fn reduced_catalog_preserves_unavailable_choices() {
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("gone".into());
        let mut settings = CliProviders::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.draft = Some(registry.cli_providers.codex.clone());
        settings.save(&mut registry, 0);
        assert!(registry.registered_cli_models.is_empty());
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push("gone".into());
        settings.sync_models(&mut registry);
        assert_eq!(registry.registered_cli_models[0].provider_model_id, "gone");
    }

    #[test]
    fn cli_names_are_short_and_never_change_wire_ids() {
        let mut registry = ModelRegistry::default();
        let mut settings = CliProviders::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings
            .codex
            .account
            .as_mut()
            .unwrap()
            .models
            .push("gpt-6.3-astra".into());
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("gpt-6.3-astra".into());
        settings.sync_models(&mut registry);
        let id = settings.codex.registered[0];
        assert_eq!(registry.label(id), "GPT-6.3 Astra");
        registry
            .cli_providers
            .codex
            .display_names
            .insert("gpt-6.3-astra".into(), "  Review  ".into());
        assert!(settings.sync_models(&mut registry));
        assert_eq!(registry.label(id), "Review");
        assert_eq!(
            registry.find(id).unwrap().provider_model_id(),
            "gpt-6.3-astra"
        );
    }
    #[test]
    fn hiding_one_model_preserves_siblings_until_disconnect() {
        let mut registry = ModelRegistry::default();
        let mut settings = CliProviders::default();
        settings.codex.example_check(Check::Account, &CODEX);
        settings.codex.account.as_mut().unwrap().models = vec!["first".into(), "second".into()];
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("first".into());
        assert!(settings.sync_models(&mut registry));
        let first = settings.codex.registered[0];
        settings.leave();
        assert!(registry.is_cli_model(first));
        assert!(!settings.sync_models(&mut registry));
        let saved = serde_json::to_string(&registry).expect("serialize");
        assert!(!saved.contains("registered_cli_models") && !saved.contains("private"));
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("second".into());
        assert!(settings.sync_models(&mut registry));
        assert!(registry.find(first).is_some());
        let second = settings.codex.registered[1];
        registry.cli_providers.codex.selected_model_ids.remove(0);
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
        let mut settings = CliProviders::default();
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
        settings.poll(&mut ModelRegistry::default());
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
