//! Browse component stories or list their names without opening a window.

use reviewable::ui::stories::{self, Browser};
use std::io::Write;
use std::process::ExitCode;

const HELP: &str = r#"Usage: storybook [--component NAME] [--story NAME]
       storybook --review --component NAME [--story NAME] [--component NAME [--story NAME] ...]
       storybook --list [--component NAME]

Use group labels or full paths, ignoring capitalization. A component opens its first story.
For a shared story name, specify both labels.
In review mode, repeat --component in review order. Each --story applies to the preceding component.

Examples
  storybook --review --component "PR stack" --component "Git view" --story "Two commits compared"
  storybook --component "Components/GitHub/PR stack"
  storybook --story "Two commits compared"
  storybook --component "Pull requests" --story "Overview and changed files""#;

#[derive(Default)]
struct Options {
    review: Vec<(String, Option<String>)>,
    component: Option<String>,
    story: Option<String>,
    list: bool,
}

fn next_name(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .filter(|v| !v.starts_with('-') && !v.trim().is_empty())
        .ok_or_else(|| format!("Expected a name after {flag}"))
}

fn parse_review(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut args = args.peekable();
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        if flag != "--component" {
            return Err(format!(
                "Expected --component in review mode, got '{flag}'."
            ));
        }
        let group = next_name(&mut args, &flag)?;
        let story = if args.next_if(|arg| arg == "--story").is_some() {
            Some(next_name(&mut args, "--story")?)
        } else {
            None
        };
        options.review.push((group, story));
    }
    if options.review.is_empty() {
        return Err("Expected --component after --review.".into());
    }
    Ok(options)
}

fn parse(args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut args = args.peekable();
    if args.next_if(|arg| arg == "--review").is_some() {
        return parse_review(args).map(Some);
    }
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
                *slot = Some(next_name(&mut args, &arg)?);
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
    if options.review.is_empty() {
        browser.select_story(component, options.story.as_deref())?;
    } else {
        browser.start_review(
            options
                .review
                .iter()
                .map(|(group, story)| (group.as_str(), story.as_deref())),
        )?;
    }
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
    fn review_pairs_each_story_with_its_component() {
        let args = [
            "--review",
            "--component",
            "PR stack",
            "--component",
            "Git view",
            "--story",
            "Two commits compared",
        ];
        let options = parse(args.into_iter().map(str::to_owned)).unwrap().unwrap();
        assert_eq!(
            options.review,
            [
                ("PR stack".into(), None),
                ("Git view".into(), Some("Two commits compared".into()))
            ]
        );
        for invalid in [
            "--review",
            "--review --story A",
            "--review --component A --list",
            "--review --component A --component",
            "--review --component A --story B --story C",
            "--component A --component B",
        ] {
            assert!(
                parse(invalid.split_whitespace().map(str::to_owned)).is_err(),
                "{invalid}"
            );
        }
    }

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
