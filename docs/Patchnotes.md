# Patch Notes

This history summarizes the changes recorded in each beta version. The next version is still in development.

## v0.7.1-BETA

- TI-ReSpire automatically dismisses recognized German TI-OS transfer confirmations on supported CX II handhelds after successful uploads, downloads, and live document synchronization. Upload verification, including temporary-file cleanup when replacing a document, is covered.
- Fixed USB screen captures containing an extra padding byte after a short aligned NNSE frame.

## v0.7.0-BETA

- The **Live Calculator** preview syncs saved calculations from a USB-connected TI-Nspire CX II. Create or select a Calculator document and press **Ctrl+S** on the handheld after calculating. The `get_live_handheld` MCP tool can read the saved inputs and results when the MCP client uses the updated CLI.
- Use **Copy LaTeX** on a synced row to copy the input and the handheld's displayed result together with any program output.
- Restored Linux installation package builds and added a universal macOS disk image for Intel and Apple Silicon Macs.

## v0.6.0-BETA

- The main window opens at 1230 × 960 logical pixels so the calculator keypad fits in the default view.
- The gear beside the version opens Settings for update checks, interface language, light or dark mode, number display, and cache cleanup. Settings and the MCP Connector close with a short animation via the close button, Escape, or a click outside the dialog.
- Calculator results, numerical fallback results, and numeric Request values share the same decimal-place, notation, and separator settings. The calculator reapplies these settings to existing history. Exact fractions and program text retain their original form.
- Routine labels in the Problems viewer stay on one line and truncate with a tooltip as the panel narrows. Linux builds supply the application ID used by the desktop launcher for the window icon.
- Added `polyEval`, list support for `mid`, and list, matrix, and tolerance support for `exact`. Fixed Unicode transpose and added TI keyboard shortcuts including `@t`, `@E`, and `@>Decimal`.

## v0.5.5-BETA

- **Scalar Decimal Comma Input**: Both `,` and `.` are now accepted seamlessly as decimal separators for scalar expressions in interactive `Request` prompts and calculator input (while preserving list/matrix separators, multi-argument function calls, and `RequestStr` strings).
- **Scientific-Notation Request Resolution**: Expressions entered in interactive `Request` prompts (such as `0.7024*10^5`) are now resolved right behind the entered expression in the history and LCD display in scientific notation (`= 7,0240E4` / `= 7.0240E4` matching the active display language).
- **Clickable Prompt & Solver Results**: Individual resolved `Request` variable values as well as `solve`/`x` results and expression outputs in calculator history can now be clicked to insert their value directly into an open `Request` prompt (or into the calculator input field when no prompt is active).
- **Display Language Switcher (DE / EN)**: Added a persistent language selector in the top bar offering German (`Deutsch`, default) and English (`English`) across the entire desktop UI, while keeping all source code, comments, and documentation in English.

## v0.5.4-BETA

- **MCP-Connector & Authoring**: Added `delete_definition`, `reorder_definitions`, `batch_upsert_definitions` (atomic multi-routine updates with single-step undo in live mode), `position` support in `upsert_definition`, compact `include_bodies: false` mode in `read_document`, and `document` filtering in `list_callable_programs`. Updated `docs/MCP.md` and the MCP server `instructions` with binding conventions for formula libraries.
- **Editor Compile All**: Added **Alles kompilieren** and **Alles kompilieren & speichern** (**Alles kompilieren & hochladen** for device documents) to compile every definition across all problems in one step, update all status stars in the **Probleme** tree simultaneously, and focus the first failing routine.
- **Calculator Input & History**: Cleared the input field immediately after submitting an expression while keeping the executed command and its result visible on the LCD and in the history log, and ensured `↑`/`↓` history browsing steps only through executed commands (never interactive `Request` answers).
- **Persistent Variables & Functions**: Persisted global calculator variables, inline `Define`d functions, `ans`, and CAS mode settings across restarts in `AppData`, and added the **Variablen und Funktionen** sidebar panel with per-entry deletion, one-click **`a–z` löschen** for single-letter variables, and **Alles löschen** (preserving command history).
- **CAS Solver**: Added unexpanded term isolation for nested equations in `solve` and a controlled multi-scale numerical fallback for univariate equations inside `approx(solve(..., x))` when symbolic solving cannot isolate transcendental expressions.

## v0.5.3-BETA

- **MCP-Connector**: Simplified the MCP Connector modal to show and copy the JSON configuration (`TI_RESPIRE_HOME` bound automatically) for Claude, Codex, or Gemini, added `opened_in_editor` reporting on `open_document`, added single-routine or full-document `save_document` compilation in both live and offline modes, allowed CAS binder variables (e.g. `solve(..., x)`) in MCP-authored expressions, and automatically cleaned up stale desktop bridge files when the UI process has exited.
- **Calculator History**: Listed every `Request`/`RequestStr` prompt and answer plus every `Disp` string and result on its own line inside a single history register (separated by horizontal dividers), used a more compact font with line wrapping, showed prior inputs live during multi-prompt runs, and persisted the last 50 registers across restarts regardless of entry size.
- **Editor & Per-Function Compilation**: Wrote out full toolbar button labels (**Kopie speichern**, **Auf Gerät senden**), added hover tooltips on truncated labels only when text is clipped, fixed **Kompilieren & Speichern** to open a Save dialog for unsaved temporary documents, compiled only the currently open function when saving while preserving uncompiled sibling functions, and added colored compile-status stars in the **Probleme** viewer.
- **CAS & TI-Basic Fixes**: Fixed `solve` for radical equations scaled by symbolic constants (such as `2*π*sqrt(x^3/μ)=T`), switched candidate verification to relative equation scaling, and rejected `Request`/`RequestStr` inside `Func` definitions at compile time.

## v0.5.2-BETA

- Close the desktop MCP bridge on exit while keeping independently started CLI sessions available. Retry a Windows update after the CLI from that installation has exited.
- Space the calculator's secondary key labels and add comparison operators, constants, angle degrees, and an nth-root template.
- Display nested fractions with measured fraction bars. Edit the numerator and denominator separately and select a fraction before deleting it.
- Run package builds on pushes to the main branch, on pull requests, and on manual dispatch. Release tags no longer start an additional build.

## v0.5.1-BETA

- Loaded non-program symbols from `.tns` documents (stored variables/string matrices such as `lib_strings_*` and one-line expression functions such as `dn_order`) into `ti-tns`, `LibraryCatalog`, and `LibrarySet` while keeping `.tns` saving byte-preserving.
- Added support for TI-Nspire PUA integer symbol `\u{f042}` (`@n`), placeholder `?`, empty `Prgm`/`Func` definitions, string/mixed matrices across `rowDim`/`subMat`/`augment`/`^T`, `zeros` with a variable list, symbolic `nCr`/`nPr`, fourth `when` unknown branch, real power equations in `solve`, and `AUTO`-mode contagious float propagation.
- Enforced strict TI-Nspire cross-document access rules so `LibPriv` definitions and library variables are only callable inside their own library (or open drafts), not via qualified calls from unrelated documents.

## v0.5.0-BETA

- Added a native pure-Rust Computer Algebra System (CAS) modeled after the TI-Nspire CX II-T CAS, supporting symbolic simplification, exact radicals, complex numbers, algebra (`solve`, `cSolve`, `zeros`, `cZeros`, `linSolve`, `nSolve`, `factor`, `cFactor`, `expand`, `propFrac`, `comDenom`, `completeSquare`, `tExpand`, `tCollect`), calculus (`derivative`, `integral`, `nDeriv`, `nInt`, `limit`, `taylor`, `∑`, `∏`, `impDif`, `tangentLine`, `normalLine`, `fMin`, `fMax`, `deSolve`), and symbolic linear algebra (`det`, `rref`, `simult`, `eigVl`, `eigVc`, `dotP`, `crossP`, `M - λ`, `M^-1`, `M^T`).
- Upgraded the desktop calculator with persistent session variables and inline `Define`d functions, `RAD`/`DEG`/`GRAD`, `AUTO`/`EXACT`/`APPROX`, and `REAL`/`a+bi` mode toggles, `ctrl+enter` approximate evaluation, interactive `Request`/`RequestStr` prompts, and expanded CAS palettes.
- Both the desktop calculator and MCP tools (`run_expression`, `list_callable_programs`, `reset_calculator`) can now call functions and programs across all saved library `.tns` documents and all open temporary drafts, with identical deterministic behavior on Windows and Linux.

## v0.4.3-BETA

- Windows updates preserve the existing installation scope and directory, provide an installation log, and recover from failed installation attempts.
- Public documentation and MCP instructions are available in English.
- If the built-in updater closes v0.4.1-BETA or v0.4.2-BETA before starting the installer, run the v0.4.3-BETA Windows MSI and select the scope and folder of your existing installation.

## v0.4.2-BETA

- Create unsaved documents through MCP and edit them live before saving. New documents can also be saved to a specified path.
- Supply answers to TI-Basic `Request` prompts when running programs through MCP and read the prompts, answers, and output in order.

## v0.4.1-BETA

- Refined the editor and calculator interfaces, including syntax highlighting.
- Improved document recovery, Windows packaging, and update handling.

## v0.4.0-BETA

- Added MCP integration for working with TI-ReSpire documents and the editor.
- Expanded editor features, document checks, and TI-Basic parsing.
- Improved update handling and added local build scripts for Windows and Linux.

## v0.3.0-BETA

- Improved the editor, calculator, and document browsing experience.
- Expanded device and file handling and improved recovery of work in progress.

## v0.2.1-BETA

- Improved release packaging and automated release draft preparation.

## v0.2.0-BETA

- Added update checks and refreshed application icons.
- Improved editing, document listings, and TI-Basic document checks.
- Updated installation packages across supported platforms.

## v0.1.0-BETA

- Introduced the TI-ReSpire desktop application for editing TI-Nspire BASIC and managing `.tns` documents.
- Added a local calculator preview, document libraries, USB device transfers, and a command-line interface.
