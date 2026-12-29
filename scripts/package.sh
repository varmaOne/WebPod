#!/bin/sh
# Build dist/WebPod.app.
#
#   TARGETS             Rust targets to build; two make a universal binary
#                       (e.g. "aarch64-apple-darwin x86_64-apple-darwin"). Default: this Mac.
#   CODESIGN_IDENTITY   "Developer ID Application: ..." for distribution. Default: ad-hoc, for local use.
#   SPARKLE_PUBLIC_KEY  Base64 Ed25519 public key. Enables updates and embeds Sparkle.
#   FEED_URL            Where installed apps look for updates (appcast.xml). Service
#                       configurations are read from the same folder. Must be publicly reachable.
#   BUILD_NUMBER        CFBundleVersion. Default: the git commit count.
#   DMG=1               Also write dist/WebPod-<version>.dmg.
set -eu
cd "$(dirname "$0")/.."

SPARKLE_VERSION=2.11.1
SPARKLE_SHA256=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BUILD=${BUILD_NUMBER:-$(git rev-list --count HEAD 2>/dev/null || echo 1)}
IDENTITY=${CODESIGN_IDENTITY:--}
KEY=${SPARKLE_PUBLIC_KEY:-}
FEED=${FEED_URL:-https://raw.githubusercontent.com/varmaOne/WebPod/appcast/appcast.xml}
APP=dist/WebPod.app
CONTENTS=$APP/Contents

BINARIES=""
if [ -n "${TARGETS:-}" ]; then
    for target in $TARGETS; do
        cargo build --release --locked -p webpod --target "$target"
        BINARIES="$BINARIES target/$target/release/webpod"
    done
else
    cargo build --release --locked -p webpod
    BINARIES=target/release/webpod
fi

rm -rf "$APP"
mkdir -p "$CONTENTS/MacOS" "$CONTENTS/Resources"
# shellcheck disable=SC2086
lipo -create $BINARIES -output "$CONTENTS/MacOS/WebPod"

# The app draws its own icon.
"$CONTENTS/MacOS/WebPod" --render-icon "$CONTENTS/Resources"
rm "$CONTENTS/Resources/AppIcon.png"
printf 'APPL????' > "$CONTENTS/PkgInfo"

# The MIT and BSD terms of the dependencies ask for their text in binary copies.
NOTICES=$CONTENTS/Resources/THIRD-PARTY-LICENSES.txt
cargo tree --color never --locked -p webpod -e normal --prefix none --format '{p}|{l}' --target aarch64-apple-darwin --target x86_64-apple-darwin |
    grep -v -e ' (/' -e '^$' | sed 's/ (\*)$//; s/ (proc-macro)//; s/^\([^ ]*\) v/\1-/' | sort -u | while IFS='|' read -r crate license; do
        printf '\n==== %s (%s)\n\n' "$crate" "$license"
        for dir in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$crate"; do
            # Dual-licensed crates are used under their non-Apache option, so that is the text included.
            files=$(find "$dir" -maxdepth 1 -type f \( -iname 'LICEN[SC]E*' -o -iname 'COPYING*' -o -iname 'UNLICENSE*' \) ! -iname '*APACHE*' | sort)
            [ -n "$files" ] || files=$(find "$dir" -maxdepth 1 -type f -iname 'LICEN[SC]E*' | sort)
            for file in $files; do cat "$file"; echo; done
            # The objc2 crates are published without their license file; scripts/ has a copy.
            # Anything else without one stops the build, so a new dependency cannot slip through.
            [ -n "$files" ] || case "$crate" in
                objc2-[0-9]* | objc2-encode-* | objc2-foundation-* | block2-*) cat scripts/objc2-LICENSE-MIT.txt ;;
                objc2-* | dispatch2-*) echo "Used under the Zlib license, which asks for no notice in binary copies." ;;
                *) echo "No license file found for $crate" >&2; exit 1 ;;
            esac
        done
    done > "$NOTICES"
grep -q '^==== ed25519-dalek' "$NOTICES" && grep -q 'Redistribution and use' "$NOTICES" && grep -q 'Permission is hereby granted' "$NOTICES"

UPDATES=""
if [ -n "$KEY" ]; then
    UPDATES="
	<key>SUFeedURL</key><string>$FEED</string>
	<key>SUPublicEDKey</key><string>$KEY</string>
	<key>SUEnableAutomaticChecks</key><true/>"
    # Kept out of target/: the CI build cache prunes loose files there and would hand back half a framework.
    CACHE=dist/sparkle-$SPARKLE_VERSION
    if [ ! -d "$CACHE/Sparkle.framework" ]; then
        mkdir -p "$CACHE"
        curl -fsSL -o "$CACHE/Sparkle.tar.xz" "https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz"
        echo "$SPARKLE_SHA256  $CACHE/Sparkle.tar.xz" | shasum -a 256 -c -
        tar -xf "$CACHE/Sparkle.tar.xz" -C "$CACHE"
    fi
    mkdir -p "$CONTENTS/Frameworks"
    ditto "$CACHE/Sparkle.framework" "$CONTENTS/Frameworks/Sparkle.framework"
    { printf '\n==== Sparkle %s\n\n' "$SPARKLE_VERSION"; cat "$CACHE/LICENSE"; } >> "$NOTICES"
fi

cat > "$CONTENTS/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key><string>one.varma.webpod</string>
	<key>CFBundleName</key><string>WebPod</string>
	<key>CFBundleDisplayName</key><string>WebPod</string>
	<key>CFBundleExecutable</key><string>WebPod</string>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleShortVersionString</key><string>$VERSION</string>
	<key>CFBundleVersion</key><string>$BUILD</string>
	<key>LSMinimumSystemVersion</key><string>14.0</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
	<key>NSHumanReadableCopyright</key><string>MIT License. One shell. Many pods.</string>
	<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
	<key>NSCameraUsageDescription</key><string>WebPod uses the camera when a website in a Pod asks for it, for example for video calls.</string>
	<key>NSMicrophoneUsageDescription</key><string>WebPod uses the microphone when a website in a Pod asks for it, for example for calls and voice messages.</string>$UPDATES
</dict>
</plist>
PLIST
plutil -lint "$CONTENTS/Info.plist" > /dev/null

# Sign inside-out. Distribution builds use the hardened runtime, which notarization requires.
if [ "$IDENTITY" = "-" ]; then HARDEN=""; else HARDEN="--options runtime --timestamp"; fi
sign() {
    # shellcheck disable=SC2086
    codesign --force --sign "$IDENTITY" $HARDEN "$@"
}
SPARKLE=$CONTENTS/Frameworks/Sparkle.framework
if [ -d "$SPARKLE" ]; then
    sign "$SPARKLE/Versions/B/XPCServices/Installer.xpc"
    sign --preserve-metadata=entitlements "$SPARKLE/Versions/B/XPCServices/Downloader.xpc"
    sign "$SPARKLE/Versions/B/Autoupdate"
    sign "$SPARKLE/Versions/B/Updater.app"
    sign "$SPARKLE"
fi
sign --entitlements scripts/WebPod.entitlements "$APP"
codesign --verify --deep --strict "$APP"

if [ "${DMG:-}" = 1 ]; then
    STAGE=dist/dmg
    rm -rf "$STAGE"
    mkdir -p "$STAGE"
    ditto "$APP" "$STAGE/WebPod.app"
    ln -s /Applications "$STAGE/Applications"
    hdiutil create -quiet -volname WebPod -srcfolder "$STAGE" -ov -format UDZO "dist/WebPod-$VERSION.dmg"
    rm -rf "$STAGE"
    [ "$IDENTITY" = "-" ] || codesign --force --sign "$IDENTITY" --timestamp "dist/WebPod-$VERSION.dmg"
fi

echo "Built $APP ($VERSION, build $BUILD, signed: $IDENTITY, updates: $([ -n "$KEY" ] && echo on || echo off))"
