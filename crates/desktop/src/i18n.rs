use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    German,
    English,
}

impl Language {
    pub const ALL: &'static [Self] = &[Self::German, Self::English];

    pub const fn code(self) -> &'static str {
        match self {
            Self::German => "de",
            Self::English => "en",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => Self::English,
            _ => Self::German,
        }
    }

    pub const fn strings(self) -> &'static Strings {
        match self {
            Self::German => &DE,
            Self::English => &EN,
        }
    }

    pub fn entries_count(self, total: usize) -> String {
        match (self, total) {
            (Self::German, 1) => "1 Eintrag".to_owned(),
            (Self::German, n) => format!("{n} Einträge"),
            (Self::English, 1) => "1 item".to_owned(),
            (Self::English, n) => format!("{n} items"),
        }
    }

    pub fn vars_and_funcs_subtitle(self, vars: usize, routines: usize) -> String {
        match self {
            Self::German => format!(
                "{vars} {} · {routines} {}",
                if vars == 1 { "Variable" } else { "Variablen" },
                if routines == 1 { "Funktion" } else { "Funktionen" }
            ),
            Self::English => format!(
                "{vars} {} · {routines} {}",
                if vars == 1 { "variable" } else { "variables" },
                if routines == 1 { "function" } else { "functions" }
            ),
        }
    }

    pub fn device_info(self, model: &str, os: &str, free: &str) -> String {
        match self {
            Self::German => format!("{model}, TI-OS {os}, {free} frei"),
            Self::English => format!("{model}, TI-OS {os}, {free} free"),
        }
    }

    pub fn update_available(self, tag: &str) -> String {
        match self {
            Self::German => format!("Update auf {tag} verfügbar"),
            Self::English => format!("Update to {tag} available"),
        }
    }

    pub fn update_package(self, asset: &str, size: &str) -> String {
        match self {
            Self::German => format!("Paket: {asset} ({size})"),
            Self::English => format!("Package: {asset} ({size})"),
        }
    }

    pub fn problem_title(self, number: usize, title: &str) -> String {
        if title.is_empty() {
            format!("Problem {number}")
        } else {
            format!("{number} · {title}")
        }
    }

    pub fn more_applications(self, count: usize) -> String {
        match self {
            Self::German => format!("{count} weitere Anwendungen"),
            Self::English => format!("{count} other applications"),
        }
    }

    pub fn line_number(self, line: usize) -> String {
        match self {
            Self::German => format!("Zeile {line}"),
            Self::English => format!("Line {line}"),
        }
    }

    pub fn kind_hint_string(self, var: &str) -> String {
        match self {
            Self::German => format!("Zeichenkette → {var}"),
            Self::English => format!("String → {var}"),
        }
    }

    pub fn kind_hint_expr(self, var: &str) -> String {
        match self {
            Self::German => format!("Ausdruck → {var}"),
            Self::English => format!("Expression → {var}"),
        }
    }

    pub fn trig_title(self, angle_label: &str) -> &'static str {
        match (self, angle_label) {
            (Self::German, "RAD") => "Trigonometrie (RAD)",
            (Self::German, "DEG") => "Trigonometrie (DEG)",
            (Self::German, _) => "Trigonometrie (GRAD)",
            (Self::English, "RAD") => "Trigonometry (RAD)",
            (Self::English, "DEG") => "Trigonometry (DEG)",
            (Self::English, _) => "Trigonometry (GRAD)",
        }
    }

    pub fn insert_into_prompt_tip(self, value: &str) -> String {
        match self {
            Self::German => format!("In Abfrage einfügen: {value}"),
            Self::English => format!("Insert into prompt: {value}"),
        }
    }

    pub fn insert_into_input_tip(self, value: &str) -> String {
        match self {
            Self::German => format!("In Eingabe einfügen: {value}"),
            Self::English => format!("Insert into input: {value}"),
        }
    }

    pub fn origin_device_label(self, path: &str) -> String {
        match self {
            Self::German => format!("Taschenrechner: {path} (lokale Arbeitskopie)"),
            Self::English => format!("Calculator: {path} (local working copy)"),
        }
    }

    pub fn saved_notice(self, file_name: &str) -> String {
        match self {
            Self::German => format!("Gespeichert: {file_name}"),
            Self::English => format!("Saved: {file_name}"),
        }
    }

    pub fn saved_partial_notice(self, file_name: &str, routine: &str, uncompiled: usize) -> String {
        match self {
            Self::German => format!(
                "{file_name} gespeichert ({routine} kompiliert, {uncompiled} weitere noch nicht kompiliert)"
            ),
            Self::English => format!(
                "{file_name} saved ({routine} compiled, {uncompiled} more not yet compiled)"
            ),
        }
    }

    pub fn saved_compiled_notice(self, file_name: &str) -> String {
        match self {
            Self::German => format!("{file_name} kompiliert und gespeichert"),
            Self::English => format!("{file_name} compiled and saved"),
        }
    }

    pub fn compile_errors_notice(
        self,
        count: usize,
        problem: usize,
        routine: &str,
        diag: &impl fmt::Display,
    ) -> String {
        match self {
            Self::German => {
                format!("{count} Kompilierfehler – Problem {problem} · {routine} · {diag}")
            }
            Self::English => {
                format!("{count} compile errors – Problem {problem} · {routine} · {diag}")
            }
        }
    }

    pub fn compiled_all_notice(self, compiled: usize, dirty: bool) -> String {
        match (self, dirty) {
            (Self::German, true) => {
                format!("Alle {compiled} Definitionen erfolgreich kompiliert (noch nicht gespeichert)")
            }
            (Self::German, false) => {
                format!("Alle {compiled} Definitionen erfolgreich kompiliert")
            }
            (Self::English, true) => {
                format!("All {compiled} definitions compiled successfully (not yet saved)")
            }
            (Self::English, false) => {
                format!("All {compiled} definitions compiled successfully")
            }
        }
    }

    pub fn transfer_success_notice(
        self,
        path: &impl fmt::Display,
        with_library_note: bool,
        backup: Option<&std::path::Path>,
    ) -> String {
        match self {
            Self::German => {
                let lib_note = if with_library_note {
                    " · Auf dem Gerät „Bibliotheken aktualisieren“ wählen."
                } else {
                    ""
                };
                let backup_note = backup.map_or_else(String::new, |p| {
                    format!(" · Sicherung: {}", p.display())
                });
                format!("{path} übertragen und zurückgelesen{lib_note}{backup_note}")
            }
            Self::English => {
                let lib_note = if with_library_note {
                    " · Select \"Refresh Libraries\" on your handheld."
                } else {
                    ""
                };
                let backup_note = backup.map_or_else(String::new, |p| {
                    format!(" · Backup: {}", p.display())
                });
                format!("{path} transferred and verified{lib_note}{backup_note}")
            }
        }
    }

    pub fn lib_access_first_problem_error(self, routine_name: &str) -> String {
        match self {
            Self::German => {
                format!("{routine_name} muss für LibPub oder LibPriv ins erste Problem")
            }
            Self::English => {
                format!("{routine_name} must be in the first problem for LibPub or LibPriv")
            }
        }
    }

    pub fn ai_created(self, name: &str) -> String {
        match self {
            Self::German => format!("KI-Erstellung: {name}.tns"),
            Self::English => format!("AI created: {name}.tns"),
        }
    }

    pub fn ai_updated(self, sig: &str) -> String {
        match self {
            Self::German => format!("KI-Änderung: {sig} aktualisiert"),
            Self::English => format!("AI edit: {sig} updated"),
        }
    }

    pub fn ai_added(self, sig: &str) -> String {
        match self {
            Self::German => format!("KI-Änderung: {sig} angelegt"),
            Self::English => format!("AI edit: {sig} added"),
        }
    }

    pub fn ai_batch(self, total: usize) -> String {
        match self {
            Self::German => format!("KI-Batch: {total} Definitionen aktualisiert"),
            Self::English => format!("AI batch: {total} definitions updated"),
        }
    }

    pub fn ai_deleted(self, name: &str) -> String {
        match self {
            Self::German => format!("KI-Löschung: {name} entfernt"),
            Self::English => format!("AI deletion: {name} removed"),
        }
    }

    pub fn ai_reordered(self, problem: usize) -> String {
        match self {
            Self::German => format!("KI-Sortierung: Problem {problem} neu geordnet"),
            Self::English => format!("AI reorder: Problem {problem} reordered"),
        }
    }

    pub fn ai_patched(self, sig: &str) -> String {
        match self {
            Self::German => format!("KI-Patch: {sig} bearbeitet"),
            Self::English => format!("AI patch: {sig} edited"),
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::German => "Deutsch",
            Self::English => "English",
        })
    }
}

pub struct Strings {
    pub dark: &'static str,
    pub light: &'static str,
    pub theme_tooltip: &'static str,
    pub settings: &'static str,
    pub language: &'static str,
    pub theme: &'static str,
    pub number_display: &'static str,
    pub decimal_places: &'static str,
    pub notation: &'static str,
    pub notations: [&'static str; 4],
    pub decimal_separator: &'static str,
    pub separators: [&'static str; 2],
    pub update: &'static str,
    pub check_for_updates: &'static str,
    pub checking_for_updates: &'static str,
    pub no_update_available: &'static str,
    pub update_check_failed: &'static str,
    pub update_platform_unsupported: &'static str,
    pub clear_cache: &'static str,
    pub clearing_cache: &'static str,
    pub cache_description: &'static str,
    pub cache_cleared: &'static str,
    pub cache_clear_error: &'static str,
    pub local_library: &'static str,
    pub device_library: &'static str,
    pub calculator_view: &'static str,
    pub variables_and_functions: &'static str,
    pub usb_busy: &'static str,
    pub no_usb_device: &'static str,
    pub cx_connected: &'static str,
    pub open_file_ellipsis: &'static str,
    pub new_document_plus: &'static str,
    pub mcp_connector: &'static str,
    pub close: &'static str,
    pub processing_file: &'static str,
    pub open_collection_title: &'static str,
    pub open_collection_desc: &'static str,
    pub choose_folder_ellipsis: &'static str,
    pub new_folder_btn: &'static str,
    pub import_ellipsis: &'static str,
    pub change_folder_ellipsis: &'static str,
    pub modified_col: &'static str,
    pub organize_action: &'static str,
    pub export_action: &'static str,
    pub folder: &'static str,
    pub refresh: &'static str,
    pub connect_cx_title: &'static str,
    pub connect_cx_desc: &'static str,
    pub parent_folder: &'static str,
    pub last_transferred_col: &'static str,
    pub filter_files_placeholder: &'static str,
    pub reading_folder: &'static str,
    pub reading_device_folder: &'static str,
    pub folder_empty: &'static str,
    pub no_matching_files: &'static str,
    pub name_col: &'static str,
    pub size_col: &'static str,
    pub update_downloading: &'static str,
    pub open_on_github: &'static str,
    pub later: &'static str,
    pub downloading: &'static str,
    pub download_and_install: &'static str,
    pub local_mcp_connector: &'static str,
    pub mcp_active_status: &'static str,
    pub mcp_inactive_status: &'static str,
    pub mcp_instructions_desc: &'static str,
    pub copied: &'static str,
    pub copy_json: &'static str,
    pub create_folder_title: &'static str,
    pub folder_name_label: &'static str,
    pub create_btn: &'static str,
    pub move_folder_title: &'static str,
    pub move_file_title: &'static str,
    pub file_name_label: &'static str,
    pub apply_btn: &'static str,
    pub transfer_title: &'static str,
    pub transfer_btn: &'static str,
    pub choose_destination: &'static str,
    pub device_folder_label: &'static str,
    pub replace_existing_label: &'static str,
    pub cancel: &'static str,
    pub program_editor: &'static str,
    pub new_document: &'static str,
    pub compile_and_upload: &'static str,
    pub compile_and_save: &'static str,
    pub compile_and_upload_all: &'static str,
    pub compile_and_save_all: &'static str,
    pub undo: &'static str,
    pub save: &'static str,
    pub ok: &'static str,
    pub save_copy: &'static str,
    pub send_to_device: &'static str,
    pub check_syntax: &'static str,
    pub compile_all: &'static str,
    pub no_definitions: &'static str,
    pub problems: &'static str,
    pub add_problem: &'static str,
    pub add_function: &'static str,
    pub compiled: &'static str,
    pub uncompiled: &'static str,
    pub compile_error: &'static str,
    pub read_only_doc: &'static str,
    pub no_tibasic_def: &'static str,
    pub create_func_or_prgm: &'static str,
    pub function_name_placeholder: &'static str,
    pub params_placeholder: &'static str,
    pub params_label: &'static str,
    pub type_label: &'static str,
    pub access_label: &'static str,
    pub local_label: &'static str,
    pub source_mode: &'static str,
    pub formulas_mode: &'static str,
    pub copy: &'static str,
    pub paste: &'static str,
    pub fraction: &'static str,
    pub uncompiled_local: &'static str,
    pub jump_to_error: &'static str,
    pub syntax_valid: &'static str,
    pub readonly_def_hint: &'static str,
    pub test_locally: &'static str,
    pub add_line: &'static str,
    pub remove_line: &'static str,
    pub remove_fraction: &'static str,
    pub prev_lines: &'static str,
    pub next_lines: &'static str,
    pub local_preview: &'static str,
    pub to_editor: &'static str,
    pub calculating: &'static str,
    pub check_input: &'static str,
    pub enter_expression: &'static str,
    pub enter_value: &'static str,
    pub no_calculations_yet: &'static str,
    pub calc_empty_hint: &'static str,
    pub calc_example_label: &'static str,
    pub history: &'static str,
    pub reset: &'static str,
    pub clear: &'static str,
    pub palette_commands: &'static str,
    pub palette_definitions: &'static str,
    pub palette_symbols: &'static str,
    pub palette_relations: &'static str,
    pub palette_constants: &'static str,
    pub palette_structures: &'static str,
    pub session: &'static str,
    pub documents_and_library: &'static str,
    pub definitions_empty_hint: &'static str,
    pub to_calculator: &'static str,
    pub delete_single_letter_vars: &'static str,
    pub clear_all: &'static str,
    pub global_variables: &'static str,
    pub no_global_vars_hint: &'static str,
    pub delete: &'static str,
    pub defined_functions: &'static str,
    pub no_defined_funcs_hint: &'static str,
    pub done: &'static str,
    pub no_defs_to_compile: &'static str,
    pub device_compiled_offline_error: &'static str,
    pub connect_cx_usb_error: &'static str,
    pub usb_busy_error: &'static str,
    pub tns_extension_error: &'static str,
    pub dialog_filter_tns: &'static str,
    pub dialog_library_folder: &'static str,
    pub dialog_import_title: &'static str,
    pub dialog_export_title: &'static str,
    pub dialog_save_readonly_copy: &'static str,
    pub dialog_save_copy: &'static str,
    pub dialog_save_tns: &'static str,
}

pub const DE: Strings = Strings {
    dark: "Dunkel",
    light: "Hell",
    theme_tooltip: "Hell- / Dunkelmodus wechseln",
    settings: "Einstellungen",
    language: "Sprache",
    theme: "Design",
    number_display: "Darstellung von Näherungswerten",
    decimal_places: "Nachkommastellen",
    notation: "Schreibweise",
    notations: ["Automatisch", "Dezimal", "Wissenschaftlich", "Technisch"],
    decimal_separator: "Dezimaltrennzeichen",
    separators: ["Punkt (.)", "Komma (,)"],
    update: "Update",
    check_for_updates: "Nach Updates suchen",
    checking_for_updates: "Suche nach Updates …",
    no_update_available: "TI-ReSpire ist auf dem neuesten Stand.",
    update_check_failed: "Update-Suche fehlgeschlagen.",
    update_platform_unsupported: "Für diese Plattform sind keine automatischen Updates verfügbar.",
    clear_cache: "Cache und temporäre Dateien löschen",
    clearing_cache: "Wird bereinigt …",
    cache_description: "Bereinigt den Bibliothekscache und temporäre Update-Dateien, die älter als 24 Stunden sind.",
    cache_cleared: "Bereinigung abgeschlossen.",
    cache_clear_error: "Bereinigung fehlgeschlagen.",
    local_library: "Lokale Bibliothek",
    device_library: "Gerätebibliothek",
    calculator_view: "Rechneransicht",
    variables_and_functions: "Variablen und Funktionen",
    usb_busy: "USB aktiv",
    no_usb_device: "Kein USB-Gerät",
    cx_connected: "CX II verbunden",
    open_file_ellipsis: "Datei öffnen …",
    new_document_plus: "+  Neues Dokument",
    mcp_connector: "MCP-Connector",
    close: "Schließen",
    processing_file: "Datei wird verarbeitet …",
    open_collection_title: "Öffne deine TNS-Sammlung",
    open_collection_desc: "Wähle den Ordner, in dem deine Taschenrechner-Dokumente liegen.",
    choose_folder_ellipsis: "Ordner wählen …",
    new_folder_btn: "+ Ordner",
    import_ellipsis: "Importieren …",
    change_folder_ellipsis: "Ordner wechseln …",
    modified_col: "Geändert",
    organize_action: "Ordnen",
    export_action: "Export",
    folder: "Ordner",
    refresh: "Aktualisieren",
    connect_cx_title: "Schließe deinen CX II an",
    connect_cx_desc: "Sobald der Taschenrechner per USB verbunden ist, kannst du seine Dateien und MyLib öffnen.",
    parent_folder: "Übergeordnet",
    last_transferred_col: "Zuletzt übertragen",
    filter_files_placeholder: "Dateien filtern …",
    reading_folder: "Ordner wird gelesen …",
    reading_device_folder: "Geräteordner wird gelesen …",
    folder_empty: "Dieser Ordner ist leer",
    no_matching_files: "Keine passenden Dateien",
    name_col: "Name",
    size_col: "Größe",
    update_downloading: "Update wird heruntergeladen … Danach wird es installiert und TI-ReSpire startet automatisch neu.",
    open_on_github: "Auf GitHub öffnen",
    later: "Später",
    downloading: "Lädt herunter …",
    download_and_install: "Herunterladen & installieren",
    local_mcp_connector: "Lokaler MCP-Connector",
    mcp_active_status: "Aktiv (Live-Bridge bereit)",
    mcp_inactive_status: "Desktop-Bridge nicht aktiv",
    mcp_instructions_desc: "Kopiere diese JSON-Konfiguration und füge sie in Claude, Codex oder Gemini ein. KI-Assistenten können damit .tns-Dateien live im Editor bearbeiten, kompilieren, speichern und das CAS-System direkt testen.",
    copied: "Kopiert!",
    copy_json: "JSON kopieren",
    create_folder_title: "Ordner anlegen",
    folder_name_label: "Ordnername",
    create_btn: "Anlegen",
    move_folder_title: "Ordner verschieben oder umbenennen",
    move_file_title: "Datei verschieben oder umbenennen",
    file_name_label: "Dateiname",
    apply_btn: "Übernehmen",
    transfer_title: "Auf Taschenrechner übertragen",
    transfer_btn: "Übertragen",
    choose_destination: "Zielordner wählen",
    device_folder_label: "Geräteordner",
    replace_existing_label: "Vorhandene Datei ausdrücklich ersetzen",
    cancel: "Abbrechen",
    program_editor: "Programmeditor",
    new_document: "Neues Dokument",
    compile_and_upload: "Kompilieren & Hochladen",
    compile_and_save: "Kompilieren & Speichern",
    compile_and_upload_all: "Alles kompilieren & hochladen",
    compile_and_save_all: "Alles kompilieren & speichern",
    undo: "Rückgängig",
    save: "Speichern",
    ok: "OK",
    save_copy: "Kopie speichern",
    send_to_device: "Auf Gerät senden",
    check_syntax: "Syntax prüfen",
    compile_all: "Alles kompilieren",
    no_definitions: "Keine Definitionen",
    problems: "Probleme",
    add_problem: "+ Problem",
    add_function: "+ Funktion",
    compiled: "Kompiliert",
    uncompiled: "Nicht kompiliert",
    compile_error: "Kompilierfehler",
    read_only_doc: "Schreibgeschütztes Dokument",
    no_tibasic_def: "Dieses Problem hat keine TI-Basic-Definition",
    create_func_or_prgm: "Lege eine Funktion oder ein Programm an.",
    function_name_placeholder: "Funktionsname",
    params_placeholder: "z. B. a, b",
    params_label: "Parameter",
    type_label: "Typ",
    access_label: "Zugriff",
    local_label: "Lokal",
    source_mode: "Quelltext",
    formulas_mode: "Formeln",
    copy: "Kopieren",
    paste: "Einfügen",
    fraction: "Bruch",
    uncompiled_local: "Nicht kompiliert (lokal gesichert)",
    jump_to_error: "Zur Stelle",
    syntax_valid: "Syntax gültig",
    readonly_def_hint: "Diese Definition ist schreibgeschützt (Kopieren möglich)",
    test_locally: "Lokal testen",
    add_line: "+ Zeile",
    remove_line: "Zeile entfernen",
    remove_fraction: "Bruch entfernen",
    prev_lines: "‹ Zeilen",
    next_lines: "Zeilen ›",
    local_preview: "Lokale Vorschau",
    to_editor: "Zum Editor",
    calculating: "Rechnet …",
    check_input: "Eingabe prüfen",
    enter_expression: "Ausdruck eingeben",
    enter_value: "Wert eingeben",
    no_calculations_yet: "Noch keine Berechnung",
    calc_empty_hint: "Gib einen Ausdruck ein (z. B. solve(x^2=4,x)), definiere Funktionen oder ruf Programme aus Bibliothek und Entwürfen auf.",
    calc_example_label: "Beispiel  1/2 + 1/4",
    history: "Verlauf",
    reset: "Zurücksetzen",
    clear: "Leeren",
    palette_commands: "CAS-Befehle",
    palette_definitions: "Variablen, Entwürfe & Bibliothek",
    palette_symbols: "CAS-Zeichen & Operatoren",
    palette_relations: "Vergleiche und Bedingungen",
    palette_constants: "Konstanten und Winkel",
    palette_structures: "Listen und Matrizen",
    session: "Sitzung",
    documents_and_library: "Dokumente & Bibliothek",
    definitions_empty_hint: "Öffne eine TNS-Datei oder definiere Funktionen mit Define f(x)=... oder f(x):=...",
    to_calculator: "Zum Rechner",
    delete_single_letter_vars: "a–z löschen",
    clear_all: "Alles löschen",
    global_variables: "Globale Variablen",
    no_global_vars_hint: "Keine globalen Variablen gespeichert (z. B. a := 5 oder g := 9.81).",
    delete: "Löschen",
    defined_functions: "Definierte Funktionen",
    no_defined_funcs_hint: "Keine benutzerdefinierten Funktionen gespeichert (z. B. f(x) := x^2 + 1).",
    done: "Fertig",
    no_defs_to_compile: "Keine Definitionen zum Kompilieren vorhanden",
    device_compiled_offline_error: "Lokal kompiliert (Arbeitskopie gespeichert), aber kein passender CX II verbunden – Gerät anschließen und erneut speichern zum Hochladen.",
    connect_cx_usb_error: "Schließe einen TI-Nspire CX II per USB an",
    usb_busy_error: "USB-Vorgang läuft bereits",
    tns_extension_error: "Der Dateiname muss mit .tns enden",
    dialog_filter_tns: "TI-Nspire-Dokumente",
    dialog_library_folder: "Ordner der lokalen Bibliothek",
    dialog_import_title: "In Bibliothek importieren",
    dialog_export_title: "TNS exportieren",
    dialog_save_readonly_copy: "Originaldatei als Kopie speichern",
    dialog_save_copy: "Kopie speichern",
    dialog_save_tns: "TNS speichern",
};

pub const EN: Strings = Strings {
    dark: "Dark",
    light: "Light",
    theme_tooltip: "Switch light / dark mode",
    settings: "Settings",
    language: "Language",
    theme: "Appearance",
    number_display: "Approximate number display",
    decimal_places: "Decimal places",
    notation: "Notation",
    notations: ["Automatic", "Decimal", "Scientific", "Engineering"],
    decimal_separator: "Decimal separator",
    separators: ["Point (.)", "Comma (,)"],
    update: "Update",
    check_for_updates: "Check for updates",
    checking_for_updates: "Checking for updates …",
    no_update_available: "TI-ReSpire is up to date.",
    update_check_failed: "Could not check for updates.",
    update_platform_unsupported: "Automatic updates are unavailable for this platform.",
    clear_cache: "Clear cache and temporary files",
    clearing_cache: "Clearing files …",
    cache_description: "Clears the library cache and temporary update files older than 24 hours.",
    cache_cleared: "Cleanup complete.",
    cache_clear_error: "Cleanup failed.",
    local_library: "Local Library",
    device_library: "Device Library",
    calculator_view: "Calculator",
    variables_and_functions: "Variables & Functions",
    usb_busy: "USB busy",
    no_usb_device: "No USB device",
    cx_connected: "CX II connected",
    open_file_ellipsis: "Open File …",
    new_document_plus: "+  New Document",
    mcp_connector: "MCP Connector",
    close: "Close",
    processing_file: "Processing file …",
    open_collection_title: "Open your TNS collection",
    open_collection_desc: "Select the folder where your calculator documents are stored.",
    choose_folder_ellipsis: "Choose Folder …",
    new_folder_btn: "+ Folder",
    import_ellipsis: "Import …",
    change_folder_ellipsis: "Change Folder …",
    modified_col: "Modified",
    organize_action: "Move",
    export_action: "Export",
    folder: "Folder",
    refresh: "Refresh",
    connect_cx_title: "Connect your CX II",
    connect_cx_desc: "Once your calculator is connected via USB, you can open its files and MyLib.",
    parent_folder: "Parent",
    last_transferred_col: "Last transferred",
    filter_files_placeholder: "Filter files …",
    reading_folder: "Reading folder …",
    reading_device_folder: "Reading device folder …",
    folder_empty: "This folder is empty",
    no_matching_files: "No matching files",
    name_col: "Name",
    size_col: "Size",
    update_downloading: "Downloading update … It will install and restart TI-ReSpire automatically.",
    open_on_github: "Open on GitHub",
    later: "Later",
    downloading: "Downloading …",
    download_and_install: "Download & install",
    local_mcp_connector: "Local MCP Connector",
    mcp_active_status: "Active (Live bridge ready)",
    mcp_inactive_status: "Desktop bridge inactive",
    mcp_instructions_desc: "Copy this JSON configuration and paste it into Claude, Codex, or Gemini. AI assistants can edit, compile, and save .tns files live in the editor and test the CAS directly.",
    copied: "Copied!",
    copy_json: "Copy JSON",
    create_folder_title: "Create Folder",
    folder_name_label: "Folder name",
    create_btn: "Create",
    move_folder_title: "Move or rename folder",
    move_file_title: "Move or rename file",
    file_name_label: "File name",
    apply_btn: "Apply",
    transfer_title: "Transfer to calculator",
    transfer_btn: "Transfer",
    choose_destination: "Choose destination",
    device_folder_label: "Device folder",
    replace_existing_label: "Explicitly replace existing file",
    cancel: "Cancel",
    program_editor: "Program Editor",
    new_document: "New Document",
    compile_and_upload: "Compile & Upload",
    compile_and_save: "Compile & Save",
    compile_and_upload_all: "Compile & Upload All",
    compile_and_save_all: "Compile & Save All",
    undo: "Undo",
    save: "Save",
    ok: "OK",
    save_copy: "Save Copy",
    send_to_device: "Send to Device",
    check_syntax: "Check Syntax",
    compile_all: "Compile All",
    no_definitions: "No definitions",
    problems: "Problems",
    add_problem: "+ Problem",
    add_function: "+ Function",
    compiled: "Compiled",
    uncompiled: "Not compiled",
    compile_error: "Compile error",
    read_only_doc: "Read-only document",
    no_tibasic_def: "This problem has no TI-Basic definition",
    create_func_or_prgm: "Create a function or program.",
    function_name_placeholder: "Function name",
    params_placeholder: "e.g. a, b",
    params_label: "Parameters",
    type_label: "Type",
    access_label: "Access",
    local_label: "Local",
    source_mode: "Source",
    formulas_mode: "Formulas",
    copy: "Copy",
    paste: "Paste",
    fraction: "Fraction",
    uncompiled_local: "Not compiled (saved locally)",
    jump_to_error: "Jump to error",
    syntax_valid: "Syntax valid",
    readonly_def_hint: "This definition is read-only (copying allowed)",
    test_locally: "Test Locally",
    add_line: "+ Line",
    remove_line: "Remove Line",
    remove_fraction: "Remove Fraction",
    prev_lines: "‹ Lines",
    next_lines: "Lines ›",
    local_preview: "Local Preview",
    to_editor: "To Editor",
    calculating: "Calculating …",
    check_input: "Check input",
    enter_expression: "Enter expression",
    enter_value: "Enter value",
    no_calculations_yet: "No calculations yet",
    calc_empty_hint: "Enter an expression (e.g. solve(x^2=4,x)), define functions, or call programs from the library and open drafts.",
    calc_example_label: "Example  1/2 + 1/4",
    history: "History",
    reset: "Reset",
    clear: "Clear",
    palette_commands: "CAS Commands",
    palette_definitions: "Variables, Drafts & Library",
    palette_symbols: "CAS Symbols & Operators",
    palette_relations: "Comparisons & Conditions",
    palette_constants: "Constants & Angles",
    palette_structures: "Lists & Matrices",
    session: "Session",
    documents_and_library: "Documents & Library",
    definitions_empty_hint: "Open a TNS file or define functions using Define f(x)=... or f(x):=...",
    to_calculator: "To Calculator",
    delete_single_letter_vars: "Delete a–z",
    clear_all: "Clear All",
    global_variables: "Global Variables",
    no_global_vars_hint: "No global variables stored (e.g. a := 5 or g := 9.81).",
    delete: "Delete",
    defined_functions: "Defined Functions",
    no_defined_funcs_hint: "No user-defined functions stored (e.g. f(x) := x^2 + 1).",
    done: "Done",
    no_defs_to_compile: "No definitions available to compile",
    device_compiled_offline_error: "Compiled locally (working copy saved), but no matching CX II connected – connect the device and save again to upload.",
    connect_cx_usb_error: "Connect a TI-Nspire CX II via USB",
    usb_busy_error: "USB operation already in progress",
    tns_extension_error: "The file name must end with .tns",
    dialog_filter_tns: "TI-Nspire documents",
    dialog_library_folder: "Local library folder",
    dialog_import_title: "Import into library",
    dialog_export_title: "Export TNS",
    dialog_save_readonly_copy: "Save original file as copy",
    dialog_save_copy: "Save Copy",
    dialog_save_tns: "Save TNS",
};
