%global debug_package %{nil}
%global _build_id_links none
Name: ti-respire
Version: %{version_arg}
Release: 1%{?dist}
Summary: TI-Nspire CX II TI-Basic and TNS editor
License: MIT
Requires: libxkbcommon, libxkbcommon-x11, libX11, libxcb, libwayland-client, fontconfig, xdg-desktop-portal, xdg-utils, curl, systemd-udev
ExclusiveArch: x86_64

%description
Edit TNS documents, organize local folders, test TI-Basic and transfer files
to a TI-Nspire CX II handheld over USB.

%install
bash "%{repository}/packaging/linux/install.sh" "%{binaries}" "%{buildroot}" "%{repository}"

%post
%udev_rules_update

%postun
%udev_rules_update

%files
%{_bindir}/ti-respire
%{_bindir}/ti-respire-cli
%{_udevrulesdir}/60-ti-respire.rules
%{_datadir}/applications/ti-respire.desktop
%{_datadir}/icons/hicolor/512x512/apps/ti-respire.png
%{_datadir}/mime/packages/ti-respire.xml
%dir %{_datadir}/licenses/ti-respire
%license %{_datadir}/licenses/ti-respire/LICENSE
%license %{_datadir}/licenses/ti-respire/NOTICE.md
