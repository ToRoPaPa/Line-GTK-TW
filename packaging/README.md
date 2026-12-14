# Distribution notes

## GitHub Releases

The **Linux packages and release** workflow builds x86_64 `.deb`, `.rpm`, and
`.AppImage` files on Ubuntu 24.04. It extracts each package to verify its layout
and checks that the bundled protocol runtime starts and answers a ping.
`SHA256SUMS` covers all three downloads.

- The DEB targets Ubuntu 24.04 and compatible Debian-based systems.
- The RPM targets Fedora and compatible distributions.
- The AppImage bundles the app and its protocol runtime. It uses the host's
  glibc 2.39 or newer, GTK 4.14 or newer, Libadwaita 1.5 or newer, and ffmpeg for
  recording and video thumbnails. If FUSE is unavailable, use
  `./line-gtk-tw-<version>-x86_64.AppImage --appimage-extract-and-run`.

Run the workflow manually from the Actions tab to download and test the three
packages as workflow artifacts. For a public release, update the version in
`Cargo.toml` and `Cargo.lock`, then push a new tag that matches that version
with a `v` prefix, such as `v0.1.3`. A tag push publishes only after the package
checks succeed.

## Tarball and Flatpak builds

Release and AUR builds compile `protocol/src/main.ts` into
`protocol/line-gtk-protocol`. The resulting package is self-contained and does
not download JavaScript dependencies on first launch. Deno is a build-time tool
only for packaged releases; source-tree development can still use Deno directly.

`make-prebuild.sh` creates the release archive and runs `check-package.sh` to
verify the executable, compiled protocol runtime, desktop entry, and language
catalogs are present.

## Flatpak bundle

`make-flatpak.sh` wraps the prebuilt release in a Flatpak using the GNOME 50
runtime. It grants network, display, audio, GPU, notification, tray, and the
Discord IPC socket access needed by the current client. It does not grant home
directory or host filesystem access; GTK's document portal provides selected
attachments and download destinations.

On Arch Linux, install the builder and create the bundle with:

```bash
yay -S --needed flatpak flatpak-builder
./packaging/make-flatpak.sh
```

The output is `/tmp/line-gtk-VERSION-x86_64.flatpak`. Install it locally with:

```bash
flatpak install --user /tmp/line-gtk-VERSION-x86_64.flatpak
flatpak run dev.linegtk.LineGtk
```

This manifest consumes the locally built, self-contained payload and is intended
for GitHub release bundles. A future Flathub submission should replace the local
payload source with reproducible, network-independent source modules.

## Build the tarball and Flatpak together

`make-release-assets.sh` builds and verifies the two bundles:

```bash
./packaging/make-release-assets.sh
```

It prints SHA-256 checksums and the matching `gh release create` command, but
does not commit, tag, push, or publish anything.
