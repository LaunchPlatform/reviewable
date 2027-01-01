//! Markdown media has no access to the GitHub client or its credentials.
mod local;
use super::{Details, PrTab, State, Worker};
pub(super) use local::Local;
use std::{
    cell::Cell,
    io::Cursor,
    net::IpAddr,
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc,
    time::Duration,
    time::Instant,
};
use ureq::{
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Source {
    Local(Local),
    Remote(Remote),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Remote {
    uri: Uri,
    origin: String,
}

impl Source {
    pub(super) fn parse(url: &str) -> Option<Self> {
        Remote::parse(url).map(Self::Remote)
    }

    fn remote(&self) -> Option<&Remote> {
        match self {
            Self::Local(_) => None,
            Self::Remote(remote) => Some(remote),
        }
    }

    fn trusted(&self, rules: &[String]) -> bool {
        self.remote().is_none_or(|remote| remote.trusted(rules))
    }
}

impl Remote {
    fn parse(url: &str) -> Option<Self> {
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

fn download(
    source: &Source,
    rules: &[String],
    cancel: &AtomicBool,
    ctx: &egui::Context,
) -> Option<Decoded> {
    let source = match source {
        Source::Local(local) => return decode(local.read(cancel)?, ctx),
        Source::Remote(remote) => remote,
    };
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
            current = Remote::parse(response.headers().get("location")?.to_str().ok()?)
                .filter(|s| s.trusted(rules))?;
            continue;
        }
        if response.status().as_u16() != 200 {
            return None;
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_IMAGE_BYTES)
            .read_to_vec()
            .ok()?;
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        return decode(bytes, ctx);
    }
    None
}

const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

struct Decoded {
    first: egui::ColorImage,
    animation: Option<Animation>,
}

struct Loaded {
    pixels: std::sync::Arc<egui::ColorImage>,
    texture: egui::TextureHandle,
    animation: Option<Animation>,
}

fn raster_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

fn decode(bytes: Vec<u8>, ctx: &egui::Context) -> Option<Decoded> {
    let format = image::guess_format(&bytes).ok()?;
    match format {
        image::ImageFormat::Gif => return Animation::start(bytes, ctx),
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP => {}
        _ => return None,
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(raster_limits());
    Some(Decoded {
        first: color_image(reader.decode().ok()?),
        animation: None,
    })
}

fn color_image(mut image: image::DynamicImage) -> egui::ColorImage {
    if image.width() > 1280 || image.height() > 960 {
        image = image.thumbnail(1280, 960);
    }
    let rgba = image.into_rgba8();
    egui::ColorImage::from_rgba_unmultiplied(
        [crate::idx(rgba.width()), crate::idx(rgba.height())],
        &rgba,
    )
}

// image::Frames is not Send. Keep its compositing canvas on one worker and
// decode one frame per request. The README GIF alone is ~1 GiB if collected.
// Dropping the visit drops both channels and cancels this generation.
struct Animation {
    _worker: Worker<()>,
    frames: mpsc::Receiver<(egui::ColorImage, Duration)>,
    advance: mpsc::Sender<()>,
    due: Option<Instant>,
    requested: Cell<bool>,
}

impl Animation {
    fn start(bytes: Vec<u8>, ctx: &egui::Context) -> Option<Decoded> {
        let (advance, requests) = mpsc::channel();
        let (send, frames) = mpsc::channel();
        let wake = ctx.clone();
        let worker = Worker::start("markdown-gif", ctx.clone(), move |cancel| {
            play(&bytes, cancel, |image, delay| {
                send.send((image, delay)).ok()?;
                wake.request_repaint();
                requests.recv().ok()
            });
        })
        .ok()?;
        // Called only on the image loader worker. Reject malformed first frames.
        let (first, delay) = frames.recv().ok()?;
        Some(Decoded {
            first,
            animation: Some(Self {
                _worker: worker,
                frames,
                advance,
                due: Some(Instant::now() + delay),
                requested: Cell::new(false),
            }),
        })
    }

    fn visible(&self, ctx: &egui::Context) {
        // Prefetch only the next frame, so decode time doesn't stretch the delay.
        if !self.requested.replace(true) {
            let _ = self.advance.send(());
        }
        if let Some(due) = self.due {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }
}

fn play(
    bytes: &[u8],
    cancel: &AtomicBool,
    mut display: impl FnMut(egui::ColorImage, Duration) -> Option<()>,
) -> Option<()> {
    use image::{AnimationDecoder as _, ImageDecoder as _, codecs::gif::GifDecoder};
    // image 0.25 maps missing loop metadata to Infinite. Read the GIF header
    // directly to distinguish one pass from an explicit forever loop.
    let repeat = gif::Decoder::new(bytes).ok()?.repeat();
    let mut passes = 0_u64;
    loop {
        let mut decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
        let mut limits = raster_limits();
        // Bound retained canvases across the twelve possible concurrent GIFs.
        limits.max_alloc = Some(24 * 1024 * 1024);
        decoder.set_limits(limits).ok()?;
        if matches!(decoder.dimensions(), (0, _) | (_, 0)) {
            return None;
        }
        let mut count = 0;
        let mut frames = decoder.into_frames();
        while !cancel.load(Ordering::Relaxed) {
            let Some(frame) = frames.next() else { break };
            let frame = frame.ok()?;
            let delay = Duration::from(frame.delay()).max(Duration::from_millis(20));
            display(color_image(frame.into_buffer().into()), delay)?;
            count += 1;
        }
        passes += 1;
        if count <= 1
            || cancel.load(Ordering::Relaxed)
            || matches!(repeat, gif::Repeat::Finite(n) if passes > u64::from(n))
        {
            return Some(());
        }
    }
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
    loaded: std::collections::HashMap<Source, Option<Loaded>>,
    pending: Option<Worker<(Source, Option<Decoded>)>>,
}

impl Images {
    #[cfg(feature = "storybook")]
    pub(super) fn preview_allowed(&mut self) {
        self.allowed = true;
    }

    pub(super) fn texture(&self, src: &Source) -> Option<&egui::TextureHandle> {
        Some(&self.loaded.get(src)?.as_ref()?.texture)
    }

    pub(super) fn copy(&self, src: &Source, ctx: &egui::Context) {
        if let Some(Some(loaded)) = self.loaded.get(src) {
            ctx.copy_image((*loaded.pixels).clone());
        }
    }

    pub(super) fn visible(&self, src: &Source, ctx: &egui::Context) {
        if let Some(Some(loaded)) = self.loaded.get(src)
            && let Some(animation) = &loaded.animation
        {
            animation.visible(ctx);
        }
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
            .filter_map(Source::remote)
            .map(|s| s.origin.clone())
            .collect()
    }

    pub(super) fn poll<'a>(
        &mut self,
        ctx: &egui::Context,
        sources: impl Iterator<Item = &'a Source>,
    ) {
        for loaded in self.loaded.values_mut().flatten() {
            if let Some(animation) = &mut loaded.animation {
                if animation.due.is_some_and(|due| due > Instant::now()) {
                    continue;
                }
                animation.due = None;
                match animation.frames.try_recv() {
                    Ok((image, delay)) => {
                        loaded.pixels = std::sync::Arc::new(image);
                        loaded.texture.set(
                            std::sync::Arc::clone(&loaded.pixels),
                            egui::TextureOptions::LINEAR,
                        );
                        animation.due = Some(Instant::now() + delay);
                        animation.requested.set(false);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => loaded.animation = None,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        if let Some(Ok((src, image))) = Worker::poll(&mut self.pending) {
            self.loaded.insert(
                src,
                image.map(|im| {
                    let pixels = std::sync::Arc::new(im.first);
                    Loaded {
                        texture: ctx.load_texture(
                            "Markdown image",
                            std::sync::Arc::clone(&pixels),
                            egui::TextureOptions::LINEAR,
                        ),
                        pixels,
                        animation: im.animation,
                    }
                }),
            );
        }
        if self.pending.is_none()
            && let Some(src) = self.next(sources).cloned()
        {
            let rules = self.rules.0.clone();
            let ctx = ctx.clone();
            self.pending = Worker::start("pull-image", ctx.clone(), move |cancel| {
                let image = download(&src, &rules, cancel, &ctx);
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
            .filter_map(Source::remote)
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
        if self.request_awaiting_trust.is_some()
            || self.visit.pending.is_some()
            || self.file.is_some()
            || self.commit.is_some()
            || self.browser.target.is_some()
            || self.tab != PrTab::Overview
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
            images
                .next(d.sources())
                .unwrap()
                .remote()
                .unwrap()
                .uri
                .host(),
            Some("github.com")
        );
        images.allowed = true;
        assert_eq!(
            images
                .next(d.sources())
                .unwrap()
                .remote()
                .unwrap()
                .uri
                .host(),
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
        assert!(decode(b"<svg/>".to_vec(), &egui::Context::default()).is_none());
        for (width, valid) in [(10, true), (4097, false)] {
            let mut bytes = Cursor::new(Vec::new());
            image::RgbaImage::new(width, 2)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            assert_eq!(
                decode(bytes.into_inner(), &egui::Context::default()).is_some(),
                valid
            );
        }
    }

    fn two_frame_gif(repeat: Option<image::codecs::gif::Repeat>) -> Vec<u8> {
        use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            if let Some(repeat) = repeat {
                encoder.set_repeat(repeat).unwrap();
            }
            for (pixel, delay) in [([255, 0, 0, 255], 100), ([0, 0, 255, 255], 150)] {
                encoder
                    .encode_frame(Frame::from_parts(
                        RgbaImage::from_pixel(1, 1, Rgba(pixel)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        bytes
    }

    #[test]
    fn gif_repeat_counts_are_additional_passes() {
        use image::codecs::gif::Repeat;
        for (repeat, expected) in [
            (None, 2),
            (Some(Repeat::Finite(1)), 4),
            (Some(Repeat::Infinite), 6),
        ] {
            let mut seen = 0;
            // Stop even a broken decoder from looping forever.
            play(&two_frame_gif(repeat), &AtomicBool::new(false), |_, _| {
                seen += 1;
                (seen < 6).then_some(())
            });
            assert_eq!(seen, expected);
        }
    }

    #[test]
    fn animated_gif_preserves_delays_and_loops_on_demand() {
        let bytes = two_frame_gif(Some(image::codecs::gif::Repeat::Infinite));
        let ctx = egui::Context::default();
        // A tiny compressed input can still request a huge logical screen.
        let mut oversized = bytes.clone();
        oversized[6..8].copy_from_slice(&4097_u16.to_le_bytes());
        assert!(decode(oversized, &ctx).is_none());
        let image = decode(bytes, &ctx).expect("valid two-frame GIF was rejected");
        assert_eq!(image.first.pixels, [egui::Color32::RED]);
        let animation = image.animation.unwrap();
        for (expected, ms) in [(egui::Color32::BLUE, 150), (egui::Color32::RED, 100)] {
            animation.requested.set(false);
            animation.visible(&ctx);
            let (frame, delay) = animation
                .frames
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert_eq!(frame.pixels, [expected]);
            assert_eq!(delay, Duration::from_millis(ms));
        }
    }
}
