use std::collections::VecDeque;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use iced::widget::text_editor::{self, Action, Cursor, Edit, Position};

use ti_basic::{Access, Diagnostic, Kind, Routine, compile};
use ti_library::{Draft, DraftOrigin, Recovery};
use ti_tns::Document;

pub const LINES_PER_PAGE: usize = 70;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Inline,
    Source,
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
    pub mode: Mode,
    pub source: text_editor::Content,
    pub params: String,
    pub selected_line: usize,
    pub field: Option<Field>,
    pub diagnostic: Option<Diagnostic>,
    pub checked: bool,
    pub revision: u64,
    pub dirty: bool,
    undo: VecDeque<String>,
    redo: VecDeque<String>,
}

impl Editor {
    pub fn open(name: String, document: Document, origin: DraftOrigin) -> Self {
        let base = document.original_shared();
        let mut editor = Self {
            document,
            name,
            origin,
            id: Draft::id(),
            base,
            problem: 0,
            definition: 0,
            mode: Mode::Inline,
            source: text_editor::Content::new(),
            params: String::new(),
            selected_line: 0,
            field: None,
            diagnostic: None,
            checked: false,
            revision: 0,
            dirty: false,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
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
        let mut editor = Self::open(draft.name, document, draft.origin);
        for (index, definitions) in draft.problems.into_iter().enumerate() {
            if index >= editor.document.problems.len() {
                editor.document.add_problem()?;
            }
            let problem = &mut editor.document.problems[index];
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
        editor.id = draft.id;
        editor.dirty = true;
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
            has_base: !self.base.is_empty(),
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
            DraftOrigin::Local(path) => path.parent().and_then(Path::file_name).map_or_else(
                || "Lokale Datei".into(),
                |folder| folder.to_string_lossy().into(),
            ),
            DraftOrigin::Device { path, .. } => path.clone(),
        }
    }

    pub fn select(&mut self, problem: usize, definition: usize) {
        self.problem = problem;
        self.definition = definition;
        self.reset_selection();
    }

    fn reset_selection(&mut self) {
        self.source =
            text_editor::Content::with_text(self.routine().map_or("", |routine| &routine.body));
        self.params = self
            .routine()
            .map_or_else(String::new, |routine| routine.params.join(", "));
        self.selected_line = 0;
        self.field = None;
        self.diagnostic = None;
        self.checked = false;
        self.undo.clear();
        self.redo.clear();
    }

    fn selected_mut(&mut self) -> Option<&mut Routine> {
        if !self.writable() {
            return None;
        }
        Some(&mut self.document.problems[self.problem].definitions[self.definition].routine)
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.revision += 1;
        self.diagnostic = None;
        self.checked = false;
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
        self.select(problem, 0);
        self.changed();
        Ok(())
    }

    pub fn add_routine(&mut self, library: bool) -> Result<(), ti_tns::Error> {
        if let Some(reason) = self.document.read_only() {
            return Err(ti_tns::Error::ReadOnly(reason.into()));
        }
        let problem = if library { 0 } else { self.problem };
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
        if library {
            routine.access = Access::Public;
        }
        let definition = target.add_definition(routine)?;
        self.select(problem, definition);
        self.changed();
        Ok(())
    }

    fn replace_body(&mut self, body: String, update_source: bool) {
        let Some(routine) = self.selected_mut() else {
            return;
        };
        if routine.body == body {
            return;
        }
        let old = std::mem::replace(&mut routine.body, body);
        push_history(&mut self.undo, old);
        self.redo.clear();
        if update_source && self.mode == Mode::Source {
            self.source = text_editor::Content::with_text(self.routine().map_or("", |r| &r.body));
        }
        self.changed();
    }

    pub fn mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Mode::Source {
            self.source = text_editor::Content::with_text(self.routine().map_or("", |r| &r.body));
            self.goto(self.selected_line, 0);
        } else {
            self.selected_line = self.source.cursor().position.line;
        }
        self.field = None;
    }

    pub fn edit_source(&mut self, action: Action) {
        if action.is_edit() && !self.writable() {
            return;
        }
        let edit = action.is_edit();
        self.source.perform(action);
        self.selected_line = self.source.cursor().position.line;
        if edit {
            let code = self.source.text();
            if code.len() <= 256 * 1024 {
                self.replace_body(code, false);
            } else {
                self.source =
                    text_editor::Content::with_text(self.routine().map_or("", |r| &r.body));
                self.diagnostic = Some(Diagnostic::at("", 0..0, "Quelltext ist zu groß"));
            }
        }
    }

    pub fn edit_field(&mut self, field: Field, value: &str) {
        let Some(routine) = self.routine() else {
            return;
        };
        if routine.body.len().saturating_add(value.len()) > 256 * 1024
            || value.contains(['\n', '\r'])
        {
            return;
        }
        if routine.body.get(field.range.clone()).is_none() {
            return;
        }
        let field_value = if value.is_empty() && field.operand {
            "□".into()
        } else if field.wrap
            && !value.is_empty()
            && value
                .chars()
                .any(|c| !c.is_alphanumeric() && !matches!(c, '_' | '.'))
        {
            format!("({value})")
        } else {
            value.into()
        };
        let mut body = routine.body.clone();
        body.replace_range(field.range.clone(), &field_value);
        self.selected_line = field.line;
        self.field = Some(Field {
            range: field.range.start..field.range.start + field_value.len(),
            ..field
        });
        self.replace_body(body, false);
    }

    pub fn add_line(&mut self, line: usize) {
        if self.mode == Mode::Source {
            self.edit_source(Action::Edit(Edit::Enter));
            return;
        }
        let Some(routine) = self.routine() else {
            return;
        };
        let Some(range) = line_range(&routine.body, line) else {
            return;
        };
        let mut updated = routine.body.clone();
        updated.insert(range.end, '\n');
        self.replace_body(updated, false);
        self.selected_line = line + 1;
        self.field = None;
    }

    pub fn delete_line(&mut self) {
        if !self.writable() {
            return;
        }
        let Some(routine) = self.routine() else {
            return;
        };
        let Some(range) = line_range(&routine.body, self.selected_line) else {
            return;
        };
        let removed = if routine.body.as_bytes().get(range.end) == Some(&b'\n') {
            range.start..range.end + 1
        } else {
            range.start.saturating_sub(1)..range.end
        };
        let mut body = routine.body.clone();
        body.replace_range(removed, "");
        self.replace_body(body, true);
        let last = self
            .routine()
            .map_or(0, |routine| routine.body.matches('\n').count());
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
            let routine = self.routine()?;
            let line = line_range(&routine.body, self.selected_line)?;
            let range = match &self.field {
                Some(field) if field.line == self.selected_line => field.range.clone(),
                _ => line.end..line.end,
            };
            let fallback = ti_basic::expression_layout(&routine.body[line.clone()])
                .pop()
                .map(|expr| line.start + expr.span.start..line.start + expr.span.end);
            let range = if routine
                .body
                .get(range.clone())
                .is_some_and(|s| ti_basic::parse_expression(s).is_ok())
            {
                range
            } else {
                fallback.unwrap_or(line.end..line.end)
            };
            let selection = routine.body.get(range.clone()).filter(|source| {
                !source.is_empty()
                    && !source.contains(['\n', '\r'])
                    && ti_basic::parse_expression(source).is_ok()
            });
            let term = template.render(selection);
            let mut body = routine.body.clone();
            let range = if selection.is_none() {
                line.end..line.end
            } else {
                range
            };
            let hole = term
                .find('□')
                .map(|col| (self.selected_line, range.start - line.start + col));
            body.replace_range(range, &term);
            self.field = None;
            self.replace_body(body, false);
            hole
        }
    }

    pub fn undo(&mut self, redo: bool) {
        if !self.writable() {
            return;
        }
        let history = if redo { &mut self.redo } else { &mut self.undo };
        if let Some(body) = history.pop_back() {
            let Some(routine) = self.selected_mut() else {
                return;
            };
            let old = std::mem::replace(&mut routine.body, body);
            push_history(if redo { &mut self.undo } else { &mut self.redo }, old);
            self.source = text_editor::Content::with_text(self.routine().map_or("", |r| &r.body));
            let last = self
                .routine()
                .map_or(0, |routine| routine.body.matches('\n').count());
            self.selected_line = self.selected_line.min(last);
            self.field = None;
            self.changed();
        }
    }

    pub fn check(&mut self) {
        let Some(routine) = self.routine() else {
            return;
        };
        self.diagnostic = compile(routine).err();
        self.checked = true;
    }

    pub fn goto(&mut self, line: usize, byte_column: usize) {
        self.selected_line = line;
        self.field = None;
        self.source.move_to(Cursor {
            position: Position {
                line,
                column: byte_column,
            },
            selection: None,
        });
    }

    pub fn save_as(&mut self, document: Document, path: &Path) {
        self.name = stem(path);
        self.origin = DraftOrigin::Local(path.to_owned());
        self.base = document.original_shared();
        self.document = document;
        self.dirty = false;
        self.id = Draft::id();
    }
}

pub fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("dokument")
        .into()
}

pub fn line_range(body: &str, target: usize) -> Option<Range<usize>> {
    let mut start = 0;
    for (index, line) in body.split('\n').enumerate() {
        let end = start + line.len();
        if index == target {
            return Some(start..end);
        }
        start = end + 1;
    }
    None
}

fn push_history(history: &mut VecDeque<String>, snapshot: String) {
    history.push_back(snapshot);
    while history.len() > 40 || history.iter().map(String::len).sum::<usize>() > 2 * 1024 * 1024 {
        history.pop_front();
    }
}
