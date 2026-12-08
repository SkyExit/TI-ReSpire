# TI-ReSpire 0.6 beta test scenarios

Run the automated suite with `cargo test --workspace --locked --offline`. The desktop tests render widgets offscreen in both themes and exercise dialog input, the default calculator viewport, and routine labels at narrow widths.

## Desktop checks

| Scenario | Steps | Expected result |
|---|---|---|
| Default geometry | Start with a fresh profile and open **Calculator**. Repeat in German and English. | The entire keypad fits in the default viewport. The keypad remains scrollable when the window is shortened. |
| Dialog behavior | Open **Settings** from the gear. Click an empty part of the card, then click the backdrop. Repeat with the close button and Escape. Do the same for **MCP Connector**. | The cards open in a fixed position above the app. Interior clicks leave them open. Dismissal animates and does not activate the control under the pointer. |
| Appearance and localization | Toggle the theme with the Settings card open. Check the calculator, history, editor, Problems tree, and the MCP JSON in both themes. Toggle the language after running a program with German `RequestStr` and `Disp` text. Restart. | Controls remain legible. UI labels follow the selected language. Program text, definition names, and saved source still match the original. |
| Number display | Enter `1/3`, `approx(1/3)`, `approx(1E-50)`, `[[1.2345,1/3][2.3456,9.9999]]`, and `approx(solve(sin(x)/x=0.5,x))` in radians. Toggle between 0 and 12 decimal places, both separators, and all four notations after the results appear. Click an approximate result and restart. | The LCD and history reformat approximate values immediately, including matrix cells and fallback roots. The exact fraction remains exact. Clicking reuses the full value. Settings and history survive the restart. |
| Interactive history | Run a program with multiple numeric `Request` prompts and a `RequestStr` prompt. Enter `1/7`, then change the number settings while the next prompt is open. Enter `1,234567` as a number and `3,1415` as text. | Earlier numeric answers reformat before and after the program completes. Prompt text and string answers retain their original spelling. |
| Updates and cleanup | Check for updates with and without connectivity. With an available release, check the blue **Update** button and its tooltip. In the test profile, run cleanup with an unsaved draft, calculator entries, older updater files, and a recent updater directory. | Search feedback distinguishes up-to-date, available, and failure states. Cleanup preserves user data and recent updater files. |
| Problems tree | Open mixed public, private, and local functions with long names. Resize the window and drag the Problems divider across its range. Select and hover over names at narrow widths. | Text and compile stars stay visible. Long names truncate on one line and retain a tooltip and click target. |
| CachyOS window icon | Launch an installed build on KDE Wayland and X11. Check the title bar and task manager. | The app uses the `ti-respire` desktop entry and icon. |

## CAS compatibility scenarios

| Area | Input | Expected result |
|---|---|---|
| Transpose | `[[1,2,3][4,5,6]]ᵀ` and the same matrix with `@t` | `[[1,4][2,5][3,6]]` |
| Keyboard aliases | `sin(30@d)`, `ln(@e^3)+@i^2`, `1.2@E−3`, `(1/8)@>Decimal` | `1/2`, `2`, `0.0012`, `0.125` |
| Exact conversion | `exact({0.2,0.33,4.125})`, `exact(0.333333,0.001)`, `exact(0.5,-0.1)` | `{1/5,33/100,33/8}`, `1/3`, diagnostic for negative tolerance |
| Polynomial evaluation | `polyEval({1,2,3,4},{2,-7})`, `polyEval({1,0,1},x)`, `polyEval({},1)` | `{26,-262}`, `x^2+1`, diagnostic for missing coefficients |
| String and list slices | `mid("äπö",2,1)`, `mid({9,8,7,6},3)`, `mid({9,8,7,6},2,0)`, `mid({9},1,-1)` | `"π"`, `{7,6}`, `{}`, diagnostic for negative count |
| Symbolic and matrix cases | `part(x+y,0)`, `fPart(-7/3)`, `constructMat(i+2*j,i,j,2,3)`, `list▶mat({1,2,3},2)` | `"+"`, `-1/3`, `[[3,5,7][4,6,8]]`, `[[1,2][3,0]]` |

The local engine currently reports unsupported commands for `polyDegree`, `polyCoeffs`, `polyQuotient`, and `polyRemainder`. The TI catalog describes the expected behavior and provides examples for those cases. [TI-Nspire CX CAS Reference Guide](https://education.ti.com/html/webhelp/EG_TINspire/EN/Subsystems/EG_RefGuide_CAS/Content/EG_Splash/Splash_RefGuide_CAS.html)
