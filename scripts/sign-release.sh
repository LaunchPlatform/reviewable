#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: sign-release <tag> [--dry-run]

Download SHA256SUMS.txt from a GitHub Release, detach-sign it locally with the
pinned GPG release key, verify the signature, and upload SHA256SUMS.txt.asc.

Uses the GitHub push URL of origin. Set GH_REPO to override.

Options:
  --dry-run   Download, sign, and verify locally without uploading to GitHub.
  -h, --help  Show this help message.
EOF
}

tag=""
dry_run="false"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      dry_run="true"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
    *)
      if [ -n "$tag" ]; then
        echo "Unexpected extra argument: $1" >&2
        usage >&2
        exit 1
      fi
      tag="$1"
      shift
      ;;
  esac
done

if [ -z "$tag" ]; then
  usage >&2
  exit 1
fi

for cmd in git gpg gh; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Required tool '${cmd}' is not installed." >&2
    exit 1
  fi
done

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"
# shellcheck source=gpg-sign-guard.sh
source "$repo_root/scripts/gpg-sign-guard.sh"

allowed_fpr="$(awk -F '"' '/ALLOWED_GPG_PRIMARY_FPR:/{print $2; exit}' .github/workflows/release.yml)"
if [ -z "$allowed_fpr" ]; then
  echo "Could not read ALLOWED_GPG_PRIMARY_FPR from .github/workflows/release.yml" >&2
  exit 1
fi

if ! gpg --batch --with-colons --list-secret-keys "$allowed_fpr" >/dev/null 2>&1; then
  echo "GPG secret key ${allowed_fpr} was not found in your local keyring." >&2
  exit 1
fi

tmp="$(mktemp -d)"
trap 'gpg_sign_guard_clear || true; rm -rf "$tmp"' EXIT

# Match the destination of the tag pushed by release.sh, including on forks.
repo="${GH_REPO:-}"
if [ -z "$repo" ]; then
  origin="$(git remote get-url --push origin 2>/dev/null || true)"
  if [[ "$origin" =~ ^(https://github\.com/|git@github\.com:|ssh://git@github\.com/)([a-zA-Z0-9_-]+/[a-zA-Z0-9_.-]+)/?$ ]]; then
    repo="github.com/${BASH_REMATCH[2]%.git}"
  else
    echo "Cannot determine the GitHub repository from origin. Set GH_REPO to HOST/OWNER/REPO." >&2
    exit 1
  fi
fi
echo "Downloading SHA256SUMS.txt from ${repo} release '${tag}'..."
if ! gh release download "$tag" --repo "$repo" --pattern SHA256SUMS.txt --dir "$tmp"; then
  echo "Check access to ${repo} with 'gh auth status' and run 'gh auth login' if needed." >&2
  exit 1
fi

echo ""
echo "SHA256SUMS.txt for release '${tag}':"
cat "$tmp/SHA256SUMS.txt"
echo ""

if [ -t 0 ]; then
  read -r -p "Sign SHA256SUMS.txt with key ${allowed_fpr}? [y/N]: " confirm
  if [[ ! "$confirm" =~ ^[Yy]$ ]]; then
    echo "Aborted."
    exit 1
  fi
fi

if [ -z "${GPG_TTY:-}" ] && tty -s; then
  GPG_TTY="$(tty)"
  export GPG_TTY
fi

gpg_sign_guard_prepare "$allowed_fpr"
gpg --detach-sign --armor --local-user "$allowed_fpr" \
  --output "$tmp/SHA256SUMS.txt.asc" \
  "$tmp/SHA256SUMS.txt"
gpg_sign_guard_clear

# Verify signature in an isolated keyring containing only the pinned release key.
gnupg_home="$(mktemp -d)"
chmod 700 "$gnupg_home"
verify_rc=0
(
  export GNUPGHOME="$gnupg_home"
  gpg --batch --quiet --import "$repo_root/.github/keys/release-signing-key.asc"
  printf '%s:6:\n' "$allowed_fpr" | gpg --batch --quiet --import-ownertrust
  raw_status="$(gpg --batch --status-fd 1 --verify "$tmp/SHA256SUMS.txt.asc" "$tmp/SHA256SUMS.txt" 2>&1)"
  if ! printf '%s\n' "$raw_status" | awk -v fpr="$allowed_fpr" '
    $1 == "[GNUPG:]" && $2 == "GOODSIG" { good = 1 }
    $1 == "[GNUPG:]" && $2 == "TRUST_ULTIMATE" { trusted = 1 }
    $1 == "[GNUPG:]" && $2 == "VALIDSIG" {
      primary = (NF >= 12 ? $12 : $3)
      if (primary == fpr) valid = 1
    }
    END { exit !(good && trusted && valid) }
  '; then
    printf '%s\n' "$raw_status" >&2
    exit 1
  fi
) || verify_rc=$?
rm -rf "$gnupg_home"

if [ "$verify_rc" -ne 0 ]; then
  echo "Failed to verify SHA256SUMS.txt.asc against ${allowed_fpr}." >&2
  exit 1
fi

echo "Verified SHA256SUMS.txt.asc."

if [ "$dry_run" = "true" ]; then
  echo "[dry-run] Skipping upload of SHA256SUMS.txt.asc."
  exit 0
fi

gh release upload "$tag" --repo "$repo" "$tmp/SHA256SUMS.txt.asc" --clobber
echo "Uploaded SHA256SUMS.txt.asc to release '${tag}'."
