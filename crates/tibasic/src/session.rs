use std::collections::{HashMap, HashSet};

use crate::cas::CasSettings;
use crate::{Access, CompiledRoutine, Execution, Kind, Routine, Value, name_key};

#[derive(Debug, Clone)]
pub struct Session {
    pub globals: HashMap<String, Value>,
    pub user_routines: HashMap<String, CompiledRoutine>,
    pub ans: Option<Value>,
    pub settings: CasSettings,
    pub last_error: Option<(u32, String)>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self {
            globals: HashMap::new(),
            user_routines: HashMap::new(),
            ans: None,
            settings: CasSettings::default(),
            last_error: None,
        }
    }

    pub fn with_settings(settings: CasSettings) -> Self {
        Self {
            settings,
            ..Self::new()
        }
    }

    pub fn reset(&mut self) {
        self.globals.clear();
        self.user_routines.clear();
        self.ans = None;
        self.last_error = None;
    }

    /// Returns deterministically sorted `(name, formatted_value)` pairs.
    pub fn variables(&self) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = self
            .globals
            .iter()
            .filter(|(_, v)| **v != Value::Empty)
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        items
    }

    /// Returns deterministically sorted `(name, signature)` pairs for inline-defined routines.
    pub fn routine_signatures(&self) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = self
            .user_routines
            .values()
            .map(|r| (r.routine.name.clone(), r.routine.signature()))
            .collect();
        items.sort_by_key(|a| a.0.to_lowercase());
        items
    }

    /// Returns deterministically sorted inline-defined routines.
    pub fn routines(&self) -> Vec<&Routine> {
        let mut items: Vec<&Routine> = self.user_routines.values().map(|r| &r.routine).collect();
        items.sort_by_key(|r| r.name.to_lowercase());
        items
    }

    pub fn delete_variable(&mut self, name: &str) -> bool {
        self.globals.remove(&name_key(name)).is_some()
    }

    pub fn delete_routine(&mut self, name: &str) -> bool {
        self.user_routines.remove(&name_key(name)).is_some()
    }

    pub fn delete_single_letter_variables(&mut self) -> usize {
        let keys: Vec<String> = self
            .globals
            .keys()
            .filter(|k| k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase())
            .cloned()
            .collect();
        let count = keys.len();
        for key in keys {
            self.globals.remove(&key);
        }
        count
    }

    pub fn has_single_letter_variables(&self) -> bool {
        self.globals.iter().any(|(k, v)| {
            *v != Value::Empty && k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase()
        })
    }

    pub fn clear_register(&mut self) {
        self.reset();
    }

    /// Formats session variables for lossless persistence.
    pub fn variable_storage_entries(&self) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = self
            .globals
            .iter()
            .filter(|(_, v)| **v != Value::Empty)
            .map(|(k, v)| (k.clone(), format_storage_value(v)))
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        items
    }

    pub fn ans_storage(&self) -> Option<String> {
        self.ans
            .as_ref()
            .filter(|v| **v != Value::Empty)
            .map(format_storage_value)
    }
}

fn format_storage_value(value: &Value) -> String {
    match value {
        Value::Float(f) if f.is_finite() => {
            let mut s = f.to_string();
            if !s.contains(['.', 'e', 'E']) {
                s.push_str(".0");
            }
            s
        }
        other => other.to_string(),
    }
}

pub fn format_routine_preview(routine: &Routine) -> String {
    let trimmed = routine.body.trim();
    if routine.kind == Kind::Function
        && !trimmed.contains('\n')
        && let Some(expr) = trimmed
            .strip_prefix("Return ")
            .or_else(|| trimmed.strip_prefix("return "))
    {
        return format!("{} := {}", routine.signature(), expr.trim());
    }
    let kind_label = match routine.kind {
        Kind::Function => "Func",
        Kind::Program => "Prgm",
    };
    format!("{} := {kind_label} …", routine.signature())
}

#[derive(Debug, Clone)]
pub struct LibrarySet {
    pub active_library: Option<String>,
    pub active_routines: Vec<CompiledRoutine>,
    pub libraries: HashMap<String, Vec<CompiledRoutine>>,
    pub draft_libraries: HashSet<String>,
    pub active_vars: HashMap<String, Value>,
    pub library_vars: HashMap<String, HashMap<String, (Access, Value)>>,
}

impl Default for LibrarySet {
    fn default() -> Self {
        Self::empty()
    }
}

impl LibrarySet {
    pub fn empty() -> Self {
        Self {
            active_library: None,
            active_routines: Vec::new(),
            libraries: HashMap::new(),
            draft_libraries: HashSet::new(),
            active_vars: HashMap::new(),
            library_vars: HashMap::new(),
        }
    }

    pub fn single(library: Option<&str>, routines: Vec<CompiledRoutine>) -> Self {
        let mut libraries = HashMap::new();
        if let Some(lib) = library {
            libraries.insert(name_key(lib), routines.clone());
        }
        Self {
            active_library: library.map(str::to_owned),
            active_routines: routines,
            libraries,
            draft_libraries: HashSet::new(),
            active_vars: HashMap::new(),
            library_vars: HashMap::new(),
        }
    }

    pub fn with_libraries(
        active_library: Option<&str>,
        active_routines: Vec<CompiledRoutine>,
        libraries: HashMap<String, Vec<CompiledRoutine>>,
        draft_libraries: HashSet<String>,
    ) -> Self {
        Self {
            active_library: active_library.map(str::to_owned),
            active_routines,
            libraries,
            draft_libraries,
            active_vars: HashMap::new(),
            library_vars: HashMap::new(),
        }
    }

    pub fn with_vars(
        mut self,
        active_vars: HashMap<String, Value>,
        library_vars: HashMap<String, HashMap<String, (Access, Value)>>,
    ) -> Self {
        self.active_vars = active_vars;
        self.library_vars = library_vars;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptRequest {
    pub prompt: String,
    pub variable: String,
    pub is_string: bool,
    pub line: usize,
}

#[derive(Debug)]
pub enum RunOutcome {
    Completed(Execution),
    NeedsInput {
        prompt: PromptRequest,
        partial: Execution,
    },
}
