#!/bin/sh
# Package an already-built development binary. This never launches or replaces an app.
set -eu
binary=${1:?usage: package.sh BINARY NEW_APP_PATH}
app=${2:?usage: package.sh BINARY NEW_APP_PATH}
if [ -e "$app" ]; then
    echo "Refusing to replace existing bundle: $app" >&2
    exit 1
fi
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cp "$root/assets/Clipglass.icns" "$app/Contents/Resources/Clipglass.icns"
cp "$root/LICENSE" "$app/Contents/Resources/LICENSE"
python3 "$root/scripts/third-party-licenses.py" "$app/Contents/Resources/ThirdPartyLicenses"
cp "$binary" "$app/Contents/MacOS/clip"
chmod 755 "$app/Contents/MacOS/clip"
python3 - "$app/Contents/Info.plist" <<'PY'
import plistlib
import sys
with open(sys.argv[1], "wb") as out:
    plistlib.dump({
        "CFBundleExecutable": "clip",
        "CFBundleIdentifier": "com.moritz.clip",
        "CFBundleName": "Clipglass",
        "CFBundleDisplayName": "Clipglass",
        "CFBundleIconFile": "Clipglass",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "0.1.0",
        "CFBundleVersion": "1",
        "LSMinimumSystemVersion": "26.0",
        "LSUIElement": True,
        "NSHighResolutionCapable": True,
        "NSAppleEventsUsageDescription": "Clipglass reads the URL and title of the active Chrome tab when you copy text, so you can find its source later.",
    }, out)
PY
# A Developer ID gives local updates a stable designated requirement, so
# Accessibility grants survive rebuilds. Ad-hoc signatures are build-specific.
# Override explicitly (including '-' for ad-hoc) when choosing another identity.
identity=${CLIP_SIGN_IDENTITY:-$(security find-identity -v -p codesigning 2>/dev/null | awk '/Developer ID Application:/ {print $2; exit}')}
identity=${identity:--}
if [ "$identity" = "-" ]; then
    codesign --force --entitlements "$root/scripts/automation.entitlements.plist" --sign - "$app"
else
    codesign --force --options runtime --entitlements "$root/scripts/automation.entitlements.plist" --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"
echo "$app"
