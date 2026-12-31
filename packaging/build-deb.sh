#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds patina_<package version>_amd64.deb from a finished binary. The package version is
# <version>, a pre-release X.Y.Z-rc.N (also alpha, beta) becomes X.Y.Z~rc.N
# (packaging/pkg-version.sh).
#
# Usage: packaging/build-deb.sh <version> <binary> <output-dir>
set -eu
umask 022

version=${1:?Usage: build-deb.sh <version> <binary> <output-dir>}
bin=${2:?}
out=${3:?}
root=$(cd "$(dirname "$0")/.." && pwd)
pkgver=$(sh "$root/packaging/pkg-version.sh" deb "$version")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pkg="$work/pkg"
"$root/packaging/stage.sh" "$bin" "$pkg"

# Debian expects the license at /usr/share/doc/<package>/copyright.
mv "$pkg/usr/share/licenses/patina/LICENSE" "$pkg/usr/share/doc/patina/copyright"
rm -r "$pkg/usr/share/licenses"

# Debian policy: man pages are compressed.
gzip -9n "$pkg/usr/share/man/man1/patina.1"

# The AppArmor profile that allows the user namespace of the pane VPN where Ubuntu restricts
# them (docs/vpn.md); loaded by postinst when AppArmor runs, unloaded by prerm on removal.
install -Dm644 "$root/packaging/apparmor/patina" "$pkg/etc/apparmor.d/patina"

mkdir -p "$pkg/DEBIAN"
echo /etc/apparmor.d/patina > "$pkg/DEBIAN/conffiles"
cat > "$pkg/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v apparmor_parser >/dev/null 2>&1 \
    && [ -d /sys/kernel/security/apparmor ]; then
    # An older AppArmor without the rule (it restricts nothing then) is no error.
    apparmor_parser -r -T -W /etc/apparmor.d/patina 2>/dev/null || true
fi
POSTINST
cat > "$pkg/DEBIAN/prerm" <<'PRERM'
#!/bin/sh
set -e
if [ "$1" = remove ] && command -v apparmor_parser >/dev/null 2>&1 \
    && [ -d /sys/kernel/security/apparmor ] && [ -f /etc/apparmor.d/patina ]; then
    apparmor_parser -R /etc/apparmor.d/patina 2>/dev/null || true
fi
PRERM
chmod 755 "$pkg/DEBIAN/postinst" "$pkg/DEBIAN/prerm"
size=$(du -sk "$pkg/usr" "$pkg/etc" | awk '{ total += $1 } END { print total }')
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: patina
Version: $pkgver
Section: utils
Priority: optional
Architecture: amd64
Maintainer: chrweiss123 <119042134+chrweiss123@users.noreply.github.com>
Installed-Size: $size
Depends: libc6 (>= 2.34), libgcc-s1, libwayland-client0, libxkbcommon0
Recommends: libvulkan1, mesa-vulkan-drivers, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0, libglib2.0-bin
Homepage: https://github.com/chrweiss123/patina
Description: Lean terminal with split panes
 Patina is a modern, lean terminal for Linux with Terminator-style split
 panes. It runs natively on Wayland and falls back to X11 when needed.
CONTROL

# Checksums of all files
(cd "$pkg" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)

mkdir -p "$out"
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$out/patina_${pkgver}_amd64.deb" >/dev/null
echo "$out/patina_${pkgver}_amd64.deb"
