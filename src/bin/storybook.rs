//! Browse component stories or list their names without opening a window.

use reviewable::ui::stories::{self, Browser};
use std::io::Write;
use std::process::ExitCode;

const HELP: &str = r#"Usage: storybook [--component NAME] [--story NAME]
       storybook --list [--component NAME]

Use group labels or full paths, ignoring capitalization. A component opens its first story.
For a shared story name, specify both labels.

Examples
  storybook --component "Components/GitHub/PR stack"
  storybook --story "Two commits compared"
  storybook --component "Pull requests" --story "Overview and changed files""#;

#[derive(Default)]
struct Options {
    component: Option<String>,
    story: Option<String>,
    list: bool,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--list" => options.list = true,
            "--component" | "--story" => {
                let slot = if arg == "--component" {
                    &mut options.component
                } else {
                    &mut options.story
                };
                if slot.is_some() {
                    return Err(format!("Repeated option {arg}"));
                }
                let value = args
                    .next()
                    .filter(|v| !v.starts_with('-') && !v.trim().is_empty())
                    .ok_or_else(|| format!("Expected a name after {arg}"))?;
                *slot = Some(value);
            }
            _ => return Err(format!("Unknown argument '{arg}'. Use --help for usage.")),
        }
    }
    if options.list && options.story.is_some() {
        return Err("Use --component to filter --list.".into());
    }
    Ok(Some(options))
}

fn run() -> Result<(), String> {
    let Some(options) = parse(std::env::args().skip(1))? else {
        return writeln!(std::io::stdout(), "{HELP}").map_err(|err| err.to_string());
    };
    let component = options.component.as_deref();
    if options.list {
        let mut output = std::io::stdout().lock();
        let mut found = false;
        for story in stories::all() {
            if component.is_none_or(|group| story.matches_component(group)) {
                writeln!(output, "{}\t{}", story.group, story.name)
                    .map_err(|err| err.to_string())?;
                found = true;
            }
        }
        if !found {
            return Err("Unknown component. Use --list to see all components.".into());
        }
        return Ok(());
    }
    let mut browser = Browser::default();
    browser.select_story(component, options.story.as_deref())?;
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Storybook")
            .with_inner_size([1120.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Storybook",
        native_options,
        Box::new(move |cc| {
            reviewable::ui::kit::install_fonts(&cc.egui_ctx);
            Ok(Box::new(browser))
        }),
    )
    .map_err(|err| err.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "{err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn parses_named_targets_and_rejects_missing_values() {
        let args = [
            "--story",
            "Overview and changed files",
            "--component",
            "Pull requests",
        ];
        let options = parse(args.into_iter().map(str::to_owned)).unwrap().unwrap();
        assert_eq!(options.component.as_deref(), Some("Pull requests"));
        assert_eq!(options.story.as_deref(), Some("Overview and changed files"));
        assert!(parse(["--story", "--list"].into_iter().map(str::to_owned)).is_err());
    }
}
