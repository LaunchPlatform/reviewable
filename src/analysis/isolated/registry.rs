//! Only a canonical list of locked crates.io coordinates enters the networked
//! stage. The project itself is seen only by the offline runtime.
use std::collections::BTreeMap;
use std::fmt::Write;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
const INVALID: &str = "Invalid or unsupported Cargo.lock. Use a current Cargo lockfile.";
const PREPARE: &str = "FROM docker.io/library/rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07 AS reviewable_vendor
COPY --chown=65534:65534 prepare.sh crates /
USER 65534:65534
RUN sh /prepare.sh
";
const INSTALL: &str = "\nCOPY --from=reviewable_vendor /tmp/vendor/ /opt/reviewable-vendor/\n";

pub(super) fn coordinates(lock: &str) -> Result<String, &'static str> {
    let doc = toml_edit::Document::parse(lock).map_err(|_| INVALID)?;
    let packages = doc
        .get("package")
        .and_then(toml_edit::Item::as_array_of_tables)
        .ok_or(INVALID)?;
    let mut crates = BTreeMap::new();
    for package in packages {
        let Some(source) = package.get("source") else {
            continue;
        };
        if source.as_str() != Some(CRATES_IO) {
            return Err(
                "Isolated analysis only downloads locked crates.io packages. Git and private registries are unsupported.",
            );
        }
        let get = |field: &str| {
            package
                .get(field)
                .and_then(toml_edit::Item::as_str)
                .ok_or(INVALID)
        };
        let name = get("name")?;
        let version = get("version")?;
        let hash = get("checksum")?;
        if !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            || name.len() > 64
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || !version.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || version.len() > 96
            || !version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.'))
            || !super::digest(hash)
            || crates
                .insert(format!("{name}-{version}"), (name, version, hash))
                .is_some()
            || crates.len() > 2048
        {
            return Err(INVALID);
        }
    }
    let mut list = String::new();
    for (name, version, hash) in crates.into_values() {
        let _ = writeln!(list, "{name} {version} {hash}");
    }
    Ok(list)
}

pub(super) fn recipe(base: Vec<u8>, crates: &str) -> Vec<u8> {
    if crates.is_empty() {
        return base;
    }
    [PREPARE.as_bytes(), &base, INSTALL.as_bytes()].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_locked_public_coordinates_leave_the_snapshot() {
        let entry = |name: &str, version: &str, source: &str| {
            format!(
                "[[package]]\nname='{name}'\nversion='{version}'\nsource='{source}'\nchecksum='{}'\n",
                "a".repeat(64)
            )
        };
        let lock = format!(
            "[[package]]\nname='private'\nversion='1'\n{}",
            entry("lib_a", "1.0.0+meta", CRATES_IO)
        );
        assert_eq!(
            coordinates(&lock).unwrap(),
            format!("lib_a 1.0.0+meta {}\n", "a".repeat(64))
        );
        for invalid in [
            entry("../lib", "1", CRATES_IO),
            entry("lib", "1;echo", CRATES_IO),
            entry("lib", "1", "git+https://example.com"),
            entry("lib", "1", "registry+https://example.com"),
        ] {
            assert!(coordinates(&invalid).is_err());
        }
    }
}
