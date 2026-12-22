//! Saved model IDs never depend on picker order. A credential belongs to one API root.
use super::{Context, MODELS, Worker};
use egui::Ui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Protocol {
    #[default]
    Compatible,
    Messages,
    Bedrock,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Target {
    #[serde(default)]
    pub(super) region: String,
    #[serde(default)]
    pub(super) profile: String,
    pub(super) id: usize,
    pub(super) name: String,
    pub(super) root: String,
    pub(super) model: String,
    pub(super) protocol: Protocol,
    pub(super) credential: Option<String>,
    pub(super) disabled: bool,
    #[serde(default)]
    pub(super) stream: bool,
    pub(super) limit: Option<u32>,
    pub(super) temperature: Option<f32>,
}

impl Target {
    pub(super) fn available(&self) -> bool {
        !self.disabled && (self.protocol != Protocol::Bedrock || cfg!(feature = "bedrock"))
    }
    pub(super) fn description(&self) -> String {
        let mut label = format!("{} · {} · {}", self.name, self.model, self.root);
        if self.protocol == Protocol::Bedrock {
            label.push_str(" · ");
            label.push_str(&self.profile);
        }
        label
    }

    pub(super) fn key(&self, session: Option<String>) -> Result<Option<String>> {
        if session.is_some() {
            return Ok(session);
        }
        self.credential
            .as_ref()
            .map(|id| {
                self.entry(id)?
                    .get_password()
                    .map_err(|_| "Unlock your keyring or re-enter the session key.")
            })
            .transpose()
    }
    pub(super) fn validate(&mut self) -> Result<()> {
        self.root = self.root.trim().trim_end_matches('/').to_owned();
        self.name = self.name.trim().to_owned();
        self.model = self.model.trim().to_owned();
        if self.name.is_empty()
            || self.model.is_empty()
            || self.name.len() > 100
            || self.model.len() > 512
            || self
                .name
                .chars()
                .chain(self.model.chars())
                .any(char::is_control)
        {
            return Err("Enter a display name and provider model ID.");
        }
        if self.protocol == Protocol::Bedrock {
            if self.credential.is_some()
                || self.region.len() > 40
                || self.region.contains("-iso")
                || ![
                    "af-", "ap-", "ca-", "cn-", "eu-", "il-", "me-", "mx-", "sa-", "us-",
                ]
                .iter()
                .any(|prefix| self.region.starts_with(prefix))
                || self.region.split('-').count() < 3
                || !self
                    .region
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !self.region.ends_with(|c: char| c.is_ascii_digit())
                || self.profile.is_empty()
                || self.profile.len() > 128
                || !self
                    .profile
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return Err(
                    "Check AWS profile and region. API keys are not supported for Bedrock.",
                );
            }
            let domain = if self.region.starts_with("cn-") {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            self.root = format!("https://bedrock-runtime.{}.{domain}", self.region);
            return Ok(());
        }
        let url = url::Url::parse(&self.root).map_err(|_| "Invalid API root.")?;
        let local = matches!(url.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback());
        if !(url.scheme() == "https" || local && url.scheme() == "http")
            || url.host().is_none()
            || self.root.contains(['@', '?', '#', '\\'])
            || self.root.chars().any(char::is_whitespace)
            || self.root.len() > 2048
        {
            return Err(
                "Use HTTPS or literal HTTP loopback, without credentials, query or fragment.",
            );
        }
        self.root = url.as_str().trim_end_matches('/').into();
        Ok(())
    }

    pub(super) fn entry(&self, id: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(
            "com.launchplatform.reviewable.ai",
            &format!("{id}:{}", self.root),
        )
        .map_err(|_| "Keyring unavailable. Try session only.")
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(in crate::ui) struct Registry {
    pub(super) items: Vec<Target>,
    pub(super) default: usize,
    next: usize,
}
impl Registry {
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
                || m.limit.is_some_and(|n| !(1..=65536).contains(&n))
                || m.temperature.is_some_and(|t| !(0.0..=1.0).contains(&t))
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
    #[cfg(feature = "bedrock")]
    Preset("Bedrock", "", "", None),
    Preset("Custom", "", "", None),
];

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
        self.sign_in = None;
        self.discovery = None;
        if self.job.is_none() {
            self.abandon();
        }
    }
    pub(super) fn poll(&mut self, registry: &mut Registry) -> bool {
        if let Some(result) = Worker::poll(&mut self.sign_in)
            && let Some(editor) = &mut self.editor
            && editor.draft.root == super::openrouter::ROOT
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
                    if editor.temporary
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
            return;
        }
        let mut target = editor.draft.clone();
        target.name = "Discovery".into();
        target.model = "Discovery".into();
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
            target.validate()?;
            let key = target.key(session)?;
            super::provider::run(cancel, super::provider::list(&target, key.as_deref()))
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
            if !key.is_empty()
                && !session
                && let Some(id) = &model.credential
            {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled");
                }
                model
                    .entry(id)?
                    .set_password(&key)
                    .map_err(|_| "Cannot store key. Choose session only or unlock your keyring.")?;
            }
            Ok(model)
        }) {
            Ok(job) => self.job = Some(job),
            Err(_) => self.notice = "Could not start model worker.".into(),
        }
    }
}

fn http_fields(ui: &mut Ui, e: &mut Editor) {
    ui.label("API root");
    if ui.text_edit_singleline(&mut e.draft.root).changed() {
        e.draft.credential = None;
        e.key.clear();
    }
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
    ui.horizontal_wrapped(|ui| {
        ui.label(if e.draft.credential.is_some() {
            "Replace saved API key"
        } else {
            "API key (optional)"
        });
        if let Some(link) = PRESETS
            .iter()
            .find(|p| p.1 == e.draft.root)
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
fn form(ui: &mut Ui, e: &mut Editor) -> bool {
    ui.heading(if e.original.is_some() {
        "Edit model"
    } else {
        "Add model"
    });
    ui.horizontal_wrapped(|ui| {
        for Preset(name, root, model, _) in PRESETS {
            if ui.button(*name).clicked() {
                e.draft = Target {
                    name: (*name).into(),
                    root: (*root).into(),
                    profile: "default".into(),
                    region: "us-east-1".into(),
                    protocol: if *name == "Bedrock" {
                        Protocol::Bedrock
                    } else if *name == "Anthropic" {
                        Protocol::Messages
                    } else {
                        Protocol::Compatible
                    },
                    model: (*model).into(),
                    ..Target::default()
                };
                e.key.clear();
            }
        }
    });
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
        if !cfg!(feature = "bedrock") {
            ui.label("Requires a build with the bedrock feature.");
        }
    } else {
        http_fields(ui, e);
    }
    ui.checkbox(&mut e.draft.stream, "Stream the answer");
    ui.label("Provider model ID");
    ui.text_edit_singleline(&mut e.draft.model);
    ui.collapsing("Generation options", |ui| {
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
    ui.button("Save model").clicked()
}

impl Settings {
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn example(ui: &mut Ui, registry: &mut Registry, settings: &mut Self) {
        if !settings.preview {
            registry.insert(
                Target {
                    name: "Local".into(),
                    model: "example".into(),
                    root: "http://127.0.0.1:11434/v1".into(),
                    ..Target::default()
                },
                None,
            );
            settings.preview = true;
        }
        settings.show(ui, registry);
    }
    fn edit(&mut self, ui: &mut Ui) {
        if let Some(editor) = &mut self.editor {
            ui.set_max_width(ui.available_width().min(580.));
            ui.spacing_mut().text_edit_width = ui.available_width().min(480.);
            let old = editor.draft.root.clone();
            let save = form(ui, editor);
            if old != editor.draft.root {
                if editor.authorized {
                    self.notice = "Unsaved key discarded. Revoke it at OpenRouter.".into();
                    editor.authorized = false;
                    editor.key.clear();
                }
                self.choices.clear();
            }
            if !self.choices.is_empty() {
                egui::ComboBox::from_id_salt("discovered")
                    .selected_text("Available models")
                    .show_ui(ui, |ui| {
                        for id in &self.choices {
                            ui.selectable_value(&mut editor.draft.model, id.clone(), id);
                        }
                    });
            }
            let can_connect = editor.draft.root == super::openrouter::ROOT
                && editor.draft.protocol == Protocol::Compatible
                && !editor.authorized
                && !self.preview;
            if can_connect
                && ui
                    .button("Connect with OpenRouter ↗")
                    .on_hover_text(
                        "Authorize a new API key. Usage is billed to your OpenRouter credits.",
                    )
                    .clicked()
            {
                self.notice.clear();
                match Worker::start("openrouter-login", ui.ctx().clone(), |cancel| {
                    super::provider::run(cancel, super::openrouter::connect())
                }) {
                    Ok(job) => self.sign_in = Some(job),
                    Err(_) => self.notice = "Could not start browser sign-in.".into(),
                }
            } else if save {
                if !self.durable {
                    editor.temporary = true;
                }
                self.save(ui.ctx());
            } else if editor.draft.protocol != Protocol::Bedrock
                && ui
                    .button("Test connection and list models")
                    .on_hover_text(
                        "Send only credentials to GET /models. Inference permissions may differ.",
                    )
                    .clicked()
            {
                self.discover(ui.ctx());
            } else if ui.button("Cancel").clicked() {
                self.abandon();
            }
        }
    }
    fn show(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        let mut dirty = false;
        crate::ui::kit::internal_page(ui, crate::shell::InternalPage::Ai, |ui| {
            ui.label("Send shares your question and attached code with the selected model. Use Preview to inspect a request first. A loopback server can forward requests to other providers. Hosted APIs may charge for usage.");
            ui.add_space(12.);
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
            if self.job.is_some() {
                ui.label("Saving…");
                return;
            }
            if !self.durable && !self.preview {
                ui.label("History unavailable. Changes and credentials are session only.");
            }
            if self.sign_in.is_some() {
                ui.label("Finish signing in with OpenRouter in your browser.");
                if ui.button("Cancel sign-in").clicked() {
                    self.sign_in = None;
                }
                return;
            }
            if self.discovery.is_some() {
                if ui.button("Cancel model lookup").clicked() {
                    self.discovery = None;
                }
                return;
            }
            if self.editor.is_some() {
                self.edit(ui);
                return;
            }
            self.choices.clear();
            if ui.button("Add model").clicked() {
                self.editor = Some(Editor::default());
                self.notice.clear();
            }
            dirty |= ui
                .radio_value(&mut r.default, 0, "Default to offline simulation")
                .changed();
            for i in 0..r.items.len() {
                let m = r.items[i].clone();
                ui.separator();
                ui.strong(&m.name);
                ui.label(m.description());
                ui.horizontal_wrapped(|ui| {
                    if m.available() {
                        dirty |= ui.radio_value(&mut r.default, m.id, "Default").changed();
                    }
                    if ui.button("Edit").clicked() {
                        self.editor = Some(Editor {
                            draft: m.clone(),
                            original: Some(m.id),
                            ..Editor::default()
                        });
                    }
                    if ui.button("Duplicate").clicked() {
                        self.editor = Some(Editor {
                            draft: m.clone(),
                            ..Editor::default()
                        });
                    }
                    if i > 0 && ui.button("Move up").clicked() {
                        r.items.swap(i - 1, i);
                        dirty = true;
                    }
                    if ui
                        .button(if m.disabled { "Enable" } else { "Disable" })
                        .clicked()
                    {
                        r.items[i].disabled = !m.disabled;
                        if r.default == m.id {
                            r.default = 0;
                        }
                        dirty = true;
                    }
                    if ui.button("Remove").clicked() {
                        r.items.remove(i);
                        if r.default == m.id {
                            r.default = 0;
                        }
                        self.prune(r);
                        self.notice = "Removed locally. Revoke unused keys at the provider.".into();
                        dirty = true;
                    }
                });
                if dirty {
                    break;
                }
            }
        });
        dirty
    }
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
}
