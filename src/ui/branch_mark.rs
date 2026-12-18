//! Remote and GitHub marks for a branch name.
//!
//! The git layer reports the fetch host. This module only chooses the icon.

use crate::git::RemoteTip;

/// How a branch name is drawn in the picker and on a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum BranchMark {
    Local,
    /// Remote-tracking branch whose fetch host is not GitHub.
    Remote,
    /// Remote-tracking branch whose fetch host is GitHub.
    GitHub,
}

impl BranchMark {
    pub(in crate::ui) fn of(name: &str, tips: &[RemoteTip]) -> Self {
        match tips.iter().find(|tip| tip.name == name) {
            Some(tip) if is_github_host(&tip.host) => Self::GitHub,
            Some(_) => Self::Remote,
            None => Self::Local,
        }
    }

    fn icon_name(self) -> Option<&'static str> {
        match self {
            Self::Local => None,
            Self::Remote => Some("cloud"),
            Self::GitHub => Some("github-logo"),
        }
    }

    pub(in crate::ui) fn hover(self) -> Option<&'static str> {
        match self {
            Self::Local => None,
            Self::Remote => Some("Remote branch"),
            Self::GitHub => Some("GitHub remote"),
        }
    }
}

/// Phosphor glyph for `mark`, sized for the row that draws it.
pub(in crate::ui) fn branch_icon(mark: BranchMark, size: f32) -> Option<(char, egui::FontId)> {
    let name = mark.icon_name()?;
    let (glyph, mut font) = super::kit::phosphor_icon(name)?;
    font.size = size;
    Some((glyph, font))
}

fn is_github_host(host: &str) -> bool {
    // gitoxide keeps an empty port on the host (`github.com:`) for Git compatibility.
    let host = host
        .trim()
        .trim_end_matches(['.', ':'])
        .to_ascii_lowercase();
    host == "github.com" || host.ends_with(".github.com")
}

#[cfg(test)]
mod tests {
    use super::BranchMark;
    use super::is_github_host;
    use crate::git::RemoteTip;

    fn tip(name: &str, host: &str) -> RemoteTip {
        RemoteTip {
            name: name.to_owned(),
            host: host.to_owned(),
        }
    }

    #[test]
    fn github_hosts_use_the_github_mark_and_other_remotes_stay_remote() {
        assert!(is_github_host("github.com"));
        assert!(is_github_host("WWW.GitHub.com."));
        assert!(is_github_host("ssh.github.com"));
        assert!(is_github_host("github.com:"));
        assert!(is_github_host("ssh.github.com:"));
        assert!(!is_github_host("gitlab.com"));
        assert!(!is_github_host("github.com.evil.test"));
        assert!(!is_github_host(""));

        let tips = vec![
            tip("origin/main", "github.com"),
            tip("origin/empty-port", "github.com:"),
            tip("upstream/topic", "gitlab.com"),
            tip("refs/remotes/origin/topic", "github.com"),
        ];
        assert_eq!(BranchMark::of("origin/main", &tips), BranchMark::GitHub);
        assert_eq!(
            BranchMark::of("origin/empty-port", &tips),
            BranchMark::GitHub
        );
        assert_eq!(BranchMark::of("upstream/topic", &tips), BranchMark::Remote);
        assert_eq!(
            BranchMark::of("refs/remotes/origin/topic", &tips),
            BranchMark::GitHub
        );
        assert_eq!(BranchMark::of("origin/topic", &tips), BranchMark::Local);
        assert_eq!(BranchMark::of("main", &tips), BranchMark::Local);
        assert!(super::branch_icon(BranchMark::GitHub, 12.0).is_some());
        assert!(super::branch_icon(BranchMark::Remote, 12.0).is_some());
        assert!(super::branch_icon(BranchMark::Local, 12.0).is_none());
    }
}
