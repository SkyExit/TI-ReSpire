# TI-ReSpire – Implementierungsplan

TI-ReSpire ist eine offline nutzbare Rust-Desktopanwendung für TI‑Basic und `.tns`-Dokumente des TI‑Nspire CX II‑T CAS. Die erste Geräteabnahme erfolgt auf Windows x64 und CachyOS. Zwei gemeinsam veröffentlichte Funktionen müssen aus einem anderen Taschenrechnerdokument aufrufbar sein.

## Architektur und Zielplattformen

Der MIT-lizenzierte Cargo-Workspace trennt TI‑Basic, TNS-Dokumente, USB, lokale Dateiverwaltung und die Oberfläche. Die Oberfläche nutzt iced mit dem Software-Renderer tiny-skia.

| System | Paket | Geräteabnahme |
| --- | --- | --- |
| Windows x64 | Nativer Installer | Vorhandenen TI-WinUSB-Treiber mit beiden Apps abwechselnd verwenden |
| CachyOS und Arch x86‑64 | Arch-Paket mit udev-Regel | Zuerst auf CachyOS, danach separat auf Arch |
| Ubuntu und Fedora x86‑64 | `.deb` und `.rpm` | Als normaler Desktopbenutzer installieren und übertragen |
| Windows ARM64 | Nativer ARM64-Installer | Native WinUSB-Bindung separat auf ARM-Hardware prüfen |
| macOS Apple Silicon und Intel | Universelle `.app` als `.dmg` | Erkennung und Transfer auf beiden Architekturen prüfen |

## Sammlungen und USB

- Ein gewöhnlicher Ordner bleibt die lokale Sammlung. Die App legt darin Ordner an, importiert, exportiert, verschiebt und benennt Dateien um. Sie zeigt Name, Ordner, Größe und Änderungsdatum. Dateisystemereignisse aktualisieren die Ansicht. Dokumente werden beim Öffnen geladen.
- `nusb` erkennt den Rechner beim Start und beim Einstecken. Eine eigene Rust-Implementierung des CX‑II-Dateiprotokolls liest Modell, TI‑OS und Verzeichnisse einschließlich `MyLib`. Dokumente lassen sich herunterladen und nach der Bearbeitung ausdrücklich zurückschreiben. Bestätigte Gerätedaten und lokale Übertragungszeiten erhalten eindeutige Beschriftungen.
- Lokal erfolgt das Speichern atomar. Vor dem Überschreiben auf dem Gerät sichert die App die vorherigen Bytes lokal und vergleicht den aktuellen Stand. Nach dem Upload liest sie die Datei zur Verifikation zurück. Entwürfe bleiben bei Abbruch verfügbar. Bei Konflikten lässt sich eine zusätzliche Fassung speichern.

## TNS-Compiler und Oberfläche

- Der Codec erhält bestehende Probleme, Seiten und Ressourcen. Ist eine Variante für eine sichere Änderung ungeeignet, bietet die App sie schreibgeschützt an. Die TI-Dateien `linalgcas.tns` und `numtheory.tns` dienen lokal als Vergleich für den Import. [TnsTools](https://github.com/MaksimirKurtov/TnsTools)
- Der Compiler prüft `Func`, `Prgm`, Ausdrücke und Bibliotheksdefinitionen. Diagnosen verweisen auf Problem, Funktion sowie Zeile und Spalte. Eine kompilierte TNS enthält den editierbaren Stand und die auf dem Gerät aufrufbaren Definitionen. Fehlerhafte Zwischenstände bleiben als Entwurf verfügbar.
- Pro Dokument sind mehrere Probleme und Funktionen möglich. Jede Funktion besitzt `Lokal`, `LibPriv` oder `LibPub`. Die Aktion für Bibliotheksfunktionen legt sie im ersten Problem an. Das Ziel `MyLib` und die anschließende Aktualisierung der Bibliotheken werden beim Transfer angezeigt. [TI – Bibliotheksobjekte](https://education.ti.com/html/webhelp/EG_TINspire/DE/content/m_libraries/lb_using_library_objects.HTML)
- Die Arbeitsfläche zeigt lokale Sammlung, Handheld, Problembaum, Editor und eine Formelpalette. Brüche, Potenzen, Wurzeln und Matrizen werden aus dem Ausdrucksbaum gesetzt. Zähler und Nenner lassen sich direkt in der Programmzeile bearbeiten.
- Die Rechneransicht nutzt dieselbe Formeldarstellung. Ihr lokaler Interpreter verarbeitet exakte Brüche, Kontrollfluss, eigene Funktionen, Listen, Matrizen und `simult` für lineare Gleichungssysteme. Programme sind abbrechbar. Die Vorschau meldet bei der Ausführung, wenn ein Aufruf außerhalb ihrer Abdeckung liegt. [TI-CAS-Referenz](https://education.ti.com/html/eguides/discontinued/graphing/EN/TI-NspireCAS-Reference-Guide_EN.pdf#page=169)

## Reihenfolge und Abnahme

1. Windows x64 und CachyOS erkennen das angeschlossene Gerät, lesen eine Liste und übertragen eine Testdatei mit identischem Rücklese-Hash. Wiederanschluss und anschließender Zugriff durch die TI-App unter Windows funktionieren.
2. Der Compiler erzeugt `formeln.tns` mit zwei öffentlichen Funktionen und einer privaten Hilfsfunktion. Der Gerätekatalog zeigt die öffentlichen Namen. `formeln\mittel2(1,2)` liefert in einem anderen Dokument exakt `3/2`.
3. Eine gemischte TNS mit zweitem Problem und fremder Seite bleibt nach dem Bearbeiten auf dem Handheld nutzbar. Tests decken externe Dateiänderungen, Konflikte und Abbrüche ab.
4. App und Handheld liefern dieselben Ergebnisse für definierte Programme mit Brüchen, Listen und Matrizen. Die lokalen Tests prüfen außerdem eine singuläre Matrix, falsche Dimensionen, Abbruch und die Stelle eines fehlerhaften Formelfelds.
5. Release-Builds mit 1.000 Dokumenten, Editor und angeschlossenem Rechner messen. Ziel sind im Leerlauf unter 200 MB RAM und unter 0,5 % eines CPU-Kerns im 60-Sekunden-Mittel. Für den aktiven Editor sind 200–300 MB akzeptabel. Jedes weitere Paket erhält einen Installations- und USB-Test.
