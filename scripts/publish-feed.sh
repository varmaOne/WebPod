#!/bin/sh
# Publish the update feed to the `appcast` branch (run by CI; see docs/RELEASING.md).
#
#   scripts/publish-feed.sh [WebPod-<version>.dmg]
#
# Always signs and publishes services.json. With a DMG, also adds that release
# to appcast.xml (a version with a "-" in it, like 1.3.0-beta.1, goes to the
# beta channel). Needs SPARKLE_PRIVATE_KEY, GITHUB_REPOSITORY and push access.
set -eu
cd "$(dirname "$0")/.."

SPARKLE_VERSION=$(sed -n 's/^SPARKLE_VERSION=//p' scripts/package.sh)
SPARKLE_SHA256=$(sed -n 's/^SPARKLE_SHA256=//p' scripts/package.sh)
TOOLS=target/sparkle-$SPARKLE_VERSION
if [ ! -x "$TOOLS/bin/sign_update" ]; then
    mkdir -p "$TOOLS"
    curl -fsSL -o "$TOOLS/Sparkle.tar.xz" "https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz"
    echo "$SPARKLE_SHA256  $TOOLS/Sparkle.tar.xz" | shasum -a 256 -c -
    tar -xf "$TOOLS/Sparkle.tar.xz" -C "$TOOLS"
fi

FEED=target/feed
rm -rf "$FEED"
git worktree prune
if git fetch origin appcast 2>/dev/null; then
    git worktree add --force "$FEED" FETCH_HEAD
else
    git worktree add --force --detach "$FEED"
    git -C "$FEED" checkout --orphan appcast
    git -C "$FEED" rm -rfq .
fi

if [ -n "${1:-}" ]; then
    cp "$1" "$FEED/"
    version=$(basename "$1" .dmg | sed 's/^WebPod-//')
    case "$version" in *-*) channel="--channel beta" ;; *) channel="" ;; esac
    # shellcheck disable=SC2086
    echo "$SPARKLE_PRIVATE_KEY" | "$TOOLS/bin/generate_appcast" --ed-key-file - $channel \
        --download-url-prefix "https://github.com/$GITHUB_REPOSITORY/releases/download/v$version/" "$FEED"
    rm -rf "$FEED"/*.dmg "$FEED/old_updates"
fi

cp crates/webpod-core/assets/services.json "$FEED/services.json"
echo "$SPARKLE_PRIVATE_KEY" | "$TOOLS/bin/sign_update" --ed-key-file - -p "$FEED/services.json" > "$FEED/services.json.sig"

git -C "$FEED" add -A
if git -C "$FEED" diff --cached --quiet; then
    echo "Feed is already up to date."
else
    git -C "$FEED" -c user.name="github-actions[bot]" -c user.email="41898282+github-actions[bot]@users.noreply.github.com" \
        commit -q -m "Publish ${1:+$(basename "$1") and }service configuration"
    git -C "$FEED" push origin HEAD:appcast
fi
git worktree remove --force "$FEED"
