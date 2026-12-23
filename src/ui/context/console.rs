//! Bounded window-local diagnostics. Never serialize a trace or capture headers.
use super::{
    Status,
    models::{Registry, Target},
};
use egui::Ui;
use reviewable_ai::provider;
use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const KEEP: usize = 16;
#[derive(Default)]
pub(in crate::ui) struct Console {
    traces: Vec<Trace>,
    composing: bool,
    reveal_raw: bool,
    model: usize,
    system: String,
    prompt: String,
    serial: u64,
}

struct Trace {
    id: u64,
    serial: u64,
    model: String,
    protocol: provider::Protocol,
    stream: bool,
    start: Instant,
    first: Option<Duration>,
    duration: Option<Duration>,
    status: Status,
    system: String,
    prompt: String,
    body: Arc<OnceLock<String>>,
    answer: String,
    error: String,
}
impl Console {
    pub(super) fn begin(
        &mut self,
        id: u64,
        target: &Target,
        system: &str,
        prompt: &str,
    ) -> Arc<OnceLock<String>> {
        if self.traces.len() >= KEEP
            && let Some(index) = self.traces.iter().position(|t| t.status != Status::Pending)
        {
            self.traces.remove(index);
        }
        self.reveal_raw |= id == RAW;
        self.serial += 1;
        let body = Arc::new(OnceLock::new());
        self.traces.push(Trace {
            id,
            serial: self.serial,
            // Roots are validated by the registry. Keep the origin, never a gateway path.
            model: format!(
                "{} · {} · {}",
                target.name,
                target.model,
                target.root.split('/').take(3).collect::<Vec<_>>().join("/")
            ),
            protocol: target.protocol,
            stream: target.stream,
            start: Instant::now(),
            first: None,
            duration: None,
            status: Status::Pending,
            system: system.into(),
            prompt: prompt.into(),
            body: Arc::clone(&body),
            answer: String::new(),
            error: String::new(),
        });
        body
    }

    pub(super) fn chunk(&mut self, id: u64, delta: &str) {
        if !delta.is_empty()
            && let Some(t) = self.pending(id)
        {
            t.first.get_or_insert_with(|| t.start.elapsed());
            t.answer.push_str(delta);
        }
    }
    fn pending(&mut self, id: u64) -> Option<&mut Trace> {
        self.traces
            .iter_mut()
            .find(|t| t.id == id && t.status == Status::Pending)
    }
    pub(super) fn record_reply(&mut self, id: u64, text: String) {
        if let Some(trace) = self.pending(id) {
            trace.answer = text;
        }
    }
    pub(super) fn finish(&mut self, id: u64, status: Status, result: &str) {
        if let Some(t) = self.pending(id) {
            t.status = status;
            t.duration = Some(t.start.elapsed());
            match status {
                Status::Complete => result.clone_into(&mut t.answer),
                Status::Failed => result.clone_into(&mut t.error),
                _ => {}
            }
        }
    }
}

// History allocates message IDs from FIRST. A single raw slot has no Book entry.
const RAW: u64 = 0;
enum Action {
    Send,
    Cancel(u64),
}
impl Console {
    fn composer(
        &mut self,
        ui: &mut Ui,
        models: &Registry,
        live: &super::live::Live,
    ) -> Option<Action> {
        let mut action = None;
        super::surface::model_picker(ui, &mut self.model, models);
        let target = models.find(self.model);
        if let Some(t) = target {
            ui.label(t.description());
        } else {
            ui.weak("Choose a configured provider to send a live request.");
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("System");
            if ui.button("Load review prompt").clicked() {
                provider::SYSTEM.clone_into(&mut self.system);
            }
        });
        editor(ui, &mut self.system, "Optional system message");
        ui.strong("User");
        editor(ui, &mut self.prompt, "Enter a raw message");
        ui.weak("Only these messages are sent. Provider charges and retention may apply.");
        let size = self.system.len() + self.prompt.len();
        let enabled = target.is_some()
            && !live.busy()
            && self.pending(RAW).is_none()
            && !self.prompt.trim().is_empty()
            && size <= super::live::MAX;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(enabled, egui::Button::new("Send raw request"))
                .clicked()
            {
                action = Some(Action::Send);
            }
            ui.label(format!("{size} / 65536 bytes"));
            if ui.button("Reset draft").clicked() {
                self.system.clear();
                self.prompt.clear();
            }
        });
        action
    }
    fn show(&mut self, ui: &mut Ui, models: &Registry, live: &super::live::Live) -> Option<Action> {
        if ui.available_width() >= 800.0 {
            return ui.columns(2, |cols| {
                let compose = scroll("compose")
                    .show(&mut cols[0], |ui| {
                        ui.strong("Raw request");
                        self.composer(ui, models, live)
                    })
                    .inner;
                let inspect = self.request_list(&mut cols[1]);
                compose.or(inspect)
            });
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.composing, false, "Requests");
            ui.selectable_value(&mut self.composing, true, "Raw request");
        });
        if self.composing {
            let action = scroll("compose")
                .show(ui, |ui| self.composer(ui, models, live))
                .inner;
            if action.is_some() {
                self.composing = false;
            }
            action
        } else {
            self.request_list(ui)
        }
    }
    fn request_list(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut list = scroll("requests");
        if std::mem::take(&mut self.reveal_raw) {
            list = list.vertical_scroll_offset(0.);
        }
        list.show(ui, |ui| self.requests(ui)).inner
    }

    fn requests(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        ui.weak("Last 16 direct requests in this window. May contain private code. Traces stay in memory.");
        ui.horizontal_wrapped(|ui| {
            let count = |status| self.traces.iter().filter(|t| t.status == status).count();
            ui.strong(format!("Requests · {}", self.traces.len()));
            ui.label(format!(
                "{} completed · {} failed · {} cancelled",
                count(Status::Complete),
                count(Status::Failed),
                count(Status::Cancelled)
            ));
            if ui.button("Clear finished").clicked() {
                self.traces.retain(|t| t.status == Status::Pending);
            }
        });
        ui.separator();
        if self.traces.is_empty() {
            ui.weak("Send a question from Ask AI or send a raw request.");
        }
        for t in self.traces.iter().rev() {
            ui.push_id(t.serial, |ui| {
                let source = if t.id == RAW { "Raw" } else { "Ask AI" };
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("#{} · {source}", t.serial));
                    ui.label(&t.model);
                    ui.label(format!("{:?}", t.status));
                    if t.status == Status::Pending && ui.button("Cancel").clicked() {
                        action = Some(Action::Cancel(t.id));
                    }
                });
                ui.weak(format!(
                    "{:?} · {} bytes in · {} bytes out",
                    t.protocol,
                    t.prompt.len() + t.system.len(),
                    t.answer.len()
                ));
                ui.collapsing("Dialogue", |ui| {
                    section(ui, "System", &t.system);
                    section(ui, "User", &t.prompt);
                    section(ui, "Assistant", &t.answer);
                });
                if let Some(body) = t.body.get() {
                    ui.collapsing("Request JSON", |ui| {
                        if t.protocol == provider::Protocol::Bedrock {
                            ui.weak("Converse input before SDK serialization");
                        }
                        section(ui, "Body", body);
                    });
                }
                ui.collapsing("Event log", |ui| {
                    ui.monospace(if t.stream {
                        "0 ms  Started streaming request"
                    } else {
                        "0 ms  Started request"
                    });
                    if let Some(first) = t.first {
                        ui.monospace(format!("{} ms  First text observed", first.as_millis()));
                    }
                    if let Some(d) = t.duration {
                        ui.monospace(format!("{} ms  {:?}", d.as_millis(), t.status));
                    }
                    if !t.error.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &t.error);
                    }
                });
                ui.separator();
            });
        }
        action
    }
}
fn editor(ui: &mut Ui, text: &mut String, hint: &str) {
    egui::ScrollArea::vertical()
        .id_salt(hint)
        .max_height(90.)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2)
                    .char_limit(super::live::MAX)
                    .hint_text(hint),
            );
        });
}
fn section(ui: &mut Ui, label: &str, text: &str) {
    ui.horizontal(|ui| {
        ui.strong(label);
        if !text.is_empty() && ui.small_button("Copy").clicked() {
            ui.ctx().copy_text(text.to_owned());
        }
    });
    let end = text.floor_char_boundary(4096.min(text.len()));
    ui.add(egui::Label::new(egui::RichText::new(&text[..end]).monospace()).wrap());
    if end < text.len() {
        ui.weak("Preview truncated. Copy for full text.");
    }
}

fn scroll(id: &str) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
}

fn panel(ui: &mut Ui, open: &mut bool, contents: impl FnOnce(&mut Ui)) {
    let limit = (ui.available_height() * 0.75).max(100.);
    let mut close = false;
    egui::Panel::bottom("agent-console")
        .resizable(true)
        .drag_to_open(false)
        .default_size(360.)
        .size_range(160_f32.min(limit)..=limit)
        .show_collapsible(ui, open, |ui| {
            egui::Sides::new().shrink_left().show(
                ui,
                |ui| {
                    crate::ui::kit::icon(ui, "terminal", 16.);
                    ui.strong("Agent console");
                },
                |ui| {
                    close = ui.small_button("Close").clicked();
                },
            );
            ui.separator();
            contents(ui);
        });
    if close {
        *open = false;
    }
}

pub(in crate::ui) fn drawer(ui: &mut Ui, open: &mut bool) {
    panel(ui, open, |ui| {
        super::with(&ui.ctx().clone(), |s| {
            match s.console.show(ui, &s.book.models, &s.live) {
                Some(Action::Send) => {
                    if let Some(target) = s.book.models.find(s.console.model).cloned() {
                        s.launch(
                            ui.ctx(),
                            RAW,
                            target,
                            s.console.system.clone(),
                            s.console.prompt.clone(),
                            |_, _| super::live::Response::Raw,
                        );
                    }
                }
                Some(Action::Cancel(id)) => s.cancel(id),
                None => {}
            }
        });
    });
}

#[cfg(feature = "storybook")]
impl Console {
    pub(in crate::ui) fn example(&mut self, ui: &mut Ui, open: &mut bool) {
        let mut models = Registry::default();
        models.insert(
            Target {
                name: "Local".into(),
                model: "example".into(),
                root: "http://127.0.0.1:11434/v1".into(),
                ..Target::default()
            },
            None,
        );
        if self.serial == 0 {
            let target = &models.items[0];
            self.model = target.id;
            let prompt = "Why is this check needed?";
            let body = self.begin(super::FIRST, target, provider::SYSTEM, prompt);
            let _ = body.set(provider::payload(target, provider::SYSTEM, prompt).to_string());
            self.finish(
                super::FIRST,
                Status::Complete,
                "It prevents an empty list from being indexed.",
            );
        }
        panel(ui, open, |ui| {
            self.show(ui, &models, &super::live::Live::default());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sending_raw_reveals_the_newest_request_after_inspecting_older_traces() {
        let ctx = egui::Context::default();
        let mut console = Console::default();
        let target = Target::default();
        for id in 1..10 {
            console.begin(id, &target, "", "question");
            console.finish(id, Status::Complete, "answer");
        }
        let mut scroll_id = None;
        let mut frame = |console: &mut Console, offset: Option<f32>| {
            let mut position = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 280.),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                if let Some(y) = offset {
                    scroll_id = Some(
                        egui::ScrollArea::vertical()
                            .id_salt("requests")
                            .vertical_scroll_offset(y)
                            .show(ui, |ui| ui.set_min_height(1500.))
                            .id,
                    );
                } else {
                    console.show(
                        ui,
                        &Registry::default(),
                        &super::super::live::Live::default(),
                    );
                }
                position = egui::scroll_area::State::load(&ctx, scroll_id.unwrap())
                    .map(|s| s.clamped_offset().y);
            })
            .drop_without_applying_deltas();
            position.unwrap()
        };
        frame(&mut console, Some(450.));
        assert!(frame(&mut console, None) > 300.);
        console.begin(RAW, &target, "", "new question");
        assert!(frame(&mut console, None) < 1.);
        frame(&mut console, Some(450.));
        assert!(frame(&mut console, None) > 300.);
    }
    #[test]
    fn outgoing_raw_body_matches_trace_without_creating_history() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut s = super::super::State::default();
        s.book.models.insert(
            Target {
                name: "Local".into(),
                model: "fixture".into(),
                root: format!("http://{}/v1", listener.local_addr().unwrap()),
                ..Target::default()
            },
            None,
        );
        let target = s.book.models.items[0].clone();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0; 2048];
            loop {
                let n = socket.read(&mut part).unwrap();
                assert_ne!(n, 0);
                request.extend_from_slice(&part[..n]);
                if request.ends_with(b"}") {
                    break;
                }
            }
            let result = r#"{"choices":[{"message":{"role":"assistant","content":"received"}}]}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{result}",
                result.len()
            )
            .unwrap();
            String::from_utf8(request)
                .unwrap()
                .split_once("\r\n\r\n")
                .unwrap()
                .1
                .to_owned()
        });
        s.launch(
            &egui::Context::default(),
            RAW,
            target,
            String::new(),
            "only this".into(),
            |_, _| super::super::live::Response::Raw,
        );
        let start = Instant::now();
        while s.console.pending(RAW).is_some() {
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(5));
            s.poll_live();
        }
        let t = &s.console.traces[0];
        assert!(
            t.model.contains("Local") && t.model.contains("127.0.0.1:") && !t.model.contains("/v1")
        );
        assert_eq!(t.answer, "received");
        assert_eq!(t.body.get().unwrap(), &server.join().unwrap());
        assert!(s.book.sessions.chats.is_empty());
        assert!(
            !serde_json::to_string(&s.book)
                .unwrap()
                .contains("only this")
        );
    }

    #[test]
    fn eviction_and_late_chunks_leave_active_requests_intact() {
        let mut c = Console::default();
        let target = Target::default();
        c.begin(42, &target, "", "active");
        for _ in 0..KEEP {
            c.begin(RAW, &target, "", "attempt");
            c.finish(RAW, Status::Cancelled, "");
            c.chunk(RAW, "late");
        }
        c.chunk(42, "still here");
        assert_eq!(c.traces.len(), KEEP);
        assert_eq!(c.traces[0].answer, "still here");
        assert!(c.traces[1..].iter().all(|t| t.answer.is_empty()));
    }
}
