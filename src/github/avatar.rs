//! Public avatars use a separate, unauthenticated client. Never follow a redirect.
use std::{io::Cursor, time::Duration};

fn thumbnail(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://avatars.githubusercontent.com/u/")?;
    let id = path.split('?').next()?.parse::<u64>().ok()?;
    Some(format!("https://avatars.githubusercontent.com/u/{id}?s=96"))
}

pub(crate) fn fetch(url: &str) -> Option<image::RgbaImage> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent.get(thumbnail(url)?).call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_vec()
        .ok()?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    let format = image::guess_format(bytes).ok()?;
    if !matches!(format, image::ImageFormat::Jpeg | image::ImageFormat::Png) {
        return None;
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    Some(reader.decode().ok()?.thumbnail(96, 96).to_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_github_numeric_avatars_are_requested() {
        assert_eq!(
            thumbnail("https://avatars.githubusercontent.com/u/42?v=4").as_deref(),
            Some("https://avatars.githubusercontent.com/u/42?s=96")
        );
        for url in [
            "https://example.com/u/42",
            "https://avatars.githubusercontent.com/u/../42",
            "http://avatars.githubusercontent.com/u/42",
        ] {
            assert!(thumbnail(url).is_none());
        }
    }
    #[test]
    fn avatars_are_bounded_and_invalid_images_are_ignored() {
        assert!(decode(b"unavailable").is_none());
        for width in [100, 513] {
            let mut bytes = Cursor::new(Vec::new());
            image::RgbaImage::new(width, width)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            assert_eq!(
                decode(bytes.get_ref()).map(|image| image.dimensions()),
                (width == 100).then_some((96, 96))
            );
        }
    }
}
