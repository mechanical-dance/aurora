#!/bin/sh
# Sign the release aurora binary.
#
# Two modes:
#
#   ./scripts/sign.sh                          ad-hoc sign (free, default)
#   ./scripts/sign.sh --developer-id "<id>"    sign with a Developer ID
#
#   AURORA_SIGN_IDENTITY is honored as well, as the fallback when no
#   --developer-id is passed.
#
# What this does NOT do:
#
#   Notarization / distribution to other people. That needs an Apple
#   Developer Program account ($99/yr) and a notarytool credential profile;
#   it is deliberately left to the releaser — see README "Code signing".
#
# Why sign at all: the media-key tap (CGEventTap) needs the Accessibility
# permission, and that grant is tied to the binary's code signature. A stable
# signature (Developer ID) keeps the grant across rebuilds and releases; an
# ad-hoc signature changes on every build, so the user may be asked to
# re-allow the tap after each rebuild. That is the whole trade-off — see
# README "Code signing".
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/release/aurora"

IDENTITY=""
while [ $# -gt 0 ]; do
    case "$1" in
        --developer-id)
            if [ -z "${2:-}" ]; then echo "error: --developer-id needs a value" >&2; exit 2; fi
            IDENTITY="$2"; shift 2 ;;
        --developer-id=*)
            IDENTITY="${1#--developer-id=}"; shift ;;
        -h|--help)
            sed -n '2,21p' "$0" | sed 's/^#\{1,2\} ?//'
            exit 0 ;;
        *)
            echo "error: unknown argument: $1" >&2; exit 2 ;;
    esac
done

if [ -z "$IDENTITY" ]; then
    IDENTITY="${AURORA_SIGN_IDENTITY:-}"
fi

case "$(uname -s)" in
    Darwin) ;;
    *)
        echo "error: code signing only exists on macOS" >&2; exit 1 ;;
esac

cd "$ROOT"
cargo build --release

if [ -n "$IDENTITY" ]; then
    codesign --force --options runtime --sign "$IDENTITY" "$BIN"
    echo "signed with: $IDENTITY"
    echo
    echo "If you are distributing to others, also notarize and staple:"
    echo "  xcrun notarytool submit '$BIN' --keychain-profile <profile> --wait"
    echo "  xcrun stapler staple '$BIN'"
    echo "(See README 'Code signing' for the accounts and credentials involved.)"
else
    codesign --force --sign - "$BIN"
    echo "ad-hoc signed: $BIN"
    echo
    echo "Note: the Accessibility grant for the media-key tap is tied to the"
    echo "code signature, which changes on every build. The user may be asked"
    echo "to re-allow the tap after each rebuild (System Settings → Privacy &"
    echo "Security → Accessibility). See README 'Code signing'."
fi
