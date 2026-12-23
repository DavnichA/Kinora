#!/usr/bin/env bash
# Builds Kinora.app and a drag-to-Applications .dmg.
# Usage: packaging/macos/build-dmg.sh [rust-target-triple]
#   e.g. packaging/macos/build-dmg.sh aarch64-apple-darwin
#
# Needs Homebrew's mpv and ffmpeg for the same architecture (`brew install mpv`); both are copied
# into the app, so the result runs on Macs without Homebrew.
set -euo pipefail
cd "$(dirname "$0")/../.."

TARGET="${1:-}"
VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')"
if [[ -n "$TARGET" ]]; then
  cargo build --release --target "$TARGET"
  BIN="target/$TARGET/release/kinora"
  ARCH="${TARGET%%-*}"
  [[ "$ARCH" == "aarch64" ]] && ARCH="arm64"
else
  cargo build --release
  BIN="target/release/kinora"
  ARCH="$(uname -m)"
fi

OUT="dist"
APP="$OUT/Kinora.app"
rm -rf "$APP" "$OUT/staging"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$OUT/staging"

cp "$BIN" "$APP/Contents/MacOS/kinora"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"

PREFIX="$(brew --prefix)"
MIN_MACOS="$(python3 packaging/macos/bundle_libs.py "$APP" "$PREFIX/lib/libmpv.2.dylib" "$PREFIX/bin/ffmpeg")"
echo "Bundled libraries need macOS $MIN_MACOS or newer"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Kinora</string>
  <key>CFBundleDisplayName</key><string>Kinora</string>
  <key>CFBundleIdentifier</key><string>com.davnicha.kinora</string>
  <key>CFBundleExecutable</key><string>kinora</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>${MIN_MACOS}</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.video</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Kinora looks for TVs on your network and streams the video you choose to them.</string>
  <key>NSBonjourServices</key>
  <array><string>_googlecast._tcp</string></array>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Video file</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>mkv</string>
        <string>mp4</string>
        <string>m4v</string>
        <string>mov</string>
        <string>webm</string>
        <string>avi</string>
        <string>ts</string>
        <string>m2ts</string>
        <string>mts</string>
        <string>mpg</string>
        <string>mpeg</string>
        <string>vob</string>
        <string>wmv</string>
        <string>asf</string>
        <string>flv</string>
        <string>ogv</string>
        <string>3gp</string>
        <string>mxf</string>
        <string>divx</string>
        <string>rmvb</string>
        <string>hevc</string>
      </array>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.movie</string>
        <string>public.mpeg-4</string>
        <string>com.apple.quicktime-movie</string>
        <string>public.avi</string>
        <string>org.matroska.mkv</string>
        <string>org.webmproject.webm</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Ad-hoc signature: required for the app to run on Apple Silicon.
# (Without an Apple Developer ID the app is not notarized, see README.)
codesign --force --sign - "$APP"

cp -R "$APP" "$OUT/staging/"
ln -s /Applications "$OUT/staging/Applications"
DMG="$OUT/Kinora-${VERSION}-macos-${ARCH}.dmg"
rm -f "$DMG"
hdiutil create -volname "Kinora" -srcfolder "$OUT/staging" -ov -format UDZO "$DMG" >/dev/null
rm -rf "$OUT/staging"
echo "Built $DMG"
