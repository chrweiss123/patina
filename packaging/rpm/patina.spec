# SPDX-License-Identifier: GPL-3.0-or-later
# Baut das RPM aus einem fertigen Binary (kein Kompilieren im Paketbau).
# Aufruf siehe packaging/build-rpm.sh

%global debug_package %{nil}
%global __strip /bin/true

Name:           patina
Version:        %{pkg_version}
Release:        1
Summary:        Schlankes Terminal mit Split-Panes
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

%description
Patina ist ein modernes, schlankes Terminal für Linux mit Split-Panes im
Terminator-Stil. Es läuft unter Wayland nativ und fällt bei Bedarf auf X11
zurück.

%prep

%build

%install
mkdir -p %{buildroot}
cp -a %{stage_dir}/usr %{buildroot}/usr

%files
%license /usr/share/licenses/patina/LICENSE
%doc /usr/share/doc/patina/README.md
%doc /usr/share/doc/patina/THIRDPARTY.md
%doc /usr/share/doc/patina/LIZENZ-DejaVu.txt
/usr/bin/patina
/usr/share/applications/io.github.chrweiss123.Patina.desktop
/usr/share/icons/hicolor/scalable/apps/io.github.chrweiss123.Patina.svg

%changelog
* %{build_date} chrweiss123 <119042134+chrweiss123@users.noreply.github.com> - %{pkg_version}-1
- Paket aus dem GitHub-Release
