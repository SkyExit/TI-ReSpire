# TI-ReSpire

TI-ReSpire bearbeitet TI-Nspire-BASIC und verwaltet `.tns`-Dokumente auf dem PC und dem per USB angeschlossenen TI-Nspire CX II. Die Bearbeitung funktioniert offline. Beim Start prüft TI-ReSpire im Hintergrund, ob auf GitHub eine neuere Version verfügbar ist. [Implementierungsplan](IMPLEMENTIERUNGSPLAN.md)

## Erste Bibliothek

1. Öffne **Neues Dokument** und lege über **+ LibPub-Funktion** eine Funktion im ersten Problem an. Weitere Funktionen, private Helfer und zusätzliche Probleme findest du in der Dokumentstruktur.
2. Gib Name, Parameter und TI‑Basic ein. In **Formeln** lassen sich Zähler und Nenner direkt bearbeiten. **Quelltext** bietet einen zusammenhängenden Texteditor. **Syntax prüfen** zeigt Zeile und Spalte, **Zur Stelle** fokussiert das betroffene Feld.
3. **Lokal testen** öffnet die Rechneransicht. Sie führt die Funktionen des ausgewählten Problems aus und unterstützt unter anderem exakte Brüche, Schleifen, Listen, Matrizen und `simult`. Aufrufe außerhalb der lokalen Vorschau können in einer für den Handheld gültigen Definition stehen.
4. Speichere die Datei oder wähle **Auf Gerät …** und `/MyLib`. Aktualisiere anschließend die Bibliotheken auf dem Handheld. Aus einem anderen Dokument öffnest du öffentliche Funktionen über den Katalog oder rufst sie als `bibliothek\funktion(…)` auf. [TI-Handbuch – Bibliotheksobjekte](https://education.ti.com/html/webhelp/EG_TINspire/DE/content/m_libraries/lb_using_library_objects.HTML)

Die **Lokale Bibliothek** zeigt einen gewöhnlichen Ordner mit seinen Unterordnern und Änderungsdaten. **Ordnen** verschiebt oder benennt Dateien um. Die **Gerätebibliothek** öffnet den Gerätespeicher. Dort zeigt **Zuletzt übertragen** die Zeit des Transfers in der aktuellen Sitzung. Schreibgeschützte Dokumente kannst du als unveränderte TNS-Kopie exportieren.

In der **Rechneransicht** kannst du mit der physischen Tastatur oder mit den Bildschirmtasten eingeben. Auf und Ab im Steuerkreuz blättern durch vorige Eingaben, links und rechts verschieben den Cursor. `ctrl` aktiviert die farbigen Zweitbelegungen für den nächsten Tastendruck. Über `var` fügst du Funktionen des geöffneten Problems in den Ausdruck ein.

## Betriebssysteme und USB

| Plattform | Paket |
| --- | --- |
| Windows x64, Windows ARM64 | `.msi` für die jeweilige Architektur |
| Ubuntu x86‑64 | `.deb`, gebaut auf Ubuntu 24.04 |
| Fedora x86‑64 | `.rpm`, gebaut auf Fedora 44 |
| CachyOS und Arch x86‑64 | `.pkg.tar.zst` |
| macOS Intel und Apple Silicon | Manuelles Paketrezept für ein universelles `.dmg` ab macOS 12 |

Unter Windows verwendet TI-ReSpire die bestehende WinUSB-Bindung. Schließe für Dateioperationen die TI-Schülersoftware, falls sie das Gerät gerade geöffnet hält. Unter Linux installiert das Paket die udev-Regel für den CX II. Stecke den Rechner nach der Installation erneut ein, damit die Regel für die aktive Desktop-Sitzung greift.

## Entwicklung und Prüfen

```sh
cargo test --workspace --locked
cargo run --release --locked
```

`ti-respire-cli` eignet sich für Prüfungen ohne Oberfläche. `inspect` listet gespeicherte Definitionen, `build` erzeugt eine TNS aus einer oder mehreren TI‑Basic-Definitionen, und `device-info`, `device-list`, `push` und `pull` prüfen den Datenaustausch. `push` reserviert einen neuen Namen und verifiziert den Inhalt durch Rücklesen. `TI_RESPIRE_HOME` kann die Einstellungen, Entwürfe und Sicherungen für einen Testlauf in ein separates lokales Verzeichnis legen.

Die Paketrezepte liegen unter `packaging`. Den Arch-Paketbau startest du mit `makepkg` im Ordner `packaging/linux`. GitHub Actions baut und testet Windows x64 und ARM64 sowie Ubuntu, Fedora und Arch auf x86-64. Bei einem Push auf den Standardbranch lädt der Workflow die erfolgreichen Pakete in den Release-Entwurf der Cargo-Version hoch. Geräteabnahmen erfordern einen angeschlossenen CX II.
