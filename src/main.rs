//! Entry point for the Reviewable desktop application.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write as _;
use std::process::ExitCode;

use reviewable::cli;
use reviewable::cli::PathMembership;
use reviewable::cli::PathUpdate;
use reviewable::cli::StartupAction;

fn main() -> ExitCode {
    match cli::parse_startup_args(std::env::args().skip(1)) {
        StartupAction::LaunchGui { path } => run_gui(path),
        StartupAction::LaunchWithLog { path, file } => {
            let _capture = match reviewable::diagnostics::capture::start(&file) {
                Ok(guard) => guard,
                Err(error) => {
                    write_stderr(&format!(
                        "Could not start diagnostic log. Choose a new writable file. {error}"
                    ));
                    return ExitCode::FAILURE;
                }
            };
            write_stderr(&format!(
                "Writing Reviewable diagnostics to {}",
                file.display()
            ));
            run_gui(path)
        }
        StartupAction::LaunchDetached { path } => run_detached_gui(path.as_deref()),
        StartupAction::InstallCli => run_install_cli(),
        StartupAction::UninstallCli => run_uninstall_cli(),
        StartupAction::CliStatus => run_cli_status(),
        StartupAction::PrintHelp => {
            write_stdout(&cli::reviewable_help_text());
            ExitCode::SUCCESS
        }
        StartupAction::PrintVersion => {
            write_stdout(&cli::reviewable_version_text());
            ExitCode::SUCCESS
        }
        StartupAction::InvalidArg(message) => {
            write_stderr(&message);
            ExitCode::from(2)
        }
        _ => ExitCode::FAILURE,
    }
}

/// `REVIEWABLE_VIEWPORT=1920x1080` opens an undecorated window at that size.
///
/// The demo producer sets this so the capture matches the scene file. A normal
/// launch leaves the variable unset and keeps the 1280 by 800 window.
fn demo_viewport() -> Option<[f32; 2]> {
    let Ok(raw) = std::env::var("REVIEWABLE_VIEWPORT") else {
        return None;
    };
    parse_viewport(raw.trim())
}

/// Parses `WIDTHxHEIGHT`. Sizes under the window minimum are rejected.
fn parse_viewport(raw: &str) -> Option<[f32; 2]> {
    let (width, height) = raw.split_once('x')?;
    let width = width.parse::<f32>().ok()?;
    let height = height.parse::<f32>().ok()?;
    if !width.is_finite() || !height.is_finite() || width < 880.0 || height < 560.0 {
        return None;
    }
    Some([width, height])
}

fn run_gui(path: Option<String>) -> ExitCode {
    let diagnostics = reviewable::diagnostics::start();
    let demo = demo_viewport();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Reviewable")
        .with_inner_size(demo.unwrap_or([1280.0, 800.0]))
        .with_min_inner_size([880.0, 560.0])
        .with_drag_and_drop(true);
    if demo.is_some() {
        viewport = viewport
            .with_decorations(false)
            .with_position(egui::pos2(0.0, 0.0));
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let mut chat_store = reviewable::ui::ChatAndNoteStore::start()
        .inspect_err(|_| {
            write_stderr(
                "Chat and note history unavailable. Chats and notes will only last until exit.",
            );
        })
        .ok();
    if chat_store
        .as_ref()
        .is_some_and(|store| !store.saves_chats_and_notes())
    {
        write_stderr(
            "Another window owns chat and note history. AI model preferences are shared. Chats and notes in this window last until exit.",
        );
    }
    let mut context = None;
    let result = eframe::run_native(
        "Reviewable",
        native_options,
        Box::new(|cc| {
            if let Some(store) = &mut chat_store {
                store.install(&cc.egui_ctx);
            }
            context = Some(cc.egui_ctx.clone());
            Ok(Box::new(reviewable::ui::ReviewApp::new_with_context(
                path,
                cc.egui_ctx.clone(),
            )))
        }),
    );
    if let Some(ctx) = context {
        if let Some(store) = chat_store {
            store.finish(&ctx);
        }
        reviewable::ui::shutdown_cli_providers(&ctx);
    }
    reviewable::wait_for_pr_cleanup();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            diagnostics.startup_failed();
            write_stderr(match err {
                eframe::Error::Winit(_) | eframe::Error::WinitEventLoop(_) => {
                    "Reviewable could not open a window. Check the display configuration."
                }
                eframe::Error::AppCreation(_) => "Reviewable could not initialize the application.",
                eframe::Error::Wgpu(_) => "Reviewable could not initialize the graphics backend.",
            });
            ExitCode::FAILURE
        }
    }
}

fn run_detached_gui(path: Option<&str>) -> ExitCode {
    match cli::spawn_detached_gui(path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            write_stderr(&format!("Reviewable failed to launch: {err}"));
            ExitCode::FAILURE
        }
    }
}

fn run_install_cli() -> ExitCode {
    match cli::install() {
        Ok(outcome) => {
            write_stdout(&format!(
                "Installed '{}' at {} -> {}.",
                cli::COMMAND_NAME,
                outcome.install_path.display(),
                outcome.target.display()
            ));
            if outcome.updated_user_path == PathUpdate::AddedToUserPath {
                write_stdout(
                    "Added its folder to your User PATH. Open a new terminal to run 'revw'.",
                );
            } else if outcome.path_membership == PathMembership::MissingFromPath
                && let Some(hint) = cli::path_export_hint(&outcome.install_path)
            {
                write_stdout(&format!(
                    "Its folder is not on PATH yet. Add it to your shell profile:\n  {hint}"
                ));
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            write_stderr(&format!("Could not install '{}': {err}", cli::COMMAND_NAME));
            ExitCode::FAILURE
        }
    }
}

fn run_uninstall_cli() -> ExitCode {
    match cli::uninstall() {
        Ok(removed) => {
            write_stdout(&format!(
                "Removed '{}' from {}.",
                cli::COMMAND_NAME,
                removed.display()
            ));
            ExitCode::SUCCESS
        }
        Err(err) => {
            write_stderr(&format!(
                "Could not uninstall '{}': {err}",
                cli::COMMAND_NAME
            ));
            ExitCode::FAILURE
        }
    }
}

fn run_cli_status() -> ExitCode {
    match cli::inspect() {
        Ok(status) => {
            write_stdout(&cli::format_status_text(&status));
            ExitCode::SUCCESS
        }
        Err(err) => {
            write_stderr(&format!("Could not inspect '{}': {err}", cli::COMMAND_NAME));
            ExitCode::FAILURE
        }
    }
}

fn write_stdout(message: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
}

fn write_stderr(message: &str) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{message}");
}

#[cfg(test)]
mod tests {
    use super::parse_viewport;

    #[test]
    fn parse_viewport_accepts_a_demo_size_and_rejects_a_short_one() {
        let parsed = parse_viewport("1920x1080").expect("a 1920 by 1080 viewport should parse");
        let expected = [1920.0f32, 1080.0];
        assert_eq!(
            parsed[0].to_bits(),
            expected[0].to_bits(),
            "width should be 1920"
        );
        assert_eq!(
            parsed[1].to_bits(),
            expected[1].to_bits(),
            "height should be 1080"
        );
        assert_eq!(
            parse_viewport("100x100"),
            None,
            "a viewport under the window minimum should be rejected"
        );
        assert_eq!(
            parse_viewport("wide"),
            None,
            "a viewport without an x should be rejected"
        );
    }
}
