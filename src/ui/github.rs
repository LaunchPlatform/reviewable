//! Account page. Only display data reaches widgets.
use super::kit::{icon, section_size};
use crate::github::{Access, Error, Persistence};

#[derive(Default)]
pub(super) struct View {
    pub login: Option<String>,
    pub avatar_url: Option<String>,
    pub avatars: std::collections::HashMap<String, egui::TextureHandle>,
    pub code: Option<String>,
    pub access: Option<Vec<Access>>,
    pub persistence: Persistence,
    pub error: Option<Error>,
    pub busy: Option<std::time::Instant>,
    pub signing_in: bool,
    pub retry_sign_in: bool,
    pub link_error: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum Event {
    Cancel,
    SignIn,
    Restore,
    Refresh,
    Disconnect,
    Verify,
    Install,
    Manage,
    Revoke,
}

impl View {
    pub(super) fn has_network_error(&self) -> bool {
        self.error == Some(Error::Network)
    }

    pub(super) fn retry_action(&self) -> Option<Event> {
        if !self.has_network_error() {
            return None;
        }
        // Only an interrupted device sign-in needs a new authorization.
        // Restore and Commit already loaded a session before contacting GitHub.
        // Refresh rechecks the profile and repository access with that session.
        Some(if self.retry_sign_in {
            Event::SignIn
        } else {
            Event::Refresh
        })
    }
}

pub(super) fn show(ui: &mut egui::Ui, state: &View) -> Option<Event> {
    let mut event = None;
    super::kit::internal_page(ui, crate::shell::InternalPage::GitHub, |ui| {
        account(ui, state, &mut event);
    });
    event
}

#[derive(Clone, Copy)]
enum ActionStyle {
    Primary,
    Secondary,
}
#[derive(Clone, Copy)]
enum Identity {
    Account,
    Owner,
}
fn button(ui: &mut egui::Ui, symbol: &str, label: &str, style: ActionStyle) -> egui::Response {
    let foreground = |text: egui::RichText| match style {
        ActionStyle::Primary => text.color(egui::Color32::WHITE),
        ActionStyle::Secondary => text,
    };
    let mut button = egui::Button::new(foreground(egui::RichText::new(label)));
    if let Some((glyph, font)) = super::kit::phosphor_icon(symbol) {
        button = button.left_text(foreground(
            egui::RichText::new(glyph.to_string()).font(font),
        ));
    }
    if matches!(style, ActionStyle::Primary) {
        button = button.min_size(egui::vec2(0., 38.)).corner_radius(6.);
        ui.add(super::kit::filled_button(
            button.wrap(),
            egui::Color32::from_rgb(91, 73, 190),
        ))
    } else {
        ui.add(super::kit::animated(button.wrap()))
    }
}

fn identity(ui: &mut egui::Ui, state: &View, login: &str, url: Option<&String>, kind: Identity) {
    let personal = matches!(kind, Identity::Account);
    let size = if personal { 32. } else { 24. };
    if let Some(texture) = url.and_then(|key| state.avatars.get(key)) {
        ui.add(egui::Image::new((texture.id(), egui::Vec2::splat(size))).corner_radius(size / 2.));
    } else {
        icon(ui, "user-circle", size);
    }
    let label = if personal {
        format!("@{login}")
    } else {
        login.to_owned()
    };
    ui.hyperlink_to(
        egui::RichText::new(label).strong().size(if personal {
            section_size(ui)
        } else {
            section_size(ui) - 2.
        }),
        format!("https://github.com/{login}"),
    );
}

fn account(ui: &mut egui::Ui, state: &View, event: &mut Option<Event>) {
    let status = match (&state.login, state.signing_in, state.busy) {
        _ if state.has_network_error() => "Network error".to_owned(),
        (Some(_), _, _) => "Connected".to_owned(),
        (None, true, _) => "Signing in".to_owned(),
        (None, false, Some(_)) => "Checking connection".to_owned(),
        _ => "Not connected".to_owned(),
    };
    ui.horizontal_wrapped(|ui| {
        let symbol = if state.has_network_error() {
            "wifi-slash"
        } else if state.login.is_some() {
            "check-circle"
        } else if state.busy.is_some() {
            "clock"
        } else {
            "plugs"
        };
        icon(ui, symbol, 18.);
        ui.strong(egui::RichText::new(status).size(section_size(ui)));
    });
    if let Some(login) = &state.login {
        ui.horizontal_wrapped(|ui| {
            identity(
                ui,
                state,
                login,
                state.avatar_url.as_ref(),
                Identity::Account,
            );
        });
    }
    if let Some(error) = &state.error {
        ui.colored_label(ui.visuals().warn_fg_color, error.to_string());
    }
    if let Some(url) = &state.link_error {
        ui.label("Could not launch your browser. Open this address manually.");
        ui.monospace(url);
    }
    if let Some(code) = &state.code {
        ui.label("Enter this code only at github.com/login/device. Never share it.");
        ui.label(egui::RichText::new(code).monospace().size(22.));
        if button(
            ui,
            "copy",
            "Copy code and open GitHub",
            ActionStyle::Primary,
        )
        .clicked()
        {
            ui.ctx().copy_text(code.clone());
            *event = Some(Event::Verify);
        }
        ui.label("Waiting for GitHub authorization…");
    } else if state.login.is_some() {
        if state.persistence != Persistence::Saved {
            ui.label("Session only. Your keyring is unavailable.");
        }
        if let Some(access) = &state.access {
            repositories(ui, state, access);
        }
    } else if state.busy.is_none() && !state.has_network_error() {
        ui.label("Connect GitHub on this computer. You can choose repositories after signing in.");
        if state.persistence == Persistence::Unavailable {
            ui.label("Sign in for this session only, or unlock your keyring.");
            if button(ui, "key", "Retry keyring", ActionStyle::Secondary).clicked() {
                *event = Some(Event::Restore);
            }
        }
    }
    if let Some(start) = state.busy {
        let delay = super::app::PROGRESS_SHOW_DELAY.saturating_sub(start.elapsed());
        if delay.is_zero() {
            ui.spinner();
        } else {
            ui.ctx().request_repaint_after(delay);
        }
    } else {
        actions(ui, state, event);
    }
    if state.signing_in && button(ui, "x", "Cancel sign-in", ActionStyle::Secondary).clicked() {
        *event = Some(Event::Cancel);
    }
}

fn repositories(ui: &mut egui::Ui, state: &View, access: &[Access]) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        icon(ui, "git-branch", 18.);
        ui.strong(egui::RichText::new("Repository access").size(section_size(ui)));
    });
    if access.iter().all(|a| a.repos.is_empty()) {
        ui.label("No repositories available. Select repositories on GitHub or ask your organization owner to approve access, then refresh.");
    }
    for installation in access {
        ui.horizontal_wrapped(|ui| {
            identity(
                ui,
                state,
                &installation.owner,
                installation.avatar_url.as_ref(),
                Identity::Owner,
            );
        });
        for repo in &installation.repos {
            ui.hyperlink_to(repo, format!("https://github.com/{repo}"));
        }
    }
}

fn actions(ui: &mut egui::Ui, state: &View, event: &mut Option<Event>) {
    if state.error == Some(Error::Removal)
        && button(
            ui,
            "trash",
            "Retry credential removal",
            ActionStyle::Secondary,
        )
        .clicked()
    {
        *event = Some(Event::Disconnect);
    }
    if let Some(retry) = state.retry_action() {
        if button(ui, "arrows-clockwise", "Retry", ActionStyle::Primary).clicked() {
            *event = Some(retry);
        }
    } else if state.login.is_none() {
        if button(
            ui,
            "github-logo",
            "Continue with GitHub",
            ActionStyle::Primary,
        )
        .clicked()
        {
            *event = Some(Event::SignIn);
        }
    } else {
        ui.horizontal_wrapped(|ui| {
            if button(
                ui,
                "folder-plus",
                "Select repositories",
                ActionStyle::Secondary,
            )
            .clicked()
            {
                *event = Some(Event::Install);
            }
            if button(ui, "gear", "Manage access", ActionStyle::Secondary).clicked() {
                *event = Some(Event::Manage);
            }
            if button(
                ui,
                "arrows-clockwise",
                "Refresh access",
                ActionStyle::Secondary,
            )
            .clicked()
            {
                *event = Some(Event::Refresh);
            }
        });
    }
    if state.login.is_some()
        || matches!(
            state.error,
            Some(Error::Expired | Error::Network | Error::Restricted)
        )
    {
        ui.separator();
        ui.label("Disconnect removes credentials from this computer. Revoke access separately on GitHub.");
        ui.horizontal_wrapped(|ui| {
            if button(ui, "sign-out", "Disconnect GitHub", ActionStyle::Secondary).clicked() {
                *event = Some(Event::Disconnect);
            }
            if button(
                ui,
                "arrow-square-out",
                "Review authorizations",
                ActionStyle::Secondary,
            )
            .clicked()
            {
                *event = Some(Event::Revoke);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{View, show};
    use crate::github::Access;

    #[test]
    fn page_actions_fit_standard_desktop_rows() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        crate::ui::appearance::apply_style(&ctx, &crate::settings::UserSettings::default(), &[]);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::kit::internal_page(ui, crate::shell::InternalPage::GitHub, |ui| {
                let primary = super::button(
                    ui,
                    "github-logo",
                    "Continue with GitHub",
                    super::ActionStyle::Primary,
                )
                .rect;
                let secondary =
                    super::button(ui, "gear", "Manage access", super::ActionStyle::Secondary).rect;
                assert!(
                    (36.0..=40.0).contains(&primary.height()) && primary.width() <= 220.,
                    "{primary:?}"
                );
                assert!((30.0..=34.0).contains(&secondary.height()), "{secondary:?}");
                assert!((8.0..=12.0).contains(&(secondary.top() - primary.bottom())));
            });
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn reauthorization_keeps_the_logo_close_to_the_label() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        crate::ui::appearance::apply_style(&ctx, &crate::settings::UserSettings::default(), &[]);
        let state = View {
            error: Some(super::Error::Expired),
            ..View::default()
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = show(ui, &state);
        });
        output.textures_delta.clear();
        let mut text = output.shapes.iter().filter_map(|shape| {
            let egui::Shape::Text(t) = &shape.shape else {
                return None;
            };
            Some((t.galley.text(), t.galley.rect.translate(t.pos.to_vec2())))
        });
        let (_, label) = text
            .clone()
            .find(|(s, _)| *s == "Continue with GitHub")
            .unwrap();
        let logo = crate::ui::kit::phosphor_icon("github-logo")
            .unwrap()
            .0
            .to_string();
        let (_, icon) = text
            .find(|(s, rect)| *s == logo && rect.y_range().contains(label.center().y))
            .unwrap();
        let gap = label.left() - icon.right();
        assert!((0.0..=12.0).contains(&gap), "sign-in icon gap was {gap}");
    }

    #[test]
    fn repositories_fit_above_actions_in_a_short_window() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let state = View {
            login: Some("octocat".into()),
            access: Some(vec![Access {
                owner: "example".into(),
                avatar_url: None,
                repos: vec!["example/first".into(), "example/last".into()],
            }]),
            ..View::default()
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(820., 600.),
                )),
                ..Default::default()
            },
            |ui| {
                let _ = show(ui, &state);
            },
        );
        output.textures_delta.clear();
        let bounds = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Text(t) = &shape.shape
                        && t.galley.text() == label
                    {
                        let rect = t.galley.rect.translate(t.pos.to_vec2());
                        assert!(
                            shape.clip_rect.contains_rect(rect),
                            "{label} clipped by {:?}",
                            shape.clip_rect
                        );
                        return Some(rect);
                    }
                    None
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        assert!(bounds("example/last").bottom() < bounds("Select repositories").top());
    }

    #[test]
    fn github_page_has_readable_controls_at_narrow_and_wide_widths() {
        for width in [300., 720.] {
            for state in [
                View::default(),
                View {
                    login: Some("octocat".into()),
                    access: Some(vec![Access {
                        avatar_url: None,
                        owner: "example".into(),
                        repos: vec!["example/reviewable".into()],
                    }]),
                    ..View::default()
                },
                View {
                    code: Some("ABCD-EFGH".into()),
                    signing_in: true,
                    busy: Some(std::time::Instant::now()),
                    ..View::default()
                },
            ] {
                let ctx = egui::Context::default();
                crate::ui::kit::install_fonts(&ctx);
                crate::ui::appearance::apply_style(
                    &ctx,
                    &crate::settings::UserSettings::default(),
                    &[],
                );
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 950.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let _ = show(ui, &state);
                    },
                );
                output.textures_delta.clear();
                let logo = crate::ui::kit::phosphor_icon("github-logo")
                    .unwrap()
                    .0
                    .to_string();
                let mut has_logo = false;
                let mut has_action_icon = false;
                let symbol = if state.login.is_some() {
                    "folder-plus"
                } else if state.code.is_some() {
                    "copy"
                } else {
                    "github-logo"
                };
                let action_icon = crate::ui::kit::phosphor_icon(symbol).unwrap().0.to_string();
                let mut title = false;
                let mut button = false;
                for clipped in &output.shapes {
                    if let egui::Shape::Text(text) = &clipped.shape {
                        let label = text.galley.text();
                        assert_ne!(label, "Reviewable", "the heading should identify the page");
                        has_logo |= label == logo;
                        has_action_icon |= label == action_icon;
                        assert!(!label.contains("Local review works offline"));
                        let bounds = text.galley.rect.translate(text.pos.to_vec2());
                        assert!(
                            bounds.right() <= width && bounds.left() >= 0.,
                            "{label} overflows {width}: {bounds:?}"
                        );
                        match label {
                            "GitHub connection" => {
                                title = (21.0..=23.0)
                                    .contains(&text.galley.job.sections[0].format.font_id.size);
                            }
                            "Continue with GitHub" | "Select repositories" | "Cancel sign-in" => {
                                button = (12.0..=14.0)
                                    .contains(&text.galley.job.sections[0].format.font_id.size);
                            }
                            _ => {}
                        }
                    }
                }
                assert!(
                    title && button && has_logo && has_action_icon,
                    "expected a compact title and standard interface text at {width}"
                );
            }
        }
    }
}
