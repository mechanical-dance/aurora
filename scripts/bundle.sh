#!/bin/sh
# Bundle aurora as a proper .app so macOS shows the one-click Accessibility
# prompt and lists it in System Settings → Privacy & Security → Accessibility.
#
# A bare binary launched from a terminal gets neither: the one-click prompt
# (AXIsProcessTrustedWithOptions / CGRequestListenEventAccess) is only shown
# to bundled apps, and macOS 26's Accessibility pane only lists apps with an
# Accessibility designation. Packaging aurora as an .app fixes both.
#
# Usage: ./scripts/bundle.sh
# Output: dist/aurora.app (ad-hoc signed by default; honors
#         AURORA_SIGN_IDENTITY / --developer-id like sign.sh)
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
IDENTITY=""
while [ $# -gt 0 ]; do
    case "$1" in
        --developer-id)
            IDENTITY="${2:?--developer-id needs a value}"; shift 2 ;;
        --developer-id=*)
            IDENTITY="${1#--developer-id=}"; shift ;;
        -h|--help)
            sed -n '2,13p' "$0" | sed 's/^#\{1,2\} ?//'
            exit 0 ;;
        *)
            echo "error: unknown argument: $1" >&2; exit 2 ;;
    esac
done
if [ -z "$IDENTITY" ]; then
    IDENTITY="${AURORA_SIGN_IDENTITY:-}"
fi

cd "$ROOT"
cargo build --release

APP="$ROOT/dist/aurora.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/aurora "$APP/Contents/MacOS/aurora"
chmod +x "$APP/Contents/MacOS/aurora"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>aurora</string>
  <key>CFBundleDisplayName</key><string>aurora</string>
  <key>CFBundleIdentifier</key><string>com.aurora.app</string>
  <key>CFBundleExecutable</key><string>aurora</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

if [ -n "$IDENTITY" ]; then
    codesign --force --options runtime --sign "$IDENTITY" "$APP"
    echo "signed with: $IDENTITY"
else
    codesign --force --sign - "$APP"
    echo "ad-hoc signed: $APP"
fi

echo
echo "aurora.app ready: $APP"
echo "Launch it with:  open $APP"
echo "Then grant the media-key tap: on macOS 27.3+ open System Settings →"
echo "Privacy & Security → System & App Protection Override, click +, pick"
echo "aurora.app, and click Override System Protections. On older macOS,"
echo "grant Accessibility in the one-click prompt or the Accessibility pane."
