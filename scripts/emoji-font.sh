#!/usr/bin/env bash
# Downloads the emoji font that the Android apps and the Linux builds bring,
# unless it is there. build-android.sh and install-linux.sh run this.
#
# It is a bitmap (CBDT) Noto Color Emoji, for systems whose own is in a format
# that the apps cannot draw (COLR v1): Android 13 and later, and Fedora. This
# is the release for Unicode 18. The emoji picker offers what it has
# (crates/caelum-ui/src/emoji_fonts.rs). SIL OFL 1.1; the licence is committed
# next to it, and names the version, as does scripts/licenses.py.
set -euo pipefail

cd "$(dirname "$0")/.."
emoji=android/app/src/main/assets/fonts/NotoColorEmoji.ttf
emoji_sha256=15671215ab769fdc7162a045d56fd7d7e477c51b04e6b3c761d914d8fdd6cc44
emoji_url=https://raw.githubusercontent.com/googlefonts/noto-emoji/e20cbc2bbec1926686be9f9bee7d1d2cfa1fea0e/2D/fonts/NotoColorEmoji.ttf
if ! echo "$emoji_sha256  $emoji" | sha256sum --check --status 2>/dev/null; then
    curl -fsSL --retry 3 -o "$emoji" "$emoji_url"
    echo "$emoji_sha256  $emoji" | sha256sum --check
fi
