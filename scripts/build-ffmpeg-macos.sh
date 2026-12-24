#!/bin/sh
# Builds the ffmpeg and ffprobe that ship inside Sajilo.app: LGPL only (no
# x264 or other GPL parts), static, linking nothing but macOS itself. Sajilo
# uses them for phone playback, seek previews, subtitle timing and speech to
# text. Usage: scripts/build-ffmpeg-macos.sh <output-dir>
set -eu

VERSION=8.1.4
SHA256=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac

out=$(mkdir -p "$1" && cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -fsSL "https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz" -o "$work/ffmpeg.tar.xz"
echo "$SHA256  $work/ffmpeg.tar.xz" | shasum -a 256 -c -
tar -xJf "$work/ffmpeg.tar.xz" -C "$work"
cd "$work/ffmpeg-$VERSION"

# --disable-autodetect keeps Homebrew libraries out, so the binaries run on
# any Mac; the system's VideoToolbox, AudioToolbox, zlib, bzip2 and iconv are
# turned back on (iconv needs -liconv named, or the link fails). Leaving
# out --enable-gpl and --enable-nonfree keeps it LGPL.
./configure \
  --prefix="$work/install" \
  --disable-autodetect \
  --enable-videotoolbox --enable-audiotoolbox \
  --enable-zlib --enable-bzlib --enable-iconv --extra-libs=-liconv \
  --enable-static --disable-shared \
  --disable-doc --disable-debug --disable-ffplay
make -j"$(sysctl -n hw.ncpu)"
make install

cp "$work/install/bin/ffmpeg" "$work/install/bin/ffprobe" "$out/"
cp LICENSE.md COPYING.LGPLv2.1 "$out/"
if "$out/ffmpeg" -hide_banner -buildconf | grep -q -- '--enable-gpl'; then
  echo "ffmpeg was built with GPL parts" >&2
  exit 1
fi
# Only system libraries may be linked.
if otool -L "$out/ffmpeg" "$out/ffprobe" | tail -n +2 | grep -v ':$' |
  grep -v -e '/usr/lib/' -e '/System/Library/'; then
  echo "ffmpeg links a library macOS does not have" >&2
  exit 1
fi
