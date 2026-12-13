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

fn run_gui(path: Option<String>) -> ExitCode {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Reviewable")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([880.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    match eframe::run_native(
        "Reviewable",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(reviewable::ui::ReviewApp::new_with_context(
                path,
                cc.egui_ctx.clone(),
            )))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            write_stderr(&format!("Reviewable failed to start: {err}"));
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
