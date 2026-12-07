# Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

## Scope

This policy covers official release artifacts published for **TI-ReSpire** from the public GitHub repository [SkyExit/TI-ReSpire](https://github.com/SkyExit/TI-ReSpire):

- **Windows (`x64` and `arm64`)**: Authenticode signing via SignPath Foundation for the Windows installer packages (`TI-ReSpire-<version>-windows-x64.msi`, `TI-ReSpire-<version>-windows-arm64.msi`) and their embedded executables (`ti-respire.exe`, `ti-respire-cli.exe`).
- **Linux (`x86_64`)**: Release packages (`TI-ReSpire-<version>-ubuntu-amd64.deb`, `TI-ReSpire-<version>-fedora-x86_64.rpm`, `TI-ReSpire-<version>-arch-x86_64.pkg.tar.zst`) are distributed with `SHA256SUMS`, GitHub Artifact Build Provenance Attestations (Sigstore), and—when a release GPG key is configured—embedded RPM signatures, detached Arch `.sig` signatures, and a signed `SHA256SUMS.asc` file.

## Build and Release Provenance

- Signed release artifacts are built exclusively by the public GitHub Actions workflow in [.github/workflows/build.yml](.github/workflows/build.yml) from commits on the repository's default branch.
- Locally built binaries from developer machines are never submitted for release code signing.
- Private Windows code-signing keys are held exclusively in Hardware Security Modules (HSMs) managed by SignPath Foundation. Project maintainers do not have access to the private key material.

## Team Roles and Security Controls

- **Committers and Reviewers**: Repository maintainers of [SkyExit/TI-ReSpire](https://github.com/SkyExit/TI-ReSpire) author, review, and merge source code changes.
- **Approvers**: Designated project maintainers review and approve release signing requests in SignPath before signed Windows artifacts are finalized.
- All GitHub and SignPath accounts with commit, release, or signing approval privileges enforce Multi-Factor Authentication (MFA).

## Privacy and Software Behavior

TI-ReSpire is an offline-first, MIT-licensed desktop and CLI application with no telemetry or user tracking. Details on its single outbound network check (GitHub release update checks) are documented in [PRIVACY.md](PRIVACY.md).

## Key Revocation and Incident Response

If a compromise of the build pipeline, repository credentials, or a signing key is suspected, maintainers will immediately halt releases, notify SignPath to revoke affected signing access or certificates as needed, rotate any affected Linux GPG signing keys, and publish an advisory on [GitHub Releases](https://github.com/SkyExit/TI-ReSpire/releases).
