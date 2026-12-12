#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 4 ]; then
  echo "Usage: $0 <binary> <version> <rpm-arch> <out-dir>" >&2
  exit 1
fi

binary="$(realpath "$1")"
raw_version="$2"
rpm_arch="$3"
mkdir -p "$4"
out_dir="$(realpath "$4")"

version="${raw_version#v}"
if [[ "$version" == *-* ]]; then
  rpm_version="${version%%-*}"
  suffix="${version#*-}"
  rpm_release="0.1.$(printf '%s' "$suffix" | sed -E 's/[^0-9A-Za-z._]/./g')"
else
  rpm_version="$version"
  rpm_release="1"
fi
rpm_version="$(printf '%s' "$rpm_version" | sed -E 's/[^0-9A-Za-z._]/./g')"
if [[ ! "$rpm_version" =~ ^[0-9] ]]; then
  rpm_version="0.0.0"
fi

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "${script_dir}/../.." && pwd)"

topdir="$(mktemp -d)"
trap 'rm -rf "$topdir"' EXIT

mkdir -p "${topdir}"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}

cat > "${topdir}/SPECS/reviewable.spec" <<EOF
%global debug_package %{nil}
%define _build_id_links none

Name:           reviewable
Version:        ${rpm_version}
Release:        ${rpm_release}
Summary:        Desktop app for reading a local Git diff
License:        MIT
URL:            https://github.com/LaunchPlatform/reviewable
ExclusiveArch:  ${rpm_arch}

%description
Reviewable is a local desktop application for reviewing Git diffs and
exploring code structure with Rust, egui, and Tree-sitter.

%install
install -D -m 0755 "${binary}" %{buildroot}/usr/bin/reviewable
install -D -m 0644 "${script_dir}/reviewable.desktop" %{buildroot}/usr/share/applications/reviewable.desktop
install -D -m 0644 "${repo_root}/LICENSE" %{buildroot}/usr/share/licenses/reviewable/LICENSE

%files
/usr/bin/reviewable
/usr/share/applications/reviewable.desktop
%license /usr/share/licenses/reviewable/LICENSE
EOF

rpmbuild -bb \
  --target "${rpm_arch}" \
  --define "_topdir ${topdir}" \
  "${topdir}/SPECS/reviewable.spec"

rpm_file="$(find "${topdir}/RPMS" -name '*.rpm' -type f | head -n 1)"
cp "$rpm_file" "${out_dir}/"
echo "Built ${out_dir}/$(basename "$rpm_file")"
