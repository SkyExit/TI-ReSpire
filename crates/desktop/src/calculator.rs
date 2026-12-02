use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Task;
use iced::widget::text_editor::{self, Edit, Motion};
use ti_basic::{Diagnostic, Limits, compile, run};

use crate::app::{App, Message};
use crate::files::FileAction;

pub const INPUT_ID: &str = "calculator-input";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    Commands,
    Definitions,
    Trig,
    Symbols,
    Structures,
}

#[derive(Debug, Clone)]
pub enum Action {
    Input(text_editor::Action),
    Key(&'static str),
    Insert(String),
    Letter(char),
    Move(Motion),
    History(bool),
    Palette(Palette),
    Ctrl,
    Shift,
    Save,
    Answer,
    Delete,
    Escape,
    Run,
    Stop,
    Reuse(String),
}

#[derive(Default)]
pub struct Calculator {
    pub input: text_editor::Content,
    pub results: Vec<(String, Vec<String>)>,
    pub answer: Option<String>,
    pub error: Option<Diagnostic>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub generation: u64,
    pub ctrl: bool,
    pub shift: bool,
    pub palette: Option<Palette>,
    history: Option<(usize, String)>,
}

impl Calculator {
    pub fn expression(&self) -> String {
        self.input
            .line(0)
            .map(|line| line.text.into_owned())
            .unwrap_or_default()
    }

    pub fn test_expression(&mut self, expression: &str) {
        self.replace(expression);
        self.history = None;
        self.palette = None;
        if let Some(column) = expression.find('□') {
            self.input.move_to(text_editor::Cursor {
                position: text_editor::Position {
                    line: 0,
                    column: column + '□'.len_utf8(),
                },
                selection: Some(text_editor::Position { line: 0, column }),
            });
        }
    }

    fn replace(&mut self, value: &str) {
        self.input = text_editor::Content::with_text(value);
        self.input.perform(text_editor::Action::Move(Motion::End));
        self.error = None;
    }

    fn edit(&mut self, action: text_editor::Action) {
        if action.is_edit() {
            self.error = None;
            self.history = None;
            self.ctrl = false;
            self.shift = false;
        }
        self.input.perform(action);
    }

    fn insert(&mut self, value: String) {
        self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(value))));
    }

    fn browse_history(&mut self, older: bool) {
        let next = match (&self.history, older) {
            (None, false) => return,
            (Some((index, _)), true) => index.saturating_add(1),
            (None, true) => 0,
            (Some((index, _)), false) if *index > 0 => index - 1,
            (Some(_), false) => {
                if let Some((_, draft)) = self.history.take() {
                    self.replace(&draft);
                }
                return;
            }
        };
        if let Some((source, _)) = self.results.get(next) {
            let source = source.clone();
            let draft = self
                .history
                .take()
                .map_or_else(|| self.expression(), |(_, draft)| draft);
            self.history = Some((next, draft));
            self.replace(&source);
        }
    }
}

impl App {
    pub fn calculate(&mut self, action: Action) -> Task<Message> {
        let calc = &mut self.calculator;
        match action {
            Action::Input(action) => {
                let action = match action {
                    text_editor::Action::Edit(Edit::Enter) => return self.calculate(Action::Run),
                    text_editor::Action::Edit(Edit::Paste(value))
                        if value.contains(['\r', '\n']) =>
                    {
                        text_editor::Action::Edit(Edit::Paste(Arc::new(
                            value.replace(['\r', '\n'], " "),
                        )))
                    }
                    action => action,
                };
                calc.edit(action);
                return Task::none();
            }
            Action::Key(key) => calc.insert(key.to_owned()),
            Action::Insert(value) => {
                calc.insert(value);
                calc.palette = None;
            }
            Action::Reuse(source) => {
                calc.replace(&source);
                calc.history = None;
            }
            Action::Letter(letter) => {
                let letter = if calc.shift {
                    letter.to_ascii_uppercase()
                } else {
                    letter
                };
                calc.edit(text_editor::Action::Edit(Edit::Insert(letter)));
            }
            Action::Move(motion) => {
                let action = if calc.shift {
                    text_editor::Action::Select(motion)
                } else {
                    text_editor::Action::Move(motion)
                };
                calc.edit(action);
            }
            Action::History(older) => calc.browse_history(older),
            Action::Palette(palette) => {
                calc.palette = (calc.palette != Some(palette)).then_some(palette);
                calc.ctrl = false;
                return Task::none();
            }
            Action::Ctrl => calc.ctrl = !calc.ctrl,
            Action::Shift => calc.shift = !calc.shift,
            Action::Save => {
                calc.ctrl = false;
                return self.file_action(FileAction::Save(false));
            }
            Action::Answer => {
                if let Some(value) = &calc.answer {
                    calc.insert(format!("({value})"));
                }
                calc.ctrl = false;
            }
            Action::Delete if calc.ctrl => {
                calc.ctrl = false;
                calc.shift = false;
                calc.history = None;
                calc.replace("");
            }
            Action::Delete => calc.edit(text_editor::Action::Edit(Edit::Backspace)),
            Action::Escape if calc.cancel.is_none() => {
                calc.palette = None;
                calc.ctrl = false;
                calc.shift = false;
            }
            Action::Escape | Action::Stop => {
                if let Some(cancel) = &calc.cancel {
                    cancel.store(true, Ordering::Relaxed);
                }
                return Task::none();
            }
            Action::Run => return self.run_calculator(),
        }
        iced::widget::operation::focus(INPUT_ID)
    }

    fn run_calculator(&mut self) -> Task<Message> {
        let calc = &mut self.calculator;
        let input = calc.expression();
        if calc.cancel.is_some() || input.trim().is_empty() {
            return Task::none();
        }
        let problem = self
            .editor
            .as_ref()
            .and_then(|editor| editor.document.problems.get(editor.problem));
        let routines: Vec<_> = problem
            .into_iter()
            .flat_map(|problem| &problem.definitions)
            .map(|definition| definition.routine.clone())
            .collect();
        let library = self.editor.as_ref().map(|editor| editor.name.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        calc.cancel = Some(Arc::clone(&cancel));
        calc.generation += 1;
        calc.error = None;
        calc.history = None;
        calc.ctrl = false;
        calc.shift = false;
        let generation = calc.generation;
        Task::future(async move {
            let compiled = routines
                .iter()
                .filter_map(|routine| compile(routine).ok())
                .collect::<Vec<_>>();
            match run(
                &input,
                &compiled,
                library.as_deref(),
                &cancel,
                Limits::default(),
            ) {
                Ok(output) => {
                    let mut rows: Vec<_> = output
                        .display
                        .iter()
                        .map(|values| {
                            values
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join("  ")
                        })
                        .collect();
                    let answer = output.result.map(|value| value.to_string());
                    if let Some(value) = answer.clone() {
                        rows.push(value.to_string());
                    }
                    if rows.is_empty() {
                        rows.push("Ausgeführt".into());
                    }
                    Message::Output(generation, input, rows, answer, None)
                }
                Err(error) => Message::Output(generation, input, Vec::new(), None, Some(error)),
            }
        })
    }
}
