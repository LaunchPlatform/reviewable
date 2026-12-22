//! Join Podman's machine inventory to its managed connections. Neither the
//! default connection nor an arbitrary loopback URI establishes machine identity.
use super::{Runtime, exchange};
use serde_json::Value;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Machine {
    pub name: String,
    pub user: String,
    pub identity: String,
    pub uid: u32,
    pub uri: String,
}

const UNSUPPORTED: &str = "Cannot read Podman machine metadata. Check the Windows CLI installation (recommend Podman 6.2.0 or newer).";
const STOPPED: &str = "No running Podman machine. Start a local rootless machine.";
const UNVERIFIED: &str = "No verified local rootless connection for a running machine. Check podman system connection list.";
const ROOTFUL: &str =
    "Only rootful Podman connections found. Start a machine with a rootless connection.";

fn token(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn unique(entries: &[Value], name: &str) -> bool {
    entries
        .iter()
        .filter(|e| {
            e["Name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .count()
        == 1
}

fn verified(vm: &Value, machines: &[Value], entries: &[Value]) -> Option<Machine> {
    let name = vm["Name"].as_str()?;
    let user = vm["RemoteUsername"].as_str()?;
    let port = u16::try_from(vm["Port"].as_u64()?).ok()?;
    let identity = vm["IdentityPath"].as_str()?;
    if !token(name)
        || !token(user)
        || user.eq_ignore_ascii_case("root")
        || user.bytes().all(|b| b.is_ascii_digit())
        || port == 0
        || !unique(machines, name)
        || !unique(entries, name)
        || machines
            .iter()
            .filter(|m| m["Running"] == true && m["Port"] == port)
            .count()
            != 1
        || !identity
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        || !identity.get(1..)?.starts_with(":\\")
        || identity[3..].is_empty()
        || identity[3..].contains(['/', ':'])
        || identity.contains(['\0', '\r', '\n', '"'])
        || identity
            .split('\\')
            .any(|s| s.is_empty() || s == ".." || s == ".")
    {
        return None;
    }
    let entry = entries.iter().find(|e| e["Name"] == name)?;
    if entry["IsMachine"] != true || entry["Identity"] != identity {
        return None;
    }
    let uri = entry["URI"].as_str()?;
    let raw = uri
        .strip_prefix(&format!("ssh://{user}@127.0.0.1:{port}/run/user/"))?
        .strip_suffix("/podman/podman.sock")?;
    let uid = raw.parse::<u32>().ok()?;
    if uid == 0 || raw != uid.to_string() {
        return None;
    }
    Some(Machine {
        name: name.into(),
        user: user.into(),
        identity: identity.into(),
        uri: uri.into(),
        uid,
    })
}

fn eligible(machines: &[Value], entries: &[Value]) -> Result<Vec<Machine>, &'static str> {
    if !machines.iter().any(|m| m["Running"] == true) {
        return Err(if machines.iter().all(|m| m["Running"] == false) {
            STOPPED
        } else {
            UNSUPPORTED
        });
    }
    let mut result: Vec<_> = machines
        .iter()
        .filter(|m| m["Running"] == true && m["Starting"] != true)
        .filter_map(|m| verified(m, machines, entries))
        .collect();
    result.sort_by_key(|m| (m.name != "podman-machine-default", m.name.clone()));
    if !result.is_empty() {
        return Ok(result);
    }
    if !entries.is_empty()
        && entries.iter().all(|e| {
            e["URI"].as_str().is_some_and(|s| {
                s.starts_with("ssh://root@127.0.0.1:") && s.ends_with("/run/podman/podman.sock")
            })
        })
    {
        return Err(ROOTFUL);
    }
    Err(UNVERIFIED)
}

pub(super) fn list(
    runtime: &Runtime,
    cancel: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Vec<Machine>, &'static str> {
    let read = |args: &[&str]| {
        let bytes = exchange(
            runtime.base_command().args(args).args(["--format", "json"]),
            vec![],
            65536,
            8,
            cancel,
            log,
        )
        .ok_or(UNSUPPORTED)?;
        serde_json::from_slice::<Vec<Value>>(&bytes).map_err(|_| UNSUPPORTED)
    };
    eligible(
        &read(&["machine", "list"])?,
        &read(&["system", "connection", "list"])?,
    )
}

#[cfg(test)]
pub(super) fn fixture() -> Machine {
    Machine {
        name: "reviewable-test".into(),
        user: "user".into(),
        identity: r"C:\Users\dev\machine".into(),
        uid: 1000,
        uri: "ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn vm() -> Value {
        json!({"Name":"reviewable-test","Running":true,"RemoteUsername":"user","Port":53298,"IdentityPath":r"C:\Users\dev\machine"})
    }
    #[test]
    fn rootful_default_does_not_hide_running_alternative() {
        let entries = br#"[
          {"Name":"podman-machine-default-root","Default":true,"IsMachine":true,"URI":"ssh://root@127.0.0.1:50001/run/podman/podman.sock"},
          {"Name":"reviewable-test","IsMachine":true,"Identity":"C:\\Users\\dev\\machine","URI":"ssh://user@127.0.0.1:53298/run/user/1000/podman/podman.sock"}
        ]"#;
        let connections: Vec<Value> = serde_json::from_slice(entries).unwrap();
        assert_eq!(eligible(&[vm()], &connections), Ok(vec![fixture()]));
    }

    #[test]
    fn rejects_ambiguous_or_forged_machine_connections() {
        let mut m = vm();
        let c = json!({"Name":"reviewable-test","IsMachine":true,"Identity":fixture().identity,"URI":fixture().uri});
        let check =
            |m: &Value, c: &Value| eligible(std::slice::from_ref(m), std::slice::from_ref(c));
        assert!(eligible(&[vm(), vm()], std::slice::from_ref(&c)).is_err());
        assert!(eligible(&[vm()], &[c.clone(), c.clone()]).is_err());
        for (from, to) in [
            ("127.0.0.1", "example.com"),
            ("user@", "root@"),
            ("53298", "53298@other:22"),
            ("53298", "53299"),
            ("/1000/", "/0/"),
            ("/1000/", "/+1/"),
            ("podman.sock", "podman.sock?x"),
        ] {
            let mut bad = c.clone();
            bad["URI"] = fixture().uri.replace(from, to).into();
            assert_eq!(check(&m, &bad), Err(UNVERIFIED));
        }
        for bad in ["--help", "foo bar", "a/b", ";id", "$(id)", "a\nb", ""] {
            let mut other = c.clone();
            other["Name"] = bad.into();
            m["Name"] = bad.into();
            assert!(check(&m, &other).is_err());
        }
        for user in ["root", "0", "--help", "user name", "a;id", ""] {
            m = vm();
            m["RemoteUsername"] = user.into();
            let mut other = c.clone();
            other["URI"] = fixture().uri.replace("user@", &format!("{user}@")).into();
            assert!(check(&m, &other).is_err());
        }
        for path in [
            r"\\remote\key",
            r"C:\..\key",
            "-i",
            "C:/key",
            r"C:\key:stream",
        ] {
            let mut other = c.clone();
            other["Identity"] = path.into();
            m = vm();
            m["IdentityPath"] = path.into();
            assert!(check(&m, &other).is_err());
        }
        for field in ["Identity", "IsMachine", "Name", "URI"] {
            let mut bad = c.clone();
            bad[field] = Value::Null;
            assert!(check(&vm(), &bad).is_err());
        }
        assert_eq!(
            check(
                &vm(),
                &json!({"URI":"ssh://root@127.0.0.1:22/run/podman/podman.sock"})
            ),
            Err(ROOTFUL)
        );
        m["Running"] = false.into();
        assert_eq!(check(&m, &c), Err(STOPPED));
    }
}
