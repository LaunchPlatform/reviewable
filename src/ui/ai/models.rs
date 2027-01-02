//! Saved model IDs never depend on picker order. A credential belongs to one API root.
pub(super) mod provider_options;
use super::{Context, NO_MODEL, Worker};
use crate::ui::kit;
use egui::Ui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

pub(super) use reviewable_ai::provider::{ApiModelConfig, Protocol};
use reviewable_ai::{
    openrouter,
    provider::{self, Result},
};

/// A persisted choice never uses a CLI registration number or a display name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum ModelSelection {
    Api {
        config_id: usize,
    },
    Cli {
        provider_id: CliProvider,
        model_id: String,
    },
}

use super::cli_providers::CliProviderPreferences;
use reviewable_ai::CliProvider;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct CliPreferences {
    pub(super) codex: CliProviderPreferences,
    pub(super) grok: CliProviderPreferences,
}
impl CliPreferences {
    pub(super) fn get(&self, index: usize) -> &CliProviderPreferences {
        [&self.codex, &self.grok][index]
    }
    pub(super) fn get_mut(&mut self, index: usize) -> &mut CliProviderPreferences {
        [&mut self.codex, &mut self.grok]
            .into_iter()
            .nth(index)
            .expect("known CLI provider")
    }
}

/// A window-local picker entry. A remembered sign-in can register a model
/// before the CLI connection verifies its availability.
#[derive(Clone)]
pub(super) struct RegisteredCliModel {
    pub(super) id: usize,
    pub(super) provider_id: CliProvider,
    pub(super) provider_model_id: String,
    pub(super) display_name: String,
    pub(super) access: provider::Access,
}

impl RegisteredCliModel {
    pub(super) fn provider_name(&self) -> &'static str {
        match self.provider_id {
            CliProvider::Codex => "Codex CLI",
            CliProvider::GrokBuild => "Grok Build",
            _ => "CLI provider",
        }
    }
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum ProviderKind {
    Api,
    Cli,
}

/// The integration selected for a request. Only an API provider has an endpoint,
/// a request protocol and optional credentials managed by Reviewable.
#[derive(Clone)]
pub(super) enum ModelProvider {
    Api(ApiModelConfig),
    Cli(RegisteredCliModel),
}

impl ModelProvider {
    pub(super) fn kind(&self) -> ProviderKind {
        match self {
            Self::Api(_) => ProviderKind::Api,
            Self::Cli(_) => ProviderKind::Cli,
        }
    }
    pub(super) fn id(&self) -> usize {
        match self {
            Self::Api(m) => m.id,
            Self::Cli(m) => m.id,
        }
    }
    pub(super) fn access(&self) -> provider::Access {
        match self {
            Self::Api(m) => m.access,
            Self::Cli(m) => m.access,
        }
    }
    pub(super) fn provider_model_id(&self) -> &str {
        match self {
            Self::Api(m) => &m.provider_model_id,
            Self::Cli(m) => &m.provider_model_id,
        }
    }
    fn display_name(&self) -> &str {
        match self {
            Self::Api(m) => &m.display_name,
            Self::Cli(m) => &m.display_name,
        }
    }
    pub(super) fn description(&self) -> String {
        match self {
            Self::Api(m) => m.description(),
            Self::Cli(m) => format!(
                "{} · {} · {}",
                m.display_name,
                m.provider_model_id,
                m.provider_name()
            ),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(in crate::ui) struct ModelRegistry {
    #[serde(skip)]
    pub(super) last_selected: Option<ModelSelection>,
    pub(super) api_models: Vec<ApiModelConfig>,
    pub(super) cli_providers: CliPreferences,
    #[serde(skip)]
    pub(super) registered_cli_models: Vec<RegisteredCliModel>,
    #[serde(skip)]
    ephemeral: usize,
    #[serde(skip)]
    pub(in crate::ui) efforts: HashMap<usize, reviewable_ai::connection::ReasoningEfforts>,
    pub(super) default_api_model_id: usize,
    last_allocated_api_id: usize,
}
impl ModelRegistry {
    #[cfg(any(test, feature = "storybook"))]
    pub(in crate::ui) fn example() -> (Self, usize) {
        let mut registry = Self::default();
        registry.insert(
            ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "example".into(),
                api_root: "http://127.0.0.1:11434/v1".into(),
                ..ApiModelConfig::default()
            },
            None,
        );
        let id = registry.api_models[0].id;
        (registry, id)
    }

    pub(super) fn fresh(last_allocated_api_id: usize) -> std::io::Result<Self> {
        let mut registry = Self {
            last_allocated_api_id,
            ..Self::default()
        };
        registry.validate()?;
        Ok(registry)
    }

    pub(super) fn validate(&mut self) -> std::io::Result<()> {
        let mut seen = std::collections::HashSet::new();
        // Window-local CLI registrations count down from usize::MAX. Never restore one
        // as a saved API ID, even from hand-edited files.
        if self.last_allocated_api_id >= usize::MAX / 2 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for m in &mut self.api_models {
            if m.id == NO_MODEL
                || m.id > self.last_allocated_api_id
                || !seen.insert(m.id)
                || m.validate().is_err()
            {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        if self.default_api_model_id != NO_MODEL && !seen.contains(&self.default_api_model_id) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
    /// The selection file can outlive a registry. Reserve its missing API ID
    /// before a fresh configuration can claim it, including on later restarts.
    pub(super) fn restore_selection(&mut self, selection: ModelSelection) -> std::io::Result<()> {
        if let ModelSelection::Api { config_id } = selection
            && !self.api_models.iter().any(|model| model.id == config_id)
        {
            if config_id >= usize::MAX / 2 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            self.last_allocated_api_id = self.last_allocated_api_id.max(config_id);
        } else {
            self.last_selected = Some(selection);
        }
        Ok(())
    }

    pub(super) fn selection(&self, id: usize) -> Option<ModelSelection> {
        Some(match self.find(id)? {
            ModelProvider::Cli(m) => ModelSelection::Cli {
                provider_id: m.provider_id,
                model_id: m.provider_model_id,
            },
            ModelProvider::Api(_) => ModelSelection::Api { config_id: id },
        })
    }

    pub(super) fn remember(&mut self, id: usize) {
        if let Some(selection) = self.selection(id) {
            self.last_selected = Some(selection);
        }
    }

    pub(super) fn new_chat_model(&self) -> Option<ModelSelection> {
        self.selection(self.default_api_model_id)
            .or_else(|| self.last_selected.clone())
    }

    /// Resolve only against the matching kind of provider. An unavailable choice
    /// must never silently switch to another provider.
    pub(super) fn resolve_registry_id(&self, selection: Option<&ModelSelection>) -> usize {
        match selection {
            Some(ModelSelection::Api { config_id })
                if self.api_models.iter().any(|m| m.id == *config_id) =>
            {
                *config_id
            }
            None | Some(ModelSelection::Api { .. }) => NO_MODEL,
            Some(ModelSelection::Cli {
                provider_id,
                model_id,
            }) => self
                .registered_cli_models
                .iter()
                .find(|target| {
                    target.provider_id == *provider_id && target.provider_model_id == *model_id
                })
                .map_or(NO_MODEL, |target| target.id),
        }
    }

    pub(super) fn find(&self, id: usize) -> Option<ModelProvider> {
        self.api_models
            .iter()
            .find(|m| m.id == id && m.available())
            .cloned()
            .map(ModelProvider::Api)
            .or_else(|| {
                self.registered_cli_models
                    .iter()
                    .find(|m| m.id == id)
                    .cloned()
                    .map(ModelProvider::Cli)
            })
    }

    pub(super) fn is_cli_model(&self, id: usize) -> bool {
        self.registered_cli_models
            .iter()
            .any(|target| target.id == id)
    }

    pub(in crate::ui) fn register_cli_model(
        &mut self,
        provider: CliProvider,
        model: &str,
    ) -> usize {
        // Window-local CLI registrations must not advance the saved API allocator.
        let id = usize::MAX - self.ephemeral;
        self.ephemeral += 1;
        self.register(id, provider, model);
        id
    }
    pub(super) fn register(&mut self, id: usize, provider_id: CliProvider, model: &str) {
        self.registered_cli_models.push(RegisteredCliModel {
            id,
            display_name: super::cli_providers::short_name(model),
            provider_model_id: model.into(),
            provider_id,
            access: provider::Access::default(),
        });
    }
    pub(super) fn picker_label(&self, target: &ModelProvider) -> String {
        let others = self
            .api_models
            .iter()
            .filter(|m| m.available())
            .map(|m| (m.id, &m.display_name, &m.provider_model_id))
            .chain(
                self.registered_cli_models
                    .iter()
                    .map(|m| (m.id, &m.display_name, &m.provider_model_id)),
            );
        let mut duplicate = false;
        for (id, name, model) in others {
            if id != target.id() && name == target.display_name() {
                if model == target.provider_model_id() {
                    return target.description();
                }
                duplicate = true;
            }
        }
        if duplicate {
            format!("{} · {}", target.display_name(), target.provider_model_id())
        } else {
            target.display_name().to_owned()
        }
    }
    pub(super) fn label(&self, id: usize) -> &str {
        self.api_models
            .iter()
            .find(|m| m.id == id && m.available())
            .map(|m| m.display_name.as_str())
            .or_else(|| {
                self.registered_cli_models
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.display_name.as_str())
            })
            .unwrap_or("Unavailable · select model")
    }
    pub(super) fn insert(&mut self, mut model: ApiModelConfig, replace: Option<usize>) {
        self.last_allocated_api_id += 1;
        model.id = self.last_allocated_api_id;
        if let Some(previous) = replace
            && let Some(old) = self.api_models.iter_mut().find(|m| m.id == previous)
        {
            if self.last_selected
                == Some(ModelSelection::Api {
                    config_id: previous,
                })
            {
                self.last_selected = Some(ModelSelection::Api {
                    config_id: model.id,
                });
            }
            if self.default_api_model_id == previous {
                self.default_api_model_id = model.id;
            }
            *old = model;
        } else {
            self.api_models.push(model);
        }
    }
}

struct ProviderPreset(
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);
const PRESETS: &[ProviderPreset] = &[
    ProviderPreset("Ollama", "http://127.0.0.1:11434/v1", "llama3.2", None),
    ProviderPreset("LM Studio", "http://127.0.0.1:1234/v1", "", None),
    ProviderPreset(
        "OpenAI",
        "https://api.openai.com/v1",
        "gpt-4.1-mini",
        Some("https://platform.openai.com/settings/organization/api-keys"),
    ),
    ProviderPreset(
        "Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "gemini-2.5-flash",
        Some("https://aistudio.google.com/apikey"),
    ),
    ProviderPreset(
        "OpenRouter",
        "https://openrouter.ai/api/v1",
        "openai/gpt-4.1-mini",
        Some("https://openrouter.ai/settings/keys"),
    ),
    ProviderPreset(
        "Anthropic",
        "https://api.anthropic.com/v1",
        "claude-sonnet-4-5",
        Some("https://platform.claude.com/settings/keys"),
    ),
    ProviderPreset("Bedrock", "", "", None),
    ProviderPreset("Custom", "", "", None),
];

fn presets() -> impl Iterator<Item = &'static ProviderPreset> {
    PRESETS
        .iter()
        .filter(|p| p.0 != "Bedrock" || Protocol::BedrockConverse.supported())
}

#[derive(Default)]
struct Editor {
    draft: ApiModelConfig,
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
    CliSetup(usize),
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

fn row(
    ui: &mut Ui,
    model: &ApiModelConfig,
    detail: &str,
    extra: impl FnOnce(&mut Ui),
) -> (bool, bool) {
    ui.add_space(6.);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        provider_options::mark(ui, provider_options::provider(model));
        ui.strong(&model.display_name);
        ui.weak(detail);
    });
    ui.horizontal_wrapped(|ui| {
        let edit = action(ui, "pencil-simple", "Edit");
        let remove = Removal::Model(model.id, &model.display_name).confirm(ui);
        extra(ui);
        (edit, remove)
    })
    .inner
}

#[derive(Default)]
pub(in crate::ui) struct Settings {
    view: View,
    pub(super) cli_providers: super::cli_providers::CliProviders,
    preview: bool,
    editor: Option<Editor>,
    pub(super) secrets: HashMap<String, String>,
    job: Option<Worker<Result<ApiModelConfig>>>,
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
        self.cli_providers.leave();
        self.view = View::Saved;
        self.sign_in = None;
        self.discovery = None;
        if self.job.is_none() {
            self.abandon();
        }
    }
    pub(super) fn poll(&mut self, registry: &mut ModelRegistry) -> bool {
        let updated = self.cli_providers.poll(registry);
        if let Some(result) = Worker::poll(&mut self.sign_in)
            && let Some(editor) = &mut self.editor
            && editor.draft.api_root == openrouter::ROOT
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
        match outcome.unwrap_or(Err("API model worker stopped.")) {
            Ok(model) => {
                if let Some(editor) = self.editor.take() {
                    if editor.temporary
                        && !editor.key.is_empty()
                        && let Some(id) = &model.credential_id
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
                .credential_id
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
    fn prune(&mut self, registry: &ModelRegistry) {
        self.secrets.retain(|id, _| {
            registry
                .api_models
                .iter()
                .any(|m| m.credential_id.as_ref() == Some(id))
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

            model.credential_id = Some(id);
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

// Initial permissions for a new API model or CLI provider.
pub(in crate::ui) fn new_access() -> provider::Access {
    provider::Access {
        files: provider::Permission::Allow,
        web: provider::Permission::Allow,
        reviews: provider::Permission::Ask,
    }
}

pub(in crate::ui) fn permissions(ui: &mut Ui, access: &mut provider::Access) {
    egui::CollapsingHeader::new("Tool permissions")
        .default_open(true)
        .show(ui, |ui| {
            let tools = [
                ("Review files and diff", "files", &mut access.files),
                ("Public web", "globe", &mut access.web),
                ("Review proposals", "chat-circle", &mut access.reviews),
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
            ui.weak("Review proposals stay local to this session. Allow lets the model list and change its proposals without asking. Publishing always requires a separate action.");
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
    if ui.text_edit_singleline(&mut e.draft.api_root).changed() {
        e.draft.credential_id = None;
        e.key.clear();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(if e.draft.credential_id.is_some() {
            "Replace saved API key"
        } else {
            "API key (optional)"
        });
        if let Some(link) = presets()
            .find(|p| p.1 == e.draft.api_root)
            .and_then(|p| p.3)
        {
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
        let provider = provider_options::provider(&e.draft);
        provider_options::mark(ui, provider);
        ui.heading(provider);
    });
    ui.add_space(6.);
    ui.label("Display name");
    ui.text_edit_singleline(&mut e.draft.display_name);
    if e.draft.protocol == Protocol::BedrockConverse {
        ui.label("AWS profile");
        ui.text_edit_singleline(&mut e.draft.profile);
        ui.label("AWS region");
        ui.text_edit_singleline(&mut e.draft.region);
        ui.hyperlink_to(
            "Set up IAM Identity Center ↗",
            "https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-sso.html",
        );
        ui.label("Use an existing profile. For SSO, sign in with aws sso login --profile NAME. Inference profiles can route across regions.");
        if !Protocol::BedrockConverse.supported() {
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
                draft: ApiModelConfig {
                    protocol: Protocol::BedrockConverse,
                    access: new_access(),
                    display_name: "Bedrock".into(),
                    region: "us-east-1".into(),
                    profile: "default".into(),
                    ..ApiModelConfig::default()
                },
                ..Editor::default()
            }),
            ..Self::default()
        }
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(ui: &mut Ui, registry: &mut ModelRegistry, settings: &mut Self) {
        if !settings.preview {
            *registry = ModelRegistry::example().0;
            if let View::CliSetup(index) = settings.view {
                settings.cli_providers.example_login(index);
                registry
                    .cli_providers
                    .get_mut(index)
                    .selected_model_ids
                    .push("example-large".into());
            }
            if matches!(settings.view, View::CliModels(_)) {
                registry.cli_providers.codex.catalog = [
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
                registry
                    .cli_providers
                    .codex
                    .selected_model_ids
                    .push("example-large".into());
            }
            settings.cli_providers.use_fixtures();
            settings.preview = true;
        }
        settings.show(ui, registry);
    }
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn cli_setup_example() -> Self {
        let mut settings = Self {
            view: View::CliSetup(0),
            preview: true,
            ..Default::default()
        };
        settings.cli_providers.use_fixtures();
        settings
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn cli_example(index: usize) -> Self {
        Self {
            view: View::CliSetup(index),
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
    pub(in crate::ui) fn remembered_cli_example() -> Self {
        let mut settings = Self::saved_cli_example();
        settings.cli_providers.remembered_example();
        settings
    }
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn chooser_example() -> Self {
        Self {
            view: View::Providers,
            ..Self::default()
        }
    }

    fn edit(&mut self, ui: &mut Ui, r: &mut ModelRegistry) {
        if let Some(editor) = &mut self.editor {
            ui.set_max_width(ui.available_width().min(680.));
            ui.spacing_mut().text_edit_width = ui.available_width().min(560.);
            let old = editor.draft.api_root.clone();
            form(ui, editor);
            if old != editor.draft.api_root {
                if editor.authorized {
                    self.notice = "Unsaved key discarded. Revoke it at OpenRouter.".into();
                    editor.authorized = false;
                    editor.key.clear();
                }
                self.choices.clear();
            }
            let can_connect = editor.draft.api_root == openrouter::ROOT
                && editor.draft.protocol == Protocol::ChatCompletions
                && !editor.authorized
                && !self.preview;
            let connect = can_connect && action(ui, "arrow-square-out", "Connect with OpenRouter");
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                kit::icon(ui, "cube", 16.);
                ui.strong("Model");
            });
            ui.add(
                egui::TextEdit::singleline(&mut editor.draft.provider_model_id)
                    .hint_text("Provider model ID"),
            );
            let discover = ui
                .horizontal_wrapped(|ui| {
                    let lookup = editor.draft.protocol != Protocol::BedrockConverse
                        && action(ui, "plugs-connected", "Test and list models");
                    if !self.choices.is_empty() {
                        egui::ComboBox::from_id_salt("discovered")
                            .selected_text("Choose model")
                            .show_ui(ui, |ui| {
                                for id in &self.choices {
                                    ui.selectable_value(
                                        &mut editor.draft.provider_model_id,
                                        id.clone(),
                                        id,
                                    );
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
    fn saved(&mut self, ui: &mut Ui, r: &mut ModelRegistry) -> bool {
        use super::cli_providers::{CLI, short_name};

        if kit::primary(ui, "plus", "Add model", kit::Readiness::Ready) {
            self.view = View::Providers;
            self.notice.clear();
        }
        ui.weak("Models are shared across all your projects.");
        ui.add_space(6.);
        let mut dirty = false;
        if !r.api_models.is_empty() {
            dirty |= ui
                .radio_value(&mut r.default_api_model_id, 0, "Use last selected model")
                .changed();
        }
        for (index, preset) in CLI.into_iter().enumerate() {
            let provider = preset.title;
            let prefs = r.cli_providers.get(index);
            let signed_in = self.cli_providers.signed_in(index);
            if !self.cli_providers.configured(index, prefs) {
                continue;
            }
            let active = r
                .registered_cli_models
                .iter()
                .filter(|m| m.provider_id == preset.provider)
                .count();
            let status = if let Some(text) = self.cli_providers.status(index) {
                text
            } else if !signed_in {
                "Sign in to use"
            } else if prefs.selected_model_ids.is_empty() {
                "Connected · No models selected"
            } else if active == 0 {
                "Unavailable for this account"
            } else if active < prefs.selected_model_ids.len() {
                "Connected · Some models unavailable"
            } else {
                "Connected"
            };
            let names = prefs
                .selected_model_ids
                .iter()
                .map(|id| {
                    prefs
                        .display_names
                        .get(id)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| short_name(id), str::to_owned)
                })
                .collect::<Vec<_>>();
            ui.add_space(6.);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                provider_options::mark(ui, provider);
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
                if self.cli_providers.restoring(index) {
                    return;
                }
                if Removal::Provider(provider).confirm(ui) {
                    self.cli_providers.remove_provider(ui.ctx(), r, index);
                    self.notice.clear();
                    dirty = true;
                }
            });
        }
        for i in 0..r.api_models.len() {
            let m = r.api_models[i].clone();
            let detail = if m.protocol == Protocol::BedrockConverse {
                m.description()
            } else {
                format!("{} · {}", m.provider_model_id, m.api_root)
            };
            let (edit, remove) = row(ui, &m, &detail, |ui| {
                if m.available() {
                    dirty |= ui
                        .radio_value(&mut r.default_api_model_id, m.id, "Default")
                        .changed();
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
                        r.api_models.swap(i - 1, i);
                        dirty = true;
                        ui.close();
                    }
                    if ui
                        .add(kit::button(if m.disabled { "Enable" } else { "Disable" }))
                        .clicked()
                    {
                        r.api_models[i].disabled = !m.disabled;
                        if r.default_api_model_id == m.id {
                            r.default_api_model_id = 0;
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
                r.api_models.remove(i);
                if r.default_api_model_id == m.id {
                    r.default_api_model_id = 0;
                }
                self.prune(r);
                self.notice = "Removed locally. Revoke unused keys at the provider.".into();
                return true;
            }
        }
        dirty
    }

    fn show(&mut self, ui: &mut Ui, r: &mut ModelRegistry) -> bool {
        let mut dirty = false;
        // Each step owns its scroll offset and keyboard focus.
        ui.push_id((self.view, self.editor.is_some()), |ui| {
            kit::internal_page(ui, crate::shell::InternalPage::AiModels, |ui| {
                self.content(ui, r, &mut dirty);
            });
        });
        dirty
    }

    fn content(&mut self, ui: &mut Ui, r: &mut ModelRegistry, dirty: &mut bool) {
        ui.spacing_mut().item_spacing = egui::vec2(6., 5.);
        ui.spacing_mut().interact_size.y = 25.;
        ui.spacing_mut().button_padding = egui::vec2(8., 4.);
        if self.editor.is_some() || matches!(self.view, View::CliSetup(_)) {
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
                match provider_options::choose(ui) {
                    Some(provider_options::ProviderOption::Api(p)) => {
                        self.editor = Some(Editor::from_preset(p));
                    }
                    Some(provider_options::ProviderOption::Cli(index)) => {
                        if self
                            .cli_providers
                            .configured(index, r.cli_providers.get(index))
                        {
                            self.view = View::CliModels(index);
                        } else {
                            self.view = View::CliSetup(index);
                        }
                    }
                    None => {}
                }
            }
            View::CliModels(index) | View::CliSetup(index) | View::Reconnect(index) => {
                if action(ui, "arrow-left", "All models") {
                    self.cli_providers.leave();
                    self.view = View::Saved;
                    return;
                }
                ui.add_space(8.);
                let needs_sign_in =
                    !self.cli_providers.signed_in(index) && !self.cli_providers.deferred(index);
                let offline = matches!(self.view, View::CliModels(_)) && needs_sign_in;
                if offline {
                    let provider = super::cli_providers::CLI[index].title;
                    ui.horizontal(|ui| {
                        provider_options::mark(ui, provider);
                        ui.strong(provider);
                    });
                    ui.weak("Connect to refresh the list or use these models.");
                    self.cli_providers
                        .edit_saved(ui, r.cli_providers.get(index), index);
                } else {
                    if self.cli_providers.deferred(index) {
                        ui.weak("Codex connects when you send a question or refresh models.");
                    } else if needs_sign_in {
                        if index == 0 {
                            ui.weak("Choose “Approve and remember” to reconnect automatically with your OS keyring.");
                        } else {
                            ui.weak("Sign-in lasts for this window.");
                        }
                    }
                    self.cli_providers
                        .show(ui, r.cli_providers.get(index), index);
                    if needs_sign_in {
                        return;
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let label = if matches!(self.view, View::CliSetup(_)) {
                        "Save"
                    } else {
                        "Update"
                    };
                    if kit::primary(ui, "check", label, kit::Readiness::Ready) {
                        self.cli_providers.save(r, index);
                    } else if (offline || self.cli_providers.resume_failed(index))
                        && action(ui, "plugs-connected", "Connect")
                    {
                        self.cli_providers.reconnect(r, index);
                        self.view = View::Reconnect(index);
                        return;
                    } else if !self.cli_providers.restoring(index)
                        && Removal::Provider(super::cli_providers::CLI[index].title).confirm(ui)
                    {
                        self.cli_providers.remove_provider(ui.ctx(), r, index);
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
        if s.store
            .as_ref()
            .is_some_and(super::chat_store::ChatAndNoteWriter::failed)
        {
            ui.label("Changes could not be saved. If another window edited model settings, reopen this window.");
        }
        s.dirty |= s.settings.show(ui, &mut s.chat_and_notes.models);
    });
}

#[cfg(test)]
mod tests {
    use super::{ApiModelConfig, ModelRegistry};

    #[test]
    fn cli_and_api_identities_survive_reordering_without_crossing_providers() {
        use super::{CliProvider, ModelSelection};
        let (mut models, api) = ModelRegistry::example();
        let codex = models.register_cli_model(CliProvider::Codex, "same");
        models
            .cli_providers
            .codex
            .selected_model_ids
            .push("same".into());
        models
            .cli_providers
            .grok
            .selected_model_ids
            .push("another".into());
        let saved = serde_json::to_value(&models).unwrap();
        assert_eq!(
            saved["cli_providers"]["grok"]["selected_model_ids"][0],
            "another"
        );
        assert!(saved.get("registered_cli_models").is_none());
        let mut reopened: ModelRegistry = serde_json::from_value(saved).unwrap();
        reopened.validate().unwrap();
        let api_selection = serde_json::to_value(models.selection(api)).unwrap();
        assert_eq!(
            api_selection,
            serde_json::json!({"kind":"api","config_id":api})
        );
        let cli_selection = serde_json::to_value(models.selection(codex)).unwrap();
        assert_eq!(
            cli_selection,
            serde_json::json!({"kind":"cli","provider_id":"codex","model_id":"same"})
        );
        let cli: ModelSelection = serde_json::from_value(cli_selection).unwrap();
        assert_eq!(
            reopened.register_cli_model(CliProvider::GrokBuild, "same"),
            codex
        );
        assert_eq!(reopened.resolve_registry_id(Some(&cli)), super::NO_MODEL);
        let restored = reopened.register_cli_model(CliProvider::Codex, "same");
        assert_eq!(reopened.resolve_registry_id(Some(&cli)), restored);
        assert_eq!(
            reopened.resolve_registry_id(Some(&ModelSelection::Api { config_id: codex })),
            super::NO_MODEL
        );
        assert_eq!(
            reopened.resolve_registry_id(
                serde_json::from_value::<Option<ModelSelection>>(api_selection)
                    .unwrap()
                    .as_ref()
            ),
            api
        );
    }

    #[test]
    fn orphaned_api_choice_never_selects_the_first_model_in_a_new_registry() {
        let (original, id) = ModelRegistry::example();
        let choice = original.selection(id).unwrap();
        let mut replacement = ModelRegistry::default();
        replacement.restore_selection(choice.clone()).unwrap();
        replacement.insert(original.api_models[0].clone(), None);
        let mut reopened: ModelRegistry =
            serde_json::from_value(serde_json::to_value(replacement).unwrap()).unwrap();
        reopened.restore_selection(choice.clone()).unwrap();
        assert_eq!(reopened.resolve_registry_id(Some(&choice)), super::NO_MODEL);
        assert!(reopened.new_chat_model().is_none());
    }

    fn settings_clicks(registry: &mut ModelRegistry) -> impl FnMut(&str, &[&str], &[&str]) {
        use egui::{Event, Pos2, RawInput, Rect, vec2};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut settings = super::Settings {
            durable: true,
            ..Default::default()
        };
        settings.cli_providers.use_fixtures();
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
                assert_eq!(positions.len(), 3, "{choice} at {width}");
                assert_eq!(positions[0].x, positions[1].x, "{choice} at {width}");
                assert_eq!(positions[1].x, positions[2].x);
                let ys = [positions[0].y, positions[1].y, positions[2].y];
                assert_eq!(*rows.get_or_insert(ys), ys, "{choice} at {width}");
            }
        }
    }

    #[test]
    fn leaving_without_update_discards_offline_model_changes() {
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .grok
            .selected_model_ids
            .push("grok-fast".into());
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
        assert_eq!(
            registry.cli_providers.grok.selected_model_ids,
            ["grok-fast"]
        );
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn cli_setup_saves_then_updates_each_provider() {
        use reviewable_ai::provider::Permission;
        for (provider, find) in [("Codex CLI", "Find codex"), ("Grok Build", "Find grok")] {
            let mut registry = ModelRegistry::default();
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
            assert_eq!(registry.registered_cli_models.len(), 1);
            assert_eq!(
                registry.registered_cli_models[0].access.files,
                Permission::Off
            );
            assert_eq!(
                registry.registered_cli_models[0].access.web,
                Permission::Allow
            );
        }
    }

    #[test]
    fn editing_saved_cli_models_skips_setup_after_restart() {
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .codex
            .selected_model_ids
            .push("gpt-6.3-astra".into());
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
        let mut registry = ModelRegistry::default();
        registry
            .cli_providers
            .grok
            .selected_model_ids
            .push("grok-fast".into());
        let arrow = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
        {
            let mut click = settings_clicks(&mut registry);
            click("Edit", &["Grok Build"], &[]);
            click(&arrow("arrow-left"), &["grok-fast"], &[]);
            click("Update", &["grok-fast"], &["Display name"]);
        }
        assert_eq!(
            registry.cli_providers.grok.selected_model_ids,
            Vec::<String>::new()
        );
        let mut saved: ModelRegistry =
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
        assert_eq!(saved.cli_providers.grok.selected_model_ids, ["grok-fast"]);
        assert!(saved.registered_cli_models.is_empty());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn cli_setup_without_checkout_offers_discovery_and_custom_paths() {
        for (provider, find) in [("Codex CLI", "Find codex"), ("Grok Build", "Find grok")] {
            let mut registry = ModelRegistry::default();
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
        let (mut registry, id) = ModelRegistry::example();
        registry.default_api_model_id = id;
        {
            let mut click = settings_clicks(&mut registry);
            click("Remove", &["Local"], &[]);
            click("Cancel", &["Remove “Local” from all projects?"], &[]);
        }
        assert_eq!(registry.default_api_model_id, id);
        assert_eq!(registry.api_models[0].id, id);
        {
            let mut click = settings_clicks(&mut registry);
            click("Remove", &["Local"], &[]);
            click("Remove model", &[], &[]);
        }
        assert!(registry.api_models.is_empty());
        assert_eq!(registry.default_api_model_id, 0);
    }

    #[test]
    fn removing_a_cli_provider_requires_confirmation_in_list_and_editor() {
        for edit in [false, true] {
            let mut registry = ModelRegistry::default();
            registry
                .cli_providers
                .grok
                .selected_model_ids
                .push("grok-fast".into());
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
            assert_eq!(
                registry.cli_providers.grok.selected_model_ids,
                Vec::<String>::new()
            );
        }
    }

    #[test]
    fn model_setup_only_shows_the_selected_provider() {
        let mut registry = ModelRegistry::example().0;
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
        assert!(registry.api_models.is_empty());
    }

    #[test]
    fn bedrock_preset_follows_the_linked_provider_capability() {
        let model = ApiModelConfig {
            protocol: super::Protocol::BedrockConverse,
            ..ApiModelConfig::default()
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
        settings.poll(&mut ModelRegistry::default());
        assert_eq!(settings.editor.unwrap().key, "");
    }
    #[test]
    fn identical_picker_names_identify_the_destination_without_hovering() {
        let mut registry = ModelRegistry::default();
        for root in ["https://one.test", "https://two.test"] {
            registry.insert(
                ApiModelConfig {
                    display_name: "shared".into(),
                    provider_model_id: "same".into(),
                    api_root: root.into(),
                    ..ApiModelConfig::default()
                },
                None,
            );
        }
        for target in &registry.api_models {
            assert!(
                registry
                    .picker_label(&registry.find(target.id).unwrap())
                    .contains(&target.api_root)
            );
        }
    }

    #[test]
    fn edits_retire_the_old_destination_even_for_duplicate_names() {
        let mut r = ModelRegistry::default();
        for root in ["https://one.test", "https://two.test"] {
            r.insert(
                ApiModelConfig {
                    display_name: "shared".into(),
                    api_root: root.into(),
                    ..ApiModelConfig::default()
                },
                None,
            );
        }
        let first = r.api_models[0].id;
        r.api_models.reverse();
        assert_eq!(
            r.api_models
                .iter()
                .find(|m| m.id == first)
                .unwrap()
                .api_root,
            "https://one.test"
        );
        r.default_api_model_id = first;
        r.insert(
            ApiModelConfig {
                api_root: "https://three.test".into(),
                ..ApiModelConfig::default()
            },
            Some(first),
        );
        assert!(r.find(first).is_none(), "old drafts must not follow edits");
        assert_eq!(
            r.api_models
                .iter()
                .find(|m| m.id == r.default_api_model_id)
                .unwrap()
                .api_root,
            "https://three.test"
        );
    }

    #[test]
    fn api_roots_reject_plaintext_and_credentials() {
        let mut m = ApiModelConfig {
            display_name: "test".into(),
            provider_model_id: "model".into(),
            ..ApiModelConfig::default()
        };
        for root in [
            "http://example.org",
            "http://127.0.0.1.evil.test",
            "https://key@api.test",
            "https://api.test/?token=secret",
            "file:///tmp/test",
        ] {
            m.api_root = root.into();
            assert!(m.validate().is_err(), "accepted {root}");
        }
        m.api_root = "http://[::1]:8080/prefix/v1/".into();
        m.validate().unwrap();
        assert_eq!(m.api_root, "http://[::1]:8080/prefix/v1");
    }
    #[test]
    fn chat_completions_request_preserves_prefix_and_sends_only_confirmed_text() {
        use reviewable_ai::{Backend, provider};
        use serde_json::json;
        use std::{
            io::{Read, Write},
            net::TcpListener,
            sync::atomic::AtomicBool,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        // Exercise a serialized configuration through a loopback API provider.
        let mut registry: ModelRegistry = serde_json::from_value(json!({
            "default_api_model_id": 7, "last_allocated_api_id": 7, "cli_providers": ModelRegistry::default().cli_providers,
            "api_models": [{
                "id": 7, "display_name": "Local", "provider_model_id": "custom:3", "protocol": "chat_completions",
                "api_root": format!("http://{}/team/v1", listener.local_addr().unwrap()),
                "credential_id": null, "disabled": false, "stream": false,
                "access": { "files": "Ask", "web": "Ask" }, "profile": "", "region": ""
            }]
        }))
        .unwrap();
        registry.validate().unwrap();
        let target = registry
            .api_models
            .iter()
            .find(|m| m.id == registry.default_api_model_id)
            .unwrap();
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
