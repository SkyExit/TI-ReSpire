# TI-ReSpire

TI-ReSpire edits TI-Nspire BASIC and manages `.tns` documents on your PC and on a TI-Nspire CX II connected via USB. Editing works offline. On startup, TI-ReSpire checks GitHub for updates in the background. [Patch notes](Patchnotes.md) · [Code signing policy](CODE_SIGNING_POLICY.md) · [Privacy policy](PRIVACY.md) · [Implementation plan](IMPLEMENTIERUNGSPLAN.md)

## Create your first library

1. Open **Neues Dokument** (New Document) and use **+ LibPub-Funktion** to add a public function to the first problem. Use the document tree to add more functions, private helpers, or additional problems.
2. Enter the name, parameters, and TI-Basic code. **Formeln** lets you edit the numerator and denominator directly. **Quelltext** provides a continuous text editor. **Syntax prüfen** reports the line and column, and **Zur Stelle** focuses the field with the error.
3. **Lokal testen** opens the calculator view. It runs definitions from the selected problem and supports exact fractions, loops, lists, matrices, and `simult`. The handheld may support additional calls.
4. Save the file or choose **Auf Gerät …** and select `/MyLib`. Refresh the libraries on the handheld. From another document, select public functions in the catalog or call them as `library\function(…)`. [TI guide to library objects](https://education.ti.com/html/webhelp/EG_TINspire/DE/content/m_libraries/lb_using_library_objects.HTML)

**Lokale Bibliothek** shows a regular folder with its subfolders and modification dates. **Ordnen** moves or renames files. **Gerätebibliothek** opens the handheld's storage, and **Zuletzt übertragen** shows the transfer time in the current session. You can export read-only documents as unchanged TNS copies.

In the calculator view, use your keyboard or the on-screen keys. The up and down arrows browse input history, and the left and right arrows move the cursor. `ctrl` activates the colored secondary functions for the next keypress. Use `var` to insert functions from the open problem into an expression.

## Platforms and USB

| Platform | Package |
| --- | --- |
| Windows x64, Windows ARM64 | `.msi` for the matching architecture |
| Ubuntu x86-64 | `.deb`, built on Ubuntu 24.04 |
| Fedora x86-64 | `.rpm`, built on Fedora 44 |
| CachyOS and Arch x86-64 | `.pkg.tar.zst` |
| macOS Intel and Apple Silicon | Manual build recipe for a universal `.dmg` on macOS 12 or later |

On Windows, TI-ReSpire uses the existing WinUSB binding. Close TI-Nspire Student Software before transferring files if it has the device open. On Linux, the package installs the udev rule for the CX II. Reconnect the handheld after installation so the rule takes effect in the active desktop session.

## MCP integration

TI-ReSpire provides a local MCP server through `ti-respire-cli mcp`. In the desktop app, select **MCP-Connector** and copy the configuration into your MCP client. While TI-ReSpire is running, the server can open and edit documents live. New documents open as unsaved drafts by default in live mode. Use `save_document` or create with `save: true` to write the document to disk.

## Development and testing

```sh
cargo test --workspace --locked
cargo run --release --locked
```

Use `ti-respire-cli` to test without the desktop app. `inspect` lists saved definitions, and `build` creates a TNS file from one or more TI-Basic definitions. Use `device-info`, `device-list`, `push`, and `pull` to check transfers. `push` reserves a new name and reads the file back to verify its contents. Set `TI_RESPIRE_HOME` to use a separate directory for settings, drafts, and backups during a test run.

## Build a release locally

Both scripts in the project root build the app and CLI in release mode and write the installer to `.dist/`.

- On **Windows**, double-click `build-windows.bat` or run it in `cmd.exe`. The script detects x64 or ARM64. Use `build-windows.bat x64` or `build-windows.bat arm64` to select the target explicitly. You need Rust with the matching MSVC target and MSVC Build Tools. If WiX is missing, the script installs WiX 5.0.2 with the .NET SDK.
- On **Linux x86-64**, run `./build-linux.sh`. The script builds a `.deb` on Debian and Ubuntu, an `.rpm` on Fedora, and a `.pkg.tar.zst` on Arch and CachyOS. To select a format explicitly, pass `deb`, `rpm`, or `arch`. You need Rust, a native linker, and the tools for your package format. Debian packages require `dpkg-deb` and `objdump`. Fedora packages require `rpmbuild` and the systemd RPM macros. Arch packages require `makepkg` and the dependencies in `packaging/linux/PKGBUILD`.

GitHub Actions builds and tests the supported Windows and Linux packages. On a push to the default branch, it uploads successful builds together with `SHA256SUMS`, GitHub Build Provenance Attestations, and configured platform signatures to a draft for the Cargo workspace version and takes the release description from [Patchnotes.md](Patchnotes.md). Hardware acceptance tests require a connected CX II. [Repository workflow](workflow.md)

## Release signing and verification

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/). See [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md) and [PRIVACY.md](PRIVACY.md) for signing controls and privacy details.

- **Windows**: Official release `.msi` installers built by GitHub Actions are Authenticode-signed through SignPath Foundation once configured.
- **Linux and Windows provenance**: Verify any downloaded release package against its GitHub Actions build attestation with:

```sh
gh attestation verify <downloaded-package> --owner SkyExit
```

- **Checksums and optional GPG signatures**: Verify release hashes with `sha256sum -c SHA256SUMS`. When a release includes `TI-ReSpire-signing-key.asc` and `SHA256SUMS.asc`, import the key and verify with `gpg --import TI-ReSpire-signing-key.asc` followed by `gpg --verify SHA256SUMS.asc SHA256SUMS` (and `rpm --checksig` for `.rpm` or `gpg --verify` for `.pkg.tar.zst.sig`).
