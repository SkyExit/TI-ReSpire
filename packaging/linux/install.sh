#!/usr/bin/env bash
set -euo pipefail

binaries=$1
dest=$2
repository=$3
assets="$repository/packaging/linux"

install -Dm755 "$binaries/ti-respire" "$dest/usr/bin/ti-respire"
install -Dm755 "$binaries/ti-respire-cli" "$dest/usr/bin/ti-respire-cli"
install -Dm644 "$assets/60-ti-respire.rules" "$dest/usr/lib/udev/rules.d/60-ti-respire.rules"
install -Dm644 "$assets/ti-respire.desktop" "$dest/usr/share/applications/ti-respire.desktop"
install -Dm644 "$repository/crates/desktop/assets/ti-respire.png" "$dest/usr/share/icons/hicolor/512x512/apps/ti-respire.png"
install -Dm644 "$assets/ti-respire-mime.xml" "$dest/usr/share/mime/packages/ti-respire.xml"
install -Dm644 "$repository/LICENSE" "$dest/usr/share/licenses/ti-respire/LICENSE"
install -Dm644 "$repository/NOTICE.md" "$dest/usr/share/licenses/ti-respire/NOTICE.md"
