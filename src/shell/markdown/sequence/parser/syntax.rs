use super::{Color32, Kind, Label, Participant};
use regex::Regex;
use std::{collections::BTreeMap, sync::LazyLock};

pub(super) fn word(s: &str) -> (&str, &str) {
    s.split_once(char::is_whitespace)
        .map_or((s, ""), |(key, value)| (key, value.trim_start()))
}

// Keep entity terminators inside their statement. Comments consume the rest
// of a physical line, including any further semicolon-separated statements.
pub(super) fn statements(line: &str) -> impl Iterator<Item = &str> {
    static TOKENS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"#[a-zA-Z0-9]+;|;|#").expect("sequence delimiters"));
    let mut separators = TOKENS.find_iter(line).filter(|t| t.as_str() == ";");
    let mut rest = Some(0);
    std::iter::from_fn(move || {
        let start = rest.take()?;
        let end = separators.next().map_or(line.len(), |token| {
            rest = Some(token.end());
            token.start()
        });
        let statement = line[start..end].trim();
        if statement.starts_with("%%") {
            return None;
        }
        if statement.contains('#') {
            let scope = comment_scope(statement);
            if let Some(comment) = TOKENS.find_iter(scope).find(|t| t.as_str() == "#") {
                rest = None;
                return Some(
                    statement[..statement.len() - scope.len() + comment.start()].trim_end(),
                );
            }
        }
        Some(statement)
    })
    .filter(|s| !s.is_empty())
}

// A raw hash starts a comment in labels, but belongs to the participant ID in
// declarations, activation commands and message endpoints.
fn comment_scope(statement: &str) -> &str {
    let (key, tail) = word(statement);
    let (key, tail) = if key.eq_ignore_ascii_case("create") {
        word(tail)
    } else {
        (key, tail)
    };
    let key = key.to_ascii_lowercase();
    match key.as_str() {
        "activate" | "deactivate" | "destroy" => "",
        "actor" | "participant" => {
            let after_id = if let Some((_, config)) = tail.split_once("@{") {
                config.split_once('}').map_or("", |(_, s)| s.trim_start())
            } else {
                word(tail).1
            };
            let (keyword, alias) = word(after_id);
            if keyword.eq_ignore_ascii_case("as") {
                alias
            } else {
                ""
            }
        }
        _ => {
            if let Some((ids, text)) = statement.split_once(':')
                && !statement.starts_with('#')
                && (matches!(key.as_str(), "note" | "link" | "links")
                    || super::message::is_signal(ids))
            {
                return text;
            }
            statement
        }
    }
}

pub(super) fn label(s: &str) -> Option<Label> {
    static SPECIAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|#[a-z0-9]+;").expect("line break or entity"));
    let text = s.trim();
    let prefix = text.strip_prefix(':').unwrap_or(text);
    let (text, wrap) = if let Some(s) = prefix.strip_prefix("wrap:") {
        (s.trim_start(), Some(true))
    } else if let Some(s) = prefix.strip_prefix("nowrap:") {
        (s.trim_start(), Some(false))
    } else {
        (text, None)
    };
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    // Avoid repeatedly invoking the Markdown reader on the same entity in
    // long labels. The map stays empty for ordinary text and numeric codes.
    let mut names = BTreeMap::new();
    for token in SPECIAL.find_iter(text) {
        out.push_str(&text[start..token.start()]);
        let entity = token.as_str();
        if entity.starts_with('<') {
            out.push('\n');
        } else {
            let code = entity.trim_start_matches('#').trim_end_matches(';');
            if code.starts_with(|ch: char| ch.is_ascii_digit()) {
                let ch = char::from_u32(code.parse().ok()?)?;
                if ch.is_control() && ch != '\n' {
                    return None;
                }
                out.push(ch);
            } else {
                use std::collections::btree_map::Entry;
                let value = match names.entry(code) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(named_entity(code)?),
                };
                out.push_str(value);
            }
        }
        start = token.end();
    }
    out.push_str(&text[start..]);
    Some(Label { text: out, wrap })
}

// Reuse the Markdown reader's HTML5 entity table. Only a bounded ASCII
// alphanumeric name reaches this helper.
fn named_entity(code: &str) -> Option<String> {
    if code.len() > 32 {
        return None;
    }
    let named = format!("&{code};");
    let pulldown_cmark::Event::Text(decoded) = pulldown_cmark::Parser::new(&named).nth(1)? else {
        return None;
    };
    if decoded.as_ref() == named || decoded.contains(char::is_control) {
        return None;
    }
    Some(decoded.into_string())
}

pub(super) fn color_prefix(text: &str) -> (Option<Color32>, &str) {
    let Ok((n, fill)) = color::parse_color_prefix(text) else {
        return (None, text);
    };
    let tail = &text[n..];
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return (None, text);
    }
    let c = fill.to_alpha_color::<color::Srgb>().to_rgba8();
    (
        Some(Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)),
        tail.trim_start(),
    )
}

pub(super) fn declaration<'a>(
    keyword: &str,
    rest: &'a str,
) -> Option<(&'a str, Kind, Option<Label>)> {
    static AS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s+as(?:\s+|$)").expect("participant alias"));
    let mut kind = match keyword {
        "participant" => Kind::Participant,
        "actor" => Kind::Actor,
        _ => return None,
    };
    let mut alias = None;
    let mut id = rest;
    if let Some((name, tail)) = rest.split_once("@{") {
        id = name.trim_end();
        let (config, suffix) = tail.split_once('}')?;
        let mut props = object(config)?;
        if let Some(value) = props.remove("type") {
            kind = match value.as_str() {
                "participant" => Kind::Participant,
                "actor" => Kind::Actor,
                "boundary" => Kind::Boundary,
                "control" => Kind::Control,
                "entity" => Kind::Entity,
                "database" => Kind::Database,
                "collections" => Kind::Collections,
                "queue" => Kind::Queue,
                _ => return None,
            };
        }
        alias = props.remove("alias");
        if !props.is_empty() {
            return None;
        }
        if !suffix.is_empty() {
            let (key, val) = word(suffix.trim_start());
            if !key.eq_ignore_ascii_case("as") {
                return None;
            }
            alias = Some(val.to_owned());
        }
    } else if let Some(token) = AS.find(rest)
        && !rest[..token.start()].contains(char::is_whitespace)
    {
        id = &rest[..token.start()];
        alias = Some(rest[token.end()..].to_owned());
    }
    let name = if let Some(s) = alias {
        let text = label(&s)?;
        if text.is_empty() {
            return None;
        }
        Some(text)
    } else {
        None
    };
    Some((id, kind, name))
}

// In addition to JSON, accept the common YAML shorthand @{type: database}.
fn object(body: &str) -> Option<BTreeMap<String, String>> {
    if let Ok(fields) = serde_json::from_str(&format!("{{{body}}}")) {
        return Some(fields);
    }
    body.split(',')
        .map(|pair| {
            let (key, val) = pair.split_once(':')?;
            let val = val.trim();
            if val.contains(['"', '\'', '{', '}']) {
                return None;
            }
            Some((key.trim().to_owned(), val.to_owned()))
        })
        .collect()
}

pub(super) fn links(person: &mut Participant, keyword: &str, text: &str) -> Option<()> {
    let links: BTreeMap<String, String> = if keyword == "link" {
        let (key, url) = text.split_once('@')?;
        BTreeMap::from([(key.trim().to_owned(), url.trim().to_owned())])
    } else {
        serde_json::from_str(text).ok()?
    };
    if links.is_empty() || person.links.len() + links.len() > 16 {
        return None;
    }
    for (key, url) in links {
        let host = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))?
            .split(['/', '?', '#'])
            .next()?;
        if key.trim().is_empty()
            || host.is_empty()
            || host.contains('@')
            || url.contains(['\\', '"'])
            || url.contains(char::is_whitespace)
            || url.contains(char::is_control)
        {
            return None;
        }
        person.links.push((key, url));
    }
    Some(())
}

// Metadata values consume a physical line, including any semicolons. Their
// source remains available in the viewer without drawing an extra title.
pub(super) fn accessibility<'a>(
    line: &str,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Option<bool> {
    let Some(key) = line.get(..8) else {
        return Some(false);
    };
    let description = key.eq_ignore_ascii_case("accDescr");
    if !description && !key.eq_ignore_ascii_case("accTitle") {
        return Some(false);
    }
    let value = line[8..].trim_start();
    if description && value.starts_with('{') {
        let mut part = value;
        while !part.contains('}') {
            part = lines.next()?;
        }
        if !part.split_once('}')?.1.trim().is_empty() {
            return None;
        }
        return Some(true);
    }
    Some(value.starts_with(':'))
}
