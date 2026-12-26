# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the RPM from a finished binary (no compiling during package build).
# For usage see packaging/build-rpm.sh

%global debug_package %{nil}
%global __strip /bin/true

Name:           patina
Version:        %{pkg_version}
Release:        1
Summary:        Lean terminal with split panes
License:        GPL-3.0-or-later AND MIT AND Apache-2.0 AND BSD-2-Clause AND BSD-3-Clause AND Zlib AND ISC AND Unicode-3.0 AND CC0-1.0 AND Unlicense AND CDLA-Permissive-2.0 AND Bitstream-Vera
URL:            https://github.com/chrweiss123/patina
ExclusiveArch:  x86_64

Requires:       libwayland-client
Requires:       libxkbcommon
Recommends:     vulkan-loader
Recommends:     mesa-vulkan-drivers
Recommends:     libX11
Recommends:     libXcursor
Recommends:     libXi
Recommends:     libXrandr
Recommends:     libxkbcommon-x11
# gdbus and gsettings: follow the desktop colour scheme and animation setting.
Recommends:     glib2

%description
Patina is a modern, lean terminal for Linux with Terminator-style split
panes. It runs natively on Wayland and falls back to X11 when needed.

%prep

%build

%install
mkdir -p %{buildroot}
cp -a %{stage_dir}/usr %{buildroot}/usr

%files
%license /usr/share/licenses/patina/LICENSE
%doc /usr/share/doc/patina/README.md
%doc /usr/share/doc/patina/docs
%doc /usr/share/doc/patina/THIRDPARTY.md
%doc /usr/share/doc/patina/CHANGELOG.md
%doc /usr/share/doc/patina/SECURITY.md
%doc /usr/share/doc/patina/policy.example.toml
%doc /usr/share/doc/patina/patina.terminfo
%doc /usr/share/doc/patina/LICENSE-DejaVu.txt
%doc /usr/share/doc/patina/LICENSE-Inter.txt
%doc /usr/share/doc/patina/LICENSE-JetBrainsMono.txt
/usr/bin/patina
/usr/share/applications/io.github.chrweiss123.Patina.desktop
/usr/share/icons/hicolor/*/apps/io.github.chrweiss123.Patina.*
/usr/share/terminfo/p/patina

%changelog
* %{build_date} chrweiss123 <119042134+chrweiss123@users.noreply.github.com> - %{pkg_version}-1
- Package from the GitHub release
