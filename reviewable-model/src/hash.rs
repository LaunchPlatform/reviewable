//! Git blob ids. The cache key is this id plus the grammar, not the path.

use sha1::Digest as _;

/// Git object hash algorithm used to compute blob identifiers.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectHash {
    /// Legacy 160-bit SHA-1 object id.
    Sha1,
    /// 256-bit SHA-256 object id.
    Sha256,
}

/// Computes the lowercase hexadecimal Git blob object id for `bytes`.
pub fn blob_id(bytes: &[u8], hash: ObjectHash) -> String {
    let header = format!("blob {}\0", bytes.len());
    match hash {
        ObjectHash::Sha1 => digest_sha1(header.as_bytes(), bytes),
        ObjectHash::Sha256 => digest_sha256(header.as_bytes(), bytes),
    }
}

/// Identity of a worktree scan: the sorted path and blob id pairs.
pub fn content_key(entries: &[(String, String)]) -> String {
    let mut pairs = entries.to_vec();
    pairs.sort();
    let mut hasher = sha1::Sha1::new();
    for (path, blob) in &pairs {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(blob.as_bytes());
        hasher.update([0]);
    }
    hex(&hasher.finalize())
}

fn digest_sha1(header: &[u8], bytes: &[u8]) -> String {
    let mut hasher = sha1::Sha1::new();
    hasher.update(header);
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn digest_sha256(header: &[u8], bytes: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(header);
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0xf)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::ObjectHash;
    use super::blob_id;
    use super::content_key;

    #[test]
    fn blob_id_matches_git_hash_object_and_edits_change_it() {
        let bytes = b"fn parse() {}\n";
        let sha1 = blob_id(bytes, ObjectHash::Sha1);
        let sha256 = blob_id(bytes, ObjectHash::Sha256);
        assert_ne!(sha1, sha256);
        assert_eq!(sha1.len(), 40);
        assert_eq!(sha256.len(), 64);
        assert_ne!(sha1, blob_id(b"fn parse() { }\n", ObjectHash::Sha1));
        let git = Command::new("git")
            .args(["hash-object", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn();
        let Ok(mut child) = git else {
            return;
        };
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            let _ = stdin.write_all(bytes);
        }
        drop(child.stdin.take());
        let Ok(output) = child.wait_with_output() else {
            return;
        };
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            assert_eq!(text.trim(), sha1);
        }
    }

    #[test]
    fn content_key_changes_when_one_blob_changes_and_ignores_order() {
        let left = content_key(&[
            ("src/a.rs".to_owned(), "aaa".to_owned()),
            ("src/b.rs".to_owned(), "bbb".to_owned()),
        ]);
        let swapped = content_key(&[
            ("src/b.rs".to_owned(), "bbb".to_owned()),
            ("src/a.rs".to_owned(), "aaa".to_owned()),
        ]);
        let edited = content_key(&[
            ("src/a.rs".to_owned(), "ccc".to_owned()),
            ("src/b.rs".to_owned(), "bbb".to_owned()),
        ]);
        assert_eq!(left, swapped);
        assert_ne!(left, edited);
    }
}
