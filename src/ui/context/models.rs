//! Saved model IDs never depend on picker order. A credential belongs to one API root.
pub(super) mod vendors;
use super::{Context, MODELS, Worker};
use crate::ui::kit;
use egui::Ui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

pub(super) use reviewable_ai::provider::{Protocol, Target};
use reviewable_ai::{
    openrouter,
    provider::{self, Result},
};

/// A saved API configuration ID or a model in a CLI provider's catalog.
/// A CLI connection's window-local ID is never part of a draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum ModelSelection {
    Api(usize),
    Cli { provider: String, model: String },
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(in crate::ui) struct Registry {
    #[serde(skip)]
    pub(super) last_selected: Option<ModelSelection>,
    pub(super) items: Vec<Target>,
    #[serde(default)]
    pub(super) cli: [super::subscriptions::Preferences; 2],
    #[serde(skip)]
    pub(super) connected: Vec<Target>,
    #[serde(skip)]
    ephemeral: usize,
    #[serde(skip)]
    pub(in crate::ui) efforts: HashMap<usize, reviewable_ai::connection::ReasoningEfforts>,
    pub(super) default: usize,
    next: usize,
}
impl Registry {
    #[cfg(any(test, feature = "storybook"))]
    pub(in crate::ui) fn example() -> (Self, usize) {
        let mut registry = Self::default();
        registry.insert(
            Target {
                name: "Local".into(),
                model: "example".into(),
                root: "http://127.0.0.1:11434/v1".into(),
                ..Target::default()
            },
            None,
        );
        let id = registry.items[0].id;
        (registry, id)
    }

    pub(super) fn validate(&mut self) -> std::io::Result<()> {
        let mut seen = std::collections::HashSet::new();
        if self.next == usize::MAX {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for m in &mut self.items {
            if m.id <= MODELS.len()
                || m.id > self.next
                || !seen.insert(m.id)
                || m.validate().is_err()
            {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }
    pub(super) fn selection(&self, id: usize) -> Option<ModelSelection> {
        let target = self.find(id)?;
        Some(if self.agent(id) {
            ModelSelection::Cli {
                provider: target.root.clone(),
                model: target.model.clone(),
            }
        } else {
            ModelSelection::Api(id)
        })
    }

    pub(super) fn remember(&mut self, id: usize) {
        if let Some(selection) = self.selection(id) {
            self.last_selected = Some(selection);
        }
    }

    pub(super) fn new_chat_model(&self) -> Option<ModelSelection> {
        self.selection(self.default)
            .or_else(|| self.last_selected.clone())
    }

    /// Resolve only against the matching kind of target. An unavailable choice
    /// must never silently switch to another provider.
    pub(super) fn model_id(&self, selection: Option<&ModelSelection>) -> usize {
        match selection {
            None => 0,
            Some(ModelSelection::Api(id))
                if *id < MODELS.len() || self.items.iter().any(|m| m.id == *id) =>
            {
                *id
            }
            Some(ModelSelection::Api(_)) => MODELS.len(),
            Some(ModelSelection::Cli { provider, model }) => self
                .connected
                .iter()
                .find(|target| target.root == *provider && target.model == *model)
                .map_or(MODELS.len(), |target| target.id),
        }
    }

    pub(super) fn find(&self, id: usize) -> Option<&Target> {
        self.items
            .iter()
            .chain(&self.connected)
            .find(|m| m.id == id && m.available())
    }
    pub(super) fn agent(&self, id: usize) -> bool {
        self.connected.iter().any(|target| target.id == id)
    }

    pub(in crate::ui) fn connect(&mut self, provider: &str, model: &str) -> usize {
        // Window-local CLI registrations must not advance the saved API allocator.
        let id = usize::MAX - self.ephemeral;
        self.ephemeral += 1;
        self.register(id, provider, model);
        id
    }
    pub(super) fn register(&mut self, id: usize, provider: &str, model: &str) {
        self.connected.push(Target {
            id,
            name: super::subscriptions::short_name(model),
            model: model.into(),
            root: provider.into(),
            stream: true,
            context_tokens: Some(32768),
            ..Target::default()
        });
    }
    pub(super) fn picker_label(&self, target: &Target) -> String {
        if !self
            .items
            .iter()
            .chain(&self.connected)
            .any(|other| other.id != target.id && other.available() && other.name == target.name)
        {
            return target.name.clone();
        }
        if self.items.iter().chain(&self.connected).any(|other| {
            other.id != target.id
                && other.available()
                && other.name == target.name
                && other.model == target.model
        }) {
            target.description()
        } else {
            format!("{} · {}", target.name, target.model)
        }
    }
    pub(super) fn label(&self, id: usize) -> &str {
        MODELS.get(id).copied().unwrap_or_else(|| {
            self.find(id)
                .map_or("Unavailable · select model", |m| m.name.as_str())
        })
    }
    pub(super) fn insert(&mut self, mut model: Target, replace: Option<usize>) {
        self.next = self.next.max(MODELS.len()) + 1;
        model.id = self.next;
        if let Some(previous) = replace
            && let Some(old) = self.items.iter_mut().find(|m| m.id == previous)
        {
            if self.last_selected == Some(ModelSelection::Api(previous)) {
                self.last_selected = Some(ModelSelection::Api(model.id));
            }
            if self.default == previous {
                self.default = model.id;
            }
            *old = model;
        } else {
            self.items.push(model);
        }
    }
}

struct Preset(
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);
const PRESETS: &[Preset] = &[
    Preset("Ollama", "http://127.0.0.1:11434/v1", "llama3.2", None),
    Preset("LM Studio", "http://127.0.0.1:1234/v1", "", None),
    Preset(
        "OpenAI",
        "https://api.openai.com/v1",
        "gpt-4.1-mini",
        Some("https://platform.openai.com/settings/organization/api-keys"),
    ),
    Preset(
        "Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "gemini-2.5-flash",
        Some("https://aistudio.google.com/apikey"),
    ),
    Preset(
        "OpenRouter",
        "https://openrouter.ai/api/v1",
        "openai/gpt-4.1-mini",
        Some("https://openrouter.ai/settings/keys"),
    ),
    Preset(
        "Anthropic",
        "https://api.anthropic.com/v1",
        "claude-sonnet-4-5",
        Some("https://platform.claude.com/settings/keys"),
    ),
    Preset("Bedrock", "", "", None),
    Preset("Custom", "", "", None),
];

fn presets() -> impl Iterator<Item = &'static Preset> {
    PRESETS
        .iter()
        .filter(|p| p.0 != "Bedrock" || Protocol::Bedrock.supported())
}

#[derive(Default)]
struct Editor {
    draft: Target,
    original: Option<usize>,
    key: String,
    temporary: bool,
    authorized: bool,
}
#[derive(Default, Clone, Copy, Debug, Hash)]
enum View {
    #[default]
    Saved,
    Providers,
    CliModels(usize),
    Guide(usize),
    Reconnect(usize),
}

pub(in crate::ui) enum Removal<'a> {
    Model(usize, &'a str),
    Provider(&'a str),
}

impl Removal<'_> {
    pub(in crate::ui) fn confirm(self, ui: &mut Ui) -> bool {
        let text = kit::action_label(ui, "trash", "Remove", egui::Color32::PLACEHOLDER);
        let button = ui.add(kit::button(text)).accessible_name("Remove");
        let id = match self {
            Self::Model(id, _) => ui.make_persistent_id(("remove-model", id)),
            Self::Provider(name) => ui.make_persistent_id(("remove-provider", name)),
        };
        let mut confirmed = false;
        egui::Popup::menu(&button).id(id).show(|ui| {
            ui.set_max_width(300.);
            let label = match self {
                Self::Model(_, name) => {
                    ui.label(format!("Remove “{name}” from all projects?"));
                    "Remove model"
                }
                Self::Provider(name) => {
                    ui.label(format!("Remove {name} and its models from all projects?"));
                    ui.weak("This clears the provider settings and signs you out in Reviewable.");
                    "Remove provider"
                }
            };
            ui.horizontal_wrapped(|ui| {
                if ui.add(kit::button("Cancel")).clicked() {
                    ui.close();
                }
                let text = kit::action_label(ui, "trash", label, ui.visuals().error_fg_color);
                if ui.add(kit::button(text)).accessible_name(label).clicked() {
                    confirmed = true;
                    ui.close();
                }
            });
        });
        confirmed
    }
}

fn row(ui: &mut Ui, model: &Target, detail: &str, extra: impl FnOnce(&mut Ui)) -> (bool, bool) {
    ui.add_space(6.);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        vendors::mark(ui, vendors::provider(model));
        ui.strong(&model.name);
        ui.weak(detail);
    });
    ui.horizontal_wrapped(|ui| {
        let edit = action(ui, "pencil-simple", "Edit");
        let remove = Removal::Model(model.id, &model.name).confirm(ui);
        extra(ui);
        (edit, remove)
    })
    .inner
}

#[derive(Default)]
pub(in crate::ui) struct Settings {
    view: View,
    pub(super) subscriptions: super::subscriptions::Subscriptions,
    preview: bool,
    editor: Option<Editor>,
    pub(super) secrets: HashMap<String, String>,
    job: Option<Worker<Result<Target>>>,
    durable: bool,
    discovery: Option<Worker<Result<Vec<String>>>>,
    sign_in: Option<Worker<Result<String>>>,
    choices: Vec<String>,
    notice: String,
}

impl Settings {
    fn abandon(&mut self) {
        if self.editor.take().is_some_and(|e| e.authorized) {
            self.notice =
                "Unsaved key discarded. Revoke the Reviewable key in your OpenRouter account."
                    .into();
        }
    }
    pub(super) fn leave(&mut self) {
        self.subscriptions.leave();
        self.view = View::Saved;
        self.sign_in = None;
        self.discovery = None;
        if self.job.is_none() {
            self.abandon();
        }
    }
    pub(super) fn poll(&mut self, registry: &mut Registry) -> bool {
        let updated = self.subscriptions.poll(registry);
        if let Some(result) = Worker::poll(&mut self.sign_in)
            && let Some(editor) = &mut self.editor
            && editor.draft.root == openrouter::ROOT
        {
            match result.unwrap_or(Err("Sign-in stopped.")) {
                Ok(key) => {
                    editor.authorized = true;
                    editor.key = key;
                    self.notice =
                        "Connected. Choose a model and save. Revoke unused keys at OpenRouter."
                            .into();
                }
                Err(reason) => self.notice = reason.into(),
            }
        }
        if let Some(result) = Worker::poll(&mut self.discovery) {
            match result.unwrap_or(Err("Discovery stopped.")) {
                Ok(ids) => {
                    self.choices = ids;
                    self.notice = "Select a model or enter a custom ID.".into();
                }
                Err(reason) => self.notice = reason.into(),
            }
        }
        let Some(outcome) = Worker::poll(&mut self.job) else {
            return updated;
        };
        match outcome.unwrap_or(Err("Target worker stopped.")) {
            Ok(model) => {
                if let Some(editor) = self.editor.take() {
                    if editor.temporary
                        && !editor.key.is_empty()
                        && let Some(id) = &model.credential
                    {
                        self.secrets.insert(id.clone(), editor.key);
                    }
                    registry.insert(model, editor.original);
                    self.prune(registry);
                }
                self.view = View::Saved;
                self.notice = "Model saved.".into();
                true
            }
            Err(reason) => {
                self.notice = reason.into();
                updated
            }
        }
    }
    fn discover(&mut self, ctx: &Context) {
        let Some(editor) = &self.editor else { return };
        if self.preview {
            self.choices = vec!["example-fast".into(), "example-large".into()];
            return;
        }
        let target = editor.draft.clone();
        let session = if editor.key.is_empty() {
            target
                .credential
                .as_ref()
                .and_then(|id| self.secrets.get(id))
                .cloned()
        } else {
            Some(editor.key.clone())
        };
        self.notice.clear();
        self.choices.clear();
        self.discovery = Worker::start("list-ai-models", ctx.clone(), move |cancel| {
            provider::discover(target, session, cancel)
        })
        .ok();
    }
    fn prune(&mut self, registry: &Registry) {
        self.secrets.retain(|id, _| {
            registry
                .items
                .iter()
                .any(|m| m.credential.as_ref() == Some(id))
        });
    }
    fn save(&mut self, ctx: &Context) {
        let Some(editor) = &self.editor else { return };
        let mut model = editor.draft.clone();
        if self.preview {
            self.editor = None;
            self.notice = "Preview only. No credentials stored.".into();
            return;
        }
        let key = editor.key.clone();
        let session = editor.temporary;
        if !key.is_empty() {
            let id = uuid::Uuid::new_v4().to_string();

            model.credential = Some(id);
        }
        self.notice.clear();
        match Worker::start("save-ai-model", ctx.clone(), move |cancel| {
            model.validate()?;
            if !key.is_empty() && !session {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled");
                }
                model.store_key(&key)?;
            }
            Ok(model)
        }) {
            Ok(job) => self.job = Some(job),
            Err(_) => self.notice = "Could not start model worker.".into(),
        }
    }
}

pub(super) fn action(ui: &mut Ui, icon: &str, label: &str) -> bool {
    let text = kit::action_label(ui, icon, label, egui::Color32::PLACEHOLDER);
    ui.add(kit::button(text)).accessible_name(label).clicked()
}

// Apply this only to new configurations. Legacy entries without an access
// policy keep the provider's approval prompt.
pub(in crate::ui) fn new_access() -> provider::Access {
    provider::Access {
        files: provider::Permission::Allow,
        web: provider::Permission::Allow,
    }
}

pub(in crate::ui) fn permissions(ui: &mut Ui, access: &mut provider::Access) {
    egui::CollapsingHeader::new("Tool permissions")
        .default_open(true)
        .show(ui, |ui| {
            let tools = [
                ("Review files and diff", "files", &mut access.files),
                ("Public web", "globe", &mut access.web),
            ];
            // Keep the choices together below their label when a row won't fit.
            if ui.available_width() < 30. * egui::TextStyle::Body.resolve(ui.style()).size {
                for (label, icon, setting) in tools {
                    ui.horizontal(|ui| {
                        kit::icon(ui, icon, 16.);
                        ui.label(label);
                    });
                    ui.horizontal_wrapped(|ui| permission_choices(ui, setting));
                }
            } else {
                egui::Grid::new(ui.make_persistent_id("tool-access"))
                    .num_columns(5)
                    .min_col_width(0.)
                    .show(ui, |ui| {
                        for (label, icon, setting) in tools {
                            kit::icon(ui, icon, 16.);
                            ui.label(label);
                            permission_choices(ui, setting);
                            ui.end_row();
                        }
                    });
            }
            ui.weak("Tools share results with the model. Web requests send the URL to the site. Allow skips approval, including for URLs that contain private data.");
        });
}

fn permission_choices(ui: &mut Ui, setting: &mut provider::Permission) {
    use provider::Permission;
    for (value, title) in [
        (Permission::Off, "Off"),
        (Permission::Ask, "Ask each time"),
        (Permission::Allow, "Allow"),
    ] {
        ui.selectable_value(setting, value, title);
    }
}

fn http_fields(ui: &mut Ui, e: &mut Editor) {
    ui.label("API endpoint · Chat Completions");
    if ui.text_edit_singleline(&mut e.draft.root).changed() {
        e.draft.credential = None;
        e.key.clear();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(if e.draft.credential.is_some() {
            "Replace saved API key"
        } else {
            "API key (optional)"
        });
        if let Some(link) = presets().find(|p| p.1 == e.draft.root).and_then(|p| p.3) {
            ui.hyperlink_to("Get an API key ↗", link);
        }
    });
    // Never allow undo to restore a credential from another destination.
    let mut key = egui::TextEdit::singleline(&mut e.key)
        .password(true)
        .show(ui);
    key.state.clear_undoer();
    key.state.store(ui.ctx(), key.response.id);
    ui.checkbox(&mut e.temporary, "Keep new key only until exit");
}
fn request_settings(ui: &mut Ui, e: &mut Editor) {
    ui.weak("Review requires native function calling. The model can search attached code, propose notes and draw diagrams. Up to four requests per part.");
    ui.weak("Large reviews can use up to 8 parts. Each part may incur provider charges.");
    ui.checkbox(
        &mut e.draft.stream,
        "Stream raw requests and ? explanations",
    );
}
fn form(ui: &mut Ui, e: &mut Editor) {
    ui.horizontal_wrapped(|ui| {
        let provider = vendors::provider(&e.draft);
        vendors::mark(ui, provider);
        ui.heading(provider);
    });
    ui.add_space(6.);
    ui.label("Display name");
    ui.text_edit_singleline(&mut e.draft.name);
    if e.draft.protocol == Protocol::Bedrock {
        ui.label("AWS profile");
        ui.text_edit_singleline(&mut e.draft.profile);
        ui.label("AWS region");
        ui.text_edit_singleline(&mut e.draft.region);
        ui.hyperlink_to(
            "Set up IAM Identity Center ↗",
            "https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-sso.html",
        );
        ui.label("Use an existing profile. For SSO, sign in with aws sso login --profile NAME. Inference profiles can route across regions.");
        if !Protocol::Bedrock.supported() {
            ui.label("Requires a build with the bedrock feature.");
        }
    } else {
        http_fields(ui, e);
    }
}
fn options(ui: &mut Ui, e: &mut Editor) {
    ui.collapsing("Generation options", |ui| {
        request_settings(ui, e);
        if ui.checkbox(&mut e.draft.context_tokens.is_some(),"Set context window in tokens")
            .on_hover_text("Use the server's active context size, including output. Automatic uses local Ollama's loaded window or an 8,192-token estimate.")
            .changed(){
            e.draft.context_tokens=if e.draft.context_tokens.is_none(){Some(8192)}else{None};
        }
        if let Some(value)=&mut e.draft.context_tokens{
            ui.add(egui::DragValue::new(value).range(1024..=4_194_304));
        }
        if ui
            .checkbox(&mut e.draft.limit.is_some(), "Set output token limit")
            .changed()
        {
            e.draft.limit = if e.draft.limit.is_none() {
                Some(2048)
            } else {
                None
            };
        }
        if let Some(value) = &mut e.draft.limit {
            ui.add(egui::DragValue::new(value).range(1..=65536));
        }
        if ui
            .checkbox(&mut e.draft.temperature.is_some(), "Set temperature")
            .changed()
        {
            e.draft.temperature = if e.draft.temperature.is_none() {
                Some(0.7)
            } else {
                None
            };
        }
        if let Some(value) = &mut e.draft.temperature {
            ui.add(egui::Slider::new(value, 0.0..=1.0));
        }
    });
}

impl Settings {
    #[cfg(all(feature = "storybook", feature = "bedrock"))]
    pub(in crate::ui) fn bedrock_example() -> Self {
        Self {
            editor: Some(Editor {
                draft: Target {
                    protocol: Protocol::Bedrock,
                    access: new_access(),
                    name: "Bedrock".into(),
                    region: "us-east-1".into(),
                    profile: "default".into(),
                    ..Target::default()
                },
                ..Editor::default()
            }),
            ..Self::default()
        }
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(ui: &mut Ui, registry: &mut Registry, settings: &mut Self) {
        if !settings.preview {
            *registry = Registry::example().0;
            if let View::Guide(index) = settings.view {
                settings.subscriptions.example_login(index);
                registry.cli[index].selected.push("example-large".into());
            }
            if matches!(settings.view, View::CliModels(_)) {
                registry.cli[0].catalog = [
                    "example-fast",
                    "example-large",
                    "example-small",
                    "example-pro",
                    "example-code",
                    "example-mini",
                    "example-chat",
                    "example-base",
                    "example-max",
                ]
                .into_iter()
                .map(String::from)
                .collect();
                registry.cli[0].selected.push("example-large".into());
            }
            settings.subscriptions.use_fixtures();
            settings.preview = true;
        }
        settings.show(ui, registry);
    }
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn cli_setup_example() -> Self {
        let mut settings = Self {
            view: View::Guide(0),
            preview: true,
            ..Default::default()
        };
        settings.subscriptions.use_fixtures();
        settings.subscriptions.begin_setup(0);
        settings
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn cli_example(index: usize) -> Self {
        Self {
            view: View::Guide(index),
            ..Default::default()
        }
    }
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn saved_cli_example() -> Self {
        Self {
            view: View::CliModels(0),
            ..Default::default()
        }
    }
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn chooser_example() -> Self {
        Self {
            view: View::Providers,
            ..Self::default()
        }
    }

    fn edit(&mut self, ui: &mut Ui, r: &mut Registry) {
        if let Some(editor) = &mut self.editor {
            ui.set_max_width(ui.available_width().min(680.));
            ui.spacing_mut().text_edit_width = ui.available_width().min(560.);
            let old = editor.draft.root.clone();
            form(ui, editor);
            if old != editor.draft.root {
                if editor.authorized {
                    self.notice = "Unsaved key discarded. Revoke it at OpenRouter.".into();
                    editor.authorized = false;
                    editor.key.clear();
                }
                self.choices.clear();
            }
            let can_connect = editor.draft.root == openrouter::ROOT
                && editor.draft.protocol == Protocol::Compatible
                && !editor.authorized
                && !self.preview;
            let connect = can_connect && action(ui, "arrow-square-out", "Connect with OpenRouter");
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                kit::icon(ui, "cube", 16.);
                ui.strong("Model");
            });
            ui.add(
                egui::TextEdit::singleline(&mut editor.draft.model).hint_text("Provider model ID"),
            );
            let discover = ui
                .horizontal_wrapped(|ui| {
                    let lookup = editor.draft.protocol != Protocol::Bedrock
                        && action(ui, "plugs-connected", "Test and list models");
                    if !self.choices.is_empty() {
                        egui::ComboBox::from_id_salt("discovered")
                            .selected_text("Choose model")
                            .show_ui(ui, |ui| {
                                for id in &self.choices {
                                    ui.selectable_value(&mut editor.draft.model, id.clone(), id);
                                }
                            });
                    }
                    lookup
                })
                .inner;
            permissions(ui, &mut editor.draft.access);
            options(ui, editor);
            ui.add_space(6.);
            ui.separator();
            let (save, cancel) = ui
                .horizontal_wrapped(|ui| {
                    (
                        kit::primary(
                            ui,
                            "check",
                            if editor.original.is_some() {
                                "Update"
                            } else {
                                "Save"
                            },
                            kit::Readiness::Ready,
                        ),
                        ui.add(kit::button("Cancel")).clicked(),
                    )
                })
                .inner;
            if connect {
                self.notice.clear();
                match Worker::start("openrouter-login", ui.ctx().clone(), openrouter::connect) {
                    Ok(job) => self.sign_in = Some(job),
                    Err(_) => self.notice = "Could not start browser sign-in.".into(),
                }
            } else if save {
                if !self.durable {
                    editor.temporary = true;
                }
                if self.preview {
                    r.insert(editor.draft.clone(), editor.original);
                    self.view = View::Saved;
                }
                self.save(ui.ctx());
            } else if discover {
                self.discover(ui.ctx());
            } else if cancel {
                self.abandon();
            }
        }
    }
    fn notices(&self, ui: &mut Ui) {
        if !self.preview
            && (self.notice.contains("OpenRouter")
                || self.editor.as_ref().is_some_and(|e| e.authorized))
        {
            ui.hyperlink_to(
                "Manage or revoke OpenRouter keys ↗",
                "https://openrouter.ai/settings/keys",
            );
        }
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
    }
    fn saved(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        use super::subscriptions::{CLI, short_name};

        if kit::primary(ui, "plus", "Add model", kit::Readiness::Ready) {
            self.view = View::Providers;
            self.notice.clear();
        }
        ui.weak("Models are shared across all your projects.");
        ui.add_space(6.);
        let mut dirty = false;
        if !r.items.is_empty() {
            dirty |= ui
                .radio_value(&mut r.default, 0, "Use last selected model")
                .changed();
        }
        for (index, provider) in CLI.into_iter().enumerate() {
            let prefs = &r.cli[index];
            let signed_in = self.subscriptions.signed_in(index);
            if !self.subscriptions.configured(index, prefs) {
                continue;
            }
            let active = r.connected.iter().filter(|m| m.root == provider).count();
            let status = if let Some(text) = self.subscriptions.status(index) {
                text
            } else if !signed_in {
                "Sign in to use"
            } else if prefs.selected.is_empty() {
                "Connected · No models selected"
            } else if active == 0 {
                "Unavailable for this account"
            } else if active < prefs.selected.len() {
                "Connected · Some models unavailable"
            } else {
                "Connected"
            };
            let names = prefs
                .selected
                .iter()
                .map(|id| {
                    prefs
                        .aliases
                        .get(id)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| short_name(id), str::to_owned)
                })
                .collect::<Vec<_>>();
            ui.add_space(6.);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                vendors::mark(ui, provider);
                ui.strong(provider);
                ui.weak(status);
            });
            if !names.is_empty() {
                ui.add(egui::Label::new(names.join(" · ")).truncate())
                    .on_hover_text(names.join("\n"));
            }
            ui.horizontal_wrapped(|ui| {
                if action(ui, "pencil-simple", "Edit") {
                    self.notice.clear();
                    self.view = View::CliModels(index);
                }
                if self.subscriptions.restoring(index) {
                    return;
                }
                if Removal::Provider(provider).confirm(ui) {
                    self.subscriptions.remove_provider(ui.ctx(), r, index);
                    self.notice.clear();
                    dirty = true;
                }
            });
        }
        for i in 0..r.items.len() {
            let m = r.items[i].clone();
            let detail = if m.protocol == Protocol::Bedrock {
                m.description()
            } else {
                format!("{} · {}", m.model, m.root)
            };
            let (edit, remove) = row(ui, &m, &detail, |ui| {
                if m.available() {
                    dirty |= ui.radio_value(&mut r.default, m.id, "Default").changed();
                } else {
                    ui.weak(if m.disabled {
                        "Disabled"
                    } else {
                        "Unavailable"
                    });
                }
                ui.menu_button("More", |ui| {
                    if action(ui, "copy", "Duplicate") {
                        self.editor = Some(Editor {
                            draft: m.clone(),
                            ..Editor::default()
                        });
                        self.notice.clear();
                        ui.close();
                    }
                    if i > 0 && action(ui, "arrow-up", "Move up") {
                        r.items.swap(i - 1, i);
                        dirty = true;
                        ui.close();
                    }
                    if ui
                        .add(kit::button(if m.disabled { "Enable" } else { "Disable" }))
                        .clicked()
                    {
                        r.items[i].disabled = !m.disabled;
                        if r.default == m.id {
                            r.default = 0;
                        }
                        dirty = true;
                        ui.close();
                    }
                });
            });
            if edit {
                self.notice.clear();
                self.editor = Some(Editor {
                    draft: m.clone(),
                    original: Some(m.id),
                    ..Editor::default()
                });
            }
            if remove {
                r.items.remove(i);
                if r.default == m.id {
                    r.default = 0;
                }
                self.prune(r);
                self.notice = "Removed locally. Revoke unused keys at the provider.".into();
                return true;
            }
        }
        dirty
    }

    fn show(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        let mut dirty = false;
        // Each step owns its scroll offset and keyboard focus.
        ui.push_id((self.view, self.editor.is_some()), |ui| {
            kit::internal_page(ui, crate::shell::InternalPage::Ai, |ui| {
                self.content(ui, r, &mut dirty);
            });
        });
        dirty
    }

    fn content(&mut self, ui: &mut Ui, r: &mut Registry, dirty: &mut bool) {
        ui.spacing_mut().item_spacing = egui::vec2(6., 5.);
        ui.spacing_mut().interact_size.y = 25.;
        ui.spacing_mut().button_padding = egui::vec2(8., 4.);
        if self.editor.is_some() || matches!(self.view, View::Guide(_)) {
            ui.weak("Send shares your question, attachments and recent turns from this chat and repository with the selected model. Provider charges may apply.");
            ui.add_space(6.);
        }
        self.notices(ui);
        if self.job.is_some() {
            ui.label("Saving…");
            return;
        }
        if !self.durable && !self.preview {
            ui.label("Model settings unavailable. Model edits and API keys last for this window. Codex sign-in uses separate storage.");
        }
        if self.sign_in.is_some() {
            ui.label("Finish signing in with OpenRouter in your browser.");
            if ui.add(kit::button("Cancel sign-in")).clicked() {
                self.sign_in = None;
            }
            return;
        }
        if self.discovery.is_some() {
            if ui.add(kit::button("Cancel model lookup")).clicked() {
                self.discovery = None;
            }
            return;
        }
        ui.set_max_width(ui.available_width().min(760.));
        if self.editor.is_some() {
            self.edit(ui, r);
            return;
        }
        self.choices.clear();
        match self.view {
            View::Saved => *dirty = self.saved(ui, r),
            View::Providers => {
                if action(ui, "arrow-left", "All models") {
                    self.view = View::Saved;
                    return;
                }
                ui.add_space(8.);
                match vendors::choose(ui) {
                    Some(vendors::Vendor::Api(p)) => self.editor = Some(Editor::from_preset(p)),
                    Some(vendors::Vendor::Guided(index)) => {
                        if self.subscriptions.configured(index, &r.cli[index]) {
                            self.view = View::CliModels(index);
                        } else {
                            self.subscriptions.begin_setup(index);
                            self.view = View::Guide(index);
                        }
                    }
                    None => {}
                }
            }
            View::CliModels(index) | View::Guide(index) | View::Reconnect(index) => {
                if action(ui, "arrow-left", "All models") {
                    self.subscriptions.leave();
                    self.view = View::Saved;
                    return;
                }
                ui.add_space(8.);
                let connected = self.subscriptions.signed_in(index);
                let offline = matches!(self.view, View::CliModels(_)) && !connected;
                if offline {
                    let provider = super::subscriptions::CLI[index];
                    ui.horizontal(|ui| {
                        vendors::mark(ui, provider);
                        ui.strong(provider);
                    });
                    ui.weak("Connect to refresh the list or use these models.");
                    self.subscriptions.edit_saved(ui, &r.cli[index], index);
                } else {
                    if !connected {
                        if index == 0 {
                            ui.weak("Choose “Approve and remember” to reconnect automatically with your OS keyring.");
                        } else {
                            ui.weak("Sign-in lasts for this window.");
                        }
                    }
                    self.subscriptions.show(ui, &r.cli[index], index);
                    if !connected {
                        return;
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let label = if matches!(self.view, View::Guide(_)) {
                        "Save"
                    } else {
                        "Update"
                    };
                    if kit::primary(ui, "check", label, kit::Readiness::Ready) {
                        self.subscriptions.save(r, index);
                    } else if offline && action(ui, "plugs-connected", "Connect") {
                        self.view = View::Reconnect(index);
                        return;
                    } else if !self.subscriptions.restoring(index)
                        && Removal::Provider(super::subscriptions::CLI[index]).confirm(ui)
                    {
                        self.subscriptions.remove_provider(ui.ctx(), r, index);
                    } else {
                        return;
                    }
                    self.view = View::Saved;
                    *dirty = true;
                });
            }
        }
    }
}
pub(in crate::ui) fn page(ui: &mut Ui) {
    super::with(&ui.ctx().clone(), |s| {
        s.settings.durable = s.store.is_some();
        if s.store.as_ref().is_some_and(super::history::Store::failed) {
            ui.label("Changes could not be saved. If another window edited model settings, reopen this window.");
        }
        s.dirty |= s.settings.show(ui, &mut s.book.models);
    });
}

#[cfg(test)]
mod tests {
    use super::{Registry, Target};

    fn settings_clicks(registry: &mut Registry) -> impl FnMut(&str, &[&str], &[&str]) {
        use egui::{Event, Pos2, RawInput, Rect, vec2};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut settings = super::Settings {
            durable: true,
            ..Default::default()
        };
        settings.subscriptions.use_fixtures();
        let mut frame = move |events| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(750., 900.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    settings.show(ui, registry);
                },
            );
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        move |button: &str, expected: &[&str], hidden: &[&str]| {
            frame(vec![]);
            let labels = frame(vec![]);
            let shown = |name: &str| labels.iter().any(|(t, _)| t.ends_with(name));
            for label in expected {
                assert!(shown(label), "missing {label} in {labels:?}");
            }
            for label in hidden {
                assert!(!shown(label), "unexpected {label} in {labels:?}");
            }
            let pos = labels.iter().find(|(s, _)| s.ends_with(button)).unwrap().1;
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
    }

    #[test]
    fn permission_choices_line_up_and_stay_together_at_narrow_widths() {
        use egui::{Pos2, RawInput, Rect, vec2};
        for width in [310., 700.] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut access = super::new_access();
            let mut frame = || {
                ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 500.))),
                        ..Default::default()
                    },
                    |ui| super::permissions(ui, &mut access),
                )
            };
            frame().textures_delta.clear();
            let mut output = frame();
            output.textures_delta.clear();
            let mut rows = None;
            for choice in ["Off", "Ask each time", "Allow"] {
                let positions: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == choice => Some(t.pos),
                        _ => None,
                    })
                    .collect();
                assert_eq!(positions.len(), 2, "{choice} at {width}");
                assert_eq!(positions[0].x, positions[1].x, "{choice} at {width}");
                let ys = [positions[0].y, positions[1].y];
                assert_eq!(*rows.get_or_insert(ys), ys, "{choice} at {width}");
            }
        }
    }

    #[test]
    fn leaving_without_update_discards_offline_model_changes() {
        let mut registry = Registry::default();
        registry.cli[1].selected.push("grok-fast".into());
        {
            let mut click = settings_clicks(&mut registry);
            click("Edit", &["Grok Build"], &[]);
            click(
                &crate::ui::kit::phosphor_icon("arrow-left")
                    .unwrap()
                    .0
                    .to_string(),
                &["Display name"],
                &[],
            );
            click("All models", &[], &["Display name"]);
        }
        assert_eq!(registry.cli[1].selected, ["grok-fast"]);
    }

    #[test]
    #[cfg(unix)]
    fn cli_setup_saves_then_updates_each_provider() {
        use reviewable_ai::provider::Permission;
        for (provider, find) in [("Codex CLI", "Find codex"), ("Grok Build", "Find grok")] {
            // Older registries serialized Ask even for unused provider slots.
            let mut data = serde_json::to_value(Registry::default()).unwrap();
            for slot in data["cli"].as_array_mut().unwrap() {
                slot["access"] = serde_json::json!({"files":"Ask","web":"Ask"});
            }
            let mut registry: Registry = serde_json::from_value(data).unwrap();
            let arrow = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
            {
                let mut click = settings_clicks(&mut registry);
                click("Add model", &[], &[]);
                click(provider, &[], &[]);
                click(find, &[], &[]);
                click("Approve once", &[], &[]);
                click("Sign in with browser", &[], &[]);
                click(
                    &arrow("arrow-right"),
                    &["Selected", "Review files and diff", "Public web"],
                    &["Disconnect"],
                );
                click("Save", &["Display name"], &["Update"]);
                click("Edit", &["Example Fast", "Remove"], &["Disconnect"]);
                click("Off", &["Update"], &["Save"]);
                click("Update", &[], &[]);
            }
            assert_eq!(registry.connected.len(), 1);
            assert_eq!(registry.connected[0].access.files, Permission::Off);
            assert_eq!(registry.connected[0].access.web, Permission::Allow);
        }
    }

    #[test]
    fn editing_saved_cli_models_skips_setup_after_restart() {
        let mut registry = Registry::default();
        registry.cli[0].selected.push("gpt-6.3-astra".into());
        let mut click = settings_clicks(&mut registry);
        click("Edit", &["Codex CLI"], &[]);
        click(
            "All models",
            &["Selected", "Update", "Display name", "gpt-6.3-astra"],
            &["Find CLI"],
        );
    }

    #[test]
    fn signed_out_transfers_survive_reopening_without_enabling_sends() {
        let mut registry = Registry::default();
        registry.cli[1].selected.push("grok-fast".into());
        let arrow = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
        {
            let mut click = settings_clicks(&mut registry);
            click("Edit", &["Grok Build"], &[]);
            click(&arrow("arrow-left"), &["grok-fast"], &[]);
            click("Update", &["grok-fast"], &["Display name"]);
        }
        assert_eq!(registry.cli[1].selected, Vec::<String>::new());
        let mut saved: Registry =
            serde_json::from_slice(&serde_json::to_vec(&registry).unwrap()).unwrap();
        {
            let mut click = settings_clicks(&mut saved);
            click("Edit", &["Grok Build"], &[]);
            click(&arrow("arrow-right"), &["grok-fast"], &["Find CLI"]);
            click("Update", &["Display name"], &[]);
            click("Edit", &["Grok Build"], &[]);
            click("Connect", &["Display name"], &[]);
            click("All models", &["Find CLI"], &["Display name"]);
        }
        assert_eq!(saved.cli[1].selected, ["grok-fast"]);
        assert!(saved.connected.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn cli_setup_without_checkout_offers_discovery_and_custom_paths() {
        for (provider, find) in [("Codex CLI", "Find codex"), ("Grok Build", "Find grok")] {
            let mut registry = Registry::default();
            let mut click = settings_clicks(&mut registry);
            click("Add model", &[], &[]);
            click(provider, &["Choose a provider"], &[]);
            click(
                "All models",
                &[find, "Custom path…"],
                &["Open a checkout to connect this CLI."],
            );
        }
    }

    #[test]
    fn removing_a_model_requires_confirmation_before_clearing_the_default() {
        let (mut registry, id) = Registry::example();
        registry.default = id;
        {
            let mut click = settings_clicks(&mut registry);
            click("Remove", &["Local"], &[]);
            click("Cancel", &["Remove “Local” from all projects?"], &[]);
        }
        assert_eq!(registry.default, id);
        assert_eq!(registry.items[0].id, id);
        {
            let mut click = settings_clicks(&mut registry);
            click("Remove", &["Local"], &[]);
            click("Remove model", &[], &[]);
        }
        assert!(registry.items.is_empty());
        assert_eq!(registry.default, 0);
    }

    #[test]
    fn removing_a_cli_provider_requires_confirmation_in_list_and_editor() {
        for edit in [false, true] {
            let mut registry = Registry::default();
            registry.cli[1].selected.push("grok-fast".into());
            {
                let mut click = settings_clicks(&mut registry);
                if edit {
                    click("Edit", &["Grok Build"], &[]);
                }
                click("Remove", &[], &[]);
                click("Cancel", &["Remove provider"], &[]);
                click("Remove", if edit { &["Update"] } else { &["Edit"] }, &[]);
                click("Remove provider", &[], &[]);
            }
            assert_eq!(registry.cli[1].selected, Vec::<String>::new());
        }
    }

    #[test]
    fn model_setup_only_shows_the_selected_provider() {
        let mut registry = Registry::example().0;
        {
            let mut click = settings_clicks(&mut registry);
            click(
                "Add model",
                &["Local", "Edit", "Remove"],
                &[
                    "CLI providers",
                    "API providers",
                    "Find codex",
                    "Display name",
                ],
            );
            click(
                "OpenAI",
                &["Choose a provider", "Grok Build", "Ollama"],
                &["Find codex", "Display name", "Remove"],
            );
            click(
                "Cancel",
                &["Display name", "gpt-4.1-mini", "Save"],
                &["Find codex", "Grok Build", "Ollama"],
            );
            click("Codex CLI", &["Choose a provider"], &["Display name"]);
            click(
                "All models",
                &["Codex CLI", "Find CLI"],
                &["Grok Build", "Display name"],
            );
            click("Edit", &["Local", "Remove"], &["Find CLI"]);
            click(
                "Cancel",
                &["Display name", "example"],
                &["Choose a provider"],
            );
            click("Remove", &["Local"], &["Display name"]);
            click("Remove model", &[], &[]);
        }
        assert!(registry.items.is_empty());
    }

    #[test]
    fn bedrock_preset_follows_the_linked_provider_capability() {
        let model = Target {
            protocol: super::Protocol::Bedrock,
            ..Target::default()
        };
        assert_eq!(
            super::presets().any(|p| p.0 == "Bedrock"),
            model.available()
        );
    }

    #[test]
    fn closing_settings_ignores_an_already_queued_browser_key() {
        use super::{Editor, Settings, Worker};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };
        let flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        tx.send(Ok("fake-key".into())).unwrap();
        let mut settings = Settings {
            editor: Some(Editor::default()),
            sign_in: Some(Worker::fixture(Arc::clone(&flag), rx)),
            ..Settings::default()
        };
        settings.leave();
        assert!(flag.load(Ordering::Relaxed));
        settings.editor = Some(Editor::default());
        settings.poll(&mut Registry::default());
        assert_eq!(settings.editor.unwrap().key, "");
    }
    #[test]
    fn identical_picker_names_identify_the_destination_without_hovering() {
        let mut registry = Registry::default();
        for root in ["https://one.test", "https://two.test"] {
            registry.insert(
                Target {
                    name: "shared".into(),
                    model: "same".into(),
                    root: root.into(),
                    ..Target::default()
                },
                None,
            );
        }
        for target in &registry.items {
            assert!(registry.picker_label(target).contains(&target.root));
        }
    }

    #[test]
    fn edits_retire_the_old_destination_even_for_duplicate_names() {
        let mut r = Registry::default();
        for root in ["https://one.test", "https://two.test"] {
            r.insert(
                Target {
                    name: "shared".into(),
                    root: root.into(),
                    ..Target::default()
                },
                None,
            );
        }
        let first = r.items[0].id;
        r.items.reverse();
        assert_eq!(r.find(first).unwrap().root, "https://one.test");
        r.default = first;
        r.insert(
            Target {
                root: "https://three.test".into(),
                ..Target::default()
            },
            Some(first),
        );
        assert!(r.find(first).is_none(), "old drafts must not follow edits");
        assert_eq!(r.find(r.default).unwrap().root, "https://three.test");
    }

    #[test]
    fn api_roots_reject_plaintext_and_credentials() {
        let mut m = Target {
            name: "test".into(),
            model: "model".into(),
            ..Target::default()
        };
        for root in [
            "http://example.org",
            "http://127.0.0.1.evil.test",
            "https://key@api.test",
            "https://api.test/?token=secret",
            "file:///tmp/test",
        ] {
            m.root = root.into();
            assert!(m.validate().is_err(), "accepted {root}");
        }
        m.root = "http://[::1]:8080/prefix/v1/".into();
        m.validate().unwrap();
        assert_eq!(m.root, "http://[::1]:8080/prefix/v1");
    }
    #[test]
    fn compatible_request_preserves_prefix_and_sends_only_confirmed_text() {
        use reviewable_ai::{Backend, provider};
        use serde_json::json;
        use std::{
            io::{Read, Write},
            net::TcpListener,
            sync::atomic::AtomicBool,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        // Existing registry entries predate streaming and AWS profile fields.
        let mut registry: Registry = serde_json::from_value(json!({
            "default": 7, "next": 7,
            "items": [{
                "id": 7, "name": "Local", "model": "custom:3", "protocol": "Compatible",
                "root": format!("http://{}/team/v1", listener.local_addr().unwrap()),
                "credential": null, "disabled": false
            }]
        }))
        .unwrap();
        registry.validate().unwrap();
        let target = registry.find(registry.default).unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut bytes = Vec::new();
            let mut part = [0; 4096];
            loop {
                let n = socket.read(&mut part).unwrap();
                assert_ne!(n, 0);
                bytes.extend_from_slice(&part[..n]);
                if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n")
                    && let Some(size) = String::from_utf8_lossy(&bytes[..pos])
                        .to_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok())
                    && bytes.len() >= pos + 4 + size
                {
                    break;
                }
            }
            let raw = String::from_utf8(bytes).unwrap();
            let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("POST /team/v1/chat/completions HTTP/1.1"));
            assert!(!headers.to_lowercase().contains("authorization"));
            let request: serde_json::Value = serde_json::from_str(body).unwrap();
            assert_eq!(request["model"], "custom:3");
            assert_eq!(request["messages"][1]["content"], "only this");
            assert_eq!(request["messages"].as_array().unwrap().len(), 2);
            let text = r#"{"choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        });
        let result = provider::custom(target, None, provider::SYSTEM).answer(
            "only this",
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(result.unwrap(), "ok");
        server.join().unwrap();
    }
}
