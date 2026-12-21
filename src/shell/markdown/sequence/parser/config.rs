//! Only handle configuration with a known native equivalent. Never evaluate
//! embedded CSS, external metadata, or other executable directives.
use super::{Parser, label};
use serde_json::Value;

impl Parser<'_> {
    pub(super) fn frontmatter<'a>(
        &mut self,
        lines: &mut impl Iterator<Item = &'a str>,
    ) -> Option<()> {
        let mut config = None;
        let mut sequence = None;
        for line in lines {
            let trimmed = line.trim();
            if trimmed == "---" {
                return Some(());
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            let (key, value) = trimmed.split_once(':')?;
            let value = value.trim();
            if config.is_some_and(|n| indent <= n) {
                config = None;
            }
            if sequence.is_some_and(|n| indent <= n) {
                sequence = None;
            }
            match key {
                "title" if indent == 0 => {
                    self.model.title = label(value.trim_matches(['"', '\'']))?.text;
                }
                "config" if indent == 0 && value.is_empty() => config = Some(indent),
                "sequence" if config.is_some() && value.is_empty() => sequence = Some(indent),
                "theme" if config.is_some() => {} // Always follow Reviewable's theme.
                _ if sequence.is_some() => self.setting(key, &value.parse().ok()?)?,
                _ => return None,
            }
        }
        None
    }

    pub(super) fn directive<'a>(
        &mut self,
        line: &str,
        lines: &mut impl Iterator<Item = &'a str>,
    ) -> Option<()> {
        let mut contents = line.to_owned();
        while !contents.ends_with("}%%") {
            contents.push('\n');
            contents.push_str(lines.next()?.trim_end());
        }
        let (key, config) = contents
            .strip_prefix("%%{")?
            .strip_suffix("}%%")?
            .split_once(':')?;
        if !matches!(key.trim(), "init" | "initialize") {
            return None;
        }
        let value: Value = serde_json::from_str(config)
            .or_else(|_| serde_json::from_str(&config.replace('\'', "\"")))
            .ok()?;
        for (key, value) in value.as_object()? {
            match key.as_str() {
                // Custom palettes never override the user's native theme.
                "theme" if value.is_string() => {}
                "themeVariables" if value.is_object() => {}
                "sequence" => {
                    for (name, flag) in value.as_object()? {
                        self.setting(name, flag)?;
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn setting(&mut self, name: &str, value: &Value) -> Option<()> {
        let value = value.as_bool()?;
        match name {
            "mirrorActors" => self.model.mirror = value,
            "showSequenceNumbers" => self.numbers.configured = value,
            "wrap" => self.model.wrap = value,
            "useMaxWidth" => {} // Native wrapping and scrolling always bound the layout.
            _ => return None,
        }
        Some(())
    }
}
