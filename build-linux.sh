#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )); then
    printf 'Aufruf: %s [deb|rpm|arch]\n' "${0##*/}" >&2
    exit 2
fi

if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]]; then
    printf '%s\n' 'Der Linux-Paketbau setzt Linux auf x86-64 voraus.' >&2
    exit 2
fi

format=${1:-}
if [[ -z $format ]]; then
    if [[ -r /etc/os-release ]]; then
        . /etc/os-release
    fi
    case " ${ID:-} ${ID_LIKE:-} " in
        *" arch "*|*" cachyos "*) format=arch ;;
        *" fedora "*) format=rpm ;;
        *" debian "*|*" ubuntu "*) format=deb ;;
    esac
fi

repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd "$repository"
out="$repository/.dist"
CARGO_TARGET_DIR=$(realpath -m -- "${CARGO_TARGET_DIR:-target}")
export CARGO_TARGET_DIR

case "$format" in
    deb|rpm)
        cargo build --workspace --locked --release
        exec bash packaging/linux/package.sh "$format" "$CARGO_TARGET_DIR/release" "$out"
        ;;
    arch)
        mkdir -p "$out" "$CARGO_TARGET_DIR/makepkg"
        cd packaging/linux
        TI_RESPIRE_REPO="$repository" PKGDEST="$out" PKGEXT=.pkg.tar.zst \
            BUILDDIR="$CARGO_TARGET_DIR/makepkg" exec makepkg --force
        ;;
    *)
        printf '%s\n' 'Kein Paketformat gewählt. Verwende deb, rpm oder arch.' >&2
        exit 2
        ;;
esac
