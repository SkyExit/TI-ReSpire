#!/usr/bin/env bash
set -euo pipefail

if (( $# != 1 )); then
    printf 'Usage: %s <staged-release-dir>\n' "${0##*/}" >&2
    exit 2
fi

release_dir=$(realpath "$1")
if [[ ! -d "$release_dir" ]]; then
    printf 'Release directory does not exist: %s\n' "$release_dir" >&2
    exit 1
fi

shopt -s nullglob
packages=(
    "$release_dir"/TI-ReSpire-*.msi
    "$release_dir"/TI-ReSpire-*.deb
    "$release_dir"/TI-ReSpire-*.rpm
    "$release_dir"/TI-ReSpire-*.pkg.tar.zst
)
shopt -u nullglob

if (( ${#packages[@]} == 0 )); then
    printf 'No staged release packages found in %s; skipping checksums and signatures.\n' "$release_dir"
    exit 0
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/ti-respire-sign.XXXXXX")
trap 'rm -rf -- "$work"' EXIT

gpg_enabled=false
key_fpr=""
gpg_auth_args=()

if [[ -n "${GPG_PRIVATE_KEY:-}" ]]; then
    export GNUPGHOME="$work/gnupg"
    mkdir -p "$GNUPGHOME"
    chmod 700 "$GNUPGHOME"
    printf 'allow-loopback-pinentry\n' > "$GNUPGHOME/gpg-agent.conf"
    gpgconf --kill gpg-agent >/dev/null 2>&1 || true

    if [[ "$GPG_PRIVATE_KEY" == *"BEGIN PGP PRIVATE KEY BLOCK"* ]]; then
        printf '%s\n' "$GPG_PRIVATE_KEY" | gpg --batch --import
    else
        printf '%s' "$GPG_PRIVATE_KEY" | tr -d '\r\n ' | base64 --decode | gpg --batch --import
    fi

    key_fpr=$(gpg --batch --list-secret-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')
    if [[ -z "$key_fpr" ]]; then
        printf 'Failed to determine imported GPG secret key fingerprint.\n' >&2
        exit 1
    fi

    passphrase_file="$work/passphrase"
    printf '%s' "${GPG_PASSPHRASE:-}" > "$passphrase_file"
    chmod 600 "$passphrase_file"
    gpg_auth_args=(--pinentry-mode loopback --passphrase-file "$passphrase_file")

    gpg_enabled=true
    printf 'Imported GPG signing key: %s\n' "$key_fpr"

    pub_key="$release_dir/TI-ReSpire-signing-key.asc"
    gpg --batch --yes --armor --export "$key_fpr" > "$pub_key"

    shopt -s nullglob
    rpm_files=("$release_dir"/TI-ReSpire-*.rpm)
    arch_files=("$release_dir"/TI-ReSpire-*.pkg.tar.zst)
    shopt -u nullglob

    if (( ${#rpm_files[@]} > 0 )); then
        if ! command -v rpmsign >/dev/null 2>&1; then
            printf 'rpmsign is required to sign RPM packages when GPG_PRIVATE_KEY is set.\n' >&2
            exit 1
        fi

        rpm_gpg_cmd="%{__gpg} gpg --homedir ${GNUPGHOME} --batch --no-verbose --no-armor --pinentry-mode loopback --passphrase-file ${passphrase_file} --no-secmem-warning -u %{_gpg_name} -sbo %{__signature_filename} %{__plaintext_filename}"

        mkdir -p "$work/rpmdb"
        rpm --dbpath "$work/rpmdb" --import "$pub_key"
        for rpm_file in "${rpm_files[@]}"; do
            rpmsign --define "_gpg_name $key_fpr" --define "__gpg_sign_cmd $rpm_gpg_cmd" --addsign "$rpm_file"
            rpm --dbpath "$work/rpmdb" --checksig "$rpm_file"
        done
    fi

    for arch_file in "${arch_files[@]}"; do
        gpg --batch --yes "${gpg_auth_args[@]}" --local-user "$key_fpr" --detach-sign --output "${arch_file}.sig" "$arch_file"
        gpg --batch --verify "${arch_file}.sig" "$arch_file"
    done
else
    printf 'GPG_PRIVATE_KEY is not configured; generating SHA256SUMS without GPG signatures.\n'
fi

(
    cd "$release_dir"
    mapfile -t basenames < <(
        for pkg in "${packages[@]}"; do
            basename -- "$pkg"
        done | LC_ALL=C sort
    )
    sha256sum -- "${basenames[@]}" > SHA256SUMS
)

if [[ "$gpg_enabled" == true ]]; then
    gpg --batch --yes "${gpg_auth_args[@]}" --local-user "$key_fpr" --armor --detach-sign \
        --output "$release_dir/SHA256SUMS.asc" "$release_dir/SHA256SUMS"
    gpg --batch --verify "$release_dir/SHA256SUMS.asc" "$release_dir/SHA256SUMS"
    printf 'Prepared checksums and GPG signatures in %s.\n' "$release_dir"
else
    printf 'Prepared checksums in %s.\n' "$release_dir"
fi
