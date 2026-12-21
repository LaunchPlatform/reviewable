#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# A fork must never overwrite the upstream signature for a matching tag.
bin="$(mktemp -d)"
trap 'rm -rf "$bin"' EXIT
export PATH="$bin:$PATH" calls="$bin/calls"
unset GH_REPO
cat > "$bin/git" <<'GIT'
#!/usr/bin/env bash
case "$1" in
  rev-parse) pwd ;;
  remote) echo "$origin" ;;
  *) exit 1 ;;
esac
GIT
cat > "$bin/gpg" <<'GPG'
#!/usr/bin/env bash
case " $* " in
  *" --verify "*)
    echo "[GNUPG:] GOODSIG test"
    echo "[GNUPG:] VALIDSIG A57616E62A499B512EDA662E0FC8D7008588874B"
    echo "[GNUPG:] TRUST_ULTIMATE" ;;
  *" --import-ownertrust "*) cat >/dev/null ;;
esac
GPG
cat > "$bin/gh" <<'GH'
#!/usr/bin/env bash
set -eu
[[ "$1" == release && "$3" == 0.2.0 ]]
action="$2"
shift 3
while (( $# )); do
  case "$1" in
    --repo) repo="$2"; shift ;;
    --dir) dir="$2"; shift ;;
  esac
  shift
done
if [[ -z "${repo:-}" ]]; then
  echo "could not find any host configuration" >&2
  exit 1
fi
echo "$action $repo" >> "$calls"
if [[ "$action" == download ]]; then
  if [[ -n "${fail_download:-}" ]]; then
    echo "authentication required" >&2
    exit 1
  fi
  echo checksum > "$dir/SHA256SUMS.txt"
fi
GH
chmod +x "$bin/git" "$bin/gh" "$bin/gpg"

check_target() {
  : > "$calls"
  bash scripts/sign-release.sh 0.2.0 </dev/null
  diff -u <(printf 'download %s\nupload %s\n' "$1" "$1") "$calls"
}
export origin=git@github.com:fork/reviewable.git
check_target github.com/fork/reviewable
origin=https://github.com/LaunchPlatform/reviewable.git
check_target github.com/LaunchPlatform/reviewable
GH_REPO=other/project check_target other/project

: > "$calls"
if output="$(fail_download=1 bash scripts/sign-release.sh 0.2.0 --dry-run 2>&1)"; then
  exit 1
fi
grep -q 'authentication required' <<<"$output"
grep -q 'gh auth login' <<<"$output"
[[ "$(cat "$calls")" == 'download github.com/LaunchPlatform/reviewable' ]]

# An unrecognized SSH alias must not silently select an upstream repository.
: > "$calls"
if output="$(origin=git@alias:fork/reviewable.git bash scripts/sign-release.sh 0.2.0 </dev/null 2>&1)"; then
  exit 1
fi
grep -q GH_REPO <<<"$output"
[[ ! -s "$calls" ]]
