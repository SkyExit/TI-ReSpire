# TI-ReSpire

TI-ReSpire edits TI-Nspire BASIC and manages `.tns` documents on your PC and on a TI-Nspire CX II connected via USB. Editing works offline. On startup, TI-ReSpire checks GitHub for updates in the background. [Patch notes](docs/Patchnotes.md)

## Create your first library

1. Open **Neues Dokument** (New Document) and use **+ Funktion** to add a public function to the first problem. Use the document tree to add more functions, private helpers, or additional problems.
2. Enter the name, parameters, and TI-Basic code. **Formeln** lets you edit the numerator and denominator directly. **Quelltext** provides a continuous text editor. **Syntax prüfen** checks the active routine, **Alles kompilieren** checks every routine in the document at once, and **Zur Stelle** focuses the field with the error.
3. **Lokal testen** (**Test Locally**) opens the integrated TI-Nspire CX II-T CAS calculator view. It runs all definitions from the selected problem, calls across saved library `.tns` documents and open drafts, persists the last 50 history registers alongside global variables and inline `Define`d functions (manageable in **Variablen und Funktionen** / **Variables & Functions**), accepts both `.` and `,` as scalar decimal separators, displays resolved scientific-notation values for `Request` expressions, lets you click any resolved variable or `x` solution in history to insert it directly into an open prompt or the input bar, and supports symbolic algebra, calculus (`derivative`, `integral`, `limit`, `taylor`, `deSolve`), solvers (`solve`, `cSolve`, `linSolve`, `nSolve`), symbolic linear algebra (`det`, `rref`, `simult`, `eigVl`, `eigVc`), complex numbers, `Request`/`RequestStr` prompts, and persistent session state (`RAD`/`DEG`/`GRAD`, `AUTO`/`EXACT`/`APPROX`, `REAL`/`a+bi`).
4. **Kompilieren & Speichern** compiles the active function (or use **Alles kompilieren & speichern** to compile every routine at once; colored stars in the **Probleme** list track compiled, uncompiled, and error states) and saves the `.tns` file (opening a Save dialog for temporary documents). Or choose **Auf Gerät senden** and select `/MyLib`. Refresh the libraries on the handheld. From another document, select public functions in the catalog or call them as `library\function(…)`. [TI guide to library objects](https://education.ti.com/html/webhelp/EG_TINspire/DE/content/m_libraries/lb_using_library_objects.HTML)

**Lokale Bibliothek** shows a regular folder with its subfolders and modification dates. **Ordnen** moves or renames files. **Gerätebibliothek** opens the handheld's storage, and **Zuletzt übertragen** shows the transfer time in the current session. You can export read-only documents as unchanged TNS copies. A language switcher (`Deutsch` / `English`) and light/dark theme toggle are available in the top bar.

In the calculator view, use your keyboard or the on-screen keys. The up and down arrows browse input history, and the left and right arrows move the cursor. `ctrl` activates the colored secondary functions for the next keypress. Use `var` to insert functions from the open problem into an expression.

## Platforms and USB

| Platform | Package |
| --- | --- |
| Windows x64, Windows ARM64 | `.msi` for the matching architecture |
| Ubuntu x86-64 | `.deb`, built on Ubuntu 24.04 |
| Fedora x86-64 | `.rpm`, built on Fedora 44 |
| CachyOS and Arch x86-64 | `.pkg.tar.zst` |
| macOS Intel and Apple Silicon | Universal `.dmg` for macOS 12 or later |

On Windows, TI-ReSpire uses the existing WinUSB binding. Close TI-Nspire Student Software before transferring files if it has the device open. On Linux, the package installs the udev rule for the CX II. Reconnect the handheld after installation so the rule takes effect in the active desktop session.

## MCP integration

TI-ReSpire provides a local MCP server through `ti-respire-cli mcp`. In the desktop app, select **MCP-Connector** and copy the JSON configuration into Claude, Codex, or Gemini. While TI-ReSpire is running, the server opens and edits documents live (creating unsaved drafts by default unless `save: true` or `save_document` is called) and lets LLMs live-test all saved `.tns` libraries, stored tables/expression functions, open temporary drafts, interactive `Request`/`RequestStr` programs (`inputs`), and persistent CAS calculator sessions (`run_expression` with `use_session: true`, `list_callable_programs`, `reset_calculator`). When the desktop app is closed, all file, CAS, and session tools continue to work offline. The server also exposes the complete CAS & testing documentation as the MCP resource `ti-respire://docs/cas-reference` — see [MCP & CAS reference](docs/MCP.md).

## Development and testing

```sh
cargo test --workspace --locked
cargo run --release --locked
```

Use `ti-respire-cli` to test without the desktop app. `inspect` lists saved definitions, and `build` creates a TNS file from one or more TI-Basic definitions. Use `device-info`, `device-list`, `push`, and `pull` to check transfers. `push` reserves a new name and reads the file back to verify its contents. Set `TI_RESPIRE_HOME` to use a separate directory for settings, drafts, and backups during a test run.

## Build a release locally

The commands below compile both the app and CLI in release mode and write the installer to `.dist/`.

- On **Windows**, double-click `build-windows.bat` or run it in `cmd.exe`. The script detects x64 or ARM64. Use `build-windows.bat x64` or `build-windows.bat arm64` to select the target explicitly. You need Rust with the matching MSVC target and MSVC Build Tools. If WiX is missing, the script installs WiX 5.0.2 with the .NET SDK.
- On **Linux x86-64**, run `./build-linux.sh`. The script builds a `.deb` on Debian and Ubuntu, an `.rpm` on Fedora, and a `.pkg.tar.zst` on Arch and CachyOS. To select a format explicitly, pass `deb`, `rpm`, or `arch`. You need Rust, a native linker, and the tools for your package format. Debian packages require `dpkg-deb` and `objdump`. Fedora packages require `rpmbuild` and the systemd RPM macros. Arch packages require `makepkg` and the dependencies in `packaging/linux/PKGBUILD`.

- On **macOS**, install the Xcode Command Line Tools and build both Rust targets from the project root:

  ```sh
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  export MACOSX_DEPLOYMENT_TARGET=12.0
  cargo build --workspace --locked --release --target aarch64-apple-darwin
  cargo build --workspace --locked --release --target x86_64-apple-darwin
  bash packaging/macos/package.sh target/aarch64-apple-darwin/release target/x86_64-apple-darwin/release .dist
  ```

  The universal disk image contains the app and CLI and uses ad-hoc code signing.

GitHub Actions builds and tests the supported Windows, Linux, and macOS packages. On a push to the default branch, it uploads successful builds to a draft for the Cargo workspace version and takes the release description from [Patchnotes.md](docs/Patchnotes.md). Hardware acceptance tests require a connected CX II. [Repository workflow](workflow.md)
