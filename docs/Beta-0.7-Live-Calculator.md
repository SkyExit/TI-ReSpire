# Live Calculator for v0.7.0-BETA

## Release criteria

When TI-ReSpire detects a compatible handheld over USB, show **Live-Rechner** (**Live Calculator**) directly below **Rechneransicht** (**Calculator**) and above **Variablen und Funktionen** (**Variables & Functions**) in the left sidebar. Opening the view shows the selected handheld and its connection status. Start mirroring from the view. Show the complete native Scratchpad Calculate entry before Enter, including incomplete expressions, templates, and selection. Mirror the cursor when the source provides it. Use TI-ReSpire's existing math rendering for fractions, roots, powers, and other supported templates. Keep the handheld view read-only from the PC.

On disconnect, clear the device's displayed state, hide the sidebar item if no compatible device remains, and go back to **Calculator** if the live view was open. A reconnect or a change of device starts a new session and requests its initial state. If the device is busy or its firmware cannot provide the requested data, give the corresponding status in the view.

Release the feature in v0.7.0-BETA only if the mirror matches the handset throughout the hardware tests. Compare keypress reconstruction in the prototype. The public feature requires exact expression state and reliable resynchronization.

Synchronize the active Scratchpad angle unit and other evaluation settings, including calculation mode and real or complex format, alongside the open expression. Take these settings from the same device session. On request, Codex can read the pending expression and the submitted expressions and results collected since live mirroring started. Keep this history in memory for the active session. Use the existing calculator's 50-entry limit as a starting point for the prototype.

## Current hardware baseline

On 2026-12-11 the running desktop process initially pointed to `target/x86_64-pc-windows-msvc/debug/ti-respire.exe`. After a normal close and restart from `target/debug/ti-respire.exe`, the registered MCP server returned `mode: "live"`, `version: "0.6.0-BETA"`, and `handheld_scratchpad.status: "disconnected"`. Both builds used the workspace version at the time. The executable paths distinguish the two builds.

With the handheld present, Windows Plug and Play reported `0451:E022` started with `winusb.inf`. The corrected Windows build passed device enumeration, `device-info`, and `device-list /` before and after unplugging and reconnecting the CX II-T CAS. The device reported TI-OS `6.3.0.119`. The trace for the documented services used USB configuration 1 with 512-byte bulk endpoints `0x81` and `0x01` and showed no NNSE rejection. The 102 workspace tests passed, including the MCP bridge and USB parser tests.

The registered MCP server reported `exact_source_unavailable`, then `disconnected` on unplug, then `exact_source_unavailable` on reconnect. Opening **Device Library** loaded the model, firmware, and root listing over the normal desktop read path. **Live Calculator** and MCP then showed the firmware version from that read. This verifies connection and device metadata on Windows. The native Scratchpad expression and active settings remain unverified.

## NNSE failure investigation

The outer NNSE header is 12 bytes. Its big-endian length field at byte offsets 6 and 7 includes the header. The checksum is the one's complement of a folded 16-bit sum. TI-ReSpire's 1,472-byte ceiling follows its 1,440-byte NavNet payload budget plus both headers and the extended length field. The libnspire reference allocates 1,484 bytes for a received NNSE message. Its buffer size provides no evidence that the earlier presenter response used a larger valid frame. Keep the current limit pending a trace that establishes the frame boundaries and length. [libnspire CX II framing](https://github.com/Vogtinator/libnspire/blob/master/src/cx2.cpp)

The length error means the parser read a value outside its accepted range at the expected header offset. It does not show whether that offset still pointed to the start of a frame. There is no captured failing frame in the local test data. Synthetic fixtures cover short and long declared lengths, an incorrect checksum, fragmented and consecutive frames, and a maximum-length frame followed by a zero byte outside the declared length. The old parser could attempt a NavNet service disconnect after rejecting a malformed frame. The corrected link blocks subsequent sends, including that disconnect. The hardware restart trigger remains unknown.

Set `TI_RESPIRE_TRACE_USB=1` for header diagnostics when checking the documented device-info and file services. Rejections include the declared length, bytes buffered at the point of rejection, and the configured limit. Record the preceding transfer boundaries and headers with any failure. The experimental presenter probe stays disabled.

## Evidence for a native data source

The documented `0x4020` and `0x4060` services provide device metadata and file access. TI documents screen output and keypress history for Live Presenter. The installed Student Software contains actions that delegate to the presenter application. Neither the published interfaces nor the local inspection established a command or payload for the open native expression. TI CX II Connect lists screen capture, file transfer, OS updates, and exit from Press-to-Test. [NavNet services](https://www.hackspire.org/USB_Protocol/#service-identifiers) · [TI Live Presenter guide](https://education.ti.com/html/webhelp/EG_TINspire/EN/content/m_livepres/m_livepres.HTML) · [TI CX II Connect guide](https://education.ti.com/html/eguides/nspire/EG_Nspire/EN/content/eg_cxiiconnect/m_cxiiconnect/cxc_getstart.HTML)

TI's Lua API can read an editor object's expression, cursor, and selection through `D2Editor:getExpressionSelection()`. The documented example uses an editor created by the script. The ASI library can exchange serial data supplied by a Lua script. TI also documents applying default Scratchpad settings from Teacher Software, which changes device state. Reading the native input buffer and active evaluation settings still needs a verified source. [TI Lua API guide](https://education.ti.com/~/media/F7BE06D4635C4C739129B174C4B0CAA2#page=23) · [TI ASI guide](https://education.ti.com/html/webhelp/EG_TINspireLUA/EN/content/libraries/stem-iolib/asilibrary.htm) · [TI remote handheld settings](https://education.ti.com/html/webhelp/eg_tinspire/en/content/m_connhh/ch_preparing_hh_remotely.HTML)

### Community implementations

| Project | Evidence relevant to this feature |
|---|---|
| [nspire-analyst](https://github.com/IssamBenAhmed/nspire-analyst) | Its Windows NNSE worker exposes metadata, files, screen pixels, and host-to-handheld key injection. Its transport and disconnect handling provide another reference for the USB baseline. |
| [mordecai-llm](https://github.com/pjjdegnan/mordecai-llm#how-it-works) | Reports bidirectional NavNet exchange on a CX II while its own handheld application is open. The app supplies the text. |
| [NspireAI](https://github.com/TypeThe0ry/NspireAI/blob/main/docs/test-status.md) | Builds its own input line and a custom NavNet service. Its hardware report separates host readiness and enumeration from a verified request and response. Its published test status still lacks a trusted device-originated application response. |
| [Nspire Codex Remoter](https://github.com/gfhdhytghd/nspire_codex_remoter#architecture) | Uses the file service to exchange sequenced messages between a host and its own handheld app. It is an example of application-level transport. |
| [reliasdomi/ti-nspire-mcp](https://glama.ai/mcp/servers/reliasdomi/ti-nspire-mcp) and [Antniom/TI-Nspire-MCP](https://github.com/Antniom/TI-Nspire-MCP) | The first documents framebuffer and file tools. The second automates the desktop Student Software. |

These projects establish several ways to move data between endpoints. A read interface for the open native expression, selection, and evaluation settings remains the missing part.

### Teacher Software access

TI-Planet describes a 90-day trial for the archived Windows Teacher Software 5.4.0.257. On 2026-12-11 the archive delivered the installer, and Windows verified its Texas Instruments signature. The installer was examined as a file. Trial activation and Live Presenter compatibility with TI-OS 6.3.0.119 remain untested. TI Germany also advertises free single-user licenses for educators. Its request form redirected to TI's error page during the check. Current account-based licensing is described in the TI sign-in guide. [TI-Planet trial listing](https://tiplanet.org/forum/newspage.php?archive=09_2022&f=49) · [Archived installer](https://tiplanet.org/forum/archives_voir.php?id=2836121) · [TI Germany educator offer](https://education.ti.com/de/teachers) · [TI account sign-in guide](https://education.ti.com/html/eguides/nspire/EG_Nspire/DE/content/m_acctsignin/m_acctsignin.HTML)

## Compare the options on the same keystrokes

| Candidate | What the prototype observes | What qualifies it |
|---|---|---|
| Current formula state | An initial expression, selection, and settings, then a state update after every edit or settings change. | Exact initial state, selection, edits, templates, and evaluation settings. Compare cursor position when provided. |
| Editor change events | Insertions, deletions, selections, or cursor changes from a known initial state. | Reconstructs every tested state and can recover the authoritative state after a dropped event or reconnect. |
| Keypress events | Individual keys, modifiers, and any repeat information the device sends. | Run this in the prototype against the same tests and record the first divergence. This candidate stays in testing if it cannot recover exact state. |

Student Software is available for the USB and document-transfer baseline. A capture from the official Live Presenter on a CX II-T CAS would let us check whether its exchange contains any structured editor state in addition to its documented screen and keypress data. TI documents that the keypress history shows a held key only once. The released feature requires a documented read interface or captured editor state that agrees with the handheld before Enter. Use a disposable expression and the handheld display as the reference at each checkpoint. Scratchpad exports can serve as references for submitted expressions. [TI keypress history guide](https://education.ti.com/-/media/F8391C49502E4BEAB3EF14D083BE2C1F#page=180)

For an official Presenter capture, start with an unsubmitted `12+3` already in Scratchpad Calculate before starting the session. Then edit the middle of the expression and replace a selection while leaving the result unsubmitted. In a separate pass, change RAD to DEG with the same expression open. Compare captured messages offline for structured initial state and updates. Only use a device request in TI-ReSpire after establishing its read behavior and response format.

## Joint hardware tests

Use a spare test entry and record the OS version, platform, candidate, and first failing checkpoint. Keep the formula and cursor in view at each checkpoint when comparing candidates.

| Test | Procedure | Pass condition |
|---|---|---|
| USB baseline | Run `cargo run --locked --offline --bin ti-respire-cli -- devices`, then replace `devices` with `device-info` and `device-list /`. Repeat after one unplug/replug. | The CLI finds exactly the connected device, returns the model and TI-OS version, and can list the root before and after reconnect. |
| Sidebar and hotplug | Start TI-ReSpire unplugged. Plug in while on another page. Open **Live Calculator**, unplug, and reconnect. | The item appears immediately below **Calculator** on detection, disappears on unplug, and returns on reconnect. A detached session cannot update the new view. |
| Initial and pending entry | Type `12+3` on the handheld before starting mirroring. Start mirroring, then type another digit without pressing Enter. | The view loads the existing expression, then updates before Enter. Compare the cursor when provided. |
| Mid-expression edits | Enter `12+3` without submitting. Move left twice from the end, delete the `2`, and type `4`. Hold Left briefly, then select and replace part of the expression. | Checkpoints match `12+3`, `1+3`, and `14+3`, and the selection is identical. If the source provides a cursor, both views agree after a held key. |
| Templates and paste | Use native templates to enter a fraction with a square root in its denominator. Move between fields, insert a power, and paste a previously entered expression into the numerator. | The mirrored expression preserves nesting, field placement, selection, and any empty placeholder. |
| Incomplete and submitted input | Type `sin(` and leave it open. Replace it with `14+3` and press Enter. Press Up to reuse the calculation. | Incomplete input appears as typed, the confirmed result is `17`, and recalled input matches the handheld. |
| Evaluation settings | Compare `sin(30)` with RAD and DEG, then change calculation mode and real or complex format from the handheld. Check the settings again after reconnecting with an unsubmitted expression. | Each setting is reported from the active Scratchpad before Enter and restored from the device after reconnect. The local CAS uses the synchronized settings when asked to verify the expression. |
| MCP session context | Submit `14+3` and `ans*2`, then begin a third expression without Enter. Ask Codex to check it. Repeat after reconnecting and starting a new session. | The request returns the open formula and the two submitted rows with results `17` and `34` in order. A fresh session returns only its own rows. |
| Rate and recovery | Perform 100 mixed edits including rapid key repeats. Disconnect during an edit, reconnect, then switch away from Scratchpad and back. | Every checkpoint matches. No stale formula is presented as current. Report latency from receipt on the PC to paint, with a proposed p95 target of 100 ms. |
| Files and second device | While mirroring, read a device folder. If a second handheld is available, select it, then disconnect it. | File access and live updates stay responsive. Any pause or reconnect is visible. A formula from one device never appears under the other. |
| Desktop regression | Repeat without USB, then with USB in both themes and languages, using the default window and a narrow window. Use the existing calculator and editor. | Sidebar order and labels stay correct, existing keyboard actions work, and the live view uses its own state. |

## Implementation and automated coverage

1. Confirm USB enumeration and a read-only device-service round trip on Windows. Use Arch or CachyOS for the second physical validation. Investigate platform differences before enabling the feature on other targets.
2. Prototype the three candidates behind the same view-state interface. Use one owner for each USB session so live reads and file operations are coordinated. Tie incoming data to the selected device and current session. Treat an incomplete frame or a missing update as a resynchronization case.
3. Add tests for decoding representative messages and replaying the editing steps above. Include malformed, truncated, duplicate, out-of-order, and delayed updates, device switches, disconnects, and resumptions. Compare the resulting expression, cursor, selection, and status after each update.
4. Add desktop tests using the existing offscreen UI test helpers. Cover sidebar ordering and visibility, closing the live view on disconnect, both languages and themes, and switching between local Calculator and Live Calculator. Test the MCP read path with available, disconnected, and stale sessions.
5. Run `cargo test --workspace --locked --offline` and the joint hardware suite before releasing the feature. Capture an OS version and platform for each physical pass. Choose the supported mode with the user based on the observed accuracy and latency.

MCP access is read-only and tied to the selected live device. Compare a suspected correction in the existing local CAS when enough settings and prior values are available.

## Prototype available in the workspace

The connected-device sidebar, Live Calculator `.tns` Document Sync (`0x4060` `SYNC`, automatically pulling exact Calculator rows, `<r2dtotree>` pending expressions, `<sp:intr>` output, and `<sp:ctxt>` settings from `/live.tns` or any chosen `.tns` document on `Ctrl+S`), one-click `/live.tns` creation (`Document::new_calculator_tns`), opt-in handheld display view (`0x4052` Live Presenter with automatic `0x4024` Screen RLE fallback, hidden by default behind a toggle button), USB arbitration gate (`UsbGate`), `get_live_handheld` MCP tool (`source: "device_tns"`, with `include_image: true` opt-in), and CLI diagnostics (`screenshot`, `live-probe`, `scratchpad-reference`) are now implemented.

Disassembly of the installed **TI-Nspire CX CAS Premium Teacher Software** (`navnet.dll`, `navnet.jar`, `livepresenter.jar`, `navbackend.jar`) confirmed that TI-OS exposes no native service to read the unsubmitted Scratchpad text buffer or active evaluation settings directly; `0x4060` (`SYNC`) provides exact `.tns` Calculator documents once saved (`Ctrl+S`), `0x4052` (`PRESENTATION`) streams 320×240 RGB565 frames (`COMPKEY_FRAME = 65` / `COMPDEL_FRAME = 66` with `RLE2_32bit_count32bits` + XOR delta) plus `-`-delimited keypress tokens (`keyPressedData`), and `0x4024` (`TI_NN_SCREEN_CAPTURE_RLE`) provides single-frame captures. `wire.rs` was also updated to accept 1,484-byte received CX II NNSE frames, handle trailing zero-pad bytes before consecutive frames, and queue up to 256 NavNet packets for large keyframes.

To extract the submitted expressions, results, and TI context codes from a saved comparison document, run:

```sh
cargo run --locked --offline --bin ti-respire-cli -- scratchpad-reference exported-scratchpad.tns
```

The output marks its source as `saved_tns`. Compare its ordered rows with what the prototype receives across the USB session. It cannot verify cursor edits or the input buffer before Enter.
