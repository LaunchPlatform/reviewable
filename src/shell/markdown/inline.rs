//! Translate a small passive subset of HTML. All images use the Markdown
//! resolver and all links share the same scheme restrictions.
use super::{Cell, Link, Style};
use html5gum::{Token, Tokenizer};
use std::sync::{Arc, LazyLock};

pub(super) fn link(url: &str) -> Option<Link> {
    web_url(url).map(|url| Link::Web(Arc::from(url)))
}

pub(super) fn web_url(url: &str) -> Option<&str> {
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

impl Cell {
    pub(super) fn html(
        &mut self,
        html: &str,
        image: &mut impl FnMut(&str) -> Option<usize>,
        destination: &mut Option<Link>,
        style: &Style,
    ) {
        let mut emitter = html5gum::DefaultEmitter::default();
        emitter.naively_switch_states(true);
        for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
            match token {
                Token::StartTag(tag) => {
                    let attr = |key: &[u8]| std::str::from_utf8(tag.attributes.get(key)?).ok();
                    match tag.name.as_slice() {
                        b"img" => {
                            let index = attr(b"src").and_then(&mut *image);
                            let width = attr(b"width")
                                .and_then(|w| w.parse().ok())
                                .filter(|&w| w > 0);
                            self.push(
                                attr(b"alt").unwrap_or_default(),
                                Style::Image { index, width },
                                destination.clone(),
                            );
                        }
                        b"br" => self.push("\n", style.clone(), None),
                        b"a" => *destination = attr(b"href").and_then(link),
                        _ => {}
                    }
                }
                Token::EndTag(tag) if tag.name.as_slice() == b"a" => *destination = None,
                Token::String(text) => {
                    let text = String::from_utf8_lossy(&text);
                    if !text.trim().is_empty() || (!self.spans.is_empty() && !text.contains('\n')) {
                        self.push(text, style.clone(), destination.clone());
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn prose(&mut self, text: &str, style: &Style) {
        static URL: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"\bhttps?://[^\s<>"']+"#).expect("valid URL pattern")
        });
        let mut rest = text;
        for hit in URL.find_iter(text) {
            let url = hit
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let url = if url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
                &url[..url.len() - 1]
            } else {
                url
            };
            let before = &text[text.len() - rest.len()..hit.start()];
            if !before.is_empty() {
                self.push(before, style.clone(), None);
            }
            self.push(url, style.clone(), link(url));
            rest = &text[hit.start() + url.len()..];
        }
        if !rest.is_empty() {
            self.push(rest, style.clone(), None);
        }
    }
}
