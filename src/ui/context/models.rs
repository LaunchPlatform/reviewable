//! Saved model IDs never depend on picker order. A credential belongs to one API root.
use super::{Context, RESERVED_MODEL_ID, Worker};
use crate::ui::{
    kit,
    review::thread::{Readiness, accent, icon_label, primary},
};
use egui::{Align, Layout, RichText, Ui};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

pub(super) use reviewable_ai::provider::{Protocol, Target};
use reviewable_ai::{
    openrouter,
    provider::{self, Result},
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(in crate::ui) struct Registry {
    pub(in crate::ui) items: Vec<Target>,
    pub(super) default: usize,
    next: usize,
}
impl Registry {
    #[cfg(any(test, feature = "storybook"))]
    pub(in crate::ui) fn examples(names: &[&str]) -> Self {
        let mut registry = Self::default();
        for name in names {
            registry.insert(
                Target {
                    name: (*name).into(),
                    model: "example".into(),
                    root: "http://127.0.0.1:0/v1".into(),
                    ..Target::default()
                },
                None,
            );
        }
        registry
    }
    pub(super) fn validate(&mut self) -> std::io::Result<()> {
        let mut seen = std::collections::HashSet::new();
        if self.next == usize::MAX {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        for m in &mut self.items {
            if m.id <= RESERVED_MODEL_ID
                || m.id > self.next
                || !seen.insert(m.id)
                || m.validate().is_err()
            {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }
    pub(super) fn find(&self, id: usize) -> Option<&Target> {
        self.items.iter().find(|m| m.id == id && m.available())
    }
    pub(super) fn label(&self, id: usize) -> &str {
        self.find(id).map_or("Select model", |m| m.name.as_str())
    }
    pub(super) fn insert(&mut self, mut model: Target, replace: Option<usize>) {
        self.next = self.next.max(RESERVED_MODEL_ID) + 1;
        model.id = self.next;
        if let Some(previous) = replace
            && let Some(old) = self.items.iter_mut().find(|m| m.id == previous)
        {
            if self.default == previous {
                self.default = model.id;
            }
            *old = model;
        } else {
            if self.items.is_empty() && model.available() {
                self.default = model.id;
            }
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
#[derive(Default)]
pub(in crate::ui) struct Settings {
    subscriptions: super::subscriptions::Subscriptions,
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
        self.subscriptions = super::subscriptions::Subscriptions::default();
        self.sign_in = None;
        self.discovery = None;
        if self.job.is_none() {
            self.abandon();
        }
    }
    pub(super) fn poll(&mut self, registry: &mut Registry) -> bool {
        self.subscriptions.poll();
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
            return false;
        };
        match outcome.unwrap_or(Err("Target worker stopped.")) {
            Ok(model) => {
                if let Some(editor) = self.editor.take() {
                    if !self.preview
                        && editor.temporary
                        && !editor.key.is_empty()
                        && let Some(id) = &model.credential
                    {
                        self.secrets.insert(id.clone(), editor.key);
                    }
                    registry.insert(model, editor.original);
                    self.prune(registry);
                }
                self.notice = "Model saved. Select it in Ask AI.".into();
                true
            }
            Err(reason) => {
                self.notice = reason.into();
                false
            }
        }
    }
    fn discover(&mut self, ctx: &Context) {
        let Some(editor) = &self.editor else { return };
        if self.preview {
            self.choices = vec!["example".into(), "example-small".into()];
            self.notice = "Example results. No network request sent.".into();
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
            self.job = Worker::start("preview-model", ctx.clone(), move |_| {
                model.validate()?;
                Ok(model)
            })
            .ok();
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

fn provider(e: &Editor) -> &'static str {
    if e.draft.protocol == Protocol::Bedrock {
        return "Bedrock";
    }
    PRESETS
        .iter()
        .find(|p| !p.1.is_empty() && p.1 == e.draft.root)
        .map_or("Custom", |p| p.0)
}

fn provider_icon(name: &str) -> &'static str {
    match name {
        "Ollama" | "LM Studio" => "desktop",
        "Custom" => "plugs",
        _ => "cloud",
    }
}

fn providers(ui: &mut Ui, current: Option<&str>) -> Option<Target> {
    ui.set_min_width(175.);
    let mut result = None;
    let mut group = "";
    for Preset(name, root, model, _) in presets() {
        let icon = provider_icon(name);
        if group != icon {
            if !group.is_empty() {
                ui.separator();
            }
            group = icon;
            ui.label(match icon {
                "desktop" => "Local",
                "plugs" => "Other",
                _ => "Hosted",
            });
        }
        let label = icon_label(ui, icon, name, ui.visuals().strong_text_color());
        if ui.selectable_label(current == Some(*name), label).clicked() {
            ui.close();
            if current != Some(*name) {
                result = Some(Target {
                    name: (*name).into(),
                    root: (*root).into(),
                    model: (*model).into(),
                    profile: "default".into(),
                    region: "us-east-1".into(),
                    protocol: match *name {
                        "Bedrock" => Protocol::Bedrock,
                        "Anthropic" => Protocol::Messages,
                        _ => Protocol::Compatible,
                    },
                    ..Target::default()
                });
            }
        }
    }
    result
}

fn preset(ui: &mut Ui, e: &mut Editor) {
    ui.label("Provider");
    let name = provider(e);
    egui::ComboBox::from_id_salt("provider")
        .width(ui.available_width())
        .selected_text(icon_label(
            ui,
            provider_icon(name),
            name,
            ui.visuals().strong_text_color(),
        ))
        .show_ui(ui, |ui| {
            if let Some(target) = providers(ui, Some(name)) {
                e.draft = target;
                e.key.clear();
            }
        });
}

fn field(ui: &mut Ui, title: &str, value: &mut String, hint: &str) -> egui::Response {
    ui.label(title);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    )
}

fn http_fields(ui: &mut Ui, e: &mut Editor) {
    if field(ui, "API root", &mut e.draft.root, "https://example.com/v1").changed() {
        e.draft.credential = None;
        e.key.clear();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(if e.draft.credential.is_some() {
            "Replace saved API key"
        } else {
            "API key"
        });
        if let Some(link) = PRESETS
            .iter()
            .find(|p| p.1 == e.draft.root)
            .and_then(|p| p.3)
        {
            ui.hyperlink_to("Get an API key ↗", link);
        }
    });
    let hint = if e.draft.credential.is_some() {
        "Leave blank to keep the current key"
    } else if PRESETS.iter().any(|p| p.1 == e.draft.root && p.3.is_some()) {
        "Paste your provider key"
    } else {
        "Optional for local servers"
    };
    // Never allow undo to restore a credential from another destination.
    let mut key = egui::TextEdit::singleline(&mut e.key)
        .hint_text(hint)
        .desired_width(f32::INFINITY)
        .password(true)
        .show(ui);
    key.state.clear_undoer();
    key.state.store(ui.ctx(), key.response.id);
    ui.checkbox(&mut e.temporary, "Keep new key only until exit");
}

fn form(ui: &mut Ui, e: &mut Editor) {
    ui.strong(
        RichText::new(if e.original.is_some() {
            "Edit model"
        } else {
            "Add model"
        })
        .size(kit::section_size(ui)),
    );
    if ui.available_width() >= 450. {
        ui.columns(2, |cols| {
            preset(&mut cols[0], e);
            field(
                &mut cols[1],
                "Display name",
                &mut e.draft.name,
                "Name in Ask AI",
            );
        });
    } else {
        preset(ui, e);
        field(ui, "Display name", &mut e.draft.name, "Name in Ask AI");
    }
    if e.draft.protocol == Protocol::Bedrock {
        field(ui, "AWS profile", &mut e.draft.profile, "default");
        field(ui, "AWS region", &mut e.draft.region, "us-east-1");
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
fn model_id(ui: &mut Ui, model: &mut String, choices: &[String]) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Model ID");
        if !choices.is_empty() {
            egui::ComboBox::from_id_salt("discovered")
                .selected_text("Available models")
                .show_ui(ui, |ui| {
                    for id in choices {
                        ui.selectable_value(model, id.clone(), id);
                    }
                });
        }
    });
    ui.add(
        egui::TextEdit::singleline(model)
            .desired_width(f32::INFINITY)
            .hint_text("Enter the model ID from your provider"),
    );
}

fn options(ui: &mut Ui, e: &mut Editor) {
    ui.collapsing("Advanced settings", |ui| {
        if e.draft.protocol != Protocol::Bedrock {
            ui.label("API format");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(
                    &mut e.draft.protocol,
                    Protocol::Compatible,
                    "Chat Completions",
                );
                ui.radio_value(
                    &mut e.draft.protocol,
                    Protocol::Messages,
                    "Anthropic Messages",
                );
            });
        }
        ui.checkbox(&mut e.draft.stream, "Stream the answer");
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

fn model_guidance(ui: &mut Ui) {
    ui.separator();
    ui.label(icon_label(
        ui,
        "shield-check",
        "Before you send",
        ui.visuals().text_color(),
    ));
    ui.label("Preview your question and attached code before sharing them with a model. Local servers can forward requests. Hosted providers may charge for usage.");
    ui.label(icon_label(
        ui,
        "warning",
        "AI can make mistakes. Verify answers before using them.",
        ui.visuals().text_color(),
    ));
}

impl Settings {
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(ui: &mut Ui, registry: &mut Registry, settings: &mut Self) {
        if !settings.preview {
            for i in [0, 2, 5] {
                let Preset(name, root, model, _) = PRESETS[i];
                registry.insert(
                    Target {
                        name: name.into(),
                        root: root.into(),
                        model: model.into(),
                        protocol: if name == "Anthropic" {
                            Protocol::Messages
                        } else {
                            Protocol::Compatible
                        },
                        ..Target::default()
                    },
                    None,
                );
            }
            settings.preview = true;
        }
        settings.subscriptions.use_fixtures();
        settings.poll(registry);
        settings.show(ui, registry);
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn empty_preview() -> Self {
        Self {
            preview: true,
            ..Self::default()
        }
    }
    fn edit(&mut self, ui: &mut Ui) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let busy = self.job.is_some() || self.discovery.is_some() || self.sign_in.is_some();
        let mut connect = false;
        let mut test = false;
        let mut save = false;
        let mut cancel = false;
        ui.scope(|ui| {
            if busy {
                ui.visuals_mut().disabled_alpha = 1.;
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 6.;
            if ui.visuals().dark_mode {
                ui.visuals_mut().text_edit_bg_color = Some(ui.visuals().widgets.inactive.bg_fill);
            }
            let old = editor.draft.root.clone();
            form(ui, editor);
            if old != editor.draft.root {
                if !self.notice.contains("OpenRouter") {
                    self.notice.clear();
                }
                if editor.authorized {
                    self.notice = "Unsaved key discarded. Revoke it at OpenRouter.".into();
                    editor.authorized = false;
                    editor.key.clear();
                }
                self.choices.clear();
            }
            if editor.draft.protocol != Protocol::Bedrock {
                ui.horizontal_wrapped(|ui| {
                    if editor.draft.root == openrouter::ROOT
                        && editor.draft.protocol == Protocol::Compatible
                        && !editor.authorized
                        && !self.preview
                    {
                        connect = kit::menu_button(ui, "arrow-square-out", "Connect with OpenRouter")
                            .on_hover_text(
                                "Authorize a new API key. Usage is billed to your OpenRouter credits.",
                            )
                            .clicked();
                    }
                    test = kit::menu_button(ui, "plugs", "Test connection and list models")
                        .on_hover_text(
                            "Send only credentials to GET /models. Inference permissions may differ.",
                        )
                        .clicked();
                });
            }
            ui.separator();
            model_id(ui, &mut editor.draft.model, &self.choices);
            options(ui, editor);
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                save = primary(ui, "check", "Save model", Readiness::Ready);
                cancel = ui.button("Cancel").clicked();
                if self.job.is_some() {
                    ui.label("Saving…");
                }
            });
        });
        if self.sign_in.is_some() {
            ui.label("Finish signing in with OpenRouter in your browser.");
            if ui.button("Cancel sign-in").clicked() {
                self.sign_in = None;
            }
        } else if self.discovery.is_some() {
            if ui.button("Cancel model lookup").clicked() {
                self.discovery = None;
            }
        } else if connect {
            self.notice.clear();
            match Worker::start("openrouter-login", ui.ctx().clone(), openrouter::connect) {
                Ok(job) => self.sign_in = Some(job),
                Err(_) => self.notice = "Could not start browser sign-in.".into(),
            }
        } else if save {
            if !self.durable {
                editor.temporary = true;
            }
            self.save(ui.ctx());
        } else if test {
            self.discover(ui.ctx());
        } else if cancel {
            self.notice.clear();
            self.abandon();
        }
    }
    fn list(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        let mut action = None;
        let narrow = ui.available_width() < 280.;
        ui.horizontal_wrapped(|ui| {
            ui.strong(
                RichText::new(if narrow {
                    "Default model"
                } else {
                    "Default for new chats"
                })
                .size(kit::section_size(ui)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = icon_label(ui, "plus", "Add model", ui.visuals().extreme_bg_color);
                let add = ui.add(egui::Button::new(label).fill(accent(ui)));
                egui::Popup::menu(&add).show(|ui| {
                    if let Some(draft) = providers(ui, None) {
                        self.editor = Some(Editor {
                            draft,
                            ..Editor::default()
                        });
                        self.notice.clear();
                    }
                });
            });
        });
        if r.items.is_empty() {
            ui.label("Add a local or hosted model to start using Ask AI.");
        }
        ui.spacing_mut().item_spacing.y = 7.;
        let mut dirty = false;
        for model in &r.items {
            if let Some(event) = model_row(ui, model, r.default, r.items.first().map(|m| m.id)) {
                action = Some(event);
            }
        }
        if let Some(action) = action {
            match action {
                Action::Select(id) => {
                    r.default = id;
                    dirty = true;
                }
                Action::Edit(id) | Action::Duplicate(id) => {
                    if let Some(m) = r.items.iter().find(|m| m.id == id) {
                        self.editor = Some(Editor {
                            draft: m.clone(),
                            original: matches!(action, Action::Edit(_)).then_some(id),
                            ..Editor::default()
                        });
                        self.notice.clear();
                    }
                }
                Action::Up(id) => {
                    if let Some(i) = r.items.iter().position(|m| m.id == id)
                        && i > 0
                    {
                        r.items.swap(i - 1, i);
                        dirty = true;
                    }
                }
                Action::Toggle(id) | Action::Remove(id) => {
                    if matches!(action, Action::Remove(_)) {
                        r.items.retain(|m| m.id != id);
                        self.prune(r);
                        self.notice = "Removed locally. Revoke unused keys at the provider.".into();
                    } else if let Some(m) = r.items.iter_mut().find(|m| m.id == id) {
                        m.disabled = !m.disabled;
                    }
                    if r.default == id {
                        r.default = 0;
                    }
                    dirty = true;
                }
            }
        }
        dirty
    }
    fn show(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        let mut dirty = false;
        ui.push_id(self.editor.is_some(), |ui| {
            kit::internal_page(ui, crate::shell::InternalPage::Ai, |ui| {
                if !self.durable && !self.preview {
                    ui.label("History unavailable. Changes and credentials are session only.");
                }
                if self.editor.is_some() {
                    self.edit(ui);
                } else {
                    self.choices.clear();
                    dirty = self.list(ui, r);
                    self.subscriptions.show(ui);
                }
                if !self.notice.is_empty() {
                    ui.label(&self.notice);
                }
                if !self.preview
                    && (self.notice.contains("OpenRouter")
                        || self.editor.as_ref().is_some_and(|e| e.authorized))
                {
                    ui.hyperlink_to(
                        "Manage or revoke OpenRouter keys ↗",
                        "https://openrouter.ai/settings/keys",
                    );
                }
                model_guidance(ui);
            });
        });
        dirty
    }
}
fn model_details(m: &Target) -> (&'static str, &str, String) {
    let icon = if m.root.starts_with("http://") {
        "desktop"
    } else {
        "cloud"
    };
    let status = if m.disabled {
        "Disabled · "
    } else if !m.available() {
        "Unavailable · "
    } else {
        ""
    };
    let endpoint = if m.protocol == Protocol::Bedrock {
        format!("{} · {}", m.profile, m.region)
    } else {
        m.root.clone()
    };
    (
        icon,
        m.name.as_str(),
        format!("{status}{}  ·  {endpoint}", m.model),
    )
}

fn model_row(ui: &mut Ui, model: &Target, default: usize, first: Option<usize>) -> Option<Action> {
    let mut action = None;
    ui.separator();
    let id = model.id;
    let selected = default == id;
    let (icon, name, detail) = model_details(model);
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 134.).max(64.);
            ui.allocate_ui(egui::vec2(width, 32.), |ui| {
                let color = if selected {
                    accent(ui)
                } else {
                    ui.visuals().strong_text_color()
                };
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                let enabled = model.available();
                let response = ui
                    .add_enabled(
                        enabled,
                        egui::RadioButton::new(selected, icon_label(ui, icon, name, color)),
                    )
                    .on_hover_text(name);
                if response.clicked() && !selected {
                    action = Some(Action::Select(id));
                }
            });
            let m = model;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(
                    icon_label(ui, "dots-three", "", ui.visuals().text_color()),
                    |ui| {
                        if kit::menu_item(ui, "copy", "Duplicate") {
                            action = Some(Action::Duplicate(id));
                        }
                        if first != Some(id) && kit::menu_item(ui, "arrow-up", "Move up") {
                            action = Some(Action::Up(id));
                        }
                        if kit::menu_item(
                            ui,
                            "power",
                            if m.disabled { "Enable" } else { "Disable" },
                        ) {
                            action = Some(Action::Toggle(id));
                        }
                        ui.separator();
                        if kit::menu_item(ui, "trash", "Remove") {
                            action = Some(Action::Remove(id));
                        }
                    },
                )
                .response
                .on_hover_text("More model actions");
                if kit::menu_button(ui, "pencil-simple", "Edit").clicked() {
                    action = Some(Action::Edit(id));
                }
            });
        });
        ui.spacing_mut().interact_size.y = 18.;
        ui.horizontal(|ui| {
            ui.add_space(20.);
            ui.add(egui::Label::new(&detail).truncate())
                .on_hover_text(&detail);
        });
    });
    action
}
enum Action {
    Select(usize),
    Edit(usize),
    Duplicate(usize),
    Up(usize),
    Toggle(usize),
    Remove(usize),
}
pub(in crate::ui) fn page(ui: &mut Ui) {
    super::with(&ui.ctx().clone(), |s| {
        s.settings.durable = s.store.is_some();
        if s.store.as_ref().is_some_and(super::history::Store::failed) {
            ui.label("History write failed. Changes have not been saved.");
        }
        s.dirty |= s.settings.show(ui, &mut s.book.models);
    });
}

#[cfg(test)]
mod tests {
    use super::{Registry, Target};
    #[test]
    fn pending_save_and_lookup_keep_the_editor_in_place() {
        use super::{Editor, Settings, Worker};
        use std::sync::{Arc, atomic::AtomicBool, mpsc};
        for width in [360., 780.] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut settings = Settings {
                durable: true,
                editor: Some(Editor::default()),
                ..Settings::default()
            };
            let mut registry = Registry::default();
            let mut render = |s: &mut Settings| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 900.),
                    )),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    s.show(ui, &mut registry);
                });
                output.textures_delta.clear();
                output
                    .shapes
                    .into_iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(t) = shape.shape
                            && matches!(
                                t.galley.text(),
                                "Display name" | "API root" | "Model ID" | "Cancel"
                            )
                        {
                            Some((t.galley.text().to_owned(), t.pos))
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
            };
            render(&mut settings);
            let idle = render(&mut settings);
            assert_eq!(idle.len(), 4);
            let (_save, rx) = mpsc::channel();
            settings.job = Some(Worker::fixture(Arc::new(AtomicBool::new(false)), rx));
            assert_eq!(render(&mut settings), idle);
            settings.job = None;
            let (_lookup, rx) = mpsc::channel();
            settings.discovery = Some(Worker::fixture(Arc::new(AtomicBool::new(false)), rx));
            assert_eq!(render(&mut settings), idle);
            settings.discovery = None;
            settings.choices.push("example".into());
            assert_eq!(render(&mut settings), idle);
        }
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
        use reviewable_ai::{Backend, provider::direct};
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
        let result = direct(target, None).answer("only this", &AtomicBool::new(false), |_| {});
        assert_eq!(result.unwrap(), "ok");
        server.join().unwrap();
    }
}
