#!/usr/bin/env bash
# Write the in-app updater's manifest (`latest.json`) for one release.
#
#   packaging/updater-json.sh <version> <dir-with-signatures> > latest.json
#
# The directory holds the minisign signatures the app builds wrote next to their
# updater bundles, under the stable names the release workflow gives them:
#   Yardmaster-macOS-universal.app.tar.gz.sig
#   Yardmaster-Windows-x64-setup.exe.sig
#   Yardmaster-Linux-x86_64.AppImage.sig
# Each URL points at the stable-name asset of release v<version>. The app asks for
# `releases/latest/download/latest.json`, which GitHub serves only from the newest
# published release that is not a pre-release, so a draft never reaches anyone.
# A `.deb` copy finds the AppImage entry, sees the new version, and opens the release
# page instead of installing (app/src-tauri/src/updater.rs).
# PUB_DATE (RFC 3339) defaults to now in UTC.
set -euo pipefail

version="${1:?usage: packaging/updater-json.sh <version> <dir>}"
dir="${2:?usage: packaging/updater-json.sh <version> <dir>}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]]; then
  echo "updater-json.sh: not a semver version: $version" >&2
  exit 1
fi
pub_date="${PUB_DATE:-$(date -u +%Y-%m-%dT%H:%M:%SZ)}"
base="https://github.com/bartan34/yardmaster/releases/download/v$version"

# sig <stable bundle name>: the signature's text, which must exist and be non-empty.
sig() {
  local file="$dir/$1.sig"
  if ! [ -s "$file" ]; then
    echo "updater-json.sh: missing signature $file" >&2
    exit 1
  fi
  tr -d '\r\n' < "$file"
}

mac="$(sig Yardmaster-macOS-universal.app.tar.gz)"
win="$(sig Yardmaster-Windows-x64-setup.exe)"
linux="$(sig Yardmaster-Linux-x86_64.AppImage)"

jq -n \
  --arg version "$version" \
  --arg notes "Release notes: https://github.com/bartan34/yardmaster/releases/tag/v$version" \
  --arg pub_date "$pub_date" \
  --arg mac_url "$base/Yardmaster-macOS-universal.app.tar.gz" --arg mac "$mac" \
  --arg win_url "$base/Yardmaster-Windows-x64-setup.exe" --arg win "$win" \
  --arg linux_url "$base/Yardmaster-Linux-x86_64.AppImage" --arg linux "$linux" \
  '{
    version: $version,
    notes: $notes,
    pub_date: $pub_date,
    platforms: {
      "darwin-aarch64": {signature: $mac, url: $mac_url},
      "darwin-x86_64": {signature: $mac, url: $mac_url},
      "darwin-aarch64-app": {signature: $mac, url: $mac_url},
      "darwin-x86_64-app": {signature: $mac, url: $mac_url},
      "windows-x86_64": {signature: $win, url: $win_url},
      "windows-x86_64-nsis": {signature: $win, url: $win_url},
      "linux-x86_64": {signature: $linux, url: $linux_url},
      "linux-x86_64-appimage": {signature: $linux, url: $linux_url}
    }
  }'
