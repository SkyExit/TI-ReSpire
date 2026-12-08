use std::cell::OnceCell;
use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::text_editor::{self, Action, Cursor, Edit, Position};

use ti_basic::{Access, Diagnostic, Kind, Routine, compile};
use ti_library::{Draft, DraftOrigin, Recovery};
use ti_tns::Document;

use crate::math;

pub const LINES_PER_PAGE: usize = 70;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Inline,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileState {
    Compiled,
    Uncompiled,
    Error,
}

#[derive(Debug, Clone)]
pub struct CompileAllReport {
    pub total: usize,
    pub compiled: usize,
    pub error_count: usize,
    pub first_error: Option<(usize, usize, String, Diagnostic)>,
}

#[derive(Clone)]
enum UndoEntry {
    Body(String),
    Document {
        document: Document,
        compile_states: Vec<Vec<CompileState>>,
        problem: usize,
        definition: usize,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum Template {
    Fraction,
    Power,
    Root,
    Matrix,
}

impl Template {
    pub fn render(self, selection: Option<&str>) -> String {
        let term = selection.unwrap_or("□");
        match self {
            Self::Fraction => format!("({term})/(□)"),
            Self::Power => format!("({term})^(□)"),
            Self::Root => format!("sqrt({term})"),
            Self::Matrix => format!("[[{term},□][□,□]]"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub line: usize,
    pub index: usize,
    pub range: Range<usize>,
    pub wrap: bool,
    pub operand: bool,
}

impl Field {
    pub fn id(&self) -> String {
        format!("code-{}-{}", self.line, self.index)
    }
}

pub struct Editor {
    pub document: Document,
    pub name: String,
    pub origin: DraftOrigin,
    pub id: String,
    pub base: Arc<[u8]>,
    pub problem: usize,
    pub definition: usize,
    pub expanded_problems: HashSet<usize>,
    pub mode: Mode,
    pub source: text_editor::Content,
    pub params: String,
    pub selected_line: usize,
    pub field: Option<Field>,
    pub selected_fraction: Option<Range<usize>>,
    pub diagnostic: Option<Diagnostic>,
    pub checked: bool,
    pub compile_states: Vec<Vec<CompileState>>,
    pub revision: u64,
    pub dirty: bool,
    lines: Vec<SourceLine>,
    lines_dirty: bool,
    undo: VecDeque<UndoEntry>,
    redo: VecDeque<UndoEntry>,
    last_undo_at: Option<Instant>,
    last_undo_typing: bool,
}

struct SourceLine {
    range: Range<usize>,
    formula: OnceCell<Vec<math::Part>>,
}

impl Editor {
    pub fn open(name: String, document: Document, origin: DraftOrigin) -> Self {
        let base = document.original_shared();
        let expanded_problems = (0..document.problems.len()).collect();
        let initial_state = if matches!(origin, DraftOrigin::New) {
            CompileState::Uncompiled
        } else {
            CompileState::Compiled
        };
        let compile_states = document
            .problems
            .iter()
            .map(|p| vec![initial_state; p.definitions.len()])
            .collect();
        let mut editor = Self {
            document,
            name,
            origin,
            id: Draft::id(),
            base,
            problem: 0,
            definition: 0,
            expanded_problems,
            mode: Mode::Source,
            source: text_editor::Content::new(),
            params: String::new(),
            selected_line: 0,
            field: None,
            selected_fraction: None,
            diagnostic: None,
            checked: false,
            compile_states,
            revision: 0,
            dirty: false,
            lines: Vec::new(),
            lines_dirty: false,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            last_undo_at: None,
            last_undo_typing: false,
        };
        editor.reset_selection();
        editor
    }

    pub fn recover(recovery: Recovery) -> anyhow::Result<Self> {
        let draft = recovery.draft;
        let document = if recovery.base.is_empty() {
            Document::new()
        } else {
            Document::read(recovery.base)?
        };
        let base_routines: Vec<Vec<Routine>> = document
            .problems
            .iter()
            .map(|p| p.definitions.iter().map(|d| d.routine.clone()).collect())
            .collect();
        let mut editor = Self::open(draft.name, document, draft.origin);
        for (index, definitions) in draft.problems.into_iter().enumerate() {
            if index >= editor.document.problems.len() {
                editor.document.add_problem()?;
                editor.expanded_problems.insert(index);
            }
            let problem = &mut editor.document.problems[index];
            if draft.dirty {
                let mut base_defs = std::mem::take(&mut problem.definitions);
                for routine in definitions {
                    if let Some(pos) = base_defs.iter().position(|d| {
                        ti_basic::name_key(&d.routine.name) == ti_basic::name_key(&routine.name)
                    }) {
                        let mut def = base_defs.remove(pos);
                        if !def.read_only {
                            def.routine = routine;
                        }
                        problem.definitions.push(def);
                    } else {
                        problem.add_definition(routine)?;
                    }
                }
            } else {
                for (slot, routine) in definitions.into_iter().enumerate() {
                    if let Some(definition) = problem.definitions.get_mut(slot) {
                        if !definition.read_only {
                            definition.routine = routine;
                        }
                    } else {
                        problem.add_definition(routine)?;
                    }
                }
            }
        }
        editor.id = draft.id;
        editor.dirty = draft.dirty;
        editor.mode = if draft.source_mode {
            Mode::Source
        } else {
            Mode::Inline
        };
        editor.sync_compile_states();
        for p_idx in 0..editor.document.problems.len() {
            let d_len = editor.document.problems[p_idx].definitions.len();
            for d_idx in 0..d_len {
                let state = if let Some(saved) =
                    draft.compiled.get(p_idx).and_then(|row| row.get(d_idx))
                {
                    if *saved {
                        CompileState::Compiled
                    } else {
                        CompileState::Uncompiled
                    }
                } else if !draft.dirty
                    || base_routines
                        .get(p_idx)
                        .and_then(|row| row.get(d_idx))
                        .is_some_and(|base| {
                            *base == editor.document.problems[p_idx].definitions[d_idx].routine
                        })
                {
                    CompileState::Compiled
                } else {
                    CompileState::Uncompiled
                };
                editor.set_compile_state(p_idx, d_idx, state);
            }
        }
        let problem_count = editor.document.problems.len();
        editor.problem = draft.problem.min(problem_count.saturating_sub(1));
        let def_count = editor
            .document
            .problems
            .get(editor.problem)
            .map_or(0, |p| p.definitions.len());
        editor.definition = draft.definition.min(def_count.saturating_sub(1));
        editor.expanded_problems.insert(editor.problem);
        editor.reset_selection();
        Ok(editor)
    }

    pub fn draft(&self) -> Draft {
        Draft {
            id: self.id.clone(),
            name: self.name.clone(),
            origin: self.origin.clone(),
            problems: self
                .document
                .problems
                .iter()
                .map(|problem| {
                    problem
                        .definitions
                        .iter()
                        .map(|definition| definition.routine.clone())
                        .collect()
                })
                .collect(),
            compiled: self.compiled_mask(),
            has_base: !self.base.is_empty(),
            dirty: self.dirty,
            problem: self.problem,
            definition: self.definition,
            source_mode: self.mode == Mode::Source,
        }
    }

    pub fn routine(&self) -> Option<&Routine> {
        self.document
            .problems
            .get(self.problem)?
            .definitions
            .get(self.definition)
            .map(|d| &d.routine)
    }

    pub fn writable(&self) -> bool {
        self.document.read_only().is_none()
            && self.document.problems.get(self.problem).is_some_and(|p| {
                p.read_only.is_none()
                    && p.definitions
                        .get(self.definition)
                        .is_some_and(|d| !d.read_only)
            })
    }

    pub fn origin_label(&self) -> String {
        match &self.origin {
            DraftOrigin::New => "Neues Dokument".into(),
            DraftOrigin::Local(path) => display_path(path),
            DraftOrigin::Device { path, .. } => {
                format!("Taschenrechner: {path} (lokale Arbeitskopie)")
            }
        }
    }

    pub fn toggle_problem(&mut self, problem: usize) {
        if !self.expanded_problems.remove(&problem) {
            self.expanded_problems.insert(problem);
        }
    }

    pub fn select(&mut self, problem: usize, definition: usize) {
        self.problem = problem;
        self.definition = definition;
        self.expanded_problems.insert(problem);
        self.reset_selection();
    }

    pub fn select_preserving_undo(&mut self, problem: usize, definition: usize) {
        let p = problem.min(self.document.problems.len().saturating_sub(1));
        let d_len = self
            .document
            .problems
            .get(p)
            .map_or(0, |prob| prob.definitions.len());
        let d = definition.min(d_len.saturating_sub(1));
        self.problem = p;
        self.definition = d;
        self.expanded_problems.insert(p);
        self.refresh_body_view();
        self.params = self
            .routine()
            .map_or_else(String::new, |routine| routine.params.join(", "));
        self.selected_line = 0;
        self.field = None;
        self.diagnostic = None;
        self.checked = false;
    }

    pub fn push_document_undo(&mut self) {
        push_history(
            &mut self.undo,
            UndoEntry::Document {
                document: self.document.clone(),
                compile_states: self.compile_states.clone(),
                problem: self.problem,
                definition: self.definition,
            },
        );
        self.redo.clear();
        self.last_undo_at = None;
        self.last_undo_typing = false;
    }

    pub fn mark_document_changed(&mut self) {
        self.dirty = true;
        self.revision += 1;
        self.diagnostic = None;
        self.checked = false;
    }

    fn reset_selection(&mut self) {
        self.refresh_body_view();
        self.params = self
            .routine()
            .map_or_else(String::new, |routine| routine.params.join(", "));
        self.selected_line = 0;
        self.field = None;
        self.diagnostic = None;
        self.checked = false;
        self.undo.clear();
        self.redo.clear();
        self.last_undo_at = None;
        self.last_undo_typing = false;
    }

    fn refresh_body_view(&mut self) {
        self.selected_fraction = None;
        self.reindex_lines();
        self.lines_dirty = false;
        self.source = if self.mode == Mode::Source {
            text_editor::Content::with_text(self.routine().map_or("", |routine| &routine.body))
        } else {
            text_editor::Content::new()
        };
    }

    pub fn ensure_lines_indexed(&mut self) {
        if self.lines_dirty {
            self.reindex_lines();
            self.lines_dirty = false;
        }
    }

    fn reindex_lines(&mut self) {
        let body = self
            .document
            .problems
            .get(self.problem)
            .and_then(|problem| problem.definitions.get(self.definition))
            .map_or("", |definition| definition.routine.body.as_str());
        let mut start = 0;
        self.lines.clear();
        self.lines.extend(body.split('\n').map(|line| {
            let range = start..start + line.len();
            start = range.end + 1;
            SourceLine {
                range,
                formula: OnceCell::new(),
            }
        }));
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        Some(self.lines.get(line)?.range.clone())
    }

    pub fn formula(&self, index: usize, source: &str) -> &[math::Part] {
        self.lines[index]
            .formula
            .get_or_init(|| math::layout(source))
    }

    fn selected_mut(&mut self) -> Option<&mut Routine> {
        if !self.writable() {
            return None;
        }
        Some(&mut self.document.problems[self.problem].definitions[self.definition].routine)
    }

    pub fn sync_compile_states(&mut self) {
        self.compile_states.resize_with(self.document.problems.len(), Vec::new);
        for (p_idx, prob) in self.document.problems.iter().enumerate() {
            let row = &mut self.compile_states[p_idx];
            if row.len() < prob.definitions.len() {
                row.resize(prob.definitions.len(), CompileState::Uncompiled);
            } else if row.len() > prob.definitions.len() {
                row.truncate(prob.definitions.len());
            }
        }
    }

    pub fn compile_state(&self, problem: usize, definition: usize) -> CompileState {
        self.compile_states
            .get(problem)
            .and_then(|row| row.get(definition))
            .copied()
            .unwrap_or(CompileState::Uncompiled)
    }

    pub fn current_compile_state(&self) -> CompileState {
        self.compile_state(self.problem, self.definition)
    }

    pub fn set_compile_state(&mut self, problem: usize, definition: usize, state: CompileState) {
        self.sync_compile_states();
        if let Some(row) = self.compile_states.get_mut(problem)
            && let Some(slot) = row.get_mut(definition)
        {
            *slot = state;
        }
    }

    pub fn compiled_mask(&self) -> Vec<Vec<bool>> {
        self.document
            .problems
            .iter()
            .enumerate()
            .map(|(p_idx, prob)| {
                (0..prob.definitions.len())
                    .map(|d_idx| self.compile_state(p_idx, d_idx) == CompileState::Compiled)
                    .collect()
            })
            .collect()
    }

    pub fn all_compiled(&self) -> bool {
        self.document.problems.iter().enumerate().all(|(p_idx, prob)| {
            (0..prob.definitions.len())
                .all(|d_idx| self.compile_state(p_idx, d_idx) == CompileState::Compiled)
        })
    }

    pub fn uncompiled_count(&self) -> usize {
        self.document
            .problems
            .iter()
            .enumerate()
            .flat_map(|(p_idx, prob)| {
                (0..prob.definitions.len())
                    .filter(move |&d_idx| self.compile_state(p_idx, d_idx) != CompileState::Compiled)
            })
            .count()
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.revision += 1;
        self.diagnostic = None;
        self.checked = false;
        self.set_compile_state(self.problem, self.definition, CompileState::Uncompiled);
    }

    pub fn name(&mut self, name: String) {
        if let Some(routine) = self.selected_mut() {
            routine.name = name;
            self.changed();
        }
    }

    pub fn parameters(&mut self, params: String) {
        if let Some(routine) = self.selected_mut() {
            routine.params = if params.trim().is_empty() {
                Vec::new()
            } else {
                params
                    .split(',')
                    .map(str::trim)
                    .map(str::to_owned)
                    .collect()
            };
            self.params = params;
            self.changed();
        }
    }

    pub fn access(&mut self, access: Access) {
        if self.problem != 0 && access != Access::Local {
            return;
        }
        if let Some(routine) = self.selected_mut() {
            routine.access = access;
            self.changed();
        }
    }

    pub fn kind(&mut self, kind: Kind) {
        if let Some(routine) = self.selected_mut() {
            routine.kind = kind;
            self.changed();
        }
    }

    pub fn add_problem(&mut self) -> Result<(), ti_tns::Error> {
        let problem = self.document.add_problem()?;
        self.expanded_problems.insert(problem);
        self.select(problem, 0);
        self.sync_compile_states();
        self.dirty = true;
        self.revision += 1;
        self.diagnostic = None;
        self.checked = false;
        Ok(())
    }

    pub fn add_routine(&mut self) -> Result<(), ti_tns::Error> {
        if let Some(reason) = self.document.read_only() {
            return Err(ti_tns::Error::ReadOnly(reason.into()));
        }
        let problem = self.problem;
        let target = &mut self.document.problems[problem];
        let mut number = target.definitions.len() + 1;
        let mut name = format!("funktion{number}");
        while target
            .definitions
            .iter()
            .any(|d| d.routine.name.eq_ignore_ascii_case(&name))
        {
            number += 1;
            name = format!("funktion{number}");
        }
        let mut routine = Routine::new(name);
        routine.kind = Kind::Program;
        routine.access = if problem == 0 {
            Access::Public
        } else {
            Access::Local
        };
        routine.body = "Disp \"\"".into();
        let definition = target.add_definition(routine)?;
        self.select(problem, definition);
        self.changed();
        Ok(())
    }

    pub fn set_body_live(&mut self, body: String) {
        self.replace_body(body, true, false);
    }

    fn replace_body(&mut self, body: String, update_source: bool, coalesce_typing: bool) {
        if !self.writable() {
            return;
        }
        if self.routine().is_some_and(|routine| routine.body == body) {
            return;
        }
        let now = Instant::now();
        let coalesce = coalesce_typing
            && self.last_undo_typing
            && self
                .last_undo_at
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(500))
            && !self.undo.is_empty();
        let Some(routine) = self.selected_mut() else {
            return;
        };
        let old = std::mem::replace(&mut routine.body, body);
        self.selected_fraction = None;
        if !coalesce {
            push_history(&mut self.undo, UndoEntry::Body(old));
        }
        self.last_undo_at = Some(now);
        self.last_undo_typing = coalesce_typing;
        self.redo.clear();
        if update_source {
            self.refresh_body_view();
        } else if self.mode == Mode::Source {
            self.lines_dirty = true;
        } else {
            self.reindex_lines();
            self.lines_dirty = false;
        }
        self.changed();
    }

    pub fn mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Mode::Source {
            self.refresh_body_view();
            self.goto(self.selected_line, 0);
        } else {
            self.selected_line = self.source.cursor().position.line;
            self.source = text_editor::Content::new();
            self.ensure_lines_indexed();
        }
        self.field = None;
        self.selected_fraction = None;
    }

    pub fn copy_text(&self) -> Option<String> {
        if self.mode == Mode::Source {
            self.source
                .selection()
                .filter(|s| !s.is_empty())
                .or_else(|| self.routine().map(|r| r.body.clone()))
        } else {
            if let Some(fraction) = &self.selected_fraction {
                let line = self.line_range(self.selected_line)?;
                return self
                    .routine()?
                    .body
                    .get(line.start + fraction.start..line.start + fraction.end)
                    .map(str::to_owned);
            }
            self.field
                .as_ref()
                .and_then(|field| {
                    self.routine()?
                        .body
                        .get(field.range.clone())
                        .map(str::to_owned)
                })
                .filter(|s| !math::is_hole(s))
                .or_else(|| self.routine().map(|r| r.body.clone()))
        }
    }

    pub fn paste_text(&mut self, text: &str) {
        if !self.writable() || text.is_empty() {
            return;
        }
        let clean = normalize_newlines(text);
        if self.mode == Mode::Source {
            self.edit_source(Action::Edit(Edit::Paste(Arc::new(clean))));
        } else if let Some(fraction) = self.selected_fraction.clone() {
            self.replace_fraction(fraction, &clean);
        } else if let Some(field) = self.field.clone() {
            self.edit_field(field, &clean);
        } else {
            self.ensure_lines_indexed();
            let Some(routine) = self.routine() else {
                return;
            };
            let Some(range) = self.line_range(self.selected_line) else {
                return;
            };
            if routine.body.len().saturating_add(clean.len()) > 256 * 1024 {
                return;
            }
            let added_lines = clean.bytes().filter(|&b| b == b'\n').count();
            let mut body = routine.body.clone();
            if range.is_empty() {
                body.replace_range(range, &clean);
            } else {
                body.insert_str(range.end, &clean);
            }
            self.selected_line = self.selected_line.saturating_add(added_lines);
            self.field = None;
            self.replace_body(body, false, false);
        }
    }

    pub fn edit_source(&mut self, action: Action) {
        if action.is_edit() && !self.writable() {
            return;
        }
        let action = match action {
            Action::Edit(Edit::Paste(text)) if text.contains('\r') => {
                Action::Edit(Edit::Paste(Arc::new(normalize_newlines(&text))))
            }
            other => other,
        };
        let edit = action.is_edit();
        let typing = matches!(
            action,
            Action::Edit(Edit::Insert(_))
                | Action::Edit(Edit::Backspace)
                | Action::Edit(Edit::Delete)
        );
        self.source.perform(action);
        self.selected_line = self.source.cursor().position.line;
        if edit {
            let code = self.source.text();
            if code.len() <= 256 * 1024 {
                self.replace_body(code, false, typing);
            } else {
                self.source =
                    text_editor::Content::with_text(self.routine().map_or("", |r| &r.body));
                self.diagnostic = Some(Diagnostic::at("", 0..0, "Quelltext ist zu groß"));
            }
        }
    }

    pub fn edit_field(&mut self, field: Field, value: &str) {
        self.ensure_lines_indexed();
        let value = normalize_newlines(value);
        let Some(routine) = self.routine() else {
            return;
        };
        if routine.body.len().saturating_add(value.len()) > 256 * 1024 {
            return;
        }
        if routine.body.get(field.range.clone()).is_none() {
            return;
        }
        if value.contains('\n') {
            let added_lines = value.bytes().filter(|&b| b == b'\n').count();
            let mut body = routine.body.clone();
            body.replace_range(field.range.clone(), &value);
            self.selected_line = field.line.saturating_add(added_lines);
            self.field = None;
            self.replace_body(body, false, false);
            return;
        }
        let field_value = if value.is_empty() && field.operand {
            math::HOLE.into()
        } else if field.wrap
            && !value.is_empty()
            && value
                .chars()
                .any(|c| !c.is_alphanumeric() && !matches!(c, '_' | '.'))
        {
            format!("({value})")
        } else {
            value
        };
        let mut body = routine.body.clone();
        body.replace_range(field.range.clone(), &field_value);
        self.selected_line = field.line;
        self.replace_body(body, false, true);
        if let Some(line) = self.line_range(field.line)
            && let Some(routine) = self.routine()
        {
            let column = field.range.start - line.start;
            let caret = if math::is_hole(&field_value) {
                column
            } else {
                column + field_value.len()
            };
            self.field = math::field_at(&routine.body[line.clone()], field.line, line.start, caret);
        }
    }

    pub fn select_fraction(&mut self, line: usize, range: Range<usize>) {
        if self.mode == Mode::Inline
            && self.writable()
            && let Some(source) = self
                .line_range(line)
                .and_then(|line| self.routine()?.body.get(line))
            && math::is_fraction(self.formula(line, source), &range)
        {
            self.selected_line = line;
            self.field = None;
            self.selected_fraction = Some(range);
        }
    }

    fn replace_fraction(&mut self, range: Range<usize>, value: &str) {
        if self.mode != Mode::Inline || !self.writable() {
            return;
        }
        let Some(line) = self.line_range(self.selected_line) else {
            return;
        };
        let Some(routine) = self.routine() else {
            return;
        };
        let source = &routine.body[line.clone()];
        if !math::is_fraction(self.formula(self.selected_line, source), &range) {
            return;
        }
        let value = if value.is_empty()
            && (!source[..range.start].trim().is_empty() || !source[range.end..].trim().is_empty())
        {
            math::HOLE
        } else {
            value
        };
        if routine.body.len() - range.len() + value.len() > 256 * 1024 {
            return;
        }
        let mut body = routine.body.clone();
        body.replace_range(line.start + range.start..line.start + range.end, value);
        self.field = None;
        self.replace_body(body, false, false);
    }

    pub fn delete_fraction(&mut self) {
        if let Some(range) = self.selected_fraction.take() {
            self.replace_fraction(range, "");
        }
    }

    pub fn add_line(&mut self, line: usize) {
        if self.mode == Mode::Source {
            self.edit_source(Action::Edit(Edit::Enter));
            return;
        }
        self.ensure_lines_indexed();
        let Some(routine) = self.routine() else {
            return;
        };
        let Some(range) = self.line_range(line) else {
            return;
        };
        let mut updated = routine.body.clone();
        updated.insert(range.end, '\n');
        self.replace_body(updated, false, false);
        self.selected_line = line + 1;
        self.field = None;
    }

    pub fn delete_line(&mut self) {
        if !self.writable() {
            return;
        }
        self.ensure_lines_indexed();
        let Some(routine) = self.routine() else {
            return;
        };
        let Some(range) = self.line_range(self.selected_line) else {
            return;
        };
        let removed = if routine.body.as_bytes().get(range.end) == Some(&b'\n') {
            range.start..range.end + 1
        } else {
            range.start.saturating_sub(1)..range.end
        };
        let mut body = routine.body.clone();
        body.replace_range(removed, "");
        self.replace_body(body, true, false);
        let last = self.line_count().saturating_sub(1);
        self.selected_line = self.selected_line.min(last);
        self.field = None;
    }

    pub fn template(&mut self, template: Template) -> Option<(usize, usize)> {
        if !self.writable() {
            return None;
        }
        if self.mode == Mode::Source {
            let selection = self.source.selection();
            self.edit_source(Action::Edit(Edit::Paste(Arc::new(
                template.render(selection.as_deref()),
            ))));
            None
        } else {
            self.ensure_lines_indexed();
            let routine = self.routine()?;
            let line = self.line_range(self.selected_line)?;
            let selected = self
                .selected_fraction
                .as_ref()
                .map(|range| line.start + range.start..line.start + range.end)
                .or_else(|| {
                    self.field
                        .as_ref()
                        .filter(|field| field.line == self.selected_line)
                        .map(|field| field.range.clone())
                });
            let fallback = ti_basic::expression_layout(&routine.body[line.clone()])
                .pop()
                .map(|expr| line.start + expr.span.start..line.start + expr.span.end);
            let range = selected
                .filter(|range| {
                    routine
                        .body
                        .get(range.clone())
                        .is_some_and(|s| math::is_hole(s) || is_template_operand(s))
                })
                .or(fallback)
                .unwrap_or(line.end..line.end);
            let selection = routine.body.get(range.clone()).filter(|source| {
                !math::is_hole(source)
                    && !source.contains(['\n', '\r'])
                    && is_template_operand(source)
            });
            let term = template.render(selection);
            let mut body = routine.body.clone();
            let hole = term
                .find('□')
                .map(|col| (self.selected_line, range.start - line.start + col));
            body.replace_range(range, &term);
            self.field = None;
            self.replace_body(body, false, false);
            hole
        }
    }

    pub fn undo(&mut self, redo: bool) {
        let entry = {
            let history = if redo { &mut self.redo } else { &mut self.undo };
            history.pop_back()
        };
        let Some(entry) = entry else {
            return;
        };
        match entry {
            UndoEntry::Body(body) => {
                if !self.writable() {
                    let history = if redo { &mut self.redo } else { &mut self.undo };
                    history.push_back(UndoEntry::Body(body));
                    return;
                }
                let Some(routine) = self.selected_mut() else {
                    return;
                };
                let old = std::mem::replace(&mut routine.body, body);
                push_history(
                    if redo { &mut self.undo } else { &mut self.redo },
                    UndoEntry::Body(old),
                );
                self.last_undo_at = None;
                self.last_undo_typing = false;
                self.refresh_body_view();
                let last = self.line_count().saturating_sub(1);
                self.selected_line = self.selected_line.min(last);
                self.field = None;
                self.changed();
            }
            UndoEntry::Document {
                document,
                compile_states,
                problem,
                definition,
            } => {
                if self.document.read_only().is_some() {
                    let history = if redo { &mut self.redo } else { &mut self.undo };
                    history.push_back(UndoEntry::Document {
                        document,
                        compile_states,
                        problem,
                        definition,
                    });
                    return;
                }
                let current = UndoEntry::Document {
                    document: std::mem::replace(&mut self.document, document),
                    compile_states: std::mem::replace(&mut self.compile_states, compile_states),
                    problem: self.problem,
                    definition: self.definition,
                };
                push_history(
                    if redo { &mut self.undo } else { &mut self.redo },
                    current,
                );
                self.last_undo_at = None;
                self.last_undo_typing = false;
                self.sync_compile_states();
                self.select_preserving_undo(problem, definition);
                self.dirty = true;
                self.revision += 1;
            }
        }
    }

    pub fn compile_all(&mut self) -> CompileAllReport {
        self.sync_compile_states();
        let mut total = 0;
        let mut compiled = 0;
        let mut error_count = 0;
        let mut first_error = None;

        for p_idx in 0..self.document.problems.len() {
            let mut seen_names: HashSet<String> = self.document.problems[p_idx]
                .symbols
                .iter()
                .map(|sym| ti_basic::name_key(&sym.name))
                .collect();
            let def_len = self.document.problems[p_idx].definitions.len();
            for d_idx in 0..def_len {
                total += 1;
                let routine = self.document.problems[p_idx].definitions[d_idx]
                    .routine
                    .clone();
                let result = if !seen_names.insert(ti_basic::name_key(&routine.name)) {
                    Err(Diagnostic::at(
                        &routine.body,
                        0..0,
                        format!("Der Name {} ist bereits vergeben", routine.name),
                    ))
                } else if p_idx != 0 && routine.access != Access::Local {
                    Err(Diagnostic::at(
                        &routine.body,
                        0..0,
                        format!("{} muss für LibPub oder LibPriv ins erste Problem", routine.name),
                    ))
                } else {
                    compile(&routine).map(|_| ())
                };
                match result {
                    Ok(()) => {
                        self.set_compile_state(p_idx, d_idx, CompileState::Compiled);
                        compiled += 1;
                    }
                    Err(diag) => {
                        self.set_compile_state(p_idx, d_idx, CompileState::Error);
                        error_count += 1;
                        if first_error.is_none() {
                            first_error = Some((p_idx, d_idx, routine.name, diag));
                        }
                    }
                }
            }
        }

        if let Some((p_idx, d_idx, _, ref diag)) = first_error {
            if self.problem != p_idx || self.definition != d_idx {
                self.select_preserving_undo(p_idx, d_idx);
            }
            self.diagnostic = Some(diag.clone());
            self.checked = true;
        } else {
            self.diagnostic = None;
            self.checked = true;
        }

        CompileAllReport {
            total,
            compiled,
            error_count,
            first_error,
        }
    }

    pub fn check(&mut self) {
        let Some(routine) = self.routine().cloned() else {
            return;
        };
        self.diagnostic = compile(&routine).err();
        self.checked = true;
        if self.diagnostic.is_some() {
            self.set_compile_state(self.problem, self.definition, CompileState::Error);
        } else if self.current_compile_state() == CompileState::Error {
            self.set_compile_state(self.problem, self.definition, CompileState::Uncompiled);
        }
    }

    pub fn goto(&mut self, line: usize, byte_column: usize) {
        self.selected_line = line;
        self.field = None;
        self.selected_fraction = None;
        if self.mode == Mode::Source {
            self.source.move_to(Cursor {
                position: Position {
                    line,
                    column: byte_column,
                },
                selection: None,
            });
        }
    }

    pub fn apply_saved(
        &mut self,
        saved_doc: Document,
        path: &Path,
        compiled_mask: &[Vec<bool>],
    ) {
        let mut merged = saved_doc.clone();
        let _ = merged.merge_uncompiled_from(&self.document, compiled_mask);
        self.name = stem(path);
        self.origin = DraftOrigin::Local(path.to_owned());
        self.base = saved_doc.original_shared();
        self.document = merged;
        self.apply_compile_mask(compiled_mask);
        self.refresh_body_view();
        self.selected_line = self.selected_line.min(self.line_count().saturating_sub(1));
        self.field = None;
        if self.mode == Mode::Source {
            self.goto(self.selected_line, 0);
        }
        if self.current_compile_state() == CompileState::Compiled {
            self.diagnostic = None;
            self.checked = true;
        }
        self.dirty = !self.all_compiled();
    }

    pub fn apply_saved_device(
        &mut self,
        saved_doc: Document,
        path: String,
        serial: Option<String>,
        local_copy: Option<PathBuf>,
        compiled_mask: &[Vec<bool>],
    ) {
        let mut merged = saved_doc.clone();
        let _ = merged.merge_uncompiled_from(&self.document, compiled_mask);
        self.name = stem(Path::new(&path));
        self.origin = DraftOrigin::Device {
            path,
            serial,
            local_copy,
        };
        self.base = saved_doc.original_shared();
        self.document = merged;
        self.apply_compile_mask(compiled_mask);
        self.refresh_body_view();
        self.selected_line = self.selected_line.min(self.line_count().saturating_sub(1));
        self.field = None;
        if self.mode == Mode::Source {
            self.goto(self.selected_line, 0);
        }
        if self.current_compile_state() == CompileState::Compiled {
            self.diagnostic = None;
            self.checked = true;
        }
        self.dirty = !self.all_compiled();
    }

    fn apply_compile_mask(&mut self, compiled_mask: &[Vec<bool>]) {
        self.sync_compile_states();
        for (p_idx, row) in self.compile_states.iter_mut().enumerate() {
            for (d_idx, state) in row.iter_mut().enumerate() {
                if compiled_mask
                    .get(p_idx)
                    .and_then(|r| r.get(d_idx))
                    .copied()
                    .unwrap_or(false)
                {
                    *state = CompileState::Compiled;
                } else if *state != CompileState::Error {
                    *state = CompileState::Uncompiled;
                }
            }
        }
    }
}

pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_owned()
    } else {
        raw.into_owned()
    }
}

pub fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("dokument")
        .into()
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn is_template_operand(text: &str) -> bool {
    let text = text.trim();
    matches!(ti_basic::expression_layout(text).as_slice(), [expr] if expr.span == (0..text.len()))
}

fn undo_entry_bytes(entry: &UndoEntry) -> usize {
    match entry {
        UndoEntry::Body(s) => s.len(),
        UndoEntry::Document { document, .. } => document
            .problems
            .iter()
            .map(|p| p.definitions.iter().map(|d| d.routine.body.len()).sum::<usize>())
            .sum(),
    }
}

fn push_history(history: &mut VecDeque<UndoEntry>, snapshot: UndoEntry) {
    history.push_back(snapshot);
    while history.len() > 40 || history.iter().map(undo_entry_bytes).sum::<usize>() > 2 * 1024 * 1024 {
        history.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_path_strips_windows_verbatim_prefixes() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\Users\laurin\MyLib")),
            r"C:\Users\laurin\MyLib"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share\MyLib")),
            r"\\server\share\MyLib"
        );
        assert_eq!(
            display_path(Path::new("/home/laurin/MyLib")),
            "/home/laurin/MyLib"
        );
    }

    #[test]
    fn new_routine_defaults_to_libpub_prgm_and_source_mode() {
        let mut editor = Editor::open("lib".into(), Document::new(), DraftOrigin::New);
        assert_eq!(editor.mode, Mode::Source);

        editor.add_routine().unwrap();
        let routine = editor.routine().unwrap();
        assert_eq!(routine.kind, Kind::Program);
        assert_eq!(routine.access, Access::Public);
        assert!(compile(routine).is_ok());

        editor.add_problem().unwrap();
        editor.add_routine().unwrap();
        let second = editor.routine().unwrap();
        assert_eq!(second.kind, Kind::Program);
        assert_eq!(second.access, Access::Local);
        assert!(compile(second).is_ok());
    }

    #[test]
    fn paste_normalizes_crlf_and_handles_partial_replacement() {
        let mut editor = Editor::open("doc".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.paste_text("Local a\r\na:=1\rDisp a");
        assert_eq!(
            editor.routine().unwrap().body,
            "Local a\na:=1\nDisp aDisp \"\""
        );

        // Partial selection: select the last line ("Disp aDisp \"\"") and replace it
        editor.goto(2, 0);
        editor.edit_source(Action::Select(text_editor::Motion::End));
        assert_eq!(editor.copy_text().as_deref(), Some("Disp aDisp \"\""));
        editor.paste_text("Disp a*2\r\n");
        assert_eq!(editor.routine().unwrap().body, "Local a\na:=1\nDisp a*2\n");

        // Full selection + copy + replace
        editor.edit_source(Action::SelectAll);
        assert_eq!(
            editor.copy_text().as_deref(),
            Some("Local a\na:=1\nDisp a*2\n")
        );
        editor.paste_text("Disp \"OK\"\r\n");
        assert_eq!(editor.routine().unwrap().body, "Disp \"OK\"\n");
    }

    #[test]
    fn inline_field_accepts_multiline_paste() {
        let mut editor = Editor::open("doc".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.mode(Mode::Inline);
        let field = Field {
            line: 0,
            index: 0,
            range: 0..7,
            wrap: false,
            operand: false,
        };
        editor.edit_field(field, "Local x\r\nx:=42\r\nDisp x");
        assert_eq!(editor.routine().unwrap().body, "Local x\nx:=42\nDisp x");
        assert_eq!(editor.line_count(), 3);
        assert_eq!(editor.selected_line, 2);
    }

    #[test]
    fn inline_template_replaces_a_slot_and_deletes_only_the_marked_fraction() {
        let mut editor = Editor::open("doc".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.mode(Mode::Inline);
        editor.set_body_live("Return (1)/(□)".into());

        let source = editor.routine().unwrap().body.clone();
        editor.field = math::field_at(&source, 0, 0, source.find(math::HOLE).unwrap());
        assert!(editor.template(Template::Fraction).is_some());
        assert_eq!(editor.routine().unwrap().body, "Return (1)/((□)/(□))");
        editor.delete_fraction();
        assert_eq!(editor.routine().unwrap().body, "Return (1)/((□)/(□))");

        let source = &editor.routine().unwrap().body;
        let inner = source.find("((□)").unwrap() + 1..source.len() - 1;
        editor.select_fraction(0, inner);
        assert_eq!(editor.copy_text().as_deref(), Some("(□)/(□)"));
        editor.delete_fraction();
        assert_eq!(editor.routine().unwrap().body, "Return (1)/(□)");
        editor.undo(false);
        assert_eq!(editor.routine().unwrap().body, "Return (1)/((□)/(□))");
    }

    #[test]
    fn problem_tree_expand_collapse_tracks_problems() {
        let mut editor = Editor::open("doc".into(), Document::new(), DraftOrigin::New);
        assert!(editor.expanded_problems.contains(&0));
        editor.add_problem().unwrap();
        assert!(editor.expanded_problems.contains(&1));
        editor.toggle_problem(0);
        assert!(!editor.expanded_problems.contains(&0));
        editor.select(0, 0);
        assert!(editor.expanded_problems.contains(&0));
    }

    #[test]
    fn per_function_compile_states_preserve_uncompiled_siblings_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("multi.tns");

        let mut editor = Editor::open("multi".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.name("alpha".into());
        editor.set_body_live("Disp \"ok\"".into());
        editor.add_routine().unwrap();
        editor.name("beta".into());
        editor.set_body_live("Return (□)".into());

        assert_eq!(editor.compile_state(0, 0), CompileState::Uncompiled);
        assert_eq!(editor.compile_state(0, 1), CompileState::Uncompiled);
        editor.check();
        assert_eq!(editor.compile_state(0, 1), CompileState::Error);

        // Compile and save only alpha (0, 0), while beta (0, 1) remains broken/uncompiled
        editor.select(0, 0);
        let mask = vec![vec![true, false]];
        let bytes = editor
            .document
            .encode_selected("multi", |p, d| mask[p][d])
            .unwrap();
        let saved_doc = Document::read(bytes).unwrap();
        ti_library::save(&target, saved_doc.original(), ti_library::Expected::Missing).unwrap();
        editor.apply_saved(saved_doc, &target, &mask);

        assert_eq!(editor.compile_state(0, 0), CompileState::Compiled);
        assert_eq!(editor.compile_state(0, 1), CompileState::Error);
        assert!(editor.dirty);
        assert_eq!(editor.uncompiled_count(), 1);
        assert_eq!(
            editor.document.problems[0].definitions[1].routine.body,
            "Return (□)"
        );

        // Fix beta, check, then compile & save all
        editor.select(0, 1);
        editor.set_body_live("Disp 42".into());
        editor.check();
        assert_eq!(editor.compile_state(0, 1), CompileState::Uncompiled);
        let mask_all = vec![vec![true, true]];
        let bytes_all = editor
            .document
            .encode_selected("multi", |p, d| mask_all[p][d])
            .unwrap();
        let saved_all = Document::read(bytes_all).unwrap();
        editor.apply_saved(saved_all, &target, &mask_all);
        assert_eq!(editor.compile_state(0, 0), CompileState::Compiled);
        assert_eq!(editor.compile_state(0, 1), CompileState::Compiled);
        assert!(!editor.dirty);
    }

    #[test]
    fn compile_all_updates_every_star_and_reports_errors() {
        let mut editor = Editor::open("batch".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.name("ok1".into());
        editor.set_body_live("Disp 1".into());
        editor.add_routine().unwrap();
        editor.name("bad1".into());
        editor.set_body_live("Return (□)".into());
        editor.add_routine().unwrap();
        editor.name("ok2".into());
        editor.set_body_live("Disp 2".into());

        let report = editor.compile_all();
        assert_eq!(report.total, 3);
        assert_eq!(report.compiled, 2);
        assert_eq!(report.error_count, 1);
        assert_eq!(editor.compile_state(0, 0), CompileState::Compiled);
        assert_eq!(editor.compile_state(0, 1), CompileState::Error);
        assert_eq!(editor.compile_state(0, 2), CompileState::Compiled);
        assert_eq!(editor.definition, 1);
        assert!(editor.diagnostic.is_some());

        // Fix bad1 and re-run compile_all
        editor.set_body_live("Disp 3".into());
        let ok_report = editor.compile_all();
        assert_eq!(ok_report.error_count, 0);
        assert_eq!(ok_report.compiled, 3);
        assert!(editor.diagnostic.is_none());
        assert!(editor.all_compiled());
    }

    #[test]
    fn document_undo_reverts_delete_and_reorder() {
        let mut editor = Editor::open("undo".into(), Document::new(), DraftOrigin::New);
        editor.add_routine().unwrap();
        editor.name("eins".into());
        editor.set_body_live("Disp 1".into());
        editor.add_routine().unwrap();
        editor.name("zwei".into());
        editor.set_body_live("Disp 2".into());

        editor.push_document_undo();
        editor.document.problems[0].remove_definition(0).unwrap();
        editor.compile_states[0].remove(0);
        editor.select_preserving_undo(0, 0);
        assert_eq!(editor.document.problems[0].definitions.len(), 1);
        assert_eq!(editor.routine().unwrap().name, "zwei");

        editor.undo(false);
        assert_eq!(editor.document.problems[0].definitions.len(), 2);
        assert_eq!(editor.document.problems[0].definitions[0].routine.name, "eins");

        editor.undo(true);
        assert_eq!(editor.document.problems[0].definitions.len(), 1);
        assert_eq!(editor.routine().unwrap().name, "zwei");
    }
}
