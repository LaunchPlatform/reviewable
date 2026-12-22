#!/bin/sh
# Only validated crates.io coordinates enter this stage. No project manifests,
# Cargo configuration, credentials, source code, or repository commands.
set -eu
if [ "$#" -eq 0 ]; then
    mkdir /tmp/vendor
    xargs -r -n3 -P6 sh /prepare.sh </crates
    exit
fi
name=$1
version=$2
id="$name-$version"
archive="/tmp/$id.crate"
dir="/tmp/vendor/$id"
curl -q --fail --silent --show-error --proto '=https' --max-time 90 --retry 2 \
    --max-filesize 67108864 --output "$archive" \
    "https://static.crates.io/crates/$name/$id.crate"
printf '%s  %s\n' "$3" "$archive" | sha256sum --check --status
mkdir "$dir"
tar --extract --gzip --file "$archive" --directory "$dir" --strip-components=1 --no-same-owner --no-same-permissions
test -z "$(find "$dir" ! -type f ! -type d -print -quit)"
test -f "$dir/Cargo.toml"
printf '{"files":{},"package":"%s"}\n' "$3" >"$dir/.cargo-checksum.json"
rm "$archive"
