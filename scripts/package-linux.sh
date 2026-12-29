#!/usr/bin/env bash
# Puts the release binaries of both apps into one distribution package:
#
#   scripts/package-linux.sh deb   a .deb for Debian and Ubuntu
#   scripts/package-linux.sh rpm   a .rpm for Fedora and openSUSE
#   scripts/package-linux.sh arch  a .pkg.tar.zst for Arch
#
# Expects target/release/{anemo,vireo} to be built, and the emoji font to be
# fetched (scripts/emoji-font.sh; CI runs it before this). Writes to dist/.
set -euo pipefail

cd "$(dirname "$0")/.."
format=${1:?usage: scripts/package-linux.sh deb|rpm|arch}

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
version=${version:-0.0.0}

case $(uname -m) in
    x86_64)  mach=x86_64 ;;
    aarch64) mach=aarch64 ;;
    *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# What install-linux.sh puts into ~/.local/share, installed for all users
# instead. The apps find the font through $XDG_DATA_DIRS, which holds /usr/share.
for app in anemo vireo; do
    id="im.caelum.${app^}"
    src="apps/$app"
    install -Dm755 "target/release/$app" "$stage/usr/bin/$app"
    install -Dm644 "$src/desktop/$id.desktop" "$stage/usr/share/applications/$id.desktop"
    install -Dm644 "$src/icons/icon.svg" "$stage/usr/share/icons/hicolor/scalable/apps/$id.svg"
    for size in 16 32 48 64 128 256 512; do
        install -Dm644 "$src/icons/icon-$size.png" \
            "$stage/usr/share/icons/hicolor/${size}x${size}/apps/$id.png"
    done
done
fonts=android/app/src/main/assets/fonts
install -Dm644 -t "$stage/usr/share/caelum" \
    "$fonts/NotoColorEmoji.ttf" "$fonts/NotoColorEmoji-OFL.txt"

doc=/usr/share/doc/caelum
if [[ -f LICENSE ]]; then
    install -Dm644 LICENSE "$stage$doc/LICENSE"
fi

mkdir -p dist

case $format in
    deb)
        arch=$mach
        [[ $arch == x86_64 ]] && arch=amd64
        mkdir -p "$stage/DEBIAN"
        cat > "$stage/DEBIAN/control" <<EOF
Package: caelum
Version: $version
Section: net
Priority: optional
Architecture: $arch
Depends: libxkbcommon0, libfontconfig1, libasound2 | libasound2t64, libdbus-1-3, libvulkan1
Maintainer: Caelum
Description: Anemo (Matrix) and Vireo (XMPP) chat apps
 Sibling chat apps that share one interface and code base. Anemo speaks
 Matrix and Vireo speaks XMPP. Both do end-to-end-encrypted text, media
 and voice and video calls.
EOF
        dpkg-deb --build --root-owner-group "$stage" "dist/caelum_${version}_${arch}.deb"
        ;;
    rpm)
        # The runtime libraries have different package names on Fedora and
        # openSUSE; build on the distribution the package is for.
        case $(. /etc/os-release; echo "$ID") in
            fedora) requires="libxkbcommon, fontconfig, alsa-lib, dbus-libs, vulkan-loader" ;;
            *)      requires="libxkbcommon0, fontconfig, alsa-lib, dbus-1, libvulkan1" ;;
        esac
        top=$stage/rpmbuild
        mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
        docs=
        [[ -f LICENSE ]] && docs="/usr/share/doc/caelum"
        cat > "$top/SPECS/caelum.spec" <<EOF
Name: caelum
Version: $version
Release: 1%{?dist}
Summary: Anemo (Matrix) and Vireo (XMPP) chat apps
License: AGPL-3.0-or-later
BuildArch: $mach
Requires: $requires

%description
Sibling chat apps that share one interface and code base. Anemo speaks
Matrix and Vireo speaks XMPP. Both do end-to-end-encrypted text, media
and voice and video calls.

%install
mkdir -p %{buildroot}
cp -a $stage/usr %{buildroot}/

%files
/usr/bin/anemo
/usr/bin/vireo
/usr/share/applications/im.caelum.Anemo.desktop
/usr/share/applications/im.caelum.Vireo.desktop
/usr/share/caelum
/usr/share/icons
$docs
EOF
        rpmbuild -bb --define "_topdir $top" "$top/SPECS/caelum.spec"
        mv "$top"/RPMS/$mach/caelum-*.rpm dist/
        ;;
    arch)
        cat > "$stage/.PKGINFO" <<EOF
pkgname = caelum
pkgver = $version
pkgdesc = Anemo (Matrix) and Vireo (XMPP) chat apps
url = https://caelum.im
arch = $mach
license = AGPL-3.0-or-later
depend = libxkbcommon
depend = fontconfig
depend = alsa-lib
depend = dbus
depend = vulkan-icd-loader
EOF
        # A pacman package is a zstd tar of the files with .PKGINFO at its
        # root; bsdtar comes with pacman's libarchive.
        bsdtar --zstd -cf "dist/caelum-${version}-${mach}.pkg.tar.zst" \
            -C "$stage" .PKGINFO usr
        ;;
    *)
        echo "unknown package format: $format" >&2
        exit 1
        ;;
esac
