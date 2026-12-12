#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "Usage: $0 <binary> <version> <deb-arch> <out-dir>" >&2
  exit 1
fi

binary="$1"
raw_version="$2"
deb_arch="$3"
out_dir="$4"

# Normalize version for Debian policy: strip leading v, turn first prerelease '-' into '~',
# strip disallowed characters (including ':'), collapse repeated dots, and trim edge dots.
version="${raw_version#v}"
deb_version="$(printf '%s' "$version" | sed -E 's/-/~/; s/[^0-9A-Za-z.+~]/./g; s/\.+/./g; s/^\.//; s/\.$//')"
if [ -z "$deb_version" ]; then
  deb_version="0.0.0"
elif [[ ! "$deb_version" =~ ^[0-9] ]]; then
  deb_version="0.0.0~${deb_version}"
fi

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/../.." && pwd)"

staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
chmod 0755 "$staging"

mkdir -p \
  "${staging}/DEBIAN" \
  "${staging}/usr/bin" \
  "${staging}/usr/share/applications" \
  "${staging}/usr/share/doc/reviewable"

install -m 0755 "$binary" "${staging}/usr/bin/reviewable"
install -m 0644 "${script_dir}/reviewable.desktop" "${staging}/usr/share/applications/reviewable.desktop"

{
  cat "${repo_root}/LICENSE"
  printf '\n---\n\n'
  cat "${repo_root}/assets/icons/seti/NOTICE"
} > "${staging}/usr/share/doc/reviewable/copyright"
chmod 0644 "${staging}/usr/share/doc/reviewable/copyright"

installed_size="$(du -sk "${staging}/usr" | awk '{print $1}')"

cat > "${staging}/DEBIAN/control" <<EOF
Package: reviewable
Version: ${deb_version}
Section: devel
Priority: optional
Architecture: ${deb_arch}
Installed-Size: ${installed_size}
Maintainer: Launch Platform LLC <hello@launchplatform.com>
Homepage: https://github.com/LaunchPlatform/reviewable
Depends: libc6, libgcc-s1, libxkbcommon0, libgl1 | libegl1, libx11-6 | libwayland-client0
Recommends: libwayland-egl1, libx11-xcb1, libxcursor1, libxi6, libxkbcommon-x11-0, libfontconfig1
Description: Desktop app for reading a local Git diff
 Reviewable is a local desktop application for reviewing Git diffs and
 exploring code structure with Rust, egui, and Tree-sitter.
EOF

mkdir -p "$out_dir"
out_file="${out_dir}/reviewable_${deb_version}_${deb_arch}.deb"
dpkg-deb --root-owner-group --build "$staging" "$out_file"
echo "Built ${out_file}"
