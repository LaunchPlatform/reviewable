//! Parse a GitHub owner and repository from a fetch URL.

use std::path::Path;

/// GitHub repository named by a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitHubRepo {
    pub(crate) owner: String,
    pub(crate) name: String,
}

/// GitHub repository for this checkout. Prefers `upstream` when that remote is GitHub.
pub(crate) fn github_repo_for_root(root: &Path) -> Option<GitHubRepo> {
    for name in ["upstream", "origin"] {
        if let Some(url) = remote_fetch_url(root, name)
            && let Some(repo) = parse_github_remote(&url)
        {
            return Some(repo);
        }
    }
    None
}

fn remote_fetch_url(root: &Path, name: &str) -> Option<String> {
    if let Ok(repo) = gix::open(root)
        && let Ok(remote) = repo.find_remote(name)
        && let Some(url) = remote.url(gix::remote::Direction::Fetch)
    {
        return Some(url.to_bstring().to_string());
    }
    let output = std::process::Command::new("git")
        .args(["remote", "get-url", name])
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let url = String::from_utf8(output.stdout).ok()?;
    let url = url.trim();
    (!url.is_empty()).then(|| url.to_owned())
}

/// `owner` and `name` when `url` is a github.com remote.
pub(crate) fn parse_github_remote(url: &str) -> Option<GitHubRepo> {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = github_path(trimmed)?;
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || name.is_empty() {
        return None;
    }
    if !is_github_name(owner) || !is_github_name(name) {
        return None;
    }
    Some(GitHubRepo {
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

fn github_path(url: &str) -> Option<&str> {
    const PREFIXES: &[&str] = &[
        "git@github.com:",
        "git@www.github.com:",
        "ssh://git@github.com/",
        "ssh://git@www.github.com/",
        "https://github.com/",
        "https://www.github.com/",
        "http://github.com/",
        "http://www.github.com/",
    ];
    PREFIXES.iter().find_map(|prefix| url.strip_prefix(prefix))
}

fn is_github_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::GitHubRepo;
    use super::parse_github_remote;

    #[test]
    fn reads_https_ssh_and_scp_github_urls() {
        let want = GitHubRepo {
            owner: "LaunchPlatform".to_owned(),
            name: "reviewable".to_owned(),
        };
        assert_eq!(
            parse_github_remote("https://github.com/LaunchPlatform/reviewable.git"),
            Some(want.clone())
        );
        assert_eq!(
            parse_github_remote("git@github.com:LaunchPlatform/reviewable.git"),
            Some(want.clone())
        );
        assert_eq!(
            parse_github_remote("ssh://git@github.com/LaunchPlatform/reviewable"),
            Some(want.clone())
        );
        assert_eq!(parse_github_remote("https://gitlab.com/a/b.git"), None);
        assert_eq!(parse_github_remote("https://notgithub.com/foo/bar"), None);
        assert_eq!(
            parse_github_remote("https://github.com.evil.example/foo/bar"),
            None
        );
        assert_eq!(
            parse_github_remote("https://www.github.com/LaunchPlatform/reviewable.git"),
            Some(want)
        );
    }
}
