//! Load, save, and apply window preferences off the UI thread's file work.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::diagnostics::Action;
use crate::settings::LoadedFace;
use crate::settings::StartupSettings;
use crate::settings::UserSettings;
use crate::settings::code_choices;
use crate::settings::interface_choices;
use crate::settings::write_settings;
use crate::ui::Cmd;
use crate::ui::appearance;
use crate::ui::settings::SettingsEvent;
use crate::ui::settings::SettingsProps;

struct SaveRequest {
    generation: u64,
    settings: UserSettings,
}

struct SaveFailure {
    generation: u64,
    message: String,
}

/// Background save of `user-settings.json`, and the font files found on this machine.
pub(in crate::ui) struct Preferences {
    pub(super) metrics: super::metrics::Recorder,
    settings: UserSettings,
    notice: Option<String>,
    save_generation: u64,
    fonts_ready: bool,
    writer: SettingsWriter,
    probe: FontProbe,
    notify: Arc<std::sync::OnceLock<egui::Context>>,
    pending: Option<(Action, mpsc::Receiver<bool>)>,
    diagnostic_status: Option<&'static str>,
}

impl Preferences {
    pub(super) fn new(notify: Arc<std::sync::OnceLock<egui::Context>>) -> Self {
        let started = if cfg!(test) {
            StartupSettings {
                settings: UserSettings::default(),
                warning: None,
            }
        } else {
            crate::settings::load_startup()
        };
        let mut prefs = Self {
            metrics: super::metrics::Recorder::default(),
            settings: started.settings,
            notice: started.warning,
            save_generation: 0,
            fonts_ready: false,
            writer: if cfg!(test) {
                SettingsWriter::idle()
            } else {
                SettingsWriter::spawn(Arc::clone(&notify))
            },
            pending: None,
            diagnostic_status: None,
            notify: Arc::clone(&notify),
            probe: if cfg!(test) {
                FontProbe::idle()
            } else {
                FontProbe::spawn(notify)
            },
        };
        if std::env::var("REVIEWABLE_UI_METRICS").as_deref() == Ok("1") {
            prefs.apply_event(SettingsEvent::ToggleUiMetrics);
        }
        prefs
    }

    pub(super) fn remember_project(&mut self, root: &std::path::Path) {
        let recent = &mut self.settings.recent_projects;
        if root.to_str().is_none() || recent.first().is_some_and(|p| p == root) {
            return;
        }
        recent.retain(|p| p != root);
        recent.insert(0, root.to_owned());
        recent.truncate(7);
        self.commit();
    }

    pub(super) fn allow_images(&mut self, repo: crate::settings::ImageRepo) {
        if !self.settings.image_repos.contains(&repo) {
            self.settings.image_repos.push(repo);
            self.commit();
        }
    }

    pub(super) fn trust_author(&mut self, author: crate::settings::PrAuthor) {
        if !self.settings.trusted_pr_authors.contains(&author) {
            self.settings.trusted_pr_authors.push(author);
            self.commit();
        }
    }

    pub(super) fn settings(&self) -> &UserSettings {
        &self.settings
    }

    #[cfg(test)]
    pub(super) fn settings_mut(&mut self) -> &mut UserSettings {
        &mut self.settings
    }

    pub(super) fn zen_hud(&self) -> crate::settings::ZenHud {
        self.settings.zen_hud
    }

    pub(super) fn apply_event(&mut self, event: SettingsEvent) {
        match event {
            SettingsEvent::ToggleUiMetrics => {
                const FAILED: &str = "Could not start UI metrics.";
                if self.metrics.toggle().is_err() {
                    self.diagnostic_status = Some(FAILED);
                } else if self.diagnostic_status == Some(FAILED) {
                    self.diagnostic_status = None;
                }
                return;
            }
            SettingsEvent::ToggleDiagnostics => return crate::diagnostics::toggle(),
            SettingsEvent::OpenLogs => return self.manage(Action::Open),
            SettingsEvent::ClearLogs => return self.manage(Action::Clear),
            SettingsEvent::Theme(theme) => self.settings.theme = theme,
            SettingsEvent::InterfaceSize(size) => self.settings.interface_size = size,
            SettingsEvent::AnnotationWidth(width) => self.settings.annotation_width = width,
            SettingsEvent::SymbolHoverDelay(ms) => self.settings.symbol_hover_delay_ms = ms,
            SettingsEvent::DeletedLinesPopupHeight(lines) => {
                self.settings.deleted_lines_popup_height = lines;
            }
            SettingsEvent::CodeSize(size) => self.settings.code_size = size,
            SettingsEvent::InterfaceFont(id) => self.settings.interface_font = id,
            SettingsEvent::CodeFont(id) => self.settings.code_font = id,
            SettingsEvent::CustomPrWidth(value) => self.settings.custom_pr_width = value,
            SettingsEvent::PrPageWidth(value) => self.settings.pr_page_width = value,
            SettingsEvent::AllowOutsideDiffFileComments(value) => {
                self.settings.allow_outside_diff_file_comments = value;
            }
            SettingsEvent::GithubReviewAttribution(value) => {
                self.settings.github_review_attribution = value;
            }
            SettingsEvent::MarkdownViews(views) => self.settings.markdown_views = views,
            SettingsEvent::ZenHud(hud) => self.settings.zen_hud = hud,
            SettingsEvent::DeleteLocalBranch(value) => self.settings.delete_local_branch = value,
            SettingsEvent::DeleteBranchAfterMerge(value) => {
                self.settings.delete_branch_after_merge = value;
            }
            SettingsEvent::TrustResource(origin) => {
                if !self.settings.markdown_resources.contains(&origin) {
                    self.settings.markdown_resources.push(origin);
                }
            }
            SettingsEvent::RevokeResource(origin) => {
                self.settings.markdown_resources.retain(|s| s != &origin);
            }
            SettingsEvent::RevokeImages(index) => {
                self.settings.image_repos.remove(index);
            }
            SettingsEvent::RevokeAuthor(index) => {
                self.settings.trusted_pr_authors.remove(index);
            }
            SettingsEvent::RestoreDefaults => self.settings = UserSettings::default(),
        }
        self.commit();
    }

    fn manage(&mut self, action: Action) {
        if self.pending.is_some() {
            return;
        }
        self.pending = action
            .submit(self.notify.get().cloned())
            .map(|rx| (action, rx));
        if self.pending.is_some() {
            self.diagnostic_status = Some(match action {
                Action::Clear => "Clearing logs…",
                Action::Open => "Opening logs folder…",
            });
        } else {
            self.diagnostic_status = Some(action.failure());
        }
    }

    fn poll_diagnostics(&mut self, ctx: &egui::Context) {
        let Some((action, rx)) = &self.pending else {
            return;
        };
        self.diagnostic_status = Some(match rx.try_recv() {
            Ok(true) => match action {
                Action::Open if cfg!(windows) => {
                    r"Asked Explorer to open %LOCALAPPDATA%\Amendable\reviewable\logs"
                }
                Action::Open => "Logs folder opened.",
                Action::Clear => "Logs cleared. New events will still be recorded.",
            },
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
                return;
            }
            _ => action.failure(),
        });
        self.pending = None;
    }

    fn commit(&mut self) {
        self.settings.normalize();
        self.save_generation = self.save_generation.saturating_add(1);
        let generation = self.save_generation;
        self.notice = None;
        if let Err(message) = self.writer.save(generation, self.settings.clone()) {
            self.notice = Some(message);
        }
    }

    /// Theme, fonts, and code metrics for this frame. Font files are read on a worker.
    pub(super) fn sync(&mut self, ctx: &egui::Context) {
        self.poll_diagnostics(ctx);
        self.probe.poll();
        if let Some(failure) = self.writer.poll_failure()
            && failure.generation == self.save_generation
        {
            self.notice = Some(failure.message);
        }
        if self.probe.needs_install() || !self.fonts_ready {
            appearance::install_fonts(ctx, self.probe.faces());
            self.probe.mark_installed();
            self.fonts_ready = true;
            ctx.request_repaint();
        }
        if self.probe.is_pending() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        appearance::apply_style(ctx, &self.settings, self.probe.faces());
    }

    pub(super) fn page(&self, ui: &mut egui::Ui) -> Vec<SettingsEvent> {
        let interface_fonts = interface_choices(self.probe.faces());
        let code_fonts = code_choices(self.probe.faces());
        let latest = self.metrics.latest();
        let props = SettingsProps {
            metrics: crate::ui::settings::UiMetrics {
                enabled: self.metrics.enabled(),
                latest: latest.as_deref(),
            },
            settings: &self.settings,
            interface_fonts: &interface_fonts,
            code_fonts: &code_fonts,
            interface_font: appearance::interface_font(&self.settings, self.probe.faces()),
            code_font: appearance::CodeMetrics::from_settings(&self.settings, self.probe.faces())
                .font,
            notice: self.notice.as_deref(),
            pending_action: self.pending.as_ref().map(|(action, _)| *action),
            diagnostic_status: self.diagnostic_status,
        };
        crate::ui::settings::show(ui, &props)
    }
}

struct SettingsWriter {
    tx: Option<mpsc::Sender<SaveRequest>>,
    failures: Option<mpsc::Receiver<SaveFailure>>,
    join: Option<JoinHandle<()>>,
}

impl SettingsWriter {
    fn idle() -> Self {
        Self {
            tx: None,
            failures: None,
            join: None,
        }
    }

    fn spawn(notify: Arc<std::sync::OnceLock<egui::Context>>) -> Self {
        let (tx, rx) = mpsc::channel::<SaveRequest>();
        let (fail_tx, failures) = mpsc::channel();
        let join = std::thread::spawn(move || save_loop(&rx, &fail_tx, &notify));
        Self {
            tx: Some(tx),
            failures: Some(failures),
            join: Some(join),
        }
    }

    fn save(&self, generation: u64, settings: UserSettings) -> Result<(), String> {
        let Some(tx) = &self.tx else {
            return Ok(());
        };
        tx.send(SaveRequest {
            generation,
            settings,
        })
        .map_err(|_| "Could not save settings: the save task stopped.".to_owned())
    }

    fn poll_failure(&self) -> Option<SaveFailure> {
        let rx = self.failures.as_ref()?;
        let mut last = None;
        while let Ok(failure) = rx.try_recv() {
            last = Some(failure);
        }
        last
    }
}

impl Drop for SettingsWriter {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn save_loop(
    rx: &mpsc::Receiver<SaveRequest>,
    failures: &mpsc::Sender<SaveFailure>,
    notify: &std::sync::OnceLock<egui::Context>,
) {
    while let Ok(request) = rx.recv() {
        let mut latest = request;
        while let Ok(newer) = rx.try_recv() {
            latest = newer;
        }
        let message = match crate::settings::settings_path() {
            None => Some(
                "Could not find a directory for settings, so this change was not saved.".to_owned(),
            ),
            Some(path) => write_settings(&path, &latest.settings)
                .err()
                .map(|err| format!("Could not save settings: {err}")),
        };
        let Some(message) = message else {
            continue;
        };
        crate::diagnostics::event(crate::diagnostics::Level::Warn, "settings", "save_failed");
        let _ = failures.send(SaveFailure {
            generation: latest.generation,
            message,
        });
        request_repaint(notify);
    }
}

fn request_repaint(notify: &std::sync::OnceLock<egui::Context>) {
    if let Some(ctx) = notify.get() {
        ctx.request_repaint();
    }
}

struct FontProbe {
    rx: Option<mpsc::Receiver<Vec<LoadedFace>>>,
    faces: Vec<LoadedFace>,
    generation: u64,
    installed: Option<u64>,
    join: Option<JoinHandle<()>>,
}

impl FontProbe {
    fn idle() -> Self {
        Self {
            rx: None,
            faces: Vec::new(),
            generation: 0,
            installed: None,
            join: None,
        }
    }

    fn spawn(notify: Arc<std::sync::OnceLock<egui::Context>>) -> Self {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::spawn(move || {
            let faces = crate::settings::discover_faces();
            let _ = tx.send(faces);
            request_repaint(&notify);
        });
        Self {
            rx: Some(rx),
            faces: Vec::new(),
            generation: 0,
            installed: None,
            join: Some(join),
        }
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        let Ok(faces) = rx.try_recv() else {
            return;
        };
        self.faces = faces;
        self.generation = self.generation.saturating_add(1);
        self.rx = None;
    }

    fn faces(&self) -> &[LoadedFace] {
        &self.faces
    }

    fn needs_install(&self) -> bool {
        self.installed != Some(self.generation)
    }

    fn mark_installed(&mut self) {
        self.installed = Some(self.generation);
    }

    fn is_pending(&self) -> bool {
        self.rx.is_some()
    }
}

impl Drop for FontProbe {
    fn drop(&mut self) {
        self.rx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl crate::ui::ReviewApp {
    pub(super) fn sync_appearance(&mut self, ctx: &egui::Context) {
        self.preferences.sync(ctx);
    }

    pub(super) fn take_settings_shortcut(ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        if ctx.egui_wants_keyboard_input() || ctx.any_popup_open() {
            return;
        }
        let pressed = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::Comma)
        });
        if pressed {
            cmds.push(Cmd::OpenSettings);
        }
    }

    pub(super) fn apply_settings_event(&mut self, event: SettingsEvent) {
        let revoked = matches!(
            event,
            SettingsEvent::RevokeAuthor(_) | SettingsEvent::RestoreDefaults
        );
        self.preferences.apply_event(event);
        if revoked {
            self.pulls
                .sync_trust(&self.preferences.settings.trusted_pr_authors);
        }
        if let Some(ctx) = self.repaint_ctx.get() {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Preferences;
    use crate::settings::ThemeChoice;
    use crate::ui::ReviewApp;

    fn paint(ctx: &egui::Context, app: &mut ReviewApp) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 720.0),
            )),
            time: Some(0.2),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn recording_does_not_hide_pending_log_operations() {
        let mut prefs = Preferences::new(std::sync::Arc::default());
        let (_tx, rx) = std::sync::mpsc::channel();
        prefs.pending = Some((crate::diagnostics::Action::Clear, rx));
        prefs.diagnostic_status = Some("Clearing logs…");
        prefs.apply_event(crate::ui::settings::SettingsEvent::ToggleUiMetrics);
        assert_eq!(prefs.diagnostic_status, Some("Clearing logs…"));
    }

    #[test]
    fn toggling_metrics_records_only_this_session_without_saving_settings() {
        use crate::ui::settings::SettingsEvent::ToggleUiMetrics;
        use std::time::{Duration, Instant};

        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        if app.preferences.metrics.enabled() {
            app.apply_settings_event(ToggleUiMetrics);
        }
        let generation = app.preferences.save_generation;
        app.apply_settings_event(ToggleUiMetrics);
        paint(&ctx, &mut app);
        let deadline = Instant::now() + Duration::from_secs(5);
        let summary = loop {
            if let Some(line) = app.preferences.metrics.latest() {
                break line;
            }
            assert!(Instant::now() < deadline, "no UI timings after enabling");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(summary.contains("p95 ms total"), "{summary}");
        app.apply_settings_event(ToggleUiMetrics);
        paint(&ctx, &mut app);
        assert!(!app.preferences.metrics.enabled());
        assert_eq!(app.preferences.metrics.latest().as_ref(), Some(&summary));
        app.apply_settings_event(ToggleUiMetrics);
        assert!(
            app.preferences.metrics.latest().is_none(),
            "stale measurement after restart"
        );
        assert_eq!(app.preferences.save_generation, generation);
    }

    #[test]
    fn unavailable_diagnostics_writer_reports_clear_failure() {
        let mut prefs = Preferences::new(std::sync::Arc::default());
        prefs.apply_event(crate::ui::settings::SettingsEvent::ClearLogs);
        assert_eq!(
            prefs.diagnostic_status,
            Some("Could not clear logs. Check storage and try again.")
        );
    }

    #[test]
    fn light_theme_reaches_the_root_ui_on_the_first_paint() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        paint(&ctx, &mut app);
        app.apply_settings_event(crate::ui::settings::SettingsEvent::Theme(
            ThemeChoice::Light,
        ));
        let mut dark = true;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.paint_ui(ui);
            dark = ui.visuals().dark_mode;
        });
        output.drop_without_applying_deltas();
        assert!(!dark, "root UI kept the previous frame's dark theme");
    }

    #[test]
    fn theme_and_interface_size_reach_egui_on_the_next_paint() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.preferences.settings.theme = ThemeChoice::Light;
        let mut headings = Vec::new();
        for size in [14., 18.] {
            app.apply_settings_event(crate::ui::settings::SettingsEvent::InterfaceSize(size));
            paint(&ctx, &mut app);
            assert_eq!(ctx.theme(), egui::Theme::Light);
            let style = ctx.global_style();
            let body = style.text_styles[&egui::TextStyle::Body].size;
            let heading = style.text_styles[&egui::TextStyle::Heading].size;
            assert!((body - size).abs() < 0.01);
            assert!(heading > body);
            headings.push(heading);
        }
        assert!(
            headings[1] > headings[0],
            "headings should scale with the body"
        );
    }

    #[test]
    fn code_metrics_follow_the_saved_code_size() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.preferences.settings.code_size = 20.0;
        app.preferences.settings.normalize();
        paint(&ctx, &mut app);
        let metrics = crate::ui::appearance::code_metrics(&ctx);
        assert!((metrics.size - 20.0).abs() < 0.01);
        assert!((metrics.row_h - app.preferences.settings.row_height()).abs() < 0.01);
        assert!(
            metrics.row_h > metrics.size,
            "rows need room for the code font"
        );
    }

    #[test]
    fn opening_settings_keeps_a_size_that_is_not_on_the_slider_step() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.preferences.settings.code_size = 16.2;
        app.preferences.settings.interface_size = 14.2;
        app.apply(crate::ui::Cmd::OpenSettings);
        paint(&ctx, &mut app);
        assert!((app.preferences.settings().code_size - 16.2).abs() < 0.01);
        assert!((app.preferences.settings().interface_size - 14.2).abs() < 0.01);
    }

    #[test]
    fn preview_site_consent_round_trips_and_can_be_revoked() {
        use crate::ui::pulls::file_preview::Action;
        use crate::ui::settings::SettingsEvent;
        let mut app = ReviewApp::new(None);
        let ctx = egui::Context::default();
        let site = "https://assets.example.org";
        for _ in 0..2 {
            app.apply(crate::ui::app::events::preview(
                &ctx,
                Action::Trust(site.into()),
            ));
        }
        let count = |app: &ReviewApp| {
            let json = serde_json::to_string(app.preferences.settings()).unwrap();
            crate::settings::parse_settings(&json)
                .unwrap()
                .markdown_resources
                .iter()
                .filter(|s| *s == site)
                .count()
        };
        assert_eq!(count(&app), 1);
        app.apply_settings_event(SettingsEvent::RevokeResource(site.into()));
        assert_eq!(count(&app), 0);
    }

    #[test]
    fn remembered_image_repos_persist_until_revoked() {
        let mut app = ReviewApp::new(None);
        app.pulls = crate::ui::pulls::State::markdown_sample();
        let repo = app.pulls.image_repo().unwrap();
        for _ in 0..2 {
            app.apply(crate::ui::Cmd::PullRequest(
                crate::ui::pulls::Event::AllowRepoImages,
            ));
        }
        let reload = |app: &ReviewApp| {
            let json = serde_json::to_string(app.preferences.settings()).unwrap();
            crate::settings::parse_settings(&json).unwrap().image_repos
        };
        assert_eq!(reload(&app), [repo]);
        app.apply_settings_event(crate::ui::settings::SettingsEvent::RevokeImages(0));
        assert_eq!(reload(&app), []);
    }

    #[test]
    fn remembered_authors_persist_until_revoked() {
        let mut app = ReviewApp::new(None);
        let author = crate::settings::PrAuthor {
            platform: "github.com".into(),
            repository: "org/repo".into(),
            repository_id: "repo1".into(),
            account_id: "user1".into(),
            handle: "maya".into(),
        };
        app.preferences.trust_author(author.clone());
        app.preferences.trust_author(author.clone());
        let reload = |app: &ReviewApp| {
            let json = serde_json::to_string(app.preferences.settings()).unwrap();
            crate::settings::parse_settings(&json)
                .unwrap()
                .trusted_pr_authors
        };
        assert_eq!(reload(&app), [author]);
        app.apply_settings_event(crate::ui::settings::SettingsEvent::RevokeAuthor(0));
        assert_eq!(reload(&app), []);
    }
}
