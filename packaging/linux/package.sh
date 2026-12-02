#!/usr/bin/env bash
set -euo pipefail

format=$1
binaries=$(realpath "$2")
out=$(realpath -m "$3")
repository=$(cd "$(dirname "$0")/../.." && pwd)
version=$(awk -F '"' '/^version = "/ {print $2; exit}' "$repository/Cargo.toml")
tilde='~'
version=${version/-/$tilde}
mkdir -p "$out"

case "$format" in
  deb)
    work=$(mktemp -d "${TMPDIR:-/tmp}/respire-deb.XXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    root="$work/root"
    bash "$repository/packaging/linux/install.sh" "$binaries" "$root" "$repository"
    install -d -m755 "$root/DEBIAN" "$root/usr/share/doc/ti-respire"
    install -m644 "$repository/LICENSE" "$root/usr/share/doc/ti-respire/copyright"
    runtime_libc=$(objdump -T "$binaries/ti-respire" "$binaries/ti-respire-cli" |
      sed -nE 's/.*\(GLIBC_([0-9.]+)\).*/\1/p' | sort -V | tail -n 1)
    if [ -z "$runtime_libc" ]; then
      printf '%s\n' "GLIBC-Version aus den Linux-Binärdateien konnte nicht bestimmt werden" >&2
      exit 1
    fi
    cat > "$root/DEBIAN/control" <<CONTROL
Package: ti-respire
Version: $version
Section: education
Priority: optional
Architecture: amd64
Maintainer: TI-ReSpire contributors <ti-respire@localhost>
Depends: libc6 (>= $runtime_libc), libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcb1, libwayland-client0, fontconfig, xdg-desktop-portal, xdg-utils, curl, udev
Description: TI-Nspire CX II TI-Basic and TNS editor
 Edit native TNS documents, organize ordinary folders, test TI-Basic
 locally and transfer documents to a TI-Nspire CX II handheld over USB.
CONTROL
    for script in postinst postrm; do
      cat > "$root/DEBIAN/$script" <<'POST'
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1 && [ -d /run/udev ]; then
    udevadm control --reload-rules || true
fi
POST
      chmod 0755 "$root/DEBIAN/$script"
    done
    dpkg-deb --root-owner-group --build "$root" "$out/ti-respire_${version}_amd64.deb"
    ;;
  rpm)
    work=$(mktemp -d "${TMPDIR:-/tmp}/respire-rpm.XXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    rpmbuild -bb --define "_topdir $work" --define "version_arg $version" \
      --define "repository $repository" --define "binaries $binaries" \
      "$repository/packaging/linux/ti-respire.spec"
    cp "$work/RPMS/x86_64/"*.rpm "$out/"
    ;;
  *)
    printf '%s\n' "Erwartet deb oder rpm" >&2
    exit 2
    ;;
esac
