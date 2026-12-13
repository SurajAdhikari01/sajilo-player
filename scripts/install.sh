#!/bin/sh
# Installs or updates Sajilo on macOS from the latest GitHub release:
#
#   curl -fsSL https://raw.githubusercontent.com/SurajAdhikari01/sajilo-player/main/scripts/install.sh | sh
#
# Files curl downloads aren't marked as "downloaded from the internet", so
# macOS opens Sajilo without the unidentified-developer prompt that a browser
# download of an un-notarized app gets.
set -eu

repo="SurajAdhikari01/sajilo-player"

if [ "$(uname -s)" != "Darwin" ]; then
    echo "This installer is for macOS."
    echo "Windows and Linux builds: https://github.com/$repo/releases/latest"
    exit 1
fi

case "$(uname -m)" in
    arm64) arch=arm64 ;;
    x86_64) arch=x86_64 ;;
    *) echo "Sajilo has no build for $(uname -m) Macs."; exit 1 ;;
esac

url=$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" \
    | grep -o "\"browser_download_url\": *\"[^\"]*-macos-$arch\.zip\"" \
    | head -n 1 \
    | sed 's/.*"\(https[^"]*\)"$/\1/')
if [ -z "$url" ]; then
    echo "The latest release has no build for this Mac ($arch) yet."
    echo "See https://github.com/$repo/releases"
    exit 1
fi

if pgrep -xq sajilo; then
    echo "Sajilo is running. Quit it (⌘Q), then run this again."
    exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Downloading $(basename "$url")..."
curl -fL --progress-bar "$url" -o "$tmp/sajilo.zip"
ditto -x -k "$tmp/sajilo.zip" "$tmp"

dest=/Applications
if [ ! -w "$dest" ]; then
    dest="$HOME/Applications"
    mkdir -p "$dest"
fi
rm -rf "$dest/Sajilo.app"
ditto "$tmp/Sajilo.app" "$dest/Sajilo.app"

echo "Sajilo is installed in $dest. Opening it now."
open "$dest/Sajilo.app"
