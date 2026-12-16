//! Native TI-Nspire documents, including stored TI-Basic symbols.

mod container;
mod program;
mod tixc;
mod xml;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use quick_xml::events::Event;
use quick_xml::{Reader, escape};
use ti_basic::{
    Access, AngleMode, CalcMode, ComplexFormat, Diagnostic, Routine, compile, name_key,
    valid_library_name,
};

use crate::container::Archive;
use crate::program::Stored;
pub use crate::program::{StoredSymbol, StoredSymbolKind};
use crate::xml::{DECLARATION, Edits, Node};

pub const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_ENTRY: usize = 24 * 1024 * 1024;
const MAX_DOCUMENT_XML: usize = 48 * 1024 * 1024;
const MAX_PROBLEMS: usize = 50;

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Ungültige TNS: {0}")]
    Format(&'static str),
    #[error("Nicht unterstützte TNS-Variante: {0}")]
    Unsupported(&'static str),
    #[error("Beschädigter TNS-Eintrag {0}")]
    Integrity(String),
    #[error("Dokument überschreitet das Größenlimit")]
    Limit,
    #[error("Schreibgeschützte TNS: {0}")]
    ReadOnly(String),
    #[error("Problem {problem}, {routine}: {source}")]
    Compile {
        problem: usize,
        routine: String,
        #[source]
        source: Diagnostic,
    },
    #[error("Problem {problem}: {message}")]
    Problem { problem: usize, message: String },
    #[error("'{0}' ist als Name einer TI-Bibliothek ungültig (1–16 Zeichen)")]
    LibraryName(String),
    #[error(transparent)]
    Xml(#[from] quick_xml::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct Definition {
    pub routine: Routine,
    pub read_only: bool,
    slot: Option<usize>,
}

/// One submitted row from a saved TI.Scratchpad widget.
#[derive(Debug, PartialEq, Eq)]
pub struct SavedScratchpadCalculation {
    pub problem: usize,
    pub widget: usize,
    pub input: String,
    pub display_result: Option<String>,
    pub full_result: Option<String>,
    /// TI's serialized context codes. Their meanings are defined by the exporting TI-OS.
    pub context: BTreeMap<String, String>,
}

/// Decoded TI-Nspire CAS evaluation settings from `<sp:ctxt>` or `Document.xml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CalculatorSettings {
    pub angle_mode: Option<AngleMode>,
    pub calc_mode: Option<CalcMode>,
    pub complex_format: Option<ComplexFormat>,
}

impl CalculatorSettings {
    pub fn from_ti_codes(ang: Option<&str>, comp: Option<&str>, cplx: Option<&str>) -> Self {
        Self {
            angle_mode: match ang.map(str::trim) {
                Some("1") => Some(AngleMode::Radian),
                Some("2") => Some(AngleMode::Degree),
                Some("3") => Some(AngleMode::Gradian),
                _ => None,
            },
            calc_mode: match comp.map(str::trim) {
                Some("1") => Some(CalcMode::Auto),
                Some("2") => Some(CalcMode::Exact),
                Some("3") => Some(CalcMode::Approx),
                _ => None,
            },
            complex_format: match cplx.map(str::trim) {
                Some("1") => Some(ComplexFormat::Real),
                Some("2") => Some(ComplexFormat::Rectangular),
                Some("3") => Some(ComplexFormat::Polar),
                _ => None,
            },
        }
    }

    pub fn merge_over(&self, fallback: &Self) -> Self {
        Self {
            angle_mode: self.angle_mode.or(fallback.angle_mode),
            calc_mode: self.calc_mode.or(fallback.calc_mode),
            complex_format: self.complex_format.or(fallback.complex_format),
        }
    }
}

/// Full parsed entry from a Calculator / Scratchpad `<sp:erow>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalculatorRow {
    pub problem: usize,
    pub widget: usize,
    pub input: String,
    pub executed: Option<String>,
    pub display_result: Option<String>,
    pub full_result: Option<String>,
    pub interactive_output: Vec<String>,
    pub context: BTreeMap<String, String>,
    pub settings: CalculatorSettings,
}

/// Exact Calculator state extracted from a `.tns` document (`TI.Scratchpad` widgets + `Document.xml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CalculatorSnapshot {
    pub document_settings: CalculatorSettings,
    pub effective_settings: CalculatorSettings,
    pub pending_expression: String,
    pub pending_cursor: Option<usize>,
    pub rows: Vec<CalculatorRow>,
}

/// Extract plain-text formula/text and optional UTF-8 byte cursor position from a TI `<r2dtotree>` XML snippet.
pub fn parse_r2dtotree(raw: &str) -> (String, Option<usize>) {
    let mut reader = Reader::from_str(raw);
    let mut out = String::new();
    let mut cursor = None;
    let mut skip_depth = 0usize;
    let mut para_count = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref tag)) => {
                let local = tag.local_name();
                if skip_depth > 0 || local.as_ref() == b"formatManager" {
                    skip_depth += 1;
                    continue;
                }
                if local.as_ref() == b"node" {
                    for attr in tag.attributes().flatten() {
                        if attr.key.as_ref() == b"name"
                            && let Ok(val) = attr.unescape_value()
                            && val == "1para"
                        {
                            if para_count > 0 && !out.is_empty() && !out.ends_with('\n') {
                                out.push('\n');
                            }
                            para_count += 1;
                        }
                    }
                } else if local.as_ref() == b"cursor" {
                    cursor = Some(out.len());
                }
            }
            Ok(Event::Empty(ref tag)) => {
                if skip_depth == 0 && tag.local_name().as_ref() == b"cursor" {
                    cursor = Some(out.len());
                }
            }
            Ok(Event::End(_)) => {
                skip_depth = skip_depth.saturating_sub(1);
            }
            Ok(Event::Text(ref text)) => {
                if skip_depth == 0
                    && let Ok(raw_text) = std::str::from_utf8(text.as_ref())
                {
                    let decoded = escape::unescape(raw_text)
                        .map(|s| s.into_owned())
                        .unwrap_or_else(|_| raw_text.to_owned());
                    out.push_str(&normalize_calc_text(&decoded));
                }
            }
            Ok(Event::GeneralRef(ref entity)) => {
                if skip_depth == 0 {
                    if let Ok(Some(ch)) = entity.resolve_char_ref() {
                        let mut buf = [0u8; 4];
                        out.push_str(&normalize_calc_text(ch.encode_utf8(&mut buf)));
                    } else if let Ok(name) = std::str::from_utf8(entity.as_ref()) {
                        match name {
                            "lt" => out.push('<'),
                            "gt" => out.push('>'),
                            "amp" => out.push('&'),
                            "apos" => out.push('\''),
                            "quot" => out.push('"'),
                            _ => {
                                let raw_ent = format!("&{name};");
                                let decoded = escape::unescape(&raw_ent)
                                    .map(|s| s.into_owned())
                                    .unwrap_or(raw_ent);
                                out.push_str(&normalize_calc_text(&decoded));
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    (out, cursor)
}

fn normalize_calc_text(s: &str) -> String {
    if !s.contains(['\u{2009}', '\u{f000}']) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{2009}' => out.push(' '),
            '\u{f000}' => out.push('E'),
            other => out.push(other),
        }
    }
    out
}

#[derive(Debug)]
struct ProblemSource {
    xml: String,
    root: Node,
    stored: Vec<Stored>,
    other_names: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub number: usize,
    pub title: String,
    pub definitions: Vec<Definition>,
    pub symbols: Vec<StoredSymbol>,
    pub read_only: Option<String>,
    pub foreign_pages: usize,
    source: Option<Arc<ProblemSource>>,
    entry: String,
}

impl Problem {
    fn blank(number: usize) -> Self {
        Self {
            number,
            title: String::new(),
            definitions: Vec::new(),
            symbols: Vec::new(),
            read_only: None,
            foreign_pages: 0,
            source: None,
            entry: format!("Problem{number}.xml"),
        }
    }

    fn from_xml(number: usize, entry: &str, data: String) -> Result<Self> {
        let root = xml::parse(&data)?;
        if root.name != "prob"
            || root
                .attrs
                .get("xmlns")
                .is_none_or(|ns| ns != "urn:TI.Problem")
            || root.attrs.get("ver").is_none_or(|version| version != "1.0")
        {
            return Err(Error::Unsupported("Problem-Schema"));
        }

        let mut stored = Vec::new();
        let mut other_names = HashSet::new();
        let mut definitions = Vec::new();
        let mut symbols_out = Vec::new();
        if let Some(symbols) = root.child("sym") {
            for symbol in &symbols.children {
                if symbol.name == "e"
                    && let Ok(Some(value)) = program::read(symbol, &data)
                {
                    let editors = program::editor(&root, &data, &value.routine.name)?;
                    let read_only = !value.editable
                        || editors
                            .iter()
                            .any(|editor| !program::draft_matches(editor, &data, &value.routine));
                    definitions.push(Definition {
                        routine: value.routine.clone(),
                        read_only,
                        slot: Some(stored.len()),
                    });
                    stored.push(value);
                } else {
                    if symbol.name == "e"
                        && let Ok(Some(sym_val)) = program::read_symbol(symbol, &data)
                    {
                        symbols_out.push(sym_val);
                    }
                    if let Ok(Some(name)) = symbol.text(&data, "n") {
                        other_names.insert(name_key(&name));
                    }
                }
            }
        }
        let mut widgets = Vec::new();
        root.descendants("wdgt", &mut widgets);
        let foreign_pages = widgets
            .iter()
            .filter(|widget| {
                widget
                    .attrs
                    .get("type")
                    .is_none_or(|name| name != "TI.ProgramEditor")
            })
            .count();
        let title = root.attrs.get("pbname").cloned().unwrap_or_default();
        Ok(Self {
            number,
            title,
            definitions,
            symbols: symbols_out,
            read_only: None,
            foreign_pages,
            source: Some(Arc::new(ProblemSource {
                xml: data,
                root,
                stored,
                other_names,
            })),
            entry: entry.to_owned(),
        })
    }

    pub fn add_definition(&mut self, routine: Routine) -> Result<usize> {
        if let Some(reason) = &self.read_only {
            return Err(Error::ReadOnly(reason.to_owned()));
        }
        let index = self.definitions.len();
        self.definitions.push(Definition {
            routine,
            read_only: false,
            slot: None,
        });
        Ok(index)
    }

    pub fn remove_definition(&mut self, index: usize) -> Result<Definition> {
        if let Some(reason) = &self.read_only {
            return Err(Error::ReadOnly(reason.to_owned()));
        }
        let Some(def) = self.definitions.get(index) else {
            return Err(Error::Problem {
                problem: self.number,
                message: format!("Definition-Index {index} existiert nicht"),
            });
        };
        if def.read_only {
            return Err(Error::ReadOnly(def.routine.name.clone()));
        }
        Ok(self.definitions.remove(index))
    }

    pub fn reorder_definitions(&mut self, order: &[usize]) -> Result<()> {
        if let Some(reason) = &self.read_only {
            return Err(Error::ReadOnly(reason.to_owned()));
        }
        let len = self.definitions.len();
        if order.len() != len {
            return Err(Error::Problem {
                problem: self.number,
                message: "Reihenfolge muss genau alle Definitionen enthalten".into(),
            });
        }
        let mut seen = vec![false; len];
        for &idx in order {
            let Some(slot) = seen.get_mut(idx) else {
                return Err(Error::Problem {
                    problem: self.number,
                    message: format!("Ungültiger Definitions-Index {idx}"),
                });
            };
            if *slot {
                return Err(Error::Problem {
                    problem: self.number,
                    message: "Reihenfolge enthält doppelte Definitionen".into(),
                });
            }
            *slot = true;
        }
        let mut old: Vec<Option<Definition>> = self.definitions.drain(..).map(Some).collect();
        self.definitions = order
            .iter()
            .map(|&idx| old[idx].take().expect("validated permutation"))
            .collect();
        Ok(())
    }

    pub fn stored_name(&self, def_index: usize) -> Option<&str> {
        let def = self.definitions.get(def_index)?;
        let slot = def.slot?;
        self.source
            .as_ref()?
            .stored
            .get(slot)
            .map(|stored| stored.routine.name.as_str())
    }

    fn metadata_valid_selected(&self, include: &dyn Fn(usize) -> bool) -> Result<()> {
        let mut names = self
            .source
            .as_ref()
            .map_or_else(HashSet::new, |source| source.other_names.clone());
        for (idx, def) in self.definitions.iter().enumerate() {
            let name = if include(idx) {
                &def.routine.name
            } else if let Some(stored) = self.stored_name(idx) {
                stored
            } else {
                continue;
            };
            if !names.insert(name_key(name)) {
                return Err(Error::Problem {
                    problem: self.number,
                    message: format!("Der Name {name} ist bereits vergeben"),
                });
            }
        }
        Ok(())
    }

    fn changed(&self, definition: &Definition) -> bool {
        definition
            .slot
            .and_then(|slot| self.source.as_ref()?.stored.get(slot))
            .is_none_or(|stored| stored.routine != definition.routine)
    }

    fn updated_xml_selected(&self, include: &dyn Fn(usize) -> bool) -> Result<Option<Vec<u8>>> {
        let mut deleted_slots = Vec::new();
        let mut reordered = false;
        if let Some(source) = &self.source {
            let present_slots: HashSet<usize> =
                self.definitions.iter().filter_map(|def| def.slot).collect();
            for slot in 0..source.stored.len() {
                if !present_slots.contains(&slot) {
                    deleted_slots.push(slot);
                }
            }
            let mut last_slot: Option<usize> = None;
            let mut seen_new = false;
            for def in &self.definitions {
                match def.slot {
                    Some(slot) => {
                        if seen_new || last_slot.is_some_and(|prev| slot <= prev) {
                            reordered = true;
                            break;
                        }
                        last_slot = Some(slot);
                    }
                    None => {
                        seen_new = true;
                    }
                }
            }
        }
        let structural_change = !deleted_slots.is_empty() || reordered;
        let edited = structural_change
            || self
                .definitions
                .iter()
                .enumerate()
                .any(|(idx, definition)| include(idx) && self.changed(definition));
        if let Some(reason) = self.read_only.as_ref() {
            if edited {
                return Err(Error::ReadOnly(reason.clone()));
            }
            return Ok(None);
        }
        if !edited && self.source.is_some() {
            return Ok(None);
        }
        self.metadata_valid_selected(include)?;
        if structural_change && let Some(source) = &self.source {
            for &slot in &deleted_slots {
                if !source.stored[slot].editable {
                    return Err(Error::ReadOnly(source.stored[slot].routine.name.clone()));
                }
            }
            let mut edits = Edits::new();
            let mut new_pages = String::new();
            for &slot in &deleted_slots {
                let stored = &source.stored[slot];
                for card in program::sole_editor_cards(&source.root, &source.xml, &stored.routine.name)? {
                    edits.replace(card.outer.clone(), String::new());
                }
            }
            let stored_ranges: HashSet<(usize, usize)> = source
                .stored
                .iter()
                .map(|s| (s.symbol.start, s.symbol.end))
                .collect();
            let mut non_program_symbols = String::new();
            if let Some(symbols) = source.root.child("sym") {
                for child in &symbols.children {
                    if !stored_ranges.contains(&(child.outer.start, child.outer.end)) {
                        non_program_symbols.push_str(&source.xml[child.outer.clone()]);
                    }
                }
            }
            let mut ordered_symbols = String::new();
            for (idx, definition) in self.definitions.iter().enumerate() {
                if include(idx) {
                    let routine = &definition.routine;
                    let changed = self.changed(definition);
                    if changed {
                        if definition.read_only {
                            return Err(Error::ReadOnly(routine.name.clone()));
                        }
                        if self.number != 1 && routine.access != Access::Local {
                            return Err(Error::Problem {
                                problem: self.number,
                                message: format!(
                                    "{} muss für LibPub oder LibPriv ins erste Problem",
                                    routine.name
                                ),
                            });
                        }
                        compile(routine).map_err(|source| Error::Compile {
                            problem: self.number,
                            routine: routine.name.clone(),
                            source,
                        })?;
                    }
                    let old_stored = definition.slot.and_then(|s| source.stored.get(s));
                    if let Some(stored) = old_stored {
                        if changed {
                            ordered_symbols.push_str(&program::encode(routine, Some(stored))?);
                            for editor in
                                program::editor(&source.root, &source.xml, &stored.routine.name)?
                            {
                                program::update_editor(&mut edits, &source.xml, editor, routine)?;
                            }
                        } else {
                            ordered_symbols.push_str(&source.xml[stored.symbol.clone()]);
                        }
                    } else {
                        ordered_symbols.push_str(&program::encode(routine, None)?);
                        new_pages.push_str(&program::card(routine)?);
                    }
                } else if let Some(stored) = definition.slot.and_then(|s| source.stored.get(s)) {
                    ordered_symbols.push_str(&source.xml[stored.symbol.clone()]);
                }
            }
            let sym_inner = format!("{non_program_symbols}{ordered_symbols}");
            if let Some(symbols) = source.root.child("sym") {
                edits.replace(symbols.outer.clone(), format!("<sym>{sym_inner}</sym>"));
            } else if !sym_inner.is_empty() {
                edits.insert(source.root.inner.start, format!("<sym>{sym_inner}</sym>"));
            }
            if !new_pages.is_empty() {
                edits.insert(source.root.inner.end, new_pages);
            }
            return Ok(Some(edits.apply(&source.xml)?));
        }
        let mut new_symbols = String::new();
        let mut new_pages = String::new();
        let mut edits = Edits::new();
        for (idx, definition) in self.definitions.iter().enumerate() {
            if !include(idx) || !self.changed(definition) {
                continue;
            }
            let routine = &definition.routine;
            if definition.read_only {
                return Err(Error::ReadOnly(routine.name.clone()));
            }
            if self.number != 1 && routine.access != Access::Local {
                return Err(Error::Problem {
                    problem: self.number,
                    message: format!(
                        "{} muss für LibPub oder LibPriv ins erste Problem",
                        routine.name
                    ),
                });
            }
            compile(routine).map_err(|source| Error::Compile {
                problem: self.number,
                routine: routine.name.clone(),
                source,
            })?;
            if let Some((source, stored)) = definition.slot.and_then(|slot| {
                let source = self.source.as_ref()?;
                Some((source, source.stored.get(slot)?))
            }) {
                edits.replace(
                    stored.symbol.clone(),
                    program::encode(routine, Some(stored))?,
                );
                for editor in program::editor(&source.root, &source.xml, &stored.routine.name)? {
                    program::update_editor(&mut edits, &source.xml, editor, routine)?;
                }
            } else {
                new_symbols.push_str(&program::encode(routine, None)?);
                new_pages.push_str(&program::card(routine)?);
            }
        }
        if let Some(source) = &self.source {
            if !new_symbols.is_empty() {
                if let Some(symbols) = source.root.child("sym") {
                    if symbols.empty_tag() {
                        edits.replace(symbols.outer.clone(), format!("<sym>{new_symbols}</sym>"));
                    } else {
                        edits.insert(symbols.inner.end, new_symbols);
                    }
                } else {
                    edits.insert(source.root.inner.start, format!("<sym>{new_symbols}</sym>"));
                }
                edits.insert(source.root.inner.end, new_pages);
            }
            Ok(Some(edits.apply(&source.xml)?))
        } else {
            Ok(Some(format!(
                "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"{}\"><sym>{new_symbols}</sym>{new_pages}</prob>",
                xml::text(&self.title)
            ).into_bytes()))
        }
    }
}

#[derive(Debug, Clone)]
pub struct Document {
    archive: Arc<Archive>,
    pub problems: Vec<Problem>,
    read_only: Option<String>,
    doc_xml: Option<Arc<str>>,
    doc_entry: String,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            archive: Arc::new(Archive::empty()),
            problems: vec![Problem::blank(1)],
            read_only: None,
            doc_xml: None,
            doc_entry: "Document.xml".into(),
        }
    }

    pub fn read(bytes: Vec<u8>) -> Result<Self> {
        Self::read_shared(Arc::from(bytes))
    }

    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let bytes: Arc<[u8]> = Arc::from(bytes);
        match Self::read_shared(Arc::clone(&bytes)) {
            Err(error) if bytes.starts_with(b"*TIMLP") && bytes.len() <= MAX_FILE => Ok(Self {
                archive: Arc::new(Archive::opaque(bytes)),
                problems: Vec::new(),
                read_only: Some(error.to_string()),
                doc_xml: None,
                doc_entry: String::new(),
            }),
            result => result,
        }
    }

    pub fn read_shared(bytes: Arc<[u8]>) -> Result<Self> {
        let archive = Arc::new(Archive::read(bytes)?);
        let document_index = archive
            .path("Document.xml")
            .ok_or(Error::Format("Document.xml fehlt"))?;
        let doc_entry = archive.entries[document_index].name.clone();
        let mut read_only = None;
        let mut total_xml = 0;
        let doc_xml = match read_xml(&archive, document_index, &mut total_xml) {
            Ok(xml) => {
                match xml::parse(&xml) {
                    Ok(root)
                        if root.name == "doc"
                            && root
                                .attrs
                                .get("ver")
                                .is_some_and(|version| version == "1.0") =>
                    {
                        let mode = root.child("settings").and_then(|settings| {
                            settings.text(&xml, "readOnlyMode").ok().flatten()
                        });
                        if mode.as_deref().is_some_and(|value| value != "0") {
                            read_only = Some("TI-Dokument ist schreibgeschützt".into());
                        }
                    }
                    Ok(_) => read_only = Some("Unbekanntes Dokument-Schema".into()),
                    Err(error) => read_only = Some(error.to_string()),
                }
                Some(Arc::from(xml))
            }
            Err(error) => {
                read_only = Some(error.to_string());
                None
            }
        };

        let mut problems = Vec::new();
        for (index, entry) in archive.entries.iter().enumerate() {
            let Some(number) = problem_number(&entry.name) else {
                continue;
            };
            if problems.len() >= MAX_PROBLEMS {
                return Err(Error::Limit);
            }
            let problem = read_xml(&archive, index, &mut total_xml)
                .and_then(|data| Problem::from_xml(number, &entry.name, data));
            problems.push(match problem {
                Ok(problem) => problem,
                Err(error) => Problem {
                    read_only: Some(error.to_string()),
                    entry: entry.name.clone(),
                    ..Problem::blank(number)
                },
            });
        }
        problems.sort_by_key(|problem| problem.number);
        if problems.is_empty()
            || problems
                .iter()
                .enumerate()
                .any(|(i, problem)| problem.number != i + 1)
        {
            read_only = Some("Unbekannte Problemreihenfolge".into());
        }
        Ok(Self {
            archive,
            problems,
            read_only,
            doc_xml,
            doc_entry,
        })
    }

    pub fn read_only(&self) -> Option<&str> {
        self.read_only.as_deref()
    }

    pub fn original(&self) -> &[u8] {
        self.archive.bytes()
    }

    pub fn original_shared(&self) -> Arc<[u8]> {
        self.archive.bytes_shared()
    }

    pub fn entry_names(&self) -> impl Iterator<Item = &str> {
        self.archive.entries.iter().map(|entry| entry.name.as_str())
    }

    pub fn entry(&self, name: &str) -> Result<Vec<u8>> {
        let index = self
            .archive
            .path(name)
            .ok_or(Error::Format("Der Eintrag fehlt"))?;
        self.archive.payload(index)
    }

    /// Create a minimal valid `.tns` document containing one Calculator (`TI.Scratchpad`) page.
    pub fn new_calculator_tns() -> Result<Vec<u8>> {
        let doc_xml = format!(
            "{DECLARATION}<doc ver=\"1.0\"><properties><product>28</product><platform>2</platform><swver>6.3.0.119 SE CAS Win </swver></properties><settings><assessmentMode>0</assessmentMode><lastview>1</lastview><readOnlyMode>0</readOnlyMode><lang>de</lang><dfmt>0</dfmt><tfmt>0</tfmt><curr>0</curr><expf>1</expf><ddig>7</ddig><angf>2</angf><exapp>1</exapp><cplxf>1</cplxf><unit>1</unit><casAndExactMode>1</casAndExactMode><vectf>1</vectf><base>1</base></settings><cardIntendedData><cardIntendedWidth>320</cardIntendedWidth><cardIntendedHeight>217</cardIntendedHeight><cardIntendedDensity>125.000000</cardIntendedDensity></cardIntendedData><rights></rights><nps>1</nps><imgsize>0</imgsize></doc>"
        );
        let auth = "&lt;r2dtotree version=&quot;1&quot;&gt;&lt;node name=&quot;0el&quot;&gt;&lt;leaf name=&quot;0text&quot;&gt;&lt;cursor index=&quot;0&quot;/&gt;&lt;/leaf&gt;&lt;/node&gt;&lt;/r2dtotree&gt;";
        let problem_xml = format!(
            "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\"><sym></sym><card clay=\"0\" h1=\"10000\" h2=\"10000\" w1=\"10000\" w2=\"10000\"><isDummyCard>0</isDummyCard><flag>0</flag><wdgt xmlns:sp=\"urn:TI.Scratchpad\" type=\"TI.Scratchpad\" ver=\"1.0\"><sp:mFlags>0</sp:mFlags><sp:value>0</sp:value><sp:auth>{auth}</sp:auth></wdgt></card></prob>"
        );
        Archive::empty().write(BTreeMap::from([
            ("Document.xml".into(), doc_xml.into_bytes()),
            ("Problem1.xml".into(), problem_xml.into_bytes()),
        ]))
    }

    /// Read exact Calculator rows, interactive output, settings, and pending expression from a `.tns` document.
    pub fn calculator_snapshot(&self) -> Result<CalculatorSnapshot> {
        let document_settings = self.document_settings();
        let mut rows = Vec::new();
        let mut pending_expression = String::new();
        let mut pending_cursor = None;
        let mut any_readable = false;
        let mut any_failed = false;

        for problem in &self.problems {
            let Some(source) = &problem.source else {
                if problem.read_only.is_some() {
                    any_failed = true;
                }
                continue;
            };
            any_readable = true;
            let mut widgets = Vec::new();
            source.root.descendants("wdgt", &mut widgets);
            for (index, widget) in widgets.into_iter().enumerate() {
                if widget.attrs.get("type").map(String::as_str) != Some("TI.Scratchpad") {
                    continue;
                }
                if let Ok(Some(auth_raw)) = widget.text(&source.xml, "auth") {
                    let (parsed, cursor) = parse_r2dtotree(&auth_raw);
                    let trimmed = parsed.trim_matches(['\r', '\n']);
                    pending_cursor = cursor.map(|c| c.min(trimmed.len()));
                    pending_expression = trimmed.to_owned();
                }
                for row in widget.children.iter().filter(|child| child.name == "erow") {
                    let Some(input_raw) = row.text(&source.xml, "entr")? else {
                        continue;
                    };
                    let input = normalize_calc_text(&input_raw);
                    let executed = row
                        .text(&source.xml, "exct")?
                        .map(|s| normalize_calc_text(&s));
                    let result = row.child("rslt");
                    let display_result = result
                        .map(|r| r.text(&source.xml, "disp"))
                        .transpose()?
                        .flatten()
                        .map(|s| normalize_calc_text(&s));
                    let full_result = result
                        .map(|r| r.text(&source.xml, "full"))
                        .transpose()?
                        .flatten()
                        .map(|s| normalize_calc_text(&s));
                    let interactive_output = row
                        .text(&source.xml, "intr")?
                        .map(|raw| {
                            let (text, _) = parse_r2dtotree(&raw);
                            text.lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .map(str::to_owned)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if result.is_none() && interactive_output.is_empty() {
                        continue;
                    }
                    let context = row
                        .child("ctxt")
                        .map(|node| node.attrs.clone())
                        .unwrap_or_default();
                    let settings = CalculatorSettings::from_ti_codes(
                        context.get("ang").map(String::as_str),
                        context.get("comp").map(String::as_str),
                        context.get("cplx").map(String::as_str),
                    );
                    rows.push(CalculatorRow {
                        problem: problem.number,
                        widget: index + 1,
                        input,
                        executed,
                        display_result,
                        full_result,
                        interactive_output,
                        context,
                        settings,
                    });
                }
            }
        }

        if !any_readable && any_failed {
            return Err(Error::Unsupported("Problem-Schema"));
        }

        let effective_settings = rows
            .last()
            .map_or(document_settings, |r| r.settings.merge_over(&document_settings));

        Ok(CalculatorSnapshot {
            document_settings,
            effective_settings,
            pending_expression,
            pending_cursor,
            rows,
        })
    }

    fn document_settings(&self) -> CalculatorSettings {
        let Some(doc_xml) = &self.doc_xml else {
            return CalculatorSettings::default();
        };
        let Ok(root) = xml::parse(doc_xml) else {
            return CalculatorSettings::default();
        };
        let Some(settings) = root.child("settings") else {
            return CalculatorSettings::default();
        };
        CalculatorSettings::from_ti_codes(
            settings.text(doc_xml, "angf").ok().flatten().as_deref(),
            settings.text(doc_xml, "exapp").ok().flatten().as_deref(),
            settings.text(doc_xml, "cplxf").ok().flatten().as_deref(),
        )
    }

    /// Read submitted rows for comparison with the handheld during live tests.
    /// A saved document does not establish a live session or its pending entry.
    pub fn saved_scratchpad_calculations(&self) -> Result<Vec<SavedScratchpadCalculation>> {
        let mut calculations = Vec::new();
        let mut any_readable = false;
        let mut any_failed = false;
        for problem in &self.problems {
            let Some(source) = &problem.source else {
                if problem.read_only.is_some() {
                    any_failed = true;
                }
                continue;
            };
            any_readable = true;
            let mut widgets = Vec::new();
            source.root.descendants("wdgt", &mut widgets);
            for (index, widget) in widgets.into_iter().enumerate() {
                if widget.attrs.get("type").map(String::as_str) != Some("TI.Scratchpad") {
                    continue;
                }
                for row in widget.children.iter().filter(|child| child.name == "erow") {
                    let Some(result) = row.child("rslt") else {
                        continue;
                    };
                    let input = row
                        .text(&source.xml, "entr")?
                        .ok_or(Error::Format("Scratchpad-Eingabe fehlt"))?;
                    calculations.push(SavedScratchpadCalculation {
                        problem: problem.number,
                        widget: index + 1,
                        input: normalize_calc_text(&input),
                        display_result: result
                            .text(&source.xml, "disp")?
                            .map(|s| normalize_calc_text(&s)),
                        full_result: result
                            .text(&source.xml, "full")?
                            .map(|s| normalize_calc_text(&s)),
                        context: row
                            .child("ctxt")
                            .map(|node| node.attrs.clone())
                            .unwrap_or_default(),
                    });
                }
            }
        }
        if !any_readable && any_failed {
            return Err(Error::Unsupported("Problem-Schema"));
        }
        Ok(calculations)
    }

    pub fn has_library(&self) -> bool {
        self.problems.first().is_some_and(|problem| {
            problem
                .definitions
                .iter()
                .any(|definition| definition.routine.access != Access::Local)
        })
    }

    pub fn add_problem(&mut self) -> Result<usize> {
        if let Some(reason) = &self.read_only {
            return Err(Error::ReadOnly(reason.clone()));
        }
        if self.problems.len() >= MAX_PROBLEMS {
            return Err(Error::Limit);
        }
        let index = self.problems.len();
        self.problems.push(Problem::blank(index + 1));
        Ok(index)
    }

    pub fn has_selected_library(&self, include: impl Fn(usize, usize) -> bool) -> bool {
        self.problems.first().is_some_and(|problem| {
            problem.definitions.iter().enumerate().any(|(d_idx, def)| {
                if include(0, d_idx) {
                    def.routine.access != Access::Local
                } else if let Some(slot) = def.slot
                    && let Some(stored) = problem.source.as_ref().and_then(|s| s.stored.get(slot))
                {
                    stored.routine.access != Access::Local
                } else {
                    false
                }
            })
        })
    }

    pub fn encode(&self, document_name: &str) -> Result<Vec<u8>> {
        self.encode_selected(document_name, |_, _| true)
    }

    pub fn encode_selected<F>(&self, document_name: &str, include: F) -> Result<Vec<u8>>
    where
        F: Fn(usize, usize) -> bool,
    {
        if let Some(reason) = &self.read_only {
            return Err(Error::ReadOnly(reason.clone()));
        }
        let mut entries = BTreeMap::new();
        for (p_idx, problem) in self.problems.iter().enumerate() {
            if let Some(xml) = problem.updated_xml_selected(&|d_idx| include(p_idx, d_idx))? {
                entries.insert(problem.entry.clone(), xml);
            }
        }
        if self.has_selected_library(&include)
            && !valid_library_name(document_name)
            && !entries.is_empty()
        {
            return Err(Error::LibraryName(document_name.into()));
        }
        if let Some(xml) = self.metadata()? {
            entries.insert(self.doc_entry.clone(), xml);
        }
        self.archive.write(entries)
    }

    pub fn merge_uncompiled_from(
        &mut self,
        previous: &Document,
        compiled: &[Vec<bool>],
    ) -> Result<()> {
        for (p_idx, prev_prob) in previous.problems.iter().enumerate() {
            while self.problems.len() <= p_idx {
                self.add_problem()?;
            }
            let saved_defs = std::mem::take(&mut self.problems[p_idx].definitions);
            let mut by_key: std::collections::HashMap<String, Definition> = saved_defs
                .into_iter()
                .map(|def| (name_key(&def.routine.name), def))
                .collect();
            let mut merged = Vec::with_capacity(prev_prob.definitions.len());
            for (d_idx, prev_def) in prev_prob.definitions.iter().enumerate() {
                let is_compiled = compiled
                    .get(p_idx)
                    .and_then(|row| row.get(d_idx))
                    .copied()
                    .unwrap_or(false);
                if is_compiled {
                    if let Some(saved) = by_key.remove(&name_key(&prev_def.routine.name)) {
                        merged.push(saved);
                    } else {
                        merged.push(prev_def.clone());
                    }
                } else {
                    let stored_key = prev_prob
                        .stored_name(d_idx)
                        .map(name_key)
                        .unwrap_or_else(|| name_key(&prev_def.routine.name));
                    if let Some(mut saved) = by_key.remove(&stored_key) {
                        saved.routine = prev_def.routine.clone();
                        merged.push(saved);
                    } else {
                        merged.push(Definition {
                            routine: prev_def.routine.clone(),
                            read_only: prev_def.read_only,
                            slot: None,
                        });
                    }
                }
            }
            merged.extend(by_key.into_values());
            self.problems[p_idx].definitions = merged;
        }
        Ok(())
    }

    fn metadata(&self) -> Result<Option<Vec<u8>>> {
        if let Some(xml) = &self.doc_xml {
            if self
                .problems
                .iter()
                .all(|problem| problem.source.is_some() || problem.read_only.is_some())
            {
                return Ok(None);
            }
            let root = xml::parse(xml)?;
            let mut edits = Edits::new();
            if let Some(count) = root.child("nps") {
                edits.replace(count.inner.clone(), self.problems.len().to_string());
            } else {
                edits.insert(
                    root.inner.end,
                    format!("<nps>{}</nps>", self.problems.len()),
                );
            }
            return Ok(Some(edits.apply(xml)?));
        }
        let count = self.problems.len();
        Ok(Some(format!(
            "{DECLARATION}<doc ver=\"1.0\"><properties><product>28</product><platform>1</platform><swver>6.2.0.333 CAS </swver></properties><settings><assessmentMode>0</assessmentMode><lastview>1</lastview><readOnlyMode>0</readOnlyMode><lang>en</lang><dfmt>0</dfmt><tfmt>0</tfmt><curr>0</curr><expf>1</expf><ddig>7</ddig><angf>1</angf><exapp>1</exapp><cplxf>1</cplxf><unit>1</unit><casAndExactMode>1</casAndExactMode><vectf>1</vectf><base>1</base></settings><cardIntendedData><cardIntendedWidth>320</cardIntendedWidth><cardIntendedHeight>217</cardIntendedHeight><cardIntendedDensity>125.000000</cardIntendedDensity></cardIntendedData><rights></rights><nps>{count}</nps><imgsize>0</imgsize></doc>"
        ).into_bytes()))
    }
}

fn read_xml(archive: &Archive, index: usize, total: &mut usize) -> Result<String> {
    let xml = archive.payload(index)?;
    *total += xml.len();
    if *total > MAX_DOCUMENT_XML {
        return Err(Error::Limit);
    }
    String::from_utf8(xml).map_err(|_| Error::Unsupported("XML außerhalb von UTF-8"))
}

fn problem_number(entry: &str) -> Option<usize> {
    let lower = entry.to_ascii_lowercase();
    let number = lower
        .strip_prefix("problem")?
        .strip_suffix(".xml")?
        .parse()
        .ok()?;
    (number > 0).then_some(number)
}

#[cfg(test)]
mod checks;
