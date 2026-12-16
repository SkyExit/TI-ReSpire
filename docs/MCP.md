# TI-ReSpire MCP & CAS Reference

TI-ReSpire exposes a local **Model Context Protocol (MCP)** server (`ti-respire-cli mcp`) backed by a pure-Rust **TI-Nspire CX II-T CAS** runtime. It is designed so an LLM can author, inspect, syntax-check, and **live-test** TI-Basic programs, functions, and symbolic CAS math identically on Windows and Linux.

---

## 1. Live vs. Offline Execution

Copy the JSON configuration from **MCP-Connector** in the desktop app and paste it into your MCP client (Claude, Codex, or Gemini). The copied snippet includes `TI_RESPIRE_HOME` so the CLI always connects to the running desktop profile.

Run the local MCP client and the TI-ReSpire app on the same device. With the app open, `get_workspace_status` returns `mode: "live"`. If the desktop app closed unexpectedly, stale bridge metadata is detected and cleaned up automatically so MCP falls back cleanly to offline mode.

- **Live mode** (`mode: "live"`): When the TI-ReSpire desktop app is running, MCP connects to it over the local bridge.
  - `create_document` opens an **unsaved temporary draft** by default (`save: false`).
  - Edits via `upsert_definition` and `patch_definition` appear immediately in the GUI editor (undoable) and are saved only when `save: true` or `save_document` is called.
  - `open_document` reports `opened_in_editor: true` when it opens or activates an editor tab (`false` in offline mode).
  - `save_document` compiles either a single `routine` or the entire document and saves it to disk (both in live and offline modes).
  - `run_expression` sees **all saved `.tns` documents in the local library AND all open unsaved drafts** in the editor.
- **Offline mode** (`mode: "offline"`): When the desktop app is closed, MCP operates directly on disk and maintains an in-process calculator session for the lifetime of the MCP process (`run_expression` with `use_session: true`, `reset_calculator`, and `get_workspace_status`).
  - `create_document` requires `save` to be `true` or omitted.

---

## 2. Calculator Sessions & Modes

Inspect the current calculator state at any time with **`get_workspace_status`**, which returns `calculator`:
- `settings`: `{ "angle_mode", "calc_mode", "complex_format" }`
- `variables`: session globals (including `ans` / numeric/symbolic variables)
- `user_routines`: session-local `Define`d functions/programs

`handheld_scratchpad` reports the status of the physical USB device:
- `desktop_required`: desktop bridge unavailable (when querying `get_workspace_status` offline).
- `disconnected`: no selected USB handheld.
- `idle` / `connecting` / `streaming` / `paused_for_usb` / `error`: live handheld mirroring state when a CX II is selected, including `device`, `os`, `transport` (`"presentation_0x4052"` or `"screen_rle_0x4024"`), `frame_count`, `key_count`, and the latest `recent_keys`.

**Read calculations from the USB handheld**

1. Connect the CX II and open **Live Calculator**. Use **Create live.tns on Device** to create a Calculator page in `/live.tns` at the root of the handheld. You can also select an existing Calculator document from the picker.
2. Open that document on the handheld. Submit a calculation with **Enter**, then press **Ctrl+S** on the handheld. Start Live Sync for automatic refreshes or use **Sync Now**.
3. Call **`get_live_handheld`** with `{"path":"/live.tns"}` to fetch the saved file on demand. The `calculations` array contains each saved `input`, `display_result`, `full_result`, and `interactive_output`. Match the handheld's displayed value with `display_result`.

The file sync reads saved document contents, including `pending_expression` when the saved page contains it. Unsaved keystrokes and the native Scratchpad editor buffer are unavailable as structured text. Set `include_image` to `true` to request a 320×240 PNG. A screenshot can show the current display, including visible unsaved input.

Use **Copy LaTeX** on a saved row in **Live Calculator** to copy the input and handheld output together. The display value keeps the handheld's digits and notation. The export uses the stored full result when only that result is available, and uses `amsmath` for the display block.

### Stateful vs. Isolated `run_expression`
- **`use_session: true`**: Executes inside the persistent calculator session (visible in the desktop Calculator UI in live mode; persists globals, `ans`, mode changes, and inline `Define`d routines across calls). Also required when testing stateful TI-Nspire programs (such as `statik_v2.tns`: run `assemblierung()`, then `kraftvektor_s()`).
- **`use_session: false` (default)**: Clones the current calculator settings and runs isolated without mutating the persistent session.
- **`reset_calculator`**: Clears persistent session variables, `ans`, and inline routines, and optionally sets `angle_mode`, `calc_mode`, and `complex_format`.

### CAS Modes (`run_expression` / `reset_calculator`)
| Parameter | Values | Physical TI-Nspire Equivalent |
| --- | --- | --- |
| `angle_mode` | `"radian"` (default), `"degree"`, `"gradian"` | `RAD` / `DEG` / `GRAD` |
| `calc_mode` | `"auto"` (default), `"exact"`, `"approx"` | `AUTO` / `EXACT` / `APPROX` |
| `complex_format` | `"real"` (default), `"rectangular"`, `"polar"` | `REAL` / `a+bi` / `r∠θ` |

- In `auto` mode, exact inputs stay exact (`1/2 + 1/3 -> 5/6`, `sqrt(8) + sqrt(18) -> 5*sqrt(2)`), while any floating-point value propagates through constant subexpressions (`88888.8888889 * ln(24/19)` evaluates to a float).

---

## 3. Native TI-Nspire CX II-T CAS Capabilities

All of the following run natively via `run_expression` (and inside `.tns` functions/programs):

### Constants, Operators & Syntax
- Constants: `π`, `ℯ` (`\u{f03f}`), `𝐢` / `ⅈ` (`\u{f02f}` / `\u{f03e}`), `∞`, `undef`, `ans`, `errCode`.
- Keyboard aliases include `@e`, `@i`, `@d` (degrees), `@t` (transpose), `@E` (exponent), `@>` (conversion), `/=` (not equal), and `=:` (store).
- Placeholders / CAS symbols: `\u{f042}1` (`@n1` integer parameter), `?` (anonymous substitution variable).
- Postfix & operators: `!`, `^-1`, `^T` (or `ᵀ` / `\u{f002}`), `°`, `%`, `'`, `:=` / `→`, `| expr_or_eq` (constraint / substitution, including **matrix polynomial substitution** `p(x) | x = M`), `&` (string concatenation), `=`/`≠`/`!=`/`<`/`<=`/`≤`/`>`/`>=`/`≥`, chained comparisons (`0<=x<=5`), `and`/`or`/`xor`/`not`.
- Element-wise list/matrix operators: `.+`, `.-`, `.*`, `./`, `.^`.
- TI-Nspire matrix semantics:
  - Nested equal-length lists `{{1, 2}, {3, 4}}` automatically evaluate to a matrix `[[1, 2][3, 4]]`.
  - Single-index row selection `mat[i]` returns a `1×N` row matrix (compatible with `mat▶list(mat[i])`).
  - String and mixed-value matrices work with `rowDim`, `colDim`, `subMat`, `augment`, `rowSwap`, `^T`, and `[i, j]` indexing.
  - Scalar addition/subtraction on square matrices applies to the diagonal: `det([[1, 2][3, 4]] - λ)` returns `λ^2 - 5*λ - 2`.

### Algebra & Transformations
`expand`, `factor`, `cFactor`, `comDenom`, `propFrac`, `getNum`, `getDenom`, `completeSquare`, `tExpand`, `tCollect`, `polyEval`, `left`, `right`, `▶approx` / `approx`, `▶frac` / `exact`, `▶rect`, `▶polar`, `real`, `imag`, `conj`, `angle`.
- `polyEval` accepts descending coefficients and an expression or a list of inputs. `exact` also accepts lists and matrices and can take an optional nonnegative tolerance.

### Equations, Inequalities & Solvers
`solve`, `cSolve`, `zeros`, `cZeros` (single variable **or variable list** `zeros(expr, {v1, v2})`), `linSolve`, `nSolve` (with optional guess or `{a, b}` bounds), `polyRoots`, `cPolyRoots`, `deSolve` (1st/2nd order ODEs), systems (`and` / list `{eq1, eq2}`), real power equations (`b(x)^p = c`), and inequalities (`-2<x and x<2`).
- When `solve(..., x)` inside `approx(...)` (or in `APPROX` mode) cannot isolate a univariate equation symbolically (e.g. transcendental equations such as `sin(x)/x = 0.5` or `x + ln(x) = 2`), TI-ReSpire falls back to a controlled multi-scale numerical root finder with residual verification and pole rejection. Equations with additional unresolved symbolic parameters still report an error rather than guessing.

### Calculus
`derivative` / `d` (alias or symbol `\u{f008}`), `nDeriv`, `impDif`, `integral` / `∫`, `nInt`, `arcLen`, `limit` (finite, `∞`, `-∞`, directional), `taylor`, `∑` / `sum`, `∏` / `product`, `fMin`, `fMax`, `tangentLine`, `normalLine`.

### Linear Algebra & Matrices
`det`, `ref`, `rref`, `simult`, `eigVl`, `eigVc`, `dotP`, `crossP`, `norm`, `unitV`, `trace`, `rowNorm`, `colNorm`, `diag`, `identity`, `newMat`, `constructMat`, `subMat`, `augment`, `mRow`, `rowSwap`, `rowAdd`, `mRowAdd`, `dim`, `rowDim`, `colDim`, `mat▶list`, `list▶mat`.

### TI-Basic Control Flow, Lists, Strings & Built-ins
- Program constructs: `Local`, `Return`, `Disp`, `DispAt`, `Text`, `Request`, `RequestStr`, `Input`, `DelVar`, `If..Then..ElseIf..Else..EndIf`, `For..EndFor`, `While..EndWhile`, `Loop..EndLoop`, `Exit`, `Cycle`, `Stop`, `Try..Else..EndTry`, `ClrErr`, `PassErr`, `Lbl`, `Goto`, `Define`, empty `Prgm`/`Func` bodies.
- Functions: `when(cond, trueVal, falseVal, unknownVal)`, `seq`, `newList`, `sortA`, `sortD`, `min`, `max`, `sum`, `product`, `mean`, `median`, `stdDevSamp`, `stdDevPop`, `varSamp`, `varPop`, `nCr`, `nPr` (integer and symbolic), `isPrime`, `gcd`, `lcm`, `mod`, `remain`, `int`, `floor`, `ceiling`, `iPart`, `fPart`, `round`, `sign`, `abs`, `sqrt`, `sin`/`cos`/`tan`/`sec`/`csc`/`cot` & inverses & hyperbolics, `exp`/`ln`/`log`, `string`, `expr`, `inString`, `left`, `right`, `mid`, `ord`, `char`, `getType`, `part`, `getMode`, `setMode`, `getLangInfo`.

---

## 4. Testing Programs & Libraries via MCP

1. **Discover available routines and stored symbols**:
   - Call **`list_callable_programs`** to list every callable function and program across open temporary drafts and saved library `.tns` documents, along with exact call syntax (`lib\func(a, b)`).
   - Call **`read_document`** to inspect a `.tns` document's `definitions` (programs/functions) AND `symbols` (stored variables/string matrices like `lib_strings_ge`, and one-line expression functions like `dn_order(m)`).
2. **Visibility & Access Rules** (matching TI-Nspire CX II):
   - **`public` (`LibPub`)**: Callable from anywhere via `library\name(...)`, or unqualified when that document is active.
   - **`private` (`LibPriv`)**: Callable inside the same library (including by its own `LibPub` routines and stored `LibPriv` tables), NOT via qualified calls from unrelated documents.
   - **`local`**: Callable when that document is active in `run_expression`, or across documents if the document is an open **temporary draft** (`save: false` in live mode).
3. **Interactive `Request` / `RequestStr` Testing**:
   - Supply answers in execution order via **`inputs: ["2", "3/2", "4"]`**.
   - Check the returned **`transcript`** (`request` prompts, parsed values, `disp` lines) and **`display`** rows. If an input is missing, MCP reports the exact prompt string and line number.

---

## 5. Variable Naming Rules (Important!)

- **Inside `.tns` edits (`create_document`, `upsert_definition`, `patch_definition`)**:
  All MCP-authored parameter names, `Local`/`For`/`Request`/`DelVar` targets, and stored variable names must start with a letter and consist of **3 to 16 letters or digits** (no underscores), e.g. `rad1`, `rad2`, `vk1`, `hoehe1`, `summe2`. Bound variables inside CAS functions (e.g. `solve(x^2=4, x)`, `derivative(sin(t), t)`) are exempt.
- **Inside `run_expression` & `check_syntax`**:
  Standard TI-Basic / CAS names of any valid length are accepted freely (such as `x`, `y`, `t`, `λ`, `r1`, `x_0`).

---

## 6. Conventions for Formula Libraries

Unless the user explicitly requests a different structure, follow these conventions when authoring TI-Nspire formula libraries via MCP:

1. **No helper subfunctions**: Do not create private helper routines (`LibPriv`). Every program must be completely self-contained.
2. **Topic abbreviation as function prefix**: Use consistent short topic prefixes (for example `idr_<name>` for *Ideale thermische Rakete*, `rak_`, `orb_`, `ga_`, `thr_`, `lag_`, `geo_`).
3. **Zero-argument public programs**: Always define library entries as `LibPub` programs (`kind: "program"`, `access: "public"`, `params: []`) so they can be called directly or qualified as `lib\name()`.
4. **Concise `Disp` description at the start**: Directly after `Local …`, add a short `Disp "…"` line summarizing in a few words what the program computes.
5. **Interactive variable prompts with units**: Ask for every variable via `Request "Quantity [Unit]", var` (using 3–16 alphanumeric variable names such as `rad1`, `vk1`, `schub1`).
6. **Any variable solvable as `x`**: Every prompted variable must accept `x` as input; write the formula directly inside `Disp approx(solve(FORMULA, x))`.
7. **Minimalist & maintainable**: Avoid unnecessary `RequestStr` / string-parsing logic or boilerplate.

---

## 7. MCP Tools Quick Reference

| Tool | Purpose |
| --- | --- |
| `get_workspace_status` | Shows mode (`live`/`offline`), `library_root`, `open_documents`, and `calculator` (`settings`, `variables`, `user_routines`). |
| `list_library_files` | Lists folders and `.tns` files in the local library. |
| `list_callable_programs` | Lists callable routines (saved libraries + open temporary drafts) with exact call signatures; optionally filtered by `document`. |
| `open_document` | Opens a `.tns` file in the desktop editor (live mode) or reads it (offline). |
| `read_document` | Reads problems, TI-Basic `definitions`, and stored `.tns` `symbols` (set `include_bodies: false` for compact metadata inspection). |
| `get_definition` | Reads metadata and body of one routine. |
| `create_document` | Creates a new `.tns` document (unsaved draft by default in live mode; never overwrites existing files). |
| `upsert_definition` | Adds or replaces a TI-Basic routine in a problem, with optional 1-based `position`. |
| `batch_upsert_definitions` | Atomically creates or updates multiple routines in one call and a single undo step. |
| `delete_definition` | Deletes a TI-Basic routine from a problem (undoable in live mode). |
| `reorder_definitions` | Reorders all TI-Basic routines in a problem according to an explicit `order` name list (undoable in live mode). |
| `patch_definition` | Replaces a unique text span in an existing routine body. |
| `check_syntax` | Validates TI-Basic / CAS syntax for a standalone snippet (`code`) or stored routine (`document` + `name`). |
| `run_expression` | Evaluates any CAS expression, session command, library routine, or interactive `Request` program (`inputs`, `angle_mode`, `calc_mode`, `complex_format`, `use_session`). |
| `reset_calculator` | Clears persistent calculator session state and optionally sets CAS modes. |
| `save_document` | Compiles and saves a single routine (`routine`) or the entire document as a `.tns` file in both live and offline modes (never overwrites a different existing file). |
| `get_live_handheld` | Reads exact synced calculations, results, settings, and any pending expression over `0x4060` from the watched Calculator `.tns` document (default `/live.tns`) on a connected CX II; optionally includes a 320×240 PNG screenshot when `include_image: true`. |

### Examples

```json
// 1. Symbolic CAS + mode override + degree trigonometry
{
  "name": "run_expression",
  "arguments": {
    "expression": "solve(x^2 - 5*x + 6 = 0, x)",
    "calc_mode": "exact"
  }
}

// 2. Test a saved library function interactively with Request inputs
{
  "name": "run_expression",
  "arguments": {
    "document": "interpolation.tns",
    "expression": "interpol()",
    "inputs": ["2", "8", "0", "3", "1"]
  }
}

// 3. Multi-step stateful CAS session
{
  "name": "run_expression",
  "arguments": {
    "expression": "f(x) := x^3 - 2*x : derivative(f(x), x)",
    "use_session": true
  }
}
```
