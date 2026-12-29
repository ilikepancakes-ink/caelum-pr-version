#!/usr/bin/env bash
# Builds an app for the browser into target/web/<app>, ready to serve as
# static files.
#
#   scripts/build-web.sh anemo            # debug build
#   scripts/build-web.sh vireo --release  # release build, optimized for size
#
# Serve the directory over HTTPS, or from localhost, for example with
# `python3 -m http.server -d target/web/anemo 8000`. Give each app an origin
# of its own: what a page keeps in the browser goes by origin.
#
# Needs: rustup target wasm32-unknown-unknown, and wasm-bindgen-cli at the
# version of wasm-bindgen in Cargo.lock:
#   cargo install wasm-bindgen-cli --version <that version> --locked
#
# wasm-opt is left out on purpose: it takes a tenth off the modules, but what
# it leaves compresses worse, and the download grows by 4 to 10%. Serve the
# modules compressed.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/app.sh

profile=web-dev
cargo_flags=(--profile web-dev)
if [[ "${1:-}" == "--release" ]]; then
    profile=web-release
    cargo_flags=(--profile web-release)
fi

wanted="$(cargo metadata --format-version 1 | python3 -c '
import json, sys
print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "wasm-bindgen"))')"
have="$(wasm-bindgen --version 2>/dev/null | awk "{print \$2}")" || true
if [[ "$have" != "$wanted" ]]; then
    echo "wasm-bindgen-cli $wanted is needed (found: ${have:-none}):" >&2
    echo "  cargo install wasm-bindgen-cli --version $wanted --locked" >&2
    exit 1
fi

cargo build -p "$app-web" -p "$app-web-wake" --target wasm32-unknown-unknown "${cargo_flags[@]}"

out=target/web/$app
rm -rf "$out"
wasm-bindgen --target web --no-typescript --out-name app --out-dir "$out" \
    "target/wasm32-unknown-unknown/$profile/${app}_web.wasm"
# What the service worker runs, as a script: Firefox has no modules there.
wasm-bindgen --target no-modules --no-typescript --out-name wake --out-dir "$out" \
    "target/wasm32-unknown-unknown/$profile/${app}_web_wake.wasm"
cp -r "apps/$app/web/icons" "$out/"
cp "apps/$app/icons/icon.svg" "$out/favicon.svg"
# The service worker keeps the module it goes with, by this name.
build="$(cat "$out/wake_bg.wasm" "$out/wake.js" | sha256sum | cut -c1-16)"
# The page is the same for every app but for these, and only Matrix needs the
# address of a push gateway and opens links of its own.
fill=(-e "s/@BUILD@/$build/g" -e "s/@APP@/$app/g" -e "s/@NAME@/$name/g"
    -e "s/@PROTOCOL@/$protocol/g"
    -e "s/@ACCENT_LIGHT@/$accent_light/g" -e "s/@ACCENT_DARK@/$accent_dark/g")
[[ "$protocol" == Matrix ]] || fill+=(-e '/<!-- Matrix: -->/,/<!-- :Matrix -->/d' \
    -e '/"protocol_handlers"/d')
for file in index.html manifest.webmanifest sw.js; do
    sed "${fill[@]}" "crates/caelum-web/$file" >"$out/$file"
done

# Serve the same Inter faces and emojis as the native builds.
mkdir -p "$out/fonts"
cp crates/caelum-ui/assets/inter/*.ttf "$out/fonts/"
cp crates/caelum-ui/assets/inter/LICENSE.txt "$out/fonts/Inter-OFL.txt"
cp crates/caelum-ui/assets/symbols/*.ttf "$out/fonts/"
cp crates/caelum-ui/assets/twemoji/Twemoji.ttf "$out/fonts/"
cp crates/caelum-ui/assets/twemoji/LICENSE.txt "$out/fonts/Twemoji-LICENSE.txt"

# GPUI's fallback and monospace fonts, and those for other scripts (SIL OFL 1.1), pinned and cached.
noto=https://raw.githubusercontent.com/notofonts/notofonts.github.io/0e03236297f1d4827976821753e93efc2bce365a/fonts
fonts=(
    "NotoSans/hinted/ttf/NotoSans-Regular.ttf 478c558ea716033cd60c03438f628dfa75694dcf6b5f6d505a2f05fd2b4f3823"
    "NotoSansMono/hinted/ttf/NotoSansMono-Regular.ttf 65b5e2b2c4a1fba9ae8be1f026cb35b03dcb8886d9b2a4147054fde12f7e767d"
    "NotoSansMono/hinted/ttf/NotoSansMono-Bold.ttf a21ea0ba6ea49fda7b34ca39a504b487f1130885d36e1a4f9f4255b3ba6994bc"
    # Loaded only when text needs them (crates/caelum-ui/src/missing_fonts.rs).
    "NotoSansAdlam/hinted/ttf/NotoSansAdlam-Regular.ttf 4b51541536a7b28142a4571c16dc56e386c05f345ac9739ef8599d8ad4ed5e54"
    "NotoSansArabic/hinted/ttf/NotoSansArabic-Regular.ttf bdff3e5659d67e67def05b33f749683b9376ae819d65d3dd62ac4640b3aaef48"
    "NotoSansArmenian/hinted/ttf/NotoSansArmenian-Regular.ttf 720df88c332417a235b4d6209d14ec2e2bf4bfe2a954b7453d869ea593bfce1e"
    "NotoSansBalinese/hinted/ttf/NotoSansBalinese-Regular.ttf cee58a184e7e00c4332087ac01870a69ac52fd5fa17ea3783ac728c945af1827"
    "NotoSansBamum/hinted/ttf/NotoSansBamum-Regular.ttf 0282610e6923d06a4d120cff3824e829b4535a8c4c57c07e11dbe73475541084"
    "NotoSansBengali/hinted/ttf/NotoSansBengali-Regular.ttf b55c62ee531e3214da6c0701daecea89a52ba42db7d8206b92e6b51f397a3193"
    "NotoSansCanadianAboriginal/hinted/ttf/NotoSansCanadianAboriginal-Regular.ttf 6f489ba696faff1d96f8ace395c0d22fe3b82621f69bf50b337112fb47ff1f17"
    "NotoSansCherokee/hinted/ttf/NotoSansCherokee-Regular.ttf c052352137ae8d283840a0e2991a675d47859d8fdbae5726d373d4f0d97a8c87"
    "NotoSansCoptic/hinted/ttf/NotoSansCoptic-Regular.ttf e70bd535d7e6cdf2346eab36ea76441059b18ee14d3243e85240b5e65eb0ad45"
    "NotoSansCuneiform/hinted/ttf/NotoSansCuneiform-Regular.ttf aad6f345a2f3150aeb51706ecf1d6f62eec299ee215cb77e76f0c33e1419bba2"
    "NotoSansDeseret/hinted/ttf/NotoSansDeseret-Regular.ttf 9f384e8a75a059b8efcbead73ef5aa3b504ac3e9d218be5368a20b19bfccdeec"
    "NotoSansDevanagari/hinted/ttf/NotoSansDevanagari-Regular.ttf 4e3c66638958c3e2ab5d37f47a8deb89fffeb7be9985c665a519bbc7ba762313"
    "NotoSansEgyptianHieroglyphs/hinted/ttf/NotoSansEgyptianHieroglyphs-Regular.ttf 38a33a230624671eebedce95bd4237f7b3b2bb1fa25688ff959bed4070a1ea95"
    "NotoSansEthiopic/hinted/ttf/NotoSansEthiopic-Regular.ttf f6f7fc379db9438959a2b0527e7a2cf36ea9c84626d56ec444fff37fc24c3c10"
    "NotoSansGeorgian/hinted/ttf/NotoSansGeorgian-Regular.ttf d3e33254b09e7bb2c5cf0f17e554b80462056c5a107097f258d495168c3a9346"
    "NotoSansGlagolitic/hinted/ttf/NotoSansGlagolitic-Regular.ttf bb00b6d9cacbab378ef11b1f83250495cd7b6503d143c75d90b1efafa76c691e"
    "NotoSansGothic/hinted/ttf/NotoSansGothic-Regular.ttf 05edd26e173acd43fdf4cfdad4d051ba70a8d4de76042e9f15bd793c037f8239"
    "NotoSansGujarati/hinted/ttf/NotoSansGujarati-Regular.ttf 9b5a7aaeeb649a2e75a49d8b006a1f87db1b61c0df3b001609f4e0725d88dbf6"
    "NotoSansGurmukhi/hinted/ttf/NotoSansGurmukhi-Regular.ttf 658d0207da305a1411c539a8b0bbeda64d4146e54fb4827facddb890b6b90d74"
    "NotoSansHebrew/hinted/ttf/NotoSansHebrew-Regular.ttf cdefaf8efd47045f6820928eba84db5bed7557539328952b5f828315485e02ee"
    "NotoSansJavanese/hinted/ttf/NotoSansJavanese-Regular.ttf 81fdea70d379989bafea65eae5a6a96144991b437415744716a49a56f09f747a"
    "NotoSansKannada/hinted/ttf/NotoSansKannada-Regular.ttf 9ad74dc64838c6855b96f671fc08e425a58921b9d0c71712ea79c328a27e6e38"
    "NotoSansKhmer/hinted/ttf/NotoSansKhmer-Regular.ttf e66675f2082788f0511a714bef5a1748928294b38c8e286a96ea73a864b5e605"
    "NotoSansLao/hinted/ttf/NotoSansLao-Regular.ttf 0a86e5e1ccfe34ca78c43fac6829dc751b42bcc469272a9a55325aae587bfbe7"
    "NotoSansLinearB/hinted/ttf/NotoSansLinearB-Regular.ttf 940af117332cd4ff54fbc19553399be9228aff0da370a7ed36baa18fe1a9f23f"
    "NotoSansLisu/hinted/ttf/NotoSansLisu-Regular.ttf f56f6bca7618c5d95d9e2adf45168844f161dedd95abeadbd58c1fbba7be750d"
    "NotoSansMalayalam/hinted/ttf/NotoSansMalayalam-Regular.ttf c08de7fa8d032a5d6a4d120fb82c78cec60b362a4e73fa26360d89759ff2a7f9"
    "NotoSansMath/hinted/ttf/NotoSansMath-Regular.ttf d51afd5739c7ba6c44fcab35a88160e25dfb69a2d4ad0bd99533f8d894af1f96"
    "NotoSansMongolian/hinted/ttf/NotoSansMongolian-Regular.ttf 10f9066fe5cedcaa41c17d471bcadc7fb22880ce81ff2c06578671768ff44fbb"
    "NotoSansMyanmar/hinted/ttf/NotoSansMyanmar-Regular.ttf fafce4db400bc0b214907ccdbfb0ad2f18a57bfefd08c8a571830b84088cf2fc"
    "NotoSansNKo/hinted/ttf/NotoSansNKo-Regular.ttf c756efb2c40f754107d76fa4e401fc3b8b7edec5cc65db549d3d0236ac6d08a1"
    "NotoSansOgham/hinted/ttf/NotoSansOgham-Regular.ttf 5b3705f2dbc34a493eaa968af282456f319dd74cd230a61614d5b7f6baa31121"
    "NotoSansOlChiki/hinted/ttf/NotoSansOlChiki-Regular.ttf 4b1ad6ec4a30277c75fd66465b0b9ae489e19f8fdf44ef3179b6fda7f5ceb32d"
    "NotoSansOldItalic/hinted/ttf/NotoSansOldItalic-Regular.ttf 71ceb944bcbb377b2684110fb700cf8274e9064c7043354baca00c8e9bb939da"
    "NotoSansOriya/hinted/ttf/NotoSansOriya-Regular.ttf a16645d056017927406546aa78e4ce15e782fd8783467267b75450453d007415"
    "NotoSansPhoenician/hinted/ttf/NotoSansPhoenician-Regular.ttf b878beb30d6cbd45eb3966e8409caa746ae1987c5fa9856d8e51a7ae36e82d80"
    "NotoSansRunic/hinted/ttf/NotoSansRunic-Regular.ttf c43f941ef6c8a4f8217e7ffb332fce74f760140a7fd5919f86347e5e2a10b5c9"
    "NotoSansSinhala/hinted/ttf/NotoSansSinhala-Regular.ttf 9e32612d47004552f3125e78648a9e2e7899a216ccd3cefbb93a9b5f4c809feb"
    "NotoSansSymbols/hinted/ttf/NotoSansSymbols-Regular.ttf d0e98e9a2c046594c5021437273943be7e79e0fd980fde125279e22302212595"
    "NotoSansSyriac/hinted/ttf/NotoSansSyriac-Regular.ttf 4440929bf1a47bb50179e8d8495641d208c63d607355e451f29ea2d3e5343290"
    "NotoSansTaiLe/hinted/ttf/NotoSansTaiLe-Regular.ttf 25d2ef9aa4438c7b651ada7f32801e196b5a4a3ca8d6e41cf36e37ecb99aff22"
    "NotoSansTamil/hinted/ttf/NotoSansTamil-Regular.ttf 3c0a186feb3c63c7f6d63e1511dcdc144e745ae09b98e217c83f3e317974f6f9"
    "NotoSansTelugu/hinted/ttf/NotoSansTelugu-Regular.ttf b274780b69d1d23fe84b55e809a152cb2ac5306d33864b1f87622f6971871aae"
    "NotoSansThaana/hinted/ttf/NotoSansThaana-Regular.ttf 7543935bdcef770c9d3dd54222651b29040e5ec82f3bc58542392b2c7a9cbd3c"
    "NotoSansThai/hinted/ttf/NotoSansThai-Regular.ttf 61cf814eec46b294d6ea4401ac295d0cecd5207bd2331dcc5a15e7301d30ee44"
    "NotoSansTifinagh/hinted/ttf/NotoSansTifinagh-Regular.ttf 8058054786bc572007193988654d1ded342bc2538c2d91c50d1a7238ea1a99cc"
    "NotoSansVai/hinted/ttf/NotoSansVai-Regular.ttf 3b454157b5fc64cc21fb9c76cc86390997b1540499906179a1d1375e59d1bf33"
    "NotoSansYi/hinted/ttf/NotoSansYi-Regular.ttf 9d5d3f9912f14bee3f32c9d8add8a5dd02910dcabc00e3702a2b9883556852c9"
    "NotoSerifTibetan/hinted/ttf/NotoSerifTibetan-Regular.ttf ee97bf3dc56e813651db734c9f35f8f1d41e7e31acf5f7d893e64ad22b292446"
)
cache=target/web-fonts
mkdir -p "$cache"
for entry in "${fonts[@]}"; do
    read -r path sha256 <<<"$entry"
    file="$cache/$(basename "$path")"
    if ! echo "$sha256  $file" | sha256sum --check --status 2>/dev/null; then
        curl -sSfL --retry 3 -o "$file" "$noto/$path"
        echo "$sha256  $file" | sha256sum --check --quiet
    fi
    cp "$file" "$out/fonts/"
done
[[ -f "$cache/LICENSE" ]] || curl -sSfL --retry 3 -o "$cache/LICENSE" "$noto/LICENSE"
cp "$cache/LICENSE" "$out/fonts/LICENSE"
echo "Built $out ($(du -sh "$out" | cut -f1))"
