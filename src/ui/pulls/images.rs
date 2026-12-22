//! Markdown media has no access to the GitHub client or its credentials.
use super::{Details, State, Tab, Worker};
use std::{
    io::Cursor,
    net::IpAddr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use ureq::{
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Source {
    uri: Uri,
    origin: String,
}

impl Source {
    pub(super) fn parse(url: &str) -> Option<Self> {
        let uri = url.parse::<Uri>().ok()?;
        let host = uri.host()?;
        if uri.scheme_str() != Some("https") || uri.authority()?.as_str() != host {
            return None;
        }
        let origin = crate::settings::resource_rule(&format!("https://{host}"))?;
        Some(Self { uri, origin })
    }

    fn trusted(&self, rules: &[String]) -> bool {
        rules.contains(&self.origin)
            || (self.origin == "https://github.com"
                && self.uri.path().starts_with("/user-attachments/assets/")
                && rules.iter().any(|r| r == crate::settings::ATTACHMENTS))
    }
}

// Check the addresses actually handed to the connector, without a second lookup.
#[derive(Debug)]
struct PublicResolver;

fn public(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else { return false };
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224.., ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18..=19, ..]
        )
}

impl Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        if addresses.iter().all(|a| a.port() == 443 && public(a.ip())) {
            Ok(addresses)
        } else {
            Err(ureq::Error::HostNotFound)
        }
    }
}

fn download(source: &Source, rules: &[String], cancel: &AtomicBool) -> Option<egui::ColorImage> {
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .https_only(true)
        .ip_family(ureq::config::IpFamily::Ipv4Only)
        .timeout_global(Some(Duration::from_secs(6)))
        .max_redirects(0)
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), PublicResolver);
    let mut current = source.clone();
    for _ in 0..3 {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut response = agent.get(current.uri).call().ok()?;
        if response.status().is_redirection() && source.trusted(rules) {
            current = Source::parse(response.headers().get("location")?.to_str().ok()?)
                .filter(|s| s.trusted(rules))?;
            continue;
        }
        if response.status().as_u16() != 200 {
            return None;
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(5 * 1024 * 1024)
            .read_to_vec()
            .ok()?;
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        return decode(&bytes);
    }
    None
}

fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let format = image::guess_format(bytes).ok()?;
    if !matches!(format, image::ImageFormat::Jpeg | image::ImageFormat::Png) {
        return None;
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if image.width() > 1280 || image.height() > 960 {
        image = image.thumbnail(1280, 960);
    }
    let rgba = image.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [crate::idx(rgba.width()), crate::idx(rgba.height())],
        &rgba,
    ))
}

struct Rules(Vec<String>);

impl Default for Rules {
    fn default() -> Self {
        Self(crate::settings::github_resources())
    }
}

#[derive(Default)]
pub(super) struct Images {
    rules: Rules,
    pub(super) once: bool,
    allowed: bool,
    loaded: std::collections::HashMap<Source, Option<egui::TextureHandle>>,
    pending: Option<Worker<(Source, Option<egui::ColorImage>)>>,
}

impl Images {
    #[cfg(feature = "storybook")]
    pub(super) fn preview_allowed(&mut self) {
        self.allowed = true;
    }

    pub(super) fn texture(&self, src: &Source) -> Option<&egui::TextureHandle> {
        self.loaded.get(src)?.as_ref()
    }

    pub(super) fn blocked(&self, details: &Details) -> bool {
        !self.allowed && details.sources().any(|src| !src.trusted(&self.rules.0))
    }

    fn next<'a>(&self, sources: impl Iterator<Item = &'a Source>) -> Option<&'a Source> {
        sources.take(MAX_IMAGES).find(|src| {
            (self.allowed || self.once || src.trusted(&self.rules.0))
                && !self.loaded.contains_key(*src)
        })
    }

    pub(super) fn end_visit(&mut self) {
        self.once = false;
        self.allowed = false;
        self.pending = None;
        self.loaded.clear();
    }

    pub(super) fn set_rules(&mut self, rules: &[String]) {
        if self.rules.0 != rules {
            self.pending = None;
            self.loaded.clear();
            self.rules.0 = rules.to_vec();
        }
    }

    pub(super) fn blocked_origins(&self, sources: &[Source]) -> std::collections::BTreeSet<String> {
        sources
            .iter()
            .take(MAX_IMAGES)
            .filter(|src| !self.once && !src.trusted(&self.rules.0))
            .map(|s| s.origin.clone())
            .collect()
    }

    pub(super) fn poll<'a>(
        &mut self,
        ctx: &egui::Context,
        sources: impl Iterator<Item = &'a Source>,
    ) {
        if let Some(Ok((src, image))) = Worker::poll(&mut self.pending) {
            self.loaded.insert(
                src,
                image.map(|im| ctx.load_texture("PR image", im, egui::TextureOptions::LINEAR)),
            );
        }
        if self.pending.is_none()
            && let Some(src) = self.next(sources).cloned()
        {
            let rules = self.rules.0.clone();
            self.pending = Worker::start("pull-image", ctx.clone(), move |cancel| {
                let image = download(&src, &rules, cancel);
                (src, image)
            })
            .ok();
        }
    }
}

pub(super) const MAX_IMAGES: usize = 12;

impl Details {
    pub(super) fn external_hosts(&self, images: &Images) -> String {
        self.sources()
            .filter(|src| !src.trusted(&images.rules.0))
            .filter_map(|src| src.uri.host())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn images_truncated(&self) -> bool {
        self.all_sources().nth(MAX_IMAGES).is_some()
    }

    fn sources(&self) -> impl Iterator<Item = &Source> {
        self.all_sources().take(MAX_IMAGES)
    }

    fn all_sources(&self) -> impl Iterator<Item = &Source> {
        std::iter::once(&self.body)
            .chain(self.comments.iter().map(|(_, _, body)| body))
            .flat_map(|body| body.sources.iter())
    }
}

impl State {
    pub(in crate::ui) fn image_repo(&self) -> Option<crate::settings::ImageRepo> {
        let author = self.current()?.identity.as_ref()?;
        Some(crate::settings::ImageRepo {
            name: author.repository.clone(),
            id: author.repository_id.clone(),
        })
    }

    pub(in crate::ui) fn poll_images(
        &mut self,
        ctx: &egui::Context,
        number: u64,
        repos: &[crate::settings::ImageRepo],
    ) {
        if self.number() != Some(number) {
            self.images.end_visit();
            return;
        }
        if self.pending_review.is_some()
            || self.visit.pending.is_some()
            || self.file.is_some()
            || self.commit.is_some()
            || self.browser.target.is_some()
            || self.tab != Tab::Overview
        {
            self.images.pending = None;
            return;
        }
        if let Some(d) = &self.details {
            let allowed = self.images.once || self.image_repo().is_some_and(|r| repos.contains(&r));
            if self.images.allowed && !allowed {
                self.images.pending = None;
                self.images
                    .loaded
                    .retain(|src, _| src.trusted(&self.images.rules.0));
            }
            self.images.allowed = allowed;
            self.images.poll(ctx, d.sources());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pulls::{Event, Markdown};

    #[test]
    fn ending_a_visit_clears_temporary_consent_without_restoring_removed_sites() {
        let mut state = State::sample();
        state.sync_pull_settings(&crate::settings::UserSettings {
            markdown_resources: vec![],
            ..Default::default()
        });
        state.images.once = true;
        state.end_visit();
        let doc = Markdown::parse("![image](https://raw.githubusercontent.com/a)");
        assert!(
            state.images.next(doc.sources.iter()).is_none(),
            "removed GitHub site became eligible again"
        );
    }

    #[test]
    fn external_comments_require_consent_even_for_trusted_authors() {
        let mut state = State::sample();
        let d = state.details.as_mut().unwrap();
        d.body = Markdown::parse("<img src='https://example.org/html'>");
        d.comments[0].2 = Markdown::parse("![plot](https://example.org/plot)");
        assert!(state.images.blocked(d));
        assert!(state.images.next(d.sources()).is_none());
        state.handle(
            Event::AllowImages,
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        assert!(state.images.once);
        state.writing = true;
        state.handle(
            Event::Close,
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        assert!(state.writing);
        assert!(!state.images.once);
        assert!(
            state
                .images
                .next(state.details.as_ref().unwrap().sources())
                .is_none()
        );
    }

    #[test]
    fn github_media_and_external_hosts_are_distinct() {
        let d = Details {
            body: Markdown::parse(
                "![a](https://raw.githubusercontent.com.example.org/a) ![b](https://github.com/user-attachments/assets/123)",
            ),
            ..Details::default()
        };
        let mut images = Images::default();
        assert_eq!(
            images.next(d.sources()).unwrap().uri.host(),
            Some("github.com")
        );
        images.allowed = true;
        assert_eq!(
            images.next(d.sources()).unwrap().uri.host(),
            Some("raw.githubusercontent.com.example.org")
        );
        for url in [
            "file:///tmp/a",
            "http://example.org/a",
            "https://user@example.org/a",
            "https://example.org:8443/a",
            "data:image/png,abc",
        ] {
            assert!(Source::parse(url).is_none());
        }
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.169.254",
            "::1",
            "100.64.0.1",
            "192.168.1.1",
        ] {
            assert!(!public(address.parse().unwrap()));
        }
    }

    #[test]
    fn permission_and_downloads_share_the_same_image_limit() {
        let mut d = Details {
            body: Markdown::parse(&"![a](https://raw.githubusercontent.com/a) ".repeat(MAX_IMAGES)),
            ..Details::default()
        };
        d.comments.push((
            String::new(),
            None,
            Markdown::parse("![b](https://example.org/b)"),
        ));
        assert!(d.images_truncated());
        assert!(!Images::default().blocked(&d));
    }

    #[test]
    fn repo_permission_requires_the_same_id_and_clears_on_revocation() {
        let mut state = State::markdown_sample();
        let ctx = egui::Context::default();
        let repo = state.image_repo().unwrap();
        let n = state.number().unwrap();
        let src = state
            .details
            .as_ref()
            .unwrap()
            .sources()
            .next()
            .unwrap()
            .clone();
        state.images.loaded.insert(src, None);
        state.poll_images(&ctx, n, std::slice::from_ref(&repo));
        assert!(state.images.allowed);
        state.poll_images(
            &ctx,
            n,
            &[crate::settings::ImageRepo {
                id: "other".into(),
                ..repo
            }],
        );
        assert!(!state.images.allowed);
        assert!(state.images.loaded.is_empty());
        assert!(state.images.pending.is_none());
    }

    #[test]
    fn decode_only_bounded_raster_images() {
        assert!(decode(b"<svg/>").is_none());
        for (width, valid) in [(10, true), (4097, false)] {
            let mut bytes = Cursor::new(Vec::new());
            image::RgbaImage::new(width, 2)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            assert_eq!(decode(bytes.get_ref()).is_some(), valid);
        }
    }
}
