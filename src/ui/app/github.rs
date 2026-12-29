//! Serialize token rotation, keyring writes and account changes off the UI thread.
use crate::github::{Account, Error, Job, Persistence, SLUG, Update};
use crate::ui::github::{Event, View};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

// A single HTTP request has its own timeout. Restoring credentials and
// enumerating installations can span many requests or block in the OS.
pub(in crate::ui) fn access_timed_out(ctx: &egui::Context, start: Instant) -> bool {
    let remaining = Duration::from_secs(60).saturating_sub(start.elapsed());
    if remaining.is_zero() {
        return true;
    }
    ctx.request_repaint_after(remaining);
    false
}

type Channel = (mpsc::Sender<(u64, Message)>, mpsc::Receiver<(u64, Message)>);

enum Message {
    Update(Update),
    Avatar(String, egui::ColorImage),
    Finished(Result<(), Error>),
    Browser(Result<(), String>),
}

#[derive(Default)]
pub(in crate::ui) struct Connection {
    pub view: View,
    pub(in crate::ui) repositories: Option<Arc<crate::github::Repositories>>,
    account: Arc<Mutex<Account>>,
    channel: Option<Channel>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    refresh_at: Option<Instant>,
    disconnecting: bool,
    focused: bool,
    returning: bool,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Connection {
    fn sender(&mut self, ctx: &egui::Context) -> impl Fn(Message) + Send + use<> {
        let (tx, _) = self.channel.get_or_insert_with(mpsc::channel);
        let tx = tx.clone();
        let generation = self.generation;
        let ctx = ctx.clone();
        move |message| {
            if tx.send((generation, message)).is_ok() {
                ctx.request_repaint();
            }
        }
    }

    fn start(&mut self, job: Job, ctx: &egui::Context) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.view.error = None;
        self.view.retry_sign_in = false;
        self.view.code = None;
        self.view.busy = Some(Instant::now());
        self.disconnecting = matches!(job, Job::Disconnect);
        self.view.signing_in = matches!(job, Job::SignIn);
        self.cancel = Arc::default();
        let cancel = Arc::clone(&self.cancel);
        let account = Arc::clone(&self.account);
        let send = self.sender(ctx);
        std::thread::spawn(move || {
            // A stalled keyring call may still own the account. Let superseded
            // retries exit without accumulating threads behind that lock.
            let result = loop {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                match account.try_lock() {
                    Ok(mut account) => {
                        break account.run(job, &cancel, |update| send(Message::Update(update)));
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => break Err(Error::Storage),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            };
            send(Message::Finished(result));
        });
    }

    fn cancel_sign_in(&mut self) {
        if self.view.signing_in {
            self.cancel.store(true, Ordering::Relaxed);
            self.generation += 1;
            self.view.signing_in = false;
            self.view.busy = None;
            self.view.code = None;
        }
    }

    // A background tab can finish sign-in. History alone cannot keep a code alive.
    pub(super) fn sync_pages(&mut self, tabs: &crate::shell::TabStrip) {
        if self.view.signing_in
            && !tabs.tabs().iter().any(|tab| {
                tab.view.kind
                    == crate::shell::ViewKind::Internal(crate::shell::InternalPage::GitHub)
            })
        {
            self.cancel_sign_in();
        }
    }

    pub(super) fn apply(&mut self, event: Event, ctx: &egui::Context) {
        self.view.link_error = None;
        match event {
            Event::Cancel => self.cancel_sign_in(),
            Event::Verify => self.browse(ctx, "https://github.com/login/device".into()),
            Event::Install | Event::Manage => {
                self.returning = true;
                let url = if matches!(event, Event::Install) {
                    format!("https://github.com/apps/{SLUG}/installations/new")
                } else {
                    "https://github.com/settings/installations".into()
                };
                self.browse(ctx, url);
            }
            Event::Revoke => {
                self.returning = true;
                self.browse(
                    ctx,
                    "https://github.com/settings/apps/authorizations".into(),
                );
            }
            _ if self.view.busy.is_some() => (),
            Event::SignIn => self.start(Job::SignIn, ctx),
            Event::Restore => self.start(Job::Restore, ctx),
            Event::Refresh => self.start(Job::Refresh, ctx),
            Event::Disconnect => self.start(Job::Disconnect, ctx),
        }
    }

    fn browse(&mut self, ctx: &egui::Context, url: String) {
        let send = self.sender(ctx);
        std::thread::spawn(move || send(Message::Browser(webbrowser::open(&url).map_err(|_| url))));
    }

    pub(in crate::ui) fn checking_access(&self) -> bool {
        self.repositories.is_none() && (self.channel.is_none() || self.view.busy.is_some())
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if self.channel.is_none() {
            self.start(Job::Restore, ctx);
        }
        while let Some((generation, msg)) =
            self.channel.as_ref().and_then(|(_, rx)| rx.try_recv().ok())
        {
            if generation == self.generation {
                self.receive(msg, ctx);
            }
        }
        // Drain queued completions first, especially after system sleep.
        if !self.view.signing_in
            && !self.disconnecting
            && self
                .view
                .busy
                .is_some_and(|start| access_timed_out(ctx, start))
        {
            self.cancel.store(true, Ordering::Relaxed);
            self.generation += 1;
            crate::diagnostics::event(crate::diagnostics::Level::Warn, "auth", "access_timeout");
            self.receive(Message::Finished(Err(Error::Network)), ctx);
        }
        let focused = ctx.input(|i| i.focused);
        let returned = self.returning && focused && !self.focused;
        self.focused = focused;
        if self.view.busy.is_none() {
            if returned || self.refresh_at.is_some_and(|t| t <= Instant::now()) {
                self.returning = false;
                self.refresh_at = None;
                self.start(Job::Refresh, ctx);
            } else if let Some(time) = self.refresh_at {
                ctx.request_repaint_after(time.saturating_duration_since(Instant::now()));
            }
        }
    }

    fn load_avatars(&mut self, ctx: &egui::Context) {
        let mut urls = Vec::new();
        for url in self
            .view
            .avatar_url
            .iter()
            .chain(
                self.view
                    .access
                    .iter()
                    .flatten()
                    .filter_map(|owner| owner.avatar_url.as_ref()),
            )
            .take(64)
        {
            if !urls.contains(url) {
                urls.push(url.clone());
            }
        }
        self.view.avatars.retain(|url, _| urls.contains(url));
        urls.retain(|url| !self.view.avatars.contains_key(url));
        if urls.is_empty() {
            return;
        }
        let cancel = Arc::clone(&self.cancel);
        let send = self.sender(ctx);
        std::thread::spawn(move || {
            for url in urls {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(image) = crate::github::avatar::fetch(&url) {
                    let size = [
                        usize::try_from(image.width()).expect("bounded thumbnail width"),
                        usize::try_from(image.height()).expect("bounded thumbnail height"),
                    ];
                    send(Message::Avatar(
                        url,
                        egui::ColorImage::from_rgba_unmultiplied(size, &image),
                    ));
                }
            }
        });
    }

    fn receive(&mut self, msg: Message, ctx: &egui::Context) {
        match msg {
            Message::Avatar(url, image) => {
                self.view.avatars.insert(
                    url,
                    ctx.load_texture("GitHub avatar", image, egui::TextureOptions::LINEAR),
                );
            }
            Message::Browser(result) => self.view.link_error = result.err(),
            Message::Update(Update::Authorized(session)) => self.start(Job::Commit(session), ctx),
            Message::Update(Update::Code(code)) => self.view.code = Some(code),
            Message::Update(Update::Profile(login, avatar, storage, delay)) => {
                self.view.avatar_url = avatar;
                self.view.login = Some(login);
                self.view.persistence = storage;
                self.refresh_at = Instant::now().checked_add(delay);
            }
            Message::Update(Update::Access(access, repos)) => {
                self.repositories = Some(repos);
                self.view.access = Some(access);
            }
            Message::Update(Update::SignedOut) => {
                self.repositories = None;
                let busy = self.view.busy;
                self.refresh_at = None;
                self.returning = false;
                self.view = View {
                    busy,
                    ..View::default()
                };
            }
            Message::Finished(result) => {
                self.view.busy = None;
                self.view.retry_sign_in = self.view.signing_in && result == Err(Error::Network);
                self.view.signing_in = false;
                self.view.code = None;
                if result.is_ok() && self.view.login.is_some() {
                    self.load_avatars(ctx);
                }
                if let Err(error) = result {
                    self.view.error = Some(error.clone());
                    // A transport failure says nothing about the last verified installation.
                    if error != Error::Network {
                        self.view.access = None;
                        self.repositories = None;
                    }
                    if error == Error::Storage && self.view.login.is_none() {
                        self.view.persistence = Persistence::Unavailable;
                    }
                    if error == Error::Expired {
                        self.view.login = None;
                        self.view.avatar_url = None;
                        self.view.avatars.clear();
                        self.refresh_at = None;
                        self.returning = false;
                    } else if self.view.login.is_some() && self.refresh_at.is_none() {
                        self.refresh_at = Some(Instant::now() + Duration::from_secs(300));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Connection, Event, Message, Update};
    use std::sync::atomic::Ordering;

    #[test]
    fn stalled_access_check_allows_retry_and_ignores_late_completion() {
        let ctx = egui::Context::default();
        let mut connection = Connection::default();
        let late = connection.sender(&ctx);
        connection.view.busy = Some(super::Instant::now() - super::Duration::from_secs(120));
        connection.poll(&ctx);
        assert!(!connection.checking_access());
        assert!(connection.cancel.load(Ordering::Relaxed));
        late(Message::Update(Update::SignedOut));
        late(Message::Finished(Ok(())));
        connection.poll(&ctx);
        assert!(matches!(
            connection.view.retry_action(),
            Some(Event::Refresh)
        ));
    }

    #[test]
    fn delayed_poll_accepts_completed_access_check_and_preserves_device_flow() {
        let ctx = egui::Context::default();
        let mut connection = Connection::default();
        let start = super::Instant::now() - super::Duration::from_secs(120);
        connection.view.busy = Some(start);
        connection.sender(&ctx)(Message::Finished(Ok(())));
        connection.poll(&ctx);
        assert!(connection.view.busy.is_none());
        assert!(connection.view.error.is_none());

        connection.view.busy = Some(start);
        connection.view.signing_in = true;
        connection.poll(&ctx);
        assert!(connection.view.signing_in && connection.view.busy.is_some());
    }

    #[test]
    fn offline_restore_offers_retry_in_the_pr_sidebar() {
        use crate::ui::{Cmd, ReviewApp, pulls};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "",
        ));
        app.github.sender(&ctx)(Message::Finished(Err(super::Error::Network)));
        app.github.poll(&ctx);
        app.poll_background(&ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.pulls.loading_list() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
            app.poll_background(&ctx);
        }

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            pulls::column(ui, &app.pulls, 0.5);
        });
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(t) = &shape.shape {
                    Some(t.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(labels.contains(&"Network error"), "{labels:?}");
        assert!(labels.iter().any(|s| s.ends_with("Retry")));
        assert!(!labels.iter().any(|s| s.contains("Connect GitHub")));
        output.drop_without_applying_deltas();

        app.apply(Cmd::PullRequest(pulls::Event::Refresh));
        assert!(app.github.view.busy.is_some());
        assert!(!app.github.view.signing_in);
        assert!(!app.pulls.loading_list());
    }

    #[test]
    fn offline_refresh_preserves_access_until_authorization_is_rejected() {
        let ctx = egui::Context::default();
        let mut connection = Connection::default();
        let api = std::sync::Arc::new(crate::github::Repositories::fixture(
            |_: ureq::http::Request<ureq::SendBody<'_>>,
             _: ureq::middleware::MiddlewareNext<'_>| Err(ureq::Error::HostNotFound),
        ));
        connection.receive(
            Message::Update(Update::Access(vec![], std::sync::Arc::clone(&api))),
            &ctx,
        );
        connection.receive(Message::Finished(Err(super::Error::Network)), &ctx);
        assert!(
            connection
                .repositories
                .as_ref()
                .is_some_and(|r| std::sync::Arc::ptr_eq(r, &api))
        );
        assert!(connection.view.access.is_some());
        assert!(matches!(
            connection.view.retry_action(),
            Some(Event::Refresh)
        ));
        connection.receive(Message::Finished(Err(super::Error::Expired)), &ctx);
        assert!(connection.repositories.is_none());
        assert!(connection.view.access.is_none());
        assert!(connection.view.retry_action().is_none());
    }

    #[test]
    fn offline_account_retry_does_not_reuse_a_possibly_rotated_token() {
        use crate::ui::{Cmd, ReviewApp, pulls};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new_with_context(None, ctx.clone());
        app.github.repositories = Some(std::sync::Arc::new(crate::github::Repositories::fixture(
            |_: ureq::http::Request<ureq::SendBody<'_>>,
             _: ureq::middleware::MiddlewareNext<'_>| Err(ureq::Error::HostNotFound),
        )));
        app.github
            .receive(Message::Finished(Err(super::Error::Network)), &ctx);
        app.pulls = pulls::State::list_sample();
        app.apply(Cmd::PullRequest(pulls::Event::Refresh));
        assert!(app.github.view.busy.is_some());
        assert!(!app.github.view.signing_in);
        assert!(app.pulls.has_pulls());
    }

    #[test]
    fn interrupted_device_sign_in_restarts_authorization() {
        let ctx = egui::Context::default();
        let mut connection = Connection::default();
        connection.view.signing_in = true;
        connection.receive(Message::Finished(Err(super::Error::Network)), &ctx);
        assert!(matches!(
            connection.view.retry_action(),
            Some(Event::SignIn)
        ));
    }

    #[test]
    fn cancelling_rejects_late_device_codes() {
        let ctx = egui::Context::default();
        let mut connection = Connection::default();
        connection.view.signing_in = true;
        let sender = connection.sender(&ctx);
        connection.apply(Event::Cancel, &ctx);
        sender(Message::Update(Update::Code("OLD".into())));
        connection.poll(&ctx);
        assert!(connection.cancel.load(Ordering::Relaxed));
        assert!(connection.view.code.is_none());
    }
}
