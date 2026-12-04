# TI-ReSpire implementation plan

TI-ReSpire is an offline Rust desktop application for TI-Basic and `.tns` documents on the TI-Nspire CX II-T CAS. Initial hardware acceptance takes place on Windows x64 and CachyOS. Two public functions in the same library must be callable from another document on the handheld.

## Architecture and target platforms

The MIT-licensed Cargo workspace separates TI-Basic, TNS documents, USB, local file management, and the user interface. The interface uses iced with the tiny-skia software renderer.

| System | Package | Hardware acceptance |
| --- | --- | --- |
| Windows x64 | Native installer | Alternate between both apps using the existing TI WinUSB driver |
| CachyOS and Arch x86-64 | Arch package with a udev rule | Test on CachyOS first, then separately on Arch |
| Ubuntu and Fedora x86-64 | `.deb` and `.rpm` | Install and transfer as a standard desktop user |
| Windows ARM64 | Native ARM64 installer | Verify the native WinUSB binding on ARM hardware |
| macOS Apple Silicon and Intel | Universal `.app` in a `.dmg` | Verify detection and transfers on both architectures |

## Libraries and USB

- A regular folder serves as the local library. The app creates folders and imports, exports, moves, and renames files. It shows each file's name, folder, size, and modification date. File system events refresh the view. Documents load when opened.
- `nusb` detects the handheld on startup and when it is plugged in. A Rust implementation of the CX II file protocol reads the model, TI-OS version, and directories, including `MyLib`. Users can download documents and explicitly upload them after editing. Device data and local transfer times have distinct labels.
- Local saves are atomic. Before overwriting a file on the device, the app backs up the previous bytes locally and checks the current state. After uploading, it reads the file back to verify the transfer. Drafts remain available after cancellation. Users can save an additional copy if there is a conflict.

## TNS compiler and interface

- The codec preserves existing problems, pages, and resources. The app opens files read-only if their variant cannot be safely edited. The TI files `linalgcas.tns` and `numtheory.tns` are local reference files for comparing imports. [TnsTools](https://github.com/MaksimirKurtov/TnsTools)
- The compiler checks `Func`, `Prgm`, expressions, and library definitions. Diagnostics identify the problem, function, line, and column. A compiled TNS contains both the editable source and the definitions callable on the handheld. Intermediate versions with errors remain available as drafts.
- A document can contain several problems and functions. Each function can be local, `LibPriv`, or `LibPub`. The action for adding a library function creates it in the first problem. During transfer, the app shows the `MyLib` destination and prompts users to refresh the libraries afterward. [TI guide to library objects](https://education.ti.com/html/webhelp/EG_TINspire/DE/content/m_libraries/lb_using_library_objects.HTML)
- The workspace shows the local library, handheld, problem tree, editor, and formula palette. Fractions, powers, roots, and matrices render from the expression tree. Users can edit numerators and denominators directly in the program line.
- The calculator view uses the same formula rendering. Its local interpreter evaluates exact fractions, control flow, custom functions, lists, matrices, and `simult` for linear systems. Users can cancel programs. The preview reports unsupported calls during execution. [TI CAS reference](https://education.ti.com/html/eguides/discontinued/graphing/EN/TI-NspireCAS-Reference-Guide_EN.pdf#page=169)

## Acceptance criteria

1. On Windows x64 and CachyOS, the app detects the connected handheld, lists its files, and transfers a test file whose hash matches when read back. Reconnect the handheld and verify that the TI app can then access it on Windows.
2. The compiler builds `formeln.tns` with two public functions and one private helper. The handheld catalog lists the public names. Calling `formeln\mittel2(1,2)` from another document returns exactly `3/2`.
3. A TNS file with a second problem and a non-program page still works on the handheld after editing. Tests cover external file changes, conflicts, and cancellation.
4. The app and handheld agree on test programs that use fractions, lists, and matrices. Local tests also check singular matrices, invalid dimensions, cancellation, and the location of invalid formula input.
5. Measure release builds with 1,000 documents, an editor, and a connected handheld. The idle targets are below 200 MB RAM and below 0.5% of one CPU core averaged over 60 seconds. An active editor may use 200–300 MB. Run an installation and USB test for each additional package.
