# Erfahrungsbericht: TI-ReSpire MCP-Connector & Verbesserungsvorschläge

Stand: 08.12.2026 (getestet mit `TI-ReSpire 0.5.3-BETA` im Live-Modus beim Erstellen und Testen von `raumfahrt_v2.tns` mit 33 `LibPub`-Programmen und 62 Live-CAS-Testfällen)

---

## 1. Gesamteindruck & was sehr gut funktioniert hat

Die Arbeit mit dem MCP-Connector (`ti-respire-cli mcp`) im Live-Modus war stabil, schnell und produktiv:

- **Live-Bridge zur laufenden Desktop-App (`mode: "live"`)**: Dokumente lassen sich direkt als Entwurf im offenen Editor anlegen, live bearbeiten, kompilieren und speichern – jede Änderung erscheint unmittelbar in der UI.
- **Integrierte CAS-Ausführung & interaktives Testen (`run_expression`)**: Das automatisierte Durchtesten von `Request`-Programmen über `inputs: [...]` inklusive `angle_mode` (`radian`/`degree`), `transcript` und bibliotheksqualifiziertem Aufruf (`raumfahrt_v2\idr_schub()`) ist ein großer Mehrwert. Beim Live-Testen der 62 Testfälle wurde direkt ein echtes Solver-Problem bei `orb_spiral_r()` (Rückwärtsauflösung nach `t`) vor dem Speichern erkannt und behoben.
- **Klare Validierung & Fehlermeldungen**: Syntaxfehler mit Zeilen-/Spaltenangabe sowie die Variablennamen-Prüfung (`validate_mcp_routine`) liefern klare Rückmeldungen.
- **Solide TI-Nspire-Kompatibilität**: Der `°`-Operator (konsistent in `RAD` und `DEG`), `π`, `approx(solve(..., x))` und `LibPub`-Aufrufe verhielten sich zuverlässig.

---

## 2. Kritik & Reibungspunkte aus der Praxis

1. **Kein `delete_definition` und kein Umordnen im MCP**
   - Als eine private Hilfsfunktion wieder entfernt werden sollte, fehlte ein `delete_definition`-Tool. Sie musste stattdessen per `upsert_definition` (`new_name`) in ein anderes Programm umgewidmet werden – wodurch dieses Programm an Position 1 landete.
   - **Vorschlag**: `delete_definition` sowie optionales `reorder_definitions` (oder `position` in `upsert_definition`) ergänzen.

2. **Kein Batch-Upsert für Massenänderungen**
   - Beim Umbenennen mehrerer Funktionen (14 Programme) und beim Einfügen von `Disp`-Zeilen (33 Programme) mussten jeweils einzelne `upsert_definition`-Aufrufe gesendet werden.
   - **Vorschlag**: Ein `batch_upsert_definitions`-Tool (oder ein `definitions`-Array), das mehrere Routinen atomar in einem Schritt und einem gemeinsamen Undo-Eintrag aktualisiert.

3. **`read_document` ohne Kompaktmodus**
   - Bei 33 Programmen liefert `read_document` sehr viel JSON-Text, auch wenn nur Namen, Zugriffsrechte, Typen und Kompilierstatus geprüft werden sollen.
   - **Vorschlag**: Optionaler Parameter `include_bodies: false` bei `read_document` sowie Dokument-Filter bei `list_callable_programs`.

4. **Symbolische Grenzen bei `approx(solve(..., x))`**
   - Im Rust-CAS bricht `solve` bei verschachtelten oder transzendenten Gleichungen (z. B. `(1 + c*ln(...))^2` im Nenner oder `sin(x)/x = c`) mit *„Gleichung konnte symbolisch nicht gelöst werden“* ab, während ein echter TI-Nspire CX II-T CAS bei `approx(solve(...))` oft numerisch weiterkommt.
   - **Vorschlag**: Wenn `solve` innerhalb von `approx(...)` symbolisch scheitert, optional einen kontrollierten numerischen Fallback (ähnlich `nSolve`) anbieten bzw. das Verhalten klar dokumentieren.

5. **Fehlende Stil- und Entwurfskonventionen in den MCP-Instructions**
   - `docs/MCP.md` und der `initialize`-`instructions`-Block in `crates/desktop/src/bin/ti-respire-cli/mcp.rs` beschreiben bisher zwar CAS-Syntax und die 3–16-Zeichen-Variablenregel, aber nicht die gewünschten Konventionen für Bibliotheksprogramme. Das führte zu unnötigen Korrekturschleifen (Unterfunktionen entfernen, Themenkürzel anpassen, `Disp`-Beschreibung ergänzen).

---

## 3. Geplante Verbesserungen & neue Anforderungen

### A. „Alles kompilieren“-Button (mit Speicheroption)
- **Ist-Zustand**: In `crates/desktop/src/ui_editor.rs` kompiliert *Kompilieren & Speichern* aktuell nur die gerade aktive Routine, während die MCP-Seite (`save_document` ohne `routine`) bereits das gesamte Dokument kompiliert.
- **Soll-Zustand**:
  - Ein dedizierter Button **„Alles kompilieren“**, der auch direkt speichern kann (z. B. *Alles kompilieren & speichern* bzw. Option zum direkten Speichern).
  - Alle Routinen im aktiven Dokument werden in einem Schritt kompiliert; die Status-Sterne im Problembaum aktualisieren sich für alle Einträge gleichzeitig, und eventuelle Kompilierfehler zeigen klar die betroffene Routine.

### B. Erweiterung der MCP-Dokumentation & Server-Instructions (`docs/MCP.md` & `mcp.rs`)
Ergänzung eines verbindlichen Abschnitts **„Konventionen für Formel-Bibliotheken“** in `docs/MCP.md` sowie einer kompakten Zusammenfassung in den `instructions` von `crates/desktop/src/bin/ti-respire-cli/mcp.rs`, damit diese Vorgaben nicht jedes Mal erneut formuliert werden müssen:

- **Keine Unterfunktionen**: Keine privaten Hilfsfunktionen (`LibPriv`); jedes Programm ist vollständig eigenständig.
- **Themenkürzel als Funktionspräfix**: Konsistente Benennung mit kurzem Themenpräfix (z. B. `idr_<name>` für *Ideale thermische Rakete*, `rak_`, `orb_`, `ga_`, `thr_`, `lag_`, `geo_`).
- **Ohne Argumente aufrufbar**: Immer als `LibPub`-Programm (`params: []`), direkt und über die Bibliothek (`lib\name()`) aufrufbar.
- **Kurzes `Disp` am Anfang**: Direkt nach `Local …` ein knappes `Disp "…"` in wenigen Wörtern, was die Funktion macht.
- **Variablen live im Chat mit Einheiten abfragen**: Jede Variable per `Request "Größe [Einheit]", var` abfragen.
- **Beliebige Variable als `x` lösbar**: Für jede Variable muss `x` eingebbar sein; die Gleichung steht direkt in `Disp approx(solve(FORMEL, x))`.
- **Minimalistisch & wartbar**: Kein unnötiges `RequestStr`/String-Parsing, keine überflüssige Boilerplate.

### C. Rechner-Eingabefeld & Befehlsverlauf (Pfeiltaste nach oben)
- **Eingabefeld nach Abschicken leeren**:
  - Sobald eine Funktion oder ein Ausdruck abgeschickt wird, wird der eingegebene String aus dem Input-Fenster gelöscht.
  - Auf dem Display/Verlauf bleiben Funktion und Ergebnis weiterhin sichtbar, während das Eingabefeld direkt wieder frei ist.
- **Pfeiltaste `↑`/`↓` nur für echte Befehle**:
  - Mit der Pfeiltaste nach oben lassen sich vorherige Befehle aus dem Verlauf rechts durchblättern (`browse_history` in `crates/desktop/src/calculator.rs`).
  - Es werden **nur ausgeführte Befehle/Ausdrücke** aufgerufen – **keine** interaktiven Variablen-Eingaben aus `Request`-Abfragen.

### D. Persistentes Variablen- & Funktionsregister + Panel „Variablen und Funktionen“ links
- **Persistentes Register (analog zum Verlauf)**:
  - Nicht-lokal definierte Variablen (z. B. `a := 5`, `g := 9.81`) und benutzerdefinierte Funktionen (`f(x) := …`) aus `calc.session` werden dauerhaft in `AppData` gespeichert.
  - Sie bleiben – genau wie der Verlauf – über Neustarts und Updates des Programms hinweg erhalten und werden nicht automatisch gelöscht.
- **Neues Fenster in der linken Leiste: „Variablen und Funktionen“**:
  - Zeigt alle aktuell definierten globalen Variablen (Name + Wert/Ausdruck) sowie definierte Funktionen (`f := …` / `f(…) := …`) übersichtlich an.
  - Löschaktionen direkt in diesem Fenster:
    1. **Einzelne Variable / Funktion löschen** (pro Eintrag).
    2. **`a–z` löschen**: Alle einbuchstabigen Variablen (`a` bis `z`) mit einem Klick löschen (besonders hilfreich, um z. B. `x` vor `solve(..., x)` freizuhalten, ohne benannte Konstanten oder Funktionen zu entfernen).
    3. **Alles löschen**: Das gesamte Variablen- und Funktionsregister leeren, ohne den Befehlsverlauf zu löschen.
