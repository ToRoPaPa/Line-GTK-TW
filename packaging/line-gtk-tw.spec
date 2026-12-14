Name:           line-gtk-tw
Version:        %{package_version}
Release:        1
Summary:        Unofficial LINE client for Linux
License:        GPL-3.0-or-later
URL:            https://github.com/ToRoPaPa/Line-GTK-TW
Requires:       gtk4 >= 4.14
Requires:       libadwaita >= 1.5
Requires:       /usr/bin/ffmpeg
Requires:       /usr/bin/ffprobe
Requires:       hicolor-icon-theme
Recommends:     poppler-utils
Recommends:     gstreamer1-plugins-good
Conflicts:      line-gtk
Conflicts:      line-gtk-git
ExclusiveArch:  x86_64

# The staged executables are ready to ship. ELF post-processing can damage
# the Deno standalone executable's embedded JavaScript.
%global __os_install_post %{nil}
%global _build_id_links none
%global debug_package %{nil}

%description
Line-GTK-TW is an unofficial native LINE client with a GTK 4 interface
and a bundled protocol runtime.

%install
mkdir -p "%{buildroot}"
cp -a "%{package_payload}/." "%{buildroot}/"

%files
%{_bindir}/line-gtk
%{_datadir}/line-gtk/
%{_datadir}/applications/dev.linegtk.LineGtk.desktop
%{_datadir}/icons/hicolor/*/apps/line-gtk.*
%license %{_datadir}/doc/line-gtk-tw/LICENSE
%doc %{_datadir}/doc/line-gtk-tw/README.md
