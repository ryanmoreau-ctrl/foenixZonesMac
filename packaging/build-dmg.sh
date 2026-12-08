#!/bin/bash
# Build the installers for distribution, from the self-contained universal app:
#   dist/foenixZones-<version>.dmg   drag foenixZones onto the Applications link
#   dist/foenixZones-<version>.pkg   double-click macOS Installer package -> /Applications
# Both run on Apple Silicon and Intel Macs with macOS 11 or later.
#
# Environment (all optional; see build-app.sh for the rest):
#   SIGN_IDENTITY       "Developer ID Application: Name (TEAMID)" - signs the app
#   INSTALLER_IDENTITY  "Developer ID Installer: Name (TEAMID)"   - signs the .pkg
#   NOTARY_PROFILE      notarytool keychain profile (xcrun notarytool store-credentials ...);
#                       when set, the .dmg and .pkg are notarized and stapled.
# Without a Developer ID the installers work, but Gatekeeper warns on first open
# (right-click > Open, or System Settings > Privacy & Security > Open Anyway).
set -euo pipefail
cd "$(dirname "$0")/.."
export BUILD_DIR="${BUILD_DIR:-${TMPDIR:-/tmp}/foenixzones-build}"
bash packaging/build-app.sh

APP="$BUILD_DIR/foenixZones.app"
VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")"
DMG="dist/foenixZones-$VERSION.dmg"
PKG="dist/foenixZones-$VERSION.pkg"
OUT="$BUILD_DIR/out"
rm -rf "$OUT" && mkdir -p "$OUT"

notarize() {
    [ -n "${NOTARY_PROFILE:-}" ] || return 0
    echo "==> Notarizing $(basename "$1")"
    xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$1"
}

# --- DMG ----------------------------------------------------------------------------------
echo "==> Building DMG"
STAGE="$BUILD_DIR/dmg"
rm -rf "$STAGE" && mkdir -p "$STAGE"
ditto "$APP" "$STAGE/foenixZones.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "foenixZones $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO \
    -ov "$OUT/foenixZones.dmg" >/dev/null
if [ -n "${SIGN_IDENTITY:-}" ] && [ "$SIGN_IDENTITY" != "-" ]; then
    codesign --force --sign "$SIGN_IDENTITY" --timestamp "$OUT/foenixZones.dmg"
fi
notarize "$OUT/foenixZones.dmg"
rm -rf "$STAGE"

# --- PKG ----------------------------------------------------------------------------------
echo "==> Building PKG"
ROOT="$BUILD_DIR/pkgroot"
rm -rf "$ROOT" && mkdir -p "$ROOT/Applications"
ditto "$APP" "$ROOT/Applications/foenixZones.app"
pkgbuild --analyze --root "$ROOT" "$BUILD_DIR/components.plist" >/dev/null
# Always install to /Applications, even if another copy of the app exists elsewhere.
/usr/libexec/PlistBuddy -c 'Set :0:BundleIsRelocatable false' "$BUILD_DIR/components.plist"
pkgbuild --root "$ROOT" --component-plist "$BUILD_DIR/components.plist" \
    --identifier com.foenix.Zones.pkg --version "$VERSION" --install-location / \
    --scripts packaging/pkg-scripts "$BUILD_DIR/component.pkg" >/dev/null

cat > "$BUILD_DIR/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>foenixZones $VERSION</title>
    <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
    <domains enable_localSystem="true"/>
    <volume-check>
        <allowed-os-versions><os-version min="11.0"/></allowed-os-versions>
    </volume-check>
    <choices-outline><line choice="default"/></choices-outline>
    <choice id="default" title="foenixZones"><pkg-ref id="com.foenix.Zones.pkg"/></choice>
    <pkg-ref id="com.foenix.Zones.pkg" version="$VERSION" onConclusion="none">component.pkg</pkg-ref>
</installer-gui-script>
XML
PB=(productbuild --distribution "$BUILD_DIR/distribution.xml" --package-path "$BUILD_DIR")
if [ -n "${INSTALLER_IDENTITY:-}" ]; then
    PB+=(--sign "$INSTALLER_IDENTITY" --timestamp)
fi
"${PB[@]}" "$OUT/foenixZones.pkg" >/dev/null
notarize "$OUT/foenixZones.pkg"
rm -rf "$ROOT" "$BUILD_DIR/component.pkg" "$BUILD_DIR/components.plist" "$BUILD_DIR/distribution.xml"

cp "$OUT/foenixZones.dmg" "$DMG"
cp "$OUT/foenixZones.pkg" "$PKG"
echo "Built $DMG ($(du -h "$DMG" | cut -f1)) and $PKG ($(du -h "$PKG" | cut -f1))"
