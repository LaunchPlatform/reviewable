#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "Usage: $0 <binary> <version> <arch> <out-dir>" >&2
  exit 1
fi

binary="$1"
raw_version="$2"
arch="$3"
out_dir="$4"

version="${raw_version#v}"
bundle_version="$(printf '%s' "$version" | grep -oE '^[0-9]+\.[0-9]+\.[0-9]+' || true)"
if [ -z "$bundle_version" ]; then
  bundle_version="0.0.0"
fi

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/../.." && pwd)"

staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
chmod 0755 "$staging"

app_dir="${staging}/Reviewable.app"
mkdir -p "${app_dir}/Contents/MacOS" "${app_dir}/Contents/Resources"

install -m 0755 "$binary" "${app_dir}/Contents/MacOS/reviewable"
install -m 0644 "${repo_root}/LICENSE" "${app_dir}/Contents/Resources/LICENSE"

cat > "${app_dir}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Reviewable</string>
    <key>CFBundleExecutable</key>
    <string>reviewable</string>
    <key>CFBundleIdentifier</key>
    <string>io.launchplatform.reviewable</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Reviewable</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundleVersion</key>
    <string>${bundle_version}</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
</dict>
</plist>
EOF

codesign --force --deep --sign - "$app_dir"
codesign --verify --deep --strict "$app_dir"

ln -s /Applications "${staging}/Applications"

mkdir -p "$out_dir"
out_file="${out_dir}/reviewable-${version}-macos-${arch}.dmg"
rm -f "$out_file"

# Retry hdiutil create to handle transient Spotlight busy errors on macOS runners.
for attempt in 1 2 3; do
  if hdiutil create \
    -volname "Reviewable ${version}" \
    -srcfolder "$staging" \
    -ov \
    -format UDZO \
    "$out_file"; then
    echo "Built ${out_file}"
    exit 0
  fi
  echo "hdiutil create failed on attempt ${attempt}, retrying..." >&2
  sleep 2
done

echo "hdiutil create failed after 3 attempts" >&2
exit 1
