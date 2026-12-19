//! Parse a GitHub owner and repository from a fetch URL.

use std::path::Path;

/// GitHub repository named by a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitHubRepo {
    pub(crate) owner: String,
    pub(crate) name: String,
}

/// Fetch URL of `origin`, using gitoxide and then the `git` binary.
pub(crate) fn origin_fetch_url(root: &Path) -> Option<String> {
    if let Ok(repo) = gix::open(root)
        && let Ok(remote) = repo.find_remote("origin")
        && let Some(url) = remote.url(gix::remote::Direction::Fetch)
    {
        return Some(url.to_bstring().to_string());
    }
    let output = std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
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
    let path = if let Some(rest) = trimmed.strip_prefix("git@github.com:") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("ssh://git@github.com/") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("http://github.com/") {
        rest
    } else {
        let host_at = trimmed.find("github.com")?;
        let after = &trimmed[host_at + "github.com".len()..];
        after.strip_prefix([':', '/'])?
    };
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
            Some(want)
        );
        assert_eq!(parse_github_remote("https://gitlab.com/a/b.git"), None);
    }
}
