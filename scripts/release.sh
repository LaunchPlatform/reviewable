#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: release [version] [options]

Create, GPG-sign, locally verify, and push a Reviewable release tag.

Arguments:
  version          Semantic version to release (e.g. 0.1.0, 0.2.0-rc.1).
                   If omitted, prompts interactively.

Options:
  --bump           Update workspace manifests and Cargo.lock
                   to <version>, commit, and push before tagging.
  --no-bump        Skip updating Cargo.toml even if it differs from <version>.
  --allow-branch   Allow releasing from a branch other than master.
  --no-watch       Do not prompt to watch the GitHub Actions run after pushing.
  --dry-run        Run all checks and show planned actions without mutating git.
  -h, --help       Show this help message.
EOF
}

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"
# shellcheck source=gpg-sign-guard.sh
source "$repo_root/scripts/gpg-sign-guard.sh"

version=""
bump_mode="ask"
allow_branch="false"
watch_run="true"
dry_run="false"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --bump)
      bump_mode="yes"
      shift
      ;;
    --no-bump)
      bump_mode="no"
      shift
      ;;
    --allow-branch)
      allow_branch="true"
      shift
      ;;
    --no-watch)
      watch_run="false"
      shift
      ;;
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
      if [ -n "$version" ]; then
        echo "Unexpected extra argument: $1" >&2
        usage >&2
        exit 1
      fi
      version="$1"
      shift
      ;;
  esac
done

read_cargo_version() {
  python3 - <<'PY'
import tomllib
with open("Cargo.toml", "rb") as f:
    data = tomllib.load(f)
pkg = data.get("package", {})
ver = pkg.get("version")
if isinstance(ver, dict) and ver.get("workspace"):
    ver = data.get("workspace", {}).get("package", {}).get("version")
if not isinstance(ver, str) or not ver:
    raise SystemExit("Unable to read package version from Cargo.toml")
print(ver)
PY
}

read_pinned_fingerprint() {
  local fpr
  fpr="$(awk -F '"' '/ALLOWED_GPG_PRIMARY_FPR:/{print $2; exit}' .github/workflows/release.yml)"
  if [ -z "$fpr" ]; then
    echo "Could not read ALLOWED_GPG_PRIMARY_FPR from .github/workflows/release.yml" >&2
    exit 1
  fi
  printf '%s' "$fpr"
}

bump_manifest_version() {
  local file="$1"
  local new_version="$2"
  python3 - "$file" "$new_version" <<'PY'
import re
import sys

path, new_ver = sys.argv[1], sys.argv[2]
with open(path, "r", encoding="utf-8") as f:
    lines = f.readlines()

in_package = False
updated = False
out = []
for line in lines:
    stripped = line.strip()
    if stripped.startswith("[") and stripped.endswith("]"):
        in_package = stripped == "[package]"
    elif in_package and not updated and re.match(r'^version\s*=\s*"[^"]+"', stripped):
        line = re.sub(r'^(version\s*=\s*")[^"]+(")', rf'\g<1>{new_ver}\2', line, count=1)
        updated = True
    out.append(line)

if not updated:
    raise SystemExit(f"Could not find [package] version in {path}")

with open(path, "w", encoding="utf-8") as f:
    f.writelines(out)
PY
}

verify_signed_tag() {
  local tag="$1"
  local allowed_fpr="$2"
  local pubkey="$repo_root/.github/keys/release-signing-key.asc"

  local obj_type
  obj_type="$(git cat-file -t "refs/tags/${tag}")"
  if [ "$obj_type" != "tag" ]; then
    echo "Tag '${tag}' is '${obj_type}', expected annotated GPG-signed tag." >&2
    return 1
  fi

  local tag_header
  tag_header="$(git cat-file tag "refs/tags/${tag}" | awk '/^tag /{print $2; exit}')"
  if [ "$tag_header" != "$tag" ]; then
    echo "Signed tag object name '${tag_header}' does not match ref '${tag}'." >&2
    return 1
  fi

  local gnupg_home
  gnupg_home="$(mktemp -d)"
  chmod 700 "$gnupg_home"

  local rc=0
  (
    export GNUPGHOME="$gnupg_home"
    gpg --batch --quiet --import "$pubkey"
    local imported_fprs
    imported_fprs="$(gpg --batch --with-colons --list-keys | awk -F: '$1=="pub"{want=1; next} want && $1=="fpr"{print $10; want=0}')"
    if [ "$imported_fprs" != "$allowed_fpr" ]; then
      echo "Imported key fingerprint '${imported_fprs}' does not match pinned '${allowed_fpr}'." >&2
      exit 1
    fi
    printf '%s:6:\n' "$allowed_fpr" | gpg --batch --quiet --import-ownertrust
    local raw_status
    raw_status="$(git -c gpg.format=openpgp verify-tag --raw "refs/tags/${tag}" 2>&1)"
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
      echo "Tag '${tag}' failed local GPG verification against ${allowed_fpr}." >&2
      exit 1
    fi
  ) || rc=$?

  rm -rf "$gnupg_home"
  return "$rc"
}

release_manifests=(Cargo.toml reviewable-ai/Cargo.toml reviewable-model/Cargo.toml)
check_cargo_lock_versions() {
  python3 - "${release_manifests[@]}" <<'PY'
import sys
import tomllib

with open("Cargo.toml", "rb") as f:
    root = tomllib.load(f)
ws_version = root.get("workspace", {}).get("package", {}).get("version")

with open("Cargo.lock", "rb") as f:
    lock = tomllib.load(f)

lock_versions = {
    pkg["name"]: pkg["version"]
    for pkg in lock.get("package", [])
    if "source" not in pkg
}

for manifest in sys.argv[1:]:
    with open(manifest, "rb") as f:
        data = tomllib.load(f)
    pkg = data["package"]
    name = pkg["name"]
    ver = pkg["version"]
    if isinstance(ver, dict) and ver.get("workspace"):
        ver = ws_version
    locked = lock_versions.get(name)
    if locked != ver:
        raise SystemExit(
            f"Cargo.lock has {name} {locked!r} but {manifest} has {ver!r}. "
            "Run 'cargo update --workspace' and commit Cargo.lock before releasing."
        )
PY
}

cargo_version="$(read_cargo_version)"
allowed_fpr="$(read_pinned_fingerprint)"
latest_tag="$(git describe --tags --abbrev=0 2>/dev/null || true)"

if [ -z "$version" ]; then
  if [ ! -t 0 ]; then
    echo "Version argument is required when stdin is not a terminal." >&2
    usage >&2
    exit 1
  fi
  echo "Current Cargo.toml version: ${cargo_version}"
  echo "Latest git tag:             ${latest_tag:-<none>}"
  read -r -p "Version to release (e.g. ${cargo_version}): " version
fi

version="${version#v}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z][0-9A-Za-z.-]*)?$ ]] || [[ "$version" == *..* ]]; then
  echo "Invalid version '${version}'. Expected semver like 0.1.0 or 0.2.0-rc.1." >&2
  exit 1
fi

# 1. Pre-flight git checks
if [ -n "$(git status --porcelain)" ]; then
  echo "Working tree is not clean. Commit or stash changes before releasing." >&2
  git status --short >&2
  exit 1
fi

current_branch="$(git symbolic-ref --short -q HEAD || true)"
if [ "$allow_branch" != "true" ] && [ "$current_branch" != "master" ]; then
  echo "Releases must be cut from 'master' (currently on '${current_branch:-detached HEAD}'). Pass --allow-branch to override." >&2
  exit 1
fi

echo "Fetching origin..."
git fetch origin --tags
if [ "$current_branch" = "master" ]; then
  git fetch origin master
  local_sha="$(git rev-parse HEAD)"
  remote_sha="$(git rev-parse origin/master)"
  if [ "$local_sha" != "$remote_sha" ]; then
    echo "Local master (${local_sha:0:7}) does not match origin/master (${remote_sha:0:7}). Pull or push first." >&2
    exit 1
  fi
fi

if git ls-remote --exit-code --tags origin "refs/tags/${version}" "refs/tags/v${version}" >/dev/null 2>&1; then
  echo "Tag '${version}' (or 'v${version}') already exists on origin." >&2
  echo "  Actions: https://github.com/LaunchPlatform/reviewable/actions/workflows/release.yml" >&2
  echo "  Release: https://github.com/LaunchPlatform/reviewable/releases/tag/${version}" >&2
  echo "If the release is already published, run: sign-release ${version}" >&2
  exit 1
fi

if git rev-parse -q --verify "refs/tags/v${version}" >/dev/null; then
  echo "Tag 'v${version}' already exists locally (release tags omit the 'v' prefix)." >&2
  exit 1
fi

# 2. Pre-flight GPG checks
if ! command -v gpg >/dev/null 2>&1; then
  echo "gpg is required to sign release tags." >&2
  exit 1
fi

if [ ! -f "$repo_root/.github/keys/release-signing-key.asc" ]; then
  echo "Missing vendored release public key at .github/keys/release-signing-key.asc" >&2
  exit 1
fi

# 3. Optional Cargo.toml version bump
do_bump="false"
if [ "$cargo_version" != "$version" ]; then
  if [ "$bump_mode" = "yes" ]; then
    do_bump="true"
  elif [ "$bump_mode" = "no" ]; then
    do_bump="false"
  elif [ -t 0 ]; then
    echo "Cargo.toml version is '${cargo_version}', requested tag is '${version}'."
    read -r -p "Bump workspace manifests and Cargo.lock to ${version} first? [y/N]: " ans
    if [[ "$ans" =~ ^[Yy]$ ]]; then
      do_bump="true"
    fi
  fi
fi

if [ "$do_bump" != "true" ]; then
  check_cargo_lock_versions
fi

# Reuse an existing local tag on retry if it already points to HEAD and passes
# GPG verification against the pinned release key.
reuse_local_tag="false"
if git rev-parse -q --verify "refs/tags/${version}" >/dev/null; then
  head_full="$(git rev-parse HEAD)"
  tag_commit="$(git rev-parse "refs/tags/${version}^{commit}")"
  if [ "$tag_commit" != "$head_full" ]; then
    echo "Local tag '${version}' already exists and points to ${tag_commit:0:7}, not HEAD (${head_full:0:7})." >&2
    echo "Delete it with 'git tag -d ${version}' if you want to recreate it at HEAD." >&2
    exit 1
  fi
  if [ "$do_bump" = "true" ]; then
    echo "Local tag '${version}' already exists at HEAD, so cannot bump Cargo.toml to a new commit." >&2
    echo "Pass --no-bump to push the existing tag, or run 'git tag -d ${version}' first." >&2
    exit 1
  fi
  echo "Found existing local tag '${version}' at HEAD; verifying signature..."
  if ! verify_signed_tag "$version" "$allowed_fpr"; then
    echo "Existing local tag '${version}' failed GPG verification against ${allowed_fpr}." >&2
    echo "Delete it with 'git tag -d ${version}' and re-run." >&2
    exit 1
  fi
  reuse_local_tag="true"
fi

if [ "$reuse_local_tag" != "true" ]; then
  if ! gpg --batch --with-colons --list-secret-keys "$allowed_fpr" >/dev/null 2>&1; then
    echo "GPG secret key ${allowed_fpr} was not found in your local keyring." >&2
    echo "Make sure your signing key (or YubiKey) is available; check with 'gpg --list-secret-keys' or 'gpg --card-status'." >&2
    exit 1
  fi
fi

# 4. Show release summary
head_sha="$(git rev-parse --short=7 HEAD)"
head_subject="$(git log -1 --pretty=%s HEAD)"
prev_tag="$(git describe --tags --abbrev=0 --exclude="$version" 2>/dev/null || true)"
echo ""
echo "Release plan:"
echo "  Tag:          ${version}$([ "$reuse_local_tag" = "true" ] && printf ' (reusing verified local tag)')"
echo "  Branch:       ${current_branch:-detached}"
echo "  Commit:       ${head_sha} (${head_subject})"
echo "  Cargo.toml:   ${cargo_version}$([ "$do_bump" = "true" ] && printf ' -> %s (will commit & push)' "$version")"
echo "  Signing key:  ${allowed_fpr}"
echo ""
echo "Recent commits:"
if [ -n "$prev_tag" ]; then
  # Limit in git. A pipe to head exits 141 under pipefail and aborts the release.
  git --no-pager log --oneline -n 20 "${prev_tag}..HEAD"
else
  git --no-pager log --oneline -n 10
fi
echo ""

if [ "$dry_run" = "true" ]; then
  echo "[dry-run] Pre-flight checks passed. No files, commits, or tags were modified."
  exit 0
fi

if [ -t 0 ]; then
  if [ "$reuse_local_tag" = "true" ]; then
    prompt_msg="Push existing signed release tag '${version}'? [y/N]: "
  else
    prompt_msg="Sign and push release tag '${version}'? [y/N]: "
  fi
  read -r -p "$prompt_msg" confirm
  if [[ ! "$confirm" =~ ^[Yy]$ ]]; then
    echo "Aborted."
    exit 1
  fi
fi

if [ "$do_bump" = "true" ]; then
  bump_ok="false"
  rollback_bump() {
    if [ "$bump_ok" != "true" ]; then
      git checkout -- "${release_manifests[@]}" Cargo.lock >/dev/null 2>&1 || true
    fi
  }
  trap rollback_bump EXIT
  for manifest in "${release_manifests[@]}"; do
    bump_manifest_version "$manifest" "$version"
  done
  cargo update --workspace
  echo ""
  git --no-pager diff -- "${release_manifests[@]}" Cargo.lock
  echo ""
  git add "${release_manifests[@]}" Cargo.lock
  git commit -m "Bump version to ${version}"
  bump_ok="true"
  trap - EXIT
  git push origin "HEAD:${current_branch}"
fi

if [ "$reuse_local_tag" != "true" ]; then
  if [ -z "${GPG_TTY:-}" ] && tty -s; then
    GPG_TTY="$(tty)"
    export GPG_TTY
  fi

  gpg_sign_guard_prepare "$allowed_fpr"
  trap 'gpg_sign_guard_clear || true' EXIT
  echo "Creating GPG-signed annotated tag '${version}'..."
  git -c gpg.format=openpgp -c "user.signingkey=${allowed_fpr}" tag -s "$version" -m "Release ${version}"

  echo "Verifying tag signature against pinned release key..."
  if ! verify_signed_tag "$version" "$allowed_fpr"; then
    git tag -d "$version" >/dev/null 2>&1 || true
    echo "Removed unverified local tag '${version}'." >&2
    exit 1
  fi
  echo "Tag signature verified."
  gpg_sign_guard_clear
  trap - EXIT
fi

echo "Pushing tag '${version}' to origin..."
git push origin "refs/tags/${version}"

echo ""
echo "Release tag '${version}' pushed."
echo "  Actions: https://github.com/LaunchPlatform/reviewable/actions/workflows/release.yml"
echo "  Release: https://github.com/LaunchPlatform/reviewable/releases/tag/${version}"
echo ""
echo "If the 'release' environment has Required Reviewers enabled, approve the deployment once builds finish."

if [ "$watch_run" = "true" ] && command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
  if [ -t 0 ]; then
    read -r -p "Watch the GitHub Actions release workflow now? [Y/n]: " watch_ans
    if [[ ! "$watch_ans" =~ ^[Nn]$ ]]; then
      sleep 3
      run_id="$(gh run list --workflow release.yml --limit 5 --json databaseId,headBranch,status \
        --jq ".[] | select(.headBranch == \"${version}\") | .databaseId" | head -n 1 || true)"
      if [ -n "$run_id" ]; then
        gh run watch "$run_id"
      else
        echo "Workflow run has not appeared yet. Check with: gh run list --workflow release.yml"
      fi
    fi
  fi
fi
