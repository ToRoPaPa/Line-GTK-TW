#!/usr/bin/env bash
set -euo pipefail

version="${1:?usage: check-linux-packages.sh VERSION OUTPUT_DIRECTORY}"
output="$(realpath "${2:?pass the output directory}")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

deb="$output/line-gtk-tw_${version}_amd64.deb"
rpm="$output/line-gtk-tw-${version}-1.x86_64.rpm"
appimage="$output/line-gtk-tw-${version}-x86_64.AppImage"

[[ "$(dpkg-deb --field "$deb" Package Version Architecture | sed 's/^[^:]*: //' | paste -sd ' ')" == "line-gtk-tw $version amd64" ]]
[[ "$(rpm --dbpath "$work/rpmdb" -qp --queryformat '%{NAME} %{VERSION} %{ARCH}' "$rpm")" == "line-gtk-tw $version x86_64" ]]
dpkg-deb --extract "$deb" "$work/deb"
mkdir "$work/rpm"
(cd "$work/rpm" && rpm2cpio "$rpm" | cpio --extract --make-directories --quiet --no-absolute-filenames)
(cd "$work" && "$appimage" --appimage-extract > /dev/null)
test -x "$work/squashfs-root/AppRun"
for tree in "$work/deb" "$work/rpm" "$work/squashfs-root"; do
  test -x "$tree/usr/bin/line-gtk"
  desktop-file-validate "$tree/usr/share/applications/dev.linegtk.LineGtk.desktop"
  app="$tree/usr/share/line-gtk"
  for locale in eng zh_tw thai; do
    test -r "$app/assets/lang/$locale.json"
  done
  test -x "$app/protocol/line-gtk-protocol"
  data_dir="$(mktemp -d "$work/data.XXXXXX")"
  response="$(printf '{"id":1,"method":"ping"}\n' | LINE_GTK_DATA="$data_dir" timeout 10 "$app/protocol/line-gtk-protocol")"
  grep -Fq '"event":"ready"' <<<"$response"
  grep -Fq '"pong":true' <<<"$response"
done

echo "Verified Debian, RPM and AppImage payloads and standalone protocol startup."
