use super::{Result, check, client::Transport};
use serde::Deserialize;
use std::sync::atomic::AtomicBool;

#[derive(Deserialize)]
struct Installations {
    installations: Vec<Installation>,
}
#[derive(Deserialize)]
struct Installation {
    id: u64,
    account: Owner,
    suspended_at: Option<String>,
}
#[derive(Deserialize)]
struct Owner {
    login: String,
    avatar_url: Option<String>,
}
#[derive(Deserialize)]
struct Repositories {
    repositories: Vec<Repository>,
}
#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

pub(crate) struct Access {
    pub owner: String,
    pub avatar_url: Option<String>,
    pub repos: Vec<String>,
}

pub(super) fn list(api: &impl Transport, token: &str, cancel: &AtomicBool) -> Result<Vec<Access>> {
    let mut access = Vec::new();
    for page in 1.. {
        check(cancel)?;
        let batch: Installations = api.get(
            &format!("/user/installations?per_page=100&page={page}"),
            token,
        )?;
        let last = batch.installations.len() < 100;
        for install in batch.installations {
            if install.suspended_at.is_some() {
                continue;
            }
            let mut repos = Vec::new();
            for n in 1.. {
                check(cancel)?;
                let path = format!(
                    "/user/installations/{}/repositories?per_page=100&page={n}",
                    install.id
                );
                let result: Repositories = api.get(&path, token)?;
                let done = result.repositories.len() < 100;
                repos.extend(result.repositories.into_iter().map(|repo| repo.full_name));
                if done {
                    break;
                }
            }
            repos.sort_unstable();
            access.push(Access {
                owner: install.account.login,
                avatar_url: install.account.avatar_url,
                repos,
            });
        }
        if last {
            break;
        }
    }
    Ok(access)
}
