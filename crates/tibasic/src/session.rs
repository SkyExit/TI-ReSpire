use std::collections::{HashMap, HashSet};

use crate::cas::CasSettings;
use crate::{Access, CompiledRoutine, Execution, Value, name_key};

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
