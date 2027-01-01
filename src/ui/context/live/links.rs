//! Resolve citations once on the answer worker. History, display and Markdown
//! copy all use the same absolute destinations, even after a tab switch.
use super::SourceSide;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use reviewable_model::address::{encode_path, is_oid};
use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(PartialEq, Eq)]
pub(super) struct Github {
    repo: String,
    revision: String,
}

impl Github {
    pub(super) fn for_request(
        reference: Option<&super::Location>,
        active: Option<&super::super::Document>,
        page: Option<&super::super::Document>,
        source: Option<&super::Source>,
        quotes: &[super::super::quotes::Quote],
    ) -> Option<Self> {
        let doc = reference.map(|r| &r.document).or(active).or(page);
        let original = reference.and_then(|r| r.lines.as_ref()).map_or_else(
            || source.is_some_and(|s| s.whole_side() == SourceSide::Before),
            super::super::Range::is_before,
        );
        // A bare path:line has no unique destination across revisions.
        doc.and_then(|doc| {
            Self::capture(
                doc,
                if original {
                    SourceSide::Before
                } else {
                    SourceSide::After
                },
            )
        })
        .filter(|scope| {
            quotes.iter().filter_map(|q| q.target.as_deref()).all(|q| {
                Self::capture(
                    &q.document,
                    if q.lines.as_ref().is_some_and(super::super::Range::is_before) {
                        SourceSide::Before
                    } else {
                        SourceSide::After
                    },
                )
                .as_ref()
                    == Some(scope)
            })
        })
    }
    pub(super) fn capture(doc: &super::super::Document, side: SourceSide) -> Option<Self> {
        let view = &doc.view;
        let repo = &view.pull.as_ref()?.repository;
        if repo.split('/').count() != 2
            || repo.split('/').any(|part| {
                matches!(part, "" | "." | "..")
                    || !part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })
        {
            return None;
        }
        let revision = if side == SourceSide::Before {
            doc.before_oid.as_deref().unwrap_or_default()
        } else {
            &view.requested_head
        };
        Some(Self {
            repo: repo.clone(),
            revision: revision.to_owned(),
        })
    }

    fn target(&self, c: &regex::Captures<'_>) -> Option<String> {
        let root = format!("https://github.com/{}", self.repo);
        if let Some(n) = c.name("pr") {
            let suffix = if c.name("files").is_some() {
                "/files"
            } else {
                ""
            };
            return Some(format!("{root}/pull/{}{suffix}", n.as_str()));
        }
        let path = c.name("path")?.as_str();
        if !is_oid(&self.revision) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return None;
        }
        let first = c.name("line")?.as_str().parse::<u32>().ok()?;
        let mut url = format!(
            "{root}/blob/{}/{}#L{first}",
            self.revision,
            encode_path(path)
        );
        if let Some(end) = c.name("end").or_else(|| c.name("multi"))
            && let Ok(n) = end.as_str().parse::<u32>()
            && n > first
        {
            use std::fmt::Write;
            let _ = write!(url, "-L{n}");
        }
        Some(url)
    }

    pub(super) fn markdown(&self, input: &str, cancel: &AtomicBool) -> String {
        static RE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\b(?:PR|pull request)\s+#(?P<pr>[1-9][0-9]*)\b(?P<files> (?:files|changes)\b)?|(?P<path>[\w.\-/]+\.[\w-]+)(?::|#L)(?P<line>[1-9][0-9]*)(?::[0-9]+(?:[-–](?:(?P<multi>[0-9]+):)?[0-9]+)?|[-–]L?(?P<end>[0-9]+))?\b").expect("citation pattern")
        });
        let mut output = String::new();
        let mut cursor = 0;
        let mut depth = 0;
        let mut count = 0;
        for (event, span) in Parser::new_ext(input, Options::ENABLE_TABLES).into_offset_iter() {
            if cancel.load(Ordering::Relaxed) || count >= 128 {
                break;
            }
            let code = match event {
                Event::Start(Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_)) => {
                    depth += 1;
                    continue;
                }
                Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock) => {
                    depth -= 1;
                    continue;
                }
                Event::Text(_) if depth == 0 => false,
                Event::Code(_) if depth == 0 => true,
                _ => continue,
            };
            let source = &input[span.clone()];
            for captures in RE.captures_iter(source) {
                let m = captures.get(0).expect("whole match");
                if count >= 128 {
                    break;
                }
                if code && source.trim_matches('`') != m.as_str() {
                    continue;
                }
                let (start, end) = if code {
                    (span.start, span.end)
                } else {
                    (span.start + m.start(), span.start + m.end())
                };
                if start < cursor || input[..start].ends_with(['/', ':', '@']) {
                    continue;
                }
                let Some(url) = self.target(&captures) else {
                    continue;
                };
                output.push_str(&input[cursor..start]);
                output.push('[');
                output.push_str(&input[start..end]);
                output.push_str("](");
                output.push_str(&url);
                output.push(')');
                cursor = end;
                count += 1;
            }
        }
        output.push_str(&input[cursor..]);
        output
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn example(
    cancel: &AtomicBool,
) -> (String, std::sync::Arc<crate::shell::markdown::Markdown>) {
    let context = Github {
        repo: "LaunchPlatform/reviewable".into(),
        revision: "f75b0c5b10caa29998b58d0c0907cd8a89ac7c81".into(),
    };
    let answer=context.markdown("In PR #351, `poll_background` checks for completed background work. See `src/ui/app/mod.rs:1716` or open the PR #351 files.",cancel);
    let body = super::super::render(&answer, cancel);
    (answer, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn before_links_use_the_displayed_merge_base_or_stay_plain() {
        let mut doc = crate::ui::context::tests::document();
        doc.view = crate::ui::pulls::State::sample().snapshot().unwrap();
        doc.view.requested_base = "b".repeat(40);
        doc.before_oid = Some("a".repeat(40));
        let cite = |d: &crate::ui::context::Document| {
            Github::capture(d, SourceSide::Before)
                .unwrap()
                .markdown("cache.rs:7", &AtomicBool::new(false))
        };
        assert!(cite(&doc).contains(&format!("/blob/{}/cache.rs#L7", "a".repeat(40))));
        doc.before_oid = None;
        assert_eq!(cite(&doc), "cache.rs:7");
    }

    #[test]
    fn github_citations_are_portable_and_leave_examples_alone() {
        let sha = "a".repeat(40);
        let g = Github {
            repo: "LaunchPlatform/reviewable".into(),
            revision: sha.clone(),
        };
        let cancel = AtomicBool::new(false);
        let input = "Source: LaunchPlatform/reviewable · PR #348 · `src/ui/app/mod.rs:1711:19–33`\n\nPR #348 files and foo.rs:7–12\n\n```\nPR #348\n```\n\n[PR #42](https://example.org) ../outside.rs:1";
        let out = g.markdown(input, &cancel);
        let root = "https://github.com/LaunchPlatform/reviewable";
        assert!(out.contains(&format!("[PR #348]({root}/pull/348)")));
        assert!(out.contains(&format!(
            "[`src/ui/app/mod.rs:1711:19–33`]({root}/blob/{sha}/src/ui/app/mod.rs#L1711)"
        )));
        assert!(out.contains("/pull/348/files)") && out.contains("foo.rs#L7-L12)"));
        assert!(
            out.ends_with("```\nPR #348\n```\n\n[PR #42](https://example.org) ../outside.rs:1")
        );
        assert_eq!(g.markdown(&out, &cancel), out);
    }
}
