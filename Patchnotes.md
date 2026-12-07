# Patch Notes

This history summarizes the changes recorded in each beta version. The next version is still in development.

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
