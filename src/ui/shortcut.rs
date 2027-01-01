//! The modifier name the window shows for a shortcut.
//!
//! A command chord is Ctrl on this machine or Cmd on a Mac. The label uses one
//! of those, never both.

/// The command modifier for the machine running the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CommandKey {
    /// Ctrl, on every system other than macOS.
    Ctrl,
    /// Cmd, on macOS.
    Cmd,
}

impl CommandKey {
    /// The modifier egui reports for this window.
    pub(in crate::ui) fn current(ctx: &egui::Context) -> Self {
        if ctx.os().is_mac() {
            Self::Cmd
        } else {
            Self::Ctrl
        }
    }

    /// `Ctrl` or `Cmd`.
    pub(in crate::ui) fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Cmd => "Cmd",
        }
    }

    pub(in crate::ui) fn open_project(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+O",
            Self::Cmd => "Cmd+O",
        }
    }

    pub(in crate::ui) fn reload_project(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+R",
            Self::Cmd => "Cmd+R",
        }
    }

    /// Find in the open file.
    pub(in crate::ui) fn find(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+F",
            Self::Cmd => "Cmd+F",
        }
    }

    /// Search across the repository.
    pub(in crate::ui) fn project_search(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+Shift+F",
            Self::Cmd => "Cmd+Shift+F",
        }
    }

    /// Open the settings tab.
    pub(in crate::ui) fn settings(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+,",
            Self::Cmd => "Cmd+,",
        }
    }

    /// Open the command panel on the file list.
    pub(in crate::ui) fn palette(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+P",
            Self::Cmd => "Cmd+P",
        }
    }

    /// Open the selected file or diff in a new tab.
    pub(in crate::ui) fn new_tab(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+Enter",
            Self::Cmd => "Cmd+Enter",
        }
    }

    /// Close the current tab.
    pub(in crate::ui) fn close_tab(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl+W",
            Self::Cmd => "Cmd+W",
        }
    }

    /// Toggle Zen mode. Alt+Z is the same on every system. The other chord uses this machine's command key.
    pub(in crate::ui) fn zen_toggle(self) -> &'static str {
        match self {
            Self::Ctrl => "Alt+Z or Ctrl+Shift+Z",
            Self::Cmd => "Alt+Z or Cmd+Shift+Z",
        }
    }

    /// Empty inspection pane: how to underline a name and jump to it.
    pub(in crate::ui) fn hold_to_jump(self) -> &'static str {
        match self {
            Self::Ctrl => {
                "Hover an identifier. Hold Ctrl to underline the symbol under the pointer, then click to jump."
            }
            Self::Cmd => {
                "Hover an identifier. Hold Cmd to underline the symbol under the pointer, then click to jump."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CommandKey;

    #[test]
    fn each_label_names_one_command_key() {
        for label in labels(CommandKey::Ctrl) {
            assert!(!label.contains("Cmd"), "{label}");
        }
        for label in labels(CommandKey::Cmd) {
            assert!(!label.contains("Ctrl"), "{label}");
        }
    }

    fn labels(key: CommandKey) -> [&'static str; 8] {
        [
            key.name(),
            key.find(),
            key.project_search(),
            key.palette(),
            key.new_tab(),
            key.close_tab(),
            key.zen_toggle(),
            key.hold_to_jump(),
        ]
    }
}
