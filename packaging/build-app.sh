#!/bin/bash
# Build foenixZones.app (in $BUILD_DIR): a self-contained, universal (Apple Silicon + Intel) menu-bar
# app. It carries its own Python runtime and PyObjC inside Contents/Frameworks, so it runs
# on any Mac with macOS 11 or later, with nothing else installed.
#
# Build requirements (build machine only):
#   * the python.org "universal2" Python installer (https://www.python.org/downloads/macos/),
#     which installs /Library/Frameworks/Python.framework. Homebrew/pyenv Pythons are
#     single-architecture and are rejected.
#   * Xcode command line tools (clang, codesign, lipo, install_name_tool)
#   * internet access to download the PyObjC wheels (or a pip cache that has them)
#
# Environment:
#   PYTHON        python.org framework python3 to bundle (default: newest in /Library/Frameworks)
#   SIGN_IDENTITY "Developer ID Application: ..." to sign for distribution (default: ad-hoc "-")
#   PYOBJC_VERSION  PyObjC version to bundle (default 12.2)
#   BUILD_DIR     work directory (default $TMPDIR/foenixzones-build). It must not be inside
#                 Dropbox/iCloud: their extended attributes break code signing.
set -euo pipefail
cd "$(dirname "$0")/.."

MIN_MACOS=11.0
ARCHS="arm64 x86_64"
PYOBJC_VERSION="${PYOBJC_VERSION:-12.2}"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"

if [ -z "${PYTHON:-}" ]; then
    PYTHON="/Library/Frameworks/Python.framework/Versions/Current/bin/python3"
fi
PY="$("$PYTHON" -c 'import sys; print(sys.executable)')"
PYVER="$("$PY" -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
FW_SRC="$("$PY" -c 'import sys; print(sys.base_prefix)')"   # .../Python.framework/Versions/X.Y
if [ ! -f "$FW_SRC/Python" ] || [ "$(basename "$(dirname "$(dirname "$FW_SRC")")")" != "Python.framework" ]; then
    echo "error: $PY is not a framework build of Python." >&2
    echo "Install the universal2 Python from https://www.python.org/downloads/macos/ and set PYTHON to it." >&2
    exit 1
fi
for a in $ARCHS; do
    lipo -archs "$FW_SRC/Python" | tr ' ' '\n' | grep -qx "$a" || {
        echo "error: $FW_SRC/Python lacks $a - use the python.org universal2 installer." >&2; exit 1; }
done
VERSION="$("$PY" -c 'import foenixzones; print(foenixzones.__version__)')"

BUILD_DIR="${BUILD_DIR:-${TMPDIR:-/tmp}/foenixzones-build}"
APP="$BUILD_DIR/foenixZones.app"
SRC="$PWD"
mkdir -p "$BUILD_DIR" dist
FW="$APP/Contents/Frameworks/Python.framework"
FWV="$FW/Versions/$PYVER"
LIB="$FWV/lib/python$PYVER"
echo "==> Bundling Python $PYVER from $FW_SRC"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$FWV/lib" "$FWV/Resources"

# --- Python runtime: shared library, bundled OpenSSL etc., standard library ------------
cp "$FW_SRC/Python" "$FWV/Python"
chmod u+w "$FWV/Python"
for f in "$FW_SRC"/lib/*.dylib; do
    [ -L "$f" ] && continue
    case "$(basename "$f")" in libpython*) continue ;; esac
    cp "$f" "$FWV/lib/"
done
rsync -a \
    --exclude '__pycache__' --exclude 'site-packages' --exclude 'test' --exclude 'tests' \
    --exclude 'idlelib' --exclude 'tkinter' --exclude 'turtledemo' --exclude 'turtle.py' \
    --exclude 'ensurepip' --exclude 'lib2to3' --exclude 'pydoc_data' \
    --exclude '_tkinter*.so' --exclude '_test*.so' --exclude '_xxtest*.so' --exclude 'xx*.so' \
    --exclude 'config-*/libpython*.a' --exclude 'config-*/python.o' \
    "$FW_SRC/lib/python$PYVER/" "$LIB/"
mkdir -p "$LIB/site-packages"
sed -e "s/<string>org.python.python<\/string>/<string>com.foenix.Zones.Python<\/string>/" \
    "$FW_SRC/Resources/Info.plist" > "$FWV/Resources/Info.plist"
ln -s "$PYVER" "$FW/Versions/Current"
ln -s Versions/Current/Python "$FW/Python"
ln -s Versions/Current/Resources "$FW/Resources"

# --- PyObjC: universal2 wheels only, so both architectures are covered -----------------
echo "==> Installing PyObjC $PYOBJC_VERSION (universal2)"
"$PY" -m pip install --quiet --disable-pip-version-check --no-compile \
    --target "$LIB/site-packages" --only-binary=:all: \
    --platform "macosx_${MIN_MACOS/./_}_universal2" --implementation cp \
    --python-version "$PYVER" \
    "pyobjc-core==$PYOBJC_VERSION" "pyobjc-framework-Cocoa==$PYOBJC_VERSION" \
    "pyobjc-framework-Quartz==$PYOBJC_VERSION" "pyobjc-framework-ApplicationServices==$PYOBJC_VERSION"
rm -rf "$LIB/site-packages/bin"

# --- The app itself ----------------------------------------------------------------------
cp -R foenixzones bin "$APP/Contents/Resources/"
find "$APP" -name __pycache__ -type d -prune -exec rm -rf {} +

echo "==> Compiling universal launcher"
clang -O2 -o "$APP/Contents/MacOS/foenixZones" packaging/launcher.c \
    $(for a in $ARCHS; do printf -- '-arch %s ' "$a"; done) \
    -mmacosx-version-min=$MIN_MACOS -DPY_VERSION_DIR="\"$PYVER\"" \
    -I"$FW_SRC/include/python$PYVER" "$FW_SRC/Python"
chmod +x "$APP/Contents/MacOS/foenixZones"

echo "==> Relocating libraries into the bundle"
"$PY" -I packaging/relocate.py "$APP" "$FW_SRC" "$PYVER" $ARCHS

# Precompile bytecode (the bundle is read-only once signed). unchecked-hash .pyc files do
# not depend on file timestamps, which copying / unpacking the DMG may change.
"$PY" -I -m compileall -q -j0 --invalidation-mode unchecked-hash \
    "$LIB" "$APP/Contents/Resources/foenixzones" >/dev/null

# --- Icon ---------------------------------------------------------------------------------
TMP="$(mktemp -d)"
if qlmanage -t -s 1024 -o "$TMP" data/foenixzones.svg >/dev/null 2>&1 && [ -f "$TMP/foenixzones.svg.png" ]; then
    mkdir -p "$TMP/icon.iconset"
    for s in 16 32 128 256 512; do
        sips -z $s $s "$TMP/foenixzones.svg.png" --out "$TMP/icon.iconset/icon_${s}x${s}.png" >/dev/null
        sips -z $((s*2)) $((s*2)) "$TMP/foenixzones.svg.png" --out "$TMP/icon.iconset/icon_${s}x${s}@2x.png" >/dev/null
    done
    iconutil -c icns "$TMP/icon.iconset" -o "$APP/Contents/Resources/foenixZones.icns" || true
fi
rm -rf "$TMP"

cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>foenixZones</string>
    <key>CFBundleDisplayName</key><string>foenixZones</string>
    <key>CFBundleIdentifier</key><string>com.foenix.Zones</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleExecutable</key><string>foenixZones</string>
    <key>CFBundleIconFile</key><string>foenixZones</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>$MIN_MACOS</string>
    <key>LSArchitecturePriority</key><array><string>arm64</string><string>x86_64</string></array>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PL

# --- Code signing (inside out) ------------------------------------------------------------
xattr -cr "$APP"
echo "==> Signing ($([ "$SIGN_IDENTITY" = - ] && echo ad-hoc || echo "$SIGN_IDENTITY"))"
SIGN=(codesign --force --sign "$SIGN_IDENTITY" --timestamp=none)
if [ "$SIGN_IDENTITY" != "-" ]; then
    SIGN=(codesign --force --sign "$SIGN_IDENTITY" --timestamp --options runtime
          --entitlements packaging/entitlements.plist)
fi
find "$FWV" -type f \( -name '*.so' -o -name '*.dylib' \) -print0 | xargs -0 "${SIGN[@]}" 2>&1 | { grep -v 'replacing existing signature' || true; }
for target in "$FWV/Python" "$FW" "$APP"; do
    "${SIGN[@]}" "$target" 2>&1 | { grep -v 'replacing existing signature' || true; }
done
codesign --verify --strict --deep "$APP"

# Not copied into dist/: a Dropbox/iCloud folder adds attributes that break the signature.
echo "Built $APP ($VERSION, $(lipo -archs "$APP/Contents/MacOS/foenixZones"), macOS $MIN_MACOS+, $(du -sh "$APP" | cut -f1))"
