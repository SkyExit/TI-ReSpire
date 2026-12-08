use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use ti_basic::{
    Access, CompiledRoutine, Kind, LibrarySet, Routine, Value, compile, evaluate, name_key,
};
use ti_tns::{Document, Problem, StoredSymbolKind};

use crate::{is_tns, read};

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCAN_FILES: usize = 512;

#[derive(Debug, Clone)]
pub struct CachedLibrary {
    pub name: String,
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub size: u64,
    pub routines: Vec<CompiledRoutine>,
    pub vars: HashMap<String, (Access, Value)>,
    pub raw_routines: Vec<(usize, Routine)>,
}

pub struct OpenDocumentOverlay<'a> {
    pub name: &'a str,
    pub path: Option<&'a Path>,
    pub origin: &'a str,
    pub is_draft: bool,
    pub problem_index: usize,
    pub document: &'a Document,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallableProgramInfo {
    pub document: String,
    pub library: String,
    pub origin: String,
    pub path: Option<String>,
    pub problem: usize,
    pub name: String,
    pub signature: String,
    pub kind: String,
    pub access: String,
    pub call: String,
}

impl CallableProgramInfo {
    pub fn matches_document(&self, filter: &str) -> bool {
        let trimmed = filter.trim();
        if trimmed.is_empty() {
            return true;
        }
        let stem = if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".tns")
        {
            &trimmed[..trimmed.len() - 4]
        } else {
            trimmed
        };
        if self.library.eq_ignore_ascii_case(stem) || self.document.eq_ignore_ascii_case(trimmed) {
            return true;
        }
        if let Some(path) = self.path.as_deref() {
            if path.eq_ignore_ascii_case(trimmed) {
                return true;
            }
            let p_info = Path::new(path);
            let p_filter = Path::new(trimmed);
            if p_info == p_filter {
                return true;
            }
            if let (Ok(ca), Ok(cb)) = (p_info.canonicalize(), p_filter.canonicalize())
                && ca == cb
            {
                return true;
            }
        }
        false
    }
}

#[derive(Default)]
pub struct LibraryCatalog {
    entries: HashMap<PathBuf, CachedLibrary>,
}

impl LibraryCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn scan_root(&mut self, root: &Path) -> Vec<&CachedLibrary> {
        let mut discovered = Vec::new();
        let mut stack = vec![(root.to_path_buf(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > MAX_SCAN_DEPTH || discovered.len() >= MAX_SCAN_FILES {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut items: Vec<_> = entries.filter_map(Result::ok).collect();
            items.sort_by_key(|e| e.file_name());
            for entry in items {
                if discovered.len() >= MAX_SCAN_FILES {
                    break;
                }
                let Ok(ty) = entry.file_type() else {
                    continue;
                };
                if ty.is_symlink() {
                    continue;
                }
                let path = entry.path();
                if ty.is_dir() {
                    stack.push((path, depth + 1));
                } else if ty.is_file() && is_tns(&path) {
                    let Ok(meta) = entry.metadata() else {
                        continue;
                    };
                    let modified = meta.modified().ok();
                    let size = meta.len();
                    discovered.push((path, modified, size));
                }
            }
        }

        let live_paths: HashSet<PathBuf> = discovered.iter().map(|(p, _, _)| p.clone()).collect();
        self.entries.retain(|path, _| live_paths.contains(path));

        for (path, modified, size) in discovered {
            let needs_reload = self
                .entries
                .get(&path)
                .is_none_or(|c| c.modified != modified || c.size != size);
            if needs_reload
                && let Some(compiled) = load_and_compile(&path, modified, size)
            {
                self.entries.insert(path, compiled);
            }
        }

        let mut list: Vec<&CachedLibrary> = self.entries.values().collect();
        list.sort_by(|a, b| a.path.cmp(&b.path));
        list
    }

    pub fn build_library_set(
        &mut self,
        root: Option<&Path>,
        active_library: Option<&str>,
        active_problem: usize,
        overlays: &[OpenDocumentOverlay<'_>],
    ) -> LibrarySet {
        let mut libraries: HashMap<String, Vec<CompiledRoutine>> = HashMap::new();
        let mut library_vars: HashMap<String, HashMap<String, (Access, Value)>> = HashMap::new();
        let mut draft_libraries: HashSet<String> = HashSet::new();

        if let Some(root) = root {
            for entry in self.scan_root(root) {
                let key = name_key(&entry.name);
                libraries.insert(key.clone(), entry.routines.clone());
                library_vars.insert(key, entry.vars.clone());
            }
        }

        let mut active_routines = Vec::new();
        let mut active_vars = HashMap::new();
        for overlay in overlays {
            let lib_key = name_key(overlay.name);
            let (prob1_compiled, prob1_vars) = overlay
                .document
                .problems
                .first()
                .map(compile_problem_with_symbols)
                .unwrap_or_default();
            libraries.insert(lib_key.clone(), prob1_compiled.clone());
            library_vars.insert(lib_key.clone(), prob1_vars.clone());
            if overlay.is_draft {
                draft_libraries.insert(lib_key.clone());
            }
            if active_library.is_some_and(|act| name_key(act) == lib_key) {
                let (routines, vars) = overlay
                    .document
                    .problems
                    .get(active_problem)
                    .or_else(|| overlay.document.problems.first())
                    .map(compile_problem_with_symbols)
                    .unwrap_or((prob1_compiled, prob1_vars));
                active_routines = routines;
                active_vars = vars.into_iter().map(|(k, (_, v))| (k, v)).collect();
            }
        }

        if active_routines.is_empty()
            && let Some(act) = active_library
            && let Some(found) = libraries.get(&name_key(act))
        {
            active_routines = found.clone();
            if active_vars.is_empty()
                && let Some(found_vars) = library_vars.get(&name_key(act))
            {
                active_vars = found_vars
                    .iter()
                    .map(|(k, (_, v))| (k.clone(), v.clone()))
                    .collect();
            }
        }

        LibrarySet::with_libraries(active_library, active_routines, libraries, draft_libraries)
            .with_vars(active_vars, library_vars)
    }

    pub fn list_callable(
        &mut self,
        root: Option<&Path>,
        active_library: Option<&str>,
        overlays: &[OpenDocumentOverlay<'_>],
    ) -> Vec<CallableProgramInfo> {
        if let Some(root) = root {
            self.scan_root(root);
        }
        self.list_callable_cached(active_library, overlays)
    }

    pub fn list_callable_cached(
        &self,
        active_library: Option<&str>,
        overlays: &[OpenDocumentOverlay<'_>],
    ) -> Vec<CallableProgramInfo> {
        let mut out = Vec::new();
        let mut open_paths: HashSet<PathBuf> = HashSet::new();
        let mut open_names: HashSet<String> = HashSet::new();

        for overlay in overlays {
            open_names.insert(name_key(overlay.name));
            if let Some(p) = overlay.path {
                open_paths.insert(p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
            }
            let is_active =
                active_library.is_some_and(|act| name_key(act) == name_key(overlay.name));
            for (p_idx, prob) in overlay.document.problems.iter().enumerate() {
                for def in &prob.definitions {
                    let r = &def.routine;
                    if !overlay.is_draft && p_idx > 0 && !is_active {
                        continue;
                    }
                    if !overlay.is_draft && !is_active && r.access != Access::Public {
                        continue;
                    }
                    out.push(CallableProgramInfo {
                        document: format!("{}.tns", overlay.name),
                        library: overlay.name.to_owned(),
                        origin: overlay.origin.to_owned(),
                        path: overlay.path.map(|p| p.display().to_string()),
                        problem: p_idx + 1,
                        name: r.name.clone(),
                        signature: r.signature(),
                        kind: kind_str(r.kind).to_owned(),
                        access: access_str(r.access).to_owned(),
                        call: format_call(
                            overlay.name,
                            r,
                            is_active && p_idx == overlay.problem_index,
                        ),
                    });
                }
                for sym in &prob.symbols {
                    if let StoredSymbolKind::ExpressionFunction(params) = &sym.kind {
                        if !overlay.is_draft && p_idx > 0 && !is_active {
                            continue;
                        }
                        if !overlay.is_draft && !is_active && sym.access != Access::Public {
                            continue;
                        }
                        let r = Routine {
                            name: sym.name.clone(),
                            params: params.clone(),
                            kind: Kind::Function,
                            access: sym.access,
                            body: format!("Return {}", sym.value),
                        };
                        out.push(CallableProgramInfo {
                            document: format!("{}.tns", overlay.name),
                            library: overlay.name.to_owned(),
                            origin: overlay.origin.to_owned(),
                            path: overlay.path.map(|p| p.display().to_string()),
                            problem: p_idx + 1,
                            name: r.name.clone(),
                            signature: r.signature(),
                            kind: kind_str(r.kind).to_owned(),
                            access: access_str(r.access).to_owned(),
                            call: format_call(
                                overlay.name,
                                &r,
                                is_active && p_idx == overlay.problem_index,
                            ),
                        });
                    }
                }
            }
        }

        for entry in self.entries.values() {
            let canon = entry
                .path
                .canonicalize()
                .unwrap_or_else(|_| entry.path.clone());
            if open_paths.contains(&canon) || open_names.contains(&name_key(&entry.name)) {
                continue;
            }
            let is_active =
                active_library.is_some_and(|act| name_key(act) == name_key(&entry.name));
            for (p_num, r) in &entry.raw_routines {
                if *p_num > 1 && !is_active {
                    continue;
                }
                if !is_active && r.access != Access::Public {
                    continue;
                }
                out.push(CallableProgramInfo {
                    document: format!("{}.tns", entry.name),
                    library: entry.name.clone(),
                    origin: "library".to_owned(),
                    path: Some(entry.path.display().to_string()),
                    problem: *p_num,
                    name: r.name.clone(),
                    signature: r.signature(),
                    kind: kind_str(r.kind).to_owned(),
                    access: access_str(r.access).to_owned(),
                    call: format_call(&entry.name, r, is_active && *p_num == 1),
                });
            }
        }

        out.sort_by(|a, b| {
            (a.origin != "draft")
                .cmp(&(b.origin != "draft"))
                .then_with(|| a.document.to_lowercase().cmp(&b.document.to_lowercase()))
                .then_with(|| a.problem.cmp(&b.problem))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        out
    }
}

fn format_call(library: &str, routine: &ti_basic::Routine, unqualified_ok: bool) -> String {
    let args = routine.params.join(", ");
    if unqualified_ok {
        format!("{}({args})", routine.name)
    } else {
        format!("{library}\\{}({args})", routine.name)
    }
}

fn kind_str(kind: Kind) -> &'static str {
    match kind {
        Kind::Function => "function",
        Kind::Program => "program",
    }
}

fn access_str(access: Access) -> &'static str {
    match access {
        Access::Local => "local",
        Access::Private => "private",
        Access::Public => "public",
    }
}

fn compile_problem_with_symbols(
    problem: &Problem,
) -> (Vec<CompiledRoutine>, HashMap<String, (Access, Value)>) {
    let mut routines: Vec<CompiledRoutine> = problem
        .definitions
        .iter()
        .filter_map(|d| compile(&d.routine).ok())
        .collect();
    let mut vars = HashMap::new();
    for sym in &problem.symbols {
        match &sym.kind {
            StoredSymbolKind::ExpressionFunction(params) => {
                let routine = Routine {
                    name: sym.name.clone(),
                    params: params.clone(),
                    kind: Kind::Function,
                    access: sym.access,
                    body: format!("Return {}", sym.value),
                };
                if let Ok(compiled) = compile(&routine) {
                    routines.push(compiled);
                }
            }
            StoredSymbolKind::Value => {
                if let Ok(val) = evaluate(&sym.value)
                    && val != Value::Empty
                {
                    vars.insert(name_key(&sym.name), (sym.access, val));
                }
            }
        }
    }
    (routines, vars)
}

fn load_and_compile(
    path: &Path,
    modified: Option<SystemTime>,
    size: u64,
) -> Option<CachedLibrary> {
    let name = path.file_stem()?.to_str()?.to_owned();
    let bytes = read(path).ok()?;
    let doc = Document::open(bytes).ok()?;
    let (routines, vars) = doc
        .problems
        .first()
        .map(compile_problem_with_symbols)
        .unwrap_or_default();
    let mut raw_routines = Vec::new();
    for (idx, prob) in doc.problems.iter().enumerate() {
        for def in &prob.definitions {
            raw_routines.push((idx + 1, def.routine.clone()));
        }
        for sym in &prob.symbols {
            if let StoredSymbolKind::ExpressionFunction(params) = &sym.kind {
                raw_routines.push((
                    idx + 1,
                    Routine {
                        name: sym.name.clone(),
                        params: params.clone(),
                        kind: Kind::Function,
                        access: sym.access,
                        body: format!("Return {}", sym.value),
                    },
                ));
            }
        }
    }
    Some(CachedLibrary {
        name,
        path: path.to_path_buf(),
        modified,
        size,
        routines,
        vars,
        raw_routines,
    })
}
