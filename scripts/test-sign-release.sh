#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# A checkout without a usable gh host must still target the release repository.
bin="$(mktemp -d)"
trap 'rm -rf "$bin"' EXIT
export PATH="$bin:$PATH"
unset GH_REPO
cat > "$bin/gpg" <<'GPG'
#!/usr/bin/env bash
[[ "$*" == *--list-secret-keys* ]]
GPG
cat > "$bin/gh" <<'GH'
#!/usr/bin/env bash
[[ "$1 $2 $3" == "release download 0.2.0" ]] || exit 1
if [[ " $* " != *" --repo github.com/LaunchPlatform/reviewable "* ]]; then
  echo "could not find any host configuration" >&2
  exit 1
fi
echo "authentication required" >&2
exit 1
GH
chmod +x "$bin/gh" "$bin/gpg"
if output="$(bash scripts/sign-release.sh 0.2.0 --dry-run 2>&1)"; then
  exit 1
fi
echo "$output"
grep -q 'authentication required' <<<"$output"
grep -q 'gh auth login' <<<"$output"
