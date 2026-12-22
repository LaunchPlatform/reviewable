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
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Target {
    pub(super) id: usize,
    pub(super) name: String,
    pub(super) root: String,
    pub(super) model: String,
    pub(super) protocol: Protocol,
    pub(super) credential: Option<String>,
    pub(super) disabled: bool,
    pub(super) limit: Option<u32>,
    pub(super) temperature: Option<f32>,
}

impl Target {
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
        self.items.iter().find(|m| m.id == id && !m.disabled)
    }
    pub(super) fn label(&self, id: usize) -> &str {
        MODELS.get(id).copied().unwrap_or_else(|| {
            self.find(id)
                .map_or("Unavailable · select model", |m| m.name.as_str())
        })
    }
    fn insert(&mut self, mut model: Target, replace: Option<usize>) {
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
    Preset("Custom", "", "", None),
];

#[derive(Default)]
struct Editor {
    draft: Target,
    original: Option<usize>,
    key: String,
    temporary: bool,
}
#[derive(Default)]
pub(in crate::ui) struct Settings {
    preview: bool,
    editor: Option<Editor>,
    pub(super) secrets: HashMap<String, String>,
    job: Option<Worker<Result<Target>>>,
    durable: bool,
    notice: String,
}

impl Settings {
    pub(super) fn poll(&mut self, registry: &mut Registry) -> bool {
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
                self.notice = "Model added. Select it beside Submit.".into();
                true
            }
            Err(reason) => {
                self.notice = reason.into();
                false
            }
        }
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
                    model: (*model).into(),
                    ..Target::default()
                };
                e.key.clear();
            }
        }
    });
    ui.label("Display name");
    ui.text_edit_singleline(&mut e.draft.name);
    ui.label("API root");
    if ui.text_edit_singleline(&mut e.draft.root).changed() {
        e.draft.credential = None;
        e.key.clear();
    }
    ui.label("Provider model ID");
    ui.text_edit_singleline(&mut e.draft.model);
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
        settings.preview = true;
        settings.show(ui, registry);
    }
    fn show(&mut self, ui: &mut Ui, r: &mut Registry) -> bool {
        let mut dirty = false;
        crate::ui::kit::internal_page(ui, crate::shell::InternalPage::Ai, |ui| {
            ui.label("Choose a model beside Submit. A loopback server can forward requests to other providers. Hosted APIs may charge for usage.");
            ui.add_space(12.);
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
            if let Some(editor) = &mut self.editor {
                ui.set_max_width(ui.available_width().min(580.));
                ui.spacing_mut().text_edit_width = ui.available_width().min(480.);
                if form(ui, editor) {
                    if !self.durable {
                        editor.temporary = true;
                    }
                    self.save(ui.ctx());
                } else if ui.button("Cancel").clicked() {
                    self.editor = None;
                }
                return;
            }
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
                ui.label(format!("{} · {}", m.model, m.root));
                ui.horizontal_wrapped(|ui| {
                    if !m.disabled {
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
