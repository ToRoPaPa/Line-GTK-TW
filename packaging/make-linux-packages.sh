#!/usr/bin/env bash
# Package the same release payload for Debian, RPM-based systems and AppImage.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:?usage: make-linux-packages.sh VERSION SIDECAR OUTPUT_DIRECTORY}"
sidecar="${2:?pass the compiled protocol executable}"
output="${3:?pass the output directory}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || "$(uname -m)" != x86_64 ]]; then
  echo "Expected a numeric major.minor.patch version and an x86_64 build host." >&2
  exit 1
fi

mkdir -p "$output"
output="$(realpath "$output")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
payload="$work/payload"
share="$payload/usr/share"
app="$share/line-gtk"
doc="$share/doc/line-gtk-tw"
install -Dm755 "${LINE_GTK_BINARY:-$root/target/release/line-gtk}" "$payload/usr/bin/line-gtk"
install -Dm755 "$sidecar" "$app/protocol/line-gtk-protocol"
install -Dm644 "$root/packaging/dev.linegtk.LineGtk.desktop" "$share/applications/dev.linegtk.LineGtk.desktop"
install -Dm644 "$root/LICENSE" "$doc/LICENSE"
install -Dm644 "$root/README.md" "$doc/README.md"
install -Dm644 "$root/assets/line-gtk.png" "$app/assets/line-gtk.png"
cp -a "$root/assets/lang" "$app/assets/"
cp -a "$root/assets/icons" "$app/assets/"
cp -a "$root/assets/icons" "$share/"

# AppImage uses the same host GTK/media libraries as the native packages.
appdir="$work/Line-GTK-TW.AppDir"
mkdir -p "$appdir"
cp -a "$payload/." "$appdir/"
install -m755 "$root/packaging/AppRun" "$appdir/AppRun"
ln -s usr/share/applications/dev.linegtk.LineGtk.desktop "$appdir/dev.linegtk.LineGtk.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/line-gtk.png "$appdir/line-gtk.png"
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "${APPIMAGETOOL:-appimagetool}" \
  "$appdir" "$output/line-gtk-tw-${version}-x86_64.AppImage"

rpmbuild -bb --target x86_64 \
  --define "_topdir $work/rpm" \
  --define "_tmppath $work" \
  --define "_dbpath $work/rpmdb" \
  --define "package_version $version" \
  --define "package_payload $payload" \
  "$root/packaging/line-gtk-tw.spec"
install -m644 "$work/rpm/RPMS/x86_64/line-gtk-tw-${version}-1.x86_64.rpm" "$output/"

install -d "$payload/DEBIAN"
cat >"$payload/DEBIAN/control" <<CONTROL
Package: line-gtk-tw
Version: $version
Section: net
Priority: optional
Architecture: amd64
Maintainer: Line-GTK-TW contributors <ToRoPaPa@users.noreply.github.com>
Depends: libc6 (>= 2.39), libgtk-4-1 (>= 4.14), libadwaita-1-0 (>= 1.5), ffmpeg, hicolor-icon-theme
Recommends: poppler-utils, gstreamer1.0-plugins-good, gstreamer1.0-libav
Conflicts: line-gtk, line-gtk-git
Homepage: https://github.com/ToRoPaPa/Line-GTK-TW
Description: Unofficial LINE client for Linux
 Line-GTK-TW is an unofficial native LINE client with a GTK 4 interface
 and a bundled protocol runtime.
CONTROL
dpkg-deb --root-owner-group --build "$payload" "$output/line-gtk-tw_${version}_amd64.deb"
