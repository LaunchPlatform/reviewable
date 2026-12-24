#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
arch="$(uname -m)"
binary="$tmp/reviewable"
dmg="$tmp/reviewable-0.3.0-macos-${arch}.dmg"

if [[ "$(uname -s)" == Darwin ]]; then
  # Give codesign a real Mach-O with a release-sized data section.
  echo 'char payload[64*1024*1024] = {1}; int main(void) { return payload[0]; }' |
    cc -x c - -o "$binary"
else
  # Model an undersized automatic image and a filesystem needing 16 MiB
  # beyond the payload. A fixed image size would fail on the larger input.
  export PATH="$tmp:$PATH"
  printf '#!/bin/sh\nuname -m\n' > "$tmp/lipo"
  printf '#!/bin/sh\nexit 0\n' > "$tmp/codesign"
  cat > "$tmp/hdiutil" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == create ]]
size=0
while (( $# > 1 )); do
  case "$1" in
    -size) size="${2%m}" ;;
    -srcfolder) staging="$2" ;;
  esac
  shift
done
bytes="$(wc -c < "$staging/Reviewable.app/Contents/MacOS/reviewable")"
if (( size * 1024 * 1024 < bytes + 16 * 1024 * 1024 )); then
  echo 'hdiutil: create failed - No space left on device' >&2
  exit 1
fi
touch "$1"
STUB
  chmod +x "$tmp"/{lipo,codesign,hdiutil}
  dd if=/dev/zero of="$binary" bs=1M count=80 status=none
fi

bash packaging/macos/build-dmg.sh "$binary" v0.3.0 "$arch" "$tmp"
[[ -f "$dmg" ]]
if [[ "$(uname -s)" == Darwin ]]; then
  mount="$tmp/mount"
  mkdir "$mount"
  hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$dmg"
  trap 'hdiutil detach "$mount" && rm -rf "$tmp"' EXIT
  codesign --verify --deep --strict "$mount/Reviewable.app"
  [[ -x "$mount/Reviewable.app/Contents/MacOS/reviewable" ]]
  [[ "$(readlink "$mount/Applications")" == /Applications ]]
fi
